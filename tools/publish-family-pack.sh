#!/usr/bin/env bash
# Publish the Theos Family Pack (dist/theos-family-pack.zip, from tools/make-family-pack.py) on
# GitHub as the release "family-pack": a download of its own beside the USB images, published
# once and again only when its contents change (not on every push, as the images are).
#   tools/publish-family-pack.sh
set -euo pipefail
cd "$(dirname "$0")/.."

zip=dist/theos-family-pack.zip
[ -f "$zip" ] || { echo "no $zip: run tools/make-family-pack.py first" >&2; exit 1; }
tag=family-pack
repo=$(git remote get-url origin | sed -E 's#^(https://github.com/|git@github.com:)##; s#\.git$##')
mb=$(( $(stat -c %s "$zip") / 1000000 ))
count() { unzip -Z1 "$zip" | grep -c "^$1/.*\.\($2\)$" || true; }
notes=$(cat <<EOF
Cartoons and short films, songs and music, photos and children's books with their pictures, for Theos: $(count Videos 'mp4') films, $(count Music 'mp3\|ogg\|oga\|opus\|flac') songs and pieces of music, $(count Photos 'jpg\|jpeg\|JPG\|png') photos and $(count Books epub) books, all in the public domain in the US (or given to it, CC0). Where each one comes from is in CREDITS.txt in its folder.

- **theos-family-pack.zip** ($mb MB): copy its four folders (Photos, Videos, Music, Books) onto a USB stick and plug it in: Videos, Music and Books play and show what's on it, and Photos' Import brings the photos in. To keep everything on the computer, copy the folders into Theos storage with Files.

The Theos USB image itself is in the release "latest".
EOF
)
if ! gh release view "$tag" -R "$repo" >/dev/null 2>&1; then
  gh release create "$tag" -R "$repo" --target main --title "Theos Family Pack" --notes "$notes" --latest=false
else
  gh release edit "$tag" -R "$repo" --title "Theos Family Pack" --notes "$notes" --latest=false
fi
gh release upload "$tag" -R "$repo" --clobber "$zip"
echo "Published: https://github.com/$repo/releases/tag/$tag"
