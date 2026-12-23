//! Images → PDF: one page per image.
//!
//! JPEGs and PNGs that PDF can draw directly are embedded without
//! re-encoding, so there is no quality loss and the file stays small. Other
//! images are decoded by the caller and passed as zlib-compressed samples.

use crate::{Error, Output};
use pdf_image::{orientation_matrix, Info};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};

pub use pdf_image::{can_embed, Image};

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

/// Build a PDF with one page per image, in order, each image centred and
/// scaled to fit inside the margins without distortion.
///
/// Errors: [`Error::NoInput`] for no images, [`Error::InvalidImage`] for an
/// encoded image that can't be embedded or samples with zero size.
pub fn images_to_pdf(images: &[Image<'_>], layout: Layout) -> Result<Vec<u8>, Error> {
    if images.is_empty() {
        return Err(Error::NoInput);
    }
    let bytes = images
        .iter()
        .map(|image| match image {
            Image::Encoded(data) => data.len(),
            Image::Samples { rgb, alpha, .. } => rgb.len() + alpha.map_or(0, <[u8]>::len),
        })
        .sum();
    let mut out = Output::with_capacity(crate::import::room_for(bytes));
    for (index, image) in images.iter().enumerate() {
        let xobject = out.alloc();
        let placed =
            pdf_image::write(&mut out, xobject, image).ok_or(Error::InvalidImage { index })?;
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

impl pdf_image::Sink for Output {
    fn alloc(&mut self) -> Ref {
        Output::alloc(self)
    }

    fn pdf(&mut self) -> &mut Pdf {
        self.writer()
    }
}

fn write_page(out: &mut Output, xobject: Ref, image: Info, layout: Layout) {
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
