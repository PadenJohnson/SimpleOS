#!/usr/bin/env bash
# Headless boot test (Linux, macOS, Raspberry Pi; bash version of test.ps1): build, boot in QEMU
# with no window, drive the mouse and keyboard, take screenshots, and check the serial log for
# expected lines. Needs qemu-system-x86_64, OVMF and python3.
#
# Usage: ./test.sh [options]
# Options take the same names as test.ps1, written either way: --seconds 12 or -Seconds 12.
# List options take several values in a row (until the next option) and can be repeated:
#   ./test.sh --events key:esc move:-560,-300 click shot:after --expect "theos: desktop ready"
#
#   --arm               the 64-bit ARM build (as on a Raspberry Pi) in QEMU's "virt" machine:
#                       qemu-system-aarch64 with AAVMF (Debian: sudo apt install qemu-system-arm
#                       qemu-efi-aarch64), KVM on an ARM computer that has it (a Pi 4 or 5 running
#                       Linux); USB keyboard and mouse unless --usb says otherwise; internal disks
#                       only "nvme:"
#   --tcg               with --arm: emulate the processor even where KVM is there (KVM can't
#                       show uncached memory to QEMU's devices: boot option "uncacheddma")
#   --seconds N         wait this long after starting QEMU before sending input (default 8;
#                       QEMU emulates x86 in software on ARM, so a Pi may need more)
#   --wait-for TEXT     instead of always waiting --seconds, go on as soon as this line is in the
#                       serial log (--seconds is then the limit), e.g. --wait-for "theos: desktop ready"
#   --expect TEXT...    log lines that must appear (default: "theos: kernel entered" "theos: desktop ready")
#   --qemu PATH         QEMU binary (default: qemu-system-x86_64 on PATH)
#   --events E...       input to send after boot, in order: "key:esc", "key:ctrl+s", "type:Hello",
#                       "move:-560,-300" (relative mouse move), "click", "rclick" (right button),
#                       "dblclick", "down", "up", "shake" (side to side, quickly),
#                       "wheel:down", "hold:w,1500", "wait:500" (ms), "shot:name" (test-out/name.png),
#                       "plug:<id>", "unplug:<id>", "insert:<slot>=<image>" (a copy of a card into a reader's slot),
#                       "eject:<slot>" (and out again), "power" (press the power button), "wake" (out of deep sleep), "status" (print
#                       QEMU's run state: "suspended" in deep sleep)
#   --photos DIR...     photo folders to put on the boot drive (default: ./samples)
#   --music DIR         songs for the boot drive's "music" folder (as the demo songs on a stick;
#                       tools/make-demo-music.sh makes them)
#   --usb U...          USB devices: "kbd", "mouse", "tablet" (an absolute pointer, like a touch
#                       screen), "audio" (a USB sound device whose output is
#                       saved to test-out/usb-sound.wav), "disk:<image>" (read-only check: a copy is used
#                       and compared afterwards), "rwdisk:<image>" (used in place, writable),
#                       "reader:<img>,<img>,..." (a card reader with a slot for each, read-only
#                       copies; an empty item is an empty slot, its drive "rd<slot>" for "insert:";
#                       plugged in by the "plugreader" event: QEMU's firmware hangs on one at start),
#                       "hot:<id>=<image>" (ready to plug in later with "plug:<id>")
#   --internal D...     internal disks, used in place: "nvme:<image>", "sata:<image>", "ide:<image>"
#                       ("sata=<serial>:<image>" or "nvme=<serial>:<image>": with that serial number)
#                       and CD/DVD drives with a disc in: "cd:<file.iso>" (SATA), "ide-cd:<file.iso>"
#                       (an old IDE controller, as a laptop's SATA set to "ATA" mode looks),
#                       and an SD card in a laptop's card slot: "sd:<image>" (QEMU's SD host
#                       controller; the image's size must be a power of two)
#   --no-boot-photos    boot drive without sample photos
#   --boot-stick IMG    boot like a real PC from this image as the only USB stick (writable, in place)
#   --snapshot          with --boot-stick: what Theos writes goes to a temporary file and the image
#                       stays as it was (no copy needed first)
#   --legacy-bios       boot with SeaBIOS instead of UEFI
#   --cmdline TEXT      kernel command line (development boot only), e.g. "testprinter=pcl"
#   --resolution WxH    screen mode (development boot only), e.g. "1920x1080" (with --arm, any
#                       size too: Theos sizes QEMU's ramfb itself, so screenshots run under KVM)
#   --memory SIZE       the PC's memory, e.g. "6G" (default 1G; above 4G the heap lies past
#                       4 GiB, where 32-bit USB controllers need buffers below)
#   --out DIR           where the log, screenshots and QEMU's files go (default test-out), so
#                       several tests can run at once (the pre-push hook's boot tests do)
#   --no-build          don't build the kernel first (with --boot-stick, which brings its own)
#   --rtc WHEN          start the PC's clock at this local time, e.g. "2026-03-08T01:57:00"
#                       (daylight saving time changes; the default is the time now)
#   --smp N             N processor cores (threads) instead of one
#   --cpu MODEL         QEMU processor model, e.g. "max" (has MONITOR/MWAIT, which the other cores
#                       sleep in)
#   --usb-bus KIND      the controller the --usb devices hang on: "xhci" (USB 3, the default),
#                       "ehci" (USB 2), "uhci" (USB 1, Intel), "ohci" (USB 1, others), or
#                       "companion" (an Intel USB 2 controller with USB 1 companions, the
#                       devices made USB 1 so they're handed over)
#   --stick-on-usb2     with --boot-stick: put the stick on a USB 2 controller
#   --no-esp            no development boot folder: boot from an internal disk (after installing)
#   --sound             add an Intel HD Audio card; what it plays lands in test-out/sound.wav
#   --mic               with --sound: the card's codec has a microphone too (QEMU's hda-micro:
#                       built-in speakers and a microphone, which records silence; nothing
#                       played is kept)
#   --net SPEC          a network card on a QEMU network: "user" (QEMU's own little network), or
#                       "socket,connect=127.0.0.1:9100" (a cable to another QEMU listening there:
#                       tools/nettest/house.py is a router and a network printer to plug into)
#   --nic MODEL         which card: "e1000" (the default) or "e1000e"
#   --acpi-table FILE   add an ACPI table (compiled AML, e.g. tools/acpitest/tests/qemu/battery.aml:
#                       a laptop battery that runs down, for the battery icon)
#   --expect-exit       the test ends with Theos turning the machine off or restarting
#   --secure-boot       Secure Boot on with Microsoft's keys. Uses test-out/sb/OVMF_CODE.secboot.fd and
#                       OVMF_VARS.secboot.fd if present, otherwise Debian's OVMF_CODE_4M.secboot.fd and
#                       OVMF_VARS_4M.ms.fd. Enrolled keys are kept in test-out/sb/vars.fd between runs.
#   --reset-secure-boot start the Secure Boot firmware settings over
#
# Environment: OVMF_CODE / OVMF_VARS override the UEFI firmware files (AAVMF_CODE / AAVMF_VARS
# with --arm).
set -uo pipefail
cd "$(dirname "$0")"
root=$(pwd)

tout=test-out no_build=0 seconds=8 wait_for="" qemu=qemu-system-x86_64 boot_stick="" cmdline="" resolution="" smp="" cpu="" music="" acpi_table="" usb_bus=xhci memory=1G rtc=""
snapshot=0 arm=0 tcg=0 mic=0 qemu_set=0 no_boot_photos=0 legacy_bios=0 stick_on_usb2=0 no_esp=0 sound=0 expect_exit=0 secure_boot=0 reset_sb=0
expect=() events=() photos=() usb=() internal=() expect_set=0
net="" nic=e1000

die() { echo "test.sh: $*" >&2; exit 2; }
# The values of a list option: every following argument that isn't an option.
take() { list=(); while [ $# -gt 0 ] && [[ $1 != -[A-Za-z-]* ]]; do list+=("$1"); shift; done; }
while [ $# -gt 0 ]; do
  # --no-boot-photos, -NoBootPhotos and --nobootphotos all become "nobootphotos"
  opt=$(printf '%s' "$1" | sed 's/^--\{0,1\}//; s/-//g' | tr 'A-Z' 'a-z'); shift
  case "$opt" in
    seconds) seconds=${1:?}; shift ;;
    qemu) qemu=${1:?}; qemu_set=1; shift ;;
    arm) arm=1 ;;
    tcg) tcg=1 ;;
    waitfor) wait_for=${1:?}; shift ;;
    bootstick) boot_stick=${1:?}; shift ;;
    cmdline) cmdline=${1?}; shift ;;
    resolution) resolution=${1?}; shift ;;
    smp) smp=${1:?}; shift ;;
    cpu) cpu=${1:?}; shift ;;
    music) music=${1:?}; shift ;;
    acpitable) acpi_table=${1:?}; shift ;;
    usbbus) usb_bus=${1:?}; shift ;;
    memory) memory=${1:?}; shift ;;
    net) net=${1:?}; shift ;;
    nic) nic=${1:?}; shift ;;
    rtc) rtc=${1:?}; shift ;;
    out) tout=${1:?}; shift ;;
    nobuild) no_build=1 ;;
    expect|events|event|photos|usb|internal)
      take "$@"; shift ${#list[@]}
      [ ${#list[@]} -gt 0 ] || die "--$opt needs a value"
      case "$opt" in
        expect) [ $expect_set = 0 ] && expect=(); expect_set=1; expect+=("${list[@]}") ;;
        events|event) events+=("${list[@]}") ;;
        photos) photos+=("${list[@]}") ;;
        usb) usb+=("${list[@]}") ;;
        internal) internal+=("${list[@]}") ;;
      esac ;;
    nobootphotos) no_boot_photos=1 ;;
    legacybios) legacy_bios=1 ;;
    stickonusb2) stick_on_usb2=1 ;;
    snapshot) snapshot=1 ;;
    noesp) no_esp=1 ;;
    sound) sound=1 ;;
    mic) mic=1 ;;
    expectexit) expect_exit=1 ;;
    secureboot) secure_boot=1 ;;
    resetsecureboot) reset_sb=1 ;;
    h|help) sed -n '2,/^set -uo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option -$opt (see ./test.sh --help)" ;;
  esac
done
[ $expect_set = 1 ] || expect=("theos: kernel entered" "theos: desktop ready")
if [ $arm = 1 ]; then
  [ $qemu_set = 1 ] || qemu=qemu-system-aarch64
  command -v "$qemu" >/dev/null || die "QEMU not found ($qemu). Debian: sudo apt install qemu-system-arm"
  [ $legacy_bios = 0 ] && [ $secure_boot = 0 ] || die "--arm boots with UEFI only (no --legacy-bios or --secure-boot)"
  [ ${#usb[@]} -gt 0 ] || usb=(kbd mouse)   # no PS/2 on ARM
fi
command -v "$qemu" >/dev/null || die "QEMU not found ($qemu). Debian: sudo apt install qemu-system-x86"
command -v python3 >/dev/null || die "python3 not found"

# QEMU option values: a comma in a file name must be doubled.
q() { printf '%s' "${1//,/,,}"; }

# 1. Build
target_args=(); [ $arm = 1 ] && target_args=(--target aarch64-unknown-none)
if [ $no_build = 0 ]; then
  out=$(cargo build "${target_args[@]}" 2>&1); code=$?
  if [ $code -ne 0 ]; then printf '%s\n' "$out"; echo "cargo build failed" >&2; exit 1; fi
  printf '%s\n' "$out" | grep -E '^(warning|error)' || true
fi

# 2. Boot folder
# (ARM: the firmware's ramfb offers only 640x480, 800x600 and 1024x768; any other size is
# asked for with boot option "res=", and Theos sizes the ramfb itself, under KVM too.)
if [ $arm = 1 ] && [ -n "$resolution" ] && ! [[ "$resolution" =~ ^(640x480|800x600|1024x768)$ ]]; then
  cmdline="${cmdline:+$cmdline }res=$resolution"
  resolution=1024x768
fi
if [ -z "$boot_stick" ]; then
  esp_args=(--cmdline "$cmdline" --resolution "$resolution")
  [ $arm = 1 ] && esp_args+=(--arm)
  [ -n "$music" ] && esp_args+=(--music "$music")
  if [ $no_boot_photos = 1 ]; then esp_args+=(--photos nonexistent-folder)
  else for p in "${photos[@]}"; do esp_args+=(--photos "$p"); done; fi
  # (Each --out has its own boot folder, so tests can run at the same time.)
  esp_dir=esp
  [ "$tout" != test-out ] && esp_dir=$tout/esp
  esp_args+=(--dir "$esp_dir")
  tools/make-esp.sh "${esp_args[@]}" || exit 1
fi

mkdir -p "$tout"
out_dir=$root/$tout
log=$tout/serial.log
# COM2 output (the hidden test printer's print jobs) lands in test-out/printjob.bin.
rm -f "$log" $tout/*.png $tout/*.ppm $tout/printjob.bin $tout/qmp.sock

# 3. Firmware
find_fw() { for c in "$@"; do [ -f "$c" ] && { echo "$c"; return; }; done; }
qemu_share=$(dirname "$(command -v "$qemu")")/../share/qemu
args=(-machine q35 -m "$memory" -display none
      -serial "file:$log"
      -qmp "unix:$out_dir/qmp.sock,server=on,wait=off")
if [ $arm = 1 ]; then
  # ARM: QEMU's "virt" machine (one serial port), a plain framebuffer that stays after UEFI
  # (ramfb), and KVM when this is an ARM computer that offers it.
  args[1]=virt
  args+=(-device ramfb)   # its firmware offers 640x480, 800x600 and 1024x768; Theos any size (res=)
  if [ $tcg = 0 ] && [ "$(uname -m)" = aarch64 ] && [ -r /dev/kvm ] && [ -w /dev/kvm ]; then
    args+=(-accel kvm); [ -n "$cpu" ] || cpu=host
  else
    args+=(-accel tcg,thread=multi); [ -n "$cpu" ] || cpu=cortex-a72
  fi
else
  args+=(-serial file:$tout/printjob.bin)
fi
[ -n "$smp" ] && args+=(-smp "$smp")
[ -n "$cpu" ] && args+=(-cpu "$cpu")
[ -n "$net" ] && args+=(-netdev "$net,id=net0" -device "$nic,netdev=net0,mac=52:54:00:50:4c:4e")
# Environment: QEMU_EXTRA adds QEMU options (e.g. "-accel tcg,thread=multi").
[ -n "${QEMU_EXTRA:-}" ] && read -r -a extra <<< "$QEMU_EXTRA" && args+=("${extra[@]}")
if [ $secure_boot = 1 ]; then
  mkdir -p $tout/sb
  if [ -f $tout/sb/OVMF_CODE.secboot.fd ]; then
    sb_code=$tout/sb/OVMF_CODE.secboot.fd sb_vars=$tout/sb/OVMF_VARS.secboot.fd
  else
    sb_code=$(find_fw /usr/share/OVMF/OVMF_CODE_4M.secboot.fd /usr/share/edk2/ovmf/OVMF_CODE.secboot.fd)
    sb_vars=$(find_fw /usr/share/OVMF/OVMF_VARS_4M.ms.fd /usr/share/edk2/ovmf/OVMF_VARS.secboot.fd)
  fi
  [ -n "$sb_code" ] && [ -f "$sb_vars" ] || die "Secure Boot firmware not found: put Fedora's OVMF_CODE.secboot.fd and OVMF_VARS.secboot.fd in $tout/sb/ (or Debian: sudo apt install ovmf)"
  if [ $reset_sb = 1 ] || [ ! -f $tout/sb/vars.fd ]; then cp "$sb_vars" $tout/sb/vars.fd; fi
  args[1]=q35,smm=on
  args+=(-global driver=cfi.pflash01,property=secure,value=on
         -drive "if=pflash,format=raw,unit=0,readonly=on,file=$(q "$sb_code")"
         -drive if=pflash,format=raw,unit=1,file=$tout/sb/vars.fd)
elif [ $arm = 1 ]; then
  code_fd=${AAVMF_CODE:-$(find_fw "$(dirname "$(command -v "$qemu")")/../share/AAVMF/AAVMF_CODE.fd" /usr/share/AAVMF/AAVMF_CODE.fd \
                           "$qemu_share/edk2-aarch64-code.fd" /usr/share/edk2/aarch64/QEMU_EFI-pflash.raw)}
  case "$code_fd" in
    */edk2-aarch64-code.fd) vars_def=$(dirname "$code_fd")/edk2-arm-vars.fd ;;
    *) vars_def=${code_fd/CODE/VARS} ;;
  esac
  vars_fd=${AAVMF_VARS:-$vars_def}
  [ -n "$code_fd" ] && [ -f "$code_fd" ] && [ -f "$vars_fd" ] ||
    die "ARM UEFI firmware not found (Debian: sudo apt install qemu-efi-aarch64), or set AAVMF_CODE and AAVMF_VARS"
  cp "$vars_fd" $tout/vars.fd
  args+=(-drive "if=pflash,format=raw,unit=0,readonly=on,file=$(q "$code_fd")"
         -drive if=pflash,format=raw,unit=1,file=$tout/vars.fd)
elif [ $legacy_bios = 0 ]; then
  code_fd=${OVMF_CODE:-$(find_fw "$qemu_share/edk2-x86_64-code.fd" /usr/share/OVMF/OVMF_CODE_4M.fd \
                          /usr/share/edk2/ovmf/OVMF_CODE.fd /usr/share/edk2-ovmf/x64/OVMF_CODE.fd \
                          /usr/share/OVMF/OVMF_CODE.fd)}
  case "$code_fd" in
    */edk2-x86_64-code.fd) vars_def=$(dirname "$code_fd")/edk2-i386-vars.fd ;;
    *) vars_def=${code_fd/CODE/VARS} ;;
  esac
  vars_fd=${OVMF_VARS:-$vars_def}
  [ -n "$code_fd" ] && [ -f "$code_fd" ] && [ -f "$vars_fd" ] ||
    die "UEFI firmware not found (Debian: sudo apt install ovmf), or set OVMF_CODE and OVMF_VARS"
  cp "$vars_fd" $tout/vars.fd
  args+=(-drive "if=pflash,format=raw,unit=0,readonly=on,file=$(q "$code_fd")"
         -drive if=pflash,format=raw,unit=1,file=$tout/vars.fd)
fi

# 4. Disks and devices
if [ -z "$boot_stick" ] && [ $no_esp = 0 ]; then
  # ARM: "virt" has no IDE; the boot folder goes on a virtio disk (Limine on QEMU's ARM UEFI
  # crashed starting from a USB drive; Theos's own loader is untried there).
  if [ $arm = 1 ]; then args+=(-drive if=none,id=esp,format=raw,file=fat:rw:$esp_dir -device virtio-blk-pci,drive=esp)
  else args+=(-drive format=raw,file=fat:rw:$esp_dir); fi
fi
xhci=0
[ -n "$rtc" ] && args+=(-rtc "base=$rtc")
if [ -n "$acpi_table" ]; then
  [ -f "$acpi_table" ] || die "no ACPI table $acpi_table"
  args+=(-acpitable "file=$(q "$acpi_table")")
fi
if [ $sound = 1 ]; then
  rm -f $tout/sound.wav
  if [ $mic = 1 ]; then
    # (QEMU's wav backend can't record: "none" records silence, and plays to nowhere.)
    args+=(-audiodev none,id=snd0 -device intel-hda -device hda-micro,audiodev=snd0)
  else
    args+=(-audiodev wav,id=snd0,path=$tout/sound.wav -device intel-hda -device hda-output,audiodev=snd0)
  fi
fi
snap=""; [ $snapshot = 1 ] && snap=",snapshot=on"
if [ -n "$boot_stick" ] && [ $stick_on_usb2 = 1 ]; then
  # The stick on a USB 2 (EHCI) controller, which Theos doesn't drive (like some laptops' ports).
  args+=(-device usb-ehci,id=ehci
         -drive "if=none,id=bootstick,format=raw,file=$(q "$boot_stick")$snap"
         -device usb-storage,bus=ehci.0,drive=bootstick,bootindex=0)
elif [ -n "$boot_stick" ]; then
  args+=(-device qemu-xhci,id=xhci
         -drive "if=none,id=bootstick,format=raw,file=$(q "$boot_stick")$snap"
         -device usb-storage,bus=xhci.0,drive=bootstick,bootindex=0)
  xhci=1
fi
i=0 pata=0 pata_n=0 sata_n=0
for d in "${internal[@]}"; do
  kind=${d%%:*} file=${d#*:} serial=""
  case "$kind" in *=*) serial=${kind#*=} kind=${kind%%=*} ;; esac
  [ $arm = 1 ] && [ "$kind" != nvme ] && [ "$kind" != sd ] && die "--arm: internal disks can only be nvme: or sd: (QEMU's ARM machine has no IDE or SATA)"
  case "$kind" in
    cd|ide-cd) args+=(-drive "if=none,id=int$i,format=raw,media=cdrom,readonly=on,file=$(q "$file")") ;;
    *) args+=(-drive "if=none,id=int$i,format=raw,file=$(q "$file")") ;;
  esac
  if [ "$kind" = nvme ]; then args+=(-device "nvme,serial=${serial:-THEOSTEST$i},drive=int$i")
  elif [ "$kind" = sd ]; then args+=(-device "sdhci-pci,id=sdhci$i" -device "sd-card,drive=int$i")
  elif [ "$kind" = ide ] || [ "$kind" = ide-cd ]; then
    [ $pata = 1 ] || args+=(-device piix3-ide,id=pata)
    dev=ide-hd; [ "$kind" = ide-cd ] && dev=ide-cd
    args+=(-device "$dev,drive=int$i,bus=pata.$((pata_n / 2)),unit=$((pata_n % 2))")
    pata=1 pata_n=$((pata_n + 1))
  else
    # The machine's own SATA ports 2 to 5, then a second controller's.
    port=$((sata_n + 2)) bus=ide
    if [ $port -ge 6 ]; then
      [ $port = 6 ] && args+=(-device ich9-ahci,id=sata2)
      port=$((port - 6)) bus=sata2
    fi
    dev=ide-hd; [ "$kind" = cd ] && dev=ide-cd
    args+=(-device "$dev,drive=int$i,bus=$bus.$port${serial:+,serial=$serial}")
    sata_n=$((sata_n + 1))
  fi
  i=$((i + 1))
done
disk_checks=()   # pairs: original, copy
if [ ${#usb[@]} -gt 0 ]; then
  ver=""
  case "$usb_bus" in
    xhci) [ $xhci = 1 ] || args+=(-device qemu-xhci,id=xhci); bus=xhci.0 ;;
    ehci) args+=(-device usb-ehci,id=usb2); bus=usb2.0 ;;
    uhci) args+=(-device piix3-usb-uhci,id=usb1 -device usb-hub,bus=usb1.0); bus=usb1.0 ;;
    ohci) args+=(-device pci-ohci,id=usb1); bus=usb1.0 ;;
    companion)
      args+=(-device ich9-usb-ehci1,id=usb2
             -device ich9-usb-uhci1,masterbus=usb2.0,firstport=0
             -device ich9-usb-uhci2,masterbus=usb2.0,firstport=2
             -device ich9-usb-uhci3,masterbus=usb2.0,firstport=4)
      bus=usb2.0 ver=",usb_version=1" ;;
    *) die "unknown USB bus: $usb_bus" ;;
  esac
  n=0
  for u in "${usb[@]}"; do
    kind=${u%%:*} rest=${u#*:}
    case "$kind" in
      kbd) args+=(-device "usb-kbd,bus=$bus$ver") ;;
      mouse) args+=(-device "usb-mouse,bus=$bus$ver") ;;
      tablet) args+=(-device "usb-tablet,bus=$bus$ver") ;;
      audio)
        # A USB sound device (Audio Class 1); what it plays lands in test-out/usb-sound.wav.
        rm -f $tout/usb-sound.wav
        args+=(-audiodev wav,id=usbsnd,path=$tout/usb-sound.wav -device "usb-audio,bus=$bus,audiodev=usbsnd") ;;
      disk)
        # Writable copy: the firmware (OVMF) crashes on read-only USB disks at boot.
        # Comparing the copy afterwards proves Theos never wrote to the drive.
        copy=$tout/usb-disk$n.img
        cp "$rest" "$copy" || exit 1
        disk_checks+=("$rest" "$copy")
        args+=(-drive "if=none,id=disk$n,format=raw,file=$(q "$copy")"
               -device "usb-storage,bus=$bus,drive=disk$n,id=dev-disk$n")
        n=$((n + 1)) ;;
      rwdisk)
        # Used in place and writable (for tests where Theos writes to the drive).
        args+=(-drive "if=none,id=disk$n,format=raw,file=$(q "$rest")"
               -device "usb-storage,bus=$bus,drive=disk$n,id=dev-disk$n")
        n=$((n + 1)) ;;
      hot)
        id=${rest%%=*} file=${rest#*=}
        args+=(-drive "if=none,id=$id,format=raw,readonly=on,file=$(q "$file")") ;;
      reader)
        # A card reader: one USB device, a slot (SCSI logical unit) for each image, plugged
        # in by the "plugreader" event (QEMU's UEFI firmware hangs on one at start).
        IFS=',' read -r -a slots <<< "$rest"
        [ "${rest: -1}" = "," ] && slots+=("")
        lun=0
        for s in "${slots[@]}"; do
          if [ -n "$s" ]; then
            copy=$tout/usb-card$lun.img
            cp "$s" "$copy" || exit 1
            disk_checks+=("$s" "$copy")
            args+=(-drive "if=none,id=rd$lun,format=raw,file=$(q "$copy")")
          else
            args+=(-drive "if=none,id=rd$lun")
          fi
          lun=$((lun + 1))
        done
        export READER_SLOTS=$lun ;;
      *) die "unknown USB device: $u" ;;
    esac
  done
fi

# 5. Boot and drive it
"$qemu" "${args[@]}" > $tout/qemu.log 2>&1 &
qpid=$!
trap 'kill -9 $qpid 2>/dev/null' EXIT

USB_BUS=${bus:-xhci.0} python3 - "$out_dir" "$seconds" "$expect_exit" "$qpid" "$wait_for" "${events[@]}" <<'PY'
import json, os, socket, sys, time
out, seconds, expect_exit, qpid = sys.argv[1], float(sys.argv[2]), sys.argv[3] == "1", int(sys.argv[4])
wait_for, events = sys.argv[5].encode(), sys.argv[6:]
ms = lambda n: time.sleep(n / 1000)

def alive():
    try:
        return os.waitpid(qpid, os.WNOHANG) == (0, 0)
    except ChildProcessError:
        try: os.kill(qpid, 0); return True
        except OSError: return False

class Qmp:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        for _ in range(100):   # QEMU may still be creating the socket
            try: self.s.connect(os.path.join(out, "qmp.sock")); break
            except OSError: time.sleep(0.1)
        else: raise ConnectionError("could not connect to QEMU's QMP socket")
        self.f = self.s.makefile("rw")
        self.line()   # greeting
        self.cmd("qmp_capabilities")
    def line(self):
        l = self.f.readline()
        if not l: raise ConnectionError("QEMU closed the QMP connection")
        return l
    def cmd(self, name, **arguments):
        msg = {"execute": name}
        if arguments: msg["arguments"] = arguments
        self.f.write(json.dumps(msg) + "\n"); self.f.flush()
        while True:
            r = json.loads(self.line())
            if "event" in r: continue
            if "error" in r: print(f"QMP {name}: {r['error'].get('desc')}", file=sys.stderr)
            return r

qmp = None
def Q(name, **a):
    global qmp
    if qmp is None: qmp = Qmp()
    return qmp.cmd(name, **a)
def keys(names, **extra): return Q("send-key", keys=[{"type": "qcode", "data": k} for k in names], **extra)
# The mouse goes through monitor commands: Linux builds of QEMU (10.0, -display none) accept
# QMP's input-send-event but don't pass it on to the guest.
def hmp(line): Q("human-monitor-command", **{"command-line": line}); ms(60)
held = 0
def button(down, b="left"):
    global held
    bit = {"left": 1, "right": 2, "middle": 4}[b]
    held = held | bit if down else held & ~bit
    hmp(f"mouse_button {held}")
def shot(name): Q("screendump", filename=os.path.join(out, name + ".ppm")); ms(300)

SHIFTED = {'!': '1', '@': '2', '#': '3', '$': '4', '%': '5', '(': '9', ')': '0', '?': 'slash',
           ':': 'semicolon', '"': 'apostrophe', '_': 'minus', '+': 'equal'}
PLAIN = {' ': 'spc', '=': 'equal', '-': 'minus', '.': 'dot', ',': 'comma', ';': 'semicolon',
         '/': 'slash', "'": 'apostrophe'}

try:
    if wait_for:
        end, start = time.time() + seconds, time.time()
        log = os.path.join(out, "serial.log")
        while time.time() < end and alive():
            try:
                if wait_for in open(log, "rb").read(): break
            except FileNotFoundError: pass
            time.sleep(0.25)
        else:
            print(f"test.sh: no {wait_for.decode()!r} in the log after {seconds:g} s", file=sys.stderr)
        print(f"waited {time.time() - start:.1f} s for the log")
        time.sleep(0.5)
    else:
        time.sleep(seconds)
    for e in events:
        kind, _, arg = e.partition(":")
        if kind == "key":
            keys(arg.split("+")); ms(120)          # "key:a", "key:shift+9", "key:ctrl+s"
        elif kind == "type":
            for ch in arg:
                if ch in SHIFTED: k = ["shift", SHIFTED[ch]]
                elif ch.isupper(): k = ["shift", ch.lower()]
                else: k = [PLAIN.get(ch, ch)]
                keys(k); ms(60)
        elif kind == "move":
            # PS/2 packets carry at most ~127 per axis, so send big moves in small steps.
            dx, dy = (int(v) for v in arg.split(","))
            steps = max(1, -(-max(abs(dx), abs(dy)) // 40))
            sx = sy = 0
            for i in range(1, steps + 1):
                nx = round(dx * i / steps) - sx; ny = round(dy * i / steps) - sy
                sx += nx; sy += ny
                hmp(f"mouse_move {nx} {ny}")
            ms(200)
        elif kind == "shake":                       # the mouse shaken side to side, as a person does
            for i in range(8):
                hmp(f"mouse_move {40 if i % 2 == 0 else -40} 0"); hmp(f"mouse_move {40 if i % 2 == 0 else -40} 0"); ms(40)
            ms(200)
        elif kind == "click": button(True); button(False); ms(200)
        elif kind == "rclick": button(True, "right"); button(False, "right"); ms(300)
        elif kind == "dblclick": button(True); button(False); button(True); button(False); ms(300)
        elif kind == "wheel":                       # wheel:down or wheel:up (one notch)
            hmp(f"mouse_move 0 0 {1 if arg == 'up' else -1}"); ms(100)
        elif kind == "plug": Q("device_add", driver="usb-storage", bus=os.environ.get("USB_BUS", "xhci.0"), drive=arg, id="dev-" + arg)
        elif kind == "unplug": Q("device_del", id="dev-" + arg)
        elif kind == "plugreader":                  # the card reader of --usb reader:...
            bus = os.environ.get("USB_BUS", "xhci.0")
            Q("device_add", driver="usb-bot", bus=bus, id="reader")
            for lun in range(int(os.environ.get("READER_SLOTS", "0"))):
                Q("device_add", driver="scsi-hd", bus="reader.0", **{"scsi-id": 0, "lun": lun, "drive": "rd%d" % lun, "removable": True})
            # (Hot-plugged, it waits for its slots, then has to be connected.)
            Q("qom-set", path="/machine/peripheral/reader", property="attached", value=True)
        elif kind == "insert":                      # insert:rd1=card.img: a card (a copy of it) into a reader's slot
            slot, img = arg.split("=", 1)
            copy = os.path.join(out, "inserted-%s.img" % slot)
            import shutil; shutil.copyfile(img, copy)
            r = Q("blockdev-change-medium", device=slot, filename=copy, format="raw")
            if "error" in r: print("insert:", r["error"].get("desc"))
        elif kind == "eject": Q("eject", device=arg, force=True)
        elif kind == "power": Q("system_powerdown")     # press the power button
        elif kind == "wake": Q("system_wakeup")         # wake from deep sleep (S3)
        elif kind == "status": print("qemu status:", Q("query-status").get("return", {}).get("status"))
        elif kind == "down": button(True)
        elif kind == "up": button(False)
        elif kind == "wait": ms(int(arg))
        elif kind == "hold":                        # hold:w,1500 holds a key down for 1.5 s
            k, t = arg.split(",")
            keys([k], **{"hold-time": int(t)}); ms(int(t) + 100)
        elif kind == "shot": shot(arg)
        else: print(f"unknown event: {e}", file=sys.stderr)
    ms(500)
    if expect_exit:
        # Theos should have switched the machine off (QEMU exits) or restarted it.
        time.sleep(3)
        print("QEMU " + ("still running" if alive() else "exited (machine turned off)"))
    else:
        shot("screen")
except (OSError, ConnectionError, ValueError) as ex:
    if not expect_exit:
        print(f"test.sh: lost QEMU: {ex}", file=sys.stderr); sys.exit(1)
    print("QEMU went away during the test (expected: machine turned off)")
PY
drive_rc=$?
kill -9 $qpid 2>/dev/null; wait $qpid 2>/dev/null
trap - EXIT
if [ -s $tout/qemu.log ]; then echo "---- qemu output ----"; cat $tout/qemu.log; fi

# 6. Convert PPM screenshots -> PNG so they can be viewed easily.
python3 - $tout/*.ppm <<'PY'
import os, struct, sys, zlib
for path in sys.argv[1:]:
    if not os.path.exists(path): continue
    b = open(path, "rb").read()
    fields, i = [], 0
    while len(fields) < 4:
        while b[i:i+1].isspace(): i += 1
        j = i
        while not b[j:j+1].isspace(): j += 1
        fields.append(b[i:j]); i = j
    i += 1
    w, h = int(fields[1]), int(fields[2])
    px = b[i:i + w * h * 3]
    raw = b"".join(b"\0" + px[y*w*3:(y+1)*w*3] for y in range(h))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) \
        + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
    open(path[:-4] + ".png", "wb").write(png)
    os.remove(path)
PY

# 7. Check the log
text=""; [ -f "$log" ] && text=$(cat "$log")
echo "---- serial log ----"; printf '%s\n' "$text"
fail=()
for e in "${expect[@]}"; do [[ $text == *"$e"* ]] || fail+=("$e"); done
[[ $text == *"KERNEL PANIC"* ]] && fail+=("no kernel panic")
[[ $text == *"X64 Exception"* ]] && fail+=("no firmware crash")
[ $drive_rc -ne 0 ] && fail+=("QEMU running until the end of the test")
for ((k = 0; k < ${#disk_checks[@]}; k += 2)); do
  orig=${disk_checks[k]} copy=${disk_checks[k+1]}
  if cmp -s "$orig" "$copy"; then echo "USB disk $orig: unchanged (read-only OK)"
  else fail+=("USB disk $orig left unmodified"); fi
done
if [ ${#fail[@]} -gt 0 ]; then
  msg=$(printf '%s, ' "${fail[@]}")
  printf '\e[31mTEST FAILED, missing: %s\e[0m\n' "${msg%, }"
  exit 1
fi
printf '\e[32mTEST PASSED\e[0m\n'
