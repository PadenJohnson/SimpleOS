#!/usr/bin/env python3
"""A WAV file's spectrogram and loudness as a PNG (to look at the voice): spectro.py in.wav out.png"""
import sys, wave
import numpy as np
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
w = wave.open(sys.argv[1]); sr = w.getframerate()
x = np.frombuffer(w.readframes(w.getnframes()), dtype=np.int16).astype(float)
fig, ax = plt.subplots(2, 1, figsize=(14, 7), sharex=True, gridspec_kw={"height_ratios": [3, 1]})
ax[0].specgram(x, NFFT=512, Fs=sr, noverlap=448, cmap="magma", vmin=-20)
ax[0].set_ylim(0, 6000)
hop = sr // 200
env = [np.sqrt(np.mean(x[i:i+hop]**2)) for i in range(0, len(x), hop)]
ax[1].plot(np.arange(len(env)) * hop / sr, env)
plt.tight_layout(); plt.savefig(sys.argv[2], dpi=70)
