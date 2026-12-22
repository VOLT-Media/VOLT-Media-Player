#!/usr/bin/env python3
"""Redraws the app's fonts and pictures from VOLT's own. Only needed when those change.

    pip install fonttools brotli pillow playwright
    make_assets.py [chromium program]

Roku reads neither WOFF2 nor SVG, and draws rounded shapes only from pictures.
"""
import shutil
import sys
from pathlib import Path

from fontTools.ttLib import TTFont
from PIL import Image, ImageChops, ImageDraw
from playwright.sync_api import sync_playwright

APP = Path(__file__).resolve().parent.parent / "app"
REPOSITORY = APP.parents[4]
FONTS = REPOSITORY / "client/packages/web-ui/src/fonts"
IMAGES = APP / "images"
BACKGROUND = "#0B0C12"
SCALE = 8  # Drawn large and made smaller, for smooth edges.


def fonts():
    for name in ("Inter-Regular", "Inter-SemiBold", "Unbounded-ExtraBold"):
        font = TTFont(FONTS / f"{name}.woff2")
        font.flavor = None
        font.save(APP / "fonts" / f"{name}.ttf")
    shutil.copy(FONTS / "LICENSES.txt", APP / "fonts/LICENSES.txt")


def shape(size, radius, line=0):
    """A filled rounded square, or only its outline, as an opacity mask."""
    mask = Image.new("L", (size * SCALE, size * SCALE), 0)
    draw = ImageDraw.Draw(mask)
    end = size * SCALE - 1
    draw.rounded_rectangle((0, 0, end, end), radius * SCALE, fill=255)
    if line:
        inset = line * SCALE
        draw.rounded_rectangle((inset, inset, end - inset, end - inset), max(0, radius - line) * SCALE, fill=0)
    return mask.resize((size, size), Image.LANCZOS)


def stretchable(name, mask, color="#FFFFFF"):
    """A Roku 9-patch: its middle stretches, its corners don't."""
    size = mask.width
    picture = Image.new("RGBA", (size + 2, size + 2), (0, 0, 0, 0))
    body = Image.new("RGBA", (size, size), color)
    body.putalpha(mask)
    picture.paste(body, (1, 1))
    middle = size // 2
    for spot in (middle, middle + 1):
        picture.putpixel((spot, 0), (0, 0, 0, 255))
        picture.putpixel((0, spot), (0, 0, 0, 255))
    picture.save(IMAGES / f"{name}.9.png", optimize=True)


def shapes():
    for name, radius in (("pill", 36), ("card", 18)):
        stretchable(name, shape(radius * 2 + 2, radius))
        stretchable(f"{name}-line", shape(radius * 2 + 2, radius, 2))
    # The focus ring: 4 wide, with a gap of 4 around what it's for.
    stretchable("pill-ring", shape(90, 44, 4))
    stretchable("picture-ring", shape(42, 20, 4))
    # Covers the corners of artwork, which is quicker on a small Roku than cutting them off.
    stretchable("picture-corners", ImageChops.invert(shape(26, 12)), BACKGROUND)
    # The page's colour, from clear to solid, to lay over a backdrop.
    fade = Image.new("L", (1, 256))
    for y in range(256):
        fade.putpixel((0, y), y)
    for name, picture in (("fade-down", fade), ("fade-side", fade.rotate(-90, expand=True))):
        solid = Image.new("RGBA", picture.size, BACKGROUND)
        solid.putalpha(picture)
        solid.save(IMAGES / f"{name}.png")


def brand(browser):
    lockup = (REPOSITORY / "resources/brand/volt-lockup.svg").read_text(encoding="utf-8")
    for name, width, height, share in (
        ("icon-fhd", 540, 405, 0.7), ("icon-hd", 290, 218, 0.7),
        ("splash-fhd", 1920, 1080, 0.3), ("splash-hd", 1280, 720, 0.3), ("splash-sd", 720, 480, 0.3), ("logo", 190, 50, 1),
    ):
        page = browser.new_page(viewport={"width": width, "height": height})
        clear = name == "logo"
        page.set_content(f"""<body style="margin:0;height:100vh;display:grid;place-items:center;background:{'transparent' if clear else BACKGROUND}">
            <div style="width:{width * share}px">{lockup.replace('<svg', '<svg width="100%"', 1)}</div>""")
        page.screenshot(path=str(IMAGES / f"{name}.png"), omit_background=clear)
        page.close()


with sync_playwright() as playwright:
    fonts()
    shapes()
    chromium = playwright.chromium.launch(executable_path=sys.argv[1] if len(sys.argv) > 1 else None)
    brand(chromium)
    chromium.close()
