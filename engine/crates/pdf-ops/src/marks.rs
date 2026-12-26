//! Marks: text, ticks, crosses and pictures placed on pages, as a person
//! filling a document by hand would (dates, names, signatures).
//!
//! Each marked page gets a Form XObject overlay (see [`PageSpec::overlay`]),
//! as stamps do, so marks become part of the page. Positions are in points
//! in the page's displayed space, from its top-left corner: what a viewer
//! shows, whatever the page's rotation or crop box. Text uses the stamp
//! fonts (Helvetica, the bundled Liberation Sans, or text shaped by the
//! shape engine); pictures are embedded as images to PDF embeds them.

use crate::stamp::{
    declares_pdfa, draw_text, font_name, valid_size, view_to_user, Face, Fonts, Shaped, Show, Text,
};
use crate::{Error, Files, Geometry, Image, Output, PageSpec};
use pdf_image::orientation_matrix;
use pdf_writer::types::{LineCapStyle, LineJoinStyle};
use pdf_writer::{Content, Name, Rect, Ref};

/// What a mark draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarkKind<'a> {
    /// Text at the rectangle's top-left corner, at `size` points, lines
    /// split at `\n`. The first baseline is [`ASCENT`] × size below the top,
    /// and lines are [`LINE_HEIGHT`] × size apart, as a CSS box in Arial or
    /// Liberation Sans at `line-height: normal`, so a page can preview it.
    Text { text: &'a str, size: f32 },
    /// A check mark filling the rectangle.
    Check,
    /// A cross filling the rectangle.
    Cross,
    /// Picture `n` of [`Marks::pictures`] (a signature, a stamp) stretched
    /// to the rectangle. Marks can share a picture: it is embedded once.
    Picture(usize),
}

/// One mark, on page `page` (0-based), in rectangle `[x, y, width, height]`
/// (points, displayed space, from the top-left), in `color` (RGB, 0 to 1;
/// pictures keep their own colours).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark<'a> {
    pub page: usize,
    pub rect: [f32; 4],
    pub color: [f32; 3],
    pub kind: MarkKind<'a>,
}

/// Marks to place, with the font their text needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marks<'a> {
    pub marks: &'a [Mark<'a>],
    /// The pictures picture marks draw.
    pub pictures: &'a [Image<'a>],
    /// The file [`crate::stamp_font`] names for the text of all marks
    /// together, if it names one.
    pub font: Option<&'a [u8]>,
    /// For text that [`crate::needs_shaping`]: every text mark's
    /// [`text_lines`], in order, shaped.
    pub shaped: Option<Shaped<'a>>,
}

/// First baseline below the top of a text mark, per point of size: the
/// ascent of Arial and Liberation Sans, below half the line gap, as CSS
/// splits it above and below a line ((1854 + 67/2)/2048).
pub const ASCENT: f32 = 0.9216;
/// Distance between text lines per point of size: ascent, descent and line
/// gap of Arial and Liberation Sans ((1854 + 434 + 67)/2048).
pub const LINE_HEIGHT: f32 = 1.15;

/// The lines of a text mark's text: split at `\n`, tabs as spaces, other
/// control characters dropped. Every text mark's lines, in mark order, are
/// what the shape engine shapes for [`Marks::shaped`], and what the font
/// must hold.
pub fn text_lines(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| {
            line.chars()
                .map(|c| if c == '\t' { ' ' } else { c })
                .filter(|c| !c.is_control())
                .collect()
        })
        .collect()
}

/// Copy the document with `marks` drawn on its pages. Bookmarks, forms and
/// other document-level entries are kept.
///
/// Errors: [`Error::NoInput`], the file's open error, [`Error::BadRequest`]
/// for no marks, a rectangle, size or colour out of range, empty text, or
/// shaped lines that don't match the text, or a picture that isn't there,
/// [`Error::PageOutOfRange`] for a page past the end,
/// [`Error::InvalidImage`] (`index`: the picture's) for a picture that
/// can't be embedded, and as for stamps for the font.
pub fn place_marks(file: &Files, marks: &Marks<'_>) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    if marks.marks.is_empty() {
        return Err(Error::BadRequest);
    }
    let src = file.open(0)?;
    let count = src.pages().len();
    for mark in marks.marks {
        check(mark, count, marks.pictures.len())?;
    }
    let lines: Vec<Vec<String>> = marks
        .marks
        .iter()
        .map(|m| match m.kind {
            MarkKind::Text { text, .. } => text_lines(text),
            _ => Vec::new(),
        })
        .collect();
    let face = match &marks.shaped {
        Some(shaped) => Face::shaped(shaped, false)?,
        None => Face::for_text(&lines.concat().concat(), false, marks.font)?,
    };
    if let Face::Shaped { lines: shaped, .. } = &face {
        if shaped.lines.len() != lines.iter().map(Vec::len).sum::<usize>() {
            return Err(Error::BadRequest);
        }
    }

    let mut out = Output::sized_for(file.size(0));
    let fonts = Fonts::new(&mut out, &face);
    // Shaped lines are numbered across marks, in order.
    let mut line_index = 0;
    let mut texts: Vec<Vec<Text>> = Vec::with_capacity(marks.marks.len());
    for (mark, lines) in marks.marks.iter().zip(lines) {
        let MarkKind::Text { size, .. } = mark.kind else {
            texts.push(Vec::new());
            continue;
        };
        let [x, y, ..] = mark.rect;
        let mut drawn = Vec::new();
        for (i, line) in lines.into_iter().enumerate() {
            let show = match &face {
                Face::Shaped { .. } => face.shaped_line(line_index, line)?.0,
                _ => Show::Codes(face.encode(&line)),
            };
            line_index += 1;
            let baseline = y + size * (ASCENT + LINE_HEIGHT * i as f32);
            drawn.push(Text {
                show,
                size,
                gray: 0.0,
                // Displayed space from the top: flipped below.
                matrix: [1.0, 0.0, 0.0, 1.0, x, baseline],
            });
        }
        texts.push(drawn);
    }

    // Each picture is written once, when a mark first draws it: its object
    // and EXIF orientation.
    let mut written: Vec<Option<(Ref, u8)>> = vec![None; marks.pictures.len()];
    let mut specs: Vec<PageSpec> = (0..count).map(PageSpec::from).collect();
    for (index, spec) in specs.iter_mut().enumerate() {
        let on_page: Vec<(usize, &Mark<'_>)> = marks
            .marks
            .iter()
            .enumerate()
            .filter(|(_, m)| m.page == index)
            .collect();
        if on_page.is_empty() {
            continue;
        }
        let Some(g) = Geometry::of(&src, *spec) else {
            continue;
        };
        let u = g.user_unit;
        let (w, h) = ((g.x1 - g.x0) * u, (g.y1 - g.y0) * u);
        let view_height = if g.rotate % 180 == 0 { h } else { w };

        let mut content = Content::new();
        content.transform(view_to_user(&g));
        if u != 1.0 {
            content.transform([1.0 / u, 0.0, 0.0, 1.0 / u, 0.0, 0.0]);
        }
        // Pictures this page draws, named `I` and their index.
        let mut pictures: Vec<(usize, Ref)> = Vec::new();
        for (at, mark) in on_page {
            let [x, y, mw, mh] = mark.rect;
            // Bottom-left corner, in displayed space from the bottom.
            let bottom = view_height - y - mh;
            let [r, gr, b] = mark.color;
            content.save_state();
            match mark.kind {
                MarkKind::Text { .. } => {
                    content.set_fill_rgb(r, gr, b);
                    // Each drawn once: flipped from the top in place.
                    for text in texts.get_mut(at).into_iter().flatten() {
                        if let Some(f) = text.matrix.get_mut(5) {
                            *f = view_height - *f;
                        }
                        draw_text(&mut content, text);
                    }
                }
                MarkKind::Check | MarkKind::Cross => {
                    content.set_stroke_rgb(r, gr, b);
                    stroke(&mut content, &mark.kind, x, bottom, mw, mh);
                }
                MarkKind::Picture(n) => {
                    let (id, orientation) = match written.get(n).copied().flatten() {
                        Some(done) => done,
                        None => {
                            let image = marks.pictures.get(n).ok_or(Error::BadRequest)?;
                            let id = out.alloc();
                            let info = pdf_image::write(&mut out, id, image)
                                .ok_or(Error::InvalidImage { index: n })?;
                            if let Some(slot) = written.get_mut(n) {
                                *slot = Some((id, info.orientation));
                            }
                            (id, info.orientation)
                        }
                    };
                    if !pictures.iter().any(|&(p, _)| p == n) {
                        pictures.push((n, id));
                    }
                    content.transform(orientation_matrix(orientation, x, bottom, mw, mh));
                    content.x_object(Name(format!("I{n}").as_bytes()));
                }
            }
            content.restore_state();
        }
        let content = content.finish();

        let xobject = out.alloc();
        let mut form = out.writer().form_xobject(xobject, &content);
        form.bbox(Rect::new(g.x0, g.y0, g.x1, g.y1));
        let mut resources = form.resources();
        let mut font_dict = resources.fonts();
        for (i, &font) in fonts.names.iter().enumerate() {
            font_dict.pair(Name(font_name(i).as_bytes()), font);
        }
        drop(font_dict);
        let mut x_objects = resources.x_objects();
        for &(n, picture) in &pictures {
            x_objects.pair(Name(format!("I{n}").as_bytes()), picture);
        }
        drop(x_objects);
        drop(resources);
        drop(form);
        spec.overlay = Some(xobject);
    }
    fonts.write(&mut out, &face)?;
    let mut importer = out.importer(&src);
    importer.catalog();
    if declares_pdfa(&src) {
        // Unembedded Helvetica breaks PDF/A conformance, so the copy
        // mustn't claim it, as for stamps.
        importer.skip_catalog_entries(&[b"Metadata", b"OutputIntents"]);
    }
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

/// The largest side of a mark, in points (the largest page, Annex C).
const MAX_SIDE: f32 = 14_400.0;

fn check(mark: &Mark<'_>, count: usize, pictures: usize) -> Result<(), Error> {
    if mark.page >= count {
        return Err(Error::PageOutOfRange {
            page: mark.page,
            count,
        });
    }
    let [x, y, w, h] = mark.rect;
    let place = |v: f32| v.is_finite() && v.abs() <= MAX_SIDE;
    let side = |v: f32| v.is_finite() && (0.0..=MAX_SIDE).contains(&v);
    let colour = mark.color.iter().all(|c| (0.0..=1.0).contains(c));
    let shape = match mark.kind {
        MarkKind::Text { text, size } => valid_size(size) && !text.trim().is_empty(),
        MarkKind::Picture(n) => n < pictures && w > 0.0 && h > 0.0,
        _ => w > 0.0 && h > 0.0,
    };
    if place(x) && place(y) && side(w) && side(h) && colour && shape {
        Ok(())
    } else {
        Err(Error::BadRequest)
    }
}

/// A check mark or a cross filling the `w` × `h` box at (`x`, `y`), its
/// stroke an eighth of the shorter side, with round ends.
fn stroke(content: &mut Content, kind: &MarkKind<'_>, x: f32, y: f32, w: f32, h: f32) {
    let width = (w.min(h) / 8.0).max(0.5);
    let inset = width / 2.0;
    let (x0, y0, x1, y1) = (x + inset, y + inset, x + w - inset, y + h - inset);
    let (w, h) = (x1 - x0, y1 - y0);
    content.set_line_width(width);
    content.set_line_cap(LineCapStyle::RoundCap);
    content.set_line_join(LineJoinStyle::RoundJoin);
    if matches!(kind, MarkKind::Cross) {
        content.move_to(x0, y0);
        content.line_to(x1, y1);
        content.move_to(x0, y1);
        content.line_to(x1, y0);
    } else {
        // Down from the left, to a point a third across, then up to the
        // top right.
        content.move_to(x0, y0 + h * 0.5);
        content.line_to(x0 + w * 0.35, y0);
        content.line_to(x1, y1);
    }
    content.stroke();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{fixture, page_count, qpdf_check, zlib_stored};

    const BLACK: [f32; 3] = [0.0, 0.0, 0.0];

    fn text(page: usize, text: &str) -> Mark<'_> {
        Mark {
            page,
            rect: [72.0, 100.0, 0.0, 0.0],
            color: BLACK,
            kind: MarkKind::Text { text, size: 12.0 },
        }
    }

    fn mark(page: usize, kind: MarkKind<'_>) -> Mark<'_> {
        Mark {
            page,
            rect: [72.0, 200.0, 20.0, 20.0],
            color: BLACK,
            kind,
        }
    }

    fn place(file: Vec<u8>, marks: &[Mark<'_>]) -> Result<Vec<u8>, Error> {
        place_with(file, marks, &[])
    }

    fn place_with(
        file: Vec<u8>,
        marks: &[Mark<'_>],
        pictures: &[Image<'_>],
    ) -> Result<Vec<u8>, Error> {
        let marks = Marks {
            marks,
            pictures,
            font: None,
            shaped: None,
        };
        place_marks(&Files::from_vecs(vec![file]), &marks)
    }

    /// The decoded overlay stream of each marked page.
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

    fn bundled_font(name: &str) -> Vec<u8> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../web/src/platform/fonts")
            .join(format!("{name}.woff"));
        std::fs::read(path).unwrap()
    }

    #[test]
    fn places_text_lines_from_the_top() {
        let pdf = place(
            fixture("text-2p.pdf"),
            &[text(1, "Ada Lovelace\n26 Dec 2026")],
        )
        .unwrap();
        qpdf_check(&pdf);
        assert_eq!(page_count(&pdf), 2);
        let overlay = overlays(&pdf);
        assert_eq!(overlay.len(), 1, "only the page marked");
        assert!(
            overlay[0].contains("(Ada Lovelace) Tj") && overlay[0].contains("(26 Dec 2026) Tj")
        );
        // The fixture's pages are A4: the first baseline is the ascent below
        // y = 100, the second a line further.
        let baselines: Vec<f32> = overlay[0]
            .lines()
            .filter(|l| l.starts_with("1 0 0 1 72 ") && l.ends_with(" Tm"))
            .filter_map(|l| l.split(' ').nth(5)?.parse().ok())
            .collect();
        let first = 841.89 - (100.0 + 12.0 * ASCENT);
        let expected = [first, first - 12.0 * LINE_HEIGHT];
        assert_eq!(baselines.len(), 2, "{}", overlay[0]);
        for (got, want) in baselines.iter().zip(expected) {
            assert!((got - want).abs() < 0.01, "{got} vs {want}");
        }
    }

    #[test]
    fn draws_ticks_and_crosses_in_colour() {
        let blue = [0.1, 0.2, 0.6];
        let tick = Mark {
            color: blue,
            ..mark(0, MarkKind::Check)
        };
        let pdf = place(fixture("text-2p.pdf"), &[tick, mark(0, MarkKind::Cross)]).unwrap();
        qpdf_check(&pdf);
        let overlay = &overlays(&pdf)[0];
        assert!(overlay.contains("0.1 0.2 0.6 RG"));
        assert_eq!(overlay.matches("\nS\n").count(), 2, "two strokes");
        assert_eq!(overlay.matches(" m\n").count(), 3, "a tick, then a cross");
    }

    #[test]
    fn places_pictures_with_their_transparency() {
        // A drawn signature: samples with alpha, as the page decodes them.
        let (rgb, alpha) = (zlib_stored(&[0, 0, 0, 0, 0, 0]), zlib_stored(&[255, 0]));
        let signature = Image::Samples {
            width: 2,
            height: 1,
            rgb: &rgb,
            alpha: Some(&alpha),
        };
        let pdf = place_with(
            fixture("text-2p.pdf"),
            &[mark(0, MarkKind::Picture(0))],
            &[signature],
        )
        .unwrap();
        qpdf_check(&pdf);
        let overlay = &overlays(&pdf)[0];
        // Stretched to the 20 × 20 box, its bottom 200 + 20 below the top.
        assert!(
            overlay.contains("20 0 0 20 72 621.8898 cm") && overlay.contains("/I0 Do"),
            "{overlay}"
        );
        assert!(pdf.windows(6).any(|w| w == b"/SMask"));

        // A photo turned by its EXIF orientation is drawn upright.
        let photo = fixture("photo-exif6.jpg");
        let pdf = place_with(
            fixture("text-2p.pdf"),
            &[mark(0, MarkKind::Picture(0))],
            &[Image::Encoded(&photo)],
        )
        .unwrap();
        assert!(overlays(&pdf)[0].contains("0 -20 20 0 72 641.8898 cm"));

        let png = fixture("rgba.png");
        // A PNG with alpha must arrive decoded, as samples.
        let bad = [mark(0, MarkKind::Check), mark(0, MarkKind::Picture(1))];
        let pictures = [Image::Encoded(&photo), Image::Encoded(&png)];
        assert_eq!(
            place_with(fixture("text-2p.pdf"), &bad, &pictures),
            Err(Error::InvalidImage { index: 1 })
        );
        // A picture that isn't there.
        assert_eq!(
            place_with(
                fixture("text-2p.pdf"),
                &[mark(0, MarkKind::Picture(2))],
                &pictures
            ),
            Err(Error::BadRequest)
        );
    }

    #[test]
    fn embeds_a_shared_picture_once() {
        let photo = fixture("gray.jpg");
        let marks = [
            mark(0, MarkKind::Picture(0)),
            mark(1, MarkKind::Picture(0)),
            mark(1, MarkKind::Picture(0)),
        ];
        let pdf = place_with(fixture("text-2p.pdf"), &marks, &[Image::Encoded(&photo)]).unwrap();
        qpdf_check(&pdf);
        let images = pdf.windows(14).filter(|w| *w == b"/Subtype/Image").count();
        assert_eq!(images, 1);
        let overlay = overlays(&pdf);
        assert_eq!(overlay[1].matches("/I0 Do").count(), 2);
    }

    #[test]
    fn places_marks_upright_on_rotated_pages() {
        // Pages inheriting /Rotate 90: displayed space turns onto user space.
        let pdf = place(fixture("inherited-3p.pdf"), &[mark(2, MarkKind::Check)]).unwrap();
        qpdf_check(&pdf);
        let overlay = overlays(&pdf);
        assert_eq!(overlay.len(), 1);
        assert!(overlay[0].starts_with("0 1 -1 0 "));
    }

    #[test]
    fn draws_other_scripts_in_the_bundled_font() {
        let font = bundled_font("liberation-sans-regular-ext");
        let marks = [text(0, "Иван Петров")];
        assert_eq!(
            crate::stamp_font(&text_lines("Иван Петров").concat(), false),
            Some("liberation-sans-regular-ext")
        );
        let options = Marks {
            marks: &marks,
            pictures: &[],
            font: Some(&font),
            shaped: None,
        };
        let pdf = place_marks(&Files::from_vecs(vec![fixture("text-2p.pdf")]), &options).unwrap();
        qpdf_check(&pdf);
        assert!(pdf.windows(10).any(|w| w == b"/FontFile2"));
        // Without the font, refused.
        assert_eq!(
            place(fixture("text-2p.pdf"), &marks),
            Err(Error::BadRequest)
        );
    }

    #[test]
    fn draws_shaped_text_line_by_line() {
        let marks = [
            text(0, "नमस्ते"),
            mark(0, MarkKind::Check),
            text(1, "مرحبا\nسلام"),
        ];
        let lines: Vec<String> = ["नमस्ते", "مرحبا\nسلام"]
            .iter()
            .flat_map(|t| text_lines(t))
            .collect();
        assert_eq!(lines, ["नमस्ते", "مرحبا", "سلام"]);
        assert_eq!(text_lines("a\tb\r\nc"), ["a b", "c"]);
        let names = pdf_font::scripts::fonts_for(&lines.join("\n"), false);
        let files: Vec<Vec<u8>> = names.iter().map(|n| bundled_font(n)).collect();
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let strs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (shaped, used) = text_shape::shape(&refs, &strs, None).unwrap();
        let files: Vec<Vec<u8>> = used.iter().map(|&i| files[i].clone()).collect();
        let fonts: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let encoded = shaped.encode();
        let options = Marks {
            marks: &marks,
            pictures: &[],
            font: None,
            shaped: Some(Shaped {
                fonts: &fonts,
                lines: &encoded,
            }),
        };
        let file = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let pdf = place_marks(&file, &options).unwrap();
        qpdf_check(&pdf);
        let overlay = overlays(&pdf);
        assert_eq!(
            overlay[1].matches("/ActualText").count(),
            2,
            "a span per line"
        );

        // Lines that don't match the marks are refused.
        let fewer = Marks {
            marks: &marks[..2],
            ..options
        };
        assert_eq!(place_marks(&file, &fewer), Err(Error::BadRequest));
    }

    #[test]
    fn keeps_the_form_and_drops_the_pdfa_claim() {
        let pdf = crate::test_util::build(&[
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] >> /Metadata 4 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] >>",
            &crate::test_util::stream("<pdfaid:part>2</pdfaid:part>"),
        ]);
        let out = place(pdf, &[mark(0, MarkKind::Cross)]).unwrap();
        qpdf_check(&out);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("/AcroForm") && !text.contains("pdfaid"));
    }

    #[test]
    fn validates_marks() {
        let file = || fixture("text-2p.pdf");
        assert_eq!(place(file(), &[]), Err(Error::BadRequest));
        assert_eq!(
            place(file(), &[mark(2, MarkKind::Check)]),
            Err(Error::PageOutOfRange { page: 2, count: 2 })
        );
        let flat = Mark {
            rect: [0.0, 0.0, 0.0, 10.0],
            ..mark(0, MarkKind::Check)
        };
        let off = Mark {
            rect: [f32::NAN, 0.0, 10.0, 10.0],
            ..mark(0, MarkKind::Cross)
        };
        let bright = Mark {
            color: [1.5, 0.0, 0.0],
            ..mark(0, MarkKind::Check)
        };
        let tiny = Mark {
            kind: MarkKind::Text {
                text: "x",
                size: 0.0,
            },
            ..text(0, "")
        };
        for bad in [flat, off, bright, tiny, text(0, "  ")] {
            assert_eq!(place(file(), &[bad]), Err(Error::BadRequest), "{bad:?}");
        }
        assert_eq!(
            place_marks(
                &Files::from_vecs(vec![]),
                &Marks {
                    marks: &[],
                    pictures: &[],
                    font: None,
                    shaped: None
                }
            ),
            Err(Error::NoInput)
        );
    }
}
