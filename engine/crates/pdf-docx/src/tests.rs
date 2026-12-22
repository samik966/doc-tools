#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../../tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn part(converted: &Converted, name: &str) -> String {
    let (_, data) = converted.parts.iter().find(|p| p.0 == name).unwrap();
    String::from_utf8(data.clone()).unwrap()
}

/// The paragraphs of `document.xml`: style and text.
fn paragraphs(doc: &str) -> Vec<(String, String)> {
    doc.split("<w:p>")
        .skip(1)
        .map(|p| {
            let style = p
                .split("<w:pStyle w:val=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .unwrap_or("")
                .to_string();
            let text = p
                .split("<w:t xml:space=\"preserve\">")
                .skip(1)
                .filter_map(|t| t.split('<').next())
                .collect();
            (style, text)
        })
        .collect()
}

#[test]
fn converts_an_article() {
    let c = convert(fixture("article.pdf")).unwrap();
    assert_eq!(
        c.report,
        Report {
            pages: 2,
            ..Report::default()
        }
    );
    let doc = part(&c, "word/document.xml");
    let ps = paragraphs(&doc);
    let headings: Vec<(&str, &str)> = ps
        .iter()
        .filter(|p| !p.0.is_empty())
        .map(|p| (p.0.as_str(), p.1.as_str()))
        .collect();
    assert_eq!(
        headings,
        [
            ("Heading1", "Converting a Document"),
            ("Heading2", "Introduction"),
            ("Heading2", "Two Columns"),
            ("Heading3", "Second Page"),
        ]
    );
    // Nine paragraphs: the two-column one is read down the left column and
    // on into the right, not across.
    assert_eq!(ps.len(), 9);
    let body = |i: usize| ps[i].1.as_str();
    assert!(
        body(5).starts_with("Synthetic body text")
            && body(5).ends_with("ends somewhere in the middle."),
        "{}",
        body(5)
    );
    assert_eq!(body(5).matches("Synthetic").count(), 4);
    assert!(doc.contains(r#"<w:b/><w:bCs/></w:rPr><w:t xml:space="preserve">bold</w:t>"#));
    assert!(doc.contains(r#"<w:i/><w:iCs/></w:rPr><w:t xml:space="preserve">italic </w:t>"#));
    assert!(doc.contains(r#"<w:color w:val="C00000"/></w:rPr><w:t xml:space="preserve">red</w:t>"#));
    // Second page, justified body, A4.
    assert_eq!(doc.matches("<w:pageBreakBefore/>").count(), 1);
    assert!(doc.contains(r#"<w:jc w:val="both"/>"#));
    assert!(doc.contains(r#"<w:pgSz w:w="11906" w:h="16838"/>"#));
    let styles = part(&c, "word/styles.xml");
    assert!(
        styles.contains(r#"w:ascii="Liberation Serif""#)
            && styles.contains(r#"<w:sz w:val="22"/>"#)
    );
    assert!(styles.contains(r#"<w:outlineLvl w:val="0"/>"#));
}

#[test]
fn reads_every_fixture() {
    for name in [
        "text-2p.pdf",
        "inherited-3p.pdf",
        "xref-stream.pdf",
        "broken-xref.pdf",
        "uncompressed.pdf",
        "encrypted-owner.pdf",
    ] {
        let c = convert(fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ps = paragraphs(&part(&c, "word/document.xml"));
        let text: String = ps.iter().map(|p| p.1.as_str()).collect();
        assert!(c.report.pages >= 2, "{name}");
        if name == "inherited-3p.pdf" {
            // Shown a quarter turn round on a 300 × 200 page, read as its
            // text stands.
            assert_eq!(
                (c.report.turned, text.as_str()),
                (0, "Inherited page 1Inherited page 2Inherited page 3")
            );
            assert!(part(&c, "word/document.xml")
                .contains(r#"<w:pgSz w:w="6000" w:h="4000" w:orient="landscape"/>"#));
        } else {
            assert!(
                text.starts_with("Fixture page one") && text.contains("Ünïcödé"),
                "{name}: {text}"
            );
        }
    }
    assert_eq!(
        convert(fixture("encrypted-user.pdf")).err(),
        Some(Error::PasswordRequired)
    );
    assert_eq!(
        convert(b"not a pdf".to_vec()).err(),
        Some(Error::InvalidPdf)
    );
}
