#!/usr/bin/env bash
# Build Theos for a real PC (bash version of make-usb.ps1; keep the two in step), or for a
# Raspberry Pi 4.
#
#   tools/make-usb.sh
#       -> dist/theos-usb/   files to copy onto a FAT32 USB stick (UEFI PCs)
#       -> dist/theos.img    disk image for Rufus / balenaEtcher (UEFI and old BIOS PCs)
#   tools/make-usb.sh --pi
#       -> dist/theos-pi-usb/  the same for a Raspberry Pi 4 (or Pi 400): the 64-bit ARM build,
#                              with the Pi's UEFI firmware (tools/get-pi-firmware.sh)
#       -> dist/theos-pi.img   disk image for a USB stick (or an SD card)
#
# Needs only Rust (the boot loader is Theos's own, in loader/).
set -euo pipefail
cd "$(dirname "$0")/.."
pi=0
[ "${1:-}" = --pi ] && pi=1

quiet() {   # run a build; show its output only if it fails
  local out
  if ! out=$("$@" 2>&1); then printf '%s\n' "$out" >&2; echo "failed: $*" >&2; exit 1; fi
}

# The demo songs and books, as on the PC's and the Pi's sticks ($1: the stick's folder).
demo_files() {
  # The demo songs for the Music app (public-domain recordings; needs curl and FFmpeg).
  if command -v ffmpeg >/dev/null && command -v curl >/dev/null; then
    quiet tools/make-demo-music.sh "$1/music"
  else
    echo "   (demo songs left out: tools/make-demo-music.sh needs curl and FFmpeg)"
  fi
  # The demo books for the Books app (public-domain picture books and classics, most with
  # their pictures, from Project Gutenberg and Standard Ebooks).
  if command -v curl >/dev/null && quiet tools/get-demo-books.sh; then
    mkdir -p "$1/books"
    cp "$HOME/.cache/theos-books-illustrated/"*.epub "$HOME/.cache/theos-books-illustrated/CREDITS.txt" "$1/books/"
  else
    echo "   (demo books left out: tools/get-demo-books.sh needs curl, once)"
  fi
  # The natural voice for reading aloud (Piper's Kathleen, CC0 data; needs curl and python3).
  if command -v curl >/dev/null && command -v python3 >/dev/null && quiet tools/get-voice.sh; then
    mkdir -p "$1/voices"
    v=${THEOS_VOICES:-$HOME/.cache/theos-voices}
    cp "$v/"*.onnx "$v/"*.onnx.json "$v/CREDITS.txt" "$1/voices/"
  else
    echo "   (natural voice left out: tools/get-voice.sh needs curl and python3, once)"
  fi
  # Bluetooth adapters' firmware (Intel's and Realtek's need it first; from linux-firmware).
  if command -v curl >/dev/null && quiet tools/get-bt-firmware.sh; then
    cp -r "${THEOS_FIRMWARE:-$HOME/.cache/theos-firmware}" "$1/firmware"
  else
    echo "   (Bluetooth firmware left out: tools/get-bt-firmware.sh needs curl, once)"
  fi
}

# The Family Pack (public-domain photos, films, songs and picture books, made once by
# tools/make-family-pack.py into ~/.cache/theos-family/pack) in the stick's "family" folder,
# laid out as Theos storage is: Theos copies it into storage the first time it has some
# (src/family.rs), so it comes with every new Theos ($1: the stick's folder).
family_files() {
  local pack=${THEOS_FAMILY:-$HOME/.cache/theos-family/pack}
  if [ ! -d "$pack/Photos" ] && command -v python3 >/dev/null && command -v ffmpeg >/dev/null; then
    quiet python3 tools/make-family-pack.py --no-zip
  fi
  if [ -d "$pack/Photos" ]; then
    mkdir -p "$1/family/Photos/Family Pack"
    cp -r "$pack/Photos/." "$1/family/Photos/Family Pack/"
    cp -r "$pack/Videos" "$pack/Music" "$pack/Books" "$1/family/"
  else
    echo "   (the Family Pack left out: tools/make-family-pack.py needs python3, FFmpeg and the internet, once)"
  fi
}

# The boot partition's size in MiB for the folder $1: what's in it and 128 MiB more (a new
# kernel is written beside the old one when Theos updates itself), in 64 MiB steps, 192 at
# least.
boot_mib() {
  local used; used=$(du -sm "$1" | cut -f1)
  local mib=$(( (used + 128 + 63) / 64 * 64 ))
  [ $mib -lt 192 ] && mib=192
  echo $mib
}

# tools/ would otherwise inherit the kernel's bare-metal target from .cargo/config.toml.
host=$(cd tools/mkimg && rustc -vV | sed -n 's/^host: //p')
mkimg=tools/mkimg/target/$host/release/mkimg

# The kernel goes on the stick without its symbol table (1.6 MB that nothing on the stick
# reads, which matters on older sticks' 64 MiB boot partition). The build's own copy keeps it,
# so `mkimg sym` can still name the functions behind a crash screen's addresses. Then it's
# signed: with Secure Boot on, Theos's boot loader starts only kernels signed with the key it
# carries (made the first time in ~/.config/theos/kernel-signing.key; see secureboot/README.md).
put_kernel() { quiet "$mkimg" strip "$1" "$2.unsigned"; "$mkimg" sign-kernel "$2.unsigned" "$2"; rm "$2.unsigned"; }

# Theos's own boot loader (loader/, its own workspace) for UEFI target $1, carrying the key
# kernels are signed with, at $2.
put_loader() {
  (cd loader && quiet cargo build --release --target "$1")
  "$mkimg" sign-loader "loader/target/$1/release/theosboot.efi" "$2"
}

# For old BIOS PCs: its two stages, put into the disk image $1 (the first in the MBR, the
# second before the boot partition).
bios_install() {
  (cd loader && quiet cargo build --release --target i686-theos-bios.json --features bios --bin theosboot-bios --bin theosboot-mbr)
  "$mkimg" bios-install "$1" loader/target/i686-theos-bios/release/theosboot-mbr loader/target/i686-theos-bios/release/theosboot-bios
}

if [ $pi = 1 ]; then
  echo "1/4 Building the kernel for 64-bit ARM (release)..."
  CARGO_TARGET_DIR=${PI_TARGET_DIR:-target} quiet cargo build --release --target aarch64-unknown-none
  echo "2/4 Building the image tool and the boot loader, getting the Raspberry Pi 4's UEFI firmware..."
  (cd tools/mkimg && quiet cargo build --release --target "$host")
  fw=$(tools/get-pi-firmware.sh)
  echo "3/4 Assembling dist/theos-pi-usb ..."
  stage=dist/theos-pi-usb
  rm -rf "$stage"
  mkdir -p "$stage/EFI/BOOT" "$stage/boot"
  # At the top: the Pi's start files and its UEFI firmware (config.txt says to start it).
  cp -r "$fw"/. "$stage"/
  put_loader aarch64-unknown-uefi "$stage/EFI/BOOT/BOOTAA64.EFI"
  put_kernel "${PI_TARGET_DIR:-target}/aarch64-unknown-none/release/theos" "$stage/boot/kernel"
  cp theos.conf "$stage/boot/theos.conf"
  demo_files "$stage"
  family_files "$stage"
  sed 's/$/\r/' > "$stage/THEOS-README.txt" <<'README'
Theos for the Raspberry Pi 4 - bootable USB files
=================================================
Copy everything in this folder onto a USB stick formatted as FAT32 (an MBR partition of
type 0xEF works best), keeping the folder structure. Plug the stick into the Raspberry Pi 4
(or Pi 400), with no SD card in, a USB keyboard and mouse, and a screen on the HDMI port
next to the power socket, then turn it on.

The Raspberry Pi logo appears first (its UEFI firmware, from github.com/pftf/RPi4), then
Theos. The Pi has no clock that keeps time while it's off: set the time in Settings.

See docs/raspberry-pi.md in the Theos project for the full guide.
README
  echo "4/4 Building dist/theos-pi.img ..."
  "$mkimg" piimg dist/theos-pi.img "$stage" "$(boot_mib "$stage")"
  "$mkimg" check dist/theos-pi.img
  dirty=""; git diff --quiet HEAD -- || dirty="+"
  echo "$(git rev-parse HEAD)$dirty" > dist/BUILD-pi
  size=$(du -m dist/theos-pi.img | cut -f1)
  echo
  echo "Ready:"
  echo "  dist/theos-pi-usb/  copy onto a FAT32 stick"
  echo "  dist/theos-pi.img   $size MB, write with Raspberry Pi Imager or balenaEtcher"
  exit 0
fi

echo "1/4 Building the kernel (release)..."
quiet cargo build --release

echo "2/4 Building the image tool and the boot loader..."
(cd tools/mkimg && quiet cargo build --release --target "$host")

echo "3/4 Assembling dist/theos-usb ..."
stage=dist/theos-usb
rm -rf "$stage"
mkdir -p "$stage/EFI/BOOT" "$stage/boot"
# Secure Boot (see secureboot/README.md and tools/secureboot.ps1): the firmware starts shim,
# shim starts Theos's boot loader (with an .sbat section), and the first time shim's key
# manager adds the loader's fingerprint; the loader then checks the kernel's signature.
# THEOS-SECURE-BOOT.efi is the same file at the top of the stick.
cp secureboot/shimx64.efi "$stage/EFI/BOOT/BOOTX64.EFI"
cp secureboot/mmx64.efi "$stage/EFI/BOOT/mmx64.efi"
put_loader x86_64-unknown-uefi "$stage/theosboot.efi"
"$mkimg" add-sbat "$stage/theosboot.efi" "$stage/EFI/BOOT/grubx64.efi" secureboot/sbat.csv
rm "$stage/theosboot.efi"
cp "$stage/EFI/BOOT/grubx64.efi" "$stage/THEOS-SECURE-BOOT.efi"
# PCs whose 64-bit processor comes with 32-bit UEFI firmware (Bay Trail and Cherry Trail
# tablets and mini PCs, the first Intel Macs) look for this name instead. There's no signed
# shim for them: Secure Boot must be off there.
put_loader i686-unknown-uefi "$stage/EFI/BOOT/BOOTIA32.EFI"
put_kernel target/x86_64-theos/release/theos "$stage/boot/kernel"
# Same boot entry as development, without the test photos.
cp theos.conf "$stage/boot/theos.conf"
demo_files "$stage"
family_files "$stage"
# CRLF line ends, like the Windows build, so Notepad shows it properly.
sed 's/$/\r/' > "$stage/THEOS-README.txt" <<'EOF'
Theos - bootable USB files
==========================
Copy everything in this folder (EFI, boot, music, books, voices and firmware) onto a USB stick formatted as FAT32,
keeping the folder structure. Then boot the PC from the stick.

Secure Boot can stay on. The first time, a blue screen says "Verification failed":
press Enter, then any key. In "Shim UEFI key management" choose "Enroll hash from disk",
the stick (THEOSBOOT), then THEOS-SECURE-BOOT.efi, then "Yes", then "Reboot".
After that Theos starts normally.

See docs\real-pc-guide.md in the Theos project for the full guide.
EOF

echo "4/4 Building dist/theos.img ..."
"$mkimg" usbimg dist/theos.img "$stage" "$(boot_mib "$stage")"
# Make the image bootable on legacy BIOS PCs too.
bios_install dist/theos.img
"$mkimg" check dist/theos.img
# Which commit this is (publish-usb.sh checks it); "+" when built with uncommitted changes.
dirty=""; git diff --quiet HEAD -- || dirty="+"
echo "$(git rev-parse HEAD)$dirty" > dist/BUILD

size=$(du -m dist/theos.img | cut -f1)
echo
echo "Ready:"
echo "  dist/theos-usb/   copy onto a FAT32 stick (UEFI PCs)"
echo "  dist/theos.img    $size MB, write with Rufus or balenaEtcher (UEFI + BIOS)"
