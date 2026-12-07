//! The entries of a layer configuration's UI: `PdfDocument::count_layer_config_ui`,
//! `layer_config_ui_info` and `toggle_layer_config_ui` (winner0988/Pdf-reader#442).

use mupdf::pdf::{LayerConfigUiEntry, LayerConfigUiType, PdfDocument};
use mupdf::{Colorspace, Error, Matrix};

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

/// The names of the five layers, objects 5 to 9. The fourth is UTF-16BE: 中文.
const LAYER_NAMES: [&str; 5] = [
    "(Base map)",
    "(Roads)",
    "(English)",
    "<FEFF4E2D6587>",
    "(Watermark)",
];

/// The x of the centre of the square that layer `k` (object `5 + k`) paints.
fn square_centre(k: usize) -> i32 {
    25 + 40 * k as i32
}

/// A 200 x 200 page on which each of the five layers (objects 5 to 9) paints a blue square in
/// a row, the left one first, with the catalog's `/OCProperties` given.
fn layered(oc_properties: &str, more: &[String]) -> Vec<u8> {
    let mut content = String::new();
    for k in 0..LAYER_NAMES.len() {
        content.push_str(&format!(
            "/OC /L{} BDC 0 0 1 rg {} 85 30 30 re f EMC\n",
            5 + k,
            10 + 40 * k
        ));
    }
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {oc_properties} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R \
         /Resources << /Properties << /L5 5 0 R /L6 6 0 R /L7 7 0 R /L8 8 0 R /L9 9 0 R >> >> >>"
            .to_owned(),
        stream("", &content),
    ];
    for name in LAYER_NAMES {
        objects.push(format!("<< /Type /OCG /Name {name} >>"));
    }
    objects.extend_from_slice(more);
    pdf(&objects)
}

/// Labels, a nested group, a radio group and a locked layer:
///
/// ```text
/// 0 Maps          label
/// 1   Base map    check box, on
/// 2   Roads       check box, off
/// 3 English       radio button, on
/// 4 中文          radio button, off (same group)
/// 5 Watermark     check box, on, locked
/// ```
const OC_PROPERTIES: &str = "/OCProperties << /OCGs [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] \
     /D << /Order [[(Maps) 5 0 R 6 0 R] 7 0 R 8 0 R 9 0 R] /OFF [6 0 R 8 0 R] \
     /RBGroups [[7 0 R 8 0 R]] /Locked [9 0 R] >> >>";

fn sample() -> PdfDocument {
    PdfDocument::from_bytes(&layered(OC_PROPERTIES, &[])).unwrap()
}

fn entry(
    text: &str,
    depth: u32,
    kind: LayerConfigUiType,
    selected: bool,
    locked: bool,
) -> LayerConfigUiEntry {
    LayerConfigUiEntry {
        text: text.to_owned(),
        depth,
        kind,
        selected,
        locked,
    }
}

fn entries(doc: &PdfDocument) -> Vec<LayerConfigUiEntry> {
    (0..doc.count_layer_config_ui().unwrap())
        .map(|ui| doc.layer_config_ui_info(ui).unwrap())
        .collect()
}

/// Which of the five squares the rendered page shows.
fn shown(doc: &PdfDocument) -> [bool; 5] {
    let page = doc.load_pdf_page(0).unwrap();
    let pixmap = page
        .to_pixmap(&Matrix::IDENTITY, &Colorspace::device_rgb(), false, true)
        .unwrap();
    std::array::from_fn(|k| {
        let pixel = pixmap.pixel(square_centre(k), 100).unwrap();
        match pixel.components() {
            [0, 0, 255] => true,
            [255, 255, 255] => false,
            other => panic!("square {k} is neither blue nor white: {other:?}"),
        }
    })
}

fn assert_invalid_argument<T: std::fmt::Debug>(result: Result<T, Error>) {
    match result {
        Err(Error::InvalidArgument(message)) => assert!(message.contains("out of range")),
        other => panic!("expected an out-of-range error, got {other:?}"),
    }
}

#[test]
fn entries_follow_order_rbgroups_and_locked() {
    use LayerConfigUiType::{Checkbox, Label, Radiobox};

    let doc = sample();
    assert_eq!(doc.count_layer_config_ui().unwrap(), 6);
    assert_eq!(
        entries(&doc),
        [
            entry("Maps", 0, Label, false, true),
            entry("Base map", 1, Checkbox, true, false),
            entry("Roads", 1, Checkbox, false, false),
            entry("English", 0, Radiobox, true, false),
            entry("中文", 0, Radiobox, false, false),
            entry("Watermark", 0, Checkbox, true, true),
        ]
    );
    // The page draws what the entries say: `/OFF` hides Roads and 中文.
    assert_eq!(shown(&doc), [true, false, true, false, true]);
}

#[test]
fn toggling_a_check_box_changes_the_rendering_but_not_the_file() {
    let mut doc = sample();
    let before = entries(&doc);

    doc.toggle_layer_config_ui(2).unwrap(); // Roads on
    assert!(doc.layer_config_ui_info(2).unwrap().selected);
    assert_eq!(shown(&doc), [true, true, true, false, true]);

    doc.toggle_layer_config_ui(1).unwrap(); // Base map off
    assert!(!doc.layer_config_ui_info(1).unwrap().selected);
    assert_eq!(shown(&doc), [false, true, true, false, true]);

    doc.toggle_layer_config_ui(1).unwrap(); // and on again
    assert_eq!(shown(&doc), [true, true, true, false, true]);

    // Only MuPDF's memory changed: nothing to save, and the saved file has the old state.
    assert!(!doc.has_unsaved_changes());
    let mut saved = Vec::new();
    doc.write_to(&mut saved).unwrap();
    let reopened = PdfDocument::from_bytes(&saved).unwrap();
    assert_eq!(entries(&reopened), before);
    assert_eq!(shown(&reopened), [true, false, true, false, true]);
}

#[test]
fn a_radio_button_turns_the_rest_of_its_group_off() {
    let mut doc = sample();

    doc.toggle_layer_config_ui(4).unwrap(); // 中文 on, so English off
    let after: Vec<_> = entries(&doc).iter().map(|e| e.selected).collect();
    assert_eq!(after, [false, true, false, false, true, true]);
    assert_eq!(shown(&doc), [true, false, false, true, true]);

    doc.toggle_layer_config_ui(3).unwrap(); // English on, so 中文 off
    assert_eq!(shown(&doc), [true, false, true, false, true]);

    // Toggling the one that is on leaves the whole group off, as MuPDF does.
    doc.toggle_layer_config_ui(3).unwrap();
    assert_eq!(shown(&doc), [true, false, false, false, true]);
}

#[test]
fn labels_and_locked_layers_do_not_toggle() {
    let mut doc = sample();
    let before = entries(&doc);

    doc.toggle_layer_config_ui(0).unwrap(); // the label
    doc.toggle_layer_config_ui(5).unwrap(); // the locked Watermark
    assert_eq!(entries(&doc), before);
    assert_eq!(shown(&doc), [true, false, true, false, true]);
}

#[test]
fn an_index_out_of_range_is_an_error_and_changes_nothing() {
    let mut doc = sample();
    let before = entries(&doc);

    for ui in [6, 7, i32::MAX as usize, i32::MAX as usize + 1, usize::MAX] {
        assert_invalid_argument(doc.layer_config_ui_info(ui));
        assert_invalid_argument(doc.toggle_layer_config_ui(ui));
    }
    assert_eq!(entries(&doc), before);
    assert_eq!(shown(&doc), [true, false, true, false, true]);
}

#[test]
fn documents_without_a_ui_have_no_entries() {
    // No optional content at all.
    let plain = PdfDocument::from_bytes(&layered("", &[])).unwrap();
    // Layers but no `/Order`: MuPDF lists nothing.
    let no_order = PdfDocument::from_bytes(&layered(
        "/OCProperties << /OCGs [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] /D << /OFF [6 0 R] >> >>",
        &[],
    ))
    .unwrap();
    // No default configuration: MuPDF ignores the broken optional content.
    let broken = PdfDocument::from_bytes(&layered(
        "/OCProperties << /OCGs [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] >>",
        &[],
    ))
    .unwrap();

    for mut doc in [plain, no_order, broken] {
        assert_eq!(doc.count_layer_config_ui().unwrap(), 0);
        assert_invalid_argument(doc.layer_config_ui_info(0));
        assert_invalid_argument(doc.toggle_layer_config_ui(0));
        // The page still renders.
        shown(&doc);
    }
}

#[test]
fn an_order_that_contains_itself_ends() {
    // `/Order` is object 10, an array that holds Base map and itself. MuPDF follows the inner
    // reference once and stops at the cycle, so Base map is listed twice.
    let doc = PdfDocument::from_bytes(&layered(
        "/OCProperties << /OCGs [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] /D << /Order 10 0 R >> >>",
        &["[5 0 R 10 0 R]".to_owned()],
    ))
    .unwrap();
    let listed = entries(&doc);
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|e| e.text == "Base map" && e.selected));

    let mut doc = doc;
    doc.toggle_layer_config_ui(1).unwrap();
    assert!(entries(&doc).iter().all(|e| !e.selected));
    assert_eq!(shown(&doc), [false, true, true, true, true]);
}
