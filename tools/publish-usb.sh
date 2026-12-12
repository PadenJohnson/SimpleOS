#!/usr/bin/env bash
# Publish the USB images on GitHub, as the release "latest" (its files replaced each time): the
# PC's and the Raspberry Pi 4's. Run by the pre-push hook (.githooks/pre-push) after
# tools/make-usb.sh and tools/make-usb.sh --pi; needs the gh CLI, logged in (gh auth login).
#
#   tools/publish-usb.sh pack <commit>     compress dist/'s images and folders (the hook does this
#                                          while the boot tests run)
#   tools/publish-usb.sh upload <commit>   upload dist/ (built from <commit>) to the release
#                                          (packing first, unless pack already did)
#   tools/publish-usb.sh retag <commit>    once <commit> is on GitHub, point the release's tag at it
set -euo pipefail
cd "$(dirname "$0")/.."

action=${1:?usage: publish-usb.sh pack|upload|retag <commit>}
sha=${2:?usage: publish-usb.sh pack|upload|retag <commit>}
tag=latest
# owner/name from the origin remote (https://github.com/o/r(.git) or git@github.com:o/r(.git)).
repo=$(git remote get-url origin | sed -E 's#^(https://github.com/|git@github.com:)##; s#\.git$##')

# The images are mostly empty space and already-compressed files (films, photos, songs,
# books). xz's level 0 and zip's level 1: on the 1.3 GB image with the Family Pack, 3.5 minutes
# instead of 6.5 at level 3 for a file 0.7% bigger (1112 MB against 1104); the zip 17 s instead
# of 39 for 1% more. The zips (for copying onto a stick by hand) leave the Family Pack out:
# it's a download of its own for them.
pack() {
  (cd dist && rm -f theos-usb.zip theos.img.xz theos-pi-usb.zip theos-pi.img.xz SHA256SUMS.txt &&
    zip -qr -1 theos-usb.zip theos-usb -x 'theos-usb/family/*' && xz -T0 -0 -k theos.img &&
    zip -qr -1 theos-pi-usb.zip theos-pi-usb -x 'theos-pi-usb/family/*' && xz -T0 -0 -k theos-pi.img &&
    sha256sum theos.img.xz theos-usb.zip theos-pi.img.xz theos-pi-usb.zip > SHA256SUMS.txt)
}

case "$action" in
pack)
  pack
  ;;
upload)
  [ "$(cat dist/BUILD 2>/dev/null)" = "$sha" ] || {
    echo "dist/theos.img wasn't built from $sha with a clean tree (dist/BUILD: $(cat dist/BUILD 2>/dev/null || echo none)). Run tools/make-usb.sh." >&2
    exit 1
  }
  [ "$(cat dist/BUILD-pi 2>/dev/null)" = "$sha" ] || {
    echo "dist/theos-pi.img wasn't built from $sha with a clean tree (dist/BUILD-pi: $(cat dist/BUILD-pi 2>/dev/null || echo none)). Run tools/make-usb.sh --pi." >&2
    exit 1
  }
  # Packed already (by `pack`, after both images were made)? Else now.
  if ! [ dist/SHA256SUMS.txt -nt dist/theos.img ] || ! [ dist/SHA256SUMS.txt -nt dist/theos-pi.img ]; then
    pack
  fi
  short=${sha:0:7}
  notes=$(cat <<EOF
The newest Theos for a real PC, built from commit $short ($(git log -1 --format=%cs "$sha")): $(git log -1 --format=%s "$sha")

- **theos.img.xz**: write it to a USB stick with balenaEtcher or Rufus (DD Image mode), which take the compressed file as it is, then boot the PC from the stick. Works on UEFI and old BIOS PCs, and keeps your photo library on the stick. The Family Pack comes with it: public-domain photos, cartoons and films, songs and picture books, in Photos, Videos, Music and Books from the first start (a stick of 4 GB or more).
- **theos-usb.zip**: or unzip it onto a stick formatted as FAT32 (UEFI PCs only; the Family Pack is its own download).
- **theos-pi.img.xz**: the same for a **Raspberry Pi 4** (or Pi 400): write it to a USB stick with Raspberry Pi Imager or balenaEtcher and start the Pi from it (see docs/raspberry-pi.md). New, not yet tried on a real Pi.
- **theos-pi-usb.zip**: or unzip it onto a FAT32 stick for the Pi (the Family Pack is its own download).
- **SHA256SUMS.txt**: checksums of the files.

Secure Boot can stay on: the first time, approve Theos once in the blue shim screen (see docs/real-pc-guide.md).

This release is replaced automatically every time new work is pushed.
EOF
)
  if ! gh release view "$tag" -R "$repo" >/dev/null 2>&1; then
    # The new commit isn't on GitHub yet; start the tag at main and move it with "retag".
    gh release create "$tag" -R "$repo" --target main --title "Theos USB image (latest)" --notes "$notes" --latest
  else
    gh release edit "$tag" -R "$repo" --title "Theos USB image (latest)" --notes "$notes"
  fi
  gh release upload "$tag" -R "$repo" --clobber dist/theos.img.xz dist/theos-usb.zip dist/theos-pi.img.xz dist/theos-pi-usb.zip dist/SHA256SUMS.txt
  # The uncompressed image from before is no longer offered, nor the files named Solon before
  # Theos was renamed.
  for old in theos.img solon.img solon.img.xz solon-usb.zip solon-pi.img.xz solon-pi-usb.zip; do
    gh release delete-asset "$tag" "$old" -R "$repo" -y >/dev/null 2>&1 || true
  done
  echo "Published: https://github.com/$repo/releases/tag/$tag"
  ;;
retag)
  # Wait (up to 10 minutes) for the push to land, then move the tag.
  for _ in $(seq 120); do
    if git ls-remote origin refs/heads/main | grep -q "^$sha"; then
      gh api -X PATCH "repos/$repo/git/refs/tags/$tag" -f sha="$sha" -F force=true >/dev/null
      echo "tag $tag -> $sha"
      exit 0
    fi
    sleep 5
  done
  echo "$sha didn't reach GitHub within 10 minutes; tag $tag not moved" >&2
  exit 1
  ;;
*) echo "usage: publish-usb.sh pack|upload|retag <commit>" >&2; exit 2 ;;
esac
