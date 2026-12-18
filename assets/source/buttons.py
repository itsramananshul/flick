#!/usr/bin/env python3
"""Draw the logo line and the download buttons of the front page as SVG.

Text is turned into outlines, so it looks the same on every system. Needs a Mac
(Helvetica Neue) and fonttools:

    python3 assets/source/buttons.py
"""

from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTCollection

OUT = Path(__file__).resolve().parents[1]
INK, PAPER = "#0B0B0C", "#FFFFFF"
MARK = "M24,14 C50,26 70,40 82,56 C70,56 62,58 56,62 C52,70 48,78 44,88 C36,64 30,40 24,14 Z"

# Platform signs, in a 24 x 24 box.
APPLE = "M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701"
ANDROID = "M18.4395 5.5586c-.675 1.1664-1.352 2.3318-2.0274 3.498-.0366-.0155-.0742-.0286-.1113-.043-1.8249-.6957-3.484-.8-4.42-.787-1.8551.0185-3.3544.4643-4.2597.8203-.084-.1494-1.7526-3.021-2.0215-3.4864a1.1451 1.1451 0 0 0-.1406-.1914c-.3312-.364-.9054-.4859-1.379-.203-.475.282-.7136.9361-.3886 1.5019 1.9466 3.3696-.0966-.2158 1.9473 3.3593.0172.031-.4946.2642-1.3926 1.0177C2.8987 12.176.452 14.772 0 18.9902h24c-.119-1.1108-.3686-2.099-.7461-3.0683-.7438-1.9118-1.8435-3.2928-2.7402-4.1836a12.1048 12.1048 0 0 0-2.1309-1.6875c.6594-1.122 1.312-2.2559 1.9649-3.3848.2077-.3615.1886-.7956-.0079-1.1191a1.1001 1.1001 0 0 0-.8515-.5332c-.5225-.0536-.9392.3128-1.0488.5449zm-.0391 8.461c.3944.5926.324 1.3306-.1563 1.6503-.4799.3197-1.188.0985-1.582-.4941-.3944-.5927-.324-1.3307.1563-1.6504.4727-.315 1.1812-.1086 1.582.4941zM7.207 13.5273c.4803.3197.5506 1.0577.1563 1.6504-.394.5926-1.1038.8138-1.584.4941-.48-.3197-.5503-1.0577-.1563-1.6504.4008-.6021 1.1087-.8106 1.584-.4941z"
WINDOWS = "M2 2h9.5v9.5H2zM12.5 2H22v9.5h-9.5zM2 12.5h9.5V22H2zM12.5 12.5H22V22h-9.5z"
PHONE = (
    "M8 1h8a3 3 0 0 1 3 3v16a3 3 0 0 1-3 3H8a3 3 0 0 1-3-3V4a3 3 0 0 1 3-3z"
    "M8.2 2.9A1.3 1.3 0 0 0 6.9 4.2v15.6a1.3 1.3 0 0 0 1.3 1.3h7.6a1.3 1.3 0 0 0 1.3-1.3V4.2a1.3 1.3 0 0 0-1.3-1.3z"
    "M10.3 4.3h3.4a.75.75 0 0 1 0 1.5h-3.4a.75.75 0 0 1 0-1.5z"
)

FONTS = {
    f["name"].getDebugName(4): f for f in TTCollection("/System/Library/Fonts/HelveticaNeue.ttc").fonts
}


def outline(text: str, font: str, size: float, x: float, y: float, tracking: float = 0.0) -> tuple[str, float]:
    """`text` as one SVG path with its baseline at (x, y), and where it ends."""
    f = FONTS[font]
    glyphs, cmap, scale = f.getGlyphSet(), f.getBestCmap(), size / f["head"].unitsPerEm
    pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
    for ch in text:
        g = glyphs[cmap[ord(ch)]]
        g.draw(TransformPen(pen, (scale, 0, 0, -scale, x, y)))
        x += g.width * scale + tracking * size
    return pen.getCommands(), x


def button(name: str, small: str, big: str, icon: str) -> None:
    for theme, fill, text in (("light", INK, PAPER), ("dark", PAPER, INK)):
        a, _ = outline(small, "Helvetica Neue Medium", 11, 51, 20.5, 0.005)
        b, _ = outline(big, "Helvetica Neue Bold", 20, 50.5, 39.5, -0.02)
        (OUT / "front-page" / f"download-{name}-{theme}.svg").write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" width="164" height="56" viewBox="0 0 164 56" role="img" aria-label="{small} {big}">'
            f'<rect width="164" height="56" rx="14" fill="{fill}"/>'
            f'<path transform="translate(16 16)" fill="{text}" fill-rule="evenodd" d="{icon}"/>'
            f'<path fill="{text}" fill-opacity=".72" d="{a}"/><path fill="{text}" d="{b}"/></svg>\n'
        )


def logo() -> None:
    word, end = outline("Flick", "Helvetica Neue Bold", 92, 88, 84, -0.035)
    w = round(end + 2)
    for theme, ink in (("light", INK), ("dark", PAPER)):
        (OUT / f"flick-logo-{theme}.svg").write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="104" viewBox="0 0 {w} 104" role="img" aria-label="Flick">'
            f'<path transform="translate(-16 4) scale(.94)" d="{MARK}" fill="{ink}" stroke="{ink}" stroke-width="6" stroke-linejoin="round"/>'
            f'<path fill="{ink}" d="{word}"/></svg>\n'
        )


if __name__ == "__main__":
    logo()
    button("mac", "Download for", "Mac", APPLE)
    button("windows", "Download for", "Windows", WINDOWS)
    button("android", "Download for", "Android", ANDROID)
    button("iphone", "Guide for", "iPhone", PHONE)
