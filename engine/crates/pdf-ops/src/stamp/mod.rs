//! Stamps: page numbers and text watermarks drawn over existing pages.
//!
//! Each stamped page gets a Form XObject overlay (see [`PageSpec::overlay`])
//! holding real text in a standard font, laid out in the page's visible
//! area as displayed: rotated pages get upright stamps.

mod font;

use crate::{Error, Files, Geometry, Output, PageSpec};
use font::{encode, Font};
use pdf_writer::{Content, Name, Rect, Str};

/// Where page numbers go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Position {
    /// Positions in reading order, as indexed across the wasm boundary.
    pub const ALL: [Self; 6] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];
}

/// Page numbering options. Sizes are in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageNumbers<'a> {
    /// Text per page: `{n}` becomes the page's number, `{total}` the last number.
    pub template: &'a str,
    pub position: Position,
    /// Number of the first numbered page.
    pub start: u32,
    /// Index of the first page to number; earlier pages (a cover) stay blank.
    pub first_page: usize,
    pub size: f32,
    /// Distance from the page edges.
    pub margin: f32,
}

/// Text watermark options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Watermark<'a> {
    pub text: &'a str,
    /// Font size in points; `None` fits the text to the page. A size too
    /// large for a page is reduced to fit.
    pub size: Option<f32>,
    /// 0 (invisible) to 1 (opaque).
    pub opacity: f32,
    /// Along the page's diagonal, bottom-left to top-right; otherwise horizontal.
    pub diagonal: bool,
}

/// Helvetica's cap height, per unit of font size (AFM `CapHeight 718`).
const CAP_HEIGHT: f32 = 0.718;
/// Share of the available length a fitted watermark takes.
const WATERMARK_FILL: f32 = 0.7;
const WATERMARK_GRAY: f32 = 0.5;
const MAX_SIZE: f32 = 1000.0;

/// Add page numbers. Bookmarks, forms and other document-level entries are kept.
///
/// Errors: [`Error::NoInput`], the file's open error,
/// [`Error::UnsupportedText`] for a template with non-Latin characters,
/// [`Error::PageOutOfRange`] when `first_page` is past the end, and
/// [`Error::BadRequest`] for a size or margin out of range.
pub fn page_numbers(file: &Files, options: &PageNumbers<'_>) -> Result<Vec<u8>, Error> {
    let o = *options;
    if !valid_size(o.size) || !(o.margin.is_finite() && o.margin >= 0.0) {
        return Err(Error::BadRequest);
    }
    let template = encode(o.template).ok_or(Error::UnsupportedText)?;
    stamp(file, Font::Helvetica, 1.0, |index, count, (w, h)| {
        if o.first_page >= count {
            return Err(Error::PageOutOfRange {
                page: o.first_page,
                count,
            });
        }
        if index < o.first_page {
            return Ok(None);
        }
        let number = |i: usize| u64::from(o.start) + (i - o.first_page) as u64;
        let text = expand(&template, number(index), number(count - 1));
        let width = Font::Helvetica.width(&text) * o.size;
        let x = match o.position {
            Position::TopLeft | Position::BottomLeft => o.margin,
            Position::TopCenter | Position::BottomCenter => (w - width) / 2.0,
            Position::TopRight | Position::BottomRight => w - o.margin - width,
        };
        let y = match o.position {
            Position::TopLeft | Position::TopCenter | Position::TopRight => {
                h - o.margin - CAP_HEIGHT * o.size
            }
            _ => o.margin,
        };
        Ok(Some(Text {
            bytes: text,
            size: o.size,
            gray: 0.0,
            matrix: [1.0, 0.0, 0.0, 1.0, x, y],
        }))
    })
}

/// Add a text watermark to every page, centred, in semi-transparent gray.
///
/// Errors: [`Error::NoInput`], the file's open error,
/// [`Error::UnsupportedText`] for non-Latin characters, and
/// [`Error::BadRequest`] for empty text or a size or opacity out of range.
pub fn watermark(file: &Files, options: &Watermark<'_>) -> Result<Vec<u8>, Error> {
    let o = *options;
    let opacity_ok = o.opacity > 0.0 && o.opacity <= 1.0;
    if o.text.trim().is_empty() || !opacity_ok || !o.size.is_none_or(valid_size) {
        return Err(Error::BadRequest);
    }
    let text = encode(o.text).ok_or(Error::UnsupportedText)?;
    let font = Font::HelveticaBold;
    let unit_width = font.width(&text);
    stamp(file, font, o.opacity, |_, _, (w, h)| {
        // Direction of the baseline: the diagonal's unit vector, or +x.
        // (Square roots only: trigonometry would add a libm to the wasm.)
        let length = if o.diagonal {
            (w * w + h * h).sqrt()
        } else {
            w
        };
        let (cos, sin) = if o.diagonal && length > 0.0 {
            (w / length, h / length)
        } else {
            (1.0, 0.0)
        };
        let fit = WATERMARK_FILL * length / unit_width.max(f32::EPSILON);
        let size = o.size.map_or(fit, |s| s.min(fit)).min(MAX_SIZE);
        // Centre the text's box (width × cap height) on the page centre.
        let (dx, dy) = (-unit_width * size / 2.0, -CAP_HEIGHT * size / 2.0);
        Ok(Some(Text {
            bytes: text.clone(),
            size,
            gray: WATERMARK_GRAY,
            matrix: [
                cos,
                sin,
                -sin,
                cos,
                w / 2.0 + dx * cos - dy * sin,
                h / 2.0 + dx * sin + dy * cos,
            ],
        }))
    })
}

/// `template` with `{n}` replaced by `n` and `{total}` by `total`.
fn expand(template: &[u8], n: u64, total: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some((&first, tail)) = rest.split_first() {
        if let Some(after) = rest.strip_prefix(b"{n}") {
            push_decimal(&mut out, n);
            rest = after;
        } else if let Some(after) = rest.strip_prefix(b"{total}") {
            push_decimal(&mut out, total);
            rest = after;
        } else {
            out.push(first);
            rest = tail;
        }
    }
    out
}

fn push_decimal(out: &mut Vec<u8>, mut n: u64) {
    let start = out.len();
    loop {
        out.push(b'0' + (n % 10) as u8);
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if let Some(digits) = out.get_mut(start..) {
        digits.reverse();
    }
}

fn valid_size(size: f32) -> bool {
    size.is_finite() && size > 0.0 && size <= MAX_SIZE
}

/// One line of text in the page's displayed space (origin at the
/// bottom-left of the visible area as shown, after `/Rotate`).
struct Text {
    /// WinAnsi-encoded.
    bytes: Vec<u8>,
    size: f32,
    gray: f32,
    /// Text matrix: where the baseline starts, and its direction.
    matrix: [f32; 6],
}

/// Copy the document with `draw`'s text over each page. `draw` gets the
/// page index, the page count and the displayed width and height, and
/// returns the page's text or `None` to leave it as is. [`Error::NoPages`]
/// when no page gets text.
fn stamp<F>(file: &Files, font: Font, opacity: f32, mut draw: F) -> Result<Vec<u8>, Error>
where
    F: FnMut(usize, usize, (f32, f32)) -> Result<Option<Text>, Error>,
{
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let count = src.pages().len();
    let mut out = Output::new();
    let font_ref = out.alloc();
    out.writer()
        .type1_font(font_ref)
        .base_font(Name(font.base_name()))
        .encoding_predefined(Name(b"WinAnsiEncoding"));
    let state = (opacity < 1.0).then(|| {
        let id = out.alloc();
        out.writer().ext_graphics(id).non_stroking_alpha(opacity);
        id
    });

    let mut specs = Vec::with_capacity(count);
    let mut stamped = false;
    for index in 0..count {
        let mut spec = PageSpec::from(index);
        let Some(g) = Geometry::of(&src, spec) else {
            continue;
        };
        let (w, h) = (g.x1 - g.x0, g.y1 - g.y0);
        let view = if g.rotate % 180 == 0 { (w, h) } else { (h, w) };
        if let Some(text) = draw(index, count, view)? {
            let mut content = Content::new();
            content.transform(view_to_user(&g));
            if state.is_some() {
                content.set_parameters(Name(b"G0"));
            }
            content.set_fill_gray(text.gray);
            content.begin_text();
            content.set_font(Name(b"F0"), text.size);
            content.set_text_matrix(text.matrix);
            content.show(Str(&text.bytes));
            content.end_text();
            let content = content.finish();

            let xobject = out.alloc();
            let mut form = out.writer().form_xobject(xobject, &content);
            form.bbox(Rect::new(g.x0, g.y0, g.x1, g.y1));
            let mut resources = form.resources();
            resources.fonts().pair(Name(b"F0"), font_ref);
            if let Some(state) = state {
                resources.ext_g_states().pair(Name(b"G0"), state);
            }
            drop(resources);
            drop(form);
            spec.overlay = Some(xobject);
            stamped = true;
        }
        specs.push(spec);
    }
    if !stamped {
        return Err(Error::NoPages);
    }
    let mut importer = out.importer(&src);
    importer.catalog();
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

/// Matrix from displayed space to default user space. The viewer turns the
/// page clockwise by `/Rotate`, so the displayed bottom-left corner is the
/// user-space corner that ends up there.
fn view_to_user(g: &Geometry) -> [f32; 6] {
    match g.rotate {
        90 => [0.0, 1.0, -1.0, 0.0, g.x1, g.y0],
        180 => [-1.0, 0.0, 0.0, -1.0, g.x1, g.y1],
        270 => [0.0, -1.0, 1.0, 0.0, g.x0, g.y1],
        _ => [1.0, 0.0, 0.0, 1.0, g.x0, g.y0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{fixture, page_count, qpdf_check};

    const NUMBERS: PageNumbers<'static> = PageNumbers {
        template: "{n} of {total}",
        position: Position::BottomCenter,
        start: 1,
        first_page: 0,
        size: 10.0,
        margin: 24.0,
    };

    const DRAFT: Watermark<'static> = Watermark {
        text: "DRAFT",
        size: None,
        opacity: 0.3,
        diagonal: true,
    };

    /// The decoded overlay streams of the output, one per stamped page.
    fn overlays(pdf: &[u8]) -> Vec<String> {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        doc.pages()
            .iter()
            .filter_map(|p| {
                let names: Vec<Vec<u8>> =
                    p.resources().x_objects.keys().map(|k| k.to_vec()).collect();
                let name = names.iter().find(|n| n.starts_with(b"DtOverlay"))?;
                let stream = p
                    .resources()
                    .x_objects
                    .get::<hayro_syntax::object::Stream<'_>>(name.as_slice())?;
                Some(String::from_utf8_lossy(&stream.decoded().unwrap()).into_owned())
            })
            .collect()
    }

    #[test]
    fn expands_templates() {
        assert_eq!(expand(b"{n} of {total}", 7, 120), b"7 of 120");
        assert_eq!(expand(b"{n}{n} {x} {", 0, 1), b"00 {x} {");
    }

    #[test]
    fn numbers_every_page_with_real_text() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let pdf = page_numbers(&f, &NUMBERS).unwrap();
        qpdf_check(&pdf);
        assert_eq!(page_count(&pdf), 2);
        let streams = overlays(&pdf);
        assert_eq!(streams.len(), 2);
        assert!(streams[0].contains("(1 of 2) Tj"));
        assert!(streams[1].contains("(2 of 2) Tj"));
        assert!(pdf.windows(9).any(|w| w == b"Helvetica"));
    }

    #[test]
    fn skips_pages_before_the_first_and_counts_from_start() {
        let f = Files::from_vecs(vec![fixture("inherited-3p.pdf")]);
        let options = PageNumbers {
            template: "Page {n}",
            start: 5,
            first_page: 1,
            ..NUMBERS
        };
        let pdf = page_numbers(&f, &options).unwrap();
        qpdf_check(&pdf);
        let streams = overlays(&pdf);
        assert_eq!(streams.len(), 2);
        assert!(streams[0].contains("(Page 5) Tj"));
        assert!(streams[1].contains("(Page 6) Tj"));
    }

    #[test]
    fn stamps_upright_on_rotated_pages() {
        // The fixture's pages inherit /Rotate 90: displayed space maps to
        // user space through a quarter turn.
        let f = Files::from_vecs(vec![fixture("inherited-3p.pdf")]);
        let pdf = page_numbers(&f, &NUMBERS).unwrap();
        assert!(overlays(&pdf)[0].starts_with("0 1 -1 0 "));
        let g = Geometry {
            x0: 0.0,
            y0: 0.0,
            x1: 100.0,
            y1: 200.0,
            rotate: 90,
        };
        // Displayed bottom-left → user bottom-right; displayed x → user +y.
        let m = view_to_user(&g);
        assert_eq!((m[4], m[5]), (100.0, 0.0));
        assert_eq!((m[0], m[1]), (0.0, 1.0));
    }

    #[test]
    fn watermarks_every_page_transparently() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let pdf = watermark(&f, &DRAFT).unwrap();
        qpdf_check(&pdf);
        let streams = overlays(&pdf);
        assert_eq!(streams.len(), 2);
        assert!(streams
            .iter()
            .all(|s| s.contains("/G0 gs") && s.contains("(DRAFT) Tj")));
        assert!(pdf.windows(14).any(|w| w == b"Helvetica-Bold"));
        assert!(pdf.windows(7).any(|w| w == b"/ca 0.3"));
    }

    #[test]
    fn fitted_watermark_stays_on_the_page() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let src = f.open(0).unwrap();
        let g = Geometry::of(&src, PageSpec::from(0)).unwrap();
        let (w, h) = (g.x1 - g.x0, g.y1 - g.y0);
        let options = Watermark {
            size: Some(900.0),
            ..DRAFT
        };
        let pdf = watermark(&f, &options).unwrap();
        // The fitted size is well under the requested 900.
        let stream = &overlays(&pdf)[0];
        let size: f32 = stream
            .split("/F0 ")
            .nth(1)
            .and_then(|s| s.split(' ').next())
            .unwrap()
            .parse()
            .unwrap();
        let width = Font::HelveticaBold.width(b"DRAFT") * size;
        assert!(width <= WATERMARK_FILL * w.hypot(h) + 1.0, "{size}");
    }

    #[test]
    fn validates_input() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let cyrillic = PageNumbers {
            template: "Стр. {n}",
            ..NUMBERS
        };
        assert_eq!(page_numbers(&f, &cyrillic), Err(Error::UnsupportedText));
        let past_end = PageNumbers {
            first_page: 2,
            ..NUMBERS
        };
        assert_eq!(
            page_numbers(&f, &past_end),
            Err(Error::PageOutOfRange { page: 2, count: 2 })
        );
        let bad_size = PageNumbers {
            size: f32::NAN,
            ..NUMBERS
        };
        assert_eq!(page_numbers(&f, &bad_size), Err(Error::BadRequest));
        for bad in [
            Watermark {
                text: "  ",
                ..DRAFT
            },
            Watermark {
                opacity: 0.0,
                ..DRAFT
            },
            Watermark {
                size: Some(-1.0),
                ..DRAFT
            },
        ] {
            assert_eq!(watermark(&f, &bad), Err(Error::BadRequest));
        }
        assert_eq!(
            watermark(&Files::from_vecs(vec![]), &DRAFT),
            Err(Error::NoInput)
        );
    }
}
