//! A redacted file read back as a reader would: no text left under the
//! areas, and no search term anywhere outside the pages' content.

use super::page::{Area, Redactor, IDENTITY};
use super::{contents, says_in, MAX_REACHED};
use crate::input::trailer;
use hayro_syntax::object::{Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream};

/// An object to search, and whether, as a stream, it holds text.
type Item<'a> = (MaybeRef<Object<'a>>, bool);
use hayro_syntax::Pdf as Source;
use std::collections::HashSet;

/// The pages of `out`, of those in `marked` (index and areas in user
/// space), that still show text under an area, or can't be read to tell.
pub(super) fn pages_left(out: &Source, marked: &[(usize, &[Area])]) -> Vec<usize> {
    let pages = out.pages();
    marked
        .iter()
        .filter(|(index, areas)| {
            let Some(page) = pages.get(*index) else {
                return true;
            };
            match contents(out, page.raw()) {
                Ok(None) => false,
                Ok(Some(data)) => !matches!(
                    Redactor::checking(areas).run(&data, page.resources(), IDENTITY, 0, true),
                    Ok(None)
                ),
                Err(_) => true,
            }
        })
        .map(|(index, _)| *index)
        .collect()
}

/// Whether a search term (lower case) is left in `out` outside the
/// pages' content: in a string of any object a reader reaches from the
/// catalog or the document information, or in a stream holding text
/// (attached files, scripts, rich text). Other streams are read for
/// the objects they name only: their data may be binary, where a short
/// term would turn up by chance.
/// Past [`MAX_REACHED`] objects the file can't be told clean.
pub(super) fn terms_left(out: &Source, terms: &[String]) -> bool {
    if terms.is_empty() {
        return false;
    }
    let xref = out.xref();
    let mut seen: HashSet<ObjectIdentifier> = HashSet::new();
    // Pages' content: cut by area, not by term.
    for page in out.pages().iter() {
        match page.raw().get_raw::<Object<'_>>(b"Contents") {
            Some(MaybeRef::Ref(r)) => {
                seen.insert(r.into());
            }
            Some(MaybeRef::NotRef(Object::Array(items))) => {
                seen.extend(items.raw_iter().filter_map(|item| match item {
                    MaybeRef::Ref(r) => Some(ObjectIdentifier::from(r)),
                    MaybeRef::NotRef(_) => None,
                }));
            }
            _ => {}
        }
    }
    let mut stack: Vec<Item<'_>> = vec![(MaybeRef::Ref(xref.root_id().into()), false)];
    if let Some(info) = trailer(out).and_then(|t| t.get_raw::<Object<'_>>(b"Info")) {
        stack.push((info, false));
    }
    while let Some((item, text)) = stack.pop() {
        let object = match item {
            MaybeRef::Ref(r) => {
                if !seen.insert(r.into()) {
                    continue;
                }
                if seen.len() > MAX_REACHED {
                    return true;
                }
                match xref.get::<Object<'_>>(r.into()) {
                    Some(object) => object,
                    None => continue,
                }
            }
            MaybeRef::NotRef(object) => object,
        };
        match object {
            Object::String(s) => {
                if says_in(s.as_bytes(), terms) {
                    return true;
                }
            }
            Object::Array(items) => stack.extend(items.raw_iter().map(|item| (item, text))),
            Object::Dict(dict) => push_values(&dict, &mut stack),
            Object::Stream(stream) => {
                let dict = stream.dict();
                let attached = dict.get::<Name<'_>>(b"Type").as_deref() == Some(b"EmbeddedFile");
                if (text || attached) && stream_says(&stream, terms) {
                    return true;
                }
                push_values(dict, &mut stack);
            }
            _ => {}
        }
    }
    false
}

/// Pushes a dictionary's values, but for those redaction keeps by design
/// whatever they say: fonts and their encodings, dates, language tags,
/// XMP metadata left on pictures, forms and fonts, output intents and
/// layer configurations (ADR 0032), which `clean` couldn't remove either.
fn push_values<'a>(dict: &Dict<'a>, stack: &mut Vec<Item<'a>>) {
    let kind = dict.get::<Name<'_>>(b"Type");
    if matches!(
        kind.as_deref(),
        Some(b"Font" | b"FontDescriptor" | b"OutputIntent")
    ) || dict.contains_key(b"Order")
    {
        return;
    }
    const KEPT: [&[u8]; 8] = [
        b"M",
        b"CreationDate",
        b"ModDate",
        b"Lang",
        b"ToUnicode",
        b"CIDSystemInfo",
        b"Metadata",
        b"OutputIntents",
    ];
    stack.extend(
        dict.entries()
            .filter(|(key, _)| !KEPT.contains(&key.as_ref()))
            // Scripts and rich text, as streams.
            .map(|(key, value)| (value, matches!(key.as_ref(), b"JS" | b"RC"))),
    );
}

/// Whether a stream's data mentions a term, read as a text string and as
/// UTF-8. One the strict reader refuses (filter chains, LZW, past its
/// limit) counts as mentioning one: viewers may still read it, and
/// decoding it without a limit could take any amount of memory.
fn stream_says(stream: &Stream<'_>, terms: &[String]) -> bool {
    let Ok(data) = super::page::strict(stream) else {
        return true;
    };
    let text = String::from_utf8_lossy(&data).to_lowercase();
    terms.iter().any(|t| text.contains(t.as_str())) || says_in(&data, terms)
}
