//! Word documents (.docx, ECMA-376 / ISO 29500) to PDF.
//!
//! [`read`] resolves the document into the format-neutral `typeset` model;
//! [`fonts_needed`] and [`convert`] wrap the two steps the browser runs, with
//! the font files downloaded in between.

mod document;
mod error;
mod fonts;
mod styles;
mod xml;
mod zip;

pub use error::Error;

use fonts::{FontTable, Theme};
use styles::{twips, Styles};
use typeset::font::{FaceId, Family};
use typeset::model::Document;
use xml::{Element, Ns};
use zip::Archive;

/// What the conversion changed or left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// Fonts without a metric-compatible replacement, and the family used.
    pub substitutions: Vec<(String, Family)>,
    pub pictures: usize,
    /// Tables, shown as their cells' paragraphs in reading order.
    pub tables: usize,
    pub equations: usize,
    pub footnotes: usize,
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

    /// Targets of `part`'s relationships whose type ends with `/kind`.
    fn related(&self, part: &str, kind: &str) -> Result<Option<String>, Error> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels = if dir.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{dir}/_rels/{file}.rels")
        };
        let Some(root) = self.xml(&rels)? else {
            return Ok(None);
        };
        let suffix = format!("/{kind}");
        let target = root
            .children_named(Ns::Rel, "Relationship")
            .filter(|r| r.attr(Ns::None, "TargetMode") != Some("External"))
            .find(|r| {
                r.attr(Ns::None, "Type")
                    .is_some_and(|t| t.ends_with(&suffix))
            })
            .and_then(|r| r.attr(Ns::None, "Target"))
            .map(|target| resolve(part, target));
        Ok(target)
    }

    /// A part related to `part`, parsed.
    fn related_xml(&self, part: &str, kind: &str) -> Result<Option<Element>, Error> {
        match self.related(part, kind)? {
            Some(name) => self.xml(&name),
            None => Ok(None),
        }
    }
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

    let styles = package
        .related_xml(&main, "styles")?
        .map(|s| Styles::parse(&s))
        .unwrap_or_default();
    let theme = package
        .related_xml(&main, "theme")?
        .map(|t| Theme::parse(&t))
        .unwrap_or_default();
    let font_table = package
        .related_xml(&main, "fontTable")?
        .map(|f| FontTable::parse(&f))
        .unwrap_or_default();
    let tab_stop = package
        .related_xml(&main, "settings")?
        .and_then(|s| {
            s.child(Ns::W, "defaultTabStop")
                .and_then(Element::val)
                .and_then(twips)
        })
        .filter(|t| *t >= 1.0)
        .unwrap_or(36.0);
    let title = package
        .related_xml("", "core-properties")?
        .and_then(|core| core.child(Ns::Dc, "title").map(Element::text))
        .filter(|t| !t.trim().is_empty());

    let (sections, report) =
        document::Walker::new(&styles, &theme, &font_table, tab_stop).body(body);
    Ok((Document { sections, title }, report))
}

/// The font files a document needs (see `typeset::fonts_needed`).
pub fn fonts_needed(data: &[u8]) -> Result<Vec<(FaceId, bool)>, Error> {
    Ok(typeset::fonts_needed(&read(data)?.0))
}

/// Convert a document to PDF with the fonts from [`fonts_needed`], in order.
pub fn convert(data: &[u8], fonts: &[&[u8]]) -> Result<(typeset::Rendered, Report), Error> {
    let (document, report) = read(data)?;
    Ok((typeset::render(&document, fonts)?, report))
}

#[cfg(test)]
mod tests;
