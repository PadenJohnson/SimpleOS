#!/usr/bin/env bash
# Update a plugged-in Solon USB stick to the newly built Solon, keeping everything else on it.
# Run by the pre-push hook (.githooks/pre-push) after the image is built, boot-tested and
# published; also by hand: tools/update-stick.sh   (Linux, needs udisksctl)
#
# A PC stick gets the PC's Solon (dist/solon-usb), a Raspberry Pi stick the 64-bit ARM one
# (dist/solon-pi-usb, from tools/make-usb.sh --pi): which one the stick has now decides.
#
# A Solon stick has two partitions: SOLONBOOT (FAT32: the boot loader and the kernel, plus the
# log and diagnostics Solon saves there with F12 then S) and SOLON (the user's photos, music,
# documents and settings). Only boot/kernel on SOLONBOOT is replaced: copied in as kernel.new,
# checked byte for byte, then renamed over the old one, so a pulled stick never ends up with
# half a kernel. (An older stick's 64 MiB SOLONBOOT may not have room for both: then the new
# kernel is written over the old one, checked, and written again if it doesn't match.)
# Nothing else on SOLONBOOT is touched, and SOLON is never written. The log the stick carries is copied out first (to
# $SOLON_STICK_LOGS, default ~/.cache/solon-stick-logs) so the last test run isn't lost.
# Both partitions are unmounted at the end, so the stick can be pulled out straight away.
set -uo pipefail
cd "$(dirname "$0")/.."

logs=${SOLON_STICK_LOGS:-$HOME/.cache/solon-stick-logs}
say() { echo "update-stick: $*"; }

command -v udisksctl >/dev/null || { say "udisksctl not found; stick not updated"; exit 0; }
boot=$(readlink -f /dev/disk/by-label/SOLONBOOT 2>/dev/null)
if [ -z "$boot" ] || [ ! -b "$boot" ]; then
  say "no Solon stick plugged in; nothing to update"
  exit 0
fi
disk=/dev/$(lsblk -no PKNAME "$boot" 2>/dev/null | head -1)
user_part=$(readlink -f /dev/disk/by-label/SOLON 2>/dev/null)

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
if [ ! -f "$mnt/boot/kernel" ] || [ ! -f "$mnt/boot/limine.conf" ]; then
  say "$boot is labelled SOLONBOOT but has no boot/kernel and boot/limine.conf; left alone"
  unmount_all
  exit 1
fi

# A PC's stick or a Raspberry Pi's: the kernel's processor (ELF machine 0xB7: 64-bit ARM).
if [ "$(od -An -tx1 -j18 -N1 "$mnt/boot/kernel" | tr -d ' ')" = b7 ]; then
  kernel=dist/solon-pi-usb/boot/kernel build=dist/BUILD-pi kind="Raspberry Pi" make="tools/make-usb.sh --pi"
else
  kernel=dist/solon-usb/boot/kernel build=dist/BUILD kind=PC make=tools/make-usb.sh
fi
if [ ! -f "$kernel" ]; then
  say "this is a $kind stick, but there's no $kernel (run $make first)"
  unmount_all
  exit 1
fi

# Keep the stick's last log (and the diagnostics saved with it) if it's one we haven't kept.
if [ -f "$mnt/SOLONLOG.TXT" ]; then
  mkdir -p "$logs"
  last=$(ls -1dt "$logs"/*/ 2>/dev/null | head -1) # the newest kept
  if [ -z "$last" ] || ! cmp -s "$mnt/SOLONLOG.TXT" "$last/SOLONLOG.TXT"; then
    dest="$logs/$(date +%Y-%m-%d_%H%M%S)"
    mkdir -p "$dest"
    cp "$mnt"/SOLONLOG.TXT "$dest"/ 2>/dev/null
    for f in "$mnt"/NV*.BIN "$mnt"/NV*.ROM "$mnt"/FWEDID.BIN; do [ -f "$f" ] && cp "$f" "$dest"/; done
    say "the stick's log was copied to $dest"
  fi
fi

if cmp -s "$kernel" "$mnt/boot/kernel"; then
  say "the stick ($disk) already has this Solon"
  unmount_all
  exit 0
fi
need=$(stat -c %s "$kernel")
rm -f "$mnt/boot/kernel.new"
free=$(( $(stat -f -c '%a * %S' "$mnt" ) ))
old=$(stat -c %s "$mnt/boot/kernel" 2>/dev/null || echo 0)
if [ "$free" -lt "$need" ]; then
  if [ $((free + old)) -lt "$need" ]; then
    say "not enough room on SOLONBOOT for the new kernel ($((need / 1048576)) MB needed, $(((free + old) / 1048576)) MB free with the old one gone); stick not updated"
    unmount_all
    exit 1
  fi
  # No room for both: over the old one (a stick pulled out right now would need this run again).
  say "SOLONBOOT has no room for two kernels ($((free / 1048576)) MB free); writing over the old one"
  for try in 1 2; do
    cp "$kernel" "$mnt/boot/kernel" && sync
    if [ "$(sha256sum < "$kernel")" = "$(sha256sum < "$mnt/boot/kernel")" ]; then
      say "the $kind stick ($disk) now has Solon $(cat "$build" 2>/dev/null | cut -c1-7)"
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
say "the $kind stick ($disk) now has Solon $(cat "$build" 2>/dev/null | cut -c1-7)"
unmount_all
exit 0
