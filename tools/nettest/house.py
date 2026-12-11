"""A pretend house for trying Theos's local network: a small Debian virtual machine that is
the router (it hands out addresses) and a network printer in one, on a "cable" Theos's own
QEMU plugs into.

    python3 tools/nettest/house.py setup    once: a copy of raidtest's Debian image with
                                            dnsmasq, Avahi and CUPS' ippeveprinter installed
    python3 tools/nettest/house.py wifi [seconds] [--port 9200]
                                            the same house as a Wi-Fi network instead: hostapd
                                            on Linux's simulated radio (WPA2, "Spare Room",
                                            password "correct horse battery", channel 6), the
                                            printer on it, and tools/wifitest/medium.py passing
                                            the radio's frames to and from 127.0.0.1:9200 for
                                            tools/wifitest's station
    python3 tools/nettest/house.py run [seconds] [--no-dhcp] [--port 9100]
                                            the house, listening for the cable on
                                            127.0.0.1:9100; jobs it's sent end up in
                                            ~/.cache/theos-net/jobs/ when it stops
    ./test.sh --net socket,connect=127.0.0.1:9100 --cmdline "network open=Printers" ...

The printer is ippeveprinter, the IPP Everywhere reference printer: it announces itself with
DNS service discovery as real printers do and takes PWG and Apple raster jobs over IPP. The
same machine scans, too (a few lines of Python that speak eSCL and hand out one page). With
--no-dhcp nothing hands out addresses, as on a cable straight from the computer to a printer:
both ends then pick link-local ones.

Needs tools/raidtest/vm.py's setup done first (the Debian image, QEMU, pexpect).
"""
import os
import platform
import re
import subprocess
import sys
import time

import pexpect

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "raidtest"))
import vm  # noqa: E402

DIR = os.environ.get("NETTEST_DIR", os.path.expanduser("~/.cache/theos-net"))
IMAGE = DIR + "/house.qcow2"
BASE = vm.VM + "/debian-12-nocloud-arm64.qcow2"


def start(cable_port=None, internet=False, forward=None):
    kvm = platform.machine() in ("aarch64", "arm64") and os.access("/dev/kvm", os.W_OK)
    accel = ["-cpu", "host", "-accel", "kvm"] if kvm else ["-cpu", "max", "-accel", "tcg"]
    args = ["-M", "virt"] + accel + ["-m", "1024", "-smp", "2", "-bios", vm.firmware(), "-nographic",
            "-drive", "file=%s,if=virtio,format=qcow2" % IMAGE]
    if internet:
        # (Only while setting up, to fetch the packages.)
        args += ["-netdev", "user,id=out", "-device", "virtio-net-pci,netdev=out"]
    if cable_port:
        args += ["-netdev", "socket,id=cable,listen=127.0.0.1:%d" % cable_port,
                 "-device", "virtio-net-pci,netdev=cable,mac=52:54:00:48:4f:55"]
    if forward:
        # A port of the machine reachable from this computer, and nothing beyond it.
        args += ["-netdev", "user,id=fw,restrict=on,hostfwd=tcp:127.0.0.1:%d-:%d" % (forward, forward), "-device", "virtio-net-pci,netdev=fw"]
    if not internet and not cable_port and not forward:
        args += ["-nic", "none"]
    log = open(DIR + "/console.log", "a", buffering=1)
    p = pexpect.spawn(vm.Q, args, encoding="utf-8", timeout=600, logfile=log, dimensions=(50, 220))
    p.expect("login:", timeout=600)
    p.sendline("root")
    p.expect(r"[#$] ", timeout=60)
    p.sendline("dmesg -n 1; bind 'set enable-bracketed-paste off'; export PS1='%s'; stty cols 220; export TERM=dumb" % vm.PROMPT)
    p.expect(re.escape(vm.PROMPT))
    return vm.Vm(p)


def setup():
    os.makedirs(DIR, exist_ok=True)
    if not os.path.exists(BASE):
        sys.exit("run tools/raidtest/vm.py setup first (it downloads the Debian image)")
    if not os.path.exists(IMAGE):
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-b", BASE, "-F", "qcow2", IMAGE], check=True)
    m = start(internet=True)
    print(m.run("DEBIAN_FRONTEND=noninteractive apt-get update -q", timeout=1800)[-300:], flush=True)
    print(m.run("DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends dnsmasq-base avahi-daemon avahi-utils cups-ipp-utils tcpdump python3 procps hostapd iw", timeout=3600)[-600:], flush=True)
    # Nothing of the house's starts by itself: `run` starts what a test wants.
    print(m.run("systemctl disable --now avahi-daemon.socket avahi-daemon.service 2>&1 | tail -n 1; which ippeveprinter dnsmasq avahi-daemon"))
    m.stop()


SCANNER = r"""
import http.server, re
CAPS = open('/root/caps.xml', 'rb').read()
PAGE = open('/root/page.jpg', 'rb').read()
STATUS = b'<?xml version="1.0"?><scan:ScannerStatus xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm"><pwg:Version>2.63</pwg:Version><pwg:State>Idle</pwg:State></scan:ScannerStatus>'
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    jobs = 0
    taken = set()
    def reply(self, code, body=b'', kind='text/xml', more=()):
        self.send_response(code)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(body)))
        for k, v in more:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if self.path == '/eSCL/ScannerCapabilities':
            return self.reply(200, CAPS)
        if self.path == '/eSCL/ScannerStatus':
            return self.reply(200, STATUS)
        m = re.match(r'/eSCL/ScanJobs/(\d+)/NextDocument', self.path)
        if m and m.group(1) not in H.taken:
            H.taken.add(m.group(1))
            return self.reply(200, PAGE, 'image/jpeg')
        self.reply(404)
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get('Content-Length', 0)))
        open('/root/scan-request.xml', 'wb').write(body)
        if self.path == '/eSCL/ScanJobs':
            H.jobs += 1
            return self.reply(201, more=[('Location', 'http://%s/eSCL/ScanJobs/%d' % (self.headers.get('Host'), H.jobs))])
        self.reply(404)
    def do_DELETE(self):
        self.reply(200)
http.server.ThreadingHTTPServer(('0.0.0.0', 8080), H).serve_forever()
"""


def put(m, path, data):
    """A file into the machine, through its console."""
    import base64
    text = base64.b64encode(data).decode()
    m.run("rm -f %s.b64" % path)
    for k in range(0, len(text), 800):
        m.run("echo %s >> %s.b64" % (text[k:k + 800], path))
    m.run("base64 -d %s.b64 > %s; rm %s.b64" % (path, path, path))


def scanner(m):
    """The printer's scanner side: what Theos's own test scanner says it can do, one page."""
    here = os.path.dirname(os.path.abspath(__file__))
    src = open(os.path.join(here, "..", "..", "src", "scan.rs"), encoding="utf-8").read()
    caps = src.split('pub const TEST_CAPS: &str = "', 1)[1].split('";', 1)[0].replace('\\\n', '').replace('\\"', '"')
    try:
        from PIL import Image, ImageDraw
        import io
        im = Image.new("RGB", (850, 1100), "white")
        d = ImageDraw.Draw(im)
        for k in range(12):
            d.rectangle([60, 80 + k * 80, 790 - k * 40, 120 + k * 80], fill=(30 + k * 18, 60, 200 - k * 12))
        d.ellipse([500, 700, 760, 960], outline="black", width=12)
        out = io.BytesIO()
        im.save(out, "JPEG", quality=70)
        page = out.getvalue()
    except ImportError:
        return
    put(m, "/root/caps.xml", caps.encode())
    put(m, "/root/page.jpg", page)
    open(DIR + "/page.jpg", "wb").write(page)
    put(m, "/root/scanner.py", SCANNER.encode())
    m.run("(python3 /root/scanner.py >/root/scanner.log 2>&1 &); sleep 1")
    m.run("(avahi-publish -s 'Spare room printer' _uscan._tcp 8080 txtvers=1 rs=eSCL 'ty=Spare room printer' pdl=image/jpeg cs=color,grayscale is=platen >/dev/null 2>&1 &); sleep 1")


def run(seconds, dhcp=True, port=9100):
    m = start(cable_port=port)
    try:
        # The cable is the only card: the house's own network, 192.168.50.x, or with
        # nobody handing out addresses, a link-local one.
        dev = m.run("ls /sys/class/net | grep -v lo | head -n 1").strip().split()[-1]
        m.run("ip link set %s up" % dev)
        if dhcp:
            m.run("ip addr add 192.168.50.1/24 dev %s" % dev)
            m.run("dnsmasq --interface=%s --bind-interfaces --dhcp-range=192.168.50.100,192.168.50.150,255.255.255.0,1h --dhcp-option=3,192.168.50.1 --dhcp-option=6,192.168.50.1 --port=0 --log-dhcp --log-facility=/root/dnsmasq.log" % dev)
        else:
            m.run("ip addr add 169.254.77.1/16 dev %s" % dev)
        m.run("mkdir -p /run/dbus /root/jobs; rm -rf /root/jobs/*; pgrep dbus-daemon >/dev/null || dbus-daemon --system --fork; sleep 1")
        m.run("avahi-daemon -D; sleep 2")
        m.run("(tcpdump -i %s -n -w /root/cable.pcap >/dev/null 2>&1 &) ; sleep 1" % dev)
        m.run("(ippeveprinter -p 631 -s 10,5 -f image/pwg-raster,image/urf,application/pdf,image/jpeg -d /root/jobs -k -vv 'Spare room printer' >/root/printer.log 2>&1 &) ; sleep 3")
        scanner(m)
        print("house: up; the cable is 127.0.0.1:%d" % port, flush=True)
        print(m.run("ip -br addr show %s; avahi-browse -t -r _ipp._tcp 2>/dev/null | head -n 12" % dev), flush=True)
        deadline = time.time() + seconds
        stop = DIR + "/stop"
        if os.path.exists(stop):
            os.remove(stop)
        while time.time() < deadline and not os.path.exists(stop):
            time.sleep(2)
        # What happened, and the jobs, out through the console (there's no other way out).
        print("house: stopping", flush=True)
        print(m.run("kill $(pidof tcpdump) 2>/dev/null; sleep 1; grep -a -c . /root/dnsmasq.log 2>/dev/null; grep -a DHCP /root/dnsmasq.log 2>/dev/null | tail -n 6"), flush=True)
        print(m.run("ls -la /root/scan-request.xml 2>/dev/null; grep -a -c . /root/scanner.log 2>/dev/null; tail -n 6 /root/scanner.log 2>/dev/null", ok=False), flush=True)
        print(m.run("ls -la /root/jobs/ | tail -n +2; grep -a -c . /root/printer.log; grep -a -i 'print-job\\|Get-Printer\\|error' /root/printer.log | tail -n 12"), flush=True)
        os.makedirs(DIR + "/jobs", exist_ok=True)
        for f in os.listdir(DIR + "/jobs"):
            os.remove(DIR + "/jobs/" + f)
        names = [n for n in m.run("ls /root/jobs/").split() if n]
        for k, name in enumerate(names):
            out = m.run("base64 -w 0 '/root/jobs/%s'; echo" % name, timeout=600)
            import base64
            open("%s/jobs/%d-%s" % (DIR, k, re.sub(r"[^A-Za-z0-9._-]", "_", name)), "wb").write(base64.b64decode(out.strip().split("\n")[-1]))
        out = m.run("tcpdump -n -r /root/cable.pcap 2>/dev/null | awk '{print $2, $3, $4, $5}' | sed 's/[.][0-9]*:$//' | sort | uniq -c | sort -rn | head -n 30", timeout=120)
        open(DIR + "/cable.txt", "w").write(out)
        full = m.run("tcpdump -n -v -r /root/cable.pcap 2>/dev/null | grep -a -o 'ttl [0-9]*' | sort | uniq -c; tcpdump -n -r /root/cable.pcap 'src net not 192.168.50.0/24 and src net not 169.254.0.0/16 and not src host 0.0.0.0 and ip' 2>/dev/null | head -n 5; echo ---; tcpdump -n -r /root/cable.pcap 'ip and dst net not 192.168.50.0/24 and dst net not 169.254.0.0/16 and not dst host 255.255.255.255 and not dst net 224.0.0.0/24' 2>/dev/null | head -n 5; echo ---; tcpdump -n -r /root/cable.pcap ip6 2>/dev/null | grep -a -c 52:54:00:50:4c:4e", timeout=120, ok=False)
        open(DIR + "/cable-check.txt", "w").write(full)
        print(full, flush=True)
    finally:
        m.stop()


HOSTAPD = """interface=wlan0
driver=nl80211
ssid=Spare Room
hw_mode=g
channel=6
wpa=2
wpa_key_mgmt=WPA-PSK
rsn_pairwise=CCMP
wpa_passphrase=correct horse battery
wpa_group_rekey=30
ctrl_interface=/run/hostapd
"""


def wifi(seconds, port=9200):
    m = start(forward=port)
    try:
        m.run("modprobe mac80211_hwsim radios=1")
        here = os.path.dirname(os.path.abspath(__file__))
        put(m, "/root/medium.py", open(os.path.join(here, "..", "wifitest", "medium.py"), "rb").read())
        put(m, "/root/hostapd.conf", HOSTAPD.encode())
        m.run("(python3 /root/medium.py %d > /root/medium.log 2>&1 &) ; sleep 2; cat /root/medium.log" % port)
        m.run("hostapd -B -d -f /root/hostapd.log /root/hostapd.conf; sleep 3")
        m.run("ip addr add 192.168.60.1/24 dev wlan0")
        m.run("mkdir -p /root/jobs; rm -rf /root/jobs/*; dnsmasq --interface=wlan0 --bind-interfaces --dhcp-range=192.168.60.100,192.168.60.150,255.255.255.0,1h --port=0 --log-dhcp --log-facility=/root/dnsmasq.log")
        m.run("mkdir -p /run/dbus; pgrep dbus-daemon >/dev/null || dbus-daemon --system --fork; sleep 1; avahi-daemon -D; sleep 2")
        m.run("(ippeveprinter -p 631 -s 10,5 -f image/pwg-raster,image/urf,application/pdf,image/jpeg -d /root/jobs -k -vv 'Spare room printer' >/root/printer.log 2>&1 &) ; sleep 3")
        scanner(m)
        print("house: Wi-Fi up; the air is 127.0.0.1:%d" % port, flush=True)
        print(m.run("iw dev wlan0 info | head -n 8; ip -br addr show wlan0; cat /root/medium.log"), flush=True)
        deadline = time.time() + seconds
        stop = DIR + "/stop"
        if os.path.exists(stop):
            os.remove(stop)
        while time.time() < deadline and not os.path.exists(stop):
            time.sleep(2)
        print("house: stopping", flush=True)
        print(m.run("cat /root/medium.log; grep -a -E 'AP-STA|EAPOL-4WAY|WPA: (pairwise|group)|MIC|4-Way|GTK|authenticated|associated|deauth' /root/hostapd.log | tail -n 30", ok=False), flush=True)
        print(m.run("grep -a DHCP /root/dnsmasq.log | tail -n 6; ls -la /root/jobs/ | tail -n +2; grep -a -i 'print-job\\|Get-Printer' /root/printer.log | tail -n 6", ok=False), flush=True)
    finally:
        m.stop()


if __name__ == "__main__":
    if sys.argv[1:2] == ["setup"]:
        setup()
    elif sys.argv[1:2] == ["wifi"]:
        rest = sys.argv[2:]
        port = int(rest[rest.index("--port") + 1]) if "--port" in rest else 9200
        wifi(next((int(a) for a in rest if a.isdigit() and a != str(port)), 600), port)
    elif sys.argv[1:2] == ["run"]:
        rest = sys.argv[2:]
        port = int(rest[rest.index("--port") + 1]) if "--port" in rest else 9100
        secs = next((int(a) for a in rest if a.isdigit()), 600)
        run(secs, dhcp="--no-dhcp" not in rest, port=port)
    else:
        sys.exit(__doc__)
