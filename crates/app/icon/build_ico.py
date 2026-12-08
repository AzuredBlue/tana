"""Builds the icon files generated from the SVG masters in this folder.

Each of 16, 20, 24 and 32 px is drawn from its own hand-tuned master; 48 and 256 px are drawn from
the 32 px master and the 256 px master respectively.

Outputs:
  tana.ico                       Windows icon (16, 20, 24, 32, 48 as 32-bit bitmaps, 256 as PNG),
                                 embedded into the executable by build.rs
  ../../core/assets/icon/        PNGs and the SVG for the Linux icon theme, and a raw RGBA window
                                 icon, all embedded in the binary

Needs `pip install resvg-py pillow`. Run: python build_ico.py
"""

import io
import shutil
import struct
from pathlib import Path

import resvg_py
from PIL import Image

HERE = Path(__file__).resolve().parent
ICO = HERE / "tana.ico"
ASSETS = HERE.parents[1] / "core" / "assets" / "icon"
# output size -> master used to draw it
ICO_SIZES = {16: 16, 20: 20, 24: 24, 32: 32, 48: 32, 256: 256}
PNG_SIZES = {16: 16, 24: 24, 32: 32, 48: 32, 256: 256}
WINDOW_ICON = 32


def render(size: int, master: int) -> Image.Image:
    svg = (HERE / f"tana-{master}.svg").read_text(encoding="utf-8")
    png = bytes(resvg_py.svg_to_bytes(svg_string=svg, width=size, height=size))
    return Image.open(io.BytesIO(png)).convert("RGBA")


def png_bytes(image: Image.Image) -> bytes:
    data = io.BytesIO()
    image.save(data, format="PNG", optimize=True)
    return data.getvalue()


def bitmap(image: Image.Image) -> bytes:
    """A 32-bit DIB as an icon entry: colour rows bottom-up, then the 1-bit AND mask."""
    size = image.width
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = image.load()
    colour = bytearray()
    for y in reversed(range(size)):
        for x in range(size):
            r, g, b, a = pixels[x, y]
            colour += bytes((b, g, r, a))
    stride = (size + 31) // 32 * 4
    mask = bytearray()
    for y in reversed(range(size)):
        row = bytearray(stride)
        for x in range(size):
            if pixels[x, y][3] == 0:
                row[x // 8] |= 0x80 >> (x % 8)
        mask += row
    return header + bytes(colour) + bytes(mask)


def build_ico() -> None:
    entries = []
    for size, master in ICO_SIZES.items():
        image = render(size, master)
        entries.append((size, png_bytes(image) if size >= 256 else bitmap(image)))
    out = bytearray(struct.pack("<HHH", 0, 1, len(entries)))
    offset = 6 + 16 * len(entries)
    for size, data in entries:
        out += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    for _, data in entries:
        out += data
    ICO.write_bytes(out)
    print(f"{ICO} ({len(out)} bytes)")


def build_assets() -> None:
    ASSETS.mkdir(parents=True, exist_ok=True)
    for size, master in PNG_SIZES.items():
        data = png_bytes(render(size, master))
        (ASSETS / f"tana-{size}.png").write_bytes(data)
        print(f"tana-{size}.png ({len(data)} bytes)")
    shutil.copyfile(HERE / "tana-256.svg", ASSETS / "tana.svg")
    (ASSETS / f"tana-{WINDOW_ICON}.rgba").write_bytes(render(WINDOW_ICON, WINDOW_ICON).tobytes())


if __name__ == "__main__":
    build_ico()
    build_assets()
