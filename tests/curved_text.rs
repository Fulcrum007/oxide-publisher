use oxide_studio_publisher::model::{
    ElementPayload, HorizontalAlign, LayoutElement, PageFormat, PrintSetupSettings,
    PublisherDocument, TextPathSettings, TextStyle, VerticalAlign,
};

fn curved_text_document(path: TextPathSettings, text: &str) -> PublisherDocument {
    let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
    doc.next_element_id = 2;
    let size = 240.0_f32;
    let page = doc.format.dimensions_pt();
    doc.pages[0].elements.insert(
        1,
        LayoutElement {
            id: 1,
            name: "Curved Text".to_string(),
            x: (page.x - size) * 0.5_f32,
            y: (page.y - size) * 0.5_f32,
            width: size,
            height: size,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle {
                    font_family: "Segoe UI".to_string(),
                    font_size: 36.0_f32,
                    bold: true,
                    align: HorizontalAlign::Center,
                    color: [24, 32, 48, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Center,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: Default::default(),
                first_line_indent_pt: 0.0_f32,
                text_path: Some(path),
            },
        },
    );
    doc
}

#[test]
fn text_path_field_roundtrips_through_json() {
    let path = TextPathSettings {
        mode: oxide_studio_publisher::model::TextPathMode::Circle,
        start_angle_deg: -90.0_f32,
        sweep_angle_deg: 360.0_f32,
        baseline_offset_pt: 4.0_f32,
        tracking_pt: 1.5_f32,
        align: oxide_studio_publisher::model::TextPathAlign::End,
        fit_to_path: false,
    };
    let doc = curved_text_document(path.clone(), "LOGO");
    let json = serde_json::to_string(&doc).expect("serialize");
    let loaded: PublisherDocument = serde_json::from_str(&json).expect("deserialize");
    let ElementPayload::TextFrame {
        text_path: Some(loaded_path),
        ..
    } = &loaded.pages[0].elements[&1].payload
    else {
        panic!("text path should survive roundtrip");
    };
    assert_eq!(loaded_path, &path);
}

#[cfg(target_os = "windows")]
#[test]
fn windows_curved_text_renders_on_arc_and_extends_above_frame() {
    use oxide_studio_publisher::pdf_export::NativePageRasterizer;

    let doc = curved_text_document(TextPathSettings::default(), "CURVED TEXT");
    let (w, h, rgb) = NativePageRasterizer::render_sheet_layout_to_rgb(
        &doc,
        &PrintSetupSettings::default(),
        0,
        150.0_f32,
        false,
    )
    .expect("curved text should render");
    assert!(w > 0 && h > 0);
    let non_white = rgb
        .chunks(3)
        .filter(|p| p[0] < 245 || p[1] < 245 || p[2] < 245)
        .count();
    assert!(non_white > 500, "curved text should paint visible glyphs");
    // The default top arc places the baseline on the circle; ascenders intentionally extend
    // beyond the frame's top edge, so the rasterizer must not clip them to the frame box.
    let scale = 150.0_f32 / 72.0_f32;
    let frame_top = (doc.format.dimensions_pt().y - 240.0_f32) * 0.5_f32 * scale;
    let top_limit = frame_top.floor() as u32;
    let mut above = 0usize;
    for y in 0..top_limit.min(h) {
        for x in 0..w {
            let idx = ((y * w + x) * 3) as usize;
            if rgb[idx] < 245 || rgb[idx + 1] < 245 || rgb[idx + 2] < 245 {
                above += 1;
            }
        }
    }
    assert!(
        above > 0,
        "curved glyph ascenders should extend above the frame top"
    );
}

#[cfg(target_os = "windows")]
#[test]
fn windows_curved_text_vector_pdf_uses_rotated_glyphs() {
    use oxide_studio_publisher::pdf_export::{build_pdf_stream_with_options, PdfExportOptions};
    use std::sync::atomic::{AtomicBool, Ordering};

    let doc = curved_text_document(TextPathSettings::default(), "LOGO");
    let opts = PdfExportOptions {
        vector: true,
        ..PdfExportOptions::default()
    };
    let cancel = AtomicBool::new(false);
    let mut noop = |_: usize, _: usize, _: &str| {};
    let pdf = build_pdf_stream_with_options(&doc, false, 150.0_f32, &opts, &cancel, &mut noop)
        .expect("vector PDF");
    assert!(!cancel.load(Ordering::SeqCst));
    let text = String::from_utf8_lossy(&pdf);
    assert!(
        text.contains(" Tm\n"),
        "curved glyphs must use rotated matrices"
    );
    assert!(
        text.contains("(L) Tj") && text.contains("(O) Tj"),
        "curved glyphs must be emitted individually"
    );
    assert!(
        !text.contains("(LOGO) Tj"),
        "curved text must not fall back to a straight run"
    );
}
