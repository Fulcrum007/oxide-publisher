//! Deterministic print-test page used by `oxide-diag print-sample` and tests.
//!
//! The page has edge markers, a frame at known insets, text, shapes and a table so a physical
//! print can be measured for margins, orientation, clipping and colour fidelity.

use crate::*;

#[allow(clippy::too_many_arguments)]
fn text_elem(
    id: ElementId,
    name: &str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    text: &str,
    font_size: f32,
    bold: bool,
    color: [u8; 4],
) -> LayoutElement {
    let style = TextStyle {
        font_size,
        bold,
        color,
        ..Default::default()
    };
    LayoutElement {
        id,
        name: name.to_string(),
        x,
        y,
        width,
        height,
        rotation_deg: 0.0,
        opacity: 1.0,
        locked: false,
        visible: true,
        layer_id: 1,
        text_wrap: Default::default(),
        payload: ElementPayload::TextFrame {
            text: text.to_string(),
            style,
            columns: 1,
            column_gutter_pt: 12.0,
            padding_pt: [2.0; 4],
            vertical_align: VerticalAlign::Top,
            is_overset: false,
            paragraph_style_id: None,
            runs: Vec::new(),
            hyphenate: false,
            flow_prev: None,
            flow_next: None,
            artistic: false,
            auto_size: crate::model::TextAutoSize::Fixed,
            first_line_indent_pt: 0.0,
            text_path: None,
        },
        smart_connector: None,

        vector_path: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn rect_elem(
    id: ElementId,
    name: &str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    fill: FillStyle,
    stroke: StrokeStyle,
) -> LayoutElement {
    LayoutElement {
        id,
        name: name.to_string(),
        x,
        y,
        width,
        height,
        rotation_deg: 0.0,
        opacity: 1.0,
        locked: false,
        visible: true,
        layer_id: 1,
        text_wrap: Default::default(),
        payload: ElementPayload::Shape {
            kind: ShapeKind::Rectangle { corner_radius: 0.0 },
            fill,
            stroke,
            shadow: ShadowEffect::default(),
        },
        smart_connector: None,

        vector_path: None,
    }
}

/// Build a one-page A4 test document. All element IDs are unique and `next_element_id` is
/// advanced past them. The text is sized to fit so preflight stays free of overset errors.
pub fn sample_print_test_document() -> PublisherDocument {
    let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
    let page_dim = doc.format.dimensions_pt();
    doc.title = "Oxide Print Test Page".to_string();
    doc.author = Some("Oxide Studio Publisher".to_string());

    let black = StrokeStyle {
        color: [0, 0, 0, 255],
        width: 0.75_f32,
        dashed: false,
        dotted: false,
        dash_pattern: DashPattern::Solid,
    };
    let frame = rect_elem(
        1,
        "Inset Frame (18 pt)",
        18.0,
        18.0,
        page_dim.x - 36.0,
        page_dim.y - 36.0,
        FillStyle::None,
        StrokeStyle {
            color: [30, 30, 30, 255],
            width: 0.75_f32,
            ..black
        },
    );
    let mut next_id = 2usize;
    let mut elements = std::collections::BTreeMap::new();
    elements.insert(frame.id, frame);

    // Corner markers at known positions; they let a printed sheet be measured and aligned.
    for (x, y, label) in [
        (24.0_f32, 24.0_f32, "TL"),
        (page_dim.x - 40.0, 24.0, "TR"),
        (24.0, page_dim.y - 40.0, "BL"),
        (page_dim.x - 40.0, page_dim.y - 40.0, "BR"),
    ] {
        let id = next_id as ElementId;
        next_id += 1;
        elements.insert(
            id,
            rect_elem(
                id,
                &format!("Corner marker {}", label),
                x,
                y,
                16.0,
                16.0,
                FillStyle::Solid([0, 0, 0, 255]),
                StrokeStyle::default(),
            ),
        );
    }

    let heading_id = next_id as ElementId;
    next_id += 1;
    elements.insert(
        heading_id,
        text_elem(
            heading_id,
            "Test heading",
            48.0,
            48.0,
            page_dim.x - 96.0,
            42.0,
            "OXIDE PRINT TEST PAGE",
            26.0,
            true,
            [20, 20, 20, 255],
        ),
    );
    let sub_id = next_id as ElementId;
    next_id += 1;
    elements.insert(
        sub_id,
        text_elem(
            sub_id,
            "Test instructions",
            48.0,
            96.0,
            page_dim.x - 96.0,
            66.0,
            "Check that all four corner markers are visible and the inset frame is complete.\nMeasure the 18 pt frame inset, then confirm text, colour bars and table alignment.\nA4 portrait • 210 x 297 mm • crop marks outside trim when enabled.",
            11.0,
            false,
            [45, 45, 45, 255],
        ),
    );

    // Colour bars (RGB primaries + grey steps) to inspect ink/toner and colour conversion.
    let palette: [[u8; 4]; 10] = [
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [0, 255, 255, 255],
        [255, 0, 255, 255],
        [255, 255, 0, 255],
        [128, 128, 128, 255],
        [200, 200, 200, 255],
    ];
    for (i, color) in palette.into_iter().enumerate() {
        let id = next_id as ElementId;
        next_id += 1;
        elements.insert(
            id,
            rect_elem(
                id,
                &format!("Colour bar {}", i + 1),
                48.0 + (i as f32) * 44.0,
                180.0,
                36.0,
                36.0,
                FillStyle::Solid(color),
                StrokeStyle {
                    color: [0, 0, 0, 255],
                    width: 0.25_f32,
                    ..black
                },
            ),
        );
    }

    let table_id = next_id as ElementId;
    next_id += 1;
    let rows = 4usize;
    let cols = 4usize;
    let cells: Vec<Vec<String>> = vec![
        vec![
            "Metric".to_string(),
            "Value".to_string(),
            "Expected".to_string(),
            "Result".to_string(),
        ],
        vec![
            "Top-left marker".to_string(),
            "16 pt".to_string(),
            "Visible".to_string(),
            "".to_string(),
        ],
        vec![
            "Frame inset".to_string(),
            "18 pt".to_string(),
            "Complete".to_string(),
            "".to_string(),
        ],
        vec![
            "Colour bars".to_string(),
            "10".to_string(),
            "Distinct".to_string(),
            "".to_string(),
        ],
    ];
    let col_widths = vec![
        120.0_f32,
        80.0,
        100.0,
        (page_dim.x - 96.0 - 300.0).max(80.0),
    ];
    let row_heights = vec![26.0_f32; rows];
    let mut table = LayoutElement {
        id: table_id,
        name: "Test table".to_string(),
        x: 48.0,
        y: 250.0,
        width: page_dim.x - 96.0,
        height: 26.0 * rows as f32,
        rotation_deg: 0.0,
        opacity: 1.0,
        locked: false,
        visible: true,
        layer_id: 1,
        text_wrap: Default::default(),
        payload: ElementPayload::Table {
            rows,
            cols,
            cells,
            col_widths,
            row_heights,
            auto_row_heights: false,
            header_rows: 0,
            cell_padding_pt: 4.0,
            border_color: [40, 40, 40, 255],
            border_width: 0.75,
            header_fill: Some([225, 232, 242, 255]),
            alt_row_fill: Some([247, 249, 252, 255]),
            merged_cells: Vec::new(),
            cell_formats: Vec::new(),
        },
        smart_connector: None,

        vector_path: None,
    };
    // Keep the declared geometry consistent with the column/row tracks.
    table.width = page_dim.x - 96.0;
    table.height = 26.0 * rows as f32;
    elements.insert(table.id, table);

    let footer_id = next_id as ElementId;
    next_id += 1;
    elements.insert(
        footer_id,
        text_elem(
            footer_id,
            "Test footer",
            48.0,
            page_dim.y - 72.0,
            page_dim.x - 96.0,
            32.0,
            "If every marker, bar and table cell prints cleanly, the page passed the layout check.",
            10.0,
            false,
            [80, 80, 80, 255],
        ),
    );

    if let Some(page) = doc.pages.get_mut(0) {
        page.label = "Print Test".to_string();
        page.elements = elements;
    }
    doc.next_element_id = next_id as ElementId;
    doc.print_setup = Some(PrintSetupSettings {
        target_paper: PageFormat::A4Portrait,
        layout_mode: PrintLayoutMode::OnePagePerSheet,
        print_dpi: 300.0,
        draw_crop_marks: false,
        ..Default::default()
    });
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_page_is_valid_and_unique() {
        let doc = sample_print_test_document();
        assert_eq!(doc.pages.len(), 1);
        let page = &doc.pages[0];
        assert!(page.elements.len() >= 19);
        let max_id = *page.elements.keys().max().unwrap();
        assert!(
            doc.next_element_id > max_id,
            "next_element_id must exceed all IDs"
        );
        // The document should survive round-trip validation (this also checks table tracks).
        let mut clone = doc.clone();
        clone.print_setup = None;
        clone
            .repair_loaded_document()
            .expect("sample must repair cleanly");
        clone.print_setup = doc.print_setup.clone();
        clone
            .validate_for_save()
            .expect("sample must validate for save");
        // No fatal preflight errors (e.g. overset text or missing images).
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues
                .iter()
                .all(|i| i.severity != PreflightSeverity::Error),
            "unexpected preflight errors: {:?}",
            issues
                .iter()
                .filter(|i| i.severity == PreflightSeverity::Error)
                .map(|i| &i.title)
                .collect::<Vec<_>>()
        );
    }
}
