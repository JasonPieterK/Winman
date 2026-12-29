"""Draw the installer's flat pictures from Conn's own logo and font.

Run from the repository root: python3 packaging/art.py
"""
from PIL import Image, ImageDraw, ImageFont

BG = (21, 16, 13)
SURFACE = (35, 26, 21)
TEXT = (251, 245, 239)
ACCENT = (255, 165, 74)
INK = (36, 20, 7)
LINE = (70, 56, 46)
OUT = "packaging/art/"
BIG = 4


def font(size):
    return ImageFont.truetype("crates/conn-app/assets/fonts/Figtree-SemiBold.ttf", size * BIG)


def save(image, name, size):
    image.resize(size, Image.LANCZOS).save(OUT + name + ".bmp")


def button(name, words, fill, ink, width, edge=None):
    size = (width, 88)
    image = Image.new("RGB", (size[0] * BIG, size[1] * BIG), BG)
    draw = ImageDraw.Draw(image)
    box = (0, 0, size[0] * BIG - 1, size[1] * BIG - 1)
    draw.rounded_rectangle(box, radius=44 * BIG, fill=fill, outline=edge, width=2 * BIG)
    draw.text((size[0] * BIG / 2, size[1] * BIG / 2), words, font=font(30), fill=ink, anchor="mm")
    save(image, name, size)


def switch(name, on):
    size = (88, 48)
    image = Image.new("RGB", (size[0] * BIG, size[1] * BIG), BG)
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle(
        (0, 0, size[0] * BIG - 1, size[1] * BIG - 1),
        radius=24 * BIG,
        fill=ACCENT if on else SURFACE,
        outline=None if on else LINE,
        width=2 * BIG,
    )
    left = 46 if on else 6
    draw.ellipse(
        (left * BIG, 6 * BIG, (left + 36) * BIG, 42 * BIG), fill=INK if on else TEXT
    )
    save(image, name, size)


def cross():
    size = (64, 64)
    image = Image.new("RGB", (size[0] * BIG, size[1] * BIG), BG)
    draw = ImageDraw.Draw(image)
    for line in ((20, 20, 44, 44), (44, 20, 20, 44)):
        draw.line([v * BIG for v in line], fill=TEXT, width=4 * BIG)
    save(image, "close", size)


def logo():
    mark = Image.open("crates/conn-app/assets/conn.ico")
    mark.size = max(mark.info["sizes"])
    mark = mark.convert("RGBA").resize((192, 192), Image.LANCZOS)
    image = Image.new("RGB", (192, 192), BG)
    image.paste(mark, (0, 0), mark)
    image.save(OUT + "logo.bmp")


button("install", "Install", ACCENT, INK, 480)
button("open", "Open Conn", ACCENT, INK, 480)
button("done", "Close", SURFACE, TEXT, 480, LINE)
button("remove", "Remove Conn", ACCENT, INK, 480)
switch("on", True)
switch("off", False)
cross()
logo()
