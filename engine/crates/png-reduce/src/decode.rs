//! PNG decoding to 8-bit RGBA: every colour type, bit depth and Adam7
//! interlacing, with `tRNS` transparency. Colour chunks that describe the
//! samples (profile, gamma, primaries) are kept to be written back, since the
//! samples are not converted.

use crate::Error;

const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Ancillary chunks copied to the output: they describe the colours, and
/// stay true when the same colours are stored as a palette.
const CARRIED: [&[u8; 4]; 7] = [
    b"iCCP", b"sRGB", b"gAMA", b"cHRM", b"cICP", b"mDCV", b"cLLI",
];

pub struct Decoded {
    pub width: u32,
    pub height: u32,
    /// Straight (not premultiplied) RGBA, 4 bytes per pixel.
    pub rgba: Vec<u8>,
    /// The 8-bit samples hold the source exactly (no 16-bit precision lost).
    pub exact: bool,
    /// Chunks to write back before `PLTE` (colour) and after it (`pHYs`).
    pub colour: Vec<([u8; 4], Vec<u8>)>,
    pub phys: Option<Vec<u8>>,
}

struct Header {
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
    interlaced: bool,
}

impl Header {
    fn channels(&self) -> usize {
        match self.color {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }
    fn bits_per_pixel(&self) -> usize {
        self.channels() * self.depth as usize
    }
    /// Bytes in one row of `width` pixels, without the filter byte.
    fn row_bytes(&self, width: u32) -> usize {
        (width as usize * self.bits_per_pixel()).div_ceil(8)
    }
    /// Bytes between a pixel and the one before it, for the filters.
    fn filter_step(&self) -> usize {
        self.bits_per_pixel().div_ceil(8)
    }
}

/// A pass: first column and row, then the step between columns and rows.
type Pass = (u32, u32, u32, u32);

const ADAM7: [Pass; 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// Width and height of a pass, possibly zero.
fn pass_size(h: &Header, (x0, y0, dx, dy): Pass) -> (u32, u32) {
    (
        h.width.saturating_sub(x0).div_ceil(dx),
        h.height.saturating_sub(y0).div_ceil(dy),
    )
}

fn parse_header(body: &[u8]) -> Result<Header, Error> {
    let &[w0, w1, w2, w3, h0, h1, h2, h3, depth, color, compression, filter, interlace] = body
    else {
        return Err(Error::Unreadable);
    };
    let h = Header {
        width: u32::from_be_bytes([w0, w1, w2, w3]),
        height: u32::from_be_bytes([h0, h1, h2, h3]),
        depth,
        color,
        interlaced: interlace == 1,
    };
    let depth_ok = match color {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        _ => false,
    };
    if !depth_ok
        || compression != 0
        || filter != 0
        || interlace > 1
        || h.width == 0
        || h.height == 0
    {
        return Err(Error::Unreadable);
    }
    Ok(h)
}

/// Decode a PNG no larger than `max_pixels`. Animated PNGs, those with an
/// Exif orientation (some browsers turn the image by it) and those with an
/// unknown critical chunk are `Unsupported`: the caller keeps or draws them.
pub fn decode(data: &[u8], max_pixels: u64) -> Result<Decoded, Error> {
    if data.get(..8) != Some(&SIGNATURE[..]) {
        return Err(Error::Unreadable);
    }
    let mut pos = 8;
    let mut header = None;
    let mut palette: &[u8] = &[];
    let mut trns: &[u8] = &[];
    let mut idat: Vec<&[u8]> = Vec::new();
    let mut colour = Vec::new();
    let mut phys = None;
    // A file cut short after its image data still decodes, as in browsers.
    while let Some(&[l0, l1, l2, l3, k0, k1, k2, k3]) = data.get(pos..pos + 8) {
        let len = u32::from_be_bytes([l0, l1, l2, l3]) as usize;
        let kind = [k0, k1, k2, k3];
        let Some(body) = data.get(pos + 8..pos + 8 + len) else {
            break;
        };
        pos += 12 + len;
        if header.is_none() && &kind != b"IHDR" {
            return Err(Error::Unreadable);
        }
        // Ancillary chunks after the image data are ignored, as are repeats:
        // decoders take the first before IDAT.
        let early = idat.is_empty();
        match &kind {
            b"IHDR" => header = Some(parse_header(body)?),
            b"PLTE" if early && palette.is_empty() => palette = body,
            // For a palette image, only after PLTE.
            b"tRNS"
                if early
                    && trns.is_empty()
                    && !(palette.is_empty() && header.as_ref().is_some_and(|h| h.color == 3)) =>
            {
                trns = body;
            }
            b"PLTE" | b"tRNS" => {}
            b"IDAT" => idat.push(body),
            b"IEND" => break,
            b"acTL" | b"eXIf" => return Err(Error::Unsupported),
            b"pHYs" if early && phys.is_none() => phys = Some(body.to_vec()),
            k if early && CARRIED.contains(&k) && !colour.iter().any(|(c, _)| c == k) => {
                colour.push((kind, body.to_vec()));
            }
            // Unknown critical chunk (e.g. Apple's CgBI): the image may need it.
            [first, ..] if first.is_ascii_uppercase() => return Err(Error::Unsupported),
            _ => {}
        }
    }
    let h = header.ok_or(Error::Unreadable)?;
    if idat.is_empty() {
        return Err(Error::Unreadable);
    }
    if u64::from(h.width) * u64::from(h.height) > max_pixels {
        return Err(Error::TooLarge);
    }
    if h.color == 3 && (palette.is_empty() || palette.len() % 3 != 0) {
        return Err(Error::Unreadable);
    }
    // A grey colour profile can't describe palette colours.
    if matches!(h.color, 0 | 4) && colour.iter().any(|(k, _)| k == b"iCCP") {
        return Err(Error::Unsupported);
    }
    let passes: &[Pass] = if h.interlaced {
        &ADAM7
    } else {
        &[(0, 0, 1, 1)]
    };
    let expected: usize = passes
        .iter()
        .map(|&p| match pass_size(&h, p) {
            (0, _) | (_, 0) => 0,
            (w, ht) => ht as usize * (1 + h.row_bytes(w)),
        })
        .sum();
    let pixels = h.width as usize * h.height as usize;
    let rgba8 = h.color == 6 && h.depth == 8 && !h.interlaced;
    // Memory held at once: the inflated rows, the RGBA copy (unless the rows
    // are RGBA already) and the palette indices. Within the caller's budget
    // of 9 bytes a pixel, so 16-bit images get fewer pixels.
    let held = expected as u64 + if rgba8 { 0 } else { 4 * pixels as u64 } + pixels as u64;
    if held > max_pixels.saturating_mul(9) {
        return Err(Error::TooLarge);
    }
    // Inflated straight into its final buffer, across the IDAT chunks: no
    // joined copy of the compressed data, no buffer regrown.
    let mut raw = vec![0u8; expected];
    let written = inflate_chunks(&idat, &mut raw);
    drop(idat);
    if written != Some(expected) {
        return Err(Error::Unreadable);
    }
    let mut converted = if rgba8 {
        Vec::new()
    } else {
        vec![0u8; pixels * 4]
    };
    let mut exact = true;
    let mut start = 0;
    for &p in passes {
        let (w, ht) = pass_size(&h, p);
        if w == 0 || ht == 0 {
            continue;
        }
        let stride = 1 + h.row_bytes(w);
        let end = start + stride * ht as usize;
        let rows = raw.get_mut(start..end).ok_or(Error::Unreadable)?;
        unfilter(rows, stride, h.filter_step())?;
        if !rgba8 {
            let px = Pixels {
                h: &h,
                palette,
                trns,
            };
            exact &= px.scatter(rows, stride, w, p, &mut converted);
        }
        start = end;
    }
    let rgba = if rgba8 {
        // Already RGBA: drop each row's filter byte in place.
        let row = h.width as usize * 4;
        for y in 0..h.height as usize {
            let from = y * (row + 1) + 1;
            raw.copy_within(from..from + row, y * row);
        }
        raw.truncate(pixels * 4);
        raw
    } else {
        converted
    };
    Ok(Decoded {
        width: h.width,
        height: h.height,
        rgba,
        exact,
        colour,
        phys,
    })
}

/// Inflate a zlib stream split across `chunks` into `out`, returning the
/// bytes written. Data past what `out` holds is ignored, as browsers do.
fn inflate_chunks(chunks: &[&[u8]], out: &mut [u8]) -> Option<usize> {
    use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
    use miniz_oxide::inflate::TINFLStatus;
    let mut state = DecompressorOxide::new();
    let mut written = 0;
    for (i, chunk) in chunks.iter().enumerate() {
        let more = if i + 1 < chunks.len() {
            inflate_flags::TINFL_FLAG_HAS_MORE_INPUT
        } else {
            0
        };
        let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
            | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF
            | more;
        let (status, _, n) = decompress(&mut state, chunk, out, written, flags);
        written += n;
        match status {
            TINFLStatus::NeedsMoreInput if more != 0 => {}
            TINFLStatus::Done | TINFLStatus::HasMoreOutput => return Some(written),
            _ => return None,
        }
    }
    Some(written)
}

/// Undo the PNG row filters in place. `stride` counts the filter byte.
fn unfilter(rows: &mut [u8], stride: usize, step: usize) -> Result<(), Error> {
    // The row above the first is zeros.
    let mut prev = vec![0u8; stride - 1];
    let at = |row: &[u8], i: usize| row.get(i).copied().unwrap_or(0);
    for line in rows.chunks_exact_mut(stride) {
        let Some((&mut filter, row)) = line.split_first_mut() else {
            continue;
        };
        match filter {
            0 => {}
            1 => {
                for i in step..row.len() {
                    let left = at(row, i - step);
                    if let Some(v) = row.get_mut(i) {
                        *v = v.wrapping_add(left);
                    }
                }
            }
            2 => {
                for (v, &up) in row.iter_mut().zip(&prev) {
                    *v = v.wrapping_add(up);
                }
            }
            3 => {
                for i in 0..row.len() {
                    let left = if i >= step { at(row, i - step) } else { 0 };
                    let mean = ((u16::from(left) + u16::from(at(&prev, i))) / 2) as u8;
                    if let Some(v) = row.get_mut(i) {
                        *v = v.wrapping_add(mean);
                    }
                }
            }
            4 => {
                for i in 0..row.len() {
                    let (left, corner) = if i >= step {
                        (at(row, i - step), at(&prev, i - step))
                    } else {
                        (0, 0)
                    };
                    let predicted = paeth(left, at(&prev, i), corner);
                    if let Some(v) = row.get_mut(i) {
                        *v = v.wrapping_add(predicted);
                    }
                }
            }
            _ => return Err(Error::Unreadable),
        }
        prev.copy_from_slice(row);
    }
    Ok(())
}

pub(crate) fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

struct Pixels<'a> {
    h: &'a Header,
    palette: &'a [u8],
    trns: &'a [u8],
}

impl Pixels<'_> {
    /// Sample `i` of a row at the header's bit depth.
    fn sample(&self, row: &[u8], i: usize) -> u16 {
        let d = self.h.depth as usize;
        let byte = |at: usize| row.get(at).copied().unwrap_or(0);
        match d {
            16 => u16::from_be_bytes([byte(2 * i), byte(2 * i + 1)]),
            8 => u16::from(byte(i)),
            _ => {
                let bit = i * d;
                let shift = 8 - d - bit % 8;
                u16::from((byte(bit / 8) >> shift) & ((1u8 << d) - 1))
            }
        }
    }

    /// A sample scaled to 8 bits, and whether that kept it exactly.
    fn to8(&self, v: u16) -> (u8, bool) {
        match self.h.depth {
            16 => (
                ((u32::from(v) * 255 + 32767) / 65535) as u8,
                v >> 8 == v & 0xff,
            ),
            8 => (v as u8, true),
            d => ((u32::from(v) * 255 / ((1u32 << d) - 1)) as u8, true),
        }
    }

    /// The `i`th 16-bit value of `tRNS` (grey and RGB images).
    fn trns16(&self, i: usize) -> Option<u16> {
        match self.trns.get(2 * i..2 * i + 2) {
            Some(&[hi, lo]) => Some(u16::from_be_bytes([hi, lo])),
            _ => None,
        }
    }

    /// Write one pass's pixels into the full image. Returns whether every
    /// sample was kept exactly.
    fn scatter(&self, rows: &[u8], stride: usize, w: u32, pass: Pass, out: &mut [u8]) -> bool {
        if self.h.depth == 8 && self.h.color != 3 {
            self.scatter8(rows, stride, w, pass, out);
            return true;
        }
        let (x0, y0, dx, dy) = pass;
        let width = self.h.width as usize;
        let mut exact = true;
        for (y, line) in rows.chunks_exact(stride).enumerate() {
            let row = line.get(1..).unwrap_or_default();
            let oy = (y0 + y as u32 * dy) as usize;
            for x in 0..w as usize {
                let ox = (x0 + x as u32 * dx) as usize;
                let (px, e) = self.pixel(row, x);
                exact &= e;
                let at = (oy * width + ox) * 4;
                if let Some(dst) = out.get_mut(at..at + 4) {
                    dst.copy_from_slice(&px);
                }
            }
        }
        exact
    }

    /// Pixel `x` of a row as RGBA, and whether it was kept exactly.
    fn pixel(&self, row: &[u8], x: usize) -> ([u8; 4], bool) {
        let s = |i: usize| self.sample(row, i);
        match self.h.color {
            0 => {
                let v = s(x);
                let (g, e) = self.to8(v);
                let a = if self.trns16(0) == Some(v) { 0 } else { 255 };
                ([g, g, g, a], e)
            }
            2 => {
                let v = [s(3 * x), s(3 * x + 1), s(3 * x + 2)];
                let transparent =
                    (0..3).all(|c| self.trns16(c).is_some() && self.trns16(c) == v.get(c).copied());
                let [(r, er), (g, eg), (b, eb)] = v.map(|v| self.to8(v));
                ([r, g, b, if transparent { 0 } else { 255 }], er && eg && eb)
            }
            3 => {
                let i = s(x) as usize;
                // An index past the palette shows as black, as in browsers.
                let [r, g, b] = match self.palette.get(3 * i..3 * i + 3) {
                    Some(&[r, g, b]) => [r, g, b],
                    _ => [0; 3],
                };
                ([r, g, b, self.trns.get(i).copied().unwrap_or(255)], true)
            }
            4 => {
                let (g, e1) = self.to8(s(2 * x));
                let (a, e2) = self.to8(s(2 * x + 1));
                ([g, g, g, a], e1 && e2)
            }
            _ => {
                let [(r, er), (g, eg), (b, eb), (a, ea)] =
                    [0, 1, 2, 3].map(|c| self.to8(s(4 * x + c)));
                ([r, g, b, a], er && eg && eb && ea)
            }
        }
    }

    /// `scatter` for 8-bit grey, grey with alpha, RGB and RGBA.
    fn scatter8(&self, rows: &[u8], stride: usize, w: u32, (x0, y0, dx, dy): Pass, out: &mut [u8]) {
        let h = self.h;
        let n = h.channels();
        // tRNS holds 16-bit values: only one whose high byte is 0 can match.
        let key: Option<[u8; 3]> = match (h.color, self.trns) {
            (0, &[0, g, ..]) => Some([g, g, g]),
            (2, &[0, r, 0, g, 0, b, ..]) => Some([r, g, b]),
            _ => None,
        };
        for (y, line) in rows.chunks_exact(stride).enumerate() {
            let oy = (y0 + y as u32 * dy) as usize * h.width as usize;
            let row = line.get(1..).unwrap_or_default();
            for (x, s) in row.chunks_exact(n).take(w as usize).enumerate() {
                let at = (oy + (x0 + x as u32 * dx) as usize) * 4;
                let [r, g, b, a] = match *s {
                    [v] => [v, v, v, 255],
                    [v, a] => [v, v, v, a],
                    [r, g, b] => [r, g, b, 255],
                    [r, g, b, a] => [r, g, b, a],
                    _ => [0; 4],
                };
                let a = if key == Some([r, g, b]) { 0 } else { a };
                if let Some(dst) = out.get_mut(at..at + 4) {
                    dst.copy_from_slice(&[r, g, b, a]);
                }
            }
        }
    }
}
