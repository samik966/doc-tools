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

/// Parse a PNG. `None` unless it can be embedded directly: not interlaced,
/// no alpha channel and no `tRNS` transparency. With `headers_only`, stop at
/// the first IDAT chunk header, which is enough to decide; `idat` is then empty data.
pub fn parse(data: &[u8], headers_only: bool) -> Option<Png<'_>> {
    if data.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut header, mut palette, mut idat) = (None, None, Vec::new());
    let mut pos = 8;
    loop {
        let len =
            usize::try_from(u32::from_be_bytes(data.get(pos..pos + 4)?.try_into().ok()?)).ok()?;
        let kind = data.get(pos + 4..pos + 8)?;
        if headers_only && kind == b"IDAT" {
            // Everything that decides embeddability comes before the data.
            idat.push(&[][..]);
            break;
        }
        let body = data.get(pos + 8..pos + 8 + len)?;
        pos += 12 + len; // length, type, data, CRC
        match kind {
            b"IHDR" => {
                let width = u32::from_be_bytes(body.get(..4)?.try_into().ok()?);
                let height = u32::from_be_bytes(body.get(4..8)?.try_into().ok()?);
                let (depth, color, interlace) = (*body.get(8)?, *body.get(9)?, *body.get(12)?);
                let valid_depth = match color {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    2 => matches!(depth, 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    _ => false, // 4 and 6 carry alpha
                };
                if !valid_depth || interlace != 0 || width == 0 || height == 0 {
                    return None;
                }
                header = Some((width, height, depth, color));
            }
            b"PLTE" if len % 3 == 0 && len > 0 => palette = Some(body),
            b"tRNS" => return None,
            b"IDAT" => idat.push(body),
            b"IEND" => break,
            _ => {}
        }
    }
    let (width, height, bit_depth, color) = header?;
    let color = match color {
        0 => Color::Gray,
        2 => Color::Rgb,
        _ => Color::Palette(palette?),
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::fixture;

    #[test]
    fn reads_embeddable_pngs() {
        let data = fixture("rgb.png");
        let rgb = parse(&data, false).unwrap();
        assert_eq!(
            (rgb.width, rgb.height, rgb.bit_depth, rgb.color),
            (24, 16, 8, Color::Rgb)
        );
        let data = fixture("palette.png");
        let palette = parse(&data, false).unwrap();
        assert!(matches!(palette.color, Color::Palette(p) if p.len() % 3 == 0));
        let data = fixture("gray16.png");
        assert_eq!(parse(&data, false).unwrap().bit_depth, 16);
    }

    #[test]
    fn rejects_alpha_and_non_png() {
        assert_eq!(parse(&fixture("rgba.png"), false), None);
        assert_eq!(parse(&fixture("gray.jpg"), false), None);
        let data = fixture("rgb.png");
        assert_eq!(parse(&data[..20], false), None);
    }
}
