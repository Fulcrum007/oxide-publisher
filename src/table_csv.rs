//! Pure CSV-to-table geometry conversion for v1.5 table import.
//!
//! [`crate::theme::parse_csv_content`] splits CSV text into `(headers, rows)`. [`grid_from_csv`]
//! turns that into a rectangular [`TableCsvGrid`] suitable for `ElementPayload::Table`: the header
//! row becomes the first table row, ragged rows are padded with empty strings, and the table's
//! frame is split into column widths and row heights (reusing the previous tracks as relative
//! weights when present).
//!
//! The module deliberately has no egui/app state so the conversion is easy to unit-test and reuse
//! from clipboard/copy helpers. Oversized inputs are rejected before any cell strings are cloned.

use crate::model::{MAX_TABLE_COLS, MAX_TABLE_ROWS};

/// Smallest column width or row height (in points) produced by [`grid_from_csv`].
pub const MIN_TRACK_PT: f32 = 4.0;

/// Tolerance (points) used when deciding whether a proportional track would fall below the
/// minimum track size.
const TRACK_EPSILON: f64 = 1.0e-6;

/// Geometry produced by [`grid_from_csv`]: rectangular cells plus per-column widths and per-row
/// heights in document points.
#[derive(Clone, Debug, PartialEq)]
pub struct TableCsvGrid {
    /// Total table rows, including the CSV header row when headers were supplied.
    pub rows: usize,
    /// Total table columns (the widest header/data row after padding).
    pub cols: usize,
    /// `rows × cols` cell text; ragged input rows are padded with empty strings.
    pub cells: Vec<Vec<String>>,
    /// Per-column widths in points; length is [`Self::cols`] and the sum equals the effective
    /// frame width.
    pub col_widths: Vec<f32>,
    /// Per-row heights in points; length is [`Self::rows`] and the sum equals the effective frame
    /// height.
    pub row_heights: Vec<f32>,
}

/// Build a rectangular table grid from parsed CSV data.
///
/// * `headers` (the CSV header row) becomes the first table row when non-empty; `rows` follow it.
///   With empty `headers`, the data rows are used directly (no synthetic empty header row); empty
///   `headers` and empty `rows` is an error.
/// * Ragged rows (and headers shorter than the widest row) are padded with empty strings. Cell
///   text is copied verbatim: whitespace, quotes and Unicode are not trimmed or normalized.
/// * The table must contain at least one row and one column. At most [`MAX_TABLE_ROWS`] rows
///   (header included) and [`MAX_TABLE_COLS`] columns are accepted; exceeding either returns a
///   descriptive `Err` before allocating the grid.
/// * `frame_width` is split across the new columns and `frame_height` across the new rows. When
///   `old_col_widths` / `old_row_heights` are non-empty their values are repeated or truncated to
///   the new track count and used as relative weights; otherwise tracks are equal. The resulting
///   tracks sum to the frame dimension (within `f32` rounding).
/// * Every track is at least [`MIN_TRACK_PT`] (4pt). A finite positive frame dimension smaller
///   than `4pt × track count` is therefore raised to that minimum total. Non-finite, zero or
///   negative frame dimensions fall back to the minimum total. Old tracks that are zero, negative
///   or non-finite are ignored as weights: if no usable weight remains the split is equal;
///   otherwise zero-weight tracks receive the minimum and the remaining space is distributed
///   proportionally among the positive weights.
///
/// The returned `rows == cells.len()` and every row in `cells` has exactly `cols` entries.
pub fn grid_from_csv(
    headers: &[String],
    rows: &[Vec<String>],
    frame_width: f32,
    frame_height: f32,
    old_col_widths: &[f32],
    old_row_heights: &[f32],
) -> Result<TableCsvGrid, String> {
    let has_header = !headers.is_empty();
    let total_rows = rows.len().saturating_add(usize::from(has_header));
    if total_rows == 0 {
        return Err("CSV is empty: no header or data rows to import".to_string());
    }
    if total_rows > MAX_TABLE_ROWS {
        return Err(format!(
            "CSV has {total_rows} rows (header included when present); \
             table import is limited to {MAX_TABLE_ROWS} rows"
        ));
    }

    // Column count = widest header/data row. Checked before cloning cells so an oversized CSV
    // fails cheaply instead of allocating a giant grid.
    let mut cols = if has_header { headers.len() } else { 0 };
    for row in rows {
        cols = cols.max(row.len());
    }
    if cols == 0 {
        return Err("CSV is empty: the rows contain no columns to import".to_string());
    }
    if cols > MAX_TABLE_COLS {
        return Err(format!(
            "CSV has {cols} columns; table import is limited to {MAX_TABLE_COLS} columns"
        ));
    }

    let mut cells: Vec<Vec<String>> = Vec::with_capacity(total_rows);
    if has_header {
        cells.push(padded_row(headers, cols));
    }
    cells.extend(rows.iter().map(|row| padded_row(row, cols)));
    debug_assert_eq!(cells.len(), total_rows);
    debug_assert!(cells.iter().all(|row| row.len() == cols));

    let row_count = cells.len();
    let col_widths = distribute_tracks(cols, frame_width, old_col_widths);
    let row_heights = distribute_tracks(row_count, frame_height, old_row_heights);
    debug_assert_eq!(col_widths.len(), cols);
    debug_assert_eq!(row_heights.len(), row_count);

    Ok(TableCsvGrid {
        rows: row_count,
        cols,
        cells,
        col_widths,
        row_heights,
    })
}

/// Render `cells` as tab-separated text for clipboard use and tests.
///
/// Rows are joined with `\n` and cells with `\t`; embedded tabs, CR and LF inside a cell are
/// replaced with spaces so the result always parses back as the same row/column layout. Ragged
/// rows are emitted as-is (unlike [`grid_from_csv`], which pads them), and no trailing newline is
/// added.
pub fn tsv_from_table(cells: &[Vec<String>]) -> String {
    let mut out = String::new();
    for (row_index, row) in cells.iter().enumerate() {
        if row_index > 0 {
            out.push('\n');
        }
        for (cell_index, cell) in row.iter().enumerate() {
            if cell_index > 0 {
                out.push('\t');
            }
            for ch in cell.chars() {
                out.push(match ch {
                    '\t' | '\n' | '\r' => ' ',
                    other => other,
                });
            }
        }
    }
    out
}

/// Clone one row and pad it with empty strings up to `cols` entries.
fn padded_row(row: &[String], cols: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(cols);
    out.extend(row.iter().cloned());
    out.resize(cols, String::new());
    out
}

/// Split `frame_dim` across `count` tracks, using `old_tracks` (repeated/truncated to `count`) as
/// relative weights when they contain at least one positive finite value.
///
/// Guarantees every returned track is finite and at least [`MIN_TRACK_PT`], and that the sum
/// matches the effective total (`max(frame_dim, MIN_TRACK_PT × count)` for finite positive
/// `frame_dim`, otherwise the minimum total) within `f32` rounding.
fn distribute_tracks(count: usize, frame_dim: f32, old_tracks: &[f32]) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }
    let min = f64::from(MIN_TRACK_PT);
    let requested = if frame_dim.is_finite() && frame_dim > 0.0_f32 {
        f64::from(frame_dim)
    } else {
        0.0_f64
    };
    let total = requested.max(min * count as f64);

    // Repeat/truncate the old tracks to the new count and sanitize each weight. Zero, negative
    // and non-finite weights are unusable; the caller falls back to equal division if none remain.
    let weights: Vec<f64> = if old_tracks.is_empty() {
        Vec::new()
    } else {
        (0..count)
            .map(|index| {
                let weight = old_tracks[index % old_tracks.len()];
                if weight.is_finite() && weight > 0.0_f32 {
                    f64::from(weight)
                } else {
                    0.0_f64
                }
            })
            .collect()
    };
    let usable_weight: f64 = weights.iter().sum();

    let mut raw = if usable_weight > 0.0_f64 {
        allocate_weighted(total, &weights, min)
    } else {
        vec![total / count as f64; count]
    };
    // Defensive: no NaN/infinity/sub-minimum track survives arithmetic round-off.
    for track in &mut raw {
        if !track.is_finite() || *track < min {
            *track = min;
        }
    }

    let mut tracks: Vec<f32> = raw.iter().map(|track| *track as f32).collect();
    normalize_f32_total(&mut tracks, total);
    for track in &mut tracks {
        if !track.is_finite() || *track < MIN_TRACK_PT {
            *track = MIN_TRACK_PT;
        }
    }
    tracks
}

/// Weighted split of `total` across `weights` with a per-track minimum.
///
/// Positive-weight tracks share the total proportionally; tracks whose proportional share would
/// be below `min` are frozen at `min` and the remaining total is redistributed across the others
/// (preserving relative ratios among the positive weights unless the minimum forces otherwise).
/// Zero-weight tracks are frozen at `min`. Callers only invoke this when `total >= min × count`.
fn allocate_weighted(total: f64, weights: &[f64], min: f64) -> Vec<f64> {
    let count = weights.len();
    let mut tracks = vec![0.0_f64; count];
    let mut active: Vec<usize> = Vec::with_capacity(count);
    let mut remaining = total;
    for (index, weight) in weights.iter().enumerate() {
        if *weight > 0.0_f64 {
            active.push(index);
        } else {
            tracks[index] = min;
            remaining -= min;
        }
    }
    if active.is_empty() || remaining <= 0.0_f64 {
        // No usable positive weights (or a fully minimum-sized allocation): split evenly.
        let share = (total / count as f64).max(min);
        return vec![share; count];
    }

    let mut remaining_weight: f64 = active.iter().map(|&index| weights[index]).sum();
    // At most `count` rounds: each round either assigns final shares or freezes at least one
    // track, so this terminates even for heavily skewed weights.
    for _ in 0..=count {
        if active.is_empty() {
            break;
        }
        let mut frozen: Vec<usize> = Vec::new();
        let mut kept: Vec<usize> = Vec::with_capacity(active.len());
        for &index in &active {
            let share = remaining * weights[index] / remaining_weight;
            if share + TRACK_EPSILON < min {
                frozen.push(index);
            } else {
                kept.push(index);
            }
        }
        if frozen.is_empty() {
            for &index in &active {
                tracks[index] = (remaining * weights[index] / remaining_weight).max(min);
            }
            active.clear();
            break;
        }
        for index in frozen {
            tracks[index] = min;
            remaining -= min;
        }
        active = kept;
        remaining_weight = active.iter().map(|&index| weights[index]).sum();
    }

    // Any leftover from rounding (or an exhausted active set) is spread equally so the total
    // holds; in practice the residue is only a few floating-point ULPs.
    let assigned: f64 = tracks.iter().sum();
    let residue = total - assigned;
    if residue.abs() > 1.0e-9_f64 {
        let per = residue / count as f64;
        for track in &mut tracks {
            *track += per;
        }
    }
    tracks
}

/// Nudge the largest track so the `f32` tracks sum to `target` as closely as `f32` rounding
/// allows. The minimum-track guarantee is preserved (or the residue is spread across all tracks).
fn normalize_f32_total(tracks: &mut [f32], target: f64) {
    if tracks.is_empty() {
        return;
    }
    let sum: f64 = tracks.iter().map(|track| f64::from(*track)).sum();
    let residue = target - sum;
    if residue.abs() <= 1.0e-6_f64 {
        return;
    }
    if let Some((index, _)) = tracks.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) {
        let adjusted = (f64::from(tracks[index]) + residue) as f32;
        if adjusted.is_finite() && adjusted >= MIN_TRACK_PT {
            tracks[index] = adjusted;
            return;
        }
    }
    let per = (residue / tracks.len() as f64) as f32;
    for track in tracks.iter_mut() {
        let adjusted = *track + per;
        if adjusted.is_finite() && adjusted >= MIN_TRACK_PT {
            *track = adjusted;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    /// Build owned rows from literals so ragged tests can mix row widths ergonomically. Returns
    /// an array (not a `Vec`) so `&rows!(...)` coerces directly to `&[Vec<String>]`.
    macro_rules! rows {
        ($($row:expr),* $(,)?) => {
            [$( $row.iter().map(|cell| (*cell).to_string()).collect::<Vec<String>>() ),*]
        };
    }

    fn sum(values: &[f32]) -> f64 {
        values.iter().map(|value| f64::from(*value)).sum()
    }

    fn assert_tracks_valid(values: &[f32]) {
        for (index, value) in values.iter().enumerate() {
            assert!(
                value.is_finite(),
                "track {index} should be finite, got {value}"
            );
            assert!(
                *value >= MIN_TRACK_PT - 1.0e-4_f32,
                "track {index} should be >= {MIN_TRACK_PT}pt, got {value}"
            );
        }
    }

    fn assert_total(values: &[f32], expected: f32, tolerance: f32) {
        let actual = sum(values);
        assert!(
            (actual - f64::from(expected)).abs() <= f64::from(tolerance),
            "tracks {values:?} sum to {actual}, expected {expected} ± {tolerance}"
        );
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() <= 0.01_f32,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn basic_csv_with_header_becomes_rectangular_table() {
        let grid = grid_from_csv(
            &headers(&["Product", "Qty", "Price"]),
            &rows!(["Widget", "2", "9.99"], ["Gadget", "5", "19.50"]),
            300.0,
            90.0,
            &[],
            &[],
        )
        .expect("valid csv");
        assert_eq!(grid.rows, 3);
        assert_eq!(grid.cols, 3);
        assert_eq!(
            grid.cells,
            rows!(
                ["Product", "Qty", "Price"],
                ["Widget", "2", "9.99"],
                ["Gadget", "5", "19.50"],
            )
        );
        assert_eq!(grid.col_widths.len(), 3);
        assert_eq!(grid.row_heights.len(), 3);
        assert_tracks_valid(&grid.col_widths);
        assert_tracks_valid(&grid.row_heights);
        assert_total(&grid.col_widths, 300.0, 0.05);
        assert_total(&grid.row_heights, 90.0, 0.05);
        for width in &grid.col_widths {
            assert_close(*width, 100.0);
        }
        for height in &grid.row_heights {
            assert_close(*height, 30.0);
        }
    }

    #[test]
    fn ragged_rows_and_headers_are_padded_to_the_widest_row() {
        let grid = grid_from_csv(
            &headers(&["A", "B"]),
            &rows!(["1"], ["2", "3", "4"], [] as [&str; 0], ["5", "6"]),
            90.0,
            50.0,
            &[],
            &[],
        )
        .expect("valid ragged csv");
        assert_eq!(grid.rows, 5);
        assert_eq!(grid.cols, 3);
        assert_eq!(
            grid.cells,
            rows!(
                ["A", "B", ""],
                ["1", "", ""],
                ["2", "3", "4"],
                ["", "", ""],
                ["5", "6", ""],
            )
        );
        assert!(grid.cells.iter().all(|row| row.len() == grid.cols));
        assert_total(&grid.col_widths, 90.0, 0.05);
        assert_total(&grid.row_heights, 50.0, 0.05);
    }

    #[test]
    fn header_only_csv_yields_one_row_and_empty_input_is_an_error() {
        let grid = grid_from_csv(&headers(&["Only", "Header"]), &[], 100.0, 50.0, &[], &[])
            .expect("header-only csv is a valid 1-row table");
        assert_eq!(grid.rows, 1);
        assert_eq!(grid.cols, 2);
        assert_eq!(grid.cells, rows!(["Only", "Header"]));
        assert_total(&grid.col_widths, 100.0, 0.05);
        assert_total(&grid.row_heights, 50.0, 0.05);

        let err = grid_from_csv(&[], &[], 100.0, 50.0, &[], &[]).expect_err("empty csv");
        assert!(err.to_lowercase().contains("empty"), "error was: {err}");

        // Rows exist but contain no columns at all: nothing importable.
        let empty_rows = vec![Vec::<String>::new(), Vec::new()];
        let err = grid_from_csv(&[], &empty_rows, 100.0, 50.0, &[], &[]).expect_err("no columns");
        assert!(err.to_lowercase().contains("empty"), "error was: {err}");
    }

    #[test]
    fn empty_headers_use_data_rows_without_fabricating_a_header_row() {
        let grid = grid_from_csv(&[], &rows!(["a", "b"], ["1"]), 200.0, 80.0, &[], &[])
            .expect("data rows without headers");
        assert_eq!(grid.rows, 2);
        assert_eq!(grid.cols, 2);
        assert_eq!(grid.cells, rows!(["a", "b"], ["1", ""]));
        assert_total(&grid.col_widths, 200.0, 0.05);
        assert_total(&grid.row_heights, 80.0, 0.05);
    }

    #[test]
    fn cell_text_is_copied_verbatim() {
        let grid = grid_from_csv(
            &headers(&["Name", "Amount", ""]),
            &rows!(
                ["  padded  ", "\"quoted\"", "café"],
                ["a\tb", "line\nbreak", "日本語"]
            ),
            300.0,
            60.0,
            &[],
            &[],
        )
        .expect("valid csv");
        assert_eq!(
            grid.cells,
            rows!(
                ["Name", "Amount", ""],
                ["  padded  ", "\"quoted\"", "café"],
                ["a\tb", "line\nbreak", "日本語"],
            )
        );
    }

    #[test]
    fn row_cap_is_512_including_the_header() {
        let header = headers(&["H"]);
        // Header + 511 data rows = 512 total rows: allowed.
        let max_data = vec![vec!["value".to_string()]; MAX_TABLE_ROWS - 1];
        let grid = grid_from_csv(&header, &max_data, 100.0, 4096.0, &[], &[])
            .expect("512 total rows are allowed");
        assert_eq!(grid.rows, MAX_TABLE_ROWS);
        assert_eq!(grid.cells.len(), MAX_TABLE_ROWS);
        assert_eq!(grid.row_heights.len(), MAX_TABLE_ROWS);
        assert_eq!(grid.cells[0], headers(&["H"]));
        assert_tracks_valid(&grid.row_heights);
        assert_total(&grid.row_heights, 4096.0, 0.1);

        // Header + 512 data rows = 513 total rows: rejected.
        let too_many = vec![vec!["value".to_string()]; MAX_TABLE_ROWS];
        let err = grid_from_csv(&header, &too_many, 100.0, 4096.0, &[], &[])
            .expect_err("513 rows must be rejected");
        assert!(err.contains("513"), "error was: {err}");
        assert!(err.contains("512"), "error was: {err}");
        assert!(err.contains("rows"), "error was: {err}");

        // Without headers the cap applies to the data rows themselves.
        let headerless_max = vec![vec!["value".to_string()]; MAX_TABLE_ROWS];
        let headerless = grid_from_csv(&[], &headerless_max, 100.0, 4096.0, &[], &[])
            .expect("512 data rows without a header are allowed");
        assert_eq!(headerless.rows, MAX_TABLE_ROWS);
        let headerless_over = vec![vec!["value".to_string()]; MAX_TABLE_ROWS + 1];
        let err = grid_from_csv(&[], &headerless_over, 100.0, 4096.0, &[], &[])
            .expect_err("513 headerless rows must be rejected");
        assert!(
            err.contains("513") && err.contains("512"),
            "error was: {err}"
        );
    }

    #[test]
    fn column_cap_is_512_and_headers_are_padded_to_the_widest_row() {
        // 512 header columns with no data rows is allowed.
        let wide_headers = vec!["h".to_string(); MAX_TABLE_COLS];
        let grid = grid_from_csv(&wide_headers, &[], 4096.0, 50.0, &[], &[])
            .expect("512 columns are allowed");
        assert_eq!(grid.rows, 1);
        assert_eq!(grid.cols, MAX_TABLE_COLS);
        assert_eq!(grid.cells[0].len(), MAX_TABLE_COLS);
        assert_eq!(grid.col_widths.len(), MAX_TABLE_COLS);
        assert_tracks_valid(&grid.col_widths);
        assert_total(&grid.col_widths, 4096.0, 0.1);

        // 513 header columns is rejected with a clear message.
        let too_wide_headers = vec!["h".to_string(); MAX_TABLE_COLS + 1];
        let err = grid_from_csv(&too_wide_headers, &[], 4096.0, 50.0, &[], &[])
            .expect_err("513 columns must be rejected");
        assert!(err.contains("513"), "error was: {err}");
        assert!(err.contains("512"), "error was: {err}");
        assert!(err.contains("columns"), "error was: {err}");

        // A wide data row grows the table beyond the header; the header is padded.
        let wide_row = vec!["v".to_string(); MAX_TABLE_COLS];
        let grid = grid_from_csv(
            &headers(&["H"]),
            std::slice::from_ref(&wide_row),
            4096.0,
            80.0,
            &[],
            &[],
        )
        .expect("512-column row is allowed");
        assert_eq!(grid.rows, 2);
        assert_eq!(grid.cols, MAX_TABLE_COLS);
        assert_eq!(grid.cells[0].len(), MAX_TABLE_COLS);
        assert_eq!(grid.cells[0][0], "H");
        assert!(grid.cells[0][1..].iter().all(String::is_empty));
        assert_eq!(grid.cells[1], wide_row);

        // 513 columns in a data row is rejected.
        let too_wide_row = vec!["v".to_string(); MAX_TABLE_COLS + 1];
        let err = grid_from_csv(&headers(&["H"]), &[too_wide_row], 4096.0, 80.0, &[], &[])
            .expect_err("513 data columns must be rejected");
        assert!(
            err.contains("513") && err.contains("columns"),
            "error was: {err}"
        );
    }

    #[test]
    fn combined_512_by_512_grid_is_supported() {
        let wide_headers = vec!["h".to_string(); MAX_TABLE_COLS];
        let data = vec![vec!["c".to_string(); MAX_TABLE_COLS]; MAX_TABLE_ROWS - 1];
        let grid = grid_from_csv(&wide_headers, &data, 4096.0, 4096.0, &[], &[])
            .expect("512 × 512 table is within the caps");
        assert_eq!(grid.rows, MAX_TABLE_ROWS);
        assert_eq!(grid.cols, MAX_TABLE_COLS);
        assert_eq!(grid.cells.len(), MAX_TABLE_ROWS);
        assert!(grid.cells.iter().all(|row| row.len() == MAX_TABLE_COLS));
        assert_eq!(grid.cells[0], wide_headers);
        assert_eq!(grid.cells[MAX_TABLE_ROWS - 1][MAX_TABLE_COLS - 1], "c");
        assert_eq!(grid.col_widths.len(), MAX_TABLE_COLS);
        assert_eq!(grid.row_heights.len(), MAX_TABLE_ROWS);
        assert_tracks_valid(&grid.col_widths);
        assert_tracks_valid(&grid.row_heights);
        assert_total(&grid.col_widths, 4096.0, 0.5);
        assert_total(&grid.row_heights, 4096.0, 0.5);
        // 4096 / 512 = 8pt per track in both directions.
        for width in &grid.col_widths {
            assert_close(*width, 8.0);
        }
        for height in &grid.row_heights {
            assert_close(*height, 8.0);
        }
    }

    #[test]
    fn track_distribution_invariants_hold_for_mixed_weight_cases() {
        let cases: &[(usize, f32, &[f32])] = &[
            (5, 100.0, &[50.0, 30.0, 15.0, 4.0, 1.0]),
            (5, 20.0, &[1.0, 1.0, 1.0, 1.0, 1000.0]),
            (6, 37.0, &[0.0, 2.0, 0.0, 8.0, 1.0, f32::NAN]),
            (7, 13.0, &[1.0, 2.0]),
            (1, 0.0, &[5.0]),
            (12, 48.5, &[1.0; 12]),
        ];
        for &(count, width, weights) in cases {
            let headers: Vec<String> = (0..count).map(|index| format!("c{index}")).collect();
            let grid = grid_from_csv(&headers, &[], width, width, weights, &[])
                .expect("non-empty headers always produce a table");
            assert_eq!(grid.cols, count);
            assert_eq!(grid.col_widths.len(), count);
            assert_tracks_valid(&grid.col_widths);
            let effective = width.max(MIN_TRACK_PT * count as f32);
            assert_total(&grid.col_widths, effective, 0.1);
            // Header-only grid: the single row also respects the minimum and frame height.
            assert_eq!(grid.row_heights.len(), 1);
            assert_tracks_valid(&grid.row_heights);
            assert_total(&grid.row_heights, width.max(MIN_TRACK_PT), 0.1);
        }
    }

    #[test]
    fn old_column_widths_repeat_or_truncate_as_relative_weights() {
        // Repeat [1, 2] across four columns -> [1, 2, 1, 2].
        let grid = grid_from_csv(
            &headers(&["A", "B", "C", "D"]),
            &[],
            400.0,
            20.0,
            &[1.0, 2.0],
            &[],
        )
        .expect("valid weights");
        assert_eq!(grid.cols, 4);
        assert_tracks_valid(&grid.col_widths);
        assert_total(&grid.col_widths, 400.0, 0.05);
        assert_close(grid.col_widths[0], 400.0 / 6.0);
        assert_close(grid.col_widths[1], 800.0 / 6.0);
        assert_close(grid.col_widths[2], 400.0 / 6.0);
        assert_close(grid.col_widths[3], 800.0 / 6.0);
        assert!((grid.col_widths[1] / grid.col_widths[0] - 2.0).abs() <= 0.001);
        assert!((grid.col_widths[3] / grid.col_widths[2] - 2.0).abs() <= 0.001);

        // Truncate [100, 200, 300] to two columns -> [100, 200].
        let grid = grid_from_csv(
            &headers(&["A", "B"]),
            &[],
            400.0,
            20.0,
            &[100.0, 200.0, 300.0],
            &[],
        )
        .expect("valid weights");
        assert_close(grid.col_widths[0], 400.0 / 3.0);
        assert_close(grid.col_widths[1], 800.0 / 3.0);
        assert_total(&grid.col_widths, 400.0, 0.05);
        assert!((grid.col_widths[1] / grid.col_widths[0] - 2.0).abs() <= 0.001);

        // Repeat [1, 2] across three columns -> [1, 2, 1].
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            400.0,
            20.0,
            &[1.0, 2.0],
            &[],
        )
        .expect("valid weights");
        assert_close(grid.col_widths[0], 100.0);
        assert_close(grid.col_widths[1], 200.0);
        assert_close(grid.col_widths[2], 100.0);
        assert_total(&grid.col_widths, 400.0, 0.05);

        // Heights follow the same weight rules; [1, 2, 3] over three rows -> 1:2:3.
        let grid = grid_from_csv(
            &headers(&["H"]),
            &rows!(["a"], ["b"]),
            100.0,
            180.0,
            &[],
            &[1.0, 2.0, 3.0],
        )
        .expect("valid heights");
        assert_eq!(grid.row_heights.len(), 3);
        assert_close(grid.row_heights[0], 30.0);
        assert_close(grid.row_heights[1], 60.0);
        assert_close(grid.row_heights[2], 90.0);
        assert_total(&grid.row_heights, 180.0, 0.05);
    }

    #[test]
    fn track_weights_are_normalized_and_clamped_to_the_minimum() {
        // Skewed weights: the two tiny tracks freeze at 4pt; the heavy track gets the rest.
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            100.0,
            60.0,
            &[1000.0, 1.0, 1.0],
            &[],
        )
        .expect("valid weights");
        assert_close(grid.col_widths[0], 92.0);
        assert_close(grid.col_widths[1], 4.0);
        assert_close(grid.col_widths[2], 4.0);
        assert_total(&grid.col_widths, 100.0, 0.05);
        assert_tracks_valid(&grid.col_widths);

        // Zero weights take the minimum; the positive weight gets the remainder.
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            120.0,
            60.0,
            &[0.0, 100.0, 0.0],
            &[],
        )
        .expect("valid weights");
        assert_close(grid.col_widths[0], 4.0);
        assert_close(grid.col_widths[1], 112.0);
        assert_close(grid.col_widths[2], 4.0);
        assert_total(&grid.col_widths, 120.0, 0.05);

        // A frame smaller than 4pt per track is raised to the minimum total (3 × 4pt); the
        // single row's height is also clamped from 2pt to 4pt.
        let grid = grid_from_csv(&headers(&["A", "B", "C"]), &[], 10.0, 2.0, &[], &[])
            .expect("small frame is clamped");
        for width in &grid.col_widths {
            assert_close(*width, 4.0);
        }
        for height in &grid.row_heights {
            assert_close(*height, 4.0);
        }
        assert_total(&grid.col_widths, 12.0, 0.05);
        assert_total(&grid.row_heights, 4.0, 0.05);

        // Extreme finite weights still produce finite, minimum-respecting tracks.
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            400.0,
            20.0,
            &[f32::MAX, 1.0, 1.0],
            &[],
        )
        .expect("extreme weights");
        assert_tracks_valid(&grid.col_widths);
        assert_total(&grid.col_widths, 400.0, 0.05);
        assert_close(grid.col_widths[0], 392.0);
        assert_close(grid.col_widths[1], 4.0);
        assert_close(grid.col_widths[2], 4.0);

        // Tiny positive weights freeze at the minimum and the rest is shared by the others.
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            400.0,
            20.0,
            &[f32::MIN_POSITIVE, 1.0, 1.0],
            &[],
        )
        .expect("tiny weights");
        assert_tracks_valid(&grid.col_widths);
        assert_total(&grid.col_widths, 400.0, 0.05);
        assert_close(grid.col_widths[0], 4.0);
        assert_close(grid.col_widths[1], 198.0);
        assert_close(grid.col_widths[2], 198.0);
    }

    #[test]
    fn zero_nan_negative_and_infinite_frame_dimensions_fall_back_to_minimum_tracks() {
        for bad_frame in [
            0.0_f32,
            -10.0_f32,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            let grid = grid_from_csv(
                &headers(&["A", "B", "C"]),
                &[],
                bad_frame,
                bad_frame,
                &[1.0, 2.0, 3.0],
                &[1.0, 2.0],
            )
            .unwrap_or_else(|err| panic!("frame {bad_frame} should clamp, got {err}"));
            assert_eq!(grid.cols, 3);
            assert_tracks_valid(&grid.col_widths);
            assert_tracks_valid(&grid.row_heights);
            for width in &grid.col_widths {
                assert_close(*width, MIN_TRACK_PT);
            }
            assert_close(grid.row_heights[0], MIN_TRACK_PT);
            assert_total(&grid.col_widths, MIN_TRACK_PT * 3.0, 0.05);
            assert_total(&grid.row_heights, MIN_TRACK_PT, 0.05);
        }
    }

    #[test]
    fn zero_or_nan_old_tracks_fall_back_to_equal_or_minimum_tracks() {
        // All old widths unusable -> equal division.
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            120.0,
            60.0,
            &[0.0, 0.0, 0.0],
            &[f32::NAN, f32::INFINITY, -1.0],
        )
        .expect("unusable weights fall back to equal division");
        for width in &grid.col_widths {
            assert_close(*width, 40.0);
        }
        for height in &grid.row_heights {
            assert_close(*height, 60.0);
        }
        assert_total(&grid.col_widths, 120.0, 0.05);
        assert_total(&grid.row_heights, 60.0, 0.05);

        // Negative/infinite weights are ignored while usable weights still steer the split.
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            120.0,
            60.0,
            &[f32::NAN, f32::INFINITY, -5.0],
            &[],
        )
        .expect("all invalid weights fall back to equal division");
        for width in &grid.col_widths {
            assert_close(*width, 40.0);
        }

        // Mixed old tracks: zero/NaN freeze at the minimum, usable weights share the remainder.
        let grid = grid_from_csv(
            &headers(&["A", "B", "C"]),
            &[],
            120.0,
            60.0,
            &[0.0, 100.0, f32::NAN],
            &[],
        )
        .expect("mixed weights");
        assert_close(grid.col_widths[0], 4.0);
        assert_close(grid.col_widths[1], 112.0);
        assert_close(grid.col_widths[2], 4.0);
        assert_total(&grid.col_widths, 120.0, 0.05);
        assert_tracks_valid(&grid.col_widths);
    }

    #[test]
    fn huge_finite_frame_dimensions_stay_finite() {
        let grid = grid_from_csv(&headers(&["A", "B"]), &[], f32::MAX, f32::MAX, &[], &[])
            .expect("huge frame");
        assert_tracks_valid(&grid.col_widths);
        assert_tracks_valid(&grid.row_heights);
        assert!(sum(&grid.col_widths).is_finite());
        assert!(sum(&grid.row_heights).is_finite());
        let expected = f64::from(f32::MAX);
        assert!((sum(&grid.col_widths) - expected).abs() <= expected * 1.0e-4_f64);
        assert!((sum(&grid.row_heights) - expected).abs() <= expected * 1.0e-4_f64);
    }

    #[test]
    fn tsv_from_table_joins_rows_and_sanitizes_embedded_separators() {
        assert_eq!(tsv_from_table(&rows!(["A", "B"], ["1", "2"])), "A\tB\n1\t2");
        assert_eq!(
            tsv_from_table(&rows!(["a\tb", "c\nd"], ["e", "f"])),
            "a b\tc d\ne\tf"
        );
        assert_eq!(tsv_from_table(&rows!(["a\rb", "c"], ["d"])), "a b\tc\nd");
        // Ragged rows are emitted as-is; an empty table produces an empty string.
        assert_eq!(tsv_from_table(&rows!(["x"], ["y", "z"])), "x\ny\tz");
        assert_eq!(tsv_from_table(&[]), "");
        assert_eq!(tsv_from_table(&[vec![]]), "");
    }
}
