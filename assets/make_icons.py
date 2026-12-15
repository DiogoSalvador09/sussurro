"""Generate Sussurro's icons.

    python assets/make_icons.py            # writes the .ico/.png files next to this script
    python assets/make_icons.py --sheet X  # also writes a 4x contact sheet to X

A near-black squircle tile with white rounded sound bars, the same five bars as
the dictation pill. Every size is drawn on its own pixel grid rather than scaled
from one master, so the bars land on whole pixels:

  * 16, 20, 24 px: three hand-placed bars, square ends, no half pixels.
  * 32 px and up: five bars, geometry snapped to whole pixels, then rendered at
    4x and downscaled so only the rounded ends and tile corners are smoothed.

Outputs: icon.ico, icon-recording.ico (red bars, for the tray while recording),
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

# Same shape as the pill's bars (src/app.rs, SHAPE).
SHAPE5 = [0.55, 0.85, 1.0, 0.8, 0.6]

# Hand-tuned small sizes: (bar width, gap, [bar heights]), all whole pixels.
# Heights share the tile's parity so every bar is centred exactly.
SMALL = {
    16: (2, 2, [6, 10, 6]),
    20: (2, 3, [8, 12, 8]),
    24: (2, 3, [10, 14, 10]),
}

SS = 4  # supersampling factor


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


def bars_small(size: int, color) -> Image.Image:
    bw, gap, heights = SMALL[size]
    layer = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    total = len(heights) * bw + (len(heights) - 1) * gap
    assert (size - total) % 2 == 0, f"{size}px bars not centred"
    x = (size - total) // 2
    for h in heights:
        assert (size - h) % 2 == 0
        y = (size - h) // 2
        d.rectangle([x, y, x + bw - 1, y + h - 1], fill=color)
        x += bw + gap
    return layer


def bars_large(size: int, color) -> Image.Image:
    m = inset(size)
    t = size - 2 * m  # tile size in pixels
    # Proportions of the tile, snapped to whole pixels. Five bars plus four gaps
    # has the bar width's parity, so an even bar width keeps the group centred
    # on whole pixels in an even-sized icon.
    bw = max(2, 2 * round(t * 0.085 / 2))
    gap = max(2, round(t * 0.06), round(bw * 0.7))
    total = 5 * bw + 4 * gap
    assert (size - total) % 2 == 0
    tallest = t * 0.5
    heights = []
    for f in SHAPE5:
        h = round(tallest * f)
        if (size - h) % 2:
            h += 1
        heights.append(h)

    big = size * SS
    layer = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    x = (size - total) // 2
    for h in heights:
        y = (size - h) // 2
        d.rounded_rectangle(
            [x * SS, y * SS, (x + bw) * SS - 1, (y + h) * SS - 1],
            radius=bw * SS / 2,
            fill=color,
        )
        x += bw + gap
    return layer.resize((size, size), Image.LANCZOS)


def render(size: int, color) -> Image.Image:
    img = tile(size)
    bars = bars_small(size, color) if size in SMALL else bars_large(size, color)
    return Image.alpha_composite(img, bars)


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
