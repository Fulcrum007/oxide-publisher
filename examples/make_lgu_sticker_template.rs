//! Builds the sample LGU calibration-sticker template.
//!
//! Run with: cargo run --example make_lgu_sticker_template
//! Writes templates/LGU Calibration Sticker Template.oxpub and a 300-DPI preview PNG.
//! All names, years, and ordinance details are fictional placeholders.

use oxide_studio_publisher::{
    DashPattern, DocumentLayer, DocumentPage, ElementId, ElementPayload, FillStyle,
    HorizontalAlign, LayoutElement, PageFormat, PageMargins, PageNumberFormat,
    PageNumberingSettings, PublisherDocument, ShadowEffect, ShapeKind, StrokeStyle, TextAutoSize,
    TextStyle, UnitSystem, VerticalAlign,
};
use std::collections::BTreeMap;
use std::path::Path;

const W: f32 = 324.0;
const H: f32 = 324.0;

fn base(id: ElementId, name: &str, x: f32, y: f32, w: f32, h: f32, layer_id: u8) -> LayoutElement {
    LayoutElement {
        id,
        name: name.to_string(),
        x,
        y,
        width: w,
        height: h,
        rotation_deg: 0.0,
        opacity: 1.0,
        locked: false,
        visible: true,
        layer_id,
        text_wrap: Default::default(),
        payload: ElementPayload::Shape {
            kind: ShapeKind::Rectangle { corner_radius: 0.0 },
            fill: FillStyle::None,
            stroke: StrokeStyle::default(),
            shadow: ShadowEffect::default(),
        },
    }
}

fn solid(color: [u8; 4]) -> FillStyle {
    FillStyle::Solid(color)
}

fn stroke(color: [u8; 4], width: f32) -> StrokeStyle {
    StrokeStyle {
        color,
        width,
        dashed: false,
        dotted: false,
        dash_pattern: DashPattern::Solid,
    }
}

#[allow(clippy::too_many_arguments)]
fn shape(
    id: ElementId,
    name: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    kind: ShapeKind,
    fill: FillStyle,
    outline: StrokeStyle,
    shadow: ShadowEffect,
) -> LayoutElement {
    let mut element = base(id, name, x, y, w, h, 1);
    element.payload = ElementPayload::Shape {
        kind,
        fill,
        stroke: outline,
        shadow,
    };
    element
}

#[allow(clippy::too_many_arguments)]
fn text(
    id: ElementId,
    name: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    value: &str,
    family: &str,
    size: f32,
    bold: bool,
    color: [u8; 4],
    outline_width: f32,
    outline_color: [u8; 4],
    shadow: ShadowEffect,
) -> LayoutElement {
    let mut style = TextStyle {
        font_family: family.to_string(),
        font_size: size,
        line_height_factor: 1.0,
        color,
        align: HorizontalAlign::Center,
        bold,
        outline_width,
        outline_color,
        shadow,
        ..Default::default()
    };
    style.auto_shrink_to_fit = true;
    let mut element = base(id, name, x, y, w, h, 2);
    element.payload = ElementPayload::TextFrame {
        text: value.to_string(),
        style,
        columns: 1,
        column_gutter_pt: 0.0,
        padding_pt: [0.0; 4],
        vertical_align: VerticalAlign::Center,
        is_overset: false,
        paragraph_style_id: None,
        runs: Vec::new(),
        hyphenate: false,
        flow_prev: None,
        flow_next: None,
        artistic: false,
        auto_size: TextAutoSize::Fixed,
        first_line_indent_pt: 0.0,
    };
    element
}

fn main() {
    let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom {
        width_pt: W,
        height_pt: H,
    });
    doc.title = "LGU Calibration Sticker Template - SAMPLE.oxpub".to_string();
    doc.unit_system = UnitSystem::Inches;
    doc.margins = PageMargins {
        top: 7.0,
        bottom: 7.0,
        inside_left: 7.0,
        outside_right: 7.0,
        bleed: 6.0,
    };
    doc.page_numbering = PageNumberingSettings {
        format: PageNumberFormat::ZeroPadded5,
        start_number: 1,
        show_on_first_page: true,
    };
    doc.layers = vec![
        DocumentLayer {
            id: 0,
            name: "Master Layer".into(),
            visible: true,
            locked: false,
            printable: true,
            color_tag: [120, 120, 120, 255],
        },
        DocumentLayer {
            id: 1,
            name: "Background & Emblems".into(),
            visible: true,
            locked: false,
            printable: true,
            color_tag: [200, 0, 110, 255],
        },
        DocumentLayer {
            id: 2,
            name: "Editable Text & Details".into(),
            visible: true,
            locked: false,
            printable: true,
            color_tag: [0, 120, 215, 255],
        },
        DocumentLayer {
            id: 3,
            name: "Guides & Slugs".into(),
            visible: true,
            locked: false,
            printable: false,
            color_tag: [220, 90, 40, 255],
        },
    ];
    doc.active_layer_id = 2;

    let mut page = DocumentPage::new(1, "LGU Sticker (Sample)".to_string());
    let mut elements: BTreeMap<ElementId, LayoutElement> = BTreeMap::new();
    let mut next_id: ElementId = 1;
    let mut add = |element: LayoutElement| {
        let id = element.id;
        elements.insert(id, element);
        next_id = next_id.max(id + 1);
    };

    let none = stroke([0, 0, 0, 0], 0.0);
    let no_shadow = ShadowEffect::default();

    // Outer magenta tile and inner panel.
    add(shape(
        1,
        "Magenta Tile",
        0.0,
        0.0,
        W,
        H,
        ShapeKind::RoundedRect {
            corner_radius: 18.0,
        },
        solid([198, 0, 104, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        2,
        "Inner Panel",
        7.0,
        7.0,
        310.0,
        310.0,
        ShapeKind::RoundedRect {
            corner_radius: 14.0,
        },
        FillStyle::LinearGradient {
            start_color: [255, 255, 255, 255],
            end_color: [252, 242, 248, 255],
            angle_deg: 90.0,
        },
        none,
        no_shadow,
    ));
    add(shape(
        3,
        "Header Band",
        7.0,
        7.0,
        310.0,
        64.0,
        ShapeKind::RoundedRect {
            corner_radius: 14.0,
        },
        solid([181, 0, 97, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        4,
        "Gold Accent",
        7.0,
        63.0,
        310.0,
        8.0,
        ShapeKind::Rectangle { corner_radius: 3.0 },
        solid([247, 176, 47, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        5,
        "Pink Detail Band",
        7.0,
        204.0,
        310.0,
        84.0,
        ShapeKind::Rectangle { corner_radius: 0.0 },
        solid([250, 224, 235, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        6,
        "Footer Band",
        7.0,
        288.0,
        310.0,
        29.0,
        ShapeKind::Rectangle { corner_radius: 0.0 },
        solid([190, 0, 102, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        7,
        "Serial Tag",
        18.0,
        170.0,
        122.0,
        26.0,
        ShapeKind::RoundedRect { corner_radius: 6.0 },
        solid([242, 162, 37, 255]),
        none,
        no_shadow,
    ));

    let heading_shadow = ShadowEffect {
        enabled: true,
        offset_x: 2.0,
        offset_y: 3.0,
        blur: 3.0,
        color: [0, 0, 0, 105],
    };
    let year_shadow = ShadowEffect {
        enabled: true,
        offset_x: 2.0,
        offset_y: 3.0,
        blur: 2.0,
        color: [0, 0, 0, 95],
    };

    // Editable headline, year, serial token, and footer.
    add(text(
        20,
        "Headline CALIBRATED",
        11.0,
        8.0,
        302.0,
        58.0,
        "CALIBRATED",
        "Impact",
        46.0,
        false,
        [255, 255, 255, 255],
        0.7,
        [110, 0, 55, 255],
        heading_shadow,
    ));
    add(text(
        21,
        "Year 2027",
        10.0,
        71.0,
        304.0,
        93.0,
        "2027",
        "Arial Black",
        76.0,
        false,
        [24, 102, 43, 255],
        2.2,
        [255, 255, 255, 255],
        year_shadow,
    ));
    add(text(
        22,
        "Serial Label",
        19.0,
        171.0,
        120.0,
        24.0,
        "SERIAL NO.",
        "Segoe UI",
        13.2,
        true,
        [255, 255, 255, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));
    add(text(
        23,
        "Serial Number Token",
        143.0,
        162.0,
        161.0,
        40.0,
        "{#serial}",
        "Arial Black",
        35.0,
        false,
        [187, 0, 28, 255],
        1.0,
        [255, 255, 255, 255],
        year_shadow,
    ));
    add(text(
        24,
        "Ordinance Footer",
        10.0,
        290.0,
        304.0,
        25.0,
        "City Ordinance No. C-024 - Series of 2027",
        "Segoe UI",
        10.4,
        true,
        [255, 255, 255, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));

    // Fictional LGU seal.
    add(shape(
        30,
        "Seal Outer Ring",
        8.0,
        201.0,
        84.0,
        84.0,
        ShapeKind::Circle,
        solid([255, 255, 255, 255]),
        stroke([55, 55, 55, 255], 1.6),
        no_shadow,
    ));
    add(shape(
        31,
        "Seal Green Ring",
        14.0,
        207.0,
        72.0,
        72.0,
        ShapeKind::Circle,
        solid([0, 103, 48, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        32,
        "Seal Inner Field",
        21.0,
        214.0,
        58.0,
        58.0,
        ShapeKind::Circle,
        solid([252, 253, 255, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        33,
        "Seal Sun",
        32.0,
        224.0,
        32.0,
        32.0,
        ShapeKind::Star5,
        solid([247, 186, 40, 255]),
        stroke([160, 100, 0, 255], 0.5),
        no_shadow,
    ));
    add(shape(
        34,
        "Seal Hills",
        21.0,
        248.0,
        58.0,
        26.0,
        ShapeKind::Triangle,
        solid([0, 125, 67, 255]),
        none,
        no_shadow,
    ));
    add(shape(
        35,
        "Seal Shield",
        43.0,
        234.0,
        17.0,
        20.0,
        ShapeKind::RoundedRect { corner_radius: 4.0 },
        solid([177, 20, 50, 255]),
        stroke([255, 255, 255, 255], 0.9),
        no_shadow,
    ));
    add(shape(
        36,
        "Seal Name Ribbon",
        7.0,
        268.0,
        86.0,
        17.0,
        ShapeKind::Rectangle { corner_radius: 2.0 },
        solid([251, 251, 251, 255]),
        stroke([0, 72, 35, 255], 0.7),
        no_shadow,
    ));
    add(text(
        37,
        "Seal Name",
        10.0,
        269.0,
        80.0,
        15.0,
        "LUNGSOD NG MASIGLA\nLALAWIGAN NG TAGUMPAY",
        "Segoe UI",
        4.6,
        true,
        [0, 78, 36, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));

    // Record-holder badge, anniversary marker, and municipal hall line art.
    add(shape(
        40,
        "Record Holder Badge",
        104.0,
        208.0,
        98.0,
        18.0,
        ShapeKind::RoundedRect { corner_radius: 4.0 },
        solid([243, 163, 38, 255]),
        none,
        no_shadow,
    ));
    add(text(
        41,
        "Record Holder Text",
        106.0,
        209.0,
        94.0,
        16.0,
        "RECORD HOLDER",
        "Segoe UI",
        7.8,
        true,
        [255, 255, 255, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));
    add(text(
        42,
        "Anniversary Text",
        101.0,
        229.0,
        104.0,
        11.0,
        "EST. 2001 - 2026",
        "Segoe UI",
        6.4,
        true,
        [157, 24, 95, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));

    add(shape(
        43,
        "Anniversary Badge",
        206.0,
        203.0,
        34.0,
        34.0,
        ShapeKind::Circle,
        solid([255, 255, 255, 255]),
        stroke([112, 36, 68, 255], 1.4),
        no_shadow,
    ));
    add(text(
        44,
        "Anniversary Number",
        207.0,
        206.0,
        32.0,
        17.0,
        "20",
        "Arial Black",
        15.0,
        false,
        [95, 28, 56, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));
    add(text(
        45,
        "Anniversary Years",
        207.0,
        222.0,
        32.0,
        8.0,
        "YEARS",
        "Segoe UI",
        5.2,
        true,
        [95, 28, 56, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));

    add(shape(
        50,
        "Hall Base",
        108.0,
        253.0,
        132.0,
        28.0,
        ShapeKind::Rectangle { corner_radius: 0.0 },
        solid([253, 253, 253, 255]),
        stroke([155, 155, 155, 255], 0.7),
        no_shadow,
    ));
    add(shape(
        51,
        "Hall Roof",
        145.0,
        243.0,
        58.0,
        12.0,
        ShapeKind::Triangle,
        solid([250, 250, 250, 255]),
        stroke([155, 155, 155, 255], 0.7),
        no_shadow,
    ));
    let mut window_id = 52;
    for row in 0..2 {
        for col in 0..7 {
            let x = 114.0 + col as f32 * 17.0;
            let y = 259.0 + row as f32 * 9.0;
            add(shape(
                window_id,
                "Hall Window",
                x,
                y,
                8.0,
                6.0,
                ShapeKind::Rectangle { corner_radius: 0.0 },
                solid([196, 196, 196, 255]),
                none,
                no_shadow,
            ));
            window_id += 1;
        }
    }
    for (idx, x) in [126.0_f32, 160.0, 194.0, 228.0].iter().enumerate() {
        add(shape(
            70 + idx as u64,
            "Hall Column",
            *x,
            253.0,
            2.0,
            28.0,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            solid([221, 221, 221, 255]),
            none,
            no_shadow,
        ));
    }

    // Fictional "Bagong Masigla" sun-and-ribbon mark.
    add(shape(
        80,
        "Masigla Sun",
        267.0,
        204.0,
        31.0,
        31.0,
        ShapeKind::Star5,
        solid([247, 184, 42, 255]),
        stroke([169, 104, 0, 255], 0.4),
        no_shadow,
    ));
    add(shape(
        81,
        "Masigla Sun Core",
        276.0,
        212.0,
        14.0,
        14.0,
        ShapeKind::Circle,
        solid([255, 226, 126, 255]),
        stroke([214, 145, 0, 255], 0.5),
        no_shadow,
    ));
    let mut blue_ribbon = shape(
        82,
        "Blue Ribbon",
        257.0,
        236.0,
        52.0,
        6.0,
        ShapeKind::Rectangle { corner_radius: 3.0 },
        solid([0, 66, 152, 255]),
        none,
        no_shadow,
    );
    blue_ribbon.rotation_deg = -12.0;
    add(blue_ribbon);
    let mut red_ribbon = shape(
        83,
        "Red Ribbon",
        257.0,
        242.0,
        52.0,
        6.0,
        ShapeKind::Rectangle { corner_radius: 3.0 },
        solid([195, 24, 36, 255]),
        none,
        no_shadow,
    );
    red_ribbon.rotation_deg = 12.0;
    add(red_ribbon);
    add(text(
        84,
        "Masigla Mark Text",
        254.0,
        251.0,
        60.0,
        25.0,
        "BAGONG\nMASIGLA",
        "Segoe UI",
        6.2,
        true,
        [0, 67, 150, 255],
        0.0,
        [0, 0, 0, 255],
        no_shadow,
    ));

    page.elements = elements;
    doc.pages = vec![page];
    doc.next_element_id = next_id;
    doc.active_page_idx = 0;
    doc.master_page = DocumentPage::new(0, "Master".into());

    if let Err(err) = doc.validate_for_save() {
        panic!("generated sticker template is invalid: {}", err);
    }

    let out_dir = Path::new("templates");
    std::fs::create_dir_all(out_dir).expect("create templates directory");
    let template_path = out_dir.join("LGU Calibration Sticker Template.oxpub");
    let json = serde_json::to_string_pretty(&doc).expect("serialize sticker template");
    std::fs::write(&template_path, json).expect("write sticker template");
    let loaded = oxide_studio_publisher::library::load_template_in_dir(
        out_dir,
        "LGU Calibration Sticker Template",
    )
    .expect("generated template should load through the custom-template library");
    assert_eq!(loaded.pages.len(), 1);

    if let Some((width, height, rgb)) =
        oxide_studio_publisher::NativePageRasterizer::render_page_layout_to_rgb(&doc, 0, 300.0)
    {
        let preview = out_dir.join("LGU Calibration Sticker Preview.png");
        image::RgbImage::from_raw(width, height, rgb)
            .expect("rasterizer returned the expected pixel buffer")
            .save(&preview)
            .expect("write sticker preview");
        println!(
            "wrote {} and {} ({}x{})",
            template_path.display(),
            preview.display(),
            width,
            height
        );
    } else {
        eprintln!(
            "wrote {} but could not render the preview",
            template_path.display()
        );
    }
}
