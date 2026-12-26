//! Style-aware rich text layout engine for canvas, PDF/raster export and preflight.
//!
//! This module is deliberately free of egui/GDI: callers supply a [`RichTextMeasurer`] that
//! measures one span of text in one [`TextStyle`]. Given a story, base style, styled byte ranges
//! and one or more frame specs, [`layout_rich_frames`] wraps the story into styled lines, flows
//! them through columns and linked frames, applies alignment/justification/vertical alignment,
//! and optionally auto-shrinks or hyphenates. It is a pure function of its inputs, so canvas,
//! exporters and preflight can share exactly the same geometry.
//!
//! # Geometry contract
//!
//! * `RichSpan::x` is **absolute within the frame** (frame left edge = 0), including frame
//!   padding, column offset, horizontal alignment and justification. `width` is the span's
//!   advance width. Renderers draw a span at `frame_origin + (span.x, line.y) * zoom`; no further
//!   alignment math is needed. Whitespace runs are emitted as their own spans so justification can
//!   widen them; word spans and whitespace spans concatenate to the line's visible text.
//! * `RichLine::x` is the aligned content left edge (equal to the first span's `x`, or the
//!   alignment anchor for an empty line). `RichLine::y` is the top of the line box. Both include
//!   frame padding, column offset, horizontal alignment/justification and vertical alignment.
//!   `RichLine::width` is the sum of its span widths (for a stretched justified line this is the
//!   column width); `RichLine::height` is the line box height.
//! * Frames are measured in points. Padding is `[top, right, bottom, left]`. Column width follows
//!   the same formula as [`crate::text_layout`]: `(content_width - gutter * (columns - 1)) /
//!   columns`. Columns are clamped to `1..=6`.
//! * Lines are emitted in reading order (column 0 top-to-bottom, then column 1, ...). Overflow
//!   lines of a single-frame layout continue below the frame in the last column.
//!
//! # Style resolution
//!
//! `runs` are half-open byte ranges over the story. Ranges are clipped to UTF-8 character
//! boundaries (start and end both snap down to a character boundary); ranges outside the story are
//! clamped; empty/invalid ranges are ignored. If ranges overlap, **the later range in slice order
//! wins**. Uncovered text uses the base style.
//!
//! A run may carry a full [`TextStyle`], but only its character-level fields override the base
//! style: `font_family`, `font_size`, `color`, `bold`, `italic`, `underline`, `strikethrough`
//! (the seven character attributes). Paragraph-level fields are always copied from the base style
//! into every emitted span: `align`, `line_height_factor`, `outline_width`, `outline_color`,
//! `shadow`, `auto_shrink_to_fit`, `space_before_pt`, `space_after_pt`. This matches
//! [`crate::model::resolve_character_style`], which callers use to resolve named character styles.
//!
//! `RichSpan::style` is the full effective style (base + character overrides) with the final
//! rendered `font_size` already applied (auto-shrink scales base and run font sizes by the same
//! factor). Invalid font sizes (`NaN`, infinite or non-positive) fall back to the base size;
//! invalid line-height factors fall back to `1.0`. Base/runs are otherwise carried verbatim.
//!
//! # Wrapping and hyphenation
//!
//! * Text is measured per **span segment**: a maximal run of one style inside a word run or a
//!   whitespace run. A word spanning styled ranges is the sum of its segments' widths; a line's
//!   natural width is the sum of its span widths. The same segmentation is used for wrapping and
//!   for the emitted spans, so a renderer that draws spans independently matches the layout.
//! * Break opportunities are whitespace runs. Trailing whitespace at a wrap boundary is dropped.
//!   Leading whitespace on a paragraph's first line is kept only when it fits together with the
//!   first word; otherwise it is dropped and the word is wrapped from a fresh line (it is treated
//!   as wrap-boundary whitespace). A paragraph with no visible characters (empty or
//!   whitespace/soft-hyphen only) yields exactly one empty line. `\r\n` is treated as one newline;
//!   a lone `\r` is ordinary whitespace. Text is split on explicit newlines; a trailing newline
//!   produces a final empty paragraph, like `str::split('\n')` and `text_layout`.
//! * A word that does not fit an empty line is hyphenated when possible, otherwise broken by
//!   characters. Explicit soft hyphens (`U+00AD`) are honoured as break opportunities whether or
//!   not dictionary hyphenation is enabled; they are removed from output when not used as a break.
//!   If a word contains soft hyphens they take priority over the dictionary (a used soft hyphen is
//!   rendered as `-`). Dictionary hyphenation (embedded English US Knuth–Liang) is enabled per
//!   frame, applies only to all-alphabetic words of at least 5 characters, never breaks inside the
//!   first/last 2 characters, and is greedy: the longest prefix whose prefix plus `-` fits is
//!   chosen. Hyphenation only happens when the word cannot fit an empty line, including on the
//!   last line of a paragraph. A break always consumes at least one visible character/chunk, so
//!   there are no zero-width loops. The inserted `-` inherits the style of the last visible
//!   character of the prefix.
//! * Character breaking never splits a UTF-8 code point. A single glyph wider than the column is
//!   placed alone on its line.
//! * `line_height_factor` comes from the base style and `line_height` is
//!   `(line_height_factor * max_font_size_on_line).max(0.01)`, where the maximum considers the
//!   base font size and every span style on the line (including whitespace spans). A run's own
//!   `line_height_factor` is ignored. Auto-shrink scales all font sizes by the same factor.
//! * `FlowFrameSpec::no_wrap` (artistic text) disables automatic wrapping: only explicit newlines
//!   break lines, no hyphenation or character breaking occurs, and a line may be wider than the
//!   frame's content width (the frame's vertical overflow rules still apply). With `no_wrap`, a
//!   paragraph is always emitted as exactly one line, and leading/trailing whitespace follows the
//!   same rules as a single unwrapped paragraph (trailing whitespace is still dropped).
//!
//! # First-line / hanging indentation
//!
//! `FlowFrameSpec::first_line_indent_pt` is a **signed** offset applied to the first wrapped line
//! of every explicit paragraph (including empty paragraphs). The normal content-left of a column is
//! `left padding + column offset`; continuation lines and the default (indent `0.0`) start there.
//! A positive indent moves the paragraph's first-line interval right by the indent, keeping the
//! right edge at the column's right edge; the indent is clamped so the first-line interval keeps
//! at least `MIN_FIRST_LINE_WIDTH_PT` (or the whole column when the column is narrower than that).
//! A negative indent is a hanging indent: the first-line interval extends left by `-indent`,
//! clamped to the frame's left edge (`0`) in column 0 (so it may use the frame's left padding but
//! never leaves the frame) and to that column's own left edge in later columns (so it never
//! enters the gutter or overlaps a previous column). Alignment and justification happen inside the
//! first line's shifted interval; wrapping/hyphenation/character-breaking and wrap obstacles use
//! the first line's interval exactly like any other line, and obstacle intervals are subtracted
//! from the shifted interval. If a paragraph's first line lands in a later linked frame or column,
//! that line receives the indent of the frame it is laid out in; a continuation line never does.
//! Layouts with every frame's indent sanitizing to `0.0` take the historical, bit-identical path.
//!
//! # Paragraph spacing
//!
//! Every paragraph in a story currently shares the story's base [`TextStyle`], so the vertical gap
//! at each paragraph transition is one value: `space_after_pt` of the preceding paragraph plus
//! `space_before_pt` of the next paragraph (see [`paragraph_spacing_gap_pt`], which clamps both
//! fields to `0..=MAX_TEXT_PARAGRAPH_SPACE_PT` and treats non-finite values as `0`). The gap is
//! **not** a line: it adds no spans, no source offsets and no entry to `lines`. It is represented
//! purely as extra vertical distance between line bands: the next paragraph's first line gets a
//! larger `RichLine::y`, while its `height` remains the glyph line-box height. A click inside the
//! gap therefore uses the normal nearest-line-band rule (vertically nearest line; ties prefer the
//! later line in reading order), and selection/caret mapping is unchanged because source offsets
//! and the line sequence are unchanged. Tests that inspect line boxes should use `line.y` (and the
//! gap is the difference between consecutive bands) rather than expecting a separate gap span.
//!
//! Exact placement rules:
//!
//! * `gap = prev.space_after_pt + next.space_before_pt` is inserted **only** at a real paragraph
//!   transition (the previous wrapped line's `is_last_in_paragraph` is true). A paragraph split
//!   across a frame or column boundary continues with no gap at that frame/column boundary.
//! * There is no gap before the story's first paragraph and none after its last paragraph. Empty
//!   paragraphs are paragraphs like any other: they emit one empty line (height = base line
//!   height) and participate in transitions on both sides.
//! * The gap counts toward the current column's used height and capacity: `used + gap + height`
//!   must fit for the next paragraph's first line to stay in that column. It is included in
//!   overflow/unplaced-line decisions, auto-shrink fit checks and single-frame overflow stacking
//!   below the frame. It also counts toward vertical alignment because it is part of the column's
//!   used height.
//! * When the next paragraph's first line cannot fit with the gap, it moves to the next column (or
//!   the next linked frame, or the last column's overflow area on a single frame). The gap is
//!   **dropped at the top of a new column/frame** (spacing before a column's first line is
//!   suppressed); it is kept for overflow lines that continue the last column below the frame.
//!   Consequently paragraph spacing may force a break earlier than without it, and the line that
//!   starts the new column/frame begins at `y = padding top` (plus vertical alignment). This is the
//!   documented top-of-column suppression rule; it applies regardless of whether the line is a
//!   real paragraph start or a split-paragraph continuation.
//! * With zero spacing every placement path takes the historical arithmetic unchanged, so existing
//!   layouts are bit-identical. Wrapped lines are not re-shaped by spacing: break opportunities,
//!   hyphenation, first-line indents and wrap-obstacle intervals are decided by horizontal
//!   geometry, and only the vertical position/fit of each line band changes.
//!
//! # Columns, alignment and overflow
//!
//! * Lines are assigned greedily to columns top-to-bottom, left-to-right. A line is placed in the
//!   current column when the sum of the heights already placed there plus its own height fits the
//!   content height; otherwise it starts the next column (when it fits an empty column). For
//!   uniform line heights this is exactly `floor(content_height / line_height)` lines per column;
//!   for mixed font sizes it respects each line's actual height so boxes never overlap.
//! * `base.align` controls horizontal alignment of each line. `Center` and `Right` align the
//!   natural line width inside its column (an over-wide line is allowed to spill symmetrically /
//!   to the left, matching the historical canvas alignment). `Justified` distributes the extra
//!   space of non-last-in-paragraph lines evenly across inter-word whitespace spans (leading
//!   whitespace is not stretched); last-in-paragraph lines, lines without a gap and lines that
//!   already fill the column are left-aligned. Intermediate lines of a paragraph that continues
//!   in the next frame remain stretchable.
//! * `FlowFrameSpec::vertical_align` is applied per frame and per column: each column's used
//!   height (sum of the emitted line heights) is shifted by `Top`, `Center` (`free / 2`) or
//!   `Bottom` (`free`), where `free = max(0, content_height - used_height)`. A column that
//!   contains overflow lines has `used_height > content_height`, so its shift is zero and overflow
//!   lines stay below the frame. Vertical alignment always comes from the frame spec (the base
//!   `TextStyle` has no vertical-align field).
//! * A single frame lays out the **whole** story: all wrapped lines are emitted, and lines that
//!   do not fit continue in the last column below the content box (mirroring `text_layout`). A
//!   line taller than the content height cannot fit any column; it starts overflow in the last
//!   column. `overflow` is true when any line did not fit (including a line that is taller than
//!   the content height) and `has_more` equals `overflow`.
//! * With `frames.len() >= 2` (linked text), the story is laid out sequentially. Each frame wraps
//!   only the remaining story (so frames with different widths/heights/columns reflow it), emits
//!   only the lines that fit its columns, and reports `overflow = false`, `has_more = true` when
//!   text remains. The last frame sets `overflow = true` when text remains. If a frame fits zero
//!   lines it consumes nothing and the next frame retries the same text. If even the last frame
//!   fits zero lines, the first wrapped line is emitted at the top of column 0 as an overset
//!   marker and `overflow = true` (so callers can show/hit-test overset text and preflight can
//!   report it). `has_more` is true whenever text remains after the frame, including the last
//!   frame (where `has_more == overflow`). Auto-shrink is ignored for linked stories (base size is
//!   used for every frame); auto-shrink applies only when there is exactly one frame.
//! * The last frame's `overflow` is also true when a wrapped line cannot fit (remaining text) or
//!   when the global line cap is reached. At most [`MAX_RICH_TOTAL_LINES`] lines are emitted per
//!   call; once the cap is exhausted remaining frames emit no lines and the last frame reports
//!   `overflow = true`/`has_more = true` (a safety guard against pathological input).
//!
//! # Auto-shrink
//!
//! For a single frame with `auto_shrink`, the engine binary-searches the largest base font size in
//! `[min(5 pt, requested base size), requested base size]` whose full single-frame layout neither
//! overflows nor is truncated; the same scale is applied to every run's font size and to line
//! heights. `RichFrameLayout::font_size` is the fitted base size (and every base-styled span
//! carries it). If even 5 pt overflows, the layout is produced at 5 pt with `overflow = true`.
//! Empty text is never shrunk. Auto-shrink metadata/alignment follows the chosen size.
//!
//! # Source offsets
//!
//! `source_start`/`source_end`/`source_resume` are byte offsets into the **original** story
//! (before hyphenation, soft-hyphen removal or whitespace dropping):
//!
//! * `source_start` is the first visible byte included on the line (a leading soft hyphen is
//!   skipped; leading whitespace kept on a paragraph's first line is included).
//! * `source_end` is one past the last visible byte included on the line. Inserted hyphens are
//!   not part of the source range; trailing soft hyphens at a break and trailing whitespace are
//!   excluded. Soft hyphens *inside* a line remain inside `[source_start, source_end)` even though
//!   they are not rendered.
//! * `source_resume` is the raw byte offset at which the next line/frame continues: after a
//!   newline for a paragraph's last line (including `\r\n`), the first byte of the next word after a
//!   wrap boundary (skipping dropped whitespace), the break position for dictionary hyphenation,
//!   the byte after the soft hyphen for a soft-hyphen break, or the next chunk for a character
//!   break. For the last line of the story it is `text.len()`.
//! * Empty paragraph lines (no visible characters) report `source_start == source_end` at the
//!   paragraph's newline position; for a trailing empty paragraph after the final newline that is
//!   `text.len()`. `source_resume` is one past the newline (or `text.len()` at the end).
//! * A trailing empty paragraph after a final newline has a zero-length source range and a
//!   `source_resume` equal to `text.len()`, which is also the value it had before being laid out.
//!   The engine therefore tracks trailing empty paragraphs internally when flowing across frames,
//!   so a frame boundary immediately before one still produces it in the next frame. Callers that
//!   manually resume from `source_resume` should be aware of this one ambiguity.
//!
//! `source_end` and `source_resume` can differ (dropped whitespace, newline, inserted hyphen,
//! soft-hyphen break). `source_start <= source_end <= source_resume` always holds; equality holds
//! for a line ending inside a dictionary-hyphenated or character-broken word (or the very end of
//! the story). For an empty line, `source_start == source_end` and the resume is after the newline.

use crate::model::{
    HorizontalAlign, TextStyle, TextWrapMode, TextWrapSettings, TextWrapSide, VerticalAlign,
    MAX_TEXT_FIRST_LINE_INDENT_PT, MAX_TEXT_PARAGRAPH_SPACE_PT,
};
use hyphenation::{Hyphenator, Language, Load, Standard};
use std::borrow::Cow;
use std::collections::BinaryHeap;
use std::sync::OnceLock;

/// Lowest base font size (pt) that auto-shrink may choose.
pub const MIN_AUTO_SHRINK_FONT_PT: f32 = 5.0;
/// Column count accepted by the layout engine (matches the document model / UI limit).
pub const MAX_RICH_COLUMNS: usize = 6;
/// Hard cap on the number of lines emitted by one [`layout_rich_frames`] call.
pub const MAX_RICH_TOTAL_LINES: usize = 20_000;
/// Largest magnitude accepted for [`FlowFrameSpec::first_line_indent_pt`] (points). Non-finite
/// values sanitize to `0.0`.
pub const MAX_FIRST_LINE_INDENT_PT: f32 = MAX_TEXT_FIRST_LINE_INDENT_PT;

/// Vertical gap (points) inserted at every paragraph transition in a story: the sanitized
/// `space_after_pt` of the preceding paragraph plus the sanitized `space_before_pt` of the next
/// paragraph. Every paragraph in a story currently shares the story head's base [`TextStyle`], so
/// this single value applies at every transition. Each field is finite and clamped to
/// `0..=MAX_TEXT_PARAGRAPH_SPACE_PT`; non-finite or negative values contribute `0`.
pub fn paragraph_spacing_gap_pt(style: &TextStyle) -> f32 {
    let positive = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, MAX_TEXT_PARAGRAPH_SPACE_PT)
        } else {
            0.0
        }
    };
    let gap = positive(style.space_after_pt) + positive(style.space_before_pt);
    if gap.is_finite() {
        gap
    } else {
        0.0
    }
}

/// Tolerance for width/height fit comparisons (points).
const EPS: f32 = 0.001;
/// Auto-shrink binary search stops once the candidate range is this small (points).
const SHRINK_STOP_PT: f32 = 0.05;
/// Explicit soft hyphen (U+00AD): a zero-width break opportunity when unused.
const SOFT_HYPHEN: char = '\u{00AD}';
/// The hyphen glyph inserted at a break; it inherits the prefix's last style.
const VISIBLE_HYPHEN: &str = "-";
/// Dictionary hyphenation only applies to words of at least this many alphabetic characters.
const HYPHENATE_MIN_ALPHA_CHARS: usize = 5;
/// Never break before this many characters from the start of the hyphenated fragment.
const HYPHENATE_MIN_PREFIX_CHARS: usize = 2;
/// Never break leaving fewer than this many characters at the end of the hyphenated fragment.
const HYPHENATE_MIN_SUFFIX_CHARS: usize = 2;
/// Minimum/fallback font sizes, matching `text_layout`.
const MIN_FONT_SIZE_PT: f32 = 1.0;
const MAX_FONT_SIZE_PT: f32 = 2_000.0;
const DEFAULT_FONT_SIZE_PT: f32 = 12.0;
const DEFAULT_LINE_HEIGHT_FACTOR: f32 = 1.0;
const MIN_LINE_HEIGHT_FACTOR: f32 = 0.05;
const MAX_LINE_HEIGHT_FACTOR: f32 = 100.0;
/// Minimum line box height, matching `text_layout`'s `(font * factor).max(0.01)`.
const MIN_LINE_HEIGHT_PT: f32 = 0.01;
/// Minimum usable width of a paragraph's first-line interval when a positive first-line indent
/// would otherwise consume the whole column (points). Columns narrower than this keep their width.
const MIN_FIRST_LINE_WIDTH_PT: f32 = 1.0;

/// Measures one span of text rendered in one style.
///
/// The measurer must be deterministic and additive enough for wrapping: the engine measures each
/// style/word/whitespace span separately and sums them, which matches a renderer that draws spans
/// independently at their final `x` positions. Return the advance width in points at the style's
/// `font_size` (the style passed in already carries the auto-shrink-scaled size and the effective
/// font/weight family). Non-finite or negative results are treated as `0`.
pub trait RichTextMeasurer {
    /// Advance width in points of `text` rendered on one line in `style`.
    fn measure(&self, text: &str, style: &TextStyle) -> f32;
}

/// A styled half-open byte range (`start..end`) over the story text.
///
/// Ranges are resolved against the base style: only the seven character-level fields override
/// the base (`font_family`, `font_size`, `color`, `bold`, `italic`, `underline`, `strikethrough`);
/// paragraph-level fields come from the base style. See the module docs for clipping/overlap rules.
#[derive(Clone, Debug, PartialEq)]
pub struct StyledRange {
    /// First byte of the range (clipped to a character boundary / `text.len()`).
    pub start: usize,
    /// One past the last byte of the range (clipped to a character boundary / `text.len()`).
    pub end: usize,
    /// Character style to apply over `start..end`.
    pub style: TextStyle,
}

/// Geometry and options of one flow frame (a text frame or one link in a threaded story).
///
/// Paragraph spacing is not a frame option: it comes from the layout's base [`TextStyle`]
/// (`space_before_pt` / `space_after_pt`). See the module docs for the exact gap semantics.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowFrameSpec {
    /// Frame width in points (non-finite/negative values are sanitized to `0`).
    pub width: f32,
    /// Frame height in points (non-finite/negative values are sanitized to `0`).
    pub height: f32,
    /// `[top, right, bottom, left]` insets in points, like `ElementPayload::TextFrame::padding_pt`.
    pub padding_pt: [f32; 4],
    /// Requested column count; clamped to `1..=6`.
    pub columns: usize,
    /// Gap between columns in points.
    pub column_gutter_pt: f32,
    /// Vertical alignment of each column's block inside the frame's content height.
    pub vertical_align: VerticalAlign,
    /// Auto-fit the base and run font sizes (single-frame layouts only; ignored for linked frames).
    pub auto_shrink: bool,
    /// Enable English (US) dictionary hyphenation for this frame. Explicit soft hyphens are always
    /// honoured, regardless of this flag.
    pub hyphenate: bool,
    /// Disable automatic wrapping: lines break only at explicit newlines and may extend past the
    /// frame's content width. Alignment still uses the frame's column width, so over-wide lines
    /// spill symmetrically (`Center`) or to the left (`Right`) exactly like any other over-wide
    /// line. Hyphenation is never needed (and never applied) when wrapping is disabled. The
    /// default is `false`.
    pub no_wrap: bool,
    /// Text-wrap obstacles in **frame-local** points (frame top-left = `(0, 0)`). Obstacles are
    /// collected by the caller (`text_story::layout_story_for_frame`) from the page elements and
    /// filtered for visibility/layers, the frame's own story and frame overlap. Off-screen,
    /// non-finite and `None`-mode entries are ignored by the engine. An empty list (the default)
    /// keeps the historical layout path bit-for-bit unchanged.
    pub wrap_obstacles: Vec<WrapObstacle>,
    /// Signed first-line indent in points (default `0.0` keeps the historical layout path). Applied
    /// to the first wrapped line of every explicit paragraph: positive values indent that line to
    /// the right of the column's normal content-left (reducing its width, right edge unchanged);
    /// negative values are hanging indents that move it left and widen it, clamped to the frame's
    /// left edge in column 0 and to the column's own left edge in later columns. See the module
    /// docs for the exact clamps, alignment and obstacle rules.
    pub first_line_indent_pt: f32,
}

impl Default for FlowFrameSpec {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            padding_pt: [0.0; 4],
            columns: 1,
            column_gutter_pt: 0.0,
            vertical_align: VerticalAlign::Top,
            auto_shrink: false,
            hyphenate: false,
            no_wrap: false,
            wrap_obstacles: Vec::new(),
            first_line_indent_pt: 0.0,
        }
    }
}

/// Silhouette approximation used by [`TextWrapMode::Tight`] and [`TextWrapMode::Contour`].
///
/// The engine only distinguishes rectangular bounds from an axis-aligned ellipse inscribed in the
/// obstacle's rotated AABB. Image alpha, bezier outlines of stars/hearts/etc. and rotated ellipses
/// are intentionally approximated by the bounds; callers pick `Ellipse` for Circle/Ellipse shape
/// payloads (see `text_story`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WrapShape {
    /// Rectangular silhouette (bounds plus wrap distances).
    #[default]
    Rect,
    /// Ellipse/Circle silhouette approximated by its chord extents inside the rotated AABB.
    Ellipse,
}

/// One text-wrap obstacle in frame-local document points.
///
/// `x`/`y`/`width`/`height` describe the obstacle's rotated axis-aligned bounding box, already
/// translated into the text frame's local coordinate system. `mode`/`side`/distances mirror
/// `TextWrapSettings` on the obstacle element. `mode == None` entries are ignored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WrapObstacle {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub mode: TextWrapMode,
    pub side: TextWrapSide,
    pub top_pt: f32,
    pub bottom_pt: f32,
    pub left_pt: f32,
    pub right_pt: f32,
    pub shape: WrapShape,
}

impl WrapObstacle {
    /// Build a rectangular obstacle from an element's bounds and wrap settings.
    pub fn new(x: f32, y: f32, width: f32, height: f32, settings: &TextWrapSettings) -> Self {
        let settings = settings.sanitized();
        Self {
            x,
            y,
            width,
            height,
            mode: settings.mode,
            side: settings.side,
            top_pt: settings.top_pt,
            bottom_pt: settings.bottom_pt,
            left_pt: settings.left_pt,
            right_pt: settings.right_pt,
            shape: WrapShape::Rect,
        }
    }

    /// Mark this obstacle as an ellipse/circle for Tight/Contour silhouette approximations.
    pub fn with_ellipse(mut self) -> Self {
        self.shape = WrapShape::Ellipse;
        self
    }

    /// Finite, non-negative, non-degenerate copy of this obstacle (`None` for unusable entries).
    fn sanitized(&self) -> Option<Self> {
        let finite = |value: f32| value.is_finite();
        if !finite(self.x)
            || !finite(self.y)
            || !finite(self.width)
            || !finite(self.height)
            || self.width <= EPS
            || self.height <= EPS
            || self.mode == TextWrapMode::None
        {
            return None;
        }
        let distance = |value: f32| {
            if value.is_finite() {
                value.clamp(0.0, crate::model::MAX_TEXT_WRAP_DISTANCE_PT)
            } else {
                0.0
            }
        };
        Some(Self {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            mode: self.mode,
            side: self.side,
            top_pt: distance(self.top_pt),
            bottom_pt: distance(self.bottom_pt),
            left_pt: distance(self.left_pt),
            right_pt: distance(self.right_pt),
            shape: self.shape,
        })
    }
}

impl FlowFrameSpec {
    /// Padding sanitized to finite, non-negative points (`[top, right, bottom, left]`).
    pub fn padding(&self) -> [f32; 4] {
        sanitize_padding(self.padding_pt)
    }

    /// Column count actually used by the engine (`1..=MAX_RICH_COLUMNS`).
    pub fn resolved_columns(&self) -> usize {
        resolved_columns(self.columns)
    }

    /// Frame content width after left/right padding (never negative or NaN).
    pub fn content_width(&self) -> f32 {
        let pad = self.padding();
        (finite_nonneg(self.width) - pad[1] - pad[3]).max(0.0)
    }

    /// Frame content height after top/bottom padding (never negative or NaN).
    pub fn content_height(&self) -> f32 {
        let pad = self.padding();
        (finite_nonneg(self.height) - pad[0] - pad[2]).max(0.0)
    }

    /// Column gutter sanitized to finite, non-negative points.
    pub fn column_gutter(&self) -> f32 {
        finite_nonneg(self.column_gutter_pt)
    }

    /// Width of one column; `0` when gutters consume the whole content width.
    pub fn column_width(&self) -> f32 {
        let cols = self.resolved_columns();
        let usable = self.content_width() - self.column_gutter() * (cols.saturating_sub(1) as f32);
        (usable / cols as f32).max(0.0)
    }

    /// Left edge of `column`, relative to the frame's left edge (padding included).
    pub fn column_x(&self, column: usize) -> f32 {
        let cols = self.resolved_columns();
        let col = column.min(cols.saturating_sub(1));
        self.padding()[3] + col as f32 * (self.column_width() + self.column_gutter())
    }

    /// First-line indent sanitized to finite and clamped to `±MAX_FIRST_LINE_INDENT_PT`; non-finite
    /// values sanitize to `0.0`.
    pub fn first_line_indent(&self) -> f32 {
        if self.first_line_indent_pt.is_finite() {
            self.first_line_indent_pt
                .clamp(-MAX_FIRST_LINE_INDENT_PT, MAX_FIRST_LINE_INDENT_PT)
        } else {
            0.0
        }
    }
}

/// One laid-out span of text: a word segment or a whitespace run, with its final geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct RichSpan {
    /// Visible text (soft hyphens removed; a used break's `-` is appended to the last span).
    pub text: String,
    /// Full effective style including the final (auto-shrink-scaled) `font_size`; paragraph-level
    /// fields (`align`, `line_height_factor`, outline, shadow, `auto_shrink_to_fit`, paragraph
    /// `space_before_pt`/`space_after_pt`) come from base.
    pub style: TextStyle,
    /// Left edge of the span, absolute within the frame (padding/column/alignment/justify applied).
    pub x: f32,
    /// Advance width of the span; justification widens whitespace spans here.
    pub width: f32,
}

/// One laid-out line. Positions are final and relative to the frame's top-left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct RichLine {
    /// Word and whitespace spans in reading order; empty for an empty paragraph line. Their `x`
    /// values are absolute within the frame and already include alignment/justification.
    pub spans: Vec<RichSpan>,
    /// Aligned content left edge, relative to the frame (first span's `x`; alignment anchor for an
    /// empty line). Includes padding, column offset and horizontal alignment/justification.
    pub x: f32,
    /// Top of the line box, relative to the frame top (padding, column row and vertical align).
    pub y: f32,
    /// Sum of the span widths: natural line width, or the column width for a stretched justified
    /// line. `0` for an empty line.
    pub width: f32,
    /// Line box height for this line (base line-height factor × the largest font on the line).
    pub height: f32,
    /// Zero-based column index (columns are filled top-to-bottom, left-to-right).
    pub column: usize,
    /// True for the last wrapped line of its paragraph (including empty paragraphs and the final
    /// line of a paragraph that continues in the next frame is *not* last).
    pub is_last_in_paragraph: bool,
    /// First visible source byte on this line (see the module docs).
    pub source_start: usize,
    /// One past the last visible source byte on this line (inserted/replaced hyphens and dropped
    /// whitespace excluded; soft hyphens inside the line remain inside this range).
    pub source_end: usize,
    /// Raw source offset where the next line/frame continues (see the module docs).
    pub source_resume: usize,
}

/// Result of laying out one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RichFrameLayout {
    /// Lines in reading order. For a single frame all wrapped lines are present (overflow lines
    /// continue in the last column); for a linked story only the lines placed in this frame (plus
    /// an overset marker when the last frame fits nothing) are present.
    pub lines: Vec<RichLine>,
    /// Final base font size in points (auto-shrink-fitted for a single auto-shrink frame; otherwise
    /// the sanitized requested base size; linked stories always use the requested size).
    pub font_size: f32,
    /// True when this frame's text does not fit: always on the overset last frame of a linked story;
    /// on a single frame, true when any wrapped line did not fit or the line cap was reached.
    pub overflow: bool,
    /// True when story text remains after this frame. For non-last linked frames this means the
    /// next frame continues the story; on the last frame it equals `overflow`. For a single frame
    /// it equals `overflow` (overflow lines are still emitted for display).
    pub has_more: bool,
}

/// Lay out `text` through `frames` as a styled story.
///
/// `base` supplies paragraph-level formatting (alignment, line height factor, outline, shadow,
/// auto-shrink flag) and default character formatting. `runs` are styled byte ranges over `text`
/// (see [`StyledRange`]); uncovered text uses `base`. `frames` is the frame chain in story order:
/// one frame uses the single-frame layout (all wrapped lines emitted, overflow in the last column,
/// auto-shrink honoured); two or more frames use linked auto-flow (only fitting lines per frame,
/// auto-shrink ignored, last frame reports overflow). An empty `frames` slice returns an empty
/// vector; empty text yields one empty layout per frame.
///
/// See the module docs for wrapping, hyphenation, alignment, auto-shrink, source offsets and the
/// line cap.
pub fn layout_rich_frames(
    text: &str,
    base: &TextStyle,
    runs: &[StyledRange],
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
) -> Vec<RichFrameLayout> {
    if frames.is_empty() {
        return Vec::new();
    }
    let base_clean = sanitize_base_style(base);
    let segments = build_style_segments(text, &base_clean, runs);
    let has_wrap_obstacles = frames
        .iter()
        .any(|frame| frame.wrap_obstacles.iter().any(|o| o.sanitized().is_some()));
    // A non-zero first-line indent needs the wrap-aware engine's per-line interval logic (even
    // without obstacles); the historical batch engine remains the bit-identical path for indent 0.
    let has_first_line_indent = frames.iter().any(|frame| frame.first_line_indent() != 0.0);
    if frames.len() == 1 {
        if has_wrap_obstacles || has_first_line_indent {
            vec![layout_single_frame_wrapping(
                text,
                &segments,
                &base_clean,
                &frames[0],
                measurer,
            )]
        } else {
            vec![layout_single_frame(
                text,
                &segments,
                &base_clean,
                &frames[0],
                measurer,
            )]
        }
    } else if has_wrap_obstacles || has_first_line_indent || frames.len() > 2 {
        // The incremental wrap engine stops as soon as a frame is full. The historical batch
        // path re-wraps the entire remaining story for every frame, which is quadratic in the
        // number of linked frames; keep it only for the tiny two-frame case.
        layout_multi_frame_wrapping(text, &segments, &base_clean, frames, measurer)
    } else {
        layout_multi_frame(text, &segments, &base_clean, frames, measurer)
    }
}

/// Lay out a suffix of a linked story while reusing the prefix's cached frame layouts.
///
/// `frames` are the remaining chain frames and `start_offset` is the raw offset into `text`
/// where the first suffix frame starts. `initial_first_line` carries the paragraph-start state
/// at that boundary, and `initial_emitted_total` preserves the global line cap.
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_rich_frames_suffix(
    text: &str,
    base: &TextStyle,
    runs: &[StyledRange],
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
    start_offset: usize,
    initial_emitted_total: usize,
    initial_first_line: bool,
) -> Vec<RichFrameLayout> {
    if frames.is_empty() {
        return Vec::new();
    }
    let base_clean = sanitize_base_style(base);
    let segments = build_style_segments(text, &base_clean, runs);
    let has_wrap_obstacles = frames
        .iter()
        .any(|frame| frame.wrap_obstacles.iter().any(|o| o.sanitized().is_some()));
    let has_first_line_indent = frames.iter().any(|frame| frame.first_line_indent() != 0.0);
    if has_wrap_obstacles || has_first_line_indent || frames.len() > 2 {
        layout_multi_frame_wrapping_from(
            text,
            &segments,
            &base_clean,
            frames,
            measurer,
            start_offset,
            initial_first_line,
            initial_emitted_total,
            false,
        )
    } else {
        layout_multi_frame_from(
            text,
            &segments,
            &base_clean,
            frames,
            measurer,
            start_offset,
            initial_emitted_total,
        )
    }
}

/// Lay out a contiguous window of chain frames using the incremental wrap engine even when the
/// window is only one or two frames. `has_following_frames` keeps the last window frame from being
/// treated as the end of the story, so its overflow/`has_more` state matches a full-chain layout.
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_rich_frames_window(
    text: &str,
    base: &TextStyle,
    runs: &[StyledRange],
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
    start_offset: usize,
    initial_emitted_total: usize,
    initial_first_line: bool,
    has_following_frames: bool,
) -> Vec<RichFrameLayout> {
    if frames.is_empty() {
        return Vec::new();
    }
    let base_clean = sanitize_base_style(base);
    let segments = build_style_segments(text, &base_clean, runs);
    layout_multi_frame_wrapping_from(
        text,
        &segments,
        &base_clean,
        frames,
        measurer,
        start_offset,
        initial_first_line,
        initial_emitted_total,
        has_following_frames,
    )
}

// ===========================================================================
// Click → source offset mapping
// ===========================================================================

/// Longest span whose interior caret boundaries are measured one prefix at a time. Longer spans
/// (pathological unbroken text in an extremely wide column) are apportioned linearly so a click
/// stays O(1) instead of measuring thousands of prefixes.
const MAX_MEASURED_SPAN_CHARS: usize = 1024;

/// Source byte offset of the caret closest to a frame-local point in a laid-out story.
///
/// `x`/`y` are frame-local document points (frame top-left = `(0, 0)`). `RichLine`/`RichSpan`
/// geometry already includes padding, column offsets, alignment, justification and vertical
/// alignment, so callers pass the click position relative to the frame origin unchanged.
///
/// # Line selection
///
/// The line whose band (`line.y..=line.y + line.height`) is vertically nearest to `y` wins; lines
/// at the same vertical distance (e.g. the same row of different columns) are ordered by
/// horizontal distance from `x` to the line's span extents (`line.x` for an empty line). A click
/// below every line resolves to the **end of the last line** (the end of the frame's laid-out
/// text) regardless of `x`, so clicking the empty lower area of a frame places the caret at the
/// end of its text. A click above all lines resolves to the nearest (topmost) line. Ties prefer
/// the later line in reading order, so a click exactly on the boundary between two wrapped lines
/// selects the line that starts there. A click on the bottom edge of the last line still belongs
/// to that line (only a strictly lower `y` counts as "below all text").
///
/// # Caret mapping
///
/// Within the chosen line, `x` is mapped to the nearest caret boundary using `span.x` /
/// `span.width` and the measurer: prefix widths are measured in each span's final style and
/// rescaled to `span.width`, which keeps boundaries exact on justified/stretched whitespace
/// spans (zero measured width falls back to linear apportion). Caret boundaries are then mapped
/// to the layout's **source** byte offsets using `source_start`/`source_end`:
///
/// * literal characters (including spaces) consume their own UTF-8 length;
/// * an inserted dictionary/soft-hyphen `-` has no source character and consumes no bytes, so
///   both sides of it map to the raw break position;
/// * soft hyphens (`U+00AD`) inside the line are skipped.
///
/// [`source_offset_at_point_with_source`] aligns against the actual source text and can also
/// locate unused internal soft hyphens. This function has no source text, so it is exact whenever
/// the source range's byte length is accounted for by the visible characters plus an optional
/// inserted trailing hyphen (literal text, spaces, newlines, dictionary hyphens and used
/// soft-hyphen breaks). When the source range contains hidden bytes (unused internal soft
/// hyphens), interior caret positions cannot be located from the line alone; the click resolves
/// deterministically to `source_start` or `source_end` (never a non-character boundary), choosing
/// the nearer end in visible-text distance.
///
/// Returns `None` only when `lines` is empty. Non-finite coordinates are deterministic: `NaN` is
/// treated as `0`, `+∞`/`-∞` resolve to the far end/start of the text, and `+∞ y` counts as below
/// all text. Empty lines/spans map to their `source_start`; zero-width spans still resolve to a
/// caret boundary; an odd measurer (zero/NaN/negative/non-additive) degrades to linear apportion
/// or the span endpoints.
pub fn source_offset_at_point(
    lines: &[RichLine],
    x: f32,
    y: f32,
    measurer: &dyn RichTextMeasurer,
) -> Option<usize> {
    source_offset_at_point_impl(None, lines, x, y, measurer).map(|(_, offset)| offset)
}

/// Source-aware variant of [`source_offset_at_point`]: `source` is the story text the lines were
/// laid out from (the expanded text for token stories). It behaves identically, except that
/// walking the source range lets it locate internal `U+00AD` soft hyphens exactly, so every caret
/// maps to the precise source byte offset on a character boundary. `source_start`/`source_end`
/// are expected to be byte ranges into `source`; an invalid or non-character-boundary range falls
/// back to the source-less behaviour.
pub fn source_offset_at_point_with_source(
    source: &str,
    lines: &[RichLine],
    x: f32,
    y: f32,
    measurer: &dyn RichTextMeasurer,
) -> Option<usize> {
    source_offset_at_point_impl(Some(source), lines, x, y, measurer).map(|(_, offset)| offset)
}

/// Source-aware caret mapping that also returns the index of the [`RichLine`] chosen for the
/// point. The offset behaves exactly like [`source_offset_at_point_with_source`]; callers that
/// build their own caret/row geometry (for example the multi-column inline editor) use the line
/// index to place the caret in the chosen column instead of the first row at that y.
pub fn source_line_offset_at_point_with_source(
    source: &str,
    lines: &[RichLine],
    x: f32,
    y: f32,
    measurer: &dyn RichTextMeasurer,
) -> Option<(usize, usize)> {
    source_offset_at_point_impl(Some(source), lines, x, y, measurer)
}

fn source_offset_at_point_impl(
    source: Option<&str>,
    lines: &[RichLine],
    x: f32,
    y: f32,
    measurer: &dyn RichTextMeasurer,
) -> Option<(usize, usize)> {
    if lines.is_empty() {
        return None;
    }
    let x = if x.is_nan() { 0.0_f32 } else { x };
    let y = if y.is_nan() { 0.0_f32 } else { y };
    let mut max_bottom = f32::NEG_INFINITY;
    for line in lines {
        let bottom = line_top(line) + line_height(line);
        if bottom > max_bottom {
            max_bottom = bottom;
        }
    }
    let global_below_all = y == f32::INFINITY || (max_bottom.is_finite() && y > max_bottom);
    // Multi-column frames: assign the click to a column by horizontal proximity first. A click
    // below the last line of *that* column resolves to the end of the column's text, even when an
    // earlier column still has lines at the same height (so clicking the empty lower area of the
    // final column does not jump into mid-story text in column 0).
    let column_extents = line_column_extents(lines);
    let chosen_column = (column_extents.len() > 1)
        .then(|| nearest_column_for_x(&column_extents, x))
        .flatten();
    if !global_below_all {
        if let Some(col) = chosen_column {
            let mut col_bottom = f32::NEG_INFINITY;
            for line in lines.iter().filter(|line| line.column == col) {
                col_bottom = col_bottom.max(line_top(line) + line_height(line));
            }
            if col_bottom.is_finite() && y > col_bottom {
                if let Some((last_index, last)) = lines
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, line)| line.column == col)
                {
                    return line_caret_source_offsets(source, last)
                        .last()
                        .copied()
                        .map(|offset| (last_index, offset));
                }
            }
        }
    }
    let below_all = global_below_all;
    let chosen = if below_all {
        lines.len() - 1
    } else {
        // Compare (vertical distance, horizontal distance); ties prefer the later line so a click
        // exactly on a wrap boundary selects the line that starts there. `NEG_INFINITY y` ranks
        // lines by band top (above all text); `±INFINITY x` ranks by the far edge. In a
        // multi-column frame, compare only lines in the column chosen by x.
        let mut best: Option<(f32, f32, usize)> = None;
        for (index, line) in lines.iter().enumerate() {
            if let Some(col) = chosen_column {
                if line.column != col {
                    continue;
                }
            }
            let dy = line_vertical_distance(line, y);
            let dx = line_horizontal_distance(line, x);
            let better = match best {
                None => true,
                Some((best_dy, best_dx, _)) => dy < best_dy || (dy == best_dy && dx <= best_dx),
            };
            if better {
                best = Some((dy, dx, index));
            }
        }
        best.map(|(_, _, index)| index).unwrap_or(0)
    };
    let line = &lines[chosen];
    let carets = line_caret_source_offsets(source, line);
    if below_all {
        return carets.last().copied().map(|offset| (chosen, offset));
    }
    let caret = nearest_caret_index(line, x, measurer);
    carets
        .get(caret)
        .copied()
        .or_else(|| carets.last().copied())
        .map(|offset| (chosen, offset))
}

/// Band top of a line, sanitized to a finite value.
fn line_top(line: &RichLine) -> f32 {
    if line.y.is_finite() {
        line.y
    } else {
        0.0
    }
}

/// Band height of a line, sanitized to a finite non-negative value.
fn line_height(line: &RichLine) -> f32 {
    if line.height.is_finite() && line.height > 0.0 {
        line.height
    } else {
        0.0
    }
}

/// Horizontal extents of a line's visible content: the union of its span boxes, or `line.x` for
/// an empty line.
fn line_extent(line: &RichLine) -> (f32, f32) {
    let line_x = if line.x.is_finite() { line.x } else { 0.0 };
    if line.spans.is_empty() {
        return (line_x, line_x);
    }
    let mut left = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    for span in &line.spans {
        let sx = if span.x.is_finite() { span.x } else { 0.0 };
        let sw = if span.width.is_finite() && span.width > 0.0 {
            span.width
        } else {
            0.0
        };
        left = left.min(sx);
        right = right.max(sx + sw);
    }
    if left.is_finite() && right.is_finite() && left <= right {
        (left, right)
    } else {
        (line_x, line_x)
    }
}

/// Per-column horizontal extents of visible line content `(column, left, right)`, in column
/// order. Empty lines contribute their alignment anchor.
fn line_column_extents(lines: &[RichLine]) -> Vec<(usize, f32, f32)> {
    let mut extents: Vec<(usize, f32, f32)> = Vec::new();
    for line in lines {
        let (left, right) = line_extent(line);
        if let Some(entry) = extents.iter_mut().find(|entry| entry.0 == line.column) {
            entry.1 = entry.1.min(left);
            entry.2 = entry.2.max(right);
        } else {
            extents.push((line.column, left, right));
        }
    }
    extents.sort_by_key(|entry| entry.0);
    extents
}

/// Choose the column whose visible horizontal extent is nearest to `x` (ties prefer the earlier
/// column). Used only for multi-column frames.
fn nearest_column_for_x(cols: &[(usize, f32, f32)], x: f32) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for &(column, left, right) in cols {
        let dx = if x < left {
            left - x
        } else if x > right {
            x - right
        } else {
            0.0
        };
        let better = match best {
            None => true,
            Some((best_dx, _)) => dx < best_dx,
        };
        if better {
            best = Some((dx, column));
        }
    }
    best.map(|(_, column)| column)
}

/// Vertical distance from `y` to the line's band. `-∞` ranks by band top (above all text); `+∞`
/// is handled by the caller as "below all text".
fn line_vertical_distance(line: &RichLine, y: f32) -> f32 {
    let top = line_top(line);
    let bottom = top + line_height(line);
    if y == f32::NEG_INFINITY {
        top
    } else if y == f32::INFINITY {
        0.0
    } else if y < top {
        top - y
    } else if y > bottom {
        y - bottom
    } else {
        0.0
    }
}

/// Horizontal distance from `x` to the line's visible extents. `-∞`/`+∞` rank the leftmost/rightmost
/// extent first so the choice stays deterministic.
fn line_horizontal_distance(line: &RichLine, x: f32) -> f32 {
    let (left, right) = line_extent(line);
    if x == f32::NEG_INFINITY {
        left
    } else if x == f32::INFINITY {
        -right
    } else if x < left {
        left - x
    } else if x > right {
        x - right
    } else {
        0.0
    }
}

/// Nearest caret boundary in the line's visible text to `x`, as a visible character index.
fn nearest_caret_index(line: &RichLine, x: f32, measurer: &dyn RichTextMeasurer) -> usize {
    if line.spans.is_empty() {
        return 0;
    }
    if x == f32::NEG_INFINITY {
        return 0;
    }
    let total_chars: usize = line
        .spans
        .iter()
        .map(|span| span.text.chars().count())
        .sum();
    if x == f32::INFINITY {
        return total_chars;
    }
    // (distance from x, caret index); a strict improvement keeps the earlier caret on ties.
    let mut best: Option<(f32, usize)> = None;
    let consider = |position: f32, caret: usize, best: &mut Option<(f32, usize)>| {
        let distance = if position.is_finite() {
            (position - x).abs()
        } else {
            f32::INFINITY
        };
        let replace = match *best {
            None => true,
            Some((best_distance, _)) => distance < best_distance,
        };
        if replace {
            *best = Some((distance, caret));
        }
    };
    let mut base = 0usize;
    for span in &line.spans {
        let sx = if span.x.is_finite() { span.x } else { 0.0 };
        let sw = if span.width.is_finite() && span.width > 0.0 {
            span.width
        } else {
            0.0
        };
        let chars: Vec<char> = span.text.chars().collect();
        let count = chars.len();
        consider(sx, base, &mut best);
        if count > 1 && (sx..=sx + sw).contains(&x) {
            // Only a span that contains x can contribute a nearer interior boundary; any other
            // span is covered by its endpoints (which are always considered).
            let positions = span_prefix_positions(span, &chars, sx, sw, measurer);
            for (index, position) in positions.into_iter().enumerate() {
                consider(position, base + index, &mut best);
            }
        }
        consider(sx + sw, base + count, &mut best);
        base += count;
    }
    best.map(|(_, caret)| caret).unwrap_or(0)
}

/// X positions of every caret boundary inside one span: `positions[i]` is the left edge of
/// character `i`, and `positions[len]` is the span's right edge. Prefix widths are measured in the
/// span's final style and rescaled to `span.width`, which is exact for justified/stretched
/// whitespace; zero measured width or an over-long span falls back to linear apportion.
fn span_prefix_positions(
    span: &RichSpan,
    chars: &[char],
    sx: f32,
    sw: f32,
    measurer: &dyn RichTextMeasurer,
) -> Vec<f32> {
    let count = chars.len();
    let mut positions = Vec::with_capacity(count + 1);
    if count == 0 {
        positions.push(sx);
        return positions;
    }
    let total = sanitized_measure(measurer, &span.text, &span.style);
    let use_measured = total > 0.0 && count <= MAX_MEASURED_SPAN_CHARS;
    let mut byte = 0usize;
    for index in 0..=count {
        let position = if index == 0 {
            sx
        } else {
            byte += chars[index - 1].len_utf8();
            if index == count {
                sx + sw
            } else if use_measured {
                let prefix = sanitized_measure(measurer, &span.text[..byte], &span.style);
                sx + (prefix / total) * sw
            } else {
                sx + sw * (index as f32) / (count as f32)
            }
        };
        positions.push(position);
    }
    positions
}

/// Source byte offset for every caret boundary (`0..=visible_char_count`) of one line.
fn line_caret_source_offsets(source: Option<&str>, line: &RichLine) -> Vec<usize> {
    let visible: Vec<char> = line
        .spans
        .iter()
        .flat_map(|span| span.text.chars())
        .collect();
    if let Some(text) = source {
        if let Some(offsets) = source_aligned_carets(text, line, &visible) {
            return offsets;
        }
    }
    sourceless_carets(line, &visible)
}

/// Align visible characters with the actual source text: exact for hidden soft hyphens and an
/// inserted trailing hyphen. Returns `None` when the line's source range is not a valid character
/// range of `source` (the caller then falls back to the source-less mapping).
fn source_aligned_carets(source: &str, line: &RichLine, visible: &[char]) -> Option<Vec<usize>> {
    let len = source.len();
    let start = line.source_start.min(len);
    let end = line.source_end.min(len);
    if start > end || !source.is_char_boundary(start) || !source.is_char_boundary(end) {
        return None;
    }
    // Visible source characters, as absolute (start, end) byte ranges. Soft hyphens are skipped.
    let mut source_chars: Vec<(usize, usize)> = Vec::new();
    for (offset, ch) in source[start..end].char_indices() {
        if ch == SOFT_HYPHEN {
            continue;
        }
        let absolute = start + offset;
        source_chars.push((absolute, absolute + ch.len_utf8()));
    }
    let visible_count = visible.len();
    let source_count = source_chars.len();
    let trailing_dash = visible_count > 0 && visible[visible_count - 1] == '-';
    let inserted = trailing_dash && visible_count == source_count + 1;
    let mut offsets = vec![start; visible_count + 1];
    if visible_count == source_count || inserted {
        // Caret k (after k-1 visible source chars) sits just after the source character at k-1,
        // i.e. before any soft hyphens that follow it; the next caret lands after the next source
        // character, so internal soft hyphens are skipped.
        for (index, &(_, char_end)) in source_chars.iter().take(visible_count).enumerate() {
            offsets[index + 1] = char_end;
        }
        if inserted {
            // Both sides of the inserted hyphen map to the current source position: the end of
            // the last source character (or the range start when there is none).
            let last = offsets[source_count];
            offsets[source_count + 1] = last;
        }
        return Some(offsets);
    }
    // Character counts disagree (hand-built or malformed line): map by index and clamp extras to
    // the last source character end. Every returned offset is still a source character boundary.
    let last_end = source_chars.last().map(|&(_, end)| end).unwrap_or(start);
    for (index, &(_, char_end)) in source_chars.iter().take(visible_count).enumerate() {
        offsets[index + 1] = char_end;
    }
    for offset in offsets
        .iter_mut()
        .take(visible_count + 1)
        .skip(source_count + 1)
    {
        *offset = last_end;
    }
    Some(offsets)
}

/// Source-less caret mapping from the line's `source_start`/`source_end` byte counts.
///
/// Exact when the source range length equals the visible byte length (literal text, spaces,
/// newlines, used soft-hyphen breaks, character breaks) or is one byte shorter with a trailing
/// `-` (inserted dictionary/soft-hyphen hyphen). When the range contains hidden bytes (unused
/// internal soft hyphens) only `source_start` and `source_end` are guaranteed source character
/// boundaries, so interior carets resolve to the nearer end in visible-text distance.
fn sourceless_carets(line: &RichLine, visible: &[char]) -> Vec<usize> {
    let count = visible.len();
    let visible_bytes: usize = visible.iter().map(|ch| ch.len_utf8()).sum();
    let start = line.source_start;
    let end = line.source_end.max(start);
    let source_len = end.saturating_sub(start);
    let last_is_dash = count > 0 && visible[count - 1] == '-';
    let inserted = last_is_dash && source_len + 1 == visible_bytes;
    let plain = source_len == visible_bytes;
    if plain || inserted {
        let source_chars = if inserted { count - 1 } else { count };
        let mut offsets = Vec::with_capacity(count + 1);
        offsets.push(start);
        let mut cursor = start;
        for (index, ch) in visible.iter().enumerate() {
            if index < source_chars {
                cursor = cursor.saturating_add(ch.len_utf8());
            }
            offsets.push(cursor.min(end));
        }
        return offsets;
    }
    // Hidden bytes (or an inconsistent range): only the range's ends are guaranteed boundaries.
    // A trailing inserted hyphen is detectable from the byte-count parity (source_len =
    // visible_bytes - 1 + 2 * hidden_soft_hyphens); excluding it keeps the midpoint comparison in
    // source-visible bytes.
    let delta = source_len as isize - visible_bytes as isize;
    let source_visible_bytes = if last_is_dash && delta > 0 && delta % 2 == 1 {
        visible_bytes.saturating_sub(1)
    } else {
        visible_bytes
    };
    let mut offsets = Vec::with_capacity(count + 1);
    offsets.push(start);
    let mut prefix = 0usize;
    for k in 1..=count {
        let offset = if k == count {
            end
        } else {
            prefix += visible[k - 1].len_utf8();
            if source_visible_bytes > 0 && prefix * 2 <= source_visible_bytes {
                start
            } else {
                end
            }
        };
        offsets.push(offset);
    }
    offsets
}

// ===========================================================================
// Sanitization helpers (parallel to text_layout)
// ===========================================================================

fn finite_nonneg(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn sanitize_padding(padding_pt: [f32; 4]) -> [f32; 4] {
    [
        finite_nonneg(padding_pt[0]),
        finite_nonneg(padding_pt[1]),
        finite_nonneg(padding_pt[2]),
        finite_nonneg(padding_pt[3]),
    ]
}

/// Font size sanitized like `text_layout`: non-finite/non-positive values use `fallback`, valid
/// values are clamped to `1..=2000` pt. `fallback` itself is clamped.
fn sanitize_font_size(font_size: f32, fallback: f32) -> f32 {
    let fallback = fallback.clamp(MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT);
    if font_size.is_finite() && font_size > 0.0 {
        font_size.clamp(MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT)
    } else {
        fallback
    }
}

fn sanitize_line_height_factor(factor: f32) -> f32 {
    if factor.is_finite() && factor > 0.0 {
        factor.clamp(MIN_LINE_HEIGHT_FACTOR, MAX_LINE_HEIGHT_FACTOR)
    } else {
        DEFAULT_LINE_HEIGHT_FACTOR
    }
}

fn resolved_columns(columns: usize) -> usize {
    columns.clamp(1, MAX_RICH_COLUMNS)
}

/// Base style with its font size and line-height factor sanitized; every other field (alignment,
/// outline, shadow, auto-shrink flag, family, colour, decorations) is carried through.
fn sanitize_base_style(base: &TextStyle) -> TextStyle {
    let mut clean = base.clone();
    clean.font_size = sanitize_font_size(base.font_size, DEFAULT_FONT_SIZE_PT);
    clean.line_height_factor = sanitize_line_height_factor(base.line_height_factor);
    clean
}

/// Largest character boundary at or before `index`, clamped to `text.len()`.
fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// The byte offset just past the character starting at `byte` (or `byte` itself if out of range).
fn char_end_at(text: &str, byte: usize) -> usize {
    text.get(byte..)
        .and_then(|rest| rest.chars().next())
        .map(|ch| byte + ch.len_utf8())
        .unwrap_or(byte)
}

/// Structural equality for two [`TextStyle`] values (used to merge adjacent identical segments).
fn styles_equal(a: &TextStyle, b: &TextStyle) -> bool {
    a.font_family == b.font_family
        && a.font_size == b.font_size
        && a.line_height_factor == b.line_height_factor
        && a.space_after_pt == b.space_after_pt
        && a.space_before_pt == b.space_before_pt
        && a.color == b.color
        && a.align == b.align
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strikethrough == b.strikethrough
        && a.outline_width == b.outline_width
        && a.outline_color == b.outline_color
        && a.shadow == b.shadow
        && a.auto_shrink_to_fit == b.auto_shrink_to_fit
}

/// Resolve one run style on top of the (already sanitized) base style.
///
/// Only the seven character-level fields are taken from `run`; all paragraph-level fields are
/// copied from `base`. An invalid run font size inherits `fallback_font` (the base font size).
fn merge_character_style(base: &TextStyle, run: &TextStyle, fallback_font: f32) -> TextStyle {
    let mut merged = base.clone();
    merged.font_family = run.font_family.clone();
    merged.font_size = sanitize_font_size(run.font_size, fallback_font);
    merged.color = run.color;
    merged.bold = run.bold;
    merged.italic = run.italic;
    merged.underline = run.underline;
    merged.strikethrough = run.strikethrough;
    merged
}

// ===========================================================================
// Effective style segments
// ===========================================================================

/// One maximal byte range with one effective style; segments are contiguous and cover `0..len`.
#[derive(Clone, Debug)]
struct StyleSeg {
    start: usize,
    end: usize,
    style: TextStyle,
}

/// Build contiguous effective-style segments over the whole story.
///
/// Runs are clipped to character boundaries, later runs win overlaps, and adjacent intervals with
/// structurally equal effective styles are merged. The returned segments cover `0..text.len()`
/// (an empty vector for empty text).
fn build_style_segments(text: &str, base: &TextStyle, runs: &[StyledRange]) -> Vec<StyleSeg> {
    let len = text.len();
    if len == 0 {
        return Vec::new();
    }
    let fallback_font = base.font_size;
    let mut clipped: Vec<(usize, usize, usize)> = Vec::new();
    for (run_index, run) in runs.iter().enumerate() {
        let start = floor_char_boundary(text, run.start.min(len));
        let end = floor_char_boundary(text, run.end.min(len));
        if start < end {
            clipped.push((start, end, run_index));
        }
    }
    if clipped.is_empty() {
        return vec![StyleSeg {
            start: 0,
            end: len,
            style: base.clone(),
        }];
    }

    let mut boundaries: Vec<usize> = Vec::with_capacity(clipped.len() * 2 + 2);
    boundaries.push(0);
    boundaries.push(len);
    for &(start, end, _) in &clipped {
        boundaries.push(start);
        boundaries.push(end);
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    // Sweep-line: at each interval pick the active run with the highest original index ("last
    // wins"). Ends at a boundary are processed before starts at the same boundary.
    let mut by_start: Vec<(usize, usize)> = clipped
        .iter()
        .map(|&(start, _, run_index)| (start, run_index))
        .collect();
    let mut by_end: Vec<(usize, usize)> = clipped
        .iter()
        .map(|&(_, end, run_index)| (end, run_index))
        .collect();
    by_start.sort_unstable();
    by_end.sort_unstable();
    let mut active = vec![false; runs.len()];
    let mut heap: BinaryHeap<usize> = BinaryHeap::new();
    let mut segments: Vec<StyleSeg> = Vec::with_capacity(boundaries.len());
    let (mut start_cursor, mut end_cursor) = (0usize, 0usize);

    for pair in boundaries.windows(2) {
        let (left, right) = (pair[0], pair[1]);
        if left >= right {
            continue;
        }
        while end_cursor < by_end.len() && by_end[end_cursor].0 <= left {
            active[by_end[end_cursor].1] = false;
            end_cursor += 1;
        }
        while let Some(&top) = heap.peek() {
            if active[top] {
                break;
            }
            heap.pop();
        }
        while start_cursor < by_start.len() && by_start[start_cursor].0 <= left {
            let run_index = by_start[start_cursor].1;
            active[run_index] = true;
            heap.push(run_index);
            start_cursor += 1;
        }
        let style = match heap.peek() {
            Some(&run_index) => merge_character_style(base, &runs[run_index].style, fallback_font),
            None => base.clone(),
        };
        if let Some(last) = segments.last_mut() {
            if last.end == left && styles_equal(&last.style, &style) {
                last.end = right;
                continue;
            }
        }
        segments.push(StyleSeg {
            start: left,
            end: right,
            style,
        });
    }
    segments
}

// ===========================================================================
// Measuring, atom segmentation and style helpers
// ===========================================================================

/// Strip soft hyphens from a source slice (zero-width unless used as a break, where a visible `-`
/// is inserted by the caller).
fn strip_soft_hyphens(text: &str) -> Cow<'_, str> {
    if text.contains(SOFT_HYPHEN) {
        Cow::Owned(text.chars().filter(|&ch| ch != SOFT_HYPHEN).collect())
    } else {
        Cow::Borrowed(text)
    }
}

fn sanitized_measure(measurer: &dyn RichTextMeasurer, text: &str, style: &TextStyle) -> f32 {
    let width = measurer.measure(text, style);
    if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    }
}

fn kerning_aware_measure(measurer: &dyn RichTextMeasurer, text: &str, style: &TextStyle) -> f32 {
    if style.kerning_enabled {
        sanitized_measure(measurer, text, style)
    } else {
        text.chars()
            .map(|ch| {
                let mut buffer = [0u8; 4];
                let single = ch.encode_utf8(&mut buffer);
                sanitized_measure(measurer, single, style)
            })
            .sum()
    }
}

/// First byte of a non-soft-hyphen character in `start..end`.
fn first_visible_byte(text: &str, start: usize, end: usize) -> Option<usize> {
    let slice = text.get(start..end)?;
    slice
        .char_indices()
        .find_map(|(offset, ch)| (ch != SOFT_HYPHEN).then_some(start + offset))
}

/// Start byte of the last non-soft-hyphen character in `start..end`.
fn last_visible_byte(text: &str, start: usize, end: usize) -> Option<usize> {
    let slice = text.get(start..end)?;
    slice
        .char_indices()
        .rev()
        .find(|(_, ch)| *ch != SOFT_HYPHEN)
        .map(|(offset, _)| start + offset)
}

/// Style of the segment containing `byte` (`byte` must be a character boundary in the story).
fn style_at_byte(segments: &[StyleSeg], byte: usize) -> Option<&TextStyle> {
    let index = segments.partition_point(|segment| segment.end <= byte);
    segments.get(index).map(|segment| &segment.style)
}

/// Visit every **atom** in `start..end`: a maximal run of one style within a word run or a
/// whitespace run. Soft hyphens are invisible: they break neither an atom nor its measurement.
/// Adjacent atoms are never of the same kind when they come from the same style segment; a style
/// boundary always starts a new atom. The callback receives the source byte range (visible bounds;
/// internal soft hyphens may be included), the segment style, and whether the atom is whitespace.
fn visit_atoms<F: FnMut(usize, usize, &TextStyle, bool)>(
    text: &str,
    segments: &[StyleSeg],
    start: usize,
    end: usize,
    mut visit: F,
) {
    let end = end.min(text.len());
    let mut pos = start.min(text.len());
    if pos >= end || segments.is_empty() {
        return;
    }
    let mut seg_index = segments.partition_point(|segment| segment.end <= pos);
    while seg_index < segments.len() && segments[seg_index].start < end {
        let seg_start = segments[seg_index].start.max(pos);
        let seg_end = segments[seg_index].end.min(end);
        if seg_start < seg_end {
            let mut atom: Option<(usize, usize, bool)> = None;
            for (offset, ch) in text[seg_start..seg_end].char_indices() {
                if ch == SOFT_HYPHEN {
                    continue;
                }
                let byte = seg_start + offset;
                let char_end = byte + ch.len_utf8();
                let is_ws = ch.is_whitespace();
                match atom {
                    Some((atom_start, _, atom_ws)) if atom_ws == is_ws => {
                        atom = Some((atom_start, char_end, atom_ws));
                    }
                    Some((atom_start, atom_end, atom_ws)) => {
                        visit(atom_start, atom_end, &segments[seg_index].style, atom_ws);
                        atom = Some((byte, char_end, is_ws));
                    }
                    None => atom = Some((byte, char_end, is_ws)),
                }
            }
            if let Some((atom_start, atom_end, atom_ws)) = atom {
                visit(atom_start, atom_end, &segments[seg_index].style, atom_ws);
            }
        }
        seg_index += 1;
        pos = pos.max(seg_end);
    }
}

/// Context needed to measure and lay out text at one scale.
struct StyleCtx<'a> {
    text: &'a str,
    segments: &'a [StyleSeg],
    /// Sanitized base font size at scale `1.0`.
    base_font: f32,
    /// Sanitized base line-height factor (paragraph-level; run factors are ignored).
    base_factor: f32,
    /// Paragraph transition gap in points (`space_after + space_before` of the base style).
    paragraph_gap: f32,
    /// Font scale applied to base and run sizes (`1.0` for unsized layouts / flow).
    scale: f32,
    /// Whether English (US) dictionary hyphenation is enabled for the frame being laid out.
    hyphenate: bool,
    measurer: &'a dyn RichTextMeasurer,
}

impl StyleCtx<'_> {
    fn scaled_base_font(&self) -> f32 {
        self.base_font * self.scale
    }

    /// Clone a base-scale style and apply the font scale. Only `font_size` changes.
    fn scaled_style(&self, style: &TextStyle) -> TextStyle {
        let mut scaled = style.clone();
        scaled.font_size *= self.scale;
        scaled.tracking_pt *= self.scale;
        scaled.word_spacing_pt *= self.scale;
        scaled.baseline_shift_pt *= self.scale;
        scaled
    }
}

fn tracking_extra(text: &str, tracking: f32) -> f32 {
    if !tracking.is_finite() || tracking == 0.0_f32 {
        return 0.0_f32;
    }
    let count = text.chars().count();
    tracking * count.saturating_sub(1) as f32
}

fn word_spacing_extra(text: &str, spacing: f32) -> f32 {
    if !spacing.is_finite() || spacing == 0.0_f32 {
        return 0.0_f32;
    }
    spacing * text.chars().filter(|ch| *ch == ' ').count() as f32
}

/// Measure one span text in `style` at the context's current scale.
fn measure_at_scale(ctx: &StyleCtx<'_>, text: &str, style: &TextStyle) -> f32 {
    let base = if ctx.scale == 1.0 {
        kerning_aware_measure(ctx.measurer, text, style)
    } else {
        let scaled = ctx.scaled_style(style);
        kerning_aware_measure(ctx.measurer, text, &scaled)
    };
    let tracking = if ctx.scale == 1.0 {
        style.tracking_pt
    } else {
        style.tracking_pt * ctx.scale
    };
    let word_spacing = if ctx.scale == 1.0 {
        style.word_spacing_pt
    } else {
        style.word_spacing_pt * ctx.scale
    };
    base + tracking_extra(text, tracking) + word_spacing_extra(text, word_spacing)
}

/// Measure the visible content of a source range, summing per atom (style/word/whitespace segment).
fn measure_range(ctx: &StyleCtx<'_>, start: usize, end: usize) -> f32 {
    let mut total = 0.0_f32;
    visit_atoms(
        ctx.text,
        ctx.segments,
        start,
        end,
        |atom_start, atom_end, style, _| {
            let visible = strip_soft_hyphens(&ctx.text[atom_start..atom_end]);
            total += measure_at_scale(ctx, visible.as_ref(), style);
        },
    );
    total
}

/// Width of the inserted hyphen in the style of the prefix's last visible character.
fn measure_hyphen(ctx: &StyleCtx<'_>, style: &TextStyle) -> f32 {
    measure_at_scale(ctx, VISIBLE_HYPHEN, style)
}

// ===========================================================================
// Hyphenation
// ===========================================================================

/// Embedded English (US) Knuth–Liang dictionary, loaded once per process.
fn english_us_hyphenator() -> Option<&'static Standard> {
    static ENGLISH_US: OnceLock<Option<Standard>> = OnceLock::new();
    ENGLISH_US
        .get_or_init(|| Standard::from_embedded(Language::EnglishUS).ok())
        .as_ref()
}

/// A chosen hyphenation break inside a word fragment.
#[derive(Clone, Copy, Debug)]
struct HyphenBreak {
    /// End of the source prefix that stays on the current line (for a soft hyphen: the shy byte).
    prefix_end: usize,
    /// Raw source offset where the remainder starts (after a soft hyphen, or `prefix_end`).
    resume: usize,
}

/// Choose the longest hyphenation prefix of the fragment `pos..word_end` that fits with a visible
/// hyphen appended, or `None` to fall back to character breaking.
///
/// Soft hyphens win over the dictionary. A word containing soft hyphens is never dictionary-
/// hyphenated; if none of its soft-hyphen breaks fit, the caller character-breaks it. Dictionary
/// hyphenation requires an all-alphabetic fragment of at least five characters, breaks only with
/// at least two characters on each side, and is only attempted when the word has not fit an empty
/// line. Every returned break consumes at least one visible character, guaranteeing progress.
fn find_hyphen_break(
    ctx: &StyleCtx<'_>,
    pos: usize,
    word_end: usize,
    col_width: f32,
) -> Option<HyphenBreak> {
    if pos >= word_end {
        return None;
    }
    let visible_start = first_visible_byte(ctx.text, pos, word_end)?;
    let fragment = &ctx.text[visible_start..word_end];

    if fragment.contains(SOFT_HYPHEN) {
        // Explicit author breaks take priority; the crate's own hyphenator follows the same rule.
        let shy_len = SOFT_HYPHEN.len_utf8();
        let candidates: Vec<usize> = fragment
            .match_indices(SOFT_HYPHEN)
            .map(|(offset, _)| visible_start + offset)
            .collect();
        for &shy_pos in candidates.iter().rev() {
            let Some(last_byte) = last_visible_byte(ctx.text, pos, shy_pos) else {
                continue;
            };
            let resume = shy_pos + shy_len;
            // The suffix must contain a visible character (or the "break" would be zero-width).
            if first_visible_byte(ctx.text, resume, word_end).is_none() {
                continue;
            }
            let Some(last_style) = style_at_byte(ctx.segments, last_byte) else {
                continue;
            };
            let prefix_width = measure_range(ctx, pos, shy_pos);
            if prefix_width + measure_hyphen(ctx, last_style) <= col_width + EPS {
                return Some(HyphenBreak {
                    prefix_end: shy_pos,
                    resume,
                });
            }
        }
        return None;
    }

    if !ctx.hyphenate {
        return None;
    }
    if fragment.chars().count() < HYPHENATE_MIN_ALPHA_CHARS {
        return None;
    }
    if !fragment.chars().all(|ch| ch.is_alphabetic()) {
        return None;
    }
    let dictionary = english_us_hyphenator()?;
    let mut opportunities = dictionary.hyphenate(fragment).breaks;
    opportunities.sort_unstable();
    for &offset in opportunities.iter().rev() {
        if offset == 0 || offset >= fragment.len() || !fragment.is_char_boundary(offset) {
            continue;
        }
        let prefix_chars = fragment[..offset].chars().count();
        let suffix_chars = fragment[offset..].chars().count();
        if prefix_chars < HYPHENATE_MIN_PREFIX_CHARS || suffix_chars < HYPHENATE_MIN_SUFFIX_CHARS {
            continue;
        }
        let prefix_end = visible_start + offset;
        let Some(last_byte) = last_visible_byte(ctx.text, pos, prefix_end) else {
            continue;
        };
        let Some(last_style) = style_at_byte(ctx.segments, last_byte) else {
            continue;
        };
        let prefix_width = measure_range(ctx, pos, prefix_end);
        if prefix_width + measure_hyphen(ctx, last_style) <= col_width + EPS {
            return Some(HyphenBreak {
                prefix_end,
                resume: prefix_end,
            });
        }
    }
    None
}

/// Longest character-boundary prefix of `pos..word_end` that fits `col_width` on its own line.
///
/// Soft hyphens are skipped (they never render). A first visible glyph wider than the column is
/// returned alone so layout always makes progress. The result is strictly greater than `pos` and
/// never exceeds `word_end`.
fn longest_char_prefix(ctx: &StyleCtx<'_>, pos: usize, word_end: usize, col_width: f32) -> usize {
    let mut first_visible_end: Option<usize> = None;
    let mut best: Option<usize> = None;
    for (offset, ch) in ctx.text[pos..word_end].char_indices() {
        if ch == SOFT_HYPHEN {
            continue;
        }
        let char_end = pos + offset + ch.len_utf8();
        if first_visible_end.is_none() {
            first_visible_end = Some(char_end);
        }
        if measure_range(ctx, pos, char_end) <= col_width + EPS {
            best = Some(char_end);
        } else {
            break;
        }
    }
    best.or(first_visible_end).unwrap_or(word_end)
}

// ===========================================================================
// Wrapping
// ===========================================================================

/// A line produced by wrapping: a source range plus the continuation metadata needed to emit it
/// and to resume flow. The displayed text may drop soft hyphens, and `append_hyphen` inserts a
/// visible hyphen at the end; `raw_end` never includes the inserted glyph.
#[derive(Clone, Copy, Debug)]
struct WrappedLine {
    raw_start: usize,
    raw_end: usize,
    append_hyphen: bool,
    resume: usize,
    is_last_in_paragraph: bool,
}

/// A line currently being assembled, as a contiguous source range.
#[derive(Clone, Copy, Debug)]
struct RawLine {
    start: usize,
    end: usize,
}

/// One visible word and the source gap that precedes it.
#[derive(Clone, Copy, Debug)]
struct WordToken {
    /// Start of the whitespace/invisible gap before the word (paragraph start for the first word;
    /// previous word's visible end otherwise).
    gap_start: usize,
    /// First visible byte of the word.
    word_start: usize,
    /// One past the last visible byte of the word (trailing soft hyphens excluded).
    word_end: usize,
}

/// Tokenizer for one paragraph fragment: yields visible words and their preceding gaps.
///
/// Soft-hyphen-only non-whitespace runs have no visible characters and merge into the gap, so they
/// can never create a zero-width word/line. A paragraph with no visible words yields no tokens.
struct WordTokens<'a> {
    text: &'a str,
    pos: usize,
    end: usize,
    gap_start: usize,
}

impl<'a> WordTokens<'a> {
    fn new(text: &'a str, start: usize, end: usize) -> Self {
        Self {
            text,
            pos: start,
            end,
            gap_start: start,
        }
    }
}

impl Iterator for WordTokens<'_> {
    type Item = WordToken;

    fn next(&mut self) -> Option<WordToken> {
        while self.pos < self.end {
            let ch = self.text[self.pos..self.end].chars().next()?;
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
                continue;
            }
            let run_start = self.pos;
            self.pos += ch.len_utf8();
            while self.pos < self.end {
                let next = self.text[self.pos..self.end].chars().next()?;
                if next.is_whitespace() {
                    break;
                }
                self.pos += next.len_utf8();
            }
            let run_end = self.pos;

            // Visible bounds of the run: ignore leading/trailing soft hyphens.
            let mut word_start: Option<usize> = None;
            let mut word_end: Option<usize> = None;
            for (offset, c) in self.text[run_start..run_end].char_indices() {
                if c == SOFT_HYPHEN {
                    continue;
                }
                if word_start.is_none() {
                    word_start = Some(run_start + offset);
                }
                word_end = Some(run_start + offset + c.len_utf8());
            }
            if let (Some(start), Some(end)) = (word_start, word_end) {
                let token = WordToken {
                    gap_start: self.gap_start,
                    word_start: start,
                    word_end: end,
                };
                // Trailing soft hyphens of this run fall into the gap before the next word.
                self.gap_start = end;
                return Some(token);
            }
            // Invisible run (soft hyphens only): stays part of the surrounding gap.
        }
        None
    }
}

/// Append a line if the budget allows; `false` means the line cap was reached (caller signals
/// truncation and leaves the last emitted line's `resume` pointing at the unprocessed content).
fn push_wrapped(out: &mut Vec<WrappedLine>, limit: usize, line: WrappedLine) -> bool {
    if out.len() >= limit {
        false
    } else {
        out.push(line);
        true
    }
}

/// Place a word on an otherwise empty line, hyphenating or character-breaking while it does not
/// fit. Emits complete lines and leaves the final fitting remainder in `current`; returns `false`
/// only when the line budget is exhausted (the previous line's `resume` then points at the next
/// unprocessed break position).
#[allow(clippy::too_many_arguments)]
fn place_word_on_empty_line(
    ctx: &StyleCtx<'_>,
    word_start: usize,
    word_end: usize,
    col_width: f32,
    current: &mut Option<RawLine>,
    out: &mut Vec<WrappedLine>,
    limit: usize,
) -> bool {
    let mut pos = word_start;
    loop {
        if measure_range(ctx, pos, word_end) <= col_width + EPS {
            *current = Some(RawLine {
                start: pos,
                end: word_end,
            });
            return true;
        }
        if let Some(hyph) = find_hyphen_break(ctx, pos, word_end, col_width) {
            debug_assert!(hyph.resume > pos && hyph.resume < word_end);
            if !push_wrapped(
                out,
                limit,
                WrappedLine {
                    raw_start: pos,
                    raw_end: hyph.prefix_end,
                    append_hyphen: true,
                    resume: hyph.resume,
                    is_last_in_paragraph: false,
                },
            ) {
                return false;
            }
            if hyph.resume >= word_end {
                // Defensive: a valid break always leaves visible suffix content.
                *current = None;
                return true;
            }
            pos = hyph.resume;
            continue;
        }
        let chunk_end = longest_char_prefix(ctx, pos, word_end, col_width);
        if chunk_end <= pos || chunk_end >= word_end {
            *current = Some(RawLine {
                start: pos,
                end: word_end,
            });
            return true;
        }
        if !push_wrapped(
            out,
            limit,
            WrappedLine {
                raw_start: pos,
                raw_end: chunk_end,
                append_hyphen: false,
                resume: chunk_end,
                is_last_in_paragraph: false,
            },
        ) {
            return false;
        }
        pos = chunk_end;
    }
}

/// Wrap one paragraph fragment `p_start..p_end` (already stripped of any trailing `\r`), appending
/// lines to `out` until the fragment is complete or the budget is exhausted. `resume_after` is the
/// byte offset following the paragraph's newline (or `p_end` for the final paragraph). Returns
/// `true` when the fragment was fully processed, `false` when stopped by the line budget.
#[allow(clippy::too_many_arguments)]
fn wrap_paragraph_fragment(
    ctx: &StyleCtx<'_>,
    p_start: usize,
    p_end: usize,
    resume_after: usize,
    col_width: f32,
    out: &mut Vec<WrappedLine>,
    limit: usize,
) -> bool {
    if out.len() >= limit {
        return false;
    }
    let mut current: Option<RawLine> = None;
    let mut first_token = true;

    for token in WordTokens::new(ctx.text, p_start, p_end) {
        if first_token {
            first_token = false;
            // Leading whitespace is preserved only when it fits together with the first word.
            if measure_range(ctx, token.gap_start, token.word_end) <= col_width + EPS {
                current = Some(RawLine {
                    start: token.gap_start,
                    end: token.word_end,
                });
            } else if !place_word_on_empty_line(
                ctx,
                token.word_start,
                token.word_end,
                col_width,
                &mut current,
                out,
                limit,
            ) {
                return false;
            }
            continue;
        }

        // Defensive: a word fragment can never be fully consumed by hyphenation, so at this point a
        // previous word always left a current line. If it somehow did not, drop the gap and place
        // the word on an empty line.
        if current.is_none() {
            if !place_word_on_empty_line(
                ctx,
                token.word_start,
                token.word_end,
                col_width,
                &mut current,
                out,
                limit,
            ) {
                return false;
            }
            continue;
        }

        let line = current.unwrap_or(RawLine {
            start: token.word_start,
            end: token.word_start,
        });
        if measure_range(ctx, line.start, token.word_end) <= col_width + EPS {
            current = Some(RawLine {
                start: line.start,
                end: token.word_end,
            });
            continue;
        }

        // The word does not fit: flush the current line and drop the separator at the boundary.
        if !push_wrapped(
            out,
            limit,
            WrappedLine {
                raw_start: line.start,
                raw_end: line.end,
                append_hyphen: false,
                resume: token.word_start,
                is_last_in_paragraph: false,
            },
        ) {
            return false;
        }
        current = None;
        if !place_word_on_empty_line(
            ctx,
            token.word_start,
            token.word_end,
            col_width,
            &mut current,
            out,
            limit,
        ) {
            return false;
        }
    }

    match current {
        Some(line) => push_wrapped(
            out,
            limit,
            WrappedLine {
                raw_start: line.start,
                raw_end: line.end,
                append_hyphen: false,
                resume: resume_after,
                is_last_in_paragraph: true,
            },
        ),
        None => push_wrapped(
            out,
            limit,
            WrappedLine {
                raw_start: p_end,
                raw_end: p_end,
                append_hyphen: false,
                resume: resume_after,
                is_last_in_paragraph: true,
            },
        ),
    }
}

/// Locate the end of the paragraph starting at `from`: returns `(paragraph_end, newline_len)`.
/// A trailing `\r` before `\n` is excluded from the paragraph and counted as part of the newline.
fn find_paragraph_end(text: &str, from: usize) -> (usize, usize) {
    match text[from..].find('\n') {
        Some(relative) => {
            let newline = from + relative;
            let carriage =
                usize::from(newline > from && text.as_bytes().get(newline - 1) == Some(&b'\r'));
            (newline - carriage, 1 + carriage)
        }
        None => (text.len(), 0),
    }
}

/// Lines wrapped from the remaining story at one scale, plus whether the cap cut the story short.
struct WrapOutcome {
    lines: Vec<WrappedLine>,
    truncated: bool,
}

/// Wrap the story from `start_offset` into at most `limit` lines.
///
/// Paragraphs are processed through the final trailing empty paragraph after a final newline. When
/// the budget is hit, `truncated` is true and the last produced line's `resume` points at the next
/// unprocessed content (the last emitted line always carries the resume of the next line).
fn wrap_remaining(
    ctx: &StyleCtx<'_>,
    start_offset: usize,
    col_width: f32,
    limit: usize,
) -> WrapOutcome {
    let text = ctx.text;
    if start_offset >= text.len() || limit == 0 {
        return WrapOutcome {
            lines: Vec::new(),
            truncated: start_offset < text.len(),
        };
    }
    let mut lines: Vec<WrappedLine> = Vec::new();
    let mut pos = start_offset.min(text.len());
    let mut truncated = false;
    loop {
        if lines.len() >= limit {
            truncated = true;
            break;
        }
        let (paragraph_end, newline_len) = find_paragraph_end(text, pos);
        let completed = wrap_paragraph_fragment(
            ctx,
            pos,
            paragraph_end,
            paragraph_end + newline_len,
            col_width,
            &mut lines,
            limit,
        );
        if !completed {
            truncated = true;
            break;
        }
        if newline_len == 0 {
            break;
        }
        // Continue even when `pos == text.len()`: the newline just consumed opens a trailing empty
        // paragraph, which must be laid out as one empty line.
        pos = paragraph_end + newline_len;
    }
    WrapOutcome { lines, truncated }
}

// ===========================================================================
// Line heights and placement
// ===========================================================================

/// Line box height: base factor × the largest font size on the line (base and every span style).
fn line_height_for(ctx: &StyleCtx<'_>, raw_start: usize, raw_end: usize) -> f32 {
    let mut max_font = ctx.scaled_base_font();
    if raw_start < raw_end {
        visit_atoms(
            ctx.text,
            ctx.segments,
            raw_start,
            raw_end,
            |_, _, style, _| {
                let font = style.font_size * ctx.scale;
                if font.is_finite() && font > max_font {
                    max_font = font;
                }
            },
        );
    }
    let height = ctx.base_factor * max_font;
    if height.is_finite() && height > MIN_LINE_HEIGHT_PT {
        height
    } else {
        MIN_LINE_HEIGHT_PT
    }
}

/// Vertical offset of a column's block inside the content height.
fn vertical_shift(align: VerticalAlign, content_h: f32, used_h: f32) -> f32 {
    let free = (content_h - used_h).max(0.0);
    match align {
        VerticalAlign::Top => 0.0,
        VerticalAlign::Center => free * 0.5,
        VerticalAlign::Bottom => free,
    }
}

/// Single-frame placement: every wrapped line is placed; lines that do not fit continue below the
/// frame in the last column.
struct FullPlacement {
    /// Per wrapped line: `(column, y within the content box)`.
    slots: Vec<Option<(usize, f32)>>,
    /// True when at least one line did not fit the columns/content height.
    overflow: bool,
}

/// Per-wrapped-line vertical gap before the line (0 for continuation lines and for the first line
/// of a frame chunk). A gap applies at a paragraph transition: the previous wrapped line must be
/// the last line of its paragraph. Placement drops the gap when the new line starts a new column
/// (see [`place_full`] / [`place_flow_prefix`]).
fn paragraph_gaps(wrapped: &[WrappedLine], paragraph_gap: f32) -> Vec<f32> {
    let mut gaps = vec![0.0_f32; wrapped.len()];
    if paragraph_gap > 0.0 && paragraph_gap.is_finite() {
        for index in 1..wrapped.len() {
            if wrapped[index - 1].is_last_in_paragraph {
                gaps[index] = paragraph_gap;
            }
        }
    }
    gaps
}

/// Place all wrapped lines, allowing overflow to continue in the last column.
///
/// `gaps[index]` is the paragraph transition gap immediately above line `index`. A gap is consumed
/// only when the line continues a column that already holds content; when the line instead starts
/// a new column (or a new frame) the gap is dropped, matching the non-rendered top-of-column rule.
/// Overflow lines below the frame keep the gap because they continue the last column. For
/// zero-gap input this is the historical placement algorithm, unchanged.
fn place_full(heights: &[f32], gaps: &[f32], content_h: f32, columns: usize) -> FullPlacement {
    let cols = resolved_columns(columns);
    let mut slots: Vec<Option<(usize, f32)>> = vec![None; heights.len()];
    let mut overflow = false;
    let mut column = 0usize;
    let mut used = 0.0_f32;
    // Once overflow starts, all remaining lines are stacked in the last column.
    let mut overflow_cursor: Option<f32> = None;
    let gap_at = |index: usize| gaps.get(index).copied().unwrap_or(0.0).max(0.0);

    for (index, &height) in heights.iter().enumerate() {
        if let Some(y) = overflow_cursor {
            let gap = if y > 0.0 { gap_at(index) } else { 0.0 };
            let start = y + gap;
            slots[index] = Some((cols - 1, start));
            overflow_cursor = Some(start + height);
            continue;
        }
        let gap = if used > 0.0 { gap_at(index) } else { 0.0 };
        if used + gap + height <= content_h + EPS {
            slots[index] = Some((column, used + gap));
            used += gap + height;
        } else if column + 1 < cols && height <= content_h + EPS {
            // Start the next column; the current column keeps its unused bottom space.
            column += 1;
            used = height;
            slots[index] = Some((column, 0.0));
        } else {
            // A line taller than the content height cannot fit any column; or the last column is
            // full. Overflow continues in the last column, below whatever fits there (the last
            // column is empty when jumping over columns, so the cursor starts at 0).
            overflow = true;
            let start_y = if column + 1 == cols && used > 0.0 {
                used + gap
            } else {
                0.0
            };
            slots[index] = Some((cols - 1, start_y));
            overflow_cursor = Some(start_y + height);
        }
    }
    FullPlacement { slots, overflow }
}

/// Linked-frame placement: only a prefix of the wrapped lines that fits is placed.
struct FlowPlacement {
    /// `(wrapped line index, column, y within the content box)` in reading order.
    slots: Vec<(usize, usize, f32)>,
    /// Index of the first wrapped line that did not fit, if any.
    stop_index: Option<usize>,
}

/// Place as many leading wrapped lines as fit; stop at the first line that cannot be placed.
///
/// `gaps` has the same meaning as in [`place_full`]: a paragraph gap counts toward the capacity of
/// the column the line is already in, and is dropped when the line moves to a new column or flows
/// to the next frame.
fn place_flow_prefix(
    heights: &[f32],
    gaps: &[f32],
    content_h: f32,
    columns: usize,
) -> FlowPlacement {
    let cols = resolved_columns(columns);
    let mut slots: Vec<(usize, usize, f32)> = Vec::new();
    let mut column = 0usize;
    let mut used = 0.0_f32;
    let gap_at = |index: usize| gaps.get(index).copied().unwrap_or(0.0).max(0.0);
    for (index, &height) in heights.iter().enumerate() {
        let gap = if used > 0.0 { gap_at(index) } else { 0.0 };
        if used + gap + height <= content_h + EPS {
            slots.push((index, column, used + gap));
            used += gap + height;
        } else if column + 1 < cols && height <= content_h + EPS {
            // Move to the next column when the line fits an empty one; otherwise it cannot be
            // placed in this frame at all (a taller frame may still take it) and flow stops.
            column += 1;
            used = height;
            slots.push((index, column, 0.0));
        } else {
            return FlowPlacement {
                slots,
                stop_index: Some(index),
            };
        }
    }
    FlowPlacement {
        slots,
        stop_index: None,
    }
}

/// A line chosen for emission in a frame.
#[derive(Clone, Copy, Debug)]
struct EmittedLine {
    wrapped_index: usize,
    column: usize,
    y_within: f32,
    /// Left edge of the horizontal interval the line is aligned/justified within (frame-local).
    /// For layouts without wrap obstacles this is the column's left edge.
    align_x: f32,
    /// Width of the alignment/justification interval. For layouts without wrap obstacles this is
    /// the column width.
    align_w: f32,
}

// ===========================================================================
// Rich line construction (spans, alignment, justification)
// ===========================================================================

/// Build one [`RichLine`] including final span positions, alignment and justification.
///
/// The line's natural width is the sum of its atom widths (the same segmentation used while
/// wrapping). Whitespace runs are separate spans so justified lines can widen the gaps. `Justified`
/// stretches non-last-in-paragraph lines with at least one inter-word gap; the extra space is
/// distributed evenly across the gaps and the last gap absorbs floating-point residue so the line
/// ends at the column's right edge. Lines that are last in their paragraph, have no gaps, or already
/// fill the column are left-aligned under `Justified`. `Center`/`Right` align the natural width
/// inside the column without clamping over-wide lines (matching the historical canvas behaviour).
#[allow(clippy::too_many_arguments)]
fn build_rich_line(
    ctx: &StyleCtx<'_>,
    wrapped: &WrappedLine,
    height: f32,
    column: usize,
    y: f32,
    col_x: f32,
    col_w: f32,
    align: HorizontalAlign,
) -> RichLine {
    let mut atoms: Vec<(RichSpan, bool)> = Vec::new();
    visit_atoms(
        ctx.text,
        ctx.segments,
        wrapped.raw_start,
        wrapped.raw_end,
        |atom_start, atom_end, style, is_whitespace| {
            let visible = strip_soft_hyphens(&ctx.text[atom_start..atom_end]).into_owned();
            if visible.is_empty() {
                return;
            }
            let scaled = ctx.scaled_style(style);
            if (scaled.tracking_pt.abs() > f32::EPSILON && visible.chars().count() > 1)
                || !scaled.kerning_enabled
            {
                let chars: Vec<char> = visible.chars().collect();
                for (index, ch) in chars.iter().enumerate() {
                    let text = ch.to_string();
                    let mut width = sanitized_measure(ctx.measurer, &text, &scaled);
                    if index + 1 < chars.len() {
                        width += scaled.tracking_pt;
                    }
                    if *ch == ' ' {
                        width += scaled.word_spacing_pt;
                    }
                    atoms.push((
                        RichSpan {
                            text,
                            style: scaled.clone(),
                            x: 0.0,
                            width,
                        },
                        is_whitespace,
                    ));
                }
            } else {
                let width = sanitized_measure(ctx.measurer, &visible, &scaled)
                    + tracking_extra(&visible, scaled.tracking_pt)
                    + word_spacing_extra(&visible, scaled.word_spacing_pt);
                atoms.push((
                    RichSpan {
                        text: visible,
                        style: scaled,
                        x: 0.0,
                        width,
                    },
                    is_whitespace,
                ));
            }
        },
    );

    let mut natural_width: f32 = atoms.iter().map(|(span, _)| span.width).sum();
    if wrapped.append_hyphen {
        // The inserted hyphen inherits the style of the prefix's last visible character, which is
        // the last atom (hyphenation never breaks after whitespace).
        let mut hyphen_span: Option<RichSpan> = None;
        if let Some((last_span, is_whitespace)) = atoms.last_mut() {
            if !*is_whitespace {
                let hyphen_width =
                    sanitized_measure(ctx.measurer, VISIBLE_HYPHEN, &last_span.style);
                let tracking = last_span.style.tracking_pt;
                if tracking.abs() > f32::EPSILON {
                    last_span.width += tracking;
                    natural_width += tracking;
                    hyphen_span = Some(RichSpan {
                        text: VISIBLE_HYPHEN.to_string(),
                        style: last_span.style.clone(),
                        x: 0.0,
                        width: hyphen_width,
                    });
                } else {
                    last_span.text.push_str(VISIBLE_HYPHEN);
                    last_span.width += hyphen_width;
                }
                natural_width += hyphen_width;
            }
        }
        if let Some(span) = hyphen_span {
            atoms.push((span, false));
        }
    }
    if !natural_width.is_finite() || natural_width < 0.0 {
        natural_width = 0.0;
    }

    // Inter-word whitespace gaps: maximal runs of whitespace spans, excluding leading whitespace
    // and any (defensive) trailing whitespace run with no word after it.
    let mut gaps: Vec<Vec<usize>> = Vec::new();
    let mut cursor_index = 0usize;
    while cursor_index < atoms.len() {
        if atoms[cursor_index].1 {
            let group_start = cursor_index;
            while cursor_index < atoms.len() && atoms[cursor_index].1 {
                cursor_index += 1;
            }
            if group_start > 0 && cursor_index < atoms.len() {
                gaps.push((group_start..cursor_index).collect());
            }
        } else {
            cursor_index += 1;
        }
    }

    let extra = (col_w - natural_width).max(0.0);
    let stretch = align == HorizontalAlign::Justified
        && !wrapped.is_last_in_paragraph
        && !gaps.is_empty()
        && extra > EPS;

    let (x0, line_width) = if stretch {
        let gap_count = gaps.len() as f32;
        let mut additions = vec![0.0_f32; atoms.len()];
        let mut remaining = extra;
        for (gap_index, group) in gaps.iter().enumerate() {
            let add = if gap_index + 1 == gaps.len() {
                remaining
            } else {
                (extra / gap_count).min(remaining).max(0.0)
            };
            remaining = (remaining - add).max(0.0);
            if let Some(&last_span_index) = group.last() {
                additions[last_span_index] += add;
            }
        }
        // If rounding left a sliver of extra space, put it on the last gap so the right edge meets
        // the column edge as closely as f32 permits.
        if remaining > 0.0 {
            if let Some(&last_span_index) = gaps.last().and_then(|group| group.last()) {
                additions[last_span_index] += remaining;
            }
        }
        let mut x = col_x;
        for (span_index, (span, _)) in atoms.iter_mut().enumerate() {
            span.width += additions[span_index];
            span.x = x;
            x += span.width;
        }
        (col_x, (x - col_x).max(0.0))
    } else {
        let origin = match align {
            HorizontalAlign::Left => col_x,
            HorizontalAlign::Center => col_x + (col_w - natural_width) * 0.5,
            HorizontalAlign::Right => col_x + (col_w - natural_width),
            // Last-in-paragraph / no-gap / already-full lines are left-aligned under Justified.
            HorizontalAlign::Justified => col_x,
        };
        let mut x = origin;
        for (span, _) in atoms.iter_mut() {
            span.x = x;
            x += span.width;
        }
        (origin, (x - origin).max(0.0))
    };

    let spans: Vec<RichSpan> = atoms.into_iter().map(|(span, _)| span).collect();
    let (source_start, source_end) = if wrapped.raw_start >= wrapped.raw_end {
        // Empty paragraph line: the newline position (or text.len() for a trailing empty paragraph).
        (wrapped.raw_start, wrapped.raw_start)
    } else {
        let start = first_visible_byte(ctx.text, wrapped.raw_start, wrapped.raw_end)
            .unwrap_or(wrapped.raw_start);
        let end = last_visible_byte(ctx.text, wrapped.raw_start, wrapped.raw_end)
            .map(|byte| char_end_at(ctx.text, byte))
            .unwrap_or(wrapped.raw_end);
        (start, end)
    };

    RichLine {
        spans,
        x: x0,
        y,
        width: line_width,
        height,
        column,
        is_last_in_paragraph: wrapped.is_last_in_paragraph,
        source_start,
        source_end,
        source_resume: wrapped.resume,
    }
}

/// Per-column vertical shift from the emitted lines, then build each [`RichLine`] with final
/// geometry. Lines are emitted in the order given by `emitted` (reading order).
#[allow(clippy::too_many_arguments)]
fn build_frame_lines(
    ctx: &StyleCtx<'_>,
    geo: &FrameGeometry,
    align: HorizontalAlign,
    vertical_align: VerticalAlign,
    wrapped: &[WrappedLine],
    heights: &[f32],
    emitted: &[EmittedLine],
) -> Vec<RichLine> {
    let mut column_used = vec![0.0_f32; geo.cols];
    for line in emitted {
        let column = line.column.min(geo.cols - 1);
        if let Some(&height) = heights.get(line.wrapped_index) {
            // A line's top already includes any paragraph transition gap consumed above it, so the
            // column's used height is its deepest bottom. With zero spacing (and no vertical
            // skips) this equals the historical sum of line heights bit-for-bit.
            column_used[column] = column_used[column].max(line.y_within + height);
        }
    }
    let shifts: Vec<f32> = column_used
        .iter()
        .map(|&used| vertical_shift(vertical_align, geo.content_h, used))
        .collect();
    build_frame_lines_with_shifts(ctx, geo, align, wrapped, heights, emitted, &shifts)
}

/// Same as [`build_frame_lines`] but with the per-column vertical shifts already resolved (used by
/// the wrap-obstacle engine, whose column extents include vertical gaps skipped around obstacles
/// and therefore cannot be recomputed from line heights alone).
#[allow(clippy::too_many_arguments)]
fn build_frame_lines_with_shifts(
    ctx: &StyleCtx<'_>,
    geo: &FrameGeometry,
    align: HorizontalAlign,
    wrapped: &[WrappedLine],
    heights: &[f32],
    emitted: &[EmittedLine],
    shifts: &[f32],
) -> Vec<RichLine> {
    let mut lines: Vec<RichLine> = Vec::with_capacity(emitted.len());
    for line in emitted {
        let Some(wrapped_line) = wrapped.get(line.wrapped_index) else {
            continue;
        };
        let Some(&height) = heights.get(line.wrapped_index) else {
            continue;
        };
        let column = line.column.min(geo.cols - 1);
        let y = geo.pad[0] + shifts.get(column).copied().unwrap_or(0.0) + line.y_within;
        lines.push(build_rich_line(
            ctx,
            wrapped_line,
            height,
            column,
            y,
            line.align_x,
            line.align_w,
            align,
        ));
    }
    lines
}

// ===========================================================================
// Frame geometry
// ===========================================================================

/// Sanitized frame geometry used by the layout machinery.
#[derive(Clone, Copy, Debug)]
struct FrameGeometry {
    pad: [f32; 4],
    content_h: f32,
    cols: usize,
    gutter: f32,
    col_w: f32,
}

impl FrameGeometry {
    fn from_spec(spec: &FlowFrameSpec) -> Self {
        let pad = spec.padding();
        let cols = spec.resolved_columns();
        let gutter = spec.column_gutter();
        let content_w = spec.content_width();
        let content_h = spec.content_height();
        let usable = (content_w - gutter * (cols.saturating_sub(1) as f32)).max(0.0);
        let col_w = (usable / cols as f32).max(0.0);
        Self {
            pad,
            content_h,
            cols,
            gutter,
            col_w,
        }
    }

    fn column_x(&self, column: usize) -> f32 {
        let col = column.min(self.cols.saturating_sub(1));
        self.pad[3] + col as f32 * (self.col_w + self.gutter)
    }

    /// Horizontal interval available to a line of `column`: the normal column content interval, or
    /// the signed first-line interval when `first_line` is true.
    ///
    /// * Positive indents move the left edge right, keep the column's right edge and never shrink
    ///   the interval below `min(col_w, MIN_FIRST_LINE_WIDTH_PT)`.
    /// * Negative indents move the left edge left: column 0 may use the frame's left padding down
    ///   to frame-local `0`; later columns clamp to their own left edge. The right edge is fixed.
    fn line_interval(&self, column: usize, first_line: bool, indent: f32) -> (f32, f32) {
        let col = column.min(self.cols.saturating_sub(1));
        let col_x = self.column_x(col);
        let col_right = col_x + self.col_w;
        if !first_line || indent == 0.0 || self.col_w <= EPS {
            return (col_x, col_right);
        }
        if indent > 0.0 {
            let min_width = self.col_w.min(MIN_FIRST_LINE_WIDTH_PT);
            let max_left = (col_right - min_width).max(col_x);
            ((col_x + indent).min(max_left), col_right)
        } else {
            // Hanging: use the frame's left padding in column 0, never another column's space.
            let left_limit = if col == 0 { 0.0 } else { col_x };
            ((col_x + indent).max(left_limit), col_right)
        }
    }
}

/// Geometry of the single caret line an editor should show for a story with **no text at all**.
///
/// The committed engine emits no [`RichLine`]s for an empty story (there is nothing to paint), so
/// the inline editor synthesizes the first-line geometry from the frame spec: padding, first-line
/// indent, horizontal alignment and vertical alignment, using the sanitized base line height.
/// Empty text is never auto-shrunk, so the base font size is used even when `spec.auto_shrink` is
/// set. For multi-column frames this is the first line of column 0 (where an empty story starts).
/// Returns `None` when the position would depend on line-band-specific wrap obstacles or when the
/// content width is unusable; callers keep their legacy editor fallback in those cases.
/// Artistic/no-wrap frames use the same empty first line.
pub fn empty_story_line(base: &TextStyle, spec: &FlowFrameSpec) -> Option<RichLine> {
    if spec
        .wrap_obstacles
        .iter()
        .any(|obstacle| obstacle.sanitized().is_some())
    {
        return None;
    }
    let geo = FrameGeometry::from_spec(spec);
    if !geo.col_w.is_finite() || geo.col_w <= EPS {
        return None;
    }
    // An empty first paragraph line uses the same first-line interval as a non-empty paragraph.
    let (align_x, align_right) = geo.line_interval(0, true, spec.first_line_indent());
    let align_w = (align_right - align_x).max(0.0);
    let clean = sanitize_base_style(base);
    let mut height = clean.font_size * clean.line_height_factor;
    if !height.is_finite() || height <= MIN_LINE_HEIGHT_PT {
        height = MIN_LINE_HEIGHT_PT;
    }
    let x = match base.align {
        HorizontalAlign::Left | HorizontalAlign::Justified => align_x,
        HorizontalAlign::Center => align_x + align_w * 0.5,
        HorizontalAlign::Right => align_x + align_w,
    };
    let y = geo.pad[0] + vertical_shift(spec.vertical_align, geo.content_h, height);
    if !(x.is_finite() && y.is_finite() && height.is_finite()) {
        return None;
    }
    Some(RichLine {
        spans: Vec::new(),
        x,
        y,
        width: 0.0,
        height,
        column: 0,
        is_last_in_paragraph: true,
        source_start: 0,
        source_end: 0,
        source_resume: 0,
    })
}

/// Wrapping width for one frame: the column width, or infinity when automatic wrapping is
/// disabled. `f32::INFINITY` makes every finite word/span fit, so the wrapper emits one line per
/// explicit paragraph without hyphenating or character-breaking.
fn wrap_width(frame: &FlowFrameSpec, geo: &FrameGeometry) -> f32 {
    if frame.no_wrap {
        f32::INFINITY
    } else {
        geo.col_w
    }
}

// ===========================================================================
// Text wrap around obstacles
// ===========================================================================
//
// The historical engine wraps the whole story first (into lines of constant column width) and
// places the lines afterwards. Obstacles make the available width depend on each line's vertical
// position, so the wrap-aware engine below interleaves wrapping and placement:
//
// 1. A [`LineCursor`] produces one wrapped line at a time (same break/hyphenation rules as the
//    batch wrapper, and bit-identical output for a fixed width).
// 2. For the candidate line the engine computes the available horizontal interval(s) of the
//    column at that line's vertical band. If the line's actual height (which depends on the
//    styles it contains) exceeds the probe height, the line is re-wrapped with a taller probe;
//    the probe height only ever grows, so the final band is at least the line's real band and the
//    line can never overlap an obstacle's exclusion band.
// 3. If no interval is wide enough (or a Jump obstacle intersects the band) the line is pushed
//    down to the bottom of the earliest blocking obstacle. If a whole column is blocked the line
//    flows to the next column (or overflows below the frame in the last column).
// 4. Each line is aligned/justified inside its chosen interval (not the full column).
// 5. Vertical alignment is a fixed point: the pass runs with per-column shifts, then the shifts
//    are recomputed from the pass's column extents and the pass repeats (bounded), so a
//    Center/Bottom aligned frame still avoids obstacles at the shifted positions.
//
// Documented limits: each wrapped line uses one contiguous interval. `BothSides` exposes both
// sides but a single line cannot be split across the object, so the interval is chosen according
// to alignment (left/justified -> leftmost, right -> rightmost, center -> nearest the column
// center); `LargestGap` always takes the widest interval. Tight/Contour only tighten Ellipse /
// Circle shapes (chord extents); images (alpha ignored), text frames, tables and other shapes
// use their bounds. Rotated obstacles are represented by their rotated AABB.

/// Maximum number of fixed-point passes used to settle per-column vertical alignment.
const MAX_WRAP_SHIFT_PASSES: usize = 8;
/// Tolerance for considering a vertical-alignment shift settled (points).
const WRAP_SHIFT_EPS: f32 = 0.01;
/// Tolerance for vertical-band overlap tests (points).
const WRAP_BAND_EPS: f32 = 0.001;

fn sanitized_obstacles(obstacles: &[WrapObstacle]) -> Vec<WrapObstacle> {
    obstacles
        .iter()
        .filter_map(|obstacle| obstacle.sanitized())
        .collect()
}

/// Subtract the half-open x range `ex0..ex1` from sorted, disjoint intervals.
fn subtract_x_interval(intervals: &mut Vec<(f32, f32)>, ex0: f32, ex1: f32) {
    if ex1 <= ex0 {
        return;
    }
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(intervals.len() + 1);
    for &(a, b) in intervals.iter() {
        if ex1 <= a || ex0 >= b {
            out.push((a, b));
            continue;
        }
        if ex0 > a {
            out.push((a, ex0));
        }
        if ex1 < b {
            out.push((ex1, b));
        }
    }
    *intervals = out;
}

/// Horizontal exclusion of an ellipse obstacle at a vertical band (frame-local points).
///
/// The ellipse is the axis-aligned ellipse inscribed in the obstacle bounds. Wrap distances extend
/// its vertical semi-axis (top/bottom) and add horizontal margins (left/right). The widest chord
/// inside the line's vertical band is used, so a line whose band only clips the top of the ellipse
/// gets a narrower exclusion. Returns `None` when the band misses the silhouette.
fn ellipse_x_exclusion(
    obstacle: &WrapObstacle,
    band_top: f32,
    band_bottom: f32,
) -> Option<(f32, f32)> {
    let rx = obstacle.width * 0.5;
    let ry = obstacle.height * 0.5;
    if rx <= EPS || ry <= EPS {
        return None;
    }
    let cx = obstacle.x + rx;
    let cy = obstacle.y + ry;
    // The chord is widest at the band sample closest to the ellipse's centre line.
    let probe = cy.clamp(band_top, band_bottom);
    let limit = if probe <= cy {
        ry + obstacle.top_pt
    } else {
        ry + obstacle.bottom_pt
    };
    if limit <= EPS {
        return None;
    }
    let ratio = (probe - cy).abs() / limit;
    if ratio >= 1.0 {
        return None;
    }
    let half = rx * (1.0 - ratio * ratio).max(0.0).sqrt();
    if !half.is_finite() || half <= 0.0 {
        return None;
    }
    let ex0 = cx - half - obstacle.left_pt;
    let ex1 = cx + half + obstacle.right_pt;
    (ex1 > ex0).then_some((ex0, ex1))
}

/// Available horizontal intervals for one line band in a column, plus the earliest frame-local y
/// at which a blocked line can resume.
#[derive(Clone, Debug, Default)]
struct BandAvailability {
    intervals: Vec<(f32, f32)>,
    /// At least one `LargestGap` obstacle intersects the band.
    prefer_largest_gap: bool,
    /// Minimum bottom (frame-local, distances applied) of obstacles intersecting the band.
    next_y: Option<f32>,
}

/// Compute the x intervals of `line_x..line_x + line_w` available to a line whose frame-local
/// vertical band is `band_top..band_bottom`. The horizontal range is the normal column interval or
/// a first-line interval shifted by `FlowFrameSpec::first_line_indent_pt`; obstacles are subtracted
/// from (and clipped to) that range exactly like a normal line.
fn available_band(
    obstacles: &[WrapObstacle],
    line_x: f32,
    line_w: f32,
    band_top: f32,
    band_bottom: f32,
) -> BandAvailability {
    let line_right = line_x + line_w;
    let mut out = BandAvailability {
        intervals: if line_w > EPS {
            vec![(line_x, line_right)]
        } else {
            Vec::new()
        },
        prefer_largest_gap: false,
        next_y: None,
    };
    if line_w <= EPS {
        return out;
    }
    for obstacle in obstacles {
        let vertical_top = obstacle.y - obstacle.top_pt;
        let vertical_bottom = obstacle.y + obstacle.height + obstacle.bottom_pt;
        if !(band_bottom > vertical_top + WRAP_BAND_EPS
            && band_top < vertical_bottom - WRAP_BAND_EPS)
        {
            continue;
        }
        // An obstacle whose (distance-expanded) bounds are horizontally outside this column has no
        // effect on it, including for Jump (which otherwise blocks the full band).
        let bounds_left = obstacle.x - obstacle.left_pt;
        let bounds_right = obstacle.x + obstacle.width + obstacle.right_pt;
        if bounds_right <= line_x + EPS || bounds_left >= line_right - EPS {
            continue;
        }
        out.next_y = Some(match out.next_y {
            Some(existing) => existing.min(vertical_bottom),
            None => vertical_bottom,
        });
        if obstacle.mode == TextWrapMode::Jump {
            out.intervals.clear();
            continue;
        }
        let exclusion = match (obstacle.mode, obstacle.shape) {
            (TextWrapMode::Tight | TextWrapMode::Contour, WrapShape::Ellipse) => {
                ellipse_x_exclusion(obstacle, band_top, band_bottom)
            }
            _ => Some((bounds_left, bounds_right)),
        };
        let Some((ex0, ex1)) = exclusion else {
            continue;
        };
        // An obstacle horizontally outside this column has no effect on it.
        if ex1 <= line_x + EPS || ex0 >= line_right - EPS {
            continue;
        }
        match obstacle.side {
            TextWrapSide::BothSides => subtract_x_interval(&mut out.intervals, ex0, ex1),
            TextWrapSide::LargestGap => {
                subtract_x_interval(&mut out.intervals, ex0, ex1);
                out.prefer_largest_gap = true;
            }
            TextWrapSide::LeftSide => {
                out.intervals = out
                    .intervals
                    .iter()
                    .filter_map(|&(a, b)| {
                        let new_b = b.min(ex0);
                        (new_b - a > EPS).then_some((a, new_b))
                    })
                    .collect();
            }
            TextWrapSide::RightSide => {
                out.intervals = out
                    .intervals
                    .iter()
                    .filter_map(|&(a, b)| {
                        let new_a = a.max(ex1);
                        (b - new_a > EPS).then_some((new_a, b))
                    })
                    .collect();
            }
        }
    }
    out.intervals.retain_mut(|(a, b)| {
        *a = a.max(line_x);
        *b = b.min(line_right);
        *b - *a > EPS
    });
    out
}

/// Choose the interval for one line. `LargestGap` takes the widest interval; otherwise the
/// alignment picks among intervals split by `BothSides` obstacles (left/justified: leftmost,
/// right: rightmost, center: nearest the column center, ties widest then leftmost).
fn choose_interval(
    intervals: &[(f32, f32)],
    prefer_largest_gap: bool,
    align: HorizontalAlign,
    line_x: f32,
    line_w: f32,
) -> Option<(f32, f32)> {
    if intervals.is_empty() {
        return None;
    }
    if intervals.len() == 1 {
        return Some(intervals[0]);
    }
    if prefer_largest_gap {
        let mut best = intervals[0];
        for &interval in &intervals[1..] {
            if interval.1 - interval.0 > best.1 - best.0 + EPS {
                best = interval;
            }
        }
        return Some(best);
    }
    match align {
        HorizontalAlign::Left | HorizontalAlign::Justified => Some(intervals[0]),
        HorizontalAlign::Right => intervals.last().copied(),
        HorizontalAlign::Center => {
            let center = line_x + line_w * 0.5;
            let mut best = intervals[0];
            for &interval in &intervals[1..] {
                let best_center = (best.0 + best.1) * 0.5;
                let interval_center = (interval.0 + interval.1) * 0.5;
                let best_dist = (best_center - center).abs();
                let dist = (interval_center - center).abs();
                let better = dist + EPS < best_dist
                    || ((dist - best_dist).abs() <= EPS
                        && (interval.1 - interval.0) > (best.1 - best.0) + EPS);
                if better {
                    best = interval;
                }
            }
            Some(best)
        }
    }
}

/// Widest of the (already filtered) available intervals; ties prefer the leftmost.
fn widest_interval(intervals: &[(f32, f32)]) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32)> = None;
    for &interval in intervals {
        match best {
            Some(current) if interval.1 - interval.0 <= current.1 - current.0 + EPS => {}
            _ => best = Some(interval),
        }
    }
    best
}

/// Natural rendered width of a wrapped line, including an inserted hyphen when present.
fn wrapped_content_width(ctx: &StyleCtx<'_>, wrapped: &WrappedLine) -> f32 {
    let mut width = measure_range(ctx, wrapped.raw_start, wrapped.raw_end);
    if wrapped.append_hyphen {
        if let Some(byte) = last_visible_byte(ctx.text, wrapped.raw_start, wrapped.raw_end) {
            if let Some(style) = style_at_byte(ctx.segments, byte) {
                width += measure_hyphen(ctx, style);
            }
        }
    }
    if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    }
}

/// Sanitized base line height (same formula as [`line_height_for`] on an empty range).
fn base_line_height(ctx: &StyleCtx<'_>) -> f32 {
    let height = ctx.base_factor * ctx.scaled_base_font();
    if height.is_finite() && height > MIN_LINE_HEIGHT_PT {
        height
    } else {
        MIN_LINE_HEIGHT_PT
    }
}

/// Upper bound on any line height in this layout (base + every style segment), used to bound the
/// height-probe loop.
fn story_max_line_height(ctx: &StyleCtx<'_>) -> f32 {
    let mut max_font = ctx.scaled_base_font();
    for segment in ctx.segments {
        let font = segment.style.font_size * ctx.scale;
        if font.is_finite() && font > max_font {
            max_font = font;
        }
    }
    let height = ctx.base_factor * max_font;
    if height.is_finite() && height > MIN_LINE_HEIGHT_PT {
        height
    } else {
        MIN_LINE_HEIGHT_PT
    }
}

/// Incremental story cursor used by the wrap-aware engine. Produces the same lines as the batch
/// wrapper when the width is constant, while letting the caller probe a different width for each
/// line (and discard/re-wrap the line by restoring a copy of the cursor).
#[derive(Clone, Copy, Debug)]
struct LineCursor {
    /// Next byte within the current paragraph to search for a word.
    pos: usize,
    /// End of the current paragraph (excluding `\r`/`\n`).
    para_end: usize,
    /// Byte offset after the paragraph's newline (or `para_end` at story end).
    resume_after: usize,
    /// True while the paragraph has not emitted a line yet.
    first_line: bool,
    /// True once the whole story (including trailing empty paragraphs) has been produced.
    finished: bool,
}

impl LineCursor {
    fn new(text: &str) -> Self {
        if text.is_empty() {
            return Self {
                pos: 0,
                para_end: 0,
                resume_after: 0,
                first_line: false,
                finished: true,
            };
        }
        Self::start_paragraph(text, 0)
    }

    fn at_offset(text: &str, offset: usize, first_line: bool) -> Self {
        let offset = offset.min(text.len());
        if offset >= text.len() {
            let trailing_paragraph = text.ends_with('\n');
            return Self {
                pos: offset,
                para_end: offset,
                resume_after: offset,
                first_line: trailing_paragraph,
                finished: !trailing_paragraph,
            };
        }
        let (para_end, newline_len) = find_paragraph_end(text, offset);
        Self {
            pos: offset,
            para_end,
            resume_after: para_end + newline_len,
            first_line,
            finished: false,
        }
    }

    fn start_paragraph(text: &str, start: usize) -> Self {
        let (para_end, newline_len) = find_paragraph_end(text, start);
        Self {
            pos: start,
            para_end,
            resume_after: para_end + newline_len,
            first_line: true,
            finished: false,
        }
    }

    fn finish_paragraph(&mut self, text: &str) {
        if self.resume_after > self.para_end {
            *self = Self::start_paragraph(text, self.resume_after);
        } else {
            self.finished = true;
        }
    }
}

/// Result of placing one word on an empty line at a given width.
enum WordPlacement {
    /// The whole word fits and stays on the current line.
    Whole,
    /// A hyphenated or character-broken prefix fills the line; the word continues at `resume`.
    Break(WrappedLine),
}

/// Wrap one word that starts an empty line, mirroring [`place_word_on_empty_line`] for a single
/// emitted line.
fn place_word_on_empty_line_incremental(
    ctx: &StyleCtx<'_>,
    word_start: usize,
    word_end: usize,
    width: f32,
) -> WordPlacement {
    if measure_range(ctx, word_start, word_end) <= width + EPS {
        return WordPlacement::Whole;
    }
    if let Some(hyphen) = find_hyphen_break(ctx, word_start, word_end, width) {
        if hyphen.resume > word_start && hyphen.resume < word_end {
            return WordPlacement::Break(WrappedLine {
                raw_start: word_start,
                raw_end: hyphen.prefix_end,
                append_hyphen: true,
                resume: hyphen.resume,
                is_last_in_paragraph: false,
            });
        }
    }
    let chunk_end = longest_char_prefix(ctx, word_start, word_end, width);
    if chunk_end <= word_start || chunk_end >= word_end {
        return WordPlacement::Whole;
    }
    WordPlacement::Break(WrappedLine {
        raw_start: word_start,
        raw_end: chunk_end,
        append_hyphen: false,
        resume: chunk_end,
        is_last_in_paragraph: false,
    })
}

/// Produce the next wrapped line at `width`, advancing `cursor`. Returns `None` only when the
/// cursor is finished (no more story content).
fn next_wrapped_line(
    ctx: &StyleCtx<'_>,
    cursor: &mut LineCursor,
    width: f32,
) -> Option<WrappedLine> {
    if cursor.finished {
        return None;
    }
    let text = ctx.text;
    let para_end = cursor.para_end;
    let mut first_token = true;
    let mut current: Option<RawLine> = None;

    for token in WordTokens::new(text, cursor.pos, para_end) {
        if first_token {
            first_token = false;
            // Leading whitespace is preserved only on the paragraph's first line and only when it
            // fits together with the first word.
            if cursor.first_line
                && measure_range(ctx, token.gap_start, token.word_end) <= width + EPS
            {
                current = Some(RawLine {
                    start: token.gap_start,
                    end: token.word_end,
                });
                continue;
            }
            match place_word_on_empty_line_incremental(ctx, token.word_start, token.word_end, width)
            {
                WordPlacement::Whole => {
                    current = Some(RawLine {
                        start: token.word_start,
                        end: token.word_end,
                    });
                    continue;
                }
                WordPlacement::Break(line) => {
                    cursor.pos = line.resume;
                    cursor.first_line = false;
                    return Some(line);
                }
            }
        }

        // Defensive: every word placed on an empty line leaves the line or emits it above.
        let Some(line) = current else {
            match place_word_on_empty_line_incremental(ctx, token.word_start, token.word_end, width)
            {
                WordPlacement::Whole => {
                    current = Some(RawLine {
                        start: token.word_start,
                        end: token.word_end,
                    });
                    continue;
                }
                WordPlacement::Break(line) => {
                    cursor.pos = line.resume;
                    cursor.first_line = false;
                    return Some(line);
                }
            }
        };

        if measure_range(ctx, line.start, token.word_end) <= width + EPS {
            current = Some(RawLine {
                start: line.start,
                end: token.word_end,
            });
            continue;
        }
        // Flush the current line and drop the separator at the wrap boundary.
        cursor.pos = token.word_start;
        cursor.first_line = false;
        return Some(WrappedLine {
            raw_start: line.start,
            raw_end: line.end,
            append_hyphen: false,
            resume: token.word_start,
            is_last_in_paragraph: false,
        });
    }

    match current {
        Some(line) => {
            let resume_after = cursor.resume_after;
            cursor.finish_paragraph(text);
            Some(WrappedLine {
                raw_start: line.start,
                raw_end: line.end,
                append_hyphen: false,
                resume: resume_after,
                is_last_in_paragraph: true,
            })
        }
        None => {
            if cursor.first_line {
                // Empty paragraph (including a trailing empty paragraph after a final newline).
                let para_end = cursor.para_end;
                let resume_after = cursor.resume_after;
                cursor.finish_paragraph(text);
                Some(WrappedLine {
                    raw_start: para_end,
                    raw_end: para_end,
                    append_hyphen: false,
                    resume: resume_after,
                    is_last_in_paragraph: true,
                })
            } else {
                None
            }
        }
    }
}

/// One wrapped line placed at a content-box y in a column (no column transition yet).
#[derive(Clone, Copy, Debug)]
struct LineAttempt {
    wrapped: WrappedLine,
    height: f32,
    /// Content-box y (frame padding and vertical shift excluded).
    y_within: f32,
    /// Left edge of the line's chosen interval (frame-local).
    x: f32,
    /// Width of the line's chosen interval.
    width: f32,
}

enum LineAttemptResult {
    Line(LineAttempt),
    /// The cursor is finished: no more text.
    Exhausted,
    /// No interval could be found and no push-down target exists.
    Blocked,
}

/// Wrap the next line for a column at content-box y `start_y`, avoiding obstacles. On success the
/// cursor is advanced past the wrapped line; on `Exhausted` it is finished; on `Blocked` it is
/// unchanged. The height-probe loop only grows the band, so the returned line's actual height never
/// exceeds the band its interval was computed for.
#[allow(clippy::too_many_arguments)]
fn wrap_line_in_column(
    ctx: &StyleCtx<'_>,
    cursor: &mut LineCursor,
    obstacles: &[WrapObstacle],
    geo: &FrameGeometry,
    frame: &FlowFrameSpec,
    column: usize,
    start_y: f32,
    shift: f32,
    align: HorizontalAlign,
    story_max_h: f32,
) -> LineAttemptResult {
    let col = column.min(geo.cols.saturating_sub(1));
    let full_width = geo.col_w;
    // Whether the next line opens a paragraph decides its horizontal interval: the first line of a
    // paragraph uses the signed first-line indent, every other line uses the normal column.
    let first_line = cursor.first_line;
    let (line_x, line_right) = geo.line_interval(col, first_line, frame.first_line_indent());
    let line_width = (line_right - line_x).max(0.0);
    let start_y = if start_y.is_finite() {
        start_y.max(0.0)
    } else {
        0.0
    };

    // Artistic text never auto-wraps, and frames without a usable column width keep the historical
    // zero-width behavior; neither wraps around obstacles.
    if obstacles.is_empty() || frame.no_wrap || full_width <= EPS {
        let width = if frame.no_wrap {
            f32::INFINITY
        } else {
            line_width
        };
        let mut trial = *cursor;
        let Some(wrapped) = next_wrapped_line(ctx, &mut trial, width) else {
            *cursor = trial;
            return if cursor.finished {
                LineAttemptResult::Exhausted
            } else {
                LineAttemptResult::Blocked
            };
        };
        *cursor = trial;
        let height = line_height_for(ctx, wrapped.raw_start, wrapped.raw_end);
        return LineAttemptResult::Line(LineAttempt {
            wrapped,
            height,
            y_within: start_y,
            x: line_x,
            width: line_width,
        });
    }

    let pad_top = geo.pad[0];
    let mut y = start_y;
    let max_pushes = obstacles.len().saturating_mul(2).saturating_add(8);
    let mut pushes = 0usize;
    loop {
        if !y.is_finite() {
            return LineAttemptResult::Blocked;
        }
        let mut attempt_h = base_line_height(ctx);
        let mut wraps = 0usize;
        let mut prefer_widest = false;
        loop {
            let band_top = pad_top + shift + y;
            let band_bottom = band_top + attempt_h;
            let availability = available_band(obstacles, line_x, line_width, band_top, band_bottom);
            let chosen = if prefer_widest {
                widest_interval(&availability.intervals)
            } else {
                choose_interval(
                    &availability.intervals,
                    availability.prefer_largest_gap,
                    align,
                    line_x,
                    line_width,
                )
            };
            let Some((interval_x, interval_right)) = chosen else {
                // No usable interval at this y: jump below the earliest blocking obstacle.
                let Some(next_frame_y) = availability.next_y else {
                    return LineAttemptResult::Blocked;
                };
                let next_y = next_frame_y - pad_top - shift;
                y = if next_y.is_finite() {
                    next_y.max(y + 0.001)
                } else {
                    y + 1.0
                };
                pushes += 1;
                if pushes > max_pushes {
                    return LineAttemptResult::Blocked;
                }
                break;
            };
            let interval_w = (interval_right - interval_x).max(0.0);
            let mut trial = *cursor;
            let Some(wrapped) = next_wrapped_line(ctx, &mut trial, interval_w) else {
                *cursor = trial;
                return if cursor.finished {
                    LineAttemptResult::Exhausted
                } else {
                    LineAttemptResult::Blocked
                };
            };
            let actual_h = line_height_for(ctx, wrapped.raw_start, wrapped.raw_end);
            if actual_h > attempt_h + EPS {
                // The line contains taller text than the probe assumed: widen the probed band and
                // re-wrap. The band only grows, so the final interval is at least as restrictive as
                // the one the accepted content was wrapped for.
                attempt_h = if story_max_h.is_finite() && story_max_h >= actual_h {
                    story_max_h
                } else {
                    actual_h
                };
                prefer_widest = false;
                wraps += 1;
                if wraps > 128 {
                    // Height is bounded by story_max_h, so this is only a floating-point escape.
                    *cursor = trial;
                    return LineAttemptResult::Line(LineAttempt {
                        wrapped,
                        height: actual_h,
                        y_within: y,
                        x: interval_x,
                        width: interval_w,
                    });
                }
                continue;
            }
            // A single glyph wider than the interval must not spill into the obstacle. Retry with
            // the widest available interval, and if even that is too narrow skip below the blocker.
            let content_width = wrapped_content_width(ctx, &wrapped);
            if content_width > interval_w + EPS {
                let full_column = interval_x <= line_x + EPS && interval_right >= line_right - EPS;
                // A glyph wider than the whole column keeps the historical behavior of sitting
                // alone on its line; there is no obstacle band in the way for this interval.
                if !full_column {
                    if !prefer_widest {
                        if let Some((widest_x, widest_right)) =
                            widest_interval(&availability.intervals)
                        {
                            if widest_right - widest_x > interval_w + EPS {
                                prefer_widest = true;
                                continue;
                            }
                        }
                    }
                    let Some(next_frame_y) = availability.next_y else {
                        return LineAttemptResult::Blocked;
                    };
                    let next_y = next_frame_y - pad_top - shift;
                    y = if next_y.is_finite() {
                        next_y.max(y + 0.001)
                    } else {
                        y + 1.0
                    };
                    pushes += 1;
                    if pushes > max_pushes {
                        return LineAttemptResult::Blocked;
                    }
                    break;
                }
            }
            *cursor = trial;
            return LineAttemptResult::Line(LineAttempt {
                wrapped,
                height: actual_h,
                y_within: y,
                x: interval_x,
                width: interval_w,
            });
        }
    }
}

/// One wrap-aware single-frame pass with fixed per-column vertical shifts.
#[allow(clippy::too_many_arguments)]
fn single_frame_wrap_pass(
    ctx: &StyleCtx<'_>,
    frame: &FlowFrameSpec,
    geo: &FrameGeometry,
    obstacles: &[WrapObstacle],
    shifts: &[f32],
    align: HorizontalAlign,
    story_max_h: f32,
) -> (Vec<RichLine>, Vec<f32>, bool) {
    let cols = geo.cols;
    let mut cursor = LineCursor::new(ctx.text);
    let mut wrapped: Vec<WrappedLine> = Vec::new();
    let mut heights: Vec<f32> = Vec::new();
    let mut emitted: Vec<EmittedLine> = Vec::new();
    let mut column_used = vec![0.0_f32; cols];
    let mut column = 0usize;
    let mut used = 0.0_f32;
    let mut overflow_mode = false;
    let mut overflow_cursor = 0.0_f32;
    let mut overflow = false;
    let shift_for = |col: usize| shifts.get(col).copied().unwrap_or(0.0);

    while !cursor.finished && emitted.len() < MAX_RICH_TOTAL_LINES {
        if overflow_mode {
            let last = cols - 1;
            // Overflow lines continue the last column, so a paragraph transition keeps its gap
            // (unless the last column is still empty).
            let gap = if overflow_cursor > 0.0 && cursor.first_line {
                ctx.paragraph_gap
            } else {
                0.0
            };
            let result = wrap_line_in_column(
                ctx,
                &mut cursor,
                obstacles,
                geo,
                frame,
                last,
                overflow_cursor + gap,
                shift_for(last),
                align,
                story_max_h,
            );
            match result {
                LineAttemptResult::Line(attempt) => {
                    let index = wrapped.len();
                    wrapped.push(attempt.wrapped);
                    heights.push(attempt.height);
                    let bottom = attempt.y_within + attempt.height;
                    overflow_cursor = bottom;
                    column_used[last] = bottom;
                    emitted.push(EmittedLine {
                        wrapped_index: index,
                        column: last,
                        y_within: attempt.y_within,
                        align_x: attempt.x,
                        align_w: attempt.width,
                    });
                    overflow = true;
                }
                LineAttemptResult::Exhausted => break,
                LineAttemptResult::Blocked => {
                    overflow = true;
                    break;
                }
            }
            continue;
        }

        let mut placed = false;
        let mut exhausted = false;
        let mut index = column;
        while index < cols {
            // A paragraph transition gap counts toward the current column's remaining capacity.
            // When the line moves to the next column the gap is dropped (top-of-column spacing is
            // suppressed), so the retry starts at the top of the new column.
            let gap = if index == column && used > 0.0 && cursor.first_line {
                ctx.paragraph_gap
            } else {
                0.0
            };
            let start_y = if index == column { used + gap } else { 0.0 };
            let before = cursor;
            let result = wrap_line_in_column(
                ctx,
                &mut cursor,
                obstacles,
                geo,
                frame,
                index,
                start_y,
                shift_for(index),
                align,
                story_max_h,
            );
            match result {
                LineAttemptResult::Line(attempt)
                    if attempt.y_within + attempt.height <= geo.content_h + EPS =>
                {
                    let wrapped_index = wrapped.len();
                    wrapped.push(attempt.wrapped);
                    heights.push(attempt.height);
                    column = index;
                    used = attempt.y_within + attempt.height;
                    column_used[index] = used;
                    emitted.push(EmittedLine {
                        wrapped_index,
                        column: index,
                        y_within: attempt.y_within,
                        align_x: attempt.x,
                        align_w: attempt.width,
                    });
                    placed = true;
                    break;
                }
                LineAttemptResult::Line(_) | LineAttemptResult::Blocked => {
                    // Does not fit this column (or cannot be placed here): try the next column.
                    cursor = before;
                }
                LineAttemptResult::Exhausted => {
                    exhausted = true;
                    break;
                }
            }
            index += 1;
        }
        if placed || exhausted {
            if exhausted {
                // The cursor is finished; the while condition exits.
                continue;
            }
            continue;
        }
        // Nothing fits in any remaining column: continue in the last column below the frame.
        overflow_cursor = if column == cols - 1 { used } else { 0.0 };
        column = cols - 1;
        overflow_mode = true;
        overflow = true;
    }

    let truncated = !cursor.finished;
    overflow = overflow || truncated;
    let lines =
        build_frame_lines_with_shifts(ctx, geo, align, &wrapped, &heights, &emitted, shifts);
    (lines, column_used, overflow)
}

/// Wrap-aware single-frame layout at one font size (no auto-shrink).
fn layout_single_frame_wrapping_at(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frame: &FlowFrameSpec,
    measurer: &dyn RichTextMeasurer,
    font_size: f32,
) -> RichFrameLayout {
    let geo = FrameGeometry::from_spec(frame);
    let ctx = single_frame_ctx(text, segments, base, frame, measurer, font_size);
    let obstacles = sanitized_obstacles(&frame.wrap_obstacles);
    let story_max_h = story_max_line_height(&ctx);
    let mut shifts = vec![0.0_f32; geo.cols];
    let mut last: Option<(Vec<RichLine>, bool)> = None;
    for _ in 0..MAX_WRAP_SHIFT_PASSES {
        let (lines, column_used, overflow) = single_frame_wrap_pass(
            &ctx,
            frame,
            &geo,
            &obstacles,
            &shifts,
            base.align,
            story_max_h,
        );
        let next_shifts: Vec<f32> = column_used
            .iter()
            .map(|&used| vertical_shift(frame.vertical_align, geo.content_h, used))
            .collect();
        let stable = shifts
            .iter()
            .zip(&next_shifts)
            .all(|(a, b)| (a - b).abs() <= WRAP_SHIFT_EPS);
        last = Some((lines, overflow));
        if stable {
            break;
        }
        shifts = next_shifts;
    }
    let (lines, overflow) = last.unwrap_or((Vec::new(), false));
    RichFrameLayout {
        lines,
        font_size: ctx.scaled_base_font(),
        overflow,
        has_more: overflow,
    }
}

/// Wrap-aware single-frame layout including auto-shrink (single-frame rules match the historical
/// engine: linked stories never auto-shrink).
fn layout_single_frame_wrapping(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frame: &FlowFrameSpec,
    measurer: &dyn RichTextMeasurer,
) -> RichFrameLayout {
    let base_font = base.font_size;
    let mut chosen = base_font;
    if frame.auto_shrink && !text.is_empty() {
        let min_font = MIN_AUTO_SHRINK_FONT_PT.min(base_font);
        if min_font < base_font {
            let at_base =
                layout_single_frame_wrapping_at(text, segments, base, frame, measurer, base_font);
            if at_base.overflow {
                let at_min = layout_single_frame_wrapping_at(
                    text, segments, base, frame, measurer, min_font,
                );
                if at_min.overflow {
                    chosen = min_font;
                } else {
                    let mut low = min_font;
                    let mut high = base_font;
                    while high - low > SHRINK_STOP_PT {
                        let mid = (low + high) * 0.5;
                        let layout = layout_single_frame_wrapping_at(
                            text, segments, base, frame, measurer, mid,
                        );
                        if layout.overflow {
                            high = mid;
                        } else {
                            low = mid;
                        }
                    }
                    chosen = low;
                }
            }
        }
    }
    layout_single_frame_wrapping_at(text, segments, base, frame, measurer, chosen)
}

#[allow(clippy::too_many_arguments)]
fn multi_frame_wrap_pass_from(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
    shifts_by_frame: &[Vec<f32>],
    start_offset: usize,
    initial_first_line: bool,
    initial_emitted_total: usize,
    has_following_frames: bool,
) -> (Vec<RichFrameLayout>, Vec<Vec<f32>>) {
    let total_frames = frames.len();
    let mut layouts: Vec<RichFrameLayout> = Vec::with_capacity(total_frames);
    let mut used_by_frame: Vec<Vec<f32>> = Vec::with_capacity(total_frames);
    let mut cursor = LineCursor::at_offset(text, start_offset, initial_first_line);
    let mut emitted_total = initial_emitted_total;

    for (frame_index, frame) in frames.iter().enumerate() {
        let is_last = frame_index + 1 == total_frames && !has_following_frames;
        let geo = FrameGeometry::from_spec(frame);
        let ctx = StyleCtx {
            text,
            segments,
            base_font: base.font_size,
            base_factor: base.line_height_factor,
            paragraph_gap: paragraph_spacing_gap_pt(base),
            scale: 1.0,
            hyphenate: frame.hyphenate,
            measurer,
        };
        let obstacles = sanitized_obstacles(&frame.wrap_obstacles);
        let story_max_h = story_max_line_height(&ctx);
        let shifts = shifts_by_frame
            .get(frame_index)
            .map(|values| values.as_slice())
            .unwrap_or(&[]);
        let shift_for = |col: usize| shifts.get(col).copied().unwrap_or(0.0);
        let mut wrapped: Vec<WrappedLine> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        let mut emitted: Vec<EmittedLine> = Vec::new();
        let mut column_used = vec![0.0_f32; geo.cols];
        let budget = MAX_RICH_TOTAL_LINES.saturating_sub(emitted_total);
        let mut column = 0usize;
        let mut used = 0.0_f32;
        let mut accepted = 0usize;
        let mut first_attempt: Option<LineAttempt> = None;

        if budget > 0 {
            while !cursor.finished && accepted < budget {
                let mut placed = false;
                let mut exhausted = false;
                let mut index = column;
                while index < geo.cols {
                    // Gap counts only while continuing the current column; a line retried in the
                    // next column (or the next frame) starts at the top without it.
                    let gap = if index == column && used > 0.0 && cursor.first_line {
                        ctx.paragraph_gap
                    } else {
                        0.0
                    };
                    let start_y = if index == column { used + gap } else { 0.0 };
                    let before = cursor;
                    let result = wrap_line_in_column(
                        &ctx,
                        &mut cursor,
                        &obstacles,
                        &geo,
                        frame,
                        index,
                        start_y,
                        shift_for(index),
                        base.align,
                        story_max_h,
                    );
                    match result {
                        LineAttemptResult::Line(attempt) => {
                            if accepted == 0 && column == 0 && index == 0 {
                                first_attempt = Some(attempt);
                            }
                            if attempt.y_within + attempt.height <= geo.content_h + EPS {
                                let wrapped_index = wrapped.len();
                                wrapped.push(attempt.wrapped);
                                heights.push(attempt.height);
                                column = index;
                                used = attempt.y_within + attempt.height;
                                column_used[index] = used;
                                emitted.push(EmittedLine {
                                    wrapped_index,
                                    column: index,
                                    y_within: attempt.y_within,
                                    align_x: attempt.x,
                                    align_w: attempt.width,
                                });
                                accepted += 1;
                                emitted_total += 1;
                                placed = true;
                                break;
                            }
                            cursor = before;
                        }
                        LineAttemptResult::Exhausted => {
                            exhausted = true;
                            break;
                        }
                        LineAttemptResult::Blocked => {
                            cursor = before;
                        }
                    }
                    index += 1;
                }
                if placed {
                    continue;
                }
                if exhausted {
                    continue;
                }
                // The line does not fit this frame; it flows to the next frame (or is overset on
                // the last frame).
                break;
            }
        }

        let has_more = !cursor.finished;
        let overflow: bool;
        if is_last {
            if accepted == 0 && has_more {
                // Nothing fits: expose the first wrapped line as an overset marker (at the y the
                // wrap engine actually produced, which may be pushed below a blocking obstacle).
                if let Some(attempt) = first_attempt {
                    let wrapped_index = wrapped.len();
                    wrapped.push(attempt.wrapped);
                    heights.push(attempt.height);
                    column_used[0] = attempt.y_within + attempt.height;
                    emitted.push(EmittedLine {
                        wrapped_index,
                        column: 0,
                        y_within: attempt.y_within,
                        align_x: attempt.x,
                        align_w: attempt.width,
                    });
                }
                overflow = true;
            } else {
                overflow = has_more;
            }
        } else {
            overflow = false;
        }

        let lines = build_frame_lines_with_shifts(
            &ctx, &geo, base.align, &wrapped, &heights, &emitted, shifts,
        );
        layouts.push(RichFrameLayout {
            lines,
            font_size: base.font_size,
            overflow,
            has_more,
        });
        used_by_frame.push(column_used);
    }
    (layouts, used_by_frame)
}

/// Wrap-aware linked-frame layout (auto-shrink ignored, matching the historical engine).
fn layout_multi_frame_wrapping(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
) -> Vec<RichFrameLayout> {
    layout_multi_frame_wrapping_from(text, segments, base, frames, measurer, 0, true, 0, false)
}

#[allow(clippy::too_many_arguments)]
fn layout_multi_frame_wrapping_from(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
    start_offset: usize,
    initial_first_line: bool,
    initial_emitted_total: usize,
    has_following_frames: bool,
) -> Vec<RichFrameLayout> {
    let mut shifts: Vec<Vec<f32>> = frames
        .iter()
        .map(|frame| vec![0.0_f32; FrameGeometry::from_spec(frame).cols])
        .collect();
    let mut last_layouts: Vec<RichFrameLayout> = Vec::new();
    for _ in 0..MAX_WRAP_SHIFT_PASSES {
        let (layouts, used_by_frame) = multi_frame_wrap_pass_from(
            text,
            segments,
            base,
            frames,
            measurer,
            &shifts,
            start_offset,
            initial_first_line,
            initial_emitted_total,
            has_following_frames,
        );
        let mut next_shifts: Vec<Vec<f32>> = Vec::with_capacity(frames.len());
        let mut stable = true;
        for (frame_index, frame) in frames.iter().enumerate() {
            let geo = FrameGeometry::from_spec(frame);
            let used = used_by_frame.get(frame_index);
            let next: Vec<f32> = (0..geo.cols)
                .map(|col| {
                    let used_h = used
                        .and_then(|values| values.get(col))
                        .copied()
                        .unwrap_or(0.0);
                    vertical_shift(frame.vertical_align, geo.content_h, used_h)
                })
                .collect();
            let previous = &shifts[frame_index];
            if previous.len() != next.len()
                || previous
                    .iter()
                    .zip(&next)
                    .any(|(a, b)| (a - b).abs() > WRAP_SHIFT_EPS)
            {
                stable = false;
            }
            next_shifts.push(next);
        }
        last_layouts = layouts;
        if stable {
            break;
        }
        shifts = next_shifts;
    }
    last_layouts
}

// ===========================================================================
// Single-frame layout (auto-shrink + full output)
// ===========================================================================

fn single_frame_ctx<'a>(
    text: &'a str,
    segments: &'a [StyleSeg],
    base: &TextStyle,
    frame: &FlowFrameSpec,
    measurer: &'a dyn RichTextMeasurer,
    font_size: f32,
) -> StyleCtx<'a> {
    StyleCtx {
        text,
        segments,
        base_font: base.font_size,
        base_factor: base.line_height_factor,
        paragraph_gap: paragraph_spacing_gap_pt(base),
        scale: font_size / base.font_size,
        hyphenate: frame.hyphenate,
        measurer,
    }
}

/// Whether a single-frame layout at `font_size` overflows (including truncation by the line cap).
/// Used by auto-shrink; mirrors the overflow decision of [`single_frame_layout_at`].
#[allow(clippy::too_many_arguments)]
fn single_frame_overflow_at(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frame: &FlowFrameSpec,
    geo: &FrameGeometry,
    measurer: &dyn RichTextMeasurer,
    font_size: f32,
) -> bool {
    let ctx = single_frame_ctx(text, segments, base, frame, measurer, font_size);
    let outcome = wrap_remaining(&ctx, 0, wrap_width(frame, geo), MAX_RICH_TOTAL_LINES);
    let heights: Vec<f32> = outcome
        .lines
        .iter()
        .map(|line| line_height_for(&ctx, line.raw_start, line.raw_end))
        .collect();
    let gaps = paragraph_gaps(&outcome.lines, ctx.paragraph_gap);
    let placement = place_full(&heights, &gaps, geo.content_h, geo.cols);
    placement.overflow || outcome.truncated
}

/// Complete single-frame layout at `font_size`: all wrapped lines are emitted (overflow lines
/// continue in the last column), with auto-shrink's chosen size applied to base and run fonts.
#[allow(clippy::too_many_arguments)]
fn single_frame_layout_at(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frame: &FlowFrameSpec,
    geo: &FrameGeometry,
    measurer: &dyn RichTextMeasurer,
    font_size: f32,
) -> RichFrameLayout {
    let ctx = single_frame_ctx(text, segments, base, frame, measurer, font_size);
    let outcome = wrap_remaining(&ctx, 0, wrap_width(frame, geo), MAX_RICH_TOTAL_LINES);
    let heights: Vec<f32> = outcome
        .lines
        .iter()
        .map(|line| line_height_for(&ctx, line.raw_start, line.raw_end))
        .collect();
    let gaps = paragraph_gaps(&outcome.lines, ctx.paragraph_gap);
    let placement = place_full(&heights, &gaps, geo.content_h, geo.cols);
    let emitted: Vec<EmittedLine> = outcome
        .lines
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let (column, y_within) = placement
                .slots
                .get(index)
                .copied()
                .flatten()
                .unwrap_or((0, 0.0));
            EmittedLine {
                wrapped_index: index,
                column,
                y_within,
                align_x: geo.column_x(column),
                align_w: geo.col_w,
            }
        })
        .collect();
    let lines = build_frame_lines(
        &ctx,
        geo,
        base.align,
        frame.vertical_align,
        &outcome.lines,
        &heights,
        &emitted,
    );
    let overflow = placement.overflow || outcome.truncated;
    RichFrameLayout {
        lines,
        font_size: ctx.scaled_base_font(),
        overflow,
        has_more: overflow,
    }
}

/// Lay out a single frame: auto-shrink (if requested) then the full single-frame output.
fn layout_single_frame(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frame: &FlowFrameSpec,
    measurer: &dyn RichTextMeasurer,
) -> RichFrameLayout {
    let geo = FrameGeometry::from_spec(frame);
    let base_font = base.font_size;
    let mut chosen = base_font;

    if frame.auto_shrink && !text.is_empty() {
        let min_font = MIN_AUTO_SHRINK_FONT_PT.min(base_font);
        if min_font < base_font
            && single_frame_overflow_at(text, segments, base, frame, &geo, measurer, base_font)
        {
            if single_frame_overflow_at(text, segments, base, frame, &geo, measurer, min_font) {
                // Even the smallest allowed size cannot fit the text.
                chosen = min_font;
            } else {
                let mut low = min_font;
                let mut high = base_font;
                while high - low > SHRINK_STOP_PT {
                    let mid = (low + high) * 0.5;
                    if single_frame_overflow_at(text, segments, base, frame, &geo, measurer, mid) {
                        high = mid;
                    } else {
                        low = mid;
                    }
                }
                chosen = low;
            }
        }
    }

    single_frame_layout_at(text, segments, base, frame, &geo, measurer, chosen)
}

// ===========================================================================
// Linked-frame auto-flow
// ===========================================================================

/// Number of trailing empty paragraphs currently pending (each is a zero-length line at
/// `text.len()`). They cannot be rediscovered by re-wrapping from `text.len()` because their
/// `source_resume` is also `text.len()`, so the flow loop carries their count explicitly.
fn pending_tail_line(text_len: usize) -> WrappedLine {
    WrappedLine {
        raw_start: text_len,
        raw_end: text_len,
        append_hyphen: false,
        resume: text_len,
        is_last_in_paragraph: true,
    }
}

/// Lay out a linked story across two or more frames.
///
/// Auto-shrink is ignored (base size). Each frame wraps only the remaining story for its own
/// width, emits only the lines that fit its columns, and passes the rest to the next frame. The
/// last frame reports overflow when text remains; a last frame that fits zero lines exposes the
/// first wrapped line as an overset marker.
fn layout_multi_frame(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
) -> Vec<RichFrameLayout> {
    layout_multi_frame_from(text, segments, base, frames, measurer, 0, 0)
}

#[allow(clippy::too_many_arguments)]
fn layout_multi_frame_from(
    text: &str,
    segments: &[StyleSeg],
    base: &TextStyle,
    frames: &[FlowFrameSpec],
    measurer: &dyn RichTextMeasurer,
    start_offset: usize,
    initial_emitted_total: usize,
) -> Vec<RichFrameLayout> {
    let total_frames = frames.len();
    let mut layouts: Vec<RichFrameLayout> = Vec::with_capacity(total_frames);
    // Raw story offset where the next frame starts (the previous frame's last `source_resume`).
    let mut offset = start_offset.min(text.len());
    // Trailing empty paragraphs at `text.len()` that still need to be produced (`offset` is then
    // `text.len()`); see `pending_tail_line`.
    let mut pending_tail = 0usize;
    let mut emitted_total = initial_emitted_total;

    for (frame_index, frame) in frames.iter().enumerate() {
        let is_last = frame_index + 1 == total_frames;
        let geo = FrameGeometry::from_spec(frame);
        let ctx = StyleCtx {
            text,
            segments,
            base_font: base.font_size,
            base_factor: base.line_height_factor,
            paragraph_gap: paragraph_spacing_gap_pt(base),
            scale: 1.0,
            hyphenate: frame.hyphenate,
            measurer,
        };
        let budget = MAX_RICH_TOTAL_LINES.saturating_sub(emitted_total);
        let mut tail_mode = false;

        // 1. Wrap the remaining story for this frame (or materialize pending trailing empties).
        let (wrapped, truncated) = if budget == 0 {
            (Vec::new(), offset < text.len() || pending_tail > 0)
        } else if offset >= text.len() {
            if pending_tail > 0 {
                tail_mode = true;
                let count = pending_tail.min(budget);
                let empty = pending_tail_line(text.len());
                (vec![empty; count], pending_tail > count)
            } else {
                (Vec::new(), false)
            }
        } else {
            let outcome = wrap_remaining(
                &ctx,
                offset.min(text.len()),
                wrap_width(frame, &geo),
                budget,
            );
            (outcome.lines, outcome.truncated)
        };

        // 2. Heights and placement.
        let heights: Vec<f32> = wrapped
            .iter()
            .map(|line| line_height_for(&ctx, line.raw_start, line.raw_end))
            .collect();
        let gaps = paragraph_gaps(&wrapped, ctx.paragraph_gap);
        let placement = place_flow_prefix(&heights, &gaps, geo.content_h, geo.cols);
        let mut emitted: Vec<EmittedLine> = placement
            .slots
            .iter()
            .map(|&(wrapped_index, column, y_within)| EmittedLine {
                wrapped_index,
                column,
                y_within,
                align_x: geo.column_x(column),
                align_w: geo.col_w,
            })
            .collect();
        let fit_remaining = placement.stop_index.is_some() || truncated;

        // 3. Decide overflow/has_more and the overset marker for the last frame.
        let overflow: bool;
        let has_more: bool;
        if is_last {
            if emitted.is_empty() && !wrapped.is_empty() {
                // Nothing fits: expose the first wrapped line at the top of column 0 as an overset
                // marker so callers can render/hit-test it and preflight can report it.
                emitted.push(EmittedLine {
                    wrapped_index: 0,
                    column: 0,
                    y_within: 0.0,
                    align_x: geo.column_x(0),
                    align_w: geo.col_w,
                });
            }
            let remaining = if wrapped.is_empty() {
                truncated || offset < text.len() || pending_tail > 0
            } else {
                fit_remaining || emitted.len() < wrapped.len() || truncated
            };
            overflow = remaining;
            has_more = remaining;
        } else {
            overflow = false;
            has_more = fit_remaining;
        }

        emitted_total += emitted.len();
        let lines = build_frame_lines(
            &ctx,
            &geo,
            base.align,
            frame.vertical_align,
            &wrapped,
            &heights,
            &emitted,
        );
        layouts.push(RichFrameLayout {
            lines,
            font_size: base.font_size,
            overflow,
            has_more,
        });

        if is_last {
            continue;
        }

        // 4. Advance the flow cursor only when lines were actually consumed.
        if emitted.is_empty() {
            // Nothing fit (or nothing remained): the next frame retries from the same offset.
            continue;
        }
        if !has_more {
            offset = text.len();
            pending_tail = 0;
            continue;
        }
        let last_wrapped_index = emitted.last().map(|line| line.wrapped_index).unwrap_or(0);
        let next_offset = wrapped
            .get(last_wrapped_index)
            .map(|line| line.resume)
            .unwrap_or(offset);
        let next_pending = if tail_mode {
            // Pending trailing empties that were not emitted stay pending for the next frame.
            pending_tail.saturating_sub(emitted.len())
        } else if let Some(stop_index) = placement.stop_index {
            // If the first unplaced line is a zero-length trailing empty paragraph, it cannot be
            // rediscovered by wrapping from text.len(); carry the count of unplaced trailing
            // empties forward explicitly.
            let stops_at_trailing_empty = next_offset == text.len()
                && stop_index < wrapped.len()
                && wrapped[stop_index].raw_start == text.len()
                && wrapped[stop_index].raw_end == text.len();
            if stops_at_trailing_empty {
                wrapped[stop_index..]
                    .iter()
                    .filter(|line| line.raw_start == text.len() && line.raw_end == text.len())
                    .count()
            } else {
                0
            }
        } else {
            // All wrapped lines were placed but the wrapper hit the line cap mid-story. The next
            // frame resumes from the last line's resume; unproduced trailing empties beyond the cap
            // are the documented limit of the safety cap.
            0
        };
        offset = next_offset;
        pending_tail = next_pending;
    }

    layouts
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        HorizontalAlign, ShadowEffect, TextStyle, TextWrapMode, TextWrapSettings, TextWrapSide,
        VerticalAlign,
    };
    use crate::text_layout::{layout_text, ApproxTextMeasurer, TextLayoutInput};

    /// Deterministic measurer used by most tests. 0.5em per character; 0.7em for bold; the
    /// fictional `"Wide"` family is 1.0em per character and `"Narrow"` is 0.25em. Spaces count as
    /// characters (so widths are additive and easy to predict).
    struct TestMeasurer;

    impl RichTextMeasurer for TestMeasurer {
        fn measure(&self, text: &str, style: &TextStyle) -> f32 {
            let em = match style.font_family.as_str() {
                "Wide" => 1.0_f32,
                "Narrow" => 0.25_f32,
                _ if style.bold => 0.7_f32,
                _ => 0.5_f32,
            };
            text.chars().count() as f32 * style.font_size * em
        }
    }

    fn measurer() -> TestMeasurer {
        TestMeasurer
    }

    fn base_style() -> TextStyle {
        TextStyle {
            font_size: 10.0,
            line_height_factor: 1.0,
            ..TextStyle::default()
        }
    }

    fn frame(width: f32, height: f32) -> FlowFrameSpec {
        FlowFrameSpec {
            width,
            height,
            padding_pt: [0.0; 4],
            columns: 1,
            column_gutter_pt: 0.0,
            vertical_align: VerticalAlign::Top,
            auto_shrink: false,
            hyphenate: false,
            no_wrap: false,
            wrap_obstacles: Vec::new(),
            first_line_indent_pt: 0.0,
        }
    }

    fn hyphen_frame(width: f32, height: f32) -> FlowFrameSpec {
        let mut spec = frame(width, height);
        spec.hyphenate = true;
        spec
    }

    fn indented_frame(width: f32, height: f32, indent: f32) -> FlowFrameSpec {
        let mut spec = frame(width, height);
        spec.first_line_indent_pt = indent;
        spec
    }

    fn layout_with_base(
        text: &str,
        base: &TextStyle,
        runs: &[StyledRange],
        frames: &[FlowFrameSpec],
    ) -> Vec<RichFrameLayout> {
        layout_rich_frames(text, base, runs, frames, &measurer())
    }

    fn layout_one(text: &str, runs: &[StyledRange], spec: &FlowFrameSpec) -> RichFrameLayout {
        let base = base_style();
        let mut layouts = layout_with_base(text, &base, runs, std::slice::from_ref(spec));
        assert_eq!(layouts.len(), 1);
        layouts.remove(0)
    }

    fn run_of(start: usize, end: usize, style: &TextStyle) -> StyledRange {
        StyledRange {
            start,
            end,
            style: style.clone(),
        }
    }

    fn bold_run(start: usize, end: usize) -> StyledRange {
        let mut style = base_style();
        style.bold = true;
        run_of(start, end, &style)
    }

    fn italic_run(start: usize, end: usize) -> StyledRange {
        let mut style = base_style();
        style.italic = true;
        run_of(start, end, &style)
    }

    fn wide_run(start: usize, end: usize) -> StyledRange {
        let mut style = base_style();
        style.font_family = "Wide".to_string();
        run_of(start, end, &style)
    }

    fn line_text(line: &RichLine) -> String {
        line.spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn texts(layout: &RichFrameLayout) -> Vec<String> {
        layout.lines.iter().map(line_text).collect()
    }

    fn span_labels(line: &RichLine) -> Vec<&str> {
        line.spans.iter().map(|span| span.text.as_str()).collect()
    }

    fn span_xs(line: &RichLine) -> Vec<f32> {
        line.spans.iter().map(|span| span.x).collect()
    }

    fn span_widths(line: &RichLine) -> Vec<f32> {
        line.spans.iter().map(|span| span.width).collect()
    }

    fn sum_widths(line: &RichLine) -> f32 {
        line.spans.iter().map(|span| span.width).sum()
    }

    #[track_caller]
    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "expected {expected}, got {actual}"
        );
    }

    #[track_caller]
    fn close_tol(actual: f32, expected: f32, tolerance: f32) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected} ± {tolerance}, got {actual}"
        );
    }

    #[track_caller]
    fn assert_finite_layout(layout: &RichFrameLayout) {
        assert!(layout.font_size.is_finite() && layout.font_size > 0.0);
        for line in &layout.lines {
            assert!(
                line.x.is_finite()
                    && line.y.is_finite()
                    && line.width.is_finite()
                    && line.height.is_finite(),
                "non-finite line geometry: {line:?}"
            );
            assert!(line.width >= 0.0 && line.height > 0.0);
            for span in &line.spans {
                assert!(span.x.is_finite() && span.width.is_finite());
                assert!(span.width >= 0.0);
            }
        }
    }

    #[test]
    fn plain_single_frame_emits_spans_with_absolute_geometry() {
        let spec = frame(100.0, 50.0);
        let layout = layout_one("hello world", &[], &spec);
        assert_eq!(texts(&layout), vec!["hello world"]);
        assert!(!layout.overflow);
        assert!(!layout.has_more);
        close(layout.font_size, 10.0);

        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["hello", " ", "world"]);
        assert_eq!(span_widths(line), vec![25.0, 5.0, 25.0]);
        assert_eq!(span_xs(line), vec![0.0, 25.0, 30.0]);
        close(line.x, 0.0);
        close(line.y, 0.0);
        close(line.width, 55.0);
        close(line.height, 10.0);
        assert_eq!(line.column, 0);
        assert!(line.is_last_in_paragraph);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 11, 11)
        );
        for span in &line.spans {
            assert_eq!(span.style, base_style());
        }

        // Padding shifts every coordinate; line.x is the aligned content left edge.
        let mut padded = spec.clone();
        padded.width = 120.0;
        padded.height = 60.0;
        padded.padding_pt = [2.0, 3.0, 4.0, 5.0];
        let layout = layout_one("hello world", &[], &padded);
        let line = &layout.lines[0];
        assert_eq!(span_xs(line), vec![5.0, 30.0, 35.0]);
        close(line.x, 5.0);
        close(line.y, 2.0);
        close(line.width, 55.0);
        close(line.height, 10.0);
        assert_finite_layout(&layout);
    }

    #[test]
    fn tracking_splits_spans_and_adds_advance_between_characters() {
        let mut tracked = base_style();
        tracked.tracking_pt = 2.0_f32;
        let layouts = layout_with_base("abcd", &tracked, &[], &[frame(120.0, 60.0)]);
        let layout = &layouts[0];
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["a", "b", "c", "d"]);
        assert_eq!(span_widths(line), vec![7.0, 7.0, 7.0, 5.0]);
        assert_eq!(span_xs(line), vec![0.0, 7.0, 14.0, 21.0]);
        close(line.width, 26.0);
    }

    #[test]
    fn word_spacing_adds_advance_after_each_space() {
        let normal = layout_with_base("a b", &base_style(), &[], &[frame(120.0, 60.0)]);
        let normal_width = normal[0].lines[0].width;
        let mut spaced_style = base_style();
        spaced_style.word_spacing_pt = 4.0_f32;
        let spaced = layout_with_base("a b", &spaced_style, &[], &[frame(120.0, 60.0)]);
        let spaced_width = spaced[0].lines[0].width;
        assert!((spaced_width - normal_width - 4.0_f32).abs() < 0.01_f32);
    }

    #[test]
    fn disabling_kerning_splits_spans_per_character() {
        let mut style = base_style();
        style.kerning_enabled = false;
        let layouts = layout_with_base("abc", &style, &[], &[frame(120.0, 60.0)]);
        assert_eq!(span_labels(&layouts[0].lines[0]), vec!["a", "b", "c"]);
    }

    #[test]
    fn styled_runs_resolve_character_fields_over_base() {
        let shadow = ShadowEffect {
            enabled: true,
            offset_x: 1.0,
            offset_y: 2.0,
            blur: 3.0,
            color: [5, 6, 7, 8],
        };
        let mut base = base_style();
        base.color = [10, 20, 30, 255];
        base.outline_width = 3.0;
        base.outline_color = [1, 2, 3, 4];
        base.shadow = shadow;

        // Character fields to apply; the paragraph-level fields set here must be ignored in favor
        // of the base style.
        let mut run = base.clone();
        run.font_family = "Wide".to_string();
        run.font_size = 20.0;
        run.color = [200, 0, 0, 255];
        run.bold = true;
        run.italic = true;
        run.underline = true;
        run.strikethrough = true;
        run.align = HorizontalAlign::Right;
        run.line_height_factor = 3.0;
        run.outline_width = 0.0;
        run.outline_color = [9, 9, 9, 9];
        run.shadow = ShadowEffect::default();
        run.auto_shrink_to_fit = true;

        let spec = frame(500.0, 100.0);
        let layouts = layout_with_base("a big word", &base, &[run_of(2, 5, &run)], &[spec]);
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["a big word"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["a", " ", "big", " ", "word"]);
        assert_eq!(span_widths(line), vec![5.0, 5.0, 60.0, 5.0, 20.0]);
        assert_eq!(span_xs(line), vec![0.0, 5.0, 10.0, 70.0, 75.0]);
        close(line.x, 0.0); // run.align == Right is ignored; base alignment (Left) wins
        close(line.width, 95.0);
        close(line.height, 20.0); // max(base 10, run 20) * base factor 1.0
        close(layout.font_size, 10.0);

        // Base-styled spans carry the base style unchanged.
        assert_eq!(line.spans[0].style, base);
        assert_eq!(line.spans[1].style, base);
        assert_eq!(line.spans[3].style, base);
        assert_eq!(line.spans[4].style, base);

        // The run span carries the seven character overrides and the base's paragraph-level fields.
        let big = &line.spans[2].style;
        assert_eq!(big.font_family, "Wide");
        assert_eq!(big.font_size, 20.0);
        assert_eq!(big.color, [200, 0, 0, 255]);
        assert!(big.bold && big.italic && big.underline && big.strikethrough);
        assert_eq!(big.align, HorizontalAlign::Left);
        assert_eq!(big.line_height_factor, 1.0);
        assert_eq!(big.outline_width, 3.0);
        assert_eq!(big.outline_color, [1, 2, 3, 4]);
        assert_eq!(big.shadow, shadow);
        assert!(big.shadow.enabled); // base shadow is enabled and retained
        assert!(!big.auto_shrink_to_fit);
        assert_eq!(line.spans[2].x, 10.0);
        close(line.spans[2].width, 60.0);
        assert_finite_layout(layout);
    }

    #[test]
    fn multi_style_word_is_measured_per_segment() {
        // "ab" (base, 10pt @ 0.5em = 10) + "cd" (Wide, 10pt @ 1.0em = 20) + "ef" (10) = 40.
        let wide = wide_run(2, 4);
        let layout = layout_one("abcdef", std::slice::from_ref(&wide), &frame(40.0, 100.0));
        assert_eq!(texts(&layout), vec!["abcdef"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["ab", "cd", "ef"]);
        assert_eq!(span_widths(line), vec![10.0, 20.0, 10.0]);
        assert_eq!(span_xs(line), vec![0.0, 10.0, 30.0]);
        close(line.width, 40.0);
        assert_eq!(line.spans[1].style.font_family, "Wide");
        assert_eq!(line.spans[0].style, base_style());
        assert_eq!(line.spans[2].style, base_style());
        assert!(line.is_last_in_paragraph);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 6, 6)
        );

        // At width 30 the word does not fit an empty line: "abcd" is exactly 30, "abcde" is 35.
        let layout = layout_one("abcdef", std::slice::from_ref(&wide), &frame(30.0, 100.0));
        assert_eq!(texts(&layout), vec!["abcd", "ef"]);
        let first = &layout.lines[0];
        assert_eq!(span_labels(first), vec!["ab", "cd"]);
        assert_eq!(span_widths(first), vec![10.0, 20.0]);
        close(first.width, 30.0);
        assert!(!first.is_last_in_paragraph);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 4, 4)
        );
        let second = &layout.lines[1];
        assert_eq!(span_labels(second), vec!["ef"]);
        close(second.y, 10.0);
        assert!(second.is_last_in_paragraph);
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (4, 6, 6)
        );
        assert!(!layout.overflow);
    }

    #[test]
    fn horizontal_alignment_left_center_right_justified_last_and_empty() {
        fn aligned(align: HorizontalAlign, text: &str) -> RichFrameLayout {
            let mut base = base_style();
            base.align = align;
            let layouts = layout_with_base(text, &base, &[], &[frame(50.0, 50.0)]);
            layouts.into_iter().next().unwrap()
        }

        let left = aligned(HorizontalAlign::Left, "ab cd");
        let line = &left.lines[0];
        assert_eq!(span_labels(line), vec!["ab", " ", "cd"]);
        assert_eq!(span_widths(line), vec![10.0, 5.0, 10.0]);
        assert_eq!(span_xs(line), vec![0.0, 10.0, 15.0]);
        close(line.x, 0.0);
        close(line.width, 25.0);

        let center = aligned(HorizontalAlign::Center, "ab cd");
        let line = &center.lines[0];
        assert_eq!(span_xs(line), vec![12.5, 22.5, 27.5]);
        close(line.x, 12.5);
        close(line.width, 25.0);

        let right = aligned(HorizontalAlign::Right, "ab cd");
        let line = &right.lines[0];
        assert_eq!(span_xs(line), vec![25.0, 35.0, 40.0]);
        close(line.x, 25.0);
        close(line.width, 25.0);

        // A last-in-paragraph line is never stretched under Justified.
        let justified = aligned(HorizontalAlign::Justified, "ab cd");
        let line = &justified.lines[0];
        assert!(line.is_last_in_paragraph);
        assert_eq!(span_widths(line), vec![10.0, 5.0, 10.0]);
        assert_eq!(span_xs(line), vec![0.0, 10.0, 15.0]);
        close(line.x, 0.0);
        close(line.width, 25.0);

        // Empty lines use the alignment anchor as x and have no spans.
        for (align, expected_x) in [
            (HorizontalAlign::Left, 0.0),
            (HorizontalAlign::Center, 25.0),
            (HorizontalAlign::Right, 50.0),
            (HorizontalAlign::Justified, 0.0),
        ] {
            let empty = aligned(align, "   ");
            assert_eq!(empty.lines.len(), 1);
            let line = &empty.lines[0];
            assert!(line.spans.is_empty());
            close(line.x, expected_x);
            close(line.width, 0.0);
            close(line.height, 10.0);
            assert!(line.is_last_in_paragraph);
            assert_eq!((line.source_start, line.source_end), (3, 3));
        }
    }

    #[test]
    fn justification_spreads_inter_word_gaps() {
        let mut base = base_style();
        base.align = HorizontalAlign::Justified;
        let layouts = layout_with_base("aa bb cc dd", &base, &[], &[frame(50.0, 100.0)]);
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["aa bb cc", "dd"]);
        assert!(!layout.overflow);

        // Line 1: natural 40, column 50, two gaps -> each gap widens by 5.
        let first = &layout.lines[0];
        assert!(!first.is_last_in_paragraph);
        assert_eq!(span_labels(first), vec!["aa", " ", "bb", " ", "cc"]);
        assert_eq!(span_widths(first), vec![10.0, 10.0, 10.0, 10.0, 10.0]);
        assert_eq!(span_xs(first), vec![0.0, 10.0, 20.0, 30.0, 40.0]);
        close(first.x, 0.0);
        close(first.width, 50.0);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 8, 9)
        );

        // Line 2 is last in its paragraph: not stretched, left aligned.
        let second = &layout.lines[1];
        assert!(second.is_last_in_paragraph);
        assert_eq!(span_labels(second), vec!["dd"]);
        assert_eq!(span_widths(second), vec![10.0]);
        assert_eq!(span_xs(second), vec![0.0]);
        close(second.x, 0.0);
        close(second.width, 10.0);
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (9, 11, 11)
        );

        // A non-last line with only one word has no gap: nothing to stretch.
        let layouts = layout_with_base("aa bb", &base, &[], &[frame(20.0, 100.0)]);
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["aa", "bb"]);
        let first = &layout.lines[0];
        assert!(!first.is_last_in_paragraph);
        assert_eq!(span_labels(first), vec!["aa"]);
        assert_eq!(span_widths(first), vec![10.0]);
        close(first.x, 0.0);
        close(first.width, 10.0);
        assert!(layout.lines[1].is_last_in_paragraph);
        close(layout.lines[1].width, 10.0);

        // A multi-space gap is widened as a whole (its width includes the extra space).
        let layouts = layout_with_base("aa  bb  cc  dd", &base, &[], &[frame(60.0, 100.0)]);
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["aa  bb  cc", "dd"]);
        let first = &layout.lines[0];
        assert!(!first.is_last_in_paragraph);
        assert_eq!(span_labels(first), vec!["aa", "  ", "bb", "  ", "cc"]);
        assert_eq!(span_widths(first), vec![10.0, 15.0, 10.0, 15.0, 10.0]);
        assert_eq!(span_xs(first), vec![0.0, 10.0, 25.0, 35.0, 50.0]);
        close(first.width, 60.0);
    }

    #[test]
    fn explicit_newlines_empty_paragraphs_and_crlf() {
        let spec = frame(200.0, 100.0);
        let layout = layout_one("alpha\n\nbeta", &[], &spec);
        assert_eq!(texts(&layout), vec!["alpha", "", "beta"]);
        assert_eq!(layout.lines.len(), 3);
        assert!(!layout.overflow);
        assert!(!layout.has_more);

        let first = &layout.lines[0];
        assert_eq!(span_labels(first), vec!["alpha"]);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 5, 6)
        );
        assert!(first.is_last_in_paragraph);
        close(first.y, 0.0);
        close(first.height, 10.0);

        let empty = &layout.lines[1];
        assert!(empty.spans.is_empty());
        close(empty.x, 0.0);
        close(empty.y, 10.0);
        close(empty.width, 0.0);
        close(empty.height, 10.0);
        assert_eq!(
            (empty.source_start, empty.source_end, empty.source_resume),
            (6, 6, 7)
        );
        assert!(empty.is_last_in_paragraph);

        let last = &layout.lines[2];
        assert_eq!(span_labels(last), vec!["beta"]);
        assert_eq!(
            (last.source_start, last.source_end, last.source_resume),
            (7, 11, 11)
        );
        assert!(last.is_last_in_paragraph);
        close(last.y, 20.0);

        // CRLF is one newline; the paragraph's trailing \r is not content.
        let layout = layout_one("alpha\r\nbeta", &[], &spec);
        assert_eq!(texts(&layout), vec!["alpha", "beta"]);
        let first = &layout.lines[0];
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 5, 7)
        );
        let second = &layout.lines[1];
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (7, 11, 11)
        );
        close(second.y, 10.0);

        // A trailing newline produces a final empty paragraph; its newline position is text.len().
        let layout = layout_one("abc\n", &[], &spec);
        assert_eq!(texts(&layout), vec!["abc", ""]);
        let first = &layout.lines[0];
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 3, 4)
        );
        let empty = &layout.lines[1];
        assert!(empty.spans.is_empty());
        assert_eq!(
            (empty.source_start, empty.source_end, empty.source_resume),
            (4, 4, 4)
        );
        assert!(empty.is_last_in_paragraph);
        close(empty.y, 10.0);

        // Whitespace-only text is one empty line at the end-of-story paragraph position.
        let layout = layout_one("   ", &[], &spec);
        assert_eq!(texts(&layout), vec![""]);
        let line = &layout.lines[0];
        assert!(line.spans.is_empty());
        close(line.x, 0.0);
        close(line.y, 0.0);
        close(line.width, 0.0);
        close(line.height, 10.0);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (3, 3, 3)
        );
        assert!(line.is_last_in_paragraph);

        // A whitespace-only paragraph bounded by newlines sits at its terminating newline; the
        // final newline also opens a trailing empty paragraph at text.len().
        let layout = layout_one("a\n   \n", &[], &spec);
        assert_eq!(texts(&layout), vec!["a", "", ""]);
        let first = &layout.lines[0];
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 1, 2)
        );
        let empty = &layout.lines[1];
        assert!(empty.spans.is_empty());
        assert_eq!(
            (empty.source_start, empty.source_end, empty.source_resume),
            (5, 5, 6)
        );
        assert!(empty.is_last_in_paragraph);
        close(empty.y, 10.0);
        let trailing = &layout.lines[2];
        assert!(trailing.spans.is_empty());
        assert_eq!(
            (
                trailing.source_start,
                trailing.source_end,
                trailing.source_resume
            ),
            (6, 6, 6)
        );
        assert!(trailing.is_last_in_paragraph);
        close(trailing.y, 20.0);

        // Consecutive newlines: one empty line per newline plus the trailing empty paragraph.
        let layout = layout_one("\n\n", &[], &spec);
        assert_eq!(texts(&layout), vec!["", "", ""]);
        let expected = [(0usize, 0usize, 1usize), (1, 1, 2), (2, 2, 2)];
        for (line, &(start, end, resume)) in layout.lines.iter().zip(expected.iter()) {
            assert!(line.spans.is_empty());
            assert_eq!(
                (line.source_start, line.source_end, line.source_resume),
                (start, end, resume)
            );
            assert!(line.is_last_in_paragraph);
        }
        close(layout.lines[0].y, 0.0);
        close(layout.lines[1].y, 10.0);
        close(layout.lines[2].y, 20.0);
    }

    #[test]
    fn leading_and_trailing_whitespace_policy() {
        // Leading whitespace kept when it fits with the first word.
        let layout = layout_one("  aa", &[], &frame(20.0, 100.0));
        assert_eq!(texts(&layout), vec!["  aa"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["  ", "aa"]);
        assert_eq!(span_widths(line), vec![10.0, 10.0]);
        assert_eq!(span_xs(line), vec![0.0, 10.0]);
        close(line.width, 20.0);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 4, 4)
        );
        assert!(line.is_last_in_paragraph);

        // Kept on line 1, then the following word wraps (the separator is dropped there).
        let layout = layout_one("  aa bb", &[], &frame(20.0, 100.0));
        assert_eq!(texts(&layout), vec!["  aa", "bb"]);
        let first = &layout.lines[0];
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 4, 5)
        );
        let second = &layout.lines[1];
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (5, 7, 7)
        );
        close(second.y, 10.0);

        // Leading whitespace is dropped when it does not fit together with the first word.
        let layout = layout_one("  aa", &[], &frame(15.0, 100.0));
        assert_eq!(texts(&layout), vec!["aa"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["aa"]);
        assert_eq!(span_xs(line), vec![0.0]);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (2, 4, 4)
        );

        // Trailing whitespace is dropped from the line and is not a span.
        let layout = layout_one("aa   ", &[], &frame(100.0, 100.0));
        assert_eq!(texts(&layout), vec!["aa"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["aa"]);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 2, 5)
        );
        assert!(line.is_last_in_paragraph);

        // Inner whitespace is preserved while it fits.
        let layout = layout_one("aa  bb", &[], &frame(100.0, 100.0));
        assert_eq!(texts(&layout), vec!["aa  bb"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["aa", "  ", "bb"]);
        assert_eq!(span_widths(line), vec![10.0, 10.0, 10.0]);
        close(line.width, 30.0);

        // Whitespace at a wrap boundary is dropped; source_resume skips it.
        let layout = layout_one("ab   cd", &[], &frame(20.0, 100.0));
        assert_eq!(texts(&layout), vec!["ab", "cd"]);
        let first = &layout.lines[0];
        let second = &layout.lines[1];
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 2, 5)
        );
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (5, 7, 7)
        );
        close(second.y, 10.0);
    }

    #[test]
    fn dictionary_hyphenation_breaks_words_with_hyphen() {
        // English (US) breaks for "hyphenation": hy-phen-a-tion (2, 6, 7).
        // Width 36: "hyphen-" (35) fits, "hyphena-" (40) does not -> "hyphen-" + "ation".
        let layouts = layout_with_base(
            "hyphenation",
            &base_style(),
            &[],
            &[hyphen_frame(36.0, 100.0)],
        );
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["hyphen-", "ation"]);
        assert!(!layout.overflow);
        assert!(!layout.has_more);
        let first = &layout.lines[0];
        assert_eq!(span_labels(first), vec!["hyphen-"]);
        close(first.width, 35.0);
        close(first.x, 0.0);
        close(first.y, 0.0);
        close(first.height, 10.0);
        assert!(!first.is_last_in_paragraph);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 6, 6)
        );
        let second = &layout.lines[1];
        assert_eq!(span_labels(second), vec!["ation"]);
        close(second.width, 25.0);
        close(second.y, 10.0);
        assert!(second.is_last_in_paragraph);
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (6, 11, 11)
        );

        // "extraordinary": ex-tra-or-di-nary (2, 5, 7, 9). Width 50: "extraordi-" (45 + 5) fits,
        // leaving "nary" (20) that fits on the next line.
        let layouts = layout_with_base(
            "extraordinary",
            &base_style(),
            &[],
            &[hyphen_frame(50.0, 100.0)],
        );
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["extraordi-", "nary"]);
        let first = &layout.lines[0];
        assert_eq!(span_labels(first), vec!["extraordi-"]);
        close(first.width, 50.0);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 9, 9)
        );
        assert!(!first.is_last_in_paragraph);
        let second = &layout.lines[1];
        assert_eq!(span_labels(second), vec!["nary"]);
        close(second.width, 20.0);
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (9, 13, 13)
        );
        assert!(second.is_last_in_paragraph);
        assert!(!layout.overflow);

        // When the whole word fits, no hyphen is inserted.
        let layouts = layout_with_base(
            "hyphenation",
            &base_style(),
            &[],
            &[hyphen_frame(60.0, 100.0)],
        );
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["hyphenation"]);
        assert_eq!(span_labels(&layout.lines[0]), vec!["hyphenation"]);
        close(layout.lines[0].width, 55.0);
        assert!(layout.lines[0].is_last_in_paragraph);

        // The embedded dictionary is case-insensitive.
        let layouts = layout_with_base(
            "Hyphenation",
            &base_style(),
            &[],
            &[hyphen_frame(36.0, 100.0)],
        );
        assert_eq!(texts(&layouts[0]), vec!["Hyphen-", "ation"]);
    }

    #[test]
    fn hyphenation_disabled_short_words_and_fitting_words() {
        // With hyphenation off, the same word character-breaks instead: 7 chars (35) fit in 36.
        let layout = layout_one("hyphenation", &[], &frame(36.0, 100.0));
        assert_eq!(texts(&layout), vec!["hyphena", "tion"]);
        assert_eq!(span_labels(&layout.lines[0]), vec!["hyphena"]);
        close(layout.lines[0].width, 35.0);
        assert_eq!(
            (
                layout.lines[0].source_start,
                layout.lines[0].source_end,
                layout.lines[0].source_resume
            ),
            (0, 7, 7)
        );
        assert_eq!(
            (
                layout.lines[1].source_start,
                layout.lines[1].source_end,
                layout.lines[1].source_resume
            ),
            (7, 11, 11)
        );
        for line in &layout.lines {
            assert!(!line_text(line).contains('-'));
        }

        // Short words are never dictionary-hyphenated: "cat" (3 chars) and "hello" (no breaks).
        let layout = layout_one("cat", &[], &hyphen_frame(10.0, 100.0));
        assert_eq!(texts(&layout), vec!["ca", "t"]);
        assert!(layout
            .lines
            .iter()
            .all(|line| !line_text(line).contains('-')));
        let layout = layout_one("hello", &[], &hyphen_frame(20.0, 100.0));
        assert_eq!(texts(&layout), vec!["hell", "o"]);
        assert!(layout
            .lines
            .iter()
            .all(|line| !line_text(line).contains('-')));

        // Hyphenation is attempted on a last-in-paragraph word only when it cannot fit an empty
        // line (the single word here is both first and last in its paragraph).
        let layout = layout_one("hyphenation", &[], &hyphen_frame(36.0, 100.0));
        assert_eq!(texts(&layout), vec!["hyphen-", "ation"]);
        assert!(layout.lines.iter().all(|line| {
            line.source_start <= line.source_end && line.source_end <= line.source_resume
        }));
    }

    #[test]
    fn styled_hyphen_uses_prefix_style() {
        // "hyphen" is bold (10pt @ 0.7em = 42); the hyphen inherits that style (7); "ation" is
        // base (25). Whole word = 67 > 50. Break at 6 ("hyphen-" = 49) fits; break at 7 would be
        // "hyphena" (42 + 5 base) + a base hyphen (5) = 52 and does not fit.
        let bold = bold_run(0, 6);
        let layouts = layout_with_base(
            "hyphenation",
            &base_style(),
            std::slice::from_ref(&bold),
            &[hyphen_frame(50.0, 100.0)],
        );
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["hyphen-", "ation"]);
        let first = &layout.lines[0];
        assert_eq!(span_labels(first), vec!["hyphen-"]);
        assert_eq!(first.spans.len(), 1);
        assert!(first.spans[0].style.bold);
        assert_eq!(first.spans[0].style.font_family, "Segoe UI");
        assert_eq!(first.spans[0].style.font_size, 10.0);
        close(first.spans[0].width, 49.0);
        close(first.width, 49.0);
        close(first.x, 0.0);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 6, 6)
        );
        assert!(!first.is_last_in_paragraph);
        let second = &layout.lines[1];
        assert_eq!(span_labels(second), vec!["ation"]);
        assert_eq!(second.spans[0].style, base_style());
        close(second.width, 25.0);
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (6, 11, 11)
        );
        assert!(second.is_last_in_paragraph);
    }

    #[test]
    fn soft_hyphens_are_honored_without_dictionary() {
        // Unused soft hyphen: stripped, not measured, not rendered.
        let layout = layout_one("hy\u{ad}phen", &[], &frame(100.0, 50.0));
        assert_eq!(texts(&layout), vec!["hyphen"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["hyphen"]);
        close(line.width, 30.0);
        assert!(!line_text(line).contains('\u{ad}'));
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 8, 8)
        );

        // Explicit soft hyphen breaks the word even with dictionary hyphenation disabled. Width 50:
        // whole visible word is 55 > 50; "hy-" (15) fits and the remainder "phenation" (45) fits.
        let layout = layout_one("hy\u{ad}phenation", &[], &frame(50.0, 100.0));
        assert_eq!(texts(&layout), vec!["hy-", "phenation"]);
        let first = &layout.lines[0];
        assert_eq!(span_labels(first), vec!["hy-"]);
        close(first.width, 15.0);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 2, 4)
        );
        assert!(!first.is_last_in_paragraph);
        let second = &layout.lines[1];
        assert_eq!(span_labels(second), vec!["phenation"]);
        close(second.width, 45.0);
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (4, 13, 13)
        );
        assert!(second.is_last_in_paragraph);
        assert!(!layout.overflow);
        for line in &layout.lines {
            assert!(!line_text(line).contains('\u{ad}'));
        }

        // Soft hyphens keep priority over the dictionary when dictionary hyphenation is enabled.
        let layouts = layout_with_base(
            "hy\u{ad}phenation",
            &base_style(),
            &[],
            &[hyphen_frame(50.0, 100.0)],
        );
        assert_eq!(texts(&layouts[0]), vec!["hy-", "phenation"]);

        // Soft hyphens at the edges are not break opportunities and are stripped from spans.
        let layout = layout_one("\u{ad}abc\u{ad}", &[], &frame(100.0, 50.0));
        assert_eq!(texts(&layout), vec!["abc"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["abc"]);
        close(line.width, 15.0);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (2, 5, 7)
        );
        assert!(line.is_last_in_paragraph);

        // A paragraph with only soft hyphens has no visible content: one empty line, no loop.
        let layout = layout_one("\u{ad}\u{ad}", &[], &frame(100.0, 50.0));
        assert_eq!(texts(&layout), vec![""]);
        let line = &layout.lines[0];
        assert!(line.spans.is_empty());
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (4, 4, 4)
        );
        assert!(line.is_last_in_paragraph);
    }

    #[test]
    fn soft_hyphen_and_character_breaks_never_split_utf8() {
        // "é" (2 bytes) + soft hyphen + "éé". Visible word = 15pt > 10pt column; "é-" is 10pt,
        // leaving "éé" (10pt) on the next line.
        let layout = layout_one("é\u{ad}éé", &[], &frame(10.0, 100.0));
        assert_eq!(texts(&layout), vec!["é-", "éé"]);
        let first = &layout.lines[0];
        assert_eq!(span_labels(first), vec!["é-"]);
        close(first.width, 10.0);
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 2, 4)
        );
        assert!(!first.is_last_in_paragraph);
        let second = &layout.lines[1];
        assert_eq!(span_labels(second), vec!["éé"]);
        close(second.width, 10.0);
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (4, 8, 8)
        );
        assert!(second.is_last_in_paragraph);
        let source = "é\u{ad}éé";
        for line in &layout.lines {
            assert!(source.is_char_boundary(line.source_start));
            assert!(source.is_char_boundary(line.source_end));
            assert!(source.is_char_boundary(line.source_resume));
        }

        // Plain multi-byte text wraps only at character boundaries: 2 "é" per 10pt column.
        let layout = layout_one("éééé", &[], &frame(12.0, 100.0));
        assert_eq!(texts(&layout), vec!["éé", "éé"]);
        let first = &layout.lines[0];
        assert_eq!(
            (first.source_start, first.source_end, first.source_resume),
            (0, 4, 4)
        );
        let second = &layout.lines[1];
        assert_eq!(
            (second.source_start, second.source_end, second.source_resume),
            (4, 8, 8)
        );
        close(first.width, 10.0);
        close(second.width, 10.0);
        assert!(!layout.overflow);
    }

    #[test]
    fn columns_assign_and_overflow_in_last_column() {
        let mut spec = frame(100.0, 40.0);
        spec.padding_pt = [2.0, 3.0, 4.0, 5.0];
        spec.columns = 2;
        spec.column_gutter_pt = 10.0;
        // Content: 92x34, column width 41, line height 10 -> 3 lines per column, 6 in total.
        let layout = layout_one("l1\nl2\nl3\nl4\nl5\nl6\nl7", &[], &spec);
        assert_eq!(
            texts(&layout),
            vec!["l1", "l2", "l3", "l4", "l5", "l6", "l7"]
        );
        assert!(layout.overflow);
        assert!(layout.has_more);
        close(layout.font_size, 10.0);
        let expected: [(usize, f32, f32); 7] = [
            (0, 5.0, 2.0),
            (0, 5.0, 12.0),
            (0, 5.0, 22.0),
            (1, 56.0, 2.0),
            (1, 56.0, 12.0),
            (1, 56.0, 22.0),
            // The seventh line overflows below the frame in the last column.
            (1, 56.0, 32.0),
        ];
        for (line, &(column, x, y)) in layout.lines.iter().zip(expected.iter()) {
            assert_eq!(line.column, column, "column for {:?}", line_text(line));
            close(line.x, x);
            close(line.y, y);
            close(line.width, 10.0);
            close(line.height, 10.0);
            assert_eq!(line.spans.len(), 1);
            close(line.spans[0].x, x);
            assert_eq!(line.spans[0].x, line.x);
        }
        // Every line except the last is not last in its paragraph; source offsets advance cleanly.
        for (index, line) in layout.lines.iter().enumerate() {
            assert!(line.is_last_in_paragraph);
            assert_eq!(line.source_start, index * 3);
            assert_eq!(line.source_end, index * 3 + 2);
            assert_eq!(
                line.source_resume,
                if index == 6 { 20 } else { index * 3 + 3 }
            );
        }

        // Six lines fit exactly (3 per column): no overflow.
        let layout = layout_one("l1\nl2\nl3\nl4\nl5\nl6", &[], &spec);
        assert_eq!(layout.lines.len(), 6);
        assert!(!layout.overflow);
        assert!(!layout.has_more);
        let expected = [
            (0, 5.0, 2.0),
            (0, 5.0, 12.0),
            (0, 5.0, 22.0),
            (1, 56.0, 2.0),
            (1, 56.0, 12.0),
            (1, 56.0, 22.0),
        ];
        for (line, &(column, x, y)) in layout.lines.iter().zip(expected.iter()) {
            assert_eq!(line.column, column);
            close(line.x, x);
            close(line.y, y);
        }
    }

    #[test]
    fn flow_frame_geometry_helpers_are_sanitized() {
        let mut spec = frame(100.0, 40.0);
        spec.padding_pt = [2.0, 3.0, 4.0, 5.0];
        spec.columns = 2;
        spec.column_gutter_pt = 10.0;
        assert_eq!(spec.padding(), [2.0, 3.0, 4.0, 5.0]);
        close(spec.content_width(), 92.0);
        close(spec.content_height(), 34.0);
        assert_eq!(spec.resolved_columns(), 2);
        close(spec.column_gutter(), 10.0);
        close(spec.column_width(), 41.0);
        close(spec.column_x(0), 5.0);
        close(spec.column_x(1), 56.0);
        close(spec.column_x(9), 56.0); // clamped to the last column

        // Non-finite/negative inputs never produce NaN positions.
        let mut broken = frame(f32::NAN, f32::INFINITY);
        broken.padding_pt = [f32::NAN, -5.0, f32::INFINITY, 3.0];
        broken.columns = 0;
        broken.column_gutter_pt = f32::NAN;
        assert_eq!(broken.padding(), [0.0, 0.0, 0.0, 3.0]);
        close(broken.content_width(), 0.0);
        close(broken.content_height(), 0.0);
        assert_eq!(broken.resolved_columns(), 1);
        close(broken.column_gutter(), 0.0);
        close(broken.column_width(), 0.0);
        close(broken.column_x(4), 3.0);

        let mut many = frame(100.0, 100.0);
        many.columns = 999;
        many.column_gutter_pt = 5.0;
        assert_eq!(many.resolved_columns(), MAX_RICH_COLUMNS);
        close(many.column_width(), 12.5);
        close(many.column_x(5), 87.5);

        let negative = frame(-50.0, -20.0);
        close(negative.content_width(), 0.0);
        close(negative.content_height(), 0.0);
    }

    #[test]
    fn no_wrap_breaks_only_at_newlines_and_lets_lines_exceed_the_frame() {
        let base = base_style(); // 10pt, 5pt per character, 10pt line height
        let mut spec = frame(50.0, 30.0);
        spec.no_wrap = true;
        spec.hyphenate = true;
        let layout = &layout_with_base(
            "hello world\nhyphenation ends\n\nlast",
            &base,
            &[],
            std::slice::from_ref(&spec),
        )[0];
        assert_eq!(
            texts(layout),
            vec!["hello world", "hyphenation ends", "", "last"]
        );
        // No hyphenation and no character breaking: each paragraph is one over-wide line.
        assert_eq!(layout.lines.len(), 4);
        close(layout.lines[0].width, 55.0);
        close(layout.lines[1].width, 80.0);
        assert!(layout.lines[0].width > spec.column_width());
        // Only three 10pt lines fit the 30pt frame; the fourth overflows vertically.
        assert!(layout.overflow);
        assert!(layout.has_more);
        // The wrapped (default) layout of the same text breaks the long first paragraph.
        let wrapped = frame(50.0, 400.0);
        let wrapped = &layout_with_base("hello world", &base, &[], &[wrapped])[0];
        assert!(wrapped.lines.len() > 1);
        // Soft hyphens are still removed (and never used as breaks) with no_wrap.
        let mut soft = frame(30.0, 100.0);
        soft.no_wrap = true;
        let layout = &layout_with_base("hy\u{00AD}phen\u{00AD}ation", &base, &[], &[soft])[0];
        assert_eq!(texts(layout), vec!["hyphenation"]);
        assert_eq!(layout.lines.len(), 1);
        assert!(!layout.overflow);
        // Trailing newline still produces a final empty paragraph.
        let layout = &layout_with_base("a\n", &base, &[], &[spec])[0];
        assert_eq!(texts(layout), vec!["a", ""]);
        assert_eq!(layout.lines.len(), 2);
        assert_eq!(layout.lines[1].height, 10.0);
    }

    #[test]
    fn auto_shrink_finds_largest_fitting_size() {
        let mut base = base_style();
        base.font_size = 20.0;
        // At 20pt, "hello world" (110pt) wraps to two 20pt lines in a 20pt-tall frame -> overflow.
        let fixed = layout_with_base("hello world", &base, &[], &[frame(100.0, 20.0)]);
        let fixed = &fixed[0];
        assert!(fixed.overflow);
        assert_eq!(fixed.lines.len(), 2);
        close(fixed.font_size, 20.0);

        let mut shrink = frame(100.0, 20.0);
        shrink.auto_shrink = true;
        let layouts = layout_with_base("hello world", &base, &[], &[shrink]);
        let layout = &layouts[0];
        assert!(!layout.overflow);
        assert!(!layout.has_more);
        assert_eq!(layout.lines.len(), 1);
        // Width-limited: 11 chars * 0.5em * size <= 100 -> size <= 18.1818...; height allows 20pt.
        close_tol(layout.font_size, 18.1818, 0.08);
        assert!(layout.font_size >= 5.0 && layout.font_size < 20.0);
        let line = &layout.lines[0];
        close(line.height, layout.font_size);
        close(line.width, 5.5 * layout.font_size);
        assert!(line.width <= 100.0 + 0.01);
        assert_eq!(span_labels(line), vec!["hello", " ", "world"]);
        for span in &line.spans {
            close_tol(span.style.font_size, layout.font_size, 0.01);
        }
        close(sum_widths(line), line.width);
        assert_finite_layout(layout);
    }

    #[test]
    fn auto_shrink_scales_run_fonts_and_reports_final_span_sizes() {
        // "XX" in Wide 20pt = 40pt wide. At 10pt base in a 21x20 frame it must shrink. The fit
        // boundary is 40 * (size / 10) <= 21 -> size <= 5.25; run font = 2 * base size.
        let mut run = base_style();
        run.font_family = "Wide".to_string();
        run.font_size = 20.0;
        let mut spec = frame(21.0, 20.0);
        spec.auto_shrink = true;
        let layouts = layout_with_base(
            "XX",
            &base_style(),
            &[run_of(0, 2, &run)],
            std::slice::from_ref(&spec),
        );
        let layout = &layouts[0];
        assert!(!layout.overflow);
        assert!(!layout.has_more);
        assert_eq!(texts(layout), vec!["XX"]);
        close_tol(layout.font_size, 5.25, 0.08);
        assert!(layout.font_size >= 5.0 && layout.font_size < 10.0);
        let line = &layout.lines[0];
        let span = &line.spans[0];
        assert_eq!(span.style.font_family, "Wide");
        close_tol(span.style.font_size, 2.0 * layout.font_size, 0.02);
        assert!(span.style.font_size > layout.font_size);
        close_tol(line.height, span.style.font_size, 0.02);
        close_tol(line.width, 2.0 * span.style.font_size, 0.02);
        assert!(line.width <= 21.0 + 0.01);
        close(line.x, 0.0);
        assert_eq!(span.text, "XX");
        // The fitted size must actually fit the frame.
        assert!(line.height <= 20.0 + 0.01);
    }

    #[test]
    fn auto_shrink_floor_and_no_shrink_cases() {
        // Even 5pt cannot fit 1000 characters in a 10x5 frame (4 chars per 5pt line, 1 line tall).
        let mut base = base_style();
        base.font_size = 20.0;
        let text = "x".repeat(1000);
        let mut spec = frame(10.0, 5.0);
        spec.auto_shrink = true;
        let layouts = layout_with_base(&text, &base, &[], &[spec]);
        let layout = &layouts[0];
        assert!(layout.overflow);
        assert!(layout.has_more);
        assert_eq!(layout.font_size, 5.0);
        assert_eq!(layout.lines.len(), 250); // 4 chars per line, 1 line per column
        assert!(layout.lines.iter().all(|line| line.height == 5.0));
        assert!(layout
            .lines
            .iter()
            .all(|line| line.spans.iter().all(|span| span.style.font_size == 5.0)));
        assert_finite_layout(layout);

        // Text that already fits stays at the requested size.
        let mut big = base_style();
        big.font_size = 20.0;
        let mut spec = frame(100.0, 50.0);
        spec.auto_shrink = true;
        let layouts = layout_with_base("hi", &big, &[], &[spec]);
        let layout = &layouts[0];
        assert_eq!(layout.font_size, 20.0);
        assert_eq!(layout.lines.len(), 1);
        close(layout.lines[0].spans[0].style.font_size, 20.0);
        assert!(!layout.overflow);

        // Empty text is never shrunk.
        let mut spec = frame(100.0, 20.0);
        spec.auto_shrink = true;
        let layouts = layout_with_base("", &big, &[], &[spec]);
        let layout = &layouts[0];
        assert!(layout.lines.is_empty());
        assert_eq!(layout.font_size, 20.0);
        assert!(!layout.overflow);
        assert!(!layout.has_more);

        // A base size below the 5pt floor is not enlarged (the floor is min(5, base)).
        let mut tiny = base_style();
        tiny.font_size = 4.0;
        let mut spec = frame(100.0, 100.0);
        spec.auto_shrink = true;
        let layouts = layout_with_base("hello world", &tiny, &[], &[spec]);
        let layout = &layouts[0];
        assert_eq!(layout.font_size, 4.0);
        assert_eq!(texts(layout), vec!["hello world"]);
        assert!(!layout.overflow);
    }

    #[test]
    fn multi_frame_ignores_auto_shrink() {
        // At 20pt "hello world" (110pt) wraps to two 20pt lines. If auto-shrink were applied to
        // each linked frame it would shrink to fit on one line; linked stories must keep base size.
        let mut base = base_style();
        base.font_size = 20.0;
        let mut first = frame(100.0, 20.0);
        first.auto_shrink = true;
        let mut second = frame(100.0, 20.0);
        second.auto_shrink = true;
        let layouts = layout_with_base("hello world", &base, &[], &[first, second]);
        assert_eq!(layouts.len(), 2);

        let a = &layouts[0];
        assert_eq!(texts(a), vec!["hello"]);
        assert!(a.has_more);
        assert!(!a.overflow);
        close(a.font_size, 20.0);
        close(a.lines[0].height, 20.0);
        close(a.lines[0].spans[0].style.font_size, 20.0);
        assert_eq!(
            (
                a.lines[0].source_start,
                a.lines[0].source_end,
                a.lines[0].source_resume
            ),
            (0, 5, 6)
        );

        let b = &layouts[1];
        assert_eq!(texts(b), vec!["world"]);
        assert!(!b.has_more);
        assert!(!b.overflow);
        close(b.font_size, 20.0);
        close(b.lines[0].height, 20.0);
        close(b.lines[0].spans[0].style.font_size, 20.0);
        assert_eq!(
            (
                b.lines[0].source_start,
                b.lines[0].source_end,
                b.lines[0].source_resume
            ),
            (6, 11, 11)
        );
        assert!(b.lines[0].is_last_in_paragraph);
    }

    #[test]
    fn multi_frame_flow_reflows_remaining_story_with_different_widths() {
        let text = "one two three four five six seven eight nine ten";
        let first = frame(30.0, 30.0);
        let second = frame(60.0, 30.0);
        let layouts = layout_with_base(text, &base_style(), &[], &[first, second]);
        assert_eq!(layouts.len(), 2);

        let a = &layouts[0];
        assert_eq!(texts(a), vec!["one", "two", "three"]);
        assert!(!a.overflow);
        assert!(a.has_more);
        close(a.font_size, 10.0);
        let expected_a = [(0usize, 3usize, 4usize), (4, 7, 8), (8, 13, 14)];
        for (line, &(start, end, resume)) in a.lines.iter().zip(expected_a.iter()) {
            assert_eq!(
                (line.source_start, line.source_end, line.source_resume),
                (start, end, resume)
            );
            assert!(!line.is_last_in_paragraph);
            assert_eq!(line.column, 0);
        }
        assert_eq!(
            a.lines.iter().map(|line| line.y).collect::<Vec<_>>(),
            vec![0.0, 10.0, 20.0]
        );

        // The second frame restarts at the first frame's resume offset and reflows at width 60.
        let b = &layouts[1];
        assert_eq!(texts(b), vec!["four five", "six seven", "eight nine"]);
        assert!(b.overflow);
        assert!(b.has_more);
        close(b.font_size, 10.0);
        let expected_b = [(14usize, 23usize, 24usize), (24, 33, 34), (34, 44, 45)];
        for (line, &(start, end, resume)) in b.lines.iter().zip(expected_b.iter()) {
            assert_eq!((line.source_start, line.source_end), (start, end));
            assert_eq!(line.source_resume, resume);
            assert!(!line.is_last_in_paragraph);
            assert_eq!(line.column, 0);
        }
        close(b.lines[0].width, 45.0);
        close(b.lines[1].width, 45.0);
        close(b.lines[2].width, 50.0);
        assert_eq!(
            b.lines.iter().map(|line| line.y).collect::<Vec<_>>(),
            vec![0.0, 10.0, 20.0]
        );
    }

    #[test]
    fn multi_frame_columns_and_completion() {
        let text = "aa bb cc dd ee ff gg hh";
        let first = frame(30.0, 20.0);
        let mut second = frame(100.0, 10.0);
        second.columns = 2;
        second.column_gutter_pt = 10.0;
        let layouts = layout_with_base(text, &base_style(), &[], &[first, second]);

        let a = &layouts[0];
        assert_eq!(texts(a), vec!["aa bb", "cc dd"]);
        assert!(!a.overflow);
        assert!(a.has_more);
        assert_eq!(
            a.lines
                .iter()
                .map(|line| (line.source_start, line.source_end, line.source_resume))
                .collect::<Vec<_>>(),
            vec![(0, 5, 6), (6, 11, 12)]
        );
        assert!(a.lines.iter().all(|line| !line.is_last_in_paragraph));

        // Frame 2: width 100, height 10, 2 columns with a 10pt gutter -> 45pt columns, one line
        // each. The remainder "ee ff gg hh" becomes "ee ff gg" (40pt) + "hh" (10pt).
        let b = &layouts[1];
        assert_eq!(texts(b), vec!["ee ff gg", "hh"]);
        assert!(!b.overflow);
        assert!(!b.has_more);
        assert_eq!(b.lines.len(), 2);
        let first_line = &b.lines[0];
        assert_eq!(first_line.column, 0);
        close(first_line.x, 0.0);
        close(first_line.y, 0.0);
        close(first_line.width, 40.0);
        assert_eq!(
            (
                first_line.source_start,
                first_line.source_end,
                first_line.source_resume
            ),
            (12, 20, 21)
        );
        assert!(!first_line.is_last_in_paragraph);
        let second_line = &b.lines[1];
        assert_eq!(second_line.column, 1);
        close(second_line.x, 55.0);
        close(second_line.y, 0.0);
        close(second_line.width, 10.0);
        assert_eq!(
            (
                second_line.source_start,
                second_line.source_end,
                second_line.source_resume
            ),
            (21, 23, 23)
        );
        assert!(second_line.is_last_in_paragraph);
    }

    #[test]
    fn zero_fit_frames_pass_text_and_last_frame_marks_overset() {
        let text = "abc def";

        // Frame 1 is too short for even one line; it consumes nothing.
        let layouts = layout_with_base(
            text,
            &base_style(),
            &[],
            &[frame(100.0, 0.0), frame(100.0, 20.0)],
        );
        let first = &layouts[0];
        assert!(first.lines.is_empty());
        assert!(!first.overflow);
        assert!(first.has_more);
        let second = &layouts[1];
        assert_eq!(texts(second), vec!["abc def"]);
        assert!(!second.overflow);
        assert!(!second.has_more);
        let line = &second.lines[0];
        close(line.y, 0.0);
        close(line.width, 35.0);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 7, 7)
        );
        assert!(line.is_last_in_paragraph);

        // All frames fit zero lines: the last frame exposes the first wrapped line as an overset
        // marker and reports overflow/has_more.
        let layouts = layout_with_base(
            "abc",
            &base_style(),
            &[],
            &[frame(100.0, 0.0), frame(100.0, 0.0)],
        );
        let first = &layouts[0];
        assert!(first.lines.is_empty());
        assert!(!first.overflow);
        assert!(first.has_more);
        let last = &layouts[1];
        assert_eq!(texts(last), vec!["abc"]);
        assert!(last.overflow);
        assert!(last.has_more);
        let line = &last.lines[0];
        assert_eq!(line.column, 0);
        close(line.x, 0.0);
        close(line.y, 0.0);
        close(line.width, 15.0);
        close(line.height, 10.0);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 3, 3)
        );
        assert!(line.is_last_in_paragraph);
    }

    #[test]
    fn trailing_empty_paragraph_flows_across_frame_boundary() {
        // "abc\n" lays out as "abc" plus a trailing empty paragraph at text.len() == 4.
        let layouts = layout_with_base(
            "abc\n",
            &base_style(),
            &[],
            &[frame(100.0, 10.0), frame(100.0, 10.0)],
        );
        let first = &layouts[0];
        assert_eq!(texts(first), vec!["abc"]);
        assert!(first.has_more);
        assert!(!first.overflow);
        assert_eq!(
            (
                first.lines[0].source_start,
                first.lines[0].source_end,
                first.lines[0].source_resume
            ),
            (0, 3, 4)
        );

        let second = &layouts[1];
        assert_eq!(texts(second), vec![""]);
        assert_eq!(second.lines.len(), 1);
        assert!(!second.overflow);
        assert!(!second.has_more);
        let empty = &second.lines[0];
        assert!(empty.spans.is_empty());
        assert_eq!(
            (empty.source_start, empty.source_end, empty.source_resume),
            (4, 4, 4)
        );
        assert!(empty.is_last_in_paragraph);
        close(empty.x, 0.0);
        close(empty.y, 0.0);
        close(empty.width, 0.0);
        close(empty.height, 10.0);

        // If the last frame cannot fit the trailing empty line either, it becomes the overset
        // marker (still with the zero-length source range at text.len()).
        let layouts = layout_with_base(
            "abc\n",
            &base_style(),
            &[],
            &[frame(100.0, 10.0), frame(100.0, 0.0)],
        );
        let last = &layouts[1];
        assert_eq!(texts(last), vec![""]);
        assert!(last.overflow);
        assert!(last.has_more);
        let empty = &last.lines[0];
        assert_eq!(
            (empty.source_start, empty.source_end, empty.source_resume),
            (4, 4, 4)
        );
        close(empty.y, 0.0);
    }

    #[test]
    fn interior_empty_paragraph_is_reproduced_by_next_frame() {
        // "a\n\nb": the empty paragraph begins at the newline at index 2.
        let layouts = layout_with_base(
            "a\n\nb",
            &base_style(),
            &[],
            &[frame(100.0, 10.0), frame(100.0, 100.0)],
        );
        let first = &layouts[0];
        assert_eq!(texts(first), vec!["a"]);
        assert!(first.has_more);
        assert_eq!(
            (
                first.lines[0].source_start,
                first.lines[0].source_end,
                first.lines[0].source_resume
            ),
            (0, 1, 2)
        );

        let second = &layouts[1];
        assert_eq!(texts(second), vec!["", "b"]);
        assert!(!second.overflow);
        assert!(!second.has_more);
        let empty = &second.lines[0];
        assert!(empty.spans.is_empty());
        assert_eq!(
            (empty.source_start, empty.source_end, empty.source_resume),
            (2, 2, 3)
        );
        assert!(empty.is_last_in_paragraph);
        close(empty.y, 0.0);
        let last = &second.lines[1];
        assert_eq!(
            (last.source_start, last.source_end, last.source_resume),
            (3, 4, 4)
        );
        assert!(last.is_last_in_paragraph);
        close(last.y, 10.0);
    }

    #[test]
    fn justified_lines_stretch_in_flow_but_last_does_not() {
        let mut base = base_style();
        base.align = HorizontalAlign::Justified;
        let layouts = layout_with_base(
            "aa bb cc dd ee ff",
            &base,
            &[],
            &[frame(30.0, 20.0), frame(30.0, 20.0)],
        );
        let first = &layouts[0];
        assert_eq!(texts(first), vec!["aa bb", "cc dd"]);
        assert!(first.has_more);
        assert!(!first.overflow);
        for (line, expected_labels) in first
            .lines
            .iter()
            .zip([vec!["aa", " ", "bb"], vec!["cc", " ", "dd"]])
        {
            assert!(!line.is_last_in_paragraph);
            assert_eq!(span_labels(line), expected_labels);
            assert_eq!(span_widths(line), vec![10.0, 10.0, 10.0]);
            assert_eq!(span_xs(line), vec![0.0, 10.0, 20.0]);
            close(line.x, 0.0);
            close(line.width, 30.0);
        }
        assert_eq!(
            first
                .lines
                .iter()
                .map(|line| line.source_resume)
                .collect::<Vec<_>>(),
            vec![6, 12]
        );

        // "ee ff" ends the paragraph in the second frame: it is not stretched.
        let second = &layouts[1];
        assert_eq!(texts(second), vec!["ee ff"]);
        assert!(!second.overflow);
        assert!(!second.has_more);
        let line = &second.lines[0];
        assert!(line.is_last_in_paragraph);
        assert_eq!(span_labels(line), vec!["ee", " ", "ff"]);
        assert_eq!(span_widths(line), vec![10.0, 5.0, 10.0]);
        assert_eq!(span_xs(line), vec![0.0, 10.0, 15.0]);
        close(line.width, 25.0);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (12, 17, 17)
        );
    }

    #[test]
    fn styled_runs_survive_flow_into_second_frame() {
        // "cc" bold, "ee" Wide; the first frame keeps only "aa" and "bb".
        let text = "aa bb cc dd ee";
        let runs = vec![bold_run(6, 8), wide_run(12, 14)];
        let layouts = layout_with_base(
            text,
            &base_style(),
            &runs,
            &[frame(20.0, 20.0), frame(50.0, 50.0)],
        );
        let first = &layouts[0];
        assert_eq!(texts(first), vec!["aa", "bb"]);
        assert!(first.has_more);
        assert!(!first.overflow);
        assert_eq!(
            first
                .lines
                .iter()
                .map(|line| (line.source_start, line.source_end, line.source_resume))
                .collect::<Vec<_>>(),
            vec![(0, 2, 3), (3, 5, 6)]
        );
        assert!(first
            .lines
            .iter()
            .all(|line| line.spans[0].style == base_style()));

        // Bold "cc" is 2 * 10 * 0.7 = 14 wide, Wide "ee" is 2 * 10 * 1.0 = 20 wide: "cc dd" (29)
        // fits in 50 but adding " ee" (54) does not, so "ee" wraps to the second line.
        let second = &layouts[1];
        assert_eq!(texts(second), vec!["cc dd", "ee"]);
        assert!(!second.overflow);
        assert!(!second.has_more);
        let first_line = &second.lines[0];
        assert_eq!(span_labels(first_line), vec!["cc", " ", "dd"]);
        assert_eq!(span_widths(first_line), vec![14.0, 5.0, 10.0]);
        assert_eq!(span_xs(first_line), vec![0.0, 14.0, 19.0]);
        close(first_line.width, 29.0);
        assert!(!first_line.is_last_in_paragraph);
        assert_eq!(
            (
                first_line.source_start,
                first_line.source_end,
                first_line.source_resume
            ),
            (6, 11, 12)
        );
        assert!(first_line.spans[0].style.bold);
        assert!(!first_line.spans[0].style.italic);
        assert_eq!(first_line.spans[2].style, base_style());
        let second_line = &second.lines[1];
        assert_eq!(span_labels(second_line), vec!["ee"]);
        assert_eq!(second_line.spans[0].style.font_family, "Wide");
        assert!(!second_line.spans[0].style.bold);
        close(second_line.width, 20.0);
        close(second_line.y, 10.0);
        assert!(second_line.is_last_in_paragraph);
        assert_eq!(
            (
                second_line.source_start,
                second_line.source_end,
                second_line.source_resume
            ),
            (12, 14, 14)
        );
    }

    #[test]
    fn vertical_alignment_is_per_frame_and_per_column() {
        // Vertical alignment is a per-frame property (`FlowFrameSpec::vertical_align`); the
        // TextStyle has no vertical-align field.
        let text = "aa\nbb";
        let mut spec = frame(100.0, 100.0);
        spec.padding_pt = [2.0, 3.0, 4.0, 5.0]; // content height 94
        for (align, expected_y) in [
            (VerticalAlign::Top, [2.0_f32, 12.0_f32]),
            (VerticalAlign::Center, [39.0_f32, 49.0_f32]),
            (VerticalAlign::Bottom, [76.0_f32, 86.0_f32]),
        ] {
            spec.vertical_align = align;
            let layouts = layout_with_base(text, &base_style(), &[], std::slice::from_ref(&spec));
            let layout = &layouts[0];
            assert_eq!(texts(layout), vec!["aa", "bb"]);
            for (line, &expected) in layout.lines.iter().zip(expected_y.iter()) {
                close(line.y, expected);
                close(line.x, 5.0); // left padding
            }
        }

        // With two columns, each column is aligned independently within the content height.
        // Content height 35, four 10pt lines: column 0 holds 3 lines (used 30), column 1 holds 1
        // line (used 10).
        let mut two_col = frame(100.0, 35.0);
        two_col.columns = 2;
        two_col.column_gutter_pt = 10.0;
        let text = "aa\nbb\ncc\ndd";
        for (align, expected_y) in [
            (VerticalAlign::Top, [0.0_f32, 10.0, 20.0, 0.0]),
            (VerticalAlign::Center, [2.5_f32, 12.5, 22.5, 12.5]),
            (VerticalAlign::Bottom, [5.0_f32, 15.0, 25.0, 25.0]),
        ] {
            two_col.vertical_align = align;
            let layouts =
                layout_with_base(text, &base_style(), &[], std::slice::from_ref(&two_col));
            let layout = &layouts[0];
            assert!(!layout.overflow);
            assert_eq!(layout.lines.len(), 4);
            assert_eq!(
                layout
                    .lines
                    .iter()
                    .map(|line| line.column)
                    .collect::<Vec<_>>(),
                vec![0, 0, 0, 1]
            );
            for (line, &expected) in layout.lines.iter().zip(expected_y.iter()) {
                close(line.y, expected);
                if line.column == 0 {
                    close(line.x, 0.0);
                } else {
                    close(line.x, 55.0); // column 1 starts at 45 + 10 gutter
                }
            }
        }
    }

    #[test]
    fn empty_inputs_are_safe() {
        let base = base_style();
        assert!(layout_with_base("abc", &base, &[], &[]).is_empty());

        // Empty text: no lines, never overflows, even with auto-shrink enabled.
        let mut spec = frame(100.0, 50.0);
        spec.auto_shrink = true;
        let layouts = layout_with_base("", &base, &[], std::slice::from_ref(&spec));
        assert_eq!(layouts.len(), 1);
        let layout = &layouts[0];
        assert!(layout.lines.is_empty());
        assert!(!layout.overflow);
        assert!(!layout.has_more);
        close(layout.font_size, 10.0);

        // Empty text in a linked chain: each frame gets an empty layout, no overflow.
        let layouts = layout_with_base("", &base, &[], &[frame(100.0, 50.0), frame(100.0, 50.0)]);
        assert_eq!(layouts.len(), 2);
        for layout in &layouts {
            assert!(layout.lines.is_empty());
            assert!(!layout.overflow);
            assert!(!layout.has_more);
            close(layout.font_size, 10.0);
        }
    }

    #[test]
    fn degenerate_and_nonfinite_inputs_are_sanitized() {
        let mut base = base_style();
        base.font_size = f32::NAN;
        base.line_height_factor = 0.0;
        base.align = HorizontalAlign::Center;

        // NaN width, infinite height, NaN/negative padding, zero columns, NaN gutter.
        let mut spec = frame(f32::NAN, f32::INFINITY);
        spec.padding_pt = [f32::NAN, -5.0, f32::INFINITY, 3.0];
        spec.columns = 0;
        spec.column_gutter_pt = f32::NAN;
        spec.vertical_align = VerticalAlign::Center;

        let layouts = layout_with_base("hello world", &base, &[], std::slice::from_ref(&spec));
        let layout = &layouts[0];
        assert_finite_layout(layout);
        close(layout.font_size, 12.0); // NaN base font -> 12pt, factor 0 -> 1.0
        assert!(layout.overflow);
        assert!(layout.has_more);
        // Zero width/height: each glyph gets its own line, the space at the wrap boundary is
        // dropped, and all 10 lines overflow in column 0 below the frame.
        assert_eq!(
            texts(layout),
            vec!["h", "e", "l", "l", "o", "w", "o", "r", "l", "d"]
        );
        for (index, line) in layout.lines.iter().enumerate() {
            close(line.height, 12.0);
            close(line.y, index as f32 * 12.0);
            assert_eq!(line.column, 0);
            close(line.width, 6.0);
            // Centered over-wide glyph in a zero-width column: column x is the 3pt left padding,
            // and (0 - 6) / 2 = -3 centres the glyph around it.
            close(line.x, 0.0);
            assert!(line.source_start <= line.source_end);
            assert!(line.source_end <= line.source_resume);
        }
        assert_eq!(layout.lines[4].source_resume, 6); // the dropped space
        assert!(layout.lines.last().unwrap().is_last_in_paragraph);
        for line in &layout.lines {
            assert!(line.source_start <= 11 && line.source_resume <= 11);
        }
        close(layout.lines.last().unwrap().source_resume as f32, 11.0);
    }

    #[test]
    fn malformed_runs_are_clipped_and_last_wins() {
        // "aébc": a(0) é(1..3) b(3) c(4). Run 2 starts inside 'é' at byte 2; it must snap down to
        // byte 1 and cover "éb". The later runs are malformed/empty and must be ignored.
        let mut bold = base_style();
        bold.bold = true;
        let mut italic = base_style();
        italic.italic = true;
        let runs = vec![
            run_of(0, 999, &bold),
            run_of(2, 4, &italic),
            run_of(4, 2, &bold),
            run_of(100, 200, &italic),
            run_of(0, 0, &bold),
        ];
        let layout = layout_one("aébc", &runs, &frame(100.0, 50.0));
        assert_eq!(texts(&layout), vec!["aébc"]);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["a", "éb", "c"]);
        // "a" and "c" are bold (10 * 0.7 = 7 each); "éb" is italic only (2 * 10 * 0.5 = 10).
        assert_eq!(span_widths(line), vec![7.0, 10.0, 7.0]);
        assert_eq!(span_xs(line), vec![0.0, 7.0, 17.0]);
        close(line.width, 24.0);
        assert!(line.spans[0].style.bold && !line.spans[0].style.italic);
        assert!(!line.spans[1].style.bold && line.spans[1].style.italic);
        assert!(line.spans[2].style.bold && !line.spans[2].style.italic);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 5, 5)
        );
        assert!(line.is_last_in_paragraph);

        // Overlapping well-formed runs: the later range wins where they overlap.
        let layout = layout_one(
            "abcdef",
            &[bold_run(0, 4), italic_run(2, 6)],
            &frame(100.0, 50.0),
        );
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["ab", "cdef"]);
        // "ab" bold = 2 * 10 * 0.7 = 14; "cdef" italic only = 4 * 10 * 0.5 = 20.
        assert_eq!(span_widths(line), vec![14.0, 20.0]);
        assert_eq!(span_xs(line), vec![0.0, 14.0]);
        close(line.width, 34.0);
        assert!(line.spans[0].style.bold && !line.spans[0].style.italic);
        assert!(!line.spans[1].style.bold && line.spans[1].style.italic);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 6, 6)
        );
    }

    #[test]
    fn invalid_font_sizes_fall_back_and_nonfinite_measurer_is_zero() {
        // NaN base font/factor -> 12pt / factor 1.0; NaN run font inherits the base size.
        let mut base = base_style();
        base.font_size = f32::NAN;
        base.line_height_factor = f32::NAN;
        let mut run = base_style();
        run.font_family = "Wide".to_string();
        run.font_size = f32::NAN;
        let layouts = layout_with_base("ab", &base, &[run_of(0, 2, &run)], &[frame(100.0, 100.0)]);
        let layout = &layouts[0];
        close(layout.font_size, 12.0);
        let line = &layout.lines[0];
        assert_eq!(span_labels(line), vec!["ab"]);
        assert_eq!(line.spans[0].style.font_family, "Wide");
        close(line.spans[0].style.font_size, 12.0);
        close(line.spans[0].width, 24.0);
        close(line.height, 12.0);
        close(line.width, 24.0);
        assert!(!layout.overflow);

        // A measurer that returns NaN / negative infinity is treated as zero width.
        struct BadMeasurer;
        impl RichTextMeasurer for BadMeasurer {
            fn measure(&self, _text: &str, style: &TextStyle) -> f32 {
                if style.bold {
                    f32::NAN
                } else {
                    f32::NEG_INFINITY
                }
            }
        }
        let layouts = layout_rich_frames(
            "ab cd",
            &base_style(),
            &[],
            &[frame(100.0, 50.0)],
            &BadMeasurer,
        );
        let layout = &layouts[0];
        assert_finite_layout(layout);
        assert_eq!(texts(layout), vec!["ab cd"]);
        let line = &layout.lines[0];
        assert_eq!(span_widths(line), vec![0.0, 0.0, 0.0]);
        close(line.width, 0.0);
        close(line.x, 0.0);
        assert!(!layout.overflow);
    }

    #[test]
    fn plain_single_frame_matches_text_layout() {
        let approx = ApproxTextMeasurer {
            avg_char_width_em: 0.5,
        };
        type ParityCase<'a> = (&'a str, f32, f32, [f32; 4], usize, f32);
        let cases: [ParityCase<'_>; 4] = [
            ("alpha beta gamma delta", 60.0, 100.0, [0.0; 4], 1, 0.0),
            (
                "l1\nl2\nl3\nl4\nl5\nl6\nl7",
                100.0,
                40.0,
                [2.0, 3.0, 4.0, 5.0],
                2,
                10.0,
            ),
            ("abcdefg hi", 20.0, 200.0, [0.0; 4], 1, 0.0),
            ("alpha\n", 100.0, 100.0, [0.0; 4], 1, 0.0),
        ];
        for (text, width, height, padding, columns, gutter) in cases {
            let legacy = layout_text(
                &TextLayoutInput {
                    text,
                    frame_width: width,
                    frame_height: height,
                    padding_pt: padding,
                    columns,
                    column_gutter_pt: gutter,
                    font_size: 10.0,
                    line_height_factor: 1.0,
                    auto_shrink: false,
                },
                &approx,
            );
            let mut spec = frame(width, height);
            spec.padding_pt = padding;
            spec.columns = columns;
            spec.column_gutter_pt = gutter;
            let layouts = layout_with_base(text, &base_style(), &[], std::slice::from_ref(&spec));
            let ours = &layouts[0];
            assert_eq!(
                ours.lines.len(),
                legacy.lines.len(),
                "line count for {text:?}"
            );
            assert_eq!(ours.overflow, legacy.overflow, "overflow for {text:?}");
            close(ours.font_size, legacy.font_size);
            for (index, (line, legacy_line)) in
                ours.lines.iter().zip(legacy.lines.iter()).enumerate()
            {
                assert_eq!(
                    line_text(line),
                    legacy_line.text,
                    "text mismatch on line {index} for {text:?}"
                );
                close(line.x, legacy_line.x);
                close(line.y, legacy_line.y);
                close(line.width, legacy_line.width);
                close(line.height, legacy_line.line_height);
                assert_eq!(line.column, legacy_line.column);
                if !line.spans.is_empty() {
                    close(line.spans[0].x, line.x);
                }
            }
        }
    }

    #[test]
    fn line_cap_is_enforced() {
        // 20_006 wrapped lines (20_005 "x" paragraphs plus the trailing empty paragraph); the cap
        // is 20_000. The frame is tall enough for every capped line, so only truncation causes
        // overflow.
        let text = "x\n".repeat(20_005);
        let layouts = layout_with_base(&text, &base_style(), &[], &[frame(1000.0, 300_000.0)]);
        let layout = &layouts[0];
        assert_eq!(layout.lines.len(), MAX_RICH_TOTAL_LINES);
        assert!(layout.overflow);
        assert!(layout.has_more);
        assert!(layout.lines.last().unwrap().source_resume < text.len());
        assert_finite_layout(layout);
    }

    #[test]
    fn source_offset_at_point_maps_single_line_start_mid_end() {
        let m = measurer();
        let layout = layout_one("hello world", &[], &frame(100.0, 50.0));
        let lines = &layout.lines;
        // 10pt @ 0.5em: boundaries at 0,5,10,...,55; spans "hello" 0..25, " " 25..30, "world" 30..55.
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, -20.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 12.0, 5.0, &m), Some(2)); // nearest boundary 10
        assert_eq!(source_offset_at_point(lines, 13.0, 5.0, &m), Some(3)); // nearest boundary 15
        assert_eq!(source_offset_at_point(lines, 26.0, 5.0, &m), Some(5)); // after "hello"
        assert_eq!(source_offset_at_point(lines, 52.0, 5.0, &m), Some(10)); // nearest boundary 50
        assert_eq!(source_offset_at_point(lines, 500.0, 5.0, &m), Some(11));
        // The bottom edge of the line box still belongs to the line.
        assert_eq!(source_offset_at_point(lines, 500.0, 10.0, &m), Some(11));
        // Far above the only line maps to the nearest boundary on it.
        assert_eq!(source_offset_at_point(lines, 0.0, -30.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 500.0, -30.0, &m), Some(11));
        // No laid-out lines -> no mapping.
        assert_eq!(source_offset_at_point(&[], 0.0, 0.0, &m), None);
    }

    #[test]
    fn source_offset_at_point_maps_wrapped_lines_and_below_text() {
        let m = measurer();
        let layout = layout_one("one two three", &[], &frame(60.0, 100.0));
        assert_eq!(texts(&layout), vec!["one two", "three"]);
        let lines = &layout.lines;
        // Line 2 top-left; a click exactly on the shared wrap boundary selects the line that
        // starts there (later line on a tie).
        assert_eq!(source_offset_at_point(lines, 0.0, 10.0, &m), Some(8));
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        // End of line 1 (source_end 7) rather than the dropped space / next line (source_resume 8).
        assert_eq!(source_offset_at_point(lines, 36.0, 2.0, &m), Some(7));
        assert_eq!(source_offset_at_point(lines, 5.0, 15.0, &m), Some(9));
        assert_eq!(source_offset_at_point(lines, 100.0, 15.0, &m), Some(13));
        // Below every line -> end of the last line, independent of x.
        for x in [0.0, 30.0, 100.0, 500.0] {
            assert_eq!(source_offset_at_point(lines, x, 90.0, &m), Some(13));
        }
    }

    #[test]
    fn source_offset_at_point_maps_empty_paragraph_lines() {
        let m = measurer();
        let layout = layout_one("alpha\n\nbeta", &[], &frame(200.0, 100.0));
        assert_eq!(texts(&layout), vec!["alpha", "", "beta"]);
        let lines = &layout.lines;
        // Empty paragraph: source range 6..6; any x on the line maps to its newline position.
        assert_eq!(source_offset_at_point(lines, 0.0, 15.0, &m), Some(6));
        assert_eq!(source_offset_at_point(lines, 150.0, 15.0, &m), Some(6));
        // Neighbouring lines remain reachable.
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 150.0, 5.0, &m), Some(5));
        assert_eq!(source_offset_at_point(lines, 0.0, 25.0, &m), Some(7));
        assert_eq!(source_offset_at_point(lines, 150.0, 25.0, &m), Some(11));

        // A trailing newline produces a final empty paragraph that maps to the end of the story.
        let layout = layout_one("abc\n", &[], &frame(200.0, 100.0));
        assert_eq!(texts(&layout), vec!["abc", ""]);
        let lines = &layout.lines;
        assert_eq!(source_offset_at_point(lines, 100.0, 15.0, &m), Some(4));
        assert_eq!(source_offset_at_point(lines, 0.0, 15.0, &m), Some(4));
        assert_eq!(source_offset_at_point(lines, 100.0, 50.0, &m), Some(4));

        // Whitespace-only story: one empty line at the end of the source.
        let layout = layout_one("   ", &[], &frame(200.0, 100.0));
        assert_eq!(texts(&layout), vec![""]);
        assert_eq!(
            source_offset_at_point(&layout.lines, 10.0, 5.0, &m),
            Some(3)
        );
    }

    #[test]
    fn source_offset_at_point_handles_inserted_and_soft_hyphens() {
        let m = measurer();

        // Dictionary hyphenation: "hyphen-" then "ation". The inserted '-' has no source byte, so
        // both sides of it map to the raw break position 6.
        let layouts = layout_with_base(
            "hyphenation",
            &base_style(),
            &[],
            &[hyphen_frame(36.0, 100.0)],
        );
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["hyphen-", "ation"]);
        let lines = &layout.lines;
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 28.0, 5.0, &m), Some(6)); // after 'n'
        assert_eq!(source_offset_at_point(lines, 32.0, 5.0, &m), Some(6)); // on the inserted '-'
        assert_eq!(source_offset_at_point(lines, 35.0, 5.0, &m), Some(6)); // past the inserted '-'
        assert_eq!(source_offset_at_point(lines, 0.0, 15.0, &m), Some(6)); // line 2 start
        assert_eq!(source_offset_at_point(lines, 5.0, 15.0, &m), Some(7));
        assert_eq!(source_offset_at_point(lines, 100.0, 15.0, &m), Some(11));

        // Explicit soft hyphen: "hy-" + "phenation"; the used soft hyphen is skipped (line 1's
        // source range ends before it, line 2 starts after it).
        let layout = layout_one("hy\u{ad}phenation", &[], &frame(50.0, 100.0));
        assert_eq!(texts(&layout), vec!["hy-", "phenation"]);
        let lines = &layout.lines;
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 5.0, 5.0, &m), Some(1));
        assert_eq!(source_offset_at_point(lines, 12.0, 5.0, &m), Some(2)); // before/after "hy-"
        assert_eq!(source_offset_at_point(lines, 15.0, 5.0, &m), Some(2));
        assert_eq!(source_offset_at_point(lines, 0.0, 15.0, &m), Some(4)); // after the soft hyphen
        assert_eq!(source_offset_at_point(lines, 5.0, 15.0, &m), Some(5));
        assert_eq!(source_offset_at_point(lines, 0.0, 90.0, &m), Some(13));
        // The source-aware variant agrees on the used break too.
        assert_eq!(
            source_offset_at_point_with_source("hy\u{ad}phenation", lines, 0.0, 15.0, &m),
            Some(4)
        );

        // Unused soft hyphen inside a line: without source text the public mapper can only trust
        // the line's source boundaries (never the middle of the hidden 2-byte soft hyphen).
        let layout = layout_one("hy\u{ad}phen", &[], &frame(100.0, 50.0));
        assert_eq!(texts(&layout), vec!["hyphen"]);
        let lines = &layout.lines;
        for x in [0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 99.0] {
            let offset = source_offset_at_point(lines, x, 5.0, &m).expect("mapped");
            assert!(offset == 0 || offset == 8, "x={x} mapped to {offset}");
        }
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 99.0, 5.0, &m), Some(8));
        // With the source text, "hy\u{ad}phen" maps carets to 0,1,2 (before the soft hyphen),
        // 5,6,7,8: the soft hyphen itself is skipped without consuming a visible character.
        let source = "hy\u{ad}phen";
        for (x, expected) in [
            (0.0, 0),
            (5.0, 1),
            (10.0, 2),
            (15.0, 5),
            (20.0, 6),
            (25.0, 7),
            (30.0, 8),
            (99.0, 8),
        ] {
            assert_eq!(
                source_offset_at_point_with_source(source, lines, x, 5.0, &m),
                Some(expected),
                "x={x}"
            );
        }
    }

    #[test]
    fn source_offset_at_point_honours_alignment_and_justification() {
        let m = measurer();

        // Center: spans at 12.5..37.5; the blank left margin maps to the first character.
        let mut base = base_style();
        base.align = HorizontalAlign::Center;
        let layouts = layout_with_base("ab cd", &base, &[], &[frame(50.0, 50.0)]);
        let lines = &layouts[0].lines;
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 12.5, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 16.0, 5.0, &m), Some(1)); // nearest 17.5
        assert_eq!(source_offset_at_point(lines, 50.0, 5.0, &m), Some(5));

        // Right: spans at 25..50; the blank left margin maps to the start, the right edge to the end.
        base.align = HorizontalAlign::Right;
        let layouts = layout_with_base("ab cd", &base, &[], &[frame(50.0, 50.0)]);
        let lines = &layouts[0].lines;
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 24.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 47.0, 5.0, &m), Some(4));
        assert_eq!(source_offset_at_point(lines, 48.0, 5.0, &m), Some(5));

        // Justified: whitespace spans are stretched (10 instead of 5), so click positions inside
        // them must be scaled to the span's final width, not its natural measured width.
        base.align = HorizontalAlign::Justified;
        let layouts = layout_with_base("aa bb cc dd", &base, &[], &[frame(50.0, 100.0)]);
        assert_eq!(texts(&layouts[0]), vec!["aa bb cc", "dd"]);
        let lines = &layouts[0].lines;
        assert_eq!(source_offset_at_point(lines, 14.0, 5.0, &m), Some(2)); // stretched gap start
        assert_eq!(source_offset_at_point(lines, 16.0, 5.0, &m), Some(3)); // stretched gap end (20)
        assert_eq!(source_offset_at_point(lines, 49.0, 5.0, &m), Some(8)); // source_end of line 1
        assert_eq!(source_offset_at_point(lines, 5.0, 15.0, &m), Some(10)); // line 2 "dd" mid

        // Vertical centering shifts the line box; clicks above the text resolve to the nearest
        // (first) line and clicks below all text resolve to the end of the last line.
        let mut spec = frame(100.0, 60.0);
        spec.vertical_align = VerticalAlign::Center;
        let layout = layout_one("hi", &[], &spec);
        let lines = &layout.lines;
        close(lines[0].y, 25.0); // (60 - 10) / 2
        assert_eq!(source_offset_at_point(lines, 0.0, 30.0, &m), Some(0));
        assert_eq!(source_offset_at_point(lines, 5.0, 27.0, &m), Some(1)); // after 'h'
        assert_eq!(source_offset_at_point(lines, 0.0, 5.0, &m), Some(0)); // empty top area
        assert_eq!(source_offset_at_point(lines, 12.0, 5.0, &m), Some(2)); // x beyond "hi" (10pt)
        assert_eq!(source_offset_at_point(lines, 0.0, 50.0, &m), Some(2)); // empty bottom area
    }

    #[test]
    fn source_offset_at_point_maps_multi_column_lines() {
        let m = measurer();
        let mut spec = frame(100.0, 40.0);
        spec.padding_pt = [2.0, 3.0, 4.0, 5.0];
        spec.columns = 2;
        spec.column_gutter_pt = 10.0;
        // Content 92x34; column width 41; 10pt lines -> 3 per column. Column 0 x=5, column 1
        // x=56; lines y=2,12,22 (column 0) and 2,12,22,32 (column 1, last line overflows).
        let layout = layout_one("l1\nl2\nl3\nl4\nl5\nl6\nl7", &[], &spec);
        assert_eq!(
            texts(&layout),
            vec!["l1", "l2", "l3", "l4", "l5", "l6", "l7"]
        );
        let lines = &layout.lines;
        // Column 0, second line: x=10 is the boundary after 'l' -> source 4.
        assert_eq!(source_offset_at_point(lines, 10.0, 17.0, &m), Some(4));
        // Column 1, second line: x=61 is the boundary after 'l' -> source 13.
        assert_eq!(source_offset_at_point(lines, 61.0, 17.0, &m), Some(13));
        // The line-index variant exposes the chosen row for caret/selection layers that build
        // their own column-aware galley.
        assert_eq!(
            source_line_offset_at_point_with_source(
                "l1\nl2\nl3\nl4\nl5\nl6\nl7",
                lines,
                10.0,
                17.0,
                &m
            ),
            Some((1, 4))
        );
        assert_eq!(
            source_line_offset_at_point_with_source(
                "l1\nl2\nl3\nl4\nl5\nl6\nl7",
                lines,
                61.0,
                17.0,
                &m
            ),
            Some((4, 13))
        );
        // Same y in both columns: horizontal distance picks the nearer column.
        assert_eq!(source_offset_at_point(lines, 20.0, 7.0, &m), Some(2)); // right of "l1" (ends 15)
        assert_eq!(source_offset_at_point(lines, 40.0, 7.0, &m), Some(9)); // left of "l4" (starts 56)
                                                                           // Exact boundary at y=12, x=56: both the line above and the line starting there tie on
                                                                           // distance; the later line (l5, source 12) wins.
        assert_eq!(source_offset_at_point(lines, 56.0, 12.0, &m), Some(12));
        // Below all lines -> end of the last line ("l7", source 20), independent of x.
        assert_eq!(source_offset_at_point(lines, 0.0, 100.0, &m), Some(20));
        assert_eq!(source_offset_at_point(lines, 56.0, 100.0, &m), Some(20));
        assert_eq!(source_offset_at_point(lines, 70.0, 37.0, &m), Some(20)); // overflow line
    }

    #[test]
    fn source_offset_at_point_maps_below_a_partially_filled_last_column_to_its_end() {
        let m = measurer();
        let mut spec = frame(100.0, 40.0);
        spec.padding_pt = [2.0, 3.0, 4.0, 5.0];
        spec.columns = 2;
        spec.column_gutter_pt = 10.0;
        // Column 0 is full with l1-l3 (y=2,12,22); column 1 holds only l4/l5 (y=2,12).
        // Clicking below column 1's text at y=30 is still inside column 0's last line band
        // (22..32) and not below all lines, so the old nearest-line rule jumped into l3.
        let layout = layout_one("l1\nl2\nl3\nl4\nl5", &[], &spec);
        assert_eq!(texts(&layout), vec!["l1", "l2", "l3", "l4", "l5"]);
        let lines = &layout.lines;
        assert_eq!(source_offset_at_point(lines, 60.0, 30.0, &m), Some(14));
        assert_eq!(source_offset_at_point(lines, 56.0, 30.0, &m), Some(14));
        assert_eq!(
            source_line_offset_at_point_with_source("l1\nl2\nl3\nl4\nl5", lines, 60.0, 30.0, &m),
            Some((4, 14))
        );
        // A click within column 1's text still maps inside l4/l5.
        assert_eq!(source_offset_at_point(lines, 60.0, 7.0, &m), Some(10));
        // Below every line (including column 0) still resolves to the story end.
        assert_eq!(source_offset_at_point(lines, 60.0, 40.0, &m), Some(14));
    }

    #[test]
    fn source_offset_at_point_is_robust_to_odd_geometry_and_measurers() {
        let m = measurer();

        // A measurer returning NaN makes every prefix measure 0 while span widths stay as laid
        // out: the mapper falls back to linear apportion instead of panicking or collapsing.
        struct ZeroMeasurer;
        impl RichTextMeasurer for ZeroMeasurer {
            fn measure(&self, _text: &str, _style: &TextStyle) -> f32 {
                f32::NAN
            }
        }
        let layout = layout_one("abcd", &[], &frame(100.0, 50.0));
        let lines = &layout.lines;
        assert_eq!(
            source_offset_at_point(lines, 0.0, 5.0, &ZeroMeasurer),
            Some(0)
        );
        assert_eq!(
            source_offset_at_point(lines, 2.0, 5.0, &ZeroMeasurer),
            Some(0)
        );
        assert_eq!(
            source_offset_at_point(lines, 3.0, 5.0, &ZeroMeasurer),
            Some(1)
        );
        assert_eq!(
            source_offset_at_point(lines, 25.0, 5.0, &ZeroMeasurer),
            Some(4)
        );

        // Non-finite coordinates: NaN behaves like 0; +/-infinity resolves to the far start/end.
        assert_eq!(
            source_offset_at_point(lines, f32::NAN, f32::NAN, &m),
            Some(0)
        );
        assert_eq!(
            source_offset_at_point(lines, f32::INFINITY, 5.0, &m),
            Some(4)
        );
        assert_eq!(
            source_offset_at_point(lines, f32::NEG_INFINITY, 5.0, &m),
            Some(0)
        );
        assert_eq!(
            source_offset_at_point(lines, 10.0, f32::INFINITY, &m),
            Some(4)
        );
        assert_eq!(
            source_offset_at_point(lines, 10.0, f32::NEG_INFINITY, &m),
            Some(2)
        );

        // Hand-built lines with empty spans and zero-width spans: endpoints still map, ties keep
        // the earliest caret, and an empty paragraph line maps to its source position.
        let style = base_style();
        let line = RichLine {
            spans: vec![
                RichSpan {
                    text: String::new(),
                    style: style.clone(),
                    x: 0.0,
                    width: 0.0,
                },
                RichSpan {
                    text: "ab".to_string(),
                    style: style.clone(),
                    x: 10.0,
                    width: 0.0,
                },
                RichSpan {
                    text: "cd".to_string(),
                    style: style.clone(),
                    x: 10.0,
                    width: 10.0,
                },
            ],
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            column: 0,
            is_last_in_paragraph: true,
            source_start: 0,
            source_end: 4,
            source_resume: 4,
        };
        let line_slice = std::slice::from_ref(&line);
        assert_eq!(source_offset_at_point(line_slice, -10.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(line_slice, 10.0, 5.0, &m), Some(0));
        assert_eq!(source_offset_at_point(line_slice, 15.0, 5.0, &m), Some(3));
        assert_eq!(source_offset_at_point(line_slice, 20.0, 5.0, &m), Some(4));
        assert_eq!(source_offset_at_point(line_slice, 100.0, 5.0, &m), Some(4));
        let empty = RichLine {
            spans: Vec::new(),
            x: 30.0,
            y: 20.0,
            width: 0.0,
            height: 10.0,
            column: 0,
            is_last_in_paragraph: true,
            source_start: 5,
            source_end: 5,
            source_resume: 6,
        };
        assert_eq!(source_offset_at_point(&[empty], 0.0, 25.0, &m), Some(5));

        // Multi-byte characters: every mapped offset is a source character boundary, and a soft
        // hyphen skipped by the source-aware mapper is not consumed.
        let layout = layout_one("é\u{ad}éé", &[], &frame(100.0, 50.0));
        assert_eq!(texts(&layout), vec!["ééé"]);
        let source = "é\u{ad}éé";
        let lines = &layout.lines;
        assert_eq!(
            source_offset_at_point_with_source(source, lines, 5.0, 5.0, &m),
            Some(2)
        );
        assert_eq!(
            source_offset_at_point_with_source(source, lines, 10.0, 5.0, &m),
            Some(6)
        );
        assert_eq!(
            source_offset_at_point_with_source(source, lines, 15.0, 5.0, &m),
            Some(8)
        );
        // Without source text the hidden soft hyphen forces the boundary-safe fallback.
        for x in [0.0, 5.0, 10.0, 15.0, 99.0] {
            let offset = source_offset_at_point(lines, x, 5.0, &m).expect("mapped");
            assert!(
                offset == 0 || offset == 8,
                "x={x} mapped to {offset} (not a source boundary)"
            );
        }
    }

    // =====================================================================
    // Text wrap around obstacles
    // =====================================================================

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

    fn obstacle(
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        mode: TextWrapMode,
        side: TextWrapSide,
    ) -> WrapObstacle {
        WrapObstacle::new(x, y, width, height, &wrap_settings(mode, side))
    }

    #[allow(clippy::too_many_arguments)]
    fn obstacle_with_distances(
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        mode: TextWrapMode,
        side: TextWrapSide,
        top: f32,
        bottom: f32,
        left: f32,
        right: f32,
    ) -> WrapObstacle {
        WrapObstacle::new(
            x,
            y,
            width,
            height,
            &TextWrapSettings {
                mode,
                side,
                top_pt: top,
                bottom_pt: bottom,
                left_pt: left,
                right_pt: right,
            },
        )
    }

    /// Verify that no rendered span of a line intersects the distance-expanded rectangular
    /// exclusion of any obstacle whose vertical band the line overlaps. Ellipse silhouettes are
    /// tested separately because text may legitimately sit in their AABB corners.
    fn assert_lines_avoid_rect_obstacles(layout: &RichFrameLayout, obstacles: &[WrapObstacle]) {
        for line in &layout.lines {
            let line_top = line.y;
            let line_bottom = line.y + line.height;
            for obs in obstacles {
                if obs.mode == TextWrapMode::None || obs.shape != WrapShape::Rect {
                    continue;
                }
                let obs_top = obs.y - obs.top_pt;
                let obs_bottom = obs.y + obs.height + obs.bottom_pt;
                if !(line_bottom > obs_top + 0.001 && line_top < obs_bottom - 0.001) {
                    continue;
                }
                let obs_left = obs.x - obs.left_pt;
                let obs_right = obs.x + obs.width + obs.right_pt;
                for span in &line.spans {
                    let span_left = span.x;
                    let span_right = span.x + span.width;
                    assert!(
                        span_right <= obs_left + 0.01 || span_left >= obs_right - 0.01,
                        "line y={line_top}..{line_bottom} span x={span_left}..{span_right} overlaps obstacle x={obs_left}..{obs_right} (mode {:?}, side {:?})",
                        obs.mode,
                        obs.side
                    );
                }
            }
        }
    }

    #[test]
    fn many_frame_layout_uses_incremental_wrap_instead_of_quadratic_rewrap() {
        #[derive(Default)]
        struct CountingMeasurer {
            calls: std::cell::Cell<usize>,
        }
        impl RichTextMeasurer for CountingMeasurer {
            fn measure(&self, text: &str, style: &TextStyle) -> f32 {
                self.calls.set(self.calls.get() + 1);
                TestMeasurer.measure(text, style)
            }
        }
        let frames = vec![frame(120.0, 80.0); 26];
        let text = "word ".repeat(1000);
        let base = base_style();
        let base_clean = sanitize_base_style(&base);
        let segments = build_style_segments(&text, &base_clean, &[]);
        let batch_measurer = CountingMeasurer::default();
        let batch = layout_multi_frame(&text, &segments, &base_clean, &frames, &batch_measurer);
        let wrap_measurer = CountingMeasurer::default();
        let wrapped = layout_rich_frames(&text, &base, &[], &frames, &wrap_measurer);
        assert_eq!(batch, wrapped);
        assert!(
            wrap_measurer.calls.get() * 3 < batch_measurer.calls.get(),
            "multi-frame layout must not re-wrap the remaining story per frame \
             (wrapped={}, batch={})",
            wrap_measurer.calls.get(),
            batch_measurer.calls.get()
        );
    }

    #[test]
    fn windowed_layout_matches_full_chain_frames() {
        let m = measurer();
        let base = base_style();
        let frames = vec![frame(120.0, 80.0); 6];
        let text = "word ".repeat(180);
        let full = layout_rich_frames(&text, &base, &[], &frames, &m);
        assert!(
            full.iter()
                .filter(|layout| !layout.lines.is_empty())
                .count()
                >= 2
        );
        for (start, end, has_following) in [(2usize, 4usize, true), (4, 5, false)] {
            let previous = &full[start - 1];
            let start_offset = previous
                .lines
                .last()
                .map(|line| line.source_resume)
                .unwrap_or(0);
            let initial_first_line = previous
                .lines
                .last()
                .map(|line| line.is_last_in_paragraph)
                .unwrap_or(true);
            let initial_total: usize = full[..start].iter().map(|layout| layout.lines.len()).sum();
            let window = layout_rich_frames_window(
                &text,
                &base,
                &[],
                &frames[start..=end],
                &m,
                start_offset,
                initial_total,
                initial_first_line,
                has_following,
            );
            assert_eq!(
                window,
                full[start..=end],
                "window {start}..={end} must match the full-chain frames"
            );
        }
    }

    #[test]
    fn wrap_engine_matches_historical_engine_when_no_obstacles_are_present() {
        let m = measurer();
        let base = base_style();
        let base_clean = sanitize_base_style(&base);
        let check = |text: &str, runs: &[StyledRange], frames: &[FlowFrameSpec], label: &str| {
            let segments = build_style_segments(text, &base_clean, runs);
            if frames.len() == 1 {
                let old = layout_single_frame(text, &segments, &base_clean, &frames[0], &m);
                let new =
                    layout_single_frame_wrapping(text, &segments, &base_clean, &frames[0], &m);
                assert_eq!(old, new, "single-frame mismatch: {label}");
            } else {
                let old = layout_multi_frame(text, &segments, &base_clean, frames, &m);
                let new = layout_multi_frame_wrapping(text, &segments, &base_clean, frames, &m);
                assert_eq!(old, new, "multi-frame mismatch: {label}");
            }
        };

        let text = "hello world foo bar baz qux quux corge grault garply waldo fred plugh xyzzy thud\nsecond paragraph with more words to wrap around";
        let mut plain = frame(70.0, 100.0);
        check(text, &[], &[plain.clone()], "plain single");

        plain.auto_shrink = true;
        check(text, &[], &[plain.clone()], "auto-shrink single");
        plain.auto_shrink = false;
        plain.columns = 2;
        plain.column_gutter_pt = 10.0;
        plain.vertical_align = VerticalAlign::Center;
        check(text, &[], &[plain.clone()], "two columns center");
        plain.vertical_align = VerticalAlign::Bottom;
        check(text, &[], &[plain.clone()], "two columns bottom");
        plain.vertical_align = VerticalAlign::Top;
        plain.columns = 1;
        plain.column_gutter_pt = 0.0;

        let hyphen = hyphen_frame(40.0, 120.0);
        check(
            "extraordinary internationalization hyphenation acknowledgment",
            &[],
            std::slice::from_ref(&hyphen),
            "dictionary hyphenation",
        );
        check(
            "soft\u{ad}hyphen\u{ad}ation test",
            &[],
            std::slice::from_ref(&hyphen),
            "soft hyphen",
        );

        let mut no_wrap = frame(40.0, 120.0);
        no_wrap.no_wrap = true;
        check(
            "a very long unwrapped line\nsecond line",
            &[],
            &[no_wrap],
            "no wrap",
        );

        let mut first = frame(60.0, 40.0);
        first.vertical_align = VerticalAlign::Center;
        let mut second = hyphen_frame(50.0, 40.0);
        second.columns = 2;
        second.column_gutter_pt = 5.0;
        second.vertical_align = VerticalAlign::Bottom;
        check(
            "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau",
            &[],
            &[first.clone(), second.clone()],
            "linked flow",
        );
        check(
            "one two\n",
            &[],
            &[first.clone(), second.clone()],
            "trailing newline flow",
        );
        check(
            "\n\nhello\n\nworld\n\n",
            &[],
            &[first, second],
            "empty paragraphs flow",
        );

        // Mixed-size styled runs still match when no obstacle is present (the new engine takes
        // the no-obstacle fast path and must not probe heights differently).
        let mut big = base.clone();
        big.font_size = 24.0;
        let runs = vec![run_of(6, 11, &big)];
        check(
            "hello world foo bar baz qux quux corge grault",
            &runs,
            &[frame(80.0, 100.0)],
            "mixed run sizes",
        );
    }

    #[test]
    fn square_wrap_shrinks_lines_beside_rect_and_restores_full_width_below() {
        let text =
            "aaa bbb ccc ddd eee fff ggg hhh iii jjj kkk lll mmm nnn ooo ppp qqq rrr sss ttt";
        let free = layout_one(text, &[], &frame(100.0, 500.0));
        assert!(free.lines[0].width > 40.0 + EPS);

        let obs = obstacle(
            40.0,
            0.0,
            40.0,
            50.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut spec = frame(100.0, 500.0);
        spec.wrap_obstacles = vec![obs];
        let layout = layout_one(text, &[], &spec);
        assert_lines_avoid_rect_obstacles(&layout, &spec.wrap_obstacles);

        let beside: Vec<_> = layout.lines.iter().filter(|line| line.y < 50.0).collect();
        assert!(!beside.is_empty());
        for line in &beside {
            assert!(line.y + line.height <= 50.0 + EPS);
            // Both sides are exposed; default left alignment picks the 40pt left interval.
            assert!(line.width <= 40.0 + EPS);
            assert!(line.x <= EPS);
            for span in &line.spans {
                assert!(span.x + span.width <= 40.0 + EPS);
            }
        }
        let below: Vec<_> = layout.lines.iter().filter(|line| line.y >= 50.0).collect();
        assert!(!below.is_empty());
        assert!(
            below.iter().any(|line| line.width > 40.0 + EPS),
            "text below the obstacle must return to full width"
        );
    }

    #[test]
    fn wrap_sides_restrict_text_to_the_requested_interval() {
        let text = "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll";
        let make = |side: TextWrapSide| {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle(30.0, 0.0, 20.0, 30.0, TextWrapMode::Square, side)];
            let layout = layout_one(text, &[], &spec);
            assert_lines_avoid_rect_obstacles(&layout, &spec.wrap_obstacles);
            layout
        };

        let left = make(TextWrapSide::LeftSide);
        let left_beside: Vec<_> = left.lines.iter().filter(|line| line.y < 30.0).collect();
        assert!(!left_beside.is_empty());
        for line in left_beside {
            for span in &line.spans {
                assert!(span.x + span.width <= 30.0 + 0.01);
            }
        }

        let right = make(TextWrapSide::RightSide);
        let right_beside: Vec<_> = right.lines.iter().filter(|line| line.y < 30.0).collect();
        assert!(!right_beside.is_empty());
        for line in right_beside {
            assert!(line.x >= 50.0 - 0.01);
            for span in &line.spans {
                assert!(span.x >= 50.0 - 0.01);
                assert!(span.x + span.width <= 100.0 + 0.01);
            }
        }

        // BothSides with left alignment uses the left interval ([0, 30]); LargestGap chooses the
        // wider right interval ([50, 100]).
        let both = make(TextWrapSide::BothSides);
        let both_beside: Vec<_> = both.lines.iter().filter(|line| line.y < 30.0).collect();
        assert!(!both_beside.is_empty());
        for line in both_beside {
            assert!(line.x <= EPS);
            for span in &line.spans {
                assert!(span.x + span.width <= 30.0 + 0.01);
            }
        }
        let largest = make(TextWrapSide::LargestGap);
        let largest_beside: Vec<_> = largest.lines.iter().filter(|line| line.y < 30.0).collect();
        assert!(!largest_beside.is_empty());
        for line in largest_beside {
            assert!((line.x - 50.0).abs() <= 0.01);
            for span in &line.spans {
                assert!(span.x >= 50.0 - 0.01);
                assert!(span.x + span.width <= 100.0 + 0.01);
            }
        }
    }

    #[test]
    fn wrap_both_sides_follows_alignment_when_intervals_are_split() {
        let text = "aa bb cc dd ee ff gg hh ii jj kk ll mm nn oo pp";
        let mut base = base_style();
        base.align = HorizontalAlign::Right;
        let mut spec = frame(100.0, 300.0);
        spec.wrap_obstacles = vec![obstacle(
            30.0,
            0.0,
            20.0,
            40.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layout = layout_with_base(text, &base, &[], &[spec]);
        let layout = &layout[0];
        let beside: Vec<_> = layout.lines.iter().filter(|line| line.y < 40.0).collect();
        assert!(!beside.is_empty());
        for line in beside {
            // Right alignment selects the rightmost interval ([50, 100]).
            assert!(line.x >= 50.0 - 0.01);
            assert!(line.x + line.width <= 100.0 + 0.01);
        }
    }

    #[test]
    fn justification_and_alignment_happen_inside_the_chosen_interval() {
        let text = "aa bb cc dd ee ff gg hh ii jj kk ll mm nn oo pp qq rr ss tt uu vv ww xx yy zz";
        let mut base = base_style();
        base.align = HorizontalAlign::Justified;
        let mut spec = frame(100.0, 300.0);
        spec.wrap_obstacles = vec![obstacle(
            0.0,
            0.0,
            40.0,
            100.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layouts = layout_with_base(text, &base, &[], &[spec.clone()]);
        let layout = &layouts[0];
        let beside: Vec<_> = layout.lines.iter().filter(|line| line.y < 100.0).collect();
        assert!(beside.len() >= 2);
        for line in &beside {
            // The only interval is [40, 100]: non-last lines stretch to the interval's right edge.
            assert!((line.x - 40.0).abs() <= 0.01);
            for span in &line.spans {
                assert!(span.x >= 40.0 - 0.01);
                assert!(span.x + span.width <= 100.0 + 0.01);
            }
            if !line.is_last_in_paragraph {
                assert!((line.width - 60.0).abs() <= 0.05, "width={}", line.width);
            }
        }
        assert_lines_avoid_rect_obstacles(layout, &spec.wrap_obstacles);

        // Centered text chooses the interval nearest the column centre and centers inside it.
        let mut centered_base = base_style();
        centered_base.align = HorizontalAlign::Center;
        let mut centered_spec = frame(100.0, 300.0);
        centered_spec.wrap_obstacles = vec![obstacle(
            30.0,
            0.0,
            20.0,
            100.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layouts = layout_with_base(text, &centered_base, &[], &[centered_spec]);
        let layout = &layouts[0];
        let beside: Vec<_> = layout.lines.iter().filter(|line| line.y < 100.0).collect();
        assert!(!beside.is_empty());
        for line in beside {
            // Left interval [0, 30] centre 15 is 35 from the column centre (50); right interval
            // [50, 100] centre 75 is 25 away, so the right interval wins and the line is centered
            // inside it.
            assert!(line.x >= 50.0 - 0.01);
            assert!(line.x + line.width <= 100.0 + 0.01);
        }
    }

    #[test]
    fn square_wrap_honours_top_bottom_left_and_right_distances() {
        let text = "aa bb cc dd ee ff gg hh ii jj kk ll mm nn oo pp qq rr ss tt";

        // Top distance: the rectangle starts at y=20, but top_pt=5 expands its band to y=15, so the
        // line at y=10..20 is already narrowed.
        let no_top = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle(
                40.0,
                20.0,
                20.0,
                10.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            )];
            layout_one(text, &[], &spec)
        };
        let with_top = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle_with_distances(
                40.0,
                20.0,
                20.0,
                10.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
                5.0,
                0.0,
                0.0,
                0.0,
            )];
            layout_one(text, &[], &spec)
        };
        let line_at = |layout: &RichFrameLayout, y: f32| {
            layout
                .lines
                .iter()
                .find(|line| (line.y - y).abs() <= EPS)
                .expect("line at y")
                .clone()
        };
        assert!(line_at(&no_top, 10.0).width > 40.0 + EPS);
        assert!(line_at(&with_top, 10.0).width <= 40.0 + EPS);
        assert_lines_avoid_rect_obstacles(
            &with_top,
            &[obstacle_with_distances(
                40.0,
                20.0,
                20.0,
                10.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
                5.0,
                0.0,
                0.0,
                0.0,
            )],
        );

        // Bottom distance: the rectangle ends at y=10, but bottom_pt=5 keeps the line at y=10..20
        // narrowed.
        let no_bottom = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle(
                40.0,
                0.0,
                20.0,
                10.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            )];
            layout_one(text, &[], &spec)
        };
        let with_bottom = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle_with_distances(
                40.0,
                0.0,
                20.0,
                10.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
                0.0,
                5.0,
                0.0,
                0.0,
            )];
            layout_one(text, &[], &spec)
        };
        assert!(line_at(&no_bottom, 10.0).width > 40.0 + EPS);
        assert!(line_at(&with_bottom, 10.0).width <= 40.0 + EPS);

        // Left distance expands the exclusion to the left: left_pt=10 leaves only 30pt on the left
        // ("aa bb" = 25pt fits, "aa bb cc" = 40pt does not); without it 40pt is available.
        let no_left = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle(
                40.0,
                0.0,
                20.0,
                80.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            )];
            layout_one(text, &[], &spec)
        };
        let with_left = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle_with_distances(
                40.0,
                0.0,
                20.0,
                80.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
                0.0,
                0.0,
                10.0,
                0.0,
            )];
            layout_one(text, &[], &spec)
        };
        assert!(no_left.lines[0].width > 30.0 + EPS);
        assert!(with_left.lines[0].width <= 30.0 + EPS);
        for span in &with_left.lines[0].spans {
            assert!(span.x + span.width <= 30.0 + 0.01);
        }

        // Right distance with right alignment: right_pt=10 moves the right interval's left edge
        // from 40 to 50, so the first line starts at x=50 instead of x=40.
        let mut base = base_style();
        base.align = HorizontalAlign::Right;
        let no_right = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle(
                20.0,
                0.0,
                20.0,
                80.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            )];
            layout_with_base(text, &base, &[], &[spec]).remove(0)
        };
        let with_right = {
            let mut spec = frame(100.0, 300.0);
            spec.wrap_obstacles = vec![obstacle_with_distances(
                20.0,
                0.0,
                20.0,
                80.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
                0.0,
                0.0,
                0.0,
                10.0,
            )];
            layout_with_base(text, &base, &[], &[spec]).remove(0)
        };
        // Right alignment inside [40, 100]: "aa bb cc dd" (55pt) fits, so line.x = 100 - 55 = 45.
        // With right_pt=10 the interval is [50, 100] (50pt): only "aa bb cc" (40pt) fits, so
        // line.x = 100 - 40 = 60.
        assert!(
            (no_right.lines[0].x - 45.0).abs() <= 0.01,
            "x={}",
            no_right.lines[0].x
        );
        assert!(
            (with_right.lines[0].x - 60.0).abs() <= 0.01,
            "x={}",
            with_right.lines[0].x
        );
        assert!(with_right.lines[0].width <= 50.0 + EPS);
    }

    #[test]
    fn multiple_obstacles_split_and_merge_intervals() {
        // Two overlapping obstacles create a union exclusion [10, 40] for y in 20..50.
        let obs_a = obstacle(
            10.0,
            0.0,
            20.0,
            50.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let obs_b = obstacle(
            25.0,
            20.0,
            15.0,
            40.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut spec = frame(100.0, 400.0);
        spec.wrap_obstacles = vec![obs_a, obs_b];
        let text = "a b c d e f g h i j k l m n o p q r s t u v w x y z a b c d e f g h i j k l m n o p q r s t";
        let layout = layout_one(text, &[], &spec);
        assert_lines_avoid_rect_obstacles(&layout, &spec.wrap_obstacles);
        // Between y=20 and y=50 only 10pt is free on the left, so single letters flow one per line
        // there and no span enters x=10..40.
        for line in layout
            .lines
            .iter()
            .filter(|line| line.y >= 20.0 - EPS && line.y < 50.0 - EPS)
        {
            for span in &line.spans {
                assert!(span.x + span.width <= 10.0 + 0.01 || span.x >= 40.0 - 0.01);
            }
        }
        // After both obstacles the text returns to the full 100pt width.
        let below: Vec<_> = layout.lines.iter().filter(|line| line.y >= 60.0).collect();
        assert!(below.iter().any(|line| line.width > 40.0 + EPS));

        // Two side-by-side obstacles leave only a 10pt gap while both bands intersect; a word
        // wider than that gap pushes the line below both obstacles instead of overlapping them.
        let left_obs = obstacle(
            0.0,
            0.0,
            45.0,
            20.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let right_obs = obstacle(
            55.0,
            0.0,
            45.0,
            20.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut narrow = frame(100.0, 200.0);
        narrow.wrap_obstacles = vec![left_obs, right_obs];
        let layout = layout_one("wwww\nxxxx\nyyyy\nzzzz", &[], &narrow);
        assert_lines_avoid_rect_obstacles(&layout, &narrow.wrap_obstacles);
        let first_below = layout
            .lines
            .iter()
            .find(|line| line.y >= 20.0 - EPS)
            .expect("some line pushed below the obstacles");
        assert!((first_below.y - 20.0).abs() <= 0.01);
    }

    #[test]
    fn jump_mode_skips_the_obstacle_band_at_full_width() {
        let text = "aaaa\nbbbb\ncccc\ndddd\neeee\nffff\ngggg";
        let obs = obstacle(
            20.0,
            20.0,
            30.0,
            30.0,
            TextWrapMode::Jump,
            TextWrapSide::BothSides,
        );
        let mut spec = frame(100.0, 200.0);
        spec.wrap_obstacles = vec![obs];
        let layout = layout_one(text, &[], &spec);
        let ys: Vec<f32> = layout.lines.iter().map(|line| line.y).collect();
        assert_eq!(ys, vec![0.0, 10.0, 50.0, 60.0, 70.0, 80.0, 90.0]);
        for line in &layout.lines {
            // Full width: the lines are not narrowed, only the band y=20..50 is left empty.
            assert!((line.width - 20.0).abs() <= EPS);
            assert!(line.x <= EPS);
        }
        assert_lines_avoid_rect_obstacles(&layout, &spec.wrap_obstacles);
        // Side settings do not change Jump: the band is skipped regardless.
        let mut side_spec = frame(100.0, 200.0);
        side_spec.wrap_obstacles = vec![obstacle(
            20.0,
            20.0,
            30.0,
            30.0,
            TextWrapMode::Jump,
            TextWrapSide::LeftSide,
        )];
        let side_layout = layout_one(text, &[], &side_spec);
        assert_eq!(
            side_layout
                .lines
                .iter()
                .map(|line| line.y)
                .collect::<Vec<_>>(),
            vec![0.0, 10.0, 50.0, 60.0, 70.0, 80.0, 90.0]
        );
    }

    #[test]
    fn tight_and_contour_use_ellipse_chords_and_fall_back_to_bounds_otherwise() {
        let ellipse = |mode: TextWrapMode| {
            WrapObstacle::new(
                30.0,
                40.0,
                40.0,
                40.0,
                &wrap_settings(mode, TextWrapSide::BothSides),
            )
            .with_ellipse()
        };
        // At y=40..50 the ellipse (centre y=60, ry=20) has half-chord 20*sqrt(3)/2 = 17.32.
        let band = available_band(&[ellipse(TextWrapMode::Tight)], 0.0, 100.0, 40.0, 50.0);
        assert_eq!(band.intervals.len(), 2);
        assert!((band.intervals[0].1 - (50.0 - 17.320_508)).abs() <= 0.01);
        assert!((band.intervals[1].0 - (50.0 + 17.320_508)).abs() <= 0.01);
        let square = available_band(&[ellipse(TextWrapMode::Square)], 0.0, 100.0, 40.0, 50.0);
        assert!((square.intervals[0].1 - 30.0).abs() <= EPS);
        let contour = available_band(&[ellipse(TextWrapMode::Contour)], 0.0, 100.0, 40.0, 50.0);
        assert_eq!(contour.intervals, band.intervals);
        // Across the ellipse centre the chord is the full width: same as the bounds.
        let center = available_band(&[ellipse(TextWrapMode::Tight)], 0.0, 100.0, 50.0, 70.0);
        assert!((center.intervals[0].1 - 30.0).abs() <= EPS);
        // A rectangular obstacle never tightens.
        let rect = obstacle(
            30.0,
            40.0,
            40.0,
            40.0,
            TextWrapMode::Tight,
            TextWrapSide::BothSides,
        );
        let rect_band = available_band(&[rect], 0.0, 100.0, 40.0, 50.0);
        assert!((rect_band.intervals[0].1 - 30.0).abs() <= EPS);

        // Layout-level: with the obstacle tight against the left edge, the ellipse lets the line
        // start at x=1.34 instead of x=0.. (square pushes it to x=20).
        let text = "x\nx\nx\nx\nx\nx\nx";
        let mut spec = frame(100.0, 200.0);
        spec.wrap_obstacles = vec![WrapObstacle::new(
            0.0,
            40.0,
            20.0,
            40.0,
            &wrap_settings(TextWrapMode::Tight, TextWrapSide::BothSides),
        )
        .with_ellipse()];
        let tight = layout_one(text, &[], &spec);
        let line_at_40 = tight
            .lines
            .iter()
            .find(|line| (line.y - 40.0).abs() <= EPS)
            .unwrap();
        // Half-chord at y=40..50 for rx=10, ry=20, probe y=50 (ratio 0.5) is 8.66, so the right
        // interval starts at 10 + 8.66 = 18.66.
        assert!((line_at_40.x - 18.66).abs() <= 0.02, "x={}", line_at_40.x);
        assert!(line_at_40.x < 20.0);
        spec.wrap_obstacles = vec![obstacle(
            0.0,
            40.0,
            20.0,
            40.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let square_layout = layout_one(text, &[], &spec);
        let square_at_40 = square_layout
            .lines
            .iter()
            .find(|line| (line.y - 40.0).abs() <= EPS)
            .unwrap();
        assert!((square_at_40.x - 20.0).abs() <= EPS);
    }

    #[test]
    fn wrap_handles_obstacles_outside_the_frame_jump_none_and_malformed_inputs() {
        let text = "hello world foo bar baz qux quux corge grault garply waldo";
        let plain = layout_one(text, &[], &frame(100.0, 200.0));

        // Obstacles outside the frame's column or vertical extent have no effect.
        for obs in [
            obstacle(
                200.0,
                0.0,
                50.0,
                50.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            ),
            obstacle(
                200.0,
                0.0,
                50.0,
                50.0,
                TextWrapMode::Jump,
                TextWrapSide::BothSides,
            ),
            obstacle(
                0.0,
                0.0,
                50.0,
                50.0,
                TextWrapMode::Square,
                TextWrapSide::RightSide,
            ),
            obstacle(
                0.0,
                0.0,
                50.0,
                50.0,
                TextWrapMode::Jump,
                TextWrapSide::BothSides,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let (index, obs) = obs;
            // Index 2/3 sit over the frame, so only the "outside" cases (0/1) must be identical.
            if index >= 2 {
                continue;
            }
            let mut spec = frame(100.0, 200.0);
            spec.wrap_obstacles = vec![obs];
            let layout = layout_one(text, &[], &spec);
            assert_eq!(
                layout, plain,
                "outside obstacle #{index} changed the layout"
            );
        }
        // A Jump obstacle wholly below the frame does not affect the lines inside it.
        let mut below = frame(100.0, 200.0);
        below.wrap_obstacles = vec![obstacle(
            0.0,
            500.0,
            50.0,
            50.0,
            TextWrapMode::Jump,
            TextWrapSide::BothSides,
        )];
        assert_eq!(layout_one(text, &[], &below), plain);

        // Any element with mode None is not an obstacle.
        let mut none_spec = frame(100.0, 200.0);
        none_spec.wrap_obstacles = vec![obstacle(
            0.0,
            0.0,
            50.0,
            100.0,
            TextWrapMode::None,
            TextWrapSide::BothSides,
        )];
        assert_eq!(layout_one(text, &[], &none_spec), plain);

        // Malformed obstacles (NaN/infinity/zero size) are ignored instead of producing NaN geometry.
        let mut malformed = frame(100.0, 200.0);
        malformed.wrap_obstacles = vec![
            WrapObstacle::new(
                f32::NAN,
                0.0,
                10.0,
                10.0,
                &wrap_settings(TextWrapMode::Square, TextWrapSide::BothSides),
            ),
            WrapObstacle::new(
                0.0,
                0.0,
                f32::INFINITY,
                10.0,
                &wrap_settings(TextWrapMode::Square, TextWrapSide::BothSides),
            ),
            WrapObstacle::new(
                0.0,
                0.0,
                0.0,
                10.0,
                &wrap_settings(TextWrapMode::Square, TextWrapSide::BothSides),
            ),
        ];
        let layout = layout_one(text, &[], &malformed);
        assert_eq!(layout, plain);
        assert_finite_layout(&layout);

        // Malformed frame dimensions plus a real obstacle stay finite and terminate.
        let mut malformed_frame = frame(f32::NAN, f32::NAN);
        malformed_frame.padding_pt = [f32::NAN, -3.0, 2.0, f32::INFINITY];
        malformed_frame.column_gutter_pt = f32::NAN;
        malformed_frame.columns = 0;
        malformed_frame.wrap_obstacles = vec![obstacle(
            0.0,
            0.0,
            30.0,
            30.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layout = layout_one(text, &[], &malformed_frame);
        assert_finite_layout(&layout);
    }

    #[test]
    fn wrap_keeps_the_historical_single_glyph_behavior_when_obstacles_are_elsewhere() {
        // Column narrower than one glyph (5pt) with an unrelated obstacle on the page: the old
        // engine places one glyph per line; the wrap engine must not drop the text or report
        // truncation just because the content is wider than the interval.
        let mut spec = frame(4.0, 100.0);
        spec.wrap_obstacles = vec![obstacle(
            50.0,
            0.0,
            10.0,
            10.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layout = layout_one("aaa bbb", &[], &spec);
        assert_eq!(texts(&layout), vec!["a", "a", "a", "b", "b", "b"]);
        assert!(!layout.overflow);
        assert!(layout.lines.iter().all(|line| line.width <= 5.0 + EPS));
        assert_finite_layout(&layout);
    }

    #[test]
    fn wrap_works_with_hyphenation_threaded_frames_columns_and_vertical_alignment() {
        // Hyphenated long word wraps inside the left interval and never crosses the obstacle.
        let obs = obstacle(
            50.0,
            0.0,
            50.0,
            20.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut hyphen = hyphen_frame(100.0, 120.0);
        hyphen.hyphenate = true;
        hyphen.wrap_obstacles = vec![obs];
        let layout = layout_one(
            "extraordinary internationalization acknowledgment",
            &[],
            &hyphen,
        );
        assert_lines_avoid_rect_obstacles(&layout, &hyphen.wrap_obstacles);
        let beside: Vec<_> = layout.lines.iter().filter(|line| line.y < 20.0).collect();
        assert!(!beside.is_empty());
        assert!(beside.iter().all(|line| line.width <= 50.0 + EPS));

        // Soft hyphens still break correctly inside a narrowed interval.
        let mut soft = frame(100.0, 120.0);
        soft.wrap_obstacles = vec![obstacle(
            50.0,
            0.0,
            50.0,
            20.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let soft_layout = layout_one("soft\u{ad}hyphen\u{ad}ation", &[], &soft);
        assert_lines_avoid_rect_obstacles(&soft_layout, &soft.wrap_obstacles);
        assert!(soft_layout.lines.iter().any(|line| {
            line.spans.iter().any(|span| span.text.contains('-'))
                || line.source_resume < "soft\u{ad}hyphen\u{ad}ation".len()
        }));

        // Threaded frames each get their own obstacles; text flows from the first (narrow) frame to
        // the second (full-width) frame.
        let first_obstacle = obstacle(
            40.0,
            0.0,
            60.0,
            100.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut first = frame(100.0, 40.0);
        first.wrap_obstacles = vec![first_obstacle];
        let second = frame(100.0, 100.0);
        let text =
            "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron";
        let layouts = layout_with_base(text, &base_style(), &[], &[first, second]);
        assert_eq!(layouts.len(), 2);
        assert_lines_avoid_rect_obstacles(&layouts[0], &[first_obstacle]);
        assert!(layouts[0].lines.iter().all(|line| line.width <= 40.0 + EPS));
        assert!(layouts[1].lines.iter().any(|line| line.width > 40.0 + EPS));
        // A body line in the second frame is a continuation of the story (the first frame's text
        // resumes in the second), so the combined source ranges cover the story.
        let first_last = layouts[0].lines.last().unwrap();
        let second_first = layouts[1].lines.first().unwrap();
        assert!(second_first.source_start >= first_last.source_start);
        assert!(second_first.source_resume > 0);

        // Vertical alignment: centered text still avoids obstacles after the shift.
        let obs = obstacle(
            30.0,
            0.0,
            40.0,
            100.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut centered = frame(100.0, 200.0);
        centered.vertical_align = VerticalAlign::Center;
        centered.wrap_obstacles = vec![obs];
        let centered_layout = layout_one(
            "aa bb cc dd ee ff gg hh ii jj kk ll mm nn oo pp qq rr ss tt",
            &[],
            &centered,
        );
        assert_lines_avoid_rect_obstacles(&centered_layout, &centered.wrap_obstacles);
        assert_finite_layout(&centered_layout);
        assert!(!centered_layout.lines.is_empty());
        // The block is shifted down from the top (used height < 200 so Center shift > 0).
        assert!(centered_layout.lines[0].y > 0.0);

        // Multi-column + obstacles: no line overlaps the obstacle and the story continues into the
        // second column.
        let mut columns = frame(120.0, 60.0);
        columns.columns = 2;
        columns.column_gutter_pt = 10.0;
        columns.wrap_obstacles = vec![obstacle(
            0.0,
            0.0,
            30.0,
            30.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let columns_layout = layout_one(
            "aa bb cc dd ee ff gg hh ii jj kk ll mm nn oo pp qq rr ss tt uu vv ww xx yy zz",
            &[],
            &columns,
        );
        assert_lines_avoid_rect_obstacles(&columns_layout, &columns.wrap_obstacles);
        assert!(columns_layout.lines.iter().any(|line| line.column == 1));
    }

    #[test]
    fn wrap_preserves_auto_shrink_and_fit_height_measurement() {
        // Auto-shrink: the right interval is only 40pt wide and the frame is short, so the engine
        // must shrink the font until all lines fit; the obstacle must still be avoided.
        let obs = obstacle(
            0.0,
            0.0,
            60.0,
            100.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        );
        let mut spec = frame(100.0, 100.0);
        spec.auto_shrink = true;
        spec.wrap_obstacles = vec![obs];
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega";
        let layout = layout_one(text, &[], &spec);
        assert!(!layout.overflow, "auto-shrink should fit the text");
        assert!(layout.font_size <= 10.0 + EPS);
        assert_finite_layout(&layout);
        assert_lines_avoid_rect_obstacles(&layout, &spec.wrap_obstacles);
        for line in &layout.lines {
            for span in &line.spans {
                assert!(span.x >= 60.0 - 0.01);
            }
        }

        // A frame with a huge obstacle covering the entire width eventually emits overflow lines
        // below the obstacle instead of looping forever.
        let mut blocked = frame(100.0, 50.0);
        blocked.wrap_obstacles = vec![obstacle(
            0.0,
            0.0,
            100.0,
            20.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layout = layout_one("aaaa\nbbbb\ncccc\ndddd\neeee\nffff", &[], &blocked);
        assert!(layout.overflow);
        assert_finite_layout(&layout);
        assert_lines_avoid_rect_obstacles(&layout, &blocked.wrap_obstacles);
        assert!(layout.lines.iter().all(|line| line.y >= 20.0 - EPS));
    }

    #[test]
    fn wrap_grid_never_overlaps_rect_obstacles_or_produces_nonfinite_geometry() {
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega";
        let modes = [
            TextWrapMode::Square,
            TextWrapMode::Tight,
            TextWrapMode::Contour,
            TextWrapMode::Jump,
        ];
        let sides = [
            TextWrapSide::BothSides,
            TextWrapSide::LeftSide,
            TextWrapSide::RightSide,
            TextWrapSide::LargestGap,
        ];
        for mode in modes {
            for side in sides {
                for x in [0.0_f32, 15.0, 35.0, 60.0, 90.0, 150.0] {
                    for y in [0.0_f32, 25.0, 60.0, 120.0] {
                        let mut spec = frame(100.0, 70.0);
                        spec.wrap_obstacles = vec![obstacle(x, y, 25.0, 35.0, mode, side)];
                        let layout = layout_one(text, &[], &spec);
                        assert_finite_layout(&layout);
                        assert_lines_avoid_rect_obstacles(&layout, &spec.wrap_obstacles);
                        if layout.overflow {
                            assert!(layout.has_more);
                        }
                    }
                }
            }
        }
    }

    // =====================================================================
    // First-line / hanging indentation
    // =====================================================================

    #[test]
    fn first_line_indent_positive_applies_to_every_paragraph_only_once() {
        let spec = indented_frame(100.0, 100.0, 20.0);
        let layout = layout_one("one two three four\nfive six seven eight", &[], &spec);
        assert_eq!(
            texts(&layout),
            vec!["one two three", "four", "five six seven", "eight"]
        );
        close(layout.lines[0].x, 20.0);
        close(layout.lines[0].spans[0].x, 20.0);
        assert!(!layout.lines[0].is_last_in_paragraph);
        close(layout.lines[1].x, 0.0);
        assert!(layout.lines[1].is_last_in_paragraph);
        close(layout.lines[2].x, 20.0);
        close(layout.lines[2].spans[0].x, 20.0);
        assert!(!layout.lines[2].is_last_in_paragraph);
        close(layout.lines[3].x, 0.0);
        assert!(layout.lines[3].is_last_in_paragraph);

        close(layout.lines[0].width, 65.0);
        close(layout.lines[1].width, 20.0);
        close(layout.lines[2].width, 70.0);
        close(layout.lines[3].width, 25.0);
        for line in &layout.lines {
            for span in &line.spans {
                assert!(span.x + span.width <= 100.0 + EPS);
            }
        }
        assert_finite_layout(&layout);
    }

    #[test]
    fn hanging_indent_uses_left_padding_and_keeps_continuation_lines_at_normal_left() {
        let mut spec = frame(100.0, 100.0);
        spec.padding_pt = [0.0, 0.0, 0.0, 10.0];
        spec.first_line_indent_pt = -10.0;
        let text = "one two three fours five six seven eight nine\none two three fours";
        let layout = layout_one(text, &[], &spec);
        assert_eq!(
            texts(&layout),
            vec![
                "one two three fours",
                "five six seven",
                "eight nine",
                "one two three fours"
            ]
        );
        // The hanging first line starts in the left padding and uses the wider interval.
        close(layout.lines[0].x, 0.0);
        close(layout.lines[0].width, 95.0);
        assert!(layout.lines[0].spans.iter().all(|span| span.x >= -EPS));
        // Continuation lines stay at the normal content-left (left padding).
        close(layout.lines[1].x, 10.0);
        close(layout.lines[2].x, 10.0);
        assert!(layout.lines[1]
            .spans
            .iter()
            .chain(layout.lines[2].spans.iter())
            .all(|span| span.x >= 10.0 - EPS));
        // The second paragraph's first line hangs again, even though it fits on one line.
        close(layout.lines[3].x, 0.0);
        close(layout.lines[3].width, 95.0);
        assert!(layout.lines[3].is_last_in_paragraph);
        assert_finite_layout(&layout);
    }

    #[test]
    fn negative_first_line_indent_clamps_to_frame_and_column_left_edges() {
        // Column 0 may use the frame's left padding but never leaves the frame.
        let mut spec = frame(100.0, 100.0);
        spec.padding_pt = [0.0, 0.0, 0.0, 4.0];
        spec.first_line_indent_pt = -300.0;
        let layout = layout_one("one two three fours", &[], &spec);
        close(layout.lines[0].x, 0.0);
        assert!(layout
            .lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .all(|span| span.x >= -EPS));
        assert_finite_layout(&layout);

        // Without left padding a hanging indent cannot move left: layout is unchanged.
        let flat = indented_frame(100.0, 100.0, -50.0);
        assert_eq!(
            layout_one("one two three fours", &[], &flat),
            layout_one("one two three fours", &[], &frame(100.0, 100.0))
        );

        // Later columns clamp to their own left edge, not into the gutter/previous column.
        let mut cols = frame(100.0, 10.0);
        cols.columns = 2;
        cols.first_line_indent_pt = -20.0;
        let layout = layout_one("aa\nbb", &[], &cols);
        assert_eq!(layout.lines[0].column, 0);
        close(layout.lines[0].x, 0.0);
        assert_eq!(layout.lines[1].column, 1);
        close(layout.lines[1].x, 50.0);
        assert_finite_layout(&layout);
    }

    #[test]
    fn first_line_indent_respects_columns_and_continuation_lines() {
        // Explicit paragraphs starting in each column each get their first-line indent.
        let mut short = frame(100.0, 10.0);
        short.columns = 2;
        short.first_line_indent_pt = 20.0;
        let layout = layout_one("aa\nbb\ncc", &[], &short);
        assert_eq!(texts(&layout), vec!["aa", "bb", "cc"]);
        assert_eq!(layout.lines[0].column, 0);
        close(layout.lines[0].x, 20.0);
        assert_eq!(layout.lines[1].column, 1);
        close(layout.lines[1].x, 70.0);
        assert_eq!(layout.lines[2].column, 1);
        close(layout.lines[2].x, 70.0);
        assert_finite_layout(&layout);

        // A paragraph that wraps into the next column does not indent its continuation line there.
        let mut long = frame(100.0, 20.0);
        long.columns = 2;
        long.first_line_indent_pt = 20.0;
        let text = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
        let layout = layout_one(text, &[], &long);
        assert_eq!(layout.lines[0].column, 0);
        assert_eq!(line_text(&layout.lines[0]), "one");
        close(layout.lines[0].x, 20.0);
        assert_eq!(layout.lines[1].column, 0);
        assert_eq!(line_text(&layout.lines[1]), "two three");
        close(layout.lines[1].x, 0.0);
        let first_in_col1 = layout
            .lines
            .iter()
            .find(|line| line.column == 1)
            .expect("story must reach column 1");
        assert_eq!(line_text(first_in_col1), "four five");
        close(first_in_col1.x, 50.0);
        assert!(!first_in_col1.is_last_in_paragraph);
        assert_finite_layout(&layout);
    }

    #[test]
    fn first_line_indent_aligns_and_justifies_inside_the_shifted_interval() {
        let spec = indented_frame(100.0, 100.0, 30.0);

        let mut center_style = base_style();
        center_style.align = HorizontalAlign::Center;
        let layouts = layout_with_base("aa bb", &center_style, &[], std::slice::from_ref(&spec));
        // Natural width 25 in the shifted interval [30, 100] (width 70).
        close(layouts[0].lines[0].x, 52.5);
        close(layouts[0].lines[0].width, 25.0);

        let mut right_style = base_style();
        right_style.align = HorizontalAlign::Right;
        let layouts = layout_with_base("aa bb", &right_style, &[], std::slice::from_ref(&spec));
        close(layouts[0].lines[0].x, 75.0);
        close(layouts[0].lines[0].width, 25.0);

        let mut justified = base_style();
        justified.align = HorizontalAlign::Justified;
        let layouts = layout_with_base(
            "aaa bbb ccc ddd eee fff",
            &justified,
            &[],
            std::slice::from_ref(&spec),
        );
        let line = &layouts[0].lines[0];
        assert_eq!(line_text(line), "aaa bbb ccc");
        close(line.x, 30.0);
        close(line.width, 70.0);
        let right = line
            .spans
            .iter()
            .map(|span| span.x + span.width)
            .fold(f32::NEG_INFINITY, f32::max);
        close(right, 100.0);
        assert!(!line.is_last_in_paragraph);
        let last = &layouts[0].lines[1];
        assert!(last.is_last_in_paragraph);
        close(last.x, 0.0);
        assert_finite_layout(&layouts[0]);
    }

    #[test]
    fn first_line_indent_respects_vertical_alignment() {
        let mut spec = frame(100.0, 100.0);
        spec.vertical_align = VerticalAlign::Center;
        spec.first_line_indent_pt = 20.0;
        let layout = layout_one(
            "one two three four five six seven eight nine ten",
            &[],
            &spec,
        );
        assert_eq!(
            texts(&layout),
            vec!["one two three", "four five six seven", "eight nine ten"]
        );
        // Three 10pt lines centered in a 100pt frame: used 30, shift 35.
        close(layout.lines[0].y, 35.0);
        close(layout.lines[1].y, 45.0);
        close(layout.lines[2].y, 55.0);
        close(layout.lines[0].x, 20.0);
        close(layout.lines[1].x, 0.0);
        close(layout.lines[2].x, 0.0);
        assert_finite_layout(&layout);
    }

    #[test]
    fn first_line_indent_works_with_soft_and_dictionary_hyphenation() {
        // Soft hyphen: the wider normal width would fit "extraordinary" whole, but the narrowed
        // first line must break at the explicit soft hyphen.
        let spec = indented_frame(80.0, 100.0, 40.0);
        let text = "extra\u{ad}ordinary";
        let layout = layout_one(text, &[], &spec);
        assert_eq!(texts(&layout), vec!["extra-", "ordinary"]);
        close(layout.lines[0].x, 40.0);
        close(layout.lines[1].x, 0.0);
        assert_eq!(layout.lines[0].source_start, 0);
        assert_eq!(layout.lines[0].source_end, 5);
        assert_eq!(layout.lines[0].source_resume, 7);
        assert_eq!(layout.lines[1].source_start, 7);
        assert_eq!(layout.lines[1].source_resume, text.len());

        // Dictionary hyphenation also wraps at the narrowed first-line width; the continuation
        // line uses the normal full width.
        let mut dict = hyphen_frame(80.0, 100.0);
        dict.first_line_indent_pt = 40.0;
        let layout = layout_one("extraordinary", &[], &dict);
        assert!(layout.lines.len() >= 2);
        assert!(line_text(&layout.lines[0]).ends_with('-'));
        close(layout.lines[0].x, 40.0);
        assert!(layout.lines[1..].iter().all(|line| line.x.abs() <= EPS));
        assert_finite_layout(&layout);
    }

    #[test]
    fn first_line_indent_applies_to_empty_paragraph_lines() {
        let spec = indented_frame(100.0, 100.0, 20.0);
        let layout = layout_one("one\n\ntwo\n", &[], &spec);
        assert_eq!(texts(&layout), vec!["one", "", "two", ""]);
        for line in &layout.lines {
            close(line.x, 20.0);
            assert!(line.is_last_in_paragraph);
        }
        assert!(layout.lines[1].spans.is_empty());
        assert_eq!(layout.lines[1].source_start, 4);
        assert_eq!(layout.lines[1].source_end, 4);
        assert_eq!(layout.lines[1].source_resume, 5);
        // Trailing empty paragraph after the final newline.
        assert_eq!(layout.lines[3].source_start, "one\n\ntwo\n".len());
        assert_eq!(layout.lines[3].source_end, "one\n\ntwo\n".len());
        assert_finite_layout(&layout);
    }

    #[test]
    fn first_line_indent_shifted_interval_is_checked_against_wrap_obstacles() {
        let text = "aa bb cc dd ee ff gg hh ii jj kk ll mm nn oo pp qq rr ss tt uu vv ww xx yy zz";

        // The hanging first line reaches into the left padding; an obstacle there trims its
        // shifted interval exactly like a normal line.
        let mut spec = frame(100.0, 100.0);
        spec.padding_pt = [0.0, 0.0, 0.0, 10.0];
        spec.first_line_indent_pt = -10.0;
        spec.wrap_obstacles = vec![obstacle(
            0.0,
            0.0,
            8.0,
            30.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layout = layout_one(text, &[], &spec);
        assert_lines_avoid_rect_obstacles(&layout, &spec.wrap_obstacles);
        let first = &layout.lines[0];
        close(first.x, 8.0);
        assert!(first.spans.iter().all(|span| span.x >= 8.0 - EPS));
        assert_finite_layout(&layout);
        // Without the obstacle the same first line starts at frame-local 0 (left padding used).
        let mut free = spec.clone();
        free.wrap_obstacles.clear();
        let free_layout = layout_one(text, &[], &free);
        close(free_layout.lines[0].x, 0.0);

        // Positive indent moves the first-line interval right; obstacles entirely left of it are
        // ignored for the first line, while an obstacle in the shifted interval still applies.
        let mut positive = frame(100.0, 100.0);
        positive.first_line_indent_pt = 20.0;
        positive.wrap_obstacles = vec![
            obstacle(
                0.0,
                0.0,
                10.0,
                30.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            ),
            obstacle(
                80.0,
                0.0,
                20.0,
                30.0,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            ),
        ];
        let layout = layout_one(text, &[], &positive);
        assert_lines_avoid_rect_obstacles(&layout, &positive.wrap_obstacles);
        let first = &layout.lines[0];
        close(first.x, 20.0);
        assert!(first
            .spans
            .iter()
            .all(|span| span.x + span.width <= 80.0 + EPS));
        assert_finite_layout(&layout);
    }

    #[test]
    fn first_line_indent_with_no_wrap_shifts_alignment_without_wrapping() {
        let mut spec = frame(60.0, 100.0);
        spec.no_wrap = true;
        spec.first_line_indent_pt = 20.0;
        let layout = layout_one("hello world", &[], &spec);
        assert_eq!(texts(&layout), vec!["hello world"]);
        close(layout.lines[0].x, 20.0);
        close(layout.lines[0].width, 55.0);

        // Center alignment uses the shifted interval [20, 60] (width 40) and may spill.
        let mut center = base_style();
        center.align = HorizontalAlign::Center;
        let layouts = layout_with_base("hello world", &center, &[], std::slice::from_ref(&spec));
        close(layouts[0].lines[0].x, 12.5);

        // A hanging first line with no_wrap also uses the left padding.
        let mut hanging = frame(60.0, 100.0);
        hanging.no_wrap = true;
        hanging.padding_pt = [0.0, 0.0, 0.0, 10.0];
        hanging.first_line_indent_pt = -10.0;
        let layout = layout_one("hello world", &[], &hanging);
        close(layout.lines[0].x, 0.0);
        assert_finite_layout(&layout);
    }

    #[test]
    fn auto_shrink_uses_the_first_line_indent_interval() {
        // At the base 10pt size "hello world" (55pt wide) does not fit the 40pt first-line interval
        // and wraps to two 10pt lines, overflowing the 10pt-high frame. Auto-shrink must fit the
        // whole line into the narrowed first-line interval.
        let mut spec = frame(60.0, 10.0);
        spec.auto_shrink = true;
        spec.first_line_indent_pt = 20.0;
        let layout = layout_one("hello world", &[], &spec);
        assert!(!layout.overflow);
        assert_eq!(texts(&layout), vec!["hello world"]);
        assert!(layout.font_size < 10.0);
        assert!(5.5 * layout.font_size <= 40.0 + 0.2);
        close(layout.lines[0].x, 20.0);
        assert!(layout.lines[0].width <= 40.0 + 0.01);
        assert_finite_layout(&layout);

        // Without the indent the same frame fits at the requested 10pt size on one line.
        let mut plain = frame(60.0, 10.0);
        plain.auto_shrink = true;
        let plain_layout = layout_one("hello world", &[], &plain);
        assert_eq!(plain_layout.font_size, 10.0);
        assert_eq!(texts(&plain_layout), vec!["hello world"]);
    }

    #[test]
    fn first_line_indent_flows_correctly_across_linked_frames() {
        let mut first = indented_frame(100.0, 10.0, 20.0);
        first.columns = 1;
        let mut second = indented_frame(100.0, 30.0, 20.0);
        second.columns = 1;
        let text = "one two three four five\nsix seven eight nine ten";
        let layouts = layout_with_base(text, &base_style(), &[], &[first, second]);
        assert_eq!(layouts.len(), 2);
        let a = &layouts[0];
        let b = &layouts[1];
        assert_eq!(texts(a), vec!["one two three"]);
        close(a.lines[0].x, 20.0);
        assert!(a.has_more);
        assert!(!a.overflow);
        // Frame 2 first emits the continuation "four five" at the normal left, then the next
        // paragraph's first line with the indent.
        assert_eq!(texts(b), vec!["four five", "six seven eight", "nine ten"]);
        close(b.lines[0].x, 0.0);
        close(b.lines[1].x, 20.0);
        close(b.lines[2].x, 0.0);
        assert_finite_layout(a);
        assert_finite_layout(b);

        // A frame that fits zero lines passes the paragraph's first-line status to the next frame.
        let zero = indented_frame(100.0, 0.0, 20.0);
        let next = indented_frame(100.0, 20.0, 20.0);
        let layouts = layout_with_base("one two three four", &base_style(), &[], &[zero, next]);
        assert!(layouts[0].lines.is_empty());
        assert!(layouts[0].has_more);
        assert_eq!(texts(&layouts[1]), vec!["one two three", "four"]);
        close(layouts[1].lines[0].x, 20.0);
        close(layouts[1].lines[1].x, 0.0);
    }

    #[test]
    fn source_mapping_uses_the_shifted_first_line_geometry() {
        let spec = indented_frame(100.0, 100.0, 30.0);
        let text = "hello world";
        let layout = layout_one(text, &[], &spec);
        let m = measurer();
        // First-line spans start at x=30; 12pt into "hello" is caret offset 2 (as at x=12 in a
        // frame without the indent).
        assert_eq!(
            source_offset_at_point_with_source(text, &layout.lines, 42.0, 5.0, &m),
            Some(2)
        );
        assert_eq!(
            source_offset_at_point_with_source(text, &layout.lines, 0.0, 5.0, &m),
            Some(0)
        );
        let plain = layout_one(text, &[], &frame(100.0, 100.0));
        assert_eq!(
            source_offset_at_point_with_source(text, &plain.lines, 12.0, 5.0, &m),
            Some(2)
        );
    }

    #[test]
    fn first_line_indent_sanitizes_nonfinite_and_extreme_values() {
        assert_eq!(FlowFrameSpec::default().first_line_indent(), 0.0);
        let text = "hello world foo bar";
        let plain = layout_one(text, &[], &frame(100.0, 100.0));
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let spec = indented_frame(100.0, 100.0, bad);
            assert_eq!(layout_one(text, &[], &spec), plain, "indent {bad}");
        }

        // Extreme positive: clamped to a 1pt first-line interval at the column's right edge.
        let big = indented_frame(100.0, 100.0, 1.0e9);
        let layout = layout_one(text, &[], &big);
        assert_finite_layout(&layout);
        close(layout.lines[0].x, 99.0);
        assert_eq!(big.first_line_indent(), MAX_FIRST_LINE_INDENT_PT);

        // Extreme negative: clamped to the frame's left edge (left padding = 10).
        let mut small = frame(100.0, 100.0);
        small.padding_pt = [0.0, 0.0, 0.0, 10.0];
        small.first_line_indent_pt = -1.0e9;
        let layout = layout_one(text, &[], &small);
        assert_finite_layout(&layout);
        close(layout.lines[0].x, 0.0);
        assert_eq!(small.first_line_indent(), -MAX_FIRST_LINE_INDENT_PT);
    }

    // -----------------------------------------------------------------------
    // Paragraph spacing
    // -----------------------------------------------------------------------

    fn paragraph_base(before: f32, after: f32) -> TextStyle {
        let mut base = base_style();
        base.space_before_pt = before;
        base.space_after_pt = after;
        base
    }

    fn line_ys(layout: &RichFrameLayout) -> Vec<f32> {
        layout.lines.iter().map(|line| line.y).collect()
    }

    #[test]
    fn paragraph_spacing_adds_gap_only_between_paragraphs() {
        // 6pt after + 4pt before = a 10pt gap; line boxes stay 10pt tall.
        let base = paragraph_base(4.0, 6.0);
        let spec = frame(100.0, 100.0);
        let layouts = layout_with_base("aa\nbb\ncc", &base, &[], std::slice::from_ref(&spec));
        let layout = &layouts[0];
        assert_eq!(texts(layout), vec!["aa", "bb", "cc"]);
        for (line, expected) in layout.lines.iter().zip([0.0, 20.0, 40.0]) {
            close(line.y, expected);
            close(line.height, 10.0);
        }
        assert!(!layout.overflow);
        assert_finite_layout(layout);

        // Bottom alignment uses the gap-inclusive block height (10 + 20 + 20 = 50), so there is no
        // leading gap before the first paragraph and no trailing gap after the last one.
        let mut bottom = spec;
        bottom.vertical_align = VerticalAlign::Bottom;
        let layouts = layout_with_base("aa\nbb\ncc", &base, &[], &[bottom]);
        for (line, expected) in layouts[0].lines.iter().zip([50.0, 70.0, 90.0]) {
            close(line.y, expected);
        }

        // No spacing means the historical line positions (no accidental leading/trailing gap).
        let plain = layout_with_base("aa\nbb\ncc", &base_style(), &[], &[frame(100.0, 100.0)]);
        assert_eq!(line_ys(&plain[0]), vec![0.0, 10.0, 20.0]);
    }

    #[test]
    fn paragraph_spacing_default_zero_is_identical_to_explicit_zero() {
        // Old documents omit both fields. A style with the serde default and a style that spells
        // out zero spacing must produce byte-identical layouts (no hidden gap, no path change).
        let text = "aa\n\nbb\ncc";
        let frames = [frame(100.0, 25.0), frame(100.0, 100.0)];
        let default_layouts = layout_with_base(text, &base_style(), &[], &frames);
        let mut explicit_zero = base_style();
        explicit_zero.space_before_pt = 0.0;
        explicit_zero.space_after_pt = 0.0;
        let zero_layouts = layout_with_base(text, &explicit_zero, &[], &frames);
        assert_eq!(default_layouts, zero_layouts);
        // Lines follow one another directly when no paragraph spacing is configured.
        let single = layout_with_base(text, &explicit_zero, &[], &[frame(100.0, 100.0)]);
        for pair in single[0].lines.windows(2) {
            close(pair[1].y, pair[0].y + pair[0].height);
        }
    }

    #[test]
    fn paragraph_spacing_handles_empty_and_trailing_paragraphs() {
        let base = paragraph_base(4.0, 6.0);
        let layout = &layout_with_base("aa\n\nbb", &base, &[], &[frame(100.0, 100.0)])[0];
        // The empty paragraph is a real paragraph with one 10pt line and gaps on both sides.
        assert_eq!(texts(layout), vec!["aa", "", "bb"]);
        for (line, expected) in layout.lines.iter().zip([0.0, 20.0, 40.0]) {
            close(line.y, expected);
            close(line.height, 10.0);
        }
        assert_eq!(layout.lines[1].source_start, 3);
        assert_eq!(layout.lines[1].source_end, 3);
        assert!(layout.lines[1].spans.is_empty());

        // A final newline creates a trailing empty paragraph. The gap precedes that paragraph and
        // no gap follows it.
        let layout = &layout_with_base("aa\n", &base, &[], &[frame(100.0, 100.0)])[0];
        assert_eq!(texts(layout), vec!["aa", ""]);
        close(layout.lines[0].y, 0.0);
        close(layout.lines[1].y, 20.0);
        assert_eq!(layout.lines[1].source_start, 3);
    }

    #[test]
    fn paragraph_spacing_keeps_the_transition_at_the_real_paragraph_boundary() {
        // 5pt/char with a 50pt column: paragraph 1 wraps as "aaaa bbbb" / "cccc"; paragraph 2 is
        // "dddd". Frame 1 holds only the first line, so the split paragraph continues at the top
        // of frame 2 with no gap there; the 10pt gap appears before "dddd" inside frame 2.
        let base = paragraph_base(0.0, 10.0);
        let first = frame(50.0, 10.0);
        let second = frame(50.0, 30.0);
        let layouts = layout_with_base("aaaa bbbb cccc\ndddd", &base, &[], &[first, second]);
        assert_eq!(texts(&layouts[0]), vec!["aaaa bbbb"]);
        assert_eq!(texts(&layouts[1]), vec!["cccc", "dddd"]);
        // Continuation of the split paragraph starts at the frame top, not after a gap.
        close(layouts[1].lines[0].y, 0.0);
        // The transition between paragraph 1's last line and paragraph 2's first line keeps its gap.
        close(layouts[1].lines[1].y, 20.0);
        assert!(!layouts[0].overflow && layouts[0].has_more);
        assert!(!layouts[1].overflow && !layouts[1].has_more);
        assert_finite_layout(&layouts[0]);
        assert_finite_layout(&layouts[1]);
    }

    #[test]
    fn paragraph_spacing_counts_toward_capacity_and_is_dropped_at_column_and_frame_tops() {
        // Two 10pt lines plus a 10pt gap need 30pt; without the gap they fit in 25pt.
        let base = paragraph_base(0.0, 10.0);
        let layouts = layout_with_base("aa\nbb", &base, &[], &[frame(100.0, 25.0)]);
        let layout = &layouts[0];
        assert!(layout.overflow);
        assert_eq!(texts(layout), vec!["aa", "bb"]);
        close(layout.lines[1].y, 20.0);

        // Linked frames: frame 1 cannot fit the second paragraph with its gap, so it flows to
        // frame 2, where the top-of-frame gap is dropped and the line starts at y = 0.
        let layouts = layout_with_base(
            "aa\nbb",
            &base,
            &[],
            &[frame(100.0, 25.0), frame(100.0, 20.0)],
        );
        assert!(layouts[0].has_more);
        assert_eq!(texts(&layouts[0]), vec!["aa"]);
        assert_eq!(texts(&layouts[1]), vec!["bb"]);
        close(layouts[1].lines[0].y, 0.0);
        assert!(!layouts[1].overflow && !layouts[1].has_more);

        // Two columns: the first two paragraphs fit column 0 with a gap; the third cannot fit
        // column 0 with its gap, moves to column 1 at the top (gap dropped), and the fourth
        // paragraph inside column 1 keeps its gap.
        let mut columns = frame(100.0, 30.0);
        columns.columns = 2;
        let layout = &layout_with_base("aa\nbb\ncc\ndd", &base, &[], &[columns])[0];
        let geometry: Vec<(usize, f32)> = layout
            .lines
            .iter()
            .map(|line| (line.column, line.y))
            .collect();
        assert_eq!(geometry.len(), 4);
        assert_eq!(geometry[0].0, 0);
        close(geometry[0].1, 0.0);
        assert_eq!(geometry[1].0, 0);
        close(geometry[1].1, 20.0);
        assert_eq!(geometry[2].0, 1);
        close(geometry[2].1, 0.0);
        assert_eq!(geometry[3].0, 1);
        close(geometry[3].1, 20.0);
        assert!(!layout.overflow);
        assert_finite_layout(layout);
    }

    #[test]
    fn paragraph_spacing_wrap_engine_with_indent_obstacle_and_linked_frames() {
        // The nonzero indent/obstacle select the wrap-aware engine. The 10pt gap pushes the second
        // paragraph's line band into the obstacle band, so it must wrap beside the obstacle.
        let base = paragraph_base(0.0, 10.0);
        let mut spec = indented_frame(100.0, 100.0, 10.0);
        spec.wrap_obstacles = vec![obstacle(
            0.0,
            20.0,
            50.0,
            10.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        let layout = &layout_with_base("aa\nbb", &base, &[], &[spec])[0];
        assert_eq!(texts(layout), vec!["aa", "bb"]);
        close(layout.lines[0].y, 0.0);
        close(layout.lines[0].x, 10.0);
        close(layout.lines[1].y, 20.0);
        assert!(
            layout.lines[1].x >= 50.0,
            "the second line must avoid the obstacle band: x={}",
            layout.lines[1].x
        );
        assert_finite_layout(layout);

        // Wrap-aware linked frames: the gap counts toward frame 1 capacity, then is dropped at the
        // top of frame 2.
        let first = indented_frame(100.0, 25.0, 10.0);
        let second = indented_frame(100.0, 20.0, 10.0);
        let layouts = layout_with_base("aa\nbb", &base, &[], &[first, second]);
        assert_eq!(texts(&layouts[0]), vec!["aa"]);
        assert_eq!(texts(&layouts[1]), vec!["bb"]);
        close(layouts[1].lines[0].y, 0.0);
        close(layouts[1].lines[0].x, 10.0);
        assert!(!layouts[1].overflow && !layouts[1].has_more);
    }

    #[test]
    fn paragraph_spacing_sanitizes_values_and_runs_do_not_override_it() {
        assert_eq!(paragraph_spacing_gap_pt(&TextStyle::default()), 0.0);
        let mut base = base_style();
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            base.space_before_pt = bad;
            base.space_after_pt = bad;
            assert_eq!(paragraph_spacing_gap_pt(&base), 0.0, "bad value {bad}");
        }
        base.space_before_pt = -5.0;
        base.space_after_pt = 4.0;
        assert_eq!(paragraph_spacing_gap_pt(&base), 4.0);
        base.space_before_pt = 1.0e9;
        base.space_after_pt = 1.0e9;
        assert_eq!(
            paragraph_spacing_gap_pt(&base),
            2.0 * MAX_TEXT_PARAGRAPH_SPACE_PT
        );

        let plain = layout_with_base("aa\nbb", &base_style(), &[], &[frame(100.0, 100.0)]);
        let mut nan_base = base_style();
        nan_base.space_before_pt = f32::NAN;
        nan_base.space_after_pt = f32::INFINITY;
        let nan_layout = layout_with_base("aa\nbb", &nan_base, &[], &[frame(100.0, 100.0)]);
        // The base style is carried verbatim into spans, but non-finite spacing contributes no gap
        // and leaves the layout geometry identical.
        assert_eq!(texts(&nan_layout[0]), texts(&plain[0]));
        assert_eq!(line_ys(&nan_layout[0]), line_ys(&plain[0]));

        let huge = layout_with_base(
            "aa\nbb",
            &paragraph_base(1.0e9, 1.0e9),
            &[],
            &[frame(100.0, 100.0)],
        );
        assert_finite_layout(&huge[0]);
        close(huge[0].lines[1].y, 10.0 + 2.0 * MAX_TEXT_PARAGRAPH_SPACE_PT);

        // A run may carry spacing fields, but paragraph-level fields always come from the base.
        let spaced = paragraph_base(0.0, 10.0);
        let mut run = base_style();
        run.bold = true;
        run.space_before_pt = 999.0;
        run.space_after_pt = 0.0;
        let run_layout = layout_with_base(
            "aa\nbb",
            &spaced,
            &[run_of(0, 2, &run)],
            &[frame(100.0, 100.0)],
        );
        close(run_layout[0].lines[1].y, 20.0);
        assert_eq!(run_layout[0].lines[0].spans[0].style.space_after_pt, 10.0);
        assert_eq!(run_layout[0].lines[0].spans[0].style.space_before_pt, 0.0);
    }

    #[test]
    fn paragraph_spacing_click_mapping_crosses_gaps_without_fake_lines() {
        let base = paragraph_base(0.0, 10.0);
        let layout = &layout_with_base("aa\nbb", &base, &[], &[frame(100.0, 100.0)])[0];
        assert_eq!(texts(layout), vec!["aa", "bb"]);
        close(layout.lines[0].y, 0.0);
        close(layout.lines[1].y, 20.0);
        let m = measurer();
        // Above the gap midpoint the click belongs to paragraph 1; below it, to paragraph 2.
        assert_eq!(
            source_offset_at_point(&layout.lines, 100.0, 12.0, &m),
            Some(2)
        );
        assert_eq!(
            source_offset_at_point(&layout.lines, 0.0, 18.0, &m),
            Some(3)
        );
        // Exactly in the middle the tie prefers the later line (start of paragraph 2).
        assert_eq!(
            source_offset_at_point(&layout.lines, 0.0, 15.0, &m),
            Some(3)
        );
        // Below all lines still maps to the end of the story.
        assert_eq!(
            source_offset_at_point(&layout.lines, 0.0, 100.0, &m),
            Some(5)
        );
    }

    #[test]
    fn paragraph_spacing_auto_shrink_accounts_for_the_gap() {
        // 10pt lines with a fixed 10pt gap need 30pt at the base size; the 25pt frame must shrink
        // the font so 2 * font_size + 10 <= 25. Without spacing autoshrink keeps the base size.
        let mut spec = frame(100.0, 25.0);
        spec.auto_shrink = true;
        let spaced = layout_with_base("aa\nbb", &paragraph_base(0.0, 10.0), &[], &[spec.clone()]);
        let layout = &spaced[0];
        assert!(!layout.overflow);
        assert!(layout.font_size < 10.0);
        close(layout.lines[1].y, layout.lines[0].height + 10.0);
        assert_finite_layout(layout);

        let plain = layout_with_base("aa\nbb", &base_style(), &[], &[spec]);
        assert_eq!(plain[0].font_size, 10.0);
        assert_eq!(plain[0].lines.len(), 2);
        assert!(!plain[0].overflow);
    }

    #[test]
    fn empty_story_line_uses_padding_alignment_indent_and_vertical_align() {
        let mut base = base_style();
        base.font_size = 12.0;
        base.line_height_factor = 1.25;
        base.align = HorizontalAlign::Left;
        let mut spec = frame(120.0, 80.0);
        spec.padding_pt = [4.0, 5.0, 6.0, 7.0];
        // Content box: x 7..115 (108 wide), y 4..74 (70 high); one 15pt line.
        let line = empty_story_line(&base, &spec).expect("empty first line");
        assert!(line.spans.is_empty());
        close(line.x, 7.0);
        close(line.y, 4.0);
        close(line.width, 0.0);
        close(line.height, 15.0);
        assert_eq!(
            (line.source_start, line.source_end, line.source_resume),
            (0, 0, 0)
        );

        base.align = HorizontalAlign::Center;
        let centered = empty_story_line(&base, &spec).expect("centered empty line");
        close(centered.x, 7.0 + 108.0 * 0.5);
        close(centered.y, 4.0);
        base.align = HorizontalAlign::Right;
        let right = empty_story_line(&base, &spec).expect("right empty line");
        close(right.x, 7.0 + 108.0);
        base.align = HorizontalAlign::Justified;
        let justified = empty_story_line(&base, &spec).expect("justified empty line");
        close(justified.x, 7.0);

        // Vertical alignment shifts the caret line like any other single line.
        base.align = HorizontalAlign::Left;
        spec.vertical_align = VerticalAlign::Center;
        let v_center = empty_story_line(&base, &spec).expect("vertically centered empty line");
        close(v_center.y, 4.0 + (70.0 - 15.0) * 0.5);
        spec.vertical_align = VerticalAlign::Bottom;
        let v_bottom = empty_story_line(&base, &spec).expect("bottom empty line");
        close(v_bottom.y, 4.0 + (70.0 - 15.0));
        spec.vertical_align = VerticalAlign::Top;

        // Positive first-line indent narrows the first-line interval; alignment stays inside it.
        spec.first_line_indent_pt = 10.0;
        base.align = HorizontalAlign::Left;
        let indented = empty_story_line(&base, &spec).expect("indented empty line");
        close(indented.x, 17.0);
        base.align = HorizontalAlign::Center;
        let indented_center = empty_story_line(&base, &spec).expect("indented centered line");
        close(indented_center.x, 17.0 + (108.0 - 10.0) * 0.5);
        base.align = HorizontalAlign::Right;
        let indented_right = empty_story_line(&base, &spec).expect("indented right line");
        close(indented_right.x, 7.0 + 108.0);

        // Empty text is never auto-shrunk, so the base line height is kept even with auto-shrink.
        spec.first_line_indent_pt = 0.0;
        spec.auto_shrink = true;
        base.align = HorizontalAlign::Left;
        let unshrunk = empty_story_line(&base, &spec).expect("auto-shrink empty line");
        close(unshrunk.height, 15.0);
        spec.auto_shrink = false;

        // Obstacles (line-band-specific) have no safe synthetic first line: the caller keeps the
        // legacy editor. Multi-column frames start in column 0; artistic/no-wrap uses the same
        // empty first line.
        let mut blocked = spec.clone();
        blocked.wrap_obstacles = vec![obstacle(
            10.0,
            10.0,
            20.0,
            20.0,
            TextWrapMode::Square,
            TextWrapSide::BothSides,
        )];
        assert!(empty_story_line(&base, &blocked).is_none());
        let mut two_columns = spec.clone();
        two_columns.columns = 2;
        let multi_column =
            empty_story_line(&base, &two_columns).expect("multi-column empty first line");
        close(multi_column.x, 7.0);
        close(multi_column.y, 4.0);
        close(multi_column.width, 0.0);
        let mut no_wrap = spec.clone();
        no_wrap.no_wrap = true;
        let no_wrap_line =
            empty_story_line(&base, &no_wrap).expect("no-wrap still has an empty first line");
        close(no_wrap_line.x, 7.0);
        close(no_wrap_line.y, 4.0);
        close(no_wrap_line.height, 15.0);
    }
}
