"""The air between a real access point and Solon's Wi-Fi station, for tools/wifitest.

Runs inside the house's virtual machine (tools/nettest/house.py wifi). Linux's simulated
radio (mac80211_hwsim) runs hostapd's access point; this takes the radio's frames over from
the kernel (it registers as the "medium", as wmediumd does), and passes them over a TCP
connection to Solon's station running on the host, and the station's frames back to the
radio. A frame only crosses when the station is tuned to the access point's frequency, and
the access point's frames to the station count as acknowledged only then: as on the air.

Messages on the TCP connection: a 4-byte big-endian length, a kind byte, then
  1 (to the station)  frequency (u16), signal (i8), the 802.11 frame
  2 (from it)         frequency (u16), the 802.11 frame
  3 (from it)         the frequency it's tuned to (u16)
  4 (from it)         its MAC address (6 bytes)
"""
import select
import socket
import struct
import sys

NETLINK_GENERIC = 16
GENL_ID_CTRL = 0x10
CTRL_CMD_GETFAMILY = 3
CTRL_ATTR_FAMILY_ID = 1
CTRL_ATTR_FAMILY_NAME = 2
(CMD_REGISTER, CMD_FRAME, CMD_TX_INFO_FRAME) = (1, 2, 3)
(A_RECEIVER, A_TRANSMITTER, A_FRAME, A_FLAGS, A_RX_RATE, A_SIGNAL, A_TX_INFO, A_COOKIE) = (1, 2, 3, 4, 5, 6, 7, 8)
A_FREQ = 19
TX_REQ_STATUS, TX_NO_ACK, TX_STAT_ACK = 1, 2, 4


def nla(t, data):
    n = 4 + len(data)
    return struct.pack("<HH", n, t) + data + b"\0" * ((4 - n % 4) % 4)


def attrs(b):
    out = {}
    i = 0
    while i + 4 <= len(b):
        n, t = struct.unpack_from("<HH", b, i)
        if n < 4:
            break
        out[t & 0x3FFF] = b[i + 4:i + n]
        i += (n + 3) & ~3
    return out


class Genl:
    def __init__(self):
        self.s = socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, NETLINK_GENERIC)
        self.s.bind((0, 0))
        self.s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4 << 20)
        self.seq = 1

    def send(self, family, cmd, payload, version=1):
        msg = struct.pack("<BBH", cmd, version, 0) + payload
        hdr = struct.pack("<IHHII", 16 + len(msg), family, 1, self.seq, 0)
        self.seq += 1
        self.s.send(hdr + msg)

    def messages(self, data):
        i = 0
        while i + 16 <= len(data):
            n, typ, flags, seq, pid = struct.unpack_from("<IHHII", data, i)
            if n < 16:
                break
            yield typ, data[i + 16:i + n]
            i += (n + 3) & ~3

    def family(self, name):
        self.send(GENL_ID_CTRL, CTRL_CMD_GETFAMILY, nla(CTRL_ATTR_FAMILY_NAME, name.encode() + b"\0"))
        while True:
            for typ, body in self.messages(self.s.recv(65536)):
                if typ == GENL_ID_CTRL:
                    a = attrs(body[4:])
                    if CTRL_ATTR_FAMILY_ID in a:
                        return struct.unpack("<H", a[CTRL_ATTR_FAMILY_ID][:2])[0]
                if typ == 2:  # an error
                    raise SystemExit("medium: no MAC80211_HWSIM family (is mac80211_hwsim loaded?)")


def main(port):
    g = Genl()
    fam = g.family("MAC80211_HWSIM")
    g.send(fam, CMD_REGISTER, b"")
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("0.0.0.0", port))
    srv.listen(1)
    print("medium: registered as the air (family %d); waiting for the station on port %d" % (fam, port), flush=True)
    conn = None
    buf = b""
    tuned = 0
    sta_mac = None
    ap_radio = None
    ap_freq = 0
    counts = {"to_station": 0, "from_station": 0, "dropped": 0}
    while True:
        ready, _, _ = select.select([g.s, srv] + ([conn] if conn else []), [], [], 1.0)
        if srv in ready:
            if conn:
                conn.close()
            conn, _ = srv.accept()
            conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            buf = b""
            print("medium: the station is connected", flush=True)
        if g.s in ready:
            for typ, body in g.messages(g.s.recv(1 << 20)):
                if typ != fam or body[0] != CMD_FRAME:
                    continue
                a = attrs(body[4:])
                frame = a.get(A_FRAME, b"")
                flags = struct.unpack("<I", a[A_FLAGS][:4])[0] if A_FLAGS in a else 0
                freq = struct.unpack("<I", a[A_FREQ][:4])[0] if A_FREQ in a else 2437
                ap_radio = a.get(A_TRANSMITTER, ap_radio)
                ap_freq = freq
                heard = conn is not None and tuned == freq and len(frame) >= 10
                to_us = heard and (frame[4] & 1 or (sta_mac is not None and frame[4:10] == sta_mac))
                if heard:
                    try:
                        conn.sendall(struct.pack(">IBHb", 4 + len(frame), 1, freq, -42) + frame)
                        counts["to_station"] += 1
                    except OSError:
                        conn = None
                else:
                    counts["dropped"] += 1
                # The radio wants to know if it was acknowledged (and to free the frame).
                st = (flags & ~TX_STAT_ACK) | (TX_STAT_ACK if to_us and not frame[4] & 1 else 0)
                reply = nla(A_TRANSMITTER, a[A_TRANSMITTER]) + nla(A_FLAGS, struct.pack("<I", st)) + nla(A_SIGNAL, struct.pack("<i", -42)) + nla(A_TX_INFO, a.get(A_TX_INFO, b"\0" * 8)) + nla(A_COOKIE, a[A_COOKIE])
                g.send(fam, CMD_TX_INFO_FRAME, reply)
        if conn and conn in ready:
            try:
                d = conn.recv(1 << 16)
            except OSError:
                d = b""
            if not d:
                print("medium: the station went away (%s)" % counts, flush=True)
                conn = None
                continue
            buf += d
            while len(buf) >= 5:
                n = struct.unpack(">I", buf[:4])[0]
                if len(buf) < 4 + n:
                    break
                kind, payload = buf[4], buf[5:4 + n]
                buf = buf[4 + n:]
                if kind == 3:
                    tuned = struct.unpack(">H", payload[:2])[0]
                elif kind == 4:
                    sta_mac = payload[:6]
                elif kind == 2 and ap_radio is not None:
                    freq = struct.unpack(">H", payload[:2])[0]
                    if freq == ap_freq:
                        msg = nla(A_RECEIVER, ap_radio) + nla(A_FRAME, payload[2:]) + nla(A_RX_RATE, struct.pack("<I", 1)) + nla(A_SIGNAL, struct.pack("<i", -42)) + nla(A_FREQ, struct.pack("<I", freq))
                        g.send(fam, CMD_FRAME, msg)
                        counts["from_station"] += 1


if __name__ == "__main__":
    main(int(sys.argv[1]) if len(sys.argv) > 1 else 9200)
