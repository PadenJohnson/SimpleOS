"""Make RAID test disks with Linux's mdadm in the VM: Intel Rapid Storage (IMSM) volumes on
SATA and NVMe disks, and Linux md arrays. Each array gets a file system with files of
known CRC-32s, written to img/<array>.manifest ("FILE|path|size|crc" lines).

    python3 tools/raidtest/mkarrays.py imsm|md [array ...]

The disks go in RAIDTEST_DIR/img (img/arrays.json says which serial number and kind of
connection each has); tools/raidtest/run.py boots Solon with them.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vm  # noqa: E402

IMG = vm.BASE + "/img"
MB = 1024 * 1024

# name: (kind, [(interface, serial, MiB)], shell that makes the array and its file system)
# In the shell: $D0, $D1... are the disks; mkfiles DIR and manifest DIR are defined below.
ARRAYS = {
    "imsm-r1": ("imsm", [("sata", "RST1-DISK-A0001", 192), ("sata", "ABCDEFGHIJKLMNOPQRST", 192)], """
mdadm -C /dev/md/imsm_r1 -e imsm -n 2 $D0 $D1 -R
mdadm -C /dev/md/Mirror -l 1 -n 2 /dev/md/imsm_r1 -R
waitsync
V=$(readlink -f /dev/md/Mirror)
sgdisk -n1:0:+80M -t1:0700 -c1:RAID1DATA $V; partprobe $V; sleep 1
mkfs.exfat -L RAID1DATA ${V}p1 >/dev/null
mount ${V}p1 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/Mirror; mdadm -S /dev/md/imsm_r1
"""),
    "imsm-r0": ("imsm", [("sata", "RST0-DISK-B0001", 192), ("sata", "RST0-DISK-B0002", 192)], """
mdadm -C /dev/md/imsm_r0 -e imsm -n 2 $D0 $D1 -R
mdadm -C /dev/md/Stripe -l 0 -n 2 -c 64 /dev/md/imsm_r0 -R
V=$(readlink -f /dev/md/Stripe)
sgdisk -n1:0:0 -t1:0700 $V; partprobe $V; sleep 1
mkfs.ntfs -Q -L RAID0NTFS ${V}p1 >/dev/null
mount -t ntfs-3g ${V}p1 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/Stripe; mdadm -S /dev/md/imsm_r0
"""),
    "imsm-r5": ("imsm", [("sata", "RST5-DISK-C0001", 192), ("sata", "RST5-DISK-C0002", 192), ("sata", "RST5-DISK-C0003", 192)], """
mdadm -C /dev/md/imsm_r5 -e imsm -n 3 $D0 $D1 $D2 -R
mdadm -C /dev/md/Parity -l 5 -n 3 -c 64 /dev/md/imsm_r5 -R
waitsync
V=$(readlink -f /dev/md/Parity)
sgdisk -n1:0:0 -t1:0700 $V; partprobe $V; sleep 1
mkfs.exfat -L RAID5DATA ${V}p1 >/dev/null
mount ${V}p1 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/Parity; mdadm -S /dev/md/imsm_r5
"""),
    "imsm-r10": ("imsm", [("sata", "RST10-DISK-D0001", 192), ("sata", "RST10-DISK-D0002", 192), ("sata", "RST10-DISK-D0003", 192), ("sata", "RST10-DISK-D0004", 192)], """
mdadm -C /dev/md/imsm_r10 -e imsm -n 4 $D0 $D1 $D2 $D3 -R
mdadm -C /dev/md/Ten -l 10 -n 4 -c 64 /dev/md/imsm_r10 -R
waitsync
V=$(readlink -f /dev/md/Ten)
sgdisk -n1:0:0 -t1:0700 $V; partprobe $V; sleep 1
mkfs.exfat -L RAID10DATA ${V}p1 >/dev/null
mount ${V}p1 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/Ten; mdadm -S /dev/md/imsm_r10
"""),
    "imsm-matrix": ("imsm", [("sata", "RSTM-DISK-E0001", 192), ("sata", "RSTM-DISK-E0002", 192)], """
mdadm -C /dev/md/imsm_m -e imsm -n 2 $D0 $D1 -R
mdadm -C /dev/md/Fast -l 0 -n 2 -c 128 -z 60M /dev/md/imsm_m -R
mdadm -C /dev/md/Safe -l 1 -n 2 /dev/md/imsm_m -R
waitsync
for v in Fast Safe; do
  V=$(readlink -f /dev/md/$v)
  sgdisk -n1:0:0 -t1:0700 $V; partprobe $V; sleep 1
  mkfs.exfat -L MATRIX$v ${V}p1 >/dev/null
  mount ${V}p1 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
done
mdadm -S /dev/md/Fast; mdadm -S /dev/md/Safe; mdadm -S /dev/md/imsm_m
"""),
    "imsm-nvme": ("imsm", [("nvme", "NVME-RAID-F0001", 192), ("nvme", "NVME-RAID-F0002", 192)], """
mdadm -C /dev/md/imsm_n -e imsm -n 2 $D0 $D1 -R
mdadm -C /dev/md/NvMirror -l 1 -n 2 /dev/md/imsm_n -R
waitsync
V=$(readlink -f /dev/md/NvMirror)
sgdisk -n1:0:0 -t1:0700 $V; partprobe $V; sleep 1
mkfs.exfat -L NVMEDATA ${V}p1 >/dev/null
mount ${V}p1 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/NvMirror; mdadm -S /dev/md/imsm_n
"""),
    "md-r1": ("md", [("virtio", "MDR1-A", 192), ("virtio", "MDR1-B", 192)], """
for d in $D0 $D1; do sgdisk -n1:0:0 -t1:fd00 $d; done; partprobe; sleep 1
mdadm -C /dev/md/Family -l 1 -n 2 -e 1.2 --name=Family ${D0}1 ${D1}1 -R
waitsync
mkfs.exfat -L FAMILY /dev/md/Family >/dev/null
mount /dev/md/Family /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/Family
"""),
    "md-r5": ("md", [("virtio", "MDR5-A", 192), ("virtio", "MDR5-B", 192), ("virtio", "MDR5-C", 192)], """
mdadm -C /dev/md/Photos5 -l 5 -n 3 -c 64 -e 1.2 --name=Photos5 $D0 $D1 $D2 -R
waitsync
mkfs.exfat -L PHOTOS5 /dev/md/Photos5 >/dev/null
mount /dev/md/Photos5 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/Photos5
"""),
    "md-r6": ("md", [("virtio", "MDR6-A", 192), ("virtio", "MDR6-B", 192), ("virtio", "MDR6-C", 192), ("virtio", "MDR6-D", 192)], """
mdadm -C /dev/md/Six -l 6 -n 4 -c 64 -e 1.2 --name=Six $D0 $D1 $D2 $D3 -R
waitsync
mkfs.exfat -L SIX /dev/md/Six >/dev/null
mount /dev/md/Six /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/Six
"""),
    "md-r10": ("md", [("virtio", "MDR10-A", 192), ("virtio", "MDR10-B", 192), ("virtio", "MDR10-C", 192), ("virtio", "MDR10-D", 192)], """
mdadm -C /dev/md/TenL -l 10 -n 4 -c 64 -e 1.2 --name=TenL $D0 $D1 $D2 $D3 -R
waitsync
mkfs.exfat -L TENL /dev/md/TenL >/dev/null
mount /dev/md/TenL /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/TenL
"""),
    "md-r5-090": ("md", [("virtio", "MDR5O-A", 192), ("virtio", "MDR5O-B", 192), ("virtio", "MDR5O-C", 192)], """
mdadm -C /dev/md/old5 -l 5 -n 3 -c 32 -e 0.90 $D0 $D1 $D2 -R
waitsync
mkfs.vfat -F 32 -n MDOLD5 /dev/md/old5 >/dev/null
mount /dev/md/old5 /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/old5
"""),
    "md-r0": ("md", [("virtio", "MDR0-A", 192), ("virtio", "MDR0-B", 192)], """
mdadm -C /dev/md/zero -l 0 -n 2 -c 32 -e 1.2 --name=Zero $D0 $D1 -R
mkfs.exfat -L MDZERO /dev/md/zero >/dev/null
mount /dev/md/zero /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/zero
"""),
    "md-r1-10": ("md", [("virtio", "MDR1E-A", 192), ("virtio", "MDR1E-B", 192)], """
mdadm -C /dev/md/endsb -l 1 -n 2 -e 1.0 --name=EndMirror $D0 $D1 -R
waitsync
mkfs.ntfs -Q -L ENDMIRROR /dev/md/endsb >/dev/null
mount -t ntfs-3g /dev/md/endsb /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/endsb
"""),
    "md-linear": ("md", [("virtio", "MDLIN-A", 128), ("virtio", "MDLIN-B", 192)], """
mdadm -C /dev/md/joined -l linear -n 2 -e 1.2 --name=Joined $D0 $D1 -R
mkfs.exfat -L JOINED /dev/md/joined >/dev/null
mount /dev/md/joined /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/joined
"""),
    "md-r5la": ("md", [("virtio", "MDR5L-A", 192), ("virtio", "MDR5L-B", 192), ("virtio", "MDR5L-C", 192)], """
mdadm -C /dev/md/leftasym -l 5 -n 3 -c 128 --layout=left-asymmetric -e 1.2 --name=LeftAsym $D0 $D1 $D2 -R
waitsync
mkfs.exfat -L LEFTASYM /dev/md/leftasym >/dev/null
mount /dev/md/leftasym /mnt && mkfiles /mnt && manifest /mnt && umount /mnt
mdadm -S /dev/md/leftasym
"""),
}

SETUP = r"""
export IMSM_NO_PLATFORM=1
waitsync() { sleep 2; while grep -qE 'resync|recovery' /proc/mdstat; do sleep 2; done; }
mkfiles() {
  mkdir -p "$1/Photos/Holiday 2024" "$1/Documents"
  head -c 1000 /dev/urandom > "$1/Documents/note.txt"
  head -c 70000 /dev/urandom > "$1/Documents/letter.doc"
  head -c 1500000 /dev/urandom > "$1/Photos/Holiday 2024/beach.jpg"
  head -c 5242880 /dev/urandom > "$1/Photos/Holiday 2024/video.mp4"
  head -c 333333 /dev/urandom > "$1/odd size.bin"
  sync
}
manifest() {
  (cd "$1" && find . -type f | sort | while read -r f; do
    echo "FILE|${f#.}|$(stat -c %s "$f")|$(gzip -c "$f" | tail -c 8 | od -An -tx4 -N4 | tr -d ' ')"
  done)
}
"""


def main():
    kind = sys.argv[1]
    names = sys.argv[2:] or [n for n, a in ARRAYS.items() if a[0] == kind]
    os.makedirs(IMG, exist_ok=True)
    disks = []
    for n in names:
        for k, (iface, serial, mib) in enumerate(ARRAYS[n][1]):
            path = "%s/%s-%d.img" % (IMG, n, k)
            with open(path, "wb") as f:
                f.truncate(mib * MB)
            disks.append((iface, path, serial))
    m = vm.start(disks)
    m.run(SETUP.strip().replace("\n", "\n"))
    print(m.run("lsblk -dno NAME,SERIAL,SIZE"), flush=True)
    info = {}
    for n in names:
        _, ds, script = ARRAYS[n]
        env = []
        for k, (iface, serial, mib) in enumerate(ds):
            dev = m.run("lsblk -dno NAME,SERIAL | awk '$2==\"%s\" {print \"/dev/\" $1}'" % serial).strip()
            assert dev.startswith("/dev/"), (serial, dev)
            env.append("D%d=%s" % (k, dev))
        print("== %s: %s" % (n, " ".join(env)), flush=True)
        m.run(" ".join(env))
        out, block = [], []
        for line in script.strip().split("\n"):
            if block or (line.startswith("for ") and "; done" not in line):
                block.append(line)
                if line.strip() == "done":
                    out.append(m.run("\n".join(block), timeout=1800))
                    block = []
                continue
            out.append(m.run(line, timeout=1800))
        text = "\n".join(out)
        files = [l for l in text.split("\n") if l.startswith("FILE|")]
        with open("%s/%s.manifest" % (IMG, n), "w") as f:
            f.write("\n".join(files) + "\n")
        print("%s: %d files" % (n, len(files)), flush=True)
        info[n] = [{"iface": i, "serial": s, "image": "%s-%d.img" % (n, k)} for k, (i, s, _) in enumerate(ds)]
        print(m.run("cat /proc/mdstat; mdadm -E %s | head -40" % env[0].split("=")[1], ok=False), flush=True)
    old = {}
    if os.path.exists(IMG + "/arrays.json"):
        old = json.load(open(IMG + "/arrays.json"))
    old.update(info)
    json.dump(old, open(IMG + "/arrays.json", "w"), indent=1)
    m.stop()


if __name__ == "__main__":
    main()
