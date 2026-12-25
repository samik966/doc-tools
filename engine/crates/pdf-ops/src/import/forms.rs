//! Form fields (the interactive form, ISO 32000-1 §12.7), carried by
//! operations that combine or divide documents.

use super::{alloc, seal, write_direct, write_value, Ctx, Importer, Output};
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Name as SrcName, Object, ObjectIdentifier, String as SrcString,
};
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Obj, Ref, Str};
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
    /// Their names, as text: fields of one name share a value, so each
    /// source's fields keep apart from earlier sources'.
    names: Vec<String>,
    /// Default resources (`/DR`) by category and name.
    resources: Vec<(Vec<u8>, Named)>,
    /// Default appearance (`/DA`), from the first source with one.
    appearance: Option<Vec<u8>>,
    need_appearances: bool,
    /// Calculation order (`/CO`).
    order: Vec<Ref>,
}

/// Entries a field is written with: for a top-level field, a new name and
/// the form-level defaults it inherited in its own document; for a button
/// field that lost widgets, the export values (`/Opt`) of those it keeps.
#[derive(Default)]
pub(super) struct Edit {
    title: Option<Vec<u8>>,
    appearance: Option<Vec<u8>>,
    quadding: Option<i32>,
    /// Positions in `/Opt` kept, which matches `/Kids` one to one.
    options: Option<Vec<usize>>,
}

impl Edit {
    fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.appearance.is_none()
            && self.quadding.is_none()
            && self.options.is_none()
    }

    /// Whether this edit writes `key` in place of the field's own.
    pub(super) fn replaces(&self, key: &[u8]) -> bool {
        match key {
            b"T" => self.title.is_some(),
            b"DA" => self.appearance.is_some(),
            b"Q" => self.quadding.is_some(),
            b"Opt" => self.options.is_some(),
            _ => false,
        }
    }

    pub(super) fn write(
        &self,
        out: &mut pdf_writer::Dict<'_>,
        field: &Dict<'_>,
        ctx: &mut Ctx<'_>,
    ) {
        for (key, value) in [(b"T".as_slice(), &self.title), (b"DA", &self.appearance)] {
            if let Some(value) = value {
                let value = seal(ctx.crypt.as_deref_mut(), value);
                out.pair(Name(key), Str(&value));
            }
        }
        if let Some(q) = self.quadding {
            out.pair(Name(b"Q"), q);
        }
        if let (Some(kept), Some(options)) = (&self.options, field.get::<Array<'_>>(b"Opt")) {
            let mut out = out.insert(Name(b"Opt")).array();
            for (_, value) in options
                .raw_iter()
                .enumerate()
                .filter(|(i, _)| kept.contains(i))
            {
                write_value(out.push(), value, ctx);
            }
        }
    }
}

/// Whether a widget's on state is named by position (`/0`, `/1`, …), which
/// points into `/Opt` (§12.7.4.2.4): `/Opt` then stays whole.
fn numbered_states(src: &Source, kids: &Array<'_>) -> bool {
    kids.raw_iter().any(|kid| {
        let MaybeRef::Ref(kid) = kid else {
            return false;
        };
        src.xref()
            .get::<Dict<'_>>(kid.into())
            .and_then(|widget| widget.get::<Dict<'_>>(b"AP")?.get::<Dict<'_>>(b"N"))
            .is_some_and(|states| {
                states
                    .entries()
                    .any(|(state, _)| state.as_ref().iter().all(u8::is_ascii_digit))
            })
    })
}

/// Whether a field is a button (check box or radio), by its own or an
/// inherited `/FT`.
fn is_button(src: &Source, field: &Dict<'_>) -> bool {
    let mut field = field.clone();
    for _ in 0..MAX_DEPTH {
        if let Some(kind) = field.get::<SrcName<'_>>(b"FT") {
            return kind.as_ref() == b"Btn";
        }
        match field
            .get_ref(b"Parent")
            .and_then(|p| src.xref().get::<Dict<'_>>(p.into()))
        {
            Some(parent) => field = parent,
            None => return false,
        }
    }
    false
}

/// A text string's characters (§7.9.2.2): UTF-16BE or UTF-8 after a byte
/// order mark, else PDFDocEncoding, read as Latin-1, which it matches for
/// the characters names use.
fn text(bytes: &[u8]) -> String {
    if let Some(utf16) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units = utf16
            .chunks_exact(2)
            .filter_map(|u| Some(u16::from_be_bytes(u.try_into().ok()?)));
        return char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect();
    }
    if let Some(utf8) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(utf8).into_owned();
    }
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// `name` with `_n` added, in the name's own encoding.
fn numbered(name: &[u8], n: u32) -> Vec<u8> {
    let suffix = format!("_{n}");
    let mut out = name.to_vec();
    if name.starts_with(&[0xFE, 0xFF]) {
        out.extend(suffix.encode_utf16().flat_map(u16::to_be_bytes));
    } else {
        out.extend(suffix.bytes());
    }
    out
}

/// Whether `key` of an action lists the fields it acts on (§12.7.5.3,
/// §12.6.4.10): `/Fields` of a reset or submit, `/T` of a hide.
pub(super) fn acts_on_fields(action: &Dict<'_>, key: &[u8]) -> bool {
    matches!(
        (action.get::<SrcName<'_>>(b"S").as_deref(), key),
        (Some(b"ResetForm" | b"SubmitForm"), b"Fields") | (Some(b"Hide"), b"T")
    )
}

/// An action's fields: one or an array, each a reference or a fully
/// qualified name. A field left out becomes an empty name, which no field
/// has, so that an include list doesn't empty into "all fields"; a name
/// whose top-level part was renamed follows it.
pub(super) fn write_targets(obj: Obj<'_>, value: MaybeRef<Object<'_>>, ctx: &mut Ctx<'_>) {
    fn one(obj: Obj<'_>, value: MaybeRef<Object<'_>>, ctx: &mut Ctx<'_>) {
        match value {
            MaybeRef::Ref(r) if ctx.rewrites.skip.contains(&r.into()) => obj.primitive(Str(b"")),
            MaybeRef::NotRef(Object::String(name)) => {
                let name = text(name.as_bytes());
                let (top, rest) = name
                    .split_once('.')
                    .map_or((name.as_str(), None), |(t, r)| (t, Some(r)));
                let renamed = ctx.rewrites.names.iter().find(|(old, _)| old == top);
                let name = match (renamed, rest) {
                    (Some((_, new)), Some(rest)) => [new.as_str(), ".", rest].concat(),
                    (Some((_, new)), None) => new.clone(),
                    (None, _) => name,
                };
                let name = encode(&name);
                let name = seal(ctx.crypt.as_deref_mut(), &name);
                obj.primitive(Str(&name));
            }
            value => write_value(obj, value, ctx),
        }
    }
    match value {
        MaybeRef::NotRef(Object::Array(fields)) => {
            let mut out = obj.array();
            for field in fields.raw_iter() {
                one(out.push(), field, ctx);
            }
        }
        value => one(obj, value, ctx),
    }
}

/// A text string: Latin-1, which PDFDocEncoding matches for these
/// characters, or else UTF-16BE.
fn encode(text: &str) -> Vec<u8> {
    if text.chars().all(|c| u32::from(c) < 0x100) {
        return text.chars().map(|c| u32::from(c) as u8).collect();
    }
    let mut out = vec![0xFE, 0xFF];
    out.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    out
}

/// A default appearance string with renamed resources (`/F1` → `/F1_2`).
pub(super) fn rename(da: &[u8], renamed: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let delimiter = |b: &u8| b.is_ascii_whitespace() || b"/()<>[]{}%".contains(b);
    let mut out = Vec::with_capacity(da.len());
    let mut rest = da;
    while let Some((&first, tail)) = rest.split_first() {
        if first != b'/' {
            out.push(first);
            rest = tail;
            continue;
        }
        let end = tail.iter().position(delimiter).unwrap_or(tail.len());
        let (name, after) = tail.split_at(end);
        let name = renamed
            .iter()
            .find(|(old, _)| old == name)
            .map_or(name, |(_, new)| new.as_slice());
        out.push(b'/');
        out.extend_from_slice(name);
        rest = after;
    }
    out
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
    /// Gather the fields with a widget on these pages, and leave the others
    /// out of the copy. Before the pages are written, which carries the
    /// renames into their annotations.
    pub(super) fn gather_form(&mut self, pages: &[usize]) {
        let src = self.src;
        let Some(form) = src
            .xref()
            .get::<Dict<'_>>(src.xref().root_id())
            .and_then(|catalog| catalog.get::<Dict<'_>>(b"AcroForm"))
        else {
            return;
        };
        let mut roots: Vec<ObjectIdentifier> = form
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
        for page in pages.iter().filter_map(|&i| src.pages().get(i)) {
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
        roots.retain(|r| kept.contains(r));
        // A button field's export values match its widgets by position.
        for &id in &kept {
            let Some(field) = src.xref().get::<Dict<'_>>(id) else {
                continue;
            };
            let (Some(kids), Some(options)) = (
                field.get::<Array<'_>>(b"Kids"),
                field.get::<Array<'_>>(b"Opt"),
            ) else {
                continue;
            };
            if kids.raw_iter().count() != options.raw_iter().count()
                || !is_button(src, &field)
                || numbered_states(src, &kids)
            {
                continue;
            }
            let options: Vec<usize> = kids
                .raw_iter()
                .enumerate()
                .filter(|(_, kid)| !matches!(kid, MaybeRef::Ref(r) if !kept.contains(&(*r).into())))
                .map(|(i, _)| i)
                .collect();
            if options.len() < kids.raw_iter().count() {
                let edit = Edit {
                    options: Some(options),
                    ..Edit::default()
                };
                self.rewrites.edited.insert(id);
                self.rewrites.fields.push((id, edit));
            }
        }
        // No field on these pages: none of the form's resources either.
        if roots.is_empty() {
            return;
        }
        let roots = roots;
        let gathered = &mut self.out.form;

        // Default resources an earlier source named alike are renamed, and
        // so are their names in this source's appearance strings.
        let mut resources = Vec::new();
        if let Some(dr) = form.get::<Dict<'_>>(b"DR") {
            for (category, _) in dr.entries() {
                let Some(entries) = dr.get::<Dict<'_>>(category.as_ref()) else {
                    continue;
                };
                let taken: Vec<&[u8]> = gathered
                    .resources
                    .iter()
                    .filter(|(c, _)| c == category.as_ref())
                    .flat_map(|(_, named)| named.iter().map(|(n, _)| n.as_slice()))
                    .collect();
                for (name, value) in entries.entries() {
                    let mut unique = name.as_ref().to_vec();
                    // A new name mustn't be one this source uses either.
                    for n in 2.. {
                        let own =
                            unique != name.as_ref() && entries.contains_key(unique.as_slice());
                        if !own && !taken.contains(&unique.as_slice()) {
                            break;
                        }
                        unique = numbered(name.as_ref(), n);
                    }
                    if unique != name.as_ref() {
                        self.rewrites
                            .renamed
                            .push((name.as_ref().to_vec(), unique.clone()));
                    }
                    resources.push((category.as_ref().to_vec(), unique, value));
                }
            }
        }

        // Fields named as an earlier source's get a number; fields of one
        // name within this source keep sharing it.
        let originals: Vec<String> = roots
            .iter()
            .filter_map(|&root| src.xref().get::<Dict<'_>>(root))
            .filter_map(|field| field.get::<SrcString<'_>>(b"T"))
            .map(|t| text(t.as_bytes()))
            .collect();
        // Each name as text, the name it is written under, and that as text.
        let mut chosen: Vec<(String, Vec<u8>, String)> = Vec::new();
        let appearance = form
            .get::<SrcString<'_>>(b"DA")
            .map(|da| da.as_bytes().to_vec());
        // This source's own default appearance and alignment move onto its
        // fields when the output's would differ.
        let own_appearance = match (&gathered.appearance, &appearance) {
            (None, _) => None,
            (Some(first), Some(da)) if first != da || !self.rewrites.renamed.is_empty() => {
                Some(rename(da, &self.rewrites.renamed))
            }
            _ => None,
        };
        let quadding = form.get::<i32>(b"Q").filter(|&q| q != 0);
        for &root in &roots {
            let Some(field) = src.xref().get::<Dict<'_>>(root) else {
                continue;
            };
            let mut edit = match self.rewrites.fields.iter().position(|(f, _)| *f == root) {
                Some(at) => self.rewrites.fields.swap_remove(at).1,
                None => Edit::default(),
            };
            if let Some(name) = field.get::<SrcString<'_>>(b"T") {
                let name = name.as_bytes().to_vec();
                let key = text(&name);
                let unique = match chosen.iter().find(|(k, _, _)| *k == key) {
                    Some((_, unique, _)) => unique.clone(),
                    None => {
                        let mut unique = name.clone();
                        let mut candidate = key.clone();
                        for n in 2.. {
                            let clash = gathered.names.contains(&candidate)
                                || (unique != name && originals.contains(&candidate))
                                || chosen.iter().any(|(_, _, u)| *u == candidate);
                            if !clash {
                                break;
                            }
                            unique = numbered(&name, n);
                            candidate = text(&unique);
                        }
                        chosen.push((key, unique.clone(), candidate));
                        unique
                    }
                };
                if unique != name {
                    edit.title = Some(unique);
                }
            }
            if !field.contains_key(b"DA") {
                edit.appearance = own_appearance.clone();
            }
            if !field.contains_key(b"Q") {
                edit.quadding = quadding;
            }
            if !edit.is_empty() {
                self.rewrites.edited.insert(root);
                self.rewrites.fields.push((root, edit));
            }
        }
        self.rewrites.names = chosen
            .iter()
            .filter(|(old, _, new)| old != new)
            .map(|(old, _, new)| (old.clone(), new.clone()))
            .collect();
        gathered
            .names
            .extend(chosen.into_iter().map(|(_, _, unique)| unique));
        if gathered.appearance.is_none() {
            gathered.appearance = appearance.map(|da| rename(&da, &self.rewrites.renamed));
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
        for &root in &roots {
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
        for (category, name, value) in resources {
            let id = match value {
                MaybeRef::Ref(r) => ctx.target(r.into()),
                MaybeRef::NotRef(object) => {
                    let id = alloc(ctx.next);
                    write_direct(pdf.indirect(id), &object, &mut ctx);
                    id
                }
            };
            match gathered.resources.iter_mut().find(|(c, _)| *c == category) {
                Some((_, named)) => named.push((name, id)),
                None => gathered.resources.push((category, vec![(name, id)])),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{build, qpdf_check, stream};
    use crate::{merge, split, Files};

    /// Pages 1 and 2 each hold a top-level field "date" (one value in the
    /// viewer), page 1 also "Имя" (UTF-16). The form's font is
    /// `/Helv` and its default appearance and alignment are form-level.
    fn variants() -> Vec<u8> {
        variants_with("/DA (/Helv 0 Tf 0 g) ")
    }

    /// [`variants`] with the given form-level entries; "Имя" sets its own
    /// `/DA`, a radio group "pick" has a widget on each of pages 1–3, with
    /// export values in `/Opt`, and "num" one on pages 1 and 2, with
    /// states named by position. Page 4 has no field, but a free text note
    /// in the form's font and an action that resets "date", by reference
    /// and by name.
    fn variants_with(entries: &str) -> Vec<u8> {
        let catalog = format!(
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R 7 0 R 8 0 R 10 0 R 15 0 R] {entries}/Q 1 /DR << /Font << /Helv 9 0 R >> >> >> >>"
        );
        let state = stream("");
        build(&[
            &catalog,
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 14 0 R] /Count 4 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [6 0 R 8 0 R 11 0 R 16 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [7 0 R 12 0 R 17 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [13 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (date) /Rect [0 0 50 20] >>",
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (date) /Rect [0 0 50 20] >>",
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T <FEFF0418043C044F> /DA (/Helv 9 Tf 0 g) /Rect [0 30 50 50] >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /HelveticaUnique >>",
            "<< /FT /Btn /Ff 49152 /T (pick) /Kids [11 0 R 12 0 R 13 0 R] /Opt [(Yes) (No) (Maybe)] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [0 60 20 80] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [0 60 20 80] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [0 60 20 80] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [<< /Type /Annot /Subtype /FreeText /Rect [0 0 50 20] /Contents (note) /DA (/Helv 8 Tf 0 g) >>] /AA << /O << /S /ResetForm /Fields [6 0 R (date.x)] >> >> >>",
            "<< /FT /Btn /Ff 49152 /T (num) /Kids [16 0 R 17 0 R] /Opt [(A) (B)] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 15 0 R /Rect [0 90 20 110] /AP << /N << /0 18 0 R /Off 18 0 R >> >> >>",
            "<< /Type /Annot /Subtype /Widget /Parent 15 0 R /Rect [0 90 20 110] /AP << /N << /1 18 0 R /Off 18 0 R >> >> >>",
            &state,
        ])
    }

    /// A top-level field's name, `/DA` and `/Q`.
    type Field = (String, String, Option<i32>);

    /// The form's `/DA`.
    fn appearance(pdf: &[u8]) -> Option<String> {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let catalog = doc.xref().get::<Dict<'_>>(doc.xref().root_id()).unwrap();
        let form = catalog.get::<Dict<'_>>(b"AcroForm").unwrap();
        form.get::<SrcString<'_>>(b"DA")
            .map(|da| text(da.as_bytes()))
    }

    /// Each top-level field's `/Opt`, as text.
    fn options(pdf: &[u8]) -> Vec<Vec<String>> {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let catalog = doc.xref().get::<Dict<'_>>(doc.xref().root_id()).unwrap();
        let form = catalog.get::<Dict<'_>>(b"AcroForm").unwrap();
        form.get::<Array<'_>>(b"Fields")
            .unwrap()
            .iter::<Dict<'_>>()
            .filter_map(|f| f.get::<Array<'_>>(b"Opt"))
            .map(|o| {
                o.iter::<SrcString<'_>>()
                    .map(|s| text(s.as_bytes()))
                    .collect()
            })
            .collect()
    }

    /// Top-level fields, and the form's font names.
    fn form(pdf: &[u8]) -> (Vec<Field>, Vec<String>) {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let catalog = doc.xref().get::<Dict<'_>>(doc.xref().root_id()).unwrap();
        let form = catalog.get::<Dict<'_>>(b"AcroForm").unwrap();
        let fields = form
            .get::<Array<'_>>(b"Fields")
            .unwrap()
            .iter::<Dict<'_>>()
            .map(|f| {
                let da = f
                    .get::<SrcString<'_>>(b"DA")
                    .map(|d| text(d.as_bytes()))
                    .unwrap_or_default();
                (
                    text(f.get::<SrcString<'_>>(b"T").unwrap().as_bytes()),
                    da,
                    f.get::<i32>(b"Q"),
                )
            })
            .collect();
        let fonts = form
            .get::<Dict<'_>>(b"DR")
            .and_then(|dr| dr.get::<Dict<'_>>(b"Font"))
            .map(|f| f.entries().map(|(k, _)| text(k.as_ref())).collect())
            .unwrap_or_default();
        (fields, fonts)
    }

    fn row(name: &str, da: &str, q: Option<i32>) -> Field {
        (name.to_string(), da.to_string(), q)
    }

    #[test]
    fn keeps_shared_names_within_a_file_and_renames_across_files() {
        let doc = variants();
        let out = merge(&Files::from_vecs(vec![doc.clone(), doc])).unwrap();
        qpdf_check(&out);
        let (fields, fonts) = form(&out);
        // The first file's fields inherit the output's defaults; the
        // second's carry their own, with the renamed font.
        assert_eq!(
            fields,
            [
                row("date", "", Some(1)),
                row("date", "", Some(1)),
                row("Имя", "/Helv 9 Tf 0 g", Some(1)),
                row("pick", "", Some(1)),
                row("num", "", Some(1)),
                row("date_2", "/Helv_2 0 Tf 0 g", Some(1)),
                row("date_2", "/Helv_2 0 Tf 0 g", Some(1)),
                row("Имя_2", "/Helv_2 9 Tf 0 g", Some(1)),
                row("pick_2", "/Helv_2 0 Tf 0 g", Some(1)),
                row("num_2", "/Helv_2 0 Tf 0 g", Some(1)),
            ]
        );
        assert_eq!(fonts, ["Helv", "Helv_2"]);
        assert_eq!(options(&out).len(), 4);
        // The second copy's note, written with the page, uses its own font.
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("(/Helv 8 Tf 0 g)") && text.contains("(/Helv_2 8 Tf 0 g)"));
        // Its reset names the second copy's field.
        assert!(text.contains("(date.x)]") && text.contains("(date_2.x)]"));
    }

    #[test]
    fn takes_the_first_appearance_with_its_resources_renamed() {
        let files = vec![variants_with(""), variants()];
        let out = merge(&Files::from_vecs(files)).unwrap();
        assert_eq!(appearance(&out).as_deref(), Some("/Helv_2 0 Tf 0 g"));
    }

    #[test]
    fn export_values_follow_the_widgets_kept() {
        let parts = split(&Files::from_vecs(vec![variants()]), &[vec![1, 2], vec![0]]).unwrap();
        // States named by position point into /Opt, which stays whole.
        assert_eq!(options(&parts[0]), [vec!["No", "Maybe"], vec!["A", "B"]]);
        assert_eq!(options(&parts[1]), [vec!["Yes"], vec!["A", "B"]]);
    }

    #[test]
    fn a_part_without_fields_takes_none_of_the_form() {
        let parts = split(&Files::from_vecs(vec![variants()]), &[vec![3], vec![0, 1]]).unwrap();
        let text = String::from_utf8_lossy(&parts[0]);
        // Nor the field its page's action names, which keeps a place that
        // matches no field: an empty list would reset them all.
        assert!(!text.contains("AcroForm") && !text.contains("HelveticaUnique"));
        assert!(!text.contains("(date)") && text.contains("/Fields[()(date.x)]"));
        let (fields, fonts) = form(&parts[1]);
        assert_eq!(
            fields,
            [
                row("date", "", Some(1)),
                row("date", "", Some(1)),
                row("Имя", "/Helv 9 Tf 0 g", Some(1)),
                row("pick", "", Some(1)),
                row("num", "", Some(1)),
            ]
        );
        assert_eq!(fonts, ["Helv"]);
    }

    #[test]
    fn renames_names_in_appearance_strings() {
        let renamed = [(b"F1".to_vec(), b"F1_2".to_vec())];
        assert_eq!(rename(b"/F1 12 Tf 0 g", &renamed), b"/F1_2 12 Tf 0 g");
        assert_eq!(rename(b"/F10 12 Tf", &renamed), b"/F10 12 Tf");
        assert_eq!(rename(b"(x)/F1/F1", &renamed), b"(x)/F1_2/F1_2");
        // A UTF-16 name gets a UTF-16 number.
        assert_eq!(text(&numbered(&[0xFE, 0xFF, 0x04, 0x18], 2)), "И_2");
    }
}
