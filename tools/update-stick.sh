#!/usr/bin/env bash
# Update a plugged-in Theos USB stick to the newly built Theos, keeping everything else on it.
# Run by the pre-push hook (.githooks/pre-push) after the image is built, boot-tested and
# published; also by hand: tools/update-stick.sh   (Linux, needs udisksctl)
#
# A PC stick gets the PC's Theos (dist/theos-usb), a Raspberry Pi stick the 64-bit ARM one
# (dist/theos-pi-usb, from tools/make-usb.sh --pi): which one the stick has now decides.
#
# A Theos stick has two partitions: THEOSBOOT (FAT32: the boot loader and the kernel, plus the
# log and diagnostics Theos saves there with F12 then S) and THEOS (the user's photos, music,
# documents and settings). Only boot/kernel on THEOSBOOT is replaced: copied in as kernel.new,
# checked byte for byte, then renamed over the old one, so a pulled stick never ends up with
# half a kernel. (An older stick's 64 MiB THEOSBOOT may not have room for both: then the new
# kernel is written over the old one, checked, and written again if it doesn't match.)
# Nothing else on THEOSBOOT is touched, and THEOS is never written. The log the stick carries is copied out first (to
# $THEOS_STICK_LOGS, default ~/.cache/theos-stick-logs) so the last test run isn't lost.
# Both partitions are unmounted at the end, so the stick can be pulled out straight away.
# A stick made before Theos was renamed (2026-12-11) has SOLONBOOT and SOLON instead, and its
# log may be SOLONLOG.TXT; it's updated the same way, and its labels are left as they are.
set -uo pipefail
cd "$(dirname "$0")/.."

logs=${THEOS_STICK_LOGS:-$HOME/.cache/theos-stick-logs}
say() { echo "update-stick: $*"; }

command -v udisksctl >/dev/null || { say "udisksctl not found; stick not updated"; exit 0; }
for name in THEOS SOLON; do
  boot=$(readlink -f /dev/disk/by-label/${name}BOOT 2>/dev/null)
  [ -n "$boot" ] && [ -b "$boot" ] && break
done
if [ -z "$boot" ] || [ ! -b "$boot" ]; then
  say "no Theos stick plugged in; nothing to update"
  exit 0
fi
bootlabel=${name}BOOT
disk=/dev/$(lsblk -no PKNAME "$boot" 2>/dev/null | head -1)
user_part=$(readlink -f /dev/disk/by-label/$name 2>/dev/null)

unmount_all() {
  for p in "$boot" "$user_part"; do
    [ -n "$p" ] && [ -b "$p" ] && findmnt -rn -S "$p" >/dev/null && udisksctl unmount -b "$p" >/dev/null 2>&1
  done
  if findmnt -rn -S "$boot" >/dev/null || { [ -n "$user_part" ] && findmnt -rn -S "$user_part" >/dev/null; }; then
    say "couldn't unmount the stick; eject it before pulling it out"
  else
    say "the stick is unmounted and can be pulled out"
  fi
}

# Mount the boot partition (or use it where the desktop already mounted it).
mnt=$(findmnt -rn -o TARGET -S "$boot" | head -1)
if [ -z "$mnt" ]; then
  udisksctl mount -b "$boot" >/dev/null || { say "couldn't mount $boot"; exit 1; }
  mnt=$(findmnt -rn -o TARGET -S "$boot" | head -1)
fi
# (boot/theos.conf: Theos's own boot loader; boot/limine.conf: a stick made before it, which
# Limine starts. Either starts the new kernel.)
if [ ! -f "$mnt/boot/kernel" ] || { [ ! -f "$mnt/boot/theos.conf" ] && [ ! -f "$mnt/boot/limine.conf" ]; }; then
  say "$boot is labelled $bootlabel but has no boot/kernel and boot/theos.conf; left alone"
  unmount_all
  exit 1
fi

# A PC's stick or a Raspberry Pi's: the kernel's processor (ELF machine 0xB7: 64-bit ARM).
if [ "$(od -An -tx1 -j18 -N1 "$mnt/boot/kernel" | tr -d ' ')" = b7 ]; then
  kernel=dist/theos-pi-usb/boot/kernel build=dist/BUILD-pi kind="Raspberry Pi" make="tools/make-usb.sh --pi"
else
  kernel=dist/theos-usb/boot/kernel build=dist/BUILD kind=PC make=tools/make-usb.sh
fi
if [ ! -f "$kernel" ]; then
  say "this is a $kind stick, but there's no $kernel (run $make first)"
  unmount_all
  exit 1
fi

# Keep the stick's last log (and the diagnostics saved with it) if it's one we haven't kept.
# (Both logs together, where an older one from before the rename is still there.)
here=()
for n in THEOSLOG.TXT SOLONLOG.TXT; do [ -f "$mnt/$n" ] && here+=("$n"); done
if [ ${#here[@]} -gt 0 ]; then
  mkdir -p "$logs"
  last=$(ls -1dt "$logs"/*/ 2>/dev/null | head -1) # the newest kept
  new=0
  for n in "${here[@]}"; do
    if [ -z "$last" ] || ! cmp -s "$mnt/$n" "$last/$n"; then new=1; fi
  done
  if [ $new = 1 ]; then
    dest="$logs/$(date +%Y-%m-%d_%H%M%S)"
    mkdir -p "$dest"
    for n in "${here[@]}"; do cp "$mnt/$n" "$dest"/ 2>/dev/null; done
    for f in "$mnt"/NV*.BIN "$mnt"/NV*.ROM "$mnt"/FWEDID.BIN; do [ -f "$f" ] && cp "$f" "$dest"/; done
    say "the stick's log was copied to $dest"
  fi
fi

if cmp -s "$kernel" "$mnt/boot/kernel"; then
  say "the stick ($disk) already has this Theos"
  unmount_all
  exit 0
fi
need=$(stat -c %s "$kernel")
rm -f "$mnt/boot/kernel.new"
free=$(( $(stat -f -c '%a * %S' "$mnt" ) ))
old=$(stat -c %s "$mnt/boot/kernel" 2>/dev/null || echo 0)
if [ "$free" -lt "$need" ]; then
  if [ $((free + old)) -lt "$need" ]; then
    say "not enough room on $bootlabel for the new kernel ($((need / 1048576)) MB needed, $(((free + old) / 1048576)) MB free with the old one gone); stick not updated"
    unmount_all
    exit 1
  fi
  # No room for both: over the old one (a stick pulled out right now would need this run again).
  say "$bootlabel has no room for two kernels ($((free / 1048576)) MB free); writing over the old one"
  for try in 1 2; do
    cp "$kernel" "$mnt/boot/kernel" && sync
    if [ "$(sha256sum < "$kernel")" = "$(sha256sum < "$mnt/boot/kernel")" ]; then
      say "the $kind stick ($disk) now has Theos $(cat "$build" 2>/dev/null | cut -c1-7)"
      unmount_all
      exit 0
    fi
    say "the copy on the stick didn't match (try $try)"
  done
  say "the stick's kernel is damaged: run tools/update-stick.sh again before booting from it"
  unmount_all
  exit 1
fi
cp "$kernel" "$mnt/boot/kernel.new" && sync
if [ "$(sha256sum < "$kernel")" != "$(sha256sum < "$mnt/boot/kernel.new")" ]; then
  rm -f "$mnt/boot/kernel.new"
  say "the copy on the stick didn't match; the old kernel is still there"
  unmount_all
  exit 1
fi
mv "$mnt/boot/kernel.new" "$mnt/boot/kernel" && sync
say "the $kind stick ($disk) now has Theos $(cat "$build" 2>/dev/null | cut -c1-7)"
unmount_all
exit 0
