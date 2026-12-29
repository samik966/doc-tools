#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::zip::tests::zip;
use std::path::PathBuf;
use typeset::model::{
    collect_paragraphs, Align, Block, Border, Cell, Field, FieldKind, Inline, LineSpacing, Link,
    NumberFormat, Paragraph, RowHeight, SectionStart, TabAlign, Table, VAlign,
};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

const STYLES: &str = r#"<w:docDefaults>
  <w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr></w:rPrDefault>
  <w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault>
</w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="240" w:after="0"/></w:pPr>
  <w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:sz w:val="32"/><w:color w:val="2F5496"/></w:rPr></w:style>"#;

const THEME: &str = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Office">
<a:majorFont><a:latin typeface="Cambria"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;

const A4: &str = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#;

/// A .docx whose body is `body`, with Word's default styles and theme.
fn docx(body: &str) -> Vec<u8> {
    docx_with(body, "", None)
}

/// A .docx with extra styles and, if given, a numbering part.
fn docx_with(body: &str, styles: &str, numbering: Option<&str>) -> Vec<u8> {
    package(body, styles, numbering, "", &[])
}

/// A .docx with extra settings and extra parts of the main document,
/// each `(relationship id, type, part name, root element)`; an empty type
/// adds a file under `word/` that the main document doesn't refer to.
fn package(
    body: &str,
    styles: &str,
    numbering: Option<&str>,
    settings: &str,
    extra: &[(&str, &str, &str, &str)],
) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body>{body}</w:body></w:document>"#
    );
    let styles = format!("<w:styles {W}>{STYLES}{styles}</w:styles>");
    let numbering = numbering.map(|n| format!("<w:numbering {W}>{n}</w:numbering>"));
    let settings =
        format!(r#"<w:settings {W}><w:defaultTabStop w:val="720"/>{settings}</w:settings>"#);
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
      <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#;
    let extra_rels: String = extra
        .iter()
        .filter(|(_, kind, ..)| !kind.is_empty())
        .map(|(id, kind, name, _)| {
            format!(r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{name}"/>"#)
        })
        .collect();
    let doc_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
      <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
      <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="/word/settings.xml"/>
      <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/>
      <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>{extra_rels}</Relationships>"#
    );
    let roots: Vec<(String, String)> = extra
        .iter()
        .map(|(_, _, name, root)| (format!("word/{name}"), root.replace("{W}", W)))
        .collect();
    let core = r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Annual report</dc:title></cp:coreProperties>"#;
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", b"<Types/>"),
        ("_rels/.rels", rels.as_bytes()),
        ("word/document.xml", document.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/theme/theme1.xml", THEME.as_bytes()),
        ("word/settings.xml", settings.as_bytes()),
        ("docProps/core.xml", core.as_bytes()),
    ];
    if let Some(n) = &numbering {
        parts.push(("word/numbering.xml", n.as_bytes()));
    }
    for (name, root) in &roots {
        parts.push((name, root.as_bytes()));
    }
    zip(&parts)
}

fn paragraphs(document: &Document) -> Vec<&Paragraph> {
    let mut out = Vec::new();
    for section in &document.sections {
        collect_paragraphs(&section.blocks, &mut out);
    }
    out
}

/// Text of a paragraph's runs, with `\t` and `\n` for tabs and breaks.
fn text(p: &Paragraph) -> String {
    p.inlines
        .iter()
        .map(|i| match i {
            Inline::Text(t, _) | Inline::Note(_, t, _) => t.as_str(),
            Inline::Tab(_) => "\t",
            Inline::LineBreak | Inline::PageBreak => "\n",
            Inline::Field(..) => "#",
            Inline::Picture(..) | Inline::Float(..) => "*",
        })
        .collect()
}

#[test]
fn resolves_paragraphs_styles_and_page_setup() {
    let (doc, report) = read(&docx(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Summary</w:t></w:r></w:p>
        <w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t xml:space="preserve">Plain </w:t></w:r><w:r><w:rPr><w:b/><w:i/></w:rPr><w:t>bold italic</w:t></w:r></w:p>{A4}"#
    )))
    .unwrap();
    assert_eq!(doc.title.as_deref(), Some("Annual report"));
    assert_eq!(doc.sections.len(), 1);
    let page = doc.sections[0].page;
    assert_eq!(
        (page.width, page.height, page.left, page.tab_stop),
        (595.3, 841.9, 72.0, 36.0)
    );
    let ps = paragraphs(&doc);
    assert_eq!(ps[0].style.space_before, 12.0);
    let Inline::Text(_, heading) = &ps[0].inlines[0] else {
        panic!()
    };
    assert_eq!(
        (heading.face.family, heading.size, heading.color),
        (Family::Caladea, 16.0, [0x2F, 0x54, 0x96])
    );
    assert_eq!(ps[1].style.align, Align::Justify);
    assert_eq!(ps[1].style.line, LineSpacing::Multiple(259.0 / 240.0));
    let Inline::Text(_, bold) = &ps[1].inlines[1] else {
        panic!()
    };
    assert_eq!(
        (
            bold.face.family,
            bold.face.bold,
            bold.face.italic,
            bold.size
        ),
        (Family::Carlito, true, true, 11.0)
    );
    assert_eq!(text(ps[1]), "Plain bold italic");
    assert!(report.substitutions.is_empty());
}

#[test]
fn shows_field_results_and_accepted_revisions_only() {
    let (doc, _) = read(&docx(
        r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGEREF _Toc1 \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>
        <w:r><w:t>3</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
        <w:ins w:id="1"><w:r><w:t xml:space="preserve"> added</w:t></w:r></w:ins><w:del w:id="2"><w:r><w:delText> removed</w:delText></w:r></w:del>
        <w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r><w:fldSimple w:instr="TIME"><w:r><w:t xml:space="preserve"> of 9</w:t></w:r></w:fldSimple></w:p>"#,
    ))
    .unwrap();
    assert_eq!(text(paragraphs(&doc)[0]), "Page 3 added of 9");
}

#[test]
fn keeps_a_field_result_that_spans_paragraphs() {
    let (doc, _) = read(&docx(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>TOC \o "1-3"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Intro</w:t></w:r><w:r><w:tab/><w:t>1</w:t></w:r></w:p>
        <w:p><w:r><w:t>Method</w:t></w:r><w:r><w:tab/><w:t>2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
        <w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
    ))
    .unwrap();
    let texts: Vec<String> = paragraphs(&doc).into_iter().map(text).collect();
    assert_eq!(texts, ["Intro\t1", "Method\t2", "After"]);
}

#[test]
fn reads_rows_and_cells_inside_content_controls() {
    let (doc, _) = read(&docx(
        r#"<w:tbl><w:sdt><w:sdtContent><w:tr><w:tc><w:p><w:r><w:t>Row</w:t></w:r></w:p></w:tc>
        <w:sdt><w:sdtContent><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:sdtContent></w:sdt></w:tr></w:sdtContent></w:sdt>
        <w:customXml><w:tr><w:tc><w:p><w:r><w:t>Custom</w:t></w:r></w:p></w:tc></w:tr></w:customXml></w:tbl>"#,
    ))
    .unwrap();
    let texts: Vec<String> = paragraphs(&doc).into_iter().map(text).collect();
    assert_eq!(texts, ["Row", "Cell", "Custom"]);
}

#[test]
fn closes_a_field_that_ends_in_deleted_text() {
    let (doc, _) = read(&docx(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>REF a</w:instrText></w:r>
        <w:del w:id="1"><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:delText>old</w:delText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:del></w:p>
        <w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
    ))
    .unwrap();
    let texts: Vec<String> = paragraphs(&doc).into_iter().map(text).collect();
    assert_eq!(texts, ["", "After"]);
}

#[test]
fn adds_no_empty_section_after_a_final_section_break() {
    let (doc, _) = read(&docx(&format!(
        r#"<w:p><w:r><w:t>Only</w:t></w:r></w:p><w:p><w:pPr>{A4}</w:pPr></w:p>{A4}"#
    )))
    .unwrap();
    assert_eq!(doc.sections.len(), 1);
}

#[test]
fn applies_caps_breaks_and_symbols() {
    let (doc, _) = read(&docx(
        r#"<w:p><w:r><w:rPr><w:caps/></w:rPr><w:t>loud</w:t></w:r><w:r><w:br/><w:t>x</w:t><w:br w:type="page"/><w:noBreakHyphen/><w:sym w:font="Symbol" w:char="F0B7"/></w:r>
        <w:r><w:rPr><w:smallCaps/></w:rPr><w:t>Small Caps</w:t></w:r></w:p>"#,
    ))
    .unwrap();
    let p = paragraphs(&doc)[0];
    assert_eq!(text(p), "LOUD\nx\n\u{2011}•SMALL CAPS");
    assert!(p.inlines.iter().any(|i| matches!(i, Inline::PageBreak)));
    // Small capitals: lowercase letters become smaller capitals.
    let small: Vec<(&str, f32)> = p
        .inlines
        .iter()
        .filter_map(|i| {
            if let Inline::Text(t, s) = i {
                Some((t.as_str(), s.size))
            } else {
                None
            }
        })
        .skip(4)
        .collect();
    assert_eq!(
        small,
        [("S", 11.0), ("MALL", 8.8), (" C", 11.0), ("APS", 8.8)]
    );
}

#[test]
fn splits_sections_and_reads_their_page_setup() {
    let landscape = r#"<w:sectPr><w:type w:val="nextPage"/><w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="-720" w:right="720" w:bottom="720" w:left="720" w:gutter="360"/></w:sectPr>"#;
    let (doc, _) = read(&docx(&format!(
        r#"<w:p><w:pPr>{A4}</w:pPr><w:r><w:t>Portrait</w:t></w:r></w:p><w:p><w:r><w:t>Landscape</w:t></w:r></w:p>{landscape}"#
    )))
    .unwrap();
    assert_eq!(doc.sections.len(), 2);
    let wide = doc.sections[1].page;
    assert_eq!(
        (wide.width, wide.height, wide.top, wide.left),
        (792.0, 612.0, 36.0, 54.0)
    );
    assert_eq!(doc.sections[1].start, SectionStart::NewPage);
}

#[test]
fn reports_what_it_leaves_out_or_substitutes() {
    let (doc, report) = read(&docx(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Aptos" w:hAnsi="Aptos"/></w:rPr><w:t>New default font</w:t></w:r>
        <w:r><w:drawing/></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>A1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B1</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><mc:AlternateContent><mc:Choice Requires="wps"><w:r><w:drawing/></w:r></mc:Choice><mc:Fallback><w:r><w:pict/></w:r></mc:Fallback></mc:AlternateContent></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>Item</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr><w:r><w:t>Not an item</w:t></w:r></w:p>
        <w:sectPr/>"#,
    ))
    .unwrap();
    let texts: Vec<String> = paragraphs(&doc).into_iter().map(text).collect();
    assert_eq!(texts[1..3], ["A1", "B1"]);
    assert_eq!(
        report.substitutions,
        [("Aptos".to_string(), Family::LiberationSans)]
    );
    assert_eq!((report.pictures, report.footnotes), (2, 1));
    assert_eq!(report.number_formats, 0);
}

#[test]
fn rejects_what_is_not_a_docx() {
    assert_eq!(read(b"plain text").unwrap_err(), Error::NotDocx);
    assert_eq!(
        read(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0, 0, 0]).unwrap_err(),
        Error::Legacy
    );
    let empty = zip(&[("[Content_Types].xml", b"<Types/>")]);
    assert_eq!(
        read(&empty).unwrap_err(),
        Error::MissingPart("word/document.xml".into())
    );
    let broken = zip(&[("word/document.xml", b"<w:document")]);
    assert_eq!(read(&broken).unwrap_err().code(), "bad_docx");
}

#[test]
fn resolves_relationship_targets() {
    assert_eq!(
        resolve("word/document.xml", "styles.xml"),
        "word/styles.xml"
    );
    assert_eq!(
        resolve("word/document.xml", "../customXml/item1.xml"),
        "customXml/item1.xml"
    );
    assert_eq!(
        resolve("word/document.xml", "/word/theme/theme1.xml"),
        "word/theme/theme1.xml"
    );
    assert_eq!(resolve("", "word/document.xml"), "word/document.xml");
}

fn font_file(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../web/src/platform/fonts")
        .join(format!("{name}.woff"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Run a tool on a PDF; `None` locally when it's missing, a failure in CI.
fn tool(name: &str, args: &[&str], pdf: &[u8]) -> Option<String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // Unique per call: parallel tests must never share a file.
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("docx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{}.pdf", COUNTER.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&file, pdf).unwrap();
    let mut command = std::process::Command::new(name);
    command.args(args).arg(&file);
    if name == "pdftotext" {
        command.arg("-");
    }
    match command.output() {
        Ok(out) => {
            assert!(
                out.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        Err(_) if std::env::var_os("CI").is_none() => None,
        Err(e) => panic!("{name} is required in CI: {e}"),
    }
}

/// The font files a document needs, and the document rendered with them.
fn convert(data: &[u8]) -> (Vec<String>, typeset::Rendered, Report) {
    let (document, report) = read(data).unwrap();
    let names: Vec<String> = typeset::fonts_needed(&document)
        .into_iter()
        .map(|(f, e)| f.file_name(e))
        .collect();
    let files: Vec<Vec<u8>> = names.iter().map(|n| font_file(n)).collect();
    let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let rendered = typeset::render(&document, &refs).unwrap();
    (names, rendered, report)
}

#[test]
fn converts_to_a_pdf_with_real_text() {
    let data = docx(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Résumé</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">Born in Zürich; speaks Ελληνικά. </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r></w:p>{A4}"#
    ));
    let (names, out, report) = convert(&data);
    assert_eq!(
        names,
        ["carlito-regular-ext", "carlito-bold", "caladea-regular"]
    );
    assert_eq!((out.pages, out.missing_glyphs), (1, 0));
    assert_eq!(report, Report::default());
    tool("qpdf", &["--check"], &out.pdf);
    if let Some(text) = tool("pdftotext", &[], &out.pdf) {
        assert!(
            text.contains("Résumé") && text.contains("Born in Zürich; speaks Ελληνικά. Bold"),
            "{text}"
        );
    }
}

/// A document as LibreOffice writes it. LibreOffice renders it in 4 pages
/// too, though it breaks elsewhere: for its own files it keeps its native
/// spacing rules (the larger of space after and before, and the extra of
/// multiple line spacing below the line), where Word adds both spacings and
/// puts the extra above.
#[test]
fn lays_out_a_libreoffice_document() {
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/report.docx"
    ))
    .unwrap();
    let (_, out, report) = convert(&data);
    assert_eq!((out.pages, out.missing_glyphs), (4, 0));
    assert_eq!(report, Report::default());
    tool("qpdf", &["--check"], &out.pdf);
    if let Some(text) = tool("pdftotext", &[], &out.pdf) {
        assert!(
            text.contains("Quarterly fixture report") && text.contains("naïve, Ærø"),
            "{text}"
        );
    }
}

const NUMBERING: &str = r#"<w:abstractNum w:abstractNumId="1">
  <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>
  <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/><w:pPr><w:ind w:left="1440" w:hanging="360"/></w:pPr></w:lvl>
</w:abstractNum>
<w:abstractNum w:abstractNumId="2">
  <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#61623;"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol" w:hint="default"/></w:rPr></w:lvl>
</w:abstractNum>
<w:abstractNum w:abstractNumId="3">
  <w:lvl w:ilvl="0"><w:numFmt w:val="decimalEnclosedCircle"/><w:lvlText w:val="%1"/><w:suff w:val="space"/></w:lvl>
</w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
<w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
<w:abstractNum w:abstractNumId="4">
  <w:lvl w:ilvl="0"><w:numFmt w:val="chicago"/><w:lvlText w:val="%1"/><w:suff w:val="space"/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl>
  <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="%1"/><w:suff w:val="space"/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl>
  <w:lvl w:ilvl="2"><w:numFmt w:val="none"/><w:lvlText w:val="&#183;"/><w:suff w:val="space"/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl>
</w:abstractNum>
<w:num w:numId="3"><w:abstractNumId w:val="3"/></w:num>
<w:num w:numId="4"><w:abstractNumId w:val="4"/></w:num>"#;

fn item(num: u8, level: u8, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// In a symbol font only the level text's own characters are symbol codes:
/// the § of a Chicago number stays, in its own level and in a bullet level
/// that shows it, while a literal Symbol 0xB7 still becomes a bullet.
#[test]
fn keeps_number_characters_in_a_symbol_font() {
    let mut body = (0..4).map(|_| item(4, 0, "Note")).collect::<String>();
    body += &item(4, 1, "Sub");
    body += &item(4, 2, "Mark");
    let (doc, _) = read(&docx_with(&body, "", Some(NUMBERING))).unwrap();
    let texts: Vec<String> = paragraphs(&doc).iter().map(|p| text(p)).collect();
    assert_eq!(texts[3..], ["\u{A7} Note", "\u{A7} Sub", "\u{2022} Mark"]);
}

#[test]
fn numbers_list_items_with_their_level_indents() {
    let body = [
        item(1, 0, "First"),
        item(1, 0, "Second"),
        item(1, 1, "Sub"),
        item(1, 0, "Third"),
        item(2, 0, "Bullet"),
        item(3, 0, "Odd"),
    ]
    .concat();
    let (doc, report) = read(&docx_with(&body, "", Some(NUMBERING))).unwrap();
    let ps = paragraphs(&doc);
    let texts: Vec<String> = ps.iter().map(|p| text(p)).collect();
    assert_eq!(
        texts,
        [
            "1.\tFirst",
            "2.\tSecond",
            "a)\tSub",
            "3.\tThird",
            "\u{2022}\tBullet",
            "1 Odd"
        ]
    );
    assert_eq!(
        (ps[0].style.indent_left, ps[0].style.first_line),
        (36.0, -18.0)
    );
    assert_eq!(ps[2].style.indent_left, 72.0);
    // The Symbol bullet is drawn in the text's font, not a symbol font.
    let Inline::Text(_, bullet) = &ps[4].inlines[0] else {
        panic!()
    };
    assert_eq!(bullet.face.family, Family::Carlito);
    assert_eq!(report.number_formats, 1);
}

#[test]
fn reads_tab_stops_along_the_style_chain() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="TOC1"><w:basedOn w:val="Normal"/><w:pPr>
      <w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9350"/><w:tab w:val="left" w:pos="1440"/></w:tabs></w:pPr></w:style>"#;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="TOC1"/><w:tabs><w:tab w:val="clear" w:pos="1440"/><w:tab w:val="decimal" w:pos="4320"/></w:tabs></w:pPr>
      <w:r><w:t>Intro</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>3</w:t></w:r></w:p>"#;
    let (doc, _) = read(&docx_with(body, styles, None)).unwrap();
    let tabs = &paragraphs(&doc)[0].style.tabs;
    assert_eq!(
        tabs.iter()
            .map(|t| (t.pos, t.align, t.leader))
            .collect::<Vec<_>>(),
        [
            (216.0, TabAlign::Decimal, None),
            (467.5, TabAlign::Right, Some('.'))
        ]
    );
}

#[test]
fn reads_keep_rules() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="Kept"><w:basedOn w:val="Normal"/><w:pPr><w:keepNext/><w:keepLines/></w:pPr></w:style>"#;
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Kept"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Kept"/><w:keepNext w:val="0"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#;
    let (doc, _) = read(&docx_with(body, styles, None)).unwrap();
    let ps = paragraphs(&doc);
    assert_eq!(
        (ps[0].style.keep_next, ps[0].style.keep_lines),
        (true, true)
    );
    assert_eq!(
        (ps[1].style.keep_next, ps[1].style.keep_lines),
        (false, true)
    );
}

/// Lists, a contents page with dot leaders, and kept headings, as
/// LibreOffice writes them. LibreOffice renders it in 5 pages too; it
/// kerns, so a few lines wrap a word later.
#[test]
fn lays_out_lists_and_tab_leaders() {
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/lists.docx"
    ))
    .unwrap();
    let (_, out, report) = convert(&data);
    assert_eq!((out.pages, out.missing_glyphs), (5, 0));
    assert_eq!(report, Report::default());
    tool("qpdf", &["--check"], &out.pdf);
    if let Some(text) = tool("pdftotext", &["-layout"], &out.pdf) {
        let has = |needle: &str| text.contains(needle);
        assert!(
            has("synthetic heading......") && has("....24\n"),
            "dot leaders up to right-aligned numbers:\n{text}"
        );
        assert!(has("1. Each item") && has("a) Each item") && has("\u{2022} Each item"));
        assert!(
            has("supercalifragilistic-\n"),
            "a hyphen at a soft hyphen break"
        );
    }
}

#[test]
fn list_labels_follow_word_rules() {
    let numbering = r#"<w:abstractNum w:abstractNumId="1">
      <w:lvl w:ilvl="0"><w:numFmt w:val="none"/><w:lvlText w:val=""/></w:lvl>
      <w:lvl w:ilvl="1"><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="%1.%2"/><w:isLgl/></w:lvl>
    </w:abstractNum>
    <w:abstractNum w:abstractNumId="2">
      <w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl>
      <w:lvl w:ilvl="1"><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/><w:rPr><w:caps/></w:rPr></w:lvl>
      <w:lvl w:ilvl="2"><w:numFmt w:val="decimal"/><w:lvlText w:val="%3."/><w:rPr><w:vanish/></w:rPr></w:lvl>
    </w:abstractNum>
    <w:abstractNum w:abstractNumId="3">
      <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#61623;"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>
    </w:abstractNum>
    <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
    <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
    <w:num w:numId="3"><w:abstractNumId w:val="3"/></w:num>"#;
    let styles = r#"<w:style w:type="paragraph" w:styleId="ListBullet"><w:basedOn w:val="Normal"/>
      <w:pPr><w:numPr><w:numId w:val="3"/></w:numPr><w:ind w:left="360" w:hanging="360"/></w:pPr>
      <w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:style>"#;
    let body = [
        item(1, 1, "Legal"),
        item(1, 4, "Undefined level"),
        item(2, 0, "Digits"),
        item(2, 1, "Caps"),
        item(2, 2, "Hidden"),
        r#"<w:p><w:pPr><w:pStyle w:val="ListBullet"/></w:pPr><w:r><w:t>Styled</w:t></w:r></w:p>"#
            .to_string(),
    ]
    .concat();
    let (doc, _) = read(&docx_with(&body, styles, Some(numbering))).unwrap();
    let ps = paragraphs(&doc);
    let texts: Vec<String> = ps.iter().map(|p| text(p)).collect();
    assert_eq!(
        texts[..5],
        [
            ".1\tLegal",
            "Undefined level",
            "1.\tDigits",
            "A)\tCaps",
            "Hidden"
        ]
    );
    // The style's indent wins over the level's when the style names the list.
    assert_eq!(texts[5], "\u{2022}\tStyled");
    assert_eq!(ps[5].style.indent_left, 18.0);
}

fn header(id: &str, text: &str) -> String {
    format!(r#"<w:hdr {{W}}><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:hdr>"#).replace("{{W}}", id)
}

fn margin_text(blocks: &[Block]) -> String {
    let mut paragraphs = Vec::new();
    collect_paragraphs(blocks, &mut paragraphs);
    paragraphs
        .into_iter()
        .map(text)
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn reads_headers_and_footers_with_word_inheritance() {
    let default = header("{W}", "Default");
    let first = header("{W}", "First");
    let even = header("{W}", "Even");
    let footer = r#"<w:ftr {W}><w:p><w:r><w:t>Foot</w:t></w:r></w:p></w:ftr>"#;
    let body = r#"<w:p><w:pPr><w:sectPr>
          <w:headerReference w:type="default" r:id="rH1"/><w:headerReference w:type="first" r:id="rH2"/>
          <w:headerReference w:type="even" r:id="rH3"/><w:footerReference w:type="default" r:id="rF1"/>
          <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="360" w:footer="540"/><w:titlePg/>
        </w:sectPr></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
        <w:p><w:r><w:t>Two</w:t></w:r></w:p><w:sectPr><w:type w:val="oddPage"/></w:sectPr>"#;
    let file = package(
        body,
        "",
        None,
        "<w:evenAndOddHeaders/>",
        &[
            ("rH1", "header", "header1.xml", &default),
            ("rH2", "header", "header2.xml", &first),
            ("rH3", "header", "header3.xml", &even),
            ("rF1", "footer", "footer1.xml", footer),
        ],
    );
    let (doc, _) = read(&file).unwrap();
    let [one, two] = &doc.sections[..] else {
        panic!("two sections");
    };
    assert_eq!(margin_text(&one.headers.default), "Default");
    assert_eq!(margin_text(one.headers.first.as_deref().unwrap()), "First");
    assert_eq!(margin_text(one.headers.even.as_deref().unwrap()), "Even");
    assert_eq!(margin_text(&one.footers.default), "Foot");
    assert_eq!((one.page.header, one.page.footer), (18.0, 27.0));
    // The second section references nothing: it inherits, and has no title page.
    assert_eq!(margin_text(&two.headers.default), "Default");
    assert_eq!(two.headers.first, None);
    assert_eq!(margin_text(two.headers.even.as_deref().unwrap()), "Even");
    assert_eq!(margin_text(&two.footers.default), "Foot");
    assert_eq!(two.start, SectionStart::OddPage);
}

#[test]
fn reads_page_fields_and_numbering() {
    let (doc, _) = read(&docx(
        r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE \* roman </w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>iv</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
        <w:r><w:t xml:space="preserve"> of </w:t></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>9</w:t></w:r></w:fldSimple>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>DATE</w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>today</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
        <w:sectPr><w:pgNumType w:start="3" w:fmt="upperLetter"/><w:type w:val="continuous"/></w:sectPr>"#,
    ))
    .unwrap();
    let p = paragraphs(&doc)[0];
    assert_eq!(text(p), "Page # of #today");
    let fields: Vec<&Field> = p
        .inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Field(f, _) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(
        fields,
        [
            &Field {
                kind: FieldKind::Page,
                format: Some(NumberFormat::LowerRoman)
            },
            &Field {
                kind: FieldKind::Pages,
                format: None
            }
        ]
    );
    let section = &doc.sections[0];
    assert_eq!(section.numbering.start, Some(3));
    assert_eq!(section.numbering.format, NumberFormat::UpperLetter);
    assert_eq!(section.start, SectionStart::Continuous);
}

#[test]
fn reads_hyperlinks_bookmarks_and_outline_levels() {
    let (doc, _) = read(&docx(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:outlineLvl w:val="0"/></w:pPr><w:bookmarkStart w:id="0" w:name="_Toc1"/><w:bookmarkStart w:id="1" w:name="_GoBack"/><w:r><w:t>Intro</w:t></w:r></w:p>
        <w:p><w:hyperlink r:id="rId4"><w:r><w:t>site</w:t></w:r></w:hyperlink><w:r><w:t xml:space="preserve"> </w:t></w:r>
        <w:hyperlink w:anchor="_Toc1"><w:r><w:t>back</w:t></w:r></w:hyperlink>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> HYPERLINK "mailto:a@example.com" </w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>mail</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
        <w:r><w:t>plain</w:t></w:r></w:p>"#,
    ))
    .unwrap();
    assert_eq!(
        doc.links,
        [
            Link::Uri("https://example.com".to_string()),
            Link::Anchor("_Toc1".to_string()),
            Link::Uri("mailto:a@example.com".to_string())
        ]
    );
    let ps = paragraphs(&doc);
    assert_eq!(ps[0].outline, Some(0));
    assert_eq!(ps[0].anchors, ["_Toc1"]);
    assert_eq!(ps[1].outline, None);
    let links: Vec<(&str, Option<usize>)> = ps[1]
        .inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Text(t, s) => Some((t.as_str(), s.link)),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        [
            ("site", Some(0)),
            (" ", None),
            ("back", Some(1)),
            ("mail", Some(2)),
            ("plain", None)
        ]
    );
}

/// Headers and footers as LibreOffice writes them: a title page with its own
/// header and none in the footer, even and odd headers, `PAGE of NUMPAGES`
/// footers, a contents list linking to bookmarked headings, web and mail
/// links, and an appendix that starts on an odd page and restarts numbering
/// in roman. LibreOffice renders it in 5 pages with the same headers.
#[test]
fn lays_out_headers_footers_and_links() {
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/headers.docx"
    ))
    .unwrap();
    let (_, out, report) = convert(&data);
    assert_eq!((out.pages, out.missing_glyphs), (5, 0));
    assert_eq!(report, Report::default());
    tool("qpdf", &["--check"], &out.pdf);
    let pdf = String::from_utf8_lossy(&out.pdf);
    // Four contents entries, tab leader included, and two external links.
    assert_eq!(pdf.matches("/Subtype /Link").count(), 6);
    assert!(pdf.contains("/UseOutlines"));
    let Some(text) = tool("pdftotext", &["-layout"], &out.pdf) else {
        return;
    };
    let pages: Vec<&str> = text.split('\u{c}').collect();
    let header = |p: usize| pages[p].lines().next().unwrap_or("").trim();
    let footer = |p: usize| {
        pages[p]
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
    };
    assert_eq!(header(0), "Title page");
    assert!(!footer(0).starts_with("Page"), "{}", footer(0));
    assert_eq!(header(1), "Synthetic report, even page");
    assert_eq!(footer(1), "Page 2 of 5");
    assert_eq!(header(2), "Synthetic report");
    // The appendix inherits the header and numbers its pages i, ii, …
    assert_eq!(header(4), "Synthetic report");
    assert_eq!(footer(4), "Page i of 5");
}

/// The `Field`s and the text of the first paragraph of a body.
fn fields_and_text(body: &str) -> (Vec<Field>, String, Document) {
    let (doc, _) = read(&docx(body)).unwrap();
    let p = paragraphs(&doc)[0].clone();
    let fields = p
        .inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Field(f, _) => Some(*f),
            _ => None,
        })
        .collect();
    (fields, text(&p), doc)
}

#[test]
fn a_field_inside_another_fields_instructions_is_not_shown() {
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
    let separate = r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
    let end = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let (fields, text, _) = fields_and_text(&format!(
        r#"<w:p>{begin}<w:r><w:instrText xml:space="preserve"> IF </w:instrText></w:r>
        {begin}<w:r><w:instrText> PAGE </w:instrText></w:r>{separate}<w:r><w:t>1</w:t></w:r>{end}
        <w:fldSimple w:instr="NUMPAGES"><w:r><w:t>3</w:t></w:r></w:fldSimple>
        <w:r><w:instrText xml:space="preserve"> = 1 "first" "other" </w:instrText></w:r>{separate}<w:r><w:t>other</w:t></w:r>{end}</w:p>"#
    ));
    assert_eq!((fields, text.as_str()), (vec![], "other"));
}

#[test]
fn reads_hyperlink_switches_and_fragments() {
    let field = |instr: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/><w:t>x</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/><w:t>y</w:t></w:r>"#
        )
    };
    let (_, text, doc) = fields_and_text(&format!(
        r#"<w:p>{}{}<w:hyperlink r:id="rId4" w:anchor="part"><w:r><w:t>z</w:t></w:r></w:hyperlink></w:p>"#,
        field(r#" HYPERLINK \l "ch2" \o "Go to chapter two" "#),
        field(r#" HYPERLINK "https://example.com/a b" \l "frag" \t "_blank" "#),
    ));
    assert_eq!(text, "xyxyz");
    assert_eq!(
        doc.links,
        [
            Link::Anchor("ch2".into()),
            Link::Uri("https://example.com/a b#frag".into()),
            Link::Uri("https://example.com#part".into())
        ]
    );
    // A link ends with its field, even inside a run.
    let links: Vec<Option<usize>> = paragraphs(&doc)[0]
        .inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Text(_, s) => Some(s.link),
            _ => None,
        })
        .collect();
    assert_eq!(links, [Some(0), None, Some(1), None, Some(2)]);
}

#[test]
fn keeps_damaged_files_converting_and_bounds_page_numbers() {
    let file = package(
        r#"<w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rH1"/>
        <w:pgMar w:top="-2000" w:bottom="1440" w:left="1440" w:right="1440"/><w:pgNumType w:start="4294967295" w:fmt="upperLetter"/></w:sectPr>"#,
        "",
        None,
        "",
        &[("rH1", "header", "header1.xml", "<w:hdr {W}><w:p>")],
    );
    let (doc, _) = read(&file).unwrap();
    let section = &doc.sections[0];
    assert!(section.headers.default.is_empty());
    assert_eq!(section.numbering.start, Some(32767));
    assert!(section.page.top_fixed && !section.page.bottom_fixed);
    assert_eq!(section.page.top, 100.0);
}

#[test]
fn reads_hyperlinks_in_headers_through_their_own_relationships() {
    let header = r#"<w:hdr {W}><w:p><w:hyperlink r:id="rId1"><w:r><w:t>Home</w:t></w:r></w:hyperlink></w:p></w:hdr>"#;
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
      <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#;
    let file = package(
        r#"<w:p><w:hyperlink r:id="rId4"><w:r><w:t>Body</w:t></w:r></w:hyperlink></w:p><w:sectPr><w:headerReference w:type="default" r:id="rH1"/></w:sectPr>"#,
        "",
        None,
        "",
        &[
            ("rH1", "header", "header1.xml", header),
            ("", "", "_rels/header1.xml.rels", rels),
        ],
    );
    let (doc, _) = read(&file).unwrap();
    assert_eq!(
        doc.links,
        [
            Link::Uri("https://example.com".into()),
            Link::Uri("https://example.org/".into())
        ]
    );
    let Block::Paragraph(p) = &doc.sections[0].headers.default[0] else {
        panic!("a paragraph");
    };
    assert!(matches!(&p.inlines[0], Inline::Text(t, s) if t == "Home" && s.link == Some(1)));
}

/// A `w:drawing` of `image`, 2 by 1 inches, placed by `frame` (`inline`
/// or `anchor` with its attributes), with `inner` placement elements.
fn drawing(frame: &str, inner: &str, image: &str, crop: &str) -> String {
    let name = frame.split(' ').next().unwrap_or(frame);
    format!(
        r#"<w:r><w:drawing><wp:{frame}>{inner}<wp:extent cx="1828800" cy="914400"/><wp:docPr id="1" name="Picture"/>
        <a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
        <pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="{image}"/>{crop}<a:stretch/></pic:blipFill></pic:pic>
        </a:graphicData></a:graphic></wp:{name}></w:drawing></w:r>"#
    )
}

const WP: &str =
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#;

#[test]
fn reads_pictures_in_the_line_floating_and_wrapped() {
    use typeset::model::{
        HFrom, ImageData, Offset, Picture, Position, Sides, VFrom, Wrap, WrapSide,
    };
    let inline = drawing(
        "inline",
        "",
        "rIdImg",
        r#"<a:srcRect l="25000" b="10000"/>"#,
    )
    // Linked to rId4, https://example.com.
    .replace(
        r#"name="Picture"/>"#,
        r#"name="Picture"><a:hlinkClick xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" r:id="rId4"/></wp:docPr>"#,
    );
    let behind = drawing(
        r#"anchor behindDoc="1" distT="0" distB="0""#,
        r#"<wp:positionH relativeFrom="page"><wp:align>right</wp:align></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>127000</wp:posOffset></wp:positionV><wp:wrapNone/>"#,
        "rIdImg",
        "",
    );
    let wrapped = drawing(
        r#"anchor behindDoc="0" distT="63500" distB="0""#,
        r#"<wp:positionH relativeFrom="column"><wp:align>center</wp:align></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:wrapTopAndBottom/>"#,
        "rIdOther",
        "",
    );
    // Text beside it, on its left.
    let beside = drawing(
        r#"anchor behindDoc="0" distT="12700" distB="25400" distL="38100" distR="50800""#,
        r#"<wp:positionH relativeFrom="margin"><wp:posOffset>127000</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:wrapTight wrapText="left"><wp:wrapPolygon edited="0"/></wp:wrapTight>"#,
        "rIdOther",
        "",
    );
    // Above its paragraph, or by its line: a line of its own.
    let above = drawing(
        r#"anchor behindDoc="0""#,
        r#"<wp:positionH relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>-127000</wp:posOffset></wp:positionV><wp:wrapSquare wrapText="bothSides"/>"#,
        "rIdOther",
        "",
    );
    let by_line = above.replace(
        r#"relativeFrom="paragraph"><wp:posOffset>-127000"#,
        r#"relativeFrom="line"><wp:posOffset>0"#,
    );
    let chart = r#"<w:r><w:drawing><wp:inline><wp:extent cx="100" cy="100"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"/></a:graphic></wp:inline></w:drawing></w:r>"#;
    let vml = r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:96px;height:36pt"><v:imagedata r:id="rIdImg"/></v:shape></w:pict></w:r>"#;
    let body = format!(
        r#"<w:p {WP}><w:r><w:t>Text</w:t></w:r>{inline}{behind}</w:p><w:p {WP}><w:r><w:t>Beside</w:t></w:r>{wrapped}{chart}{vml}{beside}{above}{by_line}</w:p>"#
    );
    let file = package(
        &body,
        "",
        None,
        "",
        &[
            ("rIdImg", "image", "media/image1.jpeg", "JPEG"),
            ("rIdOther", "image", "media/image2.png", "PNG"),
        ],
    );
    let (doc, report) = read(&file).unwrap();
    assert_eq!(report.pictures, 1, "the chart");
    assert_eq!(
        doc.images,
        [
            ImageData::Encoded(b"JPEG".to_vec()),
            ImageData::Encoded(b"PNG".to_vec())
        ],
        "each image part once"
    );
    let ps = paragraphs(&doc);
    assert_eq!(
        ps.iter().map(|p| text(p)).collect::<Vec<_>>(),
        ["Text**", "*", "*", "*", "Beside**"]
    );
    let picture = |image, (width, height)| Picture {
        image,
        width,
        height,
        crop: Sides::default(),
    };
    let Inline::Picture(cropped, ref style) = ps[0].inlines[1] else {
        panic!("a picture in the line");
    };
    let link = style.link.map(|l| &doc.links[l]);
    assert_eq!(link, Some(&Link::Uri("https://example.com".into())));
    assert_eq!(
        cropped,
        Picture {
            crop: Sides {
                left: 0.25,
                bottom: 0.1,
                ..Sides::default()
            },
            ..picture(0, (144.0, 72.0))
        }
    );
    assert_eq!(
        ps[0].inlines[2],
        Inline::Float(
            picture(0, (144.0, 72.0)),
            Position {
                x: Offset::End,
                x_from: HFrom::Page,
                y: Offset::At(10.0),
                y_from: VFrom::Paragraph,
                behind: true,
                wrap: None,
            },
            None
        )
    );
    // Wrapped: a line of its own above its paragraph, as tall as the picture.
    assert_eq!(ps[1].style.line, LineSpacing::Exact(72.0));
    assert_eq!(
        (ps[1].style.space_before, ps[1].style.keep_next),
        (5.0, true)
    );
    assert!(matches!(
        ps[1].inlines[0],
        Inline::Float(p, Position { x: Offset::Center, x_from: HFrom::Margin, .. }, None) if p.image == 1
    ));
    assert!(ps[2..4]
        .iter()
        .all(|p| p.style.line == LineSpacing::Exact(72.0)));
    let ps = [ps[0], ps[1], ps[4]];
    assert!(matches!(ps[2].inlines[1], Inline::Picture(p, _) if p == picture(0, (72.0, 36.0))));
    assert_eq!(
        ps[2].inlines[2],
        Inline::Float(
            picture(1, (144.0, 72.0)),
            Position {
                x: Offset::At(10.0),
                x_from: HFrom::Margin,
                y: Offset::At(0.0),
                y_from: VFrom::Paragraph,
                behind: false,
                wrap: Some(Wrap {
                    side: WrapSide::Left,
                    dist: Sides {
                        top: 1.0,
                        right: 4.0,
                        bottom: 2.0,
                        left: 3.0
                    },
                }),
            },
            None
        )
    );
}

#[test]
fn places_pictures_by_margin_bands_simple_positions_and_fallbacks() {
    use typeset::model::{HFrom, Offset, Position, VFrom};
    let linked = drawing(
        r#"anchor behindDoc="0""#,
        r#"<wp:positionH relativeFrom="rightMargin"><wp:align>center</wp:align></wp:positionH><wp:positionV relativeFrom="bottomMargin"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:wrapNone/>"#,
        "rIdImg",
        "",
    )
    .replace(
        r#"name="Picture"/>"#,
        r#"name="Picture"><a:hlinkClick xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" r:id="rId4"/></wp:docPr>"#,
    );
    // Word 2010 writes relative positions with a fallback.
    let relative = drawing(
        r#"anchor behindDoc="1""#,
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="wp14"><wp:positionH relativeFrom="margin"><wp14:pctPosHOffset xmlns:wp14="http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing">10000</wp14:pctPosHOffset></wp:positionH></mc:Choice><mc:Fallback><wp:positionH relativeFrom="page"><wp:posOffset>254000</wp:posOffset></wp:positionH></mc:Fallback></mc:AlternateContent><wp:positionV relativeFrom="page"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:wrapNone/>"#,
        "rIdImg",
        "",
    );
    let simple = drawing(
        r#"anchor simplePos="1" behindDoc="1""#,
        r#"<wp:simplePos x="127000" y="254000"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:wrapNone/>"#,
        "rIdImg",
        r#"<a:srcRect l="25%"/>"#,
    );
    let wrapped = drawing(
        r#"anchor behindDoc="0""#,
        r#"<wp:positionH relativeFrom="column"><wp:align>left</wp:align></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:wrapTopAndBottom/>"#,
        "rIdImg",
        "",
    );
    let vml = r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:96;height:48"><v:imagedata r:id="rIdImg"/></v:shape></w:pict></w:r>"#;
    let body = format!(
        r#"<w:p {WP}>{linked}{relative}{simple}{vml}</w:p><w:p {WP}><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>Heading</w:t></w:r>{wrapped}</w:p>"#
    );
    let file = package(
        &body,
        "",
        None,
        "",
        &[("rIdImg", "image", "media/image1.jpeg", "JPEG")],
    );
    let (doc, report) = read(&file).unwrap();
    assert_eq!(report.pictures, 0);
    let ps = paragraphs(&doc);
    let floats: Vec<_> = ps[0]
        .inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Float(p, pos, link) => Some((p, *pos, link.map(|l| &doc.links[l]))),
            _ => None,
        })
        .collect();
    assert_eq!(
        floats[0].1,
        Position {
            x: Offset::Center,
            x_from: HFrom::RightMargin,
            y: Offset::At(0.0),
            y_from: VFrom::BottomMargin,
            behind: false,
            wrap: None,
        }
    );
    assert_eq!(floats[0].2, Some(&Link::Uri("https://example.com".into())));
    assert_eq!(
        (floats[1].1.x, floats[1].1.x_from),
        (Offset::At(20.0), HFrom::Page)
    );
    let corner = floats[2].1;
    assert_eq!(
        (corner.x, corner.x_from, corner.y, corner.y_from),
        (Offset::At(10.0), HFrom::Page, Offset::At(20.0), VFrom::Page)
    );
    assert_eq!(floats[2].0.crop.left, 0.25, "a Strict percentage");
    assert!(
        matches!(ps[0].inlines[3], Inline::Picture(p, _) if (p.width, p.height) == (72.0, 36.0))
    );
    // A page break before the paragraph comes before its wrapped picture.
    assert_eq!(text(ps[1]), "*");
    assert!(ps[1].style.page_break_before);
    assert!(!ps[2].style.page_break_before);
}

#[test]
fn reads_footnotes_and_endnotes_where_they_are_referred_to() {
    let note = |kind: &str, id: &str, text: &str| {
        format!(
            r#"<w:{kind} w:id="{id}"><w:p><w:r><w:{kind}Ref/></w:r><w:r><w:t xml:space="preserve"> {text}</w:t></w:r></w:p></w:{kind}>"#
        )
    };
    let footnotes = format!(
        r#"<w:footnotes {{W}}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>{}{}</w:footnotes>"#,
        note("footnote", "1", "A note."),
        note("footnote", "2", "Custom.")
    )
    // A note referring to itself is read once.
    .replace(
        "</w:footnotes>",
        r#"<w:footnote w:id="3"><w:p><w:r><w:t>Self</w:t></w:r><w:r><w:footnoteReference w:id="3"/></w:r></w:p></w:footnote></w:footnotes>"#,
    );
    let endnotes = format!(
        // The second starts with a table.
        r#"<w:endnotes {{W}}>{}<w:endnote w:id="2"><w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:endnote></w:endnotes>"#,
        note("endnote", "1", "The end.")
    );
    let body = r#"<w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:endnoteReference w:id="1"/></w:r><w:r><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>*</w:t></w:r><w:r><w:footnoteReference w:id="9"/></w:r><w:r><w:footnoteReference w:id="3"/></w:r><w:r><w:endnoteReference w:id="2"/></w:r></w:p><w:sectPr><w:footnotePr><w:numFmt w:val="upperLetter"/></w:footnotePr></w:sectPr>"#;
    let file = package(
        body,
        "",
        None,
        r#"<w:footnotePr><w:numFmt w:val="lowerLetter"/></w:footnotePr>"#,
        &[
            ("rIdF", "footnotes", "footnotes.xml", &footnotes),
            ("rIdE", "endnotes", "endnotes.xml", &endnotes),
        ],
    );
    let (doc, report) = read(&file).unwrap();
    assert_eq!(
        report.footnotes, 2,
        "the one without a note, the one in a note"
    );
    let ps = paragraphs(&doc);
    // The section's own numbering wins over the settings'.
    assert_eq!(text(ps[0]), "BodyAi*Bii");
    assert!(matches!(ps[0].inlines[1], Inline::Note(0, ref m, _) if m == "A"));
    assert!(matches!(ps[0].inlines[3], Inline::Note(1, ref m, _) if m.is_empty()));
    let Inline::Text(_, ref style) = ps[0].inlines[2] else {
        panic!("the endnote's mark");
    };
    assert_eq!(
        style.link.map(|l| &doc.links[l]),
        Some(&Link::Anchor("_Endnote0".into()))
    );
    let note_text = |blocks: &[Block]| match &blocks[0] {
        Block::Paragraph(p) => text(p),
        Block::Table(_) => String::new(),
    };
    assert_eq!(doc.footnotes.len(), 3);
    assert_eq!(note_text(&doc.footnotes[0]), "A A note.");
    assert_eq!(note_text(&doc.footnotes[1]), "* Custom.", "the custom mark");
    assert_eq!(note_text(&doc.footnotes[2]), "Self");
    assert_eq!(note_text(&doc.endnotes), "i The end.");
    let Block::Paragraph(end) = &doc.endnotes[0] else {
        panic!("a paragraph");
    };
    assert_eq!(end.anchors, ["_Endnote0"]);
    assert!(matches!(doc.endnotes[1], Block::Table(_)), "its mark kept");
}

/// The tables of the first section.
fn tables(doc: &Document) -> Vec<&Table> {
    doc.sections[0]
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Table(t) => Some(t),
            Block::Paragraph(_) => None,
        })
        .collect()
}

fn cell_text(cell: &Cell) -> String {
    let mut paragraphs = Vec::new();
    collect_paragraphs(&cell.blocks, &mut paragraphs);
    paragraphs
        .into_iter()
        .map(text)
        .collect::<Vec<_>>()
        .join("|")
}

fn tc(props: &str, text: &str) -> String {
    format!(r#"<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#)
}

const MODERN: &str = r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#;

#[test]
fn reads_the_grid_merges_and_row_properties() {
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblInd w:w="360" w:type="dxa"/><w:tblCellMar><w:left w:w="72" w:type="dxa"/></w:tblCellMar></w:tblPr>
        <w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/><w:gridCol w:w="1000"/></w:tblGrid>
        <w:tr><w:trPr><w:tblHeader/><w:trHeight w:val="400"/></w:trPr>{}{}</w:tr>
        <w:tr><w:trPr><w:cantSplit/><w:trHeight w:val="300" w:hRule="exact"/></w:trPr>{}{}{}</w:tr>
        <w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr>{}{}</w:tr>
        </w:tbl>"#,
        tc(
            r#"<w:gridSpan w:val="2"/><w:vAlign w:val="center"/>"#,
            "Wide"
        ),
        tc(
            r#"<w:vMerge w:val="restart"/><w:tcMar><w:top w:w="40" w:type="dxa"/></w:tcMar>"#,
            "Tall"
        ),
        tc("", "A"),
        tc("", "B"),
        tc("<w:vMerge/>", "hidden"),
        tc("", "C"),
        tc(r#"<w:tcW w:w="1000" w:type="dxa"/>"#, "D"),
    );
    let (doc, _) = read(&package(&body, "", None, MODERN, &[])).unwrap();
    let t = tables(&doc)[0];
    assert_eq!(t.columns, [100.0, 150.0, 50.0]);
    assert_eq!((t.indent, t.align), (18.0, Align::Left));
    let [head, split, skipped] = &t.rows[..] else {
        panic!("{:?}", t.rows)
    };
    assert_eq!(
        (head.header, head.height, head.cant_split),
        (true, RowHeight::AtLeast(20.0), false)
    );
    assert_eq!(
        (split.cant_split, split.height),
        (true, RowHeight::Exact(15.0))
    );
    assert_eq!(skipped.cells[0].column, 1);
    let wide = &head.cells[0];
    assert_eq!(
        (wide.span, wide.valign, cell_text(wide).as_str()),
        (2, VAlign::Center, "Wide")
    );
    // Table margins, with Word's default for the sides they leave out.
    assert_eq!(
        (wide.padding.left, wide.padding.right, wide.padding.top),
        (3.6, 5.4, 0.0)
    );
    let tall = &head.cells[1];
    // The merged cell covers both rows; the cell continuing it is gone.
    assert_eq!((tall.column, tall.rows, tall.padding.top), (2, 2, 2.0));
    assert_eq!(split.cells.len(), 2);
    assert_eq!(skipped.cells[1].column, 2);
    assert_eq!(cell_text(&skipped.cells[0]), "C");
}

#[test]
fn completes_a_missing_grid_and_places_legacy_tables() {
    let body = format!(
        r#"<w:tbl><w:tr>{}{}</w:tr></w:tbl><w:tbl><w:tblPr><w:jc w:val="center"/></w:tblPr><w:tr>{}</w:tr></w:tbl>"#,
        tc(r#"<w:tcW w:w="1440" w:type="dxa"/>"#, "A"),
        tc(r#"<w:tcW w:w="50" w:type="pct"/>"#, "B"),
        tc("", "C"),
    );
    // No compatibility mode: a document from before Word 2013.
    let (doc, _) = read(&docx(&body)).unwrap();
    let t = tables(&doc);
    assert_eq!(t[0].columns, [72.0, 72.0]);
    // The cell text, not the border, lines up with the margin.
    assert_eq!(t[0].indent, -5.4);
    assert_eq!((t[1].indent, t[1].align), (0.0, Align::Center));
}

/// A table style like Word's "Grid Table 4": a grid, a bold shaded header
/// row and banded rows.
const GRID_STYLE: &str = r#"
<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:tblPr><w:tblCellMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>
<w:style w:type="table" w:styleId="Grid"><w:basedOn w:val="TableNormal"/>
  <w:pPr><w:spacing w:before="100" w:after="0"/><w:jc w:val="center"/></w:pPr>
  <w:tblPr><w:tblStyleRowBandSize w:val="1"/><w:tblBorders>
    <w:top w:val="single" w:sz="4" w:color="666666"/><w:left w:val="single" w:sz="4" w:color="666666"/>
    <w:bottom w:val="single" w:sz="4" w:color="666666"/><w:right w:val="single" w:sz="4" w:color="666666"/>
    <w:insideH w:val="single" w:sz="4" w:color="666666"/><w:insideV w:val="single" w:sz="4" w:color="666666"/>
  </w:tblBorders></w:tblPr>
  <w:tblStylePr w:type="firstRow"><w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="4472C4"/></w:tcPr></w:tblStylePr>
  <w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="D9E2F3"/></w:tcPr></w:tblStylePr>
  <w:tblStylePr w:type="lastRow"><w:tcPr><w:tcBorders><w:top w:val="double" w:sz="12" w:color="auto"/></w:tcBorders></w:tcPr></w:tblStylePr>
</w:style>"#;

#[test]
fn applies_table_styles_with_their_conditional_parts() {
    let row = |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", tc("", a), tc("", b));
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/><w:tblLook w:val="0420"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{}{}{}
        <w:tr>{}<w:tc><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>H</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>"#,
        row("Name", "Value"),
        row("a", "1"),
        row("b", "2"),
        tc(
            r#"<w:tcBorders><w:left w:val="nil"/></w:tcBorders><w:shd w:val="clear" w:fill="FFFF00"/>"#,
            "c"
        ),
    );
    let (doc, _) = read(&package(&body, GRID_STYLE, None, MODERN, &[])).unwrap();
    let t = tables(&doc)[0];
    let shading: Vec<Option<[u8; 3]>> = t.rows.iter().map(|r| r.cells[1].shading).collect();
    // The header row, then bands from the row after it; a cell's own
    // shading wins over the style's.
    assert_eq!(
        shading,
        [
            Some([0x44, 0x72, 0xC4]),
            Some([0xD9, 0xE2, 0xF3]),
            None,
            Some([0xD9, 0xE2, 0xF3])
        ]
    );
    assert_eq!(t.rows[3].cells[0].shading, Some([0xFF, 0xFF, 0]));
    let grid = Some(Border {
        width: 0.5,
        color: [0x66, 0x66, 0x66],
    });
    let first = &t.rows[0].cells[0];
    assert_eq!(
        (first.borders.top, first.borders.left, first.borders.bottom),
        (grid, grid, grid)
    );
    assert_eq!(first.padding.left, 5.4);
    // A cell's own borders over the table's: none on the left.
    let own = &t.rows[3].cells[0];
    assert_eq!((own.borders.left, own.borders.right), (None, grid));
    // `tblLook` 0420 turns the first row on, the last row off.
    assert_eq!(own.borders.top, grid);
    // Header text: bold and white from the style.
    let Block::Paragraph(p) = &first.blocks[0] else {
        panic!("a paragraph")
    };
    let Inline::Text(_, style) = &p.inlines[0] else {
        panic!("text")
    };
    assert!(style.face.bold && style.color == [0xFF, 0xFF, 0xFF]);
    // Table style paragraph properties override Normal, but not another style.
    assert_eq!((p.style.align, p.style.space_before), (Align::Center, 5.0));
    let Block::Paragraph(h) = &t.rows[3].cells[1].blocks[0] else {
        panic!("a paragraph")
    };
    assert_eq!((h.style.align, h.style.space_before), (Align::Center, 12.0));
}

#[test]
fn ends_no_section_inside_a_table() {
    let body = format!(
        r#"<w:tbl><w:tr><w:tc><w:p><w:pPr>{A4}</w:pPr><w:r><w:t>In</w:t></w:r></w:p>
        <w:tbl><w:tr>{}</w:tr></w:tbl></w:tc></w:tr></w:tbl><w:p/>"#,
        tc("", "Nested")
    );
    let (doc, _) = read(&docx(&body)).unwrap();
    assert_eq!(doc.sections.len(), 1);
    let outer = tables(&doc)[0];
    let cell = &outer.rows[0].cells[0];
    assert_eq!(cell_text(cell), "In|Nested");
    assert!(matches!(cell.blocks[1], Block::Table(_)));
}

#[test]
fn lays_out_a_table_across_pages() {
    let rows: String = (0..60)
        .map(|i| {
            format!(
                "<w:tr>{}{}</w:tr>",
                tc("", &format!("Item {i}")),
                tc("", "Value")
            )
        })
        .collect();
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Grid"/><w:tblLook w:val="04A0"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>
        <w:tr><w:trPr><w:tblHeader/></w:trPr>{}{}</w:tr>{rows}</w:tbl><w:p/>{A4}"#,
        tc("", "Name"),
        tc("", "Amount"),
    );
    let (_, out, report) = convert(&package(&body, GRID_STYLE, None, MODERN, &[]));
    assert_eq!(out.pages, 2);
    assert_eq!(report, Report::default());
    tool("qpdf", &["--check"], &out.pdf);
    if let Some(text) = tool("pdftotext", &[], &out.pdf) {
        // The header row starts both pages.
        assert_eq!(text.matches("Name").count(), 2, "{text}");
        assert!(text.contains("Item 59"));
    }
}

/// Tables as LibreOffice writes them (`tests/fixtures/generate.sh`, 11):
/// merged cells, a shaded header row, a fixed-height row, a nested table
/// and a long table under a repeated header. LibreOffice renders it in 3
/// pages, breaking the long table after the same rows.
#[test]
fn lays_out_libreoffice_tables() {
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/tables.docx"
    ))
    .unwrap();
    let (_, out, report) = convert(&data);
    assert_eq!((out.pages, out.missing_glyphs), (3, 0));
    assert_eq!(report, Report::default());
    tool("qpdf", &["--check"], &out.pdf);
    let Some(text) = tool("pdftotext", &[], &out.pdf) else {
        return;
    };
    let pages: Vec<&str> = text.split('\u{c}').collect();
    // The long table's header row starts each page it continues on.
    for (page, first) in [(1, "Item 21"), (2, "Item 57")] {
        assert!(
            pages[page].trim_start().starts_with("Item"),
            "{}",
            pages[page]
        );
        assert!(pages[page].contains(first) && pages[page].contains("Status"));
    }
    assert!(text.contains("Inner A") && text.contains("After the nested table"));
}

/// Pictures as LibreOffice writes them (`tests/fixtures/generate.sh`, 12),
/// each with a VML fallback: in the line (one cropped), wrapped, behind the
/// text at a fixed place, and in the header. The PNG with transparency
/// needs decoding first, so here it is left out.
#[test]
fn draws_libreoffice_pictures() {
    use typeset::model::{HFrom, ImageData, Offset, VFrom};
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/pictures.docx"
    ))
    .unwrap();
    let (doc, _) = read(&data).unwrap();
    let (_, out, report) = convert(&data);
    assert_eq!(report, Report::default());
    assert_eq!((out.pages, out.missing_images), (1, 1));
    assert_eq!(doc.images.len(), 5, "the cropped picture shares its file");
    // PNG colour type 6: RGB with alpha.
    let rgba = doc
        .images
        .iter()
        .filter(|i| matches!(i, ImageData::Encoded(d) if d.starts_with(b"\x89PNG") && d.get(25) == Some(&6)))
        .count();
    assert_eq!(rgba, 1);
    let all = paragraphs(&doc);
    let inlines: Vec<&Inline> = all.iter().flat_map(|p| &p.inlines).collect();
    let behind = inlines.iter().find_map(|i| match i {
        Inline::Float(p, pos, _) if pos.behind => Some((p, pos)),
        _ => None,
    });
    let (picture, position) = behind.expect("the picture behind the text");
    assert_eq!(
        (position.x_from, position.y_from),
        (HFrom::Page, VFrom::Page)
    );
    assert!(matches!(position.x, Offset::At(x) if (x - 396.85).abs() < 0.01));
    assert!((picture.height - 226.75).abs() < 0.1);
    let cropped = inlines
        .iter()
        .filter(|i| matches!(i, Inline::Picture(p, _) if p.crop.left > 0.0))
        .count();
    assert_eq!(cropped, 1);
    let wrapped = all
        .iter()
        .flat_map(|p| &p.inlines)
        .find_map(|i| match i {
            Inline::Float(p, pos, _) if pos.x == Offset::Center => Some((p, pos)),
            _ => None,
        })
        .expect("the picture text flows beside");
    assert!(wrapped.1.wrap.is_some() && (wrapped.0.height - 113.35).abs() < 0.1);
    tool("qpdf", &["--check"], &out.pdf);
}

#[test]
fn draws_automatic_text_white_on_dark_fills() {
    let body = format!(
        r#"<w:tbl><w:tr>{}{}{}</w:tr></w:tbl>"#,
        tc(r#"<w:shd w:val="clear" w:fill="1F3864"/>"#, "dark"),
        tc(r#"<w:shd w:val="clear" w:fill="D9E2F3"/>"#, "light"),
        r#"<w:tc><w:tcPr><w:shd w:val="clear" w:fill="000000"/></w:tcPr><w:p><w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t>red</w:t></w:r></w:p></w:tc>"#,
    );
    let (doc, _) = read(&docx(&body)).unwrap();
    let colors: Vec<[u8; 3]> = paragraphs(&doc)
        .iter()
        .map(|p| match &p.inlines[0] {
            Inline::Text(_, style) => style.color,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(colors, [[0xFF; 3], [0; 3], [0xFF, 0, 0]]);
}

#[test]
fn resolves_edges_and_style_parts_by_each_cells_place() {
    let style = r#"
<w:style w:type="table" w:styleId="Head"><w:tblPr><w:tblBorders>
    <w:right w:val="single" w:sz="12" w:color="0000FF"/><w:insideV w:val="nil"/>
  </w:tblBorders></w:tblPr>
  <w:tblStylePr w:type="firstRow"><w:tcPr><w:tcBorders>
    <w:left w:val="single" w:sz="8" w:color="00FF00"/><w:right w:val="single" w:sz="8" w:color="00FF00"/><w:insideV w:val="nil"/>
  </w:tcBorders></w:tcPr></w:tblStylePr>
  <w:tblStylePr w:type="lastCol"><w:tcPr><w:shd w:val="clear" w:fill="FF0000"/></w:tcPr></w:tblStylePr>
</w:style>"#;
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="Head"/><w:tblLook w:val="0120"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/></w:tblGrid>
        <w:tr>{}{}{}</w:tr>
        <w:tr>{}{}</w:tr>
        <w:tr>{}{}</w:tr>
        <w:tr>{}<w:tc><w:tcPr><w:tcBorders><w:left w:val="single" w:sz="24" w:color="FF0000"/></w:tcBorders><w:shd w:val="pct25" w:color="auto" w:fill="auto"/></w:tcPr><w:p/></w:tc></w:tr>
        </w:tbl>"#,
        tc("", "a"),
        tc("", "b"),
        tc("", "c"),
        tc("", "d"),
        tc(r#"<w:gridSpan w:val="2"/>"#, "e"),
        tc("", "f"),
        tc("", "g"),
        tc(
            r#"<w:gridSpan w:val="2"/><w:tcBorders><w:right w:val="single" w:sz="4" w:color="000000"/></w:tcBorders>"#,
            "h"
        ),
    );
    let (doc, _) = read(&package(&body, style, None, MODERN, &[])).unwrap();
    let t = tables(&doc)[0];
    let green = Some(Border {
        width: 1.0,
        color: [0, 0xFF, 0],
    });
    let blue = Some(Border {
        width: 1.5,
        color: [0, 0, 0xFF],
    });
    // The header row's part borders frame the row, with none between its cells.
    let head = &t.rows[0].cells;
    assert_eq!((head[0].borders.left, head[0].borders.right), (green, None));
    assert_eq!((head[1].borders.left, head[1].borders.right), (None, None));
    assert_eq!(head[2].borders.right, green);
    // A last cell spanning two columns is the last column, and has the
    // table's right edge; so does the last cell of a row that ends early.
    let e = &t.rows[1].cells[1];
    assert_eq!((e.shading, e.borders.right), (Some([0xFF, 0, 0]), blue));
    assert_eq!(t.rows[2].cells[1].borders.right, blue);
    // A shared edge is drawn once, with the stronger border on both sides.
    let [h, i] = &t.rows[3].cells[..] else {
        panic!()
    };
    let red = Some(Border {
        width: 3.0,
        color: [0xFF, 0, 0],
    });
    assert_eq!((h.borders.right, i.borders.left), (red, red));
    // A 25% pattern shows as its tint.
    assert_eq!(i.shading, Some([0xBF, 0xBF, 0xBF]));
}

#[test]
fn lays_out_libreoffice_notes() {
    let data = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/notes.docx"
    ))
    .unwrap();
    let (doc, _) = read(&data).unwrap();
    assert_eq!(doc.footnotes.len(), 7, "one in a table cell");
    assert_eq!(doc.endnotes.len(), 2);
    let (_, out, report) = convert(&data);
    assert_eq!(report, Report::default());
    // The long note continues on page 2, as in LibreOffice, and the
    // endnotes follow the text there.
    assert_eq!(out.pages, 2);
    tool("qpdf", &["--check"], &out.pdf);
}

#[test]
fn a_header_picture_text_would_flow_beside_gets_a_line_of_its_own() {
    let beside = drawing(
        r#"anchor behindDoc="0" distT="0" distB="0""#,
        r#"<wp:positionH relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>3810000</wp:posOffset></wp:positionV><wp:wrapSquare wrapText="bothSides"/>"#,
        "rIdLogo",
        "",
    );
    let header =
        format!(r#"<w:hdr {{W}} {WP}><w:p><w:r><w:t>Acme</w:t></w:r>{beside}</w:p></w:hdr>"#);
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdLogo" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/logo.png"/></Relationships>"#;
    let body = r#"<w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rH1"/></w:sectPr>"#;
    let file = package(
        body,
        "",
        None,
        "",
        &[
            ("rH1", "header", "header1.xml", &header),
            ("", "", "_rels/header1.xml.rels", rels),
            ("", "", "media/logo.png", "PNG"),
        ],
    );
    let (doc, _) = read(&file).unwrap();
    // Laid out in a set height: not stretched to the picture's offset.
    assert_eq!(margin_text(&doc.sections[0].headers.default), "*|Acme");
}

#[test]
fn text_flows_beside_a_picture_only_in_the_top_half_of_the_body() {
    let square = |offset: u32, height: u32| {
        drawing(
            r#"anchor behindDoc="0" distT="0" distB="0""#,
            &format!(
                r#"<wp:positionH relativeFrom="margin"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>{offset}</wp:posOffset></wp:positionV><wp:wrapSquare wrapText="bothSides"/>"#
            ),
            "rIdOther",
            "",
        )
        .replace(r#"cy="914400""#, &format!(r#"cy="{height}""#))
    };
    // 1 in tall at the top; 5 in tall; 1 in tall, 4 in down; in a cell.
    let (small, big, low) = (
        square(0, 914_400),
        square(0, 4_572_000),
        square(3_657_600, 914_400),
    );
    let body = format!(
        r#"<w:p {WP}><w:r><w:t>Small</w:t></w:r>{small}</w:p>
        <w:p {WP}><w:r><w:t>Big</w:t></w:r>{big}</w:p>
        <w:p {WP}><w:r><w:t>Low</w:t></w:r>{low}</w:p>
        <w:tbl><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:p {WP}><w:r><w:t>Cell</w:t></w:r>{small}</w:p></w:tc></w:tr></w:tbl>{A4}"#
    );
    let file = package(
        &body,
        "",
        None,
        "",
        &[("rIdOther", "image", "media/image2.png", "PNG")],
    );
    let (doc, _) = read(&file).unwrap();
    let floats = |p: &Paragraph| {
        p.inlines
            .iter()
            .filter(|i| matches!(i, Inline::Float(_, position, _) if position.wrap.is_some()))
            .count()
    };
    let ps = paragraphs(&doc);
    let beside: Vec<(String, usize)> = ps.iter().map(|p| (text(p), floats(p))).collect();
    assert_eq!(
        beside,
        [
            ("Small*".to_string(), 1),
            ("*".to_string(), 0),
            ("Big".to_string(), 0),
            ("*".to_string(), 0),
            ("Low".to_string(), 0),
            ("*".to_string(), 0),
            ("Cell".to_string(), 0),
        ]
    );
}
