//! Builds a new PDF from pages of existing ones.
//!
//! This is the shared primitive behind every structural operation. A page is
//! copied with everything it references (fonts, images, annotations), each
//! object exactly once per source file, with references renumbered. Inherited
//! page attributes are resolved so the page stands alone.
//!
//! Operations that keep a whole document (rotate, stamp, compress) also copy
//! the document-level catalog entries (bookmarks, forms, names, page labels)
//! with [`Importer::catalog`]. Those that combine or divide documents (merge,
//! split) carry the bookmarks, form fields and page labels of the pages they
//! copy with [`Importer::bookmarks_and_forms`].

mod forms;
mod labels;
mod outline;

pub(crate) use forms::text as text_string;

use crate::content::Tokens;
use crate::crypt::{Crypt, Opener};
use crate::input::trailer;
use crate::pending::{Direction, Job, Pending};
use crate::pictures::Replacement;
use crate::Error;
use hayro_syntax::object::Stream;
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier, Rect as SrcRect,
    String as SrcString,
};
use hayro_syntax::page::{Page, Resources, Rotation};
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Null, Obj, Pdf, Rect, Ref, Settings, Str};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub(crate) use forms::Form;
pub use labels::PageLabels;
pub(crate) use outline::Item;
pub use outline::NamedDests;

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
    /// Bookmarks gathered from the sources, written by [`Output::finish`].
    outline: Vec<Item>,
    /// Form fields gathered from the sources, written by [`Output::finish`].
    form: Form,
    /// The page labels of the pages carried, one per page, written by
    /// [`Output::finish`] when a source had any.
    labels: Vec<labels::Label>,
    labelled: bool,
    /// AES left to the caller.
    later: Later,
}

/// Large streams whose AES is left to the caller (ADR 0030).
#[derive(Default)]
struct Later {
    /// Decrypts the source's large streams, for a copy without encryption.
    opener: Option<Opener>,
    jobs: Vec<Job>,
    /// A stream left to the caller wasn't found where it was written.
    lost: bool,
}

impl Default for Output {
    fn default() -> Self {
        Self::new()
    }
}

/// Room for a document about `bytes` long, with a margin for what a copy
/// adds (cross-reference table, new objects, encryption padding).
fn room_for(bytes: usize) -> usize {
    bytes.saturating_add(bytes / 64).saturating_add(64 * 1024)
}

impl Output {
    /// Start an empty document.
    pub fn new() -> Self {
        Self::with_capacity(8 * 1024)
    }

    /// Start an empty document with room for about `bytes` of output, e.g.
    /// the size of the input it copies. A buffer that grows by doubling
    /// briefly holds the old and the new copy, up to three times the
    /// document, and wasm memory never shrinks: a buffer sized up front
    /// needs about one.
    pub fn sized_for(bytes: usize) -> Self {
        Self::with_capacity(room_for(bytes))
    }

    fn with_capacity(capacity: usize) -> Self {
        let mut next = 1;
        let catalog = alloc(&mut next);
        let pages = alloc(&mut next);
        Self {
            pdf: Pdf::with_settings_and_capacity(Settings { pretty: false }, capacity),
            next,
            catalog,
            pages,
            kids: Vec::new(),
            catalog_written: false,
            crypt: None,
            has_id: false,
            outline: Vec::new(),
            form: Form::default(),
            labels: Vec::new(),
            labelled: false,
            later: Later::default(),
        }
    }

    /// Start an empty document whose imported objects are encrypted.
    /// Objects the caller writes with [`Output::writer`] are not.
    pub(crate) fn encrypted(crypt: Crypt, bytes: usize) -> Self {
        Self {
            crypt: Some(crypt),
            ..Self::sized_for(bytes)
        }
    }

    /// Leave the decryption of the source's large streams to the caller;
    /// see [`Output::finish_pending`]. For an output without encryption.
    pub(crate) fn opening(mut self, opener: Opener) -> Self {
        debug_assert!(self.crypt.is_none(), "decrypted for an encrypted copy");
        self.later.opener = Some(opener);
        self
    }

    /// Finish the document, with the AES of the large streams still to do:
    /// those an [`Opener`] decrypts, or those a deferring [`Crypt`] seals.
    ///
    /// Errors: [`Error::BadRequest`] if a stream left to the caller can't be
    /// found in the output (never with the pinned writer).
    pub(crate) fn finish_pending(mut self) -> Result<Pending, Error> {
        let later = std::mem::take(&mut self.later);
        let (key, direction) = match (&self.crypt, &later.opener) {
            (Some(crypt), _) => (Some(crypt.key()), Direction::Encrypt),
            (None, Some(opener)) => (Some(opener.key()), Direction::Decrypt),
            (None, None) => (None, Direction::Decrypt),
        };
        if later.lost {
            return Err(Error::BadRequest);
        }
        Ok(Pending {
            bytes: self.finish(),
            key,
            direction,
            jobs: later.jobs,
        })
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
        debug_assert!(
            self.crypt.is_none(),
            "objects written here aren't encrypted"
        );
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
            keep_catalog: None,
            keep_page: None,
            carry: false,
            labels: None,
            form_pending: false,
            rewrites: Rewrites::default(),
            replaced: None,
            first,
            contents: HashMap::new(),
            annots_at: HashMap::new(),
            page_skip: &[],
            info_keep: None,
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
            let outline = outline::write(&mut self);
            let form = forms::write(&mut self);
            let mut catalog = self.pdf.catalog(self.catalog);
            catalog.pages(self.pages);
            if let Some(outline) = outline {
                catalog.outlines(outline);
            }
            if let Some(form) = form {
                catalog.insert(Name(b"AcroForm")).primitive(form);
            }
            // Only when every page has its label: pages added otherwise
            // have none to give.
            if self.labelled && self.labels.len() == self.kids.len() {
                labels::write(
                    catalog.insert(Name(b"PageLabels")),
                    &self.labels,
                    self.crypt.as_mut(),
                );
            }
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
        } else {
            // Pinned pdf-writer always writes a classic trailer; tests cover it.
            debug_assert!(false, "no trailer to add /Encrypt to");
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
    /// When given, the only catalog and page entries copied.
    keep_catalog: Option<&'a [&'a [u8]]>,
    keep_page: Option<&'a [&'a [u8]]>,
    /// Carry the bookmarks and form fields of the pages written.
    carry: bool,
    /// The source's page labels, when carrying.
    labels: Option<&'a PageLabels>,
    /// The form is still to be gathered, at the first pages written.
    form_pending: bool,
    rewrites: Rewrites<'a>,
    /// Pictures to write with new data (lossy compression).
    replaced: Option<&'a HashMap<ObjectIdentifier, Replacement>>,
    /// The output had no pages when this importer started.
    first: bool,
    /// Pages written with new content, by source index (redaction).
    contents: HashMap<usize, PageContent>,
    /// Annotations left out of pages by their place in `/Annots`, for
    /// those that aren't objects of their own: by source page index.
    annots_at: HashMap<usize, Vec<usize>>,
    /// Entries left out of every page.
    page_skip: &'a [&'a [u8]],
    /// Which document information entries to keep: all without one.
    info_keep: Option<&'a dyn Fn(&Object<'_>) -> bool>,
}

/// A page's new content stream, and its resources: its own with these
/// XObjects added, or only these.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PageContent {
    pub(crate) contents: Ref,
    pub(crate) x_objects: Vec<(Vec<u8>, Ref)>,
    /// XObjects of the resources left out.
    pub(crate) dropped: Vec<Vec<u8>>,
    pub(crate) own_resources: bool,
}

/// Changes to objects as they are copied, for carrying bookmarks and forms.
#[derive(Default)]
struct Rewrites<'a> {
    /// Source objects left out: references to them become null, and arrays
    /// drop them (form fields with no widget on a page written).
    skip: HashSet<ObjectIdentifier>,
    /// Top-level field names of this source, as text, written with a
    /// number.
    names: Vec<(String, u32)>,
    /// When carrying forms, the top-level names this source's kept fields
    /// define: an action's name for any other field matches none.
    known: Option<Vec<String>>,
    /// Form fields written with changed entries, and their ids.
    edited: HashSet<ObjectIdentifier>,
    fields: Vec<(ObjectIdentifier, forms::Edit)>,
    /// Default-resource names (`/DR`) an earlier source took, and the names
    /// this source's entries take instead, in `/DA` strings too.
    renamed: Vec<(Vec<u8>, Vec<u8>)>,
    /// Named destinations, written as the explicit destination they name:
    /// the output has no name tree of its own.
    dests: Option<&'a NamedDests<'a>>,
    /// Objects written with entries set or removed (filling a form), and
    /// the same for the catalog's `/AcroForm` when it is direct.
    entries: HashMap<ObjectIdentifier, Vec<Entry>>,
    form_entries: Vec<Entry>,
    /// The same for the catalog's `/Names`.
    names_entries: Vec<Entry>,
    /// When given, the only entries annotations and form fields keep.
    keep_annot: Option<&'a [&'a [u8]]>,
}

/// An entry an object is written with: its key, and its new value, or none
/// to leave it out.
pub(crate) type Entry = (&'static [u8], Option<Value>);

/// A value set by an [`Entry`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Name(Vec<u8>),
    /// Text, encrypted with the output.
    Str(Vec<u8>),
    Strs(Vec<Vec<u8>>),
    Ints(Vec<i32>),
    Refs(Vec<Ref>),
    Bool(bool),
    Int(i32),
    Ref(Ref),
    /// An appearance dictionary with this normal appearance.
    Appearance(Ref),
}

impl Value {
    fn write(&self, obj: Obj<'_>, ctx: &mut Ctx<'_>) {
        match self {
            Value::Name(name) => obj.primitive(Name(name)),
            Value::Str(text) => obj.primitive(Str(&seal(ctx.crypt.as_deref_mut(), text))),
            Value::Strs(texts) => {
                let mut array = obj.array();
                for text in texts {
                    array.item(Str(&seal(ctx.crypt.as_deref_mut(), text)));
                }
            }
            Value::Ints(ints) => {
                obj.array().items(ints.iter().copied());
            }
            Value::Refs(refs) => {
                obj.array().items(refs.iter().copied());
            }
            Value::Bool(b) => obj.primitive(*b),
            Value::Int(n) => obj.primitive(*n),
            Value::Ref(r) => obj.primitive(*r),
            Value::Appearance(r) => {
                obj.dict().pair(Name(b"N"), *r);
            }
        }
    }
}

/// `dict`'s entries with `entries` set or removed in their place.
fn write_with(
    out: &mut pdf_writer::Dict<'_>,
    dict: &Dict<'_>,
    entries: &[Entry],
    ctx: &mut Ctx<'_>,
) {
    write_entries(out, dict, ctx, &|key| {
        entries.iter().any(|(k, _)| *k == key)
    });
    for (key, value) in entries {
        if let Some(value) = value {
            value.write(out.insert(Name(key)), ctx);
        }
    }
}

impl<'a> Importer<'a> {
    /// Number of pages in the source.
    pub fn source_pages(&self) -> usize {
        self.src.pages().len()
    }

    /// Append pages in the given order. Out-of-range indices are ignored;
    /// a page may appear more than once.
    pub fn pages(&mut self, specs: &[PageSpec]) {
        if std::mem::take(&mut self.form_pending) {
            let pages: Vec<usize> = specs.iter().map(|spec| spec.index).collect();
            self.gather_form(&pages);
        }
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
    /// become null. Page labels refer to pages by index: in a new order,
    /// they are written anew, each page with its own label.
    pub fn catalog(&mut self) {
        self.copy_catalog = true;
    }

    /// Carry this source's bookmarks and form fields into the output, for
    /// the pages written: those that lead to them, and fields with a widget
    /// on one. Bookmarks follow those already gathered, and a field whose
    /// name an earlier source took gets a numbered one, so fields of
    /// different documents don't share a value. Named destinations (`dests`,
    /// read once per source), in bookmarks and links, are written as the
    /// destination they name. Each page takes its label from `labels`, also
    /// read once per source. Call before [`Importer::pages`]; the form is
    /// gathered from the pages of its first call.
    pub fn bookmarks_and_forms(&mut self, dests: &'a NamedDests<'a>, labels: &'a PageLabels) {
        self.carry = true;
        self.labels = Some(labels);
        self.form_pending = true;
        self.rewrites.dests = Some(dests);
    }

    /// Write object `id` with `entries` set or removed. Call before pages.
    pub(crate) fn set_entries(&mut self, id: ObjectIdentifier, entries: Vec<Entry>) {
        self.rewrites.edited.insert(id);
        // The first list given for an object applies.
        self.rewrites.entries.entry(id).or_insert(entries);
    }

    /// The same for the catalog's `/AcroForm`, when it isn't an object of
    /// its own.
    pub(crate) fn set_form_entries(&mut self, entries: Vec<Entry>) {
        self.rewrites.form_entries = entries;
    }

    /// Leave these objects out: references to them become null, and pages'
    /// `/Annots` and fields' `/Kids` drop them. Call before pages.
    pub(crate) fn leave_out(&mut self, ids: impl IntoIterator<Item = ObjectIdentifier>) {
        self.rewrites.skip.extend(ids);
    }

    /// The output reference of source object `id`, which is copied.
    pub(crate) fn target(&mut self, id: ObjectIdentifier) -> Ref {
        let Output { next, .. } = &mut *self.out;
        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            source_pages: &self.source_pages,
            next,
            crypt: None,
            rewrites: &self.rewrites,
        };
        ctx.target(id)
    }

    /// The output, for writing new objects between [`Importer::target`]s.
    pub(crate) fn output(&mut self) -> &mut Output {
        self.out
    }

    /// Leave these entries out when copying the catalog, e.g. claims about
    /// the document that the caller's changes make untrue.
    pub fn skip_catalog_entries(&mut self, keys: &'a [&'a [u8]]) {
        self.skip_catalog = keys;
    }

    /// Copy only these catalog entries, and only these page entries,
    /// before the entries skipped are left out.
    pub(crate) fn keep_only(&mut self, catalog: &'a [&'a [u8]], page: &'a [&'a [u8]]) {
        self.keep_catalog = Some(catalog);
        self.keep_page = Some(page);
    }

    /// Keep only these entries of annotations and form fields, wherever
    /// they're written.
    pub(crate) fn keep_annot_entries(&mut self, keys: &'a [&'a [u8]]) {
        self.rewrites.keep_annot = Some(keys);
    }

    /// Write these pictures with their new JPEG data.
    pub(crate) fn replace(&mut self, pictures: &'a HashMap<ObjectIdentifier, Replacement>) {
        self.replaced = Some(pictures);
    }

    /// Write source page `index` with this content. Call before pages.
    pub(crate) fn set_content(&mut self, index: usize, content: PageContent) {
        self.contents.insert(index, content);
    }

    /// Leave out the annotations at these places in page `index`'s
    /// `/Annots`. Call before pages.
    pub(crate) fn leave_out_annots(&mut self, index: usize, places: Vec<usize>) {
        self.annots_at.insert(index, places);
    }

    /// Leave these entries out of every page.
    pub(crate) fn skip_page_entries(&mut self, keys: &'a [&'a [u8]]) {
        self.page_skip = keys;
    }

    /// Keep only the document information entries `keep` accepts; none
    /// leaves the dictionary out.
    pub(crate) fn keep_info(&mut self, keep: &'a dyn Fn(&Object<'_>) -> bool) {
        self.info_keep = Some(keep);
    }

    /// The same as [`Importer::set_form_entries`] for the catalog's `/Names`.
    pub(crate) fn set_names_entries(&mut self, entries: Vec<Entry>) {
        self.rewrites.names_entries = entries;
    }

    /// A copy of Form XObject `id` with content `data`, its resources
    /// with these XObjects added. None when `id` isn't a stream.
    pub(crate) fn derived_form(
        &mut self,
        id: ObjectIdentifier,
        data: &[u8],
        x_objects: &[(Vec<u8>, Ref)],
        dropped: &[Vec<u8>],
    ) -> Option<Ref> {
        let stream = self.src.xref().get::<Stream<'_>>(id)?;
        let Output {
            pdf, next, crypt, ..
        } = &mut *self.out;
        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            source_pages: &self.source_pages,
            next,
            crypt: crypt.as_mut(),
            rewrites: &self.rewrites,
        };
        let target = alloc(ctx.next);
        let data = seal(ctx.crypt.as_deref_mut(), data);
        let dict = stream.dict();
        let mut out = pdf.stream(target, &data);
        for (key, value) in dict.entries() {
            match key.as_ref() {
                // Private application data may hold the content as it was.
                b"Length" | b"Filter" | b"DecodeParms" | b"DL" | b"PieceInfo" => {}
                b"Resources" if !x_objects.is_empty() => {}
                _ => write_value(out.insert(Name(key.as_ref())), value, &mut ctx),
            }
        }
        if !x_objects.is_empty() {
            let resources = dict
                .get::<Dict<'_>>(b"Resources")
                .map(Resources::new)
                .unwrap_or_else(|| Resources::new(Dict::default()));
            write_resources(
                out.insert(Name(b"Resources")),
                &resources,
                x_objects,
                dropped,
                &mut ctx,
            );
        }
        Some(target)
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
        if self.carry {
            // Page labels follow their pages (a file without any counts its
            // own pages from 1).
            if let Some(labels) = self.labels {
                self.out.labelled |= labels.any();
                for &index in &self.order {
                    self.out.labels.push(labels.label(index));
                }
            }
            // Forms first: they decide which objects are left out.
            self.gather_outline();
        }
        while let Some((id, target)) = self.queue.pop() {
            let Output {
                pdf,
                next,
                crypt,
                later,
                ..
            } = &mut *self.out;
            let mut ctx = Ctx {
                map: &mut self.map,
                queue: &mut self.queue,
                source_pages: &self.source_pages,
                next,
                crypt: crypt.as_mut(),
                rewrites: &self.rewrites,
            };
            let replaced = self.replaced.and_then(|r| r.get(&id));
            write_indirect(pdf, &mut ctx, later, self.src, id, target, replaced);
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
            rewrites: &self.rewrites,
        };
        let kept: Vec<_> = source
            .entries()
            .filter(|(key, _)| match self.info_keep {
                None => true,
                Some(keep) => source
                    .get::<Object<'_>>(key.as_ref())
                    .is_some_and(|value| keep(&value)),
            })
            .collect();
        if kept.is_empty() && self.info_keep.is_some() {
            return;
        }
        let id = alloc(ctx.next);
        let mut info = pdf.document_info(id);
        for (key, value) in kept {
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
            rewrites: &self.rewrites,
        };
        let mut out = pdf.catalog(*id);
        out.pages(*pages);
        for (key, value) in catalog.entries() {
            // Perms (signatures) and the old page tree no longer apply; Threads
            // point at page beads, which aren't copied.
            if matches!(key.as_ref(), b"Type" | b"Pages" | b"Perms" | b"Threads")
                || self.skip_catalog.contains(&key.as_ref())
                || self
                    .keep_catalog
                    .is_some_and(|keep| !keep.contains(&key.as_ref()))
            {
                continue;
            }
            // Page labels count pages by index: in a new order, each page
            // takes its own label along.
            if key.as_ref() == b"PageLabels" && !in_order {
                let source = PageLabels::new(self.src);
                if source.any() {
                    let labels: Vec<labels::Label> =
                        self.order.iter().map(|&i| source.label(i)).collect();
                    labels::write(
                        out.insert(Name(b"PageLabels")),
                        &labels,
                        ctx.crypt.as_deref_mut(),
                    );
                }
                continue;
            }
            match value {
                MaybeRef::NotRef(Object::Dict(form))
                    if key.as_ref() == b"AcroForm" && !self.rewrites.form_entries.is_empty() =>
                {
                    let entries = &self.rewrites.form_entries;
                    write_with(
                        &mut out.insert(Name(b"AcroForm")).dict(),
                        &form,
                        entries,
                        &mut ctx,
                    );
                }
                MaybeRef::NotRef(Object::Dict(names))
                    if key.as_ref() == b"Names" && !self.rewrites.names_entries.is_empty() =>
                {
                    let entries = &self.rewrites.names_entries;
                    write_with(
                        &mut out.insert(Name(b"Names")).dict(),
                        &names,
                        entries,
                        &mut ctx,
                    );
                }
                value => write_value(out.insert(Name(key.as_ref())), value, &mut ctx),
            }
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
            pdf.stream(open_ref, &seal(crypt.as_mut(), &open));
            pdf.stream(close_ref, &seal(crypt.as_mut(), &close));
            (name, xobject, open_ref, close_ref)
        });

        let mut ctx = Ctx {
            map: &mut self.map,
            queue: &mut self.queue,
            source_pages: &self.source_pages,
            next,
            crypt: crypt.as_mut(),
            rewrites: &self.rewrites,
        };
        let content = self.contents.get(&spec.index);
        let dropped = self.annots_at.get(&spec.index);
        // Entries set aside for this page: those removed are left out.
        let removed = raw.obj_id().and_then(|id| self.rewrites.entries.get(&id));
        let removed =
            |key: &[u8]| removed.is_some_and(|e| e.iter().any(|(k, v)| *k == key && v.is_none()));
        let mut dict = pdf.indirect(target).dict();
        dict.pair(Name(b"Type"), Name(b"Page"));
        dict.pair(Name(b"Parent"), *pages);
        dict.pair(Name(b"Rotate"), rotation(page, spec.turns));

        for (key, value) in raw.entries() {
            match key.as_ref() {
                // Rewritten above. B (article beads) points into threads we don't copy.
                b"Type" | b"Parent" | b"Rotate" | b"B" => {}
                b"Contents" | b"Resources" if overlay.is_some() || content.is_some() => {}
                key if self.page_skip.contains(&key)
                    || removed(key)
                    || self.keep_page.is_some_and(|keep| !keep.contains(&key)) => {}
                // Annotations left out (a locked form's widgets) leave the list.
                b"Annots" if !self.rewrites.skip.is_empty() || dropped.is_some() => {
                    let mut out = dict.insert(Name(b"Annots")).array();
                    for (at, annot) in raw
                        .get::<Array<'_>>(b"Annots")
                        .iter()
                        .flat_map(Array::raw_iter)
                        .enumerate()
                    {
                        let skipped = matches!(&annot, MaybeRef::Ref(r) if self.rewrites.skip.contains(&(*r).into()))
                            || dropped.is_some_and(|d| d.contains(&at));
                        if !skipped {
                            write_value(out.push(), annot, &mut ctx);
                        }
                    }
                }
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
        match (content, overlay) {
            (Some(content), _) => {
                dict.pair(Name(b"Contents"), content.contents);
                let empty = Resources::new(Dict::default());
                let resources = if content.own_resources {
                    page.resources()
                } else {
                    &empty
                };
                write_resources(
                    dict.insert(Name(b"Resources")),
                    resources,
                    &content.x_objects,
                    &content.dropped,
                    &mut ctx,
                );
            }
            (None, Some((name, xobject, open, close))) => {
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
                    page.resources(),
                    &[(name, xobject)],
                    &[],
                    &mut ctx,
                );
            }
            (None, None) if !raw.contains_key(b"Resources") => {
                write_resources(
                    dict.insert(Name(b"Resources")),
                    page.resources(),
                    &[],
                    &[],
                    &mut ctx,
                );
            }
            (None, None) => {}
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

/// Reference bookkeeping while copying from one source.
struct Ctx<'c> {
    map: &'c mut HashMap<ObjectIdentifier, Ref>,
    queue: &'c mut Vec<(ObjectIdentifier, Ref)>,
    source_pages: &'c HashSet<ObjectIdentifier>,
    next: &'c mut i32,
    crypt: Option<&'c mut Crypt>,
    rewrites: &'c Rewrites<'c>,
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

/// Resources (a page's effective ones), plus `extra` XObjects (an
/// overlay, redacted forms) and without the `dropped` ones. Always
/// written, even when empty: `/Resources` is required.
fn write_resources(
    obj: Obj<'_>,
    r: &Resources<'_>,
    extra: &[(Vec<u8>, Ref)],
    dropped: &[Vec<u8>],
    ctx: &mut Ctx<'_>,
) {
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
        let (extra, dropped) = if key == b"XObject" {
            (extra, dropped)
        } else {
            (&[][..], &[][..])
        };
        if sub.entries().next().is_none() && extra.is_empty() {
            continue;
        }
        let mut out = dict.insert(Name(key)).dict();
        for (name, value) in sub.entries() {
            if dropped.iter().any(|d| d.as_slice() == name.as_ref()) {
                continue;
            }
            write_value(out.insert(Name(name.as_ref())), value, ctx);
        }
        for (name, xobject) in extra {
            out.pair(Name(name), *xobject);
        }
    }
}

fn write_indirect(
    pdf: &mut Pdf,
    ctx: &mut Ctx<'_>,
    later: &mut Later,
    src: &Source,
    id: ObjectIdentifier,
    target: Ref,
    replaced: Option<&Replacement>,
) {
    // A field left out, reached through a reference to it.
    let object = match src.xref().get::<Object<'_>>(id) {
        Some(object) if !ctx.rewrites.skip.contains(&id) => object,
        _ => {
            pdf.indirect(target).primitive(Null);
            return;
        }
    };
    if let (Object::Stream(stream), Some(new)) = (&object, replaced) {
        write_picture(pdf, ctx, stream.dict(), new, target);
        return;
    }
    match object {
        Object::Stream(stream) => {
            // Decrypted but still compressed: copied without re-encoding.
            // Large streams' AES is left to the caller (ADR 0030): what is
            // written is the source's ciphertext, or the plaintext and room
            // for its padding, which the caller turns over in place.
            let file: &[u8] = src.data().as_ref();
            let opened = later
                .opener
                .as_ref()
                .and_then(|opener| opener.open_later(file, &stream));
            let raw;
            let (data, job) = match opened {
                Some((iv, start, tail)) => (
                    Cow::Borrowed(start),
                    Some(Job {
                        at: 0,
                        len: start.len(),
                        iv,
                        tail: tail.to_vec(),
                    }),
                ),
                None => {
                    raw = stream.raw_data();
                    match ctx.crypt.as_deref_mut() {
                        Some(crypt) if crypt.defers(raw.len()) => {
                            let (iv, sealed) = crypt.seal_later(&raw);
                            let job = Job {
                                at: 16, // after the IV
                                len: raw.len(),
                                iv,
                                tail: Vec::new(),
                            };
                            (Cow::Owned(sealed), Some(job))
                        }
                        crypt => (seal(crypt, &raw), None),
                    }
                }
            };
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
            drop(out);
            if let Some(mut job) = job {
                match placed(pdf.as_bytes(), &data) {
                    Some(at) => {
                        job.at += at;
                        later.jobs.push(job);
                    }
                    None => later.lost = true,
                }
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
        Object::Dict(dict) if ctx.rewrites.edited.contains(&id) => {
            let rewrites = ctx.rewrites;
            let mut out = pdf.indirect(target).dict();
            let edit = rewrites
                .fields
                .iter()
                .find(|(field, _)| *field == id)
                .map(|(_, e)| e);
            if let Some(entries) = rewrites.entries.get(&id) {
                write_with(&mut out, &dict, entries, ctx);
            } else {
                write_entries(&mut out, &dict, ctx, &|key| {
                    edit.is_some_and(|e| e.replaces(key))
                });
                if let Some(edit) = edit {
                    edit.write(&mut out, &dict, ctx);
                }
            }
        }
        other => write_direct(pdf.indirect(target), &other, ctx),
    }
}

/// A picture with its new JPEG: what describes the old data goes, the rest
/// (soft mask, intent, metadata, optional content) is copied.
fn write_picture(
    pdf: &mut Pdf,
    ctx: &mut Ctx<'_>,
    dict: &Dict<'_>,
    new: &Replacement,
    target: Ref,
) {
    let data = seal(ctx.crypt.as_deref_mut(), &new.data);
    let mut out = pdf.stream(target, &data);
    for (key, value) in dict.entries() {
        match key.as_ref() {
            // Describe the old data: its size, encoding, decoded length
            // (`DL`) and digital ID (`ID`, 14.10.6).
            b"Length" | b"Filter" | b"DecodeParms" | b"Width" | b"Height" | b"BitsPerComponent"
            | b"DL" | b"ID" => {}
            b"ColorSpace" if !new.keep_space => {}
            _ => write_value(out.insert(Name(key.as_ref())), value, ctx),
        }
    }
    out.pair(Name(b"Width"), new.width as i32);
    out.pair(Name(b"Height"), new.height as i32);
    out.pair(Name(b"BitsPerComponent"), 8);
    if !new.keep_space {
        out.pair(Name(b"ColorSpace"), Name(b"DeviceRGB"));
    }
    out.pair(Name(b"Filter"), Name(b"DCTDecode"));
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

fn write_value(obj: Obj<'_>, value: MaybeRef<Object<'_>>, ctx: &mut Ctx<'_>) {
    match value {
        MaybeRef::Ref(r) if ctx.rewrites.skip.contains(&r.into()) => obj.primitive(Null),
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
        Object::Dict(dict) => write_entries(&mut obj.dict(), dict, ctx, &|_| false),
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

/// Whether `dict` is an annotation (12.5.2) or a form field (12.7.4):
/// not an action, which also names fields by `/T`.
fn annot_or_field(dict: &Dict<'_>) -> bool {
    let annot = dict.get::<SrcName<'_>>(b"Type").as_deref() == Some(b"Annot")
        || (dict.contains_key(b"Subtype") && dict.contains_key(b"Rect"));
    let field = !dict.contains_key(b"S")
        && (dict.contains_key(b"FT")
            || (dict.contains_key(b"T")
                && (dict.contains_key(b"Kids") || dict.contains_key(b"Parent"))));
    annot || field
}

/// A dictionary's entries, but those `leave` names.
fn write_entries(
    out: &mut pdf_writer::Dict<'_>,
    dict: &Dict<'_>,
    ctx: &mut Ctx<'_>,
    leave: &dyn Fn(&[u8]) -> bool,
) {
    // A signature value is never encrypted (ISO 32000-2 §7.6.2).
    let signature = matches!(
        dict.get::<SrcName<'_>>(b"Type").as_deref(),
        Some(b"Sig" | b"DocTimeStamp")
    );
    // A link's or a go-to action's named destination.
    let named = |key: &[u8]| {
        key == b"Dest" || (key == b"D" && dict.get::<SrcName<'_>>(b"S").as_deref() == Some(b"GoTo"))
    };
    let keep = ctx.rewrites.keep_annot.filter(|_| annot_or_field(dict));
    let kept = |key: &[u8]| keep.is_none_or(|keep| keep.contains(&key));
    for (key, value) in dict
        .entries()
        .filter(|(key, _)| !leave(key.as_ref()) && kept(key.as_ref()))
    {
        // Left-out fields leave a field's `/Kids`; a form action's field
        // list keeps a place for them, and renamed fields' names.
        match (key.as_ref(), &value) {
            // The array may be an object of its own.
            (b"Kids", _) if !ctx.rewrites.skip.is_empty() => {
                if let Some(kids) = dict.get::<Array<'_>>(b"Kids") {
                    let mut out = out.insert(Name(b"Kids")).array();
                    for kid in kids.raw_iter() {
                        if !matches!(&kid, MaybeRef::Ref(r) if ctx.rewrites.skip.contains(&(*r).into()))
                        {
                            write_value(out.push(), kid, ctx);
                        }
                    }
                    continue;
                }
            }
            (b"Fields", _) | (b"T", _) if forms::acts_on_fields(dict, key.as_ref()) => {
                forms::write_targets(
                    out.insert(Name(key.as_ref())),
                    dict,
                    key.as_ref(),
                    value,
                    ctx,
                );
                continue;
            }
            _ => {}
        }
        match value {
            MaybeRef::NotRef(Object::String(s)) if signature && key.as_ref() == b"Contents" => {
                out.pair(Name(b"Contents"), Str(s.as_bytes()));
            }
            // A field's or free text's default appearance names a
            // default resource, which may be renamed.
            // The string may be an object of its own.
            MaybeRef::Ref(_) | MaybeRef::NotRef(Object::String(_))
                if key.as_ref() == b"DA" && !ctx.rewrites.renamed.is_empty() =>
            {
                match dict.get::<SrcString<'_>>(b"DA") {
                    Some(s) => {
                        let da = forms::rename(s.as_bytes(), &ctx.rewrites.renamed);
                        let da = seal(ctx.crypt.as_deref_mut(), &da);
                        out.pair(Name(b"DA"), Str(&da));
                    }
                    None => write_value(out.insert(Name(b"DA")), value, ctx),
                }
            }
            _ if named(key.as_ref()) => match outline::resolve(&value, ctx.rewrites) {
                Some(dest) => {
                    let dest = Object::Array(dest);
                    write_direct(out.insert(Name(key.as_ref())), &dest, ctx);
                }
                None => write_value(out.insert(Name(key.as_ref())), value, ctx),
            },
            _ => write_value(out.insert(Name(key.as_ref())), value, ctx),
        }
    }
}

/// `data` encrypted when the output is, unchanged otherwise.
/// Where the stream data just written starts: pdf-writer ends a stream with
/// its data, then this.
fn placed(written: &[u8], data: &[u8]) -> Option<usize> {
    const END: &[u8] = b"\nendstream\nendobj\n";
    let at = written.len().checked_sub(END.len() + data.len())?;
    let head = data.len().min(16);
    let found = written.get(at.checked_sub(7)?..at) == Some(b"stream\n")
        && written.get(at + data.len()..) == Some(END)
        && written.get(at..at + head) == data.get(..head);
    found.then_some(at)
}

fn seal<'d>(crypt: Option<&mut Crypt>, data: &'d [u8]) -> Cow<'d, [u8]> {
    match crypt {
        Some(crypt) => Cow::Owned(crypt.seal(data)),
        None => Cow::Borrowed(data),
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

        // Reordered or partial: kept, and page labels written anew for the
        // pages in their new places.
        for pages in [[spec(1, 0), spec(0, 0)].as_slice(), &[spec(1, 0)]] {
            let pdf = run(&linked(), |i| {
                i.catalog();
                i.pages(pages);
            });
            qpdf_check(&pdf);
            assert!(catalog_has(&pdf, b"PageMode"));
            assert!(catalog_has(&pdf, b"PageLabels"));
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
