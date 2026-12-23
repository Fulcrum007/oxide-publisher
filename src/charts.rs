//! Native grouped charts built from ordinary shapes and text frames.
//!
//! Building charts from native elements means they automatically work with the existing
//! selection, grouping, print, and vector PDF pipeline without a second rendering backend.

use crate::model::{
    ChartKind, ChartSpec, ElementId, ElementPayload, FillStyle, HorizontalAlign, LayoutElement,
    ShadowEffect, ShapeKind, StrokeStyle, TextAutoSize, TextStyle, VerticalAlign,
};
use eframe::egui::{pos2, Pos2};

const SERIES_COLORS: [[u8; 4]; 8] = [
    [47, 111, 237, 255],
    [228, 87, 46, 255],
    [42, 157, 143, 255],
    [155, 93, 229, 255],
    [242, 169, 0, 255],
    [209, 73, 91, 255],
    [65, 133, 171, 255],
    [112, 163, 90, 255],
];

pub fn default_chart_spec() -> ChartSpec {
    ChartSpec {
        kind: ChartKind::Bar,
        title: "Monthly Sales".to_string(),
        categories: vec![
            "Jan".to_string(),
            "Feb".to_string(),
            "Mar".to_string(),
            "Apr".to_string(),
        ],
        series: vec![
            crate::model::ChartSeries {
                name: "2026".to_string(),
                values: vec![12.0_f32, 18.0_f32, 15.0_f32, 24.0_f32],
            },
            crate::model::ChartSeries {
                name: "2025".to_string(),
                values: vec![9.0_f32, 14.0_f32, 13.0_f32, 19.0_f32],
            },
        ],
    }
}

/// Keep a chart spec displayable regardless of what was typed or pasted.
pub fn normalize_chart_spec(spec: &mut ChartSpec) {
    spec.categories.truncate(512);
    spec.series.truncate(64);
    if spec.categories.is_empty() {
        spec.categories.push("1".to_string());
    }
    if spec.series.is_empty() {
        spec.series.push(crate::model::ChartSeries {
            name: "Series 1".to_string(),
            values: vec![0.0_f32; spec.categories.len()],
        });
    }
    for (index, category) in spec.categories.iter_mut().enumerate() {
        if category.trim().is_empty() {
            *category = format!("{}", index + 1);
        }
    }
    for series in &mut spec.series {
        if series.name.trim().is_empty() {
            series.name = "Series".to_string();
        }
        series.values.resize(spec.categories.len(), 0.0_f32);
        for value in &mut series.values {
            if !value.is_finite() {
                *value = 0.0_f32;
            }
            *value = value.clamp(-1.0e12_f32, 1.0e12_f32);
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ChartRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[allow(clippy::too_many_arguments)]
fn shape_element(
    id: ElementId,
    name: String,
    kind: ShapeKind,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    fill: FillStyle,
    stroke: StrokeStyle,
    shadow: ShadowEffect,
    layer_id: u8,
) -> LayoutElement {
    LayoutElement {
        id,
        name,
        x,
        y,
        width,
        height,
        rotation_deg: 0.0_f32,
        opacity: 1.0_f32,
        locked: false,
        visible: true,
        layer_id,
        smart_connector: None,
        text_wrap: Default::default(),
        payload: ElementPayload::Shape {
            kind,
            fill,
            stroke,
            shadow,
        },

        vector_path: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn text_element(
    id: ElementId,
    name: String,
    text: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    size: f32,
    bold: bool,
    color: [u8; 4],
    align: HorizontalAlign,
    layer_id: u8,
) -> LayoutElement {
    let style = TextStyle {
        font_family: "Segoe UI".to_string(),
        font_size: size,
        bold,
        color,
        align,
        ..TextStyle::default()
    };
    LayoutElement {
        id,
        name,
        x,
        y,
        width,
        height,
        rotation_deg: 0.0_f32,
        opacity: 1.0_f32,
        locked: false,
        visible: true,
        layer_id,
        smart_connector: None,
        text_wrap: Default::default(),
        payload: ElementPayload::TextFrame {
            text,
            style,
            columns: 1,
            column_gutter_pt: 0.0_f32,
            padding_pt: [0.0_f32; 4],
            vertical_align: VerticalAlign::Center,
            is_overset: false,
            paragraph_style_id: None,
            runs: Vec::new(),
            hyphenate: false,
            flow_prev: None,
            flow_next: None,
            artistic: false,
            auto_size: TextAutoSize::Fixed,
            first_line_indent_pt: 0.0_f32,
            text_path: None,
        },

        vector_path: None,
    }
}

fn solid(color: [u8; 4]) -> FillStyle {
    FillStyle::Solid(color)
}

fn no_stroke() -> StrokeStyle {
    StrokeStyle {
        width: 0.0_f32,
        ..StrokeStyle::default()
    }
}

fn data_range(spec: &ChartSpec) -> (f32, f32) {
    let mut min_value = 0.0_f32;
    let mut max_value = 0.0_f32;
    for series in &spec.series {
        for &value in &series.values {
            if value.is_finite() {
                min_value = min_value.min(value);
                max_value = max_value.max(value);
            }
        }
    }
    if max_value - min_value < 0.0001_f32 {
        max_value = min_value + 1.0_f32;
    }
    (min_value, max_value)
}

fn value_y(value: f32, min: f32, max: f32, top: f32, height: f32) -> f32 {
    let normalized = ((value - min) / (max - min)).clamp(0.0_f32, 1.0_f32);
    top + height - normalized * height
}

fn rotate_segment(
    id: ElementId,
    name: String,
    from: Pos2,
    to: Pos2,
    thickness: f32,
    color: [u8; 4],
    layer_id: u8,
) -> LayoutElement {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = (dx * dx + dy * dy).sqrt().max(1.0_f32);
    let center = pos2((from.x + to.x) * 0.5_f32, (from.y + to.y) * 0.5_f32);
    let mut element = shape_element(
        id,
        name,
        ShapeKind::Rectangle { corner_radius: 0.0 },
        center.x - length * 0.5_f32,
        center.y - thickness * 0.5_f32,
        length,
        thickness,
        solid(color),
        no_stroke(),
        ShadowEffect::default(),
        layer_id,
    );
    element.rotation_deg = dy.atan2(dx).to_degrees();
    element
}

/// Build the native group members for a chart. The caller allocates `first_id`, inserts the
/// elements, maps them to `group_id`, and stores `spec` under that group ID.
pub fn build_chart_elements(
    spec: &ChartSpec,
    origin: Pos2,
    width: f32,
    height: f32,
    first_id: ElementId,
    group_id: u64,
    layer_id: u8,
) -> (Vec<LayoutElement>, ElementId) {
    let mut next_id = first_id;
    let mut alloc = || {
        let id = next_id;
        next_id = next_id.saturating_add(1).max(1);
        id
    };
    let width = width.max(240.0_f32);
    let height = height.max(180.0_f32);
    let mut elements = Vec::new();

    elements.push(shape_element(
        alloc(),
        format!("Chart Background {}", group_id),
        ShapeKind::RoundedRect {
            corner_radius: 8.0_f32,
        },
        origin.x,
        origin.y,
        width,
        height,
        solid([255, 255, 255, 255]),
        StrokeStyle {
            color: [217, 224, 236, 255],
            width: 1.0_f32,
            ..StrokeStyle::default()
        },
        ShadowEffect {
            enabled: true,
            offset_x: 1.5_f32,
            offset_y: 2.5_f32,
            blur: 5.0_f32,
            color: [0, 0, 0, 32],
        },
        layer_id,
    ));

    let title = if spec.title.trim().is_empty() {
        "Chart".to_string()
    } else {
        spec.title.trim().to_string()
    };
    elements.push(text_element(
        alloc(),
        format!("Chart Title {}", group_id),
        title,
        origin.x + 14.0_f32,
        origin.y + 10.0_f32,
        width - 28.0_f32,
        22.0_f32,
        12.5_f32,
        true,
        [28, 35, 48, 255],
        HorizontalAlign::Left,
        layer_id,
    ));

    let series_colors: Vec<[u8; 4]> = (0..spec.series.len().max(1))
        .map(|idx| SERIES_COLORS[idx % SERIES_COLORS.len()])
        .collect();
    let legend_y = origin.y + 36.0_f32;
    let mut legend_x = origin.x + 14.0_f32;
    for (idx, series) in spec.series.iter().enumerate() {
        let color = series_colors[idx];
        let marker = shape_element(
            alloc(),
            format!("Chart Legend Marker {}-{}", group_id, idx),
            ShapeKind::RoundedRect {
                corner_radius: 2.0_f32,
            },
            legend_x,
            legend_y + 3.0_f32,
            12.0_f32,
            8.0_f32,
            solid(color),
            no_stroke(),
            ShadowEffect::default(),
            layer_id,
        );
        elements.push(marker);
        let label = if series.name.trim().is_empty() {
            format!("Series {}", idx + 1)
        } else {
            series.name.trim().to_string()
        };
        elements.push(text_element(
            alloc(),
            format!("Chart Legend Label {}-{}", group_id, idx),
            label,
            legend_x + 17.0_f32,
            legend_y - 1.0_f32,
            82.0_f32,
            16.0_f32,
            8.5_f32,
            false,
            [56, 65, 82, 255],
            HorizontalAlign::Left,
            layer_id,
        ));
        legend_x += 104.0_f32;
    }

    let plot = ChartRect {
        x: origin.x + 48.0_f32,
        y: origin.y + 60.0_f32,
        width: width - 66.0_f32,
        height: height - 98.0_f32,
    };

    if spec.categories.is_empty() || spec.series.is_empty() || plot.height < 40.0_f32 {
        elements.push(text_element(
            alloc(),
            format!("Chart Empty {}", group_id),
            "No chart data".to_string(),
            plot.x,
            plot.y,
            plot.width,
            plot.height,
            10.0_f32,
            false,
            [120, 130, 146, 255],
            HorizontalAlign::Center,
            layer_id,
        ));
        return (elements, next_id);
    }

    let (min_value, max_value) = data_range(spec);
    for tick in 0..=4 {
        let fraction = tick as f32 / 4.0_f32;
        let y = plot.y + plot.height - fraction * plot.height;
        elements.push(shape_element(
            alloc(),
            format!("Chart Grid {}-{}", group_id, tick),
            ShapeKind::Rectangle { corner_radius: 0.0 },
            plot.x,
            y,
            plot.width,
            if tick == 0 { 1.0_f32 } else { 0.5_f32 },
            solid(if tick == 0 {
                [185, 194, 208, 255]
            } else {
                [232, 236, 243, 255]
            }),
            no_stroke(),
            ShadowEffect::default(),
            layer_id,
        ));
    }
    let max_label = format!("{:.4}", max_value);
    let min_label = format!("{:.4}", min_value);
    elements.push(text_element(
        alloc(),
        format!("Chart YMax {}", group_id),
        max_label
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string(),
        origin.x + 14.0_f32,
        plot.y - 7.0_f32,
        34.0_f32,
        14.0_f32,
        8.0_f32,
        false,
        [110, 120, 136, 255],
        HorizontalAlign::Left,
        layer_id,
    ));
    elements.push(text_element(
        alloc(),
        format!("Chart YMin {}", group_id),
        min_label
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string(),
        origin.x + 14.0_f32,
        plot.y + plot.height - 7.0_f32,
        34.0_f32,
        14.0_f32,
        8.0_f32,
        false,
        [110, 120, 136, 255],
        HorizontalAlign::Left,
        layer_id,
    ));

    let category_count = spec.categories.len().max(1);
    let slot_width = plot.width / category_count as f32;
    for (index, category) in spec.categories.iter().enumerate() {
        elements.push(text_element(
            alloc(),
            format!("Chart Category {}-{}", group_id, index),
            category.clone(),
            plot.x + slot_width * index as f32,
            plot.y + plot.height + 7.0_f32,
            slot_width,
            18.0_f32,
            8.0_f32,
            false,
            [72, 82, 98, 255],
            HorizontalAlign::Center,
            layer_id,
        ));
    }

    let zero_y = value_y(0.0_f32, min_value, max_value, plot.y, plot.height);
    match spec.kind {
        ChartKind::Bar => {
            let group_width = slot_width * 0.72_f32;
            let series_count = spec.series.len().max(1) as f32;
            let bar_width = (group_width / series_count * 0.86_f32).max(2.0_f32);
            for (category_index, _) in spec.categories.iter().enumerate() {
                let group_x = plot.x
                    + slot_width * category_index as f32
                    + (slot_width - group_width) * 0.5_f32;
                for (series_index, series) in spec.series.iter().enumerate() {
                    let value = series
                        .values
                        .get(category_index)
                        .copied()
                        .filter(|value| value.is_finite())
                        .unwrap_or(0.0_f32);
                    let y = value_y(value, min_value, max_value, plot.y, plot.height);
                    let top = y.min(zero_y);
                    let bottom = y.max(zero_y);
                    elements.push(shape_element(
                        alloc(),
                        format!("Chart Bar {}-{}-{}", group_id, category_index, series_index),
                        ShapeKind::Rectangle { corner_radius: 0.0 },
                        group_x + series_index as f32 * (group_width / series_count),
                        top,
                        bar_width,
                        (bottom - top).max(0.5_f32),
                        solid(series_colors[series_index]),
                        no_stroke(),
                        ShadowEffect::default(),
                        layer_id,
                    ));
                }
            }
        }
        ChartKind::StackedBar => {
            let bar_width = slot_width * 0.58_f32;
            for (category_index, _) in spec.categories.iter().enumerate() {
                let bar_x = plot.x
                    + slot_width * category_index as f32
                    + (slot_width - bar_width) * 0.5_f32;
                let mut positive = 0.0_f32;
                let mut negative = 0.0_f32;
                for (series_index, series) in spec.series.iter().enumerate() {
                    let value = series
                        .values
                        .get(category_index)
                        .copied()
                        .filter(|value| value.is_finite())
                        .unwrap_or(0.0_f32);
                    let (start, end) = if value >= 0.0_f32 {
                        let start = positive;
                        positive += value;
                        (start, positive)
                    } else {
                        let start = negative;
                        negative += value;
                        (start, negative)
                    };
                    let y_start = value_y(start, min_value, max_value, plot.y, plot.height);
                    let y_end = value_y(end, min_value, max_value, plot.y, plot.height);
                    let top = y_start.min(y_end);
                    let bottom = y_start.max(y_end);
                    elements.push(shape_element(
                        alloc(),
                        format!(
                            "Chart Stack {}-{}-{}",
                            group_id, category_index, series_index
                        ),
                        ShapeKind::Rectangle { corner_radius: 0.0 },
                        bar_x,
                        top,
                        bar_width,
                        (bottom - top).max(0.5_f32),
                        solid(series_colors[series_index]),
                        no_stroke(),
                        ShadowEffect::default(),
                        layer_id,
                    ));
                }
            }
        }
        ChartKind::Line => {
            let center = |index: usize| plot.x + slot_width * (index as f32 + 0.5_f32);
            for (series_index, series) in spec.series.iter().enumerate() {
                let mut previous: Option<Pos2> = None;
                for category_index in 0..category_count {
                    let value = series
                        .values
                        .get(category_index)
                        .copied()
                        .filter(|value| value.is_finite())
                        .unwrap_or(0.0_f32);
                    let point = pos2(
                        center(category_index),
                        value_y(value, min_value, max_value, plot.y, plot.height),
                    );
                    if let Some(from) = previous {
                        elements.push(rotate_segment(
                            alloc(),
                            format!(
                                "Chart Line {}-{}-{}",
                                group_id, category_index, series_index
                            ),
                            from,
                            point,
                            1.8_f32,
                            series_colors[series_index],
                            layer_id,
                        ));
                    }
                    elements.push(shape_element(
                        alloc(),
                        format!(
                            "Chart Marker {}-{}-{}",
                            group_id, category_index, series_index
                        ),
                        ShapeKind::Ellipse,
                        point.x - 2.5_f32,
                        point.y - 2.5_f32,
                        5.0_f32,
                        5.0_f32,
                        solid(series_colors[series_index]),
                        no_stroke(),
                        ShadowEffect::default(),
                        layer_id,
                    ));
                    previous = Some(point);
                }
            }
        }
    }
    (elements, next_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChartSeries, ChartSpec};

    fn sample_spec(kind: ChartKind) -> ChartSpec {
        ChartSpec {
            kind,
            title: "Sales".to_string(),
            categories: vec!["Q1".to_string(), "Q2".to_string(), "Q3".to_string()],
            series: vec![ChartSeries {
                name: "Revenue".to_string(),
                values: vec![12.0_f32, 18.0_f32, 15.0_f32],
            }],
        }
    }

    #[test]
    fn chart_builders_produce_native_group_elements() {
        for kind in [ChartKind::Bar, ChartKind::StackedBar, ChartKind::Line] {
            let (elements, next_id) = build_chart_elements(
                &sample_spec(kind),
                pos2(10.0_f32, 20.0_f32),
                420.0_f32,
                280.0_f32,
                100,
                7,
                1,
            );
            assert!(elements.len() > 8);
            assert!(next_id > 100);
            assert!(elements
                .iter()
                .any(|elem| elem.name.starts_with("Chart Title")));
            assert!(elements.iter().all(|elem| elem.layer_id == 1));
        }
    }

    #[test]
    fn empty_chart_still_has_a_background_and_placeholder() {
        let spec = ChartSpec {
            title: String::new(),
            ..ChartSpec::default()
        };
        let (elements, _) =
            build_chart_elements(&spec, pos2(0.0_f32, 0.0_f32), 300.0_f32, 200.0_f32, 1, 2, 1);
        assert!(elements
            .iter()
            .any(|elem| elem.name.starts_with("Chart Background")));
        assert!(elements
            .iter()
            .any(|elem| elem.name.starts_with("Chart Empty")));
    }
}
