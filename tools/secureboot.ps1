# Secure Boot for Theos's boot loader.
#
# Theos starts under Secure Boot through shim (Microsoft-signed, from Fedora; in
# secureboot\), which starts Theos's own boot loader. Shim only starts programs that carry an
# ".sbat" section, so the loader gets one here.
#
# The first time a PC starts Theos with Secure Boot on, shim's key manager asks once to add
# the fingerprint (hash) of Theos's boot loader: "Enroll hash from disk", then pick
# THEOS-SECURE-BOOT.efi on the stick. The loader then starts only kernels signed with the key
# it carries (mkimg sign-loader, sign-kernel), so updating Theos doesn't change the
# fingerprint; only a new boot loader does.
#
#   . .\tools\secureboot.ps1 ; Invoke-TheosSecureLoader <theosboot.efi> <out.efi> <mkimg>

$script:TheosRoot = Split-Path $PSScriptRoot

function Invoke-TheosSecureLoader([string]$In, [string]$Out, [string]$MkImg) {
    & $MkImg add-sbat $In $Out (Join-Path $TheosRoot "secureboot\sbat.csv")
    if ($LASTEXITCODE -ne 0) { throw "adding the SBAT section failed" }
}
