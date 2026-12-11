#!/usr/bin/env bash
# Fetch the firmware that Intel and Realtek Bluetooth adapters need before they work, and that
# Intel's Wi-Fi chips of the 6000 family need (from linux-firmware, whose licences allow
# passing them on), for tools/make-usb.sh to put on the Theos stick in a "firmware" folder.
# Theos loads the one its adapter (src/btfw.rs) or Wi-Fi chip (src/iwl.rs) asks for.
#
# Usage: tools/get-bt-firmware.sh   (files go to $THEOS_FIRMWARE, default ~/.cache/theos-firmware;
#        files already there are kept)
set -uo pipefail
dest=${THEOS_FIRMWARE:-$HOME/.cache/theos-firmware}
base=https://git.kernel.org/pub/scm/linux/kernel/git/firmware/linux-firmware.git/plain
mkdir -p "$dest/intel/iwlwifi" "$dest/rtl_bt" "$dest/LICENSES"

# Intel: 8260, 8265, 9560, 9260, AX201 (its other steppings are links to this one), AX200,
# AX211, AX210.
intel=(ibt-11-5 ibt-12-16 ibt-17-16-1 ibt-18-16-1 ibt-19-0-4 ibt-20-1-3 ibt-0040-0041 ibt-0041-0041)
# Realtek (USB): firmware, and its configuration where linux-firmware has one.
rtk=(rtl8723b_fw rtl8723d_fw rtl8821a_fw rtl8821c_fw rtl8821c_config rtl8761bu_fw rtl8761bu_config
     rtl8822b_fw rtl8822b_config rtl8822cu_fw rtl8852au_fw rtl8852bu_fw rtl8852cu_fw)

# Intel Wi-Fi (src/iwl.rs): Centrino Advanced-N 6205, and the 6200 and Ultimate-N 6300.
iwl=(iwlwifi-6000g2a-6 iwlwifi-6000-4)

files=()
for n in "${intel[@]}"; do files+=("intel/$n.sfi" "intel/$n.ddc"); done
for n in "${rtk[@]}"; do files+=("rtl_bt/$n.bin"); done
for n in "${iwl[@]}"; do files+=("intel/iwlwifi/$n.ucode"); done
files+=(LICENSES/LICENCE.ibt_firmware LICENSES/LICENCE.rtlwifi_firmware.txt LICENSES/LICENCE.iwlwifi_firmware)

got=0 missing=0
for f in "${files[@]}"; do
  if [ -s "$dest/$f" ]; then got=$((got + 1)); continue; fi
  if curl -fsSL --retry 2 -o "$dest/$f.part" "$base/$f"; then
    mv "$dest/$f.part" "$dest/$f"
    got=$((got + 1))
  else
    rm -f "$dest/$f.part"
    missing=$((missing + 1))
    echo "get-bt-firmware: $f not found (skipped)"
  fi
done
# Many names are links to one file in linux-firmware (an AX201's steppings share one, the
# RTL8822CU takes the RTL8761BU's configuration): links.txt lists those whose file is here,
# "name target" a line, and Theos follows them (a FAT stick has no links).
if curl -fsSL --retry 2 -o "$dest/WHENCE.part" "$base/WHENCE"; then
  grep -E '^Link: (intel/ibt-|rtl_bt/)' "$dest/WHENCE.part" | while read -r _ name _ target; do
    dir=${name%/*}
    [ -s "$dest/$dir/$target" ] && echo "$name $dir/$target"
  done > "$dest/links.txt"
  rm -f "$dest/WHENCE.part"
fi
echo "get-bt-firmware: $got file(s) in $dest ($(du -sh "$dest" | cut -f1)), $missing not found, $(wc -l < "$dest/links.txt" 2>/dev/null || echo 0) link(s)"
