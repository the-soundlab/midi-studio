"""Erzeugt assets/icon.ico und assets/icon_128.rgba ohne externe Bibliotheken (Klaviertasten)."""
import struct, zlib, os

N = 512  # Arbeitsauflösung (wird heruntergerechnet)
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets")


def lerp(a, b, t):
    return a + (b - a) * t


def rounded_rect_alpha(x, y, x0, y0, x1, y1, r):
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    d = ((x - cx) ** 2 + (y - cy) ** 2) ** 0.5 - r
    return max(0.0, min(1.0, 0.5 - d))


def render():
    px = [[(0.0, 0.0, 0.0, 0.0)] * N for _ in range(N)]
    pad, rad = 16, 112
    # Klaviatur: 5 weiße Tasten, 3 schwarze darüber
    kx0, kx1, ky0, ky1 = 86, 426, 150, 420
    white_w = (kx1 - kx0) / 5
    blacks = [1, 2, 4]  # schwarze Taste links von weißer Taste i
    for y in range(N):
        for x in range(N):
            a = rounded_rect_alpha(x + 0.5, y + 0.5, pad, pad, N - pad, N - pad, rad)
            if a <= 0:
                continue
            t = y / N
            r, g, b = lerp(40, 20, t), lerp(36, 18, t), lerp(70, 34, t)
            # weiße Tasten
            for i in range(5):
                x0 = kx0 + i * white_w + 5
                x1 = kx0 + (i + 1) * white_w - 5
                wa = rounded_rect_alpha(x + 0.5, y + 0.5, x0, ky0, x1, ky1, 14)
                if wa > 0:
                    tt = (y - ky0) / (ky1 - ky0)
                    cr, cg, cb = lerp(252, 226, tt), lerp(250, 222, tt), lerp(244, 214, tt)
                    if i == 2:  # gedrückte Taste
                        cr, cg, cb = lerp(255, 236, tt), lerp(200, 150, tt), lerp(90, 50, tt)
                    r, g, b = lerp(r, cr, wa), lerp(g, cg, wa), lerp(b, cb, wa)
            # schwarze Tasten
            for i in blacks:
                cx = kx0 + i * white_w
                ba = rounded_rect_alpha(x + 0.5, y + 0.5, cx - 26, ky0 - 6, cx + 26, ky0 + 160, 10)
                if ba > 0:
                    r, g, b = lerp(r, 28, ba), lerp(g, 26, ba), lerp(b, 40, ba)
            # Notenkopf oben
            d = ((x - 380) ** 2 * 1.0 + ((y - 96) * 1.35) ** 2) ** 0.5
            na = max(0.0, min(1.0, 34.5 - d))
            if na > 0:
                r, g, b = lerp(r, 255, na), lerp(g, 196, na), lerp(b, 72, na)
            if 406 <= x <= 418 and 22 <= y <= 96:
                r, g, b = 255, 196, 72
            px[y][x] = (r, g, b, a)
    return px


def downscale(px, size):
    s = N / size
    out = []
    for ty in range(size):
        row = []
        y0, y1 = int(ty * s), max(int(ty * s) + 1, int((ty + 1) * s))
        for tx in range(size):
            x0, x1 = int(tx * s), max(int(tx * s) + 1, int((tx + 1) * s))
            sr = sg = sb = sa = 0.0
            n = 0
            for yy in range(y0, y1):
                for xx in range(x0, x1):
                    r, g, b, a = px[yy][xx]
                    sr += r * a; sg += g * a; sb += b * a; sa += a
                    n += 1
            if sa > 0:
                row.append((sr / sa, sg / sa, sb / sa, sa / n))
            else:
                row.append((0, 0, 0, 0))
        out.append(row)
    return out


def rgba_bytes(img):
    b = bytearray()
    for row in img:
        for r, g, bl, a in row:
            b += bytes((int(min(255, r) + 0.5), int(min(255, g) + 0.5), int(min(255, bl) + 0.5), int(a * 255 + 0.5)))
    return bytes(b)


def png(img):
    size = len(img)
    raw = bytearray()
    data = rgba_bytes(img)
    for y in range(size):
        raw.append(0)
        raw += data[y * size * 4:(y + 1) * size * 4]

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b""))


def main():
    os.makedirs(OUT, exist_ok=True)
    big = render()
    sizes = [256, 64, 48, 32, 24, 16]
    imgs = {s: downscale(big, s) for s in sizes + [128]}
    pngs = [png(imgs[s]) for s in sizes]
    ico = struct.pack("<HHH", 0, 1, len(sizes))
    off = 6 + 16 * len(sizes)
    for s, p in zip(sizes, pngs):
        ico += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(p), off)
        off += len(p)
    ico += b"".join(pngs)
    open(os.path.join(OUT, "icon.ico"), "wb").write(ico)
    open(os.path.join(OUT, "icon_128.rgba"), "wb").write(rgba_bytes(imgs[128]))
    open(os.path.join(OUT, "icon_256.png"), "wb").write(pngs[0])
    print("ok")


if __name__ == "__main__":
    main()
