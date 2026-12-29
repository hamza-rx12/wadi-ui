"""Makes the small fonts of the tests from fonts that are installed.

    uv run --with fonttools==4.60.1 tests/fonts/make.py

The tests use the stored files, so nobody needs this to run them. Run it to add characters.
Every source is under the SIL Open Font License 1.1 without a reserved name, see OFL.txt.
The font with colours is drawn here, as few letters use every way to fill a shape.
"""

from pathlib import Path

from fontTools import subset
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

FONTS = Path("/usr/share/fonts")
LATIN = "".join(map(chr, range(0x20, 0x7F))) + "–—…’“”éïöüñß›•\u0301"
ARABIC = " ملاحظاتجديدةمرحبابالعالمقائمةالتسوقهذانصطويليجبأنينتهيبنقاط،.…\u064e\u0651"
HAN = "今天的笔记你好世界购物清单这是一段很长文字需要换行显示直骨，。…"
# A face, a hand with a skin tone, and an astronaut made of two emoji.
EMOJI = "😀👍🏽👩🚀\u200d"

SOURCES = [
    # One variable font for every weight. A second axis would only make it larger.
    ("Wadi Test Sans", "sans.ttf", "Adwaita/AdwaitaSans-Regular.ttf", 0, LATIN),
    ("Wadi Test Arabic", "arabic.ttf", "noto/NotoNaskhArabic-Regular.ttf", 0, ARABIC),
    ("Wadi Test Han", "han.otf", "noto-cjk/NotoSansCJK-Regular.ttc", 2, HAN),
    ("Wadi Test Emoji", "emoji.ttf", "noto/NotoColorEmoji.ttf", 0, EMOJI),
]

for family, file, source, number, text in SOURCES:
    options = subset.Options(hinting=False, notdef_outline=True)
    options.drop_tables += ["STAT", "MVAR"]
    # Only what plain text uses. Alternates and small capitals would triple the size.
    options.layout_features = "ccmp calt init medi fina isol rlig liga mark mkmk kern locl".split()
    # Without the time, the same characters give the same file.
    font = TTFont(FONTS / source, fontNumber=number, recalcTimestamp=False)
    subsetter = subset.Subsetter(options)
    subsetter.populate(text=text)
    subsetter.subset(font)
    if "fvar" in font:
        instancer.instantiateVariableFont(font, {"opsz": 14}, inplace=True)
    names = font["name"]
    copyright = names.getDebugName(0)
    # The axis keeps its name.
    kept = [record for record in names.names if record.nameID > 255]
    names.names = kept
    licence = "SIL Open Font License 1.1"
    short = family.replace(" ", "")
    texts = {0: copyright, 1: family, 2: "Regular", 4: family, 6: short, 13: licence}
    for key, value in texts.items():
        names.setName(value, key, 3, 1, 0x409)
    target = Path(__file__).with_name(file)
    font.save(target)
    print(f"{file}: {target.stat().st_size} bytes, {len(font.getGlyphOrder())} glyphs")


def rectangle(left, bottom, right, top):
    pen = TTGlyphPen(None)
    pen.moveTo((left, bottom))
    for point in [(left, top), (right, top), (right, bottom)]:
        pen.lineTo(point)
    pen.closePath()
    return pen.glyph()


def stops(*colors):
    line = [{"StopOffset": i / (len(colors) - 1), "PaletteIndex": c, "Alpha": 1.0} for i, c in enumerate(colors)]
    return {"Extend": "pad", "ColorStop": line}


def shape(fill, glyph="square"):
    return {"Format": 10, "Glyph": glyph, "Paint": fill}


LINEAR = {"Format": 4, "ColorLine": stops(0, 1), "x0": 0, "y0": 0, "x1": 900, "y1": 0, "x2": 0, "y2": 900}
CIRCLES = {"x0": 450, "y0": 350, "r0": 0, "x1": 450, "y1": 350, "r1": 500}
RADIAL = {"Format": 6, "ColorLine": stops(2, 0), **CIRCLES}
SWEEP = {"Format": 8, "ColorLine": stops(0, 1, 2), "centerX": 450, "centerY": 350, "startAngle": 0, "endAngle": 360}
SOLID = {"Format": 2, "PaletteIndex": 1, "Alpha": 0.8}
TURNED = {"Format": 26, "Paint": shape(SOLID, "bar"), "angle": 45, "centerX": 450, "centerY": 350}
MIXED = {"Format": 32, "SourcePaint": TURNED, "CompositeMode": "multiply", "BackdropPaint": shape(LINEAR)}

characters = {"\u25a0": "flat", "\u25a1": "linear", "\u25a2": "radial", "\u25a3": "sweep", "\u25a4": "mixed"}
square, bar = rectangle(50, -100, 850, 700), rectangle(350, -100, 550, 700)
glyphs = {".notdef": square, "square": square, "bar": bar, **dict.fromkeys(characters.values(), square)}
builder = FontBuilder(1000, isTTF=True)
builder.setupGlyphOrder(list(glyphs))
builder.setupCharacterMap({ord(character): name for character, name in characters.items()})
builder.setupGlyf(glyphs)
builder.setupHorizontalMetrics({name: (900, 350 if name == "bar" else 50) for name in glyphs})
builder.setupHorizontalHeader(ascent=900, descent=-200)
builder.setupNameTable({"familyName": "Wadi Test Color", "styleName": "Regular"})
builder.setupOS2(sTypoAscender=900, sTypoDescender=-200, usWinAscent=900, usWinDescent=200)
builder.setupPost()
builder.updateHead(created=0, modified=0)
layers = {"flat": [("square", 0), ("bar", 0xFFFF)], "linear": shape(LINEAR), "radial": shape(RADIAL), "sweep": shape(SWEEP), "mixed": MIXED}
builder.setupCOLR(layers)
builder.setupCPAL([[(0.85, 0.2, 0.2, 1.0), (0.15, 0.4, 0.8, 1.0), (1.0, 0.85, 0.3, 1.0)]])
target = Path(__file__).with_name("color.ttf")
builder.save(target)
print(f"color.ttf: {target.stat().st_size} bytes, {len(glyphs)} glyphs")
