# loader: Theos's boot loader

Starts the Theos kernel on every kind of computer Theos runs on, in place of
[Limine](https://github.com/limine-bootloader/limine), which Theos used until December 2026.
It speaks Limine's boot protocol (base revision 3,
[limine-protocol](https://github.com/limine-bootloader/limine-protocol)), so the kernel is the
same whichever loader starts it, and sticks made before still start new kernels. Only what
Theos asks for is answered. MIT licence ([LICENSE](LICENSE)), unlike the rest of Theos.

| Built for | File on the stick | Computers |
|---|---|---|
| `x86_64-unknown-uefi` | `EFI/BOOT/grubx64.efi` (behind shim, for Secure Boot) | PCs with UEFI |
| `i686-unknown-uefi` | `EFI/BOOT/BOOTIA32.EFI` | PCs whose 64-bit processor came with 32-bit UEFI (Bay Trail and Cherry Trail tablets, the first Intel Macs) |
| `aarch64-unknown-uefi` | `EFI/BOOT/BOOTAA64.EFI` | The Raspberry Pi 4 (its UEFI firmware), QEMU's ARM machine |
| `i686-theos-bios.json` (`--features bios`) | The MBR and the sectors before the boot partition (`mkimg bios-install`) | PCs that start the old way (BIOS, or UEFI's compatibility mode) |

`tools/make-usb.sh` and `tools/make-esp.sh` build them (the commands are at the top of
`Cargo.toml`).

## What it does

1. Reads `boot/theos.conf` (or `boot/limine.conf` on an older stick: the same form; only the
   first entry's `path`, `cmdline`, `module_path` and `resolution` are used) from the
   partition it started from.
2. Reads the kernel; with Secure Boot on, checks its signature (below) and stops with a
   message if it isn't right.
3. Places the kernel's parts where its ELF addresses say, in one run of memory, and finds its
   requests (the protocol's IDs, 8 bytes at a time).
4. Loads the files to start with (the photos the boot screen shows).
5. Chooses the screen mode: the settings' resolution, else the one the firmware set (UEFI),
   or the monitor's own from its EDID (BIOS).
6. Answers: framebuffer (with the modes and EDID), memory map, HHDM, stack size, command line,
   ACPI RSDP, SMBIOS, the date (ARM), the kernel's file and the disk it came from (GPT disk
   and partition IDs, which Theos uses to find its own stick), the modules, and on ARM the
   other cores.
7. Builds page tables: all memory at the HHDM (0xffff800000000000 on a PC,
   0xffff000000000000 on ARM), the framebuffer write-combined, the kernel where it's linked
   (code read-only and executable, data not executable), the switch-over code one to one.
8. Leaves the firmware and starts the kernel with the machine as the protocol describes it
   (PC: long mode, the protocol's GDT, the PAT with write-combining in entry 5, NX and write
   protection on; ARM: EL1, MAIR slot 0 write-back and slot 1 uncached normal memory, 48-bit
   tables in both halves).

### On a PC

The other cores are left as the firmware has them: Theos starts them itself from the ACPI
MADT's list (INIT and STARTUP at the code it wakes them with after deep sleep), so the MP
request goes unanswered. Built for 32-bit UEFI, the loader runs in 32-bit protected mode and
switches to long mode at the end (`x86.rs`: PAE, EFER.LME, paging, a far jump to 64-bit code).

### On ARM

At EL2 (the Pi 4's firmware) it sets EL1 up and drops to it (HCR_EL2, the timers, GICv3's
system registers if there are any). The other cores come from the MADT and are started with
PSCI CPU_ON (SMC or HVC, as the FADT says), one at a time, each waiting for the first: they
take the same page tables and wait until the kernel writes where they should go
(`goto_address`). They start with their caches off, so the code they run first and what
they read are written out to memory beforehand. (PSCI may change x1-x17: KVM sets x1-x3 to
0, which once lost the loop's place and started only one core of three.)

### On the old BIOS

`src/bios/`: the MBR (`mbr.s`, 344 of its 440 bytes) reads the second stage from the sectors
after the GPT's partition array (where `mkimg bios-install` wrote it and noted where) to
0x8000. The second stage (`entry.s`, `main.rs`, `fat.rs`) switches to 32-bit protected mode
and goes back to real mode for each BIOS call: INT 13h extended reads (64 sectors at a time,
through a buffer at 0x70000), INT 15h E820 (E801 and INT 12h before it), VESA 4F00/4F01/4F02
and EDID through 4F15. It reads FAT32 (and FAT16) itself, long names included, finds the ACPI
RSDP and SMBIOS by scanning, and ends with the same switch to long mode as on 32-bit UEFI.
Theos's installer copies the sectors up to the boot partition with it, so an installed disk
starts the same way.

## Secure Boot

With Secure Boot on, the kernel must end with a signature (`src/signed.rs`: "THEOSSIG", the
signed length, the public key, an Ed25519 signature of the whole kernel) by the key built
into the loader (`mkimg sign-loader` writes it after the mark "Theos kernel signing key
(v1)"). Ed25519 (after TweetNaCl, public domain) and SHA-512 are in `src/` and shared with
`mkimg` and Theos's updater; they were checked against Python's `cryptography` package and
RFC 8032's test key. See [secureboot/README.md](../secureboot/README.md) for the whole chain
and where the signing key is kept.

## Tested (QEMU, 2026-12-11)

- 64-bit UEFI (OVMF): the development boot folder and the release image (shim, then the
  loader), 1 and 4 cores; Theos's desktop in 9.5-10 s after entering the kernel.
- Secure Boot (OVMF with Microsoft's keys): shim's hash enrolment, then the desktop; a
  changed kernel refused.
- 32-bit UEFI (OVMF built for IA32), 2 cores.
- Old BIOS (SeaBIOS): the release image, the screen at the monitor's 1280x800.
- ARM (QEMU's "virt", AAVMF): under KVM at EL1 (PSCI by HVC), and emulated with EL2
  (`-machine virtualization=on`, PSCI by SMC), 4 cores each.

Not yet tried on real hardware.
