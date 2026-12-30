#!/usr/bin/env python3
"""Начертания Exo 2 для AgOS из переменного шрифта: build/exo2.py <папка ofl/exo2 из google/fonts>.

Нужен один раз, когда шрифт обновляется: готовые файлы лежат в shell/fonts. Требует fonttools.
Знака тенге в Exo 2 нет, поэтому он собирается здесь из буквы Т и второй черты.
"""

import sys
from pathlib import Path

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

OUT = Path(__file__).resolve().parent.parent / "shell/fonts"
STYLES = {
    "Light": (300, ""), "Regular": (400, ""), "Medium": (500, ""), "SemiBold": (600, ""), "Bold": (700, ""),
    "Italic": (400, "-Italic"), "BoldItalic": (700, "-Italic"),
}


def tenge(font: TTFont) -> None:
    glyphs = font.getGlyphSet()
    name = font.getBestCmap()[ord("T")]
    bounds, bar = BoundsPen(glyphs), BoundsPen(glyphs)
    glyphs[name].draw(bounds)
    glyphs[font.getBestCmap()[ord("-")]].draw(bar)
    left, _, right, top = bounds.bounds
    thick = bar.bounds[3] - bar.bounds[1]
    shift = thick * 1.75
    slant = shift * 0.16 if font["post"].italicAngle else 0
    pen, letter = TTGlyphPen(None), DecomposingRecordingPen(glyphs)
    glyphs[name].draw(letter)
    # Буква ниже на ширину второй черты, верх знака там же, где у цифр.
    height = (top - shift) / top
    for op, points in letter.value:
        getattr(pen, op)(*[p and (round(p[0]), round(p[1] * height)) for p in points])
    pen.moveTo((round(left + slant), round(top - thick)))
    for point in ((left + slant, top), (right + slant, top), (right + slant, top - thick)):
        pen.lineTo(tuple(map(round, point)))
    pen.closePath()
    font["glyf"]["tenge"] = pen.glyph()
    font["hmtx"]["tenge"] = font["hmtx"][name]
    font.setGlyphOrder([*[g for g in font.getGlyphOrder() if g != "tenge"], "tenge"])
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap[0x20B8] = "tenge"


def main() -> None:
    source = Path(sys.argv[1])
    for style, (weight, slope) in STYLES.items():
        font = instantiateVariableFont(TTFont(source / f"Exo2{slope}[wght].ttf"), {"wght": weight}, updateFontNames=True)
        tenge(font)
        font.save(OUT / f"Exo2-{style}.ttf")
    (OUT / "Exo2-LICENSE.txt").write_text((source / "OFL.txt").read_text())


main()
