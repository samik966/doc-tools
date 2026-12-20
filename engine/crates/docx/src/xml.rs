//! A small element tree over `quick-xml`, with names resolved to the
//! namespaces OOXML uses (Transitional and Strict alike), so documents
//! that bind unusual prefixes still read correctly.

use crate::Error;
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::{NsReader, XmlVersion};

/// Deepest nesting accepted (real documents stay well below this).
const MAX_DEPTH: usize = 256;

/// The namespaces this reader understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ns {
    /// WordprocessingML main.
    W,
    /// Office document relationships (`r:id`).
    R,
    /// Package relationships (`.rels` parts).
    Rel,
    /// DrawingML main (themes).
    A,
    /// Office Math.
    M,
    /// Markup compatibility (`mc:AlternateContent`).
    Mc,
    /// Dublin Core (document title).
    Dc,
    Xml,
    None,
    Other,
}

fn namespace(uri: &str) -> Ns {
    match uri {
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        | "http://purl.oclc.org/ooxml/wordprocessingml/main" => Ns::W,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
        | "http://purl.oclc.org/ooxml/officeDocument/relationships" => Ns::R,
        "http://schemas.openxmlformats.org/package/2006/relationships" => Ns::Rel,
        "http://schemas.openxmlformats.org/drawingml/2006/main"
        | "http://purl.oclc.org/ooxml/drawingml/main" => Ns::A,
        "http://schemas.openxmlformats.org/officeDocument/2006/math"
        | "http://purl.oclc.org/ooxml/officeDocument/math" => Ns::M,
        "http://schemas.openxmlformats.org/markup-compatibility/2006" => Ns::Mc,
        "http://purl.org/dc/elements/1.1/" => Ns::Dc,
        "http://www.w3.org/XML/1998/namespace" => Ns::Xml,
        _ => Ns::Other,
    }
}

fn resolved(result: ResolveResult) -> Ns {
    match result {
        ResolveResult::Bound(uri) => namespace(uri.as_ref()),
        ResolveResult::Unbound => Ns::None,
        ResolveResult::Unknown(_) => Ns::Other,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub ns: Ns,
    pub name: String,
    attrs: Vec<(Ns, String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn is(&self, ns: Ns, name: &str) -> bool {
        self.ns == ns && self.name == name
    }

    pub fn attr(&self, ns: Ns, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, k, _)| *n == ns && k == name)
            .map(|(_, _, v)| v.as_str())
    }

    /// `w:val`, the usual value attribute.
    pub fn val(&self) -> Option<&str> {
        self.attr(Ns::W, "val")
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, ns: Ns, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.is(ns, name))
    }

    pub fn children_named<'a>(
        &'a self,
        ns: Ns,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Element> {
        self.elements().filter(move |e| e.is(ns, name))
    }

    /// Text content of this element and its descendants.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for node in &self.children {
            match node {
                Node::Text(t) => out.push_str(t),
                Node::Element(e) => e.collect_text(out),
            }
        }
    }
}

/// Parse a part into its root element.
pub fn parse(data: &[u8], part: &str) -> Result<Element, Error> {
    let bad = || Error::BadXml(part.to_string());
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let mut reader = NsReader::from_reader(data);
    let mut stack: Vec<Element> = Vec::new();
    loop {
        let (ns, event) = reader.read_resolved_event().map_err(|_| bad())?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let element = Element {
                    ns: resolved(ns),
                    name: e.local_name().as_ref().to_string(),
                    attrs: e
                        .attributes()
                        .filter_map(Result::ok)
                        .filter(|a| !a.key.as_ref().starts_with("xmlns"))
                        .map(|a| {
                            let (ans, local) = reader.resolver().resolve_attribute(a.key);
                            let value = a
                                .normalized_value(XmlVersion::Implicit1_0)
                                .map(|v| v.into_owned())
                                .unwrap_or_default();
                            (resolved(ans), local.as_ref().to_string(), value)
                        })
                        .collect(),
                    children: Vec::new(),
                };
                if matches!(event, Event::Empty(_)) {
                    match stack.last_mut() {
                        Some(parent) => parent.children.push(Node::Element(element)),
                        None => return Ok(element),
                    }
                } else if stack.len() >= MAX_DEPTH {
                    return Err(bad());
                } else {
                    stack.push(element);
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    push_text(top, &t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    push_text(top, &t.into_inner());
                }
            }
            Event::GeneralRef(r) => {
                let text = match r.resolve_char_ref() {
                    Ok(Some(ch)) => ch.to_string(),
                    _ => match r.xml10_content().as_ref() {
                        "amp" => "&".into(),
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        _ => String::new(),
                    },
                };
                if let Some(top) = stack.last_mut() {
                    push_text(top, &text);
                }
            }
            Event::End(_) => {
                let done = stack.pop().ok_or_else(bad)?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(done)),
                    None => return Ok(done),
                }
            }
            Event::Eof => return Err(bad()),
            _ => {}
        }
    }
}

fn push_text(element: &mut Element, text: &str) {
    if let Some(Node::Text(last)) = element.children.last_mut() {
        last.push_str(text);
    } else {
        element.children.push(Node::Text(text.to_string()));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn resolves_namespaces_whatever_the_prefix() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<x:document xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><x:body><x:p><x:r><x:t xml:space="preserve"> a &amp; b &#x263A; </x:t></x:r><x:br/></x:p></x:body></x:document>"#;
        let root = parse(xml, "document").unwrap();
        assert!(root.is(Ns::W, "document"));
        let p = root
            .child(Ns::W, "body")
            .unwrap()
            .child(Ns::W, "p")
            .unwrap();
        let t = p.child(Ns::W, "r").unwrap().child(Ns::W, "t").unwrap();
        assert_eq!(t.text(), " a & b \u{263A} ");
        assert_eq!(t.attr(Ns::Xml, "space"), Some("preserve"));
        assert!(p.child(Ns::W, "br").is_some());
    }

    #[test]
    fn reads_strict_ooxml_and_rejects_broken_xml() {
        let strict = br#"<w:document xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main"/>"#;
        assert!(parse(strict, "document").unwrap().is(Ns::W, "document"));
        assert_eq!(
            parse(b"<a><b></a>", "styles").unwrap_err(),
            Error::BadXml("styles".into())
        );
        assert!(parse(b"<a>", "styles").is_err());
    }
}
