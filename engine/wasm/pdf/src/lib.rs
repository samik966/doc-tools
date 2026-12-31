//! WebAssembly surface of the PDF engine. Argument and error conversion only:
//! all logic lives in `pdf-ops`.
//!
//! Error contract (parsed by `EngineError.from` in `web/src/platform/errors.ts`): the JS `Error`
//! message is `"<code>: <message>"`, where `<code>` is `pdf_ops::Error::code()`.

use pdf_ops::{Error, Files};
use std::borrow::Cow;
use wasm_bindgen::prelude::*;

fn to_js(error: Error) -> JsError {
    JsError::new(&format!("{}: {error}", error.code()))
}

/// Merge files given as one concatenated buffer plus each file's byte length.
#[wasm_bindgen]
pub fn merge(data: Vec<u8>, lengths: Vec<u32>) -> Result<Vec<u8>, JsError> {
    pdf_ops::merge(&Files::from_concatenated(data, &lengths)).map_err(to_js)
}

/// Number of pages in one file.
#[wasm_bindgen]
pub fn page_count(data: Vec<u8>) -> Result<u32, JsError> {
    // usize is 32 bits on wasm32.
    pdf_ops::page_count(&single(data))
        .map(|n| n as u32)
        .map_err(to_js)
}

/// Split one file into several. `pages` holds every group's 0-based page
/// indices back to back; `group_lengths` says how many belong to each group.
///
/// Returns the PDFs packed by `pack`.
#[wasm_bindgen]
pub fn split(data: Vec<u8>, pages: Vec<u32>, group_lengths: Vec<u32>) -> Result<Vec<u8>, JsError> {
    let groups = pdf_ops::groups_from_flat(&pages, &group_lengths).map_err(to_js)?;
    let files = pdf_ops::split(&single(data), &groups).map_err(to_js)?;
    Ok(pack(&files))
}

/// Byte buffers back to back behind a header of little-endian `u32`s: the
/// number of buffers, then each one's length. Read by `unpack` in
/// `web/src/engines/pdf/packed.ts`.
fn pack<T: AsRef<[u8]>>(parts: &[T]) -> Vec<u8> {
    let body: usize = parts.iter().map(|p| p.as_ref().len()).sum();
    let mut out = Vec::with_capacity(4 * (parts.len() + 1) + body);
    for n in std::iter::once(parts.len()).chain(parts.iter().map(|p| p.as_ref().len())) {
        out.extend_from_slice(&(n as u32).to_le_bytes()); // usize is 32 bits on wasm32
    }
    for part in parts {
        out.extend_from_slice(part.as_ref());
    }
    out
}

/// A document's pictures worth re-encoding (lossy compression), held open
/// so the worker can read them one at a time.
#[wasm_bindgen]
pub struct Pictures(pdf_ops::Pictures);

#[wasm_bindgen]
impl Pictures {
    /// The pictures of `data` for `ppi` pixels per inch of the size they
    /// are shown at.
    #[wasm_bindgen(constructor)]
    pub fn new(data: Vec<u8>, ppi: f32) -> Result<Pictures, JsError> {
        pdf_ops::Pictures::find(single(data), ppi)
            .map(Pictures)
            .map_err(to_js)
    }

    /// Whether every page was measured; if not, no picture is listed.
    pub fn complete(&self) -> bool {
        self.0.complete()
    }

    /// Per picture, six `u32`s: width, height, target width, target height,
    /// source (0 JPEG in colour, 1 gray samples, 2 RGB samples, 3 JPEG in
    /// gray), bytes stored.
    pub fn list(&self) -> Vec<u32> {
        self.0
            .list()
            .iter()
            .flat_map(|p| {
                let source = match p.source {
                    pdf_ops::PictureSource::Jpeg if p.colour() => 0,
                    pdf_ops::PictureSource::Jpeg => 3,
                    pdf_ops::PictureSource::Gray => 1,
                    pdf_ops::PictureSource::Rgb => 2,
                };
                [
                    p.width,
                    p.height,
                    p.target_width,
                    p.target_height,
                    source,
                    p.stored,
                ]
            })
            .collect()
    }

    /// Picture `index`'s JPEG as stored, or its samples.
    pub fn data(&self, index: usize) -> Result<Vec<u8>, JsError> {
        self.0.data(index).map_err(to_js)
    }

    /// `compress_prepare` with the pictures `chosen[i]` replaced by the
    /// JPEGs in `jpegs`, `lengths[i]` bytes and `sizes[2i]` × `sizes[2i + 1]`
    /// pixels each. Consumes this object.
    pub fn prepare(
        self,
        chosen: &[u32],
        sizes: &[u32],
        jpegs: &[u8],
        lengths: &[u32],
    ) -> Result<Vec<u8>, JsError> {
        let clean = self
            .0
            .rewrite(chosen, sizes, jpegs, lengths)
            .map_err(to_js)?;
        prepare(clean)
    }
}

/// Lossless compression, step 1, packed by `pack`: the rewritten document,
/// the numbers of its re-encoded streams (little-endian `u32`s), then the
/// data to deflate (see `pdf_ops::Repack::into_deflate`).
#[wasm_bindgen]
pub fn compress_prepare(data: Vec<u8>) -> Result<Vec<u8>, JsError> {
    prepare(pdf_ops::rewrite(&single(data)).map_err(to_js)?)
}

/// Step 1 past the rewrite: `clean` packed with what to deflate.
fn prepare(clean: Vec<u8>) -> Result<Vec<u8>, JsError> {
    let repack = pdf_ops::Repack::parse(&clean).map_err(to_js)?;
    let recoded: Vec<u8> = repack
        .recoded()
        .iter()
        .flat_map(|id| id.to_le_bytes())
        .collect();
    let mut parts = vec![Cow::Borrowed(clean.as_slice()), Cow::Owned(recoded)];
    parts.extend(repack.into_deflate());
    Ok(pack(&parts))
}

/// Lossless compression, step 2: `clean` and `recoded` from step 1, and its
/// data deflated (zlib), back to back, with each one's length.
#[wasm_bindgen]
pub fn compress_finish(
    clean: &[u8],
    recoded: Vec<u32>,
    deflated: &[u8],
    lengths: Vec<u32>,
) -> Result<Vec<u8>, JsError> {
    let parts = pdf_ops::split_flat(deflated, &lengths).map_err(to_js)?;
    let repack = pdf_ops::Repack::parse_planned(clean, &recoded).map_err(to_js)?;
    repack.assemble(&parts).map_err(to_js)
}

/// Turn page `i` clockwise by `turns[i]` quarter turns.
#[wasm_bindgen]
pub fn rotate(data: Vec<u8>, turns: Vec<u8>) -> Result<Vec<u8>, JsError> {
    pdf_ops::rotate(&single(data), &turns).map_err(to_js)
}

/// New page order: `pages[i]` (0-based) turned clockwise by `turns[i]`
/// quarter turns. Unlisted pages are left out.
#[wasm_bindgen]
pub fn organize(data: Vec<u8>, pages: Vec<u32>, turns: Vec<u8>) -> Result<Vec<u8>, JsError> {
    if pages.len() != turns.len() {
        return Err(to_js(Error::BadRequest));
    }
    let pages: Vec<(usize, u8)> = pages.iter().map(|&p| p as usize).zip(turns).collect();
    pdf_ops::organize(&single(data), &pages).map_err(to_js)
}

/// Add page numbers. `template` holds `{n}` and `{total}`; `position` indexes
/// `pdf_ops::Position::ALL`; `first_page` is 0-based. Sizes are in points.
/// `fonts` (concatenated, with each file's length): the file `stamp_font`
/// names for the template, if any; or, for a template that `needs_shaping`,
/// the fonts `shaped` (its `page_texts`, shaped) was shaped with.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)] // wasm-bindgen exports take flat arguments
pub fn page_numbers(
    data: Vec<u8>,
    template: &str,
    position: u8,
    start: u32,
    first_page: u32,
    size: f32,
    margin: f32,
    fonts: Vec<u8>,
    font_lengths: Vec<u32>,
    shaped: Option<Vec<u8>>,
) -> Result<Vec<u8>, JsError> {
    let fonts = split_files(&fonts, &font_lengths)?;
    let position = *pdf_ops::Position::ALL
        .get(usize::from(position))
        .ok_or_else(|| to_js(pdf_ops::Error::BadRequest))?;
    let options = pdf_ops::PageNumbers {
        template,
        position,
        start,
        first_page: first_page as usize, // usize is 32 bits on wasm32
        size,
        margin,
        font: fonts.first().copied(),
        shaped: shaped.as_deref().map(|lines| pdf_ops::Shaped {
            fonts: &fonts,
            lines,
        }),
    };
    pdf_ops::page_numbers(&single(data), &options).map_err(to_js)
}

/// The bundled font file a stamp's text needs (`page_numbers`' and
/// `watermark`'s `font`), or `undefined` when the standard Helvetica can show
/// it. Page numbers are regular, watermarks bold.
#[wasm_bindgen]
pub fn stamp_font(text: &str, bold: bool) -> Option<String> {
    pdf_ops::stamp_font(text, bold).map(str::to_owned)
}

/// Whether a stamp's text needs the shape engine (Indic, Thai, Arabic,
/// Hebrew and other scripts in `pdf_font::scripts`).
#[wasm_bindgen]
pub fn needs_shaping(text: &str) -> bool {
    pdf_ops::needs_shaping(text)
}

/// The text of each numbered page, a line each (joined by `\n`): what the
/// shape engine shapes for `page_numbers`' `shaped`.
#[wasm_bindgen]
pub fn page_texts(template: &str, start: u32, first_page: u32, count: u32) -> String {
    let (first_page, count) = (first_page as usize, count as usize); // usize is 32 bits on wasm32
    if first_page >= count {
        return String::new();
    }
    pdf_ops::page_texts(template, start, first_page, count).join("\n")
}

/// Files packed back to back, by their byte lengths.
fn split_files<'a>(data: &'a [u8], lengths: &[u32]) -> Result<Vec<&'a [u8]>, JsError> {
    let mut files = Vec::with_capacity(lengths.len());
    let mut rest = data;
    for &len in lengths {
        let (file, tail) = rest
            .split_at_checked(len as usize) // usize is 32 bits on wasm32
            .ok_or_else(|| to_js(Error::BadRequest))?;
        files.push(file);
        rest = tail;
    }
    Ok(files)
}

/// Add a text watermark to every page. `size` 0 fits the text to each page.
/// `fonts` and `shaped` as for `page_numbers`, `shaped` being the text as
/// one line.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)] // wasm-bindgen exports take flat arguments
pub fn watermark(
    data: Vec<u8>,
    text: &str,
    size: f32,
    opacity: f32,
    diagonal: bool,
    fonts: Vec<u8>,
    font_lengths: Vec<u32>,
    shaped: Option<Vec<u8>>,
) -> Result<Vec<u8>, JsError> {
    let fonts = split_files(&fonts, &font_lengths)?;
    let options = pdf_ops::Watermark {
        text,
        size: (size != 0.0).then_some(size),
        opacity,
        diagonal,
        font: fonts.first().copied(),
        shaped: shaped.as_deref().map(|lines| pdf_ops::Shaped {
            fonts: &fonts,
            lines,
        }),
    };
    pdf_ops::watermark(&single(data), &options).map_err(to_js)
}

/// How a file is protected: 0 not at all, 1 permission limits only, 2 needs a
/// password, 3 unsupported encryption. Decoded by `ENCRYPTION` in
/// `web/src/engines/pdf/worker.ts`.
#[wasm_bindgen]
pub fn encryption(data: Vec<u8>) -> Result<u8, JsError> {
    use pdf_ops::Encryption;
    Ok(match pdf_ops::encryption(&single(data)).map_err(to_js)? {
        Encryption::None => 0,
        Encryption::Restricted => 1,
        Encryption::Password => 2,
        Encryption::Unsupported => 3,
    })
}

/// A document whose large streams' AES is still to do (ADR 0030), done by
/// the worker with Web Crypto before the document is used. Free it with
/// `free()` once the document is taken out.
#[wasm_bindgen]
pub struct Pending {
    inner: pdf_ops::pending::Pending,
}

#[wasm_bindgen]
impl Pending {
    /// The AES-256 key of every job; empty without jobs.
    pub fn key(&self) -> Vec<u8> {
        self.inner.key.map(|k| k.to_vec()).unwrap_or_default()
    }

    /// The jobs decrypt (else they encrypt).
    pub fn decrypt(&self) -> bool {
        self.inner.direction == pdf_ops::pending::Direction::Decrypt
    }

    /// Three numbers a job: where it starts in the document, the
    /// plaintext's length and its tail's length.
    pub fn places(&self) -> Vec<u32> {
        // usize is 32 bits on wasm32.
        let jobs = &self.inner.jobs;
        jobs.iter()
            .flat_map(|j| [j.at as u32, j.len as u32, j.tail.len() as u32])
            .collect()
    }

    /// The jobs' IVs, 16 bytes each.
    pub fn ivs(&self) -> Vec<u8> {
        self.inner.jobs.iter().flat_map(|j| j.iv).collect()
    }

    /// The jobs' tails, one after another.
    pub fn tails(&self) -> Vec<u8> {
        self.inner
            .jobs
            .iter()
            .flat_map(|j| j.tail.iter().copied())
            .collect()
    }

    /// The document, taken out: not to be used before the jobs are done.
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.inner.bytes)
    }
}

/// Remove encryption. `password`: the user or owner password, or empty.
/// The decryption of streams of `min` bytes or more is left to the caller.
#[wasm_bindgen]
pub fn unlock(data: Vec<u8>, password: &str, min: u32) -> Result<Pending, JsError> {
    let inner = pdf_ops::unlock_pending(&single(data), password, min as usize).map_err(to_js)?;
    Ok(Pending { inner })
}

/// Encrypt with AES-256. `allow` bits: 1 print, 2 copy, 4 edit. `seed`: 32
/// bytes from `crypto.getRandomValues`. The encryption of streams of `min`
/// bytes or more is left to the caller.
#[wasm_bindgen]
pub fn protect(
    data: Vec<u8>,
    user: &str,
    owner: &str,
    allow: u8,
    seed: &[u8],
    min: u32,
) -> Result<Pending, JsError> {
    let seed: [u8; 32] = seed.try_into().map_err(|_| to_js(Error::BadRequest))?;
    let protection = pdf_ops::Protection {
        user: user.as_bytes(),
        owner: owner.as_bytes(),
        permissions: pdf_ops::Permissions {
            print: allow & 1 != 0,
            copy: allow & 2 != 0,
            edit: allow & 4 != 0,
        },
    };
    let inner =
        pdf_ops::protect_pending(&single(data), protection, seed, min as usize).map_err(to_js)?;
    Ok(Pending { inner })
}

/// One file, without copying its bytes.
fn single(data: Vec<u8>) -> Files {
    let len = data.len() as u32; // usize is 32 bits on wasm32
    Files::from_concatenated(data, &[len])
}

/// Whether an image (the whole file) can be embedded without decoding.
#[wasm_bindgen]
pub fn can_embed_image(data: &[u8]) -> bool {
    pdf_ops::can_embed(data)
}

/// One page per image. The images arrive as in `pdf_ops::images_from_flat`;
/// `layout` is `[paper width, paper height, margin]` in points, with a zero
/// paper size meaning "fit each image".
#[wasm_bindgen]
pub fn images_to_pdf(
    data: Vec<u8>,
    lengths: Vec<u32>,
    kinds: Vec<u8>,
    sizes: Vec<u32>,
    layout: Vec<f32>,
) -> Result<Vec<u8>, JsError> {
    let images = pdf_ops::images_from_flat(&data, &lengths, &kinds, &sizes).map_err(to_js)?;
    let (width, height, margin) = match layout.as_slice() {
        [w, h, m] => (*w, *h, *m),
        _ => return Err(to_js(pdf_ops::Error::BadRequest)),
    };
    let paper = (width > 0.0 && height > 0.0).then_some((width, height));
    pdf_ops::images_to_pdf(&images, pdf_ops::Layout { paper, margin }).map_err(to_js)
}

/// The form fields of a file as JSON, read by `formFields` in
/// `web/src/engines/pdf/worker.ts`: an array of `{name, kind, value,
/// options, readOnly, multiline, combo, multiSelect, maxLen, widgets:
/// [{page, rect, on}]}`.
#[wasm_bindgen]
pub fn form_fields(data: Vec<u8>) -> Result<String, JsError> {
    use std::fmt::Write;
    let fields = pdf_ops::form_fields(&single(data)).map_err(to_js)?;
    let mut out = String::from("[");
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"name\":");
        json_string(&mut out, &f.name);
        let _ = write!(out, ",\"kind\":\"{}\",\"value\":", f.kind.code());
        json_string(&mut out, &f.value);
        out.push_str(",\"options\":[");
        for (j, o) in f.options.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            json_string(&mut out, o);
        }
        let _ = write!(
            out,
            "],\"readOnly\":{},\"multiline\":{},\"combo\":{},\"multiSelect\":{},\"maxLen\":{},\"widgets\":[",
            f.read_only, f.multiline, f.combo, f.multi_select, f.max_len
        );
        for (j, w) in f.widgets.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            let [x, y, width, height] = w.view;
            let _ = write!(
                out,
                "{{\"page\":{},\"box\":[{x},{y},{width},{height}],\"on\":",
                w.page
            );
            match &w.on {
                Some(on) => json_string(&mut out, on),
                None => out.push_str("null"),
            }
            out.push('}');
        }
        out.push_str("]}");
    }
    out.push(']');
    Ok(out)
}

/// `text` as a JSON string literal.
fn json_string(out: &mut String, text: &str) {
    use std::fmt::Write;
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Field names and values, given as `name\0value\0name\0value…`.
fn field_values(values: &str) -> Result<Vec<(&str, &str)>, JsError> {
    if values.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = values.split('\0').collect();
    if parts.len() % 2 != 0 {
        return Err(to_js(Error::BadRequest));
    }
    Ok(parts
        .chunks_exact(2)
        .filter_map(|p| Some((*p.first()?, *p.get(1)?)))
        .collect())
}

/// The bundled font filling a file with `values` (as for `fill_form`)
/// needs, if any: with `lock`, stored answers drawn anew count too.
#[wasm_bindgen]
pub fn fill_font(data: Vec<u8>, values: &str, lock: bool) -> Result<Option<String>, JsError> {
    pdf_ops::fill_font(&single(data), &field_values(values)?, lock)
        .map(|font| font.map(str::to_owned))
        .map_err(to_js)
}

/// Set form field values, given as `name\0value\0…`; with `lock`, draw them
/// into the pages and remove the form. `font` is the file `fill_font` names.
#[wasm_bindgen]
pub fn fill_form(
    data: Vec<u8>,
    values: &str,
    lock: bool,
    font: Option<Vec<u8>>,
) -> Result<Vec<u8>, JsError> {
    let values = field_values(values)?;
    pdf_ops::fill_form(&single(data), &values, lock, font.as_deref()).map_err(to_js)
}

/// For answers in scripts that need shaping, the texts the shape engine
/// measures, joined by `\n`; empty when `fill_form` draws the answers
/// itself. Arguments as for `fill_form`.
#[wasm_bindgen]
pub fn fill_pieces(data: Vec<u8>, values: &str, lock: bool) -> Result<String, JsError> {
    let pieces = pdf_ops::fill_pieces(&single(data), &field_values(values)?, lock);
    Ok(pieces.map_err(to_js)?.join("\n"))
}

/// The lines filling draws, joined by `\n`, laid out with `pieces`
/// (`fill_pieces`, shaped): what the shape engine shapes for
/// `fill_form_shaped`.
#[wasm_bindgen]
pub fn fill_lines(
    data: Vec<u8>,
    values: &str,
    lock: bool,
    pieces: Vec<u8>,
) -> Result<String, JsError> {
    let lines = pdf_ops::fill_lines(&single(data), &field_values(values)?, lock, &pieces);
    Ok(lines.map_err(to_js)?.join("\n"))
}

/// `fill_form` for answers that need shaping: `pieces` as for `fill_lines`,
/// and `lines` the lines it lists, shaped with `fonts` (none when it lists
/// none).
#[wasm_bindgen]
pub fn fill_form_shaped(
    data: Vec<u8>,
    values: &str,
    lock: bool,
    pieces: Vec<u8>,
    fonts: Vec<u8>,
    font_lengths: Vec<u32>,
    lines: Option<Vec<u8>>,
) -> Result<Vec<u8>, JsError> {
    let values = field_values(values)?;
    let fonts = split_files(&fonts, &font_lengths)?;
    let answers = pdf_ops::ShapedAnswers {
        pieces: &pieces,
        lines: lines.as_deref().map(|lines| pdf_ops::Shaped {
            fonts: &fonts,
            lines,
        }),
    };
    pdf_ops::fill_form_shaped(&single(data), &values, lock, &answers).map_err(to_js)
}

/// The lines of the text marks `texts` (NUL-separated, in mark order),
/// joined by `\n`: what the shape engine shapes for `place_marks`' `shaped`,
/// and what `stamp_font` and `needs_shaping` are asked about.
#[wasm_bindgen]
pub fn mark_lines(texts: &str) -> String {
    let lines: Vec<String> = texts.split('\0').flat_map(pdf_ops::text_lines).collect();
    lines.join("\n")
}

/// Place marks on pages. Per mark: `kinds` (0 text, 1 check, 2 cross, 3
/// picture), `pages` (0-based), and 8 `numbers`: x, y, width, height (points
/// from the displayed top-left), text size (for a picture mark, its
/// picture's index), red, green, blue (0 to 1). `texts` holds the text
/// marks' texts, NUL-separated, in order; pictures travel as for
/// `images_to_pdf`, each once, however many marks draw it. `fonts`
/// and `shaped` as for `page_numbers`, `shaped` being `mark_lines`, shaped.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn place_marks(
    data: Vec<u8>,
    kinds: Vec<u8>,
    pages: Vec<u32>,
    numbers: Vec<f32>,
    texts: &str,
    pictures: Vec<u8>,
    picture_lengths: Vec<u32>,
    picture_kinds: Vec<u8>,
    picture_sizes: Vec<u32>,
    fonts: Vec<u8>,
    font_lengths: Vec<u32>,
    shaped: Option<Vec<u8>>,
) -> Result<Vec<u8>, JsError> {
    use pdf_ops::{Error, MarkKind};
    let bad = || to_js(Error::BadRequest);
    let fonts = split_files(&fonts, &font_lengths)?;
    let images =
        pdf_ops::images_from_flat(&pictures, &picture_lengths, &picture_kinds, &picture_sizes)
            .map_err(to_js)?;
    let mut texts = texts.split('\0');
    if kinds.len() != pages.len() || numbers.len() != kinds.len() * 8 {
        return Err(bad());
    }
    let mut marks = Vec::with_capacity(kinds.len());
    for ((&kind, &page), n) in kinds.iter().zip(&pages).zip(numbers.chunks_exact(8)) {
        let &[x, y, w, h, size, r, g, b] = n else {
            return Err(bad());
        };
        let kind = match kind {
            0 => MarkKind::Text {
                text: texts.next().ok_or_else(bad)?,
                size,
            },
            1 => MarkKind::Check,
            2 => MarkKind::Cross,
            // An index: a whole number, as the worker sends it.
            3 if size >= 0.0 && size.fract() == 0.0 => MarkKind::Picture(size as usize),
            _ => return Err(bad()),
        };
        marks.push(pdf_ops::Mark {
            page: page as usize, // usize is 32 bits on wasm32
            rect: [x, y, w, h],
            color: [r, g, b],
            kind,
        });
    }
    // Every text sent belongs to a mark.
    if texts.next().is_some_and(|t| !t.is_empty()) {
        return Err(bad());
    }
    let options = pdf_ops::Marks {
        marks: &marks,
        pictures: &images,
        font: fonts.first().copied(),
        shaped: shaped.as_deref().map(|lines| pdf_ops::Shaped {
            fonts: &fonts,
            lines,
        }),
    };
    pdf_ops::place_marks(&single(data), &options).map_err(to_js)
}

/// Areas from `pages` (0-based) and 4 `rects` numbers each: x, y, width,
/// height in points from the displayed top-left.
fn areas(pages: &[u32], rects: &[f32]) -> Result<Vec<pdf_ops::Area>, JsError> {
    if rects.len() != pages.len() * 4 {
        return Err(to_js(Error::BadRequest));
    }
    pages
        .iter()
        .zip(rects.chunks_exact(4))
        .map(|(&page, r)| match *r {
            [x, y, w, h] => Ok(pdf_ops::Area {
                page: page as usize, // usize is 32 bits on wasm32
                rect: [x, y, w, h],
            }),
            _ => Err(to_js(Error::BadRequest)),
        })
        .collect()
}

/// The pages `redact` needs a picture of, areas as for `redact`.
#[wasm_bindgen]
pub fn redact_flatten(
    data: Vec<u8>,
    pages: Vec<u32>,
    rects: Vec<f32>,
) -> Result<Vec<u32>, JsError> {
    let areas = areas(&pages, &rects)?;
    let flatten = pdf_ops::pages_to_flatten(&single(data), &areas).map_err(to_js)?;
    Ok(flatten.into_iter().map(|p| p as u32).collect())
}

/// Redact areas: `pages` and `rects` as for `areas`, `color` RGB 0 to 1,
/// `terms` the searched text, NUL-separated. Pictures of pages to flatten
/// travel as for `images_to_pdf`, `picture_pages` naming each one's page.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn redact(
    data: Vec<u8>,
    pages: Vec<u32>,
    rects: Vec<f32>,
    color: Vec<f32>,
    terms: &str,
    clean: bool,
    picture_pages: Vec<u32>,
    pictures: Vec<u8>,
    picture_lengths: Vec<u32>,
    picture_kinds: Vec<u8>,
    picture_sizes: Vec<u32>,
) -> Result<Vec<u8>, JsError> {
    let bad = || to_js(Error::BadRequest);
    let areas = areas(&pages, &rects)?;
    let &[r, g, b] = color.as_slice() else {
        return Err(bad());
    };
    let terms: Vec<&str> = terms.split('\0').filter(|t| !t.is_empty()).collect();
    let images =
        pdf_ops::images_from_flat(&pictures, &picture_lengths, &picture_kinds, &picture_sizes)
            .map_err(to_js)?;
    if images.len() != picture_pages.len() {
        return Err(bad());
    }
    let pictures: Vec<(usize, pdf_ops::Image<'_>)> = picture_pages
        .iter()
        .map(|&p| p as usize)
        .zip(images)
        .collect();
    let redaction = pdf_ops::Redaction {
        areas: &areas,
        color: [r, g, b],
        terms: &terms,
        clean,
        pictures: &pictures,
    };
    pdf_ops::redact(&single(data), &redaction).map_err(to_js)
}
