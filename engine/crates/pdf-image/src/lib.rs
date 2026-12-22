//! Images as PDF image XObjects.
//!
//! JPEGs and PNGs that PDF can draw directly are embedded without
//! re-encoding, so there is no quality loss and the file stays small. Other
//! images are decoded by the caller and passed as zlib-compressed samples.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod jpeg;
mod png;

use pdf_writer::types::Predictor;
use pdf_writer::{Filter, Finish, Name, Pdf, Ref, Str};

/// One image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Image<'a> {
    /// A JPEG or PNG file, embedded as is. See [`can_embed`].
    Encoded(&'a [u8]),
    /// Decoded 8-bit RGB samples and optional 8-bit alpha, each already
    /// zlib-compressed (`/FlateDecode`), e.g. by the browser.
    Samples {
        width: u32,
        height: u32,
        rgb: &'a [u8],
        alpha: Option<&'a [u8]>,
    },
}

/// Pixel size and EXIF orientation of a written image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// 1–8 (CIPA DC-008); 1 is upright.
    pub orientation: u8,
}

/// Where images are written: a PDF and its object numbers.
pub trait Sink {
    /// Reserve an object number.
    fn alloc(&mut self) -> Ref;
    fn pdf(&mut self) -> &mut Pdf;
}

/// Whether an encoded image (the whole file) can be embedded as is. `false`
/// means: decode it, then pass [`Image::Samples`].
pub fn can_embed(data: &[u8]) -> bool {
    jpeg::parse(data).is_some() || png::parse(data).is_some()
}

/// Write `image` as the image XObject `id`, with the objects it needs
/// (ICC profile, soft mask). `None`, writing nothing, for an encoded image
/// that can't be embedded or samples with zero size.
pub fn write(out: &mut impl Sink, id: Ref, image: &Image<'_>) -> Option<Info> {
    match *image {
        Image::Encoded(data) => {
            if let Some(j) = jpeg::parse(data) {
                let (width, height) = (dim(j.width)?, dim(j.height)?);
                let n = i32::from(j.components);
                let icc = j
                    .icc_profile()
                    .filter(|p| icc_matches(p, j.components))
                    .map(|p| write_icc(out, &p, n, None));
                let mut x = out.pdf().image_xobject(id, data);
                x.filter(Filter::DctDecode);
                x.width(width).height(height).bits_per_component(8);
                let space = x.color_space();
                match (icc, j.components) {
                    (Some(icc), _) => space.icc_based(icc),
                    (None, 1) => space.device_gray(),
                    (None, 3) => space.device_rgb(),
                    (None, _) => space.device_cmyk(),
                }
                if j.components == 4 && j.adobe {
                    // Adobe writes CMYK JPEGs inverted.
                    x.decode([1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
                }
                return Some(Info {
                    width: j.width,
                    height: j.height,
                    orientation: j.orientation,
                });
            }
            let p = png::parse(data)?;
            let (width, height) = (dim(p.width)?, dim(p.height)?);
            let hival = match p.color {
                png::Color::Palette(lookup) => Some(i32::try_from(lookup.len() / 3).ok()? - 1),
                _ => None,
            };
            let n = if matches!(p.color, png::Color::Gray) {
                1
            } else {
                3
            };
            let icc = p
                .icc
                .map(|z| write_icc(out, z, n, Some(Filter::FlateDecode)));
            // Most files hold one IDAT chunk: used in place.
            let stream = match p.idat[..] {
                [one] => std::borrow::Cow::Borrowed(one),
                _ => std::borrow::Cow::Owned(p.idat.concat()),
            };
            let mut x = out.pdf().image_xobject(id, &stream);
            x.filter(Filter::FlateDecode);
            x.width(width).height(height);
            x.bits_per_component(i32::from(p.bit_depth));
            x.decode_parms()
                .predictor(Predictor::PngOptimum)
                .colors(i32::from(p.color.samples()))
                .bits_per_component(i32::from(p.bit_depth))
                .columns(width);
            match (p.color, icc, hival) {
                (png::Color::Palette(lookup), None, Some(hival)) => {
                    x.color_space().indexed(Name(b"DeviceRGB"), hival, lookup)
                }
                (png::Color::Palette(lookup), Some(icc), Some(hival)) => {
                    // [/Indexed [/ICCBased icc] hival lookup]
                    let mut space = x.insert(Name(b"ColorSpace")).array();
                    space.item(Name(b"Indexed"));
                    space.push().array().item(Name(b"ICCBased")).item(icc);
                    space.item(hival).item(Str(lookup));
                }
                (_, Some(icc), _) => x.color_space().icc_based(icc),
                (png::Color::Gray, None, _) => x.color_space().device_gray(),
                _ => x.color_space().device_rgb(),
            }
            x.finish();
            Some(Info {
                width: p.width,
                height: p.height,
                orientation: p.orientation,
            })
        }
        Image::Samples {
            width,
            height,
            rgb,
            alpha,
        } => {
            let (w, h) = (dim(width)?, dim(height)?);
            let mask = alpha.map(|alpha| {
                let mask = out.alloc();
                let mut x = out.pdf().image_xobject(mask, alpha);
                x.filter(Filter::FlateDecode);
                x.width(w).height(h).bits_per_component(8);
                x.color_space().device_gray();
                mask
            });
            let mut x = out.pdf().image_xobject(id, rgb);
            x.filter(Filter::FlateDecode);
            x.width(w).height(h).bits_per_component(8);
            x.color_space().device_rgb();
            if let Some(mask) = mask {
                x.s_mask(mask);
            }
            Some(Info {
                width,
                height,
                orientation: 1,
            })
        }
    }
}

/// Whether an ICC profile's header (ICC.1 §7.2.6) declares the colour
/// space of an image with `components` components.
fn icc_matches(profile: &[u8], components: u8) -> bool {
    let space: &[u8] = match components {
        1 => b"GRAY",
        3 => b"RGB ",
        _ => b"CMYK",
    };
    profile.len() >= 128 && profile.get(16..20) == Some(space)
}

/// Write an ICC profile stream with `n` components and the matching device
/// space as its alternate.
fn write_icc(out: &mut impl Sink, profile: &[u8], n: i32, filter: Option<Filter>) -> Ref {
    let id = out.alloc();
    let mut icc = out.pdf().icc_profile(id, profile);
    icc.n(n);
    icc.alternate_name(Name(match n {
        1 => b"DeviceGray".as_slice(),
        3 => b"DeviceRGB",
        _ => b"DeviceCMYK",
    }));
    if let Some(filter) = filter {
        icc.filter(filter);
    }
    id
}

/// An image side as a PDF integer; zero is invalid.
fn dim(n: u32) -> Option<i32> {
    i32::try_from(n).ok().filter(|&n| n > 0)
}

/// `cm` matrix that draws the unit-square image into the box at (x, y) of
/// size (w, h) as displayed, applying EXIF orientation `o` (CIPA DC-008).
pub fn orientation_matrix(o: u8, x: f32, y: f32, w: f32, h: f32) -> [f32; 6] {
    match o {
        2 => [-w, 0.0, 0.0, h, x + w, y],      // mirrored
        3 => [-w, 0.0, 0.0, -h, x + w, y + h], // 180°
        4 => [w, 0.0, 0.0, -h, x, y + h],      // mirrored vertically
        5 => [0.0, -h, -w, 0.0, x + w, y + h], // transposed
        6 => [0.0, -h, w, 0.0, x, y + h],      // 90° clockwise
        7 => [0.0, h, w, 0.0, x, y],           // transversed
        8 => [0.0, h, -w, 0.0, x + w, y],      // 90° counter-clockwise
        _ => [w, 0.0, 0.0, h, x, y],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Read `tests/fixtures/<name>` from the repo root.
    pub fn fixture(name: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
    }

    #[test]
    fn orientation_matrix_puts_the_top_left_pixel_in_the_right_corner() {
        // Image space: top-left pixel at (u, v) = (0, 1). Box (0, 0)-(2, 1).
        let corner = |o| {
            let [a, b, c, d, e, f] = orientation_matrix(o, 0.0, 0.0, 2.0, 1.0);
            (a * 0.0 + c * 1.0 + e, b * 0.0 + d * 1.0 + f)
        };
        let (tl, tr, bl, br) = ((0.0, 1.0), (2.0, 1.0), (0.0, 0.0), (2.0, 0.0));
        let expected = [tl, tr, br, bl, tl, tr, br, bl];
        for (o, want) in (1..=8).zip(expected) {
            assert_eq!(corner(o), want, "orientation {o}");
        }
    }

    #[test]
    fn can_embed_jpegs_and_opaque_pngs_only() {
        assert!(can_embed(&fixture("photo-exif6.jpg")));
        assert!(can_embed(&fixture("palette.png")));
        assert!(!can_embed(&fixture("rgba.png")));
        assert!(!can_embed(b"GIF89a"));
    }
}
