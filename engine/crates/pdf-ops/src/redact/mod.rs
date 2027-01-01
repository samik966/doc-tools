//! Redact: remove what lies under areas of pages, then cover the areas
//! with boxes, so the content is gone from the file and not just hidden.
//!
//! Each marked page is rewritten without the glyphs, drawings and forms
//! under its areas (see [`page`]). A page that can't be cut exactly is
//! replaced by a picture of it, which the caller renders with the areas
//! painted over: [`pages_to_flatten`] says which. Annotations and form
//! fields over an area go, as do bookmarks, comments, fields and document
//! details that mention a term the caller searched for. The structure tree,
//! which holds a second copy of the text, and page thumbnails always go.

mod check;
mod font;
mod lex;
mod page;

use crate::import::{text_string, Entry, PageContent, Value};
use crate::stamp::view_to_user;
use crate::{Error, Files, Geometry, Image, Output, PageSpec};
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Object, ObjectIdentifier, Stream, String as SrcString,
};
use hayro_syntax::Pdf as Source;
use page::{apply, Area as UserArea, Derived, Flatten, Redactor, Rewrite, IDENTITY};
use pdf_writer::{Content, Name, Rect, Ref};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// An area to redact on page `page` (0-based): `[x, y, width, height]`, in
/// points in the page's displayed space from its top-left corner, as
/// [`crate::Mark`]s are placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub page: usize,
    pub rect: [f32; 4],
}

/// What to redact and how.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Redaction<'a> {
    pub areas: &'a [Area],
    /// The boxes' colour: RGB, 0 to 1.
    pub color: [f32; 3],
    /// Text the areas were found by: bookmarks, annotations, form fields
    /// and document details that mention one (ignoring case) go too.
    pub terms: &'a [&'a str],
    /// Also remove the document details, its XMP metadata, attached files,
    /// scripts and actions run on opening.
    pub clean: bool,
    /// Pictures of pages to replace, by page, with their areas already
    /// painted: every page [`pages_to_flatten`] names, and any other
    /// marked page the caller chooses to flatten.
    pub pictures: &'a [(usize, Image<'a>)],
}

/// The largest side of an area, in points (the largest page, Annex C).
const MAX_SIDE: f32 = 14_400.0;
/// How far, in points, an area may fall short of a page and still cover it.
const COVERS: f32 = 0.5;

/// The pages, in order, whose content can't be cut exactly under their
/// areas, or still shows text under them once cut: [`redact`] needs a
/// picture of each.
///
/// Errors: [`Error::NoInput`], the file's open error, [`Error::PageOutOfRange`]
/// for an area past the last page, and [`Error::BadRequest`] for an area
/// that isn't a rectangle of positive size.
pub fn pages_to_flatten(file: &Files, areas: &[Area]) -> Result<Vec<usize>, Error> {
    let src = open(file, areas)?;
    let plans = plan(&src, areas);
    let mut pages: Vec<usize> = plans
        .iter()
        .filter(|p| matches!(p.outcome, Outcome::Flatten))
        .map(|p| p.index)
        .collect();
    let edited = edited(&plans);
    if edited.is_empty() {
        return Ok(pages);
    }
    // Cut, then read back: pages still showing text under an area go too.
    let redaction = Redaction {
        areas,
        color: [0.0; 3],
        terms: &[],
        clean: false,
        pictures: &[],
    };
    let out = write(file, &src, plans, &redaction, &[], true)?;
    let out = Source::new(Arc::new(out)).map_err(|_| Error::BadRequest)?;
    let marked: Vec<(usize, &[UserArea])> =
        edited.iter().map(|(i, a)| (*i, a.as_slice())).collect();
    pages.extend(check::pages_left(&out, &marked));
    pages.sort_unstable();
    Ok(pages)
}

/// Whether a page is written blank: one an area covers, or, in a dry run,
/// one to flatten.
fn plan_blank(outcome: &Outcome, dry: bool) -> bool {
    matches!(outcome, Outcome::Blank) || (dry && matches!(outcome, Outcome::Flatten))
}

/// The pages whose content is cut, with their areas.
fn edited(plans: &[Plan]) -> Vec<(usize, Vec<UserArea>)> {
    plans
        .iter()
        .filter(|p| matches!(p.outcome, Outcome::Edited(..)))
        .map(|p| (p.index, p.areas.clone()))
        .collect()
}

/// The document without what lies under `redaction`'s areas, the areas
/// covered with boxes. Everything else is kept: other pages as they are,
/// bookmarks, links, forms and page labels.
///
/// The result is read back before it's returned: a page still showing
/// text under an area, or a search term left outside the pages' content,
/// fails it.
///
/// Errors: as [`pages_to_flatten`]; [`Error::BadRequest`] when a page it
/// names has no picture, a picture is for a page without areas or given
/// twice, or the colour is out of range; [`Error::InvalidImage`] for a
/// picture that can't be embedded; [`Error::TermsLeft`] when a search
/// term is left outside the pages' content.
pub fn redact(file: &Files, redaction: &Redaction<'_>) -> Result<Vec<u8>, Error> {
    let src = open(file, redaction.areas)?;
    if !redaction.color.iter().all(|c| (0.0..=1.0).contains(c)) {
        return Err(Error::BadRequest);
    }
    let plans = plan(&src, redaction.areas);
    let mut pictures: HashMap<usize, (usize, &Image<'_>)> = HashMap::new();
    for (n, (page, image)) in redaction.pictures.iter().enumerate() {
        let marked = plans.iter().any(|p| p.index == *page);
        if !marked || pictures.insert(*page, (n, image)).is_some() {
            return Err(Error::BadRequest);
        }
    }
    if plans
        .iter()
        .any(|p| matches!(p.outcome, Outcome::Flatten) && !pictures.contains_key(&p.index))
    {
        return Err(Error::BadRequest);
    }
    let terms: Vec<String> = redaction
        .terms
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    let edited = edited(&plans);
    let out = write(file, &src, plans, redaction, &terms, false)?;
    if edited.is_empty() && terms.is_empty() {
        return Ok(out);
    }
    let data = Arc::new(out);
    {
        let out = Source::new(data.clone()).map_err(|_| Error::BadRequest)?;
        let marked: Vec<(usize, &[UserArea])> =
            edited.iter().map(|(i, a)| (*i, a.as_slice())).collect();
        // Pages a picture is needed of: pages_to_flatten names them.
        if !check::pages_left(&out, &marked).is_empty() {
            return Err(Error::BadRequest);
        }
        if check::terms_left(&out, &terms) {
            return Err(Error::TermsLeft);
        }
    }
    Arc::try_unwrap(data).map_err(|_| Error::BadRequest)
}

/// `file` redacted as `plans` say. `dry`: a page to flatten, without a
/// picture, goes blank, to read the others back.
fn write(
    file: &Files,
    src: &Source,
    plans: Vec<Plan>,
    redaction: &Redaction<'_>,
    terms: &[String],
    dry: bool,
) -> Result<Vec<u8>, Error> {
    let mut pictures: HashMap<usize, (usize, &Image<'_>)> = HashMap::new();
    for (n, (page, image)) in redaction.pictures.iter().enumerate() {
        pictures.insert(*page, (n, image));
    }
    let mut out = Output::sized_for(file.size(0));
    let count = src.pages().len();
    let mut specs: Vec<PageSpec> = (0..count).map(PageSpec::from).collect();
    let mut contents: Vec<(usize, PageContent)> = Vec::new();
    let mut edits: Vec<(usize, Rewrite, Vec<Derived>, Vec<u8>)> = Vec::new();
    // Pages left blank lose all their annotations.
    let blank: HashSet<usize> = plans
        .iter()
        .filter(|p| plan_blank(&p.outcome, dry) && !pictures.contains_key(&p.index))
        .map(|p| p.index)
        .collect();
    let mut removed = annotations(src, &plans, &blank, terms, redaction.clean);
    let replaced: HashSet<usize> = pictures.keys().copied().collect();
    let orphaned = orphans(src, &plans, &replaced, &removed);
    removed.objects.extend(orphaned);
    for plan in plans {
        let boxes = boxes(&plan.areas, redaction.color);
        if let Some(&(n, image)) = pictures.get(&plan.index) {
            let picture = out.alloc();
            pdf_image::write(&mut out, picture, image).ok_or(Error::InvalidImage { index: n })?;
            let mut data = whole_page(&plan.geometry);
            data.extend_from_slice(&boxes);
            let stream = out.alloc();
            out.writer().stream(stream, &data);
            contents.push((
                plan.index,
                PageContent {
                    contents: stream,
                    x_objects: vec![(PICTURE.to_vec(), picture)],
                    dropped: Vec::new(),
                    own_resources: false,
                },
            ));
            continue;
        }
        match plan.outcome {
            Outcome::Blank | Outcome::Flatten if plan_blank(&plan.outcome, dry) => {
                let stream = out.alloc();
                out.writer().stream(stream, &boxes);
                contents.push((
                    plan.index,
                    PageContent {
                        contents: stream,
                        x_objects: Vec::new(),
                        dropped: Vec::new(),
                        own_resources: false,
                    },
                ));
            }
            Outcome::Unchanged => {
                let g = &plan.geometry;
                let overlay = out.alloc();
                let mut form = out.writer().form_xobject(overlay, &boxes);
                form.bbox(Rect::new(g.x0, g.y0, g.x1, g.y1));
                drop(form);
                if let Some(spec) = specs.get_mut(plan.index) {
                    spec.overlay = Some(overlay);
                }
            }
            Outcome::Edited(rewrite, forms) => edits.push((plan.index, rewrite, forms, boxes)),
            // Every flattened page has a picture: checked in `redact`.
            Outcome::Blank | Outcome::Flatten => return Err(Error::BadRequest),
        }
    }

    // XMP metadata repeats the document details: with search terms, it goes
    // with them.
    let mut catalog_skip: Vec<&[u8]> = CATALOG_ALWAYS.to_vec();
    if redaction.clean {
        catalog_skip.extend_from_slice(CATALOG_CLEAN);
    } else if !terms.is_empty() {
        catalog_skip.push(b"Metadata");
    }
    // Read always: bookmarks lead to the structure tree, which goes.
    let outline = outline(src, terms, redaction.clean);
    // An outline that can't be read can't be searched or cleaned: it goes
    // whole.
    if outline.is_none() {
        catalog_skip.push(b"Outlines");
    }
    let page_skip = if redaction.clean {
        PAGE_CLEAN
    } else if !terms.is_empty() {
        PAGE_TERMS
    } else {
        PAGE_ALWAYS
    };
    // Actions run on opening the document, or a page, that name a term.
    if let Some(catalog) = src.xref().get::<Dict<'_>>(src.xref().root_id()) {
        let open: Vec<Dict<'_>> = catalog.get::<Dict<'_>>(b"OpenAction").into_iter().collect();
        if chain_mentions(&chain(open), terms) {
            catalog_skip.push(b"OpenAction");
        }
        if chain_mentions(&chain(additional(&catalog)), terms) {
            catalog_skip.push(b"AA");
        }
    }
    for page in src.pages().iter() {
        let page = page.raw();
        if let Some(id) = page.obj_id() {
            if chain_mentions(&chain(additional(page)), terms) {
                removed.scripts.push((id, vec![(b"AA", None)]));
            }
        }
    }
    // Named destinations named for a term go with the links using them.
    if dests_mention(src, terms) {
        catalog_skip.push(b"Dests");
    }
    // Page labels whose prefix names one go whole: pages are numbered.
    if labels_mention(src, terms) {
        catalog_skip.push(b"PageLabels");
    }
    let mut importer = out.importer(src);
    importer.catalog();
    importer.keep_only(CATALOG_KEEP, PAGE_KEEP);
    importer.keep_annot_entries(ANNOT_KEEP);
    importer.skip_catalog_entries(&catalog_skip);
    importer.skip_page_entries(page_skip);
    let keep_none = |_: &Object<'_>| false;
    let keep_unmentioned = |value: &Object<'_>| !mentions(value, terms);
    if redaction.clean {
        importer.keep_info(&keep_none);
    } else if !terms.is_empty() {
        importer.keep_info(&keep_unmentioned);
    }
    catalog_entries(src, &mut importer, terms, redaction.clean);
    importer.leave_out(removed.objects);
    // One list for each object: only the first given applies.
    let mut edited: HashMap<ObjectIdentifier, Vec<Entry>> = HashMap::new();
    for (id, entries) in removed.scripts {
        let list = edited.entry(id).or_default();
        for entry in entries {
            if !list.iter().any(|(k, _)| *k == entry.0) {
                list.push(entry);
            }
        }
    }
    for (id, entries) in edited {
        importer.set_entries(id, entries);
    }
    for (index, places) in removed.places {
        importer.leave_out_annots(index, places);
    }
    // The structure tree goes: its elements, which links, bookmarks and
    // destinations may lead to (`/SE`, `/SD`), go with it.
    importer.leave_out(structure(src));
    if let Some(outline) = outline {
        importer.leave_out(outline.elements);
        if !outline.gone.is_empty() || outline.scripts {
            importer.leave_out(outline.gone);
            for (id, links) in outline.links {
                let entries = links
                    .into_iter()
                    .map(|(key, link)| {
                        let value = match link {
                            Link::Item(id) => Some(Value::Ref(importer.target(id))),
                            Link::Count(n) => Some(Value::Int(n)),
                            Link::None => None,
                        };
                        (key, value)
                    })
                    .collect();
                importer.set_entries(id, entries);
            }
        }
    }
    for (index, rewrite, forms, boxes) in edits {
        let mut written: Vec<Ref> = Vec::with_capacity(forms.len());
        for form in &forms {
            let names = named(&form.x_objects, &written)?;
            let r = importer
                .derived_form(form.source, &form.data, &names, &form.dropped)
                .ok_or(Error::BadRequest)?;
            written.push(r);
        }
        let mut data = rewrite.data;
        data.extend_from_slice(&boxes);
        let stream = importer.output().alloc();
        importer.output().writer().stream(stream, &data);
        importer.set_content(
            index,
            PageContent {
                contents: stream,
                x_objects: named(&rewrite.x_objects, &written)?,
                dropped: rewrite.dropped,
                own_resources: true,
            },
        );
    }
    for (index, content) in contents {
        importer.set_content(index, content);
    }
    importer.pages(&specs);
    importer.finish();
    Ok(out.finish())
}

/// The catalog entries copied (ISO 32000-2, Table 29): what shows the
/// pages, finds them and fills them in. Others, known or not, may hold
/// anything and go: structure, private and legal data, signatures'
/// validation data, parts and requirements.
const CATALOG_KEEP: &[&[u8]] = &[
    b"Version",
    b"Extensions",
    b"PageLabels",
    b"Names",
    b"Dests",
    b"ViewerPreferences",
    b"PageLayout",
    b"PageMode",
    b"Outlines",
    b"Metadata",
    b"OpenAction",
    b"AA",
    b"URI",
    b"AcroForm",
    b"Lang",
    b"OCProperties",
    b"OutputIntents",
    b"AF",
    b"Collection",
];

/// The page entries copied (Table 31), besides those the importer
/// writes itself: what draws the page and what sits on it.
const PAGE_KEEP: &[&[u8]] = &[
    b"Resources",
    b"MediaBox",
    b"CropBox",
    b"BleedBox",
    b"TrimBox",
    b"ArtBox",
    b"BoxColorInfo",
    b"Contents",
    b"Group",
    b"Dur",
    b"Trans",
    b"Annots",
    b"AA",
    b"Metadata",
    b"Tabs",
    b"UserUnit",
    b"VP",
    b"AF",
    b"OutputIntents",
];

/// The annotation and form field entries copied: those of every
/// annotation type (12.5.2 to 12.5.6) and field type (12.7.4, 12.7.5).
/// Private data and links into the structure tree, which goes, don't.
const ANNOT_KEEP: &[&[u8]] = &[
    // Every annotation (Table 166) and markup annotations (Table 170).
    b"Type",
    b"Subtype",
    b"Rect",
    b"Contents",
    b"P",
    b"NM",
    b"M",
    b"F",
    b"AP",
    b"AS",
    b"Border",
    b"C",
    b"OC",
    b"AF",
    b"ca",
    b"CA",
    b"BM",
    b"Lang",
    b"T",
    b"Popup",
    b"RC",
    b"CreationDate",
    b"IRT",
    b"Subj",
    b"RT",
    b"IT",
    b"ExData",
    // By type (Tables 172 to 191).
    b"Open",
    b"Name",
    b"State",
    b"StateModel",
    b"A",
    b"AA",
    b"Dest",
    b"H",
    b"PA",
    b"QuadPoints",
    b"BS",
    b"BE",
    b"DA",
    b"Q",
    b"DS",
    b"CL",
    b"RD",
    b"LE",
    b"L",
    b"IC",
    b"LL",
    b"LLE",
    b"LLO",
    b"Cap",
    b"CP",
    b"CO",
    b"Measure",
    b"Vertices",
    b"Path",
    b"Sy",
    b"InkList",
    b"Parent",
    b"FS",
    b"Sound",
    b"Movie",
    b"MK",
    b"MN",
    b"FixedPrint",
    b"RO",
    b"OverlayText",
    b"Repeat",
    b"3DD",
    b"3DV",
    b"3DA",
    b"3DI",
    b"3DB",
    b"RichMediaSettings",
    b"RichMediaContent",
    // Form fields (Tables 226 to 236).
    b"FT",
    b"Kids",
    b"TU",
    b"TM",
    b"Ff",
    b"V",
    b"DV",
    b"RV",
    b"Opt",
    b"TI",
    b"I",
    b"MaxLen",
    b"Lock",
    b"SV",
];

/// The picture of a flattened page, by name in its resources.
const PICTURE: &[u8] = b"DtPage";

/// Catalog entries that always go: the structure tree, with its copy of
/// the text, the claim that the document is tagged, and private
/// application data, which may hold an editable copy of the content.
const CATALOG_ALWAYS: &[&[u8]] = &[
    b"StructTreeRoot",
    b"MarkInfo",
    b"PieceInfo",
    // Asks viewers to draw the pages from XFA, which always goes.
    b"NeedsRendering",
];
/// With `clean`: metadata, actions on opening, private data and attached
/// files as well.
const CATALOG_CLEAN: &[&[u8]] = &[
    b"Metadata",
    b"OpenAction",
    b"AA",
    b"AF",
    b"Collection",
    b"SpiderInfo",
];
/// Page entries that always go: thumbnails, which show the page as it
/// was, links into the structure tree, and private application data.
const PAGE_ALWAYS: &[&[u8]] = &[b"Thumb", b"StructParents", b"PieceInfo"];
const PAGE_TERMS: &[&[u8]] = &[b"Thumb", b"StructParents", b"PieceInfo", b"Metadata"];
const PAGE_CLEAN: &[&[u8]] = &[
    b"Thumb",
    b"StructParents",
    b"Metadata",
    b"PieceInfo",
    b"AA",
    b"AF",
];

fn open(file: &Files, areas: &[Area]) -> Result<Source, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open(0)?;
    let count = src.pages().len();
    for area in areas {
        if area.page >= count {
            return Err(Error::PageOutOfRange {
                page: area.page,
                count,
            });
        }
        let [x, y, w, h] = area.rect;
        // Pages with a user unit are shown that much larger.
        let unit = src
            .pages()
            .get(area.page)
            .and_then(|p| p.raw().get::<f32>(b"UserUnit"))
            .filter(|u| u.is_finite())
            .map_or(1.0, |u| u.clamp(1.0, 75_000.0));
        let limit = MAX_SIDE * unit;
        let place = |v: f32| v.is_finite() && v.abs() <= limit;
        let side = |v: f32| v.is_finite() && v > 0.0 && v <= limit;
        if !(place(x) && place(y) && side(w) && side(h)) {
            return Err(Error::BadRequest);
        }
    }
    Ok(src)
}

enum Outcome {
    /// An area covers the whole page: nothing on it stays.
    Blank,
    /// Nothing lies under the areas: the boxes go on top.
    Unchanged,
    Edited(Rewrite, Vec<Derived>),
    Flatten,
}

struct Plan {
    index: usize,
    geometry: Geometry,
    /// The page's areas, in its default user space.
    areas: Vec<UserArea>,
    outcome: Outcome,
}

/// What becomes of each page with areas, in page order.
fn plan(src: &Source, areas: &[Area]) -> Vec<Plan> {
    let pages = src.pages();
    let mut marked = vec![false; pages.len()];
    for area in areas {
        if let Some(m) = marked.get_mut(area.page) {
            *m = true;
        }
    }
    let indices: Vec<usize> = (0..marked.len())
        .filter(|&i| marked.get(i) == Some(&true))
        .collect();
    let mut plans = Vec::with_capacity(indices.len());
    for index in indices {
        let (Some(page), Some(geometry)) = (pages.get(index), Geometry::of(src, index.into()))
        else {
            continue;
        };
        let user: Vec<UserArea> = areas
            .iter()
            .filter(|a| a.page == index)
            .map(|a| to_user(&geometry, a.rect))
            .collect();
        let g = &geometry;
        // A page without area is shown at sizes that differ, so where
        // the areas fall can't be told: it goes blank, notes and all.
        let empty = g.x1 - g.x0 < 1.0 || g.y1 - g.y0 < 1.0;
        let covers = |a: &UserArea| {
            a[0] <= g.x0 + COVERS
                && a[1] <= g.y0 + COVERS
                && a[2] >= g.x1 - COVERS
                && a[3] >= g.y1 - COVERS
        };
        let outcome = if empty || user.iter().any(covers) {
            Outcome::Blank
        } else {
            match contents(src, page.raw()) {
                Err(Flatten) => Outcome::Flatten,
                Ok(None) => Outcome::Unchanged,
                Ok(Some(data)) => {
                    let mut redactor = Redactor::new(&user);
                    match redactor.run(&data, page.resources(), IDENTITY, 0, true) {
                        Ok(None) => Outcome::Unchanged,
                        Ok(Some(rewrite)) => Outcome::Edited(rewrite, redactor.forms),
                        Err(Flatten) => Outcome::Flatten,
                    }
                }
            }
        };
        plans.push(Plan {
            index,
            geometry,
            areas: user,
            outcome,
        });
    }
    plans
}

/// The XObjects that marked pages no longer draw (sources of rewritten
/// forms, everything a flattened or blank page drew) and nothing else in
/// the output draws: left out, they aren't carried along by resource
/// dictionaries pages share.
fn orphans(
    src: &Source,
    plans: &[Plan],
    replaced: &HashSet<usize>,
    removed: &Removed,
) -> HashSet<ObjectIdentifier> {
    let pages = src.pages();
    let refs =
        |dict: &Dict<'_>, names: &mut dyn Iterator<Item = &Vec<u8>>| -> Vec<ObjectIdentifier> {
            names
                .filter_map(|name| dict.get_ref(name.as_slice()).map(Into::into))
                .collect()
        };
    let form_resources = |id: ObjectIdentifier| {
        src.xref()
            .get::<Stream<'_>>(id)
            .and_then(|s| s.dict().get::<Dict<'_>>(b"Resources"))
    };
    let mut candidates: HashSet<ObjectIdentifier> = HashSet::new();
    for plan in plans {
        let Some(page) = pages.get(plan.index) else {
            continue;
        };
        let x_objects = &page.resources().x_objects;
        let whole = replaced.contains(&plan.index)
            || matches!(plan.outcome, Outcome::Blank | Outcome::Flatten);
        match &plan.outcome {
            _ if whole => {
                let names: Vec<Vec<u8>> = x_objects.keys().map(|k| k.to_vec()).collect();
                candidates.extend(refs(x_objects, &mut names.iter()));
                // Pattern cells and soft-mask groups draw content too.
                let patterns = &page.resources().patterns;
                let names: Vec<Vec<u8>> = patterns.keys().map(|k| k.to_vec()).collect();
                candidates.extend(refs(patterns, &mut names.iter()));
                let states = &page.resources().ext_g_states;
                for key in states.keys() {
                    let mask = states
                        .get::<Dict<'_>>(key.as_ref())
                        .and_then(|gs| gs.get::<Dict<'_>>(b"SMask"));
                    if let Some(group) = mask.and_then(|m| m.get_ref(b"G")) {
                        candidates.insert(group.into());
                    }
                }
            }
            Outcome::Edited(rewrite, forms) => {
                candidates.extend(refs(x_objects, &mut rewrite.dropped.iter()));
                for form in forms {
                    if let Some(own) = form_resources(form.source) {
                        let own = hayro_syntax::page::Resources::new(own);
                        candidates.extend(refs(&own.x_objects, &mut form.dropped.iter()));
                    }
                }
            }
            Outcome::Blank | Outcome::Flatten | Outcome::Unchanged => {}
        }
    }
    if candidates.is_empty() {
        return candidates;
    }
    // What the output still draws: other pages, the marked pages' new
    // content, and annotation appearances.
    let mut used = Drawn::default();
    let defaults = src
        .xref()
        .get::<Dict<'_>>(src.xref().root_id())
        .and_then(|c| c.get::<Dict<'_>>(b"AcroForm"))
        .and_then(|f| f.get::<Dict<'_>>(b"DR"))
        .map(hayro_syntax::page::Resources::new);
    for (index, page) in pages.iter().enumerate() {
        let plan = plans.iter().find(|p| p.index == index);
        match plan.map(|p| &p.outcome) {
            _ if replaced.contains(&index) => {}
            Some(Outcome::Blank | Outcome::Flatten) => {}
            Some(Outcome::Edited(rewrite, forms)) => {
                used.scan(src, &rewrite.data, page.resources(), 0);
                // A copy without resources of its own draws by the names of
                // whichever of these drew it.
                let mut scopes = vec![page.resources().clone()];
                scopes.extend(
                    forms
                        .iter()
                        .filter_map(|f| form_resources(f.source))
                        .map(hayro_syntax::page::Resources::new),
                );
                for form in forms {
                    match form_resources(form.source) {
                        Some(own) => {
                            let own = hayro_syntax::page::Resources::new(own);
                            used.scan(src, &form.data, &own, 0);
                        }
                        None => {
                            for scope in &scopes {
                                used.scan(src, &form.data, scope, 0);
                            }
                        }
                    }
                }
            }
            _ => match contents(src, page.raw()) {
                Ok(Some(data)) => used.scan(src, &data, page.resources(), 0),
                Ok(None) => {}
                Err(Flatten) => used.all(src, page.resources()),
            },
        }
        // Appearances and icons of the annotations that stay, for what
        // they draw; without resources of their own, they may draw by the
        // form's default resources.
        let gone: &[usize] = removed
            .places
            .iter()
            .find(|(i, _)| *i == index)
            .map_or(&[], |(_, at)| at.as_slice());
        let annots = page.raw().get::<Array<'_>>(b"Annots");
        for (at, item) in annots.iter().flat_map(|a| a.raw_iter()).enumerate() {
            let annot = match item {
                MaybeRef::Ref(r) if removed.objects.contains(&r.into()) => continue,
                MaybeRef::Ref(r) => src.xref().get::<Dict<'_>>(r.into()),
                MaybeRef::NotRef(Object::Dict(d)) if !gone.contains(&at) => Some(d),
                MaybeRef::NotRef(_) => None,
            };
            let Some(annot) = annot else {
                continue;
            };
            for stream in appearances(&annot) {
                used.form(src, &stream, defaults.as_ref(), 0);
            }
        }
    }
    // Past the scan's limit, what's kept can't be told: every candidate
    // goes, as copies of what they drew may still be reached.
    if used.full {
        return candidates;
    }
    candidates.retain(|id| !used.ids.contains(id));
    candidates
}

/// An annotation's appearance streams (`/AP`, in every state) and icons
/// (`/MK /I`, `/RI`, `/IX`).
fn appearances<'a>(annot: &Dict<'a>) -> Vec<Stream<'a>> {
    let mut out = Vec::new();
    if let Some(ap) = annot.get::<Dict<'a>>(b"AP") {
        for key in [b"N".as_slice(), b"R", b"D"] {
            match ap.get::<Object<'a>>(key) {
                Some(Object::Stream(s)) => out.push(s),
                Some(Object::Dict(states)) => out.extend(
                    states
                        .keys()
                        .filter_map(|k| states.get::<Stream<'a>>(k.as_ref())),
                ),
                _ => {}
            }
        }
    }
    if let Some(mk) = annot.get::<Dict<'a>>(b"MK") {
        out.extend(
            [b"I".as_slice(), b"RI", b"IX"]
                .iter()
                .filter_map(|k| mk.get::<Stream<'a>>(k)),
        );
    }
    out
}

/// Past this many objects marked used, the scan stops and nothing is
/// left out.
const MAX_REACHED: usize = 1_000_000;

/// XObjects content draws, through forms.
#[derive(Default)]
struct Drawn {
    ids: HashSet<ObjectIdentifier>,
    /// Objects followed whole, resources included.
    whole: HashSet<ObjectIdentifier>,
    /// Forms read, with the XObjects of the resources they inherit.
    forms: HashSet<(ObjectIdentifier, Vec<usize>)>,
    /// The scan stopped at [`MAX_REACHED`].
    full: bool,
}

impl Drawn {
    /// Everything `resources` holds, and all it reaches, for content that
    /// can't be read.
    fn all(&mut self, src: &Source, resources: &hayro_syntax::page::Resources<'_>) {
        for dict in [
            &resources.x_objects,
            &resources.patterns,
            &resources.ext_g_states,
            &resources.fonts,
            &resources.shadings,
            &resources.color_spaces,
            &resources.properties,
        ] {
            self.reach(src, MaybeRef::NotRef(Object::Dict(dict.clone())), true);
        }
    }

    /// Every object `item` refers to, directly or through others; through
    /// `/Resources` only when `whole`: what forms, patterns and soft-mask
    /// groups draw is read from their content instead.
    fn reach(&mut self, src: &Source, item: MaybeRef<Object<'_>>, whole: bool) {
        let mut stack = vec![item];
        while let Some(item) = stack.pop() {
            let object = match item {
                MaybeRef::Ref(r) => {
                    if self.ids.len() >= MAX_REACHED {
                        self.full = true;
                        return;
                    }
                    let id = r.into();
                    let fresh = if whole {
                        self.whole.insert(id)
                    } else {
                        !self.ids.contains(&id)
                    };
                    self.ids.insert(id);
                    if !fresh {
                        continue;
                    }
                    match src.xref().get::<Object<'_>>(r.into()) {
                        Some(object) => object,
                        None => continue,
                    }
                }
                MaybeRef::NotRef(object) => object,
            };
            match object {
                Object::Dict(d) => stack.extend(
                    d.entries()
                        .filter(|(k, _)| whole || k.as_ref() != b"Resources")
                        .map(|(_, v)| v),
                ),
                Object::Stream(s) => stack.extend(
                    s.dict()
                        .entries()
                        .filter(|(k, _)| whole || k.as_ref() != b"Resources")
                        .map(|(_, v)| v),
                ),
                Object::Array(a) => stack.extend(a.raw_iter()),
                _ => {}
            }
        }
    }

    /// The XObjects `data` draws with `resources`, through forms, and
    /// those drawn by the patterns, soft masks and Type 3 glyphs that
    /// `resources` holds.
    fn scan(
        &mut self,
        src: &Source,
        data: &[u8],
        resources: &hayro_syntax::page::Resources<'_>,
        depth: u32,
    ) {
        let spaces = |name: &[u8]| page::components(resources, name);
        for op in lex::Ops::with_spaces(data, &spaces) {
            // Past a guessed image end, a `Do` may have been read as data.
            if !op.sure {
                self.all(src, resources);
                return;
            }
            let Some(lex::Operand::Name(name)) = op.operands.last() else {
                continue;
            };
            let Some(name) = hayro_syntax::object::Name::new(name) else {
                continue;
            };
            match op.name {
                // Patterns and soft masks count where they're used.
                b"scn" | b"SCN" => {
                    if let Some(raw) = resources.patterns.get_raw::<Object<'_>>(name.as_ref()) {
                        self.reach(src, raw, false);
                    }
                    if let Some(pattern) = resources.patterns.get::<Stream<'_>>(name.as_ref()) {
                        self.form(src, &pattern, Some(resources), depth + 1);
                    }
                    continue;
                }
                b"gs" => {
                    let gs = resources.ext_g_states.get_raw::<Object<'_>>(name.as_ref());
                    if let Some(raw) = gs {
                        self.reach(src, raw, false);
                    }
                    let group = resources
                        .ext_g_states
                        .get::<Dict<'_>>(name.as_ref())
                        .and_then(|gs| gs.get::<Dict<'_>>(b"SMask"))
                        .and_then(|mask| mask.get::<Stream<'_>>(b"G"));
                    if let Some(group) = group {
                        self.form(src, &group, Some(resources), depth + 1);
                    }
                    continue;
                }
                b"Do" => {}
                _ => continue,
            }
            // With what it refers to: an image's masks and alternates.
            if let Some(id) = resources.x_objects.get_ref(name.as_ref()) {
                self.reach(src, MaybeRef::Ref(id), false);
            }
            if let Some(stream) = resources.get_x_object(&name) {
                self.form(src, &stream, Some(resources), depth + 1);
            }
        }
        for font in page::fonts(resources) {
            let Some(procs) = font.get::<Dict<'_>>(b"CharProcs") else {
                continue;
            };
            let own = font
                .get::<Dict<'_>>(b"Resources")
                .map(hayro_syntax::page::Resources::new);
            let glyph_resources = own.as_ref().unwrap_or(resources);
            for glyph in procs.keys() {
                if let Some(glyph) = procs.get::<Stream<'_>>(glyph.as_ref()) {
                    self.form(src, &glyph, Some(glyph_resources), depth + 1);
                }
            }
        }
    }

    /// A form's content, with its own resources or else `inherited`; one
    /// that inherits is read once for each set of XObjects it can draw.
    /// All that a form too deep could draw counts.
    fn form(
        &mut self,
        src: &Source,
        stream: &Stream<'_>,
        inherited: Option<&hayro_syntax::page::Resources<'_>>,
        depth: u32,
    ) {
        let dict = stream.dict();
        self.ids.insert(stream.obj_id());
        // Appearance streams, glyphs and patterns have no `/Subtype /Form`.
        let subtype = dict.get::<hayro_syntax::object::Name<'_>>(b"Subtype");
        if subtype.as_deref().is_some_and(|s| s != b"Form") {
            return;
        }
        let own = dict
            .get::<Dict<'_>>(b"Resources")
            .map(hayro_syntax::page::Resources::new);
        let inherits = own.is_none();
        let Some(resources) = own.or_else(|| inherited.cloned()) else {
            return;
        };
        if depth > 16 {
            self.all(src, &resources);
            return;
        }
        // Inheriting, by the dictionaries it draws from.
        let scope: Vec<usize> = if inherits {
            [
                &resources.x_objects,
                &resources.patterns,
                &resources.ext_g_states,
                &resources.fonts,
            ]
            .iter()
            .flat_map(|d| [d.data().as_ptr() as usize, d.data().len()])
            .collect()
        } else {
            Vec::new()
        };
        if !self.forms.insert((stream.obj_id(), scope)) {
            return;
        }
        // As page content is read: what doesn't decode whole may draw
        // anything.
        match page::strict(stream) {
            Ok(data) => self.scan(src, &data, &resources, depth),
            Err(Flatten) => self.all(src, &resources),
        }
    }
}

/// A page's content, its streams joined; none without `/Contents`. A
/// stream that can't be decoded can't be cut, and the page is flattened:
/// copied as it is, it would keep what lies under the areas.
fn contents(src: &Source, page: &Dict<'_>) -> Result<Option<Vec<u8>>, Flatten> {
    let stream = |item: MaybeRef<Object<'_>>| -> Result<Vec<u8>, Flatten> {
        let stream = match item {
            MaybeRef::Ref(r) => src.xref().get::<Stream<'_>>(r.into()),
            MaybeRef::NotRef(Object::Stream(s)) => Some(s),
            MaybeRef::NotRef(_) => None,
        };
        Ok(page::strict(&stream.ok_or(Flatten)?)?.into_owned())
    };
    let Some(item) = page.get_raw::<Object<'_>>(b"Contents") else {
        return Ok(None);
    };
    let item = match item {
        MaybeRef::Ref(r) => match src.xref().get::<Object<'_>>(r.into()) {
            Some(Object::Array(a)) => MaybeRef::NotRef(Object::Array(a)),
            _ => MaybeRef::Ref(r),
        },
        other => other,
    };
    match item {
        MaybeRef::NotRef(Object::Null(_)) => Ok(None),
        MaybeRef::NotRef(Object::Array(items)) => {
            let mut data = Vec::new();
            for item in items.raw_iter() {
                data.extend_from_slice(&stream(item)?);
                data.push(b'\n');
                // Streams may repeat: the whole is held to one's limit.
                if data.len() > page::CONTENT_BYTES {
                    return Err(Flatten);
                }
            }
            Ok(Some(data))
        }
        item => stream(item).map(Some),
    }
}

/// `[x, y, width, height]` in displayed space from the top-left, as
/// left, bottom, right, top in default user space.
fn to_user(g: &Geometry, [x, y, w, h]: [f32; 4]) -> UserArea {
    let u = g.user_unit;
    let (pw, ph) = ((g.x1 - g.x0) * u, (g.y1 - g.y0) * u);
    let view_height = if g.rotate % 180 == 0 { ph } else { pw };
    let m = view_to_user(g);
    let a = apply(m, (x / u, (view_height - y - h) / u));
    let b = apply(m, ((x + w) / u, (view_height - y) / u));
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

/// The boxes over the areas, from the default graphics state.
fn boxes(areas: &[UserArea], [r, g, b]: [f32; 3]) -> Vec<u8> {
    let mut content = Content::new();
    content.save_state();
    content.set_fill_rgb(r, g, b);
    for &[x0, y0, x1, y1] in areas {
        content.rect(x0, y0, x1 - x0, y1 - y0);
    }
    content.fill_nonzero();
    content.restore_state();
    content.finish().into_vec()
}

/// A flattened page's content: its picture, upright as the page is shown,
/// over the whole visible area.
fn whole_page(g: &Geometry) -> Vec<u8> {
    let u = g.user_unit;
    let (pw, ph) = ((g.x1 - g.x0) * u, (g.y1 - g.y0) * u);
    let (vw, vh) = if g.rotate % 180 == 0 {
        (pw, ph)
    } else {
        (ph, pw)
    };
    let mut content = Content::new();
    content.save_state();
    content.transform(view_to_user(g));
    if u != 1.0 {
        content.transform([1.0 / u, 0.0, 0.0, 1.0 / u, 0.0, 0.0]);
    }
    content.transform([vw, 0.0, 0.0, vh, 0.0, 0.0]);
    content.x_object(Name(PICTURE));
    content.restore_state();
    content.finish().into_vec()
}

/// Names of rewritten forms, with the reference each was written as.
fn named(x_objects: &[(Vec<u8>, usize)], written: &[Ref]) -> Result<Vec<(Vec<u8>, Ref)>, Error> {
    x_objects
        .iter()
        .map(|(name, i)| Ok((name.clone(), *written.get(*i).ok_or(Error::BadRequest)?)))
        .collect()
}

/// Whether a text string `value` mentions one of `terms` (lower case).
fn mentions(value: &Object<'_>, terms: &[String]) -> bool {
    match value {
        Object::String(s) => says(s, terms),
        _ => false,
    }
}

fn says(s: &SrcString<'_>, terms: &[String]) -> bool {
    if terms.is_empty() {
        return false;
    }
    says_in(s.as_bytes(), terms)
}

/// Whether text string bytes mention a term.
fn says_in(bytes: &[u8], terms: &[String]) -> bool {
    // Viewers also show UTF-16LE strings, outside the standard.
    let text = match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(utf16) => char::decode_utf16(utf16.chunks_exact(2).map(|u| {
            u16::from_le_bytes([
                u.first().copied().unwrap_or(0),
                u.get(1).copied().unwrap_or(0),
            ])
        }))
        .map(|c| c.unwrap_or('\u{FFFD}'))
        .collect(),
        None => text_string(bytes),
    }
    .to_lowercase();
    // And as UTF-8 without a mark, which viewers show too.
    let utf8 = std::str::from_utf8(bytes)
        .ok()
        .filter(|s| !s.is_ascii())
        .map(str::to_lowercase);
    terms
        .iter()
        .any(|t| text.contains(t.as_str()) || utf8.as_ref().is_some_and(|u| u.contains(t.as_str())))
}

/// Whether an annotation, or the field it belongs to, mentions a term.
fn annotation_mentions(dict: &Dict<'_>, terms: &[String]) -> bool {
    if terms.is_empty() {
        return false;
    }
    // An attachment's file name and description.
    let named = match dict.get::<Object<'_>>(b"FS") {
        Some(Object::Dict(spec)) => [b"F".as_slice(), b"UF", b"Desc"].iter().any(|k| {
            spec.get::<Object<'_>>(k)
                .is_some_and(|v| value_mentions(&v, terms, 0))
        }),
        Some(other) => value_mentions(&other, terms, 0),
        None => false,
    };
    if named {
        return true;
    }
    let mut at = Some(dict.clone());
    for _ in 0..MAX_FIELD_DEPTH {
        let Some(d) = at else {
            return false;
        };
        if field_mentions(&d, terms) {
            return true;
        }
        at = d.get::<Dict<'_>>(b"Parent");
    }
    false
}

/// Text an annotation or field dictionary carries itself: its contents,
/// names, values, options and captions.
const TEXT_KEYS: &[&[u8]] = &[
    b"Contents",
    b"T",
    b"TU",
    b"TM",
    b"Subj",
    b"RC",
    b"V",
    b"DV",
    b"RV",
    b"Opt",
    b"NM",
    b"OverlayText",
];

/// Whether annotation or field `d` itself mentions a term.
fn field_mentions(d: &Dict<'_>, terms: &[String]) -> bool {
    let caption = d.get::<Dict<'_>>(b"MK");
    TEXT_KEYS
        .iter()
        .filter_map(|key| d.get::<Object<'_>>(key))
        .chain(
            [b"CA".as_slice(), b"RC", b"AC"]
                .iter()
                .filter_map(|key| caption.as_ref()?.get::<Object<'_>>(key)),
        )
        .any(|value| value_mentions(&value, terms, 0))
}

/// Whether a name mentions a term: named destinations of PDF 1.1 are
/// names. Other names (a check box's state) aren't text shown.
fn name_mentions(name: &[u8], terms: &[String]) -> bool {
    let text = String::from_utf8_lossy(name).to_lowercase();
    terms.iter().any(|t| text.contains(t.as_str()))
}

/// Whether a text string, a text stream (rich text), or an array of them
/// (choice values and options) mentions a term.
fn value_mentions(value: &Object<'_>, terms: &[String], depth: usize) -> bool {
    match value {
        Object::String(s) => says(s, terms),
        // Rich text that doesn't decode within the limit counts.
        // Read as a text string, and as UTF-8 without a mark, as rich
        // text often is.
        Object::Stream(stream) => page::strict(stream).map_or(true, |data| {
            let text = String::from_utf8_lossy(&data).to_lowercase();
            terms.iter().any(|t| text.contains(t.as_str())) || says_in(&data, terms)
        }),
        Object::Array(items) if depth < 2 => items
            .filter_iter::<Object<'_>>()
            .any(|item| value_mentions(&item, terms, depth + 1)),
        // A signature's signer, the text beside it and its certificates,
        // which name the signer too (12.8.1).
        Object::Dict(sig) if depth < 2 => [
            b"Name".as_slice(),
            b"Reason",
            b"Location",
            b"ContactInfo",
            b"Contents",
            b"Cert",
        ]
        .iter()
        .any(|k| {
            sig.get::<Object<'_>>(k)
                .is_some_and(|v| value_mentions(&v, terms, depth + 1))
        }),
        _ => false,
    }
}

/// Field trees deeper than this aren't followed.
const MAX_FIELD_DEPTH: usize = 32;

struct Removed {
    objects: HashSet<ObjectIdentifier>,
    /// Annotations that aren't objects of their own, by page and place.
    places: Vec<(usize, Vec<usize>)>,
    /// With `clean`: entries to remove from annotations and fields that
    /// stay (scripts).
    scripts: Vec<(ObjectIdentifier, Vec<Entry>)>,
    /// Direct annotations among `places` that go only for their scripts,
    /// by page and place: their fields keep their values.
    scripted: Vec<(usize, usize)>,
}

/// Annotations that carry files or media, which `clean` removes.
const ATTACHMENTS: &[&[u8]] = &[
    b"FileAttachment",
    b"Sound",
    b"Movie",
    b"Screen",
    b"RichMedia",
    b"3D",
];

/// The annotations to leave out: over an area, on a page left blank, or
/// mentioning a term, and with `clean`, those carrying files; a widget
/// with its field, and the pop-ups of what goes. With `clean`, the
/// scripts of those that stay.
fn annotations(
    src: &Source,
    plans: &[Plan],
    blank: &HashSet<usize>,
    terms: &[String],
    clean: bool,
) -> Removed {
    let mut removed = Removed {
        objects: HashSet::new(),
        places: Vec::new(),
        scripts: Vec::new(),
        scripted: Vec::new(),
    };
    let mut kept: Vec<(ObjectIdentifier, Dict<'_>)> = Vec::new();
    for (index, page) in src.pages().iter().enumerate() {
        let areas = plans
            .iter()
            .find(|p| p.index == index)
            .map_or(&[][..], |p| p.areas.as_slice());
        if areas.is_empty() && terms.is_empty() && !clean {
            continue;
        }
        let Some(list) = page.raw().get::<Array<'_>>(b"Annots") else {
            continue;
        };
        let items: Vec<(Option<ObjectIdentifier>, Option<Dict<'_>>)> = list
            .raw_iter()
            .map(|item| match item {
                MaybeRef::Ref(r) => (Some(r.into()), src.xref().get::<Dict<'_>>(r.into())),
                MaybeRef::NotRef(Object::Dict(d)) => (None, Some(d)),
                MaybeRef::NotRef(_) => (None, None),
            })
            .collect();
        // Turned as the areas are.
        let turned = plans
            .iter()
            .find(|p| p.index == index)
            .is_some_and(|p| p.geometry.rotate != 0);
        let mut places = Vec::new();
        for (at, (id, dict)) in items.iter().enumerate() {
            let Some(dict) = dict else {
                continue;
            };
            // One whose rectangle doesn't read counts as over the areas.
            let over = dict
                .get::<[f32; 4]>(b"Rect")
                .map_or(!areas.is_empty(), |r| {
                    let mut r = [
                        r[0].min(r[2]),
                        r[1].min(r[3]),
                        r[0].max(r[2]),
                        r[1].max(r[3]),
                    ];
                    // On a turned page, one that doesn't turn (NoRotate) is
                    // shown turned about its upper-left corner: any way round.
                    let still = dict.get::<i32>(b"F").is_some_and(|f| f & 16 != 0);
                    if turned && still {
                        let side = (r[2] - r[0]).max(r[3] - r[1]);
                        r = [r[0] - side, r[3] - side, r[0] + side, r[3] + side];
                    }
                    areas
                        .iter()
                        .any(|a| r[0] <= a[2] && r[2] >= a[0] && r[1] <= a[3] && r[3] >= a[1])
                });
            let subtype = dict.get::<hayro_syntax::object::Name<'_>>(b"Subtype");
            let attached = clean && subtype.as_deref().is_some_and(|s| ATTACHMENTS.contains(&s));
            let goes = blank.contains(&index)
                || over
                || attached
                || annotation_mentions(dict, terms)
                || action_mentions(dict, terms);
            match (goes, id) {
                (true, Some(id)) => {
                    removed.objects.insert(*id);
                    if let Some(popup) = dict.get_ref(b"Popup") {
                        removed.objects.insert(popup.into());
                    }
                    // A pop-up shows its parent's text.
                    if subtype.as_deref() == Some(b"Popup") {
                        if let Some(parent) = dict.get_ref(b"Parent") {
                            removed.objects.insert(parent.into());
                        }
                    }
                    field(src, *id, dict, &mut removed.objects);
                }
                (true, None) => {
                    places.push(at);
                    if let Some(popup) = dict.get_ref(b"Popup") {
                        removed.objects.insert(popup.into());
                    }
                    if subtype.as_deref() == Some(b"Popup") {
                        if let Some(parent) = dict.get_ref(b"Parent") {
                            removed.objects.insert(parent.into());
                        }
                    }
                    // A direct widget's field is its parent, unless it's
                    // named itself.
                    if let Some(parent) = dict.get_ref(b"Parent") {
                        let widget = dict
                            .get::<hayro_syntax::object::Name<'_>>(b"Subtype")
                            .is_some_and(|s| &*s == b"Widget");
                        if widget && !dict.contains_key(b"T") {
                            subtree(src, parent.into(), &mut removed.objects);
                        }
                    }
                }
                (false, Some(id)) if clean => kept.push((*id, dict.clone())),
                // A direct annotation can't be edited: one with a script goes.
                (false, None) if clean && has_script(dict) => {
                    places.push(at);
                    removed.scripted.push((index, at));
                }
                (false, _) => {}
            }
        }
        if !places.is_empty() {
            removed.places.push((index, places));
        }
    }
    // Fields with no widget on a page, and values held above the widgets.
    if !terms.is_empty() {
        form_fields(src, terms, &mut removed.objects);
    }
    // Pop-ups and widgets of what goes, and replies to it, in turn.
    for _ in 0..MAX_FIELD_DEPTH {
        let before = (
            removed.objects.len(),
            removed.places.iter().map(|(_, p)| p.len()).sum::<usize>(),
        );
        children(src, &mut removed);
        replies(src, &mut removed);
        let after = (
            removed.objects.len(),
            removed.places.iter().map(|(_, p)| p.len()).sum::<usize>(),
        );
        if after == before {
            break;
        }
    }
    inherited_values(src, &mut removed);
    // Scripts of what stays, and of the fields above kept widgets.
    let mut seen = HashSet::new();
    for (id, dict) in kept {
        let (mut id, mut dict) = (id, dict);
        for _ in 0..MAX_FIELD_DEPTH {
            if removed.objects.contains(&id) || !seen.insert(id) {
                break;
            }
            let entries = script_entries(&dict);
            if !entries.is_empty() {
                removed.scripts.push((id, entries));
            }
            let Some(parent) = dict.get_ref(b"Parent") else {
                break;
            };
            let Some(next) = src.xref().get::<Dict<'_>>(parent.into()) else {
                break;
            };
            (id, dict) = (parent.into(), next);
        }
    }
    // Fields that stay without a kept widget.
    if clean {
        let objects = &removed.objects;
        let scripts = &mut removed.scripts;
        walk_fields(src, |id, field| {
            if objects.contains(&id) {
                return false;
            }
            if seen.insert(id) {
                let entries = script_entries(field);
                if !entries.is_empty() {
                    scripts.push((id, entries));
                }
            }
            true
        });
    }
    removed
}

/// Leave out the fields of `/AcroForm /Fields` that mention a term, with
/// everything below them.
fn form_fields(src: &Source, terms: &[String], out: &mut HashSet<ObjectIdentifier>) {
    let mut gone = Vec::new();
    walk_fields(src, |id, field| {
        if out.contains(&id) {
            return false;
        }
        if field_mentions(field, terms) || action_mentions(field, terms) {
            gone.push(id);
            return false;
        }
        true
    });
    for id in gone {
        subtree(src, id, out);
    }
}

/// Calls `visit` on each field of `/AcroForm /Fields`, top down, and on
/// the kids of those it returns true for.
fn walk_fields(src: &Source, mut visit: impl FnMut(ObjectIdentifier, &Dict<'_>) -> bool) {
    let Some(form) = src
        .xref()
        .get::<Dict<'_>>(src.xref().root_id())
        .and_then(|c| c.get::<Dict<'_>>(b"AcroForm"))
    else {
        return;
    };
    let mut stack: Vec<(ObjectIdentifier, usize)> = form
        .get::<Array<'_>>(b"Fields")
        .iter()
        .flat_map(Array::raw_iter)
        .filter_map(|item| match item {
            MaybeRef::Ref(r) => Some((r.into(), 0)),
            MaybeRef::NotRef(_) => None,
        })
        .collect();
    let mut visited = HashSet::new();
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_FIELD_DEPTH || !visited.insert(id) {
            continue;
        }
        let Some(field) = src.xref().get::<Dict<'_>>(id) else {
            continue;
        };
        if !visit(id, &field) {
            continue;
        }
        for kid in field
            .get::<Array<'_>>(b"Kids")
            .iter()
            .flat_map(Array::raw_iter)
        {
            if let MaybeRef::Ref(r) = kid {
                stack.push((r.into(), depth + 1));
            }
        }
    }
}

/// The entries that leave `dict`'s scripts and associated files out: its
/// additional actions and `/AF`, and its action when that runs a script,
/// so links keep their targets.
fn script_entries(dict: &Dict<'_>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for key in [b"AA".as_slice(), b"AF"] {
        if dict.contains_key(key) {
            entries.push((key, None));
        }
    }
    if runs_script(dict) {
        entries.push((b"A", None));
    }
    entries
}

/// Whether an annotation or field runs scripts or carries files:
/// additional actions, `/AF`, or a script in its action chain (12.6.3).
fn has_script(dict: &Dict<'_>) -> bool {
    !script_entries(dict).is_empty()
}

/// Whether the actions of `dict` run a script or a program.
fn runs_script(dict: &Dict<'_>) -> bool {
    actions(dict, false).iter().any(|action| {
        // Rendition actions carry scripts in `/JS` too; Launch runs programs.
        let kind = action.get::<hayro_syntax::object::Name<'_>>(b"S");
        matches!(kind.as_deref(), Some(b"JavaScript" | b"Launch")) || action.contains_key(b"JS")
    })
}

/// Whether `dict`'s destination or actions name a term: a URI, a file, a
/// named destination.
fn action_mentions(dict: &Dict<'_>, terms: &[String]) -> bool {
    if terms.is_empty() {
        return false;
    }
    destination_mentions(dict, b"Dest", terms) || chain_mentions(&actions(dict, true), terms)
}

/// Whether `d`'s destination `key` names a term: by a name or a string;
/// an explicit one, an array, names only how it fits the page.
fn destination_mentions(d: &Dict<'_>, key: &[u8], terms: &[String]) -> bool {
    match d.get::<Object<'_>>(key) {
        Some(Object::Name(name)) => name_mentions(&name, terms),
        Some(v @ Object::String(_)) => value_mentions(&v, terms, 0),
        _ => false,
    }
}

/// Whether any of `actions` names a term.
fn chain_mentions(actions: &[Dict<'_>], terms: &[String]) -> bool {
    if terms.is_empty() {
        return false;
    }
    let named = |d: &Dict<'_>, key: &[u8]| {
        d.get::<Object<'_>>(key)
            .is_some_and(|v| value_mentions(&v, terms, 0))
    };
    actions.iter().any(|action| {
        named(action, b"URI")
            || named(action, b"JS")
            || action
                .get::<Dict<'_>>(b"Win")
                .is_some_and(|w| named(&w, b"F") || named(&w, b"P"))
            || destination_mentions(action, b"D", terms)
            || match action.get::<Object<'_>>(b"F") {
                Some(Object::Dict(spec)) => named(&spec, b"F") || named(&spec, b"UF"),
                Some(other) => value_mentions(&other, terms, 0),
                None => false,
            }
    })
}

/// The actions of `dict`'s `/A`, with `more` its additional actions
/// (`/AA`) too, and those chained after them (12.6.2, 12.6.3).
fn actions<'a>(dict: &Dict<'a>, more: bool) -> Vec<Dict<'a>> {
    let mut seeds: Vec<Dict<'a>> = dict.get::<Dict<'a>>(b"A").into_iter().collect();
    if more {
        seeds.extend(additional(dict));
    }
    chain(seeds)
}

/// The actions of `dict`'s `/AA`.
fn additional<'a>(dict: &Dict<'a>) -> Vec<Dict<'a>> {
    let Some(extra) = dict.get::<Dict<'a>>(b"AA") else {
        return Vec::new();
    };
    extra
        .keys()
        .filter_map(|key| extra.get::<Dict<'a>>(key.as_ref()))
        .collect()
}

/// `seeds` and the actions chained after them (`/Next`).
fn chain<'a>(seeds: Vec<Dict<'a>>) -> Vec<Dict<'a>> {
    let mut out = Vec::new();
    let mut stack: Vec<(Dict<'a>, usize)> = seeds.into_iter().map(|a| (a, 0)).collect();
    while let Some((action, depth)) = stack.pop() {
        out.push(action.clone());
        if depth >= 16 || out.len() > 256 {
            continue;
        }
        if let Some(next) = action.get::<Dict<'_>>(b"Next") {
            stack.push((next, depth + 1));
        }
        for next in action
            .get::<Array<'_>>(b"Next")
            .iter()
            .flat_map(|a| a.filter_iter::<Dict<'_>>())
        {
            stack.push((next, depth + 1));
        }
    }
    out
}

/// Values (`/V`, `/DV`) fields that go inherit from fields that stay
/// (12.7.4): left out of the nearest field holding them.
fn inherited_values(src: &Source, removed: &mut Removed) {
    let mut edits: Vec<(ObjectIdentifier, &'static [u8])> = Vec::new();
    // What goes: objects, and direct annotations by place.
    let mut gone: Vec<Dict<'_>> = removed
        .objects
        .iter()
        .filter_map(|&id| src.xref().get::<Dict<'_>>(id))
        .collect();
    let pages = src.pages();
    for (index, places) in &removed.places {
        let list = pages
            .get(*index)
            .and_then(|p| p.raw().get::<Array<'_>>(b"Annots"));
        for (at, item) in list.iter().flat_map(|l| l.raw_iter().enumerate()) {
            if let MaybeRef::NotRef(Object::Dict(d)) = item {
                if places.contains(&at) && !removed.scripted.contains(&(*index, at)) {
                    gone.push(d);
                }
            }
        }
    }
    for dict in gone {
        if !dict.contains_key(b"Parent") {
            continue;
        }
        for key in [b"V".as_slice(), b"DV"] {
            if dict.contains_key(key) {
                continue;
            }
            let mut at = dict.clone();
            for _ in 0..MAX_FIELD_DEPTH {
                let Some(parent) = at.get_ref(b"Parent") else {
                    break;
                };
                let Some(next) = src.xref().get::<Dict<'_>>(parent.into()) else {
                    break;
                };
                if next.contains_key(key) {
                    edits.push((parent.into(), key));
                    break;
                }
                at = next;
            }
        }
    }
    for (id, key) in edits {
        if removed.objects.contains(&id) {
            continue;
        }
        match removed.scripts.iter_mut().find(|(i, _)| *i == id) {
            Some((_, entries)) if entries.iter().any(|(k, _)| *k == key) => {}
            Some((_, entries)) => entries.push((key, None)),
            None => removed.scripts.push((id, vec![(key, None)])),
        }
    }
}

/// Leave out the annotation at place `at` of page `index`'s `/Annots`.
fn leave_out_at(removed: &mut Removed, index: usize, at: usize) {
    match removed.places.iter_mut().find(|(i, _)| *i == index) {
        Some((_, places)) if places.contains(&at) => {}
        Some((_, places)) => places.push(at),
        None => removed.places.push((index, vec![at])),
    }
}

/// Leave out, on every page, the annotations whose parent goes: pop-ups
/// of what goes, and widgets of fields that go.
fn children(src: &Source, removed: &mut Removed) {
    if removed.objects.is_empty() {
        return;
    }
    for (index, page) in src.pages().iter().enumerate() {
        let Some(list) = page.raw().get::<Array<'_>>(b"Annots") else {
            continue;
        };
        for (at, item) in list.raw_iter().enumerate() {
            let (id, dict) = match item {
                MaybeRef::Ref(r) => (Some(r.into()), src.xref().get::<Dict<'_>>(r.into())),
                MaybeRef::NotRef(Object::Dict(d)) => (None, Some(d)),
                MaybeRef::NotRef(_) => continue,
            };
            let parent = dict.as_ref().and_then(|d| d.get_ref(b"Parent"));
            if !parent.is_some_and(|p| removed.objects.contains(&p.into())) {
                continue;
            }
            if let Some(popup) = dict.as_ref().and_then(|d| d.get_ref(b"Popup")) {
                removed.objects.insert(popup.into());
            }
            match id {
                Some(id) => {
                    removed.objects.insert(id);
                }
                None => leave_out_at(removed, index, at),
            }
        }
    }
}

/// Leave out the replies (`/IRT`) to annotations that go, and theirs,
/// with their pop-ups: they often quote what was redacted.
fn replies(src: &Source, removed: &mut Removed) {
    if removed.objects.is_empty() {
        return;
    }
    // Replies of their own, and direct ones by page and place, which no
    // annotation can reply to in turn.
    let mut threads: Vec<(ObjectIdentifier, ObjectIdentifier, Option<ObjectIdentifier>)> =
        Vec::new();
    let mut direct: Vec<(usize, usize, ObjectIdentifier, Option<ObjectIdentifier>)> = Vec::new();
    for (index, page) in src.pages().iter().enumerate() {
        let Some(list) = page.raw().get::<Array<'_>>(b"Annots") else {
            continue;
        };
        for (at, item) in list.raw_iter().enumerate() {
            let (id, dict) = match item {
                MaybeRef::Ref(r) => (Some(r.into()), src.xref().get::<Dict<'_>>(r.into())),
                MaybeRef::NotRef(Object::Dict(d)) => (None, Some(d)),
                MaybeRef::NotRef(_) => continue,
            };
            let Some(dict) = dict else {
                continue;
            };
            let Some(to) = dict.get_ref(b"IRT") else {
                continue;
            };
            let popup = dict.get_ref(b"Popup").map(Into::into);
            match id {
                Some(id) => threads.push((id, to.into(), popup)),
                None => direct.push((index, at, to.into(), popup)),
            }
        }
    }
    let out = &mut removed.objects;
    let mut changed = true;
    while changed {
        changed = false;
        for &(id, to, popup) in &threads {
            if out.contains(&to) && out.insert(id) {
                out.extend(popup);
                changed = true;
            }
        }
    }
    for (index, at, to, popup) in direct {
        if !removed.objects.contains(&to) {
            continue;
        }
        removed.objects.extend(popup);
        leave_out_at(removed, index, at);
    }
}

/// A widget's field (12.7.3.1): the widget itself when it is one, else its
/// parent, with all the widgets below it, which show the same value.
fn field(src: &Source, id: ObjectIdentifier, dict: &Dict<'_>, out: &mut HashSet<ObjectIdentifier>) {
    if dict
        .get::<hayro_syntax::object::Name<'_>>(b"Subtype")
        .as_deref()
        != Some(b"Widget")
    {
        return;
    }
    let top = match dict.get_ref(b"Parent") {
        Some(parent) if !dict.contains_key(b"T") => parent.into(),
        _ => id,
    };
    subtree(src, top, out);
}

/// Object `top` and every object below it through `/Kids`.
fn subtree(src: &Source, top: ObjectIdentifier, out: &mut HashSet<ObjectIdentifier>) {
    let mut visited = HashSet::new();
    let mut stack = vec![(top, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_FIELD_DEPTH || !visited.insert(id) {
            continue;
        }
        out.insert(id);
        let kids = src
            .xref()
            .get::<Dict<'_>>(id)
            .and_then(|d| d.get::<Array<'_>>(b"Kids"));
        for kid in kids.iter().flat_map(Array::raw_iter) {
            if let MaybeRef::Ref(r) = kid {
                stack.push((r.into(), depth + 1));
            }
        }
    }
}

/// Catalog dictionaries edited in place: a form's XFA, which holds its
/// data apart from its fields, always; with `clean`, the scripts and
/// attached files of `/Names`.
fn catalog_entries(
    src: &Source,
    importer: &mut crate::Importer<'_>,
    terms: &[String],
    clean: bool,
) {
    let Some(catalog) = src.xref().get::<Dict<'_>>(src.xref().root_id()) else {
        return;
    };
    let mut edit =
        |key: &[u8], entries: Vec<Entry>, direct: &mut dyn FnMut(Vec<Entry>)| match catalog
            .get_ref(key)
        {
            Some(r) => importer.set_entries(r.into(), entries),
            None if catalog.get::<Dict<'_>>(key).is_some() => direct(entries),
            None => {}
        };
    let mut form = Vec::new();
    edit(b"AcroForm", vec![(b"XFA".as_slice(), None)], &mut |e| {
        form = e
    });
    let mut gone: Vec<Entry> = Vec::new();
    if clean {
        // Media clips embed their files too.
        gone.extend([
            (b"JavaScript".as_slice(), None),
            (b"EmbeddedFiles", None),
            (b"Renditions", None),
            (b"AlternatePresentations", None),
        ]);
    }
    let tree = catalog
        .get::<Dict<'_>>(b"Names")
        .and_then(|n| n.get::<Dict<'_>>(b"Dests"));
    if tree.is_some_and(|t| tree_mentions(src, &t, terms, &|_| false)) {
        gone.push((b"Dests", None));
    }
    // Document scripts naming a term, by name or in their text.
    let scripts = catalog
        .get::<Dict<'_>>(b"Names")
        .and_then(|n| n.get::<Dict<'_>>(b"JavaScript"));
    let script_mentions = |v: &Object<'_>| match v {
        Object::Dict(action) => action
            .get::<Object<'_>>(b"JS")
            .is_some_and(|js| value_mentions(&js, terms, 0)),
        _ => false,
    };
    if !clean && scripts.is_some_and(|t| tree_mentions(src, &t, terms, &script_mentions)) {
        gone.push((b"JavaScript", None));
    }
    // Template pages, hidden, may share what marked pages drew.
    if catalog
        .get::<Dict<'_>>(b"Names")
        .is_some_and(|n| n.contains_key(b"Templates"))
    {
        gone.push((b"Templates", None));
    }
    let mut names = Vec::new();
    if !gone.is_empty() {
        edit(b"Names", gone, &mut |e| names = e);
    }
    // Layer names, renamed (article threads aren't copied).
    let groups = catalog
        .get::<Dict<'_>>(b"OCProperties")
        .and_then(|p| p.get::<Array<'_>>(b"OCGs"));
    for item in groups.iter().flat_map(|g| g.raw_iter()) {
        let MaybeRef::Ref(id) = item else {
            continue;
        };
        let id: ObjectIdentifier = id.into();
        let named = src
            .xref()
            .get::<Dict<'_>>(id)
            .and_then(|g| g.get::<Object<'_>>(b"Name"))
            .is_some_and(|n| value_mentions(&n, terms, 0));
        if named {
            importer.set_entries(id, vec![(b"Name", Some(Value::Str(b"Layer".to_vec())))]);
        }
    }
    if !form.is_empty() {
        importer.set_form_entries(form);
    }
    if !names.is_empty() {
        importer.set_names_entries(names);
    }
}

/// The structure tree's root and elements (14.7.2), through `/K`.
fn structure(src: &Source) -> Vec<ObjectIdentifier> {
    let Some(root) = src
        .xref()
        .get::<Dict<'_>>(src.xref().root_id())
        .and_then(|c| c.get_ref(b"StructTreeRoot"))
    else {
        return Vec::new();
    };
    let mut out = vec![root.into()];
    let mut seen: HashSet<ObjectIdentifier> = HashSet::new();
    let mut stack = vec![MaybeRef::Ref(root)];
    while let Some(item) = stack.pop() {
        if out.len() > MAX_REACHED {
            break;
        }
        let object = match item {
            MaybeRef::Ref(r) => {
                if !seen.insert(r.into()) {
                    continue;
                }
                match src.xref().get::<Object<'_>>(r.into()) {
                    Some(Object::Dict(dict)) => {
                        // Elements, not the content items they point at.
                        if dict.contains_key(b"S") {
                            out.push(r.into());
                        }
                        Object::Dict(dict)
                    }
                    Some(Object::Array(a)) => Object::Array(a),
                    _ => continue,
                }
            }
            MaybeRef::NotRef(object) => object,
        };
        match object {
            Object::Dict(d) => stack.extend(d.get_raw::<Object<'_>>(b"K")),
            Object::Array(a) => stack.extend(a.raw_iter()),
            _ => {}
        }
    }
    out
}

/// Whether the catalog's `/Dests` has a destination named for a term.
fn dests_mention(src: &Source, terms: &[String]) -> bool {
    let dests = src
        .xref()
        .get::<Dict<'_>>(src.xref().root_id())
        .and_then(|c| c.get::<Dict<'_>>(b"Dests"));
    dests.is_some_and(|d| d.keys().any(|k| name_mentions(&k, terms)))
}

/// Whether a page label's prefix (`/P`, 12.4.2) mentions a term; labels
/// that can't be read whole count.
fn labels_mention(src: &Source, terms: &[String]) -> bool {
    if terms.is_empty() {
        return false;
    }
    let Some(root) = src
        .xref()
        .get::<Dict<'_>>(src.xref().root_id())
        .and_then(|c| c.get::<Dict<'_>>(b"PageLabels"))
    else {
        return false;
    };
    let mut stack = vec![(root, 0usize)];
    let mut read = 0usize;
    while let Some((node, depth)) = stack.pop() {
        read += 1;
        if depth > 32 || read > 100_000 {
            return true;
        }
        if let Some(nums) = node.get::<Array<'_>>(b"Nums") {
            let named = nums.filter_iter::<Dict<'_>>().any(|label| {
                label
                    .get::<Object<'_>>(b"P")
                    .is_some_and(|p| value_mentions(&p, terms, 0))
            });
            if named {
                return true;
            }
        }
        if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
            stack.extend(kids.filter_iter::<Dict<'_>>().map(|k| (k, depth + 1)));
        }
    }
    false
}

/// Whether a name tree (7.9.6) has a key that mentions a term; one too
/// large or deep to read counts as mentioning one.
fn tree_mentions(
    src: &Source,
    root: &Dict<'_>,
    terms: &[String],
    value: &dyn Fn(&Object<'_>) -> bool,
) -> bool {
    if terms.is_empty() {
        return false;
    }
    let mut stack = vec![(root.clone(), 0usize)];
    let mut read = 0usize;
    while let Some((node, depth)) = stack.pop() {
        read += 1;
        if depth > 32 || read > 100_000 {
            return true;
        }
        if let Some(names) = node.get::<Array<'_>>(b"Names") {
            // Keys and values alternate; a key that doesn't read counts.
            for (at, item) in names.raw_iter().enumerate() {
                let item = match item {
                    MaybeRef::Ref(r) => src.xref().get::<Object<'_>>(r.into()),
                    MaybeRef::NotRef(o) => Some(o),
                };
                if at % 2 == 1 {
                    if item.is_some_and(|v| value(&v)) {
                        return true;
                    }
                    continue;
                }
                match item {
                    Some(Object::String(s)) if !says(&s, terms) => {}
                    _ => return true,
                }
            }
        }
        if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
            stack.extend(kids.filter_iter::<Dict<'_>>().map(|k| (k, depth + 1)));
        }
    }
    false
}

/// The bookmarks to leave out, and the new links (and actions left out)
/// of those that stay.
#[derive(Default)]
struct Outline {
    gone: Vec<ObjectIdentifier>,
    links: HashMap<ObjectIdentifier, Vec<(&'static [u8], Link)>>,
    /// Some bookmark loses a script action.
    scripts: bool,
    /// The structure elements bookmarks lead to (`/SE`), which go with
    /// the structure tree.
    elements: Vec<ObjectIdentifier>,
}

enum Link {
    Item(ObjectIdentifier),
    Count(i32),
    None,
}

/// Bookmarks whose title mentions a term go, with the bookmarks below
/// them; none when the outline doesn't read.
fn outline(src: &Source, terms: &[String], clean: bool) -> Option<Outline> {
    let catalog = src.xref().get::<Dict<'_>>(src.xref().root_id())?;
    let Some(root) = catalog.get_ref(b"Outlines") else {
        // A direct outline dictionary can't be relinked: it goes whole.
        return (!catalog.contains_key(b"Outlines")).then(Outline::default);
    };
    let mut out = Outline::default();
    let mut seen = HashSet::new();
    let walk = Walk { terms, clean };
    prune(src, root.into(), &walk, &mut seen, &mut out, 0)?;
    Some(out)
}

/// Bookmarks reached this deep, or this many, aren't followed.
const MAX_OUTLINE_DEPTH: usize = 64;
const MAX_OUTLINE_ITEMS: usize = 100_000;

/// Prunes the children of outline item `id`, recording their new links,
/// and returns how many items below it show when it's open; none if the
/// outline doesn't read.
/// What `prune` looks for: bookmarks mentioning `terms`, and with
/// `clean`, script actions.
struct Walk<'t> {
    terms: &'t [String],
    clean: bool,
}

fn prune(
    src: &Source,
    id: ObjectIdentifier,
    walk: &Walk<'_>,
    seen: &mut HashSet<ObjectIdentifier>,
    out: &mut Outline,
    depth: usize,
) -> Option<u32> {
    let item = src.xref().get::<Dict<'_>>(id)?;
    let mut kept: Vec<(ObjectIdentifier, u32, bool)> = Vec::new();
    let mut next = item.get_ref(b"First");
    while let Some(child) = next {
        let child: ObjectIdentifier = child.into();
        if depth >= MAX_OUTLINE_DEPTH || !seen.insert(child) || seen.len() > MAX_OUTLINE_ITEMS {
            return None;
        }
        let dict = src.xref().get::<Dict<'_>>(child)?;
        next = dict.get_ref(b"Next");
        if dict
            .get::<SrcString<'_>>(b"Title")
            .is_some_and(|t| says(&t, walk.terms))
            || action_mentions(&dict, walk.terms)
        {
            out.gone.push(child);
            continue;
        }
        if let Some(element) = dict.get_ref(b"SE") {
            out.elements.push(element.into());
        }
        if walk.clean && runs_script(&dict) {
            out.links.entry(child).or_default().push((b"A", Link::None));
            out.scripts = true;
        }
        let shown = prune(src, child, walk, seen, out, depth + 1)?;
        let open = dict.get::<i32>(b"Count").is_some_and(|c| c > 0);
        kept.push((child, shown, open));
    }
    let link =
        |k: Option<&(ObjectIdentifier, u32, bool)>| k.map_or(Link::None, |k| Link::Item(k.0));
    for (i, (child, ..)) in kept.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|p| kept.get(p));
        let entries = vec![
            (b"Prev".as_slice(), link(before)),
            (b"Next".as_slice(), link(kept.get(i + 1))),
        ];
        out.links.entry(*child).or_default().extend(entries);
    }
    let shown: u32 = kept
        .iter()
        .map(|&(_, s, open)| 1 + if open { s } else { 0 })
        .sum();
    let sign = if depth == 0 || item.get::<i32>(b"Count").is_some_and(|c| c > 0) {
        1
    } else {
        -1
    };
    let count = i32::try_from(shown).unwrap_or(i32::MAX) * sign;
    let own = vec![
        (b"First".as_slice(), link(kept.first())),
        (b"Last".as_slice(), link(kept.last())),
        (
            b"Count".as_slice(),
            if shown > 0 {
                Link::Count(count)
            } else {
                Link::None
            },
        ),
    ];
    out.links.entry(id).or_default().extend(own);
    Some(shown)
}

#[cfg(test)]
mod tests;
