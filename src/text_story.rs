//! Story resolution and rich-text layout glue shared by canvas, PDF/raster export and preflight.
//!
//! Plain single-frame text without inline runs, hyphenation or flow links keeps using the legacy
//! `text_layout` path in callers. Any frame with character runs, hyphenation, or a previous/next
//! flow frame is laid out here with [`crate::rich_text`]:
//!
//! 1. Find the story head and frame chain (`flow_prev` / `flow_next`).
//! 2. Expand `{#token}` placeholders for the story page and map inline runs through the expansion.
//! 3. Resolve character-style runs to full styles and hand the chain to the rich layout engine.
//!
//! The returned lines already contain frame-relative positions, alignment and vertical alignment,
//! so renderers only draw each span at `frame.origin + (span.x, line.y)`.

use crate::model::{
    resolve_text_runs, CharacterStyleOverrides, DocumentCharacterStyle, ElementId, ElementPayload,
    LayoutElement, PublisherDocument, TextStyle, TextStyleRun, VerticalAlign,
};
use crate::rich_text::{self, FlowFrameSpec, RichLine, RichTextMeasurer, StyledRange};
use std::collections::{BTreeMap, HashSet};

/// Resolved layout for one frame in a story chain.
#[derive(Clone, Debug)]
pub struct StoryFrameLayout {
    pub head_id: ElementId,
    pub frame_index: usize,
    pub chain_len: usize,
    pub is_continuation: bool,
    pub empty_story: bool,
    pub lines: Vec<RichLine>,
    pub font_size: f32,
    /// True only for the last frame of a chain whose text does not fit. Intermediate frames report
    /// `overflow = false` and `has_more = true` so preflight highlights only the final frame.
    pub overflow: bool,
    pub has_more: bool,
    /// The story's base style (taken from the head frame). Continuation frames render with this
    /// style; their own `style` field is only kept for editing convenience.
    pub base_style: TextStyle,
}

/// True when a frame must be resolved through the rich/flow engine instead of the legacy layout.
pub fn renders_with_rich_path(elem: &LayoutElement) -> bool {
    match &elem.payload {
        ElementPayload::TextFrame {
            runs,
            hyphenate,
            flow_prev,
            flow_next,
            ..
        } => !runs.is_empty() || *hyphenate || flow_prev.is_some() || flow_next.is_some(),
        _ => false,
    }
}

/// Resolve a frame's story head and full chain (head first). Broken/cyclic links degrade to the
/// longest simple chain starting at the detected head; the frame itself is always included.
pub fn story_chain(
    elements: &BTreeMap<ElementId, LayoutElement>,
    start: ElementId,
) -> (ElementId, Vec<ElementId>) {
    let mut head = start;
    let mut seen: HashSet<ElementId> = HashSet::new();
    seen.insert(head);
    while let Some(prev) = text_flow_prev(elements, head) {
        if !seen.insert(prev) {
            break;
        }
        head = prev;
    }
    let mut chain = Vec::new();
    let mut seen_forward: HashSet<ElementId> = HashSet::new();
    let mut cur = Some(head);
    while let Some(id) = cur {
        if !seen_forward.insert(id) || chain.len() >= 512 {
            break;
        }
        if text_frame_is(elements, id) {
            chain.push(id);
        } else {
            break;
        }
        cur = text_flow_next(elements, id);
    }
    if chain.is_empty() {
        chain.push(head);
    }
    if !chain.contains(&start) {
        // Inconsistent links (e.g. hand-built tests); fall back to the single frame.
        chain = vec![start];
        head = start;
    }
    (head, chain)
}

fn text_frame_is(elements: &BTreeMap<ElementId, LayoutElement>, id: ElementId) -> bool {
    matches!(
        elements.get(&id).map(|e| &e.payload),
        Some(ElementPayload::TextFrame { .. })
    )
}

fn text_flow_prev(
    elements: &BTreeMap<ElementId, LayoutElement>,
    id: ElementId,
) -> Option<ElementId> {
    match &elements.get(&id)?.payload {
        ElementPayload::TextFrame { flow_prev, .. } => *flow_prev,
        _ => None,
    }
}

fn text_flow_next(
    elements: &BTreeMap<ElementId, LayoutElement>,
    id: ElementId,
) -> Option<ElementId> {
    match &elements.get(&id)?.payload {
        ElementPayload::TextFrame { flow_next, .. } => *flow_next,
        _ => None,
    }
}

/// Layout inputs for one frame of a story chain.
struct HeadText<'a> {
    text: &'a str,
    runs: &'a [TextStyleRun],
    style: &'a TextStyle,
    hyphenate: bool,
}

fn head_text<'a>(
    elements: &'a BTreeMap<ElementId, LayoutElement>,
    head: ElementId,
) -> Option<HeadText<'a>> {
    match &elements.get(&head)?.payload {
        ElementPayload::TextFrame {
            text,
            runs,
            style,
            hyphenate,
            ..
        } => Some(HeadText {
            text,
            runs,
            style,
            hyphenate: *hyphenate,
        }),
        _ => None,
    }
}

/// One mapped segment of original text -> expanded text. Literal characters are copied 1:1; token
/// replacements may change length, so run boundaries inside/around them are clamped to the whole
/// replacement.
#[derive(Clone, Copy, Debug)]
struct ExpSegment {
    orig_start: usize,
    orig_end: usize,
    exp_start: usize,
    exp_end: usize,
    is_token: bool,
}

/// Expand page/CSV tokens and map inline runs through the expansion (preserving styling on token
/// output when a run touched that token). Returns the expanded text and full-style ranges resolved
/// from the document's character styles.
fn expand_story_with_runs(
    doc: &PublisherDocument,
    page_index: usize,
    text: &str,
    runs: &[TextStyleRun],
    base_style: &TextStyle,
) -> (String, Vec<StyledRange>) {
    let mut expanded = String::with_capacity(text.len());
    let mut segments: Vec<ExpSegment> = Vec::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        if text[i..].starts_with("{#") {
            if let Some(close_rel) = text[i + 2..].find('}') {
                let token_end = i + 2 + close_rel + 1;
                let token = &text[i..token_end];
                let replacement = doc.format_text_for_page(token, page_index);
                if replacement != token {
                    let exp_start = expanded.len();
                    expanded.push_str(&replacement);
                    segments.push(ExpSegment {
                        orig_start: i,
                        orig_end: token_end,
                        exp_start,
                        exp_end: expanded.len(),
                        is_token: true,
                    });
                    i = token_end;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\u{FFFD}');
        let next = i + ch.len_utf8();
        let exp_start = expanded.len();
        expanded.push(ch);
        segments.push(ExpSegment {
            orig_start: i,
            orig_end: next,
            exp_start,
            exp_end: expanded.len(),
            is_token: false,
        });
        i = next;
    }

    let mut mapped: Vec<TextStyleRun> = Vec::new();
    for run in runs {
        let mut start = run.start.min(text.len());
        let mut end = run.end.min(text.len());
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        for seg in &segments {
            if seg.orig_end <= start || seg.orig_start >= end {
                continue;
            }
            let (exp_start, exp_end) = if seg.is_token {
                (seg.exp_start, seg.exp_end)
            } else {
                let overlap_start = start.max(seg.orig_start);
                let overlap_end = end.min(seg.orig_end);
                (
                    seg.exp_start + (overlap_start - seg.orig_start),
                    seg.exp_start + (overlap_end - seg.orig_start),
                )
            };
            if exp_end > exp_start {
                mapped.push(TextStyleRun {
                    start: exp_start,
                    end: exp_end,
                    style_id: run.style_id,
                });
            }
        }
    }
    mapped.sort_by_key(|r| (r.start, r.end));
    // Merge adjacent ranges with the same style.
    let mut merged: Vec<TextStyleRun> = Vec::new();
    for r in mapped {
        if let Some(last) = merged.last_mut() {
            if last.end == r.start && last.style_id == r.style_id {
                last.end = r.end;
                continue;
            }
        }
        merged.push(r);
    }
    let resolved = resolve_text_runs(&expanded, base_style, &merged, &doc.character_styles);
    let styled = resolved
        .into_iter()
        .map(|(start, end, style)| StyledRange { start, end, style })
        .collect();
    (expanded, styled)
}

/// Layout a single frame, resolving its story chain. Returns `None` when the frame is missing or
/// not a text frame.
pub fn layout_story_for_frame(
    doc: &PublisherDocument,
    elements: &BTreeMap<ElementId, LayoutElement>,
    page_index: usize,
    frame_id: ElementId,
    measurer: &dyn RichTextMeasurer,
) -> Option<StoryFrameLayout> {
    let (head_id, chain) = story_chain(elements, frame_id);
    let frame_index = chain.iter().position(|id| *id == frame_id)?;
    let head = head_text(elements, head_id)?;
    let (expanded, styled_runs) =
        expand_story_with_runs(doc, page_index, head.text, head.runs, head.style);
    let empty_story = expanded.trim().is_empty();

    let mut specs: Vec<FlowFrameSpec> = Vec::with_capacity(chain.len());
    for id in &chain {
        let Some(elem) = elements.get(id) else {
            continue;
        };
        let ElementPayload::TextFrame {
            columns,
            column_gutter_pt,
            vertical_align,
            padding_pt,
            ..
        } = &elem.payload
        else {
            continue;
        };
        specs.push(FlowFrameSpec {
            width: elem.width,
            height: elem.height,
            padding_pt: *padding_pt,
            columns: *columns,
            column_gutter_pt: *column_gutter_pt,
            vertical_align: *vertical_align,
            // Auto-shrink is defined for a single frame; linked stories keep a consistent size.
            auto_shrink: head.style.auto_shrink_to_fit && chain.len() == 1,
            hyphenate: head.hyphenate,
        });
    }
    if specs.is_empty() {
        return None;
    }
    let frame_index = frame_index.min(specs.len() - 1);
    let layouts =
        rich_text::layout_rich_frames(&expanded, head.style, &styled_runs, &specs, measurer);
    let layout = layouts.get(frame_index)?;
    Some(StoryFrameLayout {
        head_id,
        frame_index,
        chain_len: chain.len(),
        is_continuation: frame_index > 0,
        empty_story,
        lines: layout.lines.clone(),
        font_size: layout.font_size,
        overflow: layout.overflow,
        has_more: layout.has_more,
        base_style: head.style.clone(),
    })
}

/// Approximate styled measurer for preflight and any non-rendering consumers.
#[derive(Clone, Copy, Debug, Default)]
pub struct ApproxRichMeasurer {
    pub avg_char_width_em: f32,
}

impl RichTextMeasurer for ApproxRichMeasurer {
    fn measure(&self, text: &str, style: &TextStyle) -> f32 {
        let em = if self.avg_char_width_em.is_finite() && self.avg_char_width_em > 0.0 {
            self.avg_char_width_em
        } else {
            0.55_f32
        };
        let size = if style.font_size.is_finite() {
            style.font_size.max(0.0)
        } else {
            0.0
        };
        text.chars().count() as f32 * size * em
    }
}

/// Preflight helper: for frames that use the rich/flow path, return Some(overflow) for the frame
/// (only the last frame of a chain can be overset). Returns None for plain frames so callers keep
/// using the legacy layout check.
pub fn frame_overflow(
    doc: &PublisherDocument,
    elements: &BTreeMap<ElementId, LayoutElement>,
    page_index: usize,
    frame_id: ElementId,
) -> Option<bool> {
    let elem = elements.get(&frame_id)?;
    if !renders_with_rich_path(elem) {
        return None;
    }
    let measurer = ApproxRichMeasurer::default();
    let layout = layout_story_for_frame(doc, elements, page_index, frame_id, &measurer)?;
    Some(layout.overflow)
}

/// Convenience accessor: is `frame_id` a continuation frame (has `flow_prev`)?
pub fn is_continuation(elements: &BTreeMap<ElementId, LayoutElement>, frame_id: ElementId) -> bool {
    text_flow_prev(elements, frame_id).is_some()
}

/// Convenience accessor: is `frame_id` a story head with at least one following frame?
pub fn has_next_frame(elements: &BTreeMap<ElementId, LayoutElement>, frame_id: ElementId) -> bool {
    text_flow_next(elements, frame_id).is_some()
}

/// Resolve a character style's overrides against a base style (delegates to model; exposed here so
/// callers that only import text_story can resolve runs consistently).
pub fn resolve_style(base: &TextStyle, overrides: &CharacterStyleOverrides) -> TextStyle {
    crate::model::resolve_character_style(base, overrides)
}

/// Look up a character style by ID in a document.
pub fn character_style(doc: &PublisherDocument, style_id: u64) -> Option<&DocumentCharacterStyle> {
    doc.character_styles.iter().find(|s| s.id == style_id)
}

/// Keep the vertical-align import used for type documentation / future callers.
#[allow(dead_code)]
fn _vertical_align_marker(_: VerticalAlign) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocumentPage, PageFormat, TextStyleRun};

    fn text_frame(id: ElementId, text: &str, x: f32, y: f32, w: f32, h: f32) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Text {id}"),
            x,
            y,
            width: w,
            height: h,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 12.0,
                padding_pt: [0.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
            },
        }
    }

    fn doc_with_elems(
        elems: Vec<LayoutElement>,
    ) -> (PublisherDocument, BTreeMap<ElementId, LayoutElement>) {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
        let mut map = BTreeMap::new();
        for e in elems {
            map.insert(e.id, e);
        }
        doc.pages[0].elements = map.clone();
        (doc, map)
    }

    #[test]
    fn chain_follows_links_and_degrades_on_broken_links() {
        let mut a = text_frame(1, "one two three four", 0.0, 0.0, 60.0, 20.0);
        let mut b = text_frame(2, "", 60.0, 0.0, 60.0, 20.0);
        if let ElementPayload::TextFrame { flow_next, .. } = &mut a.payload {
            *flow_next = Some(2);
        }
        if let ElementPayload::TextFrame { flow_prev, .. } = &mut b.payload {
            *flow_prev = Some(1);
        }
        let (_doc, map) = doc_with_elems(vec![a, b]);
        assert_eq!(story_chain(&map, 2), (1, vec![1, 2]));
        assert_eq!(story_chain(&map, 1), (1, vec![1, 2]));
        assert!(is_continuation(&map, 2));
        assert!(has_next_frame(&map, 1));
    }

    #[test]
    fn token_expansion_and_run_mapping_keep_styling_on_replacements() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.csv_headers = vec!["Name".to_string()];
        doc.csv_rows = vec![vec!["Alice".to_string()]];
        doc.character_styles.push(DocumentCharacterStyle {
            id: 1,
            name: "Strong".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                ..CharacterStyleOverrides::default()
            },
        });
        let base = TextStyle::default();
        // Style covers "Hello " + the whole token + "!".
        let runs = vec![TextStyleRun {
            start: 0,
            end: 14,
            style_id: 1,
        }];
        let (expanded, styled) = expand_story_with_runs(&doc, 0, "Hello {#Name}!", &runs, &base);
        assert_eq!(expanded, "Hello Alice!");
        // The token replacement "Alice" is styled (run touched the token), as are "Hello " and "!".
        assert_eq!(styled.len(), 1);
        assert_eq!((styled[0].start, styled[0].end), (0, 12));
    }

    #[test]
    fn rich_layout_moves_continuation_text_to_next_frame() {
        let mut a = text_frame(
            1,
            "one two three four five six seven eight nine ten",
            0.0,
            0.0,
            80.0,
            16.0,
        );
        let mut b = text_frame(2, "", 90.0, 0.0, 80.0, 16.0);
        if let ElementPayload::TextFrame { flow_next, .. } = &mut a.payload {
            *flow_next = Some(2);
        }
        if let ElementPayload::TextFrame { flow_prev, .. } = &mut b.payload {
            *flow_prev = Some(1);
        }
        let (doc, map) = doc_with_elems(vec![a, b]);
        let measurer = ApproxRichMeasurer::default();
        let first = layout_story_for_frame(&doc, &map, 0, 1, &measurer).expect("first frame");
        let second = layout_story_for_frame(&doc, &map, 0, 2, &measurer).expect("second frame");
        assert!(first.has_more, "story should continue past frame 1");
        assert!(
            !first.overflow,
            "intermediate frame must not report overset"
        );
        assert!(second.is_continuation);
        assert!(!second.lines.is_empty() || second.empty_story);
    }
}
