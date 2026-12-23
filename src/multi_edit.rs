//! Multi-selection inspector propagation.
//!
//! The inspector edits one "primary" element (the last-clicked object). When
//! several objects are selected, the same editable properties are propagated
//! to the rest of the selection. Only formatting/geometry fields are copied;
//! identity, text content, table contents/dimensions, image paths and
//! computed fields are deliberately excluded so a multi-edit can never
//! overwrite another object's content.

use crate::*;
use serde_json::Value;
use std::collections::BTreeSet;

/// One changed editable property, addressed from the root of serialized
/// [`LayoutElement`] JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct EditableChange {
    pub path: Vec<&'static str>,
    pub value: Value,
}

fn payload_variant(elem: &LayoutElement) -> Option<&'static str> {
    match &elem.payload {
        ElementPayload::TextFrame { .. } => Some("TextFrame"),
        ElementPayload::Shape { .. } => Some("Shape"),
        ElementPayload::Table { .. } => Some("Table"),
        ElementPayload::PictureFrame { .. } => Some("PictureFrame"),
    }
}

fn allowed_top_level() -> &'static [&'static str] {
    &["x", "y", "width", "height", "rotation_deg", "opacity"]
}

fn allowed_payload_fields(variant: &str) -> &'static [&'static str] {
    match variant {
        "TextFrame" => &[
            "style",
            "columns",
            "column_gutter_pt",
            "padding_pt",
            "vertical_align",
        ],
        "Shape" => &["fill", "stroke", "shadow"],
        "Table" => &[
            "cell_padding_pt",
            "border_color",
            "border_width",
            "header_fill",
            "alt_row_fill",
        ],
        "PictureFrame" => &[
            "fill",
            "stroke",
            "corner_radius",
            "shadow",
            "crop",
            "color_mode",
            "flip_h",
            "flip_v",
        ],
        _ => &[],
    }
}

fn value_at<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = root;
    for seg in path {
        cur = cur.get(*seg)?;
    }
    Some(cur)
}

/// Replace `value` at `path`, creating no intermediate objects: the path must
/// already exist in the target. Returns false when the target does not have
/// that field (for example a different payload variant).
fn replace_at(root: &mut Value, path: &[&str], value: Value) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    let mut cur = root;
    for seg in parents {
        match cur.get_mut(*seg) {
            Some(next) => cur = next,
            None => return false,
        }
    }
    match cur.get_mut(*last) {
        Some(slot) => {
            *slot = value;
            true
        }
        None => false,
    }
}

/// Computes the list of editable properties that differ between two versions
/// of the primary element.
pub fn editable_changes(before: &LayoutElement, after: &LayoutElement) -> Vec<EditableChange> {
    let (Ok(before_v), Ok(after_v)) = (serde_json::to_value(before), serde_json::to_value(after))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for field in allowed_top_level() {
        let path = vec![*field];
        let (Some(b), Some(a)) = (value_at(&before_v, &path), value_at(&after_v, &path)) else {
            continue;
        };
        if b != a {
            out.push(EditableChange {
                path,
                value: a.clone(),
            });
        }
    }
    if let Some(variant) = payload_variant(after) {
        // Only propagate within the same payload kind as the primary. A shape
        // fill/style edit must not be written into a picture or text payload.
        for field in allowed_payload_fields(variant) {
            let path = vec!["payload", variant, *field];
            let (Some(b), Some(a)) = (value_at(&before_v, &path), value_at(&after_v, &path)) else {
                continue;
            };
            if b != a {
                out.push(EditableChange {
                    path,
                    value: a.clone(),
                });
            }
        }
    }
    out
}

/// Applies editable changes to one target element. Returns true when at least
/// one field was actually present and updated.
pub fn apply_editable_changes(target: &mut LayoutElement, changes: &[EditableChange]) -> bool {
    if changes.is_empty() {
        return false;
    }
    let Ok(mut value) = serde_json::to_value(&*target) else {
        return false;
    };
    let mut applied = 0usize;
    for change in changes {
        if replace_at(&mut value, &change.path, change.value.clone()) {
            applied += 1;
        }
    }
    if applied == 0 {
        return false;
    }
    match serde_json::from_value::<LayoutElement>(value) {
        Ok(updated) => {
            *target = updated;
            true
        }
        Err(_) => false,
    }
}

/// Propagates the primary edit to the rest of the selected elements on the same
/// page. Locked targets are skipped. Returns the number of elements updated.
pub fn propagate_primary_edit(
    page: &mut DocumentPage,
    selected_ids: &BTreeSet<ElementId>,
    primary_id: ElementId,
    primary_before: &LayoutElement,
    primary_after: &LayoutElement,
) -> usize {
    let changes = editable_changes(primary_before, primary_after);
    if changes.is_empty() {
        return 0;
    }
    let mut updated = 0usize;
    for id in selected_ids {
        if *id == primary_id {
            continue;
        }
        if let Some(target) = page.elements.get_mut(id) {
            if target.locked {
                continue;
            }
            if apply_editable_changes(target, &changes) {
                updated += 1;
            }
        }
    }
    updated
}

/// Captures the pre-edit state of all selected elements (plus the primary, if
/// it is not in `selected_ids`) for a multi-element undo snapshot.
pub fn capture_selected_before(
    page: &DocumentPage,
    selected_ids: &BTreeSet<ElementId>,
    primary_id: ElementId,
) -> Vec<(ElementId, LayoutElement)> {
    let mut ids: BTreeSet<ElementId> = selected_ids.clone();
    ids.insert(primary_id);
    ids.into_iter()
        .filter_map(|id| page.elements.get(&id).map(|elem| (id, elem.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_elem(id: ElementId, text: &str) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Text {}", id),
            x: 10.0,
            y: 20.0,
            width: 200.0,
            height: 80.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 12.0,
                padding_pt: [4.0; 4],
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

    #[test]
    fn geometry_and_style_propagate_but_text_content_does_not() {
        let mut page = DocumentPage::new(1, "Page 1".to_string());
        let before = text_elem(1, "Primary text");
        let mut after = before.clone();
        after.x = 99.0;
        after.width = 240.0;
        after.opacity = 0.5;
        if let ElementPayload::TextFrame { style, text, .. } = &mut after.payload {
            style.font_size = 22.0;
            style.bold = true;
            *text = "Edited primary text".to_string();
        }
        let other = text_elem(2, "Other text");
        let mut locked = text_elem(3, "Locked text");
        locked.locked = true;
        page.elements.insert(1, after.clone());
        page.elements.insert(2, other.clone());
        page.elements.insert(3, locked.clone());
        let selected: BTreeSet<ElementId> = [1, 2, 3].into_iter().collect();

        let changes = editable_changes(&before, &after);
        // Text content must never be in the diff.
        assert!(changes.iter().all(|c| !c.path.contains(&"text")));
        assert!(changes.iter().any(|c| c.path == vec!["x"]));
        assert!(changes
            .iter()
            .any(|c| c.path == vec!["payload", "TextFrame", "style"]));

        let updated = propagate_primary_edit(&mut page, &selected, 1, &before, &after);
        assert_eq!(updated, 1, "only the unlocked non-primary target changes");

        let target = &page.elements[&2];
        assert_eq!(target.x, 99.0);
        assert_eq!(target.width, 240.0);
        assert_eq!(target.opacity, 0.5);
        match &target.payload {
            ElementPayload::TextFrame { text, style, .. } => {
                assert_eq!(text, "Other text");
                assert_eq!(style.font_size, 22.0);
                assert!(style.bold);
            }
            _ => panic!("unexpected payload"),
        }
        // Locked target is untouched.
        assert_eq!(page.elements[&3].x, 10.0);
    }

    #[test]
    fn payload_fields_do_not_cross_element_variants() {
        let mut page = DocumentPage::new(1, "Page 1".to_string());
        let before = text_elem(1, "Text");
        let mut after = before.clone();
        after.x = 42.0;
        if let ElementPayload::TextFrame { style, .. } = &mut after.payload {
            style.font_size = 30.0;
        }
        let shape = LayoutElement {
            id: 2,
            name: "Shape".to_string(),
            x: 0.0,
            y: 0.0,
            width: 50.0,
            height: 50.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle { corner_radius: 0.0 },
                fill: FillStyle::Solid([255, 0, 0, 255]),
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },
            smart_connector: None,

            vector_path: None,
        };
        page.elements.insert(1, after.clone());
        page.elements.insert(2, shape);
        let selected: BTreeSet<ElementId> = [1, 2].into_iter().collect();
        let updated = propagate_primary_edit(&mut page, &selected, 1, &before, &after);
        assert_eq!(updated, 1);
        // Geometry shared, text style ignored for the shape.
        assert_eq!(page.elements[&2].x, 42.0);
        match &page.elements[&2].payload {
            ElementPayload::Shape { fill, .. } => {
                assert_eq!(*fill, FillStyle::Solid([255, 0, 0, 255]))
            }
            _ => panic!("shape payload changed kind"),
        }
    }

    #[test]
    fn capture_selected_before_includes_primary_and_only_existing() {
        let mut page = DocumentPage::new(1, "Page 1".to_string());
        page.elements.insert(1, text_elem(1, "A"));
        page.elements.insert(2, text_elem(2, "B"));
        let selected: BTreeSet<ElementId> = [2, 99].into_iter().collect();
        let captured = capture_selected_before(&page, &selected, 1);
        let ids: BTreeSet<ElementId> = captured.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [1, 2].into_iter().collect());
    }
}
