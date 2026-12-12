#!/usr/bin/env bash
# Assemble the UEFI boot folder (./esp) with the kernel and photos (bash version of make-esp.ps1).
# Photos are loaded into memory by the boot loader (as modules); songs (--music) are copied
# into a "music" folder, which the Music app reads like the demo songs on a real stick.
# Usage: tools/make-esp.sh [--profile debug|release] [--arm] [--photos DIR]... [--music DIR] [--cmdline TEXT] [--resolution WxH] [--dir DIR]
# --arm: the 64-bit ARM build (Raspberry Pi; cargo build --target aarch64-unknown-none).
# --dir: where to put it (default ./esp; test.sh --out gives each test its own).
# The boot loader is Theos's own (loader/), built here: BOOTX64.EFI and BOOTIA32.EFI (PCs with
# 32-bit UEFI), or BOOTAA64.EFI; its settings are boot/theos.conf.
set -euo pipefail
cd "$(dirname "$0")/.."

profile=debug cmdline="" resolution="" music="" arm=0 esp=esp
photos=()
while [ $# -gt 0 ]; do
  case "$1" in
    --profile) profile=$2; shift 2 ;;
    --arm) arm=1; shift ;;
    --photos) photos+=("$2"); shift 2 ;;
    --music) music=$2; shift 2 ;;
    --cmdline) cmdline=$2; shift 2 ;;
    --resolution) resolution=$2; shift 2 ;;
    --dir) esp=$2; shift 2 ;;
    *) echo "make-esp.sh: unknown option $1" >&2; exit 2 ;;
  esac
done

[ ${#photos[@]} -eq 0 ] && photos=(samples)

rm -rf "$esp"
mkdir -p "$esp/EFI/BOOT" "$esp/boot" "$esp/photos"
# Theos's own loader (its own workspace; tools/ would otherwise get the kernel's target).
targets="x86_64-unknown-uefi i686-unknown-uefi"; [ $arm = 1 ] && targets=aarch64-unknown-uefi
for t in $targets; do
  (cd loader && cargo build --release --target $t -q) || { echo "the boot loader didn't build" >&2; exit 1; }
done
if [ $arm = 1 ]; then
  cp loader/target/aarch64-unknown-uefi/release/theosboot.efi "$esp"/EFI/BOOT/BOOTAA64.EFI
  cp "target/aarch64-unknown-none/$profile/theos" "$esp"/boot/kernel
else
  cp loader/target/x86_64-unknown-uefi/release/theosboot.efi "$esp"/EFI/BOOT/BOOTX64.EFI
  # For PCs whose 64-bit processor comes with 32-bit UEFI firmware.
  cp loader/target/i686-unknown-uefi/release/theosboot.efi "$esp"/EFI/BOOT/BOOTIA32.EFI
  cp "target/x86_64-theos/$profile/theos" "$esp"/boot/kernel
fi

conf=$(cat theos.conf)$'\n'   # $(...) trims trailing newlines, like TrimEnd()
[ -n "$cmdline" ] && conf+="    cmdline: $cmdline"$'\n'
[ -n "$resolution" ] && conf+="    resolution: $resolution"$'\n'
count=0
shopt -s nocasematch
ext_re='\.(jpe?g|png|gif|bmp|tiff?|webp|heic|heif|psd|tga|ico|ppm|pgm|pbm|pam|dng|cr2|cr3|nef|arw|orf|rw2|raf|pef|srw|avi|wav|mp4|mov)$'
for dir in "${photos[@]}"; do
  if [ ! -d "$dir" ]; then echo "Photo folder not found: $dir"; continue; fi
  while IFS= read -r -d '' f; do
    base=${f##*/}
    [[ $base =~ $ext_re ]] || continue
    name=$(printf '%s' "$base" | sed 's/[^A-Za-z0-9._-]/_/g')   # boot loader paths: keep names simple
    cp "$f" "$esp/photos/$name"
    conf+="    module_path: boot():/photos/$name"$'\n'
    count=$((count + 1))
  done < <(find "$dir" -maxdepth 1 -type f -print0 | LC_ALL=C sort -zf)
done
shopt -u nocasematch
printf '%s' "$conf" > "$esp"/boot/theos.conf
songs=0
if [ -n "$music" ]; then
  if [ -d "$music" ]; then
    mkdir -p "$esp"/music
    cp "$music"/* "$esp"/music/
    songs=$(find "$esp"/music -type f | wc -l)
  else
    echo "Music folder not found: $music"
  fi
fi
echo "esp ready: kernel + $count photo(s) + $songs file(s) in music"
