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

/// PDFDocEncoding's characters for 0x18–0x1F and 0x80–0xA0 (§D.2), where
/// it differs from Latin-1; 0x9F is undefined.
const PDF_DOC: &str = "\u{2D8}\u{2C7}\u{2C6}\u{2D9}\u{2DD}\u{2DB}\u{2DA}\u{2DC}\u{2022}\u{2020}\u{2021}\u{2026}\u{2014}\u{2013}\u{192}\u{2044}\u{2039}\u{203A}\u{2212}\u{2030}\u{201E}\u{201C}\u{201D}\u{2018}\u{2019}\u{201A}\u{2122}\u{FB01}\u{FB02}\u{141}\u{152}\u{160}\u{178}\u{17D}\u{131}\u{142}\u{153}\u{161}\u{17E}\u{FFFD}\u{20AC}";

/// A text string's characters (§7.9.2.2): UTF-16BE or UTF-8 after a byte
/// order mark, else PDFDocEncoding.
pub(crate) fn text(bytes: &[u8]) -> String {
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
    bytes
        .iter()
        .map(|&b| {
            let at = match b {
                0x18..=0x1F => usize::from(b - 0x18),
                0x80..=0xA0 => usize::from(b - 0x80) + 8,
                _ => return char::from(b),
            };
            PDF_DOC
                .chars()
                .nth(at)
                .unwrap_or(char::REPLACEMENT_CHARACTER)
        })
        .collect()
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
pub(super) fn write_targets(
    obj: Obj<'_>,
    action: &Dict<'_>,
    key: &[u8],
    value: MaybeRef<Object<'_>>,
    ctx: &mut Ctx<'_>,
) {
    fn one(obj: Obj<'_>, value: MaybeRef<Object<'_>>, ctx: &mut Ctx<'_>) {
        match value {
            MaybeRef::Ref(r) if ctx.rewrites.skip.contains(&r.into()) => obj.primitive(Str(b"")),
            // A name may be an object of its own.
            MaybeRef::Ref(r) => {
                let name = match ctx.rewrites.dests.and_then(|d| d.object(r.into())) {
                    Some(Object::String(name)) => renamed(name.as_bytes(), ctx),
                    _ => None,
                };
                match name {
                    Some(name) => {
                        let name = seal(ctx.crypt.as_deref_mut(), &name);
                        obj.primitive(Str(&name));
                    }
                    None => write_value(obj, MaybeRef::Ref(r), ctx),
                }
            }
            MaybeRef::NotRef(Object::String(name)) => match renamed(name.as_bytes(), ctx) {
                Some(name) => {
                    let name = seal(ctx.crypt.as_deref_mut(), &name);
                    obj.primitive(Str(&name));
                }
                None => write_value(obj, MaybeRef::NotRef(Object::String(name)), ctx),
            },
            value => write_value(obj, value, ctx),
        }
    }
    // The list itself may be an object of its own.
    match action.get::<Array<'_>>(key) {
        Some(fields) => {
            let mut out = obj.array();
            for field in fields.raw_iter() {
                one(out.push(), field, ctx);
            }
        }
        None => one(obj, value, ctx),
    }
}

/// A fully qualified field name whose top-level part was renamed, with
/// its number added in the name's own encoding, or that no kept field
/// defines, as an empty name; other names stay as their bytes are.
fn renamed(name: &[u8], ctx: &Ctx<'_>) -> Option<Vec<u8>> {
    let split = match name.strip_prefix(&[0xFE, 0xFF]) {
        Some(units) => units
            .chunks_exact(2)
            .position(|unit| unit == [0, b'.'])
            .map_or(name.len(), |at| 2 + 2 * at),
        None => name.iter().position(|&b| b == b'.').unwrap_or(name.len()),
    };
    let (top, rest) = name.split_at(split);
    let top_text = text(top);
    if let Some(&(_, n)) = ctx.rewrites.names.iter().find(|(old, _)| *old == top_text) {
        let mut out = numbered(top, n);
        out.extend_from_slice(rest);
        return Some(out);
    }
    // A field left out, or never there: a name no field has, as for a
    // reference, which can't meet another document's field.
    match &ctx.rewrites.known {
        Some(known) if !known.contains(&top_text) => Some(Vec::new()),
        _ => None,
    }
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
        out.push(b'/');
        // Compared as the name it stands for, `#20` read as a space.
        match renamed.iter().find(|(old, _)| *old == unescape(name)) {
            Some((_, new)) => {
                for &b in new {
                    if (b'!'..=b'~').contains(&b) && !delimiter(&b) && b != b'#' {
                        out.push(b);
                    } else {
                        out.extend_from_slice(format!("#{b:02X}").as_bytes());
                    }
                }
            }
            None => out.extend_from_slice(name),
        }
        rest = after;
    }
    out
}

/// The names in a default appearance string, with their escapes read.
fn names_in(da: &[u8]) -> Vec<Vec<u8>> {
    da.split(|&b| b == b'/')
        .skip(1)
        .map(|token| {
            let end = token
                .iter()
                .position(|b| b.is_ascii_whitespace() || b"()<>[]{}%".contains(b))
                .unwrap_or(token.len());
            token.get(..end).map(unescape).unwrap_or_default()
        })
        .collect()
}

/// A name's bytes with its `#xx` escapes read (§7.3.5).
fn unescape(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.iter();
    while let Some(&b) = bytes.next() {
        let hex = bytes
            .as_slice()
            .get(..2)
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(decoded) if b == b'#' => {
                out.push(decoded);
                bytes.nth(1);
            }
            _ => out.push(b),
        }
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

/// The fields under `id`, itself included, that name a top-level part:
/// `id` if it has a name, else its kept fields below that do.
fn named_fields(
    src: &Source,
    id: ObjectIdentifier,
    kept: &HashSet<ObjectIdentifier>,
    out: &mut Vec<(ObjectIdentifier, Vec<u8>)>,
    seen: &mut HashSet<ObjectIdentifier>,
    depth: usize,
) {
    // Each field once: one listed twice would be read exponentially often.
    if !seen.insert(id) {
        return;
    }
    let Some(field) = src.xref().get::<Dict<'_>>(id) else {
        return;
    };
    if let Some(name) = field.get::<SrcString<'_>>(b"T") {
        out.push((id, name.as_bytes().to_vec()));
        return;
    }
    if depth > MAX_DEPTH {
        return;
    }
    for kid in field
        .get::<Array<'_>>(b"Kids")
        .iter()
        .flat_map(Array::raw_iter)
    {
        if let MaybeRef::Ref(kid) = kid {
            if kept.contains(&kid.into()) {
                named_fields(src, kid.into(), kept, out, seen, depth + 1);
            }
        }
    }
}

/// The edit gathered for a field, taken out to change.
fn take_edit(rewrites: &mut super::Rewrites<'_>, id: ObjectIdentifier) -> Edit {
    match rewrites.fields.iter().position(|(f, _)| *f == id) {
        Some(at) => rewrites.fields.swap_remove(at).1,
        None => Edit::default(),
    }
}

fn put_edit(rewrites: &mut super::Rewrites<'_>, id: ObjectIdentifier, edit: Edit) {
    if !edit.is_empty() {
        rewrites.edited.insert(id);
        rewrites.fields.push((id, edit));
    }
}

impl Importer<'_> {
    /// Gather the fields with a widget on these pages, and leave the others
    /// out of the copy. Before the pages are written, which carries the
    /// renames into their annotations.
    pub(super) fn gather_form(&mut self, pages: &[usize]) {
        let src = self.src;
        // Until fields are kept, actions name none.
        self.rewrites.known = Some(Vec::new());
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
                put_edit(&mut self.rewrites, id, edit);
            }
        }
        // Notes (free text) on these pages name the form's fonts too.
        // The names in their default appearances.
        let mut note_fonts = Vec::new();
        for annots in pages
            .iter()
            .filter_map(|&i| src.pages().get(i)?.raw().get::<Array<'_>>(b"Annots"))
        {
            // Entries that aren't dictionaries are passed over, not an end.
            for note in annots.filter_iter::<Dict<'_>>() {
                if note.get::<SrcName<'_>>(b"Subtype").as_deref() == Some(b"Widget") {
                    continue;
                }
                if let Some(da) = note.get::<SrcString<'_>>(b"DA") {
                    note_fonts.extend(names_in(da.as_bytes()));
                }
            }
        }
        // No field or note on these pages: none of the form's resources.
        if roots.is_empty() && note_fonts.is_empty() {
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
                // Notes alone use the fonts they name only.
                if roots.is_empty() && category.as_ref() != b"Font" {
                    continue;
                }
                let taken: Vec<&[u8]> = gathered
                    .resources
                    .iter()
                    .filter(|(c, _)| c == category.as_ref())
                    .flat_map(|(_, named)| named.iter().map(|(n, _)| n.as_slice()))
                    .collect();
                for (name, value) in entries.entries() {
                    if roots.is_empty() && !note_fonts.iter().any(|n| n == name.as_ref()) {
                        continue;
                    }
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
                    // Appearance strings name fonts only.
                    if unique != name.as_ref() && category.as_ref() == b"Font" {
                        self.rewrites
                            .renamed
                            .push((name.as_ref().to_vec(), unique.clone()));
                    }
                    resources.push((category.as_ref().to_vec(), unique, value));
                }
            }
        }

        // Fields named as an earlier source's get a number; fields of one
        // name within this source keep sharing it. Below a top-level field
        // with no name, its named fields are the top-level names.
        let (mut named, mut visited) = (Vec::new(), HashSet::new());
        for &root in &roots {
            named_fields(src, root, &kept, &mut named, &mut visited, 0);
        }
        let originals: Vec<String> = named.iter().map(|(_, name)| text(name)).collect();
        // Each name as text, the name it is written under, that as text,
        // and its number.
        let mut chosen: Vec<(String, Vec<u8>, String, Option<u32>)> = Vec::new();
        for (field, name) in named {
            let key = text(&name);
            let unique = match chosen.iter().find(|(k, ..)| *k == key) {
                Some((_, unique, ..)) => unique.clone(),
                None => {
                    let mut unique = name.clone();
                    let mut candidate = key.clone();
                    let mut number = None;
                    for n in 2.. {
                        let clash = gathered.names.contains(&candidate)
                            || (number.is_some() && originals.contains(&candidate))
                            || chosen.iter().any(|(_, _, u, _)| *u == candidate);
                        if !clash {
                            break;
                        }
                        unique = numbered(&name, n);
                        candidate = text(&unique);
                        number = Some(n);
                    }
                    chosen.push((key, unique.clone(), candidate, number));
                    unique
                }
            };
            if unique != name {
                let mut edit = take_edit(&mut self.rewrites, field);
                edit.title = Some(unique);
                put_edit(&mut self.rewrites, field, edit);
            }
        }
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
            let mut edit = take_edit(&mut self.rewrites, root);
            if !field.contains_key(b"DA") {
                edit.appearance = own_appearance.clone();
            }
            if !field.contains_key(b"Q") {
                edit.quadding = quadding;
            }
            put_edit(&mut self.rewrites, root, edit);
        }
        self.rewrites.names = chosen
            .iter()
            .filter_map(|(old, _, _, n)| Some((old.clone(), (*n)?)))
            .collect();
        self.rewrites.known = Some(originals);
        gathered
            .names
            .extend(chosen.into_iter().map(|(_, _, unique, _)| unique));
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
    // Notes alone keep the fonts they name.
    if form.fields.is_empty() && form.resources.is_empty() {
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
    use crate::{merge, rotate, split, Files};

    /// Pages 1 and 2 each hold a top-level field "date" (one value in the
    /// viewer), page 1 also "Имя" (UTF-16). The form's font is
    /// `/Helv` and its default appearance and alignment are form-level.
    fn variants() -> Vec<u8> {
        variants_with("/DA (/Helv 0 Tf 0 g) ", "/Font << /Helv 9 0 R >>")
    }

    /// [`variants`] with the given form-level entries; "Имя" sets its own
    /// `/DA`, a radio group "pick" has a widget on each of pages 1–3, with
    /// export values in `/Opt`, and "num" one on pages 1 and 2, with
    /// states named by position. Page 4 has no field, but a free text note
    /// in the form's font and actions that reset "date", by reference and
    /// by name, and hide two fields by name. Page 5 has nothing.
    fn variants_with(entries: &str, resources: &str) -> Vec<u8> {
        let catalog = format!(
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R 7 0 R 8 0 R 10 0 R 15 0 R] {entries}/Q 1 /DR << {resources} >> >> >>"
        );
        let state = stream("");
        build(&[
            &catalog,
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 14 0 R 21 0 R] /Count 5 /MediaBox [0 0 200 200] >>",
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
            "<< /Type /Page /Parent 2 0 R /Annots [<< /Type /Annot /Subtype /FreeText /Rect [0 0 50 20] /Contents (note) /DA (/Helv 8 Tf 0 g) >>] /AA << /O << /S /ResetForm /Fields 19 0 R >> /C << /S /Hide /T [<FEFF0418043C044F002E0078> <FEFF006100A00062>] >> >> >>",
            "<< /FT /Btn /Ff 49152 /T (num) /Kids 20 0 R /Opt [(A) (B)] >>",
            "<< /Type /Annot /Subtype /Widget /Parent 15 0 R /Rect [0 90 20 110] /AP << /N << /0 18 0 R /Off 18 0 R >> >> >>",
            "<< /Type /Annot /Subtype /Widget /Parent 15 0 R /Rect [0 90 20 110] /AP << /N << /1 18 0 R /Off 18 0 R >> >> >>",
            &state,
            "[6 0 R (date.x)]",
            "[16 0 R 17 0 R]",
            "<< /Type /Page /Parent 2 0 R >>",
        ])
    }

    /// A top-level field's name, `/DA` and `/Q`.
    type Field = (String, String, Option<i32>);

    /// Page `index`'s hide action's field names, as bytes.
    fn hidden(pdf: &[u8], index: usize) -> Vec<Vec<u8>> {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let page = doc.pages().get(index).unwrap();
        let hide = page
            .raw()
            .get::<Dict<'_>>(b"AA")
            .unwrap()
            .get::<Dict<'_>>(b"C")
            .unwrap();
        hide.get::<Array<'_>>(b"T")
            .unwrap()
            .iter::<SrcString<'_>>()
            .map(|s| s.as_bytes().to_vec())
            .collect()
    }

    /// The number of widgets of the top-level field `name`.
    fn widgets(pdf: &[u8], name: &str) -> usize {
        let doc = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let catalog = doc.xref().get::<Dict<'_>>(doc.xref().root_id()).unwrap();
        let form = catalog.get::<Dict<'_>>(b"AcroForm").unwrap();
        let field = form
            .get::<Array<'_>>(b"Fields")
            .unwrap()
            .iter::<Dict<'_>>()
            .find(|f| text(f.get::<SrcString<'_>>(b"T").unwrap().as_bytes()) == name)
            .unwrap();
        field
            .get::<Array<'_>>(b"Kids")
            .unwrap()
            .iter::<Dict<'_>>()
            .count()
    }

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
        // Its reset and hide name the second copy's fields, in the names'
        // own encoding; "a b", which no field has, matches none.
        assert!(text.contains("(date.x)]") && text.contains("(date_2.x)]"));
        let utf16 = |units: &[u16]| -> Vec<u8> {
            [0xFE, 0xFF]
                .into_iter()
                .chain(units.iter().flat_map(|u| u.to_be_bytes()))
                .collect()
        };
        let name = utf16(&[0x418, 0x43C, 0x44F, 0x2E, 0x78]);
        assert_eq!(hidden(&out, 3), [name, Vec::new()]);
        assert_eq!(
            hidden(&out, 8),
            [
                utf16(&[0x418, 0x43C, 0x44F, 0x5F, 0x32, 0x2E, 0x78]),
                Vec::new()
            ]
        );
    }

    #[test]
    fn other_operations_keep_action_names_as_they_are() {
        // "a b" (with U+00A0) would come out changed if read and written.
        let out = rotate(&Files::from_vecs(vec![variants()]), &[1]).unwrap();
        let other = [0xFE, 0xFF, 0, 0x61, 0, 0xA0, 0, 0x62].to_vec();
        let name = [0xFE, 0xFF, 4, 0x18, 4, 0x3C, 4, 0x4F, 0, 0x2E, 0, 0x78].to_vec();
        assert_eq!(hidden(&out, 3), [name, other]);
    }

    #[test]
    fn follows_strings_that_are_objects_of_their_own() {
        // The widget's /DA and the reset's field name are objects 6 and 7;
        // the third file keeps no field, so its reset names none.
        let doc = |annots: &str| {
            build(&[
                "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DR << /Font << /Helv 5 0 R >> >> >> >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
                &format!("<< /Type /Page /Parent 2 0 R {annots}/AA << /O << /S /ResetForm /Fields [7 0 R] >> >> >>"),
                "<< /Type /Annot /Subtype /Widget /FT /Tx /T (date) /DA 6 0 R /Rect [0 0 50 20] >>",
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
                "(/Helv 9 Tf 0 g)",
                "(date)",
            ])
        };
        let files = vec![doc("/Annots [4 0 R] "), doc("/Annots [4 0 R] "), doc("")];
        let out = merge(&Files::from_vecs(files)).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("(/Helv_2 9 Tf 0 g)"));
        assert!(text.contains("/Fields[(date_2)]") && text.contains("/Fields[()]"));
    }

    #[test]
    fn takes_the_first_appearance_with_its_resources_renamed() {
        let files = vec![variants_with("", "/Font << /Helv 9 0 R >>"), variants()];
        let out = merge(&Files::from_vecs(files)).unwrap();
        assert_eq!(appearance(&out).as_deref(), Some("/Helv_2 0 Tf 0 g"));
    }

    #[test]
    fn export_values_follow_the_widgets_kept() {
        let parts = split(&Files::from_vecs(vec![variants()]), &[vec![1, 2], vec![0]]).unwrap();
        // States named by position point into /Opt, which stays whole;
        // the field's own /Kids, an object of its own, loses the widget.
        assert_eq!(options(&parts[0]), [vec!["No", "Maybe"], vec!["A", "B"]]);
        assert_eq!(widgets(&parts[0], "num"), 1);
        assert_eq!(options(&parts[1]), [vec!["Yes"], vec!["A", "B"]]);
    }

    #[test]
    fn a_part_without_fields_takes_only_the_fonts_its_notes_use() {
        let parts = split(
            &Files::from_vecs(vec![variants()]),
            &[vec![4], vec![3], vec![0, 1]],
        )
        .unwrap();
        let text = String::from_utf8_lossy(&parts[0]);
        assert!(!text.contains("AcroForm") && !text.contains("HelveticaUnique"));
        // A note keeps its font. The fields its page's actions name, by
        // reference or by name, keep a place that matches no field: an
        // empty list would reset them all.
        let (fields, fonts) = form(&parts[1]);
        assert!(fields.is_empty() && fonts == ["Helv"]);
        let text = String::from_utf8_lossy(&parts[1]);
        assert!(!text.contains("(date)") && text.contains("/Fields[()()]"));
        assert_eq!(hidden(&parts[1], 0), [Vec::<u8>::new(), Vec::new()]);
        let (fields, fonts) = form(&parts[2]);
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
        // Names with escapes compare as what they stand for, and new names
        // are escaped.
        let spaced = [(b"Helv Bold".to_vec(), b"Helv Bold_2".to_vec())];
        assert_eq!(
            rename(b"/Helv#20Bold 0 Tf", &spaced),
            b"/Helv#20Bold_2 0 Tf"
        );
        // A UTF-16 name gets a UTF-16 number.
        assert_eq!(text(&numbered(&[0xFE, 0xFF, 0x04, 0x18], 2)), "И_2");
        // PDFDocEncoding, where it isn't Latin-1.
        assert_eq!(text(b"\x80\x18a\xA0\xE9"), "\u{2022}\u{2D8}a\u{20AC}\u{E9}");
    }

    #[test]
    fn finds_a_note_after_an_entry_that_does_not_resolve() {
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [] /DR << /Font << /Helv 4 0 R /Other 5 0 R >> >> >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [99 0 R << /Type /Annot /Subtype /FreeText /Rect [0 0 50 20] /DA (/Helv 8 Tf 0 g) >>] >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>",
        ]);
        // Only the font the note names.
        let parts = split(&Files::from_vecs(vec![pdf]), &[vec![0]]).unwrap();
        assert_eq!(form(&parts[0]).1, ["Helv"]);
        assert!(!String::from_utf8_lossy(&parts[0]).contains("Courier"));
    }

    #[test]
    fn reads_each_nameless_field_once() {
        // Each nameless field lists the next twice: 2^31 visits if read
        // every time.
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Annots [35 0 R] >>".to_string(),
        ];
        for n in 4..35 {
            objects.push(format!("<< /Kids [{0} 0 R {0} 0 R] >>", n + 1));
        }
        objects
            .push("<< /Type /Annot /Subtype /Widget /FT /Tx /T (x) /Rect [0 0 9 9] >>".to_string());
        let objects: Vec<&str> = objects.iter().map(String::as_str).collect();
        let out = merge(&Files::from_vecs(vec![build(&objects)])).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("/T(x)"));
    }

    #[test]
    fn numbers_the_named_fields_below_a_nameless_one() {
        let named = build(&[
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [4 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (date) /Rect [0 0 50 20] >>",
        ]);
        let nameless = build(&[
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [5 0 R] >>",
            "<< /FT /Tx /Kids [5 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /T (date) /Parent 4 0 R /Rect [0 0 50 20] >>",
        ]);
        let out = merge(&Files::from_vecs(vec![named, nameless])).unwrap();
        let doc = hayro_syntax::Pdf::new(out).unwrap();
        let catalog = doc.xref().get::<Dict<'_>>(doc.xref().root_id()).unwrap();
        let fields = catalog
            .get::<Dict<'_>>(b"AcroForm")
            .unwrap()
            .get::<Array<'_>>(b"Fields")
            .unwrap();
        let second = fields.iter::<Dict<'_>>().nth(1).unwrap();
        let kid = second
            .get::<Array<'_>>(b"Kids")
            .unwrap()
            .iter::<Dict<'_>>()
            .next()
            .unwrap();
        assert_eq!(
            kid.get::<SrcString<'_>>(b"T").unwrap().as_bytes(),
            b"date_2"
        );
    }

    #[test]
    fn renames_fonts_only_in_appearance_strings() {
        // The second file's XObject /Helv clashes; its font /Helv doesn't.
        let files = vec![
            variants_with("", "/XObject << /Helv 9 0 R >>"),
            variants_with("", "/Font << /Helv 9 0 R >> /XObject << /Helv 9 0 R >>"),
        ];
        let out = merge(&Files::from_vecs(files)).unwrap();
        let (fields, fonts) = form(&out);
        assert_eq!(fonts, ["Helv"]);
        assert!(fields.contains(&row("Имя_2", "/Helv 9 Tf 0 g", Some(1))));
    }
}
