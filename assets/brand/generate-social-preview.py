#!/usr/bin/env python3
"""Generate the CowBot GitHub social preview card.

The card is a 1280x640 PNG assembled from the brand's vector artwork: the
filled cow icon in the light theme, the dark wordmark's cow in the dark theme,
and Georgia for the wordmark, tagline, and footer. The layout uses a shared
grid: the icon and text block share their top and bottom edges, their widths
sit at roughly 1:phi, and the type sizes step by phi.

Requirements:
    Python 3.10+ with Pillow
    ImageMagick 7 with the RSVG delegate (the ``magick`` command)
    Georgia and Georgia Bold installed (the brand wordmark face)

Usage:
    python assets/brand/generate-social-preview.py
    python assets/brand/generate-social-preview.py --theme dark
    python assets/brand/generate-social-preview.py --scale 2
    python assets/brand/generate-social-preview.py --out path/to/card.png

The default light 1x card is written to assets/brand/social-preview.png. Other
variants go to the ignored output/ directory so generated extras stay out of
the repository.
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
import tempfile
from pathlib import Path

try:
    from PIL import Image, ImageChops, ImageDraw, ImageFont
except ImportError as error:  # pragma: no cover - environment check
    raise SystemExit("Pillow is required: python -m pip install Pillow") from error

BRAND_DIR = Path(__file__).resolve().parent
REPO_ROOT = BRAND_DIR.parents[1]

CARD_W, CARD_H = 1280, 640
WORD_SIZE, TAG_SIZE, FOOT_SIZE = 110, 42, 26
TAG_LEADING, GAP, COL_GAP = 55, 55, 96

TAGLINES = ("Agents that work together.", "A workspace you control.")
FOOTER = "Open-source  ·  Local-first  ·  Self-hosted"

PALETTES = {
    "light": {"bg": (246, 244, 238), "ink": (39, 38, 34), "muted": (92, 87, 78)},
    "dark": {"bg": (25, 24, 20), "ink": (240, 238, 231), "muted": (185, 179, 166)},
}

FONT_CANDIDATES = {
    "bold": (
        Path("C:/Windows/Fonts/georgiab.ttf"),
        Path("/System/Library/Fonts/Supplemental/Georgia Bold.ttf"),
        Path("/Library/Fonts/Georgia Bold.ttf"),
        Path("/usr/share/fonts/truetype/msttcorefonts/Georgia_Bold.ttf"),
        Path("/usr/share/fonts/TTF/Georgia_Bold.ttf"),
    ),
    "regular": (
        Path("C:/Windows/Fonts/georgia.ttf"),
        Path("/System/Library/Fonts/Supplemental/Georgia.ttf"),
        Path("/Library/Fonts/Georgia.ttf"),
        Path("/usr/share/fonts/truetype/msttcorefonts/Georgia.ttf"),
        Path("/usr/share/fonts/TTF/Georgia.ttf"),
    ),
}


def find_font(weight: str) -> Path:
    for path in FONT_CANDIDATES[weight]:
        if path.is_file():
            return path
    raise SystemExit(
        f"Georgia ({weight}) is required for the wordmark. Install it or add "
        "its path to FONT_CANDIDATES."
    )


def render_svg(svg: Path, density: int, target: Path) -> None:
    magick = shutil.which("magick")
    if magick is None:
        raise SystemExit(
            "ImageMagick 7 (`magick`) with the RSVG delegate is required to "
            "rasterise the brand SVGs."
        )
    subprocess.run(
        [
            magick,
            "-background",
            "none",
            "-density",
            str(density),
            str(svg),
            "-depth",
            "8",
            str(target),
        ],
        check=True,
    )


def alpha_crop(image: Image.Image) -> Image.Image:
    bbox = image.getchannel("A").getbbox()
    if bbox is None:
        raise SystemExit("The rendered brand artwork is empty.")
    return image.crop(bbox)


def load_icon(theme: str, workdir: Path) -> Image.Image:
    if theme == "light":
        target = workdir / "icon.png"
        render_svg(BRAND_DIR / "cowbot-icon.svg", 300, target)
    else:
        target = workdir / "wordmark.png"
        render_svg(BRAND_DIR / "cowbot-wordmark-dark.svg", 1200, target)
    with Image.open(target) as opened:
        image = opened.convert("RGBA")
    if theme == "dark":
        # The cow symbol sits in the left 120/497 of the wordmark.
        image = image.crop((0, 0, round(image.width * 120 / 497), image.height))
    return alpha_crop(image)


def build(theme: str, scale: int, out: Path) -> None:
    palette = PALETTES[theme]
    width, height = CARD_W * scale, CARD_H * scale
    layer = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    draw = ImageDraw.Draw(layer)

    word_font = ImageFont.truetype(str(find_font("bold")), WORD_SIZE * scale)
    tag_font = ImageFont.truetype(str(find_font("regular")), TAG_SIZE * scale)
    foot_font = ImageFont.truetype(str(find_font("regular")), FOOT_SIZE * scale)

    def ink_box(text: str, font: ImageFont.FreeTypeFont):
        box = draw.textbbox((0, 0), text, font=font)
        return box, box[2] - box[0], box[3] - box[1]

    word_box, word_w, word_h = ink_box("CowBot", word_font)
    tag1_box, tag1_w, tag1_h = ink_box(TAGLINES[0], tag_font)
    tag2_box, tag2_w, tag2_h = ink_box(TAGLINES[1], tag_font)
    foot_box, foot_w, foot_h = ink_box(FOOTER, foot_font)

    text_w = max(word_w, tag1_w, tag2_w, foot_w)
    tag_h = max(tag1_h, tag2_h)
    block_h = word_h + GAP * scale + TAG_LEADING * scale + tag_h + GAP * scale + foot_h

    with tempfile.TemporaryDirectory() as temp:
        icon = load_icon(theme, Path(temp))

    # The icon and text block share the same top and bottom edges.
    icon_h = block_h
    icon_w = round(icon.width * icon_h / icon.height)
    total_w = icon_w + COL_GAP * scale + text_w
    left = (width - total_w) // 2
    text_x = left + icon_w + COL_GAP * scale
    text_top = (height - block_h) // 2

    icon = icon.resize((icon_w, icon_h), Image.LANCZOS)
    layer.paste(icon, (left, text_top), icon)

    def draw_text(text, font, x, y, color, box):
        draw.text((x - box[0], y - box[1]), text, font=font, fill=color + (255,))

    y = text_top
    draw_text("CowBot", word_font, text_x, y, palette["ink"], word_box)
    y += word_h + GAP * scale
    draw_text(TAGLINES[0], tag_font, text_x, y, palette["ink"], tag1_box)
    y += TAG_LEADING * scale
    draw_text(TAGLINES[1], tag_font, text_x, y, palette["ink"], tag2_box)
    y += tag_h + GAP * scale
    draw_text(FOOTER, foot_font, text_x, y, palette["muted"], foot_box)

    # Centre the visible ink rather than the layout box: glyph side bearings and
    # the footer descender otherwise pull the composition a few pixels off.
    background = Image.new("RGB", (width, height), palette["bg"])
    probe = background.copy()
    probe.paste(layer, (0, 0), layer)
    diff = ImageChops.difference(probe, background).convert("L")
    visible = diff.point(lambda value: 255 if value > 6 else 0).getbbox()
    if visible is None:
        raise SystemExit("The generated card is empty.")
    content_w = visible[2] - visible[0]
    content_h = visible[3] - visible[1]
    dx = (width - content_w) // 2 - visible[0]
    dy = (height - content_h) // 2 - visible[1]

    card = Image.new("RGB", (width, height), palette["bg"])
    card.paste(layer, (dx, dy), layer)
    out.parent.mkdir(parents=True, exist_ok=True)
    card.save(out, "PNG", optimize=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--theme", choices=tuple(PALETTES), default="light")
    parser.add_argument("--scale", type=int, choices=(1, 2), default=1)
    parser.add_argument("--out", type=Path, help="write the card to this path")
    args = parser.parse_args()

    if args.out is not None:
        out = args.out
    elif args.theme == "light" and args.scale == 1:
        out = BRAND_DIR / "social-preview.png"
    else:
        suffix = "-dark" if args.theme == "dark" else ""
        if args.scale == 2:
            suffix += "@2x"
        out = REPO_ROOT / "output" / f"social-preview{suffix}.png"
    if not out.is_absolute():
        out = Path.cwd() / out

    build(args.theme, args.scale, out)
    try:
        shown = out.resolve().relative_to(REPO_ROOT)
    except ValueError:
        shown = out
    print(f"Wrote {shown} ({CARD_W * args.scale}x{CARD_H * args.scale}, {args.theme})")


if __name__ == "__main__":
    main()
