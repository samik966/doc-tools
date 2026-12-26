//! Stamps: page numbers and text watermarks drawn over existing pages.
//!
//! Each stamped page gets a Form XObject overlay (see [`PageSpec::overlay`])
//! holding real text, laid out in the page's visible area as displayed:
//! rotated pages get upright stamps. Text the standard Helvetica can show
//! uses it, with nothing embedded; other text is drawn in an embedded subset
//! of Liberation Sans, which has Helvetica's widths (see [`stamp_font`]).
//! Text in scripts that need shaping ([`needs_shaping`]) arrives shaped by
//! the shape engine ([`Shaped`]) and is drawn glyph by glyph from several
//! embedded fonts, marked with its text for copying (ADR 0021).

mod font;

use crate::{Error, Files, Geometry, Output, PageSpec};
use font::{encode, Font};
use pdf_font::lines::Lines;
use pdf_writer::types::FontFlags;
use pdf_writer::{Content, Name, Rect, Str, TextStr};
use std::collections::BTreeMap;

pub use pdf_font::scripts::needs_shaping;

/// Stamp text shaped by the shape engine: the font files it was shaped
/// with, in its order, and its lines encoded as in [`pdf_font::lines`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shaped<'a> {
    pub fonts: &'a [&'a [u8]],
    pub lines: &'a [u8],
}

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
    /// Font size, shrunk on pages where the text would overrun the margins.
    pub size: f32,
    /// Distance from the page edges.
    pub margin: f32,
    /// The file [`stamp_font`] names for the template, if it names one.
    pub font: Option<&'a [u8]>,
    /// For a template that [`needs_shaping`]: the [`page_texts`], shaped.
    pub shaped: Option<Shaped<'a>>,
}

/// Text watermark options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Watermark<'a> {
    pub text: &'a str,
    /// Font size in points; `None` fits the text to the page. A size too
    /// large for a page is reduced to fit, width and height.
    pub size: Option<f32>,
    /// 0 (invisible) to 1 (opaque).
    pub opacity: f32,
    /// Along the page's diagonal, bottom-left to top-right; otherwise horizontal.
    pub diagonal: bool,
    /// The file [`stamp_font`] names for the text, if it names one.
    pub font: Option<&'a [u8]>,
    /// For text that [`needs_shaping`]: the text as one line, shaped.
    pub shaped: Option<Shaped<'a>>,
}

/// The text of each numbered page, from `first_page` to the last of
/// `count`: what the shape engine shapes for [`PageNumbers::shaped`].
pub fn page_texts(template: &str, start: u32, first_page: usize, count: usize) -> Vec<String> {
    let number = |i: usize| u64::from(start) + (i - first_page) as u64;
    (first_page..count)
        .map(|i| expand(template, number(i), number(count - 1)))
        .collect()
}

/// The bundled font file (`web/src/platform/fonts/<name>.woff`) a stamp's
/// text needs, or `None` when Helvetica can show it. Page numbers are
/// regular, watermarks bold.
pub fn stamp_font(text: &str, bold: bool) -> Option<&'static str> {
    encode(text).is_none().then_some(if bold {
        "liberation-sans-bold-ext"
    } else {
        "liberation-sans-regular-ext"
    })
}

/// The font a stamp is drawn in.
pub(crate) enum Face {
    /// A standard font: nothing embedded, text in WinAnsi.
    Standard(Font),
    /// An embedded TrueType font, subset to the characters a stamp can draw,
    /// with its glyph ids as codes.
    Embedded {
        font: pdf_font::Font,
        bold: bool,
        subset: pdf_font::Subset,
        /// Glyph (in `font`) → the character it draws, for `ToUnicode`.
        text: BTreeMap<u16, char>,
    },
    /// Shaped lines over several embedded fonts, each subset to the glyphs
    /// the lines use.
    Shaped {
        fonts: Vec<ShapedFont>,
        lines: Lines,
        bold: bool,
    },
}

pub(crate) struct ShapedFont {
    font: pdf_font::Font,
    subset: pdf_font::Subset,
    /// Glyph (in `font`) → the text it was shaped from, for `ToUnicode`.
    text: BTreeMap<u16, String>,
}

impl Face {
    /// Helvetica where it can show `text`, else the embedded `file` subset
    /// to `text`'s characters: `text` holds every character the stamp draws.
    /// [`Error::UnsupportedText`] when neither has every character, and
    /// [`Error::BadRequest`] when the file [`stamp_font`] names is missing.
    pub(crate) fn for_text(text: &str, bold: bool, file: Option<&[u8]>) -> Result<Face, Error> {
        if encode(text).is_some() {
            return Ok(Face::Standard(if bold {
                Font::HelveticaBold
            } else {
                Font::Helvetica
            }));
        }
        let font =
            pdf_font::Font::parse(file.ok_or(Error::BadRequest)?).ok_or(Error::BadRequest)?;
        let mut glyphs = BTreeMap::new();
        for c in text.chars().filter(|c| !c.is_control()) {
            glyphs.insert(font.glyph(c).ok_or(Error::UnsupportedText)?, c);
        }
        // Renumbered: the subset drops the other glyphs' metrics.
        let subset = font
            .subset_renumbered(glyphs.keys().copied())
            .ok_or(Error::BadRequest)?;
        Ok(Face::Embedded {
            font,
            bold,
            subset,
            text: glyphs,
        })
    }

    /// The fonts and lines of shaped text. [`Error::BadRequest`] for
    /// fonts or lines that don't read, or glyphs the fonts don't have.
    pub(crate) fn shaped(shaped: &Shaped<'_>, bold: bool) -> Result<Face, Error> {
        let lines = Lines::decode(shaped.lines).ok_or(Error::BadRequest)?;
        let mut used: Vec<BTreeMap<u16, String>> = vec![BTreeMap::new(); shaped.fonts.len()];
        for g in lines.lines.iter().flat_map(|l| &l.glyphs) {
            let glyphs = used.get_mut(usize::from(g.font)).ok_or(Error::BadRequest)?;
            glyphs.entry(g.id).or_default();
        }
        for (font, glyph, text) in &lines.text {
            if let Some(entry) = used
                .get_mut(usize::from(*font))
                .and_then(|u| u.get_mut(glyph))
            {
                if entry.is_empty() {
                    entry.clone_from(text);
                }
            }
        }
        let fonts = shaped
            .fonts
            .iter()
            .zip(used)
            .map(|(data, text)| {
                let font = pdf_font::Font::parse(data).ok_or(Error::BadRequest)?;
                let subset = font
                    .subset_renumbered(text.keys().copied())
                    .ok_or(Error::BadRequest)?;
                Ok(ShapedFont { font, subset, text })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Face::Shaped { fonts, lines, bold })
    }

    /// Shaped line `index` as subset glyph ids, with its text to copy, and
    /// its width at size 1.
    pub(crate) fn shaped_line(&self, index: usize, text: String) -> Result<(Show, f32), Error> {
        let Face::Shaped { fonts, lines, .. } = self else {
            return Err(Error::BadRequest);
        };
        let line = lines.lines.get(index).ok_or(Error::BadRequest)?;
        let glyphs = line
            .glyphs
            .iter()
            .map(|g| {
                let font = fonts.get(usize::from(g.font)).ok_or(Error::BadRequest)?;
                let id = font.subset.id(g.id).ok_or(Error::BadRequest)?;
                Ok((g.font, id, g.x, g.y))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok((Show::Glyphs { glyphs, text }, line.width))
    }

    /// Width of `text` at size 1, in text space units.
    pub(crate) fn width(&self, text: &str) -> f32 {
        match self {
            Face::Shaped { .. } => 0.0,
            Face::Standard(font) => encode(text).map_or(0.0, |t| font.width(&t)),
            Face::Embedded { font, .. } => {
                let units: u32 = text
                    .chars()
                    .filter_map(|c| font.glyph(c))
                    .map(|g| u32::from(font.advance(g)))
                    .sum();
                units as f32 / f32::from(font.units_per_em)
            }
        }
    }

    /// Capital height per unit of font size of shaped line `index`: its
    /// first glyph's font's, as that font draws the script the line starts
    /// in; the face's for other faces.
    pub(crate) fn line_cap_height(&self, index: usize) -> f32 {
        let Face::Shaped { fonts, lines, .. } = self else {
            return self.cap_height();
        };
        lines
            .lines
            .get(index)
            .and_then(|l| l.glyphs.first())
            .and_then(|g| fonts.get(usize::from(g.font)))
            .map(|f| f32::from(f.font.cap_height) / f32::from(f.font.units_per_em.max(1)))
            .filter(|&cap| cap > 0.0)
            .unwrap_or(CAP_HEIGHT)
    }

    /// Capital height per unit of font size.
    pub(crate) fn cap_height(&self) -> f32 {
        match self {
            Face::Standard(_) => CAP_HEIGHT,
            Face::Embedded { font, .. } => {
                f32::from(font.cap_height) / f32::from(font.units_per_em)
            }
            // The first font draws the script the text is in.
            Face::Shaped { fonts, .. } => fonts
                .first()
                .map(|f| f32::from(f.font.cap_height) / f32::from(f.font.units_per_em.max(1)))
                .filter(|&cap| cap > 0.0)
                .unwrap_or(CAP_HEIGHT),
        }
    }

    /// How many fonts the stamp's resources name.
    fn font_count(&self) -> usize {
        match self {
            Face::Shaped { fonts, .. } => fonts.len(),
            _ => 1,
        }
    }

    /// `text` as the font's character codes.
    pub(crate) fn encode(&self, text: &str) -> Vec<u8> {
        match self {
            Face::Standard(_) => encode(text).unwrap_or_default(),
            Face::Shaped { .. } => Vec::new(),
            Face::Embedded { font, subset, .. } => text
                .chars()
                .filter_map(|c| subset.id(font.glyph(c)?))
                .flat_map(u16::to_be_bytes)
                .collect(),
        }
    }
}

/// Helvetica's cap height, per unit of font size (AFM `CapHeight 718`).
const CAP_HEIGHT: f32 = 0.718;
/// The smallest size page numbers shrink to, in points.
const MIN_FIT_SIZE: f32 = 4.0;
/// Share of the available length a fitted watermark takes.
const WATERMARK_FILL: f32 = 0.7;
const WATERMARK_GRAY: f32 = 0.5;
const MAX_SIZE: f32 = 1000.0;

/// Add page numbers. Bookmarks, forms and other document-level entries are kept.
///
/// Errors: [`Error::NoInput`], the file's open error,
/// [`Error::UnsupportedText`] for a template with characters the font
/// lacks, [`Error::BadRequest`] without the font [`stamp_font`] names,
/// [`Error::PageOutOfRange`] when `first_page` is past the end, and
/// [`Error::BadRequest`] for a size or margin out of range.
pub fn page_numbers(file: &Files, options: &PageNumbers<'_>) -> Result<Vec<u8>, Error> {
    let o = *options;
    if !valid_size(o.size) || !(o.margin.is_finite() && o.margin >= 0.0) {
        return Err(Error::BadRequest);
    }
    let face = match &o.shaped {
        Some(shaped) => Face::shaped(shaped, false)?,
        // Digits are what the template gains: checked with them.
        None => Face::for_text(&format!("{}0123456789", o.template), false, o.font)?,
    };
    // Shaped: one line per numbered page, all sized as the widest.
    let shaped_widest = match &face {
        Face::Shaped { lines, .. } => Some(lines.lines.iter().map(|l| l.width).fold(0.0, f32::max)),
        _ => None,
    };
    stamp(file, &face, 1.0, |index, count, (w, h)| {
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
        let text = expand(o.template, number(index), number(count - 1));
        let (show, unit_width) = match shaped_widest {
            Some(_) => face.shaped_line(index - o.first_page, text)?,
            None => (Show::Codes(face.encode(&text)), face.width(&text)),
        };
        // Shrunk to fit between the margins (custom formats can be long),
        // measured on the widest number so pages of one width match: digits
        // share one width in both fonts.
        let last = number(count - 1);
        let widest = shaped_widest.unwrap_or_else(|| face.width(&expand(o.template, last, last)));
        let room = w - 2.0 * o.margin;
        let size = if widest * o.size > room && widest > 0.0 {
            (room / widest).max(MIN_FIT_SIZE).min(o.size)
        } else {
            o.size
        };
        let width = unit_width * size;
        let x = match o.position {
            Position::TopLeft | Position::BottomLeft => o.margin,
            Position::TopCenter | Position::BottomCenter => (w - width) / 2.0,
            Position::TopRight | Position::BottomRight => w - o.margin - width,
        };
        let y = match o.position {
            Position::TopLeft | Position::TopCenter | Position::TopRight => {
                h - o.margin - face.cap_height() * size
            }
            _ => o.margin,
        };
        Ok(Some(Text {
            show,
            size,
            gray: 0.0,
            matrix: [1.0, 0.0, 0.0, 1.0, x, y],
        }))
    })
}

/// Add a text watermark to every page, centred, in semi-transparent gray.
///
/// Errors: [`Error::NoInput`], the file's open error,
/// [`Error::UnsupportedText`] for characters the font lacks,
/// [`Error::BadRequest`] without the font [`stamp_font`] names, and
/// [`Error::BadRequest`] for empty text or a size or opacity out of range.
pub fn watermark(file: &Files, options: &Watermark<'_>) -> Result<Vec<u8>, Error> {
    let o = *options;
    let opacity_ok = o.opacity > 0.0 && o.opacity <= 1.0;
    if o.text.trim().is_empty() || !opacity_ok || !o.size.is_none_or(valid_size) {
        return Err(Error::BadRequest);
    }
    let face = match &o.shaped {
        Some(shaped) => Face::shaped(shaped, true)?,
        None => Face::for_text(o.text, true, o.font)?,
    };
    let (show, unit_width) = match face {
        Face::Shaped { .. } => face.shaped_line(0, o.text.to_owned())?,
        _ => (Show::Codes(face.encode(o.text)), face.width(o.text)),
    };
    let cap = face.cap_height();
    stamp(file, &face, o.opacity, |_, _, (w, h)| {
        // Direction of the baseline: the diagonal's unit vector, or +x.
        // (Square roots only: trigonometry would add a libm to the wasm.)
        let diagonal = (w * w + h * h).sqrt();
        let (cos, sin) = if o.diagonal && diagonal > 0.0 {
            (w / diagonal, h / diagonal)
        } else {
            (1.0, 0.0)
        };
        // The text's box (width × cap height per unit of size), turned onto
        // the baseline, must stay inside the page in both directions.
        let across = unit_width * cos + cap * sin;
        let up = unit_width * sin + cap * cos;
        let fit = WATERMARK_FILL * (w / across).min(h / up);
        let size = o.size.map_or(fit, |s| s.min(fit)).min(MAX_SIZE);
        // Centre the text's box (width × cap height) on the page centre.
        let (dx, dy) = (-unit_width * size / 2.0, -cap * size / 2.0);
        Ok(Some(Text {
            show: show.clone(),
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
fn expand(template: &str, n: u64, total: u64) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(first) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("{n}") {
            out.push_str(&n.to_string());
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{total}") {
            out.push_str(&total.to_string());
            rest = after;
        } else {
            out.push(first);
            rest = rest.get(first.len_utf8()..).unwrap_or_default();
        }
    }
    out
}

pub(crate) fn valid_size(size: f32) -> bool {
    size.is_finite() && size > 0.0 && size <= MAX_SIZE
}

/// One line of text in the page's displayed space (origin at the
/// bottom-left of the visible area as shown, after `/Rotate`).
pub(crate) struct Text {
    pub(crate) show: Show,
    pub(crate) size: f32,
    pub(crate) gray: f32,
    /// Text matrix: where the baseline starts, and its direction.
    pub(crate) matrix: [f32; 6],
}

/// What a stamp draws.
#[derive(Clone)]
pub(crate) enum Show {
    /// Character codes in the face's one font.
    Codes(Vec<u8>),
    /// A shaped line: font index, subset glyph id and offset from the line's
    /// start (in ems) per glyph, and the line's text, for copying.
    Glyphs {
        glyphs: Vec<(u8, u16, f32, f32)>,
        text: String,
    },
}

/// The resource name of font `index`.
pub(crate) fn font_name(index: usize) -> String {
    format!("F{index}")
}

/// Copy the document with `draw`'s text over each page. `draw` gets the
/// page index, the page count and the displayed width and height, and
/// returns the page's text or `None` to leave it as is. [`Error::NoPages`]
/// when no page gets text.
fn stamp<F>(file: &Files, face: &Face, opacity: f32, mut draw: F) -> Result<Vec<u8>, Error>
where
    F: FnMut(usize, usize, (f32, f32)) -> Result<Option<Text>, Error>,
{
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let count = src.pages().len();
    let mut out = Output::sized_for(file.size(0));
    let fonts = Fonts::new(&mut out, face);
    let font_refs = fonts.names.clone();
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
        // Draw in points: the overlay scales back to user units below.
        let u = g.user_unit;
        let (w, h) = ((g.x1 - g.x0) * u, (g.y1 - g.y0) * u);
        let view = if g.rotate % 180 == 0 { (w, h) } else { (h, w) };
        if let Some(text) = draw(index, count, view)? {
            let mut content = Content::new();
            content.transform(view_to_user(&g));
            if u != 1.0 {
                content.transform([1.0 / u, 0.0, 0.0, 1.0 / u, 0.0, 0.0]);
            }
            if state.is_some() {
                content.set_parameters(Name(b"G0"));
            }
            content.set_fill_gray(text.gray);
            draw_text(&mut content, &text);
            let content = content.finish();

            let xobject = out.alloc();
            let mut form = out.writer().form_xobject(xobject, &content);
            form.bbox(Rect::new(g.x0, g.y0, g.x1, g.y1));
            let mut resources = form.resources();
            let mut fonts = resources.fonts();
            for (i, &font) in font_refs.iter().enumerate() {
                fonts.pair(Name(font_name(i).as_bytes()), font);
            }
            drop(fonts);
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
    fonts.write(&mut out, face)?;
    let mut importer = out.importer(&src);
    importer.catalog();
    if declares_pdfa(&src) {
        // Unembedded standard fonts (and transparency, for watermarks) break
        // PDF/A conformance, so the copy mustn't claim it.
        importer.skip_catalog_entries(&[b"Metadata", b"OutputIntents"]);
    }
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

/// The objects of a face's fonts: one for a standard font, five per
/// embedded one.
pub(crate) struct Fonts {
    refs: Vec<pdf_font::Refs>,
    /// The font dictionaries, named `F0`, `F1`… in resources.
    pub(crate) names: Vec<pdf_writer::Ref>,
}

impl Fonts {
    pub(crate) fn new(out: &mut Output, face: &Face) -> Self {
        let refs: Vec<pdf_font::Refs> = match face {
            Face::Standard(_) => Vec::new(),
            _ => (0..face.font_count())
                .map(|_| pdf_font::Refs::new(|| out.alloc()))
                .collect(),
        };
        let names = match face {
            Face::Standard(_) => vec![out.alloc()],
            _ => refs.iter().map(|r| r.type0).collect(),
        };
        Self { refs, names }
    }

    /// Write the fonts, subset to what the face was made for.
    pub(crate) fn write(&self, out: &mut Output, face: &Face) -> Result<(), Error> {
        match face {
            Face::Standard(font) => {
                let font_ref = *self.names.first().ok_or(Error::BadRequest)?;
                out.writer()
                    .type1_font(font_ref)
                    .base_font(Name(font.base_name()))
                    .encoding_predefined(Name(b"WinAnsiEncoding"));
            }
            Face::Embedded {
                font,
                bold,
                subset,
                text,
            } => {
                let style = pdf_font::Style {
                    name: if *bold {
                        "DTGrotesk-Bold"
                    } else {
                        "DTGrotesk-Regular"
                    },
                    // Beyond the Adobe standard Latin set: glyphs are addressed by id.
                    flags: FontFlags::SYMBOLIC,
                    stem_v: if *bold { 140.0 } else { 80.0 },
                };
                let refs = *self.refs.first().ok_or(Error::BadRequest)?;
                pdf_font::write(out.writer(), refs, font, &style, subset, text);
            }
            Face::Shaped { fonts, bold, .. } => {
                for (i, (f, &refs)) in fonts.iter().zip(&self.refs).enumerate() {
                    let name = f.font.postscript_name().unwrap_or_else(|| font_name(i));
                    let style = pdf_font::Style {
                        name: &name,
                        flags: FontFlags::SYMBOLIC,
                        stem_v: if *bold { 140.0 } else { 80.0 },
                    };
                    pdf_font::write(out.writer(), refs, &f.font, &style, &f.subset, &f.text);
                }
            }
        }
        Ok(())
    }
}

/// Draw `text`: codes in font 0 as one string; a shaped line glyph by glyph,
/// each placed by its own text matrix, inside a span whose `ActualText` is
/// the line's text, so it copies whole and in reading order.
pub(crate) fn draw_text(content: &mut Content, text: &Text) {
    match &text.show {
        Show::Codes(bytes) => {
            content.begin_text();
            content.set_font(Name(b"F0"), text.size);
            content.set_text_matrix(text.matrix);
            content.show(Str(bytes));
            content.end_text();
        }
        Show::Glyphs {
            glyphs,
            text: actual,
        } => {
            content
                .begin_marked_content_with_properties(Name(b"Span"))
                .properties()
                .actual_text(TextStr(actual));
            content.begin_text();
            let [a, b, c, d, e, f] = text.matrix;
            let mut current = None;
            for &(font, id, x, y) in glyphs {
                if current != Some(font) {
                    content.set_font(Name(font_name(usize::from(font)).as_bytes()), text.size);
                    current = Some(font);
                }
                let (x, y) = (x * text.size, y * text.size);
                content.set_text_matrix([a, b, c, d, e + a * x + c * y, f + b * x + d * y]);
                content.show(Str(&id.to_be_bytes()));
            }
            content.end_text();
            content.end_marked_content();
        }
    }
}

/// Whether the document's XMP metadata identifies it as PDF/A.
pub(crate) fn declares_pdfa(src: &hayro_syntax::Pdf) -> bool {
    let xref = src.xref();
    xref.get::<hayro_syntax::object::Dict<'_>>(xref.root_id())
        .and_then(|root| root.get::<hayro_syntax::object::Stream<'_>>(b"Metadata"))
        .and_then(|xmp| xmp.decoded().ok())
        .is_some_and(|xmp| xmp.windows(11).any(|w| w == b"pdfaid:part"))
}

/// Matrix from displayed space to default user space. The viewer turns the
/// page clockwise by `/Rotate`, so the displayed bottom-left corner is the
/// user-space corner that ends up there.
pub(crate) fn view_to_user(g: &Geometry) -> [f32; 6] {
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
        font: None,
        shaped: None,
    };

    const DRAFT: Watermark<'static> = Watermark {
        text: "DRAFT",
        size: None,
        opacity: 0.3,
        diagonal: true,
        font: None,
        shaped: None,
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
        assert_eq!(expand("{n} of {total}", 7, 120), "7 of 120");
        assert_eq!(expand("{n}{n} {x} {", 0, 1), "00 {x} {");
        assert_eq!(expand("Стр. {n} из {total}", 3, 9), "Стр. 3 из 9");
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
            user_unit: 1.0,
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

    /// Font size and text matrix of a stamp's text.
    fn text_placement(stream: &str) -> (f32, [f32; 6]) {
        let before = |op: &str| -> Vec<f32> {
            let line = stream.lines().find(|l| l.ends_with(op)).unwrap();
            line.split(' ').filter_map(|t| t.parse().ok()).collect()
        };
        let size = before(" Tf")[0];
        let m = before(" Tm");
        (size, [m[0], m[1], m[2], m[3], m[4], m[5]])
    }

    #[test]
    fn shrinks_long_page_numbers_to_fit_between_the_margins() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        // 50 W's at 14 pt: about 660 pt, wider than any page here.
        let wide = "W".repeat(50);
        let template = &format!("{wide} {{n}}");
        let options = PageNumbers {
            template,
            size: 14.0,
            ..NUMBERS
        };
        let pdf = page_numbers(&f, &options).unwrap();
        let src = f.open(0).unwrap();
        let g = Geometry::of(&src, PageSpec::from(0)).unwrap();
        let w = g.x1 - g.x0;
        for stream in overlays(&pdf) {
            let (size, m) = text_placement(&stream);
            assert!(size < 14.0, "{size}");
            let width = Font::Helvetica.width(&encode(&format!("{wide} 1")).unwrap()) * size;
            assert!(
                m[4] >= NUMBERS.margin - 0.5 && m[4] + width <= w - NUMBERS.margin + 0.5,
                "{m:?}"
            );
        }
        // One size on every page: numbered 9 and 10, at a size where "… 9"
        // fits and "… 10" doesn't, both pages shrink alike.
        let wide = "W".repeat(30);
        let unit = |n: &str| Font::Helvetica.width(&encode(&format!("{wide} {n}")).unwrap());
        let room = w - 2.0 * NUMBERS.margin;
        let size = room / ((unit("9") + unit("10")) / 2.0);
        let options = PageNumbers {
            template: &format!("{wide} {{n}}"),
            start: 9,
            size,
            ..NUMBERS
        };
        let sizes: Vec<f32> = overlays(&page_numbers(&f, &options).unwrap())
            .iter()
            .map(|s| text_placement(s).0)
            .collect();
        assert_eq!(sizes.len(), 2);
        assert_eq!(sizes[0], sizes[1]);
        assert!(sizes[0] < size);
        // Never larger than asked, even below the floor.
        let tiny = PageNumbers {
            template: &format!("{} {{n}}", "W".repeat(400)),
            size: 2.0,
            ..NUMBERS
        };
        let (size, _) = text_placement(&overlays(&page_numbers(&f, &tiny).unwrap())[0]);
        assert!(size <= 2.0, "{size}");
        // Short text keeps its size.
        let (size, _) = text_placement(&overlays(&page_numbers(&f, &NUMBERS).unwrap())[0]);
        assert_eq!(size, NUMBERS.size);
    }

    #[test]
    fn fitted_watermark_stays_on_the_page() {
        // Short and long texts, horizontal and diagonal, on a portrait page
        // and on pages displayed landscape (the fixture's /Rotate 90).
        for (fixture_name, text, diagonal, size) in [
            ("inherited-3p.pdf", "I", false, None),
            ("inherited-3p.pdf", "A", true, None),
            ("text-2p.pdf", "OK", true, None),
            ("text-2p.pdf", "CONFIDENTIAL DRAFT", true, Some(900.0)),
        ] {
            let f = Files::from_vecs(vec![fixture(fixture_name)]);
            let src = f.open(0).unwrap();
            let g = Geometry::of(&src, PageSpec::from(0)).unwrap();
            let (w, h) = (g.x1 - g.x0, g.y1 - g.y0);
            let (w, h) = if g.rotate % 180 == 0 { (w, h) } else { (h, w) };
            let options = Watermark {
                text,
                diagonal,
                size,
                ..DRAFT
            };
            let pdf = watermark(&f, &options).unwrap();
            let (size, [a, b, c, d, e, f]) = text_placement(&overlays(&pdf)[0]);
            let width = Font::HelveticaBold.width(&encode(text).unwrap()) * size;
            for (x, y) in [
                (0.0, 0.0),
                (width, 0.0),
                (0.0, CAP_HEIGHT * size),
                (width, CAP_HEIGHT * size),
            ] {
                let (px, py) = (a * x + c * y + e, b * x + d * y + f);
                assert!(
                    (-0.5..=w + 0.5).contains(&px) && (-0.5..=h + 0.5).contains(&py),
                    "{text:?} corner ({px}, {py}) outside {w}×{h}"
                );
            }
        }
    }

    #[test]
    fn drops_the_pdfa_claim_but_keeps_other_entries() {
        let xmp =
            "<x:xmpmeta><rdf:Description pdfaid:part=\"2\" pdfaid:conformance=\"B\"/></x:xmpmeta>";
        let src = crate::test_util::build(&[
            "<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R /OutputIntents [] /PageMode /UseOutlines >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R >>",
            &crate::test_util::stream(xmp),
        ]);
        let f = Files::from_vecs(vec![src]);
        let pdf = watermark(&f, &DRAFT).unwrap();
        qpdf_check(&pdf);
        let doc = hayro_syntax::Pdf::new(pdf).unwrap();
        let root = doc
            .xref()
            .get::<hayro_syntax::object::Dict<'_>>(doc.xref().root_id())
            .unwrap();
        assert!(root.contains_key(b"PageMode"));
        assert!(!root.contains_key(b"Metadata") && !root.contains_key(b"OutputIntents"));
    }

    #[test]
    fn sizes_are_points_whatever_the_user_unit() {
        let src = crate::test_util::build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 240] /UserUnit 4 >>",
        ]);
        let f = Files::from_vecs(vec![src]);
        let pdf = page_numbers(&f, &NUMBERS).unwrap();
        qpdf_check(&pdf);
        let stream = &overlays(&pdf)[0];
        // Laid out on a 1200×960 pt page, then scaled to user units.
        assert!(stream.contains("0.25 0 0 0.25 0 0 cm"), "{stream}");
        let (_, m) = text_placement(stream);
        assert_eq!(m[5], NUMBERS.margin);
    }

    fn bundled_font(name: &str) -> Vec<u8> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../web/src/platform/fonts")
            .join(format!("{name}.woff"));
        std::fs::read(&path).unwrap()
    }

    #[test]
    fn names_a_font_only_for_text_helvetica_cannot_show() {
        assert_eq!(stamp_font("Page {n} — £3, café", false), None);
        assert_eq!(stamp_font("Strona {n} z {total}", false), None);
        assert_eq!(stamp_font("Ł", false), Some("liberation-sans-regular-ext"));
        assert_eq!(
            stamp_font("ΠΡΟΣΧΕΔΙΟ", true),
            Some("liberation-sans-bold-ext")
        );
    }

    #[test]
    fn stamps_text_in_an_embedded_font() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let regular = bundled_font("liberation-sans-regular-ext");
        let numbers = PageNumbers {
            template: "Стр. {n} из {total}",
            font: Some(&regular),
            ..NUMBERS
        };
        let pdf = page_numbers(&f, &numbers).unwrap();
        qpdf_check(&pdf);
        let has = |pdf: &[u8], s: &[u8]| pdf.windows(s.len()).any(|w| w == s);
        assert!(has(&pdf, b"+DTGrotesk-Regular"));
        assert!(has(&pdf, b"/FontFile2"));
        assert!(!has(&pdf, b"/Helvetica"));
        // Two bytes a character: glyph ids.
        assert!(overlays(&pdf)[1].contains("Tj"));

        let bold = bundled_font("liberation-sans-bold-ext");
        let mark = Watermark {
            text: "Bản nháp",
            font: Some(&bold),
            ..DRAFT
        };
        let pdf = watermark(&f, &mark).unwrap();
        qpdf_check(&pdf);
        assert!(has(&pdf, b"+DTGrotesk-Bold"));
        assert_eq!(page_count(&pdf), 2);
    }

    /// `texts` shaped with the bundled fonts the shape engine picks.
    fn shaped(texts: &[String], bold: bool) -> (Vec<Vec<u8>>, Vec<u8>) {
        let names = pdf_font::scripts::fonts_for(&texts.join("\n"), bold);
        let files: Vec<Vec<u8>> = names.iter().map(|n| bundled_font(n)).collect();
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let lines: Vec<&str> = texts.iter().map(String::as_str).collect();
        let (lines, used) = text_shape::shape(&refs, &lines, None).unwrap();
        let files = used.iter().map(|&i| files[i].clone()).collect();
        (files, lines.encode())
    }

    #[test]
    fn stamps_shaped_text_glyph_by_glyph() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let has = |pdf: &[u8], s: &[u8]| pdf.windows(s.len()).any(|w| w == s);
        let template = "पृष्ठ {n} / {total}";
        let texts = page_texts(template, 1, 0, 2);
        assert_eq!(texts, ["पृष्ठ 1 / 2", "पृष्ठ 2 / 2"]);
        let (files, lines) = shaped(&texts, false);
        let fonts: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let numbers = PageNumbers {
            template,
            shaped: Some(Shaped {
                fonts: &fonts,
                lines: &lines,
            }),
            ..NUMBERS
        };
        let pdf = page_numbers(&f, &numbers).unwrap();
        qpdf_check(&pdf);
        assert!(has(&pdf, b"+NotoSansDevanagari-Regular"));
        let overlay = &overlays(&pdf)[1];
        // The line's text, for copying, around one placed glyph after another.
        assert!(
            overlay.contains("/ActualText") && overlay.contains("BDC") && overlay.contains("EMC")
        );
        assert!(overlay.matches(" Tm").count() >= 4);

        let texts = ["مسودة سرية".to_owned()];
        let (files, lines) = shaped(&texts, true);
        let fonts: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let mark = Watermark {
            text: &texts[0],
            shaped: Some(Shaped {
                fonts: &fonts,
                lines: &lines,
            }),
            ..DRAFT
        };
        let pdf = watermark(&f, &mark).unwrap();
        qpdf_check(&pdf);
        assert!(has(&pdf, b"+NotoSansArabic-Bold"));
        assert_eq!(page_count(&pdf), 2);

        // Lines that don't match the pages, or don't read, are refused.
        let one = PageNumbers {
            shaped: Some(Shaped {
                fonts: &fonts,
                lines: &lines,
            }),
            ..NUMBERS
        };
        assert_eq!(page_numbers(&f, &one), Err(Error::BadRequest));
        let damaged = Watermark {
            shaped: Some(Shaped {
                fonts: &fonts,
                lines: &lines[..lines.len() - 1],
            }),
            ..mark
        };
        assert_eq!(watermark(&f, &damaged), Err(Error::BadRequest));
        assert!(needs_shaping("مسودة") && !needs_shaping("Стр. {n}"));
    }

    #[test]
    fn validates_input() {
        let f = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        // Text Helvetica can't show needs the font stamp_font names.
        let cyrillic = PageNumbers {
            template: "Стр. {n}",
            ..NUMBERS
        };
        assert_eq!(page_numbers(&f, &cyrillic), Err(Error::BadRequest));
        let font = bundled_font("liberation-sans-regular-ext");
        let hindi = PageNumbers {
            template: "पृष्ठ {n}",
            font: Some(&font),
            ..NUMBERS
        };
        assert_eq!(page_numbers(&f, &hindi), Err(Error::UnsupportedText));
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
