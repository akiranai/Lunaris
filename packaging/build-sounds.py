#!/usr/bin/env python3
"""Generate Lunaris's alert chimes: original synthesised tones, stdlib only.

Writes disk.wav, heat.wav, memory.wav and health.wav next to this script, in
sounds/. 44.1 kHz, mono, 16-bit, each under 1.2 seconds.
"""
import math
import os
import struct
import wave

RATE = 44100


def tone(freq, dur, amp=0.5, decay=6.0, harmonics=((1, 1.0), (2, 0.3), (3, 0.1))):
    """A soft bell-like tone: a few harmonics under a fast attack and an exponential decay."""
    n = int(RATE * dur)
    out = []
    for i in range(n):
        t = i / RATE
        env = min(1.0, t / 0.008) * math.exp(-decay * t) * min(1.0, (dur - t) / 0.02)
        s = sum(w * math.sin(2 * math.pi * freq * h * t) for h, w in harmonics)
        out.append(amp * env * s / sum(w for _, w in harmonics))
    return out


def mix(parts, total):
    """Lay (start_seconds, samples) parts onto a silent track."""
    buf = [0.0] * int(RATE * total)
    for start, samples in parts:
        o = int(RATE * start)
        for i, v in enumerate(samples):
            if o + i < len(buf):
                buf[o + i] += v
    return buf


SOUNDS = {
    # two soft tones, falling
    "disk": mix([(0.0, tone(660, 0.45, decay=5)), (0.35, tone(494, 0.7, decay=5))], 1.1),
    # three quick rising pulses
    "heat": mix([(0.0, tone(523, 0.16, decay=14)), (0.2, tone(659, 0.16, decay=14)), (0.4, tone(784, 0.3, decay=12))], 0.8),
    # one low double-knock
    "memory": mix([(0.0, tone(110, 0.25, 0.8, 18, ((1, 1.0), (2, 0.5)))), (0.22, tone(98, 0.35, 0.8, 16, ((1, 1.0), (2, 0.5))))], 0.7),
    # slow two-note bell (reserved for version 2)
    "health": mix([(0.0, tone(784, 0.6, decay=4, harmonics=((1, 1.0), (2.76, 0.4), (5.4, 0.15)))), (0.5, tone(1047, 0.7, decay=4, harmonics=((1, 1.0), (2.76, 0.4), (5.4, 0.15))))], 1.15),
}


def write(path, samples):
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1.0, min(1.0, v)) * 32767)) for v in samples))


if __name__ == "__main__":
    out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "sounds")
    os.makedirs(out, exist_ok=True)
    for name, samples in SOUNDS.items():
        write(os.path.join(out, name + ".wav"), samples)
        print(f"{name}.wav  {len(samples) / RATE:.2f} s")
