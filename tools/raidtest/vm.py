"""A small Debian arm64 virtual machine with Linux's mdadm, for making RAID test disks the way
Linux (and through it, Intel's Rapid Storage format) makes them.

    python3 tools/raidtest/vm.py setup     download Debian's cloud image and install mdadm (once)

    import vm; m = vm.start([("sata", "/path/d0.img", "SERIAL0"), ("nvme", "...", "NV0")])
    m.run("mdadm --version"); m.stop()

Needs Python's pexpect, qemu-system-aarch64 (or QEMU_AARCH64) and its UEFI firmware (AAVMF;
or AAVMF_CODE). Fast with KVM on a 64-bit ARM computer (a Raspberry Pi 4 or 5), slow elsewhere.
Files go in RAIDTEST_DIR (default ~/.cache/solon-raid).
"""
import glob
import os
import platform
import re
import shutil
import subprocess
import sys

import pexpect

BASE = os.environ.get("RAIDTEST_DIR", os.path.expanduser("~/.cache/solon-raid"))
VM = BASE + "/vm"
IMAGE_URL = "https://cloud.debian.org/images/cloud/bookworm/latest/debian-12-nocloud-arm64.qcow2"
Q = os.environ.get("QEMU_AARCH64") or shutil.which("qemu-system-aarch64") or "qemu-system-aarch64"
PROMPT = "RAIDVM# "


def firmware():
    if os.environ.get("AAVMF_CODE"):
        return os.environ["AAVMF_CODE"]
    prefix = os.path.dirname(os.path.dirname(os.path.realpath(Q)))
    for p in ["/usr/share/AAVMF/AAVMF_CODE.fd", "/usr/share/qemu-efi-aarch64/QEMU_EFI.fd", prefix + "/share/qemu-efi-aarch64/QEMU_EFI.fd"] + glob.glob(prefix + "/share/qemu/edk2-aarch64-code.fd"):
        if os.path.exists(p):
            return p
    sys.exit("no 64-bit ARM UEFI firmware found: install qemu-efi-aarch64, or set AAVMF_CODE")


class Vm:
    def __init__(self, p):
        self.p = p

    def run(self, cmd, timeout=900, ok=True):
        self.p.sendline(cmd + '; echo "RC=$?"')
        self.p.expect(r"RC=(\d+)\r*\n(?:\[ *\d+\.\d+\][^\n]*\n)*(?:\x1b\[\?2004[hl])?" + re.escape(PROMPT), timeout=timeout)
        out = self.p.before
        rc = int(self.p.match.group(1))
        # Drop the echoed command line.
        lines = out.replace("\r", "").split("\n")
        text = "\n".join(lines[1:]).rstrip()
        if ok and rc != 0:
            raise RuntimeError("command failed (%d): %s\n%s" % (rc, cmd, text))
        return text

    def stop(self):
        self.p.sendline("sync; poweroff")
        try:
            self.p.expect(pexpect.EOF, timeout=120)
        except pexpect.TIMEOUT:
            self.p.terminate(force=True)


def start(disks=(), net=False, mem=1024):
    kvm = platform.machine() in ("aarch64", "arm64") and os.access("/dev/kvm", os.W_OK)
    accel = ["-cpu", "host", "-accel", "kvm"] if kvm else ["-cpu", "max", "-accel", "tcg"]
    args = ["-M", "virt"] + accel + ["-m", str(mem), "-smp", "2", "-bios", firmware(), "-nographic",
            "-drive", "file=%s/debian-12-nocloud-arm64.qcow2,if=virtio,format=qcow2" % VM]
    if net:
        args += ["-netdev", "user,id=n", "-device", "virtio-net-pci,netdev=n"]
    else:
        args += ["-nic", "none"]
    sata = 0
    for i, (kind, path, serial) in enumerate(disks):
        args += ["-drive", "if=none,id=d%d,file=%s,format=raw" % (i, path)]
        if kind == "sata":
            ctl = sata // 6
            if sata % 6 == 0:
                args += ["-device", "ich9-ahci,id=ahci%d" % ctl]
            args += ["-device", "ide-hd,drive=d%d,bus=ahci%d.%d,serial=%s" % (i, ctl, sata % 6, serial)]
            sata += 1
        elif kind == "virtio":
            args += ["-device", "virtio-blk-pci,drive=d%d,serial=%s" % (i, serial)]
        else:
            args += ["-device", "nvme,drive=d%d,serial=%s" % (i, serial)]
    log = open(VM + "/console.log", "a", buffering=1)
    p = pexpect.spawn(Q, args, encoding="utf-8", timeout=600, logfile=log, dimensions=(50, 220))
    p.expect("login:", timeout=600)
    p.sendline("root")
    p.expect(r"[#$] ", timeout=60)
    p.sendline("dmesg -n 1; bind 'set enable-bracketed-paste off'; export PS1='%s'; stty cols 220; export TERM=dumb" % PROMPT)
    p.expect(re.escape(PROMPT))
    return Vm(p)


if __name__ == "__main__":
    if sys.argv[1:] == ["setup"]:
        os.makedirs(VM, exist_ok=True)
        img = VM + "/debian-12-nocloud-arm64.qcow2"
        if not os.path.exists(img):
            subprocess.run(["curl", "-fL", "-o", img + ".part", IMAGE_URL], check=True)
            os.rename(img + ".part", img)
        m = start(net=True)
        print(m.run("uname -a"), flush=True)
        print(m.run("DEBIAN_FRONTEND=noninteractive apt-get update -q", timeout=1800))
        print(m.run("DEBIAN_FRONTEND=noninteractive apt-get install -y -q mdadm exfatprogs ntfs-3g dosfstools gdisk parted sg3-utils nvme-cli", timeout=3600)[-2000:])
        print(m.run("mdadm --version"))
        m.stop()
