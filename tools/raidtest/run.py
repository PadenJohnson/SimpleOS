"""Boot Solon in QEMU with RAID test disks (made by vm/mkarrays.py) and check that every file
it reads (boot option selftest=raid) matches the files Linux wrote.

    python3 tools/raidtest/run.py [--drop ARRAY:K ...] [--write] [--copy] [--out NAME] ARRAY... [--events ...]

--drop leaves disk K of an array out (a missing disk); --copy uses copies of the images
(for tests that write); --write also sets up Solon storage on a RAID volume and writes to it.
"""
import json
import os
import re
import subprocess
import sys

BASE = os.environ.get("RAIDTEST_DIR", os.path.expanduser("~/.cache/solon-raid"))
IMG = BASE + "/img"
WORK = BASE + "/work"
SOLON = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def main():
    args = sys.argv[1:]
    drop, arrays, events, out, write, copy, extra = set(), [], [], "raid", False, False, []
    while args:
        a = args.pop(0)
        if a == "--drop":
            name, k = args.pop(0).rsplit(":", 1)
            drop.add((name, int(k)))
        elif a == "--write":
            write = True
        elif a == "--copy":
            copy = True
        elif a == "--out":
            out = args.pop(0)
        elif a == "--events":
            while args and not args[0].startswith("--"):
                events.append(args.pop(0))
        elif a == "--extra":
            extra.append(args.pop(0))
        else:
            arrays.append(a)
    info = json.load(open(IMG + "/arrays.json"))
    internal = []
    os.makedirs(WORK, exist_ok=True)
    for a in arrays:
        for k, d in enumerate(info[a]):
            if (a, k) in drop:
                continue
            path = "%s/%s" % (IMG, d["image"])
            if copy:
                dst = "%s/%s" % (WORK, d["image"])
                subprocess.run(["cp", "--sparse=always", path, dst], check=True)
                path = dst
            iface = {"virtio": "sata"}.get(d["iface"], d["iface"])
            internal.append("%s=%s:%s" % (iface, d["serial"], path))
    test = "selftest=raidwrite" if write else "selftest=raid"
    done = "selftest: raidwrite" if write else "selftest: raid read"
    cmd = ["./test.sh", "--no-build", "--out", "test-out/" + out, "--seconds", "600", "--wait-for", done,
           "--cmdline", test, "--internal"] + internal + ["--expect", "solon: desktop ready", done] + extra
    cmd += ["--events"] + (events or ["wait:500"])
    print(" ".join(cmd), flush=True)
    r = subprocess.run(cmd, cwd=SOLON, capture_output=True, text=True)
    log = open("%s/test-out/%s/serial.log" % (SOLON, out), errors="replace").read()
    for line in log.split("\n"):
        if line.startswith(("raid:", "disk:", "selftest:", "library:")) and "selftest: raid file" not in line:
            print("  " + line)
    got = {}
    for m in re.finditer(r"selftest: raid file ([^|\n]*)\|([^|\n]*)\|(\d+)\|([0-9a-f]{8})", log):
        got.setdefault((m.group(2), int(m.group(3)), m.group(4)), []).append(m.group(1))
    errors = re.findall(r"selftest: raid file [^\n]*error[^\n]*", log)
    ok = True
    for a in arrays:
        want = [l.split("|") for l in open("%s/%s.manifest" % (IMG, a)).read().split("\n") if l.startswith("FILE|")]
        missing = [w for w in want if (w[1], int(w[2]), w[3]) not in got]
        print("%s: %d of %d files read and matching%s" % (a, len(want) - len(missing), len(want), "" if not missing else ": missing " + ", ".join(w[1] for w in missing)))
        ok &= not missing
    for e in errors:
        print("  " + e)
    print("PASS" if ok and not errors and r.returncode == 0 else "FAIL (test.sh exit %d)" % r.returncode, flush=True)
    if r.returncode != 0:
        print(r.stdout[-3000:])


if __name__ == "__main__":
    main()
