# Test fixtures

Small, synthetic, license-free files shared by the Rust tests (`engine/`) and the e2e tests (`web/e2e/`).
Regenerate them all with `./generate.sh` (needs python3, qpdf, LibreOffice).

| File | What it exercises |
|---|---|
| `text-2p.pdf` | Real-world style output (LibreOffice, embedded fonts), 2 pages |
| `inherited-3p.pdf` | `Resources`, `MediaBox`, `Rotate` inherited from the page-tree root |
| `xref-stream.pdf` | Object streams + cross-reference stream (PDF 1.5+) |
| `long-300p.pdf` | `text-2p.pdf` 150 times: 300 pages, for the page lists that render only the pages near view |
| `broken-xref.pdf` | Wrong `startxref` offset; must be repaired on read |
| `encrypted-owner.pdf` | AES-256, owner password only (opens without a password) |
| `encrypted-user.pdf` | AES-256, user password `user-secret` (must be rejected with a clear error) |
| `encrypted-legacy.pdf` | AES-128 (revision 4), user password `5µm`, stored in PDFDocEncoding |
| `encrypted-clear-metadata.pdf` | AES-256 (user `user-secret`), `/EncryptMetadata false`: the catalog's metadata stream is in the clear and has no `/Type`, known only by the catalog's reference |
| `article.pdf` | PDF written by LibreOffice: a centred title, headings at three sizes, justified paragraphs with bold, italic and red words, a two-column section whose paragraph runs on from the first column into the second, and a page break; A4, 2 pages |
| `lists.pdf` | `lists.docx` printed by LibreOffice: a contents page with dot leaders, numbered lists with a lettered level, bullets in OpenSymbol (mapped to U+F0B7); A4, 5 pages |
| `tables.pdf` | `tables.docx` printed by LibreOffice: tables drawn with lines and shaded header rows, cells merged across rows and columns, a table inside a cell, and a 90-row table over three pages with its header repeated; A4, 3 pages |
| `headers.pdf` | `headers.docx` printed by LibreOffice: a title page, odd and even page headers, "Page N of M" footers, an appendix numbered i, ii, …, and web and mail links; A4, 5 pages |
| `pictures.pdf` | `pictures.docx` printed by LibreOffice: pictures in the line, one text wraps around, one behind the text, one with a soft mask, and a header logo; A4, 1 page |
| `form.pdf` | An application form with no answers: text fields without appearances, a drop-down, a check box with appearances, signature and date lines drawn on the page; A4, 1 page |
| `photos.pdf` | Pictures for lossy compression: a quality-92 JPEG photo stored at 800 × 600 and shown 3 × 2.25 inches, a deflated RGB picture, a deflated gray picture with a soft mask, and a CMYK JPEG with an inverted `Decode`, which must stay as it is; US Letter, 1 page |
| `gray-photos.pdf` | Pictures without colour, stored at their shown size or smaller (600 × 400, shown 6.25 × 4.17 inches): a DeviceGray JPEG and an RGB JPEG of gray pixels, which black and white at Light leaves as they are; US Letter, 1 page |
| `camera.jpg` | Photo as a phone writes it: 3200 × 2000 at JPEG quality 95, with camera make and model, GPS location and orientation 6 in its Exif |
| `animated.webp` | Animated WebP: two 64 × 48 lossless frames, with a camera make in its Exif |
| `drawing.png` | RGBA PNG, 320 × 200: six flat colours and transparency, with a text chunk; fits a palette exactly |
| `screenshot.png` | RGB PNG, 480 × 320: panels, anti-aliased text and a gradient, over 256 colours |
| `gradient.png` | RGBA PNG, 320 × 200: smooth colours over varying transparency, too fine to reduce at Recommended |
| `report.docx` | Word document written by LibreOffice: headings, Calibri/Cambria, justified text, a page break, A4; 4 pages |
| `lists.docx` | Word document written by LibreOffice: a contents page with dot leaders on right tabs, nested numbered and bulleted lists, headings kept with the next paragraph, soft hyphens; 5 pages |
| `headers.docx` | Word document written by LibreOffice: title-page, even and odd headers, `PAGE of NUMPAGES` footers, contents entries linking to bookmarks, web and mail links, an odd-page appendix numbered in roman; 5 pages |
| `tables.docx` | Word document written by LibreOffice: a shaded header row, cells merged across columns and down rows, a fixed-height row, a nested table, and a 90-row table under a repeated header; 3 pages |
| `pictures.docx` | Word document written by LibreOffice: pictures in the line (one cropped, one a PNG with transparency), a picture text wraps around, one behind the text at a fixed place, a logo in the header; 1 page |
| `notes.docx` | Word document written by LibreOffice: footnotes on several pages, one long enough to continue onto the next page, a footnote in a table cell, and endnotes in roman numerals; 2 pages (LibreOffice puts the endnotes on a third) |

Keep new fixtures under 200 KB and add them to `generate.sh`.
