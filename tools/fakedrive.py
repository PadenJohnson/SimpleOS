#!/usr/bin/env python3
"""A pretend fake USB stick for QEMU, to try Theos's "Check real size" (src/drivecheck.rs) on.

Fake sticks and cards say they hold more than they do. This serves a disk image to QEMU (as a
network block device, on this computer only) the way such a drive would: it says it's as big
as the image, but

  --keeps SIZE   only the first SIZE of it keeps what's written; writes past that are thrown
                 away, and reading there gives zeros (the commonest kind of fake)
  --wraps SIZE   the top of every position is ignored: what's written at x lands at x mod SIZE
                 (a power of two), on top of whatever is there
  (both: it wraps round at --wraps and keeps only --keeps below that)

Usage:
  tools/fakedrive.py IMAGE [--keeps SIZE] [--wraps SIZE] [--port 10809] [--save OUT] &
  ./test.sh --usb "rwdisk:nbd://127.0.0.1:10809" --cmdline open=Disks ...

IMAGE itself is never changed: a copy is kept in memory. When QEMU goes away this says how
much was written, how much of that was thrown away, and whether the part that's really there
is as it was at the start (it must be, after a check that wasn't interrupted); --save writes
the result to a file. Sizes take K, M or G.

(With an image that has a GPT: QEMU's UEFI firmware finds the backup table at the far end
unreadable on a fake, and writes it again at every start. On a --wraps drive that lands in the
real part, two places just below the wrap, whether or not anything is checked.)
"""
import argparse, socket, struct, sys


def size(text):
    units = {"K": 1 << 10, "M": 1 << 20, "G": 1 << 30}
    return int(text[:-1]) * units[text[-1].upper()] if text[-1].upper() in units else int(text)


def recv(conn, n):
    data = b""
    while len(data) < n:
        part = conn.recv(n - len(data))
        if not part:
            raise ConnectionError
        data += part
    return data


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("image")
    p.add_argument("--keeps", type=size)
    p.add_argument("--wraps", type=size)
    p.add_argument("--port", type=int, default=10809)
    p.add_argument("--save")
    a = p.parse_args()
    data = bytearray(open(a.image, "rb").read())
    says = len(data)
    wraps = a.wraps or says
    keeps = min(a.keeps or wraps, wraps)
    if wraps & (wraps - 1) and a.wraps:
        sys.exit("--wraps must be a power of two")
    before = bytes(data[:keeps])
    stats = {"read": 0, "written": 0, "lost": 0}

    def real(offset):
        """Where a byte of the drive really is (None: nowhere)."""
        at = offset % wraps
        return at if at < keeps else None

    def read(offset, length):
        out = bytearray(length)
        for i in range(0, length, 512):
            at = real(offset + i)
            if at is not None:
                out[i:i + 512] = data[at:at + min(512, length - i)]
        stats["read"] += length
        return bytes(out)

    def write(offset, buf):
        for i in range(0, len(buf), 512):
            at = real(offset + i)
            if at is None:
                stats["lost"] += min(512, len(buf) - i)
            else:
                data[at:at + min(512, len(buf) - i)] = buf[i:i + 512]
        stats["written"] += len(buf)

    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", a.port))
    srv.listen(1)
    print(f"fakedrive: says {says} bytes, wraps round at {wraps}, keeps {keeps}; waiting on port {a.port}", flush=True)
    conn, _ = srv.accept()
    conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    try:
        # The handshake ("fixed newstyle"): options until the client asks for the export.
        conn.sendall(b"NBDMAGICIHAVEOPT" + struct.pack(">H", 3))
        no_zeroes = struct.unpack(">I", recv(conn, 4))[0] & 2
        flags = 1 | 4  # has flags, can flush
        while True:
            magic, opt, length = struct.unpack(">QII", recv(conn, 16))
            body = recv(conn, length)

            def reply(kind, payload=b""):
                conn.sendall(struct.pack(">QIII", 0x3E889045565A9, opt, kind, len(payload)) + payload)

            if opt == 1:  # export name: straight on to reading and writing
                conn.sendall(struct.pack(">QH", says, flags) + (b"" if no_zeroes else bytes(124)))
                break
            elif opt == 7:  # go
                reply(3, struct.pack(">HQH", 0, says, flags))
                reply(1)
                break
            elif opt == 2:  # abort
                reply(1)
                raise ConnectionError
            else:
                reply(0x80000001)  # not supported
        while True:
            magic, _flags, kind, handle, offset, length = struct.unpack(">IHHQQI", recv(conn, 28))
            if magic != 0x25609513:
                raise ConnectionError
            if kind == 0:
                conn.sendall(struct.pack(">IIQ", 0x67446698, 0, handle) + read(offset, length))
            elif kind == 1:
                write(offset, recv(conn, length))
                conn.sendall(struct.pack(">IIQ", 0x67446698, 0, handle))
            elif kind == 2:  # disconnect
                break
            else:  # flush, and anything else
                conn.sendall(struct.pack(">IIQ", 0x67446698, 0 if kind == 3 else 22, handle))
    except ConnectionError:
        pass
    # Which 512-byte blocks of the real part differ now, as runs.
    runs = []
    for at in range(0, keeps, 512):
        if data[at:at + 512] != before[at:at + 512]:
            if runs and runs[-1][1] == at:
                runs[-1][1] = at + 512
            else:
                runs.append([at, at + 512])
    where = ", ".join(f"{a}-{b}" for a, b in runs[:8]) + (" ..." if len(runs) > 8 else "")
    print(f"fakedrive: {stats['read']} bytes read, {stats['written']} written, {stats['lost']} of those thrown away; "
          f"the part that's really there is {'unchanged' if not runs else 'CHANGED at bytes ' + where}", flush=True)
    if a.save:
        open(a.save, "wb").write(data)


if __name__ == "__main__":
    main()
