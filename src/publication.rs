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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub term: String,
    pub pages: String,
    /// One target element per page occurrence, in page order, for live page-cell tokens.
    pub page_targets: Vec<ElementId>,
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

fn contains_word_case_insensitive(haystack: &str, term: &str) -> bool {
    let haystack = haystack.to_lowercase();
    let term = term.to_lowercase();
    if term.is_empty() {
        return false;
    }
    haystack.match_indices(&term).any(|(index, _)| {
        let before = haystack[..index].chars().next_back();
        let after = haystack[index + term.len()..].chars().next();
        !before.map(|ch| ch.is_alphanumeric()).unwrap_or(false)
            && !after.map(|ch| ch.is_alphanumeric()).unwrap_or(false)
    })
}

/// Parse comma/semicolon/newline-separated index terms, deduplicating case-insensitively.
pub fn parse_index_terms(input: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut terms = Vec::new();
    for raw in input.split(|ch: char| ch == ',' || ch == ';' || ch.is_ascii_whitespace()) {
        let term = raw.trim();
        if term.is_empty() {
            continue;
        }
        let key = term.to_lowercase();
        if seen.insert(key) {
            terms.push(term.to_string());
            if terms.len() >= 1000 {
                break;
            }
        }
    }
    terms
}

/// Numeric endnote/footnote markers found in a single text string, in occurrence order.
pub fn endnote_ids_in_text(text: &str) -> Vec<u64> {
    let mut ids = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{#endnote:") {
        let after_open = &rest[start + "{#endnote:".len()..];
        let Some(close) = after_open.find('}') else {
            break;
        };
        if let Ok(id) = after_open[..close].trim().parse::<u64>() {
            ids.push(id);
        }
        rest = &after_open[close + 1..];
    }
    ids
}

/// Rewrite `{#endnote:N}` marker IDs according to `mapping`, preserving all other text.
pub fn rewrite_endnote_ids(text: &str, mapping: &std::collections::BTreeMap<u64, u64>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{#endnote:") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + "{#endnote:".len()..];
        let Some(close) = after_open.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let raw = after_open[..close].trim();
        if let Ok(id) = raw.parse::<u64>() {
            if let Some(new_id) = mapping.get(&id) {
                out.push_str(&format!("{{#endnote:{}}}", new_id));
            } else {
                out.push_str(&rest[start..start + "{#endnote:".len() + close + 1]);
            }
        } else {
            out.push_str(&rest[start..start + "{#endnote:".len() + close + 1]);
        }
        rest = &after_open[close + 1..];
    }
    out.push_str(rest);
    out
}

fn element_search_text(
    doc: &PublisherDocument,
    elem: &crate::model::LayoutElement,
    page_index: usize,
) -> String {
    match &elem.payload {
        ElementPayload::TextFrame { text, .. } => doc.format_text_for_page(text, page_index),
        ElementPayload::Table { cells, .. } => cells
            .iter()
            .flat_map(|row| row.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Find pages containing each index term (case-insensitive, whole-word matching) across text
/// frames and table cells. Page labels use the document's page-numbering formats.
pub fn index_entries(doc: &PublisherDocument, terms: &[String]) -> Vec<IndexEntry> {
    let mut entries = Vec::new();
    for term in terms {
        let term = term.trim();
        if term.is_empty() {
            continue;
        }
        let mut page_targets: std::collections::BTreeMap<usize, ElementId> =
            std::collections::BTreeMap::new();
        for (page_index, page) in doc.pages.iter().enumerate() {
            for elem in page.elements.values() {
                if contains_word_case_insensitive(&element_search_text(doc, elem, page_index), term)
                {
                    page_targets.entry(page_index).or_insert(elem.id);
                    break;
                }
            }
        }
        if !page_targets.is_empty() {
            entries.push(IndexEntry {
                term: term.to_string(),
                pages: page_targets
                    .keys()
                    .copied()
                    .map(|index| doc.resolve_page_number(index))
                    .collect::<Vec<_>>()
                    .join(", "),
                page_targets: page_targets.values().copied().collect(),
            });
        }
    }
    entries.sort_by_key(|entry| entry.term.to_lowercase());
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

    #[test]
    fn index_entries_match_whole_words_on_resolved_pages() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages
            .push(crate::model::DocumentPage::new(2, "Page 2".to_string()));
        let mut first = heading_frame(1, 0, 50.0_f32, "The artist is here");
        first.payload = ElementPayload::TextFrame {
            text: "The artist is here".to_string(),
            style: TextStyle::default(),
            columns: 1,
            column_gutter_pt: 0.0_f32,
            padding_pt: [0.0_f32; 4],
            vertical_align: Default::default(),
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
        };
        doc.pages[0].elements.insert(1, first);
        let second = heading_frame(2, 0, 50.0_f32, "Art in the second page");
        doc.pages[1].elements.insert(2, second);
        let entries = index_entries(&doc, &["art".to_string(), "artist".to_string()]);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].term, "art");
        assert_eq!(entries[0].pages, doc.resolve_page_number(1));
        assert_eq!(entries[0].page_targets, vec![2]);
        assert_eq!(entries[1].term, "artist");
        assert_eq!(entries[1].pages, doc.resolve_page_number(0));
        assert_eq!(entries[1].page_targets, vec![1]);
    }

    #[test]
    fn endnote_ids_are_read_in_order_and_ignore_malformed_tokens() {
        assert_eq!(
            endnote_ids_in_text("A{#endnote:2} B{#endnote:1} C{#endnote:2}"),
            vec![2, 1, 2]
        );
        assert_eq!(
            endnote_ids_in_text("{#endnote:nope} {#endnote:} {#endnote:7"),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn endnote_ids_can_be_rewritten_without_touching_other_text() {
        let mut mapping = std::collections::BTreeMap::new();
        mapping.insert(5, 1);
        mapping.insert(2, 2);
        assert_eq!(
            rewrite_endnote_ids("A{#endnote:5} B{#endnote:2} C{#endnote:9}", &mapping),
            "A{#endnote:1} B{#endnote:2} C{#endnote:9}"
        );
    }

    #[test]
    fn index_terms_are_deduplicated_case_insensitively() {
        let terms = parse_index_terms("Alpha, beta; alpha\nGamma");
        assert_eq!(terms, vec!["Alpha", "beta", "Gamma"]);
    }
}
