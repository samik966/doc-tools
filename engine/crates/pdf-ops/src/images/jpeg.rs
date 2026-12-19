//! JPEG header parsing (ITU-T T.81 markers, JFIF/EXIF/Adobe APP segments).
//! The compressed data is embedded as is with `/DCTDecode`.

/// What a PDF image dictionary needs to know about a JPEG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Jpeg {
    pub width: u32,
    pub height: u32,
    /// 1 (gray), 3 (RGB/YCbCr) or 4 (CMYK/YCCK).
    pub components: u8,
    /// An Adobe APP14 marker: CMYK data is then stored inverted.
    pub adobe: bool,
    /// EXIF orientation, 1–8 (1 when absent or invalid).
    pub orientation: u8,
}

/// Parse the headers up to the first scan. `None` if `data` isn't a JPEG
/// that `/DCTDecode` can carry: baseline or progressive, 8-bit, 1/3/4 components.
pub fn parse(data: &[u8]) -> Option<Jpeg> {
    if data.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let (mut adobe, mut orientation, mut frame) = (false, 1, None);
    let mut pos = 2;
    loop {
        // Markers may be preceded by any number of 0xFF fill bytes.
        while *data.get(pos)? == 0xFF && *data.get(pos + 1)? == 0xFF {
            pos += 1;
        }
        if *data.get(pos)? != 0xFF {
            return None;
        }
        let marker = *data.get(pos + 1)?;
        pos += 2;
        if matches!(marker, 0x01 | 0xD0..=0xD7) {
            continue; // no length field
        }
        let len = usize::from(u16::from_be_bytes([*data.get(pos)?, *data.get(pos + 1)?]));
        let body = data.get(pos + 2..pos + len)?;
        match marker {
            0xE1 if body.starts_with(b"Exif\0\0") => {
                orientation = exif_orientation(body.get(6..)?).unwrap_or(1);
            }
            0xEE if body.starts_with(b"Adobe") => adobe = true,
            // Start of frame (all but DHT, JPG and DAC, which share the range).
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                let precision = *body.first()?;
                let height = u16::from_be_bytes([*body.get(1)?, *body.get(2)?]);
                let width = u16::from_be_bytes([*body.get(3)?, *body.get(4)?]);
                let components = *body.get(5)?;
                // Lossless, hierarchical and arithmetic-coded JPEGs aren't
                // widely readable; height 0 (DNL) can't be known from headers.
                let supported = matches!(marker, 0xC0..=0xC2);
                if !supported || precision != 8 || height == 0 || width == 0 {
                    return None;
                }
                if !matches!(components, 1 | 3 | 4) {
                    return None;
                }
                frame = Some((u32::from(width), u32::from(height), components));
            }
            0xDA => break, // start of scan: headers are over
            _ => {}
        }
        pos += len;
    }
    let (width, height, components) = frame?;
    Some(Jpeg {
        width,
        height,
        components,
        adobe,
        orientation,
    })
}

/// Orientation tag (0x0112) from IFD0 of an EXIF TIFF structure.
fn exif_orientation(tiff: &[u8]) -> Option<u8> {
    let big = match tiff.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let u16_at = |at: usize| {
        let b = [*tiff.get(at)?, *tiff.get(at + 1)?];
        Some(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |at: usize| {
        let b = [
            *tiff.get(at)?,
            *tiff.get(at + 1)?,
            *tiff.get(at + 2)?,
            *tiff.get(at + 3)?,
        ];
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let ifd = usize::try_from(u32_at(4)?).ok()?;
    for i in 0..usize::from(u16_at(ifd)?) {
        let entry = ifd + 2 + 12 * i;
        if u16_at(entry)? == 0x0112 {
            let value = u16_at(entry + 8)?;
            return u8::try_from(value).ok().filter(|v| (1..=8).contains(v));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::fixture;

    #[test]
    fn reads_frame_exif_and_adobe() {
        let photo = parse(&fixture("photo-exif6.jpg")).unwrap();
        assert_eq!((photo.width, photo.height, photo.components), (40, 20, 3));
        assert_eq!(photo.orientation, 6);
        assert!(!photo.adobe);

        let cmyk = parse(&fixture("cmyk.jpg")).unwrap();
        assert_eq!(
            (cmyk.components, cmyk.adobe, cmyk.orientation),
            (4, true, 1)
        );
        assert_eq!(parse(&fixture("gray.jpg")).unwrap().components, 1);
    }

    #[test]
    fn rejects_non_jpeg_and_truncated_data() {
        assert_eq!(parse(&fixture("rgb.png")), None);
        let photo = fixture("photo-exif6.jpg");
        assert_eq!(parse(&photo[..40]), None);
        assert_eq!(parse(&[]), None);
    }
}
