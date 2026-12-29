"""Draws assets/icon.svg and assets/icon.ico from the same shapes. Needs `pip install pillow`.

  python tools/icon.py
"""
import io, pathlib, struct
from PIL import Image, ImageDraw

ASSETS = pathlib.Path(__file__).resolve().parent.parent / "assets"
TOP, BOTTOM = "#24345c", "#0f1830"
BLUE, RED, GREEN, YELLOW = "#4285f4", "#ea4335", "#34a853", "#fbbc04"
SIZES = 16, 20, 24, 32, 48, 64, 256


def shapes(small):
    """On 512 by 512: the bar (left, top, right, bottom, corner), the arms (from, to, width), the dot. Fuller when small."""
    if small:
        return (72, 64, 184, 448, 30), ((412, 104), (272, 256), (412, 408), 98), 0
    return (112, 92, 200, 420, 30), ((388, 122), (262, 256), (388, 390), 72), 36


def svg():
    (left, top, right, bottom, corner), (up, middle, down, width), dot = shapes(False)
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">
  <linearGradient id="navy" x2="1" y2="1"><stop stop-color="{TOP}"/><stop offset="1" stop-color="{BOTTOM}"/></linearGradient>
  <rect width="512" height="512" rx="116" fill="url(#navy)"/>
  <rect x="{left}" y="{top}" width="{right - left}" height="{bottom - top}" rx="{corner}" fill="{BLUE}"/>
  <g stroke-width="{width}" stroke-linecap="round">
    <path d="M{middle[0]} {middle[1]}L{down[0]} {down[1]}" stroke="{GREEN}"/>
    <path d="M{up[0]} {up[1]}L{middle[0]} {middle[1]}" stroke="{RED}"/>
  </g>
  <circle cx="{middle[0]}" cy="{middle[1]}" r="{dot}" fill="{YELLOW}"/>
</svg>
"""


def picture(size):
    big = 1024
    scaled = lambda *all_: [value * big / 512 for value in all_]
    (*box, corner), (up, middle, down, width), dot = shapes(size <= 24)
    rgb = lambda text: [int(text[at:at + 2], 16) for at in (1, 3, 5)]
    # The slope from corner to corner is as good at a quarter of the size.
    slope = Image.new("RGB", (256, 256))
    slope.putdata([tuple(round(a + (b - a) * (x + y) / 510) for a, b in zip(rgb(TOP), rgb(BOTTOM))) for y in range(256) for x in range(256)])
    image = slope.resize((big, big))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle(scaled(*box), *scaled(corner), fill=BLUE)

    def disc(at, radius, color):
        draw.ellipse(scaled(at[0] - radius, at[1] - radius, at[0] + radius, at[1] + radius), fill=color)

    for start, end, color in ((middle, down, GREEN), (up, middle, RED)):
        draw.line(scaled(*start, *end), fill=color, width=round(*scaled(width)))
        disc(start, width / 2, color)
        disc(end, width / 2, color)
    if dot:
        disc(middle, dot, YELLOW)
    tile = Image.new("L", (big, big))
    ImageDraw.Draw(tile).rounded_rectangle((0, 0, big - 1, big - 1), *scaled(116), fill=255)
    image.putalpha(tile)
    return image.resize((size, size), Image.LANCZOS)


def ico():
    """Plain pictures, which every program can read, and only the large one packed."""
    packed = []
    for size in SIZES:
        file = io.BytesIO()
        picture(size).save(file, "ICO", sizes=[(size, size)], bitmap_format="png" if size == 256 else "bmp")
        packed.append((file.getvalue()[6:18], file.getvalue()[22:]))
    out, at = struct.pack("<HHH", 0, 1, len(packed)), 6 + 16 * len(packed)
    for about, data in packed:
        out += about + struct.pack("<I", at)
        at += len(data)
    return out + b"".join(data for _, data in packed)


if __name__ == "__main__":
    (ASSETS / "icon.svg").write_text(svg(), "utf-8", newline="\n")
    (ASSETS / "icon.ico").write_bytes(ico())
