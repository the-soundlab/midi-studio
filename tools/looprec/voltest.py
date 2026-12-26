"""Test-MIDI erzeugen (mk) oder Loopback-Aufnahme auswerten (an).
  python voltest.py mk aus.mid
  python voltest.py an aufnahme.wav name:start:ende ...
"""
import struct
import sys

import numpy as np


def vlq(n):
    b = [n & 0x7F]
    n >>= 7
    while n:
        b.insert(0, (n & 0x7F) | 0x80)
        n >>= 7
    return bytes(b)


def mk(path):
    ev = bytearray()

    def put(dt, *d):
        ev.extend(vlq(dt))
        ev.extend(bytes(d))

    put(0, 0xC0, 19)          # Kirchenorgel: gleichbleibender Pegel
    put(0, 0xC1, 48)          # Streicher
    put(0, 0xB0, 7, 90)
    put(0, 0xB1, 7, 90)
    for k in (60, 64, 67):
        put(0, 0x90, k, 64)
    put(0, 0x91, 48, 64)
    put(480 * 36, 0x80, 60, 0)  # 18 s bei 120 BPM (480 Ticks = 0,5 s)
    for k in (64, 67):
        put(0, 0x80, k, 0)
    put(0, 0x81, 48, 0)
    put(480, 0xFF, 0x2F, 0)
    trk = b"MTrk" + struct.pack(">I", len(ev)) + bytes(ev)
    open(path, "wb").write(b"MThd" + struct.pack(">IHHH", 6, 0, 1, 480) + trk)


def read_float_wav(path):
    b = open(path, "rb").read()
    i = 12
    ch = sr = None
    while i < len(b):
        cid, size = b[i:i + 4], struct.unpack("<I", b[i + 4:i + 8])[0]
        if cid == b"fmt ":
            _, ch, sr = struct.unpack("<HHI", b[i + 8:i + 16])
        elif cid == b"data":
            x = np.frombuffer(b[i + 8:i + 8 + size], dtype="<f4")
            return x.reshape(-1, ch), sr
        i += 8 + size + (size & 1)
    raise SystemExit("keine Daten")


def db(x):
    r = float(np.sqrt(np.mean(np.square(x)))) if len(x) else 0.0
    return 20 * np.log10(r) if r > 1e-9 else -180.0


def an(path, wins):
    x, sr = read_float_wav(path)
    print(f"{len(x) / sr:.1f} s, {sr} Hz")
    line = []
    for t in np.arange(0, len(x) / sr, 0.5):
        line.append(f"{t:4.1f}:{db(x[int(t * sr):int((t + 0.5) * sr)]):6.1f}")
    for k in range(0, len(line), 8):
        print("  ".join(line[k:k + 8]))
    for w in wins:
        name, a, e = w.split(":")
        print(f"{name}: {db(x[int(float(a) * sr):int(float(e) * sr)]):.1f} dBFS")


if __name__ == "__main__":
    if sys.argv[1] == "mk":
        mk(sys.argv[2])
    else:
        an(sys.argv[2], sys.argv[3:])
