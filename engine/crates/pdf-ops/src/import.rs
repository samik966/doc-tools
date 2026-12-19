//! Builds a new PDF from pages of existing ones.
//!
//! This is the shared primitive behind every structural operation. A page is
//! copied with everything it references (fonts, images, annotations), each
//! object exactly once per source file, with references renumbered. Inherited
//! page attributes are resolved so the page stands alone.
//!
//! Operations that keep a whole document (rotate, stamp, compress) also copy
//! the document-level catalog entries (bookmarks, forms, names, page labels)
//! with [`Importer::catalog`].

use hayro_syntax::object::{Dict, MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier};
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Null, Obj, Pdf, Rect, Ref, Settings, Str};
use std::collections::{HashMap, HashSet};

/// Upper bound on page-tree depth when resolving inheritance (guards against cycles).
const MAX_TREE_DEPTH: usize = 64;

/// Which page to take, and how much to rotate it (clockwise, multiple of 90).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSpec {
    pub index: usize,
    pub rotate: i32,
}

impl From<usize> for PageSpec {
    fn from(index: usize) -> Self {
        Self { index, rotate: 0 }
    }
}

/// Visible area and final rotation of a page, for placing content on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Effective `/Rotate` of the output page: 0, 90, 180 or 270.
    pub rotate: i32,
}

/// Extra content drawn on top of a page, with the resources it uses.
pub struct Overlay<'a> {
    pub content: &'a [u8],
    pub fonts: &'a [(&'a [u8], Ref)],
    pub ext_g_states: &'a [(&'a [u8], Ref)],
}

/// The PDF being built.
pub struct Output {
    pdf: Pdf,
    next: i32,
    catalog: Ref,
    pages: Ref,
    kids: Vec<Ref>,
    catalog_written: bool,
}

impl Default for Output {
    fn default() -> Self {
        Self::new()
    }
}

impl Output {
    /// Start an empty document.
    pub fn new() -> Self {
        let mut next = 1;
        let catalog = alloc(&mut next);
        let pages = alloc(&mut next);
        Self {
            pdf: Pdf::with_settings(Settings { pretty: false }),
            next,
            catalog,
            pages,
            kids: Vec::new(),
            catalog_written: false,
        }
    }

    /// Number of pages added so far.
    pub fn page_count(&self) -> usize {
        self.kids.len()
    }

    /// Reserve an object number for something the caller writes with [`Output::writer`].
    pub fn alloc(&mut self) -> Ref {
        alloc(&mut self.next)
    }

    /// Direct access for writing new objects (fonts, graphics states, images).
    pub fn writer(&mut self) -> &mut Pdf {
        &mut self.pdf
    }

    /// Append a page that the caller has already written to `id`.
    /// Its `/Parent` must be [`Output::page_tree`].
    pub fn push_page(&mut self, id: Ref) {
        self.kids.push(id);
    }

    /// The page tree root every page must name as `/Parent`.
    pub fn page_tree(&self) -> Ref {
        self.pages
    }

    /// Start copying from `src`. Call [`Importer::finish`] when done.
    pub fn importer<'a>(&'a mut self, src: &'a Source) -> Importer<'a> {
        let skip = src
            .pages()
            .iter()
            .filter_map(|p| p.raw().obj_id())
            .collect();
        Importer {
            out: self,
            src,
            map: HashMap::new(),
            queue: Vec::new(),
            skip,
        }
    }

    /// Append pages of `src` in the given order. Shorthand for one importer pass.
    pub fn import_pages(&mut self, src: &Source, specs: &[PageSpec]) {
        let mut importer = self.importer(src);
        importer.pages(specs);
        importer.finish();
    }

    /// Write the catalog, page tree and cross-reference table.
    pub fn finish(mut self) -> Vec<u8> {
        self.pdf.set_version(1, 7);
        if !self.catalog_written {
            self.pdf.catalog(self.catalog).pages(self.pages);
        }
        self.pdf
            .pages(self.pages)
            .count(self.kids.len() as i32)
            .kids(self.kids.iter().copied());
        self.pdf.finish()
    }
}

fn alloc(next: &mut i32) -> Ref {
    let r = Ref::new(*next);
    *next += 1;
    r
}

/// Copies objects from one source document into an [`Output`].
pub struct Importer<'a> {
    out: &'a mut Output,
    src: &'a Source,
    /// Source object → object in the output.
    map: HashMap<ObjectIdentifier, Ref>,
    /// Objects referenced but not written yet.
    queue: Vec<(ObjectIdentifier, Ref)>,
    /// Pages of the source; references to unselected ones become null.
    skip: HashSet<ObjectIdentifier>,
}

impl Importer<'_> {
    /// Number of pages in the source.
    pub fn source_pages(&self) -> usize {
        self.src.pages().len()
    }

    /// Visible area and final rotation page `spec` will have in the output.
    pub fn geometry(&self, spec: PageSpec) -> Option<Geometry> {
        let page = self.src.pages().get(spec.index)?;
        let b = page.intersected_crop_box();
        Some(Geometry {
            x0: b.x0 as f32,
            y0: b.y0 as f32,
            x1: b.x1 as f32,
            y1: b.y1 as f32,
            rotate: effective_rotation(page.raw(), spec.rotate),
        })
    }

    /// Append pages in the given order. Out-of-range indices are ignored;
    /// a page may appear more than once.
    pub fn pages(&mut self, specs: &[PageSpec]) {
        let targets: Vec<Option<Ref>> = specs.iter().map(|s| self.reserve(s.index)).collect();
        for (spec, target) in specs.iter().zip(targets) {
            if let Some(target) = target {
                self.write_page(*spec, target, None);
            }
        }
    }

    /// Append one page with extra content drawn on top of it.
    pub fn page_with_overlay(&mut self, spec: PageSpec, overlay: &Overlay<'_>) {
        if let Some(target) = self.reserve(spec.index) {
            self.write_page(spec, target, Some(overlay));
        }
    }

    /// Copy document-level catalog entries (outlines, forms, names, page labels,
    /// viewer settings). Only meaningful when the output keeps every page of
    /// this source, so internal references stay valid.
    pub fn catalog(&mut self) {
        let Some(catalog) = self.src.xref().get::<Dict<'_>>(self.src.xref().root_id()) else {
            return;
        };
        let Output {
            pdf,
            next,
            catalog: id,
            pages,
            catalog_written,
            ..
        } = &mut *self.out;
        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            skip: &self.skip,
            next,
        };
        let mut dict = pdf.indirect(*id).dict();
        dict.pair(Name(b"Type"), Name(b"Catalog"));
        dict.pair(Name(b"Pages"), *pages);
        for (key, value) in catalog.entries() {
            // Perms (signatures) and the old page tree no longer apply.
            if matches!(key.as_ref(), b"Type" | b"Pages" | b"Perms") {
                continue;
            }
            write_value(dict.insert(Name(key.as_ref())), value, &mut ctx);
        }
        *catalog_written = true;
    }

    /// Write every object the copied pages still reference.
    pub fn finish(mut self) {
        while let Some((id, target)) = self.queue.pop() {
            let Output { pdf, next, .. } = &mut *self.out;
            let mut ctx = Ctx {
                map: &mut self.map,
                queue: &mut self.queue,
                skip: &self.skip,
                next,
            };
            write_indirect(pdf, &mut ctx, self.src, id, target);
        }
    }

    /// Object number for page `index`: the first copy takes the number links
    /// point to; repeated copies get fresh numbers.
    fn reserve(&mut self, index: usize) -> Option<Ref> {
        let page = self.src.pages().get(index)?;
        Some(match page.raw().obj_id() {
            Some(id) if !self.map.contains_key(&id) => {
                let r = self.out.alloc();
                self.map.insert(id, r);
                r
            }
            _ => self.out.alloc(),
        })
    }

    fn write_page(&mut self, spec: PageSpec, target: Ref, overlay: Option<&Overlay<'_>>) {
        let Some(page) = self.src.pages().get(spec.index) else {
            return;
        };
        let raw = page.raw();
        let Output {
            pdf,
            next,
            pages,
            kids,
            ..
        } = &mut *self.out;

        // Overlay streams: "q" before the original content, "Q" + overlay after,
        // so the page's graphics state can't leak into the overlay.
        let overlay_refs = overlay.map(|o| {
            let (open, close) = (alloc(next), alloc(next));
            pdf.stream(open, b"q\n");
            let mut body = Vec::with_capacity(o.content.len() + 3);
            body.extend_from_slice(b"\nQ\n");
            body.extend_from_slice(o.content);
            pdf.stream(close, &body);
            (open, close)
        });

        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            skip: &self.skip,
            next,
        };
        let mut dict = pdf.indirect(target).dict();
        dict.pair(Name(b"Type"), Name(b"Page"));
        dict.pair(Name(b"Parent"), *pages);
        dict.pair(Name(b"Rotate"), effective_rotation(raw, spec.rotate));

        for (key, value) in raw.entries() {
            match key.as_ref() {
                // Rewritten above. B (article beads) points into threads we don't copy.
                b"Type" | b"Parent" | b"Rotate" | b"B" => {}
                b"Contents" if overlay.is_some() => {}
                b"Resources" if overlay.is_some() => {}
                _ => write_value(dict.insert(Name(key.as_ref())), value, &mut ctx),
            }
        }

        for key in [b"MediaBox".as_slice(), b"CropBox"] {
            if raw.contains_key(key) {
                continue;
            }
            if let Some(value) = inherited_raw(raw, key) {
                write_value(dict.insert(Name(key)), value, &mut ctx);
            } else if key == b"MediaBox" {
                // Required entry missing everywhere: use what the parser assumed.
                let b = page.media_box();
                dict.pair(
                    Name(b"MediaBox"),
                    Rect::new(b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32),
                );
            }
        }

        match (overlay, overlay_refs) {
            (Some(overlay), Some((open, close))) => {
                write_contents(
                    dict.insert(Name(b"Contents")),
                    raw,
                    open,
                    close,
                    self.src,
                    &mut ctx,
                );
                let resources = resolved_inherited::<Dict<'_>>(raw, b"Resources");
                write_resources(
                    dict.insert(Name(b"Resources")),
                    resources,
                    overlay,
                    &mut ctx,
                );
            }
            _ => {
                if !raw.contains_key(b"Resources") {
                    if let Some(value) = inherited_raw(raw, b"Resources") {
                        write_value(dict.insert(Name(b"Resources")), value, &mut ctx);
                    }
                }
            }
        }
        drop(dict);
        kids.push(target);
    }
}

/// `/Rotate` of the page (own or inherited) plus `extra`, normalised to 0..360.
fn effective_rotation(raw: &Dict<'_>, extra: i32) -> i32 {
    let own = raw
        .get::<i32>(b"Rotate")
        .or_else(|| resolved_inherited::<i32>(raw, b"Rotate"))
        .unwrap_or(0);
    // Invalid values (not multiples of 90) are treated as 0, as viewers do.
    let own = if own % 90 == 0 { own } else { 0 };
    (own + extra).rem_euclid(360)
}

/// Find `key` on the nearest ancestor of a page, keeping references intact.
fn inherited_raw<'a>(page: &Dict<'a>, key: &[u8]) -> Option<MaybeRef<Object<'a>>> {
    let mut node = page.get::<Dict<'a>>(b"Parent");
    for _ in 0..MAX_TREE_DEPTH {
        let current = node?;
        if let Some(value) = current.get_raw::<Object<'a>>(key) {
            return Some(value);
        }
        node = current.get(b"Parent");
    }
    None
}

/// Like [`inherited_raw`] but resolved, and checking the page itself first.
fn resolved_inherited<'a, T>(page: &Dict<'a>, key: &[u8]) -> Option<T>
where
    T: TryFrom<Object<'a>>,
{
    let mut node = Some(page.clone());
    for _ in 0..=MAX_TREE_DEPTH {
        let current = node?;
        if let Some(value) = current.get::<Object<'a>>(key) {
            return T::try_from(value).ok();
        }
        node = current.get(b"Parent");
    }
    None
}

/// Reference bookkeeping while copying from one source.
struct Ctx<'c> {
    map: &'c mut HashMap<ObjectIdentifier, Ref>,
    queue: &'c mut Vec<(ObjectIdentifier, Ref)>,
    skip: &'c HashSet<ObjectIdentifier>,
    next: &'c mut i32,
}

impl Ctx<'_> {
    fn target(&mut self, id: ObjectIdentifier) -> Option<Ref> {
        if let Some(&r) = self.map.get(&id) {
            return Some(r);
        }
        if self.skip.contains(&id) {
            return None;
        }
        let r = alloc(self.next);
        self.map.insert(id, r);
        self.queue.push((id, r));
        Some(r)
    }
}

/// `[open, <original content streams…>, close]`.
fn write_contents(
    obj: Obj<'_>,
    raw: &Dict<'_>,
    open: Ref,
    close: Ref,
    src: &Source,
    ctx: &mut Ctx<'_>,
) {
    let mut array = obj.array();
    array.item(open);
    match raw.get_raw::<Object<'_>>(b"Contents") {
        Some(MaybeRef::Ref(r)) => match src.xref().get::<Object<'_>>(r.into()) {
            // Indirect array of streams: inline its items.
            Some(Object::Array(items)) => {
                for item in items.raw_iter() {
                    write_value(array.push(), item, ctx);
                }
            }
            _ => write_value(array.push(), MaybeRef::Ref(r), ctx),
        },
        Some(MaybeRef::NotRef(Object::Array(items))) => {
            for item in items.raw_iter() {
                write_value(array.push(), item, ctx);
            }
        }
        Some(other) => write_value(array.push(), other, ctx),
        None => {}
    }
    array.item(close);
}

/// The page's resources with the overlay's fonts and graphics states merged in.
fn write_resources(
    obj: Obj<'_>,
    resources: Option<Dict<'_>>,
    overlay: &Overlay<'_>,
    ctx: &mut Ctx<'_>,
) {
    let resources = resources.unwrap_or_default();
    let mut dict = obj.dict();
    for (key, value) in resources.entries() {
        match key.as_ref() {
            b"Font" | b"ExtGState" => {}
            _ => write_value(dict.insert(Name(key.as_ref())), value, ctx),
        }
    }
    for (key, extra) in [
        (b"Font".as_slice(), overlay.fonts),
        (b"ExtGState", overlay.ext_g_states),
    ] {
        let existing = resources.get::<Dict<'_>>(key);
        if existing.is_none() && extra.is_empty() {
            continue;
        }
        let mut sub = dict.insert(Name(key)).dict();
        if let Some(existing) = existing {
            for (name, value) in existing.entries() {
                if extra.iter().any(|(n, _)| *n == name.as_ref()) {
                    continue;
                }
                write_value(sub.insert(Name(name.as_ref())), value, ctx);
            }
        }
        for (name, r) in extra {
            sub.pair(Name(name), *r);
        }
    }
}

fn write_indirect(
    pdf: &mut Pdf,
    ctx: &mut Ctx<'_>,
    src: &Source,
    id: ObjectIdentifier,
    target: Ref,
) {
    let Some(object) = src.xref().get::<Object<'_>>(id) else {
        pdf.indirect(target).primitive(Null);
        return;
    };
    match object {
        Object::Stream(stream) => {
            // Decrypted but still compressed: copied without re-encoding.
            let data = stream.raw_data();
            let mut out = pdf.stream(target, &data);
            for (key, value) in stream.dict().entries() {
                if key.as_ref() == b"Length" {
                    continue; // pdf-writer writes the real length
                }
                write_value(out.insert(Name(key.as_ref())), value, ctx);
            }
        }
        // Reached through a stray reference: never drag in another page tree.
        Object::Dict(dict)
            if matches!(
                dict.get::<SrcName<'_>>(b"Type").as_deref(),
                Some(b"Pages" | b"Catalog")
            ) =>
        {
            pdf.indirect(target).primitive(Null);
        }
        other => write_direct(pdf.indirect(target), &other, ctx),
    }
}

fn write_value(obj: Obj<'_>, value: MaybeRef<Object<'_>>, ctx: &mut Ctx<'_>) {
    match value {
        MaybeRef::Ref(r) => match ctx.target(r.into()) {
            Some(target) => obj.primitive(target),
            None => obj.primitive(Null),
        },
        MaybeRef::NotRef(object) => write_direct(obj, &object, ctx),
    }
}

fn write_direct(obj: Obj<'_>, object: &Object<'_>, ctx: &mut Ctx<'_>) {
    match object {
        Object::Null(_) => obj.primitive(Null),
        Object::Boolean(b) => obj.primitive(*b),
        Object::Number(n) => write_number(obj, *n),
        Object::String(s) => obj.primitive(Str(s.as_bytes())),
        Object::Name(n) => obj.primitive(Name(n.as_ref())),
        Object::Dict(dict) => {
            let mut out = obj.dict();
            for (key, value) in dict.entries() {
                write_value(out.insert(Name(key.as_ref())), value, ctx);
            }
        }
        Object::Array(array) => {
            let mut out = obj.array();
            for value in array.raw_iter() {
                write_value(out.push(), value, ctx);
            }
        }
        // Streams are always indirect; a direct one is malformed.
        Object::Stream(_) => obj.primitive(Null),
    }
}

fn write_number(obj: Obj<'_>, n: Number) {
    let f = n.as_f64();
    if f.fract() == 0.0 && f.abs() <= f64::from(i32::MAX) {
        obj.primitive(f as i32);
    } else {
        obj.primitive(f as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{fixture, qpdf_check};
    use crate::Files;

    fn first_page(pdf: &[u8], f: impl FnOnce(&Dict<'_>)) {
        let doc = Source::new(pdf.to_vec()).unwrap();
        f(doc.pages().first().unwrap().raw());
    }

    fn import(name: &str, spec: PageSpec) -> Vec<u8> {
        let files = Files::from_vecs(vec![fixture(name)]);
        let src = files.open(0).unwrap();
        let mut out = Output::new();
        out.import_pages(&src, &[spec]);
        out.finish()
    }

    #[test]
    fn rotation_adds_to_inherited_value() {
        // inherited-3p.pdf sets /Rotate 90 on the page tree root.
        let pdf = import(
            "inherited-3p.pdf",
            PageSpec {
                index: 0,
                rotate: 90,
            },
        );
        qpdf_check(&pdf);
        first_page(&pdf, |page| {
            assert_eq!(page.get::<i32>(b"Rotate"), Some(180))
        });
    }

    #[test]
    fn rotation_is_normalized() {
        let pdf = import(
            "text-2p.pdf",
            PageSpec {
                index: 1,
                rotate: -90,
            },
        );
        first_page(&pdf, |page| {
            assert_eq!(page.get::<i32>(b"Rotate"), Some(270))
        });
    }

    #[test]
    fn geometry_reports_inherited_box_and_rotation() {
        let files = Files::from_vecs(vec![fixture("inherited-3p.pdf")]);
        let src = files.open(0).unwrap();
        let mut out = Output::new();
        let importer = out.importer(&src);
        let g = importer
            .geometry(PageSpec {
                index: 0,
                rotate: 0,
            })
            .unwrap();
        assert_eq!(g.rotate, 90);
        assert!(g.x1 > g.x0 && g.y1 > g.y0);
        assert!(importer.geometry(PageSpec::from(99)).is_none());
    }

    #[test]
    fn overlay_keeps_original_content_and_resources() {
        let files = Files::from_vecs(vec![fixture("text-2p.pdf")]);
        let src = files.open(0).unwrap();
        let mut out = Output::new();
        let font = out.alloc();
        out.writer().type1_font(font).base_font(Name(b"Helvetica"));
        let mut importer = out.importer(&src);
        let overlay = Overlay {
            content: b"BT /Fx 12 Tf 10 10 Td (x) Tj ET",
            fonts: &[(b"Fx", font)],
            ext_g_states: &[],
        };
        importer.page_with_overlay(PageSpec::from(0), &overlay);
        importer.finish();
        let pdf = out.finish();
        qpdf_check(&pdf);

        let original = Source::new(fixture("text-2p.pdf")).unwrap();
        let original_fonts = original
            .pages()
            .first()
            .unwrap()
            .resources()
            .fonts
            .keys()
            .count();
        let doc = Source::new(pdf).unwrap();
        let page = doc.pages().first().unwrap();
        let fonts = &page.resources().fonts;
        assert!(fonts.contains_key(b"Fx"));
        assert_eq!(fonts.keys().count(), original_fonts + 1);
        // [q, original..., Q + overlay]
        assert!(page
            .raw()
            .get::<hayro_syntax::object::Array<'_>>(b"Contents")
            .is_some());
    }
}
