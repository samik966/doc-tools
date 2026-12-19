//! Page rendering: a page becomes opaque RGBA pixels on white, ready for
//! the browser to encode as PNG, JPEG or WebP (ADR 0005).

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
pub use pdf_ops::Error;

/// Longest side of a bitmap, in pixels: the renderer's limit.
pub const MAX_SIDE: u32 = u16::MAX as u32;
/// Most pixels in one bitmap: 50 megapixels, 200 MB of RGBA.
pub const MAX_PIXELS: u64 = 50_000_000;

/// Pixels of one rendered page, row by row, 4 bytes each (RGBA, opaque).
#[derive(Debug)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// An open PDF whose pages can be rendered one at a time.
pub struct Document {
    pdf: Pdf,
}

impl Document {
    /// Errors: the open errors of [`pdf_ops::Files::open`].
    pub fn open(data: Vec<u8>) -> Result<Self, Error> {
        let pdf = pdf_ops::Files::from_vecs(vec![data]).open(0)?;
        Ok(Self { pdf })
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Displayed width and height of page `index` in points (1/72 inch),
    /// after its rotation and user unit.
    pub fn page_size(&self, index: usize) -> Option<(f32, f32)> {
        self.pdf.pages().get(index).map(|p| p.render_dimensions())
    }

    /// Size in pixels of page `index` at `scale` pixels per point.
    ///
    /// Errors: [`Error::PageOutOfRange`]; [`Error::TooLarge`] past
    /// [`MAX_SIDE`] or [`MAX_PIXELS`]; [`Error::BadRequest`] for a scale that
    /// isn't a positive number or gives less than one pixel.
    pub fn pixel_size(&self, index: usize, scale: f32) -> Result<(u32, u32), Error> {
        let (w, h) = self.page_size(index).ok_or(Error::PageOutOfRange {
            page: index,
            count: self.page_count(),
        })?;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(Error::BadRequest);
        }
        // Truncated, as the renderer computes it.
        let (w, h) = ((w * scale).trunc(), (h * scale).trunc());
        if w < 1.0 || h < 1.0 {
            return Err(Error::BadRequest);
        }
        if w > MAX_SIDE as f32
            || h > MAX_SIDE as f32
            || f64::from(w) * f64::from(h) > MAX_PIXELS as f64
        {
            return Err(Error::TooLarge);
        }
        Ok((w as u32, h as u32))
    }

    /// Render page `index` at `scale` pixels per point (72 dpi × scale).
    ///
    /// Errors: those of [`Document::pixel_size`].
    pub fn render(&self, index: usize, scale: f32) -> Result<Bitmap, Error> {
        self.pixel_size(index, scale)?;
        let page = self.pdf.pages().get(index).ok_or(Error::BadRequest)?;
        let pixmap = render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        // Opaque, so premultiplied and straight alpha are the same bytes.
        let rgba = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::AlphaPremultiplied);
        Ok(Bitmap {
            width,
            height,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = format!(
            "{}/../../../tests/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read(path).unwrap()
    }

    #[test]
    fn renders_pages_at_the_requested_size() {
        let doc = Document::open(fixture("text-2p.pdf")).unwrap();
        assert_eq!(doc.page_count(), 2);
        let (w, h) = doc.page_size(0).unwrap();
        let bitmap = doc.render(0, 2.0).unwrap();
        assert_eq!(
            (bitmap.width, bitmap.height),
            ((w * 2.0) as u32, (h * 2.0) as u32)
        );
        assert_eq!(doc.pixel_size(0, 2.0), Ok((bitmap.width, bitmap.height)));
        assert_eq!(
            bitmap.rgba.len(),
            (bitmap.width * bitmap.height * 4) as usize
        );
        // Opaque white background, and some dark text.
        assert!(bitmap.rgba.chunks(4).all(|p| p[3] == 255));
        assert_eq!(&bitmap.rgba[..4], &[255, 255, 255, 255]);
        assert!(bitmap.rgba.chunks(4).any(|p| p[0] < 100));
    }

    #[test]
    fn follows_page_rotation() {
        // A 300 × 200 media box, turned 90° by the inherited /Rotate.
        let doc = Document::open(fixture("inherited-3p.pdf")).unwrap();
        assert_eq!(doc.page_size(1), Some((200.0, 300.0)));
        let bitmap = doc.render(1, 1.0).unwrap();
        assert_eq!((bitmap.width, bitmap.height), (200, 300));
    }

    #[test]
    fn rejects_bad_requests() {
        let doc = Document::open(fixture("text-2p.pdf")).unwrap();
        assert_eq!(
            doc.render(2, 1.0).unwrap_err(),
            Error::PageOutOfRange { page: 2, count: 2 }
        );
        assert_eq!(doc.render(0, 0.0).unwrap_err(), Error::BadRequest);
        assert_eq!(doc.render(0, f32::NAN).unwrap_err(), Error::BadRequest);
        assert_eq!(doc.render(0, 0.0001).unwrap_err(), Error::BadRequest);
        assert_eq!(doc.render(0, 1000.0).unwrap_err(), Error::TooLarge);
        assert_eq!(
            Document::open(fixture("encrypted-user.pdf")).err(),
            Some(Error::PasswordRequired { index: 0 })
        );
        assert_eq!(
            Document::open(b"nope".to_vec()).err(),
            Some(Error::InvalidPdf { index: 0 })
        );
    }
}
