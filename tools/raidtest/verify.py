"""Look at RAID disks Theos wrote to, with Linux's mdadm in the VM.

    python3 tools/raidtest/verify.py imsm-r1 [work]   (work: the copies run.py --copy wrote to)

Shows the Intel metadata's generation and dirty state, assembles the volume, waits for any
resync, runs md's check (mismatch_cnt 0: the copies agree), checks both exFAT partitions,
and lists the files with their CRC-32s.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vm  # noqa: E402

BASE = vm.BASE


def main():
    name = sys.argv[1]
    where = BASE + ("/work" if sys.argv[2:] == ["work"] else "/img")
    info = json.load(open(BASE + "/img/arrays.json"))[name]
    disks = [(d["iface"], "%s/%s" % (where, d["image"]), d["serial"]) for d in info]
    m = vm.start(disks)
    m.run("export IMSM_NO_PLATFORM=1")
    first = m.run("lsblk -dno NAME,SERIAL | awk '$2==\"%s\" {print \"/dev/\" $1}'" % info[0]["serial"])
    print(m.run("mdadm -E %s | grep -E 'Generation|Checksum|Dirty State|Map State|Migrate'" % first, ok=False), flush=True)
    print(m.run("mdadm -As; sleep 3; cat /proc/mdstat", ok=False), flush=True)
    vol = m.run("ls /dev/md/ | grep -v imsm | head -1").strip()
    print("volume:", vol, flush=True)
    m.run("V=$(readlink -f /dev/md/%s)" % vol)
    print(m.run("while grep -qE 'resync|recover' /proc/mdstat; do sleep 2; done; cat /proc/mdstat", timeout=900, ok=False), flush=True)
    print(m.run("B=$(basename $V); echo check > /sys/block/$B/md/sync_action; sleep 2; "
                "while grep -q check /proc/mdstat; do sleep 2; done; echo mismatch_cnt=$(cat /sys/block/$B/md/mismatch_cnt)", timeout=900, ok=False), flush=True)
    print(m.run("sgdisk -p $V | tail -4", ok=False), flush=True)
    print(m.run("fsck.exfat -n ${V}p1; fsck.exfat -n ${V}p2", ok=False), flush=True)
    print(m.run("mount -o ro ${V}p2 /mnt && ls -la /mnt && echo CRC=$(gzip -c '/mnt/RAID test.bin' | tail -c 8 | od -An -tx4 -N4 | tr -d ' '); umount /mnt", ok=False), flush=True)
    print(m.run("mount -o ro ${V}p1 /mnt && (cd /mnt && find . -type f | sort | while read -r f; do echo \"FILE|${f#.}|$(stat -c %s \"$f\")|$(gzip -c \"$f\" | tail -c 8 | od -An -tx4 -N4 | tr -d ' ')\"; done); umount /mnt", ok=False), flush=True)
    m.run("mdadm -S --scan", ok=False)
    print(m.run("mdadm -E %s | grep -E 'Generation|Dirty State'" % first, ok=False), flush=True)
    m.stop()


if __name__ == "__main__":
    main()
