//! Bookmarks (the document outline, ISO 32000-1 §12.3.3) and named
//! destinations (§12.3.2.3), carried by operations that combine or divide
//! documents.

use super::{alloc, seal, write_direct, Ctx, Importer, Output, Rewrites};
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier, String as SrcString,
};
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Ref, Str};
use std::collections::HashSet;

/// Deepest nesting read, of bookmarks and of the name tree.
const MAX_DEPTH: usize = 32;

/// A bookmark to write. Its destination or action is already in the output.
pub(crate) struct Item {
    title: Vec<u8>,
    /// `/Dest` or `/A`, and the object written for it.
    target: Option<(&'static [u8], Ref)>,
    color: Option<[f32; 3]>,
    flags: Option<i32>,
    open: bool,
    kids: Vec<Item>,
}

/// A document's named destinations: names in the catalog's `/Dests`
/// dictionary (PDF 1.1) and strings in the `/Dests` name tree in `/Names`
/// (§12.3.2.3). Read once per source; hyperref documents define tens of
/// thousands.
pub struct NamedDests<'a> {
    src: &'a Source,
    entries: Vec<Entry<'a>>,
}

/// A destination, under its kind and name.
type Entry<'a> = (Kind, Vec<u8>, Array<'a>);

/// How a destination is named: the two are looked up apart.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Name,
    String,
}

impl<'a> NamedDests<'a> {
    pub fn new(src: &'a Source) -> Self {
        let mut out = Vec::new();
        let Some(catalog) = src.xref().get::<Dict<'_>>(src.xref().root_id()) else {
            return Self { src, entries: out };
        };
        if let Some(dests) = catalog.get::<Dict<'_>>(b"Dests") {
            for (key, _) in dests.entries() {
                if let Some(dest) = in_dict(&dests, key.as_ref()) {
                    out.push((Kind::Name, key.as_ref().to_vec(), dest));
                }
            }
        }
        if let Some(tree) = catalog
            .get::<Dict<'_>>(b"Names")
            .and_then(|names| names.get::<Dict<'_>>(b"Dests"))
        {
            name_tree(src, &tree, &mut out, &mut HashSet::new(), 0);
        }
        // Sorted for lookups; where a name is defined twice, the first stays.
        let mut indexed: Vec<(usize, Entry<'a>)> = out.into_iter().enumerate().collect();
        indexed.sort_unstable_by(|(i, a), (j, b)| (a.0, &a.1, i).cmp(&(b.0, &b.1, j)));
        indexed.dedup_by(|(_, later), (_, first)| (later.0, &later.1) == (first.0, &first.1));
        Self {
            src,
            entries: indexed.into_iter().map(|(_, entry)| entry).collect(),
        }
    }

    /// An object of the source.
    pub(super) fn object(&self, id: ObjectIdentifier) -> Option<Object<'a>> {
        self.src.xref().get::<Object<'a>>(id)
    }

    /// The destination named so, or else under the other kind: some
    /// producers write a name for a string's destination, or the reverse.
    fn get(&self, kind: Kind, name: &[u8]) -> Option<&Array<'a>> {
        let find = |kind: Kind| {
            let at = self
                .entries
                .binary_search_by(|(k, n, _)| (*k, n.as_slice()).cmp(&(kind, name)))
                .ok()?;
            self.entries.get(at).map(|(_, _, dest)| dest)
        };
        let other = match kind {
            Kind::Name => Kind::String,
            Kind::String => Kind::Name,
        };
        find(kind).or_else(|| find(other))
    }
}

/// An explicit destination stored under `key`, as an array or as a
/// dictionary's `/D`.
fn in_dict<'a>(dict: &Dict<'a>, key: &[u8]) -> Option<Array<'a>> {
    dict.get::<Array<'a>>(key)
        .or_else(|| dict.get::<Dict<'a>>(key)?.get::<Array<'a>>(b"D"))
}

fn name_tree<'a>(
    src: &'a Source,
    node: &Dict<'a>,
    out: &mut Vec<Entry<'a>>,
    seen: &mut HashSet<ObjectIdentifier>,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }
    if let Some(names) = node.get::<Array<'a>>(b"Names") {
        // Pair by pair: a value that doesn't resolve loses its pair only.
        let mut pairs = names.raw_iter();
        while let (Some(key), Some(value)) = (pairs.next(), pairs.next()) {
            let value = match value {
                MaybeRef::Ref(r) => src.xref().get::<Object<'a>>(r.into()),
                MaybeRef::NotRef(value) => Some(value),
            };
            let dest = match value {
                Some(Object::Array(dest)) => Some(dest),
                Some(Object::Dict(dict)) => dict.get::<Array<'a>>(b"D"),
                _ => None,
            };
            if let (MaybeRef::NotRef(Object::String(key)), Some(dest)) = (key, dest) {
                out.push((Kind::String, key.as_bytes().to_vec(), dest));
            }
        }
    }
    if let Some(kids) = node.get::<Array<'a>>(b"Kids") {
        // Each node once: a node listed twice would be read exponentially often.
        for kid in kids.raw_iter() {
            if let MaybeRef::Ref(kid) = kid {
                if seen.insert(kid.into()) {
                    if let Some(kid) = src.xref().get::<Dict<'a>>(kid.into()) {
                        name_tree(src, &kid, out, seen, depth + 1);
                    }
                }
            }
        }
    }
}

/// The explicit destination a name stands for, when `value` is a name or
/// string the document defines.
pub(super) fn resolve<'a>(
    value: &MaybeRef<Object<'_>>,
    rewrites: &Rewrites<'a>,
) -> Option<Array<'a>> {
    let dests = rewrites.dests?;
    // The name may be an object of its own.
    let value = match value {
        MaybeRef::Ref(r) => dests.src.xref().get::<Object<'_>>((*r).into())?,
        MaybeRef::NotRef(value) => value.clone(),
    };
    match value {
        Object::String(s) => dests.get(Kind::String, s.as_bytes()),
        Object::Name(n) => dests.get(Kind::Name, n.as_ref()),
        _ => None,
    }
    .cloned()
}

/// What a bookmark leads to.
enum Target<'d> {
    /// An explicit destination in this document.
    Page(Array<'d>),
    /// Any other action (a web link, a named action, another file).
    Action(MaybeRef<Object<'d>>),
    None,
}

impl Importer<'_> {
    /// Gather the bookmarks that lead to the pages written, with the
    /// headings above them, after those already gathered.
    pub(super) fn gather_outline(&mut self) {
        let src = self.src;
        let first = src
            .xref()
            .get::<Dict<'_>>(src.xref().root_id())
            .and_then(|catalog| catalog.get::<Dict<'_>>(b"Outlines"))
            .and_then(|outlines| outlines.get_ref(b"First"));
        if let Some(first) = first {
            let items = self.read_items(first.into(), 0, &mut HashSet::new());
            self.out.outline.extend(items);
        }
    }

    fn read_items(
        &mut self,
        first: ObjectIdentifier,
        depth: usize,
        seen: &mut HashSet<ObjectIdentifier>,
    ) -> Vec<Item> {
        let src = self.src;
        let mut items = Vec::new();
        let mut next = Some(first);
        while let Some(id) = next {
            // A loop in the chain, or nesting no viewer shows, ends it.
            if depth > MAX_DEPTH || !seen.insert(id) {
                break;
            }
            let Some(dict) = src.xref().get::<Dict<'_>>(id) else {
                break;
            };
            next = dict.get_ref(b"Next").map(Into::into);
            let first_kid = dict.get_ref(b"First");
            let kids = match first_kid {
                Some(kid) => self.read_items(kid.into(), depth + 1, seen),
                None => Vec::new(),
            };
            if let Some(item) = self.item(&dict, kids, first_kid.is_some()) {
                items.push(item);
            }
        }
        items
    }

    /// A bookmark is kept when it leads to a page written, or to no page
    /// (a web link), or when one below it is kept: then without its own
    /// destination if that page was left out.
    fn item(&mut self, dict: &Dict<'_>, kids: Vec<Item>, had_kids: bool) -> Option<Item> {
        let target = match dict.get::<Dict<'_>>(b"A") {
            _ if dict.contains_key(b"Dest") => self
                .explicit(dict, b"Dest")
                .map_or(Target::None, Target::Page),
            Some(action) if action.get::<SrcName<'_>>(b"S").as_deref() == Some(b"GoTo") => self
                .explicit(&action, b"D")
                .map_or(Target::None, Target::Page),
            Some(_) => dict
                .get_raw::<Object<'_>>(b"A")
                .map_or(Target::None, Target::Action),
            None => Target::None,
        };
        let target = match target {
            Target::Page(dest) => {
                let page = dest.raw_iter().next().and_then(|first| match first {
                    MaybeRef::Ref(r) => Some(ObjectIdentifier::from(r)),
                    MaybeRef::NotRef(_) => None,
                });
                match page {
                    Some(page) if self.written.contains(&page) => {
                        Some((b"Dest".as_slice(), self.own_array(dest)))
                    }
                    _ if kids.is_empty() => return None,
                    _ => None,
                }
            }
            // A heading whose sections all went; an action leads out of the
            // pages, and stays.
            Target::None if had_kids && kids.is_empty() => return None,
            Target::Action(action) => Some((b"A".as_slice(), self.own(action))),
            Target::None => None,
        };
        let color = dict.get::<Array<'_>>(b"C").and_then(|c| {
            let mut parts = c.iter::<Number>().map(|n| n.as_f64() as f32);
            Some([parts.next()?, parts.next()?, parts.next()?])
        });
        Some(Item {
            title: dict
                .get::<SrcString<'_>>(b"Title")
                .map(|t| t.as_bytes().to_vec())
                .unwrap_or_default(),
            target,
            color,
            flags: dict.get::<i32>(b"F"),
            open: dict.get::<i32>(b"Count").is_some_and(|c| c > 0),
            kids,
        })
    }

    /// The explicit destination under `key`, given there or by name.
    fn explicit<'d>(&self, dict: &Dict<'d>, key: &[u8]) -> Option<Array<'d>>
    where
        Self: 'd,
    {
        dict.get::<Array<'d>>(key)
            .or_else(|| resolve(&dict.get_raw::<Object<'d>>(key)?, &self.rewrites))
    }

    /// An array written as an object of its own.
    fn own_array(&mut self, array: Array<'_>) -> Ref {
        self.own(MaybeRef::NotRef(Object::Array(array)))
    }

    /// A value as an object of its own: a reference is copied as usual.
    fn own(&mut self, value: MaybeRef<Object<'_>>) -> Ref {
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
        match value {
            MaybeRef::Ref(r) => ctx.target(r.into()),
            MaybeRef::NotRef(object) => {
                let id = alloc(ctx.next);
                write_direct(pdf.indirect(id), &object, &mut ctx);
                id
            }
        }
    }
}

/// Write the gathered bookmarks; their outline root, if any.
pub(super) fn write(out: &mut Output) -> Option<Ref> {
    let items = std::mem::take(&mut out.outline);
    if items.is_empty() {
        return None;
    }
    let root = out.alloc();
    let (first, last) = write_items(out, &items, root)?;
    let mut outline = out.pdf.indirect(root).dict();
    outline.pair(Name(b"Type"), Name(b"Outlines"));
    outline.pair(Name(b"First"), first);
    outline.pair(Name(b"Last"), last);
    outline.pair(Name(b"Count"), visible(&items));
    Some(root)
}

/// Items shown with every open item opened (`/Count`, §12.3.3).
fn visible(items: &[Item]) -> i32 {
    items
        .iter()
        .map(|item| 1 + if item.open { visible(&item.kids) } else { 0 })
        .sum()
}

/// Write `items` under `parent`; the first and last item.
fn write_items(out: &mut Output, items: &[Item], parent: Ref) -> Option<(Ref, Ref)> {
    let ids: Vec<Ref> = items.iter().map(|_| out.alloc()).collect();
    for (i, (item, &id)) in items.iter().zip(&ids).enumerate() {
        let kids = write_items(out, &item.kids, id);
        let title = seal(out.crypt.as_mut(), &item.title).into_owned();
        let mut dict = out.pdf.indirect(id).dict();
        dict.pair(Name(b"Title"), Str(&title));
        dict.pair(Name(b"Parent"), parent);
        if let Some(&prev) = i.checked_sub(1).and_then(|p| ids.get(p)) {
            dict.pair(Name(b"Prev"), prev);
        }
        if let Some(&next) = ids.get(i + 1) {
            dict.pair(Name(b"Next"), next);
        }
        if let Some((first, last)) = kids {
            dict.pair(Name(b"First"), first);
            dict.pair(Name(b"Last"), last);
            let count = visible(&item.kids);
            dict.pair(Name(b"Count"), if item.open { count } else { -count });
        }
        if let Some((key, target)) = item.target {
            dict.pair(Name(key), target);
        }
        if let Some([r, g, b]) = item.color {
            dict.insert(Name(b"C")).array().items([r, g, b]);
        }
        if let Some(flags) = item.flags {
            dict.pair(Name(b"F"), flags);
        }
    }
    Some((*ids.first()?, *ids.last()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::build;

    #[test]
    fn looks_names_and_strings_up_apart() {
        // /b in the catalog's /Dests leads to page 1, (b) in the name tree
        // to page 2; a dangling value loses its own pair only.
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R /Dests << /b [3 0 R /Fit] /c << /D [4 0 R /Fit] >> >> /Names << /Dests << /Kids [5 0 R] >> >> >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 10 10] >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Names [(a) [4 0 R /Fit] (b) [4 0 R /Fit] (b) [3 0 R /Fit] (x) 99 0 R (y) [3 0 R /Fit]] >>",
        ]);
        let doc = Source::new(pdf).unwrap();
        let dests = NamedDests::new(&doc);
        let page = |kind: Kind, name: &[u8]| {
            dests
                .get(kind, name)
                .and_then(|d| match d.raw_iter().next()? {
                    MaybeRef::Ref(r) => Some(ObjectIdentifier::from(r)),
                    MaybeRef::NotRef(_) => None,
                })
        };
        let (one, two) = (ObjectIdentifier::new(3, 0), ObjectIdentifier::new(4, 0));
        assert_eq!(page(Kind::Name, b"b"), Some(one));
        assert_eq!(page(Kind::String, b"b"), Some(two));
        // Under the other kind when the document has only that one.
        assert_eq!(page(Kind::Name, b"a"), Some(two));
        assert_eq!(page(Kind::String, b"c"), Some(two));
        assert_eq!(page(Kind::String, b"y"), Some(one));
        assert_eq!(page(Kind::String, b"x"), None);
        assert_eq!(page(Kind::String, b"d"), None);
    }

    #[test]
    fn reads_each_name_tree_node_once() {
        // Each node lists the next twice: 2^33 visits if read every time.
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R /Names << /Dests 4 0 R >> >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 10 10] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R >>".to_string(),
        ];
        for n in 4..40 {
            objects.push(format!(
                "<< /Names [(n{n}) [3 0 R /Fit]] /Kids [{0} 0 R {0} 0 R] >>",
                n + 1
            ));
        }
        objects.push("<< /Names [(last) [3 0 R /Fit]] >>".to_string());
        let objects: Vec<&str> = objects.iter().map(String::as_str).collect();
        let doc = Source::new(build(&objects)).unwrap();
        let dests = NamedDests::new(&doc);
        assert!(
            dests.get(Kind::String, b"n4").is_some() && dests.get(Kind::String, b"n30").is_some()
        );
    }

    #[test]
    fn resolves_a_name_that_is_an_object_of_its_own() {
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R /Names << /Dests << /Names [(two) [4 0 R /Fit]] >> >> >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 10 10] >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Type /Outlines /First 6 0 R /Last 6 0 R /Count 1 >>",
            "<< /Title (Two) /Parent 5 0 R /Dest 7 0 R >>",
            "(two)",
        ]);
        let parts = crate::split(&crate::Files::from_vecs(vec![pdf]), &[vec![1]]).unwrap();
        assert_eq!(
            crate::test_util::outline(&parts[0]),
            [(0, "Two".to_string(), Some(0))]
        );
    }

    #[test]
    fn keeps_an_action_bookmark_whose_sections_went() {
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 10 10] >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Type /Outlines /First 6 0 R /Last 6 0 R /Count 2 >>",
            "<< /Title (Site) /Parent 5 0 R /A << /S /URI /URI (https://example.com) >> /First 7 0 R /Last 7 0 R /Count 1 >>",
            "<< /Title (Two) /Parent 6 0 R /Dest [4 0 R /Fit] >>",
        ]);
        let parts = crate::split(&crate::Files::from_vecs(vec![pdf]), &[vec![0]]).unwrap();
        assert_eq!(
            crate::test_util::outline(&parts[0]),
            [(0, "Site".to_string(), None)]
        );
    }
}
