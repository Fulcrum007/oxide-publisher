//! Smart connector attachment resolution and orthogonal routing.

use crate::model::{
    ElementId, LayoutElement, PublisherDocument, SmartConnectorBinding, SmartConnectorEndpoint,
    SmartConnectorPort,
};
use eframe::egui::{pos2, vec2, Pos2, Vec2};
use std::collections::HashMap;

const CONNECTOR_STUB_PT: f32 = 18.0_f32;
const EPSILON: f32 = 0.01_f32;

impl PublisherDocument {
    /// Recompute smart connector bounding boxes from live target geometry.
    pub fn refresh_smart_connectors(&mut self) -> bool {
        crate::connectors::refresh_smart_connectors(self)
    }
}

fn find_element(doc: &PublisherDocument, id: ElementId) -> Option<&LayoutElement> {
    for page in &doc.pages {
        if let Some(elem) = page.elements.get(&id) {
            return Some(elem);
        }
    }
    doc.master_page.elements.get(&id)
}

fn automatic_port(from_center: Pos2, toward: Pos2) -> SmartConnectorPort {
    let dx = toward.x - from_center.x;
    let dy = toward.y - from_center.y;
    if dx.abs() >= dy.abs() {
        if dx >= 0.0_f32 {
            SmartConnectorPort::Right
        } else {
            SmartConnectorPort::Left
        }
    } else if dy >= 0.0_f32 {
        SmartConnectorPort::Bottom
    } else {
        SmartConnectorPort::Top
    }
}

fn resolve_port(
    elem: &LayoutElement,
    configured: SmartConnectorPort,
    other_center: Pos2,
) -> (SmartConnectorPort, Pos2, Vec2) {
    let rect = elem.rect();
    let center = rect.center();
    let port = if configured == SmartConnectorPort::Auto {
        automatic_port(center, other_center)
    } else {
        configured
    };
    let (local, direction) = match port {
        SmartConnectorPort::Top => (pos2(center.x, rect.top()), vec2(0.0_f32, -1.0_f32)),
        SmartConnectorPort::Right => (pos2(rect.right(), center.y), vec2(1.0_f32, 0.0_f32)),
        SmartConnectorPort::Bottom => (pos2(center.x, rect.bottom()), vec2(0.0_f32, 1.0_f32)),
        SmartConnectorPort::Left => (pos2(rect.left(), center.y), vec2(-1.0_f32, 0.0_f32)),
        SmartConnectorPort::Auto => unreachable!("automatic port was resolved above"),
    };
    let rad = elem.rotation_deg.to_radians();
    let (sin, cos) = rad.sin_cos();
    let rotate = |v: Vec2| vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
    let offset = local - center;
    (port, center + rotate(offset), rotate(direction))
}

fn is_horizontal(port: SmartConnectorPort) -> bool {
    matches!(port, SmartConnectorPort::Left | SmartConnectorPort::Right)
}

fn push_distinct(points: &mut Vec<Pos2>, point: Pos2) {
    if points
        .last()
        .map(|previous| (*previous - point).length() > EPSILON)
        .unwrap_or(true)
    {
        points.push(point);
    }
}

fn curved_route_points(
    start_port: SmartConnectorPort,
    start: Pos2,
    end_port: SmartConnectorPort,
    end: Pos2,
) -> Vec<Pos2> {
    let start_stub = start
        + match start_port {
            SmartConnectorPort::Top => vec2(0.0_f32, -CONNECTOR_STUB_PT),
            SmartConnectorPort::Right => vec2(CONNECTOR_STUB_PT, 0.0_f32),
            SmartConnectorPort::Bottom => vec2(0.0_f32, CONNECTOR_STUB_PT),
            SmartConnectorPort::Left => vec2(-CONNECTOR_STUB_PT, 0.0_f32),
            SmartConnectorPort::Auto => Vec2::ZERO,
        };
    let end_stub = end
        + match end_port {
            SmartConnectorPort::Top => vec2(0.0_f32, -CONNECTOR_STUB_PT),
            SmartConnectorPort::Right => vec2(CONNECTOR_STUB_PT, 0.0_f32),
            SmartConnectorPort::Bottom => vec2(0.0_f32, CONNECTOR_STUB_PT),
            SmartConnectorPort::Left => vec2(-CONNECTOR_STUB_PT, 0.0_f32),
            SmartConnectorPort::Auto => Vec2::ZERO,
        };
    let mut points = Vec::with_capacity(8);
    push_distinct(&mut points, start);
    push_distinct(&mut points, start_stub);
    let start_horizontal = is_horizontal(start_port);
    let end_horizontal = is_horizontal(end_port);
    match (start_horizontal, end_horizontal) {
        (true, true) => {
            let mid_x = (start_stub.x + end_stub.x) * 0.5_f32;
            push_distinct(&mut points, pos2(mid_x, start_stub.y));
            push_distinct(&mut points, pos2(mid_x, end_stub.y));
        }
        (false, false) => {
            let mid_y = (start_stub.y + end_stub.y) * 0.5_f32;
            push_distinct(&mut points, pos2(start_stub.x, mid_y));
            push_distinct(&mut points, pos2(end_stub.x, mid_y));
        }
        (true, false) => {
            push_distinct(&mut points, pos2(end_stub.x, start_stub.y));
        }
        (false, true) => {
            push_distinct(&mut points, pos2(start_stub.x, end_stub.y));
        }
    }
    push_distinct(&mut points, end_stub);
    push_distinct(&mut points, end);
    points
}

/// Resolve a connector's live polyline in document coordinates. Returns `None` when the
/// element is not a smart connector or either target no longer exists.
pub fn smart_connector_route(
    doc: &PublisherDocument,
    connector: &LayoutElement,
) -> Option<Vec<Pos2>> {
    let binding = connector.smart_connector?;
    if binding.start.element_id == 0
        || binding.end.element_id == 0
        || binding.start.element_id == connector.id
        || binding.end.element_id == connector.id
    {
        return None;
    }
    let start_elem = find_element(doc, binding.start.element_id)?;
    let end_elem = find_element(doc, binding.end.element_id)?;
    let start_center = start_elem.rect().center();
    let end_center = end_elem.rect().center();
    let (start_port, start, _) = resolve_port(start_elem, binding.start.port, end_center);
    let (end_port, end, _) = resolve_port(end_elem, binding.end.port, start_center);
    Some(curved_route_points(start_port, start, end_port, end))
}

fn route_bbox(points: &[Pos2]) -> Option<(f32, f32, f32, f32)> {
    let first = *points.first()?;
    let mut min_x = first.x;
    let mut max_x = first.x;
    let mut min_y = first.y;
    let mut max_y = first.y;
    for point in points.iter().skip(1) {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    Some((
        min_x,
        min_y,
        (max_x - min_x).max(1.0_f32),
        (max_y - min_y).max(1.0_f32),
    ))
}

/// Refresh stored connector bounding boxes so selection, hit-testing, and saved geometry match
/// the live attachment routes. Returns true when anything changed.
pub fn refresh_smart_connectors(doc: &mut PublisherDocument) -> bool {
    let mut locations: Vec<(bool, usize, ElementId)> = Vec::new();
    for (page_index, page) in doc.pages.iter().enumerate() {
        for (id, elem) in &page.elements {
            if elem.smart_connector.is_some() {
                locations.push((false, page_index, *id));
            }
        }
    }
    for (id, elem) in &doc.master_page.elements {
        if elem.smart_connector.is_some() {
            locations.push((true, 0, *id));
        }
    }

    let mut updates = Vec::new();
    let mut detach = Vec::new();
    for (is_master, page_index, id) in locations {
        let elem = if is_master {
            doc.master_page.elements.get(&id)
        } else {
            doc.pages
                .get(page_index)
                .and_then(|page| page.elements.get(&id))
        };
        let Some(elem) = elem else {
            continue;
        };
        let Some(points) = smart_connector_route(doc, elem) else {
            detach.push((is_master, page_index, id));
            continue;
        };
        let Some((x, y, width, height)) = route_bbox(&points) else {
            continue;
        };
        if (elem.x - x).abs() > EPSILON
            || (elem.y - y).abs() > EPSILON
            || (elem.width - width).abs() > EPSILON
            || (elem.height - height).abs() > EPSILON
            || elem.rotation_deg.abs() > EPSILON
        {
            updates.push((is_master, page_index, id, x, y, width, height));
        }
    }
    for (is_master, page_index, id, x, y, width, height) in &updates {
        let elem = if *is_master {
            doc.master_page.elements.get_mut(id)
        } else {
            doc.pages
                .get_mut(*page_index)
                .and_then(|page| page.elements.get_mut(id))
        };
        if let Some(elem) = elem {
            elem.x = *x;
            elem.y = *y;
            elem.width = *width;
            elem.height = *height;
            elem.rotation_deg = 0.0_f32;
        }
    }
    for (is_master, page_index, id) in &detach {
        let elem = if *is_master {
            doc.master_page.elements.get_mut(id)
        } else {
            doc.pages
                .get_mut(*page_index)
                .and_then(|page| page.elements.get_mut(id))
        };
        if let Some(elem) = elem {
            elem.smart_connector = None;
        }
    }
    !updates.is_empty() || !detach.is_empty()
}

/// Remap smart-connector target IDs after a copy/paste or page re-key. A binding whose target
/// is not part of the remapped element set is detached instead of following an unrelated object.
pub fn remap_smart_connector_bindings(
    elements: &mut [LayoutElement],
    old_to_new: &HashMap<ElementId, ElementId>,
) {
    for elem in elements {
        let Some(binding) = elem.smart_connector.as_mut() else {
            continue;
        };
        let remap = |endpoint: &mut SmartConnectorEndpoint| {
            if let Some(new_id) = old_to_new.get(&endpoint.element_id) {
                endpoint.element_id = *new_id;
            } else {
                endpoint.element_id = 0;
            }
        };
        remap(&mut binding.start);
        remap(&mut binding.end);
        if binding.start.element_id == 0
            || binding.end.element_id == 0
            || binding.start.element_id == binding.end.element_id
        {
            elem.smart_connector = None;
        }
    }
}

/// Build a fresh binding between two selected elements, choosing the facing sides automatically.
pub fn binding_between(start_id: ElementId, end_id: ElementId) -> Option<SmartConnectorBinding> {
    if start_id == 0 || end_id == 0 || start_id == end_id {
        return None;
    }
    Some(SmartConnectorBinding {
        start: SmartConnectorEndpoint {
            element_id: start_id,
            port: SmartConnectorPort::Auto,
        },
        end: SmartConnectorEndpoint {
            element_id: end_id,
            port: SmartConnectorPort::Auto,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ElementPayload, FillStyle, LayoutElement, PageFormat, PublisherDocument, ShadowEffect,
        ShapeKind, StrokeStyle,
    };

    fn rect_elem(id: ElementId, x: f32, y: f32, w: f32, h: f32) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Rect {id}"),
            x,
            y,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle { corner_radius: 0.0 },
                fill: FillStyle::None,
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },

            vector_path: None,
        }
    }

    fn connector_elem(id: ElementId, binding: SmartConnectorBinding) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Connector {id}"),
            x: 0.0_f32,
            y: 0.0_f32,
            width: 1.0_f32,
            height: 1.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: Some(binding),
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::OrthogonalConnector,
                fill: FillStyle::None,
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },

            vector_path: None,
        }
    }

    #[test]
    fn smart_connector_routes_between_facing_sides_and_updates_after_move() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, rect_elem(1, 40.0, 80.0, 100.0, 60.0));
        doc.pages[0]
            .elements
            .insert(2, rect_elem(2, 260.0, 120.0, 100.0, 60.0));
        let binding = binding_between(1, 2).expect("binding");
        doc.pages[0].elements.insert(3, connector_elem(3, binding));

        let before =
            smart_connector_route(&doc, doc.pages[0].elements.get(&3).unwrap()).expect("route");
        assert!(before.len() >= 4);
        assert!(refresh_smart_connectors(&mut doc));
        let connector = doc.pages[0].elements.get(&3).unwrap();
        assert!(connector.width > 100.0_f32);
        assert!(connector.rotation_deg.abs() < 0.001_f32);
        let before_height = connector.height;

        if let Some(elem) = doc.pages[0].elements.get_mut(&2) {
            elem.x += 40.0_f32;
            elem.y += 30.0_f32;
        }
        assert!(refresh_smart_connectors(&mut doc));
        let connector = doc.pages[0].elements.get(&3).unwrap();
        assert_ne!(connector.height, before_height);

        let after = smart_connector_route(&doc, connector).expect("route after move");
        assert!(after.len() >= 4);
        for pair in before.windows(2).chain(after.windows(2)) {
            assert!(
                (pair[0].x - pair[1].x).abs() < 0.001_f32
                    || (pair[0].y - pair[1].y).abs() < 0.001_f32,
                "segments should be orthogonal"
            );
        }
    }

    #[test]
    fn missing_target_detaches_route_without_panicking() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(2, rect_elem(2, 260.0, 120.0, 100.0, 60.0));
        let binding = SmartConnectorBinding {
            start: SmartConnectorEndpoint {
                element_id: 99,
                port: SmartConnectorPort::Auto,
            },
            end: SmartConnectorEndpoint {
                element_id: 2,
                port: SmartConnectorPort::Auto,
            },
        };
        doc.pages[0].elements.insert(3, connector_elem(3, binding));
        assert!(smart_connector_route(&doc, doc.pages[0].elements.get(&3).unwrap()).is_none());
        assert!(refresh_smart_connectors(&mut doc));
        assert!(doc.pages[0]
            .elements
            .get(&3)
            .unwrap()
            .smart_connector
            .is_none());
    }

    #[test]
    fn remapping_clears_bindings_whose_targets_are_not_copied() {
        let binding = binding_between(1, 2).expect("binding");
        let mut elements = vec![connector_elem(3, binding)];
        remap_smart_connector_bindings(&mut elements, &HashMap::from([(1, 10), (2, 11)]));
        let binding = elements[0].smart_connector.expect("remapped binding");
        assert_eq!(binding.start.element_id, 10);
        assert_eq!(binding.end.element_id, 11);

        let mut orphan = vec![connector_elem(3, binding_between(1, 2).expect("binding"))];
        remap_smart_connector_bindings(&mut orphan, &HashMap::new());
        assert!(orphan[0].smart_connector.is_none());
    }
}
