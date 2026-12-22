//! Pictures for the document (ISO 32000-1, 8.9): an image XObject as a
//! file Word shows. A JPEG (`DCTDecode`) is kept as it is; other samples in
//! gray, RGB, CMYK or an indexed space become a PNG (ISO/IEC 15948), with a
//! soft mask as its alpha. The PNG's data is stored, not compressed: the
//! package is deflated as a whole, so the samples are compressed once.

use hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use std::collections::HashMap;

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

/// Pictures met so far, shared by every page, by object: a picture drawn
/// on many pages is read once.
#[derive(Default)]
pub struct Images {
    /// Each picture read, or `None` where it can't be shown.
    pub list: Vec<Option<Media>>,
    keys: HashMap<ObjectIdentifier, usize>,
    spent: usize,
    /// Pictures left out: in a form Word can't show, or past the budget.
    pub left_out: usize,
}

impl Images {
    /// The picture's index, when it can be shown.
    pub fn index(&mut self, stream: &Stream) -> Option<usize> {
        let key = stream.obj_id();
        let at = match self.keys.get(&key) {
            Some(&at) => at,
            None => {
                let media = read(stream, MAX_MEDIA.saturating_sub(self.spent));
                match &media {
                    Some(m) => self.spent += m.data.len(),
                    None => self.left_out += 1,
                }
                self.list.push(media);
                self.keys.insert(key, self.list.len() - 1);
                self.list.len() - 1
            }
        };
        self.list.get(at)?.as_ref().map(|_| at)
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
    let k = 255 - u32::from(k);
    let f = |v: u8| ((255 - u32::from(v)) * k / 255) as u8;
    [f(c), f(m), f(y)]
}

/// The picture of `stream`, if it can be shown in at most `room` bytes.
fn read(stream: &Stream, room: usize) -> Option<Media> {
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
    if matches!(filters.as_slice(), ["DCTDecode" | "DCT"]) {
        let data = stream.raw_data().into_owned();
        if data.len() > room || data.get(..2) != Some(&[0xFF, 0xD8]) {
            return None;
        }
        return Some(Media {
            data,
            jpeg: true,
            width,
            height,
        });
    }
    let space = space(dict.get::<Object>(b"ColorSpace")?, 0)?;
    let bits = dict.get::<f32>(b"BitsPerComponent").unwrap_or(8.0) as u32;
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) || (matches!(space, Space::Indexed(_)) && bits == 16) {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let alpha = dict.get::<Stream>(b"SMask");
    // PNG: gray at any depth, RGB at 8 or 16, palettes up to 8; anything
    // else, or with a mask, as 8-bit samples.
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
    if (row + 1).checked_mul(h)? > room {
        return None;
    }
    let mut data = stream.decoded_data().ok()?.into_owned();
    let n = space.components();
    let packed = (w * n * bits as usize).div_ceil(8);
    data.resize(packed * h, 0);
    if inverted(dict, n) {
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
        let mask = alpha.as_ref().and_then(|m| soft_mask(m, w, h));
        if alpha.is_some() && mask.is_none() {
            return None;
        }
        expand(&data, w, h, &space, bits, mask.as_deref())
    };
    let palette = match (&space, kind) {
        (Space::Indexed(colors), 3) => Some(colors.as_slice()),
        _ => None,
    };
    Some(Media {
        data: png(width, height, depth as u8, kind, palette, &rows, row),
        jpeg: false,
        width,
        height,
    })
}

/// `Decode` reverses every component, as in `[1 0]` for gray.
fn inverted(dict: &Dict, n: usize) -> bool {
    let Some(d) = dict.get::<Array>(b"Decode") else {
        return false;
    };
    let v: Vec<f32> = d.iter::<f32>().collect();
    v.len() == 2 * n && v.chunks(2).all(|p| p == [1.0, 0.0])
}

/// The soft mask's values, one byte per pixel of a `w` × `h` picture:
/// a mask of another size is scaled to it.
fn soft_mask(mask: &Stream, w: usize, h: usize) -> Option<Vec<u8>> {
    let dict = mask.dict();
    let dim = |key: &[u8]| {
        let v = dict.get::<f32>(key)?;
        (1.0..=65_535.0).contains(&v).then_some(v as usize)
    };
    let (mw, mh) = (dim(b"Width")?, dim(b"Height")?);
    let bits = dict.get::<f32>(b"BitsPerComponent").unwrap_or(8.0) as u32;
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) || mw.checked_mul(mh)? > MAX_MEDIA {
        return None;
    }
    let mut data = mask.decoded_data().ok()?.into_owned();
    let row = (mw * bits as usize).div_ceil(8);
    data.resize(row * mh, 0);
    if inverted(dict, 1) {
        data.iter_mut().for_each(|b| *b = !*b);
    }
    let values = expand(&data, mw, mh, &Space::Gray, bits, None);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let my = y * mh / h;
        for x in 0..w {
            out.push(values.get(my * mw + x * mw / w).copied().unwrap_or(255));
        }
    }
    Some(out)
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
    let sample = |line: &[u8], i: usize| -> u32 {
        let bit = i * bits as usize;
        match bits {
            16 => line.get(bit / 8).map_or(0, |&b| u32::from(b) * 257),
            8 => line.get(i).map_or(0, |&b| u32::from(b)),
            _ => line.get(bit / 8).map_or(0, |&b| {
                (u32::from(b) >> (8 - bits as usize - bit % 8)) & max
            }),
        }
    };
    let scale = |v: u32| (v * 255 / if bits == 16 { 65_535 } else { max }) as u8;
    let out_n = if matches!(space, Space::Gray) { 1 } else { 3 } + usize::from(mask.is_some());
    let mut out = Vec::with_capacity(w * h * out_n);
    for y in 0..h {
        let line = data.get(y * row..(y + 1) * row).unwrap_or(&[]);
        for x in 0..w {
            let c = |k: usize| sample(line, x * n + k);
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
    let mut filtered = Vec::with_capacity((row + 1) * height as usize);
    for line in rows.chunks(row.max(1)).take(height as usize) {
        if depth >= 8 {
            filtered.push(1);
            filtered.extend(line.iter().enumerate().map(|(i, &b)| {
                b.wrapping_sub(
                    i.checked_sub(step)
                        .and_then(|j| line.get(j))
                        .copied()
                        .unwrap_or(0),
                )
            }));
        } else {
            filtered.push(0);
            filtered.extend_from_slice(line);
        }
    }
    let mut out = Vec::with_capacity(filtered.len() + filtered.len() / 65_535 * 5 + 1024);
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
    chunk(&mut out, b"IDAT", &stored(&filtered));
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

/// `data` as a zlib stream (RFC 1950) of stored DEFLATE blocks.
fn stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 65_535 * 5 + 11);
    out.extend([0x78, 0x01]);
    let mut blocks = data.chunks(65_535).peekable();
    if blocks.peek().is_none() {
        out.extend([1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(block) = blocks.next() {
        let len = block.len() as u16;
        out.push(u8::from(blocks.peek().is_none()));
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for part in data.chunks(5552) {
        for &byte in part {
            a += u32::from(byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    out.extend(((b << 16) | a).to_be_bytes());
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
