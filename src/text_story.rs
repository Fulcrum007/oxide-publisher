//! Story resolution and rich-text layout glue shared by canvas, PDF/raster export and preflight.
//!
//! Plain single-frame text without inline runs, hyphenation, non-zero paragraph spacing or flow
//! links keeps using the legacy `text_layout` path in callers. Any frame with character runs,
//! hyphenation, non-zero `TextStyle::space_before_pt`/`space_after_pt`, or a previous/next flow
//! frame is laid out here with [`crate::rich_text`]:
//!
//! 1. Find the story head and frame chain (`flow_prev` / `flow_next`).
//! 2. Expand `{#token}` placeholders for the story page and map inline runs through the expansion.
//! 3. Resolve character-style runs to full styles and hand the chain to the rich layout engine.
//!
//! The returned lines already contain frame-relative positions, alignment and vertical alignment,
//! so renderers only draw each span at `frame.origin + (span.x, line.y)`.
//!
//! Production callers resolve stories across normal pages with [`StoryScope`]: one story may have
//! its head and continuations on different pages, while every frame still collects wrap obstacles
//! from its own page (or the master page). The older page-map functions in this module remain as
//! same-page/test shortcuts.

use crate::model::{
    resolve_text_runs, CharacterStyleOverrides, DocumentCharacterStyle, DocumentPage, ElementId,
    ElementPayload, HorizontalAlign, LayoutElement, PublisherDocument, ShapeKind, TextAutoSize,
    TextStyle, TextStyleRun, VerticalAlign,
};
use crate::rich_text::{
    self, FlowFrameSpec, RichFrameLayout, RichLine, RichTextMeasurer, StyledRange, WrapObstacle,
};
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
            style,
            runs,
            hyphenate,
            flow_prev,
            flow_next,
            artistic,
            auto_size,
            first_line_indent_pt,
            ..
        } => {
            // Soft hyphens need the rich engine even in an otherwise plain frame, so painting,
            // PDF export, preflight and click mapping all agree on the same line breaks.
            !runs.is_empty()
                || *hyphenate
                || flow_prev.is_some()
                || flow_next.is_some()
                || text.contains('\u{00AD}')
                // Artistic text (no wrapping) and auto-size frames must use the same rich layout
                // that click mapping and the auto-size pass use.
                || *artistic
                || *auto_size != TextAutoSize::Fixed
                // A non-zero first-line/hanging indent needs the rich first-line interval logic.
                || *first_line_indent_pt != 0.0
                // Character tracking requires per-character span placement in the rich engine.
                || style.tracking_pt != 0.0
                || style.word_spacing_pt != 0.0
                || !style.kerning_enabled
                // Baseline shift is painted per rich span.
                || style.baseline_shift_pt != 0.0
                // Paragraph spacing needs the rich flow engine so legacy `text_layout` (which has
                // no paragraph-gap concept) is never used for a story that renders gaps.
                || crate::rich_text::paragraph_spacing_gap_pt(style) != 0.0
        }
        _ => false,
    }
}

/// True when `elem` itself acts as a text-wrap obstacle for other stories: it carries a wrap mode
/// other than `None`, is visible, is not locked, and sits on a visible layer.
///
/// Locked elements and hidden elements/layers do not wrap text (matching the layout tests and the
/// "hidden/locked ignored" contract). Layer lock state does not affect wrapping; only visibility
/// does. Unknown layer ids are treated as visible, like preflight.
fn element_is_wrap_obstacle(doc: &PublisherDocument, elem: &LayoutElement) -> bool {
    if !elem.text_wrap.is_obstacle() || !elem.visible || elem.locked {
        return false;
    }
    doc.layers
        .iter()
        .find(|layer| layer.id == elem.layer_id)
        .map(|layer| layer.visible)
        .unwrap_or(true)
}

/// True when the page (or master page, when `elements` is the master's map) contains at least one
/// element that can wrap text: visible, unlocked and wrapping mode != `None`.
///
/// Callers that route plain text frames between the legacy `text_layout` path and the rich engine
/// should use `renders_with_rich_path(elem) || page_has_text_wrap_obstacles(doc, elements_map)` so
/// plain frames on pages with wrapping objects use the wrapped rich layout too.
pub fn page_has_text_wrap_obstacles(
    doc: &PublisherDocument,
    elements: &BTreeMap<ElementId, LayoutElement>,
) -> bool {
    elements
        .values()
        .any(|elem| element_is_wrap_obstacle(doc, elem))
}

/// Transform a page-space AABB into a text frame's local coordinates (frame top-left = `(0, 0)`),
/// inverse-rotating around the frame center when the frame itself is rotated. The obstacle's own
/// rotation is already baked into `aabb` (the caller uses `LayoutElement::rotated_aabb`).
fn page_aabb_to_frame_local(
    frame: &LayoutElement,
    aabb_min_x: f32,
    aabb_min_y: f32,
    aabb_max_x: f32,
    aabb_max_y: f32,
) -> (f32, f32, f32, f32) {
    let width = if frame.width.is_finite() {
        frame.width.max(0.0)
    } else {
        0.0
    };
    let height = if frame.height.is_finite() {
        frame.height.max(0.0)
    } else {
        0.0
    };
    if frame.rotation_deg.is_finite() && frame.rotation_deg.abs() >= 0.001 {
        let center_x = frame.x + width * 0.5;
        let center_y = frame.y + height * 0.5;
        let rad = (-frame.rotation_deg).to_radians();
        let (cos, sin) = (rad.cos(), rad.sin());
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for (corner_x, corner_y) in [
            (aabb_min_x, aabb_min_y),
            (aabb_max_x, aabb_min_y),
            (aabb_max_x, aabb_max_y),
            (aabb_min_x, aabb_max_y),
        ] {
            let dx = corner_x - center_x;
            let dy = corner_y - center_y;
            let local_x = width * 0.5 + dx * cos - dy * sin;
            let local_y = height * 0.5 + dx * sin + dy * cos;
            min_x = min_x.min(local_x);
            min_y = min_y.min(local_y);
            max_x = max_x.max(local_x);
            max_y = max_y.max(local_y);
        }
        (min_x, min_y, max_x, max_y)
    } else {
        (
            aabb_min_x - frame.x,
            aabb_min_y - frame.y,
            aabb_max_x - frame.x,
            aabb_max_y - frame.y,
        )
    }
}

/// Collect the wrap obstacles for `frame` from `elements` (the page or master-page map).
///
/// Excludes elements in the frame's own story (`story_ids`, which includes the frame itself and
/// all frames of its threaded chain), hidden/locked elements, elements on hidden layers, and
/// elements with wrap mode `None`. Obstacles outside the frame are harmless: the layout engine only
/// consults an obstacle when a line band / column actually intersects it. Images and text
/// frames/tables use their rotated AABB; Circle/Ellipse shapes additionally expose an ellipse
/// silhouette for Tight/Contour.
fn collect_wrap_obstacles(
    doc: &PublisherDocument,
    elements: &BTreeMap<ElementId, LayoutElement>,
    frame: &LayoutElement,
    story_ids: &HashSet<ElementId>,
) -> Vec<WrapObstacle> {
    let mut obstacles = Vec::new();
    for (&id, elem) in elements {
        if story_ids.contains(&id) {
            continue;
        }
        if !element_is_wrap_obstacle(doc, elem) {
            continue;
        }
        let aabb = elem.rotated_aabb();
        let (local_min_x, local_min_y, local_max_x, local_max_y) =
            page_aabb_to_frame_local(frame, aabb.min.x, aabb.min.y, aabb.max.x, aabb.max.y);
        if !local_min_x.is_finite()
            || !local_min_y.is_finite()
            || !local_max_x.is_finite()
            || !local_max_y.is_finite()
        {
            continue;
        }
        let obstacle = WrapObstacle::new(
            local_min_x,
            local_min_y,
            (local_max_x - local_min_x).max(0.0),
            (local_max_y - local_min_y).max(0.0),
            &elem.text_wrap,
        );
        let is_ellipse = matches!(
            &elem.payload,
            ElementPayload::Shape {
                kind: ShapeKind::Circle | ShapeKind::Ellipse,
                ..
            }
        );
        obstacles.push(if is_ellipse {
            obstacle.with_ellipse()
        } else {
            obstacle
        });
    }
    obstacles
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
    // Artistic no-wrap and auto-shrink are only defined for a standalone (unthreaded) story.
    let standalone_story = chain.len() == 1;
    let no_wrap = standalone_story && text_frame_artistic_active(elements, head_id);
    // Obstacles belong to the page/master map and wrap every text story on it except the story
    // that owns the obstacle frames themselves. Each chain frame gets obstacles transformed into
    // its own local coordinates.
    let story_ids: HashSet<ElementId> = chain.iter().copied().collect();
    for id in &chain {
        let Some(elem) = elements.get(id) else {
            continue;
        };
        let ElementPayload::TextFrame {
            columns,
            column_gutter_pt,
            vertical_align,
            padding_pt,
            first_line_indent_pt,
            ..
        } = &elem.payload
        else {
            continue;
        };
        let wrap_obstacles = collect_wrap_obstacles(doc, elements, elem, &story_ids);
        specs.push(FlowFrameSpec {
            width: elem.width,
            height: elem.height,
            padding_pt: *padding_pt,
            columns: *columns,
            column_gutter_pt: *column_gutter_pt,
            vertical_align: *vertical_align,
            // Auto-shrink is defined for a single frame; linked stories keep a consistent size.
            auto_shrink: head.style.auto_shrink_to_fit && standalone_story,
            hyphenate: head.hyphenate,
            no_wrap,
            wrap_obstacles,
            first_line_indent_pt: *first_line_indent_pt,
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
    if !renders_with_rich_path(elem) && !page_has_text_wrap_obstacles(doc, elements) {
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

// ===========================================================================
// Document-wide (page-aware) story scope
// ===========================================================================

/// The container that owns a text frame. Flow links may join text frames on normal pages across
/// pages, and master-page text frames with other master-page text frames. A link between the
/// master page and a normal page is never valid (the loader repair clears it and save validation
/// rejects it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoryContainer {
    /// A normal document page (index into `PublisherDocument::pages`).
    Page(usize),
    /// The single master page.
    Master,
}

/// Read-only story resolver over the whole document.
///
/// Story chains can span normal pages, so production callers that used to pass one page's element
/// map to [`story_chain`] / [`layout_story_for_frame`] must use this scope instead. Each frame's
/// wrap obstacles still come from that frame's **own** page (or the master page for master
/// frames), never from a global element map.
///
/// Token policy: a normal-page story expands `{#page}` / `{#total}` / CSV tokens using the head
/// frame's page for the whole chain, so every frame of the story sees the same expanded text and
/// line breaks. Master-page stories keep the historical per-render behaviour: tokens expand with
/// the page being rendered, so a master text frame shows that page's number on every page.
#[derive(Clone, Debug)]
pub struct StoryScope<'a> {
    doc: &'a PublisherDocument,
    locations: std::collections::HashMap<ElementId, StoryContainer>,
    /// Per-frame rich-layout cache keyed by `(render_page_index, story_head_id)`. The scope is
    /// shared by anchor resolution, frame rendering, and the inline-editor planner so a chain is
    /// laid out once per frame instead of once per consumer.
    layout_cache: StoryLayoutCache,
    fingerprint: u64,
}

pub(crate) type StoryLayoutCache = std::rc::Rc<
    std::cell::RefCell<std::collections::HashMap<(usize, ElementId), StoryLayoutCacheEntry>>,
>;

pub(crate) fn new_story_layout_cache() -> StoryLayoutCache {
    std::rc::Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()))
}

#[derive(Clone, Debug)]
pub(crate) struct StoryLayoutCacheEntry {
    pub(crate) fingerprint: u64,
    pub(crate) layout: StoryChainLayout,
}

/// Complete rich layout for every frame of a story chain, captured once from a stable document
/// snapshot. Used by the WYSIWYG thread planner so it does not re-lay the whole story once per
/// frame.
#[derive(Clone, Debug)]
pub(crate) struct StoryChainLayout {
    pub(crate) head_id: ElementId,
    pub(crate) chain: Vec<ElementId>,
    pub(crate) specs: Vec<FlowFrameSpec>,
    pub(crate) layouts: Vec<RichFrameLayout>,
    /// Number of leading layouts that are real compositions. Remaining entries are synthetic
    /// paragraph-only placeholders used to keep full-chain APIs valid while the far suffix is
    /// deferred.
    pub(crate) real_layouts: usize,
    pub(crate) head_style: TextStyle,
    pub(crate) empty_story: bool,
    pub(crate) expanded_text: String,
    pub(crate) styled_runs: Vec<StyledRange>,
    pub(crate) hyphenate: bool,
}

pub(crate) struct IncrementalFrameLayouts {
    pub(crate) layouts: Vec<RichFrameLayout>,
    /// Number of leading frames whose layouts came from the previous snapshot.
    pub(crate) reused_frames: usize,
}

fn styled_ranges_match_prefix(old: &[StyledRange], new: &[StyledRange], limit: usize) -> bool {
    let mut old_iter = old
        .iter()
        .filter(|range| range.start < limit && range.end > range.start)
        .map(|range| (range.start, range.end.min(limit), &range.style));
    let mut new_iter = new
        .iter()
        .filter(|range| range.start < limit && range.end > range.start)
        .map(|range| (range.start, range.end.min(limit), &range.style));
    loop {
        match (old_iter.next(), new_iter.next()) {
            (None, None) => return true,
            (Some(left), Some(right)) if left == right => continue,
            _ => return false,
        }
    }
}

fn synthetic_hidden_story_lines(
    text: &str,
    start: usize,
    spec: &FlowFrameSpec,
    pending_trailing_empty: bool,
) -> Vec<RichLine> {
    let padding = spec.padding();
    let width = spec.content_width().clamp(0.0_f32, 1.0_f32);
    let height = spec.content_height().clamp(0.0_f32, 1.0_f32);
    let make_line = |start: usize, end: usize, resume: usize| RichLine {
        spans: Vec::new(),
        x: padding[3],
        y: padding[0],
        width,
        height,
        column: 0,
        is_last_in_paragraph: true,
        source_start: start,
        source_end: end,
        source_resume: resume,
    };
    let mut lines = Vec::new();
    let mut pos = start.min(text.len());
    while pos < text.len() {
        if let Some(relative) = text[pos..].find('\n') {
            let newline = pos + relative;
            lines.push(make_line(pos, newline, newline + 1));
            pos = newline + 1;
            if pos == text.len() {
                lines.push(make_line(pos, pos, pos));
            }
        } else {
            lines.push(make_line(pos, text.len(), text.len()));
            pos = text.len();
        }
    }
    if lines.is_empty() && pending_trailing_empty {
        lines.push(make_line(text.len(), text.len(), text.len()));
    }
    lines
}

/// Build a chain layout with real compositions through `window_end` and synthetic
/// paragraph-only placeholders for the remaining frames. The placeholders keep story-wide offsets
/// and frame counts intact for the editor while deferring the actual downstream line breaking.
#[allow(clippy::too_many_arguments)]
fn build_windowed_layouts(
    old: Option<&StoryChainLayout>,
    chain: &[ElementId],
    base_style: &TextStyle,
    hyphenate: bool,
    specs: &[FlowFrameSpec],
    expanded: &str,
    styled_runs: &[StyledRange],
    measurer: &dyn RichTextMeasurer,
    window_end: usize,
) -> Option<(Vec<RichFrameLayout>, usize, usize)> {
    if specs.is_empty() {
        return None;
    }
    let last_index = specs.len() - 1;
    let window_end = window_end.min(last_index);
    let requested_real_count = window_end + 1;

    if old.is_none() && window_end == last_index {
        return Some((
            rich_text::layout_rich_frames(expanded, base_style, styled_runs, specs, measurer),
            specs.len(),
            0,
        ));
    }

    let reusable = old.filter(|old| {
        old.chain.as_slice() == chain
            && old.specs.len() == specs.len()
            && old.layouts.len() == specs.len()
            && old.real_layouts <= specs.len()
            && old.head_style == *base_style
            && old.hyphenate == hyphenate
    });
    let mut reuse_count = 0usize;
    if let Some(old) = reusable.as_ref() {
        let old_real = old.real_layouts;
        let max_reuse = old_real.min(specs.len());
        if old.expanded_text == expanded && old.specs.as_slice() == specs {
            reuse_count = max_reuse;
        } else {
            let mut cursor = 0usize;
            let mut frame_ends = Vec::with_capacity(old_real);
            for layout in old.layouts.iter().take(old_real) {
                let end = layout
                    .lines
                    .last()
                    .map(|line| line.source_resume)
                    .unwrap_or(cursor);
                frame_ends.push(end);
                cursor = end;
            }
            let mut common = old
                .expanded_text
                .bytes()
                .zip(expanded.bytes())
                .take_while(|(left, right)| left == right)
                .count();
            while common > 0
                && (!old.expanded_text.is_char_boundary(common)
                    || !expanded.is_char_boundary(common))
            {
                common -= 1;
            }
            if !styled_ranges_match_prefix(&old.styled_runs, styled_runs, common) {
                common = 0;
            }
            while reuse_count < max_reuse
                && frame_ends[reuse_count] < common
                && old.specs[reuse_count] == specs[reuse_count]
            {
                reuse_count += 1;
            }
        }
    }
    if window_end == last_index && reuse_count == 0 {
        // Preserve the full-layout historical path (notably single-frame auto-shrink) when no
        // prefix frame was reusable.
        return Some((
            rich_text::layout_rich_frames(expanded, base_style, styled_runs, specs, measurer),
            specs.len(),
            0,
        ));
    }

    let mut layouts: Vec<RichFrameLayout> = Vec::with_capacity(specs.len());
    let mut reuse_start_offset = 0usize;
    let mut reused_lines_total = 0usize;
    let mut reuse_first_line = true;
    if let Some(old) = reusable.as_ref() {
        if reuse_count > 0 {
            layouts.extend(old.layouts[..reuse_count].iter().cloned());
            reuse_start_offset = old.layouts[reuse_count - 1]
                .lines
                .last()
                .map(|line| line.source_resume)
                .unwrap_or(0);
            reused_lines_total = old.layouts[..reuse_count]
                .iter()
                .map(|layout| layout.lines.len())
                .sum();
            reuse_first_line = old.layouts[reuse_count - 1]
                .lines
                .last()
                .map(|line| line.is_last_in_paragraph)
                .unwrap_or(true);
        }
    }
    if reuse_count < requested_real_count {
        let suffix_frames = &specs[reuse_count..requested_real_count];
        let new_layouts = if window_end == last_index {
            rich_text::layout_rich_frames_suffix(
                expanded,
                base_style,
                styled_runs,
                suffix_frames,
                measurer,
                reuse_start_offset,
                reused_lines_total,
                reuse_first_line,
            )
        } else {
            rich_text::layout_rich_frames_window(
                expanded,
                base_style,
                styled_runs,
                suffix_frames,
                measurer,
                reuse_start_offset,
                reused_lines_total,
                reuse_first_line,
                true,
            )
        };
        if new_layouts.len() != requested_real_count - reuse_count {
            return None;
        }
        layouts.extend(new_layouts);
    }
    // Keep every reused real frame even when the caller asked for a window that ends earlier.
    // Those frames are still valid for the new text and are the prefix that later extensions
    // (for example, editing the last page) will need.
    let produced_real_count = reuse_count.max(requested_real_count);
    if produced_real_count < specs.len() {
        let mut cursor = 0usize;
        for layout in &layouts {
            if let Some(line) = layout.lines.last() {
                cursor = line.source_resume;
            }
        }
        let pending_trailing_empty = layouts
            .last()
            .map(|layout| layout.has_more)
            .unwrap_or(false);
        let tail = synthetic_hidden_story_lines(
            expanded,
            cursor,
            &specs[produced_real_count],
            pending_trailing_empty,
        );
        for index in produced_real_count..specs.len() {
            layouts.push(RichFrameLayout {
                lines: if index == produced_real_count {
                    tail.clone()
                } else {
                    Vec::new()
                },
                font_size: base_style.font_size,
                overflow: false,
                has_more: false,
            });
        }
    }
    Some((layouts, produced_real_count, reuse_count))
}

/// Window-aware incremental layout used by the live editor. It reuses real prefix frames,
/// composes the requested window, and synthesizes only cheap paragraph placeholders for the tail.
#[allow(clippy::too_many_arguments)]
pub(crate) fn incremental_frame_layouts_window(
    old: &StoryChainLayout,
    base_style: &TextStyle,
    hyphenate: bool,
    specs: &[FlowFrameSpec],
    expanded: &str,
    styled_runs: &[StyledRange],
    measurer: &dyn RichTextMeasurer,
    window_end: usize,
) -> Option<IncrementalFrameLayouts> {
    let (layouts, _, reused_frames) = build_windowed_layouts(
        Some(old),
        &old.chain,
        base_style,
        hyphenate,
        specs,
        expanded,
        styled_runs,
        measurer,
        window_end,
    )?;
    Some(IncrementalFrameLayouts {
        layouts,
        reused_frames,
    })
}

impl<'a> StoryScope<'a> {
    /// Index every element in the document by ID. Element IDs are globally unique after model
    /// repair; if a caller passes an unrepaired duplicate, the first occurrence wins.
    pub fn new(doc: &'a PublisherDocument) -> Self {
        Self::with_cache(doc, new_story_layout_cache(), 0)
    }

    pub(crate) fn with_cache(
        doc: &'a PublisherDocument,
        layout_cache: StoryLayoutCache,
        fingerprint: u64,
    ) -> Self {
        let mut locations = std::collections::HashMap::new();
        for (idx, page) in doc.pages.iter().enumerate() {
            for &id in page.elements.keys() {
                locations.entry(id).or_insert(StoryContainer::Page(idx));
            }
        }
        for &id in doc.master_page.elements.keys() {
            locations.entry(id).or_insert(StoryContainer::Master);
        }
        Self {
            doc,
            locations,
            layout_cache,
            fingerprint,
        }
    }

    /// Container that owns `id`, or `None` when the element does not exist.
    pub fn container_of(&self, id: ElementId) -> Option<StoryContainer> {
        self.locations.get(&id).copied()
    }

    /// Element map for one container.
    pub fn elements_for(
        &self,
        container: StoryContainer,
    ) -> Option<&'a BTreeMap<ElementId, LayoutElement>> {
        match container {
            StoryContainer::Page(idx) => self.doc.pages.get(idx).map(|page| &page.elements),
            StoryContainer::Master => Some(&self.doc.master_page.elements),
        }
    }

    /// Element map that owns `id` (the frame's own page, or the master page).
    pub fn frame_elements(&self, id: ElementId) -> Option<&'a BTreeMap<ElementId, LayoutElement>> {
        let container = self.container_of(id)?;
        self.elements_for(container)
    }

    /// Element with `id`, wherever it lives.
    pub fn element(&self, id: ElementId) -> Option<&'a LayoutElement> {
        self.frame_elements(id)?.get(&id)
    }

    fn flow_prev(&self, id: ElementId) -> Option<ElementId> {
        match &self.element(id)?.payload {
            ElementPayload::TextFrame { flow_prev, .. } => *flow_prev,
            _ => None,
        }
    }

    fn flow_next(&self, id: ElementId) -> Option<ElementId> {
        match &self.element(id)?.payload {
            ElementPayload::TextFrame { flow_next, .. } => *flow_next,
            _ => None,
        }
    }

    fn text_frame_is(&self, id: ElementId) -> bool {
        matches!(
            self.element(id).map(|elem| &elem.payload),
            Some(ElementPayload::TextFrame { .. })
        )
    }

    fn containers_compatible(a: StoryContainer, b: StoryContainer) -> bool {
        matches!(
            (a, b),
            (StoryContainer::Master, StoryContainer::Master)
                | (StoryContainer::Page(_), StoryContainer::Page(_))
        )
    }

    /// Resolve a frame's story head and full chain across pages (head first). Links that cross
    /// the master/normal boundary or point at missing/non-text elements are treated as broken and
    /// stop traversal; the frame itself is always included.
    pub fn chain(&self, start: ElementId) -> (ElementId, Vec<ElementId>) {
        let mut head = start;
        let mut seen: HashSet<ElementId> = HashSet::new();
        seen.insert(head);
        while let Some(prev) = self.flow_prev(head) {
            if !seen.insert(prev) {
                break;
            }
            let (Some(head_loc), Some(prev_loc)) =
                (self.container_of(head), self.container_of(prev))
            else {
                break;
            };
            if !Self::containers_compatible(head_loc, prev_loc) {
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
            if let Some(previous) = chain.last().copied() {
                match (self.container_of(previous), self.container_of(id)) {
                    (Some(a), Some(b)) if !Self::containers_compatible(a, b) => break,
                    _ => {}
                }
            }
            if self.text_frame_is(id) {
                chain.push(id);
            } else {
                break;
            }
            cur = self.flow_next(id);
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

    /// Page index used to expand story tokens for `head_id`.
    fn token_page_index(&self, head_id: ElementId, render_page_index: usize) -> usize {
        match self.container_of(head_id) {
            Some(StoryContainer::Page(idx)) => idx,
            _ => render_page_index,
        }
    }

    /// Build the [`FlowFrameSpec`] for every frame in a story chain, using the same frame options
    /// (`layout_frame`'s head style/hyphenation/artistic flags) as the committed layout.
    fn chain_frame_specs(
        &self,
        head_style: &TextStyle,
        head_hyphenate: bool,
        head_links_none: bool,
        head_artistic_active: bool,
        chain: &[ElementId],
    ) -> Vec<FlowFrameSpec> {
        let mut specs: Vec<FlowFrameSpec> = Vec::with_capacity(chain.len());
        // Artistic no-wrap and auto-shrink are only defined for a standalone (unthreaded) story.
        let standalone_story = chain.len() == 1;
        let no_wrap = standalone_story && head_artistic_active && head_links_none;
        let story_ids: HashSet<ElementId> = chain.iter().copied().collect();
        for id in chain {
            let Some(elem) = self.element(*id) else {
                continue;
            };
            let ElementPayload::TextFrame {
                columns,
                column_gutter_pt,
                vertical_align,
                padding_pt,
                first_line_indent_pt,
                ..
            } = &elem.payload
            else {
                continue;
            };
            // Per-frame obstacles come from the page/master that owns this frame, not from a
            // global element map.
            let Some(container) = self.container_of(*id) else {
                continue;
            };
            let Some(own_elements) = self.elements_for(container) else {
                continue;
            };
            let wrap_obstacles = collect_wrap_obstacles(self.doc, own_elements, elem, &story_ids);
            specs.push(FlowFrameSpec {
                width: elem.width,
                height: elem.height,
                padding_pt: *padding_pt,
                columns: *columns,
                column_gutter_pt: *column_gutter_pt,
                vertical_align: *vertical_align,
                // Auto-shrink is defined for a single frame; linked stories keep a consistent size.
                auto_shrink: head_style.auto_shrink_to_fit && standalone_story,
                hyphenate: head_hyphenate,
                no_wrap,
                wrap_obstacles,
                first_line_indent_pt: *first_line_indent_pt,
            });
        }
        specs
    }

    /// The exact [`FlowFrameSpec`] the committed layout uses for `frame_id`: frame geometry and
    /// padding, columns, auto-shrink, hyphenation, no-wrap and the wrap obstacles collected from
    /// the frame's own page (or the master page). Returns `None` when the frame does not exist or
    /// is not a text frame. Kept in sync with [`Self::layout_frame`] through
    /// [`Self::chain_frame_specs`].
    pub fn flow_spec_for_frame(&self, frame_id: ElementId) -> Option<FlowFrameSpec> {
        let (head_id, chain) = self.chain(frame_id);
        let frame_index = chain.iter().position(|id| *id == frame_id)?;
        let head_elem = self.element(head_id)?;
        let ElementPayload::TextFrame {
            style,
            hyphenate,
            flow_prev,
            flow_next,
            artistic,
            ..
        } = &head_elem.payload
        else {
            return None;
        };
        let specs = self.chain_frame_specs(
            style,
            *hyphenate,
            flow_prev.is_none() && flow_next.is_none(),
            *artistic,
            &chain,
        );
        specs.get(frame_index).cloned()
    }

    /// Lay out every frame of `frame_id`'s story once, preserving the chain order used by
    /// [`Self::layout_frame`]. The caller can select a frame by its position in `chain`.
    pub(crate) fn layout_chain(
        &self,
        render_page_index: usize,
        frame_id: ElementId,
        measurer: &dyn RichTextMeasurer,
    ) -> Option<StoryChainLayout> {
        self.layout_chain_to(render_page_index, frame_id, usize::MAX, measurer)
    }

    /// Lay out through `window_end` (inclusive), leaving later frames as cheap synthetic
    /// placeholders. A later full request extends the cached layout rather than starting over.
    pub(crate) fn layout_chain_to(
        &self,
        render_page_index: usize,
        frame_id: ElementId,
        window_end: usize,
        measurer: &dyn RichTextMeasurer,
    ) -> Option<StoryChainLayout> {
        let (head_id, chain) = self.chain(frame_id);
        chain.iter().position(|id| *id == frame_id)?;
        let window_end = window_end.min(chain.len().saturating_sub(1));
        let cache_key = (render_page_index, head_id);
        let cached_layout = {
            let cache = self.layout_cache.borrow();
            match cache.get(&cache_key) {
                Some(entry)
                    if entry.fingerprint == self.fingerprint
                        && entry.layout.real_layouts > window_end =>
                {
                    return Some(entry.layout.clone());
                }
                Some(entry) => Some(entry.layout.clone()),
                None => None,
            }
        };
        let head_elem = self.element(head_id)?;
        let (head, head_links_none, head_artistic_active) = match &head_elem.payload {
            ElementPayload::TextFrame {
                text,
                runs,
                style,
                hyphenate,
                flow_prev,
                flow_next,
                artistic,
                ..
            } => (
                HeadText {
                    text,
                    runs,
                    style,
                    hyphenate: *hyphenate,
                },
                flow_prev.is_none() && flow_next.is_none(),
                *artistic,
            ),
            _ => return None,
        };
        let expand_page = self.token_page_index(head_id, render_page_index);
        let expanded_story = expand_story(self.doc, expand_page, head.text, head.runs, head.style);
        let expanded = &expanded_story.text;
        let styled_runs = &expanded_story.styled;
        let empty_story = expanded.trim().is_empty();

        let specs = self.chain_frame_specs(
            head.style,
            head.hyphenate,
            head_links_none,
            head_artistic_active,
            &chain,
        );
        if specs.is_empty() {
            return None;
        }
        let (layouts, real_layouts, _) = build_windowed_layouts(
            cached_layout.as_ref(),
            &chain,
            head.style,
            head.hyphenate,
            &specs,
            expanded,
            styled_runs,
            measurer,
            window_end,
        )?;
        let layout = StoryChainLayout {
            head_id,
            chain,
            specs,
            real_layouts,
            layouts,
            head_style: head.style.clone(),
            empty_story,
            expanded_text: expanded.to_string(),
            styled_runs: styled_runs.to_vec(),
            hyphenate: head.hyphenate,
        };
        self.layout_cache.borrow_mut().insert(
            cache_key,
            StoryLayoutCacheEntry {
                fingerprint: self.fingerprint,
                layout: layout.clone(),
            },
        );
        Some(layout)
    }

    /// Layout `frame_id`'s portion of its story. `render_page_index` is the page currently being
    /// rendered/edited (used for master-page token expansion and as a fallback).
    pub fn layout_frame(
        &self,
        render_page_index: usize,
        frame_id: ElementId,
        measurer: &dyn RichTextMeasurer,
    ) -> Option<StoryFrameLayout> {
        let layout = self.layout_chain(render_page_index, frame_id, measurer)?;
        self.story_frame_layout(&layout, frame_id)
    }

    /// Layout only through `frame_id`'s chain index. Used by UI rendering and caret resolution,
    /// which do not need the downstream frames composed yet.
    pub(crate) fn layout_frame_lazy(
        &self,
        render_page_index: usize,
        frame_id: ElementId,
        measurer: &dyn RichTextMeasurer,
    ) -> Option<StoryFrameLayout> {
        let (_, chain) = self.chain(frame_id);
        let frame_index = chain.iter().position(|id| *id == frame_id)?;
        let layout = self.layout_chain_to(render_page_index, frame_id, frame_index, measurer)?;
        self.story_frame_layout(&layout, frame_id)
    }

    fn story_frame_layout(
        &self,
        chain_layout: &StoryChainLayout,
        frame_id: ElementId,
    ) -> Option<StoryFrameLayout> {
        let StoryChainLayout {
            head_id,
            chain,
            specs,
            layouts,
            head_style,
            empty_story,
            ..
        } = chain_layout;
        let frame_index = chain.iter().position(|id| *id == frame_id)?;
        let frame_index = frame_index.min(specs.len() - 1);
        let layout = layouts.get(frame_index)?;
        Some(StoryFrameLayout {
            head_id: *head_id,
            frame_index,
            chain_len: chain.len(),
            is_continuation: frame_index > 0,
            empty_story: *empty_story,
            lines: layout.lines.clone(),
            font_size: layout.font_size,
            overflow: layout.overflow,
            has_more: layout.has_more,
            base_style: head_style.clone(),
        })
    }

    /// Preflight helper. Returns `None` for plain frames that keep the legacy layout check.
    pub fn frame_overflow(&self, render_page_index: usize, frame_id: ElementId) -> Option<bool> {
        let elem = self.element(frame_id)?;
        let own_elements = self.frame_elements(frame_id)?;
        if !renders_with_rich_path(elem) && !page_has_text_wrap_obstacles(self.doc, own_elements) {
            return None;
        }
        let measurer = ApproxRichMeasurer::default();
        Some(
            self.layout_frame(render_page_index, frame_id, &measurer)?
                .overflow,
        )
    }

    /// Map a raw caret offset in a story head's text to the linked frame that should show the
    /// inline-editor caret, plus the raw byte offset where that frame's visible text starts.
    /// Frames on other pages are returned too; the caller decides whether to follow a caret
    /// outside the page currently being edited.
    pub fn frame_at_story_offset(
        &self,
        render_page_index: usize,
        head_id: ElementId,
        raw_offset: usize,
        measurer: &dyn RichTextMeasurer,
    ) -> Option<(ElementId, usize)> {
        let head_elem = self.element(head_id)?;
        let ElementPayload::TextFrame { text, .. } = &head_elem.payload else {
            return None;
        };
        if text.contains("{#") {
            return None;
        }
        let text_len = text.len();
        let mut caret = raw_offset.min(text_len);
        while caret > 0 && !text.is_char_boundary(caret) {
            caret -= 1;
        }
        let (_, chain) = self.chain(head_id);
        let mut last_frame_with_lines: Option<(ElementId, usize)> = None;
        for fid in &chain {
            if let Some(layout) = self.layout_frame_lazy(render_page_index, *fid, measurer) {
                if layout.lines.is_empty() {
                    continue;
                }
                let start = layout
                    .lines
                    .first()
                    .map(|line| line.source_start)
                    .unwrap_or(0);
                let end = layout
                    .lines
                    .last()
                    .map(|line| line.source_resume)
                    .unwrap_or(start);
                if caret < text_len && caret >= start && caret < end {
                    return Some((*fid, start));
                }
                last_frame_with_lines = Some((*fid, start));
            }
        }
        Some(last_frame_with_lines.unwrap_or((head_id, 0)))
    }

    /// Map a click inside a text frame to a raw byte offset in the story head's text, resolving
    /// the chain across pages and expanding tokens with the head frame's page (normal stories) or
    /// the render page (master stories).
    pub fn story_offset_at_point(
        &self,
        render_page_index: usize,
        frame_id: ElementId,
        local_x: f32,
        local_y: f32,
        measurer: &dyn RichTextMeasurer,
    ) -> Option<usize> {
        let layout = self.layout_frame(render_page_index, frame_id, measurer)?;
        let head_elem = self.element(layout.head_id)?;
        let ElementPayload::TextFrame {
            text, runs, style, ..
        } = &head_elem.payload
        else {
            return None;
        };
        if text.is_empty() {
            return Some(0);
        }
        if layout.lines.is_empty() {
            return Some(text.len());
        }
        let expand_page = self.token_page_index(layout.head_id, render_page_index);
        let expansion = expand_story(self.doc, expand_page, text, runs, style);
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
        let raw = expanded_to_raw_offset(&expansion.segments, mapped, text.len());
        Some(floor_char_boundary(text, raw))
    }
}

/// Document-wide chain resolution helper for callers that only need the head/chain.
pub fn story_chain_in_document(
    doc: &PublisherDocument,
    start: ElementId,
) -> (ElementId, Vec<ElementId>) {
    StoryScope::new(doc).chain(start)
}

/// Document-wide layout helper (see [`StoryScope::layout_frame`]).
pub fn layout_story_for_frame_in_document(
    doc: &PublisherDocument,
    render_page_index: usize,
    frame_id: ElementId,
    measurer: &dyn RichTextMeasurer,
) -> Option<StoryFrameLayout> {
    StoryScope::new(doc).layout_frame(render_page_index, frame_id, measurer)
}

/// Document-wide preflight overflow helper (see [`StoryScope::frame_overflow`]).
pub fn frame_overflow_in_document(
    doc: &PublisherDocument,
    render_page_index: usize,
    frame_id: ElementId,
) -> Option<bool> {
    StoryScope::new(doc).frame_overflow(render_page_index, frame_id)
}

/// Document-wide caret-follow helper (see [`StoryScope::frame_at_story_offset`]).
pub fn frame_at_story_offset_in_document(
    doc: &PublisherDocument,
    render_page_index: usize,
    head_id: ElementId,
    raw_offset: usize,
    measurer: &dyn RichTextMeasurer,
) -> Option<(ElementId, usize)> {
    StoryScope::new(doc).frame_at_story_offset(render_page_index, head_id, raw_offset, measurer)
}

/// Document-wide click mapping helper (see [`StoryScope::story_offset_at_point`]).
#[allow(clippy::too_many_arguments)]
pub fn story_offset_at_point_in_document(
    doc: &PublisherDocument,
    render_page_index: usize,
    frame_id: ElementId,
    local_x: f32,
    local_y: f32,
    measurer: &dyn RichTextMeasurer,
) -> Option<usize> {
    StoryScope::new(doc).story_offset_at_point(
        render_page_index,
        frame_id,
        local_x,
        local_y,
        measurer,
    )
}

/// Result of [`continue_story_on_next_page`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContinuedStory {
    pub new_frame_id: ElementId,
    pub new_page_index: usize,
    pub created_page: bool,
    pub head_id: ElementId,
    pub previous_last_id: ElementId,
}

/// Append a new empty continuation TextFrame to the end of `frame_id`'s story on the page after
/// its current last frame. If that page does not exist, one is appended (the normal "add page"
/// mechanics, but performed here without touching selection/undo state so the app can wrap the
/// whole action in one undo snapshot).
///
/// * Only text frames on normal pages are eligible; master-page frames and stories that touch the
///   master page are rejected.
/// * The story chain must be clean (mutually linked, no dangling head/tail links, one head and one
///   tail). Anything else is rejected without mutating the document.
/// * The new frame copies the last frame's geometry (x/y/width/height, rotation, opacity, layer,
///   text-wrap settings, padding, columns, gutter, vertical alignment, first-line indent) and the
///   head frame's story style/text properties. It gets empty text/runs, `artistic = false`,
///   `auto_size = Fixed`, and mutual `flow_prev`/`flow_next` links.
/// * Token expansion is not changed here: a cross-page story keeps expanding tokens with the head
///   frame's page (see [`StoryScope`]).
pub fn continue_story_on_next_page(
    doc: &mut PublisherDocument,
    frame_id: ElementId,
) -> Result<ContinuedStory, String> {
    let (
        head_id,
        last_id,
        last_page,
        template,
        head_style,
        head_paragraph_style,
        head_hyphenate,
        head_name,
    ) = {
        let scope = StoryScope::new(doc);
        let elem = scope
            .element(frame_id)
            .ok_or_else(|| "Select a text frame to continue its story.".to_string())?;
        if !matches!(elem.payload, ElementPayload::TextFrame { .. }) {
            return Err("Continue Story requires a text frame.".to_string());
        }
        let container = scope
            .container_of(frame_id)
            .ok_or_else(|| "The selected text frame is not on a page.".to_string())?;
        if container == StoryContainer::Master {
            return Err("Continue Story is not available for master-page text frames.".to_string());
        }
        let (head_id, chain) = scope.chain(frame_id);
        if chain.is_empty() {
            return Err("The selected text frame's story could not be resolved.".to_string());
        }
        let mut frame_pages: Vec<usize> = Vec::with_capacity(chain.len());
        for (index, id) in chain.iter().enumerate() {
            let frame = scope
                .element(*id)
                .ok_or_else(|| "The story chain references a missing frame.".to_string())?;
            let ElementPayload::TextFrame {
                flow_prev,
                flow_next,
                ..
            } = &frame.payload
            else {
                return Err("The story chain references a non-text element.".to_string());
            };
            match scope.container_of(*id) {
                Some(StoryContainer::Page(page_index)) => frame_pages.push(page_index),
                Some(StoryContainer::Master) => {
                    return Err(
                        "Cross-page stories cannot include master-page text frames.".to_string()
                    );
                }
                None => return Err("The story chain references a missing frame.".to_string()),
            }
            if index == 0 {
                if flow_prev.is_some() {
                    return Err("The story head has a dangling previous-frame link.".to_string());
                }
            } else {
                let prev_id = chain[index - 1];
                let prev_frame = scope
                    .element(prev_id)
                    .ok_or_else(|| "The story chain references a missing frame.".to_string())?;
                let ElementPayload::TextFrame {
                    flow_next: prev_next,
                    ..
                } = &prev_frame.payload
                else {
                    return Err("The story chain references a non-text element.".to_string());
                };
                if *flow_prev != Some(prev_id) || *prev_next != Some(*id) {
                    return Err(
                        "The story's flow links are not mutually consistent; repair or unlink it first."
                            .to_string(),
                    );
                }
            }
            if index + 1 == chain.len() && flow_next.is_some() {
                return Err(
                    "The story's last frame still has a dangling next-frame link.".to_string(),
                );
            }
        }
        let head_frame = scope
            .element(head_id)
            .ok_or_else(|| "The story head is missing.".to_string())?;
        let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            hyphenate,
            ..
        } = &head_frame.payload
        else {
            return Err("The story head is not a text frame.".to_string());
        };
        let last_id = *chain
            .last()
            .ok_or_else(|| "The story chain is empty.".to_string())?;
        let last_page = *frame_pages
            .last()
            .ok_or_else(|| "The story chain has no normal pages.".to_string())?;
        let template = scope
            .element(last_id)
            .ok_or_else(|| "The story's last frame is missing.".to_string())?
            .clone();
        (
            head_id,
            last_id,
            last_page,
            template,
            style.clone(),
            *paragraph_style_id,
            *hyphenate,
            head_frame.name.clone(),
        )
    };
    let target_page_index = last_page + 1;
    let create_page = target_page_index >= doc.pages.len();
    if create_page && doc.pages.len() >= crate::model::MAX_DOCUMENT_PAGES {
        return Err("Cannot add another page: the document page limit was reached.".to_string());
    }
    let new_page_id = if create_page {
        let max_id = doc.pages.iter().map(|page| page.id).max().unwrap_or(0);
        Some(
            max_id
                .checked_add(1)
                .filter(|id| *id < u64::MAX)
                .ok_or_else(|| "Cannot add a page: page ID space is exhausted.".to_string())?,
        )
    } else {
        None
    };
    let max_element_id = doc
        .pages
        .iter()
        .chain(std::iter::once(&doc.master_page))
        .flat_map(|page| page.elements.keys().copied())
        .max()
        .unwrap_or(0);
    let new_frame_id = doc.next_element_id.max(max_element_id.saturating_add(1));
    if new_frame_id == 0 || new_frame_id == u64::MAX {
        return Err("Cannot add a continuation frame: element ID space is exhausted.".to_string());
    }
    let mut new_frame = template;
    new_frame.id = new_frame_id;
    new_frame.name = if head_name.trim().is_empty() {
        "Continuation".to_string()
    } else {
        format!("{} (continued)", head_name)
    };
    new_frame.visible = true;
    new_frame.locked = false;
    if let ElementPayload::TextFrame {
        text,
        runs,
        style,
        paragraph_style_id,
        hyphenate,
        flow_prev,
        flow_next,
        is_overset,
        artistic,
        auto_size,
        ..
    } = &mut new_frame.payload
    {
        text.clear();
        runs.clear();
        *style = head_style;
        *paragraph_style_id = head_paragraph_style;
        *hyphenate = head_hyphenate;
        *flow_prev = Some(last_id);
        *flow_next = None;
        *is_overset = false;
        *artistic = false;
        *auto_size = TextAutoSize::Fixed;
    } else {
        return Err("The story's last frame is not a text frame.".to_string());
    }
    if create_page {
        let page_id = new_page_id.expect("page id allocated above");
        doc.pages.push(DocumentPage::new(
            page_id,
            format!("Page {}", target_page_index + 1),
        ));
    }
    let Some(last_frame) = doc
        .pages
        .get_mut(last_page)
        .and_then(|page| page.elements.get_mut(&last_id))
    else {
        return Err("The story's last frame disappeared while continuing it.".to_string());
    };
    let ElementPayload::TextFrame { flow_next, .. } = &mut last_frame.payload else {
        return Err("The story's last frame is not a text frame.".to_string());
    };
    *flow_next = Some(new_frame_id);
    doc.next_element_id = new_frame_id + 1;
    doc.pages[target_page_index]
        .elements
        .insert(new_frame_id, new_frame);
    Ok(ContinuedStory {
        new_frame_id,
        new_page_index: target_page_index,
        created_page: create_page,
        head_id,
        previous_last_id: last_id,
    })
}

/// Clear `flow_prev`/`flow_next` on the given text frames wherever they live (pages or master
/// page). Returns how many frames actually had a link. Story text/runs are not changed.
pub fn clear_flow_links(doc: &mut PublisherDocument, ids: &[ElementId]) -> usize {
    let target: HashSet<ElementId> = ids.iter().copied().collect();
    if target.is_empty() {
        return 0;
    }
    let mut cleared = 0usize;
    for page in doc
        .pages
        .iter_mut()
        .chain(std::iter::once(&mut doc.master_page))
    {
        for (&id, elem) in page.elements.iter_mut() {
            if !target.contains(&id) {
                continue;
            }
            if let ElementPayload::TextFrame {
                flow_prev,
                flow_next,
                ..
            } = &mut elem.payload
            {
                if flow_prev.is_some() || flow_next.is_some() {
                    cleared += 1;
                }
                *flow_prev = None;
                *flow_next = None;
            }
        }
    }
    cleared
}

fn element_mut_in_container(
    doc: &mut PublisherDocument,
    container: StoryContainer,
    id: ElementId,
) -> Option<&mut LayoutElement> {
    match container {
        StoryContainer::Page(idx) => doc
            .pages
            .get_mut(idx)
            .and_then(|page| page.elements.get_mut(&id)),
        StoryContainer::Master => doc.master_page.elements.get_mut(&id),
    }
}

fn remove_element_from_container(
    doc: &mut PublisherDocument,
    container: StoryContainer,
    id: ElementId,
) -> bool {
    match container {
        StoryContainer::Page(idx) => doc
            .pages
            .get_mut(idx)
            .map(|page| page.elements.remove(&id).is_some())
            .unwrap_or(false),
        StoryContainer::Master => doc.master_page.elements.remove(&id).is_some(),
    }
}

/// Remove elements while keeping the remaining frames of any threaded story connected and keeping
/// the story text alive:
///
/// * deleting a continuation reconnects its previous frame directly to its next frame;
/// * deleting a head promotes the next continuation to head and moves the head's story text,
///   runs, base style, paragraph-style link and hyphenation flag onto it;
/// * deleting the tail only clears the previous frame's `flow_next`;
/// * non-text elements are simply removed;
/// * group memberships are cleared.
///
/// Mutations are limited to the elements' own pages/master; one caller-side undo snapshot covers
/// the whole batch. Returns the number of removed elements.
pub fn remove_elements_preserving_story(doc: &mut PublisherDocument, ids: &[ElementId]) -> usize {
    let mut removed = 0usize;
    for &id in ids {
        let snapshot = {
            let scope = StoryScope::new(doc);
            let Some(container) = scope.container_of(id) else {
                continue;
            };
            let Some(elem) = scope.element(id) else {
                continue;
            };
            match &elem.payload {
                ElementPayload::TextFrame {
                    flow_prev,
                    flow_next,
                    text,
                    runs,
                    style,
                    paragraph_style_id,
                    hyphenate,
                    ..
                } => {
                    let prev = flow_prev.and_then(|prev_id| {
                        let prev_container = scope.container_of(prev_id)?;
                        if !StoryScope::containers_compatible(container, prev_container) {
                            return None;
                        }
                        let prev_frame = scope.element(prev_id)?;
                        match &prev_frame.payload {
                            ElementPayload::TextFrame {
                                flow_next: Some(next),
                                ..
                            } if *next == id => Some((prev_id, prev_container)),
                            _ => None,
                        }
                    });
                    let next = flow_next.and_then(|next_id| {
                        let next_container = scope.container_of(next_id)?;
                        if !StoryScope::containers_compatible(container, next_container) {
                            return None;
                        }
                        let next_frame = scope.element(next_id)?;
                        match &next_frame.payload {
                            ElementPayload::TextFrame {
                                flow_prev: Some(prev),
                                ..
                            } if *prev == id => Some((next_id, next_container)),
                            _ => None,
                        }
                    });
                    Some((
                        container,
                        Some((
                            prev,
                            next,
                            text.clone(),
                            runs.clone(),
                            style.clone(),
                            *paragraph_style_id,
                            *hyphenate,
                        )),
                    ))
                }
                _ => Some((container, None)),
            }
        };
        let Some((container, flow)) = snapshot else {
            continue;
        };
        if let Some((prev, next, text, runs, style, paragraph_style_id, hyphenate)) = flow {
            if let Some((next_id, next_container)) = next {
                if let Some(next_frame) = element_mut_in_container(doc, next_container, next_id) {
                    if let ElementPayload::TextFrame {
                        text: next_text,
                        runs: next_runs,
                        style: next_style,
                        paragraph_style_id: next_paragraph_style,
                        hyphenate: next_hyphenate,
                        flow_prev: next_prev,
                        ..
                    } = &mut next_frame.payload
                    {
                        if prev.is_none() {
                            *next_text = text;
                            *next_runs = runs;
                            *next_style = style;
                            *next_paragraph_style = paragraph_style_id;
                            *next_hyphenate = hyphenate;
                        }
                        *next_prev = prev.map(|(prev_id, _)| prev_id);
                    }
                }
            }
            if let Some((prev_id, prev_container)) = prev {
                if let Some(prev_frame) = element_mut_in_container(doc, prev_container, prev_id) {
                    if let ElementPayload::TextFrame { flow_next, .. } = &mut prev_frame.payload {
                        *flow_next = next.map(|(next_id, _)| next_id);
                    }
                }
            }
        }
        if remove_element_from_container(doc, container, id) {
            removed += 1;
            doc.element_groups.remove(&id);
        }
    }
    removed
}

// ===========================================================================
// Artistic text / auto-size
// ===========================================================================

/// Frame geometry used while measuring natural text sizes (points). It is large enough that every
/// line produced by the rich engine fits vertically (so the single-frame layout emits all lines)
/// while staying finite; the real frame size is computed from those lines.
const AUTO_SIZE_MEASURE_EXTENT_PT: f32 = 1.0e12;
/// Dimension comparison tolerance for the auto-size pass (points).
const AUTO_SIZE_EPS_PT: f32 = 1.0e-4;

/// True when `frame_id` is a text frame whose story is a standalone single frame: no
/// `flow_prev`/`flow_next` links and a one-frame chain. Artistic no-wrap and auto-size are only
/// honoured for such frames; linked stories ignore both.
fn text_frame_is_standalone(
    elements: &BTreeMap<ElementId, LayoutElement>,
    frame_id: ElementId,
) -> bool {
    let Some(elem) = elements.get(&frame_id) else {
        return false;
    };
    let ElementPayload::TextFrame {
        flow_prev,
        flow_next,
        ..
    } = &elem.payload
    else {
        return false;
    };
    flow_prev.is_none() && flow_next.is_none() && story_chain(elements, frame_id).1.len() == 1
}

/// Whether auto-size geometry is active for `frame_id`: the frame is a text frame with
/// [`TextAutoSize::FitHeight`] or [`TextAutoSize::FitBoth`] and belongs to a standalone
/// single-frame story. Linked stories and [`TextAutoSize::Fixed`] frames return `false`.
pub fn text_frame_auto_size_active(
    elements: &BTreeMap<ElementId, LayoutElement>,
    frame_id: ElementId,
) -> bool {
    let Some(elem) = elements.get(&frame_id) else {
        return false;
    };
    let ElementPayload::TextFrame { auto_size, .. } = &elem.payload else {
        return false;
    };
    *auto_size != TextAutoSize::Fixed && text_frame_is_standalone(elements, frame_id)
}

/// Whether artistic (no-wrap) layout is active for `frame_id`. Linked stories ignore the artistic
/// flag, so a frame in a threaded chain returns `false` even when its stored `artistic` is `true`.
pub fn text_frame_artistic_active(
    elements: &BTreeMap<ElementId, LayoutElement>,
    frame_id: ElementId,
) -> bool {
    let Some(elem) = elements.get(&frame_id) else {
        return false;
    };
    let ElementPayload::TextFrame { artistic, .. } = &elem.payload else {
        return false;
    };
    *artistic && text_frame_is_standalone(elements, frame_id)
}

fn auto_size_finite_nonneg(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn auto_size_padding(padding_pt: [f32; 4]) -> [f32; 4] {
    [
        auto_size_finite_nonneg(padding_pt[0]),
        auto_size_finite_nonneg(padding_pt[1]),
        auto_size_finite_nonneg(padding_pt[2]),
        auto_size_finite_nonneg(padding_pt[3]),
    ]
}

fn auto_size_columns(columns: usize) -> usize {
    columns.clamp(1, rich_text::MAX_RICH_COLUMNS)
}

/// Base font size sanitized exactly like the rich layout engine (invalid -> 12pt, 1..=2000pt).
fn auto_size_font_size(font_size: f32) -> f32 {
    if font_size.is_finite() && font_size > 0.0 {
        font_size.clamp(1.0, 2_000.0)
    } else {
        12.0
    }
}

/// Line-height factor sanitized exactly like the rich layout engine (invalid -> 1.0, 0.05..=100).
fn auto_size_line_height_factor(factor: f32) -> f32 {
    if factor.is_finite() && factor > 0.0 {
        factor.clamp(0.05, 100.0)
    } else {
        1.0
    }
}

fn auto_size_base_line_height(style: &TextStyle) -> f32 {
    (auto_size_line_height_factor(style.line_height_factor) * auto_size_font_size(style.font_size))
        .max(0.01)
}

/// Clamp a computed auto-size dimension to a finite, non-negative value within the model's
/// element-dimension limit (the same limit `repair_loaded_document` enforces).
fn auto_size_clamp_dimension(value: f32) -> f32 {
    let max = crate::model::MAX_ELEMENT_DIM_PT;
    if value.is_finite() {
        value.clamp(0.0, max)
    } else if value > 0.0 {
        max
    } else {
        0.0
    }
}

fn auto_size_dims_differ(old: f32, new: f32) -> bool {
    !old.is_finite() || !new.is_finite() || (old - new).abs() > AUTO_SIZE_EPS_PT
}

/// Minimal content height that fits all `heights` (in reading order) into `columns` columns using
/// the same greedy column-fill rule as the rich engine. `gaps[i]` is the paragraph transition gap
/// above line `i`; it counts only when the line continues a column that already holds content and
/// is dropped when the line starts a new column (matching placement in `rich_text`). The result is
/// finite and at least the tallest line.
fn auto_size_content_height(heights: &[f32], gaps: &[f32], columns: usize) -> f32 {
    let cols = auto_size_columns(columns);
    let heights: Vec<f32> = heights
        .iter()
        .map(|height| auto_size_finite_nonneg(*height))
        .collect();
    let gap_at = |index: usize| {
        gaps.get(index)
            .copied()
            .filter(|gap| gap.is_finite())
            .unwrap_or(0.0)
            .max(0.0)
    };
    if heights.is_empty() {
        return 0.0;
    }
    let total: f32 = heights
        .iter()
        .enumerate()
        .map(|(index, height)| *height + if index > 0 { gap_at(index) } else { 0.0 })
        .sum();
    if cols == 1 {
        return auto_size_finite_nonneg(total);
    }
    let tallest = heights.iter().copied().fold(0.0_f32, f32::max);
    let fits = |cap: f32| -> bool {
        let mut column = 0usize;
        let mut used = 0.0_f32;
        for (index, &height) in heights.iter().enumerate() {
            let gap = if used > 0.0 { gap_at(index) } else { 0.0 };
            if used + gap + height <= cap + 0.001 {
                used += gap + height;
            } else if column + 1 < cols && height <= cap + 0.001 {
                column += 1;
                used = height;
            } else {
                return false;
            }
        }
        true
    };
    if fits(tallest) {
        return tallest;
    }
    if !fits(total) {
        // Cannot happen for finite heights (one column always holds everything); stay safe.
        return auto_size_finite_nonneg(total);
    }
    let mut low = tallest;
    let mut high = total;
    for _ in 0..100 {
        if high - low <= 0.001 {
            break;
        }
        let mid = (low + high) * 0.5;
        if fits(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    high
}

/// Required `(width, height)` for a frame's active auto-size mode, or `None` when the frame is
/// missing, not a text frame, uses [`TextAutoSize::Fixed`], or belongs to a linked story.
///
/// * [`TextAutoSize::FitHeight`]: width is the frame's current width (kept verbatim when valid),
///   height is the height that fits every line wrapped at that width (the frame's columns,
///   padding, gutter, hyphenation and vertical layout rules are respected).
/// * [`TextAutoSize::FitBoth`]: the natural unwrapped size. Lines break only at explicit newlines;
///   width is the widest laid-out line plus left/right padding (for multi-column frames each
///   column gets the natural content width, so the text still does not wrap), and height fits all
///   lines across the frame's columns plus top/bottom padding.
/// * Empty (no laid-out lines) text uses one base line height as the natural content size.
///
/// The returned size is computed with the provided measurer at the story's requested font size;
/// auto-shrink (`TextStyle::auto_shrink_to_fit`) is not applied while measuring. This function
/// does not mutate the document.
///
/// [`auto_size_dimensions_for_styled`] exposes the same calculation for already-expanded text and
/// resolved style ranges (used by the inline editor's live auto-size geometry).
pub fn text_frame_natural_size(
    doc: &PublisherDocument,
    elements: &BTreeMap<ElementId, LayoutElement>,
    page_index: usize,
    frame_id: ElementId,
    measurer: &dyn RichTextMeasurer,
) -> Option<(f32, f32)> {
    let elem = elements.get(&frame_id)?;
    let ElementPayload::TextFrame {
        auto_size,
        artistic,
        columns,
        column_gutter_pt,
        padding_pt,
        first_line_indent_pt,
        ..
    } = &elem.payload
    else {
        return None;
    };
    if *auto_size == TextAutoSize::Fixed || !text_frame_is_standalone(elements, frame_id) {
        return None;
    }
    let head = head_text(elements, frame_id)?;
    let expanded = expand_story(doc, page_index, head.text, head.runs, head.style);
    let mut story_ids = HashSet::new();
    story_ids.insert(frame_id);
    let frame_spec = FlowFrameSpec {
        width: elem.width,
        height: elem.height,
        padding_pt: *padding_pt,
        columns: *columns,
        column_gutter_pt: *column_gutter_pt,
        vertical_align: VerticalAlign::Top,
        auto_shrink: false,
        hyphenate: head.hyphenate,
        no_wrap: *artistic,
        wrap_obstacles: collect_wrap_obstacles(doc, elements, elem, &story_ids),
        first_line_indent_pt: *first_line_indent_pt,
    };
    auto_size_dimensions_for_styled(
        &expanded.text,
        head.style,
        &expanded.styled,
        &frame_spec,
        *auto_size,
        measurer,
    )
}

/// Required `(width, height)` for an auto-size frame from already-expanded text and resolved style
/// ranges. `frame_spec` supplies the frame's actual dimensions and layout options: its width is
/// kept (only repaired if invalid) for [`TextAutoSize::FitHeight`]; padding, columns, gutter,
/// hyphenation, first-line indent and wrap obstacles are measured exactly as the committed layout
/// does; FitBoth always measures natural unwrapped lines. `base_style` is copied with left alignment
/// for measurement so output alignment/justification cannot inflate the natural size. Measurement
/// does not apply auto-shrink, matching [`text_frame_natural_size`]. Returns `None` for
/// [`TextAutoSize::Fixed`] or when no layout can be produced.
pub fn auto_size_dimensions_for_styled(
    text: &str,
    base_style: &TextStyle,
    styled: &[StyledRange],
    frame_spec: &FlowFrameSpec,
    auto_size: TextAutoSize,
    measurer: &dyn RichTextMeasurer,
) -> Option<(f32, f32)> {
    if auto_size == TextAutoSize::Fixed {
        return None;
    }
    let fit_both = auto_size == TextAutoSize::FitBoth;
    let pad = auto_size_padding(frame_spec.padding_pt);
    let cols = auto_size_columns(frame_spec.columns);
    let gutter = auto_size_finite_nonneg(frame_spec.column_gutter_pt);
    let base_line_height = auto_size_base_line_height(base_style);

    // Measure against a left-aligned copy of the base style so alignment/justification cannot
    // inflate line extents; paragraph alignment is an output property, not part of natural size.
    let mut measure_style = base_style.clone();
    measure_style.align = HorizontalAlign::Left;
    // FitBoth measures natural unwrapped lines in a generous width; FitHeight wraps at the frame's
    // current width, so only its height is generous.
    let measure_width = if fit_both {
        AUTO_SIZE_MEASURE_EXTENT_PT
    } else if frame_spec.width.is_finite() {
        frame_spec.width.max(0.0)
    } else {
        0.0
    };
    let spec = FlowFrameSpec {
        width: measure_width,
        height: AUTO_SIZE_MEASURE_EXTENT_PT,
        padding_pt: frame_spec.padding_pt,
        columns: frame_spec.columns,
        column_gutter_pt: frame_spec.column_gutter_pt,
        vertical_align: VerticalAlign::Top,
        auto_shrink: false,
        hyphenate: frame_spec.hyphenate,
        // FitBoth always measures natural unwrapped text; FitHeight keeps artistic/no-wrap.
        no_wrap: frame_spec.no_wrap || fit_both,
        first_line_indent_pt: frame_spec.first_line_indent_pt,
        wrap_obstacles: frame_spec.wrap_obstacles.clone(),
    };
    let layouts = rich_text::layout_rich_frames(text, &measure_style, styled, &[spec], measurer);
    let layout = layouts.first()?;
    let line_heights: Vec<f32> = layout.lines.iter().map(|line| line.height).collect();
    // Paragraph spacing is part of the required height: build the same per-line gap list the
    // layout uses (a gap follows every paragraph whose last line is not the story's last line).
    let paragraph_gap = rich_text::paragraph_spacing_gap_pt(base_style);
    let mut line_gaps = vec![0.0_f32; line_heights.len()];
    if paragraph_gap > 0.0 {
        for (index, gap) in line_gaps.iter_mut().enumerate().skip(1) {
            if layout.lines[index - 1].is_last_in_paragraph {
                *gap = paragraph_gap;
            }
        }
    }
    let mut content_height = if line_heights.is_empty() {
        base_line_height
    } else {
        auto_size_content_height(&line_heights, &line_gaps, cols)
    };
    // Wrapped text can skip obstacle bands, leaving vertical gaps that a sum of line heights does
    // not see. For the single-column case the measured layout's line bottoms already include those
    // gaps. Multi-column FitHeight keeps the line-height-sum approximation (documented limit).
    if !fit_both && cols == 1 && layout.lines.iter().any(|line| line.y > pad[0] + 0.0001) {
        let bottom = layout
            .lines
            .iter()
            .map(|line| line.y + line.height - pad[0])
            .fold(0.0_f32, f32::max);
        if bottom.is_finite() {
            content_height = content_height.max(bottom);
        }
    }
    let required_height = content_height + pad[0] + pad[2];

    if fit_both {
        // Natural content width: the rightmost edge of every line/span relative to the content's
        // left edge (not just `line.width`: alignment/justification offsets must not shrink it).
        let mut max_right = f32::NEG_INFINITY;
        let mut max_line_width = 0.0_f32;
        for line in &layout.lines {
            let mut right = line.x + line.width;
            for span in &line.spans {
                right = right.max(span.x + span.width);
            }
            if right.is_finite() {
                max_right = max_right.max(right);
            }
            if line.width.is_finite() {
                max_line_width = max_line_width.max(line.width);
            }
        }
        let natural_content_width = if max_right.is_finite() {
            let mut width = (max_right - pad[3]).max(0.0);
            // With multiple columns a negative hanging indent is only usable in the first column;
            // later columns clamp the first line to their own left edge. Do not shrink the natural
            // width below the widest unwrapped line, or a first line placed in a later column would
            // wrap after fitting (and could overflow the fitted height).
            if cols > 1 {
                width = width.max(max_line_width);
            }
            width
        } else {
            0.0
        };
        // Empty/whitespace-only text still gets a clickable width of one base line height.
        let natural_content_width = if natural_content_width > 0.0 {
            natural_content_width
        } else {
            base_line_height
        };
        let content_width =
            natural_content_width * cols as f32 + gutter * (cols.saturating_sub(1) as f32);
        let required_width = content_width + pad[3] + pad[1];
        Some((
            auto_size_clamp_dimension(required_width),
            auto_size_clamp_dimension(required_height),
        ))
    } else {
        // FitHeight: the width stays fixed; only repair an invalid (non-finite/negative) width.
        let width = if frame_spec.width.is_finite() {
            frame_spec.width.max(0.0)
        } else {
            0.0
        };
        Some((width, auto_size_clamp_dimension(required_height)))
    }
}

/// Auto-size every active text frame on the page (or the master page when `editing_master` is
/// true), updating frame geometry in place. Only standalone single-frame stories with
/// [`TextAutoSize::FitHeight`] or [`TextAutoSize::FitBoth`] are changed; continuation frames and
/// linked chains are left untouched. `x`, `y` and rotation are never changed.
///
/// Returns the number of frames whose width or height actually changed. The pass is idempotent:
/// a second call on the same document changes nothing and returns `0`. Layout work is one rich
/// layout per active frame (plus the frames that need no change), so it scales with the number of
/// auto-size frames, not the page size or story length beyond the layout itself.
pub fn autosize_text_frames_on_page(
    doc: &mut PublisherDocument,
    page_index: usize,
    editing_master: bool,
    measurer: &dyn RichTextMeasurer,
) -> usize {
    let updates: Vec<(ElementId, f32, f32)> = {
        let Some(page) = (if editing_master {
            Some(&doc.master_page)
        } else {
            doc.pages.get(page_index)
        }) else {
            return 0;
        };
        let elements = &page.elements;
        let mut updates = Vec::new();
        for (&id, elem) in elements {
            let ElementPayload::TextFrame { auto_size, .. } = &elem.payload else {
                continue;
            };
            if *auto_size == TextAutoSize::Fixed || !text_frame_is_standalone(elements, id) {
                continue;
            }
            let Some((width, height)) =
                text_frame_natural_size(doc, elements, page_index, id, measurer)
            else {
                continue;
            };
            if auto_size_dims_differ(elem.width, width)
                || auto_size_dims_differ(elem.height, height)
            {
                updates.push((id, width, height));
            }
        }
        updates
    };
    let Some(page) = (if editing_master {
        Some(&mut doc.master_page)
    } else {
        doc.pages.get_mut(page_index)
    }) else {
        return 0;
    };
    let mut changed = 0usize;
    for (id, width, height) in updates {
        let Some(elem) = page.elements.get_mut(&id) else {
            continue;
        };
        let ElementPayload::TextFrame { auto_size, .. } = &elem.payload else {
            continue;
        };
        let auto_size = *auto_size;
        let mut frame_changed = false;
        match auto_size {
            TextAutoSize::FitBoth => {
                if auto_size_dims_differ(elem.width, width) {
                    elem.width = width;
                    frame_changed = true;
                }
            }
            TextAutoSize::FitHeight => {
                // FitHeight keeps a valid width; only an invalid width is repaired.
                if !elem.width.is_finite() || elem.width < 0.0 {
                    elem.width = width;
                    frame_changed = true;
                }
            }
            TextAutoSize::Fixed => {}
        }
        if auto_size_dims_differ(elem.height, height) {
            elem.height = height;
            frame_changed = true;
        }
        if frame_changed {
            changed += 1;
        }
    }
    changed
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
    use crate::model::{
        DocumentLayer, DocumentPage, PageFormat, TextStyleRun, TextWrapMode, TextWrapSettings,
        TextWrapSide,
    };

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
            text_wrap: Default::default(),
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
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn wrap_settings(mode: TextWrapMode, side: TextWrapSide) -> TextWrapSettings {
        TextWrapSettings {
            mode,
            side,
            top_pt: 0.0,
            bottom_pt: 0.0,
            left_pt: 0.0,
            right_pt: 0.0,
        }
    }

    fn set_wrap(elem: &mut LayoutElement, mode: TextWrapMode, side: TextWrapSide) {
        elem.text_wrap = wrap_settings(mode, side);
    }

    fn shape_frame(
        id: ElementId,
        kind: ShapeKind,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Shape {id}"),
            x,
            y,
            width: w,
            height: h,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind,
                fill: Default::default(),
                stroke: Default::default(),
                shadow: Default::default(),
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn table_frame(id: ElementId, x: f32, y: f32, w: f32, h: f32) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Table {id}"),
            x,
            y,
            width: w,
            height: h,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: 1,
                cols: 1,
                cells: vec![vec!["cell".to_string()]],
                col_widths: vec![w],
                row_heights: vec![h],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 2.0,
                border_color: [0, 0, 0, 255],
                border_width: 1.0,
                header_fill: None,
                alt_row_fill: None,
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
            smart_connector: None,

            vector_path: None,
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
    fn story_scope_caches_chain_layout_within_one_scope() {
        struct CountingMeasurer {
            calls: std::cell::Cell<usize>,
        }
        impl RichTextMeasurer for CountingMeasurer {
            fn measure(&self, text: &str, style: &TextStyle) -> f32 {
                self.calls.set(self.calls.get() + 1);
                ApproxRichMeasurer::default().measure(text, style)
            }
        }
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
        let (doc, _map) = doc_with_elems(vec![a, b]);
        let scope = StoryScope::new(&doc);
        let measurer = CountingMeasurer {
            calls: std::cell::Cell::new(0),
        };
        let first = scope.layout_chain(0, 1, &measurer).expect("chain layout");
        let calls = measurer.calls.get();
        assert!(calls > 0);
        let second = scope
            .layout_chain(0, 1, &measurer)
            .expect("cached chain layout");
        assert_eq!(measurer.calls.get(), calls);
        let _ = scope
            .layout_frame(0, 2, &measurer)
            .expect("cached continuation frame");
        assert_eq!(measurer.calls.get(), calls);
        assert_eq!(first.chain, second.chain);
    }

    #[test]
    fn incremental_chain_layout_matches_full_layout_and_reuses_prefix() {
        struct CountingMeasurer {
            calls: std::cell::Cell<usize>,
        }
        impl RichTextMeasurer for CountingMeasurer {
            fn measure(&self, text: &str, style: &TextStyle) -> f32 {
                self.calls.set(self.calls.get() + 1);
                ApproxRichMeasurer::default().measure(text, style)
            }
        }
        let story = "word ".repeat(45);
        let mut frames: Vec<LayoutElement> = (1..=4)
            .map(|id| {
                text_frame(
                    id,
                    if id == 1 { story.as_str() } else { "" },
                    0.0,
                    0.0,
                    120.0,
                    80.0,
                )
            })
            .collect();
        for index in 0..3 {
            let next = frames[index + 1].id;
            if let ElementPayload::TextFrame { flow_next, .. } = &mut frames[index].payload {
                *flow_next = Some(next);
            }
            let prev = frames[index].id;
            if let ElementPayload::TextFrame { flow_prev, .. } = &mut frames[index + 1].payload {
                *flow_prev = Some(prev);
            }
        }
        let (mut doc, _) = doc_with_elems(frames);
        let cache = new_story_layout_cache();
        let first_measurer = CountingMeasurer {
            calls: std::cell::Cell::new(0),
        };
        let first_scope = StoryScope::with_cache(&doc, cache.clone(), 1);
        let _ = first_scope
            .layout_chain(0, 1, &first_measurer)
            .expect("initial chain layout");
        if let ElementPayload::TextFrame { text, .. } =
            &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
        {
            text.push('X');
        }
        let incremental_measurer = CountingMeasurer {
            calls: std::cell::Cell::new(0),
        };
        let incremental_scope = StoryScope::with_cache(&doc, cache, 2);
        let incremental = incremental_scope
            .layout_chain(0, 1, &incremental_measurer)
            .expect("incremental chain layout");
        let full_scope = StoryScope::new(&doc);
        let full_measurer = CountingMeasurer {
            calls: std::cell::Cell::new(0),
        };
        let full = full_scope
            .layout_chain(0, 1, &full_measurer)
            .expect("full chain layout");
        assert_eq!(incremental.layouts, full.layouts);
        assert!(
            incremental_measurer.calls.get() < full_measurer.calls.get(),
            "incremental suffix layout should measure less than the full chain"
        );
    }

    #[test]
    fn incremental_chain_layout_with_indent_matches_full_layout() {
        let story = "word ".repeat(45);
        let mut frames: Vec<LayoutElement> = (1..=4)
            .map(|id| {
                let mut frame = text_frame(
                    id,
                    if id == 1 { story.as_str() } else { "" },
                    0.0,
                    0.0,
                    120.0,
                    80.0,
                );
                if let ElementPayload::TextFrame {
                    first_line_indent_pt,
                    ..
                } = &mut frame.payload
                {
                    *first_line_indent_pt = 12.0;
                }
                frame
            })
            .collect();
        for index in 0..3 {
            let next = frames[index + 1].id;
            if let ElementPayload::TextFrame { flow_next, .. } = &mut frames[index].payload {
                *flow_next = Some(next);
            }
            let prev = frames[index].id;
            if let ElementPayload::TextFrame { flow_prev, .. } = &mut frames[index + 1].payload {
                *flow_prev = Some(prev);
            }
        }
        let (mut doc, _) = doc_with_elems(frames);
        let cache = new_story_layout_cache();
        let measurer = ApproxRichMeasurer::default();
        let first_scope = StoryScope::with_cache(&doc, cache.clone(), 1);
        let _ = first_scope
            .layout_chain(0, 1, &measurer)
            .expect("initial chain layout");
        if let ElementPayload::TextFrame { text, .. } =
            &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
        {
            text.push('X');
        }
        let incremental_scope = StoryScope::with_cache(&doc, cache, 2);
        let incremental = incremental_scope
            .layout_chain(0, 1, &measurer)
            .expect("incremental chain layout");
        let full = StoryScope::new(&doc)
            .layout_chain(0, 1, &measurer)
            .expect("full chain layout");
        assert_eq!(incremental.layouts, full.layouts);
    }

    #[test]
    fn incremental_chain_layout_reuses_prefix_when_runs_shift_after_edit() {
        struct CountingMeasurer {
            calls: std::cell::Cell<usize>,
        }
        impl RichTextMeasurer for CountingMeasurer {
            fn measure(&self, text: &str, style: &TextStyle) -> f32 {
                self.calls.set(self.calls.get() + 1);
                ApproxRichMeasurer::default().measure(text, style)
            }
        }
        let story = "word ".repeat(45);
        let trimmed_len = story.trim_end().len();
        let last_word_start = story[..trimmed_len].rfind(' ').map(|i| i + 1).unwrap_or(0);
        let mut frames: Vec<LayoutElement> = (1..=4)
            .map(|id| {
                text_frame(
                    id,
                    if id == 1 { story.as_str() } else { "" },
                    0.0,
                    0.0,
                    120.0,
                    80.0,
                )
            })
            .collect();
        for index in 0..3 {
            let next = frames[index + 1].id;
            if let ElementPayload::TextFrame { flow_next, .. } = &mut frames[index].payload {
                *flow_next = Some(next);
            }
            let prev = frames[index].id;
            if let ElementPayload::TextFrame { flow_prev, .. } = &mut frames[index + 1].payload {
                *flow_prev = Some(prev);
            }
        }
        let (mut doc, _) = doc_with_elems(frames);
        doc.character_styles.push(DocumentCharacterStyle {
            id: 5,
            name: "Em".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                ..CharacterStyleOverrides::default()
            },
        });
        if let ElementPayload::TextFrame { runs, .. } =
            &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
        {
            runs.push(TextStyleRun {
                start: last_word_start,
                end: trimmed_len,
                style_id: 5,
            });
        }
        let cache = new_story_layout_cache();
        let measurer = ApproxRichMeasurer::default();
        let first = StoryScope::with_cache(&doc, cache.clone(), 1)
            .layout_chain(0, 1, &measurer)
            .expect("initial layout");
        assert!(!first.styled_runs.is_empty());

        let mut new_text = String::with_capacity(story.len() + 1);
        new_text.push_str(&story[..last_word_start]);
        new_text.push('X');
        new_text.push_str(&story[last_word_start..]);
        if let ElementPayload::TextFrame { text, runs, .. } =
            &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
        {
            crate::model::adjust_text_runs_for_edit(runs, &story, &new_text);
            *text = new_text;
        }

        let incremental_measurer = CountingMeasurer {
            calls: std::cell::Cell::new(0),
        };
        let incremental = StoryScope::with_cache(&doc, cache, 2)
            .layout_chain(0, 1, &incremental_measurer)
            .expect("incremental layout");
        let full_measurer = CountingMeasurer {
            calls: std::cell::Cell::new(0),
        };
        let full = StoryScope::new(&doc)
            .layout_chain(0, 1, &full_measurer)
            .expect("full layout");
        assert_eq!(incremental.layouts, full.layouts);
        assert!(
            incremental_measurer.calls.get() < full_measurer.calls.get(),
            "a run shift after the edited prefix must still reuse the prefix frames"
        );
    }

    #[test]
    fn windowed_chain_layout_synthesizes_tail_and_extends_to_full() {
        let story = "word ".repeat(60);
        let mut frames: Vec<LayoutElement> = (1..=4)
            .map(|id| {
                text_frame(
                    id,
                    if id == 1 { story.as_str() } else { "" },
                    0.0,
                    0.0,
                    120.0,
                    80.0,
                )
            })
            .collect();
        for index in 0..3 {
            let next = frames[index + 1].id;
            if let ElementPayload::TextFrame { flow_next, .. } = &mut frames[index].payload {
                *flow_next = Some(next);
            }
            let prev = frames[index].id;
            if let ElementPayload::TextFrame { flow_prev, .. } = &mut frames[index + 1].payload {
                *flow_prev = Some(prev);
            }
        }
        let (doc, _) = doc_with_elems(frames);
        let cache = new_story_layout_cache();
        let measurer = ApproxRichMeasurer::default();
        let scope = StoryScope::with_cache(&doc, cache, 1);
        let window = scope
            .layout_chain_to(0, 1, 1, &measurer)
            .expect("windowed chain layout");
        let full = StoryScope::new(&doc)
            .layout_chain(0, 1, &measurer)
            .expect("full chain layout");
        assert_eq!(window.real_layouts, 2);
        assert_eq!(window.layouts.len(), 4);
        assert_eq!(window.layouts[..2], full.layouts[..2]);
        assert!(
            !window.layouts[2].lines.is_empty(),
            "deferred frames must carry placeholder paragraph lines for the remaining text"
        );
        let mut tail_cursor = window.layouts[1]
            .lines
            .last()
            .map(|line| line.source_resume)
            .unwrap_or(0);
        for line in &window.layouts[2].lines {
            assert_eq!(line.source_start, tail_cursor);
            tail_cursor = line.source_resume;
        }
        assert_eq!(tail_cursor, window.expanded_text.len());

        let extended = scope
            .layout_chain(0, 1, &measurer)
            .expect("extended full chain layout");
        assert_eq!(extended.real_layouts, 4);
        assert_eq!(extended.layouts, full.layouts);
    }

    #[test]
    fn lazy_ui_layout_paths_compose_only_through_the_requested_frame() {
        let story = "word ".repeat(60);
        let mut frames: Vec<LayoutElement> = (1..=4)
            .map(|id| {
                text_frame(
                    id,
                    if id == 1 { story.as_str() } else { "" },
                    0.0,
                    0.0,
                    120.0,
                    80.0,
                )
            })
            .collect();
        for index in 0..3 {
            let next = frames[index + 1].id;
            if let ElementPayload::TextFrame { flow_next, .. } = &mut frames[index].payload {
                *flow_next = Some(next);
            }
            let prev = frames[index].id;
            if let ElementPayload::TextFrame { flow_prev, .. } = &mut frames[index + 1].payload {
                *flow_prev = Some(prev);
            }
        }
        let (doc, _) = doc_with_elems(frames);
        let measurer = ApproxRichMeasurer::default();

        let frame_cache = new_story_layout_cache();
        let frame_scope = StoryScope::with_cache(&doc, frame_cache, 1);
        let head = frame_scope
            .layout_frame_lazy(0, 1, &measurer)
            .expect("lazy head frame");
        assert!(!head.lines.is_empty());
        let cached_real = frame_scope
            .layout_cache
            .borrow()
            .get(&(0, 1))
            .expect("cached chain")
            .layout
            .real_layouts;
        assert_eq!(cached_real, 1);

        let caret_cache = new_story_layout_cache();
        let caret_scope = StoryScope::with_cache(&doc, caret_cache, 1);
        let (frame_id, start) = caret_scope
            .frame_at_story_offset(0, 1, 1, &measurer)
            .expect("caret frame");
        assert_eq!(frame_id, 1);
        assert_eq!(start, 0);
        let caret_real = caret_scope
            .layout_cache
            .borrow()
            .get(&(0, 1))
            .expect("cached anchor chain")
            .layout
            .real_layouts;
        assert_eq!(
            caret_real, 1,
            "caret resolution in the head frame must not compose downstream frames"
        );
    }

    #[test]
    fn windowed_layout_preserves_unchanged_prefix_beyond_the_requested_window() {
        let story = "word ".repeat(150);
        let mut frames: Vec<LayoutElement> = (1..=4)
            .map(|id| {
                text_frame(
                    id,
                    if id == 1 { story.as_str() } else { "" },
                    0.0,
                    0.0,
                    120.0,
                    80.0,
                )
            })
            .collect();
        for index in 0..3 {
            let next = frames[index + 1].id;
            if let ElementPayload::TextFrame { flow_next, .. } = &mut frames[index].payload {
                *flow_next = Some(next);
            }
            let prev = frames[index].id;
            if let ElementPayload::TextFrame { flow_prev, .. } = &mut frames[index + 1].payload {
                *flow_prev = Some(prev);
            }
        }
        let (mut doc, _) = doc_with_elems(frames);
        let measurer = ApproxRichMeasurer::default();
        let full_before = StoryScope::new(&doc)
            .layout_chain(0, 1, &measurer)
            .expect("initial full layout");
        let last_frame = full_before
            .layouts
            .iter()
            .rposition(|layout| !layout.lines.is_empty())
            .expect("text must fill frames");
        assert!(last_frame >= 2);
        let insert_at = full_before.layouts[last_frame]
            .lines
            .first()
            .expect("last frame line")
            .source_start;

        let cache = new_story_layout_cache();
        let _ = StoryScope::with_cache(&doc, cache.clone(), 1)
            .layout_chain(0, 1, &measurer)
            .expect("cache initial full layout");
        let new_text = format!("{}X{}", &story[..insert_at], &story[insert_at..]);
        if let ElementPayload::TextFrame { text, .. } =
            &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
        {
            *text = new_text;
        }
        let partial = StoryScope::with_cache(&doc, cache.clone(), 2)
            .layout_chain_to(0, 1, 0, &measurer)
            .expect("narrow windowed layout");
        let expected_reused = last_frame - 1;
        assert_eq!(
            partial.real_layouts, expected_reused,
            "unchanged frames before the edit must survive a narrow window request"
        );
        assert_eq!(
            partial.layouts[..expected_reused],
            full_before.layouts[..expected_reused]
        );
        let full_after = StoryScope::new(&doc)
            .layout_chain(0, 1, &measurer)
            .expect("fresh full layout after edit");
        let extended = StoryScope::with_cache(&doc, cache, 2)
            .layout_chain(0, 1, &measurer)
            .expect("extended full layout");
        assert_eq!(extended.real_layouts, 4);
        assert_eq!(extended.layouts, full_after.layouts);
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

    // -----------------------------------------------------------------------
    // Artistic text / auto-size
    // -----------------------------------------------------------------------

    fn set_auto_size(elem: &mut LayoutElement, mode: TextAutoSize) {
        if let ElementPayload::TextFrame { auto_size, .. } = &mut elem.payload {
            *auto_size = mode;
        }
    }

    fn set_artistic(elem: &mut LayoutElement, on: bool) {
        if let ElementPayload::TextFrame { artistic, .. } = &mut elem.payload {
            *artistic = on;
        }
    }

    fn set_text_padding(elem: &mut LayoutElement, padding: [f32; 4]) {
        if let ElementPayload::TextFrame { padding_pt, .. } = &mut elem.payload {
            *padding_pt = padding;
        }
    }

    fn set_first_line_indent(elem: &mut LayoutElement, indent: f32) {
        if let ElementPayload::TextFrame {
            first_line_indent_pt,
            ..
        } = &mut elem.payload
        {
            *first_line_indent_pt = indent;
        }
    }

    fn set_paragraph_spacing(elem: &mut LayoutElement, before: f32, after: f32) {
        if let ElementPayload::TextFrame { style, .. } = &mut elem.payload {
            style.space_before_pt = before;
            style.space_after_pt = after;
        }
    }

    fn frame_in(doc: &PublisherDocument, id: ElementId) -> &LayoutElement {
        doc.pages[0]
            .elements
            .get(&id)
            .unwrap_or_else(|| panic!("missing text frame {id}"))
    }

    fn frame_geometry(doc: &PublisherDocument, id: ElementId) -> (f32, f32, f32, f32) {
        let e = frame_in(doc, id);
        (e.x, e.y, e.width, e.height)
    }

    #[test]
    fn fit_height_autosize_grows_shrinks_and_is_idempotent() {
        let m = click_measurer();
        let mut frame = text_frame(1, "hello world again", 10.0, 20.0, 80.0, 10.0);
        set_text_padding(&mut frame, [2.0, 3.0, 4.0, 5.0]);
        set_auto_size(&mut frame, TextAutoSize::FitHeight);
        frame.rotation_deg = 27.0;
        let (mut doc, _) = doc_with_elems(vec![frame]);
        let elems = doc.pages[0].elements.clone();
        assert!(text_frame_auto_size_active(&elems, 1));
        assert!(!text_frame_artistic_active(&elems, 1));

        // At 80pt wide (72pt content) the text wraps to 3 lines of 17.5pt -> overflow at height 10.
        let before = layout_story_for_frame(&doc, &elems, 0, 1, &m).expect("before layout");
        assert_eq!(before.lines.len(), 3);
        assert!(before.overflow);
        assert_eq!(
            text_frame_natural_size(&doc, &elems, 0, 1, &m),
            Some((80.0, 58.5))
        );

        // Grow: width, position and rotation are untouched.
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 1), (10.0, 20.0, 80.0, 58.5));
        assert_eq!(frame_in(&doc, 1).rotation_deg, 27.0);
        let after =
            layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m).expect("after layout");
        assert_eq!(after.lines.len(), 3);
        assert!(!after.overflow, "all overflow lines must fit after fitting");

        // Shrink back to the same required height when the frame is made taller.
        doc.pages[0].elements.get_mut(&1).unwrap().height = 300.0;
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 1), (10.0, 20.0, 80.0, 58.5));

        // Idempotent: a repeated call changes nothing and reports 0.
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
        assert_eq!(frame_geometry(&doc, 1), (10.0, 20.0, 80.0, 58.5));

        // Empty text: one base line height (14pt * 1.25 = 17.5pt) plus top/bottom padding.
        let mut empty = text_frame(2, "", 0.0, 0.0, 80.0, 1.0);
        set_text_padding(&mut empty, [2.0, 3.0, 4.0, 5.0]);
        set_auto_size(&mut empty, TextAutoSize::FitHeight);
        let (mut doc, _) = doc_with_elems(vec![empty]);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 2), (0.0, 0.0, 80.0, 23.5));
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);

        // Frame-text fit-to-frame (auto-shrink) is independent and still shrinks in rich layout.
        let mut shrink = text_frame(3, "hello world", 0.0, 0.0, 50.0, 20.0);
        if let ElementPayload::TextFrame { style, .. } = &mut shrink.payload {
            style.auto_shrink_to_fit = true;
        }
        let (doc, _) = doc_with_elems(vec![shrink.clone()]);
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 3, &m)
            .expect("auto-shrink layout");
        assert!(
            layout.font_size < 14.0,
            "auto-shrink should reduce the font size"
        );
        assert!(!layout.overflow);

        // With FitHeight the frame is fitted at the requested size, so auto-shrink has nothing to
        // shrink; both flags remain valid together and the result is stable.
        set_auto_size(&mut shrink, TextAutoSize::FitHeight);
        let (mut doc, _) = doc_with_elems(vec![shrink]);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 3, &m)
            .expect("fit-height layout");
        assert!(!layout.overflow);
        assert!((layout.font_size - 14.0).abs() < 0.001);
    }

    #[test]
    fn fit_both_autosize_uses_natural_unwrapped_size_for_artistic_and_frame_text() {
        let m = click_measurer();
        let text = "Wide heading line\nsecond";
        for artistic in [true, false] {
            let mut frame = text_frame(1, text, 7.0, 8.0, 20.0, 10.0);
            set_text_padding(&mut frame, [2.0, 3.0, 4.0, 5.0]);
            set_auto_size(&mut frame, TextAutoSize::FitBoth);
            set_artistic(&mut frame, artistic);
            frame.rotation_deg = 30.0;
            let (mut doc, _) = doc_with_elems(vec![frame]);
            let elems = doc.pages[0].elements.clone();
            assert!(text_frame_auto_size_active(&elems, 1));
            assert_eq!(text_frame_artistic_active(&elems, 1), artistic);
            // Longest line "Wide heading line" = 17 chars * 7pt = 119pt; two 17.5pt lines.
            assert_eq!(
                text_frame_natural_size(&doc, &elems, 0, 1, &m),
                Some((127.0, 41.0))
            );
            assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
            assert_eq!(frame_geometry(&doc, 1), (7.0, 8.0, 127.0, 41.0));
            assert_eq!(frame_in(&doc, 1).rotation_deg, 30.0);
            // FitBoth never wraps: even non-artistic frame text keeps both explicit lines.
            let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m)
                .expect("fitted layout");
            assert_eq!(layout.lines.len(), 2);
            assert!(!layout.overflow);
            assert!((layout.lines[0].width - 119.0).abs() < 0.001);
            assert!((layout.lines[1].width - 42.0).abs() < 0.001);
            // Repeated call is idempotent.
            assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
            assert_eq!(frame_geometry(&doc, 1), (7.0, 8.0, 127.0, 41.0));
        }

        // Empty text uses one base line height for both natural dimensions plus padding.
        let mut empty = text_frame(2, "", 0.0, 0.0, 20.0, 10.0);
        set_text_padding(&mut empty, [2.0, 3.0, 4.0, 5.0]);
        set_auto_size(&mut empty, TextAutoSize::FitBoth);
        let (mut doc, _) = doc_with_elems(vec![empty]);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 2), (0.0, 0.0, 25.5, 23.5));
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
    }

    #[test]
    fn autosize_ignores_linked_continuations_and_dangling_links() {
        let m = click_measurer();
        let mut head = text_frame(1, "linked heading words", 0.0, 0.0, 40.0, 60.0);
        set_auto_size(&mut head, TextAutoSize::FitHeight);
        set_artistic(&mut head, true);
        let mut cont = text_frame(2, "", 50.0, 0.0, 40.0, 20.0);
        set_text_padding(&mut cont, [2.0; 4]);
        set_auto_size(&mut cont, TextAutoSize::FitBoth);
        set_artistic(&mut cont, true);
        link_frames(&mut head, &mut cont);
        let (mut doc, _) = doc_with_elems(vec![head, cont]);
        let elems = doc.pages[0].elements.clone();
        assert!(!text_frame_auto_size_active(&elems, 1));
        assert!(!text_frame_auto_size_active(&elems, 2));
        assert!(!text_frame_artistic_active(&elems, 1));
        assert!(text_frame_natural_size(&doc, &elems, 0, 1, &m).is_none());
        let before = (frame_geometry(&doc, 1), frame_geometry(&doc, 2));
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
        assert_eq!((frame_geometry(&doc, 1), frame_geometry(&doc, 2)), before);
        // Linked stories ignore artistic no-wrap: the head wraps at its 40pt width.
        let layout =
            layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m).expect("linked layout");
        assert!(
            layout.lines.len() > 1,
            "linked artistic head must still wrap (got {:?})",
            layout.lines.iter().map(|l| l.width).collect::<Vec<_>>()
        );
        for line in &layout.lines {
            assert!(
                line.width <= 40.0 + 0.001,
                "linked line must fit the column: {}",
                line.width
            );
        }

        // A dangling flow_next is still a flow link: auto-size is inactive even though the chain
        // degrades to one frame.
        let mut dangling = text_frame(3, "dangling", 0.0, 0.0, 30.0, 10.0);
        set_auto_size(&mut dangling, TextAutoSize::FitBoth);
        set_artistic(&mut dangling, true);
        if let ElementPayload::TextFrame { flow_next, .. } = &mut dangling.payload {
            *flow_next = Some(999);
        }
        let (mut doc, _) = doc_with_elems(vec![dangling]);
        let elems = doc.pages[0].elements.clone();
        assert!(!text_frame_auto_size_active(&elems, 3));
        assert!(!text_frame_artistic_active(&elems, 3));
        assert!(text_frame_natural_size(&doc, &elems, 0, 3, &m).is_none());
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
        assert_eq!(frame_geometry(&doc, 3), (0.0, 0.0, 30.0, 10.0));
    }

    #[test]
    fn autosize_handles_master_page_and_invalid_geometry() {
        let m = click_measurer();
        let mut frame = text_frame(5, "master heading", 0.0, 0.0, 30.0, 10.0);
        set_auto_size(&mut frame, TextAutoSize::FitBoth);
        set_artistic(&mut frame, true);
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
        doc.master_page = DocumentPage::new(1, "Master".to_string());
        doc.master_page.elements.insert(5, frame);
        // Page mode does not touch the master page.
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
        assert_eq!(doc.master_page.elements[&5].width, 30.0);
        // Master mode fits "master heading" (14 chars * 7pt = 98pt) to width 98, height 17.5.
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, true, &m), 1);
        assert!((doc.master_page.elements[&5].width - 98.0).abs() < 0.001);
        assert!((doc.master_page.elements[&5].height - 17.5).abs() < 0.001);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, true, &m), 0);
        // Out-of-range page index is a no-op.
        assert_eq!(autosize_text_frames_on_page(&mut doc, 99, false, &m), 0);

        // Non-finite geometry is repaired to finite values without moving or rotating the frame.
        let mut broken = text_frame(9, "hello", 5.0, 6.0, f32::NAN, f32::NAN);
        set_auto_size(&mut broken, TextAutoSize::FitHeight);
        broken.rotation_deg = 12.0;
        let (mut doc, _) = doc_with_elems(vec![broken]);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        let e = frame_in(&doc, 9);
        assert_eq!((e.x, e.y, e.rotation_deg), (5.0, 6.0, 12.0));
        assert!(e.width.is_finite() && e.width >= 0.0);
        assert!(e.height.is_finite() && e.height > 0.0);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);

        // Natural-size API rejects Fixed, missing and non-text frames.
        let mut fixed = text_frame(10, "fixed", 0.0, 0.0, 50.0, 20.0);
        set_text_padding(&mut fixed, [1.0; 4]);
        let mut shape = text_frame(11, "", 0.0, 0.0, 50.0, 20.0);
        shape.payload = ElementPayload::Shape {
            kind: crate::model::ShapeKind::Ellipse,
            fill: Default::default(),
            stroke: Default::default(),
            shadow: Default::default(),
        };
        let (doc, _) = doc_with_elems(vec![fixed, shape]);
        let elems = &doc.pages[0].elements;
        assert!(text_frame_natural_size(&doc, elems, 0, 10, &m).is_none());
        assert!(text_frame_natural_size(&doc, elems, 0, 11, &m).is_none());
        assert!(text_frame_natural_size(&doc, elems, 0, 999, &m).is_none());
        assert!(!text_frame_auto_size_active(elems, 10));
    }

    // -----------------------------------------------------------------------
    // Text wrap around page obstacles
    // -----------------------------------------------------------------------

    #[test]
    fn page_obstacles_wrap_plain_frames_and_honour_visibility_locks_and_story_membership() {
        let m = click_measurer();
        let text = "word word word word word word word word word word word word word word";
        let frame = text_frame(1, text, 50.0, 50.0, 100.0, 300.0);
        let (baseline_doc, baseline_map) = doc_with_elems(vec![frame.clone()]);
        let baseline =
            layout_story_for_frame(&baseline_doc, &baseline_map, 0, 1, &m).expect("baseline");
        assert!(baseline.lines[0].width > 60.0);
        assert!(!page_has_text_wrap_obstacles(&baseline_doc, &baseline_map));

        // A plain frame (renders_with_rich_path == false) wraps when the page has an obstacle.
        assert!(!renders_with_rich_path(&frame));
        let mut obstacle = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            50.0,
            50.0,
            40.0,
            40.0,
        );
        set_wrap(&mut obstacle, TextWrapMode::Square, TextWrapSide::BothSides);
        let (doc, map) = doc_with_elems(vec![frame.clone(), obstacle.clone()]);
        assert!(page_has_text_wrap_obstacles(&doc, &map));
        let wrapped = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("wrapped");
        let beside: Vec<_> = wrapped.lines.iter().filter(|line| line.y < 40.0).collect();
        assert!(!beside.is_empty());
        for line in &beside {
            for span in &line.spans {
                assert!(
                    span.x >= 40.0 - 0.01,
                    "span entered the obstacle: x={}",
                    span.x
                );
                assert!(span.x + span.width <= 100.0 + 0.01);
            }
        }
        assert_ne!(wrapped.lines[0].width, baseline.lines[0].width);

        let lines_of = |doc: &PublisherDocument, elements: &BTreeMap<ElementId, LayoutElement>| {
            layout_story_for_frame(doc, elements, 0, 1, &m)
                .expect("layout")
                .lines
        };

        // Mode None is not an obstacle.
        let mut none = obstacle.clone();
        none.text_wrap = TextWrapSettings::default();
        let (doc_none, map_none) = doc_with_elems(vec![frame.clone(), none]);
        assert_eq!(lines_of(&doc_none, &map_none), baseline.lines);

        // Hidden and locked obstacles are ignored.
        let mut hidden = obstacle.clone();
        hidden.visible = false;
        let (doc_hidden, map_hidden) = doc_with_elems(vec![frame.clone(), hidden]);
        assert_eq!(lines_of(&doc_hidden, &map_hidden), baseline.lines);
        let mut locked = obstacle.clone();
        locked.locked = true;
        let (doc_locked, map_locked) = doc_with_elems(vec![frame.clone(), locked]);
        assert_eq!(lines_of(&doc_locked, &map_locked), baseline.lines);

        // An obstacle on a hidden layer is ignored; on a visible layer it wraps.
        let mut on_hidden_layer = obstacle.clone();
        on_hidden_layer.layer_id = 9;
        let (mut doc_layer, map_layer) =
            doc_with_elems(vec![frame.clone(), on_hidden_layer.clone()]);
        doc_layer.layers.push(DocumentLayer {
            id: 9,
            name: "Hidden Layer".to_string(),
            visible: false,
            locked: false,
            printable: true,
            color_tag: [0; 4],
        });
        assert_eq!(lines_of(&doc_layer, &map_layer), baseline.lines);
        assert!(!page_has_text_wrap_obstacles(&doc_layer, &map_layer));
        doc_layer.layers.last_mut().unwrap().visible = true;
        assert!(page_has_text_wrap_obstacles(&doc_layer, &map_layer));
        assert_ne!(lines_of(&doc_layer, &map_layer), baseline.lines);

        // The frame's own wrap settings never make it wrap around itself.
        let mut self_wrapped = frame.clone();
        set_wrap(
            &mut self_wrapped,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let (doc_self, map_self) = doc_with_elems(vec![self_wrapped]);
        assert_eq!(lines_of(&doc_self, &map_self), baseline.lines);

        // A frame in the same threaded story is excluded even when it overlaps the head frame.
        let mut head = frame.clone();
        let mut tail = text_frame(2, "", 50.0, 50.0, 100.0, 100.0);
        set_wrap(&mut tail, TextWrapMode::Square, TextWrapSide::BothSides);
        link_frames(&mut head, &mut tail);
        let (doc_story, map_story) = doc_with_elems(vec![head, tail]);
        let head_layout =
            layout_story_for_frame(&doc_story, &map_story, 0, 1, &m).expect("head layout");
        assert_eq!(head_layout.lines, baseline.lines);
    }

    #[test]
    fn text_frames_tables_and_ellipse_shapes_can_obstruct_text() {
        let m = click_measurer();
        let text = "word word word word word word word word word word word word";
        let frame = text_frame(1, text, 50.0, 50.0, 100.0, 300.0);

        // Another text frame and a table both act as rectangular obstacles.
        let mut other_text = text_frame(2, "obstacle", 50.0, 50.0, 40.0, 40.0);
        set_wrap(
            &mut other_text,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut table = table_frame(3, 50.0, 50.0, 40.0, 40.0);
        set_wrap(&mut table, TextWrapMode::Square, TextWrapSide::BothSides);
        for obstacle_elem in [other_text, table] {
            let (doc, map) = doc_with_elems(vec![frame.clone(), obstacle_elem]);
            let layout = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("layout");
            let beside: Vec<_> = layout.lines.iter().filter(|line| line.y < 40.0).collect();
            assert!(!beside.is_empty());
            for line in beside {
                for span in &line.spans {
                    assert!(span.x >= 40.0 - 0.01);
                }
            }
        }

        // Circle/Ellipse with Tight uses the ellipse silhouette in text_story too. At line band
        // y=35..52.5 the obstacle x=0..20, y=40..80 ellipse leaves the right interval at
        // x = 10 + 10*sqrt(1 - (7.5/20)^2) = 19.27, while Square leaves it at x=20.
        let text = "aaa bbb ccc ddd eee fff ggg hhh iii jjj";
        let frame = text_frame(1, text, 0.0, 0.0, 100.0, 300.0);
        let mut ellipse = shape_frame(2, ShapeKind::Ellipse, 0.0, 40.0, 20.0, 40.0);
        ellipse.text_wrap = wrap_settings(TextWrapMode::Tight, TextWrapSide::BothSides);
        let (doc_tight, map_tight) = doc_with_elems(vec![frame.clone(), ellipse.clone()]);
        let tight = layout_story_for_frame(&doc_tight, &map_tight, 0, 1, &m).expect("tight");
        ellipse.text_wrap = wrap_settings(TextWrapMode::Square, TextWrapSide::BothSides);
        let (doc_square, map_square) = doc_with_elems(vec![frame.clone(), ellipse]);
        let square = layout_story_for_frame(&doc_square, &map_square, 0, 1, &m).expect("square");
        let tight_line = tight
            .lines
            .iter()
            .find(|line| (line.y - 35.0).abs() <= 0.01)
            .expect("third line");
        let square_line = square
            .lines
            .iter()
            .find(|line| (line.y - 35.0).abs() <= 0.01)
            .expect("third line");
        assert!((square_line.x - 20.0).abs() <= 0.02, "x={}", square_line.x);
        assert!(
            (tight_line.x - 19.27).abs() <= 0.05,
            "tight x={} square x={}",
            tight_line.x,
            square_line.x
        );
        assert!(tight_line.x < square_line.x);
    }

    #[test]
    fn rotated_obstacles_and_rotated_frames_transform_into_frame_local_space() {
        let m = click_measurer();
        let text = "word word word word word word word word word word word word";
        let frame = text_frame(1, text, 100.0, 100.0, 100.0, 300.0);

        // A 90-degree rotated 10x40 obstacle at page (130, 100) has the rotated AABB
        // x=115..155, y=115..125 (local x=15..55, y=15..25).
        let mut rotated = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            130.0,
            100.0,
            10.0,
            40.0,
        );
        rotated.rotation_deg = 90.0;
        set_wrap(&mut rotated, TextWrapMode::Square, TextWrapSide::BothSides);
        let (doc_rotated, map_rotated) = doc_with_elems(vec![frame.clone(), rotated]);
        let rotated_layout =
            layout_story_for_frame(&doc_rotated, &map_rotated, 0, 1, &m).expect("rotated");

        // Equivalent unrotated obstacle using that AABB in page coordinates.
        let mut equivalent = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            115.0,
            115.0,
            40.0,
            10.0,
        );
        set_wrap(
            &mut equivalent,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let (doc_equiv, map_equiv) = doc_with_elems(vec![frame.clone(), equivalent]);
        let equivalent_layout =
            layout_story_for_frame(&doc_equiv, &map_equiv, 0, 1, &m).expect("equivalent");
        assert_eq!(rotated_layout.lines, equivalent_layout.lines);

        // The unrotated 10x40 AABB would be local x=30..40, y=0..40 and produces a different wrap.
        let mut unrotated_aabb = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            130.0,
            100.0,
            10.0,
            40.0,
        );
        set_wrap(
            &mut unrotated_aabb,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let (doc_unrotated, map_unrotated) = doc_with_elems(vec![frame.clone(), unrotated_aabb]);
        let unrotated_layout =
            layout_story_for_frame(&doc_unrotated, &map_unrotated, 0, 1, &m).expect("unrotated");
        assert_ne!(rotated_layout.lines, unrotated_layout.lines);

        // A 90-degree rotated frame inverse-rotates the obstacle into its local coordinates.
        // Frame (0,0,100,100) rotated 90 has centre (50,50); the page rectangle x=50..70, y=0..10
        // maps to local x=0..10, y=30..50.
        let mut rotated_frame = text_frame(1, text, 0.0, 0.0, 100.0, 100.0);
        rotated_frame.rotation_deg = 90.0;
        let mut page_obstacle = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            50.0,
            0.0,
            20.0,
            10.0,
        );
        set_wrap(
            &mut page_obstacle,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let (doc_rf, map_rf) = doc_with_elems(vec![rotated_frame, page_obstacle]);
        let rotated_frame_layout =
            layout_story_for_frame(&doc_rf, &map_rf, 0, 1, &m).expect("rotated frame");

        let plain_frame = text_frame(1, text, 0.0, 0.0, 100.0, 100.0);
        let mut local_obstacle = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            0.0,
            30.0,
            10.0,
            20.0,
        );
        set_wrap(
            &mut local_obstacle,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let (doc_pf, map_pf) = doc_with_elems(vec![plain_frame, local_obstacle]);
        let plain_frame_layout =
            layout_story_for_frame(&doc_pf, &map_pf, 0, 1, &m).expect("plain frame");
        assert_eq!(rotated_frame_layout.lines, plain_frame_layout.lines);
    }

    #[test]
    fn obstacles_on_other_pages_and_the_master_are_scoped_by_the_layout_map() {
        let m = click_measurer();
        let text = "word word word word word word word word word word word word";
        let frame = text_frame(1, text, 50.0, 50.0, 100.0, 300.0);
        let (mut doc, map) = doc_with_elems(vec![frame.clone()]);
        let baseline = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("baseline");

        // An obstacle on page 2 does not affect page 1.
        let mut page2_obstacle = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            50.0,
            50.0,
            40.0,
            40.0,
        );
        set_wrap(
            &mut page2_obstacle,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1].elements.insert(2, page2_obstacle.clone());
        let page1 = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m).expect("page1");
        assert_eq!(page1.lines, baseline.lines);
        assert!(!page_has_text_wrap_obstacles(&doc, &doc.pages[0].elements));

        // A master-page obstacle wraps master frames laid out for the master map but not page
        // frames laid out for the page map.
        let mut master_frame = text_frame(10, text, 50.0, 50.0, 100.0, 300.0);
        master_frame.layer_id = 0;
        let mut master_obstacle = shape_frame(
            11,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            50.0,
            50.0,
            40.0,
            40.0,
        );
        master_obstacle.layer_id = 0;
        set_wrap(
            &mut master_obstacle,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        doc.master_page.elements.insert(10, master_frame);
        doc.master_page.elements.insert(11, master_obstacle);
        let master_layout = layout_story_for_frame(&doc, &doc.master_page.elements, 0, 10, &m)
            .expect("master layout");
        let master_beside: Vec<_> = master_layout
            .lines
            .iter()
            .filter(|line| line.y < 40.0)
            .collect();
        assert!(!master_beside.is_empty());
        for line in master_beside {
            for span in &line.spans {
                assert!(span.x >= 40.0 - 0.01);
            }
        }
        let page1_again =
            layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m).expect("page1 again");
        assert_eq!(page1_again.lines, baseline.lines);
    }

    #[test]
    fn fit_height_autosize_accounts_for_wrap_obstacles_and_fit_both_stays_natural() {
        let m = click_measurer();
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau";
        let mut frame = text_frame(1, text, 50.0, 50.0, 100.0, 20.0);
        set_auto_size(&mut frame, TextAutoSize::FitHeight);

        let (doc_free, map_free) = doc_with_elems(vec![frame.clone()]);
        let free_size =
            text_frame_natural_size(&doc_free, &map_free, 0, 1, &m).expect("free natural size");

        let mut obstacle = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            50.0,
            50.0,
            40.0,
            400.0,
        );
        set_wrap(&mut obstacle, TextWrapMode::Square, TextWrapSide::BothSides);
        let (mut doc, map) = doc_with_elems(vec![frame.clone(), obstacle]);
        let wrapped_size =
            text_frame_natural_size(&doc, &map, 0, 1, &m).expect("wrapped natural size");
        assert_eq!(
            wrapped_size.0, free_size.0,
            "FitHeight keeps the frame width"
        );
        assert!(
            wrapped_size.1 > free_size.1,
            "wrapped text needs more height: free={} wrapped={}",
            free_size.1,
            wrapped_size.1
        );
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_in(&doc, 1).height, wrapped_size.1);
        let after =
            layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m).expect("after autosize");
        assert!(!after.overflow);
        assert!(!after.lines.is_empty());
        for line in after.lines.iter().filter(|line| line.y < 400.0) {
            for span in &line.spans {
                assert!(span.x >= 40.0 - 0.01);
            }
        }
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);

        // FitBoth measures natural unwrapped text and therefore ignores wrap obstacles.
        let mut fit_both = text_frame(1, text, 50.0, 50.0, 100.0, 20.0);
        set_auto_size(&mut fit_both, TextAutoSize::FitBoth);
        let (doc_both_free, map_both_free) = doc_with_elems(vec![fit_both.clone()]);
        let free_both = text_frame_natural_size(&doc_both_free, &map_both_free, 0, 1, &m)
            .expect("free fit-both size");
        let mut obstacle = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            50.0,
            50.0,
            40.0,
            400.0,
        );
        set_wrap(&mut obstacle, TextWrapMode::Square, TextWrapSide::BothSides);
        let (doc_both, map_both) = doc_with_elems(vec![fit_both, obstacle]);
        let wrapped_both =
            text_frame_natural_size(&doc_both, &map_both, 0, 1, &m).expect("wrapped fit-both size");
        assert_eq!(wrapped_both, free_both);
    }

    // -----------------------------------------------------------------------
    // First-line / hanging indentation
    // -----------------------------------------------------------------------

    #[test]
    fn tracking_routes_plain_frames_through_rich_path() {
        let mut frame = text_frame(1, "tracked", 0.0, 0.0, 100.0, 80.0);
        assert!(!renders_with_rich_path(&frame));
        {
            let ElementPayload::TextFrame { style, .. } = &mut frame.payload else {
                panic!("expected text frame");
            };
            style.tracking_pt = 1.5_f32;
        }
        assert!(renders_with_rich_path(&frame));
        {
            let ElementPayload::TextFrame { style, .. } = &mut frame.payload else {
                panic!("expected text frame");
            };
            style.tracking_pt = 0.0_f32;
        }
        assert!(!renders_with_rich_path(&frame));
        {
            let ElementPayload::TextFrame { style, .. } = &mut frame.payload else {
                panic!("expected text frame");
            };
            style.baseline_shift_pt = 2.0_f32;
        }
        assert!(renders_with_rich_path(&frame));
        {
            let ElementPayload::TextFrame { style, .. } = &mut frame.payload else {
                panic!("expected text frame");
            };
            style.baseline_shift_pt = 0.0_f32;
            style.word_spacing_pt = 1.0_f32;
        }
        assert!(renders_with_rich_path(&frame));
        {
            let ElementPayload::TextFrame { style, .. } = &mut frame.payload else {
                panic!("expected text frame");
            };
            style.word_spacing_pt = 0.0_f32;
            style.kerning_enabled = false;
        }
        assert!(renders_with_rich_path(&frame));
    }

    #[test]
    fn first_line_indent_routes_plain_frames_through_rich_path_and_layout() {
        let m = click_measurer();
        let mut frame = text_frame(1, "hello world\nsecond line", 0.0, 0.0, 100.0, 80.0);
        assert!(!renders_with_rich_path(&frame));
        set_first_line_indent(&mut frame, 12.0);
        assert!(renders_with_rich_path(&frame));
        set_first_line_indent(&mut frame, -12.0);
        assert!(renders_with_rich_path(&frame));
        set_first_line_indent(&mut frame, 0.0);
        assert!(!renders_with_rich_path(&frame));

        // 14pt @ 0.5em = 7pt/char. With a 30pt indent the first-line width is 70pt, so the 77pt
        // explicit lines wrap; each paragraph's first line starts at 30 and its continuation at 0.
        set_first_line_indent(&mut frame, 30.0);
        let (doc, map) = doc_with_elems(vec![frame]);
        let layout = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("indented layout");
        let line_texts: Vec<String> = layout
            .lines
            .iter()
            .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
            .collect();
        assert_eq!(line_texts, vec!["hello", "world", "second", "line"]);
        for (index, line) in layout.lines.iter().enumerate() {
            let expected_x = if index % 2 == 0 { 30.0 } else { 0.0 };
            assert!(
                (line.x - expected_x).abs() < 0.001,
                "line {index} x={}",
                line.x
            );
        }
        assert!(!layout.overflow);
    }

    #[test]
    fn fit_height_autosize_accounts_for_first_line_indent_and_is_idempotent() {
        let m = click_measurer();
        let text = "alpha beta gamma delta epsilon";
        let mut plain = text_frame(1, text, 0.0, 0.0, 120.0, 10.0);
        set_text_padding(&mut plain, [2.0, 3.0, 4.0, 5.0]);
        set_auto_size(&mut plain, TextAutoSize::FitHeight);
        let (doc_plain, map_plain) = doc_with_elems(vec![plain.clone()]);
        let plain_size =
            text_frame_natural_size(&doc_plain, &map_plain, 0, 1, &m).expect("plain natural size");
        assert_eq!(plain_size, (120.0, 41.0));

        let mut indented = plain.clone();
        set_first_line_indent(&mut indented, 30.0);
        assert!(renders_with_rich_path(&indented));
        let (mut doc, map) = doc_with_elems(vec![indented]);
        let indented_size =
            text_frame_natural_size(&doc, &map, 0, 1, &m).expect("indented natural size");
        assert_eq!(indented_size.0, 120.0, "FitHeight keeps the frame width");
        assert_eq!(indented_size.1, 58.5);
        assert!(
            indented_size.1 > plain_size.1,
            "the first-line indent must force more wrapping"
        );
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 1), (0.0, 0.0, 120.0, 58.5));
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m)
            .expect("after fit-height");
        assert!(!layout.overflow);
        assert_eq!(layout.lines.len(), 3);
        // Content-left = left padding 5; the paragraph's first line starts 30pt further right.
        assert!((layout.lines[0].x - 35.0).abs() < 0.001);
        for line in &layout.lines[1..] {
            assert!((line.x - 5.0).abs() < 0.001);
        }
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);

        // A hanging indent widens the first line, so it can reduce the fitted height. Width 120
        // with left padding 20 has a 97pt content width: without indent "alpha beta gamma" (112pt)
        // does not fit (3 lines, 58.5pt high); hanging 20pt into the padding gives a 117pt first
        // line, fitting it and reducing the height to 2 lines + 6pt padding = 41pt.
        let mut hanging = plain.clone();
        set_text_padding(&mut hanging, [2.0, 3.0, 4.0, 20.0]);
        set_first_line_indent(&mut hanging, -20.0);
        let (mut doc, map) = doc_with_elems(vec![hanging]);
        let hanging_size =
            text_frame_natural_size(&doc, &map, 0, 1, &m).expect("hanging natural size");
        assert_eq!(hanging_size, (120.0, 41.0));
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 1), (0.0, 0.0, 120.0, 41.0));
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m)
            .expect("after hanging fit-height");
        assert!(!layout.overflow);
        assert_eq!(layout.lines.len(), 2);
        assert!(layout.lines[0].x.abs() < 0.001);
        assert!((layout.lines[1].x - 20.0).abs() < 0.001);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
    }

    #[test]
    fn fit_both_autosize_accounts_for_positive_and_negative_first_line_indent() {
        let m = click_measurer();

        // Positive indent: "hello world" and "second line" are both 77pt wide and both are
        // paragraph first lines, starting 5 (padding) + 30 (indent) = 35pt from the frame left.
        // Natural content width = 35 + 77 - 5 = 107; frame width = 107 + 5 + 3 = 115.
        let mut positive = text_frame(1, "hello world\nsecond line", 7.0, 8.0, 20.0, 10.0);
        set_text_padding(&mut positive, [2.0, 3.0, 4.0, 5.0]);
        set_auto_size(&mut positive, TextAutoSize::FitBoth);
        set_first_line_indent(&mut positive, 30.0);
        let (mut doc, _) = doc_with_elems(vec![positive]);
        let elems = doc.pages[0].elements.clone();
        assert_eq!(
            text_frame_natural_size(&doc, &elems, 0, 1, &m),
            Some((115.0, 41.0))
        );
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 1), (7.0, 8.0, 115.0, 41.0));
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m)
            .expect("fitted positive indent");
        assert_eq!(layout.lines.len(), 2);
        assert!(!layout.overflow);
        let frame_width = frame_in(&doc, 1).width;
        for line in &layout.lines {
            assert!((line.x - 35.0).abs() < 0.001, "line x={}", line.x);
            assert!((line.width - 77.0).abs() < 0.001);
            for span in &line.spans {
                assert!(
                    span.x + span.width <= frame_width - 3.0 + 0.001,
                    "span clips the right padding: span right={} frame width={frame_width}",
                    span.x + span.width
                );
            }
        }
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);

        // Negative hanging indent: the first line starts 10pt left of the 20pt content-left (its
        // right edge is unchanged at 10 + 77 = 87), so the natural content width shrinks from 77
        // to 67 and frame width from 102 to 92. Nothing clips at either frame edge after fitting.
        let mut negative = text_frame(1, "hello world", 0.0, 0.0, 20.0, 10.0);
        set_text_padding(&mut negative, [2.0, 5.0, 4.0, 20.0]);
        set_auto_size(&mut negative, TextAutoSize::FitBoth);
        set_first_line_indent(&mut negative, -10.0);
        let (mut doc, _) = doc_with_elems(vec![negative]);
        let elems = doc.pages[0].elements.clone();
        assert_eq!(
            text_frame_natural_size(&doc, &elems, 0, 1, &m),
            Some((92.0, 23.5))
        );
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 1), (0.0, 0.0, 92.0, 23.5));
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m)
            .expect("fitted negative indent");
        assert_eq!(layout.lines.len(), 1);
        assert!(!layout.overflow);
        let line = &layout.lines[0];
        assert!((line.x - 10.0).abs() < 0.001, "hanging line x={}", line.x);
        assert!((line.width - 77.0).abs() < 0.001);
        let frame_width = frame_in(&doc, 1).width;
        assert!(line.spans.iter().all(|span| span.x >= -0.001));
        assert!(line
            .spans
            .iter()
            .all(|span| span.x + span.width <= frame_width - 5.0 + 0.001));
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);

        // Multi-column negative indent: later columns cannot hang left, so the natural width must
        // not shrink below the widest unwrapped line or a first line placed in column 1 would wrap
        // and overflow the fitted height. Width = 77 * 2 columns + left 20 + right 5 = 179.
        let mut multicol = text_frame(
            1,
            "hello world\nsecond line\nthird line\nfourth line",
            0.0,
            0.0,
            20.0,
            10.0,
        );
        set_text_padding(&mut multicol, [2.0, 5.0, 4.0, 20.0]);
        if let ElementPayload::TextFrame {
            columns,
            column_gutter_pt,
            ..
        } = &mut multicol.payload
        {
            *columns = 2;
            *column_gutter_pt = 0.0;
        }
        set_auto_size(&mut multicol, TextAutoSize::FitBoth);
        set_first_line_indent(&mut multicol, -10.0);
        let (mut doc, _) = doc_with_elems(vec![multicol]);
        let elems = doc.pages[0].elements.clone();
        let (natural_width, natural_height) =
            text_frame_natural_size(&doc, &elems, 0, 1, &m).expect("multi-column natural size");
        assert_eq!(natural_width, 179.0);
        assert!(
            (natural_height - 41.0).abs() < 0.01,
            "two 17.5pt lines per column plus 6pt padding, got {natural_height}"
        );
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        let fitted = frame_in(&doc, 1);
        assert_eq!(fitted.width, 179.0);
        assert!((fitted.height - 41.0).abs() < 0.01);
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m)
            .expect("fitted multi-column negative indent");
        assert_eq!(layout.lines.len(), 4);
        assert!(!layout.overflow);
        assert!(layout.lines.iter().any(|line| line.column == 1));
        let frame_width = frame_in(&doc, 1).width;
        for line in &layout.lines {
            for span in &line.spans {
                assert!(
                    span.x + span.width <= frame_width - 5.0 + 0.001,
                    "span clips the right padding"
                );
            }
        }
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);
    }

    #[test]
    fn story_offset_at_point_uses_first_line_indent_geometry() {
        let m = click_measurer();
        let mut frame = text_frame(1, "hello world", 0.0, 0.0, 200.0, 60.0);
        set_text_padding(&mut frame, [0.0, 0.0, 0.0, 20.0]);
        set_first_line_indent(&mut frame, 20.0);
        let (doc, map) = doc_with_elems(vec![frame]);
        // Content-left = padding 20; the first line starts at 20 + 20 = 40. At 7pt/char, x=61 is
        // three characters into "hello".
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 61.0, 5.0, &m),
            Some(3)
        );
        // A click left of the shifted line still resolves to the line's first caret boundary.
        assert_eq!(
            story_offset_at_point(&doc, &map, 0, 1, 0.0, 5.0, &m),
            Some(0)
        );
    }

    #[test]
    fn first_line_indent_applies_to_master_page_stories() {
        let m = click_measurer();
        let mut frame = text_frame(5, "hello world", 0.0, 0.0, 100.0, 60.0);
        set_first_line_indent(&mut frame, 30.0);
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
        doc.master_page = DocumentPage::new(1, "Master".to_string());
        doc.master_page.elements.insert(5, frame);
        let layout = layout_story_for_frame(&doc, &doc.master_page.elements, 0, 5, &m)
            .expect("master layout");
        assert_eq!(layout.lines.len(), 2);
        assert!((layout.lines[0].x - 30.0).abs() < 0.001);
        assert!(layout.lines[1].x.abs() < 0.001);
    }

    // -----------------------------------------------------------------------
    // Cross-page story threading
    // -----------------------------------------------------------------------

    fn multipage_doc(pages: usize) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = (0..pages)
            .map(|idx| DocumentPage::new((idx + 1) as u64, format!("Page {}", idx + 1)))
            .collect();
        doc
    }

    fn visible_story_text(layout: &StoryFrameLayout) -> String {
        layout
            .lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn cross_page_chain_layout_and_caret_mapping_resolve_across_pages() {
        let story = "one two three four five six seven eight nine ten eleven twelve";
        let mut head = text_frame(1, story, 0.0, 0.0, 60.0, 40.0);
        let mut cont = text_frame(2, "", 0.0, 0.0, 60.0, 40.0);
        link_frames(&mut head, &mut cont);
        let mut doc = multipage_doc(2);
        doc.pages[0].elements.insert(1, head);
        doc.pages[1].elements.insert(2, cont);
        doc.next_element_id = 3;
        assert!(doc.validate_for_save().is_ok());

        let m = ApproxRichMeasurer::default();
        let scope = StoryScope::new(&doc);
        assert_eq!(scope.chain(2), (1, vec![1, 2]));
        assert_eq!(story_chain_in_document(&doc, 1), (1, vec![1, 2]));

        // Page 1 frame gets the head portion; page 2 continuation gets the remainder. Overflow is
        // reported only on the last frame of the chain.
        let head_layout = scope
            .layout_frame(0, 1, &m)
            .expect("cross-page head layout");
        let cont_layout = scope
            .layout_frame(1, 2, &m)
            .expect("cross-page continuation layout");
        assert!(head_layout.has_more);
        assert!(!head_layout.overflow, "intermediate frame never oversets");
        assert!(cont_layout.is_continuation);
        assert_eq!(cont_layout.chain_len, 2);
        assert!(!cont_layout.lines.is_empty());
        assert_ne!(
            visible_story_text(&head_layout),
            visible_story_text(&cont_layout),
            "each page draws only its own portion of the story"
        );

        // Caret end belongs to the last frame (page 2); a click in the page-2 continuation maps to
        // a raw story offset after the head's portion.
        let (end_frame, end_start) = scope
            .frame_at_story_offset(0, 1, story.len(), &m)
            .expect("end-of-story caret");
        assert_eq!(end_frame, 2);
        assert!(end_start > 0);
        let click_raw = scope
            .story_offset_at_point(0, 2, 0.0, 5.0, &m)
            .expect("click mapping on continuation");
        assert!(click_raw > 0);

        // Only the last frame of the cross-page chain reports overflow.
        let mut tight = multipage_doc(2);
        let mut tight_head = text_frame(1, story, 0.0, 0.0, 60.0, 40.0);
        let mut tight_cont = text_frame(2, "", 0.0, 0.0, 60.0, 10.0);
        link_frames(&mut tight_head, &mut tight_cont);
        tight.pages[0].elements.insert(1, tight_head);
        tight.pages[1].elements.insert(2, tight_cont);
        tight.next_element_id = 3;
        let tight_scope = StoryScope::new(&tight);
        let tight_head_layout = tight_scope.layout_frame(0, 1, &m).expect("tight head");
        let tight_cont_layout = tight_scope
            .layout_frame(1, 2, &m)
            .expect("tight continuation");
        assert!(tight_head_layout.has_more);
        assert!(
            !tight_head_layout.overflow,
            "an intermediate cross-page frame must not report overset"
        );
        assert!(tight_cont_layout.is_continuation);
        assert!(
            tight_cont_layout.overflow,
            "the page-2 last frame reports the overflow"
        );
        assert!(tight_cont_layout.has_more);
    }

    #[test]
    fn cross_page_layout_uses_each_frames_own_page_obstacles_only() {
        let m = click_measurer();
        let text = "word word word word word word word word word word word word word word";

        // Baseline story across two pages, no obstacles.
        let mut head = text_frame(1, text, 50.0, 50.0, 100.0, 60.0);
        let mut cont = text_frame(2, "", 50.0, 50.0, 100.0, 300.0);
        link_frames(&mut head, &mut cont);
        let mut baseline_doc = multipage_doc(2);
        baseline_doc.pages[0].elements.insert(1, head);
        baseline_doc.pages[1].elements.insert(2, cont);
        baseline_doc.next_element_id = 3;
        let baseline_scope = StoryScope::new(&baseline_doc);
        let baseline_head = baseline_scope
            .layout_frame(0, 1, &m)
            .expect("baseline head");
        let baseline_cont = baseline_scope
            .layout_frame(1, 2, &m)
            .expect("baseline continuation");
        assert!(!baseline_cont.lines.is_empty());

        // An obstacle on page 2 wraps the continuation there but must not affect the page-1 head.
        let mut doc = baseline_doc.clone();
        let mut obstacle = shape_frame(
            3,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            50.0,
            50.0,
            40.0,
            40.0,
        );
        set_wrap(&mut obstacle, TextWrapMode::Square, TextWrapSide::BothSides);
        doc.pages[1].elements.insert(3, obstacle);
        let scope = StoryScope::new(&doc);
        let head_layout = scope
            .layout_frame(0, 1, &m)
            .expect("head with page-2 obstacle");
        let cont_layout = scope
            .layout_frame(1, 2, &m)
            .expect("continuation with page-2 obstacle");
        assert_eq!(
            head_layout.lines, baseline_head.lines,
            "an obstacle on another page must not wrap the head"
        );
        assert_ne!(
            cont_layout.lines, baseline_cont.lines,
            "the continuation's own page obstacle must wrap it"
        );
        let beside: Vec<_> = cont_layout
            .lines
            .iter()
            .filter(|line| line.y < 40.0)
            .collect();
        assert!(!beside.is_empty());
        for line in beside {
            for span in &line.spans {
                assert!(
                    span.x >= 40.0 - 0.01,
                    "continuation span entered its own page's obstacle: x={}",
                    span.x
                );
            }
        }

        // An obstacle on page 1 (outside the head frame) must not be imported into the page-2
        // continuation's local coordinate space.
        let mut head = text_frame(1, text, 10.0, 10.0, 100.0, 60.0);
        let mut cont = text_frame(2, "", 300.0, 300.0, 100.0, 300.0);
        link_frames(&mut head, &mut cont);
        let mut clean_doc = multipage_doc(2);
        clean_doc.pages[0].elements.insert(1, head.clone());
        clean_doc.pages[1].elements.insert(2, cont.clone());
        clean_doc.next_element_id = 3;
        let clean_scope = StoryScope::new(&clean_doc);
        let clean_head = clean_scope.layout_frame(0, 1, &m).expect("clean head");
        let clean_cont = clean_scope
            .layout_frame(1, 2, &m)
            .expect("clean continuation");
        assert!(!clean_cont.lines.is_empty());

        let mut page1_obstacle_doc = multipage_doc(2);
        page1_obstacle_doc.pages[0].elements.insert(1, head);
        page1_obstacle_doc.pages[1].elements.insert(2, cont);
        page1_obstacle_doc.next_element_id = 3;
        let mut page1_obstacle = shape_frame(
            3,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            300.0,
            300.0,
            40.0,
            40.0,
        );
        set_wrap(
            &mut page1_obstacle,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        page1_obstacle_doc.pages[0]
            .elements
            .insert(3, page1_obstacle);
        let page1_scope = StoryScope::new(&page1_obstacle_doc);
        let page1_head = page1_scope.layout_frame(0, 1, &m).expect("page-1 head");
        let page1_cont = page1_scope
            .layout_frame(1, 2, &m)
            .expect("page-1 continuation");
        assert_eq!(
            page1_head.lines, clean_head.lines,
            "the obstacle is outside this head frame"
        );
        assert_eq!(
            page1_cont.lines, clean_cont.lines,
            "a page-1 obstacle must not wrap the page-2 continuation"
        );
    }

    #[test]
    fn cross_page_story_tokens_expand_with_the_head_page_for_every_frame() {
        let m = click_measurer();
        let mut doc = multipage_doc(2);
        doc.page_numbering.format = crate::model::PageNumberFormat::Decimal;
        doc.page_numbering.show_on_first_page = true;
        let story =
            "one two three four five six seven eight nine ten eleven twelve {#page} thirteen";
        let mut head = text_frame(1, story, 0.0, 0.0, 60.0, 40.0);
        let mut cont = text_frame(2, "", 0.0, 0.0, 60.0, 300.0);
        link_frames(&mut head, &mut cont);
        doc.pages[0].elements.insert(1, head);
        doc.pages[1].elements.insert(2, cont);
        doc.next_element_id = 3;

        let head_page_token = doc.format_text_for_page("{#page}", 0);
        let second_page_token = doc.format_text_for_page("{#page}", 1);
        assert_ne!(head_page_token, second_page_token);
        let scope = StoryScope::new(&doc);
        let head_layout = scope.layout_frame(0, 1, &m).expect("head layout");
        let cont_layout = scope.layout_frame(1, 2, &m).expect("continuation layout");
        let cont_text = visible_story_text(&cont_layout);
        assert!(
            cont_layout
                .lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| span.text == head_page_token),
            "the continuation must show the head page's token expansion: {cont_text:?}"
        );
        assert!(
            !cont_layout
                .lines
                .iter()
                .flat_map(|line| line.spans.iter())
                .any(|span| span.text == second_page_token),
            "the continuation must not re-expand tokens with its own page: {cont_text:?}"
        );
        // The head frame never receives the token text here, but both frames share the same
        // expansion (the same head text / line breaks).
        assert!(!head_layout.empty_story);
    }

    #[test]
    fn continue_story_command_creates_page_links_frames_and_copies_style() {
        let mut doc = multipage_doc(1);
        let body_style_id = doc.upsert_text_style("Body", &TextStyle::default());
        let mut head = text_frame(1, "Story body", 12.0, 34.0, 150.0, 80.0);
        if let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            hyphenate,
            columns,
            padding_pt,
            vertical_align,
            ..
        } = &mut head.payload
        {
            style.font_size = 18.0;
            style.bold = true;
            *paragraph_style_id = Some(body_style_id);
            *hyphenate = true;
            *columns = 2;
            *padding_pt = [3.0, 4.0, 5.0, 6.0];
            *vertical_align = VerticalAlign::Center;
        }
        let head_style = match &head.payload {
            ElementPayload::TextFrame { style, .. } => style.clone(),
            _ => unreachable!(),
        };
        doc.pages[0].elements.insert(1, head);
        doc.next_element_id = 2;

        // First continuation: no page 2 exists yet -> a new page is appended.
        let first = continue_story_on_next_page(&mut doc, 1).expect("first continuation");
        assert!(first.created_page);
        assert_eq!(first.new_page_index, 1);
        assert_eq!(doc.pages.len(), 2);
        assert_eq!(first.head_id, 1);
        assert_eq!(first.previous_last_id, 1);
        let new_frame = doc.pages[1]
            .elements
            .get(&first.new_frame_id)
            .expect("new continuation frame");
        assert_eq!(
            (new_frame.x, new_frame.y, new_frame.width, new_frame.height),
            (12.0, 34.0, 150.0, 80.0)
        );
        match &new_frame.payload {
            ElementPayload::TextFrame {
                text,
                runs,
                style,
                paragraph_style_id,
                hyphenate,
                flow_prev,
                flow_next,
                columns,
                padding_pt,
                vertical_align,
                artistic,
                auto_size,
                is_overset,
                ..
            } => {
                assert!(text.is_empty());
                assert!(runs.is_empty());
                assert_eq!(style, &head_style);
                assert_eq!(*paragraph_style_id, Some(body_style_id));
                assert!(*hyphenate);
                assert_eq!(*flow_prev, Some(1));
                assert_eq!(*flow_next, None);
                assert_eq!(*columns, 2);
                assert_eq!(*padding_pt, [3.0, 4.0, 5.0, 6.0]);
                assert_eq!(*vertical_align, VerticalAlign::Center);
                assert!(!*artistic);
                assert_eq!(*auto_size, TextAutoSize::Fixed);
                assert!(!*is_overset);
            }
            _ => panic!("expected text frame"),
        }
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame {
                text, flow_next, ..
            } => {
                assert_eq!(*text, "Story body");
                assert_eq!(*flow_next, Some(first.new_frame_id));
            }
            _ => panic!("expected text frame"),
        }
        assert_eq!(
            story_chain_in_document(&doc, 1),
            (1, vec![1, first.new_frame_id])
        );
        assert!(doc.validate_for_save().is_ok());

        // Asking from the head again appends after the current last frame (page 2), creating page 3.
        let second = continue_story_on_next_page(&mut doc, 1).expect("second continuation");
        assert!(second.created_page);
        assert_eq!(second.new_page_index, 2);
        assert_eq!(doc.pages.len(), 3);
        assert_eq!(second.previous_last_id, first.new_frame_id);
        assert_eq!(
            story_chain_in_document(&doc, 1),
            (1, vec![1, first.new_frame_id, second.new_frame_id])
        );
        assert!(doc.validate_for_save().is_ok());

        // A continuation placed on a later page uses that existing next page instead of adding one.
        let mut existing = multipage_doc(2);
        existing.pages[0].elements.insert(
            1,
            text_frame(1, "Existing next page", 0.0, 0.0, 100.0, 40.0),
        );
        existing.next_element_id = 2;
        let outcome = continue_story_on_next_page(&mut existing, 1).expect("existing next page");
        assert!(!outcome.created_page);
        assert_eq!(outcome.new_page_index, 1);
        assert_eq!(existing.pages.len(), 2);
        assert!(existing.pages[1]
            .elements
            .contains_key(&outcome.new_frame_id));
        assert!(existing.validate_for_save().is_ok());

        // Master-page frames are rejected.
        let mut master_doc = multipage_doc(1);
        master_doc
            .master_page
            .elements
            .insert(1, text_frame(1, "Master", 0.0, 0.0, 100.0, 40.0));
        master_doc.next_element_id = 2;
        let before = serde_json::to_value(&master_doc).unwrap();
        let err = continue_story_on_next_page(&mut master_doc, 1).unwrap_err();
        assert!(err.contains("master"), "unexpected error: {err}");
        assert_eq!(before, serde_json::to_value(&master_doc).unwrap());

        // A dangling tail link makes the story invalid; nothing is mutated.
        let mut broken = multipage_doc(1);
        let mut broken_head = text_frame(1, "Broken story", 0.0, 0.0, 100.0, 40.0);
        if let ElementPayload::TextFrame { flow_next, .. } = &mut broken_head.payload {
            *flow_next = Some(99);
        }
        broken.pages[0].elements.insert(1, broken_head);
        broken.next_element_id = 2;
        let before = serde_json::to_value(&broken).unwrap();
        let err = continue_story_on_next_page(&mut broken, 1).unwrap_err();
        assert!(err.contains("dangling"), "unexpected error: {err}");
        assert_eq!(before, serde_json::to_value(&broken).unwrap());
    }

    #[test]
    fn cross_page_unlink_and_delete_preserve_story_text_and_links() {
        // Unlink clears links on every page of the chain but leaves the head text intact.
        let mut doc = multipage_doc(3);
        let mut head = text_frame(1, "Shared story", 0.0, 0.0, 100.0, 40.0);
        let mut cont1 = text_frame(2, "", 0.0, 0.0, 100.0, 40.0);
        let mut cont2 = text_frame(3, "", 0.0, 0.0, 100.0, 40.0);
        link_frames(&mut head, &mut cont1);
        link_frames(&mut cont1, &mut cont2);
        doc.pages[0].elements.insert(1, head);
        doc.pages[1].elements.insert(2, cont1);
        doc.pages[2].elements.insert(3, cont2);
        doc.next_element_id = 4;
        let cleared = clear_flow_links(&mut doc, &[1, 2, 3]);
        assert_eq!(cleared, 3);
        let scope = StoryScope::new(&doc);
        for id in [1u64, 2, 3] {
            match &scope.element(id).unwrap().payload {
                ElementPayload::TextFrame {
                    flow_prev,
                    flow_next,
                    ..
                } => {
                    assert_eq!(*flow_prev, None);
                    assert_eq!(*flow_next, None);
                }
                _ => panic!("expected text frame"),
            }
        }
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame { text, .. } => assert_eq!(text, "Shared story"),
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());

        // Delete a middle continuation on page 2: page 1 reconnects directly to page 3.
        let mut doc = multipage_doc(3);
        doc.character_styles.push(DocumentCharacterStyle {
            id: 5,
            name: "Em".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                ..CharacterStyleOverrides::default()
            },
        });
        let mut head = text_frame(1, "Shared story", 0.0, 0.0, 100.0, 40.0);
        if let ElementPayload::TextFrame { style, runs, .. } = &mut head.payload {
            style.font_size = 18.0;
            runs.push(TextStyleRun {
                start: 0,
                end: 6,
                style_id: 5,
            });
        }
        let mut cont1 = text_frame(2, "", 0.0, 0.0, 100.0, 40.0);
        let mut cont2 = text_frame(3, "", 0.0, 0.0, 100.0, 40.0);
        link_frames(&mut head, &mut cont1);
        link_frames(&mut cont1, &mut cont2);
        doc.pages[0].elements.insert(1, head);
        doc.pages[1].elements.insert(2, cont1);
        doc.pages[2].elements.insert(3, cont2);
        doc.next_element_id = 4;

        assert_eq!(remove_elements_preserving_story(&mut doc, &[2]), 1);
        assert!(doc.pages[1].elements.is_empty());
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame { flow_next, .. } => assert_eq!(*flow_next, Some(3)),
            _ => panic!("expected text frame"),
        }
        match &doc.pages[2].elements[&3].payload {
            ElementPayload::TextFrame { flow_prev, .. } => assert_eq!(*flow_prev, Some(1)),
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());

        // Delete the head: page 3's continuation is promoted to head and receives the story text,
        // runs and base style.
        assert_eq!(remove_elements_preserving_story(&mut doc, &[1]), 1);
        assert!(doc.pages[0].elements.is_empty());
        match &doc.pages[2].elements[&3].payload {
            ElementPayload::TextFrame {
                text,
                runs,
                style,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(text, "Shared story");
                assert_eq!(runs.len(), 1);
                assert_eq!(runs[0].style_id, 5);
                assert_eq!(style.font_size, 18.0);
                assert_eq!(*flow_prev, None);
                assert_eq!(*flow_next, None);
            }
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());

        // Deleting a tail clears the previous frame's next link and preserves all text.
        let mut doc = multipage_doc(2);
        let mut head = text_frame(1, "Keep me", 0.0, 0.0, 100.0, 40.0);
        let mut cont = text_frame(2, "", 0.0, 0.0, 100.0, 40.0);
        link_frames(&mut head, &mut cont);
        doc.pages[0].elements.insert(1, head);
        doc.pages[1].elements.insert(2, cont);
        doc.next_element_id = 3;
        assert_eq!(remove_elements_preserving_story(&mut doc, &[2]), 1);
        assert!(doc.pages[1].elements.is_empty());
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame {
                text, flow_next, ..
            } => {
                assert_eq!(text, "Keep me");
                assert_eq!(*flow_next, None);
            }
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn document_scope_matches_same_page_local_layout() {
        // Regression guard: for a same-page story the document scope must produce the same lines
        // as the historical page-local map API.
        let m = click_measurer();
        let mut a = text_frame(
            1,
            "one two three four five six seven eight nine ten",
            0.0,
            0.0,
            80.0,
            24.0,
        );
        let mut b = text_frame(2, "", 0.0, 0.0, 80.0, 24.0);
        link_frames(&mut a, &mut b);
        let (doc, _map) = doc_with_elems(vec![a, b]);
        let scope = StoryScope::new(&doc);
        for (id, frame_index) in [(1u64, 0usize), (2, 1)] {
            let local = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, id, &m)
                .expect("local same-page layout");
            let global = scope
                .layout_frame(0, id, &m)
                .expect("document-scope layout");
            assert_eq!(global.frame_index, frame_index);
            assert_eq!(global.lines, local.lines, "frame {id} lines");
            assert_eq!(global.overflow, local.overflow, "frame {id} overflow");
            assert_eq!(global.has_more, local.has_more, "frame {id} has_more");
            assert_eq!(global.font_size, local.font_size, "frame {id} font size");
            assert_eq!(global.chain_len, local.chain_len);
            assert_eq!(global.head_id, local.head_id);
        }
    }

    // -----------------------------------------------------------------------
    // Paragraph spacing (phase 4)
    // -----------------------------------------------------------------------

    #[test]
    fn paragraph_spacing_routes_plain_frames_through_rich_path_and_layout() {
        let m = click_measurer();
        let mut frame = text_frame(1, "aa\nbb\ncc", 0.0, 0.0, 120.0, 100.0);
        assert!(!renders_with_rich_path(&frame));
        set_paragraph_spacing(&mut frame, 5.0, 10.0);
        assert!(renders_with_rich_path(&frame));
        let (doc, map) = doc_with_elems(vec![frame.clone()]);
        let layout = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("spaced layout");
        assert_eq!(layout.lines.len(), 3);
        // 14pt @ 1.25 line height = 17.5pt lines; 10pt after + 5pt before = a 15pt gap.
        for (line, expected_y) in layout.lines.iter().zip([0.0, 32.5, 65.0]) {
            assert!(
                (line.y - expected_y).abs() < 0.001_f32,
                "line y {} != {}",
                line.y,
                expected_y
            );
            assert!((line.height - 17.5_f32).abs() < 0.001_f32);
        }
        assert!(!layout.overflow && !layout.has_more);
        // The head base style is what every frame of the story uses.
        assert_eq!(layout.base_style.space_before_pt, 5.0);
        assert_eq!(layout.base_style.space_after_pt, 10.0);

        // Resetting spacing to zero returns the frame to the legacy path (no behavior change).
        set_paragraph_spacing(&mut frame, 0.0, 0.0);
        assert!(!renders_with_rich_path(&frame));
    }

    #[test]
    fn paragraph_spacing_is_kept_at_the_true_boundary_in_a_threaded_story() {
        let m = click_measurer();
        // 7pt/char in a 70pt column: "aaaa bbbb" fits; "cccc" wraps and is the paragraph's last
        // line. Frame 1 holds the first line, so "cccc" continues at the top of frame 2 (no gap at
        // the frame boundary) and the second paragraph's "dddd" follows it with the 15pt gap.
        let mut head = text_frame(1, "aaaa bbbb cccc\ndddd", 0.0, 0.0, 70.0, 17.5);
        let mut cont = text_frame(2, "", 0.0, 0.0, 70.0, 52.5);
        set_paragraph_spacing(&mut head, 5.0, 10.0);
        link_frames(&mut head, &mut cont);
        let (doc, map) = doc_with_elems(vec![head, cont]);
        let first = layout_story_for_frame(&doc, &map, 0, 1, &m).expect("head layout");
        let second = layout_story_for_frame(&doc, &map, 0, 2, &m).expect("continuation layout");
        let line_text = |layout: &StoryFrameLayout| -> Vec<String> {
            layout
                .lines
                .iter()
                .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
                .collect()
        };
        assert_eq!(line_text(&first), vec!["aaaa bbbb"]);
        assert_eq!(line_text(&second), vec!["cccc", "dddd"]);
        assert!(
            (second.lines[0].y - 0.0_f32).abs() < 0.001,
            "no gap at the frame boundary"
        );
        assert!(
            (second.lines[1].y - 32.5_f32).abs() < 0.001,
            "gap at the paragraph boundary"
        );
        assert!(first.has_more && !first.overflow);
        assert!(!second.has_more && !second.overflow);
    }

    #[test]
    fn fit_height_autosize_accounts_for_paragraph_spacing() {
        let m = click_measurer();
        let mut plain = text_frame(1, "aa\nbb", 0.0, 0.0, 120.0, 10.0);
        set_auto_size(&mut plain, TextAutoSize::FitHeight);
        let (doc_plain, map_plain) = doc_with_elems(vec![plain.clone()]);
        assert_eq!(
            text_frame_natural_size(&doc_plain, &map_plain, 0, 1, &m),
            Some((120.0, 35.0))
        );

        let mut spaced = plain.clone();
        set_paragraph_spacing(&mut spaced, 5.0, 10.0);
        let (mut doc, map) = doc_with_elems(vec![spaced]);
        assert_eq!(
            text_frame_natural_size(&doc, &map, 0, 1, &m),
            Some((120.0, 50.0)),
            "two 17.5pt lines plus the 15pt gap"
        );
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 1);
        assert_eq!(frame_geometry(&doc, 1), (0.0, 0.0, 120.0, 50.0));
        let layout = layout_story_for_frame(&doc, &doc.pages[0].elements, 0, 1, &m)
            .expect("after fit-height");
        assert!(!layout.overflow);
        assert!((layout.lines[1].y - 32.5_f32).abs() < 0.001);
        assert_eq!(autosize_text_frames_on_page(&mut doc, 0, false, &m), 0);

        // Multi-column FitHeight: four 17.5pt lines with a 17.5pt gap need 52.5pt per column pair
        // instead of the 35pt they need without spacing.
        let mut columns = text_frame(1, "aa\nbb\ncc\ndd", 0.0, 0.0, 120.0, 10.0);
        set_auto_size(&mut columns, TextAutoSize::FitHeight);
        if let ElementPayload::TextFrame {
            columns: column_count,
            column_gutter_pt,
            ..
        } = &mut columns.payload
        {
            *column_count = 2;
            *column_gutter_pt = 0.0;
        }
        let (doc_columns, map_columns) = doc_with_elems(vec![columns.clone()]);
        let plain_size = text_frame_natural_size(&doc_columns, &map_columns, 0, 1, &m)
            .expect("multi-column plain size");
        assert_eq!(plain_size.0, 120.0);
        assert!(
            (plain_size.1 - 35.0_f32).abs() < 0.002,
            "multi-column FitHeight without spacing: {plain_size:?}"
        );
        set_paragraph_spacing(&mut columns, 0.0, 17.5);
        let (doc_columns, map_columns) = doc_with_elems(vec![columns]);
        let spaced_size = text_frame_natural_size(&doc_columns, &map_columns, 0, 1, &m)
            .expect("multi-column spaced size");
        assert_eq!(spaced_size.0, 120.0);
        assert!(
            (spaced_size.1 - 52.5_f32).abs() < 0.001,
            "multi-column FitHeight must include paragraph spacing: {spaced_size:?}"
        );
    }

    #[test]
    fn flow_spec_for_frame_matches_the_layout_frame_inputs() {
        let m = click_measurer();
        let mut frame = text_frame(1, "alpha beta gamma delta", 0.0, 0.0, 90.0, 80.0);
        if let ElementPayload::TextFrame {
            style,
            hyphenate,
            first_line_indent_pt,
            padding_pt,
            columns,
            column_gutter_pt,
            ..
        } = &mut frame.payload
        {
            style.font_size = 12.0;
            style.auto_shrink_to_fit = true;
            *hyphenate = true;
            *first_line_indent_pt = 8.0;
            *padding_pt = [3.0, 4.0, 5.0, 6.0];
            *columns = 2;
            *column_gutter_pt = 7.0;
        }
        let mut obstacle = shape_frame(
            2,
            ShapeKind::Rectangle { corner_radius: 0.0 },
            20.0,
            10.0,
            30.0,
            20.0,
        );
        set_wrap(&mut obstacle, TextWrapMode::Square, TextWrapSide::BothSides);
        let (doc, _map) = doc_with_elems(vec![frame.clone(), obstacle]);
        let scope = StoryScope::new(&doc);
        let spec = scope.flow_spec_for_frame(1).expect("text frame spec");
        assert_eq!(spec.width, 90.0);
        assert_eq!(spec.height, 80.0);
        assert_eq!(spec.padding_pt, [3.0, 4.0, 5.0, 6.0]);
        assert_eq!(spec.columns, 2);
        assert_eq!(spec.column_gutter_pt, 7.0);
        assert_eq!(spec.vertical_align, VerticalAlign::Top);
        assert!(spec.auto_shrink);
        assert!(spec.hyphenate);
        assert!(!spec.no_wrap);
        assert_eq!(spec.first_line_indent_pt, 8.0);
        assert_eq!(spec.wrap_obstacles.len(), 1);

        // Feeding the captured spec back into the rich engine with the committed expanded story
        // inputs reproduces exactly the lines layout_frame returns, so the WYSIWYG editor and the
        // canvas/PDF are using the same frame options.
        let ElementPayload::TextFrame {
            text, runs, style, ..
        } = &frame.payload
        else {
            unreachable!("test frame is a text frame")
        };
        let expanded = expand_story(&doc, 0, text, runs, style);
        let expected = rich_text::layout_rich_frames(
            &expanded.text,
            style,
            &expanded.styled,
            std::slice::from_ref(&spec),
            &m,
        );
        let via_scope = scope.layout_frame(0, 1, &m).expect("frame layout");
        assert_eq!(via_scope.lines, expected[0].lines);
        assert!(scope.flow_spec_for_frame(2).is_none());
        assert!(scope.flow_spec_for_frame(999).is_none());

        // Linked stories ignore auto-shrink even when the head frame requests it.
        let mut head = text_frame(3, "linked text", 0.0, 0.0, 80.0, 40.0);
        let mut tail = text_frame(4, "", 0.0, 50.0, 80.0, 40.0);
        if let ElementPayload::TextFrame {
            style, flow_next, ..
        } = &mut head.payload
        {
            style.auto_shrink_to_fit = true;
            *flow_next = Some(4);
        }
        if let ElementPayload::TextFrame { flow_prev, .. } = &mut tail.payload {
            *flow_prev = Some(3);
        }
        let (linked_doc, _) = doc_with_elems(vec![head, tail]);
        let linked_scope = StoryScope::new(&linked_doc);
        assert!(
            !linked_scope
                .flow_spec_for_frame(3)
                .expect("head spec")
                .auto_shrink
        );
    }

    #[test]
    fn auto_size_dimensions_for_styled_matches_text_frame_natural_size() {
        let m = click_measurer();
        let mut frames = Vec::new();
        let cases: Vec<(
            ElementId,
            TextAutoSize,
            bool,
            HorizontalAlign,
            f32,
            f32,
            &str,
        )> = vec![
            (
                1,
                TextAutoSize::FitHeight,
                false,
                HorizontalAlign::Left,
                0.0,
                0.0,
                "FitHeight wraps this text at the frame width and fits its height",
            ),
            (
                2,
                TextAutoSize::FitHeight,
                true,
                HorizontalAlign::Center,
                8.0,
                0.0,
                "artistic fit height\nkeeps both lines",
            ),
            (
                3,
                TextAutoSize::FitBoth,
                false,
                HorizontalAlign::Center,
                0.0,
                0.0,
                "short\nlonger line",
            ),
            (
                4,
                TextAutoSize::FitBoth,
                true,
                HorizontalAlign::Justified,
                4.0,
                6.0,
                "artistic fit both\nis unaffected by justification",
            ),
            (
                5,
                TextAutoSize::FitBoth,
                false,
                HorizontalAlign::Left,
                0.0,
                0.0,
                "",
            ),
        ];
        for (id, mode, artistic, align, indent, spacing, text) in cases {
            let mut frame = text_frame(id, text, 0.0, 0.0, 90.0, 30.0);
            set_auto_size(&mut frame, mode);
            set_artistic(&mut frame, artistic);
            if let ElementPayload::TextFrame {
                style,
                first_line_indent_pt,
                padding_pt,
                ..
            } = &mut frame.payload
            {
                style.align = align;
                style.space_before_pt = spacing;
                style.space_after_pt = spacing;
                *first_line_indent_pt = indent;
                *padding_pt = [3.0, 4.0, 5.0, 6.0];
            }
            frames.push(frame);
        }
        let (doc, map) = doc_with_elems(frames.clone());
        for frame in &frames {
            let ElementPayload::TextFrame {
                text,
                runs,
                style,
                auto_size,
                artistic,
                columns,
                column_gutter_pt,
                padding_pt,
                first_line_indent_pt,
                hyphenate,
                ..
            } = &frame.payload
            else {
                unreachable!("test frame is a text frame")
            };
            let expanded = expand_story(&doc, 0, text, runs, style);
            let frame_spec = FlowFrameSpec {
                width: frame.width,
                height: frame.height,
                padding_pt: *padding_pt,
                columns: *columns,
                column_gutter_pt: *column_gutter_pt,
                vertical_align: VerticalAlign::Top,
                auto_shrink: false,
                hyphenate: *hyphenate,
                no_wrap: *artistic,
                wrap_obstacles: Vec::new(),
                first_line_indent_pt: *first_line_indent_pt,
            };
            let via_doc = text_frame_natural_size(&doc, &map, 0, frame.id, &m)
                .expect("committed natural size");
            let via_styled = auto_size_dimensions_for_styled(
                &expanded.text,
                style,
                &expanded.styled,
                &frame_spec,
                *auto_size,
                &m,
            )
            .expect("live natural size");
            assert_eq!(via_doc, via_styled, "frame {}", frame.id);
            assert!(via_doc.0 > 0.0 && via_doc.1 > 0.0, "frame {}", frame.id);
        }
        // Fixed frames have no auto-size dimensions.
        let fixed_spec = FlowFrameSpec {
            width: 90.0,
            height: 30.0,
            ..FlowFrameSpec::default()
        };
        assert!(auto_size_dimensions_for_styled(
            "text",
            &TextStyle::default(),
            &[],
            &fixed_spec,
            TextAutoSize::Fixed,
            &m
        )
        .is_none());
    }
}
