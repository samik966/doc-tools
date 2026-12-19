//! Images → PDF: one page per image.
//!
//! JPEGs and PNGs that PDF can draw directly are embedded without
//! re-encoding, so there is no quality loss and the file stays small. Other
//! images are decoded by the caller and passed as zlib-compressed samples.

mod jpeg;
mod png;

use crate::{Error, Output};
use pdf_writer::types::Predictor;
use pdf_writer::{Content, Filter, Finish, Name, Rect, Ref, Str};

/// One input image.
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

/// Page size and margin, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Paper size, portrait (width ≤ height). Each page is turned to match
    /// its image's orientation. `None`: each page fits its image.
    pub paper: Option<(f32, f32)>,
    pub margin: f32,
}

/// Points per pixel when a page takes the image's own size (96 dpi).
const PT_PER_PX: f32 = 0.75;
/// PDF page side limits (ISO 32000-1 Annex C).
const MIN_SIDE: f32 = 3.0;
const MAX_SIDE: f32 = 14_400.0;

/// Whether an encoded image (the whole file) can be embedded as is. `false`
/// means: decode it, then pass [`Image::Samples`].
pub fn can_embed(data: &[u8]) -> bool {
    jpeg::parse(data).is_some() || png::parse(data).is_some()
}

/// Build a PDF with one page per image, in order, each image centred and
/// scaled to fit inside the margins without distortion.
///
/// Errors: [`Error::NoInput`] for no images, [`Error::InvalidImage`] for an
/// encoded image that can't be embedded or samples with zero size.
pub fn images_to_pdf(images: &[Image<'_>], layout: Layout) -> Result<Vec<u8>, Error> {
    if images.is_empty() {
        return Err(Error::NoInput);
    }
    let mut out = Output::new();
    for (index, image) in images.iter().enumerate() {
        let xobject = out.alloc();
        let placed = write_image(&mut out, xobject, image).ok_or(Error::InvalidImage { index })?;
        write_page(&mut out, xobject, placed, layout);
    }
    Ok(out.finish())
}

/// How an image travels across the wasm boundary, for [`images_from_flat`].
pub mod kind {
    /// A JPEG or PNG file: one data segment.
    pub const ENCODED: u8 = 0;
    /// Compressed RGB samples: one segment.
    pub const SAMPLES: u8 = 1;
    /// Compressed RGB samples, then compressed alpha: two segments.
    pub const SAMPLES_WITH_ALPHA: u8 = 2;
}

/// Rebuild images sent as one buffer: `lengths` splits `data` into segments,
/// `kinds` says how many segments each image takes (see [`kind`]), and
/// `sizes` holds a width and height per image (ignored for encoded ones).
///
/// Errors: [`Error::BadRequest`] when the arrays don't fit together.
pub fn images_from_flat<'a>(
    data: &'a [u8],
    lengths: &[u32],
    kinds: &[u8],
    sizes: &[u32],
) -> Result<Vec<Image<'a>>, Error> {
    let mut segments = Vec::with_capacity(lengths.len());
    let mut rest = data;
    for &len in lengths {
        let (segment, tail) = rest
            .split_at_checked(len as usize)
            .ok_or(Error::BadRequest)?;
        segments.push(segment);
        rest = tail;
    }
    if !rest.is_empty() || sizes.len() != 2 * kinds.len() {
        return Err(Error::BadRequest);
    }
    let mut segments = segments.into_iter();
    let mut next = || segments.next().ok_or(Error::BadRequest);
    let images = kinds
        .iter()
        .zip(sizes.chunks_exact(2))
        .map(|(&k, size)| {
            let (width, height) = match size {
                [w, h] => (*w, *h),
                _ => (0, 0),
            };
            Ok(match k {
                kind::ENCODED => Image::Encoded(next()?),
                kind::SAMPLES => Image::Samples {
                    width,
                    height,
                    rgb: next()?,
                    alpha: None,
                },
                kind::SAMPLES_WITH_ALPHA => Image::Samples {
                    width,
                    height,
                    rgb: next()?,
                    alpha: Some(next()?),
                },
                _ => return Err(Error::BadRequest),
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    if next().is_ok() {
        return Err(Error::BadRequest);
    }
    Ok(images)
}

/// Pixel size and EXIF orientation of a written image.
#[derive(Debug, Clone, Copy)]
struct Placed {
    width: u32,
    height: u32,
    orientation: u8,
}

fn write_image(out: &mut Output, id: Ref, image: &Image<'_>) -> Option<Placed> {
    match *image {
        Image::Encoded(data) => {
            if let Some(j) = jpeg::parse(data) {
                let n = i32::from(j.components);
                let icc = j
                    .icc_profile()
                    .filter(|p| icc_matches(p, j.components))
                    .map(|p| write_icc(out, &p, n, None));
                let mut x = out.writer().image_xobject(id, data);
                x.filter(Filter::DctDecode);
                x.width(dim(j.width)?)
                    .height(dim(j.height)?)
                    .bits_per_component(8);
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
                return Some(Placed {
                    width: j.width,
                    height: j.height,
                    orientation: j.orientation,
                });
            }
            let p = png::parse(data)?;
            let n = if matches!(p.color, png::Color::Gray) {
                1
            } else {
                3
            };
            let icc = p
                .icc
                .map(|z| write_icc(out, z, n, Some(Filter::FlateDecode)));
            let stream: Vec<u8> = p.idat.concat();
            let mut x = out.writer().image_xobject(id, &stream);
            x.filter(Filter::FlateDecode);
            x.width(dim(p.width)?).height(dim(p.height)?);
            x.bits_per_component(i32::from(p.bit_depth));
            x.decode_parms()
                .predictor(Predictor::PngOptimum)
                .colors(i32::from(p.color.samples()))
                .bits_per_component(i32::from(p.bit_depth))
                .columns(dim(p.width)?);
            match (p.color, icc) {
                (png::Color::Palette(lookup), icc) => {
                    let hival = i32::try_from(lookup.len() / 3).ok()? - 1;
                    match icc {
                        None => x.color_space().indexed(Name(b"DeviceRGB"), hival, lookup),
                        Some(icc) => {
                            // [/Indexed [/ICCBased icc] hival lookup]
                            let mut space = x.insert(Name(b"ColorSpace")).array();
                            space.item(Name(b"Indexed"));
                            space.push().array().item(Name(b"ICCBased")).item(icc);
                            space.item(hival).item(Str(lookup));
                        }
                    }
                }
                (_, Some(icc)) => x.color_space().icc_based(icc),
                (png::Color::Gray, None) => x.color_space().device_gray(),
                (png::Color::Rgb, None) => x.color_space().device_rgb(),
            }
            x.finish();
            Some(Placed {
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
                let mut x = out.writer().image_xobject(mask, alpha);
                x.filter(Filter::FlateDecode);
                x.width(w).height(h).bits_per_component(8);
                x.color_space().device_gray();
                mask
            });
            let mut x = out.writer().image_xobject(id, rgb);
            x.filter(Filter::FlateDecode);
            x.width(w).height(h).bits_per_component(8);
            x.color_space().device_rgb();
            if let Some(mask) = mask {
                x.s_mask(mask);
            }
            Some(Placed {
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
fn write_icc(out: &mut Output, profile: &[u8], n: i32, filter: Option<Filter>) -> Ref {
    let id = out.alloc();
    let mut icc = out.writer().icc_profile(id, profile);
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

fn write_page(out: &mut Output, xobject: Ref, image: Placed, layout: Layout) {
    // Size as displayed: orientations 5–8 swap width and height.
    let (w, h) = (image.width as f32, image.height as f32);
    let (dw, dh) = if image.orientation >= 5 {
        (h, w)
    } else {
        (w, h)
    };
    let m = layout.margin.max(0.0);
    let (pw, ph) = match layout.paper {
        None => (dw * PT_PER_PX + 2.0 * m, dh * PT_PER_PX + 2.0 * m),
        Some((a, b)) => {
            let (short, long) = (a.min(b), a.max(b));
            if dw > dh {
                (long, short)
            } else {
                (short, long)
            }
        }
    };
    let (pw, ph) = (pw.clamp(MIN_SIDE, MAX_SIDE), ph.clamp(MIN_SIDE, MAX_SIDE));
    let scale = ((pw - 2.0 * m) / dw).min((ph - 2.0 * m) / dh).max(0.0);
    let (iw, ih) = (dw * scale, dh * scale);
    let (x, y) = ((pw - iw) / 2.0, (ph - ih) / 2.0);

    let mut content = Content::new();
    content.save_state();
    content.transform(orientation_matrix(image.orientation, x, y, iw, ih));
    content.x_object(Name(b"Im0"));
    content.restore_state();
    let content = content.finish();

    let (page, contents) = (out.alloc(), out.alloc());
    let parent = out.page_tree();
    let pdf = out.writer();
    pdf.stream(contents, &content);
    let mut p = pdf.page(page);
    p.parent(parent)
        .media_box(Rect::new(0.0, 0.0, pw, ph))
        .contents(contents);
    p.resources().x_objects().pair(Name(b"Im0"), xobject);
    p.finish();
    out.push_page(page);
}

/// `cm` matrix that draws the unit-square image into the box at (x, y) of
/// size (w, h) as displayed, applying EXIF orientation `o` (CIPA DC-008).
fn orientation_matrix(o: u8, x: f32, y: f32, w: f32, h: f32) -> [f32; 6] {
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
    use crate::test_util::{fixture, page_count, qpdf_check};
    use hayro_syntax::object::{Dict, Rect as SrcRect, Stream};

    const FIT: Layout = Layout {
        paper: None,
        margin: 0.0,
    };
    const A4: Layout = Layout {
        paper: Some((595.28, 841.89)),
        margin: 36.0,
    };

    /// A zlib stream holding `data` in one stored (uncompressed) deflate block.
    fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let len = u16::try_from(data.len()).unwrap();
        let mut out = vec![0x78, 0x01, 0x01];
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(data);
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        out.extend_from_slice(&((b << 16) | a).to_be_bytes());
        out
    }

    fn media_box(pdf: &[u8], page: usize) -> (f64, f64) {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let b: SrcRect = doc.pages().get(page).unwrap().media_box();
        (b.width(), b.height())
    }

    fn image_dict(pdf: &[u8], page: usize, f: impl FnOnce(&Dict<'_>)) {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let p = doc.pages().get(page).unwrap();
        let stream = p.resources().x_objects.get::<Stream<'_>>(b"Im0").unwrap();
        f(stream.dict());
    }

    #[test]
    fn embeds_every_fixture_as_a_page() {
        let names = [
            "photo-exif6.jpg",
            "gray.jpg",
            "cmyk.jpg",
            "rgb.png",
            "palette.png",
            "gray16.png",
        ];
        let files: Vec<Vec<u8>> = names.iter().map(|n| fixture(n)).collect();
        let images: Vec<Image<'_>> = files.iter().map(|f| Image::Encoded(f)).collect();
        for layout in [FIT, A4] {
            let pdf = images_to_pdf(&images, layout).unwrap();
            qpdf_check(&pdf);
            assert_eq!(page_count(&pdf), names.len());
        }
    }

    #[test]
    fn jpeg_and_png_data_are_not_reencoded() {
        let jpeg = fixture("gray.jpg");
        let pdf = images_to_pdf(&[Image::Encoded(&jpeg)], FIT).unwrap();
        assert!(pdf.windows(jpeg.len()).any(|w| w == jpeg.as_slice()));
        image_dict(&pdf, 0, |d| {
            assert!(d
                .get::<hayro_syntax::object::Name<'_>>(b"Filter")
                .is_some_and(|n| n.as_ref() == b"DCTDecode"))
        });

        let png = fixture("palette.png");
        let pdf = images_to_pdf(&[Image::Encoded(&png)], FIT).unwrap();
        image_dict(&pdf, 0, |d| {
            let parms = d.get::<Dict<'_>>(b"DecodeParms").unwrap();
            assert_eq!(parms.get::<i32>(b"Predictor"), Some(15));
            assert_eq!(parms.get::<i32>(b"Columns"), Some(24));
            assert!(d
                .get::<hayro_syntax::object::Array<'_>>(b"ColorSpace")
                .is_some()); // Indexed
        });
    }

    #[test]
    fn adobe_cmyk_is_inverted() {
        let cmyk = fixture("cmyk.jpg");
        let pdf = images_to_pdf(&[Image::Encoded(&cmyk)], FIT).unwrap();
        image_dict(&pdf, 0, |d| {
            let decode: Vec<f32> = d
                .get::<hayro_syntax::object::Array<'_>>(b"Decode")
                .unwrap()
                .iter::<f32>()
                .collect();
            assert_eq!(decode, [1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
        });
    }

    #[test]
    fn page_follows_image_orientation() {
        // 40×20 stored, EXIF 6: displayed 20×40, portrait.
        let photo = fixture("photo-exif6.jpg");
        let pdf = images_to_pdf(&[Image::Encoded(&photo)], FIT).unwrap();
        assert_eq!(media_box(&pdf, 0), (15.0, 30.0));
        let pdf = images_to_pdf(&[Image::Encoded(&photo)], A4).unwrap();
        let (w, h) = media_box(&pdf, 0);
        assert!(w < h);
        // A wide image turns the paper to landscape.
        let wide = fixture("rgb.png");
        let (w, h) = media_box(&images_to_pdf(&[Image::Encoded(&wide)], A4).unwrap(), 0);
        assert!((w - 841.89).abs() < 0.01 && (h - 595.28).abs() < 0.01);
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
    fn samples_with_alpha_get_a_soft_mask() {
        let rgb = zlib_stored(&[255, 0, 0, 0, 0, 255]);
        let alpha = zlib_stored(&[255, 128]);
        let image = Image::Samples {
            width: 2,
            height: 1,
            rgb: &rgb,
            alpha: Some(&alpha),
        };
        let pdf = images_to_pdf(&[image], FIT).unwrap();
        qpdf_check(&pdf);
        image_dict(&pdf, 0, |d| assert!(d.contains_key(b"SMask")));
    }

    #[test]
    fn reports_bad_input() {
        assert_eq!(images_to_pdf(&[], FIT), Err(Error::NoInput));
        let rgba = fixture("rgba.png");
        let ok = fixture("rgb.png");
        assert_eq!(
            images_to_pdf(&[Image::Encoded(&ok), Image::Encoded(&rgba)], FIT),
            Err(Error::InvalidImage { index: 1 })
        );
        let empty = Image::Samples {
            width: 0,
            height: 1,
            rgb: &[],
            alpha: None,
        };
        assert_eq!(
            images_to_pdf(&[empty], FIT),
            Err(Error::InvalidImage { index: 0 })
        );
    }

    #[test]
    fn images_from_flat_checks_its_arrays() {
        let data = b"JJJRRAA";
        let images = images_from_flat(
            data,
            &[3, 2, 2],
            &[kind::ENCODED, kind::SAMPLES_WITH_ALPHA],
            &[0, 0, 4, 5],
        )
        .unwrap();
        assert_eq!(
            images,
            [
                Image::Encoded(b"JJJ"),
                Image::Samples {
                    width: 4,
                    height: 5,
                    rgb: b"RR",
                    alpha: Some(b"AA")
                }
            ]
        );
        let bad = Err(Error::BadRequest);
        assert_eq!(
            images_from_flat(data, &[3, 2], &[kind::ENCODED], &[0, 0]),
            bad
        ); // bytes left over
        assert_eq!(
            images_from_flat(
                data,
                &[3, 2, 2],
                &[kind::ENCODED, kind::SAMPLES],
                &[0, 0, 1, 1]
            ),
            bad
        ); // segment left
        assert_eq!(
            images_from_flat(data, &[7], &[kind::SAMPLES_WITH_ALPHA], &[1, 1]),
            bad
        ); // missing alpha
        assert_eq!(images_from_flat(data, &[7], &[9], &[1, 1]), bad);
        assert_eq!(images_from_flat(data, &[7], &[kind::ENCODED], &[1]), bad);
    }

    #[test]
    fn can_embed_agrees_with_the_writer() {
        assert!(can_embed(&fixture("photo-exif6.jpg")));
        // A cut inside the image data can't be embedded: decode it instead.
        let palette = fixture("palette.png");
        let idat = palette.windows(4).position(|w| w == b"IDAT").unwrap();
        assert!(!can_embed(&palette[..idat + 8]));
        // A missing IEND can: the data is complete.
        let rgb = fixture("rgb.png");
        let cut = &rgb[..rgb.len() - 12];
        assert!(can_embed(cut));
        qpdf_check(&images_to_pdf(&[Image::Encoded(cut)], FIT).unwrap());
        assert!(!can_embed(&fixture("rgba.png")));
        assert!(!can_embed(b"GIF89a"));
    }

    #[test]
    fn icc_profiles_and_png_orientation_are_kept() {
        let jpeg = fixture("icc.jpg");
        let png = fixture("icc-exif6.png");
        let pdf = images_to_pdf(&[Image::Encoded(&jpeg), Image::Encoded(&png)], FIT).unwrap();
        qpdf_check(&pdf);
        for page in 0..2 {
            image_dict(&pdf, page, |d| {
                let space = d
                    .get::<hayro_syntax::object::Array<'_>>(b"ColorSpace")
                    .unwrap();
                let mut items = space.flex_iter();
                let name = items.next::<hayro_syntax::object::Name<'_>>().unwrap();
                assert_eq!(name.as_ref(), b"ICCBased");
                let icc = items.next::<Stream<'_>>().unwrap();
                assert_eq!(icc.dict().get::<i32>(b"N"), Some(3));
                assert_eq!(icc.decoded().unwrap().len(), 588);
            });
        }
        // eXIf orientation 6 turns the 20×10 PNG upright: 10×20 px.
        assert_eq!(media_box(&pdf, 1), (7.5, 15.0));
    }
}
