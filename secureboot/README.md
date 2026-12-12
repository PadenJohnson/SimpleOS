# Secure Boot

What Theos needs to start on PCs with Secure Boot on: Microsoft-signed shim and its key
manager (from Fedora), the SBAT data Theos's boot loader carries, and a signature on every
kernel. Theos starts like this:

1. The PC's firmware starts **shim** (`EFI/BOOT/BOOTX64.EFI`). Shim is signed by Microsoft,
   so every PC that trusts Microsoft's third-party UEFI key starts it.
2. Shim starts **Theos's boot loader** ([`loader/`](../loader), `EFI/BOOT/grubx64.efi`, the
   name shim looks for). It carries an `.sbat` section (`sbat.csv`, added by
   `mkimg add-sbat`), which shim requires.
3. The first time, shim doesn't know the loader, so it opens its key manager (MokManager,
   `EFI/BOOT/mmx64.efi`): choose **Enroll hash from disk**, pick `THEOS-SECURE-BOOT.efi` (the
   same file as `grubx64.efi`, at the top of the stick), Continue, Yes, Reboot. From then on
   Theos just starts.
4. The loader sees that Secure Boot is on and starts the kernel (`boot/kernel`) only if it
   carries a valid signature by the key built into the loader. Otherwise it stops with a
   message saying why (not signed, signed by someone else, or changed since it was signed).

So the chain stays checked all the way to Theos itself, and the fingerprint shim keeps is the
loader's alone: a new Theos (a new kernel) needs no new approval, only a new boot loader
does, which should be rare.

Why a fingerprint and not a signing key for the loader: when shim approves the next program
by a key, it requires that program to have the kernel checked by shim too (shim's own check
only understands Windows-style programs, and Theos's kernel is an ELF file), and halts with
"Bootloader has not verified loaded image" otherwise; programs approved by fingerprint are
exempt. Theos's loader does its own checking instead.

## The kernel's signature

The last 128 bytes of a signed kernel file are its signature: "THEOSSIG", how many bytes
before it are signed (the whole kernel), the Ed25519 public key it was signed with, and the
Ed25519 signature (RFC 8032). Nothing in an ELF file points past its end, so loaders that
don't know about it (Limine, on sticks made before Theos had its own loader) start the kernel
as before. The format is in [`loader/src/signed.rs`](../loader/src/signed.rs); Ed25519 and
SHA-512 are in `loader/src/` too, shared by the loader, `mkimg` and Theos itself.

- `tools/make-usb.sh` (and `.ps1`) sign the kernel (`mkimg sign-kernel`) and write the
  public key into the loader (`mkimg sign-loader`, after the mark "Theos kernel signing key
  (v1)").
- The secret key lives on the computer that builds Theos, never in the repository:
  `~/.config/theos/kernel-signing.key` (32 bytes; `%USERPROFILE%\.config\theos\` on
  Windows, or wherever `THEOS_SIGNING_KEY` says). `mkimg` makes one the first time. **Keep a
  copy somewhere safe:** sticks made with a key start, with Secure Boot on, only kernels
  signed with that key. A lost key means a new boot loader (a new key in it), and every PC
  with Secure Boot on would have to approve the new loader's fingerprint once more.
- `mkimg check-signature <kernel> <loader.efi>` says whether a kernel is signed with the key
  a loader carries.
- Theos's own updater (Settings, from a USB drive) refuses a kernel signed with a different
  key from the one the installed loader carries, since that computer couldn't start it with
  Secure Boot on.

The settings file (`boot/theos.conf`: which kernel, its command line, the photos loaded with
it, the screen resolution) and those photos aren't signed: they choose among what the signed
kernel does, and can't change its code.

## Tests

`./test.sh --secure-boot --reset-secure-boot --boot-stick <copy of dist/theos.img>` boots
with Fedora's or Debian's OVMF Secure Boot firmware and Microsoft's keys. The first start
stops in shim's key manager; it was driven with `--events` and its screens read from the
serial log (one arrow key is lost after the first Enter, so three "down"s reach "Enroll hash
from disk"):

    --seconds 30 --events key:ret wait:3000 key:down wait:1000 key:down wait:1000 key:down
    wait:1000 key:ret wait:4000 key:ret wait:4000 key:down wait:1000 key:down wait:1000
    key:ret wait:4000 key:down wait:1000 key:ret wait:3000 key:down wait:1000 key:ret
    wait:3000 key:ret wait:70000

(Enter at "Verification failed", "Enroll hash from disk", the stick, THEOS-SECURE-BOOT.efi
(third), Continue, Yes, Reboot.) Theos then reached its desktop. The next start, without
`--reset-secure-boot`, keeps the approval; with one byte of the kernel's build tag changed,
the loader stopped with "Secure Boot is on, and this Theos kernel's signature doesn't match
it (the file was changed or damaged)" (2026-12-11).

## Files

| File | What it is |
|---|---|
| `shimx64.efi` | shim 15.8, signed by Microsoft, from Fedora 43's `shim-x64-15.8-3.x86_64.rpm` (`/boot/efi/EFI/fedora/shimx64.efi`) |
| `mmx64.efi` | MokManager from the same package |
| `sbat.csv` | The SBAT data added to Theos's boot loader |

Downloaded 2026-11-21 from https://mirrors.mit.edu/fedora/linux/releases/43/Everything/x86_64/os/Packages/s/shim-x64-15.8-3.x86_64.rpm
(rpm SHA-256 `b6602bf8420e56de84653c476bf25f6e26dd28a9ed3487d38cf0900ae008750a`).

SHA-256 of the files here:

    4773d74d87c2371a25883b59a3b6d98d157de46933676706d215015b1130f2d1  shimx64.efi
    83a49149f5a7060d0de43de3a0c683d99f3c58c418ab651ac9c254b4efaef0b8  mmx64.efi

shim is open source under a BSD-style licence: https://github.com/rhboot/shim
(source: Fedora's `shim` package, https://src.fedoraproject.org/rpms/shim).

Theos's boot loader is under the MIT licence (unlike the rest of Theos, GPL-3.0), so that a
copy of it could one day be offered to Microsoft for signing, and shim left out.
