#!/usr/bin/env python3
"""What the speech recogniser hears in a WAV file (any rate, mono or stereo):
hear.py <model dir> file.wav  (run with the Vosk venv's python)"""
import json, sys, wave
import numpy as np
from vosk import Model, KaldiRecognizer, SetLogLevel
SetLogLevel(-1)
raw = open(sys.argv[2], "rb").read()
if raw[4:8] == b"\0\0\0\0":
    # QEMU's capture of a run that was stopped: the header's sizes were never filled in.
    import struct
    ch, sr = struct.unpack("<HI", raw[22:28])
    x = np.frombuffer(raw[44:len(raw) - (len(raw) - 44) % 2], dtype=np.int16).astype(float)
else:
    w = wave.open(sys.argv[2]); sr = w.getframerate(); ch = w.getnchannels()
    x = np.frombuffer(w.readframes(w.getnframes()), dtype=np.int16).astype(float)
x = x[: len(x) - len(x) % ch]
if ch > 1: x = x.reshape(-1, ch).mean(axis=1)
print(f"{len(x)/sr:.1f} s, peak {np.abs(x).max():.0f}")
if sr != 16000:
    t = np.arange(0, len(x), sr / 16000); x = np.interp(t, np.arange(len(x)), x)
rec = KaldiRecognizer(Model(sys.argv[1]), 16000)
rec.AcceptWaveform(x.astype(np.int16).tobytes())
print("heard:", json.loads(rec.FinalResult()).get("text", ""))
