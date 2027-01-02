use super::*;
use crate::test_util::{build, build_with_trailer, fixture, outline, qpdf_check, stream, words};

mod fuzz;

/// A 200 × 200 page drawing `content`, with font `/F1` (every character
/// 500 units wide, so 5 points at size 10) and `resources` added; extra
/// objects are numbered from 6.
fn page_with(content: &str, resources: &str, page: &str, extra: &[&str]) -> Vec<u8> {
    let widths = vec!["500"; 95].join(" ");
    let font = format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{widths}] >>"
    );
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> {resources} >> /Contents 4 0 R {page} >>"
    );
    let content = stream(content);
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page.as_str(),
        content.as_str(),
        font.as_str(),
    ];
    objects.extend_from_slice(extra);
    build(&objects)
}

fn page(content: &str) -> Vec<u8> {
    page_with(content, "", "", &[])
}

fn files(pdf: Vec<u8>) -> Files {
    Files::from_vecs(vec![pdf])
}

fn run(pdf: Vec<u8>, areas: &[Area]) -> Vec<u8> {
    let out = redact(&files(pdf), &plain(areas)).unwrap();
    qpdf_check(&out);
    out
}

fn plain(areas: &[Area]) -> Redaction<'_> {
    Redaction {
        areas,
        color: [0.0, 0.0, 0.0],
        terms: &[],
        clean: false,
        pictures: &[],
    }
}

/// An area on page 1, from the top-left of a 200-point page.
fn area(x: f32, y: f32, w: f32, h: f32) -> Area {
    Area {
        page: 0,
        rect: [x, y, w, h],
    }
}

fn texts(pdf: &[u8]) -> Option<Vec<String>> {
    Some(words(pdf, 1)?.into_iter().map(|w| w.0).collect())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// "Public Secret Public" at 10 points from (20, 100): "Secret" runs from
/// x 55 to 85, the baseline 100 points up.
const LINE: &str = "BT /F1 10 Tf 20 100 Td (Public Secret Public) Tj ET";
/// Over "Secret", in displayed space from the top.
const SECRET: [f32; 4] = [56.0, 90.0, 28.0, 12.0];

#[test]
fn removes_the_glyphs_under_an_area_and_keeps_the_rest_in_place() {
    let source = page(LINE);
    let out = run(
        source.clone(),
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    assert!(!contains(&out, b"Secret"));
    let Some(before) = words(&source, 1) else {
        return;
    };
    let after = words(&out, 1).unwrap();
    assert_eq!(texts(&out).unwrap(), ["Public", "Public"]);
    // The second word where it was.
    assert_eq!(after[1].1, before[2].1);
    assert_eq!(after[0].1, before[0].1);
}

#[test]
fn keeps_spacing_and_kerning_after_a_cut() {
    let source = page("BT /F1 10 Tf 2 Tc 3 Tw 20 100 Td [(Ab) -300 (cd ef) 120 (gh)] TJ ET");
    // Over "cd" only: x from 20 + 2 × 7 + 3 = 37 to 37 + 2 × 7 = 51.
    let out = run(source.clone(), &[area(37.5, 90.0, 12.0, 12.0)]);
    let (Some(before), Some(after)) = (words(&source, 1), words(&out, 1)) else {
        return;
    };
    // Every other word where it was.
    let kept: Vec<_> = before.into_iter().filter(|w| w.0 != "cd").collect();
    assert_eq!(after, kept);
}

#[test]
fn cuts_every_way_text_is_shown() {
    let content =
        "BT /F1 10 Tf 12 TL 20 150 Td (Secret) Tj (Secret) ' 1 2 (Secret) \" [(Secret)] TJ ET";
    let out = run(page(content), &[area(0.0, 0.0, 200.0, 199.0)]);
    let Some(words) = texts(&out) else {
        return;
    };
    assert!(words.is_empty(), "{words:?}");
    assert!(!contains(&out, b"Secret"));
}

#[test]
fn removes_text_drawn_in_a_form() {
    let form = stream(LINE);
    let form = format!("<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Length {}", &form[12..]);
    let out = run(
        page_with(
            "/Fm1 Do q 1 0 0 1 0 -50 cm /Fm1 Do Q",
            "/XObject << /Fm1 6 0 R >>",
            "",
            &[&form],
        ),
        // Over the first copy only.
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    let Some(words) = texts(&out) else {
        return;
    };
    // The second copy, 50 points lower, keeps its word.
    assert_eq!(words, ["Public", "Public", "Public", "Secret", "Public"]);
}

#[test]
fn removes_drawings_mostly_under_an_area_and_keeps_clips() {
    let content = "0 0 200 200 re f 60 60 10 10 re f 0 100 m 200 100 l S q 70 50 15 15 re W f 75 55 5 5 re f Q";
    let out = run(page(content), &[area(50.0, 120.0, 40.0, 40.0)]);
    // The small box goes; the page's background and the line across stay.
    assert!(!contains(&out, b"60 60 10 10 re"));
    assert!(contains(&out, b"0 0 200 200 re f"));
    assert!(contains(&out, b"0 100 m 200 100 l S"));
    // A clip that also fills stays a clip; what it painted goes.
    assert!(contains(&out, b"70 50 15 15 re W n"));
    assert!(!contains(&out, b"75 55 5 5 re"));
}

#[test]
fn asks_for_a_picture_of_a_page_with_a_picture_under_an_area() {
    let image = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\nA\nendstream";
    let pdf = page_with(
        "q 50 0 0 50 10 10 cm /Im1 Do Q",
        "/XObject << /Im1 6 0 R >>",
        "",
        &[image],
    );
    let f = files(pdf.clone());
    // Clear of it, the page is cut as usual.
    assert!(pages_to_flatten(&f, &[area(100.0, 10.0, 20.0, 20.0)])
        .unwrap()
        .is_empty());
    let over = [area(20.0, 150.0, 10.0, 10.0)];
    assert_eq!(pages_to_flatten(&f, &over).unwrap(), [0]);
    assert_eq!(redact(&f, &plain(&over)), Err(Error::BadRequest));
    let png = fixture("rgb.png");
    let pictures = [(0, Image::Encoded(&png))];
    let out = redact(
        &f,
        &Redaction {
            pictures: &pictures,
            ..plain(&over)
        },
    )
    .unwrap();
    qpdf_check(&out);
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let page = pages.first().unwrap();
    let x = &page.resources().x_objects;
    assert!(x.contains_key(PICTURE) && !x.contains_key(b"Im1"));
}

#[test]
fn asks_for_a_picture_only_where_unmeasured_text_meets_an_area() {
    // Helvetica without widths: where its glyphs fall isn't known.
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        &stream("BT /F1 10 Tf 20 100 Td (Secret) Tj 0 -50 Td (Other) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]);
    let f = files(pdf);
    // On the line, anywhere along it.
    assert_eq!(
        pages_to_flatten(&f, &[area(150.0, 92.0, 20.0, 6.0)]).unwrap(),
        [0]
    );
    // Between the lines.
    assert!(pages_to_flatten(&f, &[area(0.0, 115.0, 200.0, 10.0)])
        .unwrap()
        .is_empty());
}

#[test]
fn covers_an_area_with_nothing_under_it() {
    let out = run(page(LINE), &[area(10.0, 10.0, 20.0, 20.0)]);
    let doc = hayro_syntax::Pdf::new(out.clone()).unwrap();
    // The content as it was, with an overlay.
    assert!(texts(&out).is_none_or(|w| w == ["Public", "Secret", "Public"]));
    assert!(doc
        .pages()
        .first()
        .unwrap()
        .resources()
        .x_objects
        .contains_key(b"DtOverlay0"));
}

#[test]
fn leaves_a_page_an_area_covers_blank() {
    let link = "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /URI /URI (https://example.com) >> >>";
    let pdf = page_with(LINE, "", "/Annots [6 0 R]", &[link]);
    let out = run(pdf, &[area(0.0, 0.0, 200.0, 200.0)]);
    assert!(texts(&out).is_none_or(|w| w.is_empty()));
    assert!(!contains(&out, b"example.com"));
}

#[test]
fn removes_annotations_and_fields_over_an_area_and_those_mentioning_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [5 0 R 6 0 R 7 0 R 8 0 R] /Contents 4 0 R >>",
        &stream(""),
        // Over the area.
        "<< /Type /Annot /Subtype /Link /Rect [50 50 60 60] /A << /S /URI /URI (https://hidden.example) >> >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Jane Roe) /Rect [55 55 70 65] >>",
        // Elsewhere, but naming the term.
        "<< /Type /Annot /Subtype /Text /Rect [150 150 160 160] /Contents (About ROE) >>",
        // Elsewhere.
        "<< /Type /Annot /Subtype /Link /Rect [150 10 160 20] /A << /S /URI /URI (https://kept.example) >> >>",
    ]);
    let terms = ["roe"];
    let areas = [area(40.0, 130.0, 30.0, 30.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    for gone in [b"hidden.example".as_slice(), b"Jane Roe", b"About ROE"] {
        assert!(!contains(&out, gone), "{}", String::from_utf8_lossy(gone));
    }
    assert!(contains(&out, b"kept.example"));
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let annots = doc
        .pages()
        .first()
        .unwrap()
        .raw()
        .get::<Array<'_>>(b"Annots")
        .unwrap();
    assert_eq!(annots.raw_iter().count(), 1);
}

#[test]
fn removes_bookmarks_and_details_mentioning_a_term_and_links_up_the_rest() {
    let pdf = crate::test_util::build_with_trailer(
        &[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            &stream(""),
            "<< /Type /Outlines /First 6 0 R /Last 8 0 R /Count 3 >>",
            "<< /Title (One) /Parent 5 0 R /Next 7 0 R /Dest [3 0 R /Fit] >>",
            "<< /Title (Case of Roe) /Parent 5 0 R /Prev 6 0 R /Next 8 0 R /Dest [3 0 R /Fit] >>",
            "<< /Title (Three) /Parent 5 0 R /Prev 7 0 R /Dest [3 0 R /Fit] >>",
            "<< /Title (Roe v. Wade) /Author (Kept Author) >>",
        ],
        "/Info 9 0 R",
    );
    let terms = ["ROE"];
    let areas = [area(0.0, 0.0, 10.0, 10.0)];
    let out = redact(
        &files(pdf.clone()),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    let titles: Vec<String> = outline(&out).into_iter().map(|i| i.1).collect();
    assert_eq!(titles, ["One", "Three"]);
    assert!(!contains(&out, b"Roe") && contains(&out, b"Kept Author"));
    // Cleaning takes the details whole.
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    assert!(!contains(&out, b"Kept Author"));
    assert_eq!(outline(&out).len(), 3);
}

#[test]
fn drops_the_structure_tree_thumbnails_and_alternate_text() {
    let content = "/Span << /ActualText (Secret) /MCID 0 >> BDC BT /F1 10 Tf 20 100 Td (Public Secret Public) Tj ET EMC";
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R /MarkInfo << /Marked true >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R /Thumb 7 0 R /StructParents 0 >>",
        &stream(content),
        &format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /Widths [{}] >>",
            vec!["500"; 95].join(" ")
        ),
        "<< /Type /StructTreeRoot /K << /S /P /Alt (Secret) >> >>",
        "<< /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\nstream\nS\nendstream",
    ]);
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    assert!(!contains(&out, b"Secret"));
    assert!(!contains(&out, b"StructTreeRoot") && !contains(&out, b"Thumb"));
    assert!(contains(&out, b"/MCID 0"));
}

#[test]
fn finds_areas_on_turned_pages() {
    // Shown turned a quarter clockwise: the line runs down the page.
    let pdf = page_with(LINE, "", "/Rotate 90", &[]);
    // In displayed space, user (x, y) shows at (200 - y, x): "Secret" at
    // x 88 to 102, y 55 to 85.
    let out = run(pdf, &[area(88.0, 56.0, 14.0, 28.0)]);
    assert!(!contains(&out, b"Secret"));
    assert!(texts(&out).is_none_or(|w| w == ["Public", "Public"]));
}

#[test]
fn reads_real_documents() {
    for name in [
        "text-2p.pdf",
        "article.pdf",
        "form.pdf",
        "tables.pdf",
        "headers.pdf",
    ] {
        let f = files(fixture(name));
        let areas = [area(72.0, 72.0, 200.0, 100.0)];
        let flatten = pages_to_flatten(&f, &areas).unwrap();
        let png = fixture("rgb.png");
        let pictures: Vec<(usize, Image<'_>)> =
            flatten.iter().map(|&p| (p, Image::Encoded(&png))).collect();
        let out = redact(
            &f,
            &Redaction {
                pictures: &pictures,
                ..plain(&areas)
            },
        )
        .unwrap();
        qpdf_check(&out);
        assert_eq!(
            crate::test_util::page_count(&out),
            f.open(0).unwrap().pages().len(),
            "{name}"
        );
    }
}

#[test]
fn refuses_what_doesnt_fit() {
    let f = files(page(LINE));
    assert_eq!(
        pages_to_flatten(
            &f,
            &[Area {
                page: 1,
                rect: [0.0, 0.0, 1.0, 1.0]
            }]
        ),
        Err(Error::PageOutOfRange { page: 1, count: 1 })
    );
    assert_eq!(
        pages_to_flatten(&f, &[area(0.0, 0.0, 0.0, 5.0)]),
        Err(Error::BadRequest)
    );
    assert_eq!(
        pages_to_flatten(&f, &[area(f32::NAN, 0.0, 5.0, 5.0)]),
        Err(Error::BadRequest)
    );
    let png = fixture("rgb.png");
    let pictures = [(0, Image::Encoded(&png))];
    assert_eq!(
        redact(
            &f,
            &Redaction {
                pictures: &pictures,
                ..plain(&[])
            }
        ),
        Err(Error::BadRequest)
    );
    let areas = [area(0.0, 0.0, 5.0, 5.0)];
    assert_eq!(
        redact(
            &f,
            &Redaction {
                color: [2.0, 0.0, 0.0],
                ..plain(&areas)
            }
        ),
        Err(Error::BadRequest)
    );
    assert_eq!(
        pages_to_flatten(&Files::from_vecs(vec![]), &areas),
        Err(Error::NoInput)
    );
    let locked = files(fixture("encrypted-user.pdf"));
    assert!(matches!(
        pages_to_flatten(&locked, &areas),
        Err(Error::PasswordRequired { .. })
    ));
}

#[test]
fn asks_for_a_picture_of_forms_nested_too_deep_and_of_patterns() {
    // Forms inside forms, ten deep: followed only so far.
    let forms: Vec<String> = (6..16)
        .map(|n| {
            let draw = if n < 15 { format!("/Fm{} Do", n + 1) } else { "0 0 10 10 re f".into() };
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /XObject << /Fm{} {} 0 R >> >> /Length {} >>\nstream\n{draw}\nendstream",
                n + 1,
                n + 1,
                draw.len()
            )
        })
        .collect();
    let forms: Vec<&str> = forms.iter().map(String::as_str).collect();
    let over = [area(0.0, 188.0, 12.0, 12.0)];
    let pdf = page_with("/Fm6 Do", "/XObject << /Fm6 6 0 R >>", "", &forms);
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
    let pdf = page_with("/Fm13 Do", "/XObject << /Fm13 13 0 R >>", "", &forms);
    assert!(pages_to_flatten(&files(pdf.clone()), &over)
        .unwrap()
        .is_empty());
    // Rewritten copies stand in for the originals, which aren't kept.
    let out = run(pdf, &over);
    assert!(!contains(&out, b"0 0 10 10 re f"));
    assert!(!contains(&out, b"/Fm14 Do"));
    // A pattern fill could paint anything in its cells.
    let over = [area(0.0, 190.0, 5.0, 5.0)];
    let pdf = page("/Pattern cs /P1 scn 0 0 10 10 re f");
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
    let pdf = page("0 0 10 10 re f");
    assert!(pages_to_flatten(&files(pdf), &over).unwrap().is_empty());
}

#[test]
fn draws_the_boxes_from_the_default_state_after_unbalanced_content() {
    // A stray Q, an open q and a text object left open.
    let content = format!("Q 0.5 0 0 0.5 0 0 cm q {LINE}").replace(" ET", "");
    let out = run(page(&content), &[area(28.0, 146.0, 14.0, 4.0)]);
    let doc = hayro_syntax::Pdf::new(out.clone()).unwrap();
    let pages = doc.pages();
    let data = pages.first().unwrap().page_stream().unwrap().to_vec();
    let text = String::from_utf8_lossy(&data);
    // The stray Q goes: written, it would undo the scale after it.
    assert!(text.starts_with("q\n 0.5 0 0 0.5 0 0 cm"), "{text}");
    assert!(text.contains("ET\nQ\nQ\n"), "{text}");
    assert!(!contains(&out, b"Secret"));
}

#[test]
fn asks_for_a_picture_of_a_page_whose_content_doesnt_decode() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        "<< /Filter /FlateDecode /Length 12 >>\nstream\nnot deflated\nendstream",
    ]);
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn measures_text_in_a_form_with_the_state_it_is_drawn_in() {
    // The form sets no font: it shows text in the page's.
    let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Length 48 >>\nstream\nBT 20 100 Td (Public Secret Public) Tj ET      \nendstream";
    let pdf = page_with(
        "/F1 10 Tf /Fm1 Do",
        "/XObject << /Fm1 6 0 R >>",
        "",
        &[form],
    );
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    assert!(!contains(&out, b"Secret"));
    assert!(texts(&out).is_none_or(|w| w == ["Public", "Public"]));
}

#[test]
fn removes_only_the_field_a_widget_shows() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [6 0 R 7 0 R 9 0 R] /Contents 4 0 R >>",
        &stream(""),
        // form1 > name > two widgets, address > its widget; address lists
        // itself.
        "<< /T (form1) /Kids [10 0 R 8 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [50 50 70 60] >>",
        "<< /Type /Annot /Subtype /Widget /Parent 8 0 R /Rect [150 150 170 160] >>",
        "<< /FT /Tx /T (address) /V (Kept Street) /Parent 5 0 R /Kids [7 0 R 8 0 R 8 0 R] >>",
        // name's second widget: it shows the same value.
        "<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [150 10 170 20] >>",
        "<< /FT /Tx /T (name) /V (Jane Roe) /Parent 5 0 R /Kids [6 0 R 9 0 R] >>",
    ]);
    // Over address's widget: the field that lists itself is walked once.
    let out = run(pdf.clone(), &[area(145.0, 35.0, 30.0, 20.0)]);
    assert!(!contains(&out, b"Kept Street") && contains(&out, b"Jane Roe"));
    // address, kept, still lists itself, which qpdf reports: no check.
    let out = redact(&files(pdf), &plain(&[area(40.0, 130.0, 40.0, 30.0)])).unwrap();
    assert!(!contains(&out, b"Jane Roe"));
    assert!(contains(&out, b"Kept Street"));
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let annots = pages
        .first()
        .unwrap()
        .raw()
        .get::<Array<'_>>(b"Annots")
        .unwrap();
    assert_eq!(annots.raw_iter().count(), 1);
}

#[test]
fn drops_an_outline_it_cant_read_when_searching() {
    for second in ["/Next 6 0 R", "/Next 99 0 R"] {
        let looped = format!("<< /Title (Other) /Parent 5 0 R {second} >>");
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            &stream(""),
            "<< /Type /Outlines /First 6 0 R /Last 7 0 R /Count 2 >>",
            "<< /Title (Case of Roe) /Parent 5 0 R /Next 7 0 R >>",
            &looped,
        ]);
        let terms = ["roe"];
        let areas = [area(0.0, 0.0, 5.0, 5.0)];
        let out = redact(
            &files(pdf),
            &Redaction {
                terms: &terms,
                ..plain(&areas)
            },
        )
        .unwrap();
        qpdf_check(&out);
        assert!(!contains(&out, b"Roe"), "{second}");
    }
}

#[test]
fn drops_metadata_when_searching_and_attachments_and_scripts_when_cleaning() {
    let xmp = "<< /Type /Metadata /Subtype /XML /Length 31 >>\nstream\n<dc:title>Roe file</dc:title>\nendstream";
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Metadata 5 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [6 0 R 7 0 R] /Contents 4 0 R >>",
        &stream(""),
        xmp,
        "<< /Type /Annot /Subtype /FileAttachment /Rect [150 150 160 160] /FS << /Type /Filespec /F (data.csv) >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [150 10 160 20] /A << /S /JavaScript /JS (app.alert(1)) >> >>",
    ]);
    let terms = ["roe"];
    let areas = [area(0.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf.clone()),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    assert!(!contains(&out, b"Roe file"));
    assert!(contains(&out, b"data.csv") && contains(&out, b"app.alert"));
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"data.csv") && !contains(&out, b"app.alert"));
    // The link stays, without its script.
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let annots = pages
        .first()
        .unwrap()
        .raw()
        .get::<Array<'_>>(b"Annots")
        .unwrap();
    assert_eq!(annots.raw_iter().count(), 1);
}

#[test]
fn leaves_out_a_form_named_with_escapes() {
    let form = stream(LINE);
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Length {}",
        &form[12..]
    );
    let out = run(
        page_with("/Fm#31 Do", "/XObject << /Fm1 6 0 R >>", "", &[&form]),
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    assert!(!contains(&out, b"Secret"));
}

#[test]
fn reads_past_inline_images_as_viewers_do() {
    // Raw data, its end from its size, with no space before EI.
    let content =
        "BI /W 4 /H 1 /BPC 8 /CS /G ID xEIxEI BT /F1 10 Tf 20 100 Td (Public Secret Public) Tj ET";
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    let out = run(page(content), &over);
    assert!(!contains(&out, b"Secret"));
    // "EI" between spaces within it, where some viewers end the data.
    let content =
        "BI /W 4 /H 1 /BPC 8 /CS /G ID  EI EI BT /F1 10 Tf 20 100 Td (Public Secret Public) Tj ET";
    assert_eq!(pages_to_flatten(&files(page(content)), &over).unwrap(), [0]);
    // ASCIIHex, its end at ">".
    let content = "BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID 8 0 >EI BT /F1 10 Tf 20 100 Td (Public Secret Public) Tj ET";
    let out = run(page(content), &over);
    assert!(!contains(&out, b"Secret"));
    // A filter whose end isn't known: the page is pictured.
    let content = "BI /W 1 /H 1 /BPC 1 /IM true /F /CCF ID \x01 EI";
    assert_eq!(pages_to_flatten(&files(page(content)), &over).unwrap(), [0]);
}

#[test]
fn asks_for_a_picture_of_content_it_cant_decode_strictly() {
    for filter in ["[/ASCII85Decode /FlateDecode]", "/LZWDecode"] {
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            &format!("<< /Filter {filter} /Length 2 >>\nstream\n~>\nendstream"),
        ]);
        let over = [area(0.0, 0.0, 5.0, 5.0)];
        assert_eq!(
            pages_to_flatten(&files(pdf), &over).unwrap(),
            [0],
            "{filter}"
        );
    }
}

#[test]
fn drops_private_application_data() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /PieceInfo << /App << /Private (Catalog copy) >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /PieceInfo << /App << /Private (Page copy) >> >> >>",
        &stream("0 0 10 10 re f"),
    ]);
    let out = run(pdf, &[area(0.0, 0.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"Catalog copy") && !contains(&out, b"Page copy"));
}

#[test]
fn treats_text_operators_it_cant_read_as_text_of_unknown_width() {
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    let pdf = page("BT /F1 10 Tf 20 100 Td (Public Secret Public) TJ ET");
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
    let pdf = page("BT /F1 10 Tf 20 150 Td (Public Secret Public) TJ ET");
    assert!(pages_to_flatten(&files(pdf), &over).unwrap().is_empty());
}

#[test]
fn removes_drawings_painted_after_other_operators() {
    let out = run(
        page("q 60 60 10 10 re 0 0 1 rg f Q"),
        &[area(50.0, 120.0, 40.0, 40.0)],
    );
    assert!(!contains(&out, b"60 60 10 10 re"));
    assert!(contains(&out, b"0 0 1 rg"));
}

#[test]
fn asks_for_a_picture_of_a_detailed_drawing_partly_under_an_area() {
    // A path of many segments across the page, as text in outlines is.
    let mut content = String::from("10 100 m");
    for i in 1..40 {
        content.push_str(&format!(" {} {} l", 10 + i * 4, 100 + i % 2 * 10));
    }
    content.push_str(" f");
    let over = [area(20.0, 85.0, 20.0, 20.0)];
    assert_eq!(
        pages_to_flatten(&files(page(&content)), &over).unwrap(),
        [0]
    );
    // A box partly under it is kept as it is.
    let pdf = page("10 90 160 20 re f");
    assert!(pages_to_flatten(&files(pdf), &over).unwrap().is_empty());
}

#[test]
fn counts_overlapping_areas_once() {
    // Two boxes over the same 30% of a background.
    let areas = [area(0.0, 100.0, 30.0, 100.0), area(0.0, 100.0, 30.0, 100.0)];
    let out = run(page("0 0 100 100 re f"), &areas);
    assert!(contains(&out, b"0 0 100 100 re f"));
}

#[test]
fn measures_text_in_the_font_a_graphics_state_sets() {
    // The graphics state sets the size to 20: "Secret" runs from x 40 to 100.
    let pdf = page_with(
        "BT /F1 10 Tf /GS1 gs 0 100 Td (Pub Secret Pub) Tj ET",
        "/ExtGState << /GS1 << /Font [5 0 R 20] >> >>",
        "",
        &[],
    );
    let out = run(pdf, &[area(41.0, 85.0, 58.0, 12.0)]);
    assert!(!contains(&out, b"Secret"));
    assert!(texts(&out).is_none_or(|w| w == ["Pub", "Pub"]));
}

#[test]
fn searches_every_kind_of_field_value() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R 8 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [5 0 R 6 0 R] /Contents 4 0 R >>",
        &stream(""),
        // A list box's chosen values, and a default value.
        "<< /Type /Annot /Subtype /Widget /FT /Ch /T (a) /V [(Roe one)] /Opt [(Roe one) (Other)] /Rect [10 10 20 20] >>",
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (b) /DV (Roe two) /Rect [30 10 40 20] >>",
        // No widget on any page.
        "<< /FT /Tx /T (c) /V (Roe three) >>",
        "<< /FT /Tx /T (d) /V (Kept value) >>",
    ]);
    let terms = ["roe"];
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"Roe"));
    assert!(contains(&out, b"Kept value"));
}

#[test]
fn asks_for_a_picture_where_vertical_text_runs_into_an_area() {
    // Written down from (100, 150): the area lies below the start.
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /V1 5 0 R >> >> /Contents 4 0 R >>",
        &stream("BT /V1 10 Tf 100 150 Td <0001000200030004> Tj ET"),
        "<< /Type /Font /Subtype /Type0 /Encoding /Identity-V /DescendantFonts [<< /DW 1000 >>] >>",
    ]);
    let below = [area(95.0, 100.0, 10.0, 10.0)];
    assert_eq!(pages_to_flatten(&files(pdf.clone()), &below).unwrap(), [0]);
    let aside = [area(150.0, 100.0, 10.0, 10.0)];
    assert!(pages_to_flatten(&files(pdf), &aside).unwrap().is_empty());
}

#[test]
fn leaves_out_what_a_marked_page_drew_from_resources_pages_share() {
    let image = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 11 >>\nstream\nScan secret\nendstream";
    let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 23 >>\nstream\n0 0 10 10 re f % Kept!!\nendstream";
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 6 0 R >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 7 0 R >>",
        "<< /XObject << /Im1 8 0 R /Fm1 9 0 R >> >>",
        &stream("q 50 0 0 50 10 10 cm /Im1 Do Q"),
        &stream("/Fm1 Do"),
        image,
        form,
    ]);
    let png = fixture("rgb.png");
    let pictures = [(0, Image::Encoded(&png))];
    let over = [area(20.0, 150.0, 10.0, 10.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            pictures: &pictures,
            ..plain(&over)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"Scan secret"));
    assert!(contains(&out, b"Kept!!"));
}

#[test]
fn reads_past_image_masks_and_images_in_named_colour_spaces() {
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    let content = format!("BI /IM true /W 8 /H 2 /BPC 1 ID \x01\x02 EI {LINE}");
    assert!(pages_to_flatten(&files(page(&content)), &over)
        .unwrap()
        .is_empty());
    let content = format!("BI /W 2 /H 1 /BPC 8 /CS /CS0 ID \x01\x02 EI {LINE}");
    let pdf = page_with(
        &content,
        "/ColorSpace << /CS0 [/Indexed /DeviceRGB 1 <000000FFFFFF>] >>",
        "",
        &[],
    );
    assert!(pages_to_flatten(&files(pdf), &over).unwrap().is_empty());
    // A colour space by a name resources don't hold.
    let content = format!("BI /W 2 /H 1 /BPC 8 /CS /CS9 ID \x01\x02 EI {LINE}");
    assert_eq!(
        pages_to_flatten(&files(page(&content)), &over).unwrap(),
        [0]
    );
}

#[test]
fn keeps_what_a_form_without_resources_draws_by_the_page_names() {
    // FmA, under the area, draws FmB from the page resources away from
    // it; FmB is also drawn under the area.
    let fm_a = "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Length 26 >>\nstream\n0 0 10 10 re f q /FmB Do Q\nendstream";
    let fm_b = "<< /Type /XObject /Subtype /Form /BBox [0 0 30 30] /Length 23 >>\nstream\n0 0 30 30 re f % Kept!!\nendstream";
    let pdf = page_with(
        "/FmA Do q 1 0 0 1 100 100 cm /FmB Do Q",
        "/XObject << /FmA 6 0 R /FmB 7 0 R >>",
        "",
        &[fm_a, fm_b],
    );
    let out = run(pdf, &[area(95.0, 65.0, 40.0, 40.0)]);
    let doc = hayro_syntax::Pdf::new(out.clone()).unwrap();
    let pages = doc.pages();
    let x = &pages.first().unwrap().resources().x_objects;
    assert!(x.contains_key(b"FmB"));
    assert!(contains(&out, b"Kept!!"));
}

#[test]
fn cuts_text_beside_pictures_of_any_kind() {
    let jpeg = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /DCTDecode /Length 4 >>\nstream\n\u{ff}\u{d8}\u{ff}\u{d9}\nendstream";
    let pdf = page_with(
        &format!("q 20 0 0 20 150 10 cm /Im1 Do Q {LINE}"),
        "/XObject << /Im1 6 0 R >>",
        "",
        &[jpeg],
    );
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert!(pages_to_flatten(&files(pdf), &over).unwrap().is_empty());
}

#[test]
fn keeps_what_patterns_and_soft_masks_on_other_pages_draw() {
    let image = |text: &str| {
        format!("<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} >>\nstream\n{text}\nendstream", text.len())
    };
    let pattern = "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << /XObject << /Im1 8 0 R >> >> /Length 7 >>\nstream\n/Im1 Do\nendstream";
    let group = "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im2 9 0 R >> >> /Length 7 >>\nstream\n/Im2 Do\nendstream";
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 6 0 R >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 7 0 R >>",
        "<< /XObject << /Im1 8 0 R /Im2 9 0 R >> /Pattern << /P1 10 0 R >> /ExtGState << /G1 << /SMask << /S /Luminosity /G 11 0 R >> >> >> >>",
        &stream("q 50 0 0 50 10 10 cm /Im1 Do /Im2 Do Q"),
        &stream("/G1 gs /Pattern cs /P1 scn 0 0 100 100 re f"),
        &image("Pattern cell"),
        &image("Mask image"),
        pattern,
        group,
    ]);
    let png = fixture("rgb.png");
    let pictures = [(0, Image::Encoded(&png))];
    let over = [area(20.0, 150.0, 10.0, 10.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            pictures: &pictures,
            ..plain(&over)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(contains(&out, b"Pattern cell") && contains(&out, b"Mask image"));
}

#[test]
fn keeps_link_targets_when_cleaning_scripts() {
    let pdf = page_with(
        "",
        "",
        "/Annots [6 0 R]",
        &["<< /Type /Annot /Subtype /Link /Rect [10 10 20 20] /A << /S /URI /URI (https://example.com/kept) >> /AA << /E << /S /JavaScript /JS (app.alert(1)) >> >> >>"],
    );
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(contains(&out, b"example.com/kept"));
    assert!(!contains(&out, b"app.alert"));
}

#[test]
fn reads_a_form_without_resources_once_however_often_it_is_drawn() {
    // 5 000 draws of a form of 4 000 operations, read once: the page is
    // cut, not flattened for its work.
    let body = "n ".repeat(4000);
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    );
    let content = format!("{} {LINE}", "/M Do ".repeat(5000));
    let pdf = page_with(&content, "/XObject << /M 6 0 R >>", "", &[&form]);
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    let started = std::time::Instant::now();
    assert!(pages_to_flatten(&files(pdf), &over).unwrap().is_empty());
    assert!(started.elapsed().as_secs() < 5);
}

/// Two pages sharing resources object 5; page 1 draws `first`, page 2
/// draws `second`; `extra` objects are numbered from 8.
fn shared(resources: &str, first: &str, second: &str, page2: &str, extra: &[&str]) -> Vec<u8> {
    let page2 = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 7 0 R {page2} >>"
    );
    let mut objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 6 0 R >>"
            .into(),
        page2,
        resources.into(),
        stream(first),
        second.into(),
    ];
    objects.extend(extra.iter().map(|o| o.to_string()));
    let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
    build(&refs)
}

fn gray(text: &str) -> String {
    format!(
        "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length {} >>\nstream\n{text}\nendstream",
        text.len()
    )
}

/// Page 1 of `pdf` flattened, unchecked: some inputs are broken on
/// purpose, and qpdf reports what they carry over.
fn flattened(pdf: Vec<u8>) -> Vec<u8> {
    let png = fixture("rgb.png");
    let pictures = [(0, Image::Encoded(&png))];
    let over = [area(20.0, 150.0, 10.0, 10.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            pictures: &pictures,
            ..plain(&over)
        },
    )
    .unwrap();
    out
}

#[test]
fn keeps_what_unreadable_pages_and_appearances_could_draw() {
    // Page 2's content can't be read: what its form draws stays.
    let header = "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Logo 10 0 R >> >> /Length 8 >>\nstream\n/Logo Do\nendstream";
    let pdf = shared(
        "<< /XObject << /Logo 10 0 R /Header 9 0 R >> >>",
        "q 50 0 0 50 10 10 cm /Logo Do Q",
        "<< /Filter /LZWDecode /Length 2 >>\nstream\n\u{80}\u{0b}\nendstream",
        "",
        &["<< >>", header, &gray("Logo pixels")],
    );
    assert!(contains(&flattened(pdf), b"Logo pixels"));
    // A stamp on page 2 shows a form page 1 draws by name.
    let stamp = "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 15 >>\nstream\n0 0 1 rg % Stamp\nendstream";
    let pdf = shared(
        "<< /XObject << /Fm0 9 0 R >> >>",
        "q 1 0 0 1 10 10 cm /Fm0 Do Q",
        &stream(""),
        "/Annots [8 0 R]",
        &[
            "<< /Type /Annot /Subtype /Stamp /Rect [0 0 10 10] /AP << /N 9 0 R >> >>",
            stamp,
        ],
    );
    let out = flattened(pdf);
    qpdf_check(&out);
    assert!(contains(&out, b"% Stamp"));
}

#[test]
fn reads_past_inline_images_when_finding_what_pages_draw() {
    // The image data holds " EI (", which a guess would stop at.
    let content = "BI /W 6 /H 1 /BPC 8 /CS /CS0 ID  EI (! EI /Logo Do";
    let pdf = shared(
        "<< /XObject << /Logo 8 0 R >> /ColorSpace << /CS0 /DeviceGray >> >>",
        "q 50 0 0 50 10 10 cm /Logo Do Q",
        &stream(content),
        "",
        &[&gray("Logo pixels")],
    );
    assert!(contains(&flattened(pdf), b"Logo pixels"));
}

#[test]
fn keeps_what_a_nested_copy_draws_by_its_callers_names() {
    // Page 1 draws form A over the area; A draws resource-less B, also
    // over it, and B draws the logo, far from it, by A's name for it.
    let a = "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /XObject << /B 9 0 R /Im0 10 0 R >> >> /Length 7 >>\nstream\n/B Do\n\nendstream";
    let b = "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Length 46 >>\nstream\n20 40 10 10 re f q 5 0 0 5 150 150 cm /Im0 Do Q\nendstream";
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /A 8 0 R >> >> /Contents 5 0 R >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Im0 10 0 R >> >> /Contents 6 0 R >>",
        &stream("/A Do"),
        &stream("q 50 0 0 50 10 10 cm /Im0 Do Q"),
        "<< >>",
        a,
        b,
        &gray("Logo pixels"),
    ]);
    // Page 1 is cut, page 2 flattened.
    let png = fixture("rgb.png");
    let pictures = [(1, Image::Encoded(&png))];
    let areas = [
        area(15.0, 145.0, 20.0, 20.0),
        Area {
            page: 1,
            rect: [20.0, 150.0, 10.0, 10.0],
        },
    ];
    let out = redact(
        &files(pdf),
        &Redaction {
            pictures: &pictures,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(contains(&out, b"Logo pixels"));
}

#[test]
fn asks_for_a_picture_where_text_of_unknown_writing_meets_an_area() {
    let cmap = "<< /Length 30 >>\nstream\n/Base usecmap begincmap endcmap\nendstream";
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /V1 5 0 R >> >> /Contents 4 0 R >>",
        &stream("BT /V1 10 Tf 100 150 Td <0001000200030004> Tj ET"),
        "<< /Type /Font /Subtype /Type0 /Encoding 6 0 R /DescendantFonts [<< /DW 1000 >>] >>",
        cmap,
    ]);
    // Down its column, and along its line.
    for over in [area(95.0, 100.0, 10.0, 10.0), area(150.0, 45.0, 10.0, 10.0)] {
        assert_eq!(pages_to_flatten(&files(pdf.clone()), &[over]).unwrap(), [0]);
    }
}

#[test]
fn removes_every_script_when_cleaning() {
    let pdf = build_with_trailer(
        &[
            "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R /AcroForm << /Fields [8 0 R] >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
            &stream(""),
            "<< /Type /Annot /Subtype /Link /Rect [10 10 20 20] /A << /S /Rendition /OP 0 /JS (script_one) >> >>",
            "<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>",
            "<< /Title (Kept title) /Parent 6 0 R /A << /S /JavaScript /JS (script_two) >> >>",
            "<< /FT /Tx /T (hidden) /AA << /C << /S /JavaScript /JS (script_three) >> >> >>",
        ],
        "",
    );
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    for script in [b"script_one".as_slice(), b"script_two", b"script_three"] {
        assert!(
            !contains(&out, script),
            "{}",
            String::from_utf8_lossy(script)
        );
    }
    assert!(contains(&out, b"Kept title"));
}

#[test]
fn drops_a_direct_outline_when_searching() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Outlines << /First 5 0 R /Last 5 0 R /Count 1 >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream(""),
        "<< /Title (John Doe notes) >>",
    ]);
    let terms = ["john doe"];
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"John Doe"));
}

#[test]
fn keeps_what_a_page_draws_past_an_image_of_unknown_length() {
    // A CCITT image whose data holds " EI (": a `Do` after it may be data.
    let pdf = shared(
        "<< /XObject << /Logo 8 0 R >> >>",
        "q 50 0 0 50 10 10 cm /Logo Do Q",
        &stream("BI /W 8 /H 1 /BPC 1 /IM true /F /CCF ID ! EI (! EI /Logo Do"),
        "",
        &[&gray("Logo pixels")],
    );
    assert!(contains(&flattened(pdf), b"Logo pixels"));
}

#[test]
fn keeps_the_masks_of_pictures_other_pages_draw() {
    let masked = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /SMask 9 0 R /Length 1 >>\nstream\nA\nendstream";
    let pdf = shared(
        "<< /XObject << /Im1 8 0 R /Im1Mask 9 0 R >> >>",
        "q 50 0 0 50 10 10 cm /Im1 Do Q",
        &stream("q 50 0 0 50 10 10 cm /Im1 Do Q"),
        "",
        &[masked, &gray("Mask pixels")],
    );
    let out = flattened(pdf);
    qpdf_check(&out);
    assert!(contains(&out, b"Mask pixels"));
}

#[test]
fn cuts_content_whose_flate_data_has_no_checksum() {
    let zlib = miniz_oxide::deflate::compress_to_vec_zlib(LINE.as_bytes(), 6);
    let deflate = zlib.get(..zlib.len() - 4).unwrap();
    let mut content = format!(
        "<< /Filter /FlateDecode /Length {} >>\nstream\n",
        deflate.len()
    )
    .into_bytes();
    content.extend_from_slice(deflate);
    content.extend_from_slice(b"\nendstream");
    let pdf = page_with("", "", "", &[]);
    // The page's content, swapped for the one without a checksum.
    let at = find(&pdf, b"4 0 obj").unwrap();
    let end = at + find(&pdf[at..], b"endobj").unwrap();
    let mut patched = pdf[..at].to_vec();
    patched.extend_from_slice(b"4 0 obj\n");
    patched.extend_from_slice(&content);
    patched.extend_from_slice(b"\n");
    patched.extend_from_slice(&pdf[end..]);
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert!(pages_to_flatten(&files(patched), &over).unwrap().is_empty());
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[test]
fn keeps_what_forms_without_resources_nested_too_deep_may_draw() {
    // Ten resource-less forms, each drawing the next; the page also draws
    // the last under the area.
    let mut extra: Vec<String> = Vec::new();
    for i in 0..10 {
        let body = if i < 9 {
            format!("/F{} Do", i + 1)
        } else {
            "0 0 1 1 re f".into()
        };
        extra.push(format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Length {} >>\nstream\n{body}\nendstream",
            body.len()
        ));
    }
    let names: String = (0..10).map(|i| format!("/F{i} {} 0 R ", 6 + i)).collect();
    let refs: Vec<&str> = extra.iter().map(String::as_str).collect();
    let pdf = page_with(
        "q 1 0 0 1 150 150 cm /F0 Do Q q 1 0 0 1 10 10 cm /F9 Do Q",
        &format!("/XObject << {names}>>"),
        "",
        &refs,
    );
    // F9 is still drawn through the chain, away from the area.
    let over = [area(0.0, 180.0, 20.0, 20.0)];
    assert!(pages_to_flatten(&files(pdf.clone()), &over)
        .unwrap()
        .is_empty());
    let out = run(pdf, &over);
    assert!(contains(&out, b"0 0 1 1 re f"));
}

#[test]
fn asks_for_a_picture_of_a_form_away_from_areas_past_an_image_of_unknown_length() {
    // What follows the image may be read as text, anywhere.
    let body = "BI /W 8 /H 1 /BPC 1 /IM true /F /CCF ID ! EI (! EI /Fm1 Do";
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    );
    let pdf = page_with(
        &format!("q 1 0 0 1 150 10 cm /Fm0 Do Q {LINE}"),
        "/XObject << /Fm0 6 0 R >>",
        "",
        &[&form],
    );
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn keeps_what_type3_glyphs_draw_by_the_page_names() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm0 6 0 R >> /Font << /T3 7 0 R >> >> /Contents 4 0 R >>",
        &stream("q 1 0 0 1 40 30 cm /Fm0 Do Q BT /T3 10 Tf 20 150 Td (a) Tj ET"),
        "<< >>",
        "<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] /Length 28 >>\nstream\n0 0 20 20 re f % Kept!! form\nendstream",
        "<< /Type /Font /Subtype /Type3 /FontMatrix [0.001 0 0 0.001 0 0] /FontBBox [0 0 1000 1000] /CharProcs << /a 8 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1000] >>",
        "<< /Length 13 >>\nstream\n1000 0 d0 /Fm0 Do\nendstream",
    ]);
    let out = run(pdf, &[area(30.0, 140.0, 40.0, 40.0)]);
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let x = &pages.first().unwrap().resources().x_objects;
    assert!(x.contains_key(b"Fm0"));
}

#[test]
fn asks_for_a_picture_of_content_nested_too_deep() {
    let content = format!("{} {LINE}", "[".repeat(1000));
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(
        pages_to_flatten(&files(page(&content)), &over).unwrap(),
        [0]
    );
}

#[test]
fn removes_links_bookmarks_and_replies_that_mention_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Outlines 9 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R 6 0 R 7 0 R 8 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Link /Rect [10 10 20 20] /A << /S /URI /URI (mailto:jane.doe@example.com) >> >>",
        // A highlight over the area, a reply to it, and a reply to that.
        "<< /Type /Annot /Subtype /Highlight /Rect [50 150 60 160] /Contents (Note) >>",
        "<< /Type /Annot /Subtype /Text /IRT 6 0 R /Rect [150 10 160 20] /Contents (First reply) >>",
        "<< /Type /Annot /Subtype /Text /IRT 7 0 R /Rect [170 10 180 20] /Contents (Second reply) >>",
        "<< /Type /Outlines /First 10 0 R /Last 10 0 R /Count 1 >>",
        "<< /Title (Contact) /Parent 9 0 R /A << /S /URI /URI (mailto:jane.doe@example.com) >> >>",
    ]);
    let terms = ["jane.doe@example.com"];
    let areas = [area(45.0, 35.0, 20.0, 20.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"jane.doe"));
    assert!(!contains(&out, b"First reply") && !contains(&out, b"Second reply"));
}

#[test]
fn removes_associated_files_when_cleaning() {
    let pdf = page_with(
        "",
        "",
        "/AF [6 0 R] /Annots [7 0 R]",
        &[
            "<< /Type /Filespec /F (page.txt) /EF << /F 8 0 R >> >>",
            "<< /Type /Annot /Subtype /Square /Rect [10 10 20 20] /AF [6 0 R] >>",
            "<< /Type /EmbeddedFile /Length 13 >>\nstream\nAttached data\nendstream",
        ],
    );
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"Attached data"));
}

#[test]
fn leaves_out_the_structure_elements_bookmarks_lead_to() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R /StructTreeRoot 7 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream(""),
        "<< /Type /Outlines /First 6 0 R /Last 6 0 R /Count 1 >>",
        "<< /Title (Section) /Parent 5 0 R /SE 8 0 R >>",
        "<< /Type /StructTreeRoot /K 8 0 R >>",
        "<< /Type /StructElem /S /P /P 7 0 R /ActualText (Tagged words) >>",
    ]);
    let out = run(pdf, &[area(150.0, 0.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"Tagged words"));
    assert!(contains(&out, b"Section"));
}

#[test]
fn removes_named_destinations_that_mention_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Dests << /JohnSmith [3 0 R /Fit] >> /Names << /Dests << /Names [(smith-contract) [3 0 R /Fit]] >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Link /Rect [10 10 20 20] /Dest /JohnSmith >>",
    ]);
    let terms = ["smith"];
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"Smith") && !contains(&out, b"smith"));
}

#[test]
fn removes_the_pop_up_of_a_direct_annotation_that_goes() {
    let pdf = page_with(
        "",
        "",
        "/Annots [<< /Type /Annot /Subtype /Text /Rect [50 150 60 160] /Popup 6 0 R >> 6 0 R]",
        &["<< /Type /Annot /Subtype /Popup /Rect [100 100 150 150] /Contents (Pop-up words) >>"],
    );
    let out = run(pdf, &[area(45.0, 35.0, 20.0, 20.0)]);
    assert!(!contains(&out, b"Pop-up words"));
}

#[test]
fn keeps_operators_apart_when_cutting_a_quoted_line() {
    let content = "BT /F1 10 Tf 12 TL 20 112 Td(Public Secret Public)' ET";
    let out = run(
        page(content),
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    let doc = hayro_syntax::Pdf::new(out.clone()).unwrap();
    let pages = doc.pages();
    let data = pages.first().unwrap().page_stream().unwrap().to_vec();
    let text = String::from_utf8_lossy(&data);
    assert!(text.contains("12 TL 20 112 Td T*"), "{text}");
    assert!(texts(&out).is_none_or(|w| w == ["Public", "Public"]));
}

#[test]
fn removes_the_field_of_a_direct_widget_over_an_area() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [<< /Type /Annot /Subtype /Widget /Parent 5 0 R /Rect [50 150 60 160] >>] >>",
        &stream(""),
        "<< /FT /Tx /T (ssn) /V (123-45-6789) >>",
    ]);
    let out = run(pdf, &[area(45.0, 35.0, 20.0, 20.0)]);
    assert!(!contains(&out, b"123-45-6789"));
}

#[test]
fn reads_past_items_that_dont_resolve() {
    // A missing object before the key that mentions the term.
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Names << /Dests << /Names [(a) 99 0 R (secret-target) [3 0 R /Fit]] >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Link /Rect [10 10 20 20] /A << /S /GoTo /D [3 0 R /Fit] /Next [98 0 R << /S /JavaScript /JS (script_four) >>] >> >>",
    ]);
    let terms = ["secret"];
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"secret-target"));
    assert!(!contains(&out, b"script_four"));
}

#[test]
fn leaves_out_patterns_a_flattened_page_drew_from_shared_resources() {
    let cell = "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << >> /Length 22 >>\nstream\n0 0 5 5 re f % Cell!!\nendstream";
    let pdf = shared(
        "<< /Pattern << /P1 8 0 R >> >>",
        "/Pattern cs /P1 scn 0 0 200 200 re f",
        &stream("0 0 10 10 re f"),
        "",
        &[cell],
    );
    let out = flattened(pdf);
    qpdf_check(&out);
    assert!(!contains(&out, b"Cell!!"));
}

#[test]
fn asks_for_a_picture_of_content_with_numbers_viewers_read_otherwise() {
    let content = "BT /F1 10 Tf --20 100 Td (Public Secret Public) Tj ET";
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(page(content)), &over).unwrap(), [0]);
}

#[test]
fn strips_alternate_text_on_marked_pages_with_nothing_else_cut() {
    let content = format!("/Span << /ActualText (123-45-6789) >> BDC {LINE} EMC");
    let out = run(page(&content), &[area(150.0, 10.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"123-45-6789"));
}

#[test]
fn keeps_links_and_bookmarks_whose_explicit_destination_names_a_fit() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Link /Rect [10 10 20 20] /Dest [3 0 R /Fit] /Contents (Kept link) >>",
        "<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>",
        "<< /Title (Kept bookmark) /Parent 6 0 R /A << /S /GoTo /D [3 0 R /FitH 700] >> >>",
    ]);
    let terms = ["fit"];
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(contains(&out, b"Kept link") && contains(&out, b"Kept bookmark"));
}

#[test]
fn leaves_out_structure_elements_destinations_lead_to() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Link /Rect [10 10 20 20] /A << /S /GoTo /D [3 0 R /Fit] /SD 7 0 R >> >>",
        "<< /Type /StructTreeRoot /K [7 0 R] >>",
        "<< /Type /StructElem /S /Sect /P 6 0 R /K [8 0 R] >>",
        "<< /Type /StructElem /S /P /P 7 0 R /Alt (Tagged words) >>",
    ]);
    let out = run(pdf, &[area(150.0, 0.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"Tagged words"));
}

#[test]
fn draws_the_boxes_from_the_default_state_on_unbalanced_pages_with_nothing_cut() {
    let content = format!("Q 0.5 0 0 0.5 0 0 cm q {LINE}");
    let out = run(page(&content), &[area(150.0, 10.0, 5.0, 5.0)]);
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let data = pages.first().unwrap().page_stream().unwrap().to_vec();
    let text = String::from_utf8_lossy(&data);
    assert!(!text.contains("Q 0.5"), "{text}");
    assert!(text.contains("ET\nQ\nQ\n"), "{text}");
}

#[test]
fn takes_areas_on_pages_with_a_user_unit() {
    let pdf = page_with("", "", "/UserUnit 10", &[]);
    let pdf = String::from_utf8_lossy(&pdf)
        .replace("/MediaBox [0 0 200 200]", "/MediaBox [0 0 2000 2000]");
    let over = [area(15_000.0, 15_000.0, 100.0, 100.0)];
    assert!(pages_to_flatten(&files(pdf.into_bytes()), &over).is_ok());
}

#[test]
fn cuts_type3_glyphs_that_paint_past_their_advance() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /T3 5 0 R >> >> /Contents 4 0 R >>",
        &stream("BT /T3 10 Tf 20 150 Td (ab) Tj ET"),
        "<< /Type /Font /Subtype /Type3 /FontMatrix [0.001 0 0 0.001 0 0] /FontBBox [0 0 1000 1000] /CharProcs << /a 6 0 R /b 6 0 R >> /Encoding << /Differences [97 /a /b] >> /FirstChar 97 /LastChar 98 /Widths [0 0] >>",
        "<< /Length 30 >>\nstream\n0 0 d0 500 0 500 1000 re f   \nendstream",
    ]);
    // Over what the glyphs paint, right of where they start.
    let out = run(pdf, &[area(24.0, 40.0, 4.0, 8.0)]);
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let data = pages.first().unwrap().page_stream().unwrap().to_vec();
    assert!(!String::from_utf8_lossy(&data).contains("ab"));
}

#[test]
fn leaves_out_rewritten_forms_appearances_only_share_resources_with() {
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /Font << /F1 10 0 R >> >> /Length {} >>\nstream\n{LINE}\nendstream",
        LINE.len()
    );
    let widths = vec!["500"; 95].join(" ");
    let font = format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{widths}] >>"
    );
    let pdf = shared(
        "<< /XObject << /Fm1 8 0 R >> >>",
        "/Fm1 Do",
        &stream(""),
        "/Annots [9 0 R]",
        &[
            &form,
            "<< /Type /Annot /Subtype /Widget /Rect [0 0 10 10] /AP << /N 11 0 R >> >>",
            &font,
            "<< /BBox [0 0 10 10] /Resources 5 0 R /Length 12 >>\nstream\n0 0 1 1 re f\nendstream",
        ],
    );
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    assert!(!contains(&out, b"Secret"));
}

#[test]
fn keeps_pages_whose_forms_without_resources_dont_read_away_from_areas() {
    let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Filter /LZWDecode /Length 4 >>\nstream\n\u{80}\u{0b}\u{60}\u{50}\nendstream";
    let pdf = page_with(
        &format!("q 1 0 0 1 150 180 cm /Logo Do Q {LINE}"),
        "/XObject << /Logo 6 0 R >>",
        "",
        &[form],
    );
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert!(pages_to_flatten(&files(pdf), &over).unwrap().is_empty());
}

/// A 200 × 200 page drawing `content` with `/F1` (as `page`) and the fonts
/// in `fonts`, objects numbered from 6.
fn page_with_fonts(content: &str, fonts: &str, extra: &[&str]) -> Vec<u8> {
    let widths = vec!["500"; 95].join(" ");
    let font = format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{widths}] >>"
    );
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R {fonts} >> >> /Contents 4 0 R >>"
    );
    let mut objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        page,
        stream(content),
        font,
    ];
    objects.extend(extra.iter().map(|o| o.to_string()));
    let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
    build(&refs)
}

#[test]
fn asks_for_a_picture_when_text_after_lost_text_runs_another_way() {
    let pdf = page_with_fonts(
        "BT /V1 12 Tf 100 150 Td <00010002> Tj /F1 10 Tf (Secret) Tj ET",
        "/V1 6 0 R",
        &["<< /Type /Font /Subtype /Type0 /Encoding /Identity-V /DescendantFonts [<< /DW 1000 >>] >>"],
    );
    let over = [area(150.0, 140.0, 20.0, 10.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn reads_the_font_and_size_from_the_last_operands_as_viewers_do() {
    let content = "BT /F1 30 Tf 20 100 Td /X /F1 10 Tf (Public Secret Public) Tj ET";
    let out = run(
        page(content),
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    assert_eq!(texts(&out).unwrap(), ["Public", "Public"]);
    let malformed = "BT /F1 10 Tf 20 100 Td 7 Tf (Public) Tj ET";
    let over = [area(150.0, 10.0, 5.0, 5.0)];
    assert_eq!(
        pages_to_flatten(&files(page(malformed)), &over).unwrap(),
        [0]
    );
}

#[test]
fn asks_for_a_picture_of_type3_text_that_can_t_be_measured() {
    let pdf = page_with_fonts(
        "BT /T3 12 Tf 20 100 Td (a) Tj ET",
        "/T3 6 0 R",
        &["<< /Type /Font /Subtype /Type3 /FontMatrix [0.001 0 0 0.001 0 5] /FontBBox [0 0 1000 1000] /CharProcs << >> /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1000] >>"],
    );
    let over = [area(20.0, 10.0, 20.0, 20.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn leaves_out_what_only_removed_annotations_draw() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 6 0 R /Annots [9 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources 5 0 R /Contents 7 0 R >>",
        "<< /XObject << /Im1 8 0 R >> >>",
        &stream("q 1 0 0 1 20 40 cm /Im1 Do Q"),
        &stream(""),
        "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 25 >>\nstream\n0 0 10 10 re f % Sign!!\nendstream",
        "<< /Type /Annot /Subtype /Stamp /Rect [20 40 30 50] /AP << /N 10 0 R >> >>",
        "<< /BBox [0 0 10 10] /Resources 5 0 R /Length 7 >>\nstream\n/Im1 Do\nendstream",
    ]);
    let out = flattened(pdf);
    assert!(!contains(&out, b"Sign!!"));
}

#[test]
fn keeps_what_forms_that_dont_decode_whole_may_draw() {
    let pdf = shared(
        "<< /XObject << /Im1 8 0 R /Fm0 9 0 R >> >>",
        "q 1 0 0 1 20 40 cm /Im1 Do Q",
        &stream("/Fm0 Do"),
        "",
        &[
            "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 25 >>\nstream\n0 0 10 10 re f % Kept!!\nendstream",
            "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Filter [/ASCIIHexDecode /FlateDecode] /Length 37 >>\nstream\n789c335030503004c2a2548534000e7702a0>\nendstream",
        ],
    );
    let out = flattened(pdf);
    assert!(contains(&out, b"Kept!!"));
}

#[test]
fn keeps_fields_whose_state_names_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Widget /FT /Btn /T (agree) /V /Yes /AS /Yes /Rect [10 10 20 20] >>",
    ]);
    let terms = ["yes"];
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(contains(&out, b"(agree)"));
}

#[test]
fn asks_for_a_picture_of_run_length_content_cut_short() {
    // A literal run of 40 bytes with 20 there.
    let data = "\x27BT /F1 10 Tf (Secret)";
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &format!(
            "<< /Filter /RunLengthDecode /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        ),
    ]);
    let over = [area(0.0, 0.0, 5.0, 5.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn strips_alternate_text_under_escaped_keys() {
    let content = format!("/Span << /Actual#54ext (123-45-6789) >> BDC {LINE} EMC");
    let out = run(
        page(&content),
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    assert!(!contains(&out, b"123-45-6789"));
}

#[test]
fn asks_for_a_picture_of_drawings_stroke_by_stroke_across_an_area() {
    // Ten strokes of five segments, each partly under the area.
    let stroke = |i: usize| {
        let y = 90 + i;
        format!("40 {y} m 50 {y} 60 {y} 70 {y} c 80 {y} l 90 {y} l 100 {y} l 110 {y} l S ")
    };
    let content: String = (0..10).map(stroke).collect();
    let over = [area(40.0, 95.0, 20.0, 20.0)];
    assert_eq!(
        pages_to_flatten(&files(page(&content)), &over).unwrap(),
        [0]
    );
}

#[test]
fn leaves_out_rewritten_forms_other_forms_only_share_resources_with() {
    let widths = vec!["500"; 95].join(" ");
    let font = format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{widths}] >>"
    );
    let fm1 = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /Font << /F1 10 0 R >> >> /Length {} >>\nstream\n{LINE}\nendstream",
        LINE.len()
    );
    let pdf = shared(
        "<< /XObject << /Fm1 8 0 R /Fm0 9 0 R >> >>",
        "/Fm1 Do",
        &stream("/Fm0 Do"),
        "",
        &[
            &fm1,
            "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources 5 0 R /Length 12 >>\nstream\n0 0 1 1 re f\nendstream",
            &font,
        ],
    );
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    assert!(!contains(&out, b"Secret"));
}

#[test]
fn removes_direct_replies_to_annotations_that_go() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R << /Type /Annot /Subtype /Text /IRT 5 0 R /Rect [150 150 160 160] /Contents (Reply quoting HiddenWord) >>] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Square /Rect [10 10 20 20] >>",
    ]);
    let out = run(pdf, &[area(5.0, 175.0, 20.0, 20.0)]);
    assert!(!contains(&out, b"HiddenWord"));
}

#[test]
fn closes_marked_content_before_drawing_the_boxes() {
    let content = format!("/OC /L1 BDC {LINE}");
    let out = run(
        page(&content),
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let data = pages.first().unwrap().page_stream().unwrap().to_vec();
    let text = String::from_utf8_lossy(&data);
    // The boxes are drawn after the content, outside its sequences.
    let close = text.find("ET\nEMC\nQ\n").expect("closed");
    assert!(close < text.find(" re").expect(&text), "{text}");
}

#[test]
fn removes_media_clips_when_cleaning() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Names << /Renditions << /Names [(clip) << /S /MR /N (MovieClip!!) >>] >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream(""),
    ]);
    let areas = [area(150.0, 0.0, 5.0, 5.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    qpdf_check(&out);
    assert!(!contains(&out, b"MovieClip!!"));
}

#[test]
fn leaves_text_past_its_widths_unmeasured() {
    let content = "BT /F1 10 Tf 20 100 Td (\\310\\310 Public Secret Public) Tj ET";
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(page(content)), &over).unwrap(), [0]);
}

#[test]
fn removes_direct_widgets_of_a_field_that_goes_on_every_page() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [7 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R /Annots [<< /Type /Annot /Subtype /Widget /Parent 7 0 R /Rect [10 10 20 20] /AP << /N 9 0 R >> >>] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 6 0 R /Annots [8 0 R] >>",
        &stream(""),
        &stream(""),
        "<< /FT /Tx /T (ssn) /Kids [8 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /Parent 7 0 R /Rect [50 150 60 160] >>",
        "<< /BBox [0 0 10 10] /Length 17 >>\nstream\n0 0 1 1 re f % V!\nendstream",
    ]);
    let areas = [Area {
        page: 1,
        rect: [45.0, 35.0, 20.0, 20.0],
    }];
    let out = run(pdf, &areas);
    assert!(!contains(&out, b"% V!"));
}

#[test]
fn redacts_pages_drawing_many_forms_quickly() {
    // Forms of their own names, half drawn under the area, half beside it.
    let n = 8000;
    let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 12 >>\nstream\n0 0 1 1 re f\nendstream";
    let forms: Vec<&str> = vec![form; n];
    let names: String = (0..n).map(|i| format!("/F{i} {} 0 R ", 6 + i)).collect();
    let draws: String = (0..n)
        .map(|i| {
            let at = if i % 2 == 0 { "60 100" } else { "150 10" };
            format!("q 1 0 0 1 {at} cm /F{i} Do Q ")
        })
        .collect();
    let pdf = page_with(&draws, &format!("/XObject << {names}>>"), "", &forms);
    let start = std::time::Instant::now();
    redact(
        &files(pdf),
        &plain(&[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]),
    )
    .unwrap();
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn removes_the_note_a_pop_up_over_an_area_shows() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R 6 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Text /Rect [10 10 20 20] /Contents (SSN 123-45-6789) /Popup 6 0 R >>",
        "<< /Type /Annot /Subtype /Popup /Parent 5 0 R /Rect [100 100 180 150] /Open true >>",
    ]);
    let out = run(pdf, &[area(110.0, 60.0, 20.0, 20.0)]);
    assert!(!contains(&out, b"123-45-6789"));
}

#[test]
fn keeps_what_patterns_without_resources_draw_by_the_page_names() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm1 5 0 R >> /Pattern << /P1 6 0 R >> >> /Contents 4 0 R >>",
        &stream("q 1 0 0 1 60 100 cm /Fm1 Do Q /Pattern cs /P1 scn 150 150 20 20 re f"),
        "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 12 >>\nstream\n0 0 1 1 re f\nendstream",
        "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Length 7 >>\nstream\n/Fm1 Do\nendstream",
    ]);
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    assert!(pages
        .first()
        .unwrap()
        .resources()
        .x_objects
        .contains_key(b"Fm1"));
}

#[test]
fn removes_notes_that_dont_turn_where_a_turned_page_shows_them() {
    for turn in ["90", "90.0"] {
        removes_notes_that_dont_turn_on(turn);
    }
}

fn removes_notes_that_dont_turn_on(turn: &str) {
    let page = format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Rotate {turn} /Contents 4 0 R /Annots [5 0 R] >>");
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        &page,
        &stream(""),
        "<< /Type /Annot /Subtype /Text /F 16 /Rect [100 100 120 120] /Contents (NoteText!!) >>",
    ]);
    // Beside the rectangle, where the note shows turned about its corner.
    let out = run(pdf, &[area(125.0, 85.0, 10.0, 10.0)]);
    assert!(!contains(&out, b"NoteText!!"));
}

#[test]
fn leaves_out_the_request_to_draw_pages_from_xfa() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /NeedsRendering true /AcroForm << /Fields [] /XFA [(form) 5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream(""),
        &stream("<xdp/>"),
    ]);
    let out = run(pdf, &[area(150.0, 0.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"NeedsRendering"));
}

#[test]
fn reads_a_pattern_without_resources_once_for_each_scope_it_draws_in() {
    let cell = |body: &str| {
        format!(
            "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Length {} >>\nstream\n{body}\nendstream",
            body.len()
        )
    };
    let page = |resources: &str, contents: usize| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Pattern << {resources} >> >> /Contents {contents} 0 R >>"
        )
    };
    let fill = stream("/Pattern cs /P scn 0 0 10 10 re f");
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        &page("/Q 11 0 R", 6),
        &page("/P 9 0 R /P2 10 0 R", 7),
        &page("/P 9 0 R /P2 11 0 R", 7),
        &stream("/Pattern cs /Q scn 0 0 10 10 re f"),
        &fill,
        "<< >>",
        &cell("/Pattern cs /P2 scn 0 0 1 1 re f"),
        &cell("0 0 1 1 re f % R!!"),
        &cell("0 0 1 1 re f % Q!!"),
    ]);
    let out = flattened(pdf);
    assert!(contains(&out, b"Q!!"));
}

#[test]
fn widens_the_column_of_vertical_text_scaled_wide() {
    let pdf = page_with_fonts(
        "BT /V1 10 Tf 250 Tz 100 150 Td <0001> Tj ET",
        "/V1 6 0 R",
        &["<< /Type /Font /Subtype /Type0 /Encoding /Identity-V /DescendantFonts [<< /DW 1000 >>] >>"],
    );
    let over = [area(111.0, 50.0, 2.0, 10.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn keeps_what_type3_glyphs_a_graphics_state_sets_draw() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm0 6 0 R >> /ExtGState << /GS1 << /Font [7 0 R 10] >> >> >> /Contents 4 0 R >>",
        &stream("q 1 0 0 1 60 100 cm /Fm0 Do Q BT /GS1 gs 20 150 Td (a) Tj ET"),
        "<< >>",
        "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 12 >>\nstream\n0 0 1 1 re f\nendstream",
        "<< /Type /Font /Subtype /Type3 /FontMatrix [0.001 0 0 0.001 0 0] /FontBBox [0 0 1000 1000] /CharProcs << /a 8 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1000] >>",
        "<< /Length 13 >>\nstream\n1000 0 d0 /Fm0 Do\nendstream",
    ]);
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    assert!(pages
        .first()
        .unwrap()
        .resources()
        .x_objects
        .contains_key(b"Fm0"));
}

#[test]
fn blanks_a_page_without_area() {
    let pdf = page_with(
        LINE,
        "",
        "/CropBox [0 0 0 0] /Annots [<< /Type /Annot /Subtype /FreeText /Rect [10 180 90 195] /Contents (Top note!!) >>]",
        &[],
    );
    let over = [area(10.0, 10.0, 5.0, 5.0)];
    assert!(pages_to_flatten(&files(pdf.clone()), &over)
        .unwrap()
        .is_empty());
    let out = run(pdf, &over);
    assert!(!contains(&out, b"Public") && !contains(&out, b"Top note!!"));
}

#[test]
fn reads_text_set_by_a_graphics_state_with_a_font_that_doesnt_read_anywhere() {
    let pdf = page_with(
        "BT /GS1 gs 20 100 Td (Public Secret Public) Tj ET",
        "/ExtGState << /GS1 << /Font [5 0 R /x] >> >>",
        "",
        &[],
    );
    // Over the tops of the letters, clear of the baseline.
    let over = [area(56.0, 90.0, 28.0, 8.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn compares_names_drawn_and_replaced_quickly() {
    // Distinct forms under the area, and one drawn many times beside it.
    let n = 2000;
    let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 12 >>\nstream\n0 0 1 1 re f\nendstream";
    let forms: Vec<&str> = vec![form; n + 1];
    let names: String = (0..=n).map(|i| format!("/F{i} {} 0 R ", 6 + i)).collect();
    let mut draws: String = (0..n)
        .map(|i| format!("q 1 0 0 1 60 100 cm /F{i} Do Q "))
        .collect();
    draws.push_str(&format!(
        "q 1 0 0 1 150 10 cm {}Q",
        format!("/F{n} Do ").repeat(100_000)
    ));
    let pdf = page_with(&draws, &format!("/XObject << {names}>>"), "", &forms);
    let start = std::time::Instant::now();
    redact(
        &files(pdf),
        &plain(&[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]),
    )
    .unwrap();
    // About 8 s unoptimised, with the read-back check: comparing names
    // pairwise would take minutes.
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn leaves_out_values_fields_that_go_inherit() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [6 0 R] >>",
        &stream(""),
        "<< /FT /Tx /T (ssn) /V (123-45-6789) /Kids [6 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /T (a) /Parent 5 0 R /Rect [50 150 60 160] >>",
    ]);
    let out = run(pdf, &[area(45.0, 35.0, 20.0, 20.0)]);
    assert!(!contains(&out, b"123-45-6789"));
}

#[test]
fn removes_pop_ups_of_replies_that_go() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R 6 0 R 7 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Text /Rect [10 10 20 20] >>",
        "<< /Type /Annot /Subtype /Text /IRT 5 0 R /Rect [150 150 160 160] >>",
        "<< /Type /Annot /Subtype /Popup /Parent 6 0 R /Rect [150 100 190 140] /Contents (Reply quote!!) >>",
    ]);
    let out = run(pdf, &[area(5.0, 175.0, 20.0, 20.0)]);
    assert!(!contains(&out, b"Reply quote!!"));
}

#[test]
fn asks_for_a_picture_of_content_that_repeats_past_the_limit() {
    let refs = "4 0 R ".repeat(65);
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        &format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents [{refs}] >>"),
        &stream(&" ".repeat(1 << 20)),
    ]);
    let over = [area(10.0, 10.0, 5.0, 5.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn leaves_out_structure_elements_under_an_indirect_array() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Link /Rect [150 150 160 160] /A << /S /GoTo /D [3 0 R /Fit] /SD 8 0 R >> >>",
        "<< /Type /StructTreeRoot /K 7 0 R >>",
        "[8 0 R]",
        "<< /S /P /ActualText (Hidden words!!) >>",
    ]);
    let out = run(pdf, &[area(10.0, 10.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"Hidden words!!"));
}

#[test]
fn measures_strokes_as_far_as_they_reach_under_uneven_scaling() {
    // Strokes 50 points wide, reaching into the area: detailed ink that
    // stays.
    let strokes = "5 900 m 5 1100 l S ".repeat(40);
    let pdf = page(&format!("q 10 0 0 0.1 0 0 cm 5 w {strokes}Q"));
    let over = [area(70.0, 90.0, 10.0, 20.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn keeps_what_forms_with_resources_that_dont_read_draw() {
    let form = |body: &str| {
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources null /Length {} >>\nstream\n{body}\nendstream",
            body.len()
        )
    };
    let pdf = page_with(
        "q 1 0 0 1 150 10 cm /F Do Q q 1 0 0 1 60 100 cm /G Do Q",
        "/XObject << /F 6 0 R /G 7 0 R >>",
        "",
        &[&form("/G Do"), &form("0 0 10 10 re f")],
    );
    let out = run(pdf, &[area(58.0, 88.0, 14.0, 14.0)]);
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    assert!(pages
        .first()
        .unwrap()
        .resources()
        .x_objects
        .contains_key(b"G"));
}

#[test]
fn closes_open_scopes_innermost_first() {
    let content = "BT /F1 10 Tf /Span << /MCID 0 >> BDC 20 100 Td (Public Secret Public) Tj";
    let out = run(
        page(content),
        &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])],
    );
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let data = pages.first().unwrap().page_stream().unwrap().to_vec();
    assert!(
        contains(&data, b"EMC\nET\nQ\n"),
        "{}",
        String::from_utf8_lossy(&data)
    );
}

#[test]
fn finds_terms_in_utf16le_strings() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream(""),
        "<< /Type /Outlines /First 6 0 R /Last 7 0 R /Count 2 >>",
        "<< /Title (One) /Parent 5 0 R /Next 7 0 R /Dest [3 0 R /Fit] >>",
        "<< /Title <FFFE52006F006500> /Parent 5 0 R /Prev 6 0 R /Dest [3 0 R /Fit] >>",
    ]);
    let terms = ["roe"];
    let areas = [area(0.0, 0.0, 10.0, 10.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    assert_eq!(outline(&out).len(), 1);
}

#[test]
fn asks_for_a_picture_of_a_form_whose_matrix_doesnt_read() {
    let body = "BT /F1 10 Tf 0 5 Td (Secret) Tj ET";
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 50 20] /Matrix [1 0 0 1 50 90 0] /Resources << /Font << /F1 5 0 R >> >> /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    );
    let pdf = page_with("/Fm Do", "/XObject << /Fm 6 0 R >>", "", &[&form]);
    let over = [area(50.0, 90.0, 50.0, 20.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn removes_annotations_whose_rectangle_doesnt_read() {
    let pdf = page_with(
        "",
        "",
        "/Annots [<< /Type /Annot /Subtype /Text /Rect [1 2 3] /Contents (Odd note!!) >>]",
        &[],
    );
    let out = run(pdf, &[area(10.0, 10.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"Odd note!!"));
}

#[test]
fn leaves_out_values_direct_widgets_that_go_inherit() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [<< /Type /Annot /Subtype /Widget /T (a) /Parent 5 0 R /Rect [50 150 60 160] >>] >>",
        &stream(""),
        "<< /FT /Tx /T (ssn) /V (123-45-6789) >>",
    ]);
    let out = run(pdf, &[area(45.0, 35.0, 20.0, 20.0)]);
    assert!(!contains(&out, b"123-45-6789"));
}

#[test]
fn reads_path_operators_by_their_last_operands() {
    let pdf = page("0 50 50 10 10 re f");
    let out = run(pdf, &[area(48.0, 138.0, 14.0, 14.0)]);
    assert!(!contains(&out, b"10 10 re"));
}

#[test]
fn finds_terms_in_text_streams_of_any_encoding() {
    let mut pdf = page_with(
        "",
        "",
        "/Annots [6 0 R]",
        &[
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [150 150 160 160] /V 7 0 R >>",
            "<< /Length 10 >>\nstream\nXXXXXXXXXX\nendstream",
        ],
    );
    // UTF-16BE "John", with its mark.
    let at = pdf.windows(10).position(|w| w == b"XXXXXXXXXX").unwrap();
    pdf.splice(
        at..at + 10,
        [0xFE, 0xFF, 0, b'J', 0, b'o', 0, b'h', 0, b'n'],
    );
    let terms = ["john"];
    let areas = [area(0.0, 0.0, 10.0, 10.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    assert!(!contains(&out, b"(name)"));
}

#[test]
fn asks_for_a_picture_of_text_whose_arrays_hold_operators() {
    let pdf = page("BT /F1 10 Tf 12 TL 20 112 Td [(AAAA) T* (Secret)] TJ ET");
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn cuts_text_forms_show_outside_their_box() {
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /Font << /F1 5 0 R >> >> /Length {} >>\nstream\n{LINE}\nendstream",
        LINE.len()
    );
    let pdf = page_with("/Fm Do", "/XObject << /Fm 6 0 R >>", "", &[&form]);
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    assert!(!contains(&out, b"Secret"));
}

#[test]
fn removes_annotations_whose_additional_actions_name_a_term() {
    let pdf = page_with(
        "",
        "",
        "/Annots [6 0 R]",
        &["<< /Type /Annot /Subtype /Link /Rect [150 150 160 160] /AA << /E << /S /URI /URI (https://example.com/JohnDoe) >> >> >>"],
    );
    let terms = ["johndoe"];
    let areas = [area(0.0, 0.0, 10.0, 10.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap();
    assert!(!contains(&out, b"JohnDoe"));
}

#[test]
fn asks_for_a_picture_of_text_in_forms_away_from_areas_that_cant_be_cut() {
    // Helvetica without widths, outside the form's box, under the area.
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /Font << /H 7 0 R >> >> /Length {} >>\nstream\nBT /H 10 Tf 20 100 Td (Public Secret Public) Tj ET\nendstream",
        "BT /H 10 Tf 20 100 Td (Public Secret Public) Tj ET".len()
    );
    let pdf = page_with(
        "/Fm Do",
        "/XObject << /Fm 6 0 R >>",
        "",
        &[
            &form,
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        ],
    );
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn asks_for_a_picture_of_forms_away_from_areas_whose_images_may_hide_text() {
    // Without the colour space, the image's end would be guessed at the
    // first ` EI `, and what's after it read as an open string.
    let body = "BI /W 4 /H 1 /BPC 8 /CS /CS0 ID ( EI ( EI BT /F1 10 Tf 20 100 Td (Public Secret Public) Tj ET";
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /Font << /F1 5 0 R >> /ColorSpace << /CS0 /DeviceGray >> >> /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    );
    let pdf = page_with("/Fm Do", "/XObject << /Fm 6 0 R >>", "", &[&form]);
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn asks_for_a_picture_of_content_ending_inside_a_string() {
    let pdf = page(&format!("{LINE} ("));
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn asks_for_a_picture_of_a_large_form_drawn_many_times() {
    // 200 000 draws of a form of 300 KB under the area: read past the
    // limit.
    let body = format!("{}0 0 m", " ".repeat(300_000));
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    );
    let content = "q /Fm Do Q ".repeat(200_000);
    let pdf = page_with(&content, "/XObject << /Fm 6 0 R >>", "", &[&form]);
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    let started = std::time::Instant::now();
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

#[test]
fn keeps_values_of_fields_whose_direct_widgets_go_for_their_scripts() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [<< /Type /Annot /Subtype /Widget /Parent 5 0 R /Rect [150 150 160 160] /AA << /K << /S /JavaScript /JS (x) >> >> >>] >>",
        &stream(""),
        "<< /FT /Tx /T (name) /V (John Smith) >>",
    ]);
    let areas: [Area; 0] = [];
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    assert!(contains(&out, b"John Smith"));
}

#[test]
fn finds_terms_in_utf8_strings_and_attachment_names() {
    let mut pdf = page_with(
        "",
        "",
        "/Annots [6 0 R 7 0 R]",
        &[
            "<< /Type /Annot /Subtype /Text /Rect [150 150 160 160] /Contents (MXXller note) >>",
            "<< /Type /Annot /Subtype /FileAttachment /Rect [150 100 160 110] /FS << /F (Smith_contract.pdf) >> >>",
        ],
    );
    // "Müller" in UTF-8, without a mark.
    let at = pdf.windows(7).position(|w| w == b"MXXller").unwrap();
    pdf.splice(at + 1..at + 3, [0xC3, 0xBC]);
    let areas = [area(0.0, 0.0, 10.0, 10.0)];
    let without = |term: &str| {
        let terms = [term];
        redact(
            &files(pdf.clone()),
            &Redaction {
                terms: &terms,
                ..plain(&areas)
            },
        )
        .unwrap()
    };
    // Written in hex, as it isn't ASCII.
    let note = b"4DC3BC6C6C6572206E6F7465";
    let out = without("müller");
    assert!(!contains(&out, note) && contains(&out, b"Smith_contract"));
    let out = without("smith");
    assert!(contains(&out, note) && !contains(&out, b"Smith_contract"));
}

#[test]
fn leaves_out_template_pages() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Names << /Templates << /Names [(T) 5 0 R] >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream("0 0 1 1 re f"),
        "<< /Type /Template /MediaBox [0 0 200 200] /Contents 6 0 R >>",
        &stream("BT (Template words!!) Tj ET"),
    ]);
    let out = run(pdf, &[area(10.0, 10.0, 5.0, 5.0)]);
    assert!(!contains(&out, b"Template words!!"));
}

/// `pdf` redacted for `term` alone, away from any area.
fn without_term(pdf: &[u8], term: &str) -> Vec<u8> {
    let terms = [term];
    let areas = [area(0.0, 0.0, 1.0, 1.0)];
    redact(
        &files(pdf.to_vec()),
        &Redaction {
            terms: &terms,
            ..plain(&areas)
        },
    )
    .unwrap()
}

#[test]
fn finds_terms_in_signatures_scripts_and_attachment_strings() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> /Names << /JavaScript << /Names [(init) << /S /JavaScript /JS (var who = 'Doc Doe';) >>] >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [6 0 R 7 0 R 8 0 R] >>",
        &stream(""),
        "<< >>",
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (sig) /Rect [150 150 160 160] /V << /Type /Sig /Name (Sig Doe) >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [150 100 160 110] /A << /S /JavaScript /JS (app.alert('Link Doe')) >> >>",
        "<< /Type /Annot /Subtype /FileAttachment /Rect [150 50 160 60] /FS (File_Doe.pdf) >>",
    ]);
    let out = without_term(&pdf, "doe");
    for gone in [&b"Sig Doe"[..], b"Link Doe", b"File_Doe", b"Doc Doe"] {
        assert!(!contains(&out, gone), "{}", String::from_utf8_lossy(gone));
    }
}

#[test]
fn renames_layers_and_leaves_out_labels_naming_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /D /P (Acme-) >>] >> /OCProperties << /OCGs [5 0 R] /D << >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream(""),
        "<< /Type /OCG /Name (Acme layer) >>",
    ]);
    let out = without_term(&pdf, "acme");
    assert!(!contains(&out, b"Acme"));
    assert!(contains(&out, b"/OCProperties") && contains(&out, b"(Layer)"));
}

#[test]
fn reads_forms_without_resources_away_from_areas_in_each_colour_scope() {
    // 30 bytes of RGB from the page; 10 of gray, with no `EI` after
    // them, from the form beside it.
    let image = "BI /W 10 /H 1 /BPC 8 /CS /CS0 ID BT 20 100 Td (Secret!) Tj ET   EI";
    let form = |resources: &str, body: &str| {
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] {resources} /Length {} >>\nstream\n{body}\nendstream",
            body.len()
        )
    };
    let pdf = page_with(
        &format!("/F Do /G Do {LINE}"),
        "/ColorSpace << /CS0 /DeviceRGB >> /XObject << /F 6 0 R /G 7 0 R >>",
        "",
        &[
            &form("", image),
            &form(
                "/Resources << /ColorSpace << /CS0 /DeviceGray >> /XObject << /F 6 0 R >> >>",
                "/F Do",
            ),
        ],
    );
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn measures_each_direct_font_by_its_own_widths() {
    let narrow = vec!["100"; 95].join(" ");
    let wide = vec!["500"; 95].join(" ");
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << \
         /N << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{narrow}] >> \
         /W << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{wide}] >> >> >> >>"
    );
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        &page,
        &stream("BT /N 10 Tf ET BT /W 10 Tf 20 100 Td (Public Secret Public) Tj ET"),
    ]);
    let out = run(pdf, &[area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])]);
    assert!(!contains(&out, b"Secret"));
}

#[test]
fn asks_for_a_picture_of_properties_holding_operators() {
    let pdf = page(&format!(
        "/Span << /ActualText (Hidden!!) /X Tj >> BDC (x) Tj EMC {LINE}"
    ));
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    let flattened = pages_to_flatten(&files(pdf.clone()), &over).unwrap();
    assert!(flattened == [0] || !contains(&run(pdf, &over), b"Hidden!!"));
}

#[test]
fn leaves_out_opening_and_field_scripts_naming_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /OpenAction << /S /JavaScript /JS (app.alert('Open Doe')) >> /AcroForm << /Fields [6 0 R 8 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /AA << /O << /S /JavaScript /JS (app.alert('Page Doe')) >> >> /Annots [7 0 R] >>",
        &stream(""),
        "<< >>",
        "<< /FT /Tx /T (ssn) /AA << /F << /S /JavaScript /JS (event.value = 'Field Doe') >> >> /Kids [7 0 R] >>",
        "<< /Type /Annot /Subtype /Widget /Parent 6 0 R /Rect [150 150 160 160] >>",
        "<< /FT /Tx /T (lone) /AA << /K << /S /JavaScript /JS (event.value = 'Lone Doe') >> >> >>",
    ]);
    let out = without_term(&pdf, "doe");
    for gone in [&b"Open Doe"[..], b"Page Doe", b"Field Doe", b"Lone Doe"] {
        assert!(!contains(&out, gone), "{}", String::from_utf8_lossy(gone));
    }
}

#[test]
fn ends_a_path_left_unpainted_before_the_boxes() {
    let out = run(
        page("q 10 10 m 190 10 l 190 190 l h Q"),
        &[area(10.0, 10.0, 5.0, 5.0)],
    );
    let doc = hayro_syntax::Pdf::new(out).unwrap();
    let pages = doc.pages();
    let data = pages.first().unwrap().page_stream().unwrap().to_vec();
    assert!(
        contains(&data, b"\nn\nQ\n"),
        "{}",
        String::from_utf8_lossy(&data)
    );
}

#[test]
fn leaves_out_only_the_opening_actions_naming_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /OpenAction << /S /JavaScript /JS (app.alert('Open Doe')) >> /AA << /WC << /S /JavaScript /JS (kept1()) >> >> >>",
        "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /AA << /O << /S /JavaScript /JS (app.alert('Page Doe')) >> >> >>",
        &stream(""),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /AA << /O << /S /JavaScript /JS (kept2()) >> >> >>",
    ]);
    let out = without_term(&pdf, "doe");
    qpdf_check(&out);
    assert!(!contains(&out, b"Open Doe") && !contains(&out, b"Page Doe"));
    assert!(contains(&out, b"kept1()") && contains(&out, b"kept2()"));
}

#[test]
fn finds_terms_in_annotation_names_and_overlay_text() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R 6 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Redact /Rect [150 150 160 160] /OverlayText (Project Doe) >>",
        "<< /Type /Annot /Subtype /Square /Rect [150 150 160 160] /NM (Doe note) >>",
    ]);
    let out = without_term(&pdf, "doe");
    assert!(!contains(&out, b"Project Doe") && !contains(&out, b"Doe note"));
}

#[test]
fn cleaning_leaves_out_3d_annotations() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /3D /Rect [150 150 160 160] /3DD << /OnInstantiate (model.run()) >> >>",
    ]);
    let areas = [area(0.0, 0.0, 1.0, 1.0)];
    let out = redact(
        &files(pdf),
        &Redaction {
            clean: true,
            ..plain(&areas)
        },
    )
    .unwrap();
    assert!(!contains(&out, b"model.run()"));
}

#[test]
fn cuts_text_and_flattens_drawings_placed_past_single_precision() {
    // PDF numbers have no exponent: 1e20 and 1e-20, written out.
    let (big, small) = (
        format!("1{}", "0".repeat(20)),
        format!("0.{}1", "0".repeat(19)),
    );
    let wide = format!("{big} 0 0 {big} 0 0 cm {big} 0 0 {big} 0 0 cm {small} 0 0 {small} 0 0 cm {small} 0 0 {small} 0 0 cm");
    // Two moves in range that overflow together.
    let huge = format!("3{}", "0".repeat(38));
    let moved = format!("1 0 0 1 {huge} 0 cm 1 0 0 1 {huge} 0 cm");
    let over = [area(SECRET[0], SECRET[1], SECRET[2], SECRET[3])];
    // qpdf can't read integers this large, copied as they are: no check.
    for content in [
        format!("q {wide} {LINE} Q"),
        format!("q {moved} {LINE} Q"),
        format!("q {wide} 0 0 200 200 re f Q"),
    ] {
        let pdf = page(&content);
        let flattened = pages_to_flatten(&files(pdf.clone()), &over).unwrap();
        assert!(
            flattened == [0] || !contains(&redact(&files(pdf), &plain(&over)).unwrap(), b"Secret"),
            "{content}"
        );
        if content.ends_with("re f Q") {
            assert_eq!(flattened, [0]);
        }
    }
}

#[test]
fn checks_text_left_under_areas_and_not_boxes_or_pictures() {
    // SECRET's area, in the page's user space.
    let under: [[f32; 4]; 1] = [[50.0, 95.0, 90.0, 112.0]];
    let check = |content: &str| {
        let out = hayro_syntax::Pdf::new(page(content)).unwrap();
        super::check::pages_left(&out, &[(0, under.as_slice())])
    };
    assert_eq!(check(LINE), [0]);
    let boxes = "q 0 0 0 rg 50 95 40 17 re f Q";
    assert!(check(&format!("BT /F1 10 Tf 20 20 Td (Public) Tj ET {boxes}")).is_empty());
    let picture = format!("q 200 0 0 200 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \x00 EI Q {boxes}");
    assert!(check(&picture).is_empty());
}

#[test]
fn leaves_out_unknown_entries_and_fails_a_redaction_leaving_a_term() {
    let pdf = |catalog: &str| {
        build(&[
            &format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            &stream(""),
            "<< /Type /Filespec /F (a.txt) /EF << /F 6 0 R >> >>",
            "<< /Type /EmbeddedFile /Length 17 >>\nstream\nNotes on Jane Doe\nendstream",
        ])
    };
    let attached = pdf("/Names << /EmbeddedFiles << /Names [(a.txt) 5 0 R] >> >>");
    let unknown = pdf("/Unknown (Jane Doe's copy)");
    // An entry no reader knows inside one that's kept.
    let inside = pdf("/ViewerPreferences << /Unknown (Jane Doe's copy) >>");
    let terms = ["doe"];
    let areas = [area(0.0, 0.0, 1.0, 1.0)];
    let redaction = Redaction {
        terms: &terms,
        ..plain(&areas)
    };
    let clean = Redaction {
        clean: true,
        ..redaction
    };
    assert_eq!(
        redact(&files(attached.clone()), &redaction),
        Err(Error::TermsLeft)
    );
    // Cleaning takes attached files; catalog entries no reader knows
    // always go, but not those inside entries that stay.
    assert!(redact(&files(attached), &clean).is_ok());
    let out = redact(&files(unknown), &redaction).unwrap();
    assert!(!contains(&out, b"Doe"));
    assert_eq!(redact(&files(inside), &clean), Err(Error::TermsLeft));
}

#[test]
fn copies_only_the_catalog_and_page_entries_readers_know() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /PageMode /UseOutlines /Private (catalog) >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Tabs /R /Private (page) >>",
        &stream(""),
    ]);
    let out = run(pdf, &[area(0.0, 0.0, 1.0, 1.0)]);
    assert!(contains(&out, b"/UseOutlines") && contains(&out, b"/Tabs"));
    assert!(!contains(&out, b"/Private"));
}

#[test]
fn copies_only_the_annotation_and_field_entries_readers_know() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R << /Subtype /Square /Rect [10 10 20 20] /Private (direct) >> 7 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Text /Rect [150 150 160 160] /Contents (Kept note) /PieceInfo << /App << /Data (indirect) >> >> >>",
        "<< /FT /Tx /T (name) /V (Kept value) /Kids [7 0 R] /Private (field) >>",
        "<< /Type /Annot /Subtype /Widget /Parent 6 0 R /Rect [150 10 170 20] /StructParent 3 >>",
    ]);
    let out = run(pdf, &[area(0.0, 0.0, 1.0, 1.0)]);
    assert!(contains(&out, b"Kept note") && contains(&out, b"Kept value"));
    for gone in [&b"/Private"[..], b"/PieceInfo", b"/StructParent"] {
        assert!(!contains(&out, gone), "{}", String::from_utf8_lossy(gone));
    }
}

#[test]
fn asks_for_a_picture_of_paths_built_inside_text() {
    // Poppler draws the text where the path ends, at (50, 50).
    let pdf = page("BT /F1 10 Tf 10 10 m 50 50 l S (Public Secret Public) Tj ET");
    let over = [area(60.0, 140.0, 40.0, 12.0)];
    assert_eq!(pages_to_flatten(&files(pdf), &over).unwrap(), [0]);
}

#[test]
fn asks_for_a_picture_of_text_and_forms_drawn_where_viewers_differ() {
    let over = [area(10.0, 10.0, 180.0, 180.0)];
    let outside = page("BT /F1 10 Tf 20 100 Td (Public) Tj ET (Secret) '");
    assert_eq!(pages_to_flatten(&files(outside), &over).unwrap(), [0]);
    let data = "BT /F1 10 Tf 30 60 Td (Secret) Tj ET";
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Length {} >>\nstream\n{data}\nendstream",
        data.len()
    );
    let inside = page_with("BT /Fm1 Do ET", "/XObject << /Fm1 6 0 R >>", "", &[&form]);
    assert_eq!(pages_to_flatten(&files(inside), &over).unwrap(), [0]);
    let short = page("BT /F1 10 Tf 12 TL 20 100 Td 1 (Public) \" (Secret) Tj ET");
    assert_eq!(pages_to_flatten(&files(short), &over).unwrap(), [0]);
}

#[test]
fn searches_streams_viewers_decode_and_not_what_redaction_keeps() {
    // An attachment behind a filter chain the content reader refuses.
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(b"Notes on Jane Doe", 6);
    let hex: String = packed.iter().map(|b| format!("{b:02x}")).collect();
    let chained = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(a.txt) 5 0 R] >> >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &stream(""),
        "<< /Type /Filespec /F (a.txt) /EF << /F 6 0 R >> >>",
        &format!(
            "<< /Type /EmbeddedFile /Filter [/ASCIIHexDecode /FlateDecode] /Length {} >>\nstream\n{hex}>\nendstream",
            hex.len() + 1
        ),
    ]);
    // Fonts, dates and language tags stay whatever they say.
    let kept = build(&[
        "<< /Type /Catalog /Pages 2 0 R /Lang (doe-DE) >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << /F9 5 0 R >> >> /Annots [6 0 R] >>",
        &stream(""),
        "<< /Type /Font /Subtype /Type0 /BaseFont /Doe /Encoding /Identity-H /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Doe /CIDSystemInfo << /Registry (Doe) /Ordering (Identity) /Supplement 0 >> >>] >>",
        "<< /Type /Annot /Subtype /Square /Rect [150 150 160 160] /M (D:2024doe) >>",
    ]);
    let terms = ["doe"];
    let areas = [area(0.0, 0.0, 1.0, 1.0)];
    let redaction = Redaction {
        terms: &terms,
        ..plain(&areas)
    };
    assert_eq!(redact(&files(chained), &redaction), Err(Error::TermsLeft));
    let out = redact(&files(kept), &redaction).unwrap();
    assert!(contains(&out, b"(Doe)") && contains(&out, b"2024doe"));
    // Binary data (here a picture's shared JBIG2 data) isn't read as text.
    let binary = build(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /XObject << /Im1 5 0 R >> >> >>",
        &stream("q 10 0 0 10 150 150 cm /Im1 Do Q"),
        "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /DecodeParms << /JBIG2Globals 6 0 R >> /Length 1 >>\nstream\n\x00\nendstream",
        "<< /Length 8 >>\nstream\n\x01\x02doe\x03\x04\x05\nendstream",
    ]);
    assert!(redact(&files(binary), &redaction).is_ok());
}

#[test]
fn removes_a_signature_whose_certificate_names_a_term() {
    let pdf = build(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] /SigFlags 3 >> >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Annots [5 0 R] >>",
        &stream(""),
        "<< /Type /Annot /Subtype /Widget /FT /Sig /T (sig) /Rect [150 10 190 30] /V 6 0 R >>",
        // DER bytes around the signer's name, as in a certificate.
        "<< /Type /Sig /Filter /Adobe.PPKLite /Contents <3082010a0c084a616e6520446f653082> >>",
    ]);
    let terms = ["jane doe"];
    let areas = [area(0.0, 0.0, 1.0, 1.0)];
    let redaction = Redaction {
        terms: &terms,
        ..plain(&areas)
    };
    let out = redact(&files(pdf), &redaction).unwrap();
    assert!(!contains(&out, b"4a616e6520446f65") && !contains(&out, b"Jane Doe"));
}

#[test]
fn searches_attached_files_and_rich_values_but_not_tables_or_configurations() {
    let terms = ["doe"];
    let areas = [area(0.0, 0.0, 1.0, 1.0)];
    let redaction = Redaction {
        terms: &terms,
        ..plain(&areas)
    };
    let pdf = |catalog: &str, page: &str, objects: &[&str]| {
        let mut all = vec![
            format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R {page} >>"
            ),
            stream(""),
        ];
        all.extend(objects.iter().map(|o| o.to_string()));
        build(&all.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let run = |file: Vec<u8>| redact(&files(file), &redaction);
    // An attached file without its optional /Type.
    let untyped = pdf(
        "/Names << /EmbeddedFiles << /Names [(a.txt) 5 0 R] >> >>",
        "",
        &[
            "<< /Type /Filespec /F (a.txt) /EF << /F 6 0 R >> >>",
            "<< /Length 17 >>\nstream\nNotes on Jane Doe\nendstream",
        ],
    );
    assert_eq!(run(untyped), Err(Error::TermsLeft));
    // A rich text value names a term: the field goes.
    let rich = pdf(
        "/AcroForm << /Fields [5 0 R] >>",
        "/Annots [5 0 R]",
        &[
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (f) /V (x) /RV 6 0 R /Rect [150 10 190 30] >>",
            "<< /Length 18 >>\nstream\n<p>Jane Doe</p>   \nendstream",
        ],
    );
    let out = run(rich).unwrap();
    assert!(!contains(&out, b"Jane Doe"));
    // Kept by design: a palette, a layer configuration, a style.
    let kept = pdf(
        "/OCProperties << /OCGs [5 0 R] /D << /Name (Doe review) /ON [5 0 R] >> >>",
        "/Resources << /ColorSpace << /C1 [/Indexed /DeviceRGB 1 (doe...)] >> >> /Annots [6 0 R]",
        &[
            "<< /Type /OCG /Name (Layer one) >>",
            "<< /Type /Annot /Subtype /FreeText /Rect [150 150 190 170] /DA (/Doe 12 Tf) /Contents (Kept) >>",
        ],
    );
    assert!(run(kept).is_ok());
}
