#!/usr/bin/env python3
"""Generate the macOS bundle icon and its iconset from the brand artwork.

macOS shows a custom `.icns` exactly as drawn, so an icon that is a full-bleed
square reads as a square tile in the Dock next to everyone else's rounded apps.
Apple's own icons sit on a 1024 canvas inside an 824x824 tile with continuous
(the "squircle") curvature and transparent margins. This script builds that
tile from the brand's line drawing and writes:

    desktop/src-tauri/icons/icon.icns
    assets/brand/cowbot-icon-macos.svg              (the shaped artwork source)

The Windows `.ico`, the square PNGs, and `icon.png` are left alone. `icon.png`
is the window and tray icon on Linux and in macOS development builds, where the
square line mark is what should be drawn: that is correct on those platforms
and those files are generated from `cowbot-icon.svg` separately.

Requirements:
    macOS with `iconutil` and `sips` (both ship with the OS), and a renderer
    for the SVG — this script uses `qlmanage`, which is also part of macOS.

Usage:
    python3 assets/brand/generate-macos-icon.py
"""

from __future__ import annotations

import math
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

BRAND_DIR = Path(__file__).resolve().parent
REPO_ROOT = BRAND_DIR.parents[1]
ICONS_DIR = REPO_ROOT / "desktop" / "src-tauri" / "icons"
SOURCE_SVG = BRAND_DIR / "cowbot-icon.svg"
SHAPED_SVG = BRAND_DIR / "cowbot-icon-macos.svg"

CANVAS = 1024
TILE = 824
SUPERELLIPSE_POWER = 5.0
CUBS_PER_QUARTER = 8

# The artwork's own box. Apple's grid keeps the mark generously large inside
# the tile so it still reads at 16px, which is why the glyph takes most of it.
ART_VIEWBOX = 1000
GLYPH_SCALE = 0.72
GLYPH_OFFSET_Y = 0

BACKGROUND = "#f4f3ee"

# `iconutil` wants an iconset folder with these names.
ICONSET = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]


def _point(phi: float) -> tuple[float, float]:
    """A superellipse point; `phi` runs from the positive x axis, both halves."""
    c, s = math.cos(phi), math.sin(phi)
    x = (TILE / 2) * abs(c) ** (2 / SUPERELLIPSE_POWER)
    if c < 0:
        x = -x
    y = (TILE / 2) * math.copysign(abs(s) ** (2 / SUPERELLIPSE_POWER), s)
    return x, y


def _tangent(phi: float) -> tuple[float, float]:
    """Unit tangent of the parametrisation at `phi`.

    Sampled from a small interval on either side rather than differentiated in
    closed form: the closed form divides by `cos(phi)`, which is zero at both
    ends of the run and would make the endpoint control point enormous.
    """
    eps = 1e-3
    x0, y0 = _point(phi - eps)
    x1, y1 = _point(phi + eps)
    dx, dy = x1 - x0, y1 - y0
    length = math.hypot(dx, dy)
    return dx / length, dy / length


def squircle_path() -> str:
    """One closed path for the tile, as cubics that follow its own tangent.

    Each cubic's control points sit a third of the chord along its endpoint's
    tangent (a Hermite fit), which reproduces the continuous curvature a
    rounded rectangle does not have.
    """
    c = CANVAS / 2
    half_turn = math.pi / 2
    commands = []
    start_x, start_y = _point(-half_turn)
    commands.append(f"M {c + start_x:.3f} {c - start_y:.3f}")
    for i in range(4 * CUBS_PER_QUARTER):
        span = half_turn / CUBS_PER_QUARTER
        phi0 = -half_turn + span * i
        phi1 = phi0 + span
        x0, y0 = _point(phi0)
        x1, y1 = _point(phi1)
        ux0, uy0 = _tangent(phi0)
        ux1, uy1 = _tangent(phi1)
        step = math.hypot(x1 - x0, y1 - y0) / 3
        c0 = (x0 + ux0 * step, y0 + uy0 * step)
        c1 = (x1 - ux1 * step, y1 - uy1 * step)
        commands.append(
            f"C {c + c0[0]:.3f} {c - c0[1]:.3f} "
            f"{c + c1[0]:.3f} {c - c1[1]:.3f} {c + x1:.3f} {c - y1:.3f}"
        )
    commands.append("Z")
    return " ".join(commands)


def glyph_body() -> str:
    """The brand SVG's drawing commands, without its outer `<svg>` element."""
    text = SOURCE_SVG.read_text()
    start = text.index("<title")
    end = text.rindex("</svg>")
    return text[start:end]


def shaped_svg() -> str:
    """The 1024 artwork: the tile, with the line drawing clipped inside it."""
    scale = GLYPH_SCALE * TILE / ART_VIEWBOX
    offset = (CANVAS - ART_VIEWBOX * scale) / 2
    body = glyph_body()
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{CANVAS}" '
        f'height="{CANVAS}" viewBox="0 0 {CANVAS} {CANVAS}" fill="none" '
        'role="img" aria-labelledby="title desc">\n'
        '  <title id="title">CowBot — macOS app icon</title>\n'
        '  <desc id="desc">The CowBot line mark on the macOS icon grid: a '
        'rounded tile with transparent margins outside it.</desc>\n'
        f'  <path d="{squircle_path()}" fill="{BACKGROUND}"/>\n'
        f'  <g transform="translate({offset:.3f} {offset + GLYPH_OFFSET_Y * scale:.3f}) '
        f'scale({scale:.6f})">\n'
        + "\n".join(f"    {line}" for line in body.strip().splitlines())
        + "\n  </g>\n</svg>\n"
    )


def render(svg: Path, size: int, target: Path) -> None:
    """Rasterise `svg` at `size` square pixels with transparency.

    Not `qlmanage`: its thumbnails are composited on white, which would turn
    the icon's transparent margins into an opaque square again. `sips` reads an
    SVG through the same AppKit renderer but keeps the alpha channel.
    """
    subprocess.run(
        ["sips", "-s", "format", "png", "-z", str(size), str(size), str(svg), "--out", str(target)],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def main() -> None:
    for tool in ("qlmanage", "iconutil", "sips"):
        if shutil.which(tool) is None:
            raise SystemExit(f"{tool} is required; this script only runs on macOS")

    SHAPED_SVG.write_text(shaped_svg())

    with tempfile.TemporaryDirectory() as tmp:
        tmpdir = Path(tmp)
        master = tmpdir / "icon_1024.png"
        render(SHAPED_SVG, CANVAS, master)

        iconset = tmpdir / "cowbot.iconset"
        iconset.mkdir()
        for name, size in ICONSET:
            target = iconset / name
            if size == CANVAS:
                shutil.copyfile(master, target)
            else:
                render(SHAPED_SVG, size, target)

        subprocess.run(
            ["iconutil", "-c", "icns", str(iconset), "-o", str(ICONS_DIR / "icon.icns")],
            check=True,
            stdout=subprocess.DEVNULL,
        )

    print(f"wrote {SHAPED_SVG.relative_to(REPO_ROOT)}")
    print(f"wrote {(ICONS_DIR / 'icon.icns').relative_to(REPO_ROOT)}")


if __name__ == "__main__":
    sys.exit(main())
