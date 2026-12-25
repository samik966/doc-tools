#!/usr/bin/env python3
"""Cut Noto Sans CJK into the slices text stamps download for Chinese,
Japanese and Korean.

The source is the Super OTC that Debian and Ubuntu ship as fonts-noto-cjk
(1:20230817+repack1-3, Noto Sans CJK 2.004), checked by SHA-256. Its SC face
is cut: every face holds every glyph, and the shape engine picks the
regional forms (Japanese, Korean, Traditional Chinese, Hong Kong) through
the `locl` feature by language.

Each slice of 128 codepoints (`pdf_font::scripts::cjk_slice`) of the CJK
ranges the font covers becomes web/fonts-cjk/cjk-<style>-<slice>.woff, the
slice in hex, regular and bold, so a stamp downloads only the slices its
text uses. Characters that combine are one slice each, so decomposed
text shapes in one font: the Hangul jamo (Extended-A and -B and the tone
marks included), and punctuation with the kana and their voiced sound marks. The outlines are
converted from CFF to TrueType (the engine embeds `glyf` fonts); hinting,
vertical metrics and the layout features horizontal text doesn't use are
dropped. Timestamps are fixed, so a cut is byte-for-byte reproducible and
the files' hashed names stay across releases.

The slices aren't committed: CI cuts them (cached by this script and the
source), and `vite/cjk-fonts.ts` bundles whatever web/fonts-cjk holds.

With --sample, it writes instead the few characters the engine's tests
use (SAMPLE) as one committed file, engine/crates/text-shape/fixtures/cjk-sample.woff.

Needs fontTools (pip install fonttools==4.69.1):

    scripts/cut-cjk.py /usr/share/fonts/opentype/noto [--sample]
"""
import hashlib
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from fontTools import subset
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTCollection, newTable

SOURCES = {
    'regular': ('NotoSansCJK-Regular.ttc', 'b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a'),
    'bold': ('NotoSansCJK-Bold.ttc', 'faa5f3656a78b2e2d450d27fe8382c778bc2b6bb5ea29c986664a6a435056ceb'),
}
FACE = 'Noto Sans CJK SC'
SLICE = 128
# Characters that combine with each other → the slice they share; the
# first range that holds a character wins. Must match `pdf_font::scripts`.
JOINED = [
    (0x1100, 0x11FF, 0x22), (0xA960, 0xA97F, 0x22), (0xD7B0, 0xD7FF, 0x22), (0x302E, 0x302F, 0x22),
    (0x3000, 0x30FF, 0x60),
]
# Must match `pdf_font::scripts::CJK`.
RANGES = [
    (0x1100, 0x11FF),    # Hangul Jamo
    (0x2E80, 0x2FFF),    # radicals, ideographic description
    (0x3000, 0x33FF),    # CJK symbols and punctuation, kana, Bopomofo, compatibility jamo, enclosed, compatibility
    (0x3400, 0x4DBF),    # Extension A
    (0x4E00, 0x9FFF),    # Unified Ideographs
    (0xA960, 0xA97F),    # Hangul Jamo Extended-A
    (0xAC00, 0xD7FF),    # Hangul syllables, Jamo Extended-B
    (0xF900, 0xFAFF),    # compatibility ideographs
    (0xFE30, 0xFE4F),    # compatibility forms
    (0xFF00, 0xFFEF),    # halfwidth and fullwidth forms
    (0x1F200, 0x1F2FF),  # enclosed ideographic supplement
    (0x20000, 0x3FFFF),  # Extensions B and later
]
SAMPLE = '가아骨草稿第页共机密葛ドラフトひらがなこご\u3099초안\u110e\u1169\u110b\u1161\u11ab、。（）１２３\u3000'
# The features HarfBuzz applies to horizontal text by default (vertical
# forms and optional styles would only add glyphs).
FEATURES = ['ccmp', 'locl', 'rlig', 'liga', 'clig', 'calt', 'kern', 'mark', 'mkmk', 'ljmo', 'vjmo', 'tjmo']


def slice_of(c: int) -> int:
    for start, end, joined in JOINED:
        if start <= c <= end:
            return joined
    return c // SLICE


def face(path: Path):
    for font in TTCollection(path).fonts:
        if font['name'].getDebugName(1) == FACE:
            return font
    sys.exit(f'{path} has no {FACE} face')


def to_glyf(font) -> None:
    """CFF outlines → TrueType quadratic outlines, within one font unit."""
    glyphs = font.getGlyphSet()
    order = font.getGlyphOrder()
    glyf = newTable('glyf')
    glyf.glyphOrder = order
    glyf.glyphs = {}
    for name in order:
        pen = TTGlyphPen(glyphs)
        glyphs[name].draw(Cu2QuPen(pen, 1.0, reverse_direction=True))
        glyf.glyphs[name] = pen.glyph()
    del font['CFF ']
    font['glyf'] = glyf
    font['loca'] = newTable('loca')
    maxp = font['maxp']
    maxp.tableVersion = 0x00010000
    for field in ('maxZones', 'maxTwilightPoints', 'maxStorage', 'maxFunctionDefs', 'maxInstructionDefs',
                  'maxStackElements', 'maxSizeOfInstructions', 'maxComponentElements', 'maxPoints',
                  'maxContours', 'maxCompositePoints', 'maxCompositeContours', 'maxComponentDepth'):
        setattr(maxp, field, 0)
    maxp.maxZones = 1
    font['head'].glyphDataFormat = 0
    font['post'].formatType = 3.0
    font.sfntVersion = '\0\1\0\0'


def cut(job) -> str:
    source, chars, target = job
    font = face(source)
    options = subset.Options()
    options.layout_features = FEATURES
    options.hinting = False
    options.notdef_outline = True
    options.name_IDs = [0, 1, 2, 4, 6, 13, 14]
    options.drop_tables += ['DSIG', 'VORG', 'vhea', 'vmtx']
    subsetter = subset.Subsetter(options)
    # The space and the no-break space, which every script font has: the
    # shape engine draws them in the font of the text beside them. And the
    # ideographic and Hangul tone marks, which it shapes with the character
    # before them, in that character's font.
    subsetter.populate(unicodes=[0x20, 0xA0, *range(0x302A, 0x3030), *chars])
    subsetter.subset(font)
    to_glyf(font)
    font['head'].modified = font['head'].created
    font.recalcTimestamp = False
    font.flavor = 'woff'
    font.save(target)
    return target.name


def check(source: Path, digest: str) -> None:
    if hashlib.sha256(source.read_bytes()).hexdigest() != digest:
        sys.exit(f'{source} is not the expected Noto Sans CJK 2.004 file')


def main() -> None:
    args = [a for a in sys.argv[1:] if a != '--sample']
    root = Path(args[0] if args else '/usr/share/fonts/opentype/noto')
    repo = Path(__file__).resolve().parent.parent
    if '--sample' in sys.argv:
        name, digest = SOURCES['regular']
        check(root / name, digest)
        target = repo / 'engine/crates/text-shape/fixtures/cjk-sample.woff'
        target.parent.mkdir(exist_ok=True)
        print(cut((root / name, [ord(c) for c in SAMPLE], target)))
        return
    out = repo / 'web/fonts-cjk'
    out.mkdir(exist_ok=True)
    for old in out.glob('*.woff'):
        old.unlink()
    jobs = []
    for style, (name, digest) in SOURCES.items():
        source = root / name
        check(source, digest)
        cmap = face(source).getBestCmap()
        slices: dict[int, list[int]] = {}
        for c in sorted(cmap):
            if any(start <= c <= end for start, end in RANGES):
                slices.setdefault(slice_of(c), []).append(c)
        jobs += [(source, chars, out / f'cjk-{style}-{n:x}.woff') for n, chars in slices.items()]
    with ProcessPoolExecutor() as pool:
        for name in pool.map(cut, jobs, chunksize=4):
            print(name)


if __name__ == '__main__':
    main()
