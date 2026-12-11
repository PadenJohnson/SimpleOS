#!/usr/bin/env bash
# Download the natural voice the USB image carries for reading aloud: Piper's "Kathleen"
# (US English, 16 kHz, trained by the Piper project on the Kathleen dataset, which is CC0),
# from huggingface.co/rhasspy/piper-voices. The model is stored at half precision (32 MB
# instead of 63 MB: the same voice, to within 38 dB) with onnxconverter-common in a Python
# virtual environment of its own. Kept in ~/.cache/theos-voices (or the folder given);
# tools/make-usb.sh puts it in the image's voices/ folder, where Theos finds it.
#   tools/get-voice.sh [folder]
set -euo pipefail
out=${1:-${THEOS_VOICES:-$HOME/.cache/theos-voices}}
name=en_US-kathleen-low
url=https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/kathleen/low/$name
mkdir -p "$out"
if [ -s "$out/$name.onnx" ] && [ -s "$out/$name.onnx.json" ] && [ -s "$out/CREDITS.txt" ]; then
  exit 0
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -sfL --retry 3 -o "$tmp/full.onnx" "$url.onnx"
curl -sfL --retry 3 -o "$tmp/$name.onnx.json" "$url.onnx.json"
grep -q '"phoneme_id_map"' "$tmp/$name.onnx.json" || { echo "get-voice.sh: the voice's .json isn't right" >&2; exit 1; }
[ "$(stat -c %s "$tmp/full.onnx")" -gt 50000000 ] || { echo "get-voice.sh: the voice's download is too small" >&2; exit 1; }
venv=$out/venv
if [ ! -x "$venv/bin/python" ]; then
  python3 -m venv "$venv"
  "$venv/bin/pip" install -q onnx onnxconverter-common
fi
"$venv/bin/python" -W ignore - "$tmp/full.onnx" "$tmp/$name.onnx" <<'PY'
import sys, onnx
from onnxconverter_common import float16
m = onnx.load(sys.argv[1])
onnx.save(float16.convert_float_to_float16(m, keep_io_types=True), sys.argv[2])
PY
cat > "$tmp/CREDITS.txt" <<'TXT'
en_US-kathleen-low: a Piper text-to-speech voice (https://github.com/rhasspy/piper, MIT
licence), from https://huggingface.co/rhasspy/piper-voices (en/en_US/kathleen/low).
Trained on the Kathleen dataset (https://github.com/rhasspy/dataset-voice-kathleen, CC0).
Stored here at half precision. Theos reads any Piper voice put in this folder (the .onnx
file and its .onnx.json).
TXT
mv "$tmp/$name.onnx" "$tmp/$name.onnx.json" "$tmp/CREDITS.txt" "$out/"
