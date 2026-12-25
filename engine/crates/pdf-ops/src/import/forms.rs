//! Form fields (the interactive form, ISO 32000-1 §12.7), carried by
//! operations that combine or divide documents.

use super::{alloc, seal, write_direct, Ctx, Importer, Output};
use hayro_syntax::object::{Array, Dict, MaybeRef, ObjectIdentifier, String as SrcString};
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Ref, Str};
use std::collections::HashSet;

/// Deepest field nesting read.
const MAX_DEPTH: usize = 32;

/// Objects by name, as in a resource dictionary.
type Named = Vec<(Vec<u8>, Ref)>;

/// The form gathered from the sources.
#[derive(Default)]
pub(crate) struct Form {
    /// Top-level fields (`/Fields`).
    fields: Vec<Ref>,
    /// Their names: fields of one name share a value, so each source's
    /// fields keep apart from the others'.
    names: Vec<Vec<u8>>,
    /// Default resources (`/DR`) by category and name; the first source's
    /// entry wins.
    resources: Vec<(Vec<u8>, Named)>,
    /// Default appearance (`/DA`), from the first source with one.
    appearance: Option<Vec<u8>>,
    need_appearances: bool,
    /// Calculation order (`/CO`).
    order: Vec<Ref>,
}

/// Mark `id` and the fields under it as seen, and those with a widget on a
/// page written as kept; whether `id` is kept.
fn walk(
    src: &Source,
    id: ObjectIdentifier,
    placed: &HashSet<ObjectIdentifier>,
    kept: &mut HashSet<ObjectIdentifier>,
    seen: &mut HashSet<ObjectIdentifier>,
    depth: usize,
) -> bool {
    if depth > MAX_DEPTH || !seen.insert(id) {
        return kept.contains(&id);
    }
    // A widget is an annotation of its page; a field and its only widget
    // may be one object.
    let mut any = placed.contains(&id);
    if let Some(kids) = src
        .xref()
        .get::<Dict<'_>>(id)
        .and_then(|field| field.get::<Array<'_>>(b"Kids"))
    {
        for kid in kids.raw_iter() {
            if let MaybeRef::Ref(kid) = kid {
                any |= walk(src, kid.into(), placed, kept, seen, depth + 1);
            }
        }
    }
    if any {
        kept.insert(id);
    }
    any
}

impl Importer<'_> {
    /// Gather the fields with a widget on a page written, and leave the
    /// others out of the copy.
    pub(super) fn gather_form(&mut self) {
        let src = self.src;
        let Some(form) = src
            .xref()
            .get::<Dict<'_>>(src.xref().root_id())
            .and_then(|catalog| catalog.get::<Dict<'_>>(b"AcroForm"))
        else {
            return;
        };
        let roots: Vec<ObjectIdentifier> = form
            .get::<Array<'_>>(b"Fields")
            .map(|fields| {
                fields
                    .raw_iter()
                    .filter_map(|field| match field {
                        MaybeRef::Ref(r) => Some(r.into()),
                        MaybeRef::NotRef(_) => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut placed = HashSet::new();
        for page in self.order.iter().filter_map(|&i| src.pages().get(i)) {
            if let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") {
                placed.extend(annots.raw_iter().filter_map(|a| match a {
                    MaybeRef::Ref(r) => Some(ObjectIdentifier::from(r)),
                    MaybeRef::NotRef(_) => None,
                }));
            }
        }
        let (mut kept, mut seen) = (HashSet::new(), HashSet::new());
        for &root in &roots {
            walk(src, root, &placed, &mut kept, &mut seen, 0);
        }
        self.rewrites.skip.extend(seen.difference(&kept).copied());

        let gathered = &mut self.out.form;
        for &root in roots.iter().filter(|r| kept.contains(r)) {
            let name = src
                .xref()
                .get::<Dict<'_>>(root)
                .and_then(|field| field.get::<SrcString<'_>>(b"T"))
                .map(|t| t.as_bytes().to_vec())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let mut unique = name.clone();
            for n in 2.. {
                if !gathered.names.contains(&unique) {
                    break;
                }
                unique = [name.as_slice(), format!("_{n}").as_bytes()].concat();
            }
            if unique != name {
                self.rewrites.retitle.push((root, unique.clone()));
            }
            gathered.names.push(unique);
        }
        if gathered.appearance.is_none() {
            gathered.appearance = form
                .get::<SrcString<'_>>(b"DA")
                .map(|da| da.as_bytes().to_vec());
        }
        gathered.need_appearances |= form.get::<bool>(b"NeedAppearances").unwrap_or(false);

        let Output {
            pdf,
            next,
            crypt,
            form: gathered,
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
        for &root in roots.iter().filter(|r| kept.contains(r)) {
            gathered.fields.push(ctx.target(root));
        }
        if let Some(order) = form.get::<Array<'_>>(b"CO") {
            for field in order.raw_iter() {
                if let MaybeRef::Ref(r) = field {
                    if kept.contains(&r.into()) {
                        gathered.order.push(ctx.target(r.into()));
                    }
                }
            }
        }
        let Some(resources) = form.get::<Dict<'_>>(b"DR") else {
            return;
        };
        for (category, _) in resources.entries() {
            let Some(entries) = resources.get::<Dict<'_>>(category.as_ref()) else {
                continue;
            };
            let at = match gathered
                .resources
                .iter()
                .position(|(c, _)| c == category.as_ref())
            {
                Some(at) => at,
                None => {
                    gathered
                        .resources
                        .push((category.as_ref().to_vec(), Vec::new()));
                    gathered.resources.len() - 1
                }
            };
            let Some((_, names)) = gathered.resources.get_mut(at) else {
                continue;
            };
            for (name, value) in entries.entries() {
                if names.iter().any(|(n, _)| n == name.as_ref()) {
                    continue;
                }
                let id = match value {
                    MaybeRef::Ref(r) => ctx.target(r.into()),
                    MaybeRef::NotRef(object) => {
                        let id = alloc(ctx.next);
                        write_direct(pdf.indirect(id), &object, &mut ctx);
                        id
                    }
                };
                names.push((name.as_ref().to_vec(), id));
            }
        }
    }
}

/// Write the gathered form; its dictionary, if any field was kept.
pub(super) fn write(out: &mut Output) -> Option<Ref> {
    let form = std::mem::take(&mut out.form);
    if form.fields.is_empty() {
        return None;
    }
    let id = out.alloc();
    let appearance = form
        .appearance
        .map(|da| seal(out.crypt.as_mut(), &da).into_owned());
    let mut dict = out.pdf.indirect(id).dict();
    dict.insert(Name(b"Fields")).array().items(form.fields);
    if !form.resources.is_empty() {
        let mut resources = dict.insert(Name(b"DR")).dict();
        for (category, entries) in &form.resources {
            let mut out = resources.insert(Name(category)).dict();
            for &(ref name, value) in entries {
                out.pair(Name(name), value);
            }
        }
    }
    if let Some(da) = &appearance {
        dict.pair(Name(b"DA"), Str(da));
    }
    if form.need_appearances {
        dict.pair(Name(b"NeedAppearances"), true);
    }
    if !form.order.is_empty() {
        dict.insert(Name(b"CO")).array().items(form.order);
    }
    Some(id)
}
