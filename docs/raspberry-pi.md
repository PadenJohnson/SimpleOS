# SimpleOS on a Raspberry Pi 4

SimpleOS (Solon) also runs on 64-bit ARM computers, starting with the **Raspberry Pi 4 Model B**
and the **Pi 400** (any amount of memory). It's the same Solon as on a PC: the same desktop,
apps, photo library and settings, built for the Pi's processor (Cortex-A72, with its NEON vector
unit) instead of a PC's.

This is new. It runs in QEMU's ARM machine and is checked there every time the code changes,
but **it hasn't been tried on a real Pi yet**: please try it and keep the log (below).

## What you need

- A Raspberry Pi 4 Model B or Pi 400, its power supply, a screen on the **HDMI port next to the
  power socket** (HDMI 0), and a **USB keyboard and mouse**.
- A USB stick (any size; 8 GB or more leaves room for photos). An SD card can start Solon too,
  but Solon can't read or write SD cards yet, so photos and settings need the USB stick.
- A Pi whose boot loader (EEPROM) can start from USB: every Pi 4 sold since late 2020 can.
  Older ones: start Raspberry Pi OS once and run `sudo rpi-eeprom-update -a`, or use
  Raspberry Pi Imager's "Bootloader > USB Boot" image.

## Getting started

1. Download **`solon-pi.img.xz`** from the
   [latest release](https://github.com/PadenJohnson/SimpleOS/releases/tag/latest).
2. Write it to the USB stick with [Raspberry Pi Imager](https://www.raspberrypi.com/software/)
   ("Choose OS" > "Use custom") or [balenaEtcher](https://etcher.balena.io). This erases the
   stick.
3. Take any SD card out of the Pi, plug in the stick, the keyboard and mouse, and turn the Pi on.

First a rainbow square (the Pi's boot loader), then the Raspberry Pi logo (its UEFI firmware),
then Solon's boot screen and the desktop. The first start makes Solon storage on the rest of the
stick, as on a PC.

The **clock**: a Pi 4 has no clock that runs while it's off. Solon starts from the time the
firmware remembers (roughly when it last ran), so set the time in Settings after starting.

## What works and what doesn't yet

| | |
|---|---|
| Desktop and apps | Everything, as on a PC: photos, documents, videos, music, books, the encyclopedia, games |
| Processor | All 4 cores, the NEON vector unit |
| Screen | The firmware's picture on HDMI 0, at the resolution it chose |
| USB | The Pi's USB 3 controller (VIA VL805): keyboards, mice, sticks, drives, phones, printers, USB sound devices |
| Sound | Through a USB sound device or headset only (not HDMI or the headphone jack yet) |
| Turning off and restarting | Yes (the firmware's PSCI calls) |
| Sleep | The screen goes dark and the cores rest; no deep sleep |
| Memory | Up to 3 GB (the firmware's limit: the Pi 4's USB controller can't reach memory above it) |
| SD card | New, not yet tried on a Pi: the SD card slot (EMMC2, a standard SD host controller at 0xFE340000, its clock asked of the firmware's mailbox). A card in at start is the Pi's own disk, where Solon storage can be set up; else the slot takes cards like a card reader |
| Microphones, cameras | USB ones (headsets, USB microphones, webcams): the Voice Recorder and Camera |
| Wi-Fi, Bluetooth, Ethernet, GPIO | No (and no network, on purpose; the Pi's own Bluetooth isn't on USB) |
| Raspberry Pi 5 | Not yet (see below) |

### The Raspberry Pi 5

The Pi 5 is built differently from the Pi 4: its USB, Ethernet and GPIO are on a chip of their
own (RP1) behind the processor's PCI Express, its SD slots are other controllers at other
addresses, and its UEFI firmware (which Solon starts from on a Pi) is a community project
whose ACPI tables describe the hardware differently. Before Solon can run on one it needs: RP1's
two USB 3 controllers found through those tables (as memory-mapped devices rather than PCI
ones), the BCM2712's SD controller and clock, and the Pi 5's serial port for the log. The screen
(the firmware's picture) and the processor cores would work as on the Pi 4. It needs a Pi 5 to
develop and test on.

## If it doesn't start

- **Only the rainbow square**: the boot loader didn't find the stick. Update the EEPROM (above),
  or try another USB port or stick.
- **The Raspberry Pi logo, then nothing**: press Esc at the logo for the firmware's settings;
  under Device Manager > Raspberry Pi Configuration > Advanced Settings, "System Table
  Selection" must be **ACPI** (or ACPI + Devicetree), and "Limit RAM to 3 GB" on (both are the
  defaults).
- **Solon's log**: Solon writes its log to the Pi's serial port (GPIO 14 and 15, pins 8 and 10,
  115200 baud) from the start, through a USB serial adapter. Once the desktop is up, F12 shows
  it and S saves it to the stick (SOLONLOG.TXT on SOLONBOOT).

## How it works

- **Starting**: the Pi's boot loader reads the stick's MBR (which lists the boot partition as an
  EFI one, type 0xEF), loads the UEFI firmware from it ([github.com/pftf/RPi4](https://github.com/pftf/RPi4),
  EDK2 built for the Pi 4: `RPI_EFI.fd`, with the Pi's own `start4.elf` and `config.txt`), which
  starts Limine (`EFI/BOOT/BOOTAA64.EFI`), which starts Solon's ARM kernel (`boot/kernel`). The
  disk is otherwise GPT, like the PC stick, so Solon adds its storage partition the same way.
- **What Solon learns from the firmware**: its ACPI tables say where the interrupt controller
  (GIC-400), the serial port and the cores are, and how to turn off (PSCI). The firmware's own
  tables (named `RPI4XHCI`) say it's a Pi 4.
- **USB**: the VL805 USB controller sits on the Pi's single PCI Express lane, whose configuration
  space isn't the standard memory-mapped kind: Solon reaches it through the controller's own
  registers (as Linux's `pcie-brcmstb` does), then the usual xHCI driver takes over.
- **Caches**: on the Pi 4 the USB controller and the display don't see the processor's caches,
  so Solon uses its DMA buffers and the screen through uncached views of them.

More detail, stage by stage: [hardware.md](hardware.md#64-bit-arm-and-the-raspberry-pi-4-2026-12-01).
Building the Pi image yourself: `tools/make-usb.sh --pi` (see [development.md](development.md)).
