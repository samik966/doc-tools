#!/usr/bin/env python3
"""Cut the fonts the engines embed in PDFs into the files they download.

Each face becomes two WOFF 1.0 files in web/src/platform/fonts/ (shared by the
docx and pdf engines):
<face>.woff covers Latin text, <face>-ext.woff adds Greek, Cyrillic and
Vietnamese (none for Caladea, which has no such glyphs: the engine falls back
to Liberation Serif). Hinting and layout tables are dropped: the engine neither hints
nor shapes. WOFF 1.0 is zlib per table, which the engine inflates itself.

Text stamps in scripts that need shaping use Noto Sans (SCRIPTS): one file per
script and weight, <script>-<style>.woff, with that script's blocks and the
digits and punctuation the font draws in its own style. Their layout tables
(GSUB, GPOS, GDEF) are kept for the shape engine; hinting is dropped. The
blocks must match `pdf_font::scripts::SCRIPTS`; a Rust test checks each file.

Carlito and Liberation reserve their names under the OFL, so their cut
files, being Modified Versions, are renamed (RENAMED). The engine names the
fonts it embeds in PDFs itself.

The Latin ranges must match `typeset::font::is_basic`; a Rust test checks
that every face covers them.

Needs fontTools (pip install fonttools) and the source fonts, e.g. Debian's
fonts-crosextra-carlito, fonts-crosextra-caladea, fonts-liberation and
fonts-noto-core:

    scripts/cut-fonts.py /usr/share/fonts/truetype
"""
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

BASIC = [
    (0x0020, 0x007E), (0x00A0, 0x024F),  # Latin, Latin-1, Extended-A and -B (Romanian ș, ț)
    (0x02B0, 0x02FF), (0x0300, 0x036F),  # spacing modifiers, combining marks
    (0x2000, 0x206F), (0x20A0, 0x20CF),  # punctuation, currency
    (0x2100, 0x214F), (0x2190, 0x2199),  # letterlike symbols, arrows
    (0x2212, 0x2212), (0x221E, 0x221E), (0x2248, 0x2248), (0x2260, 0x2260), (0x2264, 0x2265),  # − ∞ ≈ ≠ ≤ ≥
    (0x25A0, 0x25A0), (0x25AA, 0x25AB), (0x25CB, 0x25CB), (0x25CF, 0x25CF), (0x25E6, 0x25E6),  # list bullets
    (0xFB00, 0xFB06),                    # Latin ligatures
]
EXTENDED = BASIC + [(0x0370, 0x03FF), (0x0400, 0x052F), (0x1E00, 0x1EFF), (0x1F00, 0x1FFF)]

FACES = {
    'carlito': 'crosextra/Carlito-{}.ttf',
    'caladea': 'crosextra/Caladea-{}.ttf',
    'liberation-sans': 'liberation/LiberationSans-{}.ttf',
    'liberation-serif': 'liberation/LiberationSerif-{}.ttf',
    'liberation-mono': 'liberation/LiberationMono-{}.ttf',
}
# OFL Reserved Font Name → name used in the cut files. Caladea reserves none.
RENAMED = {
    'Carlito': 'DT Sans',
    'Liberation Sans': 'DT Grotesk',
    'Liberation Serif': 'DT Roman',
    'Liberation Mono': 'DT Mono',
}
STYLES = {'regular': 'Regular', 'bold': 'Bold', 'italic': 'Italic', 'bold-italic': 'BoldItalic'}

# Digits, punctuation and the characters shaping needs (joiners, the dotted
# circle drawn for a mark with no base), kept where the script font has them.
COMMON = [
    (0x0020, 0x0040), (0x005B, 0x0060), (0x007B, 0x007E), (0x00A0, 0x00A0),
    (0x200B, 0x200F), (0x2010, 0x2027), (0x2030, 0x205E), (0x25CC, 0x25CC),
]
# Shared by the Indic scripts: the dandas, and the stress and Vedic marks
# Unicode puts in Devanagari's blocks.
DANDA = [(0x0951, 0x0954), (0x0964, 0x0965), (0x1CD0, 0x1CFF)]
# Script → (Noto Sans family, Unicode blocks).
SCRIPTS = {
    'devanagari': ('NotoSansDevanagari', [(0x0900, 0x097F), (0xA8E0, 0xA8FF), (0x1CD0, 0x1CFF)]),
    'bengali': ('NotoSansBengali', [(0x0980, 0x09FF)] + DANDA),
    'gurmukhi': ('NotoSansGurmukhi', [(0x0A00, 0x0A7F)] + DANDA),
    'gujarati': ('NotoSansGujarati', [(0x0A80, 0x0AFF)] + DANDA),
    'oriya': ('NotoSansOriya', [(0x0B00, 0x0B7F)] + DANDA),
    'tamil': ('NotoSansTamil', [(0x0B80, 0x0BFF)] + DANDA),
    'telugu': ('NotoSansTelugu', [(0x0C00, 0x0C7F)] + DANDA),
    'kannada': ('NotoSansKannada', [(0x0C80, 0x0CFF)] + DANDA),
    'malayalam': ('NotoSansMalayalam', [(0x0D00, 0x0D7F)] + DANDA),
    'sinhala': ('NotoSansSinhala', [(0x0D80, 0x0DFF)]),
    'thai': ('NotoSansThai', [(0x0E00, 0x0E7F)]),
    'lao': ('NotoSansLao', [(0x0E80, 0x0EFF)]),
    'myanmar': ('NotoSansMyanmar', [(0x1000, 0x109F), (0xA9E0, 0xA9FF), (0xAA60, 0xAA7F)]),
    'khmer': ('NotoSansKhmer', [(0x1780, 0x17FF), (0x19E0, 0x19FF)]),
    'hebrew': ('NotoSansHebrew', [(0x0590, 0x05FF), (0xFB1D, 0xFB4F)]),
    'arabic': ('NotoSansArabic', [(0x0600, 0x06FF), (0x0750, 0x077F), (0x08A0, 0x08FF), (0xFB50, 0xFDFF), (0xFE70, 0xFEFF)]),
}


def cut(source: Path, ranges, target: Path) -> None:
    options = subset.Options()
    options.flavor = 'woff'
    options.hinting = False
    options.layout_features = []
    options.drop_tables += ['GSUB', 'GPOS', 'GDEF', 'kern', 'DSIG', 'FFTM', 'gasp', 'hdmx', 'VDMX', 'LTSH']
    options.name_IDs = [0, 1, 2, 4, 6, 13, 14]  # copyright, names, license (OFL 1.1)
    options.notdef_outline = True
    font = TTFont(source)
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=[c for start, end in ranges for c in range(start, end + 1)])
    subsetter.subset(font)
    rename(font)
    font.flavor = 'woff'
    font.save(target)


def cut_script(source: Path, ranges, target: Path) -> None:
    options = subset.Options()
    options.flavor = 'woff'
    options.hinting = False
    options.layout_features = ['*']  # all of them: the shape engine applies what the script needs
    options.drop_tables += ['DSIG', 'FFTM', 'gasp', 'hdmx', 'VDMX', 'LTSH']
    options.name_IDs = [0, 1, 2, 4, 6, 13, 14]
    options.notdef_outline = True
    font = TTFont(source)
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=[c for start, end in ranges + COMMON for c in range(start, end + 1)])
    subsetter.subset(font)
    font.flavor = 'woff'
    font.save(target)


def rename(font: TTFont) -> None:
    """Replace a reserved family name in the family, full and PostScript names."""
    table = font['name']
    family = table.getDebugName(1)
    new = RENAMED.get(family)
    if new is None:
        return
    for record in table.names:
        if record.nameID in (1, 4):
            record.string = record.toUnicode().replace(family, new)
        elif record.nameID == 6:  # PostScript names have no spaces
            record.string = record.toUnicode().replace(family.replace(' ', ''), new.replace(' ', ''))


def main() -> None:
    root = Path(sys.argv[1] if len(sys.argv) > 1 else '/usr/share/fonts/truetype')
    out = Path(__file__).resolve().parent.parent / 'web/src/platform/fonts'
    out.mkdir(parents=True, exist_ok=True)
    for family, pattern in FACES.items():
        for style, file_style in STYLES.items():
            source = root / pattern.format(file_style)
            cut(source, BASIC, out / f'{family}-{style}.woff')
            if family != 'caladea':
                cut(source, EXTENDED, out / f'{family}-{style}-ext.woff')
            print(f'{family}-{style}')
    for script, (family, ranges) in SCRIPTS.items():
        for style in ('regular', 'bold'):
            cut_script(root / f'noto/{family}-{STYLES[style]}.ttf', ranges, out / f'{script}-{style}.woff')
        print(script)


if __name__ == '__main__':
    main()
