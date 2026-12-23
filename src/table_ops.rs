//! Pure table tools for the v1.6 productivity release.
//!
//! This module deliberately has no egui/app state so every operation can be unit-tested and reused
//! by the canvas, inspector, clipboard and renderers:
//!
//! * clipboard/CSV parsing ([`parse_table_text`], [`tsv_from_rows`]),
//! * paste-into-table growth ([`paste_grid_into_table`]),
//! * merged-cell geometry ([`normalize_merges`], [`visible_cells`], [`cell_span_at`],
//!   [`merge_range`], [`merge_range_cells`], [`split_cell`]),
//! * per-cell formatting entries ([`TableCellFormat`], [`TableCellFormatEntry`],
//!   [`format_at`], [`apply_format_to_range`], [`clear_format_range`],
//!   [`clear_formats_for_cells`]),
//! * auto-fit column/row tracks using the shared text layout core ([`auto_fit_columns`],
//!   [`auto_fit_rows`], [`auto_fit_rows_with_style`]),
//! * row-level page pagination helpers ([`plan_table_split`], [`fragment_table_data`],
//!   [`page_content_vertical_band`], [`table_vertical_capacities`]).
//!
//! Merges and formats do not automatically follow Add/Delete Row/Column operations: UI code that
//! changes table dimensions must clear (or re-map) the affected `merged_cells`/`cell_formats`
//! entries. The paste helper returns the new grid only; the caller clears overlapping merges and
//! formats around the pasted rectangle.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::{ElementPayload, LayoutElement, MAX_TABLE_COLS, MAX_TABLE_ROWS};
use crate::text_layout::{layout_text, TextLayoutInput, TextMeasurer};

/// Fallback column width (pt) used when a caller has no usable track for a column.
pub const DEFAULT_COL_WIDTH_PT: f32 = 80.0;

/// Fallback row height (pt) used when a caller has no usable track for a row.
pub const DEFAULT_ROW_HEIGHT_PT: f32 = 24.0;

/// Table cell text size (pt) used by [`auto_fit_rows`]; the table renderers use 11 pt.
pub const TABLE_FONT_SIZE_PT: f32 = 11.0;

/// Default line-height factor used when `line_height_pt` is not usable.
pub const TABLE_LINE_HEIGHT_FACTOR: f32 = 1.25;

/// Smallest track returned by the auto-fit helpers when every computed value would be zero.
pub const MIN_TRACK_PT: f32 = 1.0;

/// Minimum row height (pt) used by the persisted content-driven auto-fit mode. Matches the
/// manual "Auto-fit Rows" command so enabling the mode and running the command agree.
pub const AUTO_FIT_TABLE_MIN_ROW_HEIGHT_PT: f32 = 16.0;

/// Maximum row height (pt) used by the persisted content-driven auto-fit mode. A row taller than
/// this is clamped; the pagination helpers still warn when such a row cannot fit a page body.
pub const AUTO_FIT_TABLE_MAX_ROW_HEIGHT_PT: f32 = 2000.0;

/// Effective line height used by the persisted content-driven auto-fit mode (11 pt × 1.25),
/// matching the manual "Auto-fit Rows" command and the table renderers.
pub const AUTO_FIT_TABLE_LINE_HEIGHT_PT: f32 = TABLE_FONT_SIZE_PT * TABLE_LINE_HEIGHT_FACTOR;

/// Average glyph advance (em) used by the deterministic table text-width estimate (preflight and
/// the Auto-fit Columns / Rows commands use the same 0.55 em approximation).
pub const TABLE_TEXT_MEASURE_EM: f32 = 0.55;

/// Deterministic unwrapped width estimate (pt) for one line of table-cell text at 11 pt.
///
/// This is the same `chars * 11 pt * 0.55 em` approximation used by preflight and the manual
/// Auto-fit Columns/Rows commands; the wrapped line count itself comes from [`layout_text`].
pub fn approx_table_text_width(text: &str) -> f32 {
    text.chars().count() as f32 * TABLE_FONT_SIZE_PT * TABLE_TEXT_MEASURE_EM
}

// ============================================================================
// 1. Clipboard / CSV parsing
// ============================================================================

/// Normalize CRLF and lone CR line endings to LF so each physical line loses its trailing `\r`.
fn normalize_line_endings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Choose the delimiter from the first non-empty logical record: tab if a tab appears outside
/// quotes, otherwise comma.
///
/// Leading blank/whitespace-only lines are skipped. When the first record starts with a quoted
/// field that contains newlines, scanning continues across those newlines until the closing quote
/// and the record's terminating newline, so a TSV row such as `"line1\nline2"\tvalue` still
/// detects tab.
fn detect_delimiter(text: &str) -> Option<char> {
    let mut offset = 0usize;
    let mut start: Option<usize> = None;
    for line in text.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        // A whitespace-only line is skipped unless it contains delimiters: `\t\t` or `,,` is a
        // row of empty cells and is a valid place to detect the delimiter, while spaces alone are
        // a blank line.
        let blank = content.trim().is_empty() && !content.contains('\t') && !content.contains(',');
        if !blank {
            start = Some(offset);
            break;
        }
        offset += line.len();
    }
    let start = start?;
    let mut in_quotes = false;
    let mut has_tab = false;
    for ch in text[start..].chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if !in_quotes {
            if ch == '\t' {
                has_tab = true;
            } else if ch == '\n' {
                break;
            }
        }
    }
    Some(if has_tab { '\t' } else { ',' })
}

/// Parse TSV/CSV text into rows, preserving every cell's text verbatim (no trimming at all).
///
/// Rules:
/// * A leading UTF-8 BOM is removed; CRLF/lone CR line endings become LF (the trailing `\r` of
///   each line is removed, including inside quoted fields).
/// * The delimiter is chosen from the first non-empty logical record: a tab outside quotes wins,
///   otherwise a comma is used. Quoted fields may contain the delimiter, newlines and doubled
///   quotes (`""`); a quoted first field may therefore span physical lines before the delimiter is
///   chosen.
/// * Physical lines that are empty/whitespace-only outside a quoted field are ignored. Lines made
///   only of delimiters (e.g. `\t\t`) produce rows of empty cells. A row containing any
///   non-whitespace text (or a quoted field) is kept verbatim, including its surrounding spaces.
/// * Trailing rows whose cells are all empty are removed.
/// * Short rows are padded with empty strings to the widest row.
/// * Empty input, input without any data, and grids larger than 512 × 512 are rejected.
///
/// Unquoted fields are not trimmed; a quoted field keeps its exact content. Spaces between a
/// closing quote and the next delimiter/line ending are ignored (matching common CSV handling).
pub fn parse_table_text(text: &str) -> Result<Vec<Vec<String>>, String> {
    let clean = text.trim_start_matches('\u{feff}');
    let normalized = normalize_line_endings(clean);
    let Some(delimiter) = detect_delimiter(&normalized) else {
        return Err("The table text is empty.".to_string());
    };
    let mut rows = parse_delimited_rows(&normalized, delimiter);
    while rows
        .last()
        .is_some_and(|row| row.iter().all(|cell| cell.is_empty()))
    {
        rows.pop();
    }
    if rows.is_empty() {
        return Err("The table text contains no data rows.".to_string());
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return Err("The table text contains no cells.".to_string());
    }
    if rows.len() > MAX_TABLE_ROWS {
        return Err(format!(
            "Clipboard table has {} rows; the maximum is {}.",
            rows.len(),
            MAX_TABLE_ROWS
        ));
    }
    if cols > MAX_TABLE_COLS {
        return Err(format!(
            "Clipboard table has {} columns; the maximum is {}.",
            cols, MAX_TABLE_COLS
        ));
    }
    for row in &mut rows {
        row.resize(cols, String::new());
    }
    Ok(rows)
}

fn parse_delimited_rows(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut was_quoted = false;
    let mut row_started = false;
    // True once the current row contains a delimiter, a quoted field, or any non-whitespace
    // character. A physical line containing only whitespace (and no delimiter/quote) is treated as
    // blank, matching delimiter detection's "first non-empty line" rule.
    let mut row_special = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        if was_quoted {
            if ch == delimiter {
                row.push(std::mem::take(&mut field));
                was_quoted = false;
                row_started = true;
                row_special = true;
                continue;
            }
            if ch == '\n' {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                was_quoted = false;
                row_started = false;
                row_special = false;
                continue;
            }
            if ch == ' ' {
                continue;
            }
            field.push(ch);
            row_started = true;
            if !ch.is_whitespace() {
                row_special = true;
            }
            continue;
        }
        if ch == '"' && field.is_empty() {
            in_quotes = true;
            was_quoted = true;
            row_started = true;
            row_special = true;
            continue;
        }
        if ch == delimiter {
            row.push(std::mem::take(&mut field));
            row_started = true;
            row_special = true;
        } else if ch == '\n' {
            if row_started && row_special {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            } else {
                field.clear();
                row.clear();
            }
            row_started = false;
            row_special = false;
        } else {
            if !ch.is_whitespace() {
                row_special = true;
            }
            field.push(ch);
            row_started = true;
        }
    }
    if in_quotes || was_quoted || row_special || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// Build TSV text from rows (for tests and copy helpers). Cells containing a tab, newline, CR or
/// double quote are wrapped in double quotes with `""` escaping. Rows are joined with `\n` (no
/// trailing newline).
pub fn tsv_from_rows(rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    for (row_idx, row) in rows.iter().enumerate() {
        if row_idx > 0 {
            out.push('\n');
        }
        for (col_idx, cell) in row.iter().enumerate() {
            if col_idx > 0 {
                out.push('\t');
            }
            let needs_quotes = cell
                .chars()
                .any(|ch| matches!(ch, '\t' | '\n' | '\r' | '"'));
            if needs_quotes {
                out.push('"');
                for ch in cell.chars() {
                    if ch == '"' {
                        out.push('"');
                    }
                    out.push(ch);
                }
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
    }
    out
}

// ============================================================================
// 2. Paste-into-table growth
// ============================================================================

/// Result of [`paste_grid_into_table`]: the grown/updated cell grid plus matching tracks.
#[derive(Clone, Debug, PartialEq)]
pub struct TablePasteResult {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<Vec<String>>,
    pub col_widths: Vec<f32>,
    pub row_heights: Vec<f32>,
    pub pasted_rows: usize,
    pub pasted_cols: usize,
}

fn sanitize_track_candidate(value: f32) -> Option<f32> {
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

/// Keep a positive finite track; use `fallback` when the value is unusable.
fn positive_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else if fallback.is_finite() && fallback > 0.0 {
        fallback
    } else {
        1.0
    }
}

/// Grow/repair a track list.
///
/// * Existing rows/columns keep their supplied tracks when they are finite and positive; missing
///   or invalid tracks fall back to an equal share of `frame` (or `default_track` when the frame
///   dimension is unusable).
/// * When new rows/columns are added, the result is normalized to `frame` when it is usable:
///   existing tracks are scaled proportionally to hold `frame * old_count / new_count` and every
///   new track gets an equal `frame / new_count` share. When `frame` is unusable, the old usable
///   total is kept as the target and new tracks share it equally.
/// * With no growth, tracks are returned as supplied (repaired for missing/invalid entries), so an
///   existing table's layout is not otherwise changed.
fn grow_tracks(
    old: &[f32],
    old_count: usize,
    new_count: usize,
    frame: f32,
    default_track: f32,
) -> Vec<f32> {
    if new_count == 0 {
        return Vec::new();
    }
    let frame_ok = frame.is_finite() && frame > 0.0;
    let raw_fallback = if frame_ok {
        frame / new_count as f32
    } else {
        default_track
    };
    let fallback = positive_or(raw_fallback, default_track);
    let mut old_vals: Vec<f32> = (0..old_count)
        .map(|idx| {
            old.get(idx)
                .copied()
                .and_then(sanitize_track_candidate)
                .unwrap_or(fallback)
        })
        .collect();
    if new_count <= old_count {
        old_vals.truncate(new_count);
        return old_vals;
    }

    let target: f64 = if frame_ok {
        frame as f64
    } else {
        let sum: f64 = old_vals.iter().map(|v| *v as f64).sum();
        if sum.is_finite() && sum > 0.0 {
            sum
        } else {
            new_count as f64 * default_track.max(1.0) as f64
        }
    };
    let share = target / new_count as f64;
    let old_count_f = old_count as f64;
    let new_count_f = new_count as f64;
    let old_target = if old_count > 0 {
        target * old_count_f / new_count_f
    } else {
        0.0
    };
    let old_total: f64 = old_vals.iter().map(|v| *v as f64).sum();
    let scale = if old_total.is_finite() && old_total > 0.0 {
        old_target / old_total
    } else {
        1.0
    };
    let fallback_f32 = positive_or(fallback, default_track);
    let mut out: Vec<f32> = Vec::with_capacity(new_count);
    for value in old_vals {
        out.push(positive_or((value as f64 * scale) as f32, fallback_f32));
    }
    for _ in 0..(new_count - old_count) {
        out.push(positive_or(share as f32, fallback_f32));
    }
    out
}

/// Paste a rectangular grid into a table at `(start_row, start_col)`, growing rows/columns as
/// needed (maximum 512 × 512).
///
/// Existing cells outside the pasted rectangle are preserved; every cell inside the rectangle is
/// overwritten with the pasted value (short pasted rows are padded with empty strings). Existing
/// input dimensions may be larger than the supplied `cells`; missing cells are treated as empty.
/// Zero-sized input tables are treated as a single empty cell before growth. Merges and per-cell
/// formats are **not** adjusted here: callers must clear overlapping merges and formats.
///
/// Track behavior is documented on [`grow_tracks`]: existing usable tracks are preserved when the
/// table does not grow, and when it grows the tracks are kept proportional and normalized to
/// `frame_width`/`frame_height` (when those are usable), with new tracks receiving an equal share.
#[allow(clippy::too_many_arguments)]
pub fn paste_grid_into_table(
    rows: usize,
    cols: usize,
    cells: &[Vec<String>],
    col_widths: &[f32],
    row_heights: &[f32],
    start_row: usize,
    start_col: usize,
    pasted: &[Vec<String>],
    frame_width: f32,
    frame_height: f32,
) -> Result<TablePasteResult, String> {
    let pasted_rows = pasted.len();
    let pasted_cols = pasted.iter().map(Vec::len).max().unwrap_or(0);
    if pasted_rows == 0 || pasted_cols == 0 {
        return Err("No pasted cells to insert.".to_string());
    }
    if pasted_rows > MAX_TABLE_ROWS || pasted_cols > MAX_TABLE_COLS {
        return Err(format!(
            "Pasted grid is {} × {}, exceeding the {} × {} cell limit.",
            pasted_rows, pasted_cols, MAX_TABLE_ROWS, MAX_TABLE_COLS
        ));
    }
    let existing_cell_rows = cells.len();
    let existing_cell_cols = cells.iter().map(Vec::len).max().unwrap_or(0);
    let base_rows = rows.max(existing_cell_rows).max(1);
    let base_cols = cols.max(existing_cell_cols).max(1);
    if base_rows > MAX_TABLE_ROWS || base_cols > MAX_TABLE_COLS {
        return Err(format!(
            "Existing table is {} × {}, exceeding the {} × {} cell limit.",
            base_rows, base_cols, MAX_TABLE_ROWS, MAX_TABLE_COLS
        ));
    }
    let end_row = start_row
        .checked_add(pasted_rows)
        .ok_or_else(|| "Paste row position overflowed the table limits.".to_string())?;
    let end_col = start_col
        .checked_add(pasted_cols)
        .ok_or_else(|| "Paste column position overflowed the table limits.".to_string())?;
    if end_row > MAX_TABLE_ROWS || end_col > MAX_TABLE_COLS {
        return Err(format!(
            "Pasting {} × {} cells at row {}, column {} would exceed the {} × {} cell limit.",
            pasted_rows,
            pasted_cols,
            start_row + 1,
            start_col + 1,
            MAX_TABLE_ROWS,
            MAX_TABLE_COLS
        ));
    }
    let new_rows = base_rows.max(end_row);
    let new_cols = base_cols.max(end_col);

    let mut out_cells: Vec<Vec<String>> = vec![vec![String::new(); new_cols]; new_rows];
    for (r, row) in cells.iter().take(base_rows).enumerate() {
        for (c, value) in row.iter().take(base_cols).enumerate() {
            out_cells[r][c] = value.clone();
        }
    }
    for (pr, pasted_row) in pasted.iter().enumerate() {
        for pc in 0..pasted_cols {
            let value = pasted_row.get(pc).cloned().unwrap_or_default();
            out_cells[start_row + pr][start_col + pc] = value;
        }
    }
    let out_col_widths = grow_tracks(
        col_widths,
        base_cols,
        new_cols,
        frame_width,
        DEFAULT_COL_WIDTH_PT,
    );
    let out_row_heights = grow_tracks(
        row_heights,
        base_rows,
        new_rows,
        frame_height,
        DEFAULT_ROW_HEIGHT_PT,
    );
    Ok(TablePasteResult {
        rows: new_rows,
        cols: new_cols,
        cells: out_cells,
        col_widths: out_col_widths,
        row_heights: out_row_heights,
        pasted_rows,
        pasted_cols,
    })
}

// ============================================================================
// 3. Merged cells
// ============================================================================

/// A merged cell rectangle. `(row, col)` is the top-left origin; spans are at least 1.
///
/// `#[serde(default)]` keeps legacy table payloads (which have no merge fields) loadable; missing
/// fields default to origin `(0, 0)` with 1×1 spans, which normalization drops.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MergedCell {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
}

impl Default for MergedCell {
    fn default() -> Self {
        Self {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 1,
        }
    }
}

/// Geometry of one visible cell (a 1×1 unmerged cell or a merged rectangle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRect {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
}

fn rects_overlap(a: &MergedCell, b: &MergedCell) -> bool {
    a.row < b.row.saturating_add(b.row_span)
        && b.row < a.row.saturating_add(a.row_span)
        && a.col < b.col.saturating_add(b.col_span)
        && b.col < a.col.saturating_add(a.col_span)
}

fn rect_contains(rect: &MergedCell, row: usize, col: usize) -> bool {
    row >= rect.row
        && row < rect.row.saturating_add(rect.row_span)
        && col >= rect.col
        && col < rect.col.saturating_add(rect.col_span)
}

fn cell_rect(rect: &MergedCell) -> CellRect {
    CellRect {
        row: rect.row,
        col: rect.col,
        row_span: rect.row_span,
        col_span: rect.col_span,
    }
}

/// Normalize a merge list against a `rows × cols` table:
///
/// * origins outside the table are dropped,
/// * spans are clamped to `[1, remaining rows/cols]` (`0` becomes `1`),
/// * 1×1 rectangles are dropped,
/// * overlaps are resolved deterministically: the **largest area wins**; equal areas are resolved
///   by earlier input order; any candidate overlapping an already-accepted rectangle is dropped,
/// * the result is sorted by `(row, col, row_span, col_span)`.
pub fn normalize_merges(rows: usize, cols: usize, merges: &[MergedCell]) -> Vec<MergedCell> {
    if rows == 0 || cols == 0 {
        return Vec::new();
    }
    struct Candidate {
        merge: MergedCell,
        area: usize,
        order: usize,
    }
    let mut candidates: Vec<Candidate> = Vec::new();
    for (order, merge) in merges.iter().enumerate() {
        if merge.row >= rows || merge.col >= cols {
            continue;
        }
        let row_span = merge.row_span.max(1).min(rows - merge.row);
        let col_span = merge.col_span.max(1).min(cols - merge.col);
        if row_span == 1 && col_span == 1 {
            continue;
        }
        let clamped = MergedCell {
            row: merge.row,
            col: merge.col,
            row_span,
            col_span,
        };
        candidates.push(Candidate {
            area: row_span.saturating_mul(col_span),
            order,
            merge: clamped,
        });
    }
    candidates.sort_by(|a, b| b.area.cmp(&a.area).then_with(|| a.order.cmp(&b.order)));
    let mut accepted: Vec<MergedCell> = Vec::new();
    for candidate in candidates {
        if accepted
            .iter()
            .any(|existing| rects_overlap(existing, &candidate.merge))
        {
            continue;
        }
        accepted.push(candidate.merge);
    }
    accepted.sort_by_key(|m| (m.row, m.col, m.row_span, m.col_span));
    accepted
}

/// All visible cells in row-major order (by their top-left corner): merged rectangles plus 1×1
/// cells not covered by a merge. Input merges are normalized first (clamped, de-overlapped).
#[allow(clippy::needless_range_loop)]
pub fn visible_cells(rows: usize, cols: usize, merges: &[MergedCell]) -> Vec<CellRect> {
    if rows == 0 || cols == 0 {
        return Vec::new();
    }
    let normalized = normalize_merges(rows, cols, merges);
    let mut out: Vec<CellRect> = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            let covering = normalized.iter().find(|m| rect_contains(m, row, col));
            match covering {
                Some(merge) => {
                    if merge.row == row && merge.col == col {
                        out.push(cell_rect(merge));
                    }
                }
                None => out.push(CellRect {
                    row,
                    col,
                    row_span: 1,
                    col_span: 1,
                }),
            }
        }
    }
    out
}

/// Top-left rectangle covering `(row, col)` (a merge rectangle for merged cells, or a 1×1 rect for
/// unmerged cells). Returns `None` when the coordinate is outside the table.
pub fn cell_span_at(
    rows: usize,
    cols: usize,
    merges: &[MergedCell],
    row: usize,
    col: usize,
) -> Option<CellRect> {
    if rows == 0 || cols == 0 || row >= rows || col >= cols {
        return None;
    }
    let normalized = normalize_merges(rows, cols, merges);
    if let Some(merge) = normalized.iter().find(|m| rect_contains(m, row, col)) {
        return Some(cell_rect(merge));
    }
    Some(CellRect {
        row,
        col,
        row_span: 1,
        col_span: 1,
    })
}

/// Normalize an inclusive rectangle `(start..=end)` to the table:
/// returns `(top, left, bottom, right)` with ordered, clamped coordinates. Returns `None` when the
/// table is empty or the normalized rectangle starts outside the table.
fn normalize_cell_range(
    rows: usize,
    cols: usize,
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
) -> Option<(usize, usize, usize, usize)> {
    if rows == 0 || cols == 0 {
        return None;
    }
    let (top, bottom) = if start_row <= end_row {
        (start_row, end_row)
    } else {
        (end_row, start_row)
    };
    let (left, right) = if start_col <= end_col {
        (start_col, end_col)
    } else {
        (end_col, start_col)
    };
    if top >= rows || left >= cols {
        return None;
    }
    Some((top, left, bottom.min(rows - 1), right.min(cols - 1)))
}

/// Merge the inclusive rectangle `(start_row,start_col)..=(end_row,end_col)`.
///
/// Rules:
/// * Coordinates are normalized (reversed endpoints are swapped; ends are clamped to the table).
///   A rectangle whose normalized start lies outside the table is a no-op.
/// * Any existing merge overlapping the rectangle is removed entirely.
/// * When the rectangle has area > 1, a new merge is inserted. A 1×1 rectangle inserts no merge,
///   so merging a single cell that is already merged splits that merge (use [`split_cell`] for an
///   explicit unmerge).
/// * The result is normalized and sorted.
///
/// Cell contents inside the new merge (other than the top-left cell) are **not** changed here; use
/// [`merge_range_cells`] to obtain both the cleared grid and the new merge list.
pub fn merge_range(
    rows: usize,
    cols: usize,
    merges: &[MergedCell],
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
) -> Vec<MergedCell> {
    let existing = normalize_merges(rows, cols, merges);
    let Some((top, left, bottom, right)) =
        normalize_cell_range(rows, cols, start_row, start_col, end_row, end_col)
    else {
        return existing;
    };
    let row_span = bottom - top + 1;
    let col_span = right - left + 1;
    let new_merge = MergedCell {
        row: top,
        col: left,
        row_span,
        col_span,
    };
    let mut updated: Vec<MergedCell> = existing
        .into_iter()
        .filter(|existing| !rects_overlap(existing, &new_merge))
        .collect();
    if row_span > 1 || col_span > 1 {
        updated.push(new_merge);
    }
    normalize_merges(rows, cols, &updated)
}

/// Convenience variant of [`merge_range`] that also returns a rectangular copy of `cells` with the
/// non-top-left cells of the new merged rectangle cleared. Cells outside the rectangle are
/// preserved, as are existing merges that do not overlap the rectangle. A 1×1 range inserts no
/// merge (any covering merge is removed) and leaves cells unchanged; an out-of-range start is a
/// no-op returning the rectangular cells unchanged and the normalized merge list.
#[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
pub fn merge_range_cells(
    rows: usize,
    cols: usize,
    cells: &[Vec<String>],
    merges: &[MergedCell],
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
) -> (Vec<Vec<String>>, Vec<MergedCell>) {
    let mut sheet: Vec<Vec<String>> = vec![vec![String::new(); cols]; rows];
    for (r, row) in cells.iter().take(rows).enumerate() {
        for (c, value) in row.iter().take(cols).enumerate() {
            sheet[r][c] = value.clone();
        }
    }
    let updated_merges = merge_range(rows, cols, merges, start_row, start_col, end_row, end_col);
    if let Some((top, left, bottom, right)) =
        normalize_cell_range(rows, cols, start_row, start_col, end_row, end_col)
    {
        if bottom > top || right > left {
            for r in top..=bottom {
                for c in left..=right {
                    if r != top || c != left {
                        sheet[r][c].clear();
                    }
                }
            }
        }
    }
    (sheet, updated_merges)
}

/// Remove the merge covering `(row, col)` (whether the coordinate is its top-left or an interior
/// cell). Returns the remaining normalized merges and whether a merge was removed. An unmerged or
/// out-of-bounds coordinate returns `false` and the normalized merge list unchanged.
pub fn split_cell(
    rows: usize,
    cols: usize,
    merges: &[MergedCell],
    row: usize,
    col: usize,
) -> (Vec<MergedCell>, bool) {
    let mut normalized = normalize_merges(rows, cols, merges);
    if rows == 0 || cols == 0 || row >= rows || col >= cols {
        return (normalized, false);
    }
    if let Some(pos) = normalized.iter().position(|m| rect_contains(m, row, col)) {
        normalized.remove(pos);
        (normalized, true)
    } else {
        (normalized, false)
    }
}

// ============================================================================
// 4. Per-cell formatting
// ============================================================================

/// Horizontal alignment override for a single table cell.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum TableCellAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Formatting overrides for one table cell. The default value means "use the table defaults".
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TableCellFormat {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub color: Option<[u8; 4]>,
    pub fill: Option<[u8; 4]>,
    pub align: Option<TableCellAlign>,
}

/// Sparse formatting entry: `(row, col)` plus its format. Only non-default formats are stored.
///
/// `#[serde(default)]` keeps legacy table payloads loadable; missing fields default to
/// `(0, 0)` with the default format, which mutating helpers drop.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TableCellFormatEntry {
    pub row: usize,
    pub col: usize,
    pub format: TableCellFormat,
}

/// True when `format` requests no overrides at all.
pub fn format_is_default(format: &TableCellFormat) -> bool {
    *format == TableCellFormat::default()
}

/// Normalize a sparse format list against a `rows × cols` table: drop out-of-bounds and default
/// entries, de-duplicate cells (last entry wins), and sort by `(row, col)`. Useful for repairing
/// loaded table payloads, where entries may be stale, duplicated or outside the current grid.
pub fn normalize_cell_formats(
    rows: usize,
    cols: usize,
    entries: &[TableCellFormatEntry],
) -> Vec<TableCellFormatEntry> {
    if rows == 0 || cols == 0 {
        return Vec::new();
    }
    let mut map: BTreeMap<(usize, usize), TableCellFormat> = BTreeMap::new();
    for entry in entries {
        if entry.row >= rows || entry.col >= cols {
            continue;
        }
        map.insert((entry.row, entry.col), entry.format.clone());
    }
    map.into_iter()
        .filter(|(_, format)| !format_is_default(format))
        .map(|((row, col), format)| TableCellFormatEntry { row, col, format })
        .collect()
}

/// Effective format at `(row, col)`; the last matching entry wins (entries are normally unique).
pub fn format_at(entries: &[TableCellFormatEntry], row: usize, col: usize) -> TableCellFormat {
    entries
        .iter()
        .rev()
        .find(|entry| entry.row == row && entry.col == col)
        .map(|entry| entry.format.clone())
        .unwrap_or_default()
}

/// Write `format` to every cell in the inclusive rectangle `(start_row,start_col)` through
/// `(end_row,end_col)`.
///
/// Existing entries in the rectangle are overwritten with the complete `format` value (fields are
/// not merged with previous formats); default formats are never stored. When `format` is default,
/// this clears the rectangle. Coordinates are normalized/clamped like [`merge_range`]; a range that
/// starts outside the table is a no-op. Entries outside the range are preserved (defaults are
/// dropped, out-of-bounds entries are removed), and entries are re-sorted by `(row, col)`.
///
/// Returns the number of cells in the rectangle whose effective format actually changed.
#[allow(clippy::too_many_arguments)]
pub fn apply_format_to_range(
    entries: &mut Vec<TableCellFormatEntry>,
    rows: usize,
    cols: usize,
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
    format: TableCellFormat,
) -> usize {
    let Some((top, left, bottom, right)) =
        normalize_cell_range(rows, cols, start_row, start_col, end_row, end_col)
    else {
        return 0;
    };
    let mut map: BTreeMap<(usize, usize), TableCellFormat> = BTreeMap::new();
    for entry in entries.drain(..) {
        map.insert((entry.row, entry.col), entry.format);
    }
    let target_default = format_is_default(&format);
    let mut changed = 0usize;
    for row in top..=bottom {
        for col in left..=right {
            let current = map.get(&(row, col)).cloned().unwrap_or_default();
            if target_default {
                if !format_is_default(&current) {
                    changed += 1;
                }
            } else if current != format {
                changed += 1;
            }
            map.remove(&(row, col));
        }
    }
    if !target_default {
        for row in top..=bottom {
            for col in left..=right {
                map.insert((row, col), format.clone());
            }
        }
    }
    entries.clear();
    for ((row, col), fmt) in map {
        if row >= rows || col >= cols {
            continue;
        }
        if !format_is_default(&fmt) {
            entries.push(TableCellFormatEntry {
                row,
                col,
                format: fmt,
            });
        }
    }
    changed
}

/// Clear per-cell formats in the inclusive rectangle; returns the number of cells whose effective
/// format changed from non-default to default. Equivalent to applying [`TableCellFormat::default`].
#[allow(clippy::too_many_arguments)]
pub fn clear_format_range(
    entries: &mut Vec<TableCellFormatEntry>,
    rows: usize,
    cols: usize,
    start_row: usize,
    start_col: usize,
    end_row: usize,
    end_col: usize,
) -> usize {
    apply_format_to_range(
        entries,
        rows,
        cols,
        start_row,
        start_col,
        end_row,
        end_col,
        TableCellFormat::default(),
    )
}

/// Clear formats for an explicit list of cell coordinates (for paste/merge cleanup). Returns the
/// number of distinct listed cells whose effective format was non-default. Default entries are
/// dropped everywhere; entries outside the listed cells are preserved and sorted by `(row, col)`.
pub fn clear_formats_for_cells(
    entries: &mut Vec<TableCellFormatEntry>,
    cells: &[(usize, usize)],
) -> usize {
    if cells.is_empty() {
        return 0;
    }
    let targets: HashSet<(usize, usize)> = cells.iter().copied().collect();
    let mut map: BTreeMap<(usize, usize), TableCellFormat> = BTreeMap::new();
    for entry in entries.drain(..) {
        map.insert((entry.row, entry.col), entry.format);
    }
    let mut changed = 0usize;
    for key in &targets {
        if let Some(current) = map.get(key) {
            if !format_is_default(current) {
                changed += 1;
            }
        }
    }
    for key in &targets {
        map.remove(key);
    }
    entries.clear();
    for ((row, col), fmt) in map {
        if !format_is_default(&fmt) {
            entries.push(TableCellFormatEntry {
                row,
                col,
                format: fmt,
            });
        }
    }
    changed
}

// ============================================================================
// 5. Auto-fit tracks
// ============================================================================

struct CallbackMeasurer<'a> {
    measure: &'a dyn Fn(&str) -> f32,
}

impl TextMeasurer for CallbackMeasurer<'_> {
    fn measure_width(&self, text: &str, _font_size: f32) -> f32 {
        let width = (self.measure)(text);
        if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        }
    }
}

fn sanitize_padding(padding_pt: f32) -> f32 {
    if padding_pt.is_finite() {
        padding_pt.max(0.0)
    } else {
        0.0
    }
}

fn resolve_min_track(min: f32) -> f32 {
    if min.is_finite() && min > 0.0 {
        min
    } else {
        0.0
    }
}

fn resolve_max_track(max: f32, min: f32) -> f32 {
    if max.is_finite() {
        if max > 0.0 {
            max.max(min)
        } else {
            min
        }
    } else if max == f32::NEG_INFINITY {
        min
    } else {
        // NaN or +infinity: treat the upper bound as unbounded; we still clamp to f32::MAX below.
        f32::MAX
    }
}

/// Clamp a raw computed size to `[min, max]` (f64 math avoids overflow when padding is huge),
/// returning a finite positive value. If the clamped value would be zero/negative the smallest
/// usable positive value is used (`min`, else `max`, else [`MIN_TRACK_PT`]).
fn clamp_track(raw: f64, min: f32, max: f32) -> f32 {
    let lo = min.max(0.0) as f64;
    let hi = max.max(min).max(0.0) as f64;
    let mut value = if raw.is_finite() {
        raw
    } else if raw > 0.0 {
        hi
    } else {
        lo
    };
    if hi < lo {
        value = lo;
    } else {
        value = value.clamp(lo, hi);
    }
    let out = value as f32;
    if out.is_finite() && out > 0.0 {
        out
    } else if min.is_finite() && min > 0.0 {
        min
    } else if max.is_finite() && max > 0.0 {
        max.min(MIN_TRACK_PT)
    } else {
        MIN_TRACK_PT
    }
}

/// Auto-fit column widths from unwrapped measured text.
///
/// For each column `0..cols`, the widest measured cell in rows `0..rows` is used plus
/// `2 * padding_pt` (left + right padding), then clamped to `[min_w, max_w]`. Non-finite or
/// negative measurements count as zero; unusable padding counts as zero; unusable minimal/maximal
/// bounds fall back to `0`/unbounded respectively. The result is always finite and positive.
///
/// Missing cells (rows/columns not present in `cells`) are treated as empty text. `rows`/`cols`
/// are capped at the table limits (512).
pub fn auto_fit_columns(
    cells: &[Vec<String>],
    rows: usize,
    cols: usize,
    padding_pt: f32,
    min_w: f32,
    max_w: f32,
    measure: &dyn Fn(&str) -> f32,
) -> Vec<f32> {
    let rows = rows.min(MAX_TABLE_ROWS);
    let cols = cols.min(MAX_TABLE_COLS);
    let pad = sanitize_padding(padding_pt);
    let min = resolve_min_track(min_w);
    let max = resolve_max_track(max_w, min);
    let mut out: Vec<f32> = Vec::with_capacity(cols);
    for col in 0..cols {
        let mut content_width = 0.0_f64;
        for row in cells.iter().take(rows) {
            if let Some(text) = row.get(col) {
                let measured = measure(text);
                if measured.is_finite() && measured > 0.0 {
                    content_width = content_width.max(measured as f64);
                }
            }
        }
        let raw = content_width + 2.0_f64 * pad as f64;
        out.push(clamp_track(raw, min, max));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn auto_fit_rows_impl(
    cells: &[Vec<String>],
    rows: usize,
    cols: usize,
    col_widths: &[f32],
    padding_pt: f32,
    font_size: f32,
    line_height_factor: f32,
    min_h: f32,
    max_h: f32,
    merges: &[MergedCell],
    measure: &dyn Fn(&str) -> f32,
) -> Vec<f32> {
    let rows = rows.min(MAX_TABLE_ROWS);
    let cols = cols.min(MAX_TABLE_COLS);
    let pad = sanitize_padding(padding_pt);
    let min = resolve_min_track(min_h);
    let max = resolve_max_track(max_h, min);
    let font_size = if font_size.is_finite() && font_size > 0.0 {
        font_size.clamp(1.0, 2_000.0)
    } else {
        TABLE_FONT_SIZE_PT
    };
    let line_height_factor = if line_height_factor.is_finite() && line_height_factor > 0.0 {
        line_height_factor.clamp(0.05, 100.0)
    } else {
        TABLE_LINE_HEIGHT_FACTOR
    };
    let line_height = (font_size * line_height_factor).max(0.01);
    let measurer = CallbackMeasurer { measure };
    let normalized_merges = normalize_merges(rows, cols, merges);
    // For each grid position, the index of the merge that covers it (`usize::MAX` when not
    // merged). Covered cells are skipped; a merge origin uses the sum of its spanned column
    // widths for wrapping and, for vertical spans, ensures the summed row heights can hold it.
    // The common unmerged case avoids allocating a grid-sized lookup table.
    let mut merge_at: Vec<usize> = if normalized_merges.is_empty() {
        Vec::new()
    } else {
        vec![usize::MAX; rows.saturating_mul(cols)]
    };
    for (index, merge) in normalized_merges.iter().enumerate() {
        let row_end = merge.row.saturating_add(merge.row_span).min(rows);
        let col_end = merge.col.saturating_add(merge.col_span).min(cols);
        for row in merge.row..row_end {
            for col in merge.col..col_end {
                if let Some(slot) = merge_at.get_mut(row * cols + col) {
                    *slot = index;
                }
            }
        }
    }
    let sanitized_widths: Vec<f32> = (0..cols)
        .map(|col| {
            col_widths
                .get(col)
                .copied()
                .and_then(sanitize_track_candidate)
                .unwrap_or(DEFAULT_COL_WIDTH_PT)
        })
        .collect();
    let width_of = |start: usize, span: usize| -> f32 {
        (start..start.saturating_add(span).min(cols))
            .map(|col| {
                sanitized_widths
                    .get(col)
                    .copied()
                    .unwrap_or(DEFAULT_COL_WIDTH_PT)
            })
            .sum()
    };
    let lines_for = |text: &str, width: f32| -> usize {
        if text.is_empty() {
            1
        } else {
            let available_width = (width - 2.0 * pad).max(1.0);
            let input = TextLayoutInput {
                text,
                frame_width: available_width,
                frame_height: 0.0,
                padding_pt: [0.0; 4],
                columns: 1,
                column_gutter_pt: 0.0,
                font_size,
                line_height_factor,
                auto_shrink: false,
            };
            layout_text(&input, &measurer).total_lines.max(1)
        }
    };
    let height_for = |lines: usize| -> f32 {
        let raw = lines as f64 * line_height as f64 + pad as f64;
        clamp_track(raw, min, max)
    };
    let mut out: Vec<f32> = Vec::with_capacity(rows);
    for row_idx in 0..rows {
        let row_cells = cells.get(row_idx);
        let mut max_lines = 1usize;
        for col in 0..cols {
            // Skip covered cells and origins of vertical merges (handled in the span pass);
            // every other cell wraps using its effective (possibly horizontally merged) width.
            let (span_cols, skip) = match merge_at.get(row_idx * cols + col).copied() {
                Some(index) if index != usize::MAX => {
                    let merge = &normalized_merges[index];
                    if merge.row != row_idx || merge.col != col || merge.row_span > 1 {
                        (1usize, true)
                    } else {
                        (merge.col_span.max(1), false)
                    }
                }
                _ => (1usize, false),
            };
            if skip {
                continue;
            }
            let text = row_cells
                .and_then(|row| row.get(col))
                .map(String::as_str)
                .unwrap_or("");
            let lines = lines_for(text, width_of(col, span_cols));
            max_lines = max_lines.max(lines);
        }
        out.push(height_for(max_lines));
    }
    // Vertically merged cells: if the rows they span are together shorter than the wrapped
    // content requires, distribute the deficit from the last spanned row upward, never exceeding
    // each row's maximum. This makes the summed height cover the merged text without shrinking
    // any row below its own content requirement.
    for merge in &normalized_merges {
        if merge.row_span <= 1 {
            continue;
        }
        let row_end = merge.row.saturating_add(merge.row_span).min(rows);
        if merge.row >= row_end {
            continue;
        }
        let text = cells
            .get(merge.row)
            .and_then(|row| row.get(merge.col))
            .map(String::as_str)
            .unwrap_or("");
        let required = height_for(lines_for(text, width_of(merge.col, merge.col_span.max(1))));
        let current: f32 = out[merge.row..row_end].iter().sum();
        let mut deficit = required - current;
        if deficit <= 0.0001 {
            continue;
        }
        for row_idx in (merge.row..row_end).rev() {
            if deficit <= 0.0 {
                break;
            }
            let room = (max - out[row_idx]).max(0.0);
            let add = deficit.min(room);
            out[row_idx] += add;
            deficit -= add;
        }
    }
    out
}

/// Auto-fit row heights by wrapping each cell with the shared text layout core.
///
/// Uses the table's fixed 11 pt text and a line-height factor derived from `line_height_pt`
/// (`line_height_pt / 11`, falling back to 1.25 for invalid values, so `line_height_pt` is the
/// effective line height). Wrapping width for a cell is `col_width - 2 * padding_pt`; missing or
/// invalid column widths fall back to [`DEFAULT_COL_WIDTH_PT`]. An empty cell counts as one line.
///
/// A row's height is `max_lines * line_height + padding_pt`. Horizontal padding is doubled
/// (left + right) for wrapping, while the vertical padding is `padding_pt` in total (half above and
/// half below the text), matching the table's half-vertical padding convention. The result is
/// clamped to `[min_h, max_h]` (with the same non-finite/positive fallbacks as
/// [`auto_fit_columns`]) and is always finite and positive.
///
/// For a caller that wants explicit font metrics instead of `line_height_pt`, use
/// [`auto_fit_rows_with_style`].
#[allow(clippy::too_many_arguments)]
pub fn auto_fit_rows(
    cells: &[Vec<String>],
    rows: usize,
    cols: usize,
    col_widths: &[f32],
    padding_pt: f32,
    line_height_pt: f32,
    min_h: f32,
    max_h: f32,
    measure: &dyn Fn(&str) -> f32,
) -> Vec<f32> {
    let line_height_factor = if line_height_pt.is_finite() && line_height_pt > 0.0 {
        (line_height_pt / TABLE_FONT_SIZE_PT).clamp(0.05, 100.0)
    } else {
        TABLE_LINE_HEIGHT_FACTOR
    };
    auto_fit_rows_impl(
        cells,
        rows,
        cols,
        col_widths,
        padding_pt,
        TABLE_FONT_SIZE_PT,
        line_height_factor,
        min_h,
        max_h,
        &[],
        measure,
    )
}

/// Auto-fit row heights with explicit font size and line-height factor (see [`auto_fit_rows`] for
/// wrapping/padding rules). `font_size` is clamped to `[1, 2000]` and `line_height_factor` to
/// `[0.05, 100]`; invalid values fall back to 11 pt / 1.25. Effective line height is
/// `font_size * line_height_factor`.
#[allow(clippy::too_many_arguments)]
pub fn auto_fit_rows_with_style(
    cells: &[Vec<String>],
    rows: usize,
    cols: usize,
    col_widths: &[f32],
    padding_pt: f32,
    font_size: f32,
    line_height_factor: f32,
    min_h: f32,
    max_h: f32,
    measure: &dyn Fn(&str) -> f32,
) -> Vec<f32> {
    auto_fit_rows_impl(
        cells,
        rows,
        cols,
        col_widths,
        padding_pt,
        font_size,
        line_height_factor,
        min_h,
        max_h,
        &[],
        measure,
    )
}

/// Auto-fit row heights while respecting merged cells.
///
/// Wrapping, padding, clamping and the line-height derivation are identical to [`auto_fit_rows`].
/// Merged origins wrap using the summed width of every column they span (so a horizontal merge
/// makes its text need fewer lines); covered cells are ignored even if they still contain stale
/// text. A cell that spans multiple rows contributes its required height to the sum of those rows:
/// if the rows' own content requirements are shorter, the deficit is added from the last spanned
/// row upward without exceeding `max_h` on any row. Row heights are always finite and positive.
#[allow(clippy::too_many_arguments)]
pub fn auto_fit_rows_with_merges(
    cells: &[Vec<String>],
    rows: usize,
    cols: usize,
    col_widths: &[f32],
    padding_pt: f32,
    line_height_pt: f32,
    min_h: f32,
    max_h: f32,
    merges: &[MergedCell],
    measure: &dyn Fn(&str) -> f32,
) -> Vec<f32> {
    let line_height_factor = if line_height_pt.is_finite() && line_height_pt > 0.0 {
        (line_height_pt / TABLE_FONT_SIZE_PT).clamp(0.05, 100.0)
    } else {
        TABLE_LINE_HEIGHT_FACTOR
    };
    auto_fit_rows_impl(
        cells,
        rows,
        cols,
        col_widths,
        padding_pt,
        TABLE_FONT_SIZE_PT,
        line_height_factor,
        min_h,
        max_h,
        merges,
        measure,
    )
}

/// Compute the content-driven row heights for a table using the persisted auto-fit rules:
/// 11 pt text, 1.25 line height, the table's cell padding, the table's column widths (falling
/// back to an equal share of `elem_width` when the tracks are missing) and merged-cell widths.
///
/// Missing/invalid column tracks use the same per-column fallback as [`auto_fit_rows`].
fn auto_fit_table_row_heights(
    elem_width: f32,
    rows: usize,
    cols: usize,
    cells: &[Vec<String>],
    col_widths: &[f32],
    padding_pt: f32,
    merged_cells: &[MergedCell],
) -> Vec<f32> {
    let widths = if cols > 0 && col_widths.len() == cols {
        col_widths.to_vec()
    } else {
        vec![(elem_width / (cols.max(1) as f32)).max(4.0); cols]
    };
    auto_fit_rows_with_merges(
        cells,
        rows,
        cols,
        &widths,
        padding_pt,
        AUTO_FIT_TABLE_LINE_HEIGHT_PT,
        AUTO_FIT_TABLE_MIN_ROW_HEIGHT_PT,
        AUTO_FIT_TABLE_MAX_ROW_HEIGHT_PT,
        merged_cells,
        &approx_table_text_width,
    )
}

/// Effective row heights a table occupies for rendering and pagination: the persisted
/// content-driven heights when `auto_row_heights` is on, otherwise the stored `row_heights`.
///
/// This never mutates the element, so read-only planners (page-overflow checks, split
/// availability) can use the same values a later split or refresh will store.
pub fn effective_table_row_heights(elem: &LayoutElement) -> Vec<f32> {
    let ElementPayload::Table {
        rows,
        cols,
        cells,
        col_widths,
        row_heights,
        cell_padding_pt,
        merged_cells,
        auto_row_heights,
        ..
    } = &elem.payload
    else {
        return Vec::new();
    };
    if *auto_row_heights {
        auto_fit_table_row_heights(
            elem.width,
            *rows,
            *cols,
            cells,
            col_widths,
            *cell_padding_pt,
            merged_cells,
        )
    } else {
        row_heights.clone()
    }
}

/// Recompute and store content-driven row heights (and the table frame height) for an auto-mode
/// table. Returns true when a stored height changed. Legacy tables (`auto_row_heights == false`)
/// and non-tables are left untouched (returns false).
///
/// The height is written as the exact sum of the stored row heights so renderers never have to
/// rescale rows, and the frame grows/shrinks with the content. Row heights are clamped per row by
/// the shared auto-fit rules (minimum 16 pt, maximum 2000 pt); a resulting row taller than a page
/// body is left as-is so the existing pagination warnings/fallbacks still apply.
pub fn refresh_auto_fit_row_heights(elem: &mut LayoutElement) -> bool {
    let elem_width = elem.width;
    let elem_height = elem.height;
    let mut result: Option<(f32, bool)> = None;
    if let ElementPayload::Table {
        rows,
        cols,
        cells,
        col_widths,
        row_heights,
        cell_padding_pt,
        merged_cells,
        auto_row_heights,
        ..
    } = &mut elem.payload
    {
        if *auto_row_heights {
            let heights = auto_fit_table_row_heights(
                elem_width,
                *rows,
                *cols,
                cells,
                col_widths,
                *cell_padding_pt,
                merged_cells,
            );
            let total: f32 = heights.iter().sum::<f32>().max(1.0);
            let heights_changed = row_heights.len() != heights.len()
                || row_heights
                    .iter()
                    .zip(&heights)
                    .any(|(old, new)| old.to_bits() != new.to_bits());
            let changed = heights_changed || elem_height.to_bits() != total.to_bits();
            *row_heights = heights;
            result = Some((total, changed));
        }
    }
    if let Some((total, changed)) = result {
        elem.height = total;
        changed
    } else {
        false
    }
}

/// Toggle the persisted content-driven row auto-fit mode on a table element.
///
/// Enabling immediately recomputes and stores the content-required row heights and frame height;
/// disabling leaves the current heights exactly as they are and stops future recalculation.
/// Returns true only when the mode flag actually changed (so the UI can record one undo step).
pub fn set_table_auto_row_heights(elem: &mut LayoutElement, enabled: bool) -> bool {
    let changed = match &mut elem.payload {
        ElementPayload::Table {
            auto_row_heights, ..
        } => {
            if *auto_row_heights == enabled {
                false
            } else {
                *auto_row_heights = enabled;
                true
            }
        }
        _ => false,
    };
    if changed && enabled {
        refresh_auto_fit_row_heights(elem);
    }
    changed
}

// ============================================================================
// 6. Row-level page pagination
// ============================================================================

/// Tolerance (pt) used when comparing a fragment's planned height with the available page space.
/// Matches the flow placement tolerance used by the DOCX importer.
pub const SPLIT_CAPACITY_EPSILON_PT: f32 = 0.01;

/// Page height used when a caller supplies a non-positive or non-finite page height.
const SPLIT_DEFAULT_PAGE_HEIGHT_PT: f32 = 792.0;

/// Minimum vertical page content kept when top/bottom margins would otherwise consume the page.
const SPLIT_MIN_PAGE_CONTENT_PT: f32 = 36.0;

fn split_row_height(row_heights: &[f32], row: usize) -> f32 {
    match row_heights.get(row) {
        Some(height) if height.is_finite() => height.max(0.0),
        _ => DEFAULT_ROW_HEIGHT_PT,
    }
}

/// Sum of the sanitized row heights of the first `rows` rows. Missing/non-finite rows use
/// [`DEFAULT_ROW_HEIGHT_PT`]; negative values count as zero.
pub fn table_rows_total_height(row_heights: &[f32], rows: usize) -> f32 {
    (0..rows)
        .map(|row| split_row_height(row_heights, row))
        .sum()
}

/// Effective repeated-header count for a split.
///
/// When every row is marked as a header row, repeating the whole header set on every continuation
/// would reproduce the entire table on each page and make no progress, so the split falls back to
/// no repeated header rows. Otherwise the requested count is used verbatim (clamped to `rows`).
pub fn table_split_effective_header_rows(rows: usize, requested_header_rows: usize) -> usize {
    let requested = requested_header_rows.min(rows);
    if rows > 0 && requested >= rows {
        0
    } else {
        requested
    }
}

/// Smallest height of a first fragment for `rows`: the repeated header rows plus the first body
/// row. The first fragment always includes the header rows once, so this is the minimum height
/// that avoids splitting header rows from their first body row.
pub fn table_split_minimum_first_height(
    row_heights: &[f32],
    rows: usize,
    requested_header_rows: usize,
) -> f32 {
    if rows == 0 {
        return 0.0;
    }
    let header = table_split_effective_header_rows(rows, requested_header_rows);
    let header_height: f32 = (0..header)
        .map(|row| split_row_height(row_heights, row))
        .sum();
    header_height + split_row_height(row_heights, header)
}

/// Vertical content band `(top, bottom)` of a page, in page coordinates.
///
/// Mirrors the DOCX importer's margin fallback: when the top/bottom margins would leave less than
/// 36 pt of content, both margins are scaled proportionally so at least 36 pt remains. Non-finite
/// or negative margin values are treated as zero; a non-finite/non-positive page height falls back
/// to Letter height (792 pt).
pub fn page_content_vertical_band(
    page_height_pt: f32,
    margin_top_pt: f32,
    margin_bottom_pt: f32,
) -> (f32, f32) {
    let page_height = if page_height_pt.is_finite() && page_height_pt > 0.0 {
        page_height_pt
    } else {
        SPLIT_DEFAULT_PAGE_HEIGHT_PT
    };
    let mut top = if margin_top_pt.is_finite() {
        margin_top_pt.max(0.0)
    } else {
        0.0
    };
    let mut bottom_margin = if margin_bottom_pt.is_finite() {
        margin_bottom_pt.max(0.0)
    } else {
        0.0
    };
    if top + bottom_margin + SPLIT_MIN_PAGE_CONTENT_PT > page_height {
        let total = (top + bottom_margin).max(1.0);
        let usable = (page_height - SPLIT_MIN_PAGE_CONTENT_PT).max(0.0);
        let scale = usable / total;
        top *= scale;
        bottom_margin *= scale;
    }
    let bottom = (page_height - bottom_margin).max(top + 1.0);
    (top, bottom)
}

/// Available vertical space for a table at `table_y_pt` on a page:
/// `(remaining_from_table_y, full_content_height)`.
pub fn table_vertical_capacities(
    page_height_pt: f32,
    margin_top_pt: f32,
    margin_bottom_pt: f32,
    table_y_pt: f32,
) -> (f32, f32) {
    let (top, bottom) = page_content_vertical_band(page_height_pt, margin_top_pt, margin_bottom_pt);
    let full = (bottom - top).max(1.0);
    let remaining = if table_y_pt.is_finite() {
        (bottom - table_y_pt).max(0.0)
    } else {
        0.0
    };
    (remaining, full)
}

/// True when a table of `total_height_pt` does not fit in `remaining_height_pt` (same 0.01 pt
/// tolerance as the split planner).
pub fn table_split_needed(total_height_pt: f32, remaining_height_pt: f32) -> bool {
    let total = if total_height_pt.is_finite() {
        total_height_pt.max(0.0)
    } else if total_height_pt > 0.0 {
        f32::INFINITY
    } else {
        0.0
    };
    let remaining = if remaining_height_pt.is_finite() {
        remaining_height_pt.max(0.0)
    } else {
        0.0
    };
    total > remaining + SPLIT_CAPACITY_EPSILON_PT
}

/// One row-level fragment produced by [`plan_table_split`].
#[derive(Clone, Debug, PartialEq)]
pub struct TableSplitFragment {
    /// Source row indices copied into the fragment, top to bottom. Continuation fragments start
    /// with the repeated header source rows (when there are any) followed by their body rows.
    /// Repeated header rows are independent copies: editing one fragment's header never updates
    /// the other fragments.
    pub source_rows: Vec<usize>,
    /// Count of leading rows in `source_rows` that are repeated header rows (0 without a header).
    pub header_rows: usize,
    /// Sum of the fragment's row heights in points.
    pub height_pt: f32,
}

/// A non-fatal issue found while planning or building a table split. Callers surface these as
/// status/import warnings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableSplitWarning {
    /// Every row was marked as a repeating header; splitting fell back to no repeated header.
    HeaderCountClamped { requested: usize, effective: usize },
    /// A vertical merge group crosses the header/body boundary, so header repetition and the body
    /// cannot share that merge. Each fragment clips the merge.
    HeaderBodyMergeSplit { source_row: usize },
    /// A vertical merge group did not fit in one fragment and was cut before `before_source_row`.
    VerticalMergeCut { before_source_row: usize },
    /// The repeated header rows plus this body row did not fit the fragment's available height.
    /// The row was still included (best effort), so the fragment may overflow the page body.
    RowExceedsCapacity { source_row: usize },
}

/// Result of [`plan_table_split`]: the fragments in page order plus any fallback warnings.
#[derive(Clone, Debug, PartialEq)]
pub struct TableSplitPlan {
    pub fragments: Vec<TableSplitFragment>,
    pub warnings: Vec<TableSplitWarning>,
}

/// Plan a row-level split of a `rows × cols` table into page-sized fragments.
///
/// * The table is returned as a single fragment when its total height fits in `first_capacity_pt`;
///   callers can therefore plan optimistically and keep short tables unchanged.
/// * Otherwise row `0..header` (the requested leading header rows, clamped as described in
///   [`table_split_effective_header_rows`]) is repeated at the top of every continuation fragment.
///   The first fragment contains those header rows once.
/// * Each fragment takes as many rows as fit its capacity. Cuts inside a vertical merge group
///   (`row_span > 1`) are avoided whenever a safe cut that still fits is available. When a merge
///   group is taller than the available space, the cut falls back to the deepest fitting boundary
///   and reports [`TableSplitWarning::VerticalMergeCut`].
/// * If even the header rows plus the next body row do not fit, the fragment still takes that one
///   body row (best-effort progress) and reports [`TableSplitWarning::RowExceedsCapacity`]; a
///   single-row table that exceeds the capacity is returned as one overflowing fragment.
///
/// `row_heights` is sanitized per [`table_rows_total_height`]; non-finite capacities are treated as
/// zero. The returned fragments always cover each body row (rows after the header set) exactly
/// once, in order, and each fragment contains at least one body row.
pub fn plan_table_split(
    rows: usize,
    row_heights: &[f32],
    merged_cells: &[MergedCell],
    header_rows: usize,
    first_capacity_pt: f32,
    rest_capacity_pt: f32,
) -> TableSplitPlan {
    let mut warnings: Vec<TableSplitWarning> = Vec::new();
    if rows == 0 {
        return TableSplitPlan {
            fragments: Vec::new(),
            warnings,
        };
    }
    let heights: Vec<f32> = (0..rows)
        .map(|row| split_row_height(row_heights, row))
        .collect();
    let mut prefix: Vec<f32> = Vec::with_capacity(rows + 1);
    prefix.push(0.0);
    for height in &heights {
        prefix.push(prefix.last().copied().unwrap_or(0.0) + *height);
    }
    let first_capacity = if first_capacity_pt.is_finite() {
        first_capacity_pt.max(0.0)
    } else {
        0.0
    };
    let rest_capacity = if rest_capacity_pt.is_finite() {
        rest_capacity_pt.max(0.0)
    } else {
        0.0
    };
    let fits = |height: f32, capacity: f32| height <= capacity + SPLIT_CAPACITY_EPSILON_PT;
    let requested_header = header_rows.min(rows);
    let total = prefix[rows];
    if fits(total, first_capacity) {
        return TableSplitPlan {
            fragments: vec![TableSplitFragment {
                source_rows: (0..rows).collect(),
                header_rows: requested_header,
                height_pt: total,
            }],
            warnings,
        };
    }

    let header = table_split_effective_header_rows(rows, requested_header);
    let header_height = prefix[header];
    let blocked = |cut: usize| -> bool {
        if cut == 0 || cut >= rows {
            return false;
        }
        merged_cells.iter().any(|merge| {
            let span = merge.row_span.max(1);
            let end = merge.row.saturating_add(span);
            merge.row < cut && cut < end
        })
    };

    let mut fragments: Vec<TableSplitFragment> = Vec::new();
    let mut merge_cut_warned: BTreeSet<usize> = BTreeSet::new();
    let mut body_start = header;
    while body_start < rows {
        let is_first = fragments.is_empty();
        let capacity = if is_first {
            first_capacity
        } else {
            rest_capacity
        };
        // Largest end whose repeated-header + body-row height fits this fragment's capacity.
        let mut fit_end: Option<usize> = None;
        for end in (body_start + 1)..=rows {
            let height = header_height + (prefix[end] - prefix[body_start]);
            if fits(height, capacity) {
                fit_end = Some(end);
            } else {
                break;
            }
        }
        let end = match fit_end {
            Some(fit) if fit == rows => rows,
            Some(fit) => {
                // Prefer the deepest cut that does not pass through a vertical merge group.
                let mut safe_cut = None;
                for candidate in ((body_start + 1)..=fit).rev() {
                    if !blocked(candidate) {
                        safe_cut = Some(candidate);
                        break;
                    }
                }
                match safe_cut {
                    Some(cut) => cut,
                    None => {
                        if blocked(fit) && merge_cut_warned.insert(fit) {
                            warnings.push(TableSplitWarning::VerticalMergeCut {
                                before_source_row: fit,
                            });
                        }
                        fit
                    }
                }
            }
            None => {
                let end = body_start + 1;
                warnings.push(TableSplitWarning::RowExceedsCapacity {
                    source_row: body_start,
                });
                end
            }
        };
        let (source_rows, height) = if is_first {
            ((0..end).collect::<Vec<usize>>(), prefix[end])
        } else {
            let mut source_rows: Vec<usize> = (0..header).collect();
            source_rows.extend(body_start..end);
            (
                source_rows,
                header_height + (prefix[end] - prefix[body_start]),
            )
        };
        fragments.push(TableSplitFragment {
            source_rows,
            header_rows: header,
            height_pt: height,
        });
        body_start = end;
    }

    if fragments.len() > 1 {
        if header != requested_header {
            warnings.push(TableSplitWarning::HeaderCountClamped {
                requested: requested_header,
                effective: header,
            });
        }
        if header > 0 {
            if let Some(merge) = merged_cells.iter().find(|merge| {
                let span = merge.row_span.max(1);
                merge.row < header && header < merge.row.saturating_add(span)
            }) {
                warnings.push(TableSplitWarning::HeaderBodyMergeSplit {
                    source_row: merge.row,
                });
            }
        }
    }

    TableSplitPlan {
        fragments,
        warnings,
    }
}

/// Owned row-level content of a table: the slices that change when a table is split into row
/// fragments. Table-wide properties (padding, borders, header/alt fills) are not included and are
/// copied by the caller.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableFragmentData {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<Vec<String>>,
    pub col_widths: Vec<f32>,
    pub row_heights: Vec<f32>,
    pub merged_cells: Vec<MergedCell>,
    pub cell_formats: Vec<TableCellFormatEntry>,
}

/// Build the row-level content for one fragment of `source`.
///
/// `source_rows` lists the source row indices to keep, in fragment order (header rows repeated at
/// the front of continuation fragments). Rows are copied with their cells, heights, merges and
/// per-cell formats. Column widths are copied unchanged.
///
/// Merges are clipped to the source rows present in the fragment. When a fragment starts in the
/// middle of a vertical merge (a best-effort cut, or a header/body cross-over), the fragment-local
/// merge origin receives a copy of the source origin's text and format. Cells covered by a merge
/// are cleared and their formats removed so the fragment satisfies the table invariants; merges
/// with only one local row become ordinary cells (1×1 merges are dropped).
///
/// Invalid/out-of-range/duplicate `source_rows` entries are ignored.
pub fn fragment_table_data(source: &TableFragmentData, source_rows: &[usize]) -> TableFragmentData {
    let cols = source.cols;
    let mut kept: Vec<usize> = Vec::new();
    let mut seen = vec![false; source.rows];
    for &row in source_rows {
        if row < source.rows && !seen[row] {
            seen[row] = true;
            kept.push(row);
        }
    }
    let rows = kept.len();
    let mut local_of = vec![usize::MAX; source.rows];
    for (local, &source_row) in kept.iter().enumerate() {
        local_of[source_row] = local;
    }

    let mut cells: Vec<Vec<String>> = Vec::with_capacity(rows);
    for &source_row in &kept {
        let mut row = source.cells.get(source_row).cloned().unwrap_or_default();
        row.resize(cols, String::new());
        row.truncate(cols);
        cells.push(row);
    }
    let row_heights: Vec<f32> = kept
        .iter()
        .map(|&source_row| split_row_height(&source.row_heights, source_row))
        .collect();
    let col_widths = source.col_widths.clone();

    let mut formats: BTreeMap<(usize, usize), TableCellFormat> = BTreeMap::new();
    for entry in &source.cell_formats {
        if entry.row >= source.rows || entry.col >= cols {
            continue;
        }
        let local_row = local_of[entry.row];
        if local_row == usize::MAX || format_is_default(&entry.format) {
            continue;
        }
        formats.insert((local_row, entry.col), entry.format.clone());
    }

    let source_merges = normalize_merges(source.rows, cols, &source.merged_cells);
    let mut new_merges: Vec<MergedCell> = Vec::new();
    for merge in &source_merges {
        let col_span = merge.col_span.min(cols.saturating_sub(merge.col)).max(1);
        let merge_end = merge.row.saturating_add(merge.row_span.max(1));
        let mut local = 0usize;
        while local < rows {
            let source_row = kept[local];
            if source_row < merge.row || source_row >= merge_end {
                local += 1;
                continue;
            }
            // A run of adjacent fragment rows that are consecutive source rows inside the merge.
            let run_start = local;
            let mut run_len = 1usize;
            while local + run_len < rows {
                let next_source_row = kept[local + run_len];
                if next_source_row != source_row + run_len || next_source_row >= merge_end {
                    break;
                }
                run_len += 1;
            }
            if run_len > 1 || col_span > 1 {
                new_merges.push(MergedCell {
                    row: run_start,
                    col: merge.col,
                    row_span: run_len,
                    col_span,
                });
            }
            if source_row != merge.row {
                // The original origin row is absent: copy its text/format to the new local origin.
                if let Some(origin_text) = source
                    .cells
                    .get(merge.row)
                    .and_then(|row| row.get(merge.col))
                {
                    if let Some(cell) = cells
                        .get_mut(run_start)
                        .and_then(|row| row.get_mut(merge.col))
                    {
                        if cell.is_empty() {
                            *cell = origin_text.clone();
                        }
                    }
                }
                let origin_format = format_at(&source.cell_formats, merge.row, merge.col);
                if !format_is_default(&origin_format) {
                    formats.insert((run_start, merge.col), origin_format);
                }
            }
            local += run_len;
        }
    }

    let merged_cells = normalize_merges(rows, cols, &new_merges);
    let mut covered: Vec<(usize, usize)> = Vec::new();
    for merge in &merged_cells {
        let row_end = merge.row.saturating_add(merge.row_span).min(rows);
        let col_end = merge.col.saturating_add(merge.col_span).min(cols);
        for row in merge.row..row_end {
            for col in merge.col..col_end {
                if row == merge.row && col == merge.col {
                    continue;
                }
                covered.push((row, col));
            }
        }
    }
    for (row, col) in &covered {
        if let Some(cell) = cells.get_mut(*row).and_then(|row| row.get_mut(*col)) {
            cell.clear();
        }
        formats.remove(&(*row, *col));
    }
    let entries: Vec<TableCellFormatEntry> = formats
        .into_iter()
        .map(|((row, col), format)| TableCellFormatEntry { row, col, format })
        .collect();
    let cell_formats = normalize_cell_formats(rows, cols, &entries);

    TableFragmentData {
        rows,
        cols,
        cells,
        col_widths,
        row_heights,
        merged_cells,
        cell_formats,
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(values: &[&[&str]]) -> Vec<Vec<String>> {
        values
            .iter()
            .map(|row| row.iter().map(|cell| (*cell).to_string()).collect())
            .collect()
    }

    fn measure_chars(text: &str) -> f32 {
        text.chars().count() as f32 * 6.0
    }

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    // ---- parsing -----------------------------------------------------------

    #[test]
    fn parses_tsv_and_csv_with_delimiter_detection() {
        let tsv = parse_table_text("a\tb\nc\td\n").unwrap();
        assert_eq!(tsv, rows(&[&["a", "b"], &["c", "d"]]));

        let csv = parse_table_text("a,b\n1,2\n").unwrap();
        assert_eq!(csv, rows(&[&["a", "b"], &["1", "2"]]));

        // Leading blank/whitespace lines are skipped for detection and parsing.
        let leading = parse_table_text("\n  \na\tb\nc\td").unwrap();
        assert_eq!(leading, rows(&[&["a", "b"], &["c", "d"]]));

        // Tab wins when both delimiters appear outside quotes on the first non-empty line.
        let both = parse_table_text("a\tb,c\nd\te,f").unwrap();
        assert_eq!(both, rows(&[&["a", "b,c"], &["d", "e,f"]]));

        // Commas inside quotes do not trigger tab detection / do not split CSV fields.
        let quoted_csv = parse_table_text("\"a,b\",c\n\"d,e\",f").unwrap();
        assert_eq!(quoted_csv, rows(&[&["a,b", "c"], &["d,e", "f"]]));

        // A quoted tab inside a CSV field stays in the field when commas delimit the row.
        let quoted_tab_csv = parse_table_text("\"a\tb\",c").unwrap();
        assert_eq!(quoted_tab_csv, rows(&[&["a\tb", "c"]]));
    }

    #[test]
    fn parses_quoted_tsv_fields_with_tabs_newlines_and_escaped_quotes() {
        let text = "a\t\"b\tc\"\td\n\"line1\nline2\"\t\"say \"\"hi\"\"\"\te";
        let parsed = parse_table_text(text).unwrap();
        assert_eq!(
            parsed,
            rows(&[&["a", "b\tc", "d"], &["line1\nline2", "say \"hi\"", "e"],])
        );

        // Spaces after a closing quote are ignored; unquoted leading/trailing spaces are verbatim.
        let spaces = parse_table_text("\" a \" , b ,\"c\"  ,d").unwrap();
        assert_eq!(spaces, rows(&[&[" a ", " b ", "c", "d"]]));

        // Unclosed quote is accepted (all remaining text becomes the field), matching CSV fallback.
        let unclosed = parse_table_text("a\t\"b\nc").unwrap();
        assert_eq!(unclosed, rows(&[&["a", "b\nc"]]));
    }

    #[test]
    fn parser_normalizes_line_endings_and_keeps_cell_text_verbatim() {
        let parsed = parse_table_text(" a \t b \r\n\" c \"\t d \r\n").unwrap();
        assert_eq!(parsed, rows(&[&[" a ", " b "], &[" c ", " d "]]));

        // A trailing CR inside a quoted multi-line field is removed with the line ending.
        let multiline = parse_table_text("\"x\r\ny\"\tz").unwrap();
        assert_eq!(multiline, rows(&[&["x\ny", "z"]]));

        // Empty quoted cells become empty strings, including at the end of a row.
        let empties = parse_table_text("a\t\"\"\t\n\t\"\"\tb").unwrap();
        assert_eq!(empties, rows(&[&["a", "", ""], &["", "", "b"]]));
    }

    #[test]
    fn parser_rectangularizes_ragged_rows_and_trims_trailing_empty_rows() {
        let ragged = parse_table_text("a\tb\nc\n\n\td\n").unwrap();
        // Blank physical line ignored; row of delimiters is kept (all-empty trailing rows trimmed).
        assert_eq!(ragged, rows(&[&["a", "b"], &["c", ""], &["", "d"]]));

        let trailing_delims = parse_table_text("a\tb\n\t\n\t\t\n").unwrap();
        assert_eq!(trailing_delims, rows(&[&["a", "b"]]));

        let trailing_commas = parse_table_text("a,b\n,,\n,\n").unwrap();
        assert_eq!(trailing_commas, rows(&[&["a", "b"]]));

        // A trailing delimiter on a data row is meaningful and preserved.
        let trailing_cell = parse_table_text("a\t\nb\tc").unwrap();
        assert_eq!(trailing_cell, rows(&[&["a", ""], &["b", "c"]]));

        // Whitespace-only cells are not "empty" and are kept.
        let whitespace = parse_table_text("a\t \n").unwrap();
        assert_eq!(whitespace, rows(&[&["a", " "]]));
    }

    #[test]
    fn parser_rejects_empty_input_and_oversized_grids() {
        assert!(parse_table_text("").is_err());
        assert!(parse_table_text("   ").is_err());
        assert!(parse_table_text("\n\t\n").is_err());
        assert!(parse_table_text("\"\"").is_err());
        assert!(parse_table_text(",,,").is_err());

        // Exactly 512 rows / 512 columns are accepted.
        let max_rows = parse_table_text(&"x\n".repeat(MAX_TABLE_ROWS)).unwrap();
        assert_eq!(max_rows.len(), MAX_TABLE_ROWS);
        let max_cols_line = vec!["x"; MAX_TABLE_COLS].join("\t");
        let max_cols = parse_table_text(&max_cols_line).unwrap();
        assert_eq!(max_cols.len(), 1);
        assert_eq!(max_cols[0].len(), MAX_TABLE_COLS);

        // One extra row or column is rejected.
        let too_many_rows = parse_table_text(&"x\n".repeat(MAX_TABLE_ROWS + 1)).unwrap_err();
        assert!(too_many_rows.contains("rows"), "{}", too_many_rows);
        let too_many_cols_line = vec!["x"; MAX_TABLE_COLS + 1].join("\t");
        let too_many_cols = parse_table_text(&too_many_cols_line).unwrap_err();
        assert!(too_many_cols.contains("columns"), "{}", too_many_cols);
    }

    #[test]
    fn tsv_from_rows_quotes_only_when_needed_and_roundtrips() {
        let data = rows(&[
            &[
                "plain",
                "with\ttab",
                "with\nnewline",
                "with \"quote\"",
                " spaced ",
            ],
            &["", "x,y", "a\rb", "z"],
        ]);
        let tsv = tsv_from_rows(&data);
        assert!(tsv.contains("\"with\ttab\""));
        assert!(tsv.contains("\"with\nnewline\""));
        assert!(tsv.contains("\"with \"\"quote\"\"\""));
        assert!(tsv.contains('\t'));
        let roundtripped = parse_table_text(&tsv).unwrap();
        // CR is normalized to LF by the parser; everything else round-trips verbatim.
        assert_eq!(roundtripped[0][0], data[0][0]);
        assert_eq!(roundtripped[0][1], data[0][1]);
        assert_eq!(roundtripped[0][2], data[0][2]);
        assert_eq!(roundtripped[0][3], data[0][3]);
        assert_eq!(roundtripped[0][4], data[0][4]);
        assert_eq!(roundtripped[1][0], data[1][0]);
        assert_eq!(roundtripped[1][1], data[1][1]);
        assert_eq!(roundtripped[1][2], "a\nb");
        assert_eq!(roundtripped[1][3], data[1][3]);

        let plain = tsv_from_rows(&rows(&[&["a", "b"], &["c", "d"]]));
        assert_eq!(plain, "a\tb\nc\td");
    }

    // ---- paste growth ------------------------------------------------------

    #[test]
    fn paste_without_growth_overwrites_only_the_pasted_rectangle() {
        let cells = rows(&[&["a", "b"], &["c", "d"]]);
        let result = paste_grid_into_table(
            2,
            2,
            &cells,
            &[100.0, 200.0],
            &[30.0, 40.0],
            1,
            1,
            &rows(&[&["X"]]),
            300.0,
            70.0,
        )
        .unwrap();
        assert_eq!(result.rows, 2);
        assert_eq!(result.cols, 2);
        assert_eq!(result.pasted_rows, 1);
        assert_eq!(result.pasted_cols, 1);
        assert_eq!(result.cells, rows(&[&["a", "b"], &["c", "X"]]));
        assert_eq!(result.col_widths, vec![100.0, 200.0]);
        assert_eq!(result.row_heights, vec![30.0, 40.0]);
    }

    #[test]
    fn paste_growth_preserves_content_and_redistributes_tracks_to_the_frame() {
        let cells = rows(&[&["a", "b"], &["c", "d"]]);
        let result = paste_grid_into_table(
            2,
            2,
            &cells,
            &[100.0, 200.0],
            &[30.0, 40.0],
            1,
            1,
            &rows(&[&["p", "q"], &["r", "s"]]),
            300.0,
            70.0,
        )
        .unwrap();
        assert_eq!(result.rows, 3);
        assert_eq!(result.cols, 3);
        assert_eq!(result.pasted_rows, 2);
        assert_eq!(result.pasted_cols, 2);
        assert_eq!(
            result.cells,
            rows(&[&["a", "b", ""], &["c", "p", "q"], &["", "r", "s"]])
        );
        assert_eq!(result.col_widths.len(), 3);
        assert_eq!(result.row_heights.len(), 3);
        let width_sum: f32 = result.col_widths.iter().sum();
        let height_sum: f32 = result.row_heights.iter().sum();
        assert!(approx(width_sum, 300.0), "widths: {:?}", result.col_widths);
        assert!(
            approx(height_sum, 70.0),
            "heights: {:?}",
            result.row_heights
        );
        // Old columns keep their 1:2 proportion; the new column gets the equal share (100).
        assert!(approx(result.col_widths[0], 200.0 / 3.0));
        assert!(approx(result.col_widths[1], 400.0 / 3.0));
        assert!(approx(result.col_widths[2], 100.0));
        // Old rows keep their 3:4 proportion; the new row gets the equal share (70/3).
        assert!(approx(result.row_heights[0], 20.0));
        assert!(approx(result.row_heights[1], 80.0 / 3.0));
        assert!(approx(result.row_heights[2], 70.0 / 3.0));
    }

    #[test]
    fn paste_beyond_the_existing_table_creates_empty_gap_cells_and_tracks() {
        let result = paste_grid_into_table(
            1,
            1,
            &rows(&[&["only"]]),
            &[100.0],
            &[24.0],
            3,
            2,
            &rows(&[&["far"]]),
            300.0,
            70.0,
        )
        .unwrap();
        assert_eq!(result.rows, 4);
        assert_eq!(result.cols, 3);
        assert_eq!(result.pasted_rows, 1);
        assert_eq!(result.pasted_cols, 1);
        assert_eq!(result.cells[0], vec!["only", "", ""]);
        assert_eq!(result.cells[1], vec!["", "", ""]);
        assert_eq!(result.cells[2], vec!["", "", ""]);
        assert_eq!(result.cells[3], vec!["", "", "far"]);
        assert_eq!(result.col_widths.len(), 3);
        assert_eq!(result.row_heights.len(), 4);
        assert!(approx(result.col_widths.iter().sum::<f32>(), 300.0));
        assert!(approx(result.row_heights.iter().sum::<f32>(), 70.0));
        assert!(result
            .col_widths
            .iter()
            .chain(result.row_heights.iter())
            .all(|v| v.is_finite() && *v > 0.0));
    }

    #[test]
    fn paste_rectangularizes_ragged_pasted_rows_and_overwrites_with_padding() {
        let cells = rows(&[&["a", "b"], &["c", "d"]]);
        let result = paste_grid_into_table(
            2,
            2,
            &cells,
            &[100.0, 100.0],
            &[24.0, 24.0],
            0,
            0,
            &rows(&[&["x", "y"], &["z"]]),
            200.0,
            48.0,
        )
        .unwrap();
        assert_eq!(result.rows, 2);
        assert_eq!(result.cols, 2);
        assert_eq!(result.pasted_rows, 2);
        assert_eq!(result.pasted_cols, 2);
        assert_eq!(result.cells, rows(&[&["x", "y"], &["z", ""]]));
    }

    #[test]
    fn paste_into_an_empty_table_and_rejects_empty_or_oversized_requests() {
        let empty = paste_grid_into_table(0, 0, &[], &[], &[], 0, 0, &rows(&[&["X"]]), 200.0, 50.0)
            .unwrap();
        assert_eq!(empty.rows, 1);
        assert_eq!(empty.cols, 1);
        assert_eq!(empty.cells, rows(&[&["X"]]));
        assert_eq!(empty.col_widths, vec![200.0]);
        assert_eq!(empty.row_heights, vec![50.0]);

        assert!(paste_grid_into_table(
            1,
            1,
            &rows(&[&["a"]]),
            &[10.0],
            &[10.0],
            0,
            0,
            &[],
            100.0,
            10.0
        )
        .is_err());
        assert!(paste_grid_into_table(
            1,
            1,
            &rows(&[&["a"]]),
            &[10.0],
            &[10.0],
            0,
            0,
            &[vec![]],
            100.0,
            10.0
        )
        .is_err());

        // 512 rows: a 1-row paste into the last row is allowed; a 2-row paste or a paste starting
        // at row 512 exceeds the limit.
        let one_row = rows(&[&["x"]]);
        let tracks_512 = vec![10.0; 1];
        assert!(paste_grid_into_table(
            MAX_TABLE_ROWS,
            1,
            &one_row,
            &[10.0],
            &tracks_512,
            MAX_TABLE_ROWS - 1,
            0,
            &rows(&[&["y"]]),
            100.0,
            100.0
        )
        .is_ok());
        assert!(paste_grid_into_table(
            MAX_TABLE_ROWS,
            1,
            &one_row,
            &[10.0],
            &tracks_512,
            MAX_TABLE_ROWS - 1,
            0,
            &rows(&[&["y"], &["z"]]),
            100.0,
            100.0
        )
        .is_err());
        assert!(paste_grid_into_table(
            1,
            1,
            &one_row,
            &[10.0],
            &[10.0],
            MAX_TABLE_ROWS,
            0,
            &rows(&[&["y"]]),
            100.0,
            10.0
        )
        .is_err());

        // 512 columns: same boundary behavior.
        let wide_row = vec![vec!["x".to_string(); MAX_TABLE_COLS]];
        assert!(paste_grid_into_table(
            1,
            MAX_TABLE_COLS,
            &wide_row,
            &vec![10.0; MAX_TABLE_COLS],
            &[10.0],
            0,
            MAX_TABLE_COLS - 1,
            &rows(&[&["y"]]),
            1000.0,
            100.0
        )
        .is_ok());
        assert!(paste_grid_into_table(
            1,
            MAX_TABLE_COLS,
            &wide_row,
            &vec![10.0; MAX_TABLE_COLS],
            &[10.0],
            0,
            MAX_TABLE_COLS - 1,
            &rows(&[&["y", "z"]]),
            1000.0,
            100.0
        )
        .is_err());
        assert!(paste_grid_into_table(
            1,
            1,
            &one_row,
            &[10.0],
            &[10.0],
            0,
            MAX_TABLE_COLS,
            &rows(&[&["y"]]),
            100.0,
            10.0
        )
        .is_err());

        // An existing grid larger than the limit is rejected as well.
        let too_tall = vec![vec!["x".to_string()]; MAX_TABLE_ROWS + 1];
        assert!(paste_grid_into_table(
            1,
            1,
            &too_tall,
            &[10.0],
            &[10.0],
            0,
            0,
            &rows(&[&["y"]]),
            100.0,
            10.0
        )
        .is_err());
    }

    #[test]
    fn paste_repairs_invalid_frame_and_track_inputs() {
        let result = paste_grid_into_table(
            2,
            2,
            &rows(&[&["a", "b"], &["c", "d"]]),
            &[f32::NAN, -5.0],
            &[0.0],
            1,
            1,
            &rows(&[&["p", "q"]]),
            f32::NAN,
            f32::INFINITY,
        )
        .unwrap();
        // One pasted row at row 1 does not grow the 2-row table; two pasted columns at column 1
        // grow it to 3 columns.
        assert_eq!(result.rows, 2);
        assert_eq!(result.cols, 3);
        assert_eq!(result.cells, rows(&[&["a", "b", ""], &["c", "p", "q"]]));
        assert_eq!(result.col_widths.len(), 3);
        assert_eq!(result.row_heights.len(), 2);
        for value in result.col_widths.iter().chain(result.row_heights.iter()) {
            assert!(value.is_finite() && *value > 0.0, "invalid track {}", value);
        }
        // With an unusable frame, missing/invalid old tracks receive the default (80/24), and the
        // old usable total (2 * default) is preserved across the new grid.
        let width_sum: f32 = result.col_widths.iter().sum();
        let height_sum: f32 = result.row_heights.iter().sum();
        assert!(
            approx(width_sum, 2.0 * DEFAULT_COL_WIDTH_PT),
            "widths: {:?}",
            result.col_widths
        );
        assert!(
            approx(height_sum, 2.0 * DEFAULT_ROW_HEIGHT_PT),
            "heights: {:?}",
            result.row_heights
        );
    }

    // ---- merges ------------------------------------------------------------

    #[test]
    fn normalize_merges_clamps_drops_and_resolves_overlaps_deterministically() {
        let merges = vec![
            MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2,
            },
            MergedCell {
                row: 1,
                col: 1,
                row_span: 2,
                col_span: 2,
            }, // overlaps; same area; earlier wins
            MergedCell {
                row: 3,
                col: 3,
                row_span: 9,
                col_span: 9,
            }, // clamps to 1x1 -> dropped
            MergedCell {
                row: 0,
                col: 2,
                row_span: 1,
                col_span: 2,
            }, // retained (top-right)
            MergedCell {
                row: 8,
                col: 0,
                row_span: 2,
                col_span: 2,
            }, // origin outside -> dropped
            MergedCell {
                row: 3,
                col: 0,
                row_span: 0,
                col_span: 2,
            }, // 0 span clamps to 1 -> 1x2
        ];
        let normalized = normalize_merges(4, 4, &merges);
        assert_eq!(
            normalized,
            vec![
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 2,
                    col_span: 2
                },
                MergedCell {
                    row: 0,
                    col: 2,
                    row_span: 1,
                    col_span: 2
                },
                MergedCell {
                    row: 3,
                    col: 0,
                    row_span: 1,
                    col_span: 2
                },
            ]
        );
        // Idempotent and sorted.
        assert_eq!(normalize_merges(4, 4, &normalized), normalized);
        assert!(normalize_merges(0, 4, &merges).is_empty());
        assert!(normalize_merges(4, 0, &merges).is_empty());
    }

    #[test]
    fn normalize_merges_prefers_larger_area_and_ties_break_by_input_order() {
        let larger_later = vec![
            MergedCell {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 2,
            },
            MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2,
            },
        ];
        assert_eq!(
            normalize_merges(3, 3, &larger_later),
            vec![MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2
            }]
        );
        let equal_first = vec![
            MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2,
            },
            MergedCell {
                row: 1,
                col: 1,
                row_span: 2,
                col_span: 2,
            },
        ];
        assert_eq!(
            normalize_merges(3, 3, &equal_first),
            vec![MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2
            }]
        );
    }

    #[test]
    fn visible_cells_cover_merges_and_skip_covered_cells_in_row_major_order() {
        let merges = vec![MergedCell {
            row: 0,
            col: 0,
            row_span: 2,
            col_span: 2,
        }];
        let visible = visible_cells(3, 3, &merges);
        assert_eq!(
            visible,
            vec![
                CellRect {
                    row: 0,
                    col: 0,
                    row_span: 2,
                    col_span: 2
                },
                CellRect {
                    row: 0,
                    col: 2,
                    row_span: 1,
                    col_span: 1
                },
                CellRect {
                    row: 1,
                    col: 2,
                    row_span: 1,
                    col_span: 1
                },
                CellRect {
                    row: 2,
                    col: 0,
                    row_span: 1,
                    col_span: 1
                },
                CellRect {
                    row: 2,
                    col: 1,
                    row_span: 1,
                    col_span: 1
                },
                CellRect {
                    row: 2,
                    col: 2,
                    row_span: 1,
                    col_span: 1
                },
            ]
        );
        // No merges -> every cell is a 1x1 rect in row-major order.
        let plain = visible_cells(2, 2, &[]);
        assert_eq!(plain.len(), 4);
        assert_eq!(
            plain[0],
            CellRect {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 1
            }
        );
        assert_eq!(
            plain[3],
            CellRect {
                row: 1,
                col: 1,
                row_span: 1,
                col_span: 1
            }
        );
        assert!(visible_cells(0, 3, &merges).is_empty());
        // Invalid/overlapping merges are normalized first, so geometry stays non-overlapping.
        let overlapping = visible_cells(
            2,
            2,
            &[
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 2,
                    col_span: 2,
                },
                MergedCell {
                    row: 1,
                    col: 1,
                    row_span: 2,
                    col_span: 2,
                },
            ],
        );
        assert_eq!(
            overlapping,
            vec![CellRect {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2
            }]
        );
        let covered: usize = overlapping.iter().map(|r| r.row_span * r.col_span).sum();
        assert_eq!(covered, 4);
    }

    #[test]
    fn cell_span_at_finds_merge_rectangles_and_out_of_bounds_is_none() {
        let merges = vec![MergedCell {
            row: 1,
            col: 1,
            row_span: 2,
            col_span: 2,
        }];
        let merge_rect = CellRect {
            row: 1,
            col: 1,
            row_span: 2,
            col_span: 2,
        };
        assert_eq!(cell_span_at(3, 3, &merges, 1, 1), Some(merge_rect));
        assert_eq!(cell_span_at(3, 3, &merges, 2, 2), Some(merge_rect));
        assert_eq!(
            cell_span_at(3, 3, &merges, 0, 0),
            Some(CellRect {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 1
            })
        );
        assert_eq!(cell_span_at(3, 3, &merges, 3, 0), None);
        assert_eq!(cell_span_at(3, 3, &merges, 0, 3), None);
        assert_eq!(cell_span_at(0, 3, &merges, 0, 0), None);
        // Unnormalized input is clamped first.
        let clamped = cell_span_at(
            2,
            2,
            &[MergedCell {
                row: 1,
                col: 1,
                row_span: 9,
                col_span: 9,
            }],
            1,
            1,
        );
        assert_eq!(
            clamped,
            Some(CellRect {
                row: 1,
                col: 1,
                row_span: 1,
                col_span: 1
            })
        );
    }

    #[test]
    fn merge_range_normalizes_removes_overlaps_and_handles_no_ops() {
        let empty: Vec<MergedCell> = Vec::new();
        let merged = merge_range(3, 3, &empty, 0, 0, 1, 1);
        assert_eq!(
            merged,
            vec![MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2
            }]
        );

        // Reversed coordinates normalize to the same rectangle.
        assert_eq!(merge_range(3, 3, &empty, 1, 1, 0, 0), merged);

        // Overlapping merges are removed entirely; non-overlapping ones remain.
        let existing = vec![MergedCell {
            row: 0,
            col: 0,
            row_span: 2,
            col_span: 2,
        }];
        let updated = merge_range(4, 4, &existing, 1, 1, 2, 2);
        assert_eq!(
            updated,
            vec![MergedCell {
                row: 1,
                col: 1,
                row_span: 2,
                col_span: 2
            }]
        );
        // A merge that does not overlap is retained; invalid 1x1 entries are dropped.
        let retained = merge_range(
            4,
            4,
            &[
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 2,
                    col_span: 2,
                },
                MergedCell {
                    row: 2,
                    col: 2,
                    row_span: 1,
                    col_span: 1,
                },
            ],
            2,
            0,
            2,
            1,
        );
        assert_eq!(
            retained,
            vec![
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 2,
                    col_span: 2
                },
                MergedCell {
                    row: 2,
                    col: 0,
                    row_span: 1,
                    col_span: 2
                },
            ]
        );

        // A 1x1 range inserts no merge. On an unmerged cell it is a no-op; on a merged cell it
        // removes the covering merge (equivalent to splitting that cell).
        let existing_merge = vec![MergedCell {
            row: 0,
            col: 0,
            row_span: 2,
            col_span: 2,
        }];
        assert_eq!(
            merge_range(3, 3, &existing_merge, 2, 2, 2, 2),
            existing_merge
        );
        assert!(merge_range(3, 3, &existing_merge, 1, 1, 1, 1).is_empty());
        // An out-of-range start is a no-op; an out-of-range end clamps.
        assert_eq!(
            merge_range(3, 3, &existing_merge, 5, 0, 5, 2),
            existing_merge
        );
        assert_eq!(
            merge_range(3, 3, &empty, 2, 2, 99, 99),
            Vec::<MergedCell>::new()
        );
        assert_eq!(
            merge_range(3, 3, &empty, 1, 1, 99, 99),
            vec![MergedCell {
                row: 1,
                col: 1,
                row_span: 2,
                col_span: 2
            }]
        );
    }

    #[test]
    fn merge_range_cells_clears_interior_cells_and_preserves_outside_content() {
        let cells = rows(&[&["a", "b", "c"], &["d", "e", "f"], &["g", "h", "i"]]);
        let (merged_cells, merges) = merge_range_cells(3, 3, &cells, &[], 0, 0, 1, 1);
        assert_eq!(
            merged_cells,
            rows(&[&["a", "", "c"], &["", "", "f"], &["g", "h", "i"]])
        );
        assert_eq!(
            merges,
            vec![MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2
            }]
        );

        // A 1x1 range on an unmerged cell inserts no merge and changes nothing.
        let (noop_cells, noop_merges) = merge_range_cells(3, 3, &cells, &merges, 2, 2, 2, 2);
        assert_eq!(noop_cells, cells);
        assert_eq!(noop_merges, merges);
        // A 1x1 range on a merged cell removes the merge; cells are left as supplied.
        let (split_cells, split_merges) =
            merge_range_cells(3, 3, &merged_cells, &merges, 1, 1, 1, 1);
        assert_eq!(split_cells, merged_cells);
        assert!(split_merges.is_empty());
    }

    #[test]
    fn split_cell_removes_the_covering_merge_only() {
        let merges = vec![
            MergedCell {
                row: 0,
                col: 0,
                row_span: 2,
                col_span: 2,
            },
            MergedCell {
                row: 2,
                col: 0,
                row_span: 1,
                col_span: 2,
            },
        ];
        let (after, removed) = split_cell(3, 3, &merges, 1, 1);
        assert!(removed);
        assert_eq!(
            after,
            vec![MergedCell {
                row: 2,
                col: 0,
                row_span: 1,
                col_span: 2
            }]
        );

        let (after, removed) = split_cell(3, 3, &merges, 0, 0);
        assert!(removed);
        assert_eq!(
            after,
            vec![MergedCell {
                row: 2,
                col: 0,
                row_span: 1,
                col_span: 2
            }]
        );

        let (unchanged, removed) = split_cell(3, 3, &merges, 1, 2);
        assert!(!removed);
        assert_eq!(unchanged, merges);

        let (unchanged, removed) = split_cell(3, 3, &merges, 9, 9);
        assert!(!removed);
        assert_eq!(unchanged, merges);

        // Invalid/overlapping input is normalized even when nothing is removed.
        let (normalized, removed) = split_cell(
            2,
            2,
            &[
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 2,
                    col_span: 2,
                },
                MergedCell {
                    row: 1,
                    col: 1,
                    row_span: 2,
                    col_span: 2,
                },
            ],
            0,
            1,
        );
        assert!(removed);
        assert!(normalized.is_empty());
    }

    // ---- formatting --------------------------------------------------------

    #[test]
    fn format_serde_defaults_and_roundtrip() {
        let default_format: TableCellFormat = serde_json::from_str("{}").unwrap();
        assert!(format_is_default(&default_format));
        assert_eq!(default_format.align, None);
        let partial: TableCellFormat =
            serde_json::from_str(r#"{"bold":true,"align":"Center","fill":[1,2,3,255]}"#).unwrap();
        assert!(partial.bold);
        assert!(!partial.italic);
        assert_eq!(partial.align, Some(TableCellAlign::Center));
        assert_eq!(partial.fill, Some([1, 2, 3, 255]));
        let json = serde_json::to_string(&partial).unwrap();
        let back: TableCellFormat = serde_json::from_str(&json).unwrap();
        assert_eq!(back, partial);

        let entry: TableCellFormatEntry =
            serde_json::from_str(r#"{"row":2,"col":3,"format":{"italic":true}}"#).unwrap();
        assert_eq!(entry.row, 2);
        assert_eq!(entry.col, 3);
        assert!(entry.format.italic);
        let empty_entry: TableCellFormatEntry = serde_json::from_str("{}").unwrap();
        assert!(format_is_default(&empty_entry.format));

        let merge: MergedCell = serde_json::from_str(r#"{"row":1,"col":2,"row_span":3}"#).unwrap();
        assert_eq!(
            merge,
            MergedCell {
                row: 1,
                col: 2,
                row_span: 3,
                col_span: 1
            }
        );
        let empty_merge: MergedCell = serde_json::from_str("{}").unwrap();
        assert_eq!(
            empty_merge,
            MergedCell {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 1
            }
        );
        let round: MergedCell =
            serde_json::from_str(&serde_json::to_string(&merge).unwrap()).unwrap();
        assert_eq!(round, merge);
    }

    #[test]
    fn normalize_cell_formats_drops_stale_defaults_dedupes_and_sorts() {
        let bold = TableCellFormat {
            bold: true,
            ..Default::default()
        };
        let italic = TableCellFormat {
            italic: true,
            ..Default::default()
        };
        let entries = vec![
            TableCellFormatEntry {
                row: 2,
                col: 1,
                format: bold.clone(),
            },
            TableCellFormatEntry {
                row: 0,
                col: 1,
                format: italic.clone(),
            },
            TableCellFormatEntry {
                row: 0,
                col: 1,
                format: bold.clone(),
            }, // last wins
            TableCellFormatEntry {
                row: 1,
                col: 0,
                format: TableCellFormat::default(),
            },
            TableCellFormatEntry {
                row: 9,
                col: 9,
                format: bold.clone(),
            },
            TableCellFormatEntry {
                row: 1,
                col: 1,
                format: italic.clone(),
            },
        ];
        let normalized = normalize_cell_formats(3, 3, &entries);
        assert_eq!(
            normalized,
            vec![
                TableCellFormatEntry {
                    row: 0,
                    col: 1,
                    format: bold.clone()
                },
                TableCellFormatEntry {
                    row: 1,
                    col: 1,
                    format: italic.clone()
                },
                TableCellFormatEntry {
                    row: 2,
                    col: 1,
                    format: bold
                },
            ]
        );
        assert!(normalize_cell_formats(0, 3, &entries).is_empty());
        assert!(normalize_cell_formats(3, 0, &entries).is_empty());
    }

    #[test]
    fn apply_format_range_overwrites_counts_changes_and_drops_defaults() {
        let bold = TableCellFormat {
            bold: true,
            ..Default::default()
        };
        let mut entries: Vec<TableCellFormatEntry> = Vec::new();
        let changed = apply_format_to_range(&mut entries, 3, 3, 0, 0, 1, 1, bold.clone());
        assert_eq!(changed, 4);
        assert_eq!(entries.len(), 4);
        assert!(entries.iter().all(|entry| entry.format.bold));
        assert!(entries.iter().all(|entry| entry.row < 2 && entry.col < 2));
        assert_eq!(format_at(&entries, 0, 0), bold);
        assert!(format_is_default(&format_at(&entries, 2, 2)));

        // Applying the same format again changes nothing.
        assert_eq!(
            apply_format_to_range(&mut entries, 3, 3, 0, 0, 1, 1, bold.clone()),
            0
        );
        assert_eq!(entries.len(), 4);

        // A different format overwrites (not merges with) the old format in the sub-range.
        let fill = TableCellFormat {
            fill: Some([200, 220, 255, 255]),
            align: Some(TableCellAlign::Right),
            ..Default::default()
        };
        let changed = apply_format_to_range(&mut entries, 3, 3, 0, 0, 0, 1, fill.clone());
        assert_eq!(changed, 2);
        assert_eq!(format_at(&entries, 0, 0), fill);
        assert!(!format_at(&entries, 0, 0).bold);
        assert!(format_at(&entries, 1, 0).bold);
        assert_eq!(entries.len(), 4);

        // Applying the default format clears the range and drops the cells that changed.
        let changed =
            apply_format_to_range(&mut entries, 3, 3, 0, 0, 0, 1, TableCellFormat::default());
        assert_eq!(changed, 2);
        assert!(format_is_default(&format_at(&entries, 0, 0)));
        assert!(format_at(&entries, 1, 0).bold);
        assert_eq!(entries.len(), 2);

        // A pre-existing default entry is never stored and is not reported as a change.
        entries.push(TableCellFormatEntry {
            row: 2,
            col: 2,
            format: TableCellFormat::default(),
        });
        let changed =
            apply_format_to_range(&mut entries, 3, 3, 2, 2, 2, 2, TableCellFormat::default());
        assert_eq!(changed, 0);
        assert!(entries
            .iter()
            .all(|entry| !format_is_default(&entry.format)));
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn clear_format_range_and_clear_formats_for_cells_report_distinct_changed_cells() {
        let bold = TableCellFormat {
            bold: true,
            ..Default::default()
        };
        let mut entries = vec![
            TableCellFormatEntry {
                row: 0,
                col: 0,
                format: bold.clone(),
            },
            TableCellFormatEntry {
                row: 0,
                col: 1,
                format: bold.clone(),
            },
            TableCellFormatEntry {
                row: 1,
                col: 0,
                format: bold.clone(),
            },
            TableCellFormatEntry {
                row: 2,
                col: 2,
                format: bold.clone(),
            },
        ];
        let changed = clear_format_range(&mut entries, 3, 3, 0, 0, 1, 0);
        assert_eq!(changed, 2);
        assert_eq!(format_at(&entries, 0, 0), TableCellFormat::default());
        assert!(format_at(&entries, 0, 1).bold);
        assert!(format_at(&entries, 2, 2).bold);
        assert_eq!(entries.len(), 2);

        // Out-of-range coordinates are no-ops; reversing endpoints normalizes.
        assert_eq!(clear_format_range(&mut entries, 3, 3, 5, 5, 6, 6), 0);
        assert_eq!(clear_format_range(&mut entries, 3, 3, 2, 2, 0, 0), 2);
        assert!(entries.is_empty());

        // Explicit cell list: only listed cells are cleared; duplicates count once.
        let mut entries = vec![
            TableCellFormatEntry {
                row: 0,
                col: 0,
                format: bold.clone(),
            },
            TableCellFormatEntry {
                row: 0,
                col: 1,
                format: bold.clone(),
            },
            TableCellFormatEntry {
                row: 1,
                col: 1,
                format: bold.clone(),
            },
        ];
        let changed = clear_formats_for_cells(&mut entries, &[(0, 1), (0, 1), (9, 9)]);
        assert_eq!(changed, 1);
        assert!(format_at(&entries, 0, 0).bold);
        assert!(format_is_default(&format_at(&entries, 0, 1)));
        assert!(format_at(&entries, 1, 1).bold);
        assert_eq!(entries.len(), 2);
        assert_eq!(clear_formats_for_cells(&mut entries, &[]), 0);
    }

    #[test]
    fn apply_format_range_normalizes_coordinates_and_drops_out_of_bounds_entries() {
        let italic = TableCellFormat {
            italic: true,
            ..Default::default()
        };
        let mut entries = vec![
            TableCellFormatEntry {
                row: 7,
                col: 0,
                format: italic.clone(),
            },
            TableCellFormatEntry {
                row: 2,
                col: 2,
                format: italic.clone(),
            },
        ];
        let changed = apply_format_to_range(&mut entries, 3, 3, 2, 2, 0, 0, italic.clone());
        // 3x3 range: (2,2) already had the same italic format (unchanged); the other 8 changed.
        assert_eq!(changed, 8);
        assert_eq!(entries.len(), 9);
        assert!(entries.iter().all(|entry| entry.row < 3 && entry.col < 3));
        assert!(format_at(&entries, 2, 2).italic);
        assert!(format_at(&entries, 0, 0).italic);
        assert!(format_at(&entries, 1, 1).italic);

        // Out-of-range range: no-op and no report.
        assert_eq!(
            apply_format_to_range(&mut entries, 3, 3, 4, 4, 5, 5, italic),
            0
        );
    }

    // ---- auto-fit ----------------------------------------------------------

    #[test]
    fn auto_fit_columns_uses_widest_cell_plus_padding_and_clamps() {
        let cells = rows(&[&["abc", "de"], &["a", "fgh"]]);
        let widths = auto_fit_columns(&cells, 2, 2, 4.0, 20.0, 100.0, &measure_chars);
        // col0 max(18, 6) + 8 = 26; col1 max(12, 18) + 8 = 26.
        assert_eq!(widths, vec![26.0, 26.0]);

        let clamped_min = auto_fit_columns(&cells, 2, 2, 4.0, 40.0, 100.0, &measure_chars);
        assert_eq!(clamped_min, vec![40.0, 40.0]);
        let clamped_max = auto_fit_columns(&cells, 2, 2, 4.0, 20.0, 20.0, &measure_chars);
        assert_eq!(clamped_max, vec![20.0, 20.0]);

        // Empty cells still get padding, then the minimum.
        let empty = rows(&[&["", "x"]]);
        assert_eq!(
            auto_fit_columns(&empty, 1, 2, 4.0, 20.0, 100.0, &measure_chars),
            vec![20.0, 20.0]
        );
        // Missing rows/columns count as empty.
        assert_eq!(
            auto_fit_columns(&[], 2, 2, 4.0, 10.0, 100.0, &measure_chars),
            vec![10.0, 10.0]
        );
        assert!(auto_fit_columns(&empty, 1, 0, 4.0, 10.0, 100.0, &measure_chars).is_empty());
    }

    #[test]
    fn auto_fit_columns_is_finite_positive_for_invalid_inputs_and_unicode() {
        let cells = rows(&[&["ok", "bad", "inf", "日本語"]]);
        let measure = |text: &str| match text {
            "bad" => f32::NAN,
            "inf" => f32::INFINITY,
            other => measure_chars(other),
        };
        let widths = auto_fit_columns(&cells, 1, 4, f32::NAN, f32::NAN, f32::NAN, &measure);
        assert_eq!(widths.len(), 4);
        assert!(
            widths.iter().all(|w| w.is_finite() && *w > 0.0),
            "{:?}",
            widths
        );
        // "ok" = 12, "bad"/"inf" sanitize to 0 -> fallback 1.0, "日本語" = 18.
        assert_eq!(widths[0], 12.0);
        assert_eq!(widths[1], MIN_TRACK_PT);
        assert_eq!(widths[2], MIN_TRACK_PT);
        assert_eq!(widths[3], 18.0);

        // min > max: min wins; zero max still yields a positive track.
        assert_eq!(
            auto_fit_columns(&cells, 1, 1, 4.0, 50.0, 10.0, &measure),
            vec![50.0]
        );
        let zero_max = auto_fit_columns(&rows(&[&[""]]), 1, 1, 0.0, 0.0, 0.0, &measure);
        assert_eq!(zero_max, vec![MIN_TRACK_PT]);
    }

    #[test]
    fn auto_fit_rows_uses_wrapping_line_count_plus_vertical_padding() {
        let cells = rows(&[&["abc"]]);
        // Single line: 1 * 14 + 4 (vertical total) = 18.
        let heights = auto_fit_rows(
            &cells,
            1,
            1,
            &[100.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(heights, vec![18.0]);

        // Column width 50 -> wrap width 42; every character is 6 pt -> 7 chars fit per line.
        let long = rows(&[&["abcdefghij"]]);
        let heights = auto_fit_rows(&long, 1, 1, &[50.0], 4.0, 14.0, 5.0, 100.0, &measure_chars);
        assert_eq!(heights, vec![2.0 * 14.0 + 4.0]);

        // Multiple cells: the row takes the maximum wrapped line count.
        let mixed = rows(&[&["abcdefghij", "short"], &["a", "b"]]);
        let heights = auto_fit_rows(
            &mixed,
            2,
            2,
            &[50.0, 100.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(heights, vec![32.0, 18.0]);
    }

    #[test]
    fn auto_fit_rows_handles_empty_cells_newlines_unicode_and_clamps() {
        // Empty text counts as one line.
        let empty = rows(&[&[""]]);
        let heights = auto_fit_rows(
            &empty,
            1,
            1,
            &[100.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(heights, vec![18.0]);

        // Explicit newlines (including blank paragraphs) count as lines.
        let lines = rows(&[&["a\nb"], &["a\n\nb"]]);
        let heights = auto_fit_rows(
            &lines,
            2,
            1,
            &[100.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(heights, vec![32.0, 46.0]);

        // Unicode is measured/wrapped through the callback; "日本語" is 3 chars -> 18 pt, fits.
        let unicode = rows(&[&["日本語"]]);
        let heights = auto_fit_rows(
            &unicode,
            1,
            1,
            &[100.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(heights, vec![18.0]);

        // min/max clamps.
        let min_clamped = auto_fit_rows(
            &empty,
            1,
            1,
            &[100.0],
            4.0,
            14.0,
            40.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(min_clamped, vec![40.0]);
        let max_clamped =
            auto_fit_rows(&lines, 2, 1, &[100.0], 4.0, 14.0, 5.0, 20.0, &measure_chars);
        assert_eq!(max_clamped, vec![20.0, 20.0]);

        // Missing column widths fall back to the default width; rows with no columns still get
        // one line of height.
        let no_cols = auto_fit_rows(&empty, 1, 0, &[], 4.0, 14.0, 5.0, 100.0, &measure_chars);
        assert_eq!(no_cols, vec![18.0]);
        let default_width = rows(&[&["abcdefghij"]]);
        let with_default = auto_fit_rows(
            &default_width,
            1,
            1,
            &[f32::NAN],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars,
        );
        // 80 - 8 = 72 wrap width -> 12 chars per line -> one line.
        assert_eq!(with_default, vec![18.0]);
        assert!(auto_fit_rows(
            &default_width,
            0,
            1,
            &[100.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars
        )
        .is_empty());
    }

    #[test]
    fn auto_fit_rows_is_finite_positive_for_invalid_inputs_and_supports_style_variant() {
        let cells = rows(&[&["abc", "defgh"]]);
        let measure = |text: &str| {
            if text == "abc" {
                f32::NAN
            } else {
                measure_chars(text)
            }
        };
        let heights = auto_fit_rows(
            &cells,
            1,
            2,
            &[f32::NAN, f32::INFINITY],
            f32::NAN,
            f32::NAN,
            f32::NAN,
            f32::NAN,
            &measure,
        );
        assert_eq!(heights.len(), 1);
        assert!(heights[0].is_finite() && heights[0] > 0.0, "{:?}", heights);

        let none = auto_fit_rows(
            &cells,
            1,
            2,
            &[100.0, 100.0],
            0.0,
            0.0,
            0.0,
            0.0,
            &measure_chars,
        );
        assert_eq!(none, vec![MIN_TRACK_PT]);

        // Styled variant: explicit 20pt font with 1.0 line-height factor -> 20 + 4 = 24.
        let styled = auto_fit_rows_with_style(
            &rows(&[&["short"]]),
            1,
            1,
            &[100.0],
            4.0,
            20.0,
            1.0,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(styled, vec![24.0]);
        // The line_height_pt form with 13.75 gives the same height as 11 * 1.25.
        let via_pt = auto_fit_rows(
            &rows(&[&["short"]]),
            1,
            1,
            &[100.0],
            4.0,
            13.75,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(via_pt, vec![13.75 + 4.0]);
        assert_eq!(styled, vec![24.0]);
        assert_eq!(via_pt, vec![17.75]);
    }

    // ---- persisted content-driven auto-fit mode ----------------------------

    fn auto_table_element(
        rows_n: usize,
        cols_n: usize,
        cells: Vec<Vec<String>>,
        col_widths: Vec<f32>,
        row_heights: Vec<f32>,
        padding_pt: f32,
    ) -> LayoutElement {
        let height = row_heights.iter().sum::<f32>().max(1.0);
        let width = col_widths.iter().sum::<f32>().max(1.0);
        LayoutElement {
            id: 1,
            name: "Auto table".to_string(),
            x: 0.0,
            y: 0.0,
            width,
            height,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: rows_n,
                cols: cols_n,
                cells,
                col_widths,
                row_heights,
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: padding_pt,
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

    fn auto_table_row_heights(elem: &LayoutElement) -> Vec<f32> {
        match &elem.payload {
            ElementPayload::Table { row_heights, .. } => row_heights.clone(),
            _ => panic!("expected table"),
        }
    }

    #[test]
    fn auto_fit_rows_with_merges_uses_spanning_width_and_ignores_covered_cells() {
        // 10 chars at 6 pt each = 60 pt. A 50 pt column leaves 42 pt for wrapping (2 lines),
        // while a horizontal span over both 50 pt columns leaves 92 pt (1 line).
        let cells = rows(&[&["abcdefghij", ""]]);
        let plain = auto_fit_rows(
            &cells,
            1,
            2,
            &[50.0, 50.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &measure_chars,
        );
        assert_eq!(plain, vec![32.0]);
        let merged = auto_fit_rows_with_merges(
            &cells,
            1,
            2,
            &[50.0, 50.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &[merge(0, 0, 1, 2)],
            &measure_chars,
        );
        assert_eq!(merged, vec![18.0]);

        // Stale text in a covered cell must not make the row taller.
        let stale = rows(&[&["a", "abcdefghij"]]);
        let heights = auto_fit_rows_with_merges(
            &stale,
            1,
            2,
            &[50.0, 50.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &[merge(0, 0, 1, 2)],
            &measure_chars,
        );
        assert_eq!(heights, vec![18.0]);

        // With no merges the new function is identical to the historical auto-fit.
        assert_eq!(
            auto_fit_rows_with_merges(
                &stale,
                1,
                2,
                &[50.0, 50.0],
                4.0,
                14.0,
                5.0,
                100.0,
                &[],
                &measure_chars
            ),
            auto_fit_rows(
                &stale,
                1,
                2,
                &[50.0, 50.0],
                4.0,
                14.0,
                5.0,
                100.0,
                &measure_chars
            )
        );
    }

    #[test]
    fn auto_fit_rows_with_merges_spreads_vertical_span_requirement_across_rows() {
        // 26 chars at 7 chars/line = 4 lines * 14 pt + 4 pt = 60 pt; each row alone needs 18 pt.
        let cells = rows(&[&["abcdefghijklmnopqrstuvwxyz"], &[""]]);
        let heights = auto_fit_rows_with_merges(
            &cells,
            2,
            1,
            &[50.0],
            4.0,
            14.0,
            5.0,
            100.0,
            &[merge(0, 0, 2, 1)],
            &measure_chars,
        );
        assert!(
            heights.iter().all(|height| *height >= 18.0 - 0.01),
            "{heights:?}"
        );
        assert!(approx(heights.iter().sum::<f32>(), 60.0), "{heights:?}");

        // Per-row maximum still clamps the spanned total to the rows' combined room (2 * 40).
        let capped = auto_fit_rows_with_merges(
            &cells,
            2,
            1,
            &[50.0],
            4.0,
            14.0,
            5.0,
            40.0,
            &[merge(0, 0, 2, 1)],
            &measure_chars,
        );
        assert!(
            capped.iter().all(|height| *height <= 40.0 + 0.01),
            "{capped:?}"
        );
        assert!(approx(capped.iter().sum::<f32>(), 40.0), "{capped:?}");
    }

    #[test]
    fn auto_mode_enable_grows_shrinks_and_disable_freezes_heights() {
        let cells = rows(&[&["short"]]);
        let mut elem = auto_table_element(1, 1, cells, vec![100.0], vec![10.0], 4.0);
        // A legacy table is never recalculated by the generic refresh.
        assert!(!refresh_auto_fit_row_heights(&mut elem));
        assert_eq!(auto_table_row_heights(&elem), vec![10.0]);
        assert_eq!(elem.height, 10.0);
        assert_eq!(effective_table_row_heights(&elem), vec![10.0]);

        // Enabling immediately grows the short stored row to its content height.
        assert!(set_table_auto_row_heights(&mut elem, true));
        let enabled = auto_table_row_heights(&elem);
        assert!(enabled[0] > 10.0, "{enabled:?}");
        assert!(approx(elem.height, enabled.iter().sum::<f32>()));
        assert!(approx(effective_table_row_heights(&elem)[0], enabled[0]));
        // Re-enabling and re-refreshing are no-ops.
        assert!(!set_table_auto_row_heights(&mut elem, true));
        assert!(!refresh_auto_fit_row_heights(&mut elem));

        // Content edits grow and shrink the row and frame height (the edit paths call refresh).
        if let ElementPayload::Table { cells, .. } = &mut elem.payload {
            cells[0][0] = "x".repeat(100);
        }
        assert!(refresh_auto_fit_row_heights(&mut elem));
        let grown = auto_table_row_heights(&elem);
        assert!(grown[0] > enabled[0], "{grown:?}");
        assert!(approx(elem.height, grown.iter().sum::<f32>()));
        if let ElementPayload::Table { cells, .. } = &mut elem.payload {
            cells[0][0] = "short".to_string();
        }
        assert!(refresh_auto_fit_row_heights(&mut elem));
        let shrunk = auto_table_row_heights(&elem);
        assert!(approx(shrunk[0], enabled[0]), "{shrunk:?}");
        assert!(approx(elem.height, enabled.iter().sum::<f32>()));

        // Disabling keeps the current heights and stops recalculation.
        let before_disable = shrunk.clone();
        assert!(set_table_auto_row_heights(&mut elem, false));
        if let ElementPayload::Table { cells, .. } = &mut elem.payload {
            cells[0][0] = "x".repeat(100);
        }
        assert!(!refresh_auto_fit_row_heights(&mut elem));
        assert_eq!(auto_table_row_heights(&elem), before_disable);
        assert_eq!(effective_table_row_heights(&elem), before_disable);
        assert!(!set_table_auto_row_heights(&mut elem, false));
    }

    #[test]
    fn auto_mode_minimum_newline_unicode_and_merged_width() {
        // Empty text with zero padding: one 13.75 pt line, clamped to the 16 pt minimum.
        let mut empty = auto_table_element(1, 1, rows(&[&[""]]), vec![100.0], vec![5.0], 0.0);
        assert!(set_table_auto_row_heights(&mut empty, true));
        assert_eq!(
            auto_table_row_heights(&empty),
            vec![AUTO_FIT_TABLE_MIN_ROW_HEIGHT_PT]
        );

        // Explicit newlines and Unicode text (Japanese glyphs) count one wrapped line each here.
        let cells = rows(&[&["a\nb"], &["日本語"]]);
        let mut multiline = auto_table_element(2, 1, cells, vec![100.0], vec![5.0, 5.0], 4.0);
        assert!(set_table_auto_row_heights(&mut multiline, true));
        let heights = auto_table_row_heights(&multiline);
        assert!(approx(heights[0], 2.0 * 13.75 + 4.0), "{heights:?}");
        assert!(approx(heights[1], 13.75 + 4.0), "{heights:?}");
        assert!(approx(multiline.height, heights.iter().sum::<f32>()));

        // A horizontal merge widens wrapping: the 10-char cell fits on one line across two 50 pt
        // columns, so refresh shrinks a stored 32 pt row to 17.75 pt.
        let mut merged = auto_table_element(
            1,
            2,
            rows(&[&["abcdefghij", ""]]),
            vec![50.0, 50.0],
            vec![32.0],
            4.0,
        );
        if let ElementPayload::Table {
            auto_row_heights,
            merged_cells,
            ..
        } = &mut merged.payload
        {
            *auto_row_heights = true;
            *merged_cells = vec![merge(0, 0, 1, 2)];
        }
        let effective = effective_table_row_heights(&merged);
        assert!(approx(effective[0], 13.75 + 4.0), "{effective:?}");
        assert!(refresh_auto_fit_row_heights(&mut merged));
        assert!(approx(auto_table_row_heights(&merged)[0], 13.75 + 4.0));
    }

    // ---- row-level page pagination -----------------------------------------

    fn merge(row: usize, col: usize, row_span: usize, col_span: usize) -> MergedCell {
        MergedCell {
            row,
            col,
            row_span,
            col_span,
        }
    }

    fn format_entry(row: usize, col: usize, format: TableCellFormat) -> TableCellFormatEntry {
        TableCellFormatEntry { row, col, format }
    }

    #[test]
    fn plan_table_split_keeps_a_fitting_table_as_one_fragment() {
        let plan = plan_table_split(3, &[20.0, 20.0, 20.0], &[], 1, 60.0, 100.0);
        assert_eq!(plan.fragments.len(), 1);
        assert_eq!(plan.fragments[0].source_rows, vec![0, 1, 2]);
        assert_eq!(plan.fragments[0].header_rows, 1);
        assert!(approx(plan.fragments[0].height_pt, 60.0));
        assert!(plan.warnings.is_empty());
    }

    #[test]
    fn plan_table_split_repeats_leading_header_rows_on_each_continuation() {
        let plan = plan_table_split(6, &[20.0; 6], &[], 2, 100.0, 60.0);
        assert_eq!(plan.fragments.len(), 2);
        assert_eq!(plan.fragments[0].source_rows, vec![0, 1, 2, 3, 4]);
        assert_eq!(plan.fragments[0].header_rows, 2);
        assert!(approx(plan.fragments[0].height_pt, 100.0));
        assert_eq!(plan.fragments[1].source_rows, vec![0, 1, 5]);
        assert_eq!(plan.fragments[1].header_rows, 2);
        assert!(approx(plan.fragments[1].height_pt, 60.0));

        // Every body row appears exactly once, in source order; header rows repeat.
        let body: Vec<usize> = plan
            .fragments
            .iter()
            .flat_map(|fragment| {
                fragment
                    .source_rows
                    .iter()
                    .skip(fragment.header_rows)
                    .copied()
            })
            .collect();
        assert_eq!(body, vec![2, 3, 4, 5]);
        assert!(plan.warnings.is_empty());
    }

    #[test]
    fn plan_table_split_without_header_uses_plain_row_ranges() {
        let plan = plan_table_split(5, &[20.0; 5], &[], 0, 50.0, 50.0);
        let ranges: Vec<Vec<usize>> = plan
            .fragments
            .iter()
            .map(|fragment| fragment.source_rows.clone())
            .collect();
        assert_eq!(ranges, vec![vec![0, 1], vec![2, 3], vec![4]]);
        assert!(plan
            .fragments
            .iter()
            .all(|fragment| fragment.header_rows == 0));
        assert!(plan.warnings.is_empty());
    }

    #[test]
    fn plan_table_split_avoids_cutting_vertical_merge_groups_when_they_fit() {
        let merges = vec![merge(3, 0, 3, 1)];
        let plan = plan_table_split(7, &[20.0; 7], &merges, 0, 100.0, 60.0);
        let ranges: Vec<Vec<usize>> = plan
            .fragments
            .iter()
            .map(|fragment| fragment.source_rows.clone())
            .collect();
        // The first fragment stops at the safe cut before the merged group instead of using all
        // 100 pt; the three merge rows (3..6) then stay together in the continuation.
        assert_eq!(ranges, vec![vec![0, 1, 2], vec![3, 4, 5], vec![6]]);
        assert!(!plan
            .warnings
            .iter()
            .any(|warning| matches!(warning, TableSplitWarning::VerticalMergeCut { .. })));
    }

    #[test]
    fn plan_table_split_cuts_a_vertical_merge_only_when_it_cannot_fit() {
        let merges = vec![merge(3, 0, 3, 1)];
        let plan = plan_table_split(7, &[20.0; 7], &merges, 0, 100.0, 40.0);
        let ranges: Vec<Vec<usize>> = plan
            .fragments
            .iter()
            .map(|fragment| fragment.source_rows.clone())
            .collect();
        assert_eq!(ranges, vec![vec![0, 1, 2], vec![3, 4], vec![5, 6]]);
        assert!(plan
            .warnings
            .contains(&TableSplitWarning::VerticalMergeCut {
                before_source_row: 5
            }));
    }

    #[test]
    fn plan_table_split_makes_best_effort_progress_when_header_plus_row_cannot_fit() {
        let plan = plan_table_split(3, &[100.0, 100.0, 100.0], &[], 1, 50.0, 150.0);
        let ranges: Vec<Vec<usize>> = plan
            .fragments
            .iter()
            .map(|fragment| fragment.source_rows.clone())
            .collect();
        // Header row 0 is repeated even though header + row does not fit either capacity.
        assert_eq!(ranges, vec![vec![0, 1], vec![0, 2]]);
        assert_eq!(
            plan.warnings
                .iter()
                .filter(|warning| matches!(warning, TableSplitWarning::RowExceedsCapacity { .. }))
                .count(),
            2
        );
        assert!(plan
            .warnings
            .contains(&TableSplitWarning::RowExceedsCapacity { source_row: 1 }));
        assert!(plan
            .warnings
            .contains(&TableSplitWarning::RowExceedsCapacity { source_row: 2 }));

        // A single row that is taller than the page stays one (overflowing) fragment.
        let single = plan_table_split(1, &[100.0], &[], 0, 50.0, 50.0);
        assert_eq!(single.fragments.len(), 1);
        assert_eq!(single.fragments[0].source_rows, vec![0]);
        assert!(single
            .warnings
            .contains(&TableSplitWarning::RowExceedsCapacity { source_row: 0 }));
    }

    #[test]
    fn plan_table_split_falls_back_to_no_header_when_every_row_is_marked_header() {
        let plan = plan_table_split(3, &[20.0; 3], &[], 3, 30.0, 30.0);
        let ranges: Vec<Vec<usize>> = plan
            .fragments
            .iter()
            .map(|fragment| fragment.source_rows.clone())
            .collect();
        assert_eq!(ranges, vec![vec![0], vec![1], vec![2]]);
        assert!(plan
            .fragments
            .iter()
            .all(|fragment| fragment.header_rows == 0));
        assert!(plan
            .warnings
            .contains(&TableSplitWarning::HeaderCountClamped {
                requested: 3,
                effective: 0
            }));
    }

    #[test]
    fn plan_table_split_reports_vertical_merges_crossing_the_header_boundary() {
        let merges = vec![merge(0, 0, 2, 1)];
        let plan = plan_table_split(4, &[20.0; 4], &merges, 1, 40.0, 40.0);
        let ranges: Vec<Vec<usize>> = plan
            .fragments
            .iter()
            .map(|fragment| fragment.source_rows.clone())
            .collect();
        assert_eq!(ranges, vec![vec![0, 1], vec![0, 2], vec![0, 3]]);
        assert!(plan
            .warnings
            .contains(&TableSplitWarning::HeaderBodyMergeSplit { source_row: 0 }));
    }

    #[test]
    fn page_content_vertical_band_scales_overlarge_margins_like_the_importer() {
        let (top, bottom) = page_content_vertical_band(792.0, 72.0, 72.0);
        assert!(approx(top, 72.0));
        assert!(approx(bottom, 720.0));

        let (top, bottom) = page_content_vertical_band(100.0, 500.0, 500.0);
        assert!(approx(bottom - top, 36.0), "band {}..{}", top, bottom);
        assert!(top >= 0.0 && bottom <= 100.0);

        let (remaining, full) = table_vertical_capacities(792.0, 72.0, 72.0, 700.0);
        assert!(approx(remaining, 20.0));
        assert!(approx(full, 648.0));
        assert!(table_split_needed(700.0, 20.0));
        assert!(!table_split_needed(20.0, 20.0));
        assert!(!table_split_needed(f32::NAN, 20.0));

        // Non-finite page height falls back to Letter; negative/non-finite margins count as zero.
        let (top, bottom) = page_content_vertical_band(f32::NAN, -10.0, f32::NAN);
        assert!(approx(top, 0.0));
        assert!(approx(bottom, 792.0));
    }

    #[test]
    fn table_split_header_and_minimum_helpers_are_consistent() {
        assert_eq!(table_split_effective_header_rows(5, 2), 2);
        assert_eq!(table_split_effective_header_rows(5, 5), 0);
        assert_eq!(table_split_effective_header_rows(5, 9), 0);
        assert_eq!(table_split_effective_header_rows(0, 0), 0);
        assert!(approx(
            table_split_minimum_first_height(&[10.0, 20.0, 30.0], 3, 1),
            30.0
        ));
        assert!(approx(
            table_split_minimum_first_height(&[10.0, 20.0, 30.0], 3, 2),
            60.0
        ));
        // All rows marked as header falls back to no header: the first body row is row 0.
        assert!(approx(
            table_split_minimum_first_height(&[10.0, 20.0, 30.0], 3, 3),
            10.0
        ));
        assert!(approx(
            table_rows_total_height(&[10.0, f32::NAN], 2),
            10.0 + DEFAULT_ROW_HEIGHT_PT
        ));
    }

    #[test]
    fn fragment_table_data_repeats_headers_and_preserves_formats_and_merges() {
        let bold = TableCellFormat {
            bold: true,
            ..Default::default()
        };
        let italic = TableCellFormat {
            italic: true,
            ..Default::default()
        };
        let fill = TableCellFormat {
            fill: Some([1, 2, 3, 255]),
            ..Default::default()
        };
        let source = TableFragmentData {
            rows: 5,
            cols: 3,
            cells: rows(&[
                &["H1", "", "H3"],
                &["M", "B", "C"],
                &["", "BB", "D"],
                &["N", "Y", "E"],
                &["X", "Z", "F"],
            ]),
            col_widths: vec![100.0, 120.0, 80.0],
            row_heights: vec![10.0, 20.0, 30.0, 40.0, 50.0],
            merged_cells: vec![merge(0, 0, 1, 2), merge(1, 0, 2, 1)],
            cell_formats: vec![
                format_entry(0, 0, bold.clone()),
                format_entry(0, 2, fill.clone()),
                format_entry(1, 0, italic.clone()),
                format_entry(3, 1, fill.clone()),
            ],
        };

        // First page: rows 0..3 keep the horizontal header merge and the whole vertical merge.
        let first = fragment_table_data(&source, &[0, 1, 2]);
        assert_eq!(first.rows, 3);
        assert_eq!(first.cols, 3);
        assert_eq!(first.col_widths, source.col_widths);
        assert_eq!(first.row_heights, vec![10.0, 20.0, 30.0]);
        assert_eq!(
            first.cells,
            rows(&[&["H1", "", "H3"], &["M", "B", "C"], &["", "BB", "D"]])
        );
        assert_eq!(
            first.merged_cells,
            vec![merge(0, 0, 1, 2), merge(1, 0, 2, 1)]
        );
        assert!(format_at(&first.cell_formats, 0, 0).bold);
        assert_eq!(
            format_at(&first.cell_formats, 0, 2).fill,
            Some([1, 2, 3, 255])
        );
        assert!(format_at(&first.cell_formats, 1, 0).italic);

        // Continuation: header row 0 repeats, body rows 3 and 4 follow; the header merge repeats,
        // the vertical merge disappears, and formats map to their new rows.
        let second = fragment_table_data(&source, &[0, 3, 4]);
        assert_eq!(
            second.cells,
            rows(&[&["H1", "", "H3"], &["N", "Y", "E"], &["X", "Z", "F"]])
        );
        assert_eq!(second.row_heights, vec![10.0, 40.0, 50.0]);
        assert_eq!(second.merged_cells, vec![merge(0, 0, 1, 2)]);
        assert!(format_at(&second.cell_formats, 0, 0).bold);
        assert_eq!(
            format_at(&second.cell_formats, 0, 2).fill,
            Some([1, 2, 3, 255])
        );
        assert_eq!(
            format_at(&second.cell_formats, 1, 1).fill,
            Some([1, 2, 3, 255])
        );

        // Invalid and duplicate source rows are ignored.
        let cleaned = fragment_table_data(&source, &[0, 0, 99, 4]);
        assert_eq!(cleaned.rows, 2);
        assert_eq!(cleaned.cells, rows(&[&["H1", "", "H3"], &["X", "Z", "F"]]));
    }

    #[test]
    fn fragment_table_data_copies_merge_origin_into_a_cut_continuation() {
        let bold = TableCellFormat {
            bold: true,
            ..Default::default()
        };
        let source = TableFragmentData {
            rows: 3,
            cols: 2,
            cells: rows(&[&["head", "x"], &["tall", "a"], &["", "b"]]),
            col_widths: vec![50.0, 60.0],
            row_heights: vec![10.0, 20.0, 30.0],
            merged_cells: vec![merge(1, 0, 2, 1)],
            cell_formats: vec![format_entry(1, 0, bold.clone())],
        };

        // Row 2 starts in the middle of the vertical merge (1..3): the new local origin receives
        // the source origin text/format and the clipped 1×1 merge is dropped.
        let cut = fragment_table_data(&source, &[2]);
        assert_eq!(cut.rows, 1);
        assert_eq!(cut.cells, rows(&[&["tall", "b"]]));
        assert!(cut.merged_cells.is_empty());
        assert!(format_at(&cut.cell_formats, 0, 0).bold);

        // A fragment containing both merge rows keeps the merge and one copy of the origin text.
        let whole = fragment_table_data(&source, &[1, 2]);
        assert_eq!(whole.cells, rows(&[&["tall", "a"], &["", "b"]]));
        assert_eq!(whole.merged_cells, vec![merge(0, 0, 2, 1)]);
    }
}
