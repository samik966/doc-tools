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
