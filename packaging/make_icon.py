#!/usr/bin/env python3
"""Draws the app icon: a 3x2 grid of veteran cells, two of them boxed red.

    python3 packaging/make_icon.py   # writes packaging/icon.png and packaging/icon.ico
"""
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
S = 1024  # drawn large, scaled down


def draw() -> Image.Image:
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # Background: the game's sky-blue panel.
    d.rounded_rectangle((40, 40, S - 40, S - 40), radius=200, fill=(92, 170, 232, 255))
    d.rounded_rectangle((40, 40, S - 40, S // 2), radius=200, fill=(122, 190, 240, 255))
    d.rectangle((40, S // 2 - 200, S - 40, S // 2), fill=(122, 190, 240, 255))
    cols, rows = 3, 2
    cw, ch, gap = 236, 300, 40
    x0 = (S - (cols * cw + (cols - 1) * gap)) // 2
    y0 = (S - (rows * ch + (rows - 1) * gap)) // 2
    boxed = {(1, 0), (0, 1)}
    for r in range(rows):
        for c in range(cols):
            x, y = x0 + c * (cw + gap), y0 + r * (ch + gap)
            # Portrait card and the score pill under it.
            d.rounded_rectangle((x, y, x + cw, y + ch - 70), radius=36, fill=(255, 255, 255, 255))
            d.ellipse((x + 58, y + 40, x + cw - 58, y + 160), fill=(250, 196, 120, 255))
            d.rounded_rectangle((x + 40, y + 150, x + cw - 40, y + ch - 90), radius=40,
                                fill=(240, 120, 150, 255))
            d.rounded_rectangle((x + 10, y + ch - 52, x + cw - 10, y + ch - 6), radius=23,
                                fill=(255, 255, 255, 255))
    over = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    o = ImageDraw.Draw(over)
    for c, r in boxed:
        x, y = x0 + c * (cw + gap), y0 + r * (ch + gap)
        o.rounded_rectangle((x - 14, y - 14, x + cw + 14, y + ch + 8), radius=44,
                            fill=(230, 30, 40, 110), outline=(230, 30, 40, 255), width=26)
    return Image.alpha_composite(img, over)


def main() -> None:
    big = draw()
    big.resize((256, 256), Image.LANCZOS).save(HERE / "icon.png")
    big.resize((256, 256), Image.LANCZOS).save(
        HERE / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])


if __name__ == "__main__":
    main()
