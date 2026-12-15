"""Draws the app icon and writes bundle/tinydictate.icns (macOS) and bundle/tinydictate.ico (Windows).

The icon is the menu bar icon's five bars of a sound wave, white, on a deep indigo rounded square. macOS icons follow
Apple's grid (the square inset in its canvas, with a soft shadow); Windows icons fill theirs.

Needs Pillow: python3 -m venv /tmp/venv && /tmp/venv/bin/pip install pillow && /tmp/venv/bin/python scripts/icons.py
"""

from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

BUNDLE = Path(__file__).resolve().parent.parent / "bundle"
SIZE = 1024
TOP = (79, 70, 229)  # indigo, lighter at the top
BOTTOM = (49, 46, 129)
# The menu bar icon's bars: their heights, as parts of the tallest.
BARS = [0.35, 0.7, 1.0, 0.7, 0.35]


def icon(inset: float, shadow: bool) -> Image.Image:
    """The icon at SIZE: the rounded square `inset` (a part of SIZE) from each edge."""
    canvas = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    edge = round(SIZE * inset)
    side = SIZE - 2 * edge
    radius = round(side * 0.225)
    box = (edge, edge, edge + side, edge + side)

    if shadow:
        blur = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
        ImageDraw.Draw(blur).rounded_rectangle(
            (edge, edge + side * 0.02, edge + side, edge + side * 1.02), radius, fill=(0, 0, 0, 110)
        )
        canvas.alpha_composite(blur.filter(ImageFilter.GaussianBlur(side * 0.025)))

    gradient = Image.new("RGBA", (SIZE, SIZE))
    pixels = gradient.load()
    for y in range(SIZE):
        t = min(max((y - edge) / side, 0.0), 1.0)
        color = tuple(round(a + (b - a) * t) for a, b in zip(TOP, BOTTOM)) + (255,)
        for x in range(SIZE):
            pixels[x, y] = color
    mask = Image.new("L", (SIZE, SIZE), 0)
    ImageDraw.Draw(mask).rounded_rectangle(box, radius, fill=255)
    canvas.paste(gradient, (0, 0), mask)

    draw = ImageDraw.Draw(canvas)
    bar_width = side * 0.085
    gap = side * 0.06
    total = len(BARS) * bar_width + (len(BARS) - 1) * gap
    left = edge + (side - total) / 2
    tallest = side * 0.52
    for i, h in enumerate(BARS):
        x = left + i * (bar_width + gap)
        height = tallest * h
        top = edge + (side - height) / 2
        draw.rounded_rectangle((x, top, x + bar_width, top + height), bar_width / 2, fill=(255, 255, 255, 255))
    return canvas


def main() -> None:
    mac = icon(inset=100 / 1024, shadow=True)
    mac.save(BUNDLE / "tinydictate.icns", sizes=[(16, 16), (32, 32), (64, 64), (128, 128), (256, 256), (512, 512), (1024, 1024)])
    windows = icon(inset=0.0, shadow=False)
    windows.save(BUNDLE / "tinydictate.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    mac.save(BUNDLE / "icon.png")


if __name__ == "__main__":
    main()
