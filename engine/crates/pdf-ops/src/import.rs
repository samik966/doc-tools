//! Builds a new PDF from pages of existing ones.
//!
//! This is the shared primitive behind merge, split, reorder and delete.
//! A page is copied with everything it references (fonts, images, annotations),
//! each object exactly once per source file, with references renumbered.
//! Inherited page attributes are resolved so the page stands alone.
//!
//! Deliberately not carried over (documented in the tool UI): document-level
//! structures such as bookmarks, form field trees and the structure tree.

use hayro_syntax::object::{MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier};
use hayro_syntax::page::Page;
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Null, Obj, Pdf, Rect, Ref, Settings, Str};
use std::collections::{HashMap, HashSet};

/// Page attributes a page may inherit from its ancestors (ISO 32000-1 §7.7.3.4).
const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Upper bound on page-tree depth when resolving inheritance (guards against cycles).
const MAX_TREE_DEPTH: usize = 64;

/// The PDF being built.
pub struct Output {
    pdf: Pdf,
    next: i32,
    catalog: Ref,
    pages: Ref,
    kids: Vec<Ref>,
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
        }
    }

    /// Number of pages added so far.
    pub fn page_count(&self) -> usize {
        self.kids.len()
    }

    /// Append pages of `src`, in the order given by `indices` (0-based).
    /// Out-of-range indices are ignored; a page may appear more than once.
    pub fn import_pages(&mut self, src: &Source, indices: &[usize]) {
        let pages = src.pages();
        let mut ctx = Ctx {
            map: HashMap::new(),
            queue: Vec::new(),
            skip: pages.iter().filter_map(|p| p.raw().obj_id()).collect(),
            next: &mut self.next,
        };

        // Map selected pages first, so links between them resolve.
        let mut selected = Vec::with_capacity(indices.len());
        for &index in indices {
            let Some(page) = pages.get(index) else {
                continue;
            };
            let target = match page.raw().obj_id() {
                Some(id) if !ctx.map.contains_key(&id) => {
                    let r = alloc(ctx.next);
                    ctx.map.insert(id, r);
                    r
                }
                // Repeated or direct page: a fresh copy that links don't point to.
                _ => alloc(ctx.next),
            };
            selected.push((page, target));
        }

        for (page, target) in selected {
            write_page(&mut self.pdf, &mut ctx, page, target, self.pages);
            self.kids.push(target);
        }

        while let Some((id, target)) = ctx.queue.pop() {
            write_indirect(&mut self.pdf, &mut ctx, src, id, target);
        }
    }

    /// Write the catalog, page tree and cross-reference table.
    pub fn finish(mut self) -> Vec<u8> {
        self.pdf.set_version(1, 7);
        self.pdf.catalog(self.catalog).pages(self.pages);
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

/// Reference bookkeeping for one source document.
struct Ctx<'n> {
    /// Source object → object in the output.
    map: HashMap<ObjectIdentifier, Ref>,
    /// Objects referenced but not yet written.
    queue: Vec<(ObjectIdentifier, Ref)>,
    /// Pages of the source; references to unselected ones become null.
    skip: HashSet<ObjectIdentifier>,
    next: &'n mut i32,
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

fn write_page(pdf: &mut Pdf, ctx: &mut Ctx<'_>, page: &Page<'_>, target: Ref, parent: Ref) {
    let raw = page.raw();
    let mut dict = pdf.indirect(target).dict();
    dict.pair(Name(b"Type"), Name(b"Page"));
    dict.pair(Name(b"Parent"), parent);

    for (key, value) in raw.entries() {
        // B (article beads) points into document-level threads we don't copy.
        if matches!(key.as_ref(), b"Type" | b"Parent" | b"B") {
            continue;
        }
        write_value(dict.insert(Name(key.as_ref())), value, ctx);
    }

    for key in INHERITABLE {
        if raw.contains_key(key) {
            continue;
        }
        if let Some(value) = inherited(raw, key) {
            write_value(dict.insert(Name(key)), value, ctx);
        } else if key == b"MediaBox" {
            // Required entry missing everywhere: use what the parser assumed.
            let b = page.media_box();
            dict.pair(
                Name(b"MediaBox"),
                Rect::new(b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32),
            );
        }
    }
}

/// Find `key` on the nearest ancestor of a page, keeping references intact.
fn inherited<'a>(
    page: &hayro_syntax::object::Dict<'a>,
    key: &[u8],
) -> Option<MaybeRef<Object<'a>>> {
    let mut node = page.get::<hayro_syntax::object::Dict<'a>>(b"Parent");
    for _ in 0..MAX_TREE_DEPTH {
        let current = node?;
        if let Some(value) = current.get_raw::<Object<'a>>(key) {
            return Some(value);
        }
        node = current.get(b"Parent");
    }
    None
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
