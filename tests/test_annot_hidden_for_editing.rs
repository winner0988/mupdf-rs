//! `PdfAnnotation::set_hidden_for_editing` and `is_hidden_for_editing`: MuPDF's in-memory flag
//! that keeps an annotation from being drawn (winner0988/Pdf-reader#445, ADR 0035).

use mupdf::color::AnnotationColor;
use mupdf::pdf::{AnnotationFlags, PdfAnnotation, PdfDocument, PdfPage};
use mupdf::{Colorspace, Error, Matrix, Rect, Size};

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

/// A 200 x 200 page with two square annotations that carry their own appearance: a red one
/// on the left (object 4) and a blue one on the right (object 5).
fn two_annotations() -> Vec<u8> {
    pdf(&[
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [4 0 R 5 0 R] >>".to_owned(),
        "<< /Type /Annot /Subtype /Square /Rect [20 80 80 120] /F 4 /AP << /N 6 0 R >> >>"
            .to_owned(),
        "<< /Type /Annot /Subtype /Square /Rect [120 80 180 120] /F 4 /AP << /N 7 0 R >> >>"
            .to_owned(),
        stream(
            "/Type /XObject /Subtype /Form /BBox [20 80 80 120]",
            "1 0 0 rg 20 80 60 40 re f",
        ),
        stream(
            "/Type /XObject /Subtype /Form /BBox [120 80 180 120]",
            "0 0 1 rg 120 80 60 40 re f",
        ),
    ])
}

/// Whether the page draws something at the centre of the left and the right annotation.
fn drawn(page: &PdfPage) -> [bool; 2] {
    let pixmap = page
        .to_pixmap(&Matrix::IDENTITY, &Colorspace::device_rgb(), false, true)
        .unwrap();
    [50, 150].map(|x| pixmap.pixel(x, 100).unwrap().components() != [255, 255, 255])
}

fn annotations(page: &PdfPage) -> Vec<PdfAnnotation> {
    page.annotations().collect()
}

#[test]
fn a_hidden_annotation_is_not_drawn_until_shown_again() {
    let doc = PdfDocument::from_bytes(&two_annotations()).unwrap();
    let page = doc.load_pdf_page(0).unwrap();
    let mut annots = annotations(&page);
    assert_eq!(annots.len(), 2);
    assert!(!annots[0].is_hidden_for_editing().unwrap());
    assert_eq!(drawn(&page), [true, true]);

    annots[0].set_hidden_for_editing(true).unwrap();
    assert!(annots[0].is_hidden_for_editing().unwrap());
    assert!(!annots[1].is_hidden_for_editing().unwrap());
    assert_eq!(drawn(&page), [false, true]);

    annots[1].set_hidden_for_editing(true).unwrap();
    assert_eq!(drawn(&page), [false, false]);

    annots[0].set_hidden_for_editing(false).unwrap();
    annots[1].set_hidden_for_editing(false).unwrap();
    assert!(!annots[0].is_hidden_for_editing().unwrap());
    assert_eq!(drawn(&page), [true, true]);
}

#[test]
fn the_flag_is_not_written_to_the_file() {
    let doc = PdfDocument::from_bytes(&two_annotations()).unwrap();
    let page = doc.load_pdf_page(0).unwrap();
    let mut annots = annotations(&page);
    let flags = annots[0].flags().unwrap();
    annots[0].set_hidden_for_editing(true).unwrap();

    // The `/F` flags stay as they were, and there is nothing to save.
    assert_eq!(annots[0].flags().unwrap().bits(), flags.bits());
    assert_eq!(flags.bits(), AnnotationFlags::IS_PRINT.bits());
    assert!(!doc.has_unsaved_changes());

    let mut saved = Vec::new();
    doc.write_to(&mut saved).unwrap();
    let reopened = PdfDocument::from_bytes(&saved).unwrap();
    let page = reopened.load_pdf_page(0).unwrap();
    let annots = annotations(&page);
    assert!(!annots[0].is_hidden_for_editing().unwrap());
    assert_eq!(
        annots[0].flags().unwrap().bits(),
        AnnotationFlags::IS_PRINT.bits()
    );
    assert_eq!(drawn(&page), [true, true]);
}

#[test]
fn the_flag_lives_as_long_as_the_loaded_page() {
    let doc = PdfDocument::from_bytes(&two_annotations()).unwrap();
    let page = doc.load_pdf_page(0).unwrap();
    let mut annots = annotations(&page);
    annots[0].set_hidden_for_editing(true).unwrap();

    // While the page is loaded, loading it again gives the same page, flag and all.
    let again = doc.load_pdf_page(0).unwrap();
    assert!(annotations(&again)[0].is_hidden_for_editing().unwrap());
    assert_eq!(drawn(&again), [false, true]);

    // Once every handle to the page (annotations keep their page) is gone, a new load starts
    // with every annotation shown.
    drop(annots);
    drop(page);
    drop(again);
    let reloaded = doc.load_pdf_page(0).unwrap();
    assert!(!annotations(&reloaded)[0].is_hidden_for_editing().unwrap());
    assert_eq!(drawn(&reloaded), [true, true]);
}

#[test]
fn an_annotation_made_in_memory_can_be_hidden() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(200.0, 200.0)).unwrap();
    let mut square = page
        .add_square_annotation(Rect::new(20.0, 80.0, 80.0, 120.0))
        .unwrap();
    square
        .set_interior_color(AnnotationColor::Rgb {
            red: 1.0,
            green: 0.0,
            blue: 0.0,
        })
        .unwrap();
    square.update().unwrap();
    let left = |page: &PdfPage| drawn(page)[0];
    assert!(left(&page));

    square.set_hidden_for_editing(true).unwrap();
    assert!(!left(&page));
    square.set_hidden_for_editing(false).unwrap();
    assert!(left(&page));
}

#[test]
fn a_detached_annotation_is_an_error() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(200.0, 200.0)).unwrap();
    let mut redaction = page
        .add_redact_annotation(Rect::new(10.0, 10.0, 30.0, 30.0))
        .unwrap();
    page.apply_redactions().unwrap();

    for result in [
        redaction.set_hidden_for_editing(true),
        redaction.is_hidden_for_editing().map(|_| ()),
    ] {
        assert!(matches!(
            result,
            Err(Error::InvalidArgument(message)) if message.contains("no longer attached")
        ));
    }
}
