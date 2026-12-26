#!/usr/bin/env bash
# Regenerates the test fixtures. Needs python3, qpdf and LibreOffice (soffice).
# All content is synthetic, so the files are license-free.
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT

# 1. text-2p.pdf: real-world-style PDF (embedded fonts) from LibreOffice.
cat > "$tmp/text-2p.html" <<'HTML'
<html><body>
<h1>Fixture page one</h1><p>Plain paragraph with <b>bold</b> and <i>italic</i> text. Ünïcödé ✓</p>
<p style="page-break-before: always">Fixture page two.</p>
</body></html>
HTML
soffice --headless --convert-to pdf:writer_web_pdf_Export --outdir "$tmp" "$tmp/text-2p.html" >/dev/null
cp "$tmp/text-2p.pdf" text-2p.pdf

# 2. inherited-3p.pdf: Resources, MediaBox and Rotate only on the page-tree root.
python3 - "$tmp/inherited-raw.pdf" <<'PY'
import sys
objs = [
  b"<< /Type /Catalog /Pages 2 0 R >>",
  b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 300 200] /Rotate 90 /Resources << /Font << /F1 6 0 R >> >> >>",
]
for n in range(3):
  objs.append(b"<< /Type /Page /Parent 2 0 R /Contents %d 0 R >>" % (7 + n))
objs.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
for n in range(3):
  s = b"BT /F1 24 Tf 20 100 Td (Inherited page %d) Tj ET" % (n + 1)
  objs.append(b"<< /Length %d >>\nstream\n" % len(s) + s + b"\nendstream")
out = bytearray(b"%PDF-1.4\n"); offs = []
for i, o in enumerate(objs, 1):
  offs.append(len(out)); out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
x = len(out); out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
for o in offs: out += b"%010d 00000 n \n" % o
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(sys.argv[1], "wb").write(out)
PY
qpdf --object-streams=disable "$tmp/inherited-raw.pdf" inherited-3p.pdf

# 3. xref-stream.pdf: object streams + cross-reference stream (PDF 1.5+).
qpdf --object-streams=generate text-2p.pdf xref-stream.pdf

# 3b. long-300p.pdf: text-2p.pdf 150 times, for lists that render only part of their pages.
qpdf --empty --pages $(for _ in $(seq 150); do printf 'text-2p.pdf '; done) -- long-300p.pdf

# 4. broken-xref.pdf: valid objects, wrong startxref offset (needs repair).
python3 - <<'PY'
d = open("text-2p.pdf", "rb").read()
i = d.rfind(b"startxref")
open("broken-xref.pdf", "wb").write(d[:i] + b"startxref\n123\n%%EOF\n")
PY

# 5. Encrypted (AES-256): owner password only, and user + owner password.
qpdf --encrypt "" owner-secret 256 -- text-2p.pdf encrypted-owner.pdf
qpdf --encrypt user-secret owner-secret 256 -- text-2p.pdf encrypted-user.pdf
# AES-128 (revision 4): the password is stored in PDFDocEncoding, and its
# NFKC form (µ → μ) has no PDFDocEncoding byte, so it must be used as typed.
qpdf --password-mode=unicode --encrypt "5µm" owner-secret 128 --use-aes=y -- text-2p.pdf encrypted-legacy.pdf
# AES-256 with metadata in the clear (--cleartext-metadata, which qpdf 11
# honours for a stream of /Type /Metadata), its /Type then blanked out: the
# parser knows it only by the catalog's /Metadata reference.
python3 - "$tmp/metadata-raw.pdf" <<'PY'
import sys
xmp = b"<x:xmpmeta>Clear metadata</x:xmpmeta>".ljust(48)
assert len(xmp) == 48
content = b"BT /F1 12 Tf (Secret words) Tj ET " * 8
objs = [
    b"<< /Type /Catalog /Pages 2 0 R /Metadata 5 0 R >>",
    b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
    b"<< /Length %d >>\nstream\n%s\nendstream" % (len(content), content),
    b"<< /Type /Metadata /Length 48 >>\nstream\n%s\nendstream" % xmp,
]
out = bytearray(b"%PDF-1.7\n"); offsets = []
for i, body in enumerate(objs):
    offsets.append(len(out)); out += b"%d 0 obj\n%s\nendobj\n" % (i + 1, body)
xref = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
open(sys.argv[1], "wb").write(out)
PY
qpdf --compress-streams=n --encrypt user-secret owner-secret 256 --cleartext-metadata -- "$tmp/metadata-raw.pdf" "$tmp/metadata-sealed.pdf"
python3 - "$tmp/metadata-sealed.pdf" <<'PY'
import re, sys
d = bytearray(open(sys.argv[1], "rb").read())
at = d.find(b"Clear metadata")
assert at > 0, "qpdf encrypted the metadata: needs qpdf 11"
m = list(re.finditer(rb"/Type\s*/Metadata", bytes(d[:at])))[-1]
d[m.start():m.end()] = b" " * (m.end() - m.start())
open("encrypted-clear-metadata.pdf", "wb").write(d)
PY

ls -l *.pdf

# 6. uncompressed.pdf: every stream decoded, no object streams (for compress).
qpdf --stream-data=uncompress --object-streams=disable text-2p.pdf uncompressed.pdf

# 7. Images for images → PDF. Small synthetic pictures covering every path:
#    JPEG passthrough (RGB with EXIF orientation, grayscale, Adobe CMYK),
#    PNG passthrough (RGB, palette, 16-bit gray, sRGB ICC + eXIf orientation)
#    and decode-first (RGBA). The ICC fixtures carry an sRGB profile.
python3 - <<'PY'
from PIL import Image, ImageCms
def gradient(mode, w, h):
    img = Image.new("RGB", (w, h))
    img.putdata([(x * 255 // w, y * 255 // h, 128) for y in range(h) for x in range(w)])
    return img.convert(mode)
exif = Image.Exif(); exif[0x0112] = 6  # rotate 90° clockwise to display
gradient("RGB", 40, 20).save("photo-exif6.jpg", quality=80, exif=exif.tobytes())
gradient("L", 30, 30).save("gray.jpg", quality=80)
gradient("CMYK", 20, 30).save("cmyk.jpg", quality=80)  # PIL writes an Adobe APP14 marker
gradient("RGB", 24, 16).save("rgb.png")
gradient("RGB", 24, 16).quantize(16).save("palette.png")
gradient("L", 16, 16).convert("I").point(lambda v: v * 257).convert("I;16").save("gray16.png")
rgba = gradient("RGBA", 16, 16); rgba.putalpha(Image.linear_gradient("L").resize((16, 16)))
rgba.save("rgba.png")
srgb = ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes()
gradient("RGB", 20, 10).save("icc.jpg", quality=80, icc_profile=srgb)
gradient("RGB", 20, 10).save("icc-exif6.png", icc_profile=srgb, exif=exif.tobytes())
PY

# 8. report.docx: a Word document as LibreOffice writes it, for Word → PDF:
#    headings, Calibri and Cambria body text, bold/italic/underline, centred
#    and justified paragraphs, a forced page break, A4 margins, about 3 pages.
python3 - "$tmp/report.html" <<'PY'
import sys
words = ("Every paragraph in this fixture is synthetic text that wraps across "
         "several lines so line breaking, justification and pagination are exercised. ")
body = [
  '<h1 style="font-family:Cambria;text-align:center">Quarterly fixture report</h1>',
  '<p style="font-family:Calibri;font-size:11pt">An opening paragraph with <b>bold</b>, '
  '<i>italic</i> and <u>underlined</u> words, and accented letters: café, naïve, Ærø.</p>',
]
for n in range(1, 13):
  body.append(f'<h2 style="font-family:Cambria">Section {n}</h2>')
  body.append(f'<p style="font-family:Calibri;font-size:11pt;text-align:justify">{words * 4}</p>')
  if n == 6:
    body.append('<p style="page-break-before:always;font-family:Calibri">After a page break.</p>')
open(sys.argv[1], "w").write(
  '<html><head><style>@page { size: 21cm 29.7cm; margin: 2.5cm }</style></head><body>'
  + "".join(body) + "</body></html>")
PY
# Import as a Writer document, not Writer/Web (which collapses paragraph spacing like HTML).
soffice --headless --infilter='HTML (StarWriter)' --convert-to 'docx:MS Word 2007 XML' --outdir "$tmp" "$tmp/report.html" >/dev/null
cp "$tmp/report.docx" report.docx

# 9. lists.docx: lists, tab stops and keep rules as LibreOffice writes them:
#    a contents page with right-aligned page numbers on dot leaders, nested
#    numbered lists (1. / a)), a bullet list, headings kept with the next
#    paragraph, and a soft hyphen inside a long word. Written as flat ODT so
#    each property is explicit.
python3 - "$tmp/lists.fodt" <<'PY'
import sys
words = ("Each item is long enough to wrap onto a second line, so the hanging "
         "indent of the list level is visible in the output. ")
toc = "".join(
  f'<text:p text:style-name="TOC">Chapter {n}: synthetic heading<text:tab/>{n * 3}</text:p>'
  for n in range(1, 9))
def numbered(depth):
  items = []
  for n in range(1, 4):
    inner = f'<text:list>{numbered(depth + 1)}</text:list>' if depth == 0 and n == 2 else ''
    items.append(f'<text:list-item><text:p text:style-name="Item">{words}</text:p>{inner}</text:list-item>')
  return "".join(items)
sections = []
for n in range(1, 9):
  sections.append(f'<text:h text:style-name="Head" text:outline-level="1">Chapter {n}</text:h>')
  sections.append(f'<text:list text:style-name="Numbers">{numbered(0)}</text:list>')
  sections.append(f'<text:list text:style-name="Bullets">'
                  + f'<text:list-item><text:p text:style-name="Item">{words}</text:p></text:list-item>' * 2
                  + '</text:list>')
  sections.append('<text:p text:style-name="Body">Hyphenation: '
                  + 'supercalifragilistic\u00adexpialidocious ' * 12 + '</text:p>')
open(sys.argv[1], "w").write(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
<office:font-face-decls><style:font-face style:name="Calibri" svg:font-family="Calibri" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"/></office:font-face-decls>
<office:styles>
 <style:default-style style:family="paragraph"><style:paragraph-properties style:tab-stop-distance="1.27cm"/>
  <style:text-properties style:font-name="Calibri" fo:font-size="11pt"/></style:default-style>
 <style:style style:name="Body" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2cm" fo:text-align="justify"/></style:style>
 <style:style style:name="Item" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.1cm"/></style:style>
 <style:style style:name="Head" style:family="paragraph"><style:paragraph-properties fo:margin-top="0.6cm" fo:margin-bottom="0.2cm" fo:keep-with-next="always" fo:keep-together="always"/>
  <style:text-properties fo:font-size="16pt" fo:font-weight="bold"/></style:style>
 <style:style style:name="TOC" style:family="paragraph"><style:paragraph-properties>
  <style:tab-stops><style:tab-stop style:position="16cm" style:type="right" style:leader-style="dotted" style:leader-text="."/></style:tab-stops>
 </style:paragraph-properties></style:style>
 <text:list-style style:name="Numbers">
  <text:list-level-style-number text:level="1" style:num-format="1" style:num-suffix=".">
   <style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" text:list-tab-stop-position="1.27cm" fo:text-indent="-0.635cm" fo:margin-left="1.27cm"/></style:list-level-properties></text:list-level-style-number>
  <text:list-level-style-number text:level="2" style:num-format="a" style:num-suffix=")">
   <style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" text:list-tab-stop-position="2.54cm" fo:text-indent="-0.635cm" fo:margin-left="2.54cm"/></style:list-level-properties></text:list-level-style-number>
 </text:list-style>
 <text:list-style style:name="Bullets">
  <text:list-level-style-bullet text:level="1" text:bullet-char="•">
   <style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" text:list-tab-stop-position="1.27cm" fo:text-indent="-0.635cm" fo:margin-left="1.27cm"/></style:list-level-properties></text:list-level-style-bullet>
 </text:list-style>
</office:styles>
<office:automatic-styles><style:page-layout style:name="A4"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="2.5cm" fo:margin-bottom="2.5cm" fo:margin-left="2.5cm" fo:margin-right="2.5cm"/></style:page-layout></office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="A4"/></office:master-styles>
<office:body><office:text>
<text:h text:style-name="Head" text:outline-level="1">Contents</text:h>{toc}{"".join(sections)}
</office:text></office:body></office:document>''')
PY
soffice --headless --convert-to 'docx:MS Word 2007 XML' --outdir "$tmp" "$tmp/lists.fodt" >/dev/null
cp "$tmp/lists.docx" lists.docx

# 10. headers.docx: headers and footers as LibreOffice writes them: a title
#     page with its own header, even and odd headers, PAGE of NUMPAGES
#     footers, contents entries linking to bookmarked headings, web and mail
#     links, and an appendix that starts on an odd page numbered i, ii, ...
python3 - "$tmp/headers.fodt" <<'PY'
import sys
words = ("This paragraph is synthetic filler, long enough to wrap over several lines "
         "so that each chapter spans more than one page of the document. ")
toc = "".join(
  f'<text:p text:style-name="TOC"><text:a xlink:type="simple" xlink:href="#ch{n}">Chapter {n}<text:tab/>{n}</text:a></text:p>'
  for n in range(1, 5))
chapters = []
for n in range(1, 5):
  chapters.append(f'<text:h text:style-name="Head" text:outline-level="1"><text:bookmark text:name="ch{n}"/>Chapter {n}</text:h>')
  chapters.append(f'<text:h text:style-name="Sub" text:outline-level="2">Section {n}.1</text:h>')
  chapters.append(f'<text:p text:style-name="Body">{words * 28}</text:p>')
links = ('<text:p text:style-name="Body">Links: <text:a xlink:type="simple" xlink:href="https://example.com/">example.com</text:a>'
         ' and <text:a xlink:type="simple" xlink:href="mailto:someone@example.com">mail</text:a>.</text:p>')
appendix = (f'<text:h text:style-name="AppendixHead" text:outline-level="1">Appendix</text:h>'
            f'<text:p text:style-name="Body">{words * 12}</text:p>')
footer = '<text:p text:style-name="Foot">Page <text:page-number text:select-page="current"/> of <text:page-count/></text:p>'
open(sys.argv[1], "w").write(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 xmlns:xlink="http://www.w3.org/1999/xlink"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
<office:font-face-decls><style:font-face style:name="Calibri" svg:font-family="Calibri"/></office:font-face-decls>
<office:styles>
 <style:default-style style:family="paragraph"><style:text-properties style:font-name="Calibri" fo:font-size="11pt"/></style:default-style>
 <style:style style:name="Body" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2cm" fo:text-align="justify"/></style:style>
 <style:style style:name="Foot" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/></style:style>
 <style:style style:name="Head" style:family="paragraph" style:default-outline-level="1"><style:paragraph-properties fo:margin-top="0.6cm" fo:margin-bottom="0.2cm" fo:keep-with-next="always"/>
  <style:text-properties fo:font-size="16pt" fo:font-weight="bold"/></style:style>
 <style:style style:name="Sub" style:family="paragraph" style:default-outline-level="2"><style:paragraph-properties fo:margin-top="0.4cm" fo:margin-bottom="0.2cm" fo:keep-with-next="always"/>
  <style:text-properties fo:font-size="13pt" fo:font-weight="bold"/></style:style>
 <style:style style:name="TOC" style:family="paragraph"><style:paragraph-properties>
  <style:tab-stops><style:tab-stop style:position="16cm" style:type="right" style:leader-style="dotted" style:leader-text="."/></style:tab-stops>
 </style:paragraph-properties></style:style>
</office:styles>
<office:automatic-styles>
 <style:style style:name="AppendixHead" style:family="paragraph" style:parent-style-name="Head" style:master-page-name="Appendix"><style:paragraph-properties style:page-number="1"/></style:style>
 <style:style style:name="ChapterStart" style:family="paragraph" style:parent-style-name="Head" style:master-page-name="Standard"><style:paragraph-properties style:page-number="auto"/></style:style>
 <style:page-layout style:name="A4"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="2cm" fo:margin-bottom="2cm" fo:margin-left="2.5cm" fo:margin-right="2.5cm"/>
  <style:header-style><style:header-footer-properties fo:min-height="0.6cm" fo:margin-bottom="0.5cm"/></style:header-style>
  <style:footer-style><style:header-footer-properties fo:min-height="0.6cm" fo:margin-top="0.5cm"/></style:footer-style></style:page-layout>
 <style:page-layout style:name="A4Right" style:page-usage="right"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="2cm" fo:margin-bottom="2cm" fo:margin-left="2.5cm" fo:margin-right="2.5cm" style:num-format="i"/>
  <style:footer-style><style:header-footer-properties fo:min-height="0.6cm" fo:margin-top="0.5cm"/></style:footer-style></style:page-layout>
</office:automatic-styles>
<office:master-styles>
 <style:master-page style:name="Standard" style:page-layout-name="A4">
  <style:header><text:p text:style-name="Foot">Synthetic report</text:p></style:header>
  <style:header-left><text:p text:style-name="Foot">Synthetic report, even page</text:p></style:header-left>
  <style:header-first><text:p text:style-name="Foot">Title page</text:p></style:header-first>
  <style:footer>{footer}</style:footer>
 </style:master-page>
 <style:master-page style:name="Appendix" style:page-layout-name="A4Right">
  <style:footer>{footer}</style:footer>
 </style:master-page>
</office:master-styles>
<office:body><office:text>
<text:h text:style-name="Head" text:outline-level="1">Contents</text:h>{toc}{links}{"".join(chapters)}{appendix}
</office:text></office:body></office:document>''')
PY
soffice --headless --convert-to 'docx:MS Word 2007 XML' --outdir "$tmp" "$tmp/headers.fodt" >/dev/null
cp "$tmp/headers.docx" headers.docx

# 11. tables.docx: tables as LibreOffice writes them: a shaded header row,
#     cells merged across columns and down rows, a fixed-height row, a
#     table nested in a cell, and a long table that continues on the next
#     pages under its repeated header row. Written as flat ODT.
python3 - "$tmp/tables.fodt" <<'PY'
import sys
def cell(text, style="Cell", attrs=""):
  return f'<table:table-cell table:style-name="{style}" office:value-type="string"{attrs}><text:p text:style-name="CellText">{text}</text:p></table:table-cell>'
covered = '<table:covered-table-cell/>'
words = "Synthetic filler text that wraps inside a narrow cell. "
merged = f'''<table:table table:name="Merged" table:style-name="Table">
<table:table-column table:style-name="ColA"/><table:table-column table:style-name="ColB" table:number-columns-repeated="2"/>
<table:table-header-rows><table:table-row>{cell("Region", "Head")}{cell("Quarter", "Head", ' table:number-columns-spanned="2"')}{covered}</table:table-row></table:table-header-rows>
<table:table-row>{cell("North", attrs=' table:number-rows-spanned="2"')}{cell("Q1")}{cell(words * 3)}</table:table-row>
<table:table-row>{covered}{cell("Q2")}{cell("Steady")}</table:table-row>
<table:table-row table:style-name="Fixed">{cell("South")}{cell("Q1")}{cell("Fixed height row")}</table:table-row>
</table:table>'''
nested = f'''<table:table table:name="Inner" table:style-name="Inner">
<table:table-column table:style-name="InnerCol" table:number-columns-repeated="2"/>
<table:table-row>{cell("Inner A")}{cell("Inner B")}</table:table-row></table:table>'''
outer = f'''<table:table table:name="Outer" table:style-name="Table">
<table:table-column table:style-name="ColA"/><table:table-column table:style-name="ColC"/>
<table:table-row>{cell("Outer")}<table:table-cell table:style-name="Cell" office:value-type="string"><text:p text:style-name="CellText">Before the nested table</text:p>{nested}<text:p text:style-name="CellText">After the nested table</text:p></table:table-cell></table:table-row>
</table:table>'''
rows = "".join(f'<table:table-row>{cell(f"Item {i}")}{cell(f"{i * 7} units")}{cell("In stock" if i % 3 else "On order")}</table:table-row>' for i in range(1, 91))
long = f'''<table:table table:name="Inventory" table:style-name="Table">
<table:table-column table:style-name="ColA"/><table:table-column table:style-name="ColB" table:number-columns-repeated="2"/>
<table:table-header-rows><table:table-row>{cell("Item", "Head")}{cell("Quantity", "Head")}{cell("Status", "Head")}</table:table-row></table:table-header-rows>
{rows}</table:table>'''
open(sys.argv[1], "w").write(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
<office:font-face-decls><style:font-face style:name="Calibri" svg:font-family="Calibri"/></office:font-face-decls>
<office:styles>
 <style:default-style style:family="paragraph"><style:text-properties style:font-name="Calibri" fo:font-size="11pt"/></style:default-style>
 <style:style style:name="Body" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2cm"/></style:style>
 <style:style style:name="CellText" style:family="paragraph"/>
 <style:style style:name="Head1" style:family="paragraph" style:default-outline-level="1"><style:paragraph-properties fo:margin-top="0.4cm" fo:margin-bottom="0.2cm" fo:keep-with-next="always"/>
  <style:text-properties fo:font-size="14pt" fo:font-weight="bold"/></style:style>
</office:styles>
<office:automatic-styles>
 <style:style style:name="Table" style:family="table"><style:table-properties style:width="16cm" table:align="left" fo:margin-bottom="0.3cm"/></style:style>
 <style:style style:name="Inner" style:family="table"><style:table-properties style:width="6cm" table:align="left"/></style:style>
 <style:style style:name="ColA" style:family="table-column"><style:table-column-properties style:column-width="4cm"/></style:style>
 <style:style style:name="ColB" style:family="table-column"><style:table-column-properties style:column-width="6cm"/></style:style>
 <style:style style:name="ColC" style:family="table-column"><style:table-column-properties style:column-width="12cm"/></style:style>
 <style:style style:name="InnerCol" style:family="table-column"><style:table-column-properties style:column-width="3cm"/></style:style>
 <style:style style:name="Fixed" style:family="table-row"><style:table-row-properties style:row-height="1.2cm"/></style:style>
 <style:style style:name="Cell" style:family="table-cell"><style:table-cell-properties fo:padding="0.1cm" fo:border="0.5pt solid #000000"/></style:style>
 <style:style style:name="Head" style:family="table-cell"><style:table-cell-properties fo:padding="0.1cm" fo:border="0.5pt solid #000000" fo:background-color="#4472c4"/></style:style>
 <style:page-layout style:name="A4"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="2cm" fo:margin-bottom="2cm" fo:margin-left="2.5cm" fo:margin-right="2.5cm"/></style:page-layout>
</office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="A4"/></office:master-styles>
<office:body><office:text>
<text:h text:style-name="Head1" text:outline-level="1">Merged cells</text:h>{merged}
<text:h text:style-name="Head1" text:outline-level="1">Nested table</text:h>{outer}
<text:h text:style-name="Head1" text:outline-level="1">Inventory</text:h>{long}
<text:p text:style-name="Body">End of the inventory.</text:p>
</office:text></office:body></office:document>''')
PY
soffice --headless --convert-to 'docx:MS Word 2007 XML' --outdir "$tmp" "$tmp/tables.fodt" >/dev/null
cp "$tmp/tables.docx" tables.docx

# 12. pictures.docx: pictures as LibreOffice writes them: in the line (one
#     cropped), a picture text wraps around, one behind the text at a fixed
#     place on the page, a PNG with transparency (decoded before embedding)
#     and a logo in the header. Uses the images of section 7.
python3 - "$tmp/pictures.fodt" <<'PY'
import base64, sys
def frame(image, width, height, anchor="as-char", style="Inline", extra=""):
  data = base64.b64encode(open(image, "rb").read()).decode()
  return (f'<draw:frame draw:style-name="{style}" text:anchor-type="{anchor}" svg:width="{width}" svg:height="{height}"{extra}>'
          f'<draw:image><office:binary-data>{data}</office:binary-data></draw:image></draw:frame>')
words = "Synthetic filler text that runs beside and below the pictures. " * 6
open(sys.argv[1], "w").write(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
<office:font-face-decls><style:font-face style:name="Calibri" svg:font-family="Calibri"/></office:font-face-decls>
<office:styles>
 <style:default-style style:family="paragraph"><style:text-properties style:font-name="Calibri" fo:font-size="11pt"/></style:default-style>
 <style:style style:name="Body" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2cm"/></style:style>
 <style:style style:name="Head1" style:family="paragraph" style:default-outline-level="1"><style:paragraph-properties fo:margin-top="0.4cm" fo:margin-bottom="0.2cm" fo:keep-with-next="always"/>
  <style:text-properties fo:font-size="14pt" fo:font-weight="bold"/></style:style>
</office:styles>
<office:automatic-styles>
 <style:style style:name="Inline" style:family="graphic"><style:graphic-properties style:vertical-pos="top" style:vertical-rel="baseline"/></style:style>
 <style:style style:name="Crop" style:family="graphic"><style:graphic-properties style:vertical-pos="top" style:vertical-rel="baseline" fo:clip="rect(0cm, 0cm, 0cm, 0.2cm)"/></style:style>
 <style:style style:name="Wrap" style:family="graphic"><style:graphic-properties style:wrap="parallel" style:horizontal-pos="center" style:horizontal-rel="paragraph" style:vertical-pos="top" style:vertical-rel="paragraph" fo:margin-top="0.2cm" fo:margin-bottom="0.2cm"/></style:style>
 <style:style style:name="Behind" style:family="graphic"><style:graphic-properties style:wrap="run-through" style:run-through="background" style:horizontal-pos="from-left" style:horizontal-rel="page" style:vertical-pos="from-top" style:vertical-rel="page"/></style:style>
 <style:page-layout style:name="A4"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="2cm" fo:margin-bottom="2cm" fo:margin-left="2.5cm" fo:margin-right="2.5cm"/>
  <style:header-style><style:header-footer-properties fo:min-height="0cm" fo:margin-bottom="0.3cm"/></style:header-style></style:page-layout>
</office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="A4">
 <style:header><text:p text:style-name="Body">{frame("photo-exif6.jpg", "0.8cm", "1.6cm")} Header with a logo</text:p></style:header>
</style:master-page></office:master-styles>
<office:body><office:text>
{frame("rgb.png", "4cm", "8cm", "page", "Behind", ' text:anchor-page-number="1" svg:x="14cm" svg:y="12cm"')}
<text:h text:style-name="Head1" text:outline-level="1">Pictures in the line</text:h>
<text:p text:style-name="Body">Before {frame("gray.jpg", "2cm", "2cm")} between {frame("gray.jpg", "1.5cm", "2cm", style="Crop")} and after a transparent one {frame("rgba.png", "2cm", "2cm")} at the end.</text:p>
<text:h text:style-name="Head1" text:outline-level="1">A picture text wraps around</text:h>
<text:p text:style-name="Body">{frame("palette.png", "6cm", "4cm", "paragraph", "Wrap")}{words}</text:p>
<text:h text:style-name="Head1" text:outline-level="1">Behind the text</text:h>
<text:p text:style-name="Body">{words}</text:p>
</office:text></office:body></office:document>''')
PY
soffice --headless --convert-to 'docx:MS Word 2007 XML' --outdir "$tmp" "$tmp/pictures.fodt" >/dev/null
cp "$tmp/pictures.docx" pictures.docx

# 13. notes.docx: footnotes and endnotes as LibreOffice writes them: notes on
#     several pages, one long enough to continue onto the next page, one in
#     a table cell, and endnotes numbered i, ii.
python3 - "$tmp/notes.fodt" <<'PY'
import sys
def note(text, cls="footnote"):
    return (f'<text:note text:note-class="{cls}"><text:note-citation>0</text:note-citation>'
            f'<text:note-body><text:p text:style-name="Note">{text}</text:p></text:note-body></text:note>')
words = "Synthetic filler text about nothing in particular, long enough to wrap. " * 5
paras = []
for i in range(14):
    n = note(f"A short note on paragraph {i + 1}.") if i % 3 == 0 else ""
    paras.append(f'<text:p text:style-name="Body">{words}{n}</text:p>')
long = " ".join([f"A long note, sentence {k}, that runs over many lines." for k in range(60)])
paras.insert(9, f'<text:p text:style-name="Body">{words}{note(long)}</text:p>')
table = ('<table:table table:name="T"><table:table-column table:number-columns-repeated="2"/>'
         f'<table:table-row><table:table-cell office:value-type="string"><text:p>Cell with a note{note("A note in a table.")}</text:p></table:table-cell>'
         '<table:table-cell office:value-type="string"><text:p>Plain cell</text:p></table:table-cell></table:table-row></table:table>')
paras.insert(4, table)
paras.append(f'<text:p text:style-name="Body">The end{note("First endnote.", "endnote")} of it{note("Second endnote.", "endnote")}.</text:p>')
open(sys.argv[1], "w").write(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
<office:font-face-decls><style:font-face style:name="Calibri" svg:font-family="Calibri"/></office:font-face-decls>
<office:styles>
 <style:default-style style:family="paragraph"><style:text-properties style:font-name="Calibri" fo:font-size="11pt"/></style:default-style>
 <style:style style:name="Body" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.2cm"/></style:style>
 <style:style style:name="Note" style:family="paragraph"><style:text-properties fo:font-size="10pt"/></style:style>
 <text:notes-configuration text:note-class="footnote" style:num-format="1" text:start-value="0" text:footnotes-position="page" text:start-numbering-at="document"/>
 <text:notes-configuration text:note-class="endnote" style:num-format="i" text:start-value="0"/>
</office:styles>
<office:automatic-styles>
 <style:page-layout style:name="A4"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="2cm" fo:margin-bottom="2cm" fo:margin-left="2.5cm" fo:margin-right="2.5cm"/></style:page-layout>
</office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="A4"/></office:master-styles>
<office:body><office:text>
{"".join(paras)}
</office:text></office:body></office:document>''')
PY
soffice --headless --convert-to 'docx:MS Word 2007 XML' --outdir "$tmp" "$tmp/notes.fodt" >/dev/null
cp "$tmp/notes.docx" notes.docx

# 14. article.pdf: a PDF as LibreOffice writes it, for PDF → Word: a centred
#     title, headings, justified body text with bold, italic and coloured
#     words, a two-column part, and a second page
#     after a forced break. Fonts are embedded subsets with ToUnicode maps.
python3 - "$tmp/article.fodt" <<'PY'
import sys
body = ("Synthetic body text for testing paragraph detection, written so that it wraps "
        "over several lines of the page and ends somewhere in the middle. ")
def p(style, text):
    return f'<text:p text:style-name="{style}">{text}</text:p>'
parts = [
    p("Title", "Converting a Document"),
    p("H1", "Introduction"),
    p("Body", body * 2 + 'One word is <text:span text:style-name="B">bold</text:span>, one '
      '<text:span text:style-name="I">italic</text:span> and one <text:span text:style-name="Red">red</text:span>.'),
    p("Body", body * 3),
    p("H1", "Two Columns"),
    '<text:section text:style-name="Cols" text:name="Cols">' + p("Body", body * 4) + p("Body", body * 3) + '</text:section>',
    p("H2Break", "Second Page"),
    p("Body", body * 2 + "A last line."),
]
open(sys.argv[1], "w").write(f'''<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
 office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.text">
<office:font-face-decls><style:font-face style:name="Liberation Serif" svg:font-family="'Liberation Serif'"/>
 <style:font-face style:name="Liberation Sans" svg:font-family="'Liberation Sans'"/></office:font-face-decls>
<office:styles>
 <style:default-style style:family="paragraph"><style:text-properties style:font-name="Liberation Serif" fo:font-size="11pt" fo:hyphenate="false"/></style:default-style>
 <style:style style:name="Body" style:family="paragraph"><style:paragraph-properties fo:margin-bottom="0.25cm" fo:text-align="justify"/></style:style>
 <style:style style:name="Title" style:family="paragraph"><style:paragraph-properties fo:text-align="center" fo:margin-bottom="0.6cm"/><style:text-properties style:font-name="Liberation Sans" fo:font-size="22pt" fo:font-weight="bold"/></style:style>
 <style:style style:name="H1" style:family="paragraph"><style:paragraph-properties fo:margin-top="0.4cm" fo:margin-bottom="0.2cm"/><style:text-properties style:font-name="Liberation Sans" fo:font-size="16pt" fo:font-weight="bold"/></style:style>
 <style:style style:name="H2Break" style:family="paragraph"><style:paragraph-properties fo:break-before="page" fo:margin-bottom="0.2cm"/><style:text-properties style:font-name="Liberation Sans" fo:font-size="13pt" fo:font-weight="bold"/></style:style>
</office:styles>
<office:automatic-styles>
 <style:style style:name="B" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
 <style:style style:name="I" style:family="text"><style:text-properties fo:font-style="italic"/></style:style>
 <style:style style:name="Red" style:family="text"><style:text-properties fo:color="#c00000"/></style:style>
 <style:style style:name="Cols" style:family="section"><style:section-properties><style:columns fo:column-count="2" fo:column-gap="1cm"/></style:section-properties></style:style>
 <style:page-layout style:name="A4"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm" fo:margin-top="2cm" fo:margin-bottom="2cm" fo:margin-left="2.5cm" fo:margin-right="2.5cm"/></style:page-layout>
</office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="A4"/></office:master-styles>
<office:body><office:text>
{"".join(parts)}
</office:text></office:body></office:document>''')
PY
soffice --headless --convert-to pdf --outdir "$tmp" "$tmp/article.fodt" >/dev/null
cp "$tmp/article.pdf" article.pdf

# 15. lists.pdf and tables.pdf: lists.docx and tables.docx as LibreOffice
#     prints them, for PDF → Word: numbered, lettered and bulleted lists
#     with hanging indents and a contents page with dot leaders; drawn
#     tables with shading, merged cells, a nested table and a table that
#     runs over three pages, repeating its header row.
soffice --headless --convert-to pdf --outdir "$tmp" lists.docx tables.docx >/dev/null
cp "$tmp/lists.pdf" lists.pdf
cp "$tmp/tables.pdf" tables.pdf

# 16. headers.pdf and pictures.pdf: headers.docx and pictures.docx as
#     LibreOffice prints them, for PDF → Word: a title page, odd and even
#     headers, "Page N of M" footers and web and mail links; pictures in
#     the line, beside text, behind text and with transparency.
soffice --headless --convert-to pdf --outdir "$tmp" headers.docx pictures.docx >/dev/null
cp "$tmp/headers.pdf" headers.pdf
cp "$tmp/pictures.pdf" pictures.pdf

# 17. photos.pdf: pictures for lossy compression (needs python3-pil). A JPEG
#     photo stored at 800 × 600 and shown 3 × 2.25 inches, an RGB picture
#     deflated (FlateDecode) shown 2 inches square, a gray picture with a
#     soft mask, and a CMYK JPEG, which must stay as it is.
python3 - "$tmp/photos-raw.pdf" <<'PY'
import io, math, random, sys, zlib
from PIL import Image, ImageFilter
random.seed(7)
def photo(w, h, mode="RGB", grainy=True):
  im = Image.new("RGB", (w, h))
  px = im.load()
  for y in range(h):
    for x in range(w):
      u, v = x / w, y / h
      px[x, y] = (int(120 + 100 * math.sin(6 * u + 2 * v)), int(110 + 90 * math.cos(5 * v - 3 * u)),
                  int(100 + 80 * math.sin(4 * (u + v))))
  if not grainy:
    return im.convert(mode)
  # Grain, softened: photo-like detail.
  grain = Image.effect_noise((w, h), 40).filter(ImageFilter.GaussianBlur(0.6)).convert("RGB")
  im = Image.blend(im, grain, 0.06)
  return im.convert(mode)
def jpeg(im, quality):
  b = io.BytesIO(); im.save(b, "JPEG", quality=quality); return b.getvalue()
def image(dict_, data):
  return b"<< /Type /XObject /Subtype /Image " + dict_ + b" /Length %d >>\nstream\n" % len(data) + data + b"\nendstream"
big = jpeg(photo(800, 600), 92)
flat = photo(160, 160, grainy=False)
gray = photo(320, 320, "L", grainy=False)
mask = Image.radial_gradient("L").resize((100, 100))
cmyk = jpeg(photo(240, 180, "CMYK"), 90)
content = (b"q 216 0 0 162 72 560 cm /P0 Do Q q 144 0 0 144 72 380 cm /P1 Do Q "
           b"q 144 0 0 144 300 380 cm /P2 Do Q q 144 0 0 108 72 220 cm /P3 Do Q")
objs = [
  b"<< /Type /Catalog /Pages 2 0 R >>",
  b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
  b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
  b"/Resources << /XObject << /P0 5 0 R /P1 6 0 R /P2 7 0 R /P3 9 0 R >> >> >>",
  b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
  image(b"/Width 800 /Height 600 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode", big),
  image(b"/Width 160 /Height 160 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode",
        zlib.compress(flat.tobytes(), 9)),
  image(b"/Width 320 /Height 320 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /SMask 8 0 R",
        zlib.compress(gray.tobytes(), 9)),
  image(b"/Width 100 /Height 100 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode",
        zlib.compress(mask.tobytes(), 9)),
  image(b"/Width 240 /Height 180 /ColorSpace /DeviceCMYK /BitsPerComponent 8 /Decode [1 0 1 0 1 0 1 0] /Filter /DCTDecode", cmyk),
]
out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n"); offs = []
for i, o in enumerate(objs, 1):
  offs.append(len(out)); out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
x = len(out); out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
for o in offs: out += b"%010d 00000 n \n" % o
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(sys.argv[1], "wb").write(out)
PY
qpdf --object-streams=disable "$tmp/photos-raw.pdf" photos.pdf

# 18. gray-photos.pdf: pictures without colour, stored at their shown size
#     (needs python3-pil): a DeviceGray JPEG and an RGB JPEG of gray pixels.
#     Black and white at Light must leave both as they are.
python3 - "$tmp/gray-photos-raw.pdf" <<'PY'
import io, math, sys
from PIL import Image, ImageFilter
def jpeg(im):
  b = io.BytesIO(); im.save(b, "JPEG", quality=92); return b.getvalue()
def photo(w, h):
  im = Image.new("L", (w, h))
  px = im.load()
  for y in range(h):
    for x in range(w):
      px[x, y] = int(128 + 90 * math.sin(6 * x / w + 2 * y / h))
  grain = Image.effect_noise((w, h), 40).filter(ImageFilter.GaussianBlur(0.6))
  return Image.blend(im, grain, 0.06)
def image(dict_, data):
  return b"<< /Type /XObject /Subtype /Image " + dict_ + b" /Length %d >>\nstream\n" % len(data) + data + b"\nendstream"
gray = jpeg(photo(600, 400))
rgb = jpeg(photo(600, 400).convert("RGB"))
content = b"q 450 0 0 300 72 460 cm /P0 Do Q q 450 0 0 300 72 100 cm /P1 Do Q"
objs = [
  b"<< /Type /Catalog /Pages 2 0 R >>",
  b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
  b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
  b"/Resources << /XObject << /P0 5 0 R /P1 6 0 R >> >> >>",
  b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
  image(b"/Width 600 /Height 400 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /DCTDecode", gray),
  image(b"/Width 600 /Height 400 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode", rgb),
]
out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n"); offs = []
for i, o in enumerate(objs, 1):
  offs.append(len(out)); out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
x = len(out); out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
for o in offs: out += b"%010d 00000 n \n" % o
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(sys.argv[1], "wb").write(out)
PY
qpdf --object-streams=disable "$tmp/gray-photos-raw.pdf" gray-photos.pdf

# 19. camera.jpg: a camera photo for Compress Images (needs python3-pil):
#     3200 × 2000 at quality 95, with Make, Model, GPS and orientation 6 (turned
#     a quarter right) in its Exif, as a phone writes them.
python3 - <<'PY'
import math, random
from PIL import Image, ImageFilter
random.seed(19)
w, h = 3200, 2000
small = Image.new("RGB", (w // 8, h // 8))
px = small.load()
for y in range(h // 8):
  for x in range(w // 8):
    u, v = x / (w / 8), y / (h / 8)
    px[x, y] = (int(110 + 90 * math.sin(5 * u + 1.5 * v)), int(130 + 70 * math.cos(4 * v - 2 * u)),
                int(150 + 60 * math.sin(3 * (u - v))))
im = small.resize((w, h), Image.BICUBIC)
grain = Image.effect_noise((w, h), 30).filter(ImageFilter.GaussianBlur(1.2)).convert("RGB")
im = Image.blend(im, grain, 0.08)
exif = Image.Exif()
exif[0x010F] = "Example Camera Co"
exif[0x0110] = "Model 7"
exif[0x0112] = 6
gps = exif.get_ifd(0x8825)
gps[1] = "N"; gps[2] = (51.0, 30.0, 0.0); gps[3] = "W"; gps[4] = (0.0, 7.0, 0.0)
im.save("camera.jpg", quality=95, exif=exif)
PY

# 20. animated.webp: two 64 × 48 frames, lossless, with Exif (Make), for
#     Compress Images keeping an animation (needs python3-pil with WebP).
python3 - <<'PY'
from PIL import Image
frames = [Image.new("RGB", (64, 48), c) for c in ("#c33", "#36c")]
exif = Image.Exif()
exif[0x010F] = "Example Camera Co"
frames[0].save("animated.webp", save_all=True, append_images=frames[1:], duration=200, loop=0,
               lossless=True, exif=exif)
PY

# 21. PNGs for Compress Images' colour reduction (needs python3-pil):
#     drawing.png: RGBA with 6 flat colours and transparency, plus a text
#       chunk (Light stores it with an exact palette);
#     screenshot.png: RGB panels, anti-aliased text and a soft gradient, over
#       256 colours (reduced at Recommended);
#     gradient.png: smooth colours over varying transparency (too many fine
#       shades to reduce at Recommended).
python3 - <<'PY'
from PIL import Image, ImageDraw, PngImagePlugin
import math
d = Image.new("RGBA", (320, 200), (0, 0, 0, 0))
g = ImageDraw.Draw(d)
g.rectangle((10, 10, 150, 90), fill=(39, 65, 201, 255))
g.rectangle((170, 10, 310, 90), fill=(255, 255, 255, 255))
g.ellipse((20, 100, 140, 190), fill=(180, 35, 24, 255))
g.polygon([(200, 190), (250, 100), (300, 190)], fill=(31, 122, 77, 128))
g.rectangle((150, 120, 190, 160), fill=(25, 27, 31, 255))
info = PngImagePlugin.PngInfo(); info.add_text("Comment", "drawn for the tests")
d.save("drawing.png", pnginfo=info)

s = Image.new("RGB", (480, 320), (236, 238, 234))
g = ImageDraw.Draw(s)
for y in range(60):
  g.line((0, y, 480, y), fill=(39 + y, 65 + y, 201 - y // 2))
g.rectangle((20, 80, 460, 300), fill=(255, 255, 255), outline=(214, 217, 211))
for i in range(9):
  g.text((36, 92 + 22 * i), f"Row {i + 1}: invoice-{1000 + i}.pdf   {12 + 3 * i} KB   ready", fill=(25, 27, 31))
g.text((24, 20), "Compress Images", fill=(255, 255, 255))
s.save("screenshot.png")

w, h = 320, 200
r = Image.new("RGBA", (w, h))
px = r.load()
for y in range(h):
  for x in range(w):
    px[x, y] = (int(255 * x / w), int(128 + 127 * math.sin(y / 18)), int(255 * (1 - x / w) * y / h),
                255 if x < w // 2 else int(255 * y / h))
r.save("gradient.png")
PY

# 22. form.pdf: an application form with no answers, for Fill & Sign: a
# heading, text fields for name, email and date (no appearances, so viewers
# and the engine draw them), a check box with Yes and Off appearances, a
# drop-down, and a signature and a date line drawn on the page; A4, 1 page.
python3 - "$tmp/form-raw.pdf" <<'PY'
import sys
text = b"""BT /F1 22 Tf 72 760 Td (Membership application) Tj ET
BT /F1 11 Tf 72 712 Td (Full name) Tj ET
BT /F1 11 Tf 72 670 Td (Email) Tj ET
BT /F1 11 Tf 72 628 Td (Plan) Tj ET
BT /F1 11 Tf 96 590 Td (Send me the newsletter) Tj ET
BT /F1 11 Tf 72 540 Td (I agree to the terms of membership.) Tj ET
0.4 G 0.75 w 150 470 m 380 470 l S 420 470 m 523 470 l S
BT /F1 9 Tf 150 456 Td (Signature) Tj ET BT /F1 9 Tf 420 456 Td (Date) Tj ET"""
check = b"0 G 1.5 w 1 J 1 j 3 7.5 m 6 4 l 11 10.5 l S"
box = b"0.6 G 0.75 w 0.5 0.5 13 13 re S"
objs = [
  b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 4 0 R /ZaDb 13 0 R >> >> >> >>",
  b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
  b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595.28 841.89] /Contents 10 0 R /Resources << /Font << /F1 4 0 R >> >> /Annots [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] >>",
  b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
  b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [150 704 523 724] /P 3 0 R /F 4 /DA (/Helv 11 Tf 0 g) /MK << /BC [0.6 0.6 0.6] >> >>",
  b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (email) /Rect [150 662 523 682] /P 3 0 R /F 4 /DA (/Helv 11 Tf 0 g) /MK << /BC [0.6 0.6 0.6] >> >>",
  b"<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (plan) /Opt [(Monthly) (Yearly)] /V (Monthly) /Rect [150 620 300 640] /P 3 0 R /F 4 /DA (/Helv 11 Tf 0 g) /MK << /BC [0.6 0.6 0.6] >> >>",
  b"<< /Type /Annot /Subtype /Widget /FT /Btn /T (newsletter) /V /Off /AS /Off /Rect [72 586 86 600] /P 3 0 R /F 4 /MK << /BC [0.6 0.6 0.6] >> /AP << /N << /Yes 11 0 R /Off 12 0 R >> >> >>",
  b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (date) /Rect [420 474 523 492] /P 3 0 R /F 4 /DA (/Helv 11 Tf 0 g) >>",
]
def stream(data, extra=b""):
  return b"<< /Length %d %s>>\nstream\n" % (len(data), extra) + data + b"\nendstream"
objs.append(stream(text))
form = b"/Type /XObject /Subtype /Form /BBox [0 0 14 14] "
objs.append(stream(box + b"\n" + check, form))
objs.append(stream(box, form))
objs.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>")
out = bytearray(b"%PDF-1.7\n"); offs = []
for i, o in enumerate(objs, 1):
  offs.append(len(out)); out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
x = len(out); out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
for o in offs: out += b"%010d 00000 n \n" % o
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(sys.argv[1], "wb").write(out)
PY
qpdf --object-streams=disable "$tmp/form-raw.pdf" form.pdf
