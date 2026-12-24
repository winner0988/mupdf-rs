use mupdf::drawing::{DrawingItem, DrawingType};
use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::{LineCap, LineJoin, Rect, Size};

fn assert_near(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() <= 1e-4,
        "actual={actual}, expected={expected}"
    );
}

fn assert_rect_near(actual: Rect, expected: Rect) {
    assert_near(actual.x0, expected.x0);
    assert_near(actual.y0, expected.y0);
    assert_near(actual.x1, expected.x1);
    assert_near(actual.y1, expected.y1);
}

#[test]
fn extracts_fill_stroke_rect_and_stroked_line() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(300.0, 300.0)).unwrap();
    page.insert_contents(
        &mut doc,
        b"q\n1 0 0 RG\n1 1 0 rg\n2 w\n10 20 100 50 re\nB\nQ\n\
          q\n0 0 1 RG\n3 w\n[3 2] 1 d\n20 100 m\n80 100 l\nS\nQ\n",
        true,
    )
    .unwrap();

    let drawings = page.drawings().unwrap();
    assert_eq!(drawings.len(), 2, "drawings: {drawings:#?}");

    let rect_drawing = drawings
        .iter()
        .find(|drawing| {
            matches!(
                drawing.items.as_slice(),
                [DrawingItem::Rect {
                    rect: _,
                    orientation: _
                }]
            )
        })
        .expect("missing rectangle drawing");
    assert_eq!(rect_drawing.drawing_type, DrawingType::FillStroke);
    assert_eq!(rect_drawing.color, Some([1.0, 0.0, 0.0]));
    assert_eq!(rect_drawing.fill, Some([1.0, 1.0, 0.0]));
    assert_eq!(rect_drawing.seqno, 0);
    assert_eq!(rect_drawing.width, Some(2.0));
    assert_eq!(
        rect_drawing.line_cap,
        Some((LineCap::Butt, LineCap::Butt, LineCap::Butt))
    );
    assert_eq!(rect_drawing.line_join, Some(LineJoin::Miter));
    assert_eq!(rect_drawing.close_path, Some(false));
    assert_eq!(rect_drawing.fill_opacity, Some(1.0));
    assert_eq!(rect_drawing.stroke_opacity, Some(1.0));
    let [DrawingItem::Rect { rect, orientation }] = rect_drawing.items.as_slice() else {
        unreachable!();
    };
    assert_rect_near(*rect, Rect::new(10.0, 230.0, 110.0, 280.0));
    assert_eq!(*orientation, 1);

    let line_drawing = drawings
        .iter()
        .find(|drawing| matches!(drawing.items.as_slice(), [DrawingItem::Line(_, _)]))
        .expect("missing line drawing");
    assert_eq!(line_drawing.drawing_type, DrawingType::Stroke);
    assert_eq!(line_drawing.color, Some([0.0, 0.0, 1.0]));
    assert_eq!(line_drawing.seqno, 2);
    assert_eq!(line_drawing.close_path, Some(false));
    assert_eq!(line_drawing.width, Some(3.0));
    let dashes = line_drawing.dashes.as_ref().expect("missing dashes");
    assert_eq!(dashes.dashes.len(), 2);
    assert_near(dashes.dashes[0], 3.0);
    assert_near(dashes.dashes[1], 2.0);
    assert_near(dashes.phase, 1.0);
    let [DrawingItem::Line(start, end)] = line_drawing.items.as_slice() else {
        unreachable!();
    };
    assert_near(start.x, 20.0);
    assert_near(start.y, 200.0);
    assert_near(end.x, 80.0);
    assert_near(end.y, 200.0);
}

#[test]
fn preserves_close_path_and_detects_quads() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(100.0, 100.0)).unwrap();
    page.insert_contents(
        &mut doc,
        b"q\n0 1 0 rg\n10 10 m\n50 10 l\n50 50 l\nf\nQ\n\
          q\n0 1 0 rg\n10 60 m\n50 60 l\n50 90 l\nh\nf\nQ\n\
          q\n0 0 1 RG\n10 10 m\n40 20 l\n50 60 l\n5 45 l\n10.00001 10.00001 l\nh\nS\nQ\n",
        true,
    )
    .unwrap();

    let drawings = page.drawings().unwrap();
    assert_eq!(drawings.len(), 3, "drawings: {drawings:#?}");

    assert_eq!(drawings[0].drawing_type, DrawingType::Fill);
    assert_eq!(drawings[0].close_path, None);

    assert_eq!(drawings[1].drawing_type, DrawingType::Fill);
    assert_eq!(drawings[1].close_path, Some(false));

    assert_eq!(drawings[2].drawing_type, DrawingType::Stroke);
    assert!(
        matches!(drawings[2].items.as_slice(), [DrawingItem::Quad(_)]),
        "expected quad item, got {:#?}",
        drawings[2].items
    );
    assert_eq!(drawings[2].close_path, Some(false));
}

#[test]
fn detects_rectangles_with_tiny_coordinate_drift() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(100.0, 100.0)).unwrap();
    page.insert_contents(
        &mut doc,
        b"q\n1 0 0 RG\n10 10 m\n50 10.00001 l\n50 50 l\n10.00001 50 l\nh\nS\nQ\n",
        true,
    )
    .unwrap();

    let drawings = page.drawings().unwrap();
    assert_eq!(drawings.len(), 1, "drawings: {drawings:#?}");

    let [DrawingItem::Rect { rect, orientation }] = drawings[0].items.as_slice() else {
        panic!("expected rectangle drawing, got {:#?}", drawings[0].items);
    };
    assert_rect_near(*rect, Rect::new(10.0, 50.0, 50.0, 90.0));
    assert_eq!(*orientation, 1);
}

#[test]
fn closed_rectangle_normalizes_current_point() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(100.0, 100.0)).unwrap();
    page.insert_contents(
        &mut doc,
        b"q\n1 0 0 RG\n10 10 m\n50 10 l\n50 50 l\n10 50 l\nh\n10 70 l\nS\nQ\n",
        true,
    )
    .unwrap();

    let drawings = page.drawings().unwrap();
    assert_eq!(drawings.len(), 1, "drawings: {drawings:#?}");

    let [DrawingItem::Rect { rect, orientation }, DrawingItem::Line(start, end)] =
        drawings[0].items.as_slice()
    else {
        panic!(
            "expected rectangle followed by line, got {:#?}",
            drawings[0].items
        );
    };

    assert_rect_near(*rect, Rect::new(10.0, 50.0, 50.0, 90.0));
    assert_eq!(*orientation, 1);
    assert_near(start.x, 10.0);
    assert_near(start.y, 90.0);
    assert_near(end.x, 10.0);
    assert_near(end.y, 30.0);
}

#[test]
fn pdf_page_drawings_ignores_rotation() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(100.0, 200.0)).unwrap();
    page.insert_contents(&mut doc, b"q\n1 0 0 RG\n2 w\n10 20 30 40 re\nS\nQ\n", true)
        .unwrap();
    page.set_rotation(90).unwrap();

    let drawings = page.drawings().unwrap();
    assert_eq!(page.rotation().unwrap(), 90);
    assert_eq!(drawings.len(), 1, "drawings: {drawings:#?}");

    let [DrawingItem::Rect { rect, orientation }] = drawings[0].items.as_slice() else {
        panic!("expected rectangle drawing, got {:#?}", drawings[0].items);
    };
    assert_rect_near(*rect, Rect::new(10.0, 140.0, 40.0, 180.0));
    assert_eq!(*orientation, 1);
}

#[test]
fn pdf_page_drawings_preserves_inherited_rotation() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page(Size::new(100.0, 200.0)).unwrap();
    page.insert_contents(&mut doc, b"q\n1 0 0 RG\n2 w\n10 20 30 40 re\nS\nQ\n", true)
        .unwrap();

    let mut page_obj = page.object();
    let mut parent = page_obj.get_dict("Parent").unwrap().unwrap();
    page_obj.dict_delete("Rotate").unwrap();
    parent
        .dict_put("Rotate", PdfObject::new_int(90).unwrap())
        .unwrap();

    assert!(page_obj.get_dict("Rotate").unwrap().is_none());
    assert_eq!(page.rotation().unwrap(), 90);

    let drawings = page.drawings().unwrap();

    assert_eq!(page.rotation().unwrap(), 90);
    assert!(page.object().get_dict("Rotate").unwrap().is_none());
    assert_eq!(drawings.len(), 1, "drawings: {drawings:#?}");

    let [DrawingItem::Rect { rect, orientation }] = drawings[0].items.as_slice() else {
        panic!("expected rectangle drawing, got {:#?}", drawings[0].items);
    };
    assert_rect_near(*rect, Rect::new(10.0, 140.0, 40.0, 180.0));
    assert_eq!(*orientation, 1);
}

#[test]
fn pdf_page_drawings_rejects_malformed_rotation_before_mutating() {
    let mut doc = PdfDocument::new();
    let page = doc.new_page(Size::new(100.0, 200.0)).unwrap();
    page.object()
        .dict_put("Rotate", PdfObject::new_int(45).unwrap())
        .unwrap();

    let error = page.drawings().unwrap_err();

    assert!(
        error.to_string().contains("multiple of 90"),
        "unexpected error: {error}"
    );
    let rotate = page.object().get_dict("Rotate").unwrap().unwrap();
    assert_eq!(rotate.as_int().unwrap(), 45);
}

#[test]
fn pdf_page_drawings_rejects_malformed_inherited_rotation_before_mutating() {
    let mut doc = PdfDocument::new();
    let page = doc.new_page(Size::new(100.0, 200.0)).unwrap();

    let mut page_obj = page.object();
    let mut parent = page_obj.get_dict("Parent").unwrap().unwrap();
    page_obj.dict_delete("Rotate").unwrap();
    parent
        .dict_put("Rotate", PdfObject::new_int(45).unwrap())
        .unwrap();

    let error = page.drawings().unwrap_err();

    assert!(
        error.to_string().contains("multiple of 90"),
        "unexpected error: {error}"
    );
    assert!(page.object().get_dict("Rotate").unwrap().is_none());
    let rotate = parent.get_dict("Rotate").unwrap().unwrap();
    assert_eq!(rotate.as_int().unwrap(), 45);
}

/// A page that draws one red square inside the marked content that `begin` opens, in a document
/// with these extra catalog entries and objects (from object 6 on).
fn marked_square(catalog: &str, resources: &str, begin: &str, extra: &[&str]) -> Vec<u8> {
    let content = format!("{begin} BDC\n1 0 0 rg 100 300 200 200 re f\nEMC");
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << {resources} >> /Contents 4 0 R /StructParents 0 >>"),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "null".to_owned(),
    ];
    objects.extend(extra.iter().map(|object| (*object).to_owned()));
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

/// The layer name, structure tag and alternate text of marked content reach a device as the bytes
/// of the file, which need not be UTF-8.
#[test]
fn names_that_are_not_utf8_do_not_panic() {
    let layer = |name: &str| {
        marked_square(
            "/OCProperties << /OCGs [6 0 R] /D << /Order [6 0 R] >> >>",
            "/Properties << /OC1 6 0 R >>",
            "/OC /OC1",
            &[&format!("<< /Type /OCG /Name {name} >>")],
        )
    };
    let drawn = |pdf: &[u8]| {
        let doc = PdfDocument::from_bytes(pdf).unwrap();
        let drawings = doc.load_page(0).unwrap().drawings().unwrap();
        assert_eq!(drawings.len(), 1, "drawings: {drawings:#?}");
        drawings[0].layer.clone()
    };

    assert_eq!(drawn(&layer("(Layer 1)")).as_deref(), Some("Layer 1"));
    assert_eq!(drawn(&layer("<FEFF91CD9EDE>")).as_deref(), Some("重點"));
    // Big5 for 重點, as a string and as a name.
    for name in ["<ADABC249>", "/#AD#AB#C2I"] {
        let layer = drawn(&layer(name)).expect("a layer");
        assert!(layer.contains('\u{FFFD}'), "{layer:?}");
        assert!(layer.ends_with('I'), "{layer:?}");
    }

    let tagged = |tag: &str, properties: &str| {
        marked_square(
            "/StructTreeRoot 6 0 R /MarkInfo << /Marked true >>",
            "",
            &format!("/P << /MCID 0 {properties} >>"),
            &[
                &format!("<< /Type /StructTreeRoot /K 7 0 R /ParentTree << /Nums [0 [7 0 R]] >> /RoleMap << {tag} /P >> >>"),
                &format!("<< /Type /StructElem /S {tag} /P 6 0 R /Pg 3 0 R /K 0 >>"),
            ],
        )
    };
    // GBK for 正文, and a soft hyphen in one byte, which PDFDocEncoding does not define.
    for (tag, properties) in [
        ("/Body", ""),
        ("/#D5#FD#CE#C4", ""),
        ("/Body", "/ActualText (co\\255op)"),
        ("/Body", "/Alt (co\\255op)"),
    ] {
        assert_eq!(drawn(&tagged(tag, properties)), None);
    }
}
