//! Word documents (.docx, ECMA-376 / ISO 29500) to PDF.
//!
//! [`read`] resolves the document into the format-neutral `typeset` model,
//! which `typeset` lays out and writes as PDF.

mod document;
mod drawing;
mod error;
mod fonts;
mod notes;
mod numbering;
mod styles;
mod table;
mod xml;
mod zip;

pub use error::Error;

use fonts::{FontTable, Theme};
use styles::{twips, Styles};
use typeset::font::Family;
use typeset::model::{Document, ImageData};
use xml::{Element, Ns};
use zip::Archive;

/// What the conversion changed or left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// Fonts without a metric-compatible replacement, and the family used.
    pub substitutions: Vec<(String, Family)>,
    pub pictures: usize,
    pub equations: usize,
    /// Footnote and endnote references whose note the file lacks.
    pub footnotes: usize,
    /// List labels in a number format the bundled fonts can't show (in
    /// another script, or enclosed or full-width digits), written as decimal.
    pub number_formats: usize,
}

/// A relationship of a part.
struct Relationship {
    id: String,
    kind: String,
    /// Resolved to a part name, or as written when external.
    target: String,
    external: bool,
}

/// A package's parts, found through its relationships.
struct Package<'a> {
    archive: Archive<'a>,
}

/// A relationship's target, resolved against the part that holds it.
fn resolve(base: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').collect()
    };
    if !target.starts_with('/') {
        parts.pop(); // the source part's own name
    }
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

impl<'a> Package<'a> {
    fn xml(&self, name: &str) -> Result<Option<Element>, Error> {
        match self.archive.read(name)? {
            Some(data) => xml::parse(&data, name).map(Some),
            None => Ok(None),
        }
    }

    /// What `part` refers to: hyperlinks and images.
    fn rels(&self, part: &str) -> Result<document::Rels, Error> {
        Ok(rels_of(&self.relationships(part)?))
    }

    /// The relationships of `part`.
    fn relationships(&self, part: &str) -> Result<Vec<Relationship>, Error> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels = if dir.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{dir}/_rels/{file}.rels")
        };
        let Some(root) = self.xml(&rels)? else {
            return Ok(Vec::new());
        };
        Ok(root
            .children_named(Ns::Rel, "Relationship")
            .filter_map(|r| {
                let attr = |name| r.attr(Ns::None, name);
                let external = attr("TargetMode") == Some("External");
                let target = attr("Target")?;
                Some(Relationship {
                    id: attr("Id")?.to_string(),
                    kind: attr("Type")?
                        .rsplit_once('/')
                        .map_or(attr("Type")?, |(_, k)| k)
                        .to_string(),
                    target: if external {
                        target.to_string()
                    } else {
                        resolve(part, target)
                    },
                    external,
                })
            })
            .collect())
    }

    /// The target of `part`'s first internal relationship of type `kind`.
    fn related(&self, part: &str, kind: &str) -> Result<Option<String>, Error> {
        Ok(self
            .relationships(part)?
            .into_iter()
            .find(|r| !r.external && r.kind == kind)
            .map(|r| r.target))
    }

    /// A part related to `part`, parsed.
    fn related_xml(&self, part: &str, kind: &str) -> Result<Option<Element>, Error> {
        match self.related(part, kind)? {
            Some(name) => self.xml(&name),
            None => Ok(None),
        }
    }
}

/// Hyperlinks and images among relationships.
fn rels_of(relationships: &[Relationship]) -> document::Rels {
    let mut rels = document::Rels::default();
    for r in relationships {
        let (id, target) = (r.id.clone(), r.target.clone());
        match r.kind.as_str() {
            "hyperlink" if r.external => rels.hyperlinks.push((id, target)),
            "image" => rels.images.push((id, (!r.external).then_some(target))),
            _ => {}
        }
    }
    rels
}

/// Read a .docx into the typeset model.
pub fn read(data: &[u8]) -> Result<(Document, Report), Error> {
    let package = Package {
        archive: Archive::open(data)?,
    };
    let main = package
        .related("", "officeDocument")?
        .unwrap_or_else(|| "word/document.xml".into());
    let root = package
        .xml(&main)?
        .ok_or_else(|| Error::MissingPart(main.clone()))?;
    let body = root
        .child(Ns::W, "body")
        .ok_or_else(|| Error::MissingPart(format!("{main} body")))?;

    // The main part's relationships, read once.
    let rels = package.relationships(&main)?;
    let part = |kind: &str| match rels.iter().find(|r| !r.external && r.kind == kind) {
        Some(r) => package.xml(&r.target),
        None => Ok(None),
    };
    let styles = part("styles")?
        .map(|s| Styles::parse(&s))
        .unwrap_or_default();
    let theme = part("theme")?.map(|t| Theme::parse(&t)).unwrap_or_default();
    let font_table = part("fontTable")?
        .map(|f| FontTable::parse(&f))
        .unwrap_or_default();
    let settings = part("settings")?;
    let tab_stop = settings
        .as_ref()
        .and_then(|s| {
            s.child(Ns::W, "defaultTabStop")
                .and_then(Element::val)
                .and_then(twips)
        })
        .filter(|t| *t >= 1.0)
        .unwrap_or(36.0);
    let even_and_odd = settings
        .as_ref()
        .and_then(|s| s.child(Ns::W, "evenAndOddHeaders"))
        .is_some_and(styles::on_off);

    // Headers and footers by relationship id, and hyperlink targets.
    let mut parts = document::Parts::default();
    for rel in &rels {
        if !rel.external && (rel.kind == "header" || rel.kind == "footer") {
            // A damaged header or footer is left out, not the document.
            if let Ok(Some(root)) = package.xml(&rel.target) {
                let own = package.rels(&rel.target).unwrap_or_default();
                parts.margins.push((rel.id.clone(), root, own));
            }
        }
    }
    // Footnotes and endnotes; a damaged part leaves its notes out.
    for (slot, kind) in parts.notes.iter_mut().zip(["footnotes", "endnotes"]) {
        if let Some(rel) = rels.iter().find(|r| !r.external && r.kind == kind) {
            if let Ok(Some(root)) = package.xml(&rel.target) {
                *slot = Some((root, package.rels(&rel.target).unwrap_or_default()));
            }
        }
    }
    for (numbering, (endnote, pr)) in parts
        .note_numbering
        .iter_mut()
        .zip([(false, "footnotePr"), (true, "endnotePr")])
    {
        let defaults = notes::NoteNumbering::new(endnote);
        // The last section's own settings, else the document's.
        let last = body.child(Ns::W, "sectPr").and_then(|s| s.child(Ns::W, pr));
        *numbering = match last.or(settings.as_ref().and_then(|s| s.child(Ns::W, pr))) {
            Some(pr) => defaults.parse(pr),
            None => defaults,
        };
    }
    parts.rels = rels_of(&rels);
    parts.even_and_odd = even_and_odd;
    // Word 2013 (compatibility mode 15) moved tables to line up their borders.
    parts.legacy_tables = settings
        .as_ref()
        .and_then(|s| s.child(Ns::W, "compat"))
        .into_iter()
        .flat_map(|c| c.children_named(Ns::W, "compatSetting"))
        .find(|c| c.attr(Ns::W, "name") == Some("compatibilityMode"))
        .and_then(|c| c.attr(Ns::W, "val"))
        .and_then(styles::number)
        .is_none_or(|mode| mode < 15.0);
    let title = package
        .related_xml("", "core-properties")?
        .and_then(|core| core.child(Ns::Dc, "title").map(Element::text))
        .filter(|t| !t.trim().is_empty());

    let numbering = part("numbering")?
        .map(|n| numbering::Numbering::parse(&n, styles.numbering_styles()))
        .unwrap_or_default();
    let body =
        document::Walker::new(&styles, &theme, &font_table, numbering, tab_stop, &parts).body(body);
    // A missing or damaged image part is left out where drawn; one that
    // inflates past the limits fails the document, as any part does.
    let mut data = Vec::with_capacity(body.images.len());
    for name in &body.images {
        data.push(ImageData::Encoded(match package.archive.read(name) {
            Ok(part) => part.unwrap_or_default(),
            Err(Error::TooLarge) => return Err(Error::TooLarge),
            Err(_) => Vec::new(),
        }));
    }
    let images = data;
    Ok((
        Document {
            sections: body.sections,
            title,
            links: body.links,
            images,
            footnotes: body.footnotes,
            endnotes: body.endnotes,
        },
        body.report,
    ))
}

#[cfg(test)]
mod tests;
