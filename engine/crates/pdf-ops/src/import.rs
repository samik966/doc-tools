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

use crate::crypt::Crypt;
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier, Rect as SrcRect,
    Stream, String as SrcString,
};
use hayro_syntax::page::{Page, Rotation};
use hayro_syntax::reader::{Reader, ReaderExt};
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Null, Obj, Pdf, Rect, Ref, Settings, Str};
use std::collections::{HashMap, HashSet};

/// Which page to take, how to turn it, and what to draw on top of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSpec {
    pub index: usize,
    /// Extra clockwise quarter turns, added to the page's own rotation.
    pub turns: u8,
    /// A Form XObject, written by the caller with [`Output::writer`], drawn over
    /// the page in default user space. It carries its own resources, so its
    /// names can't collide with the page's.
    pub overlay: Option<Ref>,
}

impl From<usize> for PageSpec {
    fn from(index: usize) -> Self {
        Self {
            index,
            turns: 0,
            overlay: None,
        }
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
    /// Size of a user-space unit in points (`/UserUnit`, default 1).
    pub user_unit: f32,
}

impl Geometry {
    /// Visible area and final rotation page `spec` of `src` will have in
    /// the output. Read before importing, to build the page's overlay.
    pub fn of(src: &Source, spec: PageSpec) -> Option<Self> {
        let page = src.pages().get(spec.index)?;
        let b = page.intersected_crop_box();
        Some(Self {
            x0: b.x0 as f32,
            y0: b.y0 as f32,
            x1: b.x1 as f32,
            y1: b.y1 as f32,
            rotate: rotation(page, spec.turns),
            user_unit: page
                .raw()
                .get::<Number>(b"UserUnit")
                .map(|n| n.as_f64() as f32)
                .filter(|u| u.is_finite() && *u > 0.0)
                .unwrap_or(1.0),
        })
    }
}

/// The PDF being built.
pub struct Output {
    pdf: Pdf,
    next: i32,
    catalog: Ref,
    pages: Ref,
    kids: Vec<Ref>,
    catalog_written: bool,
    /// Encrypts imported strings and streams when set.
    crypt: Option<Crypt>,
    /// A file identifier was copied from a source.
    has_id: bool,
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
            crypt: None,
            has_id: false,
        }
    }

    /// Start an empty document whose imported objects are encrypted.
    /// Objects the caller writes with [`Output::writer`] are not.
    pub fn encrypted(crypt: Crypt) -> Self {
        Self {
            crypt: Some(crypt),
            ..Self::new()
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
        let first = self.kids.is_empty();
        let source_pages = src
            .pages()
            .iter()
            .filter_map(|p| p.raw().obj_id())
            .collect();
        Importer {
            out: self,
            src,
            map: HashMap::new(),
            queue: Vec::new(),
            source_pages,
            written: HashSet::new(),
            order: Vec::new(),
            copy_catalog: false,
            skip_catalog: &[],
            first,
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
        if !self.catalog_written {
            self.pdf.catalog(self.catalog).pages(self.pages);
        }
        self.pdf
            .pages(self.pages)
            .count(self.kids.len() as i32)
            .kids(self.kids.iter().copied());
        let Some(mut crypt) = self.crypt.take() else {
            self.pdf.set_version(1, 7);
            return self.pdf.finish();
        };
        // AES-256 is a PDF 2.0 feature, which also requires /ID (§14.4).
        self.pdf.set_version(2, 0);
        if !self.has_id {
            self.pdf.set_file_id((crypt.file_id(), crypt.file_id()));
        }
        let id = self.alloc();
        crypt.write_dict(&mut self.pdf, id);
        let mut bytes = self.pdf.finish();
        // pdf-writer has no /Encrypt entry: add it to the trailer, which comes
        // after the cross-reference table, so no offset moves.
        if let Some(at) = bytes.windows(9).rposition(|w| w == b"trailer\n<") {
            let entry = format!("<</Encrypt {} 0 R", id.get());
            bytes.splice(at + 8..at + 10, entry.bytes());
        }
        bytes
    }
}

fn alloc(next: &mut i32) -> Ref {
    let r = Ref::new(*next);
    *next += 1;
    r
}

/// Copies objects from one source document into an [`Output`].
///
/// References to source pages resolve to the copied page wherever it is
/// copied, regardless of call order; pages never copied become null.
pub struct Importer<'a> {
    out: &'a mut Output,
    src: &'a Source,
    /// Source object → object in the output.
    map: HashMap<ObjectIdentifier, Ref>,
    /// Objects referenced but not written yet.
    queue: Vec<(ObjectIdentifier, Ref)>,
    /// Page objects of the source. They are written only when selected.
    source_pages: HashSet<ObjectIdentifier>,
    /// Source pages already written.
    written: HashSet<ObjectIdentifier>,
    /// Source page indices, in the order written.
    order: Vec<usize>,
    copy_catalog: bool,
    /// Catalog entries not to copy, on top of those that never apply.
    skip_catalog: &'a [&'a [u8]],
    /// The output had no pages when this importer started.
    first: bool,
}

impl<'a> Importer<'a> {
    /// Number of pages in the source.
    pub fn source_pages(&self) -> usize {
        self.src.pages().len()
    }

    /// Append pages in the given order. Out-of-range indices are ignored;
    /// a page may appear more than once.
    pub fn pages(&mut self, specs: &[PageSpec]) {
        for spec in specs {
            if let Some(target) = self.reserve(spec.index) {
                self.write_page(*spec, target);
                self.order.push(spec.index);
            }
        }
    }

    /// Also copy the document-level catalog entries (outlines, forms, names,
    /// page labels, viewer settings) at [`Importer::finish`].
    ///
    /// They are copied only when no source page was written twice, into an
    /// output that had no pages before: most refer to pages by object, which
    /// follows a page wherever it lands, and references to pages left out
    /// become null. Page labels refer to pages by index, so they are copied
    /// only when every page was written in order.
    pub fn catalog(&mut self) {
        self.copy_catalog = true;
    }

    /// Leave these entries out when copying the catalog, e.g. claims about
    /// the document that the caller's changes make untrue.
    pub fn skip_catalog_entries(&mut self, keys: &'a [&'a [u8]]) {
        self.skip_catalog = keys;
    }

    /// Write the catalog if requested, and every object the copied pages
    /// still reference.
    pub fn finish(mut self) {
        let whole = self.order.iter().copied().eq(0..self.src.pages().len());
        let mut seen = HashSet::new();
        let distinct = self.order.iter().all(|i| seen.insert(*i));
        if self.copy_catalog && self.first && distinct && !self.out.catalog_written {
            self.write_catalog(whole);
            self.write_info();
        }
        while let Some((id, target)) = self.queue.pop() {
            let Output {
                pdf, next, crypt, ..
            } = &mut *self.out;
            let mut ctx = Ctx {
                map: &mut self.map,
                queue: &mut self.queue,
                source_pages: &self.source_pages,
                next,
                crypt: crypt.as_mut(),
            };
            write_indirect(pdf, &mut ctx, self.src, id, target);
        }
        // Referenced pages that were never selected.
        let mut dangling: Vec<Ref> = self
            .map
            .iter()
            .filter(|(id, _)| self.source_pages.contains(id) && !self.written.contains(id))
            .map(|(_, r)| *r)
            .collect();
        dangling.sort_by_key(|r| r.get());
        for r in dangling {
            self.out.pdf.indirect(r).primitive(Null);
        }
    }

    /// The trailer's document information dictionary and file identifier,
    /// copied as stored.
    fn write_info(&mut self) {
        let Some(trailer) = trailer(self.src) else {
            return;
        };
        if let Some(id) = trailer.get::<Array<'_>>(b"ID") {
            let mut parts = id.iter::<SrcString<'_>>().map(|s| s.as_bytes().to_vec());
            if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
                self.out.pdf.set_file_id((a, b));
                self.out.has_id = true;
            }
        }
        // The trailer is read without the cross-reference table: resolve here.
        let source = match trailer.get_ref(b"Info") {
            Some(r) => self.src.xref().get::<Dict<'_>>(r.into()),
            None => trailer.get::<Dict<'_>>(b"Info"),
        };
        let Some(source) = source else {
            return;
        };
        let Output {
            pdf, next, crypt, ..
        } = &mut *self.out;
        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            source_pages: &self.source_pages,
            next,
            crypt: crypt.as_mut(),
        };
        let id = alloc(ctx.next);
        let mut info = pdf.document_info(id);
        for (key, value) in source.entries() {
            write_value(info.insert(Name(key.as_ref())), value, &mut ctx);
        }
    }

    /// `in_order`: every source page was written, in order.
    fn write_catalog(&mut self, in_order: bool) {
        let Some(catalog) = self.src.xref().get::<Dict<'_>>(self.src.xref().root_id()) else {
            return;
        };
        let Output {
            pdf,
            next,
            catalog: id,
            pages,
            catalog_written,
            crypt,
            ..
        } = &mut *self.out;
        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            source_pages: &self.source_pages,
            next,
            crypt: crypt.as_mut(),
        };
        let mut out = pdf.catalog(*id);
        out.pages(*pages);
        for (key, value) in catalog.entries() {
            // Perms (signatures) and the old page tree no longer apply; Threads
            // point at page beads, which aren't copied.
            if matches!(key.as_ref(), b"Type" | b"Pages" | b"Perms" | b"Threads")
                || (key.as_ref() == b"PageLabels" && !in_order)
                || self.skip_catalog.contains(&key.as_ref())
            {
                continue;
            }
            write_value(out.insert(Name(key.as_ref())), value, &mut ctx);
        }
        *catalog_written = true;
    }

    /// Object number for page `index`: the first copy takes the number links
    /// point to; repeated copies get fresh numbers.
    fn reserve(&mut self, index: usize) -> Option<Ref> {
        let page = self.src.pages().get(index)?;
        let Some(id) = page.raw().obj_id() else {
            return Some(self.out.alloc());
        };
        if !self.written.insert(id) {
            return Some(self.out.alloc());
        }
        Some(match self.map.get(&id) {
            Some(&r) => r,
            None => {
                let r = self.out.alloc();
                self.map.insert(id, r);
                r
            }
        })
    }

    fn write_page(&mut self, spec: PageSpec, target: Ref) {
        let Some(page) = self.src.pages().get(spec.index) else {
            return;
        };
        let raw = page.raw();
        let Output {
            pdf,
            next,
            pages,
            kids,
            crypt,
            ..
        } = &mut *self.out;

        let overlay = spec.overlay.map(|xobject| {
            let name = unique_name(&page.resources().x_objects);
            let (open, close) = wrap_streams(page.page_stream().unwrap_or_default(), &name);
            let (open_ref, close_ref) = (alloc(next), alloc(next));
            pdf.stream(open_ref, &seal(crypt.as_mut(), open));
            pdf.stream(close_ref, &seal(crypt.as_mut(), close));
            (name, xobject, open_ref, close_ref)
        });

        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            source_pages: &self.source_pages,
            next,
            crypt: crypt.as_mut(),
        };
        let mut dict = pdf.indirect(target).dict();
        dict.pair(Name(b"Type"), Name(b"Page"));
        dict.pair(Name(b"Parent"), *pages);
        dict.pair(Name(b"Rotate"), rotation(page, spec.turns));

        for (key, value) in raw.entries() {
            match key.as_ref() {
                // Rewritten above. B (article beads) points into threads we don't copy.
                b"Type" | b"Parent" | b"Rotate" | b"B" => {}
                b"Contents" | b"Resources" if overlay.is_some() => {}
                _ => write_value(dict.insert(Name(key.as_ref())), value, &mut ctx),
            }
        }

        // Inherited or defaulted attributes, as the parser resolved them through
        // the page tree (ISO 32000-1 §7.7.3.4).
        if !raw.contains_key(b"MediaBox") {
            dict.pair(Name(b"MediaBox"), rect(page.media_box()));
        }
        if !raw.contains_key(b"CropBox") && !same_rect(page.crop_box(), page.media_box()) {
            dict.pair(Name(b"CropBox"), rect(page.crop_box()));
        }
        match overlay {
            Some((name, xobject, open, close)) => {
                write_contents(
                    dict.insert(Name(b"Contents")),
                    raw,
                    open,
                    close,
                    self.src,
                    &mut ctx,
                );
                write_resources(
                    dict.insert(Name(b"Resources")),
                    page,
                    Some((&name, xobject)),
                    &mut ctx,
                );
            }
            None if !raw.contains_key(b"Resources") => {
                write_resources(dict.insert(Name(b"Resources")), page, None, &mut ctx);
            }
            None => {}
        }
        drop(dict);
        kids.push(target);
    }
}

/// Final `/Rotate`: the page's own (or inherited) value plus `turns`.
fn rotation(page: &Page<'_>, turns: u8) -> i32 {
    // An integer-valued real such as 90.0 still counts; the parser only reads integers.
    let own = page
        .raw()
        .get::<Number>(b"Rotate")
        .map(|n| n.as_f64())
        .filter(|f| f.fract() == 0.0 && f.abs() < 1e9)
        .map(|f| (f as i64).rem_euclid(360) as i32)
        .filter(|r| r % 90 == 0)
        .unwrap_or(match page.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 90,
            Rotation::Flipped => 180,
            Rotation::FlippedHorizontal => 270,
        });
    (own + 90 * i32::from(turns % 4)) % 360
}

fn same_rect(a: SrcRect, b: SrcRect) -> bool {
    (a.x0, a.y0, a.x1, a.y1) == (b.x0, b.y0, b.x1, b.y1)
}

fn rect(r: SrcRect) -> Rect {
    Rect::new(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32)
}

/// An XObject name the page doesn't use yet.
fn unique_name(x_objects: &Dict<'_>) -> Vec<u8> {
    (0u32..)
        .map(|n| format!("DtOverlay{n}").into_bytes())
        .find(|name| !x_objects.contains_key(name.as_slice()))
        .unwrap_or_default()
}

/// Streams placed before and after the original content so the overlay starts
/// from the default graphics state even when the original is unbalanced:
/// extra `Q`s are absorbed by extra leading `q`s, unclosed `q`s and text
/// objects are closed before the overlay. Marked as an artifact so tagged
/// documents stay valid.
fn wrap_streams(content: &[u8], name: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let (mut depth, mut underflow, mut in_text) = (0usize, 0usize, false);
    for token in Tokens(content) {
        match token {
            b"q" => depth += 1,
            b"Q" if depth == 0 => underflow += 1,
            b"Q" => depth -= 1,
            b"BT" => in_text = true,
            b"ET" => in_text = false,
            _ => {}
        }
    }
    let open = b"q\n".repeat(underflow + 1);
    let mut close = b"\n".to_vec();
    if in_text {
        close.extend_from_slice(b"ET\n");
    }
    close.extend_from_slice(&b"Q\n".repeat(depth + 1));
    close.extend_from_slice(b"/Artifact BMC q /");
    close.extend_from_slice(name);
    close.extend_from_slice(b" Do Q EMC\n");
    (open, close)
}

/// Bare keywords and numbers of a content stream (§7.2), skipping strings,
/// names, comments and inline image data. Lenient by design: a malformed
/// token never stops the scan, the way viewers keep rendering past one.
struct Tokens<'a>(&'a [u8]);

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        let is_delimiter = |c: u8| b"()<>[]{}/%".contains(&c);
        let is_regular = |c: u8| !c.is_ascii_whitespace() && c != 0 && !is_delimiter(c);
        loop {
            let (&c, rest) = self.0.split_first()?;
            match c {
                b'%' => {
                    let end = rest.iter().position(|&b| b == b'\n' || b == b'\r');
                    self.0 = end.and_then(|e| rest.get(e..)).unwrap_or_default();
                }
                b'(' => self.0 = skip_string(rest),
                b'<' if rest.first() == Some(&b'<') => self.0 = rest.get(1..).unwrap_or_default(),
                b'<' => {
                    let end = rest
                        .iter()
                        .position(|&b| b == b'>')
                        .map_or(rest.len(), |e| e + 1);
                    self.0 = rest.get(end..).unwrap_or_default();
                }
                b'/' => {
                    let end = rest
                        .iter()
                        .position(|&b| !is_regular(b))
                        .unwrap_or(rest.len());
                    self.0 = rest.get(end..).unwrap_or_default();
                }
                c if is_regular(c) => {
                    let len = self
                        .0
                        .iter()
                        .position(|&b| !is_regular(b))
                        .unwrap_or(self.0.len());
                    let (token, rest) = self.0.split_at(len);
                    self.0 = if token == b"ID" {
                        skip_inline_image(rest)
                    } else {
                        rest
                    };
                    return Some(token);
                }
                _ => self.0 = rest,
            }
        }
    }
}

/// Past the `)` closing a literal string, honouring nesting and escapes.
fn skip_string(mut s: &[u8]) -> &[u8] {
    let mut depth = 1usize;
    while let Some((&c, rest)) = s.split_first() {
        s = rest;
        match c {
            b'\\' => s = s.get(1..).unwrap_or_default(),
            b'(' => depth += 1,
            b')' if depth == 1 => return s,
            b')' => depth -= 1,
            _ => {}
        }
    }
    s
}

/// Past the `EI` ending inline image data: whitespace, `EI`, then whitespace
/// or the end of the stream.
fn skip_inline_image(s: &[u8]) -> &[u8] {
    let found = s.windows(4).position(
        |w| matches!(w, [a, b'E', b'I', d] if a.is_ascii_whitespace() && d.is_ascii_whitespace()),
    );
    match found {
        Some(i) => s.get(i + 3..).unwrap_or_default(),
        None => &[],
    }
}

/// Reference bookkeeping while copying from one source.
struct Ctx<'c> {
    map: &'c mut HashMap<ObjectIdentifier, Ref>,
    queue: &'c mut Vec<(ObjectIdentifier, Ref)>,
    source_pages: &'c HashSet<ObjectIdentifier>,
    next: &'c mut i32,
    crypt: Option<&'c mut Crypt>,
}

impl Ctx<'_> {
    fn target(&mut self, id: ObjectIdentifier) -> Ref {
        if let Some(&r) = self.map.get(&id) {
            return r;
        }
        let r = alloc(self.next);
        self.map.insert(id, r);
        // Pages are written by `Importer::pages`, or as null at the end.
        if !self.source_pages.contains(&id) {
            self.queue.push((id, r));
        }
        r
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

/// The page's effective resources, plus the overlay XObject under `name`.
/// Always written, even when empty: `/Resources` is required.
fn write_resources(
    obj: Obj<'_>,
    page: &Page<'_>,
    overlay: Option<(&[u8], Ref)>,
    ctx: &mut Ctx<'_>,
) {
    let r = page.resources();
    let mut dict = obj.dict();
    for (key, sub) in [
        (b"ExtGState".as_slice(), &r.ext_g_states),
        (b"ColorSpace", &r.color_spaces),
        (b"Pattern", &r.patterns),
        (b"Shading", &r.shadings),
        (b"XObject", &r.x_objects),
        (b"Font", &r.fonts),
        (b"Properties", &r.properties),
    ] {
        let extra = overlay.filter(|_| key == b"XObject");
        if sub.entries().next().is_none() && extra.is_none() {
            continue;
        }
        let mut out = dict.insert(Name(key)).dict();
        for (name, value) in sub.entries() {
            write_value(out.insert(Name(name.as_ref())), value, ctx);
        }
        if let Some((name, xobject)) = extra {
            out.pair(Name(name), xobject);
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
            let data = seal(ctx.crypt.as_deref_mut(), stream.raw_data().into_owned());
            let dict = stream.dict();
            let mut out = pdf.stream(target, &data);
            for (key, value) in dict.entries() {
                match key.as_ref() {
                    b"Length" => {} // pdf-writer writes the real length
                    b"Filter" | b"DecodeParms" => {}
                    _ => write_value(out.insert(Name(key.as_ref())), value, ctx),
                }
            }
            write_filters(&mut out, dict, ctx);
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

/// `/Filter` and `/DecodeParms`, minus any `Crypt` stage: the data is already
/// decrypted and the output has no `/Encrypt` to name them (§7.4.10).
/// Anything without a Crypt stage is copied unchanged.
fn write_filters(out: &mut pdf_writer::Dict<'_>, dict: &Dict<'_>, ctx: &mut Ctx<'_>) {
    let is_crypt = |v: &MaybeRef<Object<'_>>| matches!(v, MaybeRef::NotRef(Object::Name(n)) if n.as_ref() == b"Crypt");
    let filter = dict.get_raw::<Object<'_>>(b"Filter");
    let stages: Vec<MaybeRef<Object<'_>>> = match &filter {
        Some(MaybeRef::NotRef(Object::Array(a))) => a.raw_iter().collect(),
        _ => Vec::new(),
    };
    if filter.as_ref().is_some_and(is_crypt) {
        return; // the only stage
    }
    if !stages.iter().any(is_crypt) {
        for key in [b"Filter".as_slice(), b"DecodeParms"] {
            if let Some(value) = dict.get_raw::<Object<'_>>(key) {
                write_value(out.insert(Name(key)), value, ctx);
            }
        }
        return;
    }
    let keep: Vec<bool> = stages.iter().map(|v| !is_crypt(v)).collect();
    let mut f = out.insert(Name(b"Filter")).array();
    for (stage, keep) in stages.into_iter().zip(&keep) {
        if *keep {
            write_value(f.push(), stage, ctx);
        }
    }
    drop(f);
    if let Some(MaybeRef::NotRef(Object::Array(parms))) = dict.get_raw::<Object<'_>>(b"DecodeParms")
    {
        let mut p = out.insert(Name(b"DecodeParms")).array();
        for (item, keep) in parms.raw_iter().zip(&keep) {
            if *keep {
                write_value(p.push(), item, ctx);
            }
        }
    }
}

/// The last revision's trailer dictionary: after the `trailer` keyword of a
/// classic cross-reference table, or a cross-reference stream's dictionary.
pub(crate) fn trailer(src: &Source) -> Option<Dict<'_>> {
    let data: &[u8] = src.data().as_ref();
    let at = data.windows(9).rposition(|w| w == b"startxref")?;
    let mut r = Reader::new(data.get(at + 9..)?);
    r.skip_white_spaces();
    let offset = usize::try_from(r.read_without_context::<i64>()?).ok()?;
    let table = data.get(offset..)?;
    if table.starts_with(b"xref") {
        let at = table.windows(7).position(|w| w == b"trailer")?;
        let mut r = Reader::new(table.get(at + 7..)?);
        r.skip_white_spaces();
        return r.read_without_context::<Dict<'_>>();
    }
    let mut r = Reader::new(table);
    let number = u32::try_from(r.read_without_context::<i64>()?).ok()?;
    r.skip_white_spaces();
    let generation = i32::try_from(r.read_without_context::<i64>()?).ok()?;
    let stream = src
        .xref()
        .get::<Stream<'_>>(ObjectIdentifier::new(number, generation))?;
    Some(stream.dict().clone())
}

fn write_value(obj: Obj<'_>, value: MaybeRef<Object<'_>>, ctx: &mut Ctx<'_>) {
    match value {
        MaybeRef::Ref(r) => obj.primitive(ctx.target(r.into())),
        MaybeRef::NotRef(object) => write_direct(obj, &object, ctx),
    }
}

fn write_direct(obj: Obj<'_>, object: &Object<'_>, ctx: &mut Ctx<'_>) {
    match object {
        Object::Null(_) => obj.primitive(Null),
        Object::Boolean(b) => obj.primitive(*b),
        Object::Number(n) => write_number(obj, *n),
        Object::String(s) => match ctx.crypt.as_deref_mut() {
            Some(crypt) => obj.primitive(Str(&crypt.seal(s.as_bytes()))),
            None => obj.primitive(Str(s.as_bytes())),
        },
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

/// `data` encrypted when the output is, unchanged otherwise.
fn seal(crypt: Option<&mut Crypt>, data: Vec<u8>) -> Vec<u8> {
    match crypt {
        Some(crypt) => crypt.seal(&data),
        None => data,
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
    use crate::test_util::{build, fixture, qpdf_check, stream};
    use crate::Files;

    /// A PDF from object bodies numbered from 1; object 1 is the catalog.
    /// Two pages; page 1 links to page 2 and the catalog opens on page 1.
    fn linked() -> Vec<u8> {
        build(&[
            "<< /Type /Catalog /Pages 2 0 R /OpenAction [3 0 R /Fit] /PageMode /UseNone /PageLabels << /Nums [0 << /S /r >>] >> >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [4 0 R /Fit] >>] >>",
            "<< /Type /Page /Parent 2 0 R >>",
        ])
    }

    fn run(src: &[u8], f: impl FnOnce(&mut Importer<'_>)) -> Vec<u8> {
        let files = Files::from_vecs(vec![src.to_vec()]);
        let src = files.open(0).unwrap();
        let mut out = Output::new();
        let mut importer = out.importer(&src);
        f(&mut importer);
        importer.finish();
        let pdf = out.finish();
        qpdf_check(&pdf);
        pdf
    }

    fn spec(index: usize, turns: u8) -> PageSpec {
        PageSpec {
            index,
            turns,
            overlay: None,
        }
    }

    fn page_dict<T>(pdf: &[u8], index: usize, f: impl FnOnce(&Page<'_>) -> T) -> T {
        let doc = Source::new(pdf.to_vec()).unwrap();
        let page = doc.pages().get(index).unwrap();
        f(page)
    }

    fn catalog_has(pdf: &[u8], key: &[u8]) -> bool {
        let doc = Source::new(pdf.to_vec()).unwrap();
        let root = doc.xref().get::<Dict<'_>>(doc.xref().root_id()).unwrap();
        root.contains_key(key)
    }

    /// The object a `[page /Fit]` destination's first item points to.
    fn dest_target(dest: Array<'_>) -> Option<ObjectIdentifier> {
        match dest.raw_iter().next()? {
            MaybeRef::Ref(r) => Some(r.into()),
            MaybeRef::NotRef(_) => None,
        }
    }

    #[test]
    fn rotation_adds_turns_to_inherited_value() {
        // inherited-3p.pdf sets /Rotate 90 on the page tree root.
        let pdf = run(&fixture("inherited-3p.pdf"), |i| i.pages(&[spec(0, 1)]));
        page_dict(&pdf, 0, |p| {
            assert_eq!(p.raw().get::<i32>(b"Rotate"), Some(180))
        });
        let pdf = run(&fixture("text-2p.pdf"), |i| {
            i.pages(&[spec(0, 3), spec(1, 5)])
        });
        page_dict(&pdf, 0, |p| {
            assert_eq!(p.raw().get::<i32>(b"Rotate"), Some(270))
        });
        page_dict(&pdf, 1, |p| {
            assert_eq!(p.raw().get::<i32>(b"Rotate"), Some(90))
        });
    }

    #[test]
    fn rotation_accepts_reals_and_huge_values() {
        let src = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Rotate 90.0 >>",
            "<< /Type /Page /Parent 2 0 R /Rotate 2147483610 >>",
        ]);
        let pdf = run(&src, |i| i.pages(&[spec(0, 0), spec(1, 1)]));
        page_dict(&pdf, 0, |p| {
            assert_eq!(p.raw().get::<i32>(b"Rotate"), Some(90))
        });
        // 2147483610 = 90 × 23860929, i.e. 90 mod 360; plus one turn.
        page_dict(&pdf, 1, |p| {
            assert_eq!(p.raw().get::<i32>(b"Rotate"), Some(180))
        });
    }

    #[test]
    fn inherited_attributes_resolve_without_parent() {
        let src = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 300 300] /CropBox [10 10 200 200] /Rotate 180 /Resources << /Font << /F1 4 0 R >> >> >>",
            "<< /Type /Page >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
        ]);
        let pdf = run(&src, |i| i.pages(&[spec(0, 0)]));
        page_dict(&pdf, 0, |p| {
            assert_eq!(p.raw().get::<i32>(b"Rotate"), Some(180));
            assert!(p.raw().contains_key(b"CropBox"));
            assert!(p.resources().fonts.contains_key(b"F1"));
        });
    }

    #[test]
    fn page_without_resources_gets_empty_dict() {
        let src = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R >>",
        ]);
        let pdf = run(&src, |i| i.pages(&[spec(0, 0)]));
        page_dict(&pdf, 0, |p| {
            assert!(p.raw().get::<Dict<'_>>(b"Resources").is_some())
        });
    }

    #[test]
    fn links_resolve_regardless_of_call_order() {
        // Catalog requested first, pages appended one call at a time.
        let pdf = run(&linked(), |i| {
            i.catalog();
            i.pages(&[spec(0, 0)]);
            i.pages(&[spec(1, 0)]);
        });
        let doc = Source::new(pdf.clone()).unwrap();
        let pages = doc.pages();
        let first = pages.first().unwrap().raw().obj_id();
        let second = pages.get(1).unwrap().raw().obj_id();
        let root = doc.xref().get::<Dict<'_>>(doc.xref().root_id()).unwrap();
        assert_eq!(
            dest_target(root.get::<Array<'_>>(b"OpenAction").unwrap()),
            first
        );
        let annot = pages
            .first()
            .unwrap()
            .raw()
            .get::<Array<'_>>(b"Annots")
            .unwrap();
        let link = annot.iter::<Dict<'_>>().next().unwrap();
        assert_eq!(dest_target(link.get::<Array<'_>>(b"Dest").unwrap()), second);
    }

    #[test]
    fn links_to_unselected_pages_point_to_null() {
        let pdf = run(&linked(), |i| i.pages(&[spec(0, 0)]));
        let doc = Source::new(pdf.clone()).unwrap();
        let annot = doc
            .pages()
            .first()
            .unwrap()
            .raw()
            .get::<Array<'_>>(b"Annots")
            .unwrap();
        let link = annot.iter::<Dict<'_>>().next().unwrap();
        let target = dest_target(link.get::<Array<'_>>(b"Dest").unwrap()).unwrap();
        assert!(matches!(
            doc.xref().get::<Object<'_>>(target),
            None | Some(Object::Null(_))
        ));
    }

    #[test]
    fn catalog_is_copied_once_without_repeated_pages() {
        let whole = run(&linked(), |i| {
            i.catalog();
            i.pages(&[spec(0, 0), spec(1, 0)]);
        });
        assert!(catalog_has(&whole, b"PageMode"));
        assert!(catalog_has(&whole, b"PageLabels"));

        // Reordered or partial: kept, but page labels count pages by index.
        for pages in [[spec(1, 0), spec(0, 0)].as_slice(), &[spec(1, 0)]] {
            let pdf = run(&linked(), |i| {
                i.catalog();
                i.pages(pages);
            });
            qpdf_check(&pdf);
            assert!(catalog_has(&pdf, b"PageMode"));
            assert!(!catalog_has(&pdf, b"PageLabels"));
        }

        let repeated = run(&linked(), |i| {
            i.catalog();
            i.pages(&[spec(0, 0), spec(0, 0)]);
        });
        assert!(!catalog_has(&repeated, b"PageMode"));

        // Two sources asking for the catalog: the first wins, no duplicate object.
        let files = Files::from_vecs(vec![linked(), linked()]);
        let mut out = Output::new();
        for n in 0..2 {
            let src = files.open(n).unwrap();
            let mut importer = out.importer(&src);
            importer.catalog();
            importer.pages(&[spec(0, 0), spec(1, 0)]);
            importer.finish();
        }
        let pdf = out.finish();
        qpdf_check(&pdf);
        assert!(catalog_has(&pdf, b"PageMode"));
    }

    #[test]
    fn overlay_gets_a_name_the_page_does_not_use() {
        let src = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /DtOverlay0 6 0 R >> >> >>",
            &stream("BT /F1 12 Tf (a) Tj ET /DtOverlay0 Do"),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
            &stream("0 0 m"),
        ]);
        let files = Files::from_vecs(vec![src]);
        let src = files.open(0).unwrap();
        let mut out = Output::new();
        let xobject = out.alloc();
        out.writer()
            .form_xobject(xobject, b"BT ET")
            .bbox(Rect::new(0.0, 0.0, 200.0, 200.0));
        let mut importer = out.importer(&src);
        importer.pages(&[PageSpec {
            overlay: Some(xobject),
            ..spec(0, 0)
        }]);
        importer.finish();
        let pdf = out.finish();
        qpdf_check(&pdf);
        page_dict(&pdf, 0, |p| {
            let r = p.resources();
            assert!(r.fonts.contains_key(b"F1"));
            assert!(r.x_objects.contains_key(b"DtOverlay0"));
            assert!(r.x_objects.contains_key(b"DtOverlay1"));
            let contents = p.raw().get::<Array<'_>>(b"Contents").unwrap();
            assert_eq!(contents.raw_iter().count(), 3);
            assert!(p
                .page_stream()
                .unwrap()
                .trim_ascii_end()
                .ends_with(b"/DtOverlay1 Do Q EMC"));
        });
    }

    #[test]
    fn wrapping_balances_the_original_content() {
        let (open, close) = wrap_streams(b"q 1 0 0 1 5 5 cm Q", b"X");
        assert_eq!(open, b"q\n");
        assert_eq!(close, b"\nQ\n/Artifact BMC q /X Do Q EMC\n");

        // Unclosed q and text object.
        let (open, close) = wrap_streams(b"0.1 0 0 0.1 0 0 cm q BT /F1 1 Tf", b"X");
        assert_eq!(open, b"q\n");
        assert_eq!(close, b"\nET\nQ\nQ\n/Artifact BMC q /X Do Q EMC\n");

        // Extra Q.
        let (open, close) = wrap_streams(b"Q Q 0 0 m", b"X");
        assert_eq!(open, b"q\nq\nq\n");
        assert_eq!(close, b"\nQ\n/Artifact BMC q /X Do Q EMC\n");
    }

    #[test]
    fn crypt_filter_stages_are_dropped() {
        let src = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /PieceInfo << /X 4 0 R >> >>",
            "<< /Length 1 /Filter [/Crypt /ASCIIHexDecode] /DecodeParms [<< /Name /Identity >> null] >>\nstream\n>\nendstream",
        ]);
        let pdf = run(&src, |i| i.pages(&[spec(0, 0)]));
        let text = String::from_utf8_lossy(&pdf);
        assert!(!text.contains("/Crypt"));
        assert!(text.contains("/Filter[/ASCIIHexDecode]/DecodeParms[null]"));
    }

    #[test]
    fn whole_documents_keep_their_info() {
        let src = crate::test_util::build_with_trailer(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
                "<< /Type /Page /Parent 2 0 R >>",
                "<< /Title (Report) /Author <FEFF00C9> /CreationDate (D:20240102030405) /Trapped /True /Custom 5 0 R >>",
                "(x)",
            ],
            "/Info 4 0 R /ID [<00112233> <44556677>] ",
        );
        let pdf = run(&src, |i| {
            i.catalog();
            i.pages(&[PageSpec::from(0)]);
        });
        let text = String::from_utf8_lossy(&pdf);
        // As stored: a date without a time zone stays without one.
        assert!(text.contains("/CreationDate(D:20240102030405)"), "{text}");
        assert!(text.contains("/Trapped/True"));
        let doc = hayro_syntax::Pdf::new(pdf.clone()).unwrap();
        let meta = doc.metadata();
        assert_eq!(meta.title.as_deref(), Some(&b"Report"[..]));
        assert_eq!(meta.author.as_deref(), Some(&[0xFE, 0xFF, 0x00, 0xC9][..]));
        let info = trailer(&doc)
            .and_then(|t| t.get_ref(b"Info"))
            .and_then(|r| doc.xref().get::<Dict<'_>>(r.into()))
            .unwrap();
        let custom = info.get::<SrcString<'_>>(b"Custom").unwrap();
        assert_eq!(custom.as_bytes(), b"x");
        let id = trailer(&doc).unwrap().get::<Array<'_>>(b"ID").unwrap();
        let id: Vec<Vec<u8>> = id
            .iter::<SrcString<'_>>()
            .map(|s| s.as_bytes().to_vec())
            .collect();
        assert_eq!(
            id,
            [vec![0x00, 0x11, 0x22, 0x33], vec![0x44, 0x55, 0x66, 0x77]]
        );

        // A selection of pages isn't the whole document: no info.
        let three = fixture("inherited-3p.pdf");
        let pdf = run(&three, |i| {
            i.catalog();
            i.pages(&[PageSpec::from(1)]);
        });
        assert!(!String::from_utf8_lossy(&pdf).contains("/Info"));
    }

    #[test]
    fn geometry_matches_written_page() {
        let files = Files::from_vecs(vec![fixture("inherited-3p.pdf")]);
        let src = files.open(0).unwrap();
        let g = Geometry::of(&src, spec(0, 1)).unwrap();
        assert_eq!(g.rotate, 180);
        assert!(g.x1 > g.x0 && g.y1 > g.y0);
        assert!(Geometry::of(&src, PageSpec::from(99)).is_none());
    }

    #[test]
    fn balance_scan_survives_malformed_tokens() {
        // A stray token, then a second q that stays open.
        let (_, close) = wrap_streams(b"q 0 0 1 rg ) ] } q 0.5 0 0 0.5 0 0 cm", b"X");
        assert!(close.starts_with(b"\nQ\nQ\nQ\n"));
        // q/Q inside strings, names, comments and inline images don't count.
        let content = b"(Q \\) ( Q )) Tj /Q gs % Q\nBI /W 1 /H 1 ID Qq EI q";
        let (open, close) = wrap_streams(content, b"X");
        assert_eq!(open, b"q\n");
        assert!(close.starts_with(b"\nQ\nQ\n/Artifact"));
    }

    #[test]
    fn decode_parms_are_kept_without_crypt() {
        let src = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /PieceInfo << /X 4 0 R >> >>",
            "<< /Length 1 /Filter [/ASCIIHexDecode] /DecodeParms << /K 1 >> >>\nstream\n>\nendstream",
        ]);
        let pdf = run(&src, |i| i.pages(&[spec(0, 0)]));
        assert!(
            String::from_utf8_lossy(&pdf).contains("/Filter[/ASCIIHexDecode]/DecodeParms<</K 1>>")
        );
    }

    #[test]
    fn catalog_needs_an_empty_output() {
        let files = Files::from_vecs(vec![fixture("text-2p.pdf"), linked()]);
        let mut out = Output::new();
        let a = files.open(0).unwrap();
        out.import_pages(&a, &[spec(0, 0)]);
        let b = files.open(1).unwrap();
        let mut importer = out.importer(&b);
        importer.catalog();
        importer.pages(&[spec(0, 0), spec(1, 0)]);
        importer.finish();
        let pdf = out.finish();
        qpdf_check(&pdf);
        assert!(!catalog_has(&pdf, b"PageMode"));
    }
}
