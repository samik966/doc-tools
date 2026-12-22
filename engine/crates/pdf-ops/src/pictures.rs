//! Lossy picture compression (ADR 0012), in three steps around the browser:
//!
//! 1. [`Pictures::find`] lists the pictures worth re-encoding and the size each needs:
//!    the size it is shown at on the page, at a chosen resolution, never
//!    larger than its own.
//! 2. The caller has the browser scale each one and encode it as JPEG,
//!    from [`Pictures::data`]: the JPEG as stored, or 8-bit samples.
//! 3. [`crate::rewrite_with`] copies the document with the new JPEGs in
//!    place of the pictures, their other entries (soft mask, intent,
//!    metadata) unchanged.
//!
//! Only gray and RGB pictures of 8 bits per component are re-encoded, as
//! stored JPEGs or as samples behind byte-packing filters. CMYK, palette,
//! Lab and spot-colour pictures, 1-bit and fax pictures, JPEG 2000, colour
//! key masks and inverted `Decode` arrays are left as they are, as is a
//! picture not drawn by the pages' content (in a pattern or an annotation).

use crate::content::{number, Tokens};
use crate::{Error, Files};
use hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::Resources;
use hayro_syntax::Pdf;
use std::collections::HashMap;

/// Pictures stored in fewer bytes aren't worth re-encoding.
const MIN_BYTES: usize = 16 << 10;
/// Largest picture decoded here: its samples and the browser's RGBA copy
/// are both held.
const MAX_SAMPLE_PIXELS: u64 = 24_000_000;
/// Largest JPEG handed to the browser, which decodes it alone.
const MAX_JPEG_PIXELS: u64 = 48_000_000;
/// Operators read at most over the document, forms drawn again included.
const MAX_WORK: usize = 16_000_000;
/// The work of drawing a form, past its operators.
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
    pub target: (u32, u32),
    pub source: Source,
    /// Bytes the picture's data takes in the file.
    pub stored: usize,
    /// Its colour space is an RGB one and stays; a gray one becomes
    /// DeviceRGB, since the browser encodes three components.
    rgb: bool,
}

/// A picture's new JPEG, for [`crate::rewrite_with`].
#[derive(Debug)]
pub struct Replacement {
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
        let list = find(&pdf, ppi);
        Ok(Self { file, pdf, list })
    }

    pub fn list(&self) -> &[Picture] {
        &self.list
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

    /// Closes the parsed document: the file, for [`crate::rewrite_with`],
    /// and the pictures, for [`Picture::replace`].
    pub fn into_parts(self) -> (Files, Vec<Picture>) {
        (self.file, self.list)
    }
}

impl Picture {
    /// The new JPEG, `width` × `height`, to take this picture's place.
    pub fn replace(
        &self,
        jpeg: Vec<u8>,
        width: u32,
        height: u32,
    ) -> (ObjectIdentifier, Replacement) {
        let new = Replacement {
            data: jpeg,
            width,
            height,
            keep_space: self.rgb,
        };
        (self.id, new)
    }
}

fn find(pdf: &Pdf, ppi: f32) -> Vec<Picture> {
    let mut walk = Walk {
        shown: HashMap::new(),
        work: MAX_WORK,
    };
    for page in pdf.pages().iter() {
        let content = page.page_stream().unwrap_or_default();
        walk.run(content, page.resources(), IDENTITY, 0);
    }
    let mut shown: Vec<(ObjectIdentifier, (f32, f32))> = walk.shown.into_iter().collect();
    shown.sort_unstable_by_key(|(id, _)| (id.obj_number, id.gen_number));
    shown
        .into_iter()
        .filter_map(|(id, size)| picture(pdf, id, size, ppi))
        .collect()
}

type Matrix = [f32; 6];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `m` then `n`.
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

/// The largest size, in points, each picture is drawn at.
struct Walk {
    shown: HashMap<ObjectIdentifier, (f32, f32)>,
    work: usize,
}

impl Walk {
    /// Only `q`, `Q`, `cm` and `Do` matter.
    fn run(&mut self, content: &[u8], resources: &Resources<'_>, base: Matrix, depth: u32) {
        let mut ctm = base;
        let mut saved = Vec::new();
        // The operands of the next operator: the last six numbers and the
        // last name, if nothing else came between.
        let mut numbers = [0f32; 6];
        let mut count = 0usize;
        let mut name: Option<&[u8]> = None;
        for token in Tokens(content) {
            if self.work == 0 {
                return;
            }
            self.work -= 1;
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
                // The unit square's sides, as drawn (8.9.5).
                let size = (ctm[0].hypot(ctm[1]), ctm[2].hypot(ctm[3]));
                let entry = self.shown.entry(stream.obj_id()).or_insert((0.0, 0.0));
                *entry = (entry.0.max(size.0), entry.1.max(size.1));
            }
            Some(b"Form") if depth < MAX_DEPTH && self.work >= FORM_WORK => {
                self.work -= FORM_WORK;
                let Ok(data) = stream.decoded() else {
                    return;
                };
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
}

/// The picture `id` shown at most `shown` points wide and high, if it is
/// worth re-encoding at `ppi`.
fn picture(pdf: &Pdf, id: ObjectIdentifier, shown: (f32, f32), ppi: f32) -> Option<Picture> {
    let stream = pdf.xref().get::<Stream<'_>>(id)?;
    let dict = stream.dict();
    let stored = stream.raw_data().len();
    if stored < MIN_BYTES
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
    let rgb = match components(dict.get::<Object<'_>>(b"ColorSpace")?)? {
        1 => false,
        3 => true,
        _ => return None,
    };
    let filters: Vec<Name<'_>> = match dict.get::<Object<'_>>(b"Filter") {
        Some(Object::Name(n)) => vec![n],
        Some(Object::Array(a)) => a.iter::<Name<'_>>().collect(),
        _ => Vec::new(),
    };
    let jpeg = matches!(filters.as_slice(), [f] if f.as_ref() == b"DCTDecode");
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
        target: (side(width), side(height)),
        source,
        stored,
        rgb,
    })
}

/// The number of components of a gray or RGB colour space, device,
/// calibrated or ICC-based; `None` for any other.
fn components(space: Object<'_>) -> Option<u8> {
    match space {
        Object::Name(n) => match n.as_ref() {
            b"DeviceGray" => Some(1),
            b"DeviceRGB" => Some(3),
            _ => None,
        },
        Object::Array(a) => array_components(&a),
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
    use crate::{rewrite_with, Files};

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
        let names: String = (0..pictures.len())
            .map(|i| format!("/I{i} {} 0 R ", i + 5))
            .collect();
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << {names}>> >> >>"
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
        found.list().iter().map(|p| p.target).collect()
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
    }

    #[test]
    fn reads_samples() {
        let files = doc("q 72 0 0 72 0 0 cm /I0 Do Q", &[gray(400, 200, "")]);
        let found = Pictures::find(files.clone(), 72.0).unwrap();
        let picture = found.list().first().unwrap();
        assert_eq!(picture.source, Source::Gray);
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
            &[gray(400, 400, "/SMask 6 0 R /Interpolate true"), mask],
        );
        let found = Pictures::find(files.clone(), 72.0).unwrap();
        let (files, list) = found.into_parts();
        let picture = list.into_iter().next().unwrap();
        // Three components, 20 × 10, as the browser encodes.
        let jpeg = crate::test_util::fixture("icc.jpg");
        let replaced = HashMap::from([picture.replace(jpeg.clone(), 20, 10)]);
        let out = rewrite_with(&files, &replaced).unwrap();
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
        assert_eq!(image.raw_data().as_ref(), jpeg.as_slice());
    }
}
