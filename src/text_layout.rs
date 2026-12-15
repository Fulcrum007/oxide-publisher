//! Shared text layout core for canvas rendering, preflight and exporters (v1.3).
//!
//! [`layout_text`] wraps text into lines, flows those lines through columns and (when requested)
//! binary-searches a fitting font size. It is deliberately free of egui/rendering dependencies:
//! callers provide a [`TextMeasurer`] (`ui_canvas` supplies an egui-backed one, preflight uses
//! [`ApproxTextMeasurer`]).
//!
//! ## Coordinate contract
//!
//! `TextLayoutLine::x` / `y` are the line's top-left corner **relative to the frame's top-left**,
//! including the frame padding: `x` is the left edge of the line's column and `y` is the top of
//! the line box. Horizontal alignment (left/center/right/justify) and vertical alignment are
//! applied by the consumer using [`TextLayoutInput::column_width`],
//! [`TextLayoutInput::column_x`] and the returned line positions. `TextLayoutLine::width` is the
//! measured advance width of the line's text (not the column width).

/// Lowest font size (pt) that auto-shrink may choose.
pub const MIN_AUTO_SHRINK_FONT_PT: f32 = 5.0;
/// Column count accepted by the layout core (matches the document model / UI limit).
pub const MAX_LAYOUT_COLUMNS: usize = 6;
/// Tolerance for width/height comparisons and the auto-shrink stopping range (points).
const EPS: f32 = 0.001;
/// Auto-shrink binary search stops once the candidate range is this small (points).
const SHRINK_STOP_PT: f32 = 0.05;

/// Measures the advance width (in points at 1x scale) of a single line of text.
pub trait TextMeasurer {
    /// Advance width of `text` rendered on one line at `font_size` points.
    fn measure_width(&self, text: &str, font_size: f32) -> f32;
}

/// Deterministic fallback measurer: every character counts as `avg_char_width_em * font_size`.
///
/// The default `avg_char_width_em` is `0.55`, matching the historical preflight estimate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApproxTextMeasurer {
    pub avg_char_width_em: f32,
}

impl Default for ApproxTextMeasurer {
    fn default() -> Self {
        Self {
            avg_char_width_em: 0.55,
        }
    }
}

impl ApproxTextMeasurer {
    /// Create a measurer, sanitizing non-finite/negative factors to the default `0.55`.
    pub fn new(avg_char_width_em: f32) -> Self {
        let em = if avg_char_width_em.is_finite() && avg_char_width_em > 0.0 {
            avg_char_width_em
        } else {
            0.55
        };
        Self {
            avg_char_width_em: em,
        }
    }
}

impl TextMeasurer for ApproxTextMeasurer {
    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        let em = if self.avg_char_width_em.is_finite() {
            self.avg_char_width_em.max(0.0)
        } else {
            0.55
        };
        let size = if font_size.is_finite() {
            font_size.max(0.0)
        } else {
            0.0
        };
        text.chars().count() as f32 * size * em
    }
}

/// Inputs to [`layout_text`]. All lengths are in points.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayoutInput<'a> {
    pub text: &'a str,
    pub frame_width: f32,
    pub frame_height: f32,
    /// `[top, right, bottom, left]` — same order as `ElementPayload::TextFrame::padding_pt`.
    pub padding_pt: [f32; 4],
    pub columns: usize,
    pub column_gutter_pt: f32,
    pub font_size: f32,
    pub line_height_factor: f32,
    pub auto_shrink: bool,
}

/// One laid-out line. See the module docs for the coordinate contract.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayoutLine {
    pub text: String,
    /// Zero-based column index (columns are filled top-to-bottom, left-to-right).
    pub column: usize,
    /// Left edge of the line's column, relative to the frame top-left (padding included).
    pub x: f32,
    /// Top edge of the line box, relative to the frame top-left (padding included).
    pub y: f32,
    /// Measured advance width of `text` at the result's `font_size`.
    pub width: f32,
    /// `font_size * line_height_factor`.
    pub line_height: f32,
}

/// Result of [`layout_text`].
///
/// `lines` contains **all** wrapped lines, including lines that overflow the frame; overflow lines
/// continue below the frame in the last column (or in column 0 when no full line fits at all) so
/// a renderer can draw and clip them if desired. `total_lines == lines.len()` and
/// `overflow == total_lines > max_lines`.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayoutResult {
    pub lines: Vec<TextLayoutLine>,
    /// Font size used for this layout (the fitted size when `auto_shrink` is enabled).
    pub font_size: f32,
    /// Total number of wrapped lines (may exceed `max_lines`).
    pub total_lines: usize,
    /// True when the wrapped text does not fit in the frame at `font_size`.
    pub overflow: bool,
    /// Total line capacity: lines-per-column * columns.
    pub max_lines: usize,
}

/// Additive per-line metadata (parallel to [`TextLayoutResult::lines`]) for consumers that need
/// paragraph boundaries, e.g. justified alignment: lines whose `is_last_in_paragraph` is true are
/// the final line of an explicit `\n`-delimited paragraph (or the end of the text) and must not be
/// stretched. Returned by [`layout_text_with_meta`]; it does not change the contract types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineMeta {
    /// Zero-based explicit-paragraph index (split on `\n`).
    pub paragraph: usize,
    /// True for the last wrapped line belonging to that paragraph.
    pub is_last_in_paragraph: bool,
}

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

fn sanitize_font_size(font_size: f32) -> f32 {
    if font_size.is_finite() && font_size > 0.0 {
        font_size.clamp(1.0, 2_000.0)
    } else {
        12.0
    }
}

fn sanitize_line_height_factor(factor: f32) -> f32 {
    if factor.is_finite() && factor > 0.0 {
        factor.clamp(0.05, 100.0)
    } else {
        1.0
    }
}

fn resolved_columns(columns: usize) -> usize {
    columns.clamp(1, MAX_LAYOUT_COLUMNS)
}

impl TextLayoutInput<'_> {
    /// Padding sanitized to finite, non-negative points (`[top, right, bottom, left]`).
    pub fn padding(&self) -> [f32; 4] {
        sanitize_padding(self.padding_pt)
    }

    /// Frame content width after left/right padding (never negative or NaN).
    pub fn content_width(&self) -> f32 {
        let pad = self.padding();
        (finite_nonneg(self.frame_width) - pad[1] - pad[3]).max(0.0)
    }

    /// Frame content height after top/bottom padding (never negative or NaN).
    pub fn content_height(&self) -> f32 {
        let pad = self.padding();
        (finite_nonneg(self.frame_height) - pad[0] - pad[2]).max(0.0)
    }

    /// Column count actually used by the layout core (`1..=MAX_LAYOUT_COLUMNS`).
    pub fn resolved_columns(&self) -> usize {
        resolved_columns(self.columns)
    }

    /// Column gutter sanitized to finite, non-negative points.
    pub fn column_gutter(&self) -> f32 {
        finite_nonneg(self.column_gutter_pt)
    }

    /// Width of one column; `0` when gutters consume the full content width.
    pub fn column_width(&self) -> f32 {
        let cols = self.resolved_columns();
        let usable = self.content_width() - self.column_gutter() * (cols.saturating_sub(1) as f32);
        (usable / cols as f32).max(0.0)
    }

    /// Left x (relative to the frame top-left, padding included) of `column`.
    pub fn column_x(&self, column: usize) -> f32 {
        let cols = self.resolved_columns();
        let col = column.min(cols.saturating_sub(1));
        self.padding()[3] + col as f32 * (self.column_width() + self.column_gutter())
    }

    /// Line box height for `font_size` at this input's line-height factor.
    pub fn line_height_for(&self, font_size: f32) -> f32 {
        sanitize_font_size(font_size) * sanitize_line_height_factor(self.line_height_factor)
    }
}

fn measured_width(text: &str, font_size: f32, measurer: &dyn TextMeasurer) -> f32 {
    let width = measurer.measure_width(text, font_size);
    if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    }
}

/// Split a paragraph into `(preceding_whitespace, word)` pairs.
///
/// Only non-whitespace runs are words; whitespace runs (spaces/tabs) are kept verbatim as the
/// separator before the following word. Trailing whitespace is dropped. Returns `false` when the
/// paragraph has no words (empty or whitespace-only).
fn split_words<'a>(paragraph: &'a str, out: &mut Vec<(&'a str, &'a str)>) -> bool {
    let mut rest = paragraph;
    let mut any = false;
    while !rest.is_empty() {
        let ws_len: usize = rest
            .chars()
            .take_while(|ch| ch.is_whitespace())
            .map(char::len_utf8)
            .sum();
        let (ws, after_ws) = rest.split_at(ws_len);
        let word_len: usize = after_ws
            .chars()
            .take_while(|ch| !ch.is_whitespace())
            .map(char::len_utf8)
            .sum();
        let (word, after_word) = after_ws.split_at(word_len);
        if word.is_empty() {
            break; // trailing whitespace only
        }
        out.push((ws, word));
        any = true;
        rest = after_word;
    }
    any
}

/// Break a string into chunks of whole characters that each fit `col_width`. Always makes progress
/// (a single character wider than the column gets its own line). Returns at least one chunk for a
/// non-empty string.
fn break_by_chars(
    text: &str,
    col_width: f32,
    font_size: f32,
    measurer: &dyn TextMeasurer,
) -> Vec<(String, f32)> {
    let mut chunks: Vec<(String, f32)> = Vec::new();
    let mut chunk = String::new();
    let mut chunk_w = 0.0_f32;
    for ch in text.chars() {
        let mut trial = String::with_capacity(chunk.len() + ch.len_utf8());
        trial.push_str(&chunk);
        trial.push(ch);
        let trial_w = measured_width(&trial, font_size, measurer);
        if chunk.is_empty() || trial_w <= col_width + EPS {
            chunk = trial;
            chunk_w = trial_w;
        } else {
            chunks.push((std::mem::take(&mut chunk), chunk_w));
            chunk.push(ch);
            chunk_w = measured_width(&chunk, font_size, measurer);
        }
    }
    if !chunk.is_empty() {
        chunks.push((chunk, chunk_w));
    }
    chunks
}

/// Greedy word wrap for one paragraph. Lines are pushed as `(text, measured_width)`.
///
/// - Explicit `\n` is handled by the caller (each paragraph is wrapped independently).
/// - A word that does not fit on an empty line is broken by characters.
/// - Whitespace between words is preserved while it fits; whitespace at a wrap boundary and
///   trailing whitespace are dropped. Leading whitespace is preserved at the start of a paragraph
///   when it fits (it is included in the first line's measured width).
fn wrap_paragraph(
    paragraph: &str,
    col_width: f32,
    font_size: f32,
    measurer: &dyn TextMeasurer,
    paragraph_index: usize,
    out: &mut Vec<(String, f32)>,
    meta: &mut Vec<LineMeta>,
) {
    let first_line = out.len();
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    if !split_words(paragraph, &mut pairs) {
        out.push((String::new(), 0.0));
        meta.push(LineMeta {
            paragraph: paragraph_index,
            is_last_in_paragraph: true,
        });
        return;
    }

    let mut current = String::new();
    let mut current_w = 0.0_f32;

    for (sep, word) in pairs {
        if current.is_empty() {
            // First word of the paragraph: preserve leading whitespace as part of the trial.
            let mut trial = String::with_capacity(sep.len() + word.len());
            trial.push_str(sep);
            trial.push_str(word);
            let trial_w = measured_width(&trial, font_size, measurer);
            if trial_w <= col_width + EPS {
                current = trial;
                current_w = trial_w;
            } else {
                let chunks = break_by_chars(&trial, col_width, font_size, measurer);
                let last = chunks.len().saturating_sub(1);
                for (idx, (chunk, width)) in chunks.into_iter().enumerate() {
                    if idx == last {
                        current = chunk;
                        current_w = width;
                    } else {
                        out.push((chunk, width));
                    }
                }
            }
            continue;
        }

        // Append separator + word to the current line when it fits.
        let mut trial = String::with_capacity(current.len() + sep.len() + word.len());
        trial.push_str(&current);
        trial.push_str(sep);
        trial.push_str(word);
        let trial_w = measured_width(&trial, font_size, measurer);
        if trial_w <= col_width + EPS {
            current = trial;
            current_w = trial_w;
            continue;
        }

        // Flush the current line; whitespace at the wrap boundary is dropped.
        out.push((std::mem::take(&mut current), current_w));
        current_w = 0.0_f32;
        let word_w = measured_width(word, font_size, measurer);
        if word_w <= col_width + EPS {
            current.push_str(word);
            current_w = word_w;
        } else {
            let chunks = break_by_chars(word, col_width, font_size, measurer);
            let last = chunks.len().saturating_sub(1);
            for (idx, (chunk, width)) in chunks.into_iter().enumerate() {
                if idx == last {
                    current = chunk;
                    current_w = width;
                } else {
                    out.push((chunk, width));
                }
            }
        }
    }

    if !current.is_empty() {
        out.push((current, current_w));
    } else if out.len() == first_line {
        // Defensive: `pairs` was non-empty, so this is unreachable in practice.
        out.push((String::new(), 0.0));
    }

    let added = out.len() - first_line;
    for idx in 0..added {
        meta.push(LineMeta {
            paragraph: paragraph_index,
            is_last_in_paragraph: idx + 1 == added,
        });
    }
}

/// Lay out `input.text` at one fixed font size.
fn layout_at(
    input: &TextLayoutInput<'_>,
    measurer: &dyn TextMeasurer,
    font_size: f32,
) -> (TextLayoutResult, Vec<LineMeta>) {
    let font = sanitize_font_size(font_size);
    let factor = sanitize_line_height_factor(input.line_height_factor);
    let line_height = (font * factor).max(0.01);
    let pad = input.padding();
    let cols = input.resolved_columns();
    let col_w = input.column_width();
    let gutter = input.column_gutter();
    let content_h = input.content_height();
    let per_col = if content_h > 0.0 {
        ((content_h + EPS) / line_height).floor().max(0.0) as usize
    } else {
        0
    };
    let max_lines = per_col.saturating_mul(cols);

    let mut wrapped: Vec<(String, f32)> = Vec::new();
    let mut meta: Vec<LineMeta> = Vec::new();
    if !input.text.is_empty() {
        for (paragraph_index, paragraph) in input.text.split('\n').enumerate() {
            let paragraph = paragraph.strip_suffix('\r').unwrap_or(paragraph);
            wrap_paragraph(
                paragraph,
                col_w,
                font,
                measurer,
                paragraph_index,
                &mut wrapped,
                &mut meta,
            );
        }
    }
    debug_assert_eq!(wrapped.len(), meta.len());
    let total_lines = wrapped.len();

    let mut lines: Vec<TextLayoutLine> = Vec::with_capacity(total_lines);
    let mut line_meta: Vec<LineMeta> = Vec::with_capacity(total_lines);
    for (index, ((text, width), meta_entry)) in wrapped.into_iter().zip(meta).enumerate() {
        // Fill columns sequentially. Overflow lines continue below the frame in the last column;
        // when not even one line fits per column (per_col == 0), every line is stacked in column 0.
        let (column, row) = match index.checked_div(per_col) {
            None => (0usize, index),
            Some(quotient) => {
                let column = quotient.min(cols - 1);
                let row = if column < cols - 1 {
                    index % per_col
                } else {
                    index - column * per_col
                };
                (column, row)
            }
        };
        let x = pad[3] + column as f32 * (col_w + gutter);
        let y = pad[0] + row as f32 * line_height;
        lines.push(TextLayoutLine {
            text,
            column,
            x,
            y,
            width,
            line_height,
        });
        line_meta.push(meta_entry);
    }

    (
        TextLayoutResult {
            lines,
            font_size: font,
            total_lines,
            overflow: total_lines > max_lines,
            max_lines,
        },
        line_meta,
    )
}

/// Lay out text and also return per-line paragraph metadata (parallel to
/// [`TextLayoutResult::lines`]) for consumers such as justified alignment. The layout result is
/// identical to [`layout_text`]'s.
pub fn layout_text_with_meta(
    input: &TextLayoutInput<'_>,
    measurer: &dyn TextMeasurer,
) -> (TextLayoutResult, Vec<LineMeta>) {
    let base_font = sanitize_font_size(input.font_size);
    if !input.auto_shrink || input.text.is_empty() {
        return layout_at(input, measurer, base_font);
    }

    let min_font = MIN_AUTO_SHRINK_FONT_PT.min(base_font);
    let at_min = layout_at(input, measurer, min_font);
    if at_min.0.overflow {
        // Even the smallest allowed size cannot fit the text.
        return at_min;
    }
    let at_base = layout_at(input, measurer, base_font);
    if !at_base.0.overflow {
        return at_base;
    }

    // Binary search for the largest fitting size between the minimum and the requested size.
    let mut low = min_font;
    let mut high = base_font;
    let mut best = at_min;
    while high - low > SHRINK_STOP_PT {
        let mid = (low + high) * 0.5_f32;
        let candidate = layout_at(input, measurer, mid);
        if candidate.0.overflow {
            high = mid;
        } else {
            best = candidate;
            low = mid;
        }
    }
    best
}

/// Lay out text into wrapped, column-assigned lines.
///
/// With `auto_shrink`, the largest font size in `[5, input.font_size]` whose layout fits is
/// selected by binary search; `result.font_size` is that fitted size and `result.overflow`
/// reflects whether the text still does not fit at the fitted (or minimum) size. Empty text
/// produces no lines and never overflows.
pub fn layout_text(input: &TextLayoutInput<'_>, measurer: &dyn TextMeasurer) -> TextLayoutResult {
    layout_text_with_meta(input, measurer).0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.5em per character: a 10pt glyph advances 5pt. Keeps expected widths easy to compute.
    fn measurer() -> ApproxTextMeasurer {
        ApproxTextMeasurer {
            avg_char_width_em: 0.5,
        }
    }

    fn input<'a>(text: &'a str, frame_width: f32, frame_height: f32) -> TextLayoutInput<'a> {
        TextLayoutInput {
            text,
            frame_width,
            frame_height,
            padding_pt: [0.0; 4],
            columns: 1,
            column_gutter_pt: 0.0,
            font_size: 10.0,
            line_height_factor: 1.0,
            auto_shrink: false,
        }
    }

    fn texts(result: &TextLayoutResult) -> Vec<&str> {
        result.lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn approx_measurer_is_deterministic_and_sanitized() {
        let m = ApproxTextMeasurer::default();
        assert_eq!(m.avg_char_width_em, 0.55);
        assert_eq!(m.measure_width("", 10.0), 0.0);
        assert!((m.measure_width("abcd", 10.0) - 4.0 * 10.0 * 0.55).abs() < 1e-4);
        // Multi-byte characters count as one glyph each.
        assert!((m.measure_width("ééé", 10.0) - 3.0 * 10.0 * 0.55).abs() < 1e-4);
        // Non-finite / negative inputs never produce NaN widths.
        assert_eq!(m.measure_width("abc", f32::NAN), 0.0);
        assert!(m.measure_width("abc", f32::INFINITY).is_finite());
        assert_eq!(ApproxTextMeasurer::new(f32::NAN).avg_char_width_em, 0.55);
        assert_eq!(ApproxTextMeasurer::new(-2.0).avg_char_width_em, 0.55);
        assert_eq!(ApproxTextMeasurer::new(0.6).avg_char_width_em, 0.6);
    }

    #[test]
    fn wraps_words_greedily_and_keeps_lines_within_column_width() {
        // 5pt per char at 10pt; width 40 fits 8 chars.
        let m = measurer();
        let result = layout_text(&input("hello world foo", 40.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["hello", "world", "foo"]);
        assert_eq!(result.total_lines, 3);
        assert_eq!(result.max_lines, 10);
        assert!(!result.overflow);
        for line in &result.lines {
            assert!((line.width - line.text.chars().count() as f32 * 5.0).abs() < 1e-3);
            assert!(line.width <= 40.0 + EPS);
            assert_eq!(line.column, 0);
            assert_eq!(line.line_height, 10.0);
        }
        // Everything on one line when the frame is wide enough.
        let result = layout_text(&input("hello world foo", 200.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["hello world foo"]);
        assert!((result.lines[0].width - 75.0).abs() < 1e-3);
    }

    #[test]
    fn handles_explicit_newlines_blank_lines_and_crlf() {
        let m = measurer();
        let result = layout_text(&input("alpha\n\nbeta", 200.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["alpha", "", "beta"]);
        assert_eq!(result.total_lines, 3);
        let result = layout_text(&input("alpha\r\nbeta", 200.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["alpha", "beta"]);
        // An empty text frame has no lines and never overflows, even in a zero-height frame.
        let mut empty = input("", 100.0, 0.0);
        empty.auto_shrink = true;
        let result = layout_text(&empty, &m);
        assert!(result.lines.is_empty());
        assert_eq!(result.total_lines, 0);
        assert!(!result.overflow);
        assert_eq!(result.font_size, 10.0);
    }

    #[test]
    fn breaks_long_words_by_character_without_losing_text() {
        let m = measurer();
        // Width 12 fits 2 chars (10pt); 3 chars (15pt) do not.
        let result = layout_text(&input("abcdefghij", 12.0, 200.0), &m);
        assert_eq!(texts(&result), vec!["ab", "cd", "ef", "gh", "ij"]);
        assert_eq!(result.total_lines, 5);
        // A long word is broken, then the following word continues on the final chunk's line when
        // it fits.
        let result = layout_text(&input("abcdefg hi", 20.0, 200.0), &m);
        assert_eq!(texts(&result), vec!["abcd", "efg", "hi"]);
        // A single glyph wider than the column still occupies its own line (progress guaranteed).
        let result = layout_text(&input("abc", 1.0, 200.0), &m);
        assert_eq!(texts(&result), vec!["a", "b", "c"]);
        assert!(result.lines.iter().all(|line| line.width >= 5.0));
    }

    #[test]
    fn preserves_inner_whitespace_drops_leading_at_wrap_and_trailing() {
        let m = measurer();
        // Two spaces between words are preserved when the whole line fits.
        let result = layout_text(&input("aa  bb", 100.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["aa  bb"]);
        assert!((result.lines[0].width - 30.0).abs() < 1e-3);
        // At a wrap boundary the separating whitespace is dropped.
        let result = layout_text(&input("aa  bb", 10.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["aa", "bb"]);
        // Trailing whitespace is dropped.
        let result = layout_text(&input("aa   ", 100.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["aa"]);
        // Leading whitespace at the start of a paragraph is preserved while it fits.
        let result = layout_text(&input("  aa", 100.0, 100.0), &m);
        assert_eq!(texts(&result), vec!["  aa"]);
        // A whitespace-only paragraph yields one empty line.
        let result = layout_text(&input("   ", 100.0, 100.0), &m);
        assert_eq!(texts(&result), vec![""]);
    }

    #[test]
    fn sequential_column_fill_and_overflow_positions() {
        let m = measurer();
        // Frame 100x40, padding [2, 3, 4, 5]: content 92x34, 2 columns with gutter 10 ->
        // column width 41, line height 10, capacity 3 lines per column (max_lines 6).
        let mut layout_input = input("l1\nl2\nl3\nl4\nl5\nl6\nl7", 100.0, 40.0);
        layout_input.padding_pt = [2.0, 3.0, 4.0, 5.0];
        layout_input.columns = 2;
        layout_input.column_gutter_pt = 10.0;
        let result = layout_text(&layout_input, &m);
        assert_eq!(
            texts(&result),
            vec!["l1", "l2", "l3", "l4", "l5", "l6", "l7"]
        );
        assert_eq!(result.max_lines, 6);
        assert_eq!(result.total_lines, 7);
        assert!(result.overflow);
        let expected: [(usize, f32, f32); 7] = [
            (0, 5.0, 2.0),
            (0, 5.0, 12.0),
            (0, 5.0, 22.0),
            (1, 56.0, 2.0),
            (1, 56.0, 12.0),
            (1, 56.0, 22.0),
            // Overflow rows continue below the frame in the last column.
            (1, 56.0, 32.0),
        ];
        for (line, &(col, x, y)) in result.lines.iter().zip(expected.iter()) {
            assert_eq!(line.column, col, "column for {:?}", line.text);
            assert!(
                (line.x - x).abs() < 1e-3,
                "x for {:?}: {}",
                line.text,
                line.x
            );
            assert!(
                (line.y - y).abs() < 1e-3,
                "y for {:?}: {}",
                line.text,
                line.y
            );
        }
        // Helpers agree with the layout math.
        assert!((layout_input.content_width() - 92.0).abs() < 1e-3);
        assert!((layout_input.content_height() - 34.0).abs() < 1e-3);
        assert_eq!(layout_input.resolved_columns(), 2);
        assert!((layout_input.column_width() - 41.0).abs() < 1e-3);
        assert!((layout_input.column_x(0) - 5.0).abs() < 1e-3);
        assert!((layout_input.column_x(1) - 56.0).abs() < 1e-3);
        assert!((layout_input.line_height_for(10.0) - 10.0).abs() < 1e-3);

        // Six lines fit exactly: no overflow.
        let mut six = layout_input.clone();
        six.text = "l1\nl2\nl3\nl4\nl5\nl6";
        let result = layout_text(&six, &m);
        assert_eq!(result.total_lines, 6);
        assert_eq!(result.max_lines, 6);
        assert!(!result.overflow);
        assert!(result
            .lines
            .iter()
            .all(|line| line.column == 0 || line.column == 1));
    }

    #[test]
    fn zero_height_frame_overflows_any_text_but_never_panics() {
        let m = measurer();
        let mut layout_input = input("abc\ndef", 100.0, 0.0);
        layout_input.columns = 2;
        layout_input.column_gutter_pt = 10.0;
        let result = layout_text(&layout_input, &m);
        assert_eq!(result.max_lines, 0);
        assert_eq!(result.total_lines, 2);
        assert!(result.overflow);
        // With no capacity, lines stack in column 0 at finite coordinates.
        assert!(result.lines.iter().all(|line| line.column == 0));
        assert!(result
            .lines
            .iter()
            .all(|line| line.x.is_finite() && line.y.is_finite()));
    }

    #[test]
    fn auto_shrink_finds_largest_fitting_size() {
        let m = measurer();
        // 11 chars at 0.5em: width = 5.5 * font_size. Frame width 100 -> fits on one line up to
        // 100 / 5.5 = 18.18pt; frame height 20 fits one line up to 20pt. So the fitted size is
        // ~18.18pt (at 20pt the text wraps to two lines and overflows the single-line height).
        let mut layout_input = input("hello world", 100.0, 20.0);
        layout_input.font_size = 20.0;
        layout_input.auto_shrink = true;
        let fixed = layout_text(
            &TextLayoutInput {
                auto_shrink: false,
                ..layout_input.clone()
            },
            &m,
        );
        assert!(fixed.overflow, "20pt should overflow the 20pt-tall frame");
        let result = layout_text(&layout_input, &m);
        assert!(!result.overflow);
        assert_eq!(result.total_lines, 1);
        assert!(result.font_size < 20.0);
        assert!(
            (result.font_size - 18.18).abs() < 0.1,
            "fitted size was {}",
            result.font_size
        );
        assert!((result.lines[0].width - 5.5 * result.font_size).abs() < 1e-2);
        assert_eq!(result.lines[0].line_height, result.font_size);

        // Auto-shrink always uses the minimum when even 5pt cannot fit.
        let long_text = "x".repeat(1000);
        let mut tiny = input(long_text.as_str(), 10.0, 5.0);
        tiny.font_size = 20.0;
        tiny.auto_shrink = true;
        let result = layout_text(&tiny, &m);
        assert!(result.overflow);
        assert_eq!(result.font_size, MIN_AUTO_SHRINK_FONT_PT);
        assert!(result.total_lines > result.max_lines);

        // Auto-shrink leaves already-fitting text at the requested size.
        let mut fitting = input("hi", 100.0, 50.0);
        fitting.font_size = 20.0;
        fitting.auto_shrink = true;
        let result = layout_text(&fitting, &m);
        assert_eq!(result.font_size, 20.0);
        assert!(!result.overflow);
        assert_eq!(result.total_lines, 1);
    }

    #[test]
    fn line_metadata_marks_paragraph_ends_for_justified_layout() {
        let m = measurer();
        // Width 10 fits 2 chars at 10pt (0.5em): "aa bb" wraps into two lines, then "cc".
        let layout_input = input("aa bb\ncc", 10.0, 200.0);
        let (result, meta) = layout_text_with_meta(&layout_input, &m);
        assert_eq!(texts(&result), vec!["aa", "bb", "cc"]);
        assert_eq!(meta.len(), result.lines.len());
        assert_eq!(
            meta[0],
            LineMeta {
                paragraph: 0,
                is_last_in_paragraph: false
            }
        );
        assert_eq!(
            meta[1],
            LineMeta {
                paragraph: 0,
                is_last_in_paragraph: true
            }
        );
        assert_eq!(
            meta[2],
            LineMeta {
                paragraph: 1,
                is_last_in_paragraph: true
            }
        );
        // layout_text returns the same layout without metadata.
        assert_eq!(layout_text(&layout_input, &m), result);

        // Auto-shrink metadata also matches the fitted lines.
        let long = "longword ".repeat(20);
        let mut shrink = input(long.trim(), 100.0, 60.0);
        shrink.font_size = 20.0;
        shrink.auto_shrink = true;
        let (result, meta) = layout_text_with_meta(&shrink, &m);
        assert_eq!(meta.len(), result.lines.len());
        assert!(meta.last().is_some_and(|entry| entry.is_last_in_paragraph));
    }

    #[test]
    fn column_clamping_and_position_helpers_are_bounded() {
        let m = measurer();
        let mut layout_input = input("a\nb\nc\nd", 200.0, 100.0);
        layout_input.columns = 0;
        layout_input.column_gutter_pt = 10.0;
        assert_eq!(layout_input.resolved_columns(), 1);
        assert!((layout_input.column_x(5) - 0.0).abs() < 1e-3);

        let mut many = input("a", 500.0, 100.0);
        many.columns = 999;
        assert_eq!(many.resolved_columns(), MAX_LAYOUT_COLUMNS);
        // Non-finite dimensions and padding are sanitized instead of producing NaN coordinates.
        let mut broken = input("hello world", f32::NAN, f32::INFINITY);
        broken.padding_pt = [f32::NAN, -5.0, f32::INFINITY, 3.0];
        broken.column_gutter_pt = f32::NAN;
        broken.font_size = f32::NAN;
        broken.line_height_factor = 0.0;
        let result = layout_text(&broken, &m);
        assert!(result.font_size.is_finite() && result.font_size > 0.0);
        assert!(result
            .lines
            .iter()
            .all(|line| line.x.is_finite() && line.y.is_finite() && line.width.is_finite()));
        assert!(result.max_lines < usize::MAX);
    }
}
