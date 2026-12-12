# Build Theos for a real PC. (tools/make-usb.sh is the Linux version: keep the two in step.)
#
#   powershell -ExecutionPolicy Bypass -File .\tools\make-usb.ps1
#       -> dist\theos-usb\   files to copy onto a FAT32 USB stick (UEFI PCs)
#       -> dist\theos.img    disk image for Rufus / balenaEtcher (UEFI and old BIOS PCs)
#
#   powershell -ExecutionPolicy Bypass -File .\tools\make-usb.ps1 -CopyTo E:
#       also copies the files onto the FAT32 USB stick at E: (nothing is formatted or deleted)
#
#   powershell -ExecutionPolicy Bypass -File .\tools\make-usb.ps1 -Pi
#       -> dist\theos-pi-usb\ and dist\theos-pi.img: the same for a Raspberry Pi 4 (the 64-bit
#          ARM build with the Pi's UEFI firmware; needs bash, curl and unzip, as in Git for Windows)
param(
    [string]$CopyTo = "",
    [switch]$Pi
)
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
Set-Location $root

$target = if ($Pi) { " --target aarch64-unknown-none" } else { "" }
Write-Host "1/4 Building the kernel (release)..."
$ErrorActionPreference = "Continue"
$out = cmd /c "cargo build --release$target 2>&1"
$code = $LASTEXITCODE
$ErrorActionPreference = "Stop"
if ($code -ne 0) { $out | Write-Host; throw "cargo build failed" }

Write-Host "2/4 Building the image tool..."
Push-Location tools\mkimg
$ErrorActionPreference = "Continue"
$out = cmd /c "cargo build --release 2>&1"
$code = $LASTEXITCODE
$ErrorActionPreference = "Stop"
Pop-Location
if ($code -ne 0) { $out | Write-Host; throw "mkimg build failed" }
$mkimg = "tools\mkimg\target\x86_64-pc-windows-msvc\release\mkimg.exe"

# The kernel goes on the stick without its symbol table (1.6 MB that nothing on the stick
# reads, which matters on older sticks' 64 MiB boot partition). The build's own copy keeps it,
# so `mkimg sym` can still name the functions behind a crash screen's addresses. Then it's
# signed: with Secure Boot on, Theos's boot loader starts only kernels signed with the key it
# carries (made the first time in %USERPROFILE%\.config\theos\kernel-signing.key; see
# secureboot\README.md).
function Copy-Kernel($from, $to) {
    & $mkimg strip $from "$to.unsigned" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "mkimg strip failed" }
    & $mkimg sign-kernel "$to.unsigned" $to
    if ($LASTEXITCODE -ne 0) { throw "mkimg sign-kernel failed" }
    Remove-Item "$to.unsigned"
}

# Theos's own boot loader (loader\, its own workspace) built with cargo arguments $args.
function Build-Loader([string]$cargoArgs) {
    Push-Location loader
    $ErrorActionPreference = "Continue"
    $out = cmd /c "cargo build --release $cargoArgs 2>&1"
    $code = $LASTEXITCODE
    $ErrorActionPreference = "Stop"
    Pop-Location
    if ($code -ne 0) { $out | Write-Host; throw "the boot loader didn't build" }
}

# The UEFI loader for target $t, carrying the key kernels are signed with, at $to.
function Copy-Loader($t, $to) {
    Build-Loader "--target $t"
    & $mkimg sign-loader "loader\target\$t\release\theosboot.efi" $to
    if ($LASTEXITCODE -ne 0) { throw "mkimg sign-loader failed" }
}

if ($Pi) {
    # The Raspberry Pi 4's UEFI firmware (downloaded once by tools/get-pi-firmware.sh).
    $fw = bash -c 'cygpath -w "$(tools/get-pi-firmware.sh)"'
    if ($LASTEXITCODE -ne 0) { throw "getting the Raspberry Pi firmware failed" }
    Write-Host "3/4 Assembling dist\theos-pi-usb ..."
    $stage = "dist\theos-pi-usb"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force "$stage\EFI\BOOT", "$stage\boot" | Out-Null
    Copy-Item -Recurse -Force "$fw\*" "$stage\"
    Copy-Loader aarch64-unknown-uefi "$stage\EFI\BOOT\BOOTAA64.EFI"
    Copy-Kernel target\aarch64-unknown-none\release\theos "$stage\boot\kernel"
    Copy-Item theos.conf "$stage\boot\theos.conf"
    if ((Get-Command bash -ErrorAction SilentlyContinue) -and (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
        bash tools/make-demo-music.sh "$stage/music"
        if ($LASTEXITCODE -ne 0) { throw "making the demo songs failed" }
    }
    bash tools/get-demo-books.sh "$stage/books"
    if ($LASTEXITCODE -ne 0) { throw "getting the demo books failed" }
@"
Theos for the Raspberry Pi 4 - bootable USB files
=================================================
Copy everything in this folder onto a USB stick formatted as FAT32 (an MBR partition of
type 0xEF works best), keeping the folder structure. Plug the stick into the Raspberry Pi 4
(or Pi 400), with no SD card in, a USB keyboard and mouse, and a screen on the HDMI port
next to the power socket, then turn it on.

The Raspberry Pi logo appears first (its UEFI firmware, from github.com/pftf/RPi4), then
Theos. The Pi has no clock that keeps time while it's off: set the time in Settings.

See docs\raspberry-pi.md in the Theos project for the full guide.
"@ | Out-File -Encoding ascii "$stage\THEOS-README.txt"
    Write-Host "4/4 Building dist\theos-pi.img ..."
    & $mkimg piimg dist\theos-pi.img $stage
    if ($LASTEXITCODE -ne 0) { throw "image build failed" }
    & $mkimg check dist\theos-pi.img
    if ($LASTEXITCODE -ne 0) { throw "image check failed" }
    $img = Get-Item dist\theos-pi.img
    Write-Host ""
    Write-Host "Ready:"
    Write-Host "  dist\theos-pi-usb\  copy onto a FAT32 stick"
    Write-Host ("  dist\theos-pi.img   {0:N1} MB, write with Raspberry Pi Imager or balenaEtcher" -f ($img.Length / 1MB))
    exit 0
}

Write-Host "3/4 Assembling dist\theos-usb ..."
$stage = "dist\theos-usb"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force "$stage\EFI\BOOT", "$stage\boot" | Out-Null
# Secure Boot (see secureboot\README.md): the firmware starts shim, shim starts Theos's boot
# loader (with an .sbat section), and the first time shim's key manager adds the loader's
# fingerprint; the loader then checks the kernel's signature.
# THEOS-SECURE-BOOT.efi is the same file at the top of the stick, easy to pick.
. "$PSScriptRoot\secureboot.ps1"
Copy-Item secureboot\shimx64.efi "$stage\EFI\BOOT\BOOTX64.EFI"
Copy-Item secureboot\mmx64.efi "$stage\EFI\BOOT\mmx64.efi"
Copy-Loader x86_64-unknown-uefi "$stage\theosboot.efi"
Invoke-TheosSecureLoader "$stage\theosboot.efi" "$stage\EFI\BOOT\grubx64.efi" $mkimg
Remove-Item "$stage\theosboot.efi"
Copy-Item "$stage\EFI\BOOT\grubx64.efi" "$stage\THEOS-SECURE-BOOT.efi"
# PCs whose 64-bit processor comes with 32-bit UEFI firmware (Bay Trail and Cherry Trail
# tablets and mini PCs, the first Intel Macs) look for this name instead. There's no signed
# shim for them: Secure Boot must be off there.
Copy-Loader i686-unknown-uefi "$stage\EFI\BOOT\BOOTIA32.EFI"
Copy-Kernel target\x86_64-theos\release\theos "$stage\boot\kernel"
# Same boot entry as development, without the test photos.
Copy-Item theos.conf "$stage\boot\theos.conf"
# The demo songs for the Music app (public-domain recordings): made by make-demo-music.sh,
# which needs bash (Git for Windows has it), curl and FFmpeg.
if ((Get-Command bash -ErrorAction SilentlyContinue) -and (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
    bash tools/make-demo-music.sh "$stage/music"
    if ($LASTEXITCODE -ne 0) { throw "making the demo songs failed" }
} else {
    Write-Host "   (demo songs left out: tools/make-demo-music.sh needs bash, curl and FFmpeg)"
}
# The demo books for the Books app (public-domain picture books and classics, most with their pictures).
if (Get-Command bash -ErrorAction SilentlyContinue) {
    bash tools/get-demo-books.sh "$stage/books"
    if ($LASTEXITCODE -ne 0) { throw "getting the demo books failed" }
} else {
    Write-Host "   (demo books left out: tools/get-demo-books.sh needs bash and curl)"
}
# The natural voice for reading aloud (Piper's Kathleen, CC0 data).
if ((Get-Command bash -ErrorAction SilentlyContinue) -and (Get-Command python3 -ErrorAction SilentlyContinue)) {
    $voices = "$stage/voices"
    bash tools/get-voice.sh "$voices"
    if ($LASTEXITCODE -ne 0) { Write-Host "   (natural voice left out: tools/get-voice.sh failed)" }
    Remove-Item -Recurse -Force "$voices/venv" -ErrorAction SilentlyContinue
} else {
    Write-Host "   (natural voice left out: tools/get-voice.sh needs bash, curl and python3)"
}
@"
Theos - bootable USB files
==========================
Copy everything in this folder (EFI, boot, music and books) onto a USB stick formatted as FAT32,
keeping the folder structure. Then boot the PC from the stick.

Secure Boot can stay on. The first time, a blue screen says "Verification failed":
press Enter, then any key. In "Shim UEFI key management" choose "Enroll hash from disk",
the stick (THEOSBOOT), then THEOS-SECURE-BOOT.efi, then "Yes", then "Reboot".
After that Theos starts normally.

See docs\real-pc-guide.md in the Theos project for the full guide.
"@ | Out-File -Encoding ascii "$stage\THEOS-README.txt"

Write-Host "4/4 Building dist\theos.img ..."
& $mkimg usbimg dist\theos.img $stage
if ($LASTEXITCODE -ne 0) { throw "image build failed" }
# Make the image bootable on legacy BIOS PCs too: the boot loader's two BIOS stages.
Build-Loader "--target i686-theos-bios.json --features bios --bin theosboot-bios --bin theosboot-mbr"
& $mkimg bios-install dist\theos.img loader\target\i686-theos-bios\release\theosboot-mbr loader\target\i686-theos-bios\release\theosboot-bios
if ($LASTEXITCODE -ne 0) { throw "mkimg bios-install failed" }
& $mkimg check dist\theos.img
if ($LASTEXITCODE -ne 0) { throw "image check failed" }

if ($CopyTo) {
    $letter = $CopyTo.TrimEnd(':', '\') + ":"
    $disk = Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='$letter'"
    if (-not $disk) { throw "No drive $letter found." }
    if ($disk.DriveType -ne 2) { throw "$letter is not a removable drive; refusing to copy." }
    if ($disk.FileSystem -ne "FAT32") { throw "$letter is formatted as $($disk.FileSystem). Format it as FAT32 first (this script never formats)." }
    Write-Host "Copying Theos onto $letter ..."
    Copy-Item -Recurse -Force "$stage\*" "$letter\"
    Write-Host "Done. Safely eject $letter, then boot the PC from it."
}

$img = Get-Item dist\theos.img
Write-Host ""
Write-Host "Ready:"
Write-Host "  dist\theos-usb\   copy onto a FAT32 stick (UEFI PCs)"
Write-Host ("  dist\theos.img    {0:N1} MB, write with Rufus or balenaEtcher (UEFI + BIOS)" -f ($img.Length / 1MB))
