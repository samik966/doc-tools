//! PNG header parsing (ISO/IEC 15948). PNGs that PDF can draw directly have
//! their compressed IDAT data embedded as is: zlib with PNG row filters is
//! exactly `/FlateDecode` with predictor 15.

/// A PNG whose IDAT data can be embedded without decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Png<'a> {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub color: Color<'a>,
    /// The IDAT chunks' data, in order.
    pub idat: Vec<&'a [u8]>,
    /// The `iCCP` profile, still zlib-compressed (`/FlateDecode`).
    pub icc: Option<&'a [u8]>,
    /// EXIF orientation from an `eXIf` chunk, 1–8 (1 when absent or invalid).
    pub orientation: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Color<'a> {
    Gray,
    Rgb,
    /// RGB triplets.
    Palette(&'a [u8]),
}

impl Color<'_> {
    /// Samples per pixel in the data.
    pub fn samples(&self) -> u8 {
        if matches!(self, Self::Rgb) {
            3
        } else {
            1
        }
    }
}

/// One chunk at `pos`: its type, its data and where the next chunk starts.
fn chunk(data: &[u8], pos: usize) -> Option<(&[u8], &[u8], usize)> {
    let len = usize::try_from(u32::from_be_bytes(data.get(pos..pos + 4)?.try_into().ok()?)).ok()?;
    let kind = data.get(pos + 4..pos + 8)?;
    let body = data.get(pos + 8..pos.checked_add(8)?.checked_add(len)?)?;
    Some((kind, body, pos + 12 + len)) // length, type, data, CRC
}

/// Parse a PNG. `None` unless it can be embedded directly: not interlaced,
/// no alpha channel and no `tRNS` transparency.
///
/// Decoders draw files whose tail is damaged or missing (no `IEND`, a cut
/// last chunk), so once the IDAT chunks are complete, reading stops quietly
/// at the first chunk that can't be read.
pub fn parse(data: &[u8]) -> Option<Png<'_>> {
    if data.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut header, mut palette, mut idat) = (None, None, Vec::new());
    let (mut icc, mut orientation) = (None, 1);
    // IDAT chunks are consecutive (ISO 15948 §5.6): the image data is
    // complete once any other chunk follows them.
    let mut idat_done = false;
    let mut pos = 8;
    while pos < data.len() {
        let Some((kind, body, next)) = chunk(data, pos) else {
            // Only a cut IDAT chunk loses image data.
            let cut_idat = data.get(pos + 4..pos + 8) == Some(b"IDAT");
            if idat_done || (!idat.is_empty() && !cut_idat) {
                break;
            }
            return None;
        };
        pos = next;
        if kind == b"IDAT" {
            if idat_done {
                return None;
            }
            idat.push(body);
            continue;
        }
        idat_done = !idat.is_empty();
        match kind {
            b"IHDR" => {
                let width = u32::from_be_bytes(body.get(..4)?.try_into().ok()?);
                let height = u32::from_be_bytes(body.get(4..8)?.try_into().ok()?);
                let (depth, color) = (*body.get(8)?, *body.get(9)?);
                let (compression, filter, interlace) =
                    (*body.get(10)?, *body.get(11)?, *body.get(12)?);
                let valid_depth = match color {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    2 => matches!(depth, 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    _ => false, // 4 and 6 carry alpha
                };
                // Method 0 (zlib, adaptive filters) is what `/Predictor 15` reads.
                let methods = compression == 0 && filter == 0 && interlace == 0;
                if !valid_depth || !methods || width == 0 || height == 0 {
                    return None;
                }
                header = Some((width, height, depth, color));
            }
            b"PLTE" if body.len() % 3 == 0 && !body.is_empty() => palette = Some(body),
            b"tRNS" if idat.is_empty() => return None,
            b"iCCP" => {
                // Name, NUL, compression method 0, then the zlib stream.
                let name = body.iter().position(|&b| b == 0)?;
                if *body.get(name + 1)? == 0 {
                    icc = body.get(name + 2..).filter(|p| !p.is_empty());
                }
            }
            b"eXIf" => orientation = super::jpeg::exif_orientation(body).unwrap_or(1),
            b"IEND" => break,
            _ => {}
        }
    }
    let (width, height, bit_depth, color) = header?;
    let color = match color {
        0 => Color::Gray,
        2 => Color::Rgb,
        _ => {
            let palette = palette?;
            // At most 2^depth entries, and `/Indexed` allows 256.
            if palette.len() / 3 > (1 << bit_depth).min(256) {
                return None;
            }
            Color::Palette(palette)
        }
    };
    if idat.is_empty() {
        return None;
    }
    Some(Png {
        width,
        height,
        bit_depth,
        color,
        idat,
        icc,
        orientation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::fixture;

    #[test]
    fn reads_embeddable_pngs() {
        let data = fixture("rgb.png");
        let rgb = parse(&data).unwrap();
        assert_eq!(
            (rgb.width, rgb.height, rgb.bit_depth, rgb.color),
            (24, 16, 8, Color::Rgb)
        );
        let data = fixture("palette.png");
        let palette = parse(&data).unwrap();
        assert!(matches!(palette.color, Color::Palette(p) if p.len() % 3 == 0));
        let data = fixture("gray16.png");
        assert_eq!(parse(&data).unwrap().bit_depth, 16);
    }

    #[test]
    fn rejects_alpha_and_non_png() {
        assert_eq!(parse(&fixture("rgba.png")), None);
        assert_eq!(parse(&fixture("gray.jpg")), None);
        let data = fixture("rgb.png");
        assert_eq!(parse(&data[..20]), None);
    }

    /// A PNG with the given IHDR fields and chunks after IHDR (CRCs zeroed:
    /// the parser doesn't check them).
    fn build(color: u8, depth: u8, filter: u8, chunks: &[(&[u8], &[u8])]) -> Vec<u8> {
        let mut ihdr = [0, 0, 0, 4, 0, 0, 0, 4, depth, color, 0, filter, 0].to_vec();
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, body) in [(&b"IHDR"[..], &ihdr[..])]
            .into_iter()
            .chain(chunks.iter().copied())
        {
            out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(body);
            out.extend_from_slice(&[0; 4]);
        }
        ihdr.clear();
        out
    }

    #[test]
    fn checks_methods_and_palette_size() {
        let idat: (&[u8], &[u8]) = (b"IDAT", b"x");
        let iend: (&[u8], &[u8]) = (b"IEND", b"");
        assert!(parse(&build(2, 8, 0, &[idat, iend])).is_some());
        assert_eq!(parse(&build(2, 8, 1, &[idat, iend])), None); // filter method 1
        let plte = |n: usize| vec![0; 3 * n];
        let (p16, p17, p257) = (plte(16), plte(17), plte(257));
        assert!(parse(&build(3, 4, 0, &[(b"PLTE", &p16), idat, iend])).is_some());
        assert_eq!(parse(&build(3, 4, 0, &[(b"PLTE", &p17), idat, iend])), None);
        assert_eq!(
            parse(&build(3, 8, 0, &[(b"PLTE", &p257), idat, iend])),
            None
        );
    }

    #[test]
    fn tolerates_a_damaged_tail_only_after_the_data() {
        let idat: (&[u8], &[u8]) = (b"IDAT", b"xy");
        let text: (&[u8], &[u8]) = (b"tEXt", b"k\0v");
        let file = build(0, 8, 0, &[idat, idat, text]);
        assert_eq!(parse(&file).unwrap().idat.len(), 2); // no IEND
        assert!(parse(&file[..file.len() - 5]).is_some()); // tEXt cut short
        let file = build(0, 8, 0, &[idat, idat]);
        // An IDAT chunk cut short, and IDAT chunks that aren't consecutive.
        assert_eq!(parse(&file[..file.len() - 5]), None);
        assert_eq!(parse(&build(0, 8, 0, &[idat, text, idat])), None);
    }

    #[test]
    fn reads_icc_and_exif_orientation() {
        let data = fixture("icc-exif6.png");
        let png = parse(&data).unwrap();
        assert_eq!(png.orientation, 6);
        assert!(png.icc.is_some_and(|z| z.starts_with(&[0x78])));
    }
}
