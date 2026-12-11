# Secure Boot for Theos's boot loader.
#
# Theos starts under Secure Boot through shim (Microsoft-signed, from Fedora; in
# secureboot\), which starts Limine. Shim only starts programs that carry an ".sbat"
# section, so Limine gets one here.
#
# The first time a PC starts Theos with Secure Boot on, shim's key manager asks once to add
# the fingerprint (hash) of Theos's boot loader: "Enroll hash from disk", then pick
# THEOS-SECURE-BOOT.efi on the stick. (Enrolling a signing key instead doesn't work: shim
# then requires the loader to have the kernel checked by shim, which Limine doesn't do, and
# halts with "Bootloader has not verified loaded image".) The fingerprint only changes when
# Limine itself is updated, not when Theos is.
#
#   . .\tools\secureboot.ps1 ; Invoke-TheosSecureLoader <limine BOOTX64.EFI> <out.efi> <mkimg>

$script:TheosRoot = Split-Path $PSScriptRoot

function Invoke-TheosSecureLoader([string]$In, [string]$Out, [string]$MkImg) {
    & $MkImg add-sbat $In $Out (Join-Path $TheosRoot "secureboot\sbat.csv")
    if ($LASTEXITCODE -ne 0) { throw "adding the SBAT section failed" }
}
