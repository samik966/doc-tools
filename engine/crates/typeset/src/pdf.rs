//! Writing laid-out pages as PDF. Each face becomes a Type 0 font with a
//! subset TrueType (`CIDFontType2`) program, glyph ids as character codes
//! (`Identity-H`) and a `ToUnicode` map, so text can be selected and searched.
//!
//! Streams are written uncompressed; the caller compresses the result.

use crate::font::FaceId;
use crate::layout::{Fonts, Layout, OutlineItem, Page, PlacedImage};
use crate::model::{ImageData, Link, Sides};
use crate::Error;
use pdf_writer::types::{
    ActionType, AnnotationType, CidFontType, FontFlags, PageMode, SystemInfo, UnicodeCmap,
};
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

/// Images go into the PDF being written.
struct ImageSink<'a> {
    pdf: &'a mut Pdf,
    ids: &'a mut Ids,
}

impl pdf_image::Sink for ImageSink<'_> {
    fn alloc(&mut self) -> Ref {
        self.ids.next()
    }

    fn pdf(&mut self) -> &mut Pdf {
        self.pdf
    }
}

/// An image written once for every page that draws it.
struct Written {
    name: String,
    id: Ref,
    info: pdf_image::Info,
}

/// Write each image some page draws, by image index; `None` for those
/// not drawn or that PDF can't hold.
fn write_images(
    pdf: &mut Pdf,
    ids: &mut Ids,
    layout: &Layout,
    images: &[ImageData],
) -> Vec<Option<Written>> {
    let mut used = vec![false; images.len()];
    for placed in layout.pages.iter().flat_map(|p| &p.images) {
        if let Some(u) = used.get_mut(placed.picture.image) {
            *u = true;
        }
    }
    let mut written = Vec::with_capacity(images.len());
    for (index, image) in images.iter().enumerate() {
        let image = used
            .get(index)
            .is_some_and(|&u| u)
            .then(|| image.as_image());
        written.push(image.and_then(|image| {
            let id = ids.next();
            let mut sink = ImageSink { pdf, ids };
            let info = pdf_image::write(&mut sink, id, &image)?;
            Some(Written {
                name: format!("Im{index}"),
                id,
                info,
            })
        }));
    }
    written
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

/// Write the pages as a PDF. Also returns how many images weren't drawn,
/// being ones PDF can't hold.
pub fn write(
    layout: &Layout,
    fonts: &Fonts,
    title: Option<&str>,
    links: &[Link],
    images: &[ImageData],
) -> Result<(Vec<u8>, usize), Error> {
    // Images are most of a large PDF: room for them up front saves regrowing.
    let image_bytes: usize = images.iter().map(ImageData::size).sum();
    let mut pdf = Pdf::with_capacity(image_bytes + (1 << 20));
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

    let written = write_images(&mut pdf, &mut ids, layout, images);
    // Each image drawn but not written counts once, however often it's drawn.
    let mut left_out = vec![false; images.len()];
    for placed in layout.pages.iter().flat_map(|p| &p.images) {
        if written
            .get(placed.picture.image)
            .is_none_or(Option::is_none)
        {
            if let Some(l) = left_out.get_mut(placed.picture.image) {
                *l = true;
            }
        }
    }
    let missing = left_out.iter().filter(|&&l| l).count();

    let page_ids: Vec<(Ref, Ref)> = layout
        .pages
        .iter()
        .map(|_| (ids.next(), ids.next()))
        .collect();
    let outline = (!layout.outline.is_empty()).then(|| ids.next());
    let mut catalog_writer = pdf.catalog(catalog);
    catalog_writer.pages(tree);
    if let Some(outline) = outline {
        catalog_writer
            .outlines(outline)
            .page_mode(PageMode::UseOutlines);
    }
    catalog_writer.finish();
    pdf.pages(tree)
        .kids(page_ids.iter().map(|&(page, _)| page))
        .count(page_ids.len() as i32);
    let targets = targets(layout, links);
    for (page, &(page_id, content_id)) in layout.pages.iter().zip(&page_ids) {
        let mut writer = pdf.page(page_id);
        writer
            .parent(tree)
            .media_box(Rect::new(0.0, 0.0, page.width, page.height))
            .contents(content_id);
        let annotations: Vec<(Ref, &Target, &crate::layout::LinkArea)> = page
            .links
            .iter()
            .filter_map(|area| Some((targets.get(area.link)?.as_ref()?, area)))
            .map(|(target, area)| (ids.next(), target, area))
            .collect();
        if !annotations.is_empty() {
            writer.annotations(annotations.iter().map(|(id, ..)| *id));
        }
        let mut resources = writer.resources();
        let mut font_dict = resources.fonts();
        for (name, id) in names.values() {
            font_dict.pair(Name(name.as_bytes()), *id);
        }
        font_dict.finish();
        // A page shows few images: repeats are found by search.
        let mut shown: Vec<&Written> = Vec::new();
        for placed in &page.images {
            if let Some(Some(image)) = written.get(placed.picture.image) {
                if !shown.iter().any(|s| s.id == image.id) {
                    shown.push(image);
                }
            }
        }
        if !shown.is_empty() {
            let mut objects = resources.x_objects();
            for image in &shown {
                objects.pair(Name(image.name.as_bytes()), image.id);
            }
        }
        resources.finish();
        writer.finish();
        pdf.stream(content_id, &content(page, &names, &written));
        for (id, target, area) in annotations {
            let mut annotation = pdf.annotation(id);
            annotation
                .subtype(AnnotationType::Link)
                .rect(Rect::new(
                    area.x,
                    page.height - area.y - area.height,
                    area.x + area.width,
                    page.height - area.y,
                ))
                .border(0.0, 0.0, 0.0, None);
            let mut action = annotation.action();
            match *target {
                Target::Uri(ref uri) => {
                    action.action_type(ActionType::Uri).uri(Str(uri.as_bytes()));
                }
                Target::Page(index, y) => {
                    if let Some(&(page_id, _)) = page_ids.get(index) {
                        let top = layout.pages.get(index).map_or(0.0, |p| p.height - y);
                        action
                            .action_type(ActionType::GoTo)
                            .destination()
                            .page(page_id)
                            .xyz(0.0, top, None);
                    }
                }
            }
        }
    }
    if let Some(root) = outline {
        write_outline(&mut pdf, &mut ids, root, layout, &page_ids);
    }
    if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
        pdf.document_info(ids.next()).title(TextStr(title.trim()));
    }
    Ok((pdf.finish(), missing))
}

enum Target {
    Uri(String),
    /// Page index and top, from the top of the page.
    Page(usize, f32),
}

/// Where each link goes, if it can be written: a web or mail address
/// (other schemes, such as `file:` or `javascript:`, are left out), or an
/// anchor that was laid out.
fn targets(layout: &Layout, links: &[Link]) -> Vec<Option<Target>> {
    // By name, then document order, so a search finds the first of equal names.
    let mut anchors: Vec<(&str, usize, f32)> = layout
        .anchors
        .iter()
        .map(|(name, page, y)| (name.as_str(), *page, *y))
        .collect();
    anchors.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)));
    links
        .iter()
        .map(|link| match link {
            Link::Uri(uri) => {
                let scheme = uri.split_once(':')?.0.to_ascii_lowercase();
                matches!(scheme.as_str(), "http" | "https" | "mailto")
                    .then(|| Target::Uri(ascii_uri(uri)))
            }
            Link::Anchor(name) => {
                let at = anchors.partition_point(|a| a.0 < name.as_str());
                let &(found, page, y) = anchors.get(at)?;
                (found == name).then_some(Target::Page(page, y))
            }
        })
        .collect()
}

/// `uri` in 7-bit ASCII, as a URI action requires: other bytes, spaces and
/// controls percent-encoded.
fn ascii_uri(uri: &str) -> String {
    let mut out = String::with_capacity(uri.len());
    for &b in uri.as_bytes() {
        if b <= b' ' || b >= 0x7F {
            out.push('%');
            for digit in [b >> 4, b & 15] {
                let hex = char::from_digit(u32::from(digit), 16).unwrap_or('0');
                out.push(hex.to_ascii_uppercase());
            }
        } else {
            out.push(char::from(b));
        }
    }
    out
}

/// Links of one outline entry to its relatives, by index.
#[derive(Debug, Clone, Copy, Default)]
struct Family {
    parent: Option<usize>,
    prev: Option<usize>,
    next: Option<usize>,
    first: Option<usize>,
    last: Option<usize>,
    descendants: usize,
}

/// The document outline: each heading under the nearest one above it
/// with a lower level. Built in one pass over the headings.
fn write_outline(
    pdf: &mut Pdf,
    ids: &mut Ids,
    root: Ref,
    layout: &Layout,
    page_ids: &[(Ref, Ref)],
) {
    let items = &layout.outline;
    let refs: Vec<Ref> = items.iter().map(|_| ids.next()).collect();
    let mut family = vec![Family::default(); items.len()];
    let (mut top_first, mut top_last) = (None, None);
    let mut stack: Vec<usize> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        while stack
            .last()
            .and_then(|&s| items.get(s))
            .is_some_and(|top: &OutlineItem| top.level >= item.level)
        {
            stack.pop();
        }
        let parent = stack.last().copied();
        let last = match parent.and_then(|p| family.get(p)) {
            Some(p) => p.last,
            None => top_last,
        };
        if let Some(entry) = family.get_mut(i) {
            entry.parent = parent;
            entry.prev = last;
        }
        if let Some(prev) = last.and_then(|l| family.get_mut(l)) {
            prev.next = Some(i);
        }
        match parent.and_then(|p| family.get_mut(p)) {
            Some(p) => {
                p.first.get_or_insert(i);
                p.last = Some(i);
            }
            None => {
                top_first.get_or_insert(i);
                top_last = Some(i);
            }
        }
        for &ancestor in &stack {
            if let Some(a) = family.get_mut(ancestor) {
                a.descendants += 1;
            }
        }
        stack.push(i);
    }
    let reference = |i: usize| refs.get(i).copied().unwrap_or(root);
    let mut outline = pdf.outline(root);
    if let (Some(first), Some(last)) = (top_first, top_last) {
        outline.first(reference(first)).last(reference(last));
    }
    outline.count(i32::try_from(items.len()).unwrap_or(i32::MAX));
    outline.finish();
    for ((i, item), f) in items.iter().enumerate().zip(&family) {
        let mut writer = pdf.outline_item(reference(i));
        writer
            .title(TextStr(&item.title))
            .parent(f.parent.map_or(root, reference));
        if let Some(prev) = f.prev {
            writer.prev(reference(prev));
        }
        if let Some(next) = f.next {
            writer.next(reference(next));
        }
        if let (Some(first), Some(last)) = (f.first, f.last) {
            writer
                .first(reference(first))
                .last(reference(last))
                .count(i32::try_from(f.descendants).unwrap_or(i32::MAX));
        }
        if let Some(&(page_id, _)) = page_ids.get(item.page) {
            let top = layout
                .pages
                .get(item.page)
                .map_or(0.0, |p| p.height - item.y);
            writer.dest().page(page_id).xyz(0.0, top, None);
        }
    }
}

/// A page's content stream: pictures behind the text, backgrounds and
/// lines, the other pictures, then the text.
fn content(
    page: &Page,
    names: &BTreeMap<FaceId, (String, Ref)>,
    images: &[Option<Written>],
) -> Vec<u8> {
    let mut content = Content::new();
    let draw = |content: &mut Content, behind: bool| {
        for placed in page.images.iter().filter(|i| i.behind == behind) {
            if let Some(Some(image)) = images.get(placed.picture.image) {
                draw_image(content, page.height, placed, image);
            }
        }
    };
    draw(&mut content, true);
    // Rects of one colour in a row are filled together.
    let mut rects = page.rects.iter().peekable();
    let mut previous = None;
    while let Some(rect) = rects.next() {
        if previous != Some(rect.color) {
            let (r, g, b) = rgb(rect.color);
            content.set_fill_rgb(r, g, b);
            previous = Some(rect.color);
        }
        content.rect(
            rect.x,
            page.height - rect.y - rect.height,
            rect.width,
            rect.height,
        );
        if rects.peek().is_none_or(|next| next.color != rect.color) {
            content.fill_nonzero();
        }
    }
    draw(&mut content, false);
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

/// Draw a picture: its image scaled so the part left after cropping fills
/// the box, clipped to the box.
fn draw_image(content: &mut Content, page_height: f32, placed: &PlacedImage, image: &Written) {
    let p = placed.picture;
    let c = p.crop;
    let (shown_w, shown_h) = (1.0 - c.left - c.right, 1.0 - c.top - c.bottom);
    if shown_w <= 0.001 || shown_h <= 0.001 || p.width <= 0.0 || p.height <= 0.0 {
        return;
    }
    let (w, h) = (p.width / shown_w, p.height / shown_h);
    let bottom = page_height - placed.y - p.height;
    let (x, y) = (placed.x - c.left * w, bottom - c.bottom * h);
    content.save_state();
    if c != Sides::default() {
        content.rect(placed.x, bottom, p.width, p.height);
        content.clip_nonzero();
        content.end_path();
    }
    let matrix = pdf_image::orientation_matrix(orientation(image.info, w, h), x, y, w, h);
    content.transform(matrix);
    content.x_object(Name(image.name.as_bytes()));
    content.restore_state();
}

/// The EXIF orientation to draw an image with in a `w` × `h` box. A
/// heuristic: none for a quarter turn when the box has the stored, unturned
/// shape, a sign the writer ignored it. Images decoded by the browser come
/// already turned, orientation 1.
fn orientation(info: pdf_image::Info, w: f32, h: f32) -> u8 {
    let o = info.orientation;
    if o < 5 || info.height == 0 || h <= 0.0 {
        return o;
    }
    // Which the box's aspect ratio is nearer, by ratio: stored or turned.
    let (stored, shape) = (info.width as f32 / info.height as f32, w / h);
    let apart = |a: f32, b: f32| (a / b).max(b / a);
    if apart(shape, stored) < apart(shape, 1.0 / stored) {
        1
    } else {
        o
    }
}
