//! Pictures for the document (ISO 32000-1, 8.9): an image XObject as a
//! file Word shows. A JPEG (`DCTDecode`) is kept as it is; other samples in
//! gray, RGB, CMYK or an indexed space become a PNG (ISO/IEC 15948), with a
//! soft mask as its alpha. The PNG's data is stored, not compressed: the
//! package is deflated as a whole, so the samples are compressed once.

use hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use std::collections::{HashMap, HashSet};

/// A picture's file.
#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    pub data: Vec<u8>,
    pub jpeg: bool,
    pub width: u32,
    pub height: u32,
}

impl Media {
    pub fn extension(&self) -> &'static str {
        if self.jpeg {
            "jpeg"
        } else {
            "png"
        }
    }
}

/// Bytes of pictures a conversion keeps at most; pictures past it are
/// left out.
const MAX_MEDIA: usize = 192 << 20;

/// Bytes of image and mask data a conversion decodes at most: decoding
/// takes time and memory whether or not the picture is then shown.
const MAX_DECODED: usize = 512 << 20;

/// A mask's values at its own size: width, height, one byte a pixel.
type MaskValues = (usize, usize, Vec<u8>);

/// Pictures met so far, shared by every page, by object: a picture drawn
/// on many pages is read once, and only when the document keeps it.
#[derive(Default)]
pub struct Images<'a> {
    streams: Vec<Stream<'a>>,
    keys: HashMap<ObjectIdentifier, usize>,
    /// Each picture read, `None` where it can't be shown or isn't read.
    pub list: Vec<Option<Media>>,
    tried: Vec<bool>,
    /// Masks read, by object and whether a stencil: shared by pictures.
    masks: HashMap<(ObjectIdentifier, bool), Option<MaskValues>>,
    /// Masks left out for the budget: each picture using one is too.
    masks_over_budget: HashSet<(ObjectIdentifier, bool)>,
    /// Bytes of pictures and masks kept, and of data decoded.
    spent: usize,
    decoded: usize,
    /// Pictures left out in a form Word can't show or this reader doesn't read.
    pub left_out: usize,
    /// Pictures left out because the pictures kept, or the data decoded,
    /// reached their budget.
    pub over_budget: usize,
    /// The picture being read hit a budget.
    hit_budget: bool,
}

impl<'a> Images<'a> {
    /// The picture's index, without reading it yet.
    pub fn index(&mut self, stream: &Stream<'a>) -> usize {
        *self.keys.entry(stream.obj_id()).or_insert_with(|| {
            self.streams.push(stream.clone());
            self.list.push(None);
            self.tried.push(false);
            self.streams.len() - 1
        })
    }

    /// Read picture `at`, once; whether it can be shown.
    pub fn read(&mut self, at: usize) -> bool {
        if self.tried.get(at) == Some(&false) {
            if let Some(t) = self.tried.get_mut(at) {
                *t = true;
            }
            self.hit_budget = false;
            let media = self.streams.get(at).cloned().and_then(|s| self.picture(&s));
            match &media {
                Some(m) => self.spent += m.data.len(),
                None if self.hit_budget => self.over_budget += 1,
                None => self.left_out += 1,
            }
            if let Some(slot) = self.list.get_mut(at) {
                *slot = media;
            }
        }
        self.list.get(at).is_some_and(Option::is_some)
    }

    /// Bytes pictures may still take.
    fn room(&self) -> usize {
        MAX_MEDIA.saturating_sub(self.spent)
    }

    /// Whether `bytes` fit in the room left; notes it when they don't.
    fn fits(&mut self, bytes: usize) -> bool {
        let fits = bytes <= self.room();
        self.hit_budget |= !fits;
        fits
    }

    /// The stream's data, decoded, while the decoding budget lasts.
    /// Encoded data far larger than the `expected` samples is refused
    /// before decoding: no filter grows data much, so it would inflate
    /// into far more than the picture needs.
    fn decode(&mut self, stream: &Stream, expected: usize) -> Option<Vec<u8>> {
        let raw = stream.raw_data().len();
        if raw > expected.saturating_mul(4).saturating_add(4096) {
            return None;
        }
        if self.decoded >= MAX_DECODED {
            self.hit_budget = true;
            return None;
        }
        let data = stream.decoded_data().ok()?.into_owned();
        self.decoded += data.len();
        self.hit_budget |= self.decoded > MAX_DECODED;
        (self.decoded <= MAX_DECODED).then_some(data)
    }
}

/// A colour space a picture's samples can be read in.
#[derive(Debug, Clone, PartialEq)]
enum Space {
    Gray,
    Rgb,
    Cmyk,
    /// Colours of the palette, as RGB.
    Indexed(Vec<[u8; 3]>),
}

impl Space {
    fn components(&self) -> usize {
        match self {
            Space::Gray | Space::Indexed(_) => 1,
            Space::Rgb => 3,
            Space::Cmyk => 4,
        }
    }
}

fn space(object: Object, depth: u8) -> Option<Space> {
    match object {
        Object::Name(n) => match n.as_str() {
            "DeviceGray" | "G" | "CalGray" => Some(Space::Gray),
            "DeviceRGB" | "RGB" | "CalRGB" => Some(Space::Rgb),
            "DeviceCMYK" | "CMYK" => Some(Space::Cmyk),
            _ => None,
        },
        Object::Array(a) => array_space(&a, depth),
        _ => None,
    }
}

fn array_space(a: &Array, depth: u8) -> Option<Space> {
    let mut items = a.iter::<Object>();
    let family = match items.next()? {
        Object::Name(n) => n.as_str().to_owned(),
        _ => return None,
    };
    match family.as_str() {
        "CalGray" => Some(Space::Gray),
        "CalRGB" => Some(Space::Rgb),
        "ICCBased" => match items.next()? {
            Object::Stream(s) => match s.dict().get::<f32>(b"N")? as u32 {
                1 => Some(Space::Gray),
                3 => Some(Space::Rgb),
                4 => Some(Space::Cmyk),
                _ => None,
            },
            _ => None,
        },
        "Indexed" | "I" if depth == 0 => {
            let base = space(items.next()?, depth + 1)?;
            let high = (items.next().and_then(|o| match o {
                Object::Number(n) => Some(n.as_f32()),
                _ => None,
            })? as usize)
                .min(255);
            let table: Vec<u8> = match items.next()? {
                Object::String(s) => s.as_bytes().to_vec(),
                Object::Stream(s) => s.decoded_data().ok()?.to_vec(),
                _ => return None,
            };
            let n = base.components();
            let colors = (0..=high)
                .map(|i| {
                    let c = |k: usize| table.get(i * n + k).copied().unwrap_or(0);
                    match base {
                        Space::Gray => [c(0); 3],
                        Space::Cmyk => cmyk([c(0), c(1), c(2), c(3)]),
                        _ => [c(0), c(1), c(2)],
                    }
                })
                .collect();
            Some(Space::Indexed(colors))
        }
        _ => None,
    }
}

fn cmyk([c, m, y, k]: [u8; 4]) -> [u8; 3] {
    let f = |v: u8| f32::from(v) / 255.0;
    crate::text::cmyk(f(c), f(m), f(y), f(k))
}

/// What hides parts of a picture (8.9.6, 11.6.5.3).
enum Alpha<'s> {
    /// A soft mask, or a stencil mask (`/Mask` stream), whose 1 hides.
    Mask(Stream<'s>, bool),
    /// Colour key masking: the ranges of raw samples that hide a pixel.
    Key(Vec<u32>),
}

impl Images<'_> {
    /// The picture of `stream`, if it fits in the room left.
    fn picture(&mut self, stream: &Stream) -> Option<Media> {
        let dict = stream.dict();
        if dict.get::<bool>(b"ImageMask") == Some(true) {
            return None;
        }
        let dim = |key: &[u8]| {
            let v = dict.get::<f32>(key)?;
            (1.0..=65_535.0).contains(&v).then_some(v as u32)
        };
        let (width, height) = (dim(b"Width")?, dim(b"Height")?);
        let filters: Vec<String> = match dict.get::<Object>(b"Filter") {
            Some(Object::Name(n)) => vec![n.as_str().to_owned()],
            Some(Object::Array(a)) => a.iter::<Name>().map(|n| n.as_str().to_owned()).collect(),
            _ => Vec::new(),
        };
        let filters: Vec<&str> = filters
            .iter()
            .map(String::as_str)
            .filter(|f| *f != "Crypt")
            .collect();
        let space = dict.get::<Object>(b"ColorSpace").and_then(|o| space(o, 0));
        let bits = dict.get::<f32>(b"BitsPerComponent").unwrap_or(8.0) as u32;
        if matches!(filters.as_slice(), ["DCTDecode" | "DCT"]) {
            // Copied as it is: a soft mask is lost, and an inverting
            // `Decode` can't be applied but to CMYK, whose JPEGs are often
            // stored inverted.
            let n = space.as_ref().map_or(3, Space::components);
            if space != Some(Space::Cmyk) && inverted(dict, n, 1.0) {
                return None;
            }
            let data = stream.raw_data().into_owned();
            if data.get(..2) != Some(&[0xFF, 0xD8]) || !self.fits(data.len()) {
                return None;
            }
            return Some(Media {
                data,
                jpeg: true,
                width,
                height,
            });
        }
        let space = space?;
        let indexed = matches!(space, Space::Indexed(_));
        if !matches!(bits, 1 | 2 | 4 | 8 | 16) || (indexed && bits == 16) {
            return None;
        }
        let (w, h) = (width as usize, height as usize);
        let alpha = match (dict.get::<Stream>(b"SMask"), dict.get::<Object>(b"Mask")) {
            (Some(m), _) => Some(Alpha::Mask(m, false)),
            (None, Some(Object::Stream(m))) => Some(Alpha::Mask(m, true)),
            (None, Some(Object::Array(a))) => Some(Alpha::Key(
                a.iter::<f32>().map(|v| v.max(0.0) as u32).collect(),
            )),
            _ => None,
        };
        // PNG: gray at any depth, RGB at 8 or 16, palettes up to 8; anything
        // else, or with alpha, as 8-bit samples.
        let direct = alpha.is_none()
            && match space {
                Space::Gray | Space::Indexed(_) => true,
                Space::Rgb => bits >= 8,
                Space::Cmyk => false,
            };
        let channels = match (&space, direct) {
            (Space::Indexed(_), true) => 1,
            (s, true) => s.components(),
            (Space::Gray, false) => 1,
            _ => 3,
        } + usize::from(alpha.is_some());
        let depth = if direct { bits as usize } else { 8 };
        let row = (w * channels * depth).div_ceil(8);
        let n = space.components();
        let packed = (w * n * bits as usize).div_ceil(8);
        // The samples and the PNG both fit.
        // Past usize (wasm32) is past any budget.
        if !self.fits((row + 1).saturating_mul(h).max(packed.saturating_mul(h))) {
            return None;
        }
        let mut data = self.decode(stream, packed * h)?;
        data.resize(packed * h, 0);
        let mask = match &alpha {
            None => None,
            Some(Alpha::Mask(m, stencil)) => Some(self.mask(m, *stencil, w, h)?),
            Some(Alpha::Key(ranges)) => Some(key(&data, w, h, n, bits, ranges)),
        };
        let max = if indexed {
            ((1u32 << bits) - 1) as f32
        } else {
            1.0
        };
        if inverted(dict, n, max) {
            data.iter_mut().for_each(|b| *b = !*b);
        }
        let kind = match (&space, channels) {
            (Space::Indexed(_), 1) if direct => 3,
            (_, 1) => 0,
            (_, 2) => 4,
            (_, 3) => 2,
            _ => 6,
        };
        let rows = if direct {
            data
        } else {
            expand(&data, w, h, &space, bits, mask.as_deref())
        };
        // A palette holds no more colours than the depth can name.
        let palette = match (&space, kind) {
            (Space::Indexed(colors), 3) => colors.get(..colors.len().min(1 << depth)),
            _ => None,
        };
        Some(Media {
            data: png(width, height, depth as u8, kind, palette, &rows, row),
            jpeg: false,
            width,
            height,
        })
    }

    /// The mask's alpha, one byte per pixel of a `w` × `h` picture: a mask
    /// of another size is scaled to it. Read once per mask.
    fn mask(&mut self, mask: &Stream, stencil: bool, w: usize, h: usize) -> Option<Vec<u8>> {
        let key = (mask.obj_id(), stencil);
        if !self.masks.contains_key(&key) {
            let over = self.hit_budget;
            self.hit_budget = false;
            let values = self.mask_values(mask, stencil);
            if let Some((_, _, v)) = &values {
                self.spent += v.len();
            }
            if self.hit_budget {
                self.masks_over_budget.insert(key);
            }
            self.hit_budget |= over;
            self.masks.insert(key, values);
        } else if self.masks_over_budget.contains(&key) {
            self.hit_budget = true;
        }
        let (mw, mh, values) = self.masks.get(&key)?.as_ref()?;
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let my = y * mh / h;
            for x in 0..w {
                out.push(values.get(my * mw + x * mw / w).copied().unwrap_or(255));
            }
        }
        Some(out)
    }

    fn mask_values(&mut self, mask: &Stream, stencil: bool) -> Option<MaskValues> {
        let dict = mask.dict();
        let dim = |key: &[u8]| {
            let v = dict.get::<f32>(key)?;
            (1.0..=65_535.0).contains(&v).then_some(v as usize)
        };
        let (mw, mh) = (dim(b"Width")?, dim(b"Height")?);
        let bits = if stencil {
            1
        } else {
            dict.get::<f32>(b"BitsPerComponent").unwrap_or(8.0) as u32
        };
        if !matches!(bits, 1 | 2 | 4 | 8 | 16) || !self.fits(mw.checked_mul(mh)?) {
            return None;
        }
        let row = (mw * bits as usize).div_ceil(8);
        let mut data = self.decode(mask, row * mh)?;
        data.resize(row * mh, 0);
        // A stencil's 1 hides: as alpha, its samples are reversed.
        if inverted(dict, 1, 1.0) != stencil {
            data.iter_mut().for_each(|b| *b = !*b);
        }
        Some((mw, mh, expand(&data, mw, mh, &Space::Gray, bits, None)))
    }
}

/// `Decode` reverses every component: `[max 0]` each, `max` being 1, or
/// the highest index for a palette.
fn inverted(dict: &Dict, n: usize, max: f32) -> bool {
    let Some(d) = dict.get::<Array>(b"Decode") else {
        return false;
    };
    let v: Vec<f32> = d.iter::<f32>().collect();
    v.len() == 2 * n && v.chunks(2).all(|p| p == [max, 0.0])
}

/// Sample `i` of a row of `bits`-bit samples.
fn sample(line: &[u8], i: usize, bits: u32) -> u32 {
    let byte = |k: usize| line.get(k).map_or(0, |&b| u32::from(b));
    match bits {
        16 => (byte(2 * i) << 8) | byte(2 * i + 1),
        8 => byte(i),
        _ => {
            let bit = i * bits as usize;
            (byte(bit / 8) >> (8 - bits as usize - bit % 8)) & ((1 << bits) - 1)
        }
    }
}

/// Colour key masking: a pixel whose every raw sample lies in its range
/// is hidden (alpha 0).
fn key(data: &[u8], w: usize, h: usize, n: usize, bits: u32, ranges: &[u32]) -> Vec<u8> {
    let row = (w * n * bits as usize).div_ceil(8);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let line = data.get(y * row..(y + 1) * row).unwrap_or(&[]);
        for x in 0..w {
            let hidden = (0..n).all(|k| {
                let v = sample(line, x * n + k, bits);
                match (ranges.get(2 * k), ranges.get(2 * k + 1)) {
                    (Some(&lo), Some(&hi)) => (lo..=hi).contains(&v),
                    _ => false,
                }
            });
            out.push(if hidden { 0 } else { 255 });
        }
    }
    out
}

/// `bits`-bit samples of `space` as 8-bit gray or RGB, followed by the
/// alpha of `mask` when there is one. One byte per component, no padding.
fn expand(
    data: &[u8],
    w: usize,
    h: usize,
    space: &Space,
    bits: u32,
    mask: Option<&[u8]>,
) -> Vec<u8> {
    let n = space.components();
    let row = (w * n * bits as usize).div_ceil(8);
    let max = (1u32 << bits) - 1;
    let scale = |v: u32| (v * 255 / max) as u8;
    let out_n = if matches!(space, Space::Gray) { 1 } else { 3 } + usize::from(mask.is_some());
    let mut out = Vec::with_capacity(w * h * out_n);
    for y in 0..h {
        let line = data.get(y * row..(y + 1) * row).unwrap_or(&[]);
        for x in 0..w {
            let c = |k: usize| sample(line, x * n + k, bits);
            match space {
                Space::Gray => out.push(scale(c(0))),
                Space::Rgb => out.extend([scale(c(0)), scale(c(1)), scale(c(2))]),
                Space::Cmyk => out.extend(cmyk([0, 1, 2, 3].map(|k| scale(c(k))))),
                Space::Indexed(colors) => {
                    out.extend(colors.get(c(0) as usize).copied().unwrap_or([0; 3]));
                }
            }
            if let Some(mask) = mask {
                out.push(mask.get(y * w + x).copied().unwrap_or(255));
            }
        }
    }
    out
}

/// A PNG of `rows`, each `row` bytes: `kind` is the colour type, and
/// `palette` the colours of type 3. Rows of 8-bit samples or more are
/// written with the Sub filter, which suits the compression that follows.
/// The rows go straight into the stored blocks, with no copy between.
fn png(
    width: u32,
    height: u32,
    depth: u8,
    kind: u8,
    palette: Option<&[[u8; 3]]>,
    rows: &[u8],
    row: usize,
) -> Vec<u8> {
    let channels: usize = match kind {
        0 | 3 => 1,
        4 => 2,
        2 => 3,
        _ => 4,
    };
    let step = (channels * usize::from(depth)).div_ceil(8);
    let size = (row + 1) * height as usize;
    let mut out = Vec::with_capacity(size + size / 65_535 * 5 + 1024);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut header = Vec::with_capacity(13);
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([depth, kind, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    if let Some(colors) = palette {
        let flat: Vec<u8> = colors.iter().flatten().copied().collect();
        chunk(&mut out, b"PLTE", &flat);
    }
    let blocks = size.div_ceil(65_535).max(1);
    out.extend(((2 + 5 * blocks + size + 4) as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(b"IDAT");
    let mut z = Stored::new(&mut out, size);
    let mut line_out = Vec::with_capacity(row + 1);
    for line in rows.chunks(row.max(1)).take(height as usize) {
        line_out.clear();
        if depth >= 8 {
            line_out.push(1);
            line_out.extend(line.iter().enumerate().map(|(i, &b)| {
                b.wrapping_sub(
                    i.checked_sub(step)
                        .and_then(|j| line.get(j))
                        .copied()
                        .unwrap_or(0),
                )
            }));
        } else {
            line_out.push(0);
            line_out.extend_from_slice(line);
        }
        line_out.resize(row + 1, 0);
        z.push(&line_out);
    }
    z.finish();
    let crc = crc32(out.get(start..).unwrap_or(&[]));
    out.extend(crc.to_be_bytes());
    chunk(&mut out, b"IEND", &[]);
    out
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(out.get(start..).unwrap_or(&[]));
    out.extend(crc.to_be_bytes());
}

/// A zlib stream (RFC 1950) of stored DEFLATE blocks, written into `out`
/// as data comes, `left` bytes of it in all.
struct Stored<'o> {
    out: &'o mut Vec<u8>,
    left: usize,
    /// Bytes still to come in the open block.
    block: usize,
    adler: (u32, u32),
    /// Bytes summed since the sums were last reduced.
    since: usize,
}

impl<'o> Stored<'o> {
    fn new(out: &'o mut Vec<u8>, left: usize) -> Self {
        out.extend([0x78, 0x01]);
        if left == 0 {
            out.extend([1, 0, 0, 0xFF, 0xFF]);
        }
        Stored {
            out,
            left,
            block: 0,
            adler: (1, 0),
            since: 0,
        }
    }

    fn push(&mut self, mut data: &[u8]) {
        while !data.is_empty() && self.left > 0 {
            if self.block == 0 {
                self.block = self.left.min(65_535);
                let len = self.block as u16;
                self.out.push(u8::from(self.block == self.left));
                self.out.extend(len.to_le_bytes());
                self.out.extend((!len).to_le_bytes());
            }
            let (head, rest) = data.split_at(self.block.min(data.len()));
            self.out.extend_from_slice(head);
            let (a, b) = &mut self.adler;
            for &byte in head {
                *a += u32::from(byte);
                *b += *a;
                self.since += 1;
                if self.since == 5552 {
                    (*a, *b, self.since) = (*a % 65_521, *b % 65_521, 0);
                }
            }
            self.block -= head.len();
            self.left -= head.len();
            data = rest;
        }
    }

    fn finish(self) {
        let (a, b) = (self.adler.0 % 65_521, self.adler.1 % 65_521);
        self.out.extend(((b << 16) | a).to_be_bytes());
    }
}

/// `data` as a zlib stream of stored blocks.
#[cfg(test)]
fn stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut z = Stored::new(&mut out, data.len());
    z.push(data);
    z.finish();
    out
}

/// CRC-32 (ISO 3309), as PNG chunks carry. The table is built on each call
/// rather than stored: 1 KB less in the binary, for 2048 steps a chunk.
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, slot) in (0u32..).zip(table.iter_mut()) {
        *slot = (0..8).fold(n, |c, _| {
            if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            }
        });
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        let i = ((crc ^ u32::from(b)) & 0xFF) as usize;
        crc = table.get(i).copied().unwrap_or(0) ^ (crc >> 8);
    }
    !crc
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;

    #[test]
    fn notes_a_picture_past_the_budget() {
        let mut images = Images {
            spent: MAX_MEDIA - 10,
            ..Images::default()
        };
        assert!(images.fits(10));
        assert!(!images.hit_budget);
        assert!(!images.fits(11));
        assert!(images.hit_budget);
    }

    #[test]
    fn checksums_match_known_values() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        // zlib's Adler-32 of "Wikipedia" is 0x11E60398.
        let z = stored(b"Wikipedia");
        assert_eq!(z.get(z.len() - 4..), Some(&[0x11, 0xE6, 0x03, 0x98][..]));
        assert_eq!(z.get(..3), Some(&[0x78, 0x01, 0x01][..]));
    }

    #[test]
    fn writes_stored_blocks_of_at_most_65535_bytes() {
        let z = stored(&vec![7; 70_000]);
        // Header, two blocks with their five-byte headers, checksum.
        assert_eq!(z.len(), 2 + 5 + 65_535 + 5 + 4_465 + 4);
        assert_eq!(z.get(2), Some(&0));
        assert_eq!(z.get(2 + 5 + 65_535), Some(&1));
    }

    #[test]
    fn expands_samples_with_their_alpha() {
        // Two 1-bit gray pixels, 1 then 0; and a 4-bit palette of two.
        let gray = expand(&[0b1000_0000], 2, 1, &Space::Gray, 1, Some(&[10, 20]));
        assert_eq!(gray, [255, 10, 0, 20]);
        let palette = Space::Indexed(vec![[1, 2, 3], [4, 5, 6]]);
        assert_eq!(expand(&[0x10], 2, 1, &palette, 4, None), [4, 5, 6, 1, 2, 3]);
        assert_eq!(
            expand(&[0, 0, 0, 255], 1, 1, &Space::Cmyk, 8, None),
            [0, 0, 0]
        );
    }

    #[test]
    fn filters_rows_by_their_left_neighbour() {
        let p = png(2, 1, 8, 0, None, &[10, 30], 2);
        let idat = p.windows(4).position(|w| w == b"IDAT").unwrap();
        // Filter Sub, then 10 and 30 - 10, after the zlib and block headers.
        assert_eq!(p.get(idat + 4 + 7..idat + 4 + 10), Some(&[1, 10, 20][..]));
    }
}
