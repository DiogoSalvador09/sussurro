"""Generate Sussurro's icons ("Calm").

    python assets/make_icons.py            # writes the .ico/.png files next to this script
    python assets/make_icons.py --sheet X  # also writes a 4x contact sheet to X

A near-black squircle tile holding a white disc with one quiet black wave
through it: a whisper rather than a shout. Each size is drawn on its own
(supersampled, then downscaled); at 16-24 px the disc grows and the wave
thickens so it still reads in the tray.

Outputs: icon.ico, icon-recording.ico (red disc, for the tray while recording),
icon-256.png, icon-512.png.
"""

import struct
import sys
from io import BytesIO
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent

TILE = (0x11, 0x11, 0x11, 255)
WHITE = (0xFF, 0xFF, 0xFF, 255)
RED = (0xE5, 0x48, 0x4D, 255)

ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 256]

SS = 8  # supersampling factor


def inset(size: int) -> int:
    """Transparent margin around the tile."""
    if size <= 32:
        return 0
    if size <= 48:
        return 1
    return size // 32


def squircle_mask(size: int, m: int) -> Image.Image:
    """Superellipse tile (n=5), antialiased via supersampling."""
    big = size * SS * 2
    t0 = m * SS * 2
    t1 = big - m * SS * 2
    half = (t1 - t0) / 2
    cx = cy = big / 2
    n = 5.0
    pts = []
    steps = 720
    import math

    for i in range(steps):
        a = 2 * math.pi * i / steps
        c, s = math.cos(a), math.sin(a)
        x = cx + half * (abs(c) ** (2 / n)) * (1 if c >= 0 else -1)
        y = cy + half * (abs(s) ** (2 / n)) * (1 if s >= 0 else -1)
        pts.append((x, y))
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).polygon(pts, fill=255)
    return mask.resize((size, size), Image.LANCZOS)


def tile(size: int) -> Image.Image:
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    solid = Image.new("RGBA", (size, size), TILE)
    img.paste(solid, (0, 0), squircle_mask(size, inset(size)))
    return img


def bezier(p0, p1, p2, p3, steps=200):
    pts = []
    for i in range(steps + 1):
        t = i / steps
        u = 1 - t
        x = u**3 * p0[0] + 3 * u * u * t * p1[0] + 3 * u * t * t * p2[0] + t**3 * p3[0]
        y = u**3 * p0[1] + 3 * u * u * t * p1[1] + 3 * u * t * t * p2[1] + t**3 * p3[1]
        pts.append((x, y))
    return pts


def calm(size: int, disc) -> Image.Image:
    """The disc and its wave, in a 100-unit box mapped onto the tile."""
    small = size <= 24
    radius = 36 if small else 30  # disc radius, in units
    width = 13 if small else 7  # wave thickness, in units
    amp = 9 if small else 12  # wave height, in units
    big = size * SS
    k = big / 100.0
    layer = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    d.ellipse([(50 - radius) * k, (50 - radius) * k, (50 + radius) * k, (50 + radius) * k], fill=disc)
    # One full wave through the centre, ending outside the disc (dark on dark there).
    pts = bezier((4, 50), (24, 50 - amp * 1.4), (38, 50 - amp * 1.4), (50, 50))
    pts += bezier((50, 50), (62, 50 + amp * 1.4), (76, 50 + amp * 1.4), (96, 50))[1:]
    pts = [(x * k, y * k) for x, y in pts]
    # Thick stroke as one polygon (offset both sides along the normal): smooth
    # edges, unlike a wide polyline whose joints leave notches.
    import math

    h = width * k / 2
    left, right = [], []
    for i, (x, y) in enumerate(pts):
        x0, y0 = pts[max(i - 1, 0)]
        x1, y1 = pts[min(i + 1, len(pts) - 1)]
        dx, dy = x1 - x0, y1 - y0
        n = math.hypot(dx, dy) or 1.0
        nx, ny = -dy / n * h, dx / n * h
        left.append((x + nx, y + ny))
        right.append((x - nx, y - ny))
    d.polygon(left + right[::-1], fill=TILE)
    # Keep everything inside the squircle.
    return layer.resize((size, size), Image.LANCZOS)


def render(size: int, color) -> Image.Image:
    img = tile(size)
    art = calm(size, color)
    mask = squircle_mask(size, inset(size))
    clipped = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    clipped.paste(art, (0, 0), Image.composite(art.getchannel("A"), Image.new("L", (size, size), 0), mask))
    return Image.alpha_composite(img, clipped)


def ico_entry_bmp(img: Image.Image) -> bytes:
    """32-bit BGRA DIB + 1-bit AND mask: the most compatible ICO payload."""
    w, h = img.size
    header = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    px = img.load()
    xor = bytearray()
    for y in range(h - 1, -1, -1):
        for x in range(w):
            r, g, b, a = px[x, y]
            xor += bytes((b, g, r, a))
    row = ((w + 31) // 32) * 4
    and_mask = bytearray()
    for y in range(h - 1, -1, -1):
        bits = bytearray(row)
        for x in range(w):
            if px[x, y][3] == 0:
                bits[x // 8] |= 0x80 >> (x % 8)
        and_mask += bits
    return header + bytes(xor) + bytes(and_mask)


def write_ico(path: Path, images: list) -> None:
    payloads = []
    for img in images:
        if img.size[0] >= 256:
            buf = BytesIO()
            img.save(buf, "PNG", optimize=True)
            payloads.append(buf.getvalue())
        else:
            payloads.append(ico_entry_bmp(img))
    out = bytearray(struct.pack("<HHH", 0, 1, len(images)))
    offset = 6 + 16 * len(images)
    for img, data in zip(images, payloads):
        w = img.size[0]
        dim = 0 if w >= 256 else w
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    for data in payloads:
        out += data
    path.write_bytes(bytes(out))


def contact_sheet(path: Path) -> None:
    zoom = 4
    pad = 24
    sizes = [s for s in ICO_SIZES if s <= 64]
    rows = [WHITE, RED]
    bgs = [(0xF3, 0xF3, 0xF3, 255), (0x2B, 0x2B, 0x2B, 255)]
    width = pad + sum(s * zoom + pad for s in sizes)
    row_h = 64 * zoom + pad
    sheet = Image.new("RGBA", (width, pad + row_h * len(rows) * len(bgs)), (255, 255, 255, 255))
    y = pad
    for bg in bgs:
        for color in rows:
            band = Image.new("RGBA", (width, row_h), bg)
            sheet.paste(band, (0, y - pad // 2))
            x = pad
            for s in sizes:
                im = render(s, color).resize((s * zoom, s * zoom), Image.NEAREST)
                sheet.alpha_composite(im, (x, y))
                x += s * zoom + pad
            y += row_h
    sheet.convert("RGB").save(path)


def main() -> None:
    write_ico(HERE / "icon.ico", [render(s, WHITE) for s in ICO_SIZES])
    write_ico(HERE / "icon-recording.ico", [render(s, RED) for s in ICO_SIZES])
    render(256, WHITE).save(HERE / "icon-256.png", optimize=True)
    render(512, WHITE).save(HERE / "icon-512.png", optimize=True)
    if "--sheet" in sys.argv:
        contact_sheet(Path(sys.argv[sys.argv.index("--sheet") + 1]))


if __name__ == "__main__":
    main()
