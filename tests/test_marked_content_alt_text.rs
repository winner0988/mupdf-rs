//! Alternate text in inline marked-content property lists (winner0988/Pdf-reader#803):
//! `PdfRedactOptions::remove_marked_content_alt_text`, which the patch in `mupdf-sys/build.rs`
//! implements, and `PdfPage::inline_marked_content_alt_text`, which reads the same content.

use mupdf::pdf::{
    InlineMarkedContentAltText, MarkedContentAltTextKey, MarkedContentAltTextLimits, PdfDocument,
    PdfPage, PdfRedactImageMethod, PdfRedactLineArtMethod, PdfRedactOptions, PdfRedactTextMethod,
    PdfWriteOptions,
};
use mupdf::{Error, Rect};
use mupdf_sys::FZ_ERROR_LIMIT;

/// Never drawn on the page: only ever alternate text.
const ALT: &str = "ALT-SECRET-4711";

/// The redaction options of Pdf-reader's worker, with the new option on.
const STRIP: PdfRedactOptions = PdfRedactOptions {
    black_boxes: true,
    image_method: PdfRedactImageMethod::Pixels,
    line_art: PdfRedactLineArtMethod::RemoveIfTouched,
    text: PdfRedactTextMethod::Remove,
    remove_marked_content_alt_text: true,
};

const KEEP: PdfRedactOptions = PdfRedactOptions {
    remove_marked_content_alt_text: false,
    ..STRIP
};

/// Covers the line drawn at PDF y = 650 (top-down y 142), nothing else.
const AREA: Rect = Rect {
    x0: 60.0,
    y0: 120.0,
    x1: 330.0,
    y1: 150.0,
};

/// A PDF of the objects (object n is `objects[n - 1]`, object 1 the catalog), with a correct
/// cross-reference table.
fn pdf(objects: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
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

/// A form XObject whose resources are Helvetica as `/F1` (object 5) and `extra_resources`.
fn form(content: &str, extra_resources: &str) -> String {
    stream(
        &format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 612 792] \
             /Resources << /Font << /F1 5 0 R >> {extra_resources} >>"
        ),
        content,
    )
}

/// One Letter page with `content`, Helvetica as `/F1` (object 5), `extra_resources`, and
/// `more` as objects 6, 7, ...
fn one_page(content: &str, extra_resources: &str, more: &[String]) -> PdfDocument {
    one_page_with_catalog("", content, extra_resources, more)
}

/// [`one_page`] with `catalog_entries` added to the catalog.
fn one_page_with_catalog(
    catalog_entries: &str,
    content: &str,
    extra_resources: &str,
    more: &[String],
) -> PdfDocument {
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog_entries} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R >> {extra_resources} >> >>"
        ),
        stream("", content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    objects.extend_from_slice(more);
    PdfDocument::from_bytes(&pdf(&objects)).unwrap()
}

/// A public line, `marked` (the marked content under test) and a covered line inside the area.
fn page_content(marked: &str) -> String {
    format!(
        "BT /F1 18 Tf 72 700 Td (Public line one) Tj ET\n\
         {marked}\n\
         BT /F1 18 Tf 72 650 Td (Covered words) Tj ET\n\
         BT /F1 18 Tf 72 600 Td (Public line two) Tj ET\n"
    )
}

fn redact(doc: &PdfDocument, options: PdfRedactOptions) {
    let mut page = doc.load_pdf_page(0).unwrap();
    page.add_redact_annotation(AREA).unwrap();
    assert!(page.redact_with_options(options).unwrap());
}

fn content_of(page: &PdfPage) -> String {
    let contents = page.contents().unwrap().expect("contents");
    String::from_utf8_lossy(&contents.read_stream().unwrap()).into_owned()
}

fn text_of(doc: &PdfDocument) -> String {
    doc.load_page(0)
        .unwrap()
        .to_text_page(mupdf::TextPageFlags::empty())
        .unwrap()
        .to_text()
        .unwrap()
}

/// The whole file as saved with unused objects dropped and nothing compressed, so a string left
/// anywhere in it can be found.
fn saved(doc: &PdfDocument) -> Vec<u8> {
    let mut options = PdfWriteOptions::default();
    options.set_garbage(true);
    options.set_compress(false);
    options.set_compress_images(false);
    options.set_compress_fonts(false);
    let mut bytes = Vec::new();
    doc.write_to_with_options(&mut bytes, options).unwrap();
    bytes
}

fn has(bytes: &[u8], needle: &str) -> bool {
    bytes
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn scan(doc: &PdfDocument) -> Vec<InlineMarkedContentAltText> {
    scan_with(doc, MarkedContentAltTextLimits::default()).unwrap()
}

fn scan_with(
    doc: &PdfDocument,
    limits: MarkedContentAltTextLimits,
) -> Result<Vec<InlineMarkedContentAltText>, Error> {
    let page = doc.load_pdf_page(0).unwrap();
    let scan = page.inline_marked_content_alt_text(limits)?;
    assert_eq!(scan.content_errors, 0);
    Ok(scan.entries)
}

fn found(key: MarkedContentAltTextKey, text: &str, form_depth: u32) -> InlineMarkedContentAltText {
    InlineMarkedContentAltText {
        key,
        text: Some(text.to_owned()),
        form_depth,
    }
}

// `fz_error_type` is `c_int` with MSVC but may be `c_uint` elsewhere.
#[allow(clippy::unnecessary_cast)]
fn assert_limit(result: Result<Vec<InlineMarkedContentAltText>, Error>, message: &str) {
    match result {
        Err(Error::MuPdf(error)) => {
            assert_eq!(error.code, FZ_ERROR_LIMIT as i32, "{}", error.message);
            assert!(error.message.contains(message), "{}", error.message);
        }
        other => panic!("expected a limit error ({message}), got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Removing while redacting
// ---------------------------------------------------------------------------------------------

#[test]
fn inline_bdc_alt_text_is_removed_and_the_other_keys_stay() {
    for key in ["ActualText", "Alt", "E"] {
        // Around a public line, away from the area: the whole page is rewritten.
        let doc = one_page(
            &page_content(&format!(
                "/Span << /MCID 0 /Lang (en-US) /{key} ({ALT}) >> BDC \
                 BT /F1 18 Tf 72 550 Td (Public line three) Tj ET EMC"
            )),
            "",
            &[],
        );
        redact(&doc, STRIP);

        let content = content_of(&doc.load_pdf_page(0).unwrap());
        assert!(
            content.contains("/Span<</MCID 0/Lang(en-US)>>BDC"),
            "{key}: {content}"
        );
        assert!(content.contains("EMC"), "{key}: {content}");
        assert!(!content.contains(ALT), "{key}: {content}");
        assert!(!has(&saved(&doc), ALT), "{key} is gone from the file");

        let text = text_of(&doc);
        assert!(!text.contains("Covered words"), "{text}");
        for public in ["Public line one", "Public line two", "Public line three"] {
            assert!(text.contains(public), "{key}: {public} stays: {text}");
        }
    }
}

/// The control: the same redaction without the option keeps the inline alternate text, so the
/// option is what removes it (and the file search above can find it).
#[test]
fn without_the_option_inline_alt_text_stays() {
    for key in ["ActualText", "Alt", "E"] {
        let doc = one_page(
            &page_content(&format!(
                "/Span << /MCID 0 /{key} ({ALT}) >> BDC \
                 BT /F1 18 Tf 72 550 Td (Public line three) Tj ET EMC"
            )),
            "",
            &[],
        );
        redact(&doc, KEEP);
        let content = content_of(&doc.load_pdf_page(0).unwrap());
        assert!(
            content.contains(&format!("/Span<</MCID 0/{key}({ALT})>>BDC")),
            "{key}: {content}"
        );
        assert!(has(&saved(&doc), ALT));
    }
}

#[test]
fn inline_dp_alt_text_is_removed_and_the_other_keys_stay() {
    let doc = one_page(
        &page_content(&format!(
            "/Span << /ActualText ({ALT}) /Lang (de) >> DP\n\
             /Note << /Alt ({ALT}) /E ({ALT}) >> DP"
        )),
        "",
        &[],
    );
    redact(&doc, STRIP);
    let content = content_of(&doc.load_pdf_page(0).unwrap());
    assert!(content.contains("/Span<</Lang(de)>>DP"), "{content}");
    // An empty property list is still a valid operand.
    assert!(content.contains("/Note<<>>DP"), "{content}");
    assert!(!has(&saved(&doc), ALT));
}

#[test]
fn escaped_key_names_are_removed_too() {
    // `#54` is `T`: the name is /ActualText once read.
    let doc = one_page(
        &page_content(&format!(
            "/Span << /MCID 0 /Actual#54ext ({ALT}) >> BDC \
             BT /F1 18 Tf 72 550 Td (Public line three) Tj ET EMC"
        )),
        "",
        &[],
    );
    redact(&doc, STRIP);
    assert!(!content_of(&doc.load_pdf_page(0).unwrap()).contains(ALT));
    assert!(!has(&saved(&doc), ALT));
}

/// `/Span /MC0 BDC` names a dictionary in `/Resources /Properties`: an object, which the option
/// does not touch (Pdf-reader's worker walks those itself).
#[test]
fn named_property_lists_are_left_alone() {
    let doc = one_page(
        &page_content("/Span /MC0 BDC BT /F1 18 Tf 72 550 Td (Public line three) Tj ET EMC"),
        "/Properties << /MC0 6 0 R >>",
        &[format!("<< /MCID 0 /ActualText ({ALT}) >>")],
    );
    redact(&doc, STRIP);

    let page = doc.load_pdf_page(0).unwrap();
    let content = content_of(&page);
    assert!(content.contains("/MC0"), "{content}");
    assert!(content.contains("BDC"), "{content}");
    let mc0 = page
        .object()
        .get_dict_inheritable("Resources")
        .unwrap()
        .unwrap()
        .get_dict("Properties")
        .unwrap()
        .unwrap()
        .get_dict("MC0")
        .unwrap()
        .unwrap();
    assert_eq!(
        mc0.get_dict("ActualText")
            .unwrap()
            .unwrap()
            .as_string()
            .unwrap(),
        ALT
    );
    assert!(scan(&doc).is_empty(), "the reader skips named lists too");
}

/// A page that draws `/Fm1`, which draws `/Fm2`; each level has its own inline alternate text.
fn nested_forms() -> PdfDocument {
    one_page(
        &page_content(&format!(
            "/P << /MCID 0 /ActualText (page {ALT}) >> BDC \
             BT /F1 18 Tf 72 550 Td (Page text) Tj ET EMC q /Fm1 Do Q"
        )),
        "/XObject << /Fm1 6 0 R >>",
        &[
            form(
                &format!(
                    "/Span << /MCID 1 /Alt (one {ALT}) >> BDC \
                     BT /F1 18 Tf 72 500 Td (Form one) Tj ET EMC q /Fm2 Do Q"
                ),
                "/XObject << /Fm2 7 0 R >>",
            ),
            form(
                &format!(
                    "/Span << /MCID 2 /E (two {ALT}) >> BDC \
                     BT /F1 18 Tf 72 450 Td (Form two) Tj ET EMC"
                ),
                "",
            ),
        ],
    )
}

#[test]
fn forms_the_page_draws_are_rewritten_without_alt_text() {
    let doc = nested_forms();
    assert_eq!(
        scan(&doc),
        vec![
            found(
                MarkedContentAltTextKey::ActualText,
                &format!("page {ALT}"),
                0
            ),
            found(MarkedContentAltTextKey::Alt, &format!("one {ALT}"), 1),
            found(MarkedContentAltTextKey::E, &format!("two {ALT}"), 2),
        ]
    );

    redact(&doc, STRIP);
    assert!(scan(&doc).is_empty());
    let bytes = saved(&doc);
    assert!(!has(&bytes, ALT));
    for mcid in ["/MCID 0", "/MCID 1", "/MCID 2"] {
        assert!(has(&bytes, mcid), "{mcid} stays");
    }
    let text = text_of(&doc);
    assert!(
        text.contains("Form one") && text.contains("Form two"),
        "{text}"
    );
}

/// The reader and the redaction cover the same content: without the option, what the reader
/// finds after the redaction is what it found before.
#[test]
fn without_the_option_the_reader_still_finds_everything_after_redacting() {
    let doc = nested_forms();
    let before = scan(&doc);
    redact(&doc, KEEP);
    assert_eq!(scan(&doc), before);
    assert!(has(&saved(&doc), ALT));
}

#[test]
fn applying_one_redaction_annotation_honours_the_option() {
    for (options, stays) in [(STRIP, false), (KEEP, true)] {
        let doc = one_page(
            &page_content(&format!(
                "/Span << /MCID 0 /ActualText ({ALT}) >> BDC \
                 BT /F1 18 Tf 72 550 Td (Public line three) Tj ET EMC"
            )),
            "",
            &[],
        );
        {
            let mut page = doc.load_pdf_page(0).unwrap();
            let annot = page.add_redact_annotation(AREA).unwrap();
            assert!(annot.apply_redaction_with_options(options).unwrap());
        }
        assert!(!text_of(&doc).contains("Covered words"));
        assert_eq!(has(&saved(&doc), ALT), stays, "{options:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------

#[test]
fn the_reader_reports_keys_text_and_depth_without_changing_the_document() {
    // UTF-16BE with a byte order mark: "Zoë".
    let doc = one_page(
        &page_content(
            "/Span << /MCID 0 /ActualText <FEFF005A006F00EB> /Lang (en) >> BDC EMC\n\
             /Span << /Alt 5 >> DP\n\
             /Span << /MCID 1 >> BDC EMC\n\
             /Span /MC0 BDC EMC\n\
             q /Fm1 Do Q",
        ),
        "/Properties << /MC0 6 0 R >> /XObject << /Fm1 7 0 R >>",
        &[
            format!("<< /ActualText ({ALT}) >>"),
            form("/Span << /E (e.g.) /Alt (sample) >> DP", ""),
        ],
    );
    assert!(!doc.has_unsaved_changes());
    let before = content_of(&doc.load_pdf_page(0).unwrap());

    assert_eq!(
        scan(&doc),
        vec![
            found(MarkedContentAltTextKey::ActualText, "Zoë", 0),
            InlineMarkedContentAltText {
                key: MarkedContentAltTextKey::Alt,
                text: None,
                form_depth: 0,
            },
            // In the order the reader checks the keys of one list: /ActualText, /Alt, /E.
            found(MarkedContentAltTextKey::Alt, "sample", 1),
            found(MarkedContentAltTextKey::E, "e.g.", 1),
        ]
    );
    assert!(!doc.has_unsaved_changes(), "reading changed the document");
    assert_eq!(content_of(&doc.load_pdf_page(0).unwrap()), before);
    assert_eq!(MarkedContentAltTextKey::ActualText.as_str(), "ActualText");
}

#[test]
fn a_form_that_draws_itself_is_read_once_on_the_way_in() {
    // /Fm1 draws itself; /Fm2 and /Fm3 draw each other.
    let doc = one_page(
        "q /Fm1 Do Q q /Fm2 Do Q",
        "/XObject << /Fm1 6 0 R /Fm2 7 0 R >>",
        &[
            form(
                "/Span << /ActualText (one) >> BDC EMC q /Me Do Q",
                "/XObject << /Me 6 0 R >>",
            ),
            form(
                "/Span << /ActualText (two) >> BDC EMC q /Other Do Q",
                "/XObject << /Other 8 0 R >>",
            ),
            form(
                "/Span << /ActualText (three) >> BDC EMC q /Other Do Q",
                "/XObject << /Other 7 0 R >>",
            ),
        ],
    );
    assert_eq!(
        scan(&doc),
        vec![
            found(MarkedContentAltTextKey::ActualText, "one", 1),
            found(MarkedContentAltTextKey::ActualText, "two", 1),
            found(MarkedContentAltTextKey::ActualText, "three", 2),
        ]
    );
}

/// `depth` forms, each drawing the next, each with one finding.
fn chain_of_forms(depth: usize) -> PdfDocument {
    let first = 6;
    let more: Vec<String> = (0..depth)
        .map(|level| {
            let content = format!("/Span << /ActualText (level {}) >> BDC EMC", level + 1);
            if level + 1 < depth {
                form(
                    &format!("{content} q /Next Do Q"),
                    &format!("/XObject << /Next {} 0 R >>", first + level + 1),
                )
            } else {
                form(&content, "")
            }
        })
        .collect();
    one_page(
        "/Span << /ActualText (level 0) >> BDC EMC q /Fm1 Do Q",
        &format!("/XObject << /Fm1 {first} 0 R >>"),
        &more,
    )
}

#[test]
fn nesting_deeper_than_the_limit_fails() {
    let doc = chain_of_forms(3);
    let limits = |max_form_depth| MarkedContentAltTextLimits {
        max_form_depth,
        ..Default::default()
    };
    assert_eq!(scan_with(&doc, limits(3)).unwrap().len(), 4);
    assert_limit(scan_with(&doc, limits(2)), "nested deeper than 2");
    assert_limit(scan_with(&doc, limits(0)), "nested deeper than 0");
}

/// The default depth works all the way down: MuPDF's own stack of `fz_try` levels (256) is
/// not what stops the reader.
#[test]
fn nesting_to_the_default_limit_is_read_and_one_more_fails() {
    let default = MarkedContentAltTextLimits::default().max_form_depth as usize;
    let entries = scan(&chain_of_forms(default));
    assert_eq!(entries.len(), default + 1);
    assert_eq!(entries.last().unwrap().form_depth as usize, default);
    assert_limit(
        scan_with(
            &chain_of_forms(default + 1),
            MarkedContentAltTextLimits::default(),
        ),
        "nested deeper than 32",
    );
}

#[test]
fn drawing_more_forms_than_the_limit_fails() {
    // The same form three times: each time counts.
    let doc = one_page(
        "q /Fm1 Do Q q /Fm1 Do Q q /Fm1 Do Q",
        "/XObject << /Fm1 6 0 R >>",
        &[form("/Span << /Alt (again) >> BDC EMC", "")],
    );
    let limits = |max_forms| MarkedContentAltTextLimits {
        max_forms,
        ..Default::default()
    };
    assert_eq!(scan_with(&doc, limits(3)).unwrap().len(), 3);
    assert_limit(scan_with(&doc, limits(2)), "more than 2 Form XObjects");
}

#[test]
fn more_findings_than_the_limit_fails() {
    let doc = one_page(
        "/Span << /ActualText (a) /Alt (b) /E (c) >> BDC EMC",
        "",
        &[],
    );
    let limits = |max_entries| MarkedContentAltTextLimits {
        max_entries,
        ..Default::default()
    };
    assert_eq!(scan_with(&doc, limits(3)).unwrap().len(), 3);
    assert_limit(scan_with(&doc, limits(2)), "more than 2 alternate texts");
}

#[test]
fn content_errors_are_counted() {
    // /Missing is not in the resources: MuPDF's interpreter skips it as a syntax error.
    let doc = one_page(
        "/Span << /ActualText (before) >> BDC EMC /Missing Do /Span << /Alt (after) >> DP",
        "",
        &[],
    );
    let page = doc.load_pdf_page(0).unwrap();
    let scan = page
        .inline_marked_content_alt_text(MarkedContentAltTextLimits::default())
        .unwrap();
    assert_eq!(scan.content_errors, 1);
    assert_eq!(
        scan.entries,
        vec![
            found(MarkedContentAltTextKey::ActualText, "before", 0),
            found(MarkedContentAltTextKey::Alt, "after", 0),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Where the redaction's walk and the reader's walk could part
// ---------------------------------------------------------------------------------------------

/// A form with inline alternate text around a line of text, then `more_content`.
fn alt_form(more_content: &str, extra_resources: &str) -> String {
    form(
        &format!(
            "/Span << /MCID 5 /ActualText ({ALT}) >> BDC \
             BT /F1 18 Tf 72 500 Td (Form text) Tj ET EMC {more_content}"
        ),
        extra_resources,
    )
}

/// Pages whose forms the redaction copies twice, skips, or finds through other resources than
/// the reader does, and whether the alternate text is left in the file without the option.
fn divergence_samples() -> Vec<(&'static str, PdfDocument, bool)> {
    vec![
        (
            "a form drawn twice",
            one_page(
                &page_content("q /Fm1 Do Q q 1 0 0 1 0 -100 cm /Fm1 Do Q"),
                "/XObject << /Fm1 6 0 R >>",
                &[alt_form("", "")],
            ),
            true,
        ),
        (
            "a form drawn where the clip is empty",
            one_page(
                &page_content("q 0 0 0 0 re W n /Fm1 Do Q"),
                "/XObject << /Fm1 6 0 R >>",
                &[alt_form("", "")],
            ),
            false,
        ),
        (
            "a form in the resources that is never drawn",
            one_page(
                &page_content(""),
                "/XObject << /Fm1 6 0 R >>",
                &[alt_form("", "")],
            ),
            false,
        ),
        (
            "a form drawn inside a layer that is off",
            one_page_with_catalog(
                "/OCProperties << /OCGs [7 0 R] /D << /OFF [7 0 R] >> >>",
                &page_content("/OC /L1 BDC q /Fm1 Do Q EMC"),
                "/XObject << /Fm1 6 0 R >> /Properties << /L1 7 0 R >>",
                &[alt_form("", ""), "<< /Type /OCG /Name (Off) >>".to_owned()],
            ),
            true,
        ),
        (
            // The reader looks /Fm2 up in the page's resources; the redaction copies /Fm1
            // against the resources it is writing.
            "a form without resources that draws another form",
            one_page(
                &page_content("q /Fm1 Do Q"),
                "/XObject << /Fm1 6 0 R /Fm2 7 0 R >>",
                &[
                    stream(
                        "/Type /XObject /Subtype /Form /BBox [0 0 612 792]",
                        "q /Fm2 Do Q",
                    ),
                    alt_form("", ""),
                ],
            ),
            false,
        ),
    ]
}

/// Redacts with `options`, saves, and opens the saved file again: whether the alternate text
/// is anywhere in the file, and what the reader finds on the saved page.
fn left_after_redacting(
    doc: &PdfDocument,
    options: PdfRedactOptions,
) -> (bool, Vec<InlineMarkedContentAltText>) {
    redact(doc, options);
    let bytes = saved(doc);
    let reopened = PdfDocument::from_bytes(&bytes).unwrap();
    (has(&bytes, ALT), scan(&reopened))
}

/// Whatever alternate text the redaction leaves in the file, the reader finds on the saved
/// page; with the option nothing is left.
#[test]
fn what_the_redaction_leaves_the_reader_finds() {
    for (name, doc, _) in divergence_samples() {
        let (in_file, found) = left_after_redacting(&doc, STRIP);
        assert!(!in_file, "{name}: the alternate text is left in the file");
        assert!(found.is_empty(), "{name}: {found:?}");
    }
    // Without the option, the samples that keep the alternate text show the reader finds it.
    for (name, doc, kept) in divergence_samples() {
        let (in_file, found) = left_after_redacting(&doc, KEEP);
        assert_eq!(in_file, kept, "{name}");
        assert_eq!(found.is_empty(), !kept, "{name}: {found:?}");
    }
}

/// MuPDF's redaction copies each form a page draws without a record of the forms it is already
/// inside, so a form that draws itself, or two that draw each other, run it out of exception
/// stack: the redaction fails with or without the option, and nothing is left to save. The
/// reader reads each such form once (above).
// `fz_error_type` is `c_int` with MSVC but may be `c_uint` elsewhere.
#[allow(clippy::unnecessary_cast)]
#[test]
fn forms_that_draw_themselves_make_the_redaction_fail_either_way() {
    for options in [STRIP, KEEP] {
        let samples = [
            one_page(
                &page_content("q /Fm1 Do Q"),
                "/XObject << /Fm1 6 0 R >>",
                &[alt_form("q /Me Do Q", "/XObject << /Me 6 0 R >>")],
            ),
            one_page(
                &page_content("q /Fm1 Do Q"),
                "/XObject << /Fm1 6 0 R >>",
                &[
                    alt_form("q /Other Do Q", "/XObject << /Other 7 0 R >>"),
                    alt_form("q /Other Do Q", "/XObject << /Other 6 0 R >>"),
                ],
            ),
        ];
        for doc in samples {
            let mut page = doc.load_pdf_page(0).unwrap();
            page.add_redact_annotation(AREA).unwrap();
            match page.redact_with_options(options) {
                Err(Error::MuPdf(error)) => {
                    assert_eq!(error.code, FZ_ERROR_LIMIT as i32, "{}", error.message);
                    assert!(
                        error.message.contains("exception stack overflow"),
                        "{}",
                        error.message
                    );
                }
                other => panic!("{options:?}: {other:?}"),
            }
        }
    }
}

/// The known limit: neither the redaction nor the reader goes into a pattern's content
/// (MuPDF's redaction keeps the pattern as it is), so inline alternate text there stays in the
/// file and the reader does not report it.
#[test]
fn a_patterns_content_is_neither_rewritten_nor_read() {
    let pattern = stream(
        "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 \
         /Resources << >>",
        &format!("/Span << /ActualText ({ALT}) >> BDC 0 0 5 5 re f EMC"),
    );
    let doc = one_page(
        &page_content("q /Pattern cs /P1 scn 300 300 50 50 re f Q"),
        "/Pattern << /P1 6 0 R >>",
        &[pattern],
    );
    let (in_file, found) = left_after_redacting(&doc, STRIP);
    assert!(in_file);
    assert!(found.is_empty(), "{found:?}");
}
