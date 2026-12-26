# Genauer Einsatz des MIDI-Tons nach jedem Klick: 2-ms-RMS, erster Wert über der Schwelle
import struct, sys, math

data = open(sys.argv[1], "rb").read()
pos, fmt, samples = 12, None, b""
while pos + 8 <= len(data):
    cid, size = data[pos:pos + 4], struct.unpack("<I", data[pos + 4:pos + 8])[0]
    body = data[pos + 8:pos + 8 + size]
    if cid == b"fmt ":
        fmt = struct.unpack("<HHIIHH", body[:16])
    elif cid == b"data":
        samples = body
    pos += 8 + size + (size & 1)
sr = fmt[2]
n = len(samples) // 4
x = struct.unpack("<%df" % n, samples[: n * 4])
w = sr // 500
rms = [math.sqrt(sum(v * v for v in x[i:i + w]) / w) for i in range(0, n - w, w)]
# Klicks: über 0,02 nach mindestens 0,5 s Ruhe
clicks, last = [], -10**9
for k, r in enumerate(rms):
    if r > 0.02 and k - last > 250:
        clicks.append(k)
    if r > 0.02:
        last = k
noise = sorted(rms)[len(rms) // 4]
thr = max(0.0012, noise * 4)
print("Rauschen %.5f, Schwelle %.4f" % (noise, thr))
for c in clicks:
    lo, hi = c + 200, min(len(rms), c + 600)
    hit = next((k for k in range(lo, hi) if rms[k] > thr), None)
    if hit is None:
        print("Klick %.3f s: kein Ton" % (c * w / sr))
    else:
        d = (hit - c) * w / sr
        print("Klick %.3f s, Ton %.3f s: %.0f ms nach dem Klick, also %.0f ms später als gesendet" % (c * w / sr, hit * w / sr, d * 1000, (d - 0.5) * 1000))
