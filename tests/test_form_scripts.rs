//! Safe wrappers for PDF form field JavaScript events and document events
//! (`PdfDocument::field_event_keystroke`, `field_event_format`, `field_event_validate`,
//! `field_event_calculate`, `set_doc_event_handler`, `clear_doc_event_handler`), for
//! winner0988/Pdf-reader#907 and #238 (ADR 0021).

use std::cell::RefCell;
use std::rc::Rc;

use mupdf::pdf::{
    KeystrokeEvent, KeystrokeEventResult, PdfDocEvent, PdfDocument, PdfObject, ValidateEventResult,
};
use mupdf::Error;

/// Builds a minimal valid PDF from 1-based object bodies (object 1 is `/Root`).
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

/// Escapes a JS snippet for use inside a PDF literal string `(...)`.
fn pdf_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('(');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out.push(')');
    out
}

/// Builds a 1-page PDF with one text field (object 4) having the given name, value, and `/AA` dict body.
fn single_field_pdf(name: &str, value: &str, aa_entries: &str) -> PdfDocument {
    let aa = if aa_entries.is_empty() {
        String::new()
    } else {
        format!("/AA << {aa_entries} >>")
    };
    let bytes = pdf(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] >> >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>".to_owned(),
        format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T {} /V {} /Rect [10 10 200 30] {aa} >>",
            pdf_literal(name),
            pdf_literal(value),
        ),
    ]);
    PdfDocument::from_bytes(&bytes).expect("open single-field PDF")
}

/// Returns the indirect reference to the first field in `/AcroForm/Fields`.
fn first_field_ref(doc: &PdfDocument) -> PdfObject {
    doc.catalog()
        .unwrap()
        .get_dict("AcroForm")
        .unwrap()
        .unwrap()
        .get_dict("Fields")
        .unwrap()
        .unwrap()
        .get_array(0)
        .unwrap()
        .unwrap()
}

fn field_value(field: &PdfObject) -> String {
    field
        .get_dict("V")
        .unwrap()
        .map(|v| v.as_string().unwrap())
        .unwrap_or_default()
}

fn assert_all_field_events_fail(doc: &mut PdfDocument, obj: &PdfObject, label: &str) {
    assert!(
        matches!(
            doc.field_event_keystroke(
                obj,
                KeystrokeEvent {
                    value: "1",
                    change: "2",
                    sel_start: 1,
                    sel_end: 1,
                    will_commit: false,
                },
            ),
            Err(Error::MuPdf(_))
        ),
        "{label}: keystroke should return Error::MuPdf"
    );
    assert!(
        matches!(doc.field_event_format(obj), Err(Error::MuPdf(_))),
        "{label}: format should return Error::MuPdf"
    );
    assert!(
        matches!(doc.field_event_validate(obj, "12"), Err(Error::MuPdf(_))),
        "{label}: validate should return Error::MuPdf"
    );
    assert!(
        matches!(doc.field_event_calculate(obj), Err(Error::MuPdf(_))),
        "{label}: calculate should return Error::MuPdf"
    );
}

#[test]
fn non_field_and_deleted_objects_return_errors_without_crashing() {
    let mut doc = single_field_pdf("f1", "hello", "");
    doc.enable_js().unwrap();

    // Primitive objects are not form fields.
    assert_all_field_events_fail(&mut doc, &PdfObject::new_null(), "null");
    assert_all_field_events_fail(&mut doc, &PdfObject::new_int(42).unwrap(), "int");
    assert_all_field_events_fail(&mut doc, &PdfObject::new_string("abc").unwrap(), "string");

    // Non-field dictionaries in the same document (catalog, page, empty dict).
    let catalog = doc.catalog().unwrap();
    assert_all_field_events_fail(&mut doc, &catalog, "catalog");
    let page_obj = doc.find_page(0).unwrap();
    assert_all_field_events_fail(&mut doc, &page_obj, "page");
    let empty_dict = doc.new_dict().unwrap();
    assert_all_field_events_fail(&mut doc, &empty_dict, "empty dict");

    // A valid field from a different document must be rejected.
    let other_doc = single_field_pdf("other", "1", "");
    let other_field = first_field_ref(&other_doc);
    assert_all_field_events_fail(&mut doc, &other_field, "cross-document field");

    // A deleted field (both via its indirect ref and via a resolved object kept beforehand).
    let field_ref = first_field_ref(&doc);
    let field_num = field_ref.as_indirect().unwrap();
    let field_resolved = doc.xref_object(field_num).unwrap().unwrap();
    doc.delete_object(field_num).unwrap();
    assert_all_field_events_fail(&mut doc, &field_ref, "deleted field indirect ref");
    assert_all_field_events_fail(&mut doc, &field_resolved, "deleted field resolved obj");
}

#[cfg(feature = "js")]
#[test]
fn calculation_form_sums_15_and_25_to_40_and_formats_to_40_00() {
    let calc_js = pdf_literal(r#"AFSimple_Calculate("SUM", new Array("num1", "num2"));"#);
    let fmt_js = pdf_literal(r#"AFNumber_Format(2, 0, 0, 0, "", false);"#);
    let bytes = pdf(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R] /CO [6 0 R] >> >>"
            .to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R 5 0 R 6 0 R] >>"
            .to_owned(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (num1) /V (15) /Rect [10 10 100 30] >>"
            .to_owned(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (num2) /V (25) /Rect [10 40 100 60] >>"
            .to_owned(),
        format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (total) /V (0) /Rect [10 70 100 90] \
             /AA << /C << /S /JavaScript /JS {calc_js} >> /F << /S /JavaScript /JS {fmt_js} >> >> >>"
        ),
    ]);

    let mut doc = PdfDocument::from_bytes(&bytes).unwrap();
    doc.enable_js().unwrap();
    assert!(doc.is_js_supported().unwrap());

    let fields = doc
        .catalog()
        .unwrap()
        .get_dict("AcroForm")
        .unwrap()
        .unwrap()
        .get_dict("Fields")
        .unwrap()
        .unwrap();
    let num1 = fields.get_array(0).unwrap().unwrap();
    let total = fields.get_array(2).unwrap().unwrap();

    // Field without /AA/F returns None.
    assert_eq!(doc.field_event_format(&num1).unwrap(), None);

    // 15 + 25 = 40, formatted as "40.00".
    doc.field_event_calculate(&total).unwrap();
    assert_eq!(field_value(&total), "40");
    assert_eq!(
        doc.field_event_format(&total).unwrap().as_deref(),
        Some("40.00")
    );
}

#[cfg(feature = "js")]
#[test]
fn keystroke_and_validate_reject_invalid_input_and_return_script_edits() {
    let k_js = pdf_literal(
        "if (/[^0-9]/.test(event.change)) { event.rc = false; } \
         else if (event.change === '0') { event.change = '00'; }",
    );
    let v_js = pdf_literal(
        "var n = Number(event.value); \
         if (isNaN(n) || n < 0 || n > 100) { event.rc = false; } \
         else { event.value = String(n); }",
    );
    let mut doc = single_field_pdf(
        "score",
        "10",
        &format!("/K << /S /JavaScript /JS {k_js} >> /V << /S /JavaScript /JS {v_js} >>"),
    );
    doc.enable_js().unwrap();
    let field = first_field_ref(&doc);

    // Keystroke: non-digit rejected.
    let rejected_k = doc
        .field_event_keystroke(
            &field,
            KeystrokeEvent {
                value: "10",
                change: "x",
                sel_start: 2,
                sel_end: 2,
                will_commit: false,
            },
        )
        .unwrap();
    assert_eq!(
        rejected_k,
        KeystrokeEventResult {
            accepted: false,
            new_change: None,
            new_value: None,
            sel_start: 2,
            sel_end: 2,
        }
    );

    // Keystroke: digit '0' accepted and rewritten to '00'.
    let rewritten_k = doc
        .field_event_keystroke(
            &field,
            KeystrokeEvent {
                value: "1",
                change: "0",
                sel_start: 1,
                sel_end: 1,
                will_commit: false,
            },
        )
        .unwrap();
    assert_eq!(
        rewritten_k,
        KeystrokeEventResult {
            accepted: true,
            new_change: Some("00".to_owned()),
            new_value: Some("1".to_owned()),
            sel_start: 1,
            sel_end: 1,
        }
    );

    // Validate: out-of-range rejected.
    let rejected_v = doc.field_event_validate(&field, "150").unwrap();
    assert_eq!(
        rejected_v,
        ValidateEventResult {
            accepted: false,
            new_value: None,
        }
    );

    // Validate: valid number accepted and normalized ("042" -> "42").
    let accepted_v = doc.field_event_validate(&field, "042").unwrap();
    assert_eq!(
        accepted_v,
        ValidateEventResult {
            accepted: true,
            new_value: Some("42".to_owned()),
        }
    );
}

#[cfg(feature = "js")]
#[test]
fn doc_events_become_fixed_enum_variants_with_no_side_effects() {
    let js = pdf_literal(
        "app.alert('hello'); \
         this.print(); \
         app.launchURL('https://example.invalid/', true); \
         this.mailDoc(false, 'a@example.invalid', '', '', 'subj', 'body'); \
         app.execMenuItem('Quit'); \
         try { this.submitForm('https://example.invalid/submit'); } catch (e) {}",
    );
    let mut doc = single_field_pdf("events", "ok", &format!("/C << /S /JavaScript /JS {js} >>"));

    let seen: Rc<RefCell<Vec<PdfDocEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    doc.set_doc_event_handler(move |event| {
        seen_cb.borrow_mut().push(event);
    })
    .unwrap();

    doc.enable_js().unwrap();
    let field = first_field_ref(&doc);
    doc.field_event_calculate(&field).unwrap();

    // MuPDF 1.28.7's JS DOM dispatches Alert, Print, LaunchUrl, MailDoc, and ExecMenuItem;
    // `Doc.submitForm` is not exposed by MuPDF's `pdf-js.c` (so calling it has no effect and
    // throws a JS TypeError caught above). The C trampoline mapping for
    // `PDF_DOCUMENT_EVENT_SUBMIT -> PdfDocEvent::Submit` is also verified in unit tests.
    assert_eq!(
        *seen.borrow(),
        vec![
            PdfDocEvent::Alert,
            PdfDocEvent::Print,
            PdfDocEvent::LaunchUrl,
            PdfDocEvent::MailDoc,
            PdfDocEvent::ExecMenuItem,
        ]
    );

    // Clearing the handler stops further notifications.
    seen.borrow_mut().clear();
    doc.clear_doc_event_handler().unwrap();
    doc.field_event_calculate(&field).unwrap();
    assert!(seen.borrow().is_empty());
}

#[cfg(feature = "js")]
#[test]
fn panicking_doc_event_handler_is_caught_and_reported_as_mupdf_abort() {
    // Even if the script tries to swallow the exception with try/catch, the panic flag
    // turns the call into an Error::MuPdf(FZ_ERROR_ABORT) without unwinding into C.
    let js = pdf_literal("try { app.alert('boom'); } catch (e) {}");
    let mut doc = single_field_pdf(
        "panic_cb",
        "ok",
        &format!("/C << /S /JavaScript /JS {js} >>"),
    );

    doc.set_doc_event_handler(|_event| {
        panic!("handler panic must be caught");
    })
    .unwrap();

    doc.enable_js().unwrap();
    let field = first_field_ref(&doc);
    let err = doc.field_event_calculate(&field).unwrap_err();
    assert!(
        matches!(err, Error::MuPdf(ref e) if e.message.contains("panicked")),
        "expected Error::MuPdf for panicked callback, got {err:?}"
    );

    // After replacing the handler, the document stays usable.
    let seen: Rc<RefCell<Vec<PdfDocEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    doc.set_doc_event_handler(move |event| seen_cb.borrow_mut().push(event))
        .unwrap();
    doc.field_event_calculate(&field).unwrap();
    assert_eq!(*seen.borrow(), vec![PdfDocEvent::Alert]);
}

#[cfg(feature = "js")]
#[test]
fn script_exception_syntax_error_and_infinite_loop_terminate_safely_without_crashing() {
    // MuPDF's `pdf_js_execute` (called by `pdf_field_event_*`) catches JS syntax errors,
    // thrown exceptions, and `PDF_JS_LIMIT_RUNTIME` inside mujs rather than calling `fz_throw`.
    // Verify each terminates promptly without crashing, leaves the field unchanged, and keeps
    // the document usable.
    let cases = [
        (
            "runtime exception",
            "throw new Error('boom'); event.value = 'mutated';",
        ),
        ("syntax error", "function ( { @@@"),
        ("infinite loop", "while (true) {} event.value = 'mutated';"),
    ];

    for (label, script) in cases {
        let js = pdf_literal(script);
        let mut doc = single_field_pdf(
            "bad",
            "initial",
            &format!("/C << /S /JavaScript /JS {js} >>"),
        );
        doc.enable_js().unwrap();
        let field = first_field_ref(&doc);

        let start = std::time::Instant::now();
        doc.field_event_calculate(&field)
            .unwrap_or_else(|e| panic!("{label}: unexpected MuPDF error: {e:?}"));
        let elapsed = start.elapsed();

        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "{label}: took too long ({elapsed:?})"
        );
        assert_eq!(
            field_value(&field),
            "initial",
            "{label}: field value must stay unchanged"
        );
    }
}

#[cfg(not(feature = "js"))]
#[test]
fn without_js_feature_all_apis_compile_and_return_noop_results() {
    let calc_js = pdf_literal("event.value = 'changed';");
    let fmt_js = pdf_literal("event.value = 'formatted';");
    let k_js = pdf_literal("event.rc = false;");
    let v_js = pdf_literal("event.rc = false;");
    let mut doc = single_field_pdf(
        "f1",
        "initial",
        &format!(
            "/C << /S /JavaScript /JS {calc_js} >> \
             /F << /S /JavaScript /JS {fmt_js} >> \
             /K << /S /JavaScript /JS {k_js} >> \
             /V << /S /JavaScript /JS {v_js} >>"
        ),
    );

    let seen: Rc<RefCell<Vec<PdfDocEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    doc.set_doc_event_handler(move |event| seen_cb.borrow_mut().push(event))
        .unwrap();

    doc.enable_js().unwrap();
    assert!(!doc.is_js_supported().unwrap());

    let field = first_field_ref(&doc);

    doc.field_event_calculate(&field).unwrap();
    assert_eq!(field_value(&field), "initial");

    assert_eq!(doc.field_event_format(&field).unwrap(), None);

    let k = doc
        .field_event_keystroke(
            &field,
            KeystrokeEvent {
                value: "initial",
                change: "x",
                sel_start: 7,
                sel_end: 7,
                will_commit: false,
            },
        )
        .unwrap();
    assert_eq!(
        k,
        KeystrokeEventResult {
            accepted: true,
            new_change: Some("x".to_owned()),
            new_value: Some("initial".to_owned()),
            sel_start: 7,
            sel_end: 7,
        }
    );

    let v = doc.field_event_validate(&field, "next").unwrap();
    assert_eq!(
        v,
        ValidateEventResult {
            accepted: true,
            new_value: None,
        }
    );

    doc.clear_doc_event_handler().unwrap();
    assert!(seen.borrow().is_empty());
}

/// The text the field shows once its format script `script` has run.
#[cfg(feature = "js")]
fn formatted(script: &str) -> Option<String> {
    let format = pdf_literal(script);
    let mut doc = single_field_pdf("f1", "1", &format!("/F << /S /JavaScript /JS {format} >>"));
    doc.enable_js().unwrap();
    let field = first_field_ref(&doc);
    doc.field_event_format(&field).unwrap()
}

/// MuJS recursed once per object of the prototype chain here, and this chain overflowed the stack
/// (CVE-2026-150743). The inherited names still come in the order they had before.
#[cfg(feature = "js")]
#[test]
fn for_in_walks_a_long_prototype_chain() {
    assert_eq!(
        formatted(
            "var o = { a: 1 };\n\
             for (var i = 0; i < 100000; ++i) o = Object.create(o);\n\
             o.b = 2;\n\
             var names = '';\n\
             for (var k in o) names += k;\n\
             event.value = names;"
        )
        .as_deref(),
        Some("ab")
    );
    assert_eq!(
        formatted(
            "var o = Object.create({ a: 1, hidden: 1 });\n\
             o.b = 2; o.hidden = 3;\n\
             var names = [];\n\
             for (var k in o) names.push(k + '=' + o[k]);\n\
             event.value = names.sort().join(' ');"
        )
        .as_deref(),
        Some("a=1 b=2 hidden=3")
    );
}

/// Numbers that are no index, out of the range of int among them (CVE-2026-88362), name a
/// property like any other.
#[cfg(feature = "js")]
#[test]
fn numbers_out_of_range_are_no_array_index() {
    assert_eq!(
        formatted(
            "var a = [7, 8];\n\
             var keys = [1e300, -1e300, 4294967296, 2147483648, -2147483649, -1, 0.5, 0/0, 1/0];\n\
             var ok = 0;\n\
             for (var i = 0; i < keys.length; ++i) {\n\
               if (a[keys[i]] === undefined) ++ok;\n\
               a[keys[i]] = i;\n\
               if (a[keys[i]] === i && a[String(keys[i])] === i) ++ok;\n\
             }\n\
             event.value = ok + ' ' + a[0] + ' ' + a[1];"
        )
        .as_deref(),
        Some("18 7 8")
    );
}

/// A function given to `replace` gets every group, also one that did not match (MuJS gives it as
/// an empty string).
#[cfg(feature = "js")]
#[test]
fn replace_passes_every_group() {
    assert_eq!(
        formatted(
            "var seen = '';\n\
             var out = 'ac-abc'.replace(/(a)(b)?(c)/g, function () {\n\
               seen += arguments.length + ':' + arguments[2] + ' ';\n\
               return arguments[3];\n\
             });\n\
             event.value = seen + out;"
        )
        .as_deref(),
        Some("6: 6:b c-c")
    );
    // As many groups as an expression may have.
    assert_eq!(
        formatted(
            "event.value = 'abcdefghijklmno'.replace(\n\
               /(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)(l)(m)(n)(o)/,\n\
               function () { return arguments.length + arguments[15]; });"
        )
        .as_deref(),
        Some("18o")
    );
}

/// Labelled jumps and arrays that become objects still work.
#[cfg(feature = "js")]
#[test]
fn labelled_jumps_and_converted_arrays_work() {
    assert_eq!(
        formatted(
            "var n = 0;\n\
             outer: for (var i = 0; i < 5; ++i) {\n\
               for (var j = 0; j < 5; ++j) {\n\
                 if (j == 1) continue outer;\n\
                 if (i == 3) break outer;\n\
                 ++n;\n\
               }\n\
             }\n\
             var a = [1, 2, 3]; a.name = 'x'; a[1000] = 4; a.first = a[0];\n\
             event.value = [n, a.length, a.name, a[2], a[1000], a.first].join(' ');"
        )
        .as_deref(),
        Some("3 1001 x 3 4 1")
    );
}
