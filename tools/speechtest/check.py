#!/usr/bin/env python3
"""How understandable Solon's voice is: each sentence is spoken by speechtest and written down
by an offline speech recogniser (Vosk, small English model); prints what was heard and the
word error rate. Usage: check.py <vosk venv python> <model dir> [--higher] [--slow]
(run with the venv's python: ~/.cache/solon-asr/venv/bin/python check.py ~/.cache/solon-asr/vosk-model-small-en-us-0.15)
The natural voice: add --neural ~/.cache/solon-voices/en_US-kathleen-low.onnx (tools/get-voice.sh).
Measured 2026-12-04: built-in voice 48.2% of words misheard; natural voice (Kathleen) 8.3%;
Piper's own engine with espeak-ng's phonemes 9.3%."""
import json, subprocess, sys, wave, os, re, tempfile

SENTENCES = [
    "The birch canoe slid on the smooth planks.",
    "Glue the sheet to the dark blue background.",
    "It's easy to tell the depth of a well.",
    "These days a chicken leg is a rare dish.",
    "Rice is often served in round bowls.",
    "The juice of lemons makes fine punch.",
    "The box was thrown beside the parked truck.",
    "The hogs were fed chopped corn and garbage.",
    "Four hours of steady work faced us.",
    "A large size in stockings is hard to sell.",
    "The boy was there when the sun rose.",
    "A rod is used to catch pink salmon.",
    "The source of the huge river is the clear spring.",
    "Kick the ball straight and follow through.",
    "Help the woman get back to her feet.",
    "A pot of tea helps to pass the evening.",
    "Smoky fires lack flame and heat.",
    "The soft cushion broke the man's fall.",
    "The salt breeze came across from the sea.",
    "The girl at the booth sold fifty bonds.",
    "The small pup gnawed a hole in the sock.",
    "The fish twisted and turned on the bent hook.",
    "Press the pants and sew a button on the vest.",
    "The swan dive was far short of perfect.",
    "The beauty of the view stunned the young boy.",
    "Two blue fish swam in the tank.",
    "Her purse was full of useless trash.",
    "The colt reared and threw the tall rider.",
    "It snowed, rained, and hailed the same morning.",
    "Read verse out loud for pleasure.",
    "Hoist the load to your left shoulder.",
    "Take the winding path to reach the lake.",
    "Note closely the size of the gas tank.",
    "Wipe the grease off his dirty face.",
    "Mend the coat before you go out.",
    "The wrist was badly strained and hung limp.",
    "The stray cat gave birth to kittens.",
    "The young girl gave no clear response.",
    "The meal was cooked before the bell rang.",
    "What joy there is in living.",
]

def words(s):
    return re.sub(r"[^a-z' ]", " ", s.lower()).split()

def wer(ref, hyp):
    r, h = words(ref), words(hyp)
    d = [[0] * (len(h) + 1) for _ in range(len(r) + 1)]
    for i in range(len(r) + 1): d[i][0] = i
    for j in range(len(h) + 1): d[0][j] = j
    for i in range(1, len(r) + 1):
        for j in range(1, len(h) + 1):
            d[i][j] = min(d[i-1][j] + 1, d[i][j-1] + 1, d[i-1][j-1] + (r[i-1] != h[j-1]))
    return d[len(r)][len(h)], len(r)

def main():
    from vosk import Model, KaldiRecognizer, SetLogLevel
    SetLogLevel(-1)
    model = Model(sys.argv[1])
    extra = sys.argv[2:]
    here = os.path.dirname(os.path.abspath(__file__))
    exe = os.path.join(here, "target/aarch64-unknown-linux-gnu/release/speechtest")
    errs = total = 0
    tmp = tempfile.mkdtemp()
    for k, s in enumerate(SENTENCES):
        path = os.path.join(tmp, f"s{k}.wav")
        subprocess.run([exe, path, s] + extra, check=True, stderr=subprocess.DEVNULL)
        w = wave.open(path, "rb")
        rec = KaldiRecognizer(model, w.getframerate())
        while True:
            data = w.readframes(4000)
            if not data: break
            rec.AcceptWaveform(data)
        heard = json.loads(rec.FinalResult()).get("text", "")
        e, n = wer(s, heard)
        errs += e; total += n
        print(f"{e:2}/{n:2}  {s}\n        heard: {heard}")
    print(f"word error rate: {100 * errs / total:.1f}%  ({errs} of {total})")

main()
