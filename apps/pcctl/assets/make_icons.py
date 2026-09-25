"""Renders pcctl's PWA icons: icon-192.png and icon-512.png.

Pure stdlib (zlib + struct) so it runs anywhere Python does. The PNGs are
committed and embedded with include_bytes!, so this only needs re-running if the
design changes:

    python apps/pcctl/assets/make_icons.py

Full-bleed square with the glyph inside the central 60 % — the "maskable" safe
zone, so Android's adaptive-icon mask can crop it to any shape. icon.svg is the
hand-written vector twin (rounded, for browser tabs).
"""

import math
import pathlib
import struct
import zlib

BG = (0x15, 0x17, 0x1A)
FG = (0x3D, 0xDC, 0x84)
SUPERSAMPLE = 4


def coverage(x: float, y: float) -> bool:
    """Is (x, y), in a -1..1 square, inside the power glyph?"""
    r = math.hypot(x, y)
    # Ring with a gap at the top, centred slightly low.
    cy = y - 0.06
    rr = math.hypot(x, cy)
    angle = math.degrees(math.atan2(x, -cy))  # 0 deg = straight up
    ring = 0.40 <= rr <= 0.54 and abs(angle) > 38
    # Vertical bar through the gap.
    bar = abs(x) <= 0.07 and -0.62 <= y <= -0.02
    # Round the bar's ends.
    cap = min(math.hypot(x, y + 0.62), math.hypot(x, y + 0.02)) <= 0.07
    return (ring or bar or cap) and r <= 1.0


def render(size: int) -> bytes:
    rows = []
    for py in range(size):
        row = bytearray([0])  # filter type: none
        for px in range(size):
            hits = 0
            for sy in range(SUPERSAMPLE):
                for sx in range(SUPERSAMPLE):
                    x = ((px + (sx + 0.5) / SUPERSAMPLE) / size) * 2 - 1
                    y = ((py + (sy + 0.5) / SUPERSAMPLE) / size) * 2 - 1
                    # Glyph scaled into the maskable safe zone.
                    hits += coverage(x / 0.6, y / 0.6)
            t = hits / SUPERSAMPLE**2
            row += bytes(round(b + (f - b) * t) for b, f in zip(BG, FG))
        rows.append(bytes(row))
    return png(size, size, b"".join(rows))


def png(width: int, height: int, raw: bytes) -> bytes:
    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)  # 8-bit RGB
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


if __name__ == "__main__":
    here = pathlib.Path(__file__).parent
    for size in (192, 512):
        (here / f"icon-{size}.png").write_bytes(render(size))
        print(f"wrote icon-{size}.png")
