# 0032. Redaction

- Status: accepted
- Date: 2026-12-29

## Context
Redacting a PDF must remove content from the file, not only cover it: a black box drawn over text leaves the text selectable, searchable and in the bytes. Other copies of the same content live elsewhere in a file: the structure tree's alternate text, marked-content `ActualText`, annotations, form field values, bookmarks, document information and XMP metadata, and page thumbnails. Browsers have no PDF editor, and the render engine draws pages but doesn't rewrite them.

## Decision
`pdf_ops::redact` rewrites each marked page's content (ISO 32000-1, 8 and 9) without what lies under its areas, then covers the areas with boxes. Areas are given as marks are (points in the page's displayed space, from its top-left) and turned into default user space.

- **Text.** Each glyph is tested as a quad, its advance by the font's ascent and descent, under the text rendering matrix; a glyph that meets an area leaves its string, and a `TJ` adjustment of exactly its advance (with character and word spacing) takes its place, so the rest of the line stays where it was. Every text-showing operator is handled; kept codes are written as hex strings. Invisible text (render mode 3, OCR layers) is cut the same way.
- **Fonts.** Widths come from `/Widths` (simple fonts), `W`/`DW` with Identity-H or an embedded horizontal CMap (composite fonts) and the `FontMatrix` (Type 3). Standard 14 fonts without `/Widths`, other predefined CMaps and vertical writing aren't measured: a string in such a font may run anywhere along its line, so a page where that line meets an area is flattened, and the text position after it is treated as unknown until the next positioning operator.
- **Drawings.** A path whose box (grown by half the line width when stroked) lies at least half under the areas goes; lines and backgrounds that only cross an area stay. A clip that also paints keeps its clip. A path painted with a pattern that meets an area flattens the page.
- **Forms.** A Form XObject whose bounding box meets an area is rewritten as a copy for that place, recursively to 8 levels, under a new name, starting from the graphics and text state where it is drawn; a name whose every use was replaced leaves the resources, so the original stream isn't carried into the output. A form that needs a copy of a nested form but has no resources of its own flattens the page.
- **Pictures.** A picture or inline image under an area flattens the page, until pictures are cut pixel by pixel.
- **Reading content.** Content streams are decoded strictly: Flate data must inflate whole, as a reader that recovers part of it would otherwise drop the rest from the cut while the original stays in the file; a stream that doesn't decode, or uses an image filter, flattens the page. An inline image's data ends where its size says (unfiltered) or where its filter ends (ASCIIHex, ASCII85, Flate, DCT); for other filters the end is guessed from the next `EI`, and the page is flattened, since text after it could have been taken for image data.
- **Flattening.** `pages_to_flatten` names the pages that can't be cut exactly. The caller renders each (render engine) with the areas painted and passes the picture in; the page's content becomes that picture, upright as displayed, and the boxes. A caller may flatten any marked page this way.
- **Elsewhere.** Annotations whose rectangle meets an area go, with their pop-ups; a widget takes its field (itself when it holds the field's name, else its parent) and that field's other widgets, which show the same value. With search terms, annotations, field values, bookmarks (relinked, counts recomputed) and document information entries that mention one, ignoring case, go too, as does XMP metadata, which repeats the document information; an outline that can't be read whole goes entirely. The structure tree, `MarkInfo`, page thumbnails, `StructParents` and XFA always go, as do `ActualText`, `Alt` and `E` in inline marked-content properties. With `clean`, the document information, XMP metadata, open actions, document scripts and attached files go as well, with file attachment and media annotations, and the additional actions and JavaScript actions of the annotations and fields that stay.
- **Limits.** Pages over 16 million operations, or with more than 1 024 saved graphics states, are flattened.

The code lives in `pdf-ops` (`redact/`) and in the PDF engine. It adds 35 KB gzip to that engine (259.9 to 294.7 KB): measured against a separate engine, which would carry its own copy of the reader, writer and importer (about 200 KB gzip more for every redaction), the shared engine costs less, and it is cached for offline use after the first visit.

## Consequences
- Redacted text is gone from the file: copying, search and text extraction don't find it, and the rest of the page keeps its text, fonts and vector content.
- Glyphs that touch an area's edge go whole, so a box drawn slightly wider than a word can take part of the next letter.
- Shading operators (`sh`) and soft-mask groups are kept as they are; named marked-content properties in `/Properties` aren't stripped. `/AcroForm /Fields` may keep null entries where fields went. Rewritten content streams are written uncompressed.
- The PDF engine budget rises from 263 000 to 298 000 bytes gzip.
