//! Linked symbol templates: capture a group as relative elements, then instantiate/scale copies
//! without introducing a second rendering path.

use crate::model::{ElementId, LayoutElement};
use eframe::egui::{pos2, Pos2};

fn template_size(template: &[LayoutElement]) -> (f32, f32) {
    let mut width = 1.0_f32;
    let mut height = 1.0_f32;
    for elem in template {
        width = width.max(elem.x + elem.width);
        height = height.max(elem.y + elem.height);
    }
    (width.max(1.0_f32), height.max(1.0_f32))
}

/// Capture elements with their top-left normalized to the origin.
pub fn capture_template(elements: &[LayoutElement]) -> Vec<LayoutElement> {
    let min_x = elements
        .iter()
        .map(|elem| elem.x)
        .fold(f32::INFINITY, f32::min);
    let min_y = elements
        .iter()
        .map(|elem| elem.y)
        .fold(f32::INFINITY, f32::min);
    if !min_x.is_finite() || !min_y.is_finite() {
        return Vec::new();
    }
    elements
        .iter()
        .map(|elem| {
            let mut copy = elem.clone();
            copy.id = 0;
            copy.x -= min_x;
            copy.y -= min_y;
            copy.layer_id = 0;
            copy.locked = false;
            copy.smart_connector = None;
            copy
        })
        .collect()
}

pub fn template_bounds(template: &[LayoutElement]) -> (f32, f32) {
    template_size(template)
}

/// Clone a template into fresh element IDs at `origin`, scaled to `target_width/height`.
pub fn instantiate_symbol(
    template: &[LayoutElement],
    origin: Pos2,
    target_width: f32,
    target_height: f32,
    ids: &[ElementId],
    layer_id: u8,
) -> Vec<LayoutElement> {
    if template.len() != ids.len() {
        return Vec::new();
    }
    let (template_width, template_height) = template_size(template);
    let scale_x = (target_width.max(1.0_f32) / template_width).max(0.001_f32);
    let scale_y = (target_height.max(1.0_f32) / template_height).max(0.001_f32);
    template
        .iter()
        .zip(ids.iter().copied())
        .map(|(elem, id)| {
            let mut copy = elem.clone();
            copy.id = id;
            copy.x = origin.x + elem.x * scale_x;
            copy.y = origin.y + elem.y * scale_y;
            copy.width = elem.width * scale_x;
            copy.height = elem.height * scale_y;
            copy.layer_id = layer_id;
            copy.visible = true;
            copy.locked = false;
            copy.smart_connector = None;
            copy
        })
        .collect()
}

/// Center an instance on a page point.
pub fn centered_origin(center: Pos2, width: f32, height: f32) -> Pos2 {
    pos2(center.x - width * 0.5_f32, center.y - height * 0.5_f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ElementPayload, FillStyle, ShadowEffect, ShapeKind, StrokeStyle};

    fn shape(id: ElementId, x: f32, y: f32) -> LayoutElement {
        LayoutElement {
            id,
            name: "Rect".to_string(),
            x,
            y,
            width: 20.0_f32,
            height: 10.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle { corner_radius: 0.0 },
                fill: FillStyle::None,
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },
        }
    }

    #[test]
    fn capture_normalizes_origin_and_instantiate_scales() {
        let template =
            capture_template(&[shape(1, 100.0_f32, 50.0_f32), shape(2, 130.0_f32, 70.0_f32)]);
        assert_eq!(template[0].x, 0.0_f32);
        assert_eq!(template[0].y, 0.0_f32);
        assert_eq!(template[1].x, 30.0_f32);
        assert_eq!(template[1].y, 20.0_f32);
        let (w, h) = template_bounds(&template);
        assert_eq!((w, h), (50.0_f32, 30.0_f32));
        let instance = instantiate_symbol(
            &template,
            centered_origin(pos2(200.0_f32, 200.0_f32), 100.0_f32, 60.0_f32),
            100.0_f32,
            60.0_f32,
            &[10, 11],
            2,
        );
        assert_eq!(instance[0].x, 150.0_f32);
        assert_eq!(instance[1].x, 210.0_f32);
        assert_eq!(instance[0].width, 40.0_f32);
        assert_eq!(instance[0].layer_id, 2);
    }
}
