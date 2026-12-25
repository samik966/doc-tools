#!/usr/bin/env python3
"""Cut the Word to PDF fonts into the files the docx engine downloads.

Each face becomes two WOFF 1.0 files in web/src/platform/fonts/ (shared by the
docx and pdf engines):
<face>.woff covers Latin text, <face>-ext.woff adds Greek, Cyrillic and
Vietnamese (none for Caladea, which has no such glyphs: the engine falls back
to Liberation Serif). Hinting and layout tables are dropped: the engine neither hints
nor shapes. WOFF 1.0 is zlib per table, which the engine inflates itself.

Carlito and Liberation reserve their names under the OFL, so their cut
files, being Modified Versions, are renamed (RENAMED). The engine names the
fonts it embeds in PDFs itself.

The Latin ranges must match `typeset::font::is_basic`; a Rust test checks
that every face covers them.

Needs fontTools (pip install fonttools) and the source fonts, e.g. Debian's
fonts-crosextra-carlito, fonts-crosextra-caladea and fonts-liberation:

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


if __name__ == '__main__':
    main()
