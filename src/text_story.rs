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
            text,
            runs,
            hyphenate,
            flow_prev,
            flow_next,
            ..
        } => {
            // Soft hyphens need the rich engine even in an otherwise plain frame, so painting,
            // PDF export, preflight and click mapping all agree on the same line breaks.
            !runs.is_empty()
                || *hyphenate
                || flow_prev.is_some()
                || flow_next.is_some()
                || text.contains('\u{00AD}')
        }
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

/// Expansion of a story head: expanded text, mapped character-style ranges and the
/// original→expanded segment map used to map expanded offsets (clicks/carets) back to raw head
/// byte offsets. [`expand_story_with_runs`] keeps the historical `(text, styled)` return shape.
struct ExpandedStory {
    text: String,
    styled: Vec<StyledRange>,
    segments: Vec<ExpSegment>,
}

/// Expand page/CSV tokens, map inline runs through the expansion (preserving styling on token
/// output when a run touched that token) and keep the segment map for expanded→raw mapping.
/// Returns the expanded text, the full-style ranges resolved from the document's character styles
/// and the token/literal segment map.
fn expand_story(
    doc: &PublisherDocument,
    page_index: usize,
    text: &str,
    runs: &[TextStyleRun],
    base_style: &TextStyle,
) -> ExpandedStory {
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
    ExpandedStory {
        text: expanded,
        styled,
        segments,
    }
}

/// Expand page/CSV tokens and map inline runs through the expansion (preserving styling on token
/// output when a run touched that token). Returns the expanded text and full-style ranges resolved
/// from the document's character styles. Production layout uses [`expand_story`] so the segment
/// map is retained; tests keep this historical `(text, styled)` shape.
#[cfg(test)]
fn expand_story_with_runs(
    doc: &PublisherDocument,
    page_index: usize,
    text: &str,
    runs: &[TextStyleRun],
    base_style: &TextStyle,
) -> (String, Vec<StyledRange>) {
    let expanded = expand_story(doc, page_index, text, runs, base_style);
    (expanded.text, expanded.styled)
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
    let expanded_story = expand_story(doc, page_index, head.text, head.runs, head.style);
    let expanded = &expanded_story.text;
    let styled_runs = &expanded_story.styled;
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
        rich_text::layout_rich_frames(expanded, head.style, styled_runs, &specs, measurer);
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

/// Map a raw caret byte offset in a story head's text to the linked frame that should show the
/// inline-editor caret, plus the raw byte offset where that frame's visible text starts (used to
/// scroll the whole-story editor so the frame's content begins at its top).
///
/// - A caret at the end of the story belongs to the last frame that has laid-out lines, so typing
///   that fills one frame naturally continues in the next linked frame.
/// - A caret inside the story belongs to the frame whose emitted line range contains it.
/// - Returns `None` for `{#token}` stories: the rich engine's source offsets are into expanded
///   text and cannot be mapped back to raw head text without a token map. Callers keep editing in
///   the head frame in that case.
pub fn frame_at_story_offset(
    doc: &PublisherDocument,
    elements: &BTreeMap<ElementId, LayoutElement>,
    page_index: usize,
    head_id: ElementId,
    raw_offset: usize,
    measurer: &dyn RichTextMeasurer,
) -> Option<(ElementId, usize)> {
    let head = head_text(elements, head_id)?;
    if head.text.contains("{#") {
        return None;
    }
    let text_len = head.text.len();
    let mut caret = raw_offset.min(text_len);
    while caret > 0 && !head.text.is_char_boundary(caret) {
        caret -= 1;
    }
    let (_, chain) = story_chain(elements, head_id);
    let mut frames: Vec<(ElementId, Vec<RichLine>)> = Vec::new();
    for fid in &chain {
        if let Some(layout) = layout_story_for_frame(doc, elements, page_index, *fid, measurer) {
            if !layout.lines.is_empty() {
                frames.push((*fid, layout.lines));
            }
        }
    }
    if frames.is_empty() {
        return Some((head_id, 0));
    }
    let first_start = |lines: &[RichLine]| lines.first().map(|l| l.source_start).unwrap_or(0);
    if caret >= text_len {
        // Last frame with lines; for a trailing empty paragraph this is the frame containing that
        // empty line (so typing there starts in the correct next frame).
        let (fid, lines) = frames.last().expect("frames is non-empty");
        return Some((*fid, first_start(lines)));
    }
    for (fid, lines) in &frames {
        let start = first_start(lines);
        let end = lines.last().map(|l| l.source_resume).unwrap_or(start);
        if caret >= start && caret < end {
            return Some((*fid, start));
        }
    }
    // Fallback for a caret exactly at the last frame's resume or any gap: use the last frame.
    let (fid, lines) = frames.last().expect("frames is non-empty");
    Some((*fid, first_start(lines)))
}

/// Largest character boundary at or before `index`, clamped to `text.len()`.
fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Map a byte offset in expanded story text back to a raw story-head byte offset.
///
/// Literal segments are copied 1:1, so offsets at literal characters map directly. Token
/// replacement segments may change length: an offset inside a replacement snaps to the nearer
/// expanded edge (`exp_start`/`exp_end`) and returns the matching raw boundary
/// (`orig_start`/`orig_end`); offsets exactly on a segment boundary map consistently because
/// adjacent segments share the raw boundary. Offsets outside every segment clamp to the raw end.
fn expanded_to_raw_offset(
    segments: &[ExpSegment],
    expanded_offset: usize,
    raw_len: usize,
) -> usize {
    for segment in segments {
        if expanded_offset < segment.exp_start {
            // Gaps only exist for malformed maps; use this segment's raw start.
            return segment.orig_start.min(raw_len);
        }
        if expanded_offset <= segment.exp_end {
            if segment.is_token {
                let before = expanded_offset - segment.exp_start;
                let after = segment.exp_end - expanded_offset;
                let raw = if before <= after {
                    segment.orig_start
                } else {
                    segment.orig_end
                };
                return raw.min(raw_len);
            }
            let delta = expanded_offset - segment.exp_start;
            let raw = segment.orig_start.saturating_add(delta);
            return raw.min(segment.orig_end).min(raw_len);
        }
    }
    raw_len
}

/// Map a click inside a text frame to a raw byte offset in the story head's text.
///
/// `local_x`/`local_y` are frame-local document points (frame top-left = `(0, 0)`). The frame is
/// laid out with [`layout_story_for_frame`] (the rich/flow path used for rendering, including
/// plain frames) and the point is mapped with
/// [`rich_text::source_offset_at_point_with_source`] over the expanded story; expanded offsets
/// are then mapped back to raw head text through the token expansion segments: literal
/// characters map 1:1 and an offset inside a `{#token}` replacement snaps to the nearer raw token
/// boundary (`orig_start`/`orig_end`). For non-token stories the mapping is 1:1.
///
/// # Edge choices
///
/// * Empty head text returns `Some(0)`.
/// * A frame with no laid-out lines while the head has text (e.g. an empty continuation whose
///   story was fully consumed by earlier frames, or a frame too short to fit any line) returns
///   `Some(head.text.len())`, the raw story end, as a safe fallback.
/// * A click at the exact end of a **non-last linked frame** (e.g. a character break or
///   dictionary-hyphen break) returns that exact boundary offset, which is also the next frame's
///   first offset. The caller keeps the editor in the clicked frame via its preferred-anchor hint
///   while the caret remains on the boundary; once typing moves the caret, normal caret-frame
///   following takes over. The returned offset is not pulled back onto the previous character.
/// * The returned offset is always on a raw character boundary; a click below all text resolves
///   to the end of the last line's source range (`source_end`/`source_resume` at story end).
/// * Returns `None` only when the frame is missing/not a text frame or layout fails.
#[allow(clippy::too_many_arguments)]
pub fn story_offset_at_point(
    doc: &PublisherDocument,
    elements: &BTreeMap<ElementId, LayoutElement>,
    page_index: usize,
    frame_id: ElementId,
    local_x: f32,
    local_y: f32,
    measurer: &dyn RichTextMeasurer,
) -> Option<usize> {
    let layout = layout_story_for_frame(doc, elements, page_index, frame_id, measurer)?;
    let head = head_text(elements, layout.head_id)?;
    if head.text.is_empty() {
        return Some(0);
    }
    if layout.lines.is_empty() {
        return Some(head.text.len());
    }
    let expansion = expand_story(doc, page_index, head.text, head.runs, head.style);
    let mapped = rich_text::source_offset_at_point_with_source(
        &expansion.text,
        &layout.lines,
        local_x,
        local_y,
        measurer,
    )
    .unwrap_or_else(|| {
        layout
            .lines
            .first()
            .map(|line| line.source_start)
            .unwrap_or(0)
    });
    // Keep the exact mapped offset (including a frame-boundary offset, which the UI's
    // preferred-anchor hint handles without pulling the caret back onto the previous character).
    let raw = expanded_to_raw_offset(&expansion.segments, mapped, head.text.len());
    Some(floor_char_boundary(head.text, raw))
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

    #[test]
    fn frame_at_story_offset_follows_caret_across_linked_frames() {
        let story = "one two three four five six seven eight nine ten eleven twelve";
        let mut a = text_frame(1, story, 0.0, 0.0, 60.0, 40.0);
        let mut b = text_frame(2, "", 70.0, 0.0, 60.0, 40.0);
        if let ElementPayload::TextFrame { flow_next, .. } = &mut a.payload {
            *flow_next = Some(2);
        }
        if let ElementPayload::TextFrame { flow_prev, .. } = &mut b.payload {
            *flow_prev = Some(1);
        }
        let (doc, map) = doc_with_elems(vec![a, b]);
        let measurer = ApproxRichMeasurer::default();

        // Caret at the start stays in the head frame.
        let (fid, start) =
            frame_at_story_offset(&doc, &map, 0, 1, 0, &measurer).expect("head mapping");
        assert_eq!(fid, 1);
        assert_eq!(start, 0);

        // End-of-story caret belongs to the last frame with laid-out lines, not the head, so
        // typing that fills frame 1 continues in frame 2.
        let (fid, start) =
            frame_at_story_offset(&doc, &map, 0, 1, story.len(), &measurer).expect("end mapping");
        assert_eq!(fid, 2);
        assert!(
            start > 0,
            "continuation frame should start after the head's text"
        );

        // A caret inside frame 1's range stays in frame 1.
        let first = layout_story_for_frame(&doc, &map, 0, 1, &measurer).expect("frame 1");
        let head_end = first.lines.last().map(|l| l.source_resume).unwrap_or(0);
        assert!(head_end > 1);
        let (fid, _) =
            frame_at_story_offset(&doc, &map, 0, 1, head_end - 1, &measurer).expect("mid mapping");
        assert_eq!(fid, 1);
    }

    #[test]
    fn frame_at_story_offset_skips_token_stories() {
        let a = text_frame(1, "Hello {#Name}!", 0.0, 0.0, 80.0, 16.0);
        let (doc, map) = doc_with_elems(vec![a]);
        let measurer = ApproxRichMeasurer::default();
        assert!(
            frame_at_story_offset(&doc, &map, 0, 1, 6, &measurer).is_none(),
            "expanded-text offsets cannot be mapped back to raw token text"
        );
    }

    // -----------------------------------------------------------------------
    // Click → raw story offset mapping (`story_offset_at_point`)
    // -----------------------------------------------------------------------

    /// Deterministic click-mapping measurer: 0.5 em per character. With the default 14pt style
    /// that is 7pt per character and a 17.5pt line box, so click coordinates are easy to reason
    /// about.
    fn click_measurer() -> ApproxRichMeasurer {
        ApproxRichMeasurer {
            avg_char_width_em: 0.5,
        }
    }

    /// Link `prev` -> `next` as a threaded story.
    fn link_frames(prev: &mut LayoutElement, next: &mut LayoutElement) {
        let (prev_id, next_id) = (prev.id, next.id);
        if let ElementPayload::TextFrame { flow_next, .. } = &mut prev.payload {
            *flow_next = Some(next_id);
        }
        if let ElementPayload::TextFrame { flow_prev, .. } = &mut next.payload {
            *flow_prev = Some(prev_id);
        }
    }

    fn set_hyphenate(elem: &mut LayoutElement, on: bool) {
        if let ElementPayload::TextFrame { hyphenate, .. } = &mut elem.payload {
            *hyphenate = on;
        }
    }

    /// Like [`doc_with_elems`], but with a CSV row so `{#Name}` expands to `Alice`.
    fn doc_with_tokens(
        elems: Vec<LayoutElement>,
    ) -> (PublisherDocument, BTreeMap<ElementId, LayoutElement>) {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
        doc.csv_headers = vec!["Name".to_string()];
        doc.csv_rows = vec![vec!["Alice".to_string()]];
        let mut map = BTreeMap::new();
        for e in elems {
            map.insert(e.id, e);
        }
        doc.pages[0].elements = map.clone();
        (doc, map)
    }

    #[test]
    fn story_offset_at_point_maps_plain_clicks() {
        let a = text_frame(1, "hello world", 0.0, 0.0, 200.0, 60.0);
        let (doc, map) = doc_with_elems(vec![a]);
        let m = click_measurer();
        // 14pt @ 0.5em = 7pt/char: boundaries at 0,7,...,77; line box 0..17.5.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 5.0, &m),
            Some(0)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 17.0, 5.0, &m),
            Some(2)
        ); // nearest 14
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 18.0, 5.0, &m),
            Some(3)
        ); // nearest 21
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 100.0, 5.0, &m),
            Some(11)
        );
        // Below all text: end of the last line, independent of x.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 50.0, &m),
            Some(11)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 10.0, 50.0, &m),
            Some(11)
        );
        // Missing frame -> None.
        assert!(story_offset_at_point(&doc, &map, 0, 99, 0.0, 0.0, &m).is_none());
    }

    #[test]
    fn story_offset_at_point_maps_expanded_token_offsets_to_raw_text() {
        let m = click_measurer();

        // Raw "Hi {#Name}!" (11 bytes) expands to "Hi Alice!" (9 chars, 7pt each).
        // Raw: H0 i1 sp2 {3 #4 N5 a6 m7 e8 }9 !10. Expanded: H0 i1 sp2 A3..e7 !8.
        let a = text_frame(1, "Hi {#Name}!", 0.0, 0.0, 200.0, 60.0);
        let (doc, map) = doc_with_tokens(vec![a]);
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 5.0, &m),
            Some(0)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 7.0, 5.0, &m),
            Some(1)
        ); // "H"
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 14.0, 5.0, &m),
            Some(2)
        ); // "Hi "
           // Expanded offset 4 (after 'A') is in the first half of "Alice" -> token start (raw 3).
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 28.0, 5.0, &m),
            Some(3)
        );
        // Expanded offset 7 (after "Alic") snaps to the token end (raw 10).
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 49.0, 5.0, &m),
            Some(10)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 56.0, 5.0, &m),
            Some(10)
        ); // before "!"
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 63.0, 5.0, &m),
            Some(11)
        ); // story end
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 100.0, 5.0, &m),
            Some(11)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 50.0, &m),
            Some(11)
        );

        // Token at the start: "{#Name} says hi" (15 raw bytes) -> "Alice says hi" (13 chars).
        // Token raw 0..7 = expanded 0..5; the space is raw 7..8 = expanded 5..6.
        let b = text_frame(2, "{#Name} says hi", 0.0, 0.0, 300.0, 60.0);
        let (doc, map) = doc_with_tokens(vec![b]);
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 0.0, 5.0, &m),
            Some(0)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 7.0, 5.0, &m),
            Some(0)
        ); // inside token, start half
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 14.0, 5.0, &m),
            Some(0)
        ); // midpoint -> start
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 21.0, 5.0, &m),
            Some(7)
        ); // inside token, end half
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 35.0, 5.0, &m),
            Some(7)
        ); // token end
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 42.0, 5.0, &m),
            Some(8)
        ); // after the space
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 100.0, 5.0, &m),
            Some(15)
        );
        // Every mapped offset stays on a raw character boundary.
        let raw = "{#Name} says hi";
        for x in [0.0, 7.0, 14.0, 21.0, 35.0, 42.0, 100.0] {
            let offset = story_offset_at_point(&doc, &map, 0, 2, x, 5.0, &m).expect("mapped");
            assert!(raw.is_char_boundary(offset), "x={x} -> {offset}");
        }
    }

    #[test]
    fn story_offset_at_point_handles_empty_story_and_empty_continuation() {
        let m = click_measurer();

        // Empty head text -> Some(0).
        let a = text_frame(1, "", 0.0, 0.0, 100.0, 40.0);
        let (doc, map) = doc_with_elems(vec![a]);
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 10.0, 10.0, &m),
            Some(0)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 0.0, &m),
            Some(0)
        );
        // Missing and non-text frames -> None.
        assert!(story_offset_at_point(&doc, &map, 0, 99, 0.0, 0.0, &m).is_none());
        let mut shape = text_frame(2, "", 0.0, 0.0, 40.0, 40.0);
        shape.payload = ElementPayload::Shape {
            kind: crate::model::ShapeKind::Ellipse,
            fill: Default::default(),
            stroke: Default::default(),
            shadow: Default::default(),
        };
        let (shape_doc, shape_map) = doc_with_elems(vec![shape]);
        assert!(story_offset_at_point(&shape_doc, &shape_map, 0, 2, 5.0, 5.0, &m).is_none());

        // Empty continuation: frame 1 consumes the whole story, so frame 2 lays out no lines.
        // Clicking it returns the raw head length as a safe fallback.
        let mut a = text_frame(1, "short", 0.0, 0.0, 200.0, 60.0);
        let mut b = text_frame(2, "", 210.0, 0.0, 200.0, 60.0);
        link_frames(&mut a, &mut b);
        let (doc, map) = doc_with_elems(vec![a, b]);
        let second = layout_story_for_frame(&doc, &map, 0, 2, &m).expect("frame 2 layout");
        assert!(second.lines.is_empty(), "empty continuation has no lines");
        assert!(second.is_continuation);
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 10.0, 10.0, &m),
            Some(5)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 5.0, &m),
            Some(0)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 100.0, 5.0, &m),
            Some(5)
        );
    }

    #[test]
    fn story_offset_at_point_keeps_exact_non_last_frame_boundary() {
        let m = click_measurer();

        // Character break at the frame end: "abcdefghijklmno" (15 chars) in a 70pt frame fits 10
        // chars per line; frame 2 takes the rest.
        let mut a = text_frame(1, "abcdefghijklmno", 0.0, 0.0, 70.0, 20.0);
        let mut b = text_frame(2, "", 80.0, 0.0, 200.0, 40.0);
        link_frames(&mut a, &mut b);
        let (doc, map) = doc_with_elems(vec![a, b]);
        let first = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("frame 1");
        assert!(first.has_more, "story continues in frame 2");
        assert_eq!(first.lines.len(), 1);
        let line = &first.lines[0];
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 10, 10)
        );
        // A click at the end of frame 1's line returns the exact boundary offset (also frame 2's
        // first offset); the UI's preferred-anchor hint keeps the editor in the clicked frame
        // while the caret stays there rather than backing the caret up onto character 9.
        let end_click = story_offset_at_point(&doc, &map, 0, 1, 200.0, 5.0, &m);
        assert_eq!(end_click, Some(10));
        // `frame_at_story_offset` itself remains boundary-exclusive (raw 10 -> frame 2); the
        // editor anchor hint is what resolves the boundary in favour of the clicked frame.
        let (anchor, _) =
            frame_at_story_offset(&doc, &map, 0, 1, end_click.unwrap(), &m).expect("anchor");
        assert_eq!(anchor, 2);
        // Clicking below frame 1's text keeps the same exact boundary offset.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 19.0, &m),
            Some(10)
        );
        // The rest of frame 1 still maps normally.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 5.0, &m),
            Some(0)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 35.0, 5.0, &m),
            Some(5)
        );
        // Frame 2 is the last frame, so it may resolve to the story end.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 0.0, 5.0, &m),
            Some(10)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 1000.0, 5.0, &m),
            Some(15)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 0.0, 39.0, &m),
            Some(15)
        );

        // Dictionary-hyphen break at the frame end: "hyphenation" at 50pt hyphenates to
        // "hyphen-" (source 0..6, resume 6) with "ation" in frame 2. The exact boundary 6 is
        // returned; the UI's preferred-anchor hint keeps the editor in the clicked frame 3.
        let mut c = text_frame(3, "hyphenation", 0.0, 0.0, 50.0, 20.0);
        let mut d = text_frame(4, "", 60.0, 0.0, 200.0, 40.0);
        set_hyphenate(&mut c, true);
        link_frames(&mut c, &mut d);
        let (hyphen_doc, hyphen_map) = doc_with_elems(vec![c, d]);
        let first = layout_story_for_frame(&hyphen_doc, &hyphen_map, 0, 3, &m).expect("frame 3");
        assert!(first.has_more, "story continues in frame 4");
        let line = &first.lines[0];
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 6, 6)
        );
        let end_click = story_offset_at_point(&hyphen_doc, &hyphen_map, 0, 3, 200.0, 5.0, &m);
        assert_eq!(end_click, Some(6));
        let (anchor, _) =
            frame_at_story_offset(&hyphen_doc, &hyphen_map, 0, 3, 6, &m).expect("hyphen anchor");
        assert_eq!(anchor, 4);
        assert_eq!(
            story_offset_at_point(&hyphen_doc, &hyphen_map, 0, 4, 0.0, 5.0, &m),
            Some(6)
        );
        assert_eq!(
            story_offset_at_point(&hyphen_doc, &hyphen_map, 0, 4, 1000.0, 5.0, &m),
            Some(11)
        );
    }

    #[test]
    fn story_offset_at_point_maps_tokens_across_linked_frames_on_char_boundaries() {
        let m = click_measurer();
        // Raw: "abcdefghijklmno {#Name}" (15 chars + space + 7-byte token = 23 bytes).
        // Expanded: "abcdefghijklmno Alice" (21 chars); frame 1 (70pt) character-breaks at 10.
        let mut a = text_frame(1, "abcdefghijklmno {#Name}", 0.0, 0.0, 70.0, 20.0);
        let mut b = text_frame(2, "", 80.0, 0.0, 200.0, 60.0);
        link_frames(&mut a, &mut b);
        let (doc, map) = doc_with_tokens(vec![a, b]);
        let raw = "abcdefghijklmno {#Name}";
        let first = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("frame 1");
        assert!(first.has_more);
        assert_eq!(first.lines.len(), 1);
        assert_eq!(first.lines[0].source_resume, 10);
        // Frame 1 boundary returns the exact boundary data (expanded 10 -> literal raw 10).
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 200.0, 5.0, &m),
            Some(10)
        );

        // Frame 2 holds expanded "klmno Alice" from offset 10: literal raw 10..16, token raw
        // 16..23 = expanded 16..21.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 0.0, 5.0, &m),
            Some(10)
        );
        // x=42 is expanded offset 16 (start of the token replacement) -> raw token start 16.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 42.0, 5.0, &m),
            Some(16)
        );
        // x=80 is past the middle of "Alice" -> token end (raw 23).
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 80.0, 5.0, &m),
            Some(23)
        );
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 2, 1000.0, 5.0, &m),
            Some(23)
        );
        for x in [0.0, 42.0, 80.0, 1000.0] {
            let offset = story_offset_at_point(&doc, &map, 0, 2, x, 5.0, &m).expect("mapped");
            assert!(raw.is_char_boundary(offset), "x={x} -> {offset}");
        }
    }
}
