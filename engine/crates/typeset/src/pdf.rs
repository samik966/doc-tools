//! Writing laid-out pages as PDF. Each face becomes a Type 0 font with a
//! subset TrueType (`CIDFontType2`) program, glyph ids as character codes
//! (`Identity-H`) and a `ToUnicode` map, so text can be selected and searched.
//!
//! Streams are written uncompressed; the caller compresses the result.

use crate::font::FaceId;
use crate::layout::{Fonts, Layout, Page};
use crate::Error;
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use std::collections::{BTreeMap, BTreeSet};

/// Allocates object ids.
struct Ids(i32);

impl Ids {
    fn next(&mut self) -> Ref {
        self.0 += 1;
        Ref::new(self.0)
    }
}

/// Six capital letters naming a subset, as PDF requires: derived from the
/// face and its glyphs, so the output is reproducible.
fn subset_tag(face: FaceId, glyphs: &BTreeSet<u16>) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let bytes = face
        .postscript_name()
        .into_bytes()
        .into_iter()
        .chain(glyphs.iter().flat_map(|g| g.to_be_bytes()));
    for byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    (0..6)
        .map(|i| char::from(b'A' + ((hash >> (i * 8)) % 26) as u8))
        .collect()
}

fn rgb([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    )
}

/// Write the pages as a PDF.
pub fn write(layout: &Layout, fonts: &Fonts, title: Option<&str>) -> Result<Vec<u8>, Error> {
    let mut pdf = Pdf::new();
    let mut ids = Ids(0);
    let catalog = ids.next();
    let tree = ids.next();

    // Fonts: one resource name per face, shared by all pages.
    let mut names: BTreeMap<FaceId, (String, Ref)> = BTreeMap::new();
    for (index, (&face, text)) in layout.text.iter().enumerate() {
        let font = fonts
            .get_face(face)
            .ok_or_else(|| Error::MissingFont(face.file_name(false)))?;
        let glyphs: BTreeSet<u16> = text.keys().copied().chain([0]).collect();
        let program = font
            .subset(&glyphs)
            .ok_or_else(|| Error::BadFont(face.file_name(false)))?;
        let base = format!("{}+{}", subset_tag(face, &glyphs), face.postscript_name());
        let (type0, cid, descriptor, file, cmap) =
            (ids.next(), ids.next(), ids.next(), ids.next(), ids.next());
        let units = |v: i16| f32::from(v) * 1000.0 / f32::from(font.units_per_em);

        pdf.type0_font(type0)
            .base_font(Name(base.as_bytes()))
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(cmap);
        let mut cid_font = pdf.cid_font(cid);
        cid_font
            .subtype(CidFontType::Type2)
            .base_font(Name(base.as_bytes()))
            .system_info(SystemInfo {
                registry: Str(b"Adobe"),
                ordering: Str(b"Identity"),
                supplement: 0,
            })
            .font_descriptor(descriptor)
            .cid_to_gid_map_predefined(Name(b"Identity"))
            .default_width(units(font.advance(0) as i16));
        let mut widths = cid_font.widths();
        for &glyph in &glyphs {
            widths.consecutive(
                glyph,
                [f32::from(font.advance(glyph)) * 1000.0 / f32::from(font.units_per_em)],
            );
        }
        widths.finish();
        cid_font.finish();

        // Symbolic: the fonts reach beyond the Adobe standard Latin set
        // (ISO 32000-1, Table 123); glyphs are addressed by id anyway.
        let mut flags = FontFlags::SYMBOLIC;
        if face.italic {
            flags |= FontFlags::ITALIC;
        }
        if face.family.serif() {
            flags |= FontFlags::SERIF;
        }
        if face.family.fixed_pitch() {
            flags |= FontFlags::FIXED_PITCH;
        }
        let [x0, y0, x1, y1] = font.bbox;
        pdf.font_descriptor(descriptor)
            .name(Name(base.as_bytes()))
            .flags(flags)
            .bbox(Rect::new(units(x0), units(y0), units(x1), units(y1)))
            .italic_angle(font.italic_angle)
            .ascent(units(font.ascender))
            .descent(units(font.descender))
            .cap_height(units(font.cap_height))
            .stem_v(if face.bold { 140.0 } else { 80.0 })
            .font_file2(file);
        pdf.stream(file, &program)
            .pair(Name(b"Length1"), program.len() as i32);

        let mut unicode = UnicodeCmap::new(
            Name(b"Custom"),
            SystemInfo {
                registry: Str(b"Adobe"),
                ordering: Str(b"UCS"),
                supplement: 0,
            },
        );
        // .notdef stands for every missing character: it maps to none of them.
        for (&glyph, &ch) in text.iter().filter(|(&glyph, _)| glyph != 0) {
            unicode.pair(glyph, ch);
        }
        pdf.cmap(cmap, &unicode.finish());
        names.insert(face, (format!("F{index}"), type0));
    }

    let page_ids: Vec<(Ref, Ref)> = layout
        .pages
        .iter()
        .map(|_| (ids.next(), ids.next()))
        .collect();
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree)
        .kids(page_ids.iter().map(|&(page, _)| page))
        .count(page_ids.len() as i32);
    for (page, &(page_id, content_id)) in layout.pages.iter().zip(&page_ids) {
        let mut writer = pdf.page(page_id);
        writer
            .parent(tree)
            .media_box(Rect::new(0.0, 0.0, page.width, page.height))
            .contents(content_id);
        let mut resources = writer.resources();
        let mut font_dict = resources.fonts();
        for (name, id) in names.values() {
            font_dict.pair(Name(name.as_bytes()), *id);
        }
        font_dict.finish();
        resources.finish();
        writer.finish();
        pdf.stream(content_id, &content(page, &names));
    }
    if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
        pdf.document_info(ids.next()).title(TextStr(title.trim()));
    }
    Ok(pdf.finish())
}

/// A page's content stream: backgrounds and lines first, then the text.
fn content(page: &Page, names: &BTreeMap<FaceId, (String, Ref)>) -> Vec<u8> {
    let mut content = Content::new();
    for rect in &page.rects {
        let (r, g, b) = rgb(rect.color);
        content.set_fill_rgb(r, g, b);
        content.rect(
            rect.x,
            page.height - rect.y - rect.height,
            rect.width,
            rect.height,
        );
        content.fill_nonzero();
    }
    if !page.runs.is_empty() {
        content.begin_text();
        let mut spacing = 0.0;
        for run in &page.runs {
            let Some((name, _)) = names.get(&run.face) else {
                continue;
            };
            let (r, g, b) = rgb(run.color);
            content.set_font(Name(name.as_bytes()), run.size);
            content.set_fill_rgb(r, g, b);
            if run.char_spacing != spacing {
                spacing = run.char_spacing;
                content.set_char_spacing(spacing);
            }
            content.set_text_matrix([1.0, 0.0, 0.0, 1.0, run.x, page.height - run.y]);
            let mut shown = content.show_positioned();
            let mut items = shown.items();
            let mut chunk = Vec::new();
            for &(glyph, gap) in &run.glyphs {
                chunk.extend_from_slice(&glyph.to_be_bytes());
                if gap != 0.0 {
                    items.show(Str(&chunk));
                    items.adjust(-gap * 1000.0 / run.size);
                    chunk.clear();
                }
            }
            if !chunk.is_empty() {
                items.show(Str(&chunk));
            }
            items.finish();
            shown.finish();
        }
        content.end_text();
    }
    content.finish().into_vec()
}
