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
    // Body paragraphs justified, the one across both columns included; the title centred.
    assert_eq!(doc.matches(r#"<w:jc w:val="both"/>"#).count(), 5);
    assert_eq!(doc.matches(r#"<w:jc w:val="center"/>"#).count(), 1);
    assert!(!doc.contains(r#"<w:jc w:val="right"/>"#));
    assert!(doc.contains(r#"<w:pgSz w:w="11906" w:h="16838"/>"#));
    let styles = part(&c, "word/styles.xml");
    assert!(
        styles.contains(r#"w:ascii="Liberation Serif""#)
            && styles.contains(r#"<w:sz w:val="22"/>"#)
    );
    assert!(styles.contains(r#"<w:outlineLvl w:val="0"/>"#));
}

#[test]
fn converts_drawn_tables() {
    let c = convert(fixture("tables.pdf")).unwrap();
    let doc = part(&c, "word/document.xml");
    let tables: Vec<&str> = doc.split("<w:tbl>").skip(1).collect();
    // Merged cells; the nested table, read into its outer cell; and the
    // inventory, one table over three pages.
    assert_eq!(tables.len(), 3);
    let (merged, nested, inventory) = (tables[0], tables[1], tables[2]);
    assert!(merged.contains(r#"<w:gridSpan w:val="2"/>"#));
    assert!(merged.contains(r#"<w:vMerge w:val="restart"/>"#));
    assert!(merged.contains(r#"<w:shd w:val="clear" w:color="auto" w:fill="4472C4"/>"#));
    assert!(merged.contains(r#"<w:top w:val="single" w:sz="4" w:space="0" w:color="000000"/>"#));
    assert_eq!(nested.matches("<w:gridCol ").count(), 2);
    assert!(nested.contains("Inner A") && nested.contains("After the nested table"));
    // Its header row once, repeated by Word on each page, and 90 rows.
    assert_eq!(inventory.matches("<w:tr>").count(), 91);
    assert_eq!(inventory.matches("<w:tblHeader/>").count(), 1);
    assert_eq!(inventory.matches(">Item<").count(), 1);
    assert!(inventory.contains(">Item 90<") && inventory.contains(">630 units<"));
    let ps = paragraphs(&doc);
    let headings: Vec<&str> = ps
        .iter()
        .filter(|p| p.0.starts_with("Heading"))
        .map(|p| p.1.as_str())
        .collect();
    assert_eq!(headings, ["Merged cells", "Nested table", "Inventory"]);
    assert!(ps.iter().any(|p| p.1 == "End of the inventory."));
}

#[test]
fn converts_lists_and_contents() {
    let c = convert(fixture("lists.pdf")).unwrap();
    let doc = part(&c, "word/document.xml");
    let numbering = part(&c, "word/numbering.xml");
    // Contents entries: a right tab with a dot leader to the page number.
    assert_eq!(
        doc.matches(r#"<w:tab w:val="right" w:leader="dot""#)
            .count(),
        8
    );
    assert!(doc.contains(
        r#"Chapter 1: synthetic heading</w:t><w:tab/><w:t xml:space="preserve">3</w:t>"#
    ));
    // Numbers, letters and bullets are Word's, not text.
    assert!(numbering.contains(r#"<w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/>"#));
    assert!(numbering.contains(r#"<w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/>"#));
    assert!(numbering.contains(r#"<w:numFmt w:val="bullet"/><w:lvlText w:val="•"/>"#));
    let items = doc.matches("<w:numPr>").count();
    assert!(items >= 40, "{items}");
    assert_eq!(
        doc.matches(r#"<w:ilvl w:val="1"/>"#).count() * 8,
        items * 3,
        "{items}"
    );
    let ps = paragraphs(&doc);
    assert!(ps
        .iter()
        .all(|p| !p.1.starts_with("1.") && !p.1.contains('\u{F0B7}')));
}

#[test]
fn carries_headers_footers_and_links() {
    let c = convert(fixture("headers.pdf")).unwrap();
    let names: Vec<&str> = c.parts.iter().map(|p| p.0.as_str()).collect();
    for n in [
        "word/header1.xml",
        "word/header3.xml",
        "word/footer1.xml",
        "word/footer3.xml",
    ] {
        assert!(names.contains(&n), "{n}: {names:?}");
    }
    let doc = part(&c, "word/document.xml");
    // A title page, with odd and even pages' own headers.
    assert!(doc.contains("<w:titlePg/>"));
    assert!(doc.contains(r#"<w:headerReference w:type="even" r:id="rIdHeaderEven"/>"#));
    assert!(part(&c, "word/settings.xml").contains("<w:evenAndOddHeaders/>"));
    assert!(part(&c, "word/header3.xml").contains("Synthetic report, even page"));
    // The odd pages' header moves between page styles and is found on
    // odd pages only, so it must keep one height to count: it stays text.
    assert!(!part(&c, "word/header1.xml").contains("Synthetic"));
    // "Page N of M" as fields, out of the body.
    let footer = part(&c, "word/footer1.xml");
    assert!(footer.contains(r#"w:instr=" PAGE ""#) && footer.contains(r#"w:instr=" NUMPAGES ""#));
    let text: String = paragraphs(&doc).iter().map(|p| p.1.clone()).collect();
    assert!(!text.contains("Page 2 of 5") && !text.contains("even page"));
    // Web and mail links; the contents' links within the document are text.
    let rels = part(&c, "word/_rels/document.xml.rels");
    assert!(rels.contains(r#"Target="https://example.com/" TargetMode="External""#));
    assert!(rels.contains(r#"Target="mailto:someone@example.com" TargetMode="External""#));
    assert_eq!(doc.matches("<w:hyperlink ").count(), 2);
    assert!(part(&c, "[Content_Types].xml").contains("header+xml"));
}

#[test]
fn carries_pictures() {
    let c = convert(fixture("pictures.pdf")).unwrap();
    let media: Vec<&str> = c
        .parts
        .iter()
        .map(|p| p.0.as_str())
        .filter(|n| n.starts_with("word/media/"))
        .collect();
    assert_eq!(media.len(), 4, "{media:?}");
    let doc = part(&c, "word/document.xml");
    // One picture is shown twice; the one behind the text is left out.
    assert_eq!(doc.matches("<w:drawing>").count(), 5);
    assert_eq!(
        (c.report.skewed, c.report.unreadable, c.report.over_budget),
        (0, 0, 0)
    );
    // The soft mask became the PNG's alpha.
    let png = c
        .parts
        .iter()
        .filter(|p| p.0.starts_with("word/media/"))
        .filter(|p| p.1.get(25) == Some(&6))
        .count();
    assert_eq!(png, 1);
    assert!(part(&c, "[Content_Types].xml").contains(r#"Extension="png""#));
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
    ); // The quick check gives the same answers.
    assert_eq!(
        check(fixture("encrypted-user.pdf")),
        Err(Error::PasswordRequired)
    );
    assert_eq!(check(b"not a pdf".to_vec()), Err(Error::InvalidPdf));
    assert_eq!(check(fixture("text-2p.pdf")), Ok(()));
}

/// A PDF of objects `bodies` (numbered from 1, the catalog first), with a
/// cross-reference table.
fn pdf(bodies: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", bodies.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            bodies.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn stream(dict: &str, content: &str) -> String {
    format!(
        "<< {dict} /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    )
}

#[test]
fn stops_forms_drawn_over_and_over() {
    // Forms 5 to 12 each draw the next ten times; the last shows text:
    // 10⁸ strings from a file of a few kilobytes.
    let mut bodies = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /XObject << /X 5 0 R >> >> >>"
            .to_string(),
        stream("", "/X Do"),
    ];
    for n in 5..13 {
        let content = if n == 12 {
            "BT /F 12 Tf 72 700 Td (aaaa) Tj ET".to_string()
        } else {
            "/X Do ".repeat(10)
        };
        bodies.push(stream(
            &format!(
                "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /XObject << /X {} 0 R >> \
                 /Font << /F 13 0 R >> >>",
                n + 1
            ),
            &content,
        ));
    }
    bodies.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string());
    assert_eq!(convert(pdf(&bodies)).err(), Some(Error::TooLarge));
}

#[test]
fn writes_separation_text_black_and_drops_text_off_the_page() {
    let bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /CropBox [0 0 300 792] \
         /Contents 4 0 R /Resources << /Font << /F 5 0 R >> \
         /ColorSpace << /CS0 [/Separation /Black /DeviceCMYK 6 0 R] >> >> >>"
            .to_string(),
        stream(
            "",
            "BT /F 12 Tf /CS0 cs 1 scn 72 700 Td (Shown) Tj 400 0 Td (Cut off) Tj ET",
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 0 0 1] /N 1 >>".to_string(),
    ];
    let c = convert(pdf(&bodies)).unwrap();
    let doc = part(&c, "word/document.xml");
    let ps = paragraphs(&doc);
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].1, "Shown");
    assert!(!doc.contains("w:color"), "{doc}");
}

#[test]
fn crops_flips_and_masks_pictures() {
    // A 4-bit palette of 256 colours, drawn mirrored and half clipped
    // away; and a gray image whose colour key hides its first pixel.
    let palette = "00".repeat(768);
    let bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /XObject << /A 5 0 R /B 6 0 R >> >> >>"
            .to_string(),
        stream(
            "",
            "q 0 0 150 792 re W n -100 0 0 50 200 600 cm /A Do Q \
             q 100 0 0 50 300 600 cm /B Do Q",
        ),
        stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width 2 /Height 1 /BitsPerComponent 4 \
                 /ColorSpace [/Indexed /DeviceRGB 255 <{palette}>] /Filter /ASCIIHexDecode"
            ),
            "01>",
        ),
        stream(
            "/Type /XObject /Subtype /Image /Width 2 /Height 1 /BitsPerComponent 8 \
             /ColorSpace /DeviceGray /Mask [0 0] /Filter /ASCIIHexDecode",
            "00FF>",
        ),
    ];
    let c = convert(pdf(&bodies)).unwrap();
    assert_eq!(
        (c.report.skewed, c.report.unreadable, c.report.over_budget),
        (0, 0, 0)
    );
    let doc = part(&c, "word/document.xml");
    assert!(doc.contains(r#"<a:srcRect l="50000"/>"#), "{doc}");
    assert!(doc.contains(r#"<a:xfrm flipH="1">"#), "{doc}");
    let media: Vec<&Vec<u8>> = c
        .parts
        .iter()
        .filter(|p| p.0.starts_with("word/media/"))
        .map(|p| &p.1)
        .collect();
    assert_eq!(media.len(), 2);
    // The palette is cut to the 16 colours 4 bits name.
    let plte = media[0].windows(4).position(|w| w == b"PLTE").unwrap();
    assert_eq!(media[0][plte - 1], 48);
    // Gray with alpha (colour type 4).
    assert_eq!(media[1][25], 4);
}

#[test]
fn writes_a_drawn_table_before_a_page_of_another_size() {
    // A two-by-two grid, dashed, its top row shaded in a spot colour, then
    // a landscape page.
    let grid = "/CS0 cs 1 scn 72 680 100 20 re 172 680 100 20 re f \
                0 G 0.5 w [2 2] 0 d \
                72 700 m 272 700 l 72 680 m 272 680 l 72 660 m 272 660 l \
                72 700 m 72 660 l 172 700 m 172 660 l 272 700 m 272 660 l S \
                BT /F 10 Tf 76 686 Td (A) Tj 100 0 Td (B) Tj -100 -20 Td (C) Tj 100 0 Td (D) Tj ET";
    let bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R 7 0 R] /Count 2 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F 5 0 R >> \
         /ColorSpace << /CS0 [/Separation /Spot /DeviceCMYK 6 0 R] >> >> >>"
            .to_string(),
        stream("", grid),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 0 0 1] /N 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 792 612] /Contents 8 0 R \
         /Resources << /Font << /F 5 0 R >> >> >>"
            .to_string(),
        stream("", "BT /F 10 Tf 72 500 Td (Wide) Tj ET"),
    ];
    let c = convert(pdf(&bodies)).unwrap();
    let doc = part(&c, "word/document.xml");
    assert_eq!(doc.matches("<w:tbl>").count(), 1, "{doc}");
    // The spot colour can't be read: no shading, rather than black.
    assert!(!doc.contains("<w:shd"), "{doc}");
    assert!(doc.contains(r#"<w:top w:val="dashed" w:sz="4""#), "{doc}");
    // The section ends in the paragraph after the table, its run
    // properties first.
    assert!(
        doc.contains(r#"</w:tbl><w:p><w:pPr><w:spacing w:line="20" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/></w:rPr><w:sectPr>"#),
        "{doc}"
    );
}

#[test]
fn writes_the_document_a_piece_at_a_time() {
    for name in ["article.pdf", "tables.pdf", "headers.pdf", "pictures.pdf"] {
        let whole = convert(fixture(name)).unwrap();
        let mut conversion = start(fixture(name)).unwrap();
        // Pieces of whole blocks, each as soon as it passes 1 byte.
        let mut pieces = Vec::new();
        loop {
            let piece = conversion.document(1);
            if piece.is_empty() {
                break;
            }
            pieces.push(piece);
        }
        assert!(pieces.len() > 2, "{name}: {} pieces", pieces.len());
        assert_eq!(
            String::from_utf8(pieces.concat()).unwrap(),
            part(&whole, "word/document.xml"),
            "{name}"
        );
        // Every other part as the whole conversion writes it, pictures included.
        let parts = conversion.parts();
        let expected: Vec<_> = whole
            .parts
            .iter()
            .filter(|p| p.0 != "word/document.xml")
            .collect();
        assert_eq!(parts.iter().collect::<Vec<_>>(), expected, "{name}");
        // Pieces of no size still move on, a block at a time.
        let mut zero = start(fixture(name)).unwrap();
        let none = std::iter::from_fn(|| Some(zero.document(0)).filter(|p| !p.is_empty()))
            .flatten()
            .collect::<Vec<u8>>();
        assert_eq!(
            String::from_utf8(none).unwrap(),
            part(&whole, "word/document.xml")
        );
        // Asked for before the document is read out: it is written first.
        let early = start(fixture(name)).unwrap().parts();
        assert_eq!(early.iter().collect::<Vec<_>>(), expected, "{name}");
    }
}
