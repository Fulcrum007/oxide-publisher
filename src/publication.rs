//! Long-document helpers: heading discovery for generated contents, bookmarks, and indexes.

use crate::model::{ElementId, ElementPayload, PublisherDocument};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingEntry {
    pub element_id: ElementId,
    pub level: usize,
    pub title: String,
    pub page_index: usize,
    pub page_label: String,
}

fn heading_level(style_name: &str) -> Option<usize> {
    let lower = style_name.trim().to_lowercase();
    if !lower.starts_with("heading") {
        return None;
    }
    let suffix = lower["heading".len()..].trim();
    Some(
        suffix
            .parse::<usize>()
            .ok()
            .filter(|level| (1..=6).contains(level))
            .unwrap_or(1),
    )
}

/// Collect heading-styled text frames in reading order, with resolved page numbers.
pub fn heading_entries(doc: &PublisherDocument) -> Vec<HeadingEntry> {
    let style_names: std::collections::HashMap<u64, &str> = doc
        .text_styles
        .iter()
        .map(|style| (style.id, style.name.as_str()))
        .collect();
    let mut entries = Vec::new();
    for (page_index, page) in doc.pages.iter().enumerate() {
        let mut page_entries: Vec<(f32, f32, HeadingEntry)> = Vec::new();
        for (id, elem) in &page.elements {
            let ElementPayload::TextFrame {
                text,
                paragraph_style_id,
                ..
            } = &elem.payload
            else {
                continue;
            };
            let Some(style_id) = paragraph_style_id else {
                continue;
            };
            let Some(style_name) = style_names.get(style_id) else {
                continue;
            };
            let Some(level) = heading_level(style_name) else {
                continue;
            };
            let display = doc.format_text_for_page(text, page_index);
            let title = display
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("")
                .to_string();
            if title.is_empty() {
                continue;
            }
            let rect = elem.rect();
            page_entries.push((
                rect.min.y,
                rect.min.x,
                HeadingEntry {
                    element_id: *id,
                    level,
                    title,
                    page_index,
                    page_label: doc.resolve_page_number(page_index),
                },
            ));
        }
        page_entries.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        });
        entries.extend(page_entries.into_iter().map(|(_, _, entry)| entry));
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        DocumentTextStyle, ElementPayload, LayoutElement, PageFormat, PublisherDocument,
        TextAutoSize, TextStyle,
    };

    fn heading_frame(id: u64, style_id: u64, y: f32, text: &str) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Heading {id}"),
            x: 40.0_f32,
            y,
            width: 400.0_f32,
            height: 40.0_f32,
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
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: Default::default(),
                is_overset: false,
                paragraph_style_id: Some(style_id),
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0_f32,
                text_path: None,
            },
        }
    }

    #[test]
    fn heading_entries_follow_page_and_visual_order() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.text_styles.push(DocumentTextStyle {
            id: 1,
            name: "Heading 2".to_string(),
            ..DocumentTextStyle::default()
        });
        doc.text_styles.push(DocumentTextStyle {
            id: 2,
            name: "Body".to_string(),
            ..DocumentTextStyle::default()
        });
        doc.pages[0]
            .elements
            .insert(2, heading_frame(2, 1, 200.0_f32, "Later"));
        doc.pages[0]
            .elements
            .insert(1, heading_frame(1, 1, 100.0_f32, "Earlier"));
        doc.pages[0]
            .elements
            .insert(3, heading_frame(3, 2, 50.0_f32, "Not a heading"));
        let entries = heading_entries(&doc);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].title, "Earlier");
        assert_eq!(entries[1].title, "Later");
        assert_eq!(entries[0].level, 2);
        assert_eq!(entries[0].page_label, doc.resolve_page_number(0));
    }
}
