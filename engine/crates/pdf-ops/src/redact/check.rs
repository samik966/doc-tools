//! A redacted file read back as a reader would: no text left under the
//! areas, and no search term anywhere outside the pages' content.

use super::page::{Area, Redactor, IDENTITY};
use super::{contents, says_in, MAX_REACHED};
use crate::input::trailer;
use hayro_syntax::object::{Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream};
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
/// (XMP metadata, scripts, attached files). Content streams, forms,
/// pictures and fonts hold no text strings a term would match as is.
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
    let mut stack: Vec<MaybeRef<Object<'_>>> = vec![MaybeRef::Ref(xref.root_id().into())];
    if let Some(info) = trailer(out).and_then(|t| t.get_raw::<Object<'_>>(b"Info")) {
        stack.push(info);
    }
    while let Some(item) = stack.pop() {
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
            Object::Array(items) => stack.extend(items.raw_iter()),
            Object::Dict(dict) => push_values(&dict, &mut stack),
            Object::Stream(stream) => {
                let dict = stream.dict();
                if holds_text(dict) && stream_says(&stream, terms) {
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
fn push_values<'a>(dict: &Dict<'a>, stack: &mut Vec<MaybeRef<Object<'a>>>) {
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
            .map(|(_, value)| value),
    );
}

/// Whether a stream may hold text as it's stored: not content drawn
/// (forms, patterns), pictures, fonts, colour profiles, functions or
/// object streams, whose objects are read one by one.
fn holds_text(dict: &Dict<'_>) -> bool {
    let subtype = dict.get::<Name<'_>>(b"Subtype");
    let kind = dict.get::<Name<'_>>(b"Type");
    let drawn = matches!(
        subtype.as_deref(),
        Some(b"Image" | b"Form" | b"PS" | b"Type1C" | b"CIDFontType0C" | b"OpenType")
    );
    let packed = matches!(kind.as_deref(), Some(b"ObjStm" | b"XRef" | b"Pattern"));
    let binary = [
        b"Length1".as_slice(),
        b"Length2",
        b"Length3",
        b"N",
        b"FunctionType",
        b"ShadingType",
        b"PatternType",
    ]
    .iter()
    .any(|k| dict.contains_key(k));
    !(drawn || packed || binary)
}

/// Whether a stream's data mentions a term, read as a text string and as
/// UTF-8. Data the strict reader refuses (filter chains, LZW, past its
/// limit) is decoded as viewers do; one that doesn't decode at all counts
/// as mentioning one, as part of it may still be read.
fn stream_says(stream: &Stream<'_>, terms: &[String]) -> bool {
    let Some(data) = super::page::strict(stream)
        .ok()
        .or_else(|| stream.decoded().ok())
    else {
        return true;
    };
    let text = String::from_utf8_lossy(&data).to_lowercase();
    terms.iter().any(|t| text.contains(t.as_str())) || says_in(&data, terms)
}
