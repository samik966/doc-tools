//! Lossy picture compression (ADR 0012), in three steps around the browser:
//!
//! 1. [`Pictures::find`] lists the pictures worth re-encoding and the size
//!    each needs: the size it is shown at, at a chosen resolution, never
//!    larger than its own.
//! 2. The caller has the browser scale each one and encode it as JPEG,
//!    from [`Pictures::data`]: the JPEG as stored, or 8-bit samples.
//! 3. [`Pictures::rewrite`] copies the document with the new JPEGs in place
//!    of the pictures, their other entries (soft mask, intent, metadata)
//!    unchanged.
//!
//! Only RGB and DeviceGray pictures of 8 bits per component are re-encoded,
//! as stored JPEGs or as samples behind byte-packing filters. Left as they
//! are: other colour spaces, 1-bit and fax pictures, JPEG 2000, colour key
//! masks, `Decode` arrays, soft masks with `Matte`, pictures that are masks
//! of others, and pictures also used where their size isn't measured
//! (patterns, Type 3 glyphs, soft-mask groups, annotations).

use crate::content::{number, Tokens};
use crate::input::split_flat;
use crate::{Error, Files};
use hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::{Page, Resources};
use hayro_syntax::Pdf;
use std::collections::{HashMap, HashSet};

/// Pictures stored in fewer bytes aren't worth re-encoding.
const MIN_BYTES: usize = 16 << 10;
/// Largest picture decoded here: its samples and the browser's RGBA copy
/// are both held.
const MAX_SAMPLE_PIXELS: u64 = 24_000_000;
/// Largest JPEG handed to the browser, which decodes it alone.
const MAX_JPEG_PIXELS: u64 = 48_000_000;
/// Tokens read at most over the document, forms drawn again included. As
/// `pdf_docx::text::MAX_WORK`; keep the two bounds in step.
const MAX_WORK: usize = 16_000_000;
/// The work of drawing a form, past its tokens; plus one per 16 bytes of
/// its decoded content, so a form of comments drawn often still counts.
const FORM_WORK: usize = 128;
const MAX_DEPTH: u32 = 8;
const MAX_SAVED: usize = 256;

/// How a picture's pixels reach the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The JPEG as stored.
    Jpeg,
    /// 8-bit samples, one per pixel.
    Gray,
    /// 8-bit samples, three per pixel.
    Rgb,
}

/// A picture worth re-encoding.
#[derive(Debug, Clone)]
pub struct Picture {
    id: ObjectIdentifier,
    pub width: u32,
    pub height: u32,
    /// The size to encode at: never larger than `width` × `height`.
    pub target_width: u32,
    pub target_height: u32,
    pub source: Source,
    /// Bytes the picture's data takes in the file.
    pub stored: u32,
    /// Its colour space is an RGB one and stays; DeviceGray becomes
    /// DeviceRGB, since the browser encodes three components.
    rgb: bool,
}

impl Picture {
    /// Whether its colour space has colour: false for DeviceGray.
    pub fn colour(&self) -> bool {
        self.rgb
    }
}

/// A picture's new JPEG, written by the importer.
#[derive(Debug)]
pub(crate) struct Replacement {
    pub(crate) data: Vec<u8>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// The colour space stays; otherwise it becomes DeviceRGB.
    pub(crate) keep_space: bool,
}

/// A document held open with its pictures worth re-encoding.
pub struct Pictures {
    file: Files,
    pdf: Pdf,
    list: Vec<Picture>,
    complete: bool,
}

impl Pictures {
    /// The pictures of the first file for `ppi` pixels per inch of the size
    /// they are shown at, in object order.
    ///
    /// Errors: [`Error::NoInput`] and the file's open error.
    pub fn find(file: Files, ppi: f32) -> Result<Self, Error> {
        if file.is_empty() {
            return Err(Error::NoInput);
        }
        let pdf = file.open(0)?;
        let (list, complete) = find(&pdf, ppi);
        Ok(Self {
            file,
            pdf,
            list,
            complete,
        })
    }

    pub fn list(&self) -> &[Picture] {
        &self.list
    }

    /// Whether every page was measured. If not, no picture is listed: one
    /// drawn where the scan didn't reach may be shown larger.
    pub fn complete(&self) -> bool {
        self.complete
    }

    /// Picture `index`'s pixels for the browser: the JPEG as stored, or its
    /// samples, `width × height × 1 or 3` bytes.
    ///
    /// Errors: [`Error::BadRequest`] for an unknown index or data that can't
    /// be read.
    pub fn data(&self, index: usize) -> Result<Vec<u8>, Error> {
        let picture = self.list.get(index).ok_or(Error::BadRequest)?;
        let stream = self
            .pdf
            .xref()
            .get::<Stream<'_>>(picture.id)
            .ok_or(Error::BadRequest)?;
        if picture.source == Source::Jpeg {
            return Ok(stream.raw_data().into_owned());
        }
        let n = if picture.source == Source::Rgb { 3 } else { 1 };
        let size = picture.width as usize * picture.height as usize * n;
        let dict = stream.dict();
        let plain_flate = dict.get::<Name<'_>>(b"Filter").as_deref() == Some(b"FlateDecode")
            && dict.get::<Object<'_>>(b"DecodeParms").is_none();
        if plain_flate {
            return inflate_exact(&stream.raw_data(), size).ok_or(Error::BadRequest);
        }
        let mut data = stream
            .decoded()
            .map_err(|_| Error::BadRequest)?
            .into_owned();
        if data.len() < size {
            return Err(Error::BadRequest);
        }
        data.truncate(size);
        Ok(data)
    }

    /// The document with pictures `chosen[i]` replaced by the JPEGs in
    /// `jpegs`, `lengths[i]` bytes and `sizes[2i]` × `sizes[2i + 1]` pixels
    /// each, as [`crate::rewrite`] copies it.
    ///
    /// Errors: [`Error::BadRequest`] for an unknown picture, lengths that
    /// don't add up, or a JPEG that isn't 3 components of the given size.
    pub fn rewrite(
        self,
        chosen: &[u32],
        sizes: &[u32],
        jpegs: &[u8],
        lengths: &[u32],
    ) -> Result<Vec<u8>, Error> {
        if chosen.len() != lengths.len() || sizes.len() != 2 * chosen.len() {
            return Err(Error::BadRequest);
        }
        let Self {
            file, pdf, list, ..
        } = self;
        drop(pdf);
        let parts = split_flat(jpegs, lengths)?;
        let mut replaced = HashMap::with_capacity(chosen.len());
        for ((&index, jpeg), size) in chosen.iter().zip(parts).zip(sizes.chunks_exact(2)) {
            let picture = list.get(index as usize).ok_or(Error::BadRequest)?;
            let &[width, height] = size else {
                return Err(Error::BadRequest);
            };
            if jpeg_frame(jpeg) != Some((width, height, 3)) {
                return Err(Error::BadRequest);
            }
            let new = Replacement {
                data: jpeg.to_vec(),
                width,
                height,
                keep_space: picture.rgb,
            };
            replaced.insert(picture.id, new);
        }
        crate::compress::rewrite_with(&file, &replaced)
    }
}

/// The first `size` bytes zlib data inflates to, written into a buffer of
/// exactly that size: a general decoder grows its buffer by doubling, and
/// wasm memory never shrinks.
fn inflate_exact(zlib: &[u8], size: usize) -> Option<Vec<u8>> {
    use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
    use miniz_oxide::inflate::TINFLStatus;
    let mut out = vec![0; size];
    let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
        | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    let mut state = DecompressorOxide::new();
    let (status, _, written) = decompress(&mut state, zlib, &mut out, 0, flags);
    // More data than the picture needs is ignored, as viewers do.
    let ok = matches!(status, TINFLStatus::Done | TINFLStatus::HasMoreOutput);
    (ok && written == size).then_some(out)
}

/// Width, height and components from a JPEG's frame header (SOFn).
fn jpeg_frame(jpeg: &[u8]) -> Option<(u32, u32, u8)> {
    let mut rest = jpeg.strip_prefix(&[0xFF, 0xD8])?;
    loop {
        let (&[0xFF, marker], tail) = rest.split_first_chunk::<2>()? else {
            return None;
        };
        if marker == 0xFF {
            rest = rest.get(1..)?;
            continue;
        }
        let (&[hi, lo], body) = tail.split_first_chunk::<2>()?;
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        // SOF0–SOF15, but not DHT (C4), JPG (C8) or DAC (CC).
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let &[_, h1, h0, w1, w0, n] = body.first_chunk::<6>()?;
            let (w, h) = (u16::from_be_bytes([w1, w0]), u16::from_be_bytes([h1, h0]));
            return Some((u32::from(w), u32::from(h), n));
        }
        rest = tail.get(len..)?;
    }
}

fn find(pdf: &Pdf, ppi: f32) -> (Vec<Picture>, bool) {
    let mut walk = Walk {
        shown: HashMap::new(),
        unmeasured: HashSet::new(),
        marked: HashSet::new(),
        work: MAX_WORK,
        complete: true,
    };
    for page in pdf.pages().iter() {
        let unit = page
            .raw()
            .get::<f32>(b"UserUnit")
            .filter(|u| u.is_finite() && *u > 0.0)
            .unwrap_or(1.0);
        let content = page.page_stream().unwrap_or_default();
        let base = [unit, 0.0, 0.0, unit, 0.0, 0.0];
        walk.run(content, page.resources(), base, 0);
        walk.annotations(page);
    }
    // A picture drawn where the walk didn't reach may be shown larger.
    if !walk.complete {
        return (Vec::new(), false);
    }
    let mut shown: Vec<(ObjectIdentifier, (f32, f32))> = walk
        .shown
        .into_iter()
        .filter(|(id, _)| !walk.unmeasured.contains(id))
        .collect();
    shown.sort_unstable_by_key(|(id, _)| (id.obj_number, id.gen_number));
    let list = shown
        .into_iter()
        .filter_map(|(id, size)| picture(pdf, id, size, ppi))
        .collect();
    (list, true)
}

type Matrix = [f32; 6];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `m` then `n`. As `pdf_docx::text::concat`.
fn concat(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

struct Walk {
    /// The largest size, in points, each picture is drawn at.
    shown: HashMap<ObjectIdentifier, (f32, f32)>,
    /// Pictures that are masks of others or are drawn where their size
    /// isn't measured.
    unmeasured: HashSet<ObjectIdentifier>,
    /// Streams whose resources were marked already.
    marked: HashSet<ObjectIdentifier>,
    work: usize,
    /// No limit cut the walk short.
    complete: bool,
}

impl Walk {
    fn spend(&mut self, work: usize) -> bool {
        if self.work < work {
            self.work = 0;
            self.complete = false;
            return false;
        }
        self.work -= work;
        true
    }

    /// Only `q`, `Q`, `cm` and `Do` matter.
    fn run(&mut self, content: &[u8], resources: &Resources<'_>, base: Matrix, depth: u32) {
        self.mark_unmeasured(resources, 0);
        let mut ctm = base;
        let mut saved = Vec::new();
        // `q`s past the cap: their `Q`s restore nothing.
        let mut lost = 0usize;
        // The operands of the next operator: the last six numbers and the
        // last name, if nothing else came between.
        let mut numbers = [0f32; 6];
        let mut count = 0usize;
        let mut name: Option<&[u8]> = None;
        for token in Tokens(content) {
            if !self.spend(1) {
                return;
            }
            if let Some(n) = number(token) {
                numbers.rotate_left(1);
                if let Some(last) = numbers.last_mut() {
                    *last = n;
                }
                count += 1;
                continue;
            }
            if let Some(n) = token.strip_prefix(b"/") {
                name = Some(n);
                count = 0;
                continue;
            }
            match token {
                b"q" if saved.len() < MAX_SAVED => saved.push(ctm),
                b"q" => lost += 1,
                b"Q" if lost > 0 => lost -= 1,
                b"Q" => ctm = saved.pop().unwrap_or(ctm),
                b"cm" if count >= 6 => ctm = concat(numbers, ctm),
                b"Do" => {
                    if let Some(n) = name.and_then(Name::new) {
                        self.x_object(&n, resources, ctm, depth);
                    }
                }
                _ => {}
            }
            count = 0;
            name = None;
        }
    }

    fn x_object(&mut self, name: &Name<'_>, resources: &Resources<'_>, ctm: Matrix, depth: u32) {
        let Some(stream) = resources.get_x_object(name) else {
            return;
        };
        let dict = stream.dict();
        match dict.get::<Name<'_>>(b"Subtype").as_deref() {
            Some(b"Image") => {
                self.mark_masks(dict);
                // The unit square's sides, as drawn (8.9.5).
                let size = (ctm[0].hypot(ctm[1]), ctm[2].hypot(ctm[3]));
                let entry = self.shown.entry(stream.obj_id()).or_insert((0.0, 0.0));
                *entry = (entry.0.max(size.0), entry.1.max(size.1));
            }
            Some(b"Form") if depth >= MAX_DEPTH => self.complete = false,
            Some(b"Form") => {
                let Ok(data) = stream.decoded() else {
                    return;
                };
                if !self.spend(FORM_WORK + data.len() / 16) {
                    return;
                }
                let m = dict.get::<[f32; 6]>(b"Matrix").unwrap_or(IDENTITY);
                let own = dict.get::<Dict<'_>>(b"Resources").map(Resources::new);
                self.run(
                    &data,
                    own.as_ref().unwrap_or(resources),
                    concat(m, ctm),
                    depth + 1,
                );
            }
            _ => {}
        }
    }

    /// A picture's masks are pictures whose size isn't the picture's.
    fn mark_masks(&mut self, dict: &Dict<'_>) {
        for key in [b"SMask".as_slice(), b"Mask"] {
            if let Some(mask) = dict.get::<Stream<'_>>(key) {
                self.unmeasured.insert(mask.obj_id());
            }
        }
    }

    /// Pictures reachable from the patterns, Type 3 fonts and soft-mask
    /// groups of `resources`: drawn at sizes this walk doesn't measure.
    fn mark_unmeasured(&mut self, resources: &Resources<'_>, depth: u32) {
        let mut streams = Vec::new();
        for (key, _) in resources.patterns.entries() {
            streams.extend(resources.patterns.get::<Stream<'_>>(key.as_ref()));
        }
        for (key, _) in resources.fonts.entries() {
            if let Some(font) = resources.fonts.get::<Dict<'_>>(key.as_ref()) {
                if let Some(own) = font.get::<Dict<'_>>(b"Resources") {
                    self.mark_all(&Resources::new(own), depth + 1);
                }
            }
        }
        for (key, _) in resources.ext_g_states.entries() {
            let group = resources
                .ext_g_states
                .get::<Dict<'_>>(key.as_ref())
                .and_then(|gs| gs.get::<Dict<'_>>(b"SMask"))
                .and_then(|mask| mask.get::<Stream<'_>>(b"G"));
            streams.extend(group);
        }
        for stream in streams {
            self.mark_stream(&stream, depth + 1);
        }
    }

    /// Every picture a content stream's resources can draw.
    fn mark_stream(&mut self, stream: &Stream<'_>, depth: u32) {
        if depth > MAX_DEPTH || !self.marked.insert(stream.obj_id()) {
            return;
        }
        if let Some(own) = stream.dict().get::<Dict<'_>>(b"Resources") {
            self.mark_all(&Resources::new(own), depth);
        }
    }

    fn mark_all(&mut self, resources: &Resources<'_>, depth: u32) {
        if depth > MAX_DEPTH {
            self.complete = false;
            return;
        }
        let x = &resources.x_objects;
        for (key, _) in x.entries() {
            let Some(stream) = x.get::<Stream<'_>>(key.as_ref()) else {
                continue;
            };
            match stream.dict().get::<Name<'_>>(b"Subtype").as_deref() {
                Some(b"Image") => {
                    self.unmeasured.insert(stream.obj_id());
                    self.mark_masks(stream.dict());
                }
                Some(b"Form") => self.mark_stream(&stream, depth + 1),
                _ => {}
            }
        }
        self.mark_unmeasured(resources, depth);
    }

    /// Pictures in annotation appearances (12.5.5), drawn at their
    /// annotation's size.
    fn annotations(&mut self, page: &Page<'_>) {
        let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else {
            return;
        };
        for annot in annots.iter::<Dict<'_>>() {
            let Some(ap) = annot.get::<Dict<'_>>(b"AP") else {
                continue;
            };
            for key in [b"N".as_slice(), b"R", b"D"] {
                if let Some(stream) = ap.get::<Stream<'_>>(key) {
                    self.mark_stream(&stream, 0);
                } else if let Some(states) = ap.get::<Dict<'_>>(key) {
                    for (state, _) in states.entries() {
                        if let Some(stream) = states.get::<Stream<'_>>(state.as_ref()) {
                            self.mark_stream(&stream, 0);
                        }
                    }
                }
            }
        }
    }
}

/// The picture `id` shown at most `shown` points wide and high, if it is
/// worth re-encoding at `ppi`.
fn picture(pdf: &Pdf, id: ObjectIdentifier, shown: (f32, f32), ppi: f32) -> Option<Picture> {
    let stream = pdf.xref().get::<Stream<'_>>(id)?;
    let dict = stream.dict();
    let stored = u32::try_from(stream.raw_data().len()).ok()?;
    let matte = dict
        .get::<Stream<'_>>(b"SMask")
        .is_some_and(|mask| mask.dict().get::<Object<'_>>(b"Matte").is_some());
    if stored < MIN_BYTES as u32
        || matte
        || dict.get::<bool>(b"ImageMask") == Some(true)
        || dict.get::<Object<'_>>(b"Decode").is_some()
        || matches!(dict.get::<Object<'_>>(b"Mask"), Some(Object::Array(_)))
        || dict.get::<f32>(b"BitsPerComponent") != Some(8.0)
    {
        return None;
    }
    let dim = |key: &[u8]| {
        let v = dict.get::<f32>(key)?;
        (1.0..=65_535.0).contains(&v).then_some(v as u32)
    };
    let (width, height) = (dim(b"Width")?, dim(b"Height")?);
    let space = dict.get::<Object<'_>>(b"ColorSpace")?;
    // Gray other than DeviceGray (calibrated, ICC) has no RGB equal.
    let rgb = match (components(&space)?, &space) {
        (3, _) => true,
        (1, Object::Name(n)) if n.as_ref() == b"DeviceGray" => false,
        _ => return None,
    };
    let filters: Vec<Name<'_>> = match dict.get::<Object<'_>>(b"Filter") {
        Some(Object::Name(n)) => vec![n],
        Some(Object::Array(a)) => a.iter::<Name<'_>>().collect(),
        _ => Vec::new(),
    };
    // DecodeParms on a JPEG (ColorTransform) override its own markers,
    // which the browser follows (7.4.8).
    let jpeg = matches!(filters.as_slice(), [f] if f.as_ref() == b"DCTDecode")
        && dict.get::<Object<'_>>(b"DecodeParms").is_none();
    let packed = filters.iter().all(|f| {
        matches!(
            f.as_ref(),
            b"FlateDecode"
                | b"LZWDecode"
                | b"RunLengthDecode"
                | b"ASCIIHexDecode"
                | b"ASCII85Decode"
        )
    });
    let source = match (jpeg, packed, rgb) {
        (true, _, _) => Source::Jpeg,
        (false, true, false) => Source::Gray,
        (false, true, true) => Source::Rgb,
        _ => return None,
    };
    let pixels = u64::from(width) * u64::from(height);
    let cap = if jpeg {
        MAX_JPEG_PIXELS
    } else {
        MAX_SAMPLE_PIXELS
    };
    if pixels > cap {
        return None;
    }
    // Enough pixels for the larger of the two shown sides, keeping the shape.
    let need = |points: f32, pixels: u32| points / 72.0 * ppi / pixels as f32;
    let scale = need(shown.0, width).max(need(shown.1, height)).min(1.0);
    if scale.is_nan() || scale <= 0.0 {
        return None;
    }
    let side = |pixels: u32| ((pixels as f32 * scale).round() as u32).max(1);
    Some(Picture {
        id,
        width,
        height,
        target_width: side(width),
        target_height: side(height),
        source,
        stored,
        rgb,
    })
}

/// The number of components of a gray or RGB colour space, device,
/// calibrated or ICC-based; `None` for any other.
fn components(space: &Object<'_>) -> Option<u8> {
    match space {
        Object::Name(n) => match n.as_ref() {
            b"DeviceGray" => Some(1),
            b"DeviceRGB" => Some(3),
            _ => None,
        },
        Object::Array(a) => array_components(a),
        _ => None,
    }
}

fn array_components(a: &Array<'_>) -> Option<u8> {
    let mut items = a.iter::<Object<'_>>();
    let Object::Name(kind) = items.next()? else {
        return None;
    };
    match kind.as_ref() {
        b"CalGray" => Some(1),
        b"CalRGB" => Some(3),
        b"ICCBased" => match items.next()? {
            Object::Stream(s) => match s.dict().get::<f32>(b"N")? as u8 {
                n @ (1 | 3) => Some(n),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{build, qpdf_check};
    use crate::Files;

    /// A stream object: `dict` entries, then `data` unfiltered.
    fn stream(dict: &str, data: &str) -> String {
        format!(
            "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
    }

    /// An unfiltered gray picture, `w` × `h`, with extra `dict` entries.
    fn gray(w: u32, h: u32, dict: &str) -> String {
        let data = "A".repeat((w * h) as usize);
        stream(
            &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8 {dict}"),
            &data,
        )
    }

    /// One page drawing `content`, with picture objects from 5 on as /I0, /I1…
    fn doc(content: &str, pictures: &[String]) -> Files {
        doc_with("", "", content, pictures)
    }

    /// [`doc`], with `page` entries and `resources` entries added.
    fn doc_with(page: &str, resources: &str, content: &str, pictures: &[String]) -> Files {
        let names: String = (0..pictures.len())
            .map(|i| format!("/I{i} {} 0 R ", i + 5))
            .collect();
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R {page} /Resources << /XObject << {names}>> {resources} >> >>"
        );
        let content = stream("", content);
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>".to_owned(),
            page,
            content,
        ];
        objects.extend(pictures.iter().cloned());
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        Files::from_vecs(vec![build(&refs)])
    }

    fn targets(files: &Files, ppi: f32) -> Vec<(u32, u32)> {
        let found = Pictures::find(files.clone(), ppi).unwrap();
        found
            .list()
            .iter()
            .map(|p| (p.target_width, p.target_height))
            .collect()
    }

    #[test]
    fn sizes_pictures_by_how_large_they_are_shown() {
        // 400 × 200 pixels shown 2 × 1 inches: 150 ppi needs 300 × 150.
        let files = doc("q 144 0 0 72 0 0 cm /I0 Do Q", &[gray(400, 200, "")]);
        assert_eq!(targets(&files, 150.0), [(300, 150)]);
        // Never larger than stored.
        assert_eq!(targets(&files, 300.0), [(400, 200)]);
    }

    #[test]
    fn keeps_the_shape_and_the_largest_use() {
        // Shown squashed: the larger need wins, the shape stays.
        let files = doc(
            "q 72 0 0 72 0 0 cm /I0 Do Q q 288 0 0 36 0 0 cm /I0 Do Q",
            &[gray(400, 400, "")],
        );
        assert_eq!(targets(&files, 72.0), [(288, 288)]);
    }

    #[test]
    fn follows_turns_and_forms() {
        // Turned a quarter: the sides' lengths, not the matrix entries.
        let files = doc("q 0 72 -144 0 0 0 cm /I0 Do Q", &[gray(400, 400, "")]);
        assert_eq!(targets(&files, 100.0), [(200, 200)]);
        // Drawn by a form scaled 2×: 2 inches.
        let form = stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Matrix [2 0 0 2 0 0] /Resources << /XObject << /P 6 0 R >> >>",
            "36 0 0 36 0 0 cm /P Do",
        );
        let files = doc("/I0 Do", &[form, gray(400, 400, "")]);
        assert_eq!(targets(&files, 100.0), [(100, 100)]);
    }

    #[test]
    fn leaves_pictures_that_dont_qualify() {
        let draw = "q 72 0 0 72 0 0 cm /I0 Do Q";
        for dict in [
            "/ImageMask true",
            "/Decode [1 0]",
            "/Mask [0 10]",
            "/Filter /JPXDecode",
        ] {
            let files = doc(draw, &[gray(400, 400, dict)]);
            assert!(targets(&files, 72.0).is_empty(), "{dict}");
        }
        let cmyk = gray(200, 400, "").replace("/DeviceGray", "/DeviceCMYK");
        let indexed =
            gray(400, 400, "").replace("/DeviceGray", "[/Indexed /DeviceRGB 1 <000000FFFFFF>]");
        let fax = gray(400, 400, "/Filter /CCITTFaxDecode");
        let four_bits = gray(400, 400, "").replace("/BitsPerComponent 8", "/BitsPerComponent 4");
        for picture in [cmyk, indexed, fax, four_bits, gray(100, 100, "")] {
            assert!(targets(&doc(draw, &[picture]), 72.0).is_empty());
        }
        // Not drawn by the page.
        assert!(targets(&doc("", &[gray(400, 400, "")]), 72.0).is_empty());
        // Calibrated gray has no RGB equal; DecodeParms override a JPEG's
        // own colour transform.
        let calgray =
            gray(400, 400, "").replace("/DeviceGray", "[/CalGray << /WhitePoint [1 1 1] >>]");
        let jpeg = gray(
            400,
            400,
            "/Filter /DCTDecode /DecodeParms << /ColorTransform 0 >>",
        )
        .replace("/DeviceGray", "/DeviceRGB");
        for picture in [calgray, jpeg] {
            assert!(targets(&doc(draw, &[picture]), 72.0).is_empty());
        }
    }

    #[test]
    fn leaves_masks_and_pictures_with_matte() {
        // I1 is drawn, and it is also I0's soft mask.
        let both = "q 72 0 0 72 0 0 cm /I0 Do Q q 72 0 0 72 0 0 cm /I1 Do Q";
        let files = doc(both, &[gray(400, 400, "/SMask 6 0 R"), gray(400, 400, "")]);
        assert_eq!(targets(&files, 72.0), [(72, 72)], "only I0");
        let matte = gray(400, 400, "/Matte [0]");
        let files = doc(
            "q 72 0 0 72 0 0 cm /I0 Do Q",
            &[gray(400, 400, "/SMask 6 0 R"), matte],
        );
        assert!(targets(&files, 72.0).is_empty());
    }

    #[test]
    fn leaves_pictures_also_drawn_where_their_size_isnt_measured() {
        let draw = "q 72 0 0 72 0 0 cm /I0 Do Q";
        let form = |inner: &str| {
            stream(
                &format!("/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /XObject << /P 5 0 R >> >> {inner}"),
                "/P Do",
            )
        };
        // In an annotation's appearance.
        let files = doc_with(
            "/Annots [<< /Subtype /Stamp /Rect [0 0 600 600] /AP << /N 6 0 R >> >>]",
            "",
            draw,
            &[gray(400, 400, ""), form("")],
        );
        assert!(targets(&files, 72.0).is_empty());
        // In a tiling pattern.
        let pattern = form("/PatternType 1 /PaintType 1 /TilingType 1 /XStep 1 /YStep 1");
        let files = doc_with(
            "",
            "/Pattern << /T 6 0 R >>",
            draw,
            &[gray(400, 400, ""), pattern],
        );
        assert!(targets(&files, 72.0).is_empty());
        // Unrelated annotations don't matter.
        let files = doc_with(
            "/Annots [<< /Subtype /Text /Rect [0 0 9 9] >>]",
            "",
            draw,
            &[gray(400, 400, "")],
        );
        assert_eq!(targets(&files, 72.0), [(72, 72)]);
    }

    #[test]
    fn counts_user_units() {
        // 7.2 units of 10/72 inch: 1 inch.
        let files = doc_with(
            "/UserUnit 10",
            "",
            "q 7.2 0 0 7.2 0 0 cm /I0 Do Q",
            &[gray(400, 400, "")],
        );
        assert_eq!(targets(&files, 150.0), [(150, 150)]);
    }

    #[test]
    fn finds_nothing_when_a_limit_cuts_the_walk() {
        // Forms nested past the depth limit, each drawing the next.
        let mut objects = vec![gray(400, 400, "")];
        for i in 0..=MAX_DEPTH {
            let next = if i == MAX_DEPTH { 5 } else { 7 + i };
            objects.push(stream(
                &format!("/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /XObject << /P {next} 0 R >> >>"),
                "/P Do",
            ));
        }
        let files = doc("q 72 0 0 72 0 0 cm /I0 Do Q /I1 Do", &objects);
        assert!(targets(&files, 72.0).is_empty());
        assert!(!Pictures::find(files.clone(), 72.0).unwrap().complete());
        let whole = doc("q 72 0 0 72 0 0 cm /I0 Do Q", &[gray(400, 400, "")]);
        assert!(Pictures::find(whole, 72.0).unwrap().complete());
        // Saves past the cap don't make their restores undo earlier saves.
        let deep = format!(
            "q 2 0 0 2 0 0 cm {}{} 36 0 0 36 0 0 cm /I0 Do Q",
            "q ".repeat(300),
            "Q ".repeat(300)
        );
        assert_eq!(
            targets(&doc(&deep, &[gray(400, 400, "")]), 72.0),
            [(72, 72)]
        );
    }

    #[test]
    fn inflates_into_the_exact_size() {
        let data: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
        let zlib = miniz_oxide::deflate::compress_to_vec_zlib(&data, 6);
        assert_eq!(
            inflate_exact(&zlib, 70_000).as_deref(),
            Some(data.as_slice())
        );
        // Longer data is cut to the picture; shorter or damaged data fails.
        assert_eq!(inflate_exact(&zlib, 1_000).as_deref(), data.get(..1_000));
        assert_eq!(inflate_exact(&zlib, 70_001), None);
        assert_eq!(
            zlib.get(..zlib.len() / 2)
                .and_then(|z| inflate_exact(z, 70_000)),
            None
        );
    }

    #[test]
    fn reads_jpeg_frames() {
        let jpeg = crate::test_util::fixture("icc.jpg");
        assert_eq!(jpeg_frame(&jpeg), Some((20, 10, 3)));
        assert_eq!(
            jpeg_frame(&crate::test_util::fixture("gray.jpg")),
            Some((30, 30, 1))
        );
        assert_eq!(jpeg_frame(b"\xFF\xD8\xFF"), None);
        assert_eq!(jpeg.get(..100).and_then(jpeg_frame), None);
    }

    #[test]
    fn reads_samples() {
        let files = doc("q 72 0 0 72 0 0 cm /I0 Do Q", &[gray(400, 200, "")]);
        let found = Pictures::find(files.clone(), 72.0).unwrap();
        let picture = found.list().first().unwrap();
        assert_eq!(picture.source, Source::Gray);
        assert!(!picture.colour());
        assert_eq!(picture.stored, 80_000);
        let data = found.data(0).unwrap();
        assert_eq!(data.len(), 80_000);
        assert!(found.data(1).is_err());
    }

    #[test]
    fn replaces_pictures_keeping_their_other_entries() {
        let mask = gray(10, 10, "");
        let files = doc(
            "q 72 0 0 72 0 0 cm /I0 Do Q",
            &[
                gray(400, 400, "/SMask 6 0 R /Interpolate true /DL 160000"),
                mask,
            ],
        );
        // Three components, 20 × 10, as the browser encodes.
        let jpeg = crate::test_util::fixture("icc.jpg");
        let len = jpeg.len() as u32;
        let found = || Pictures::find(files.clone(), 72.0).unwrap();
        // The JPEG must be the size given.
        assert!(found().rewrite(&[0], &[20, 20], &jpeg, &[len]).is_err());
        assert!(found().rewrite(&[1], &[20, 10], &jpeg, &[len]).is_err());
        let out = found().rewrite(&[0], &[20, 10], &jpeg, &[len]).unwrap();
        qpdf_check(&out);
        let pdf = hayro_syntax::Pdf::new(out).unwrap();
        let page = pdf.pages().first().unwrap();
        let image = page
            .resources()
            .get_x_object(&Name::new(b"I0").unwrap())
            .unwrap();
        let dict = image.dict();
        assert_eq!(dict.get::<f32>(b"Width"), Some(20.0));
        assert_eq!(dict.get::<f32>(b"Height"), Some(10.0));
        assert_eq!(
            dict.get::<Name<'_>>(b"Filter").as_deref(),
            Some(&b"DCTDecode"[..])
        );
        assert_eq!(
            dict.get::<Name<'_>>(b"ColorSpace").as_deref(),
            Some(&b"DeviceRGB"[..])
        );
        assert_eq!(dict.get::<bool>(b"Interpolate"), Some(true));
        assert!(dict.get::<Stream<'_>>(b"SMask").is_some());
        assert!(dict.get::<Object<'_>>(b"DL").is_none());
        assert_eq!(image.raw_data().as_ref(), jpeg.as_slice());
    }
}
