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

mod error;

pub use error::Error;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::object::Number;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use std::sync::Arc;

/// Longest side of a bitmap, in pixels: the renderer's limit. Browsers'
/// canvas limits are lower; the web tool checks those
/// (`web/src/features/pdf-to-image/plan.ts`).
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
    /// Takes ownership of the file without copying it.
    ///
    /// Errors: [`Error::InvalidPdf`], [`Error::PasswordRequired`],
    /// [`Error::UnsupportedEncryption`].
    pub fn open(data: Vec<u8>) -> Result<Self, Error> {
        let pdf = Pdf::new(Arc::new(data)).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::PasswordRequired,
            LoadPdfError::Decryption(_) => Error::UnsupportedEncryption,
            LoadPdfError::Invalid => Error::InvalidPdf,
        })?;
        Ok(Self { pdf })
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Displayed width and height of page `index` in points (1/72 inch),
    /// after its rotation and user unit.
    pub fn page_size(&self, index: usize) -> Option<(f32, f32)> {
        self.pdf.pages().get(index).map(|p| {
            let (w, h) = p.render_dimensions();
            let u = user_unit(p);
            (w * u, h * u)
        })
    }

    /// [`Document::page_size`] of every page.
    pub fn page_sizes(&self) -> Vec<(f32, f32)> {
        (0..self.page_count())
            .filter_map(|i| self.page_size(i))
            .collect()
    }

    /// Size in pixels of page `index` at `scale` pixels per point.
    ///
    /// Errors: [`Error::PageOutOfRange`]; [`Error::TooLarge`] past
    /// [`MAX_SIDE`] or [`MAX_PIXELS`]; [`Error::BadRequest`] for a scale that
    /// isn't a positive number or gives less than one pixel.
    pub fn pixel_size(&self, index: usize, scale: f32) -> Result<(u32, u32), Error> {
        let page = self.pdf.pages().get(index).ok_or(Error::PageOutOfRange {
            page: index,
            count: self.page_count(),
        })?;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(Error::BadRequest);
        }
        // As the renderer computes it: user space size × scale, truncated.
        let (w, h) = page.render_dimensions();
        let scale = scale * user_unit(page);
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
        // hayro lays pages out in user space units; a point is 1/u of one.
        let scale = scale * user_unit(page);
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

/// Size of a user space unit in points (`/UserUnit`, default 1). hayro
/// doesn't apply it.
fn user_unit(page: &Page<'_>) -> f32 {
    page.raw()
        .get::<Number>(b"UserUnit")
        .map(|n| n.as_f64() as f32)
        .filter(|u| u.is_finite() && *u > 0.0)
        .unwrap_or(1.0)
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

    /// A one-page PDF with the given page dictionary entries.
    fn one_page(page: &str) -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R {page} >>"),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let at = out.len();
        out.extend_from_slice(b"xref\n0 4\n0000000000 65535 f\r\n");
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n").as_bytes(),
        );
        out
    }

    #[test]
    fn applies_the_user_unit() {
        let doc = Document::open(one_page("/MediaBox [0 0 100 50] /UserUnit 2")).unwrap();
        assert_eq!(doc.page_sizes(), [(200.0, 100.0)]);
        let bitmap = doc.render(0, 1.5).unwrap();
        assert_eq!((bitmap.width, bitmap.height), (300, 150));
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
            Some(Error::PasswordRequired)
        );
        assert_eq!(
            Document::open(b"nope".to_vec()).err(),
            Some(Error::InvalidPdf)
        );
    }
}
