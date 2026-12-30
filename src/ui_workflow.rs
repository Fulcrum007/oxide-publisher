//! Workflow dialogs: recovery, job progress, data merge, spread preview, find & replace, the
//! snippets/templates library and spellcheck (v1.3–v1.6).
//!
//! `OxidePublisherApp::render_workflow_windows` is called unconditionally once per frame from
//! `ui_update`, after the regular modal dialogs. It draws, in order:
//!
//! 1. the mandatory auto-save recovery prompt (no close affordance; Recover / Discard only),
//! 2. the non-modal background-job progress window (title, stage, progress, elapsed, Cancel),
//! 3. the data-merge / CSV batch-export dialog,
//! 4. the facing-page spread preview (two pages side by side at 96 DPI, cached by content hash),
//! 5. the Find & Replace dialog (v1.5),
//! 6. the Snippets & Templates library dialog (v1.5),
//! 7. the Spellcheck dialog (v1.6),
//! 8. the optional Support Development / donation QR dialog (v1.45).
//! 9. the first-run welcome tour (replayable from Help).
//!
//! The windows use the shared design system (`crate::ui_kit`, `crate::icons` and
//! `crate::theme::tokens`) for framing, typography, buttons, badges and cards. The module never
//! builds PDFs/print jobs itself: exports are started through the app methods added by
//! state-persistence, and page previews use the shared `NativePageRasterizer` so master page
//! content is included exactly like the printed output.

use crate::find_replace::{FindHit, FindTarget};
use crate::library;
use crate::spellcheck::{SpellIssue, SpellTarget};
use crate::theme::tokens::*;
use crate::ui_kit::BadgeTone;
use crate::*;
use crate::{icons, ui_kit};
use eframe::egui;
use std::sync::atomic::Ordering;
use std::time::Duration;

const RECOVERY_WINDOW_ID: &str = "oxide_recovery_prompt";
const JOB_WINDOW_ID: &str = "oxide_job_progress";
const DATA_MERGE_WINDOW_ID: &str = "oxide_data_merge_dialog";
const SPREAD_PREVIEW_WINDOW_ID: &str = "oxide_spread_preview";
const FIND_REPLACE_WINDOW_ID: &str = "oxide_find_replace_dialog";
const LIBRARY_WINDOW_ID: &str = "oxide_library_dialog";
const SPELLCHECK_WINDOW_ID: &str = "oxide_spellcheck_dialog";

/// egui temp-data key for the spread-preview texture cache.
const SPREAD_CACHE_TEMP_ID: &str = "oxide_spread_preview_cache";

/// egui temp-data key for the main-canvas Facing Pages preview cache. Kept separate from the
/// Spread Preview dialog cache so its open/close/prune logic can never evict the facing texture
/// (and the canvas can keep only the single facing page on the GPU).
const FACING_PAGES_CACHE_TEMP_ID: &str = "oxide_facing_pages_cache";

/// Facing-page previews are rasterized at screen resolution (96 DPI) and scaled by egui.
#[cfg(target_os = "windows")]
const SPREAD_PREVIEW_DPI: f32 = 96.0;

/// How often the job window refreshes its elapsed-time readout while a job is running.
const JOB_REPAINT_INTERVAL: Duration = Duration::from_millis(200);

/// CSV data-merge preview limits (the dialog must stay compact even for large files).
const MERGE_PREVIEW_MAX_ROWS: usize = 6;
const MERGE_PREVIEW_MAX_COLS: usize = 6;
const MERGE_PREVIEW_CELL_CHARS: usize = 22;
const MERGE_PREVIEW_HEADER_CHARS: usize = 22;

/// Dialog widths requested by the design pass (spread preview adapts down on small screens).
const RECOVERY_DIALOG_WIDTH: f32 = 620.0;
const DATA_MERGE_DIALOG_WIDTH: f32 = 760.0;
const SPREAD_DIALOG_MIN_WIDTH: f32 = 640.0;
const SPREAD_DIALOG_MAX_WIDTH: f32 = 1040.0;
const SPREAD_DIALOG_SCREEN_MARGIN: f32 = 80.0;
const JOB_WINDOW_WIDTH: f32 = 380.0;
/// Bottom-right job window offset: clears the status bar and sits a comfortable margin in.
const JOB_WINDOW_BOTTOM_OFFSET: f32 = 44.0;
/// Recovery summary scroll cap so a long session summary cannot grow the prompt off screen.
const RECOVERY_SUMMARY_MAX_HEIGHT: f32 = 180.0;

/// v1.5 Find & Replace dialog: ~700 px requested; 720 keeps the six footer actions on one row.
const FIND_DIALOG_WIDTH: f32 = 720.0;
const FIND_RESULTS_MAX_HEIGHT: f32 = 200.0;
/// Preview characters shown per result row (the full preview is in the row tooltip).
const FIND_PREVIEW_CHARS: usize = 72;

/// v1.5 Snippets & Templates dialog: list scroll caps keep the whole dialog inside a 900 px-high
/// window; the save-field reserve leaves room for the longest save button.
const LIBRARY_DIALOG_WIDTH: f32 = 760.0;
const LIBRARY_LIST_MAX_HEIGHT: f32 = 150.0;
const LIBRARY_SAVE_BUTTON_RESERVE: f32 = 210.0;
const LIBRARY_SAVE_FIELD_MIN_WIDTH: f32 = 140.0;

/// v1.6 Spellcheck dialog: width 720 matches the Find dialog; the issue-list scroll cap keeps the
/// whole dialog inside a 900 px-high window even with 8 suggestions and a two-line status.
const SPELLCHECK_DIALOG_WIDTH: f32 = 720.0;
const SPELLCHECK_ISSUES_MAX_HEIGHT: f32 = 200.0;
const SPELLCHECK_SUGGESTION_COMBO_WIDTH: f32 = 360.0;
/// Long words/contexts are truncated in a row (full text is in the row tooltip).
const SPELLCHECK_WORD_CHARS: usize = 40;
const SPELLCHECK_CONTEXT_CHARS: usize = 90;

/// Cached page textures for the spread preview. Keyed by page index so shifting pages (reorder,
/// insert, delete) cannot show a stale page; the stored content hash invalidates the texture when
/// the page, master page, layers, CSV data or page numbering change.
#[derive(Clone, Default)]
struct SpreadPreviewCache {
    entries: std::collections::HashMap<usize, (u64, egui::TextureHandle)>,
}

/// Navigation state for the spread preview, clamped so an out-of-range index (e.g. after pages
/// were deleted while the preview was open) can never panic or show an empty spread. Prev/Next
/// are edge-disabled (non-wrapping) by design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpreadNavState {
    pair_idx: usize,
    pair_count: usize,
    can_prev: bool,
    can_next: bool,
}

/// One side of the spread preview: a "Left page"/"Right page" card with a page-number badge,
/// optional custom label and either the cached page texture or a Blank placeholder.
struct SpreadPageView<'a> {
    side: &'a str,
    icon: &'a str,
    badge: &'a str,
    custom_label: Option<&'a str>,
    texture: Option<&'a egui::TextureHandle>,
    is_blank: bool,
}

/// One rendered row in the Find & Replace results list. Owned so result clicks can jump after
/// the dialog closure without holding a borrow into `app.find_hits`.
struct FindResultRow {
    index: usize,
    icon: &'static str,
    label: String,
    tooltip: String,
    selected: bool,
}

/// Deferred action from the Find & Replace dialog. Applied after the window closure so button
/// handlers never hold a borrow into `app.find_hits`/`app.find_status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FindDialogAction {
    FindAll,
    FindNext,
    FindPrevious,
    Replace,
    ReplaceAll,
}

/// One rendered row in the Spellcheck issue list. Owned so row clicks can call
/// `spellcheck_jump_to` after the dialog closure without holding a borrow into `app.spell_issues`.
struct SpellIssueRow {
    index: usize,
    icon: &'static str,
    tag: String,
    word: String,
    context: String,
    tooltip: String,
    selected: bool,
}

/// Owned snapshot of the selected issue's fields needed by the Suggestions card (word, location
/// tag and the suggestion list). Avoids borrowing `app.spell_issues` across the window closure.
struct SpellSelectedIssue {
    tag: String,
    word: String,
    suggestions: Vec<String>,
}

/// Deferred action from the Spellcheck dialog. Applied after the window closure so button handlers
/// never hold a borrow into `app.spell_issues`/`app.spell_status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpellDialogAction {
    Rescan,
    Change,
    ChangeAll,
    Ignore,
    IgnoreAll,
}

// ============================================================================
// PURE HELPERS (unit-tested below)
// ============================================================================

/// Truncates `text` to at most `max_chars` characters without splitting a UTF-8 code point,
/// appending an ellipsis when anything was cut.
fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Normalizes a CSV cell for the single-line preview grid: tabs/newlines become spaces and the
/// result is trimmed and truncated.
fn preview_cell(cell: &str, max_chars: usize) -> String {
    let single_line: String = cell
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    truncate_chars(single_line.trim(), max_chars)
}

/// Clamps a requested spread pair index into `0..pair_count` (or 0 when there are no pairs).
fn clamp_spread_pair_index(pair_count: usize, requested: usize) -> usize {
    if pair_count == 0 {
        0
    } else {
        requested.min(pair_count - 1)
    }
}

/// Clamps the requested pair index and derives the Prev/Next enabled state from it.
fn spread_nav_state(pair_count: usize, requested: usize) -> SpreadNavState {
    let pair_idx = clamp_spread_pair_index(pair_count, requested);
    SpreadNavState {
        pair_idx,
        pair_count,
        can_prev: pair_count > 0 && pair_idx > 0,
        can_next: pair_count > 0 && pair_idx + 1 < pair_count,
    }
}

/// Badge label for one side of a spread: `"Page N"` for a real page or `"Blank"` for padding.
fn spread_page_badge(page: Option<(usize, &str)>) -> String {
    match page {
        None => "Blank".to_string(),
        Some((page_idx, _)) => format!("Page {}", page_idx + 1),
    }
}

/// Custom page label when it differs from the default `"Page N"`, truncated for the card header.
/// `None` means the badge alone is enough (default/empty label or a Blank side).
fn spread_page_custom_label(page: Option<(usize, &str)>) -> Option<String> {
    let (page_idx, label) = page?;
    let label = label.trim();
    let default_label = format!("Page {}", page_idx + 1);
    if label.is_empty() || label.eq_ignore_ascii_case(&default_label) {
        None
    } else {
        Some(truncate_chars(label, 28))
    }
}

/// Short page-span summary for the spread header: `"Pages a–b"`, `"Page a"` or empty.
fn spread_page_span(left: Option<usize>, right: Option<usize>) -> String {
    match (left, right) {
        (Some(left), Some(right)) => format!("Pages {}–{}", left + 1, right + 1),
        (Some(left), None) => format!("Page {}", left + 1),
        _ => String::new(),
    }
}

/// Progress fraction in `0.0..=1.0`, or `None` for an indeterminate job (`total == 0`).
fn job_progress_fraction(current: usize, total: usize) -> Option<f32> {
    if total == 0 {
        return None;
    }
    let current = current.min(total);
    Some((current as f32 / total as f32).clamp(0.0_f32, 1.0_f32))
}

/// Progress-bar text: `"3 / 10  (30%)"` when the total is known, `"Working…"` otherwise.
fn job_progress_text(current: usize, total: usize) -> String {
    match job_progress_fraction(current, total) {
        Some(fraction) => format!(
            "{} / {}  ({:.0}%)",
            current.min(total),
            total,
            fraction * 100.0
        ),
        None => "Working…".to_string(),
    }
}

/// Elapsed time as `m:ss` (or `h:mm:ss` past an hour), from whole seconds.
fn format_elapsed_secs(elapsed_secs: u64) -> String {
    let hours = elapsed_secs / 3600;
    let minutes = (elapsed_secs % 3600) / 60;
    let seconds = elapsed_secs % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, minutes, seconds)
    } else {
        format!("{}:{:02}", minutes, seconds)
    }
}

/// Window title for a job: the status title, with a safe fallback when it is empty.
fn job_window_title(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        "Background Job".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Stage line for a job: the worker-provided stage, or `"Working…"` when not reported yet.
fn job_stage_label(stage: &str) -> String {
    let trimmed = stage.trim();
    if trimmed.is_empty() {
        "Working…".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Window-title icon for a job kind. The text badge still comes from `JobKind::label()`.
fn job_kind_icon(kind: JobKind) -> &'static str {
    match kind {
        JobKind::PdfExport => icons::PDF,
        JobKind::Print => icons::PRINT,
        JobKind::BackgroundRemoval => icons::MAGIC,
        JobKind::BatchMerge => icons::EXPORT,
    }
}

/// Label for the data-merge primary action: `"Export 1 PDF"` / `"Export N PDFs"`.
fn merge_export_button_label(row_count: usize) -> String {
    if row_count == 1 {
        "Export 1 PDF".to_string()
    } else {
        format!("Export {} PDFs", row_count)
    }
}

/// Table header cell style for the CSV preview (semibold caption, muted).
fn table_header_text(pal: &StudioPalette, text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .size(TYPE_CAPTION)
        .font(semibold_font(TYPE_CAPTION))
        .color(pal.text_muted)
}

/// Display size for each page of the spread preview, fitted to the current screen so the two
/// page cards, header and footer stay on-screen on small displays. Falls back to a portrait-like
/// aspect when the page dimensions are invalid.
///
/// The width cap reserves room for the page-card padding and the gap between cards so the pair
/// fits inside the ~1040 px dialog content area on wide screens.
fn spread_preview_page_size(screen: egui::Vec2, page_dim: egui::Vec2) -> egui::Vec2 {
    let aspect =
        if page_dim.x.is_finite() && page_dim.y.is_finite() && page_dim.x > 0.0 && page_dim.y > 0.0
        {
            (page_dim.x / page_dim.y).clamp(0.25_f32, 4.0_f32)
        } else {
            std::f32::consts::FRAC_1_SQRT_2
        };
    let screen_w = if screen.x.is_finite() {
        screen.x.max(480.0_f32)
    } else {
        1280.0_f32
    };
    let screen_h = if screen.y.is_finite() {
        screen.y.max(360.0_f32)
    } else {
        720.0_f32
    };
    // Leave room for the title bar, page-card headers, footer and the bottom-right job window.
    let max_h = (screen_h - 280.0_f32).clamp(200.0_f32, 560.0_f32);
    // Reserve card padding + gap; see `render_spread_preview` for the matching row width.
    let max_w = (((screen_w - 160.0_f32) * 0.5_f32) - 24.0_f32).clamp(140.0_f32, 440.0_f32);
    let h = max_h.min(max_w / aspect).max(120.0_f32);
    let w = (h * aspect).max(90.0_f32);
    egui::vec2(w, h)
}

/// One-line summary of the PDF/print settings used by the batch export.
///
/// `total_units` is the number of selected-range units: pages for the 1:1 layout, or sheets for
/// N-up/booklet layouts (both come from `PrintSetupSettings::calculate_grid(...).total_sheets`).
fn data_merge_settings_summary(
    settings: &PrintSetupSettings,
    export_crop_marks: bool,
    total_units: usize,
    unit: UnitSystem,
) -> String {
    let one_page = settings.layout_mode == PrintLayoutMode::OnePagePerSheet;
    let layout = if one_page {
        "One page per sheet"
    } else if settings.layout_mode == PrintLayoutMode::MultiplePagesPerSheet {
        "Multiple pages per sheet (N-up)"
    } else if settings.layout_mode == PrintLayoutMode::MultipleCopiesPerSheet {
        "Multiple copies per sheet"
    } else if settings.layout_mode == PrintLayoutMode::Booklet {
        "Saddle-stitch booklet (2-up sides)"
    } else if settings.layout_mode == PrintLayoutMode::MixedTiles {
        "Mixed-size tiles (Rush ID / photo sheet)"
    } else {
        "Multi-up layout"
    };
    let range = if settings.print_all_pages {
        format!(
            "All {} ({})",
            if one_page { "pages" } else { "sheets" },
            total_units
        )
    } else {
        let text = settings.page_range_text.trim();
        if text.is_empty() {
            "Custom range (not set)".to_string()
        } else {
            format!("Custom range '{}'", truncate_chars(text, 32))
        }
    };
    // The batch worker uses crop marks when either the export toggle or the Print Setup option is
    // on; show the effective value so the hint matches what will be rendered.
    let crop_marks = export_crop_marks || settings.draw_crop_marks;
    let mut parts = vec![
        format!("Paper: {}", settings.target_paper.label_in_unit(unit)),
        format!("Layout: {}", layout),
        format!("Print DPI: {:.0}", settings.print_dpi),
        format!("Range: {}", range),
        format!("Crop marks: {}", if crop_marks { "on" } else { "off" }),
    ];
    // The PDF quality / vector options (v1.3) are read through the public settings fields so the
    // hint matches what the batch worker's PdfExportOptions will use.
    parts.push(format!(
        "JPEG quality: {}",
        settings.pdf_jpeg_quality.label()
    ));
    parts.push(format!(
        "PDF vector: {}",
        if settings.pdf_vector {
            "on (experimental)"
        } else {
            "off"
        }
    ));
    parts.join("  ·  ")
}

/// Tag shown for a located item in Find & Replace or Spellcheck: `"Page N"` or `"Master"`, with
/// `" · Table r,c"` for table cells. Row/column numbers are 1-based for operators (matching the
/// table inspector).
fn location_tag(page_index: usize, is_master: bool, table_cell: Option<(usize, usize)>) -> String {
    let base = if is_master {
        "Master".to_string()
    } else {
        format!("Page {}", page_index + 1)
    };
    match table_cell {
        Some((row, col)) => format!("{}  ·  Table {},{}", base, row + 1, col + 1),
        None => base,
    }
}

/// Row label for one Find & Replace hit: `"tag · preview"`, or just the tag when the preview is
/// empty. The preview is flattened to one line and truncated with an ellipsis.
fn find_result_label(tag: &str, preview: &str, max_chars: usize) -> String {
    let preview = preview_cell(preview, max_chars);
    if preview.is_empty() {
        tag.to_string()
    } else {
        format!("{}  ·  {}", tag, preview)
    }
}

/// `"1 match"` / `"N matches"` badge label for the Find & Replace results header.
fn match_count_label(count: usize) -> String {
    if count == 1 {
        "1 match".to_string()
    } else {
        format!("{} matches", count)
    }
}

/// `"1 object"` / `"N objects"` count label for a snippet library row.
fn object_count_label(count: usize) -> String {
    if count == 1 {
        "1 object".to_string()
    } else {
        format!("{} objects", count)
    }
}

/// `"1 page"` / `"N pages"` count label for a custom-template library row.
fn page_count_label(count: usize) -> String {
    if count == 1 {
        "1 page".to_string()
    } else {
        format!("{} pages", count)
    }
}

/// True when a find/library/spellcheck status reads as a problem, so the status line can use the
/// warning tone/icon. The app's statuses are plain human-readable strings; warning messages contain
/// words such as `failed`, `Error:`, `No matches`, `Enter text`, `no longer valid`, `no current`,
/// `unavailable`, `stale`, `rescanning`, or `select one or more`. Success/info messages
/// (`No spelling issues found.`, `Saved …`, `Inserted …`, `Changed …`, `Match x of y`,
/// `Issue x of y`) stay neutral.
fn status_warning_tone(status: &str) -> bool {
    let lower = status.to_ascii_lowercase();
    lower.starts_with("error")
        || lower.contains("failed")
        || lower.contains("could not")
        || lower.contains("cannot")
        || lower.contains("unable")
        || lower.contains("invalid")
        || lower.contains("missing")
        || lower.contains("empty")
        || lower.contains("unavailable")
        || lower.contains("not available")
        || lower.contains("stale")
        || lower.contains("rescanning")
        || lower.contains("no matches")
        || lower.contains("no current")
        || lower.contains("no longer valid")
        || lower.contains("enter text")
        || lower.contains("no objects")
        || lower.contains("select one or more")
        || lower.contains("select at least")
}

/// `"0 issues"` / `"1 issue"` / `"N issues"` badge label for the Spellcheck header.
fn spell_issue_count_label(count: usize) -> String {
    if count == 1 {
        "1 issue".to_string()
    } else {
        format!("{} issues", count)
    }
}

/// Clamps the selected issue index into `0..issue_count` (0 when there are no issues).
fn clamp_spell_issue_index(issue_count: usize, requested: usize) -> usize {
    if issue_count == 0 {
        0
    } else {
        requested.min(issue_count - 1)
    }
}

/// Clamps the selected suggestion index into `0..suggestion_count` (0 when there are none).
fn clamp_spell_suggestion_index(suggestion_count: usize, requested: usize) -> usize {
    if suggestion_count == 0 {
        0
    } else {
        requested.min(suggestion_count - 1)
    }
}

// ============================================================================
// SPREAD PREVIEW TEXTURE CACHE
// ============================================================================

/// Rasterizes one page at 96 DPI and caches the egui texture in temp data under `cache_id`. The
/// cache key is the page index + `compute_page_thumbnail_hash` (page + master content, layers,
/// CSV row, page numbering). `NativePageRasterizer` always includes master-page content.
#[cfg(target_os = "windows")]
fn cached_page_preview_texture(
    app: &OxidePublisherApp,
    ctx: &egui::Context,
    page_idx: usize,
    cache_id: egui::Id,
    texture_name: String,
) -> Option<egui::TextureHandle> {
    // Validate the page index before doing any hash/raster work.
    app.doc.pages.get(page_idx)?;
    let content_hash = app.compute_page_thumbnail_hash(page_idx);

    // Fast path: a matching cached texture for this page index.
    let cached = ctx.data(|d| {
        d.get_temp::<SpreadPreviewCache>(cache_id)
            .and_then(|cache| {
                cache
                    .entries
                    .get(&page_idx)
                    .filter(|(hash, _)| *hash == content_hash)
                    .map(|(_, tex)| tex.clone())
            })
    });
    if cached.is_some() {
        return cached;
    }

    let (w_px, h_px, rgb) =
        NativePageRasterizer::render_page_layout_to_rgb(&app.doc, page_idx, SPREAD_PREVIEW_DPI)?;
    if w_px == 0 || h_px == 0 {
        return None;
    }
    let expected_len = (w_px as usize)
        .checked_mul(h_px as usize)
        .and_then(|pixels| pixels.checked_mul(3))?;
    if rgb.len() != expected_len {
        return None;
    }
    let color_img = egui::ColorImage::from_rgb([w_px as usize, h_px as usize], &rgb);
    let texture = ctx.load_texture(texture_name, color_img, egui::TextureOptions::LINEAR);
    let handle = texture.clone();
    ctx.data_mut(|d| {
        let cache = d.get_temp_mut_or_default::<SpreadPreviewCache>(cache_id);
        cache.entries.insert(page_idx, (content_hash, texture));
    });
    Some(handle)
}

/// Returns the cached 96-DPI preview texture for one page of the Spread Preview dialog.
fn spread_page_texture(
    app: &OxidePublisherApp,
    ctx: &egui::Context,
    page_idx: usize,
) -> Option<egui::TextureHandle> {
    #[cfg(not(target_os = "windows"))]
    {
        // The page rasterizer is only implemented on Windows (GDI+). Other platforms get the
        // placeholder frame from the dialog instead of a compile error.
        let _ = (app, ctx, page_idx);
        None
    }

    #[cfg(target_os = "windows")]
    {
        cached_page_preview_texture(
            app,
            ctx,
            page_idx,
            egui::Id::new(SPREAD_CACHE_TEMP_ID),
            format!("oxide_spread_preview_page_{}", page_idx),
        )
    }
}

/// Returns the 96-DPI preview texture for the facing page shown in the main canvas. It shares the
/// rasterizer and content-hash invalidation with Spread Preview but uses a dedicated cache that is
/// pruned to this one page, keeping GPU memory bounded to a single facing page. On non-Windows
/// platforms (no GDI+ rasterizer) this returns `None` and the canvas draws a status placeholder.
pub(crate) fn facing_page_texture(
    app: &OxidePublisherApp,
    ctx: &egui::Context,
    page_idx: usize,
) -> Option<egui::TextureHandle> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, ctx, page_idx);
        None
    }

    #[cfg(target_os = "windows")]
    {
        let cache_id = egui::Id::new(FACING_PAGES_CACHE_TEMP_ID);
        let texture = cached_page_preview_texture(
            app,
            ctx,
            page_idx,
            cache_id,
            format!("oxide_facing_page_{}", page_idx),
        )?;
        ctx.data_mut(|d| {
            let cache = d.get_temp_mut_or_default::<SpreadPreviewCache>(cache_id);
            cache.entries.retain(|idx, _| *idx == page_idx);
        });
        Some(texture)
    }
}

/// Releases the main-canvas facing-page preview texture (view off, master-page editing, or an
/// unpaired last page). The Spread Preview dialog cache is untouched.
pub(crate) fn clear_facing_page_cache(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove::<SpreadPreviewCache>(egui::Id::new(FACING_PAGES_CACHE_TEMP_ID));
    });
}

/// Drops cached preview textures for pages that are no longer part of the visible spread, keeping
/// GPU memory bounded to the two pages on screen.
fn prune_spread_cache(ctx: &egui::Context, keep: &[usize]) {
    let cache_id = egui::Id::new(SPREAD_CACHE_TEMP_ID);
    ctx.data_mut(|d| {
        let cache = d.get_temp_mut_or_default::<SpreadPreviewCache>(cache_id);
        cache.entries.retain(|page_idx, _| keep.contains(page_idx));
    });
}

/// Releases every cached spread-preview texture (called when the preview closes or after a
/// cancellation). Dropping the handles frees the underlying egui textures.
fn clear_spread_cache(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<SpreadPreviewCache>(egui::Id::new(SPREAD_CACHE_TEMP_ID)));
}

// ============================================================================
// WINDOW RENDERING
// ============================================================================

impl OxidePublisherApp {
    /// Draws the v1.4 workflow windows. Called unconditionally once per frame from `ui_update`
    /// after the regular dialogs. Closed windows cost nothing (no state is touched) and all
    /// actions are routed through the app's existing methods/fields.
    pub fn render_workflow_windows(&mut self, ctx: &egui::Context) {
        let pal = self.palette();
        // Release preview textures as soon as the spread preview is no longer shown.
        if !self.show_spread_preview {
            clear_spread_cache(ctx);
        }
        // 1) Mandatory recovery prompt. Drawn first so it is never hidden by another workflow
        //    window; the modal gating in ui_update blocks the background while it is open.
        if self.show_recovery_prompt {
            render_recovery_prompt(self, ctx, pal);
        }
        // 2) Non-modal job progress window (independent of the dialog/modal gating).
        if self.active_job.is_some() {
            render_job_progress(self, ctx, pal);
        }
        // 3) Data merge / CSV batch export dialog.
        if self.show_data_merge_dialog {
            render_data_merge_dialog(self, ctx, pal);
        }
        // 4) Facing-page spread preview.
        if self.show_spread_preview {
            render_spread_preview(self, ctx, pal);
        }
        // 5) Find & Replace dialog (v1.5).
        if self.show_find_replace_dialog {
            render_find_replace_dialog(self, ctx, pal);
        }
        // 6) Snippets & Templates library dialog (v1.5).
        if self.show_library_dialog {
            render_library_dialog(self, ctx, pal);
        }
        // 6b) Curated style gallery (v1.61).
        if self.show_style_gallery {
            render_style_gallery_dialog(self, ctx, pal);
        }
        // 6c) Native chart editor (v1.62).
        if self.show_chart_dialog {
            render_chart_dialog(self, ctx, pal);
        }
        // 6d) Vector path node editor (v1.64).
        if self.show_path_node_dialog {
            render_path_node_dialog(self, ctx, pal);
        }
        // 6e) Export Studio profiles (v1.65).
        if self.show_export_studio {
            render_export_studio_dialog(self, ctx, pal);
        }
        // 6f) Generated index terms dialog (v1.67).
        if self.show_index_dialog {
            render_index_dialog(self, ctx, pal);
        }
        // 6g) Live heading cross-reference picker (v1.73).
        if self.show_xref_dialog {
            render_xref_dialog(self, ctx, pal);
        }
        // 6h) Named anchors (v1.76).
        if self.show_anchor_dialog {
            render_anchor_dialog(self, ctx, pal);
        }
        // 6i) Endnotes (v1.77).
        if self.show_endnote_dialog {
            render_endnote_dialog(self, ctx, pal);
        }
        if self.show_warp_dialog {
            render_warp_dialog(self, ctx, pal);
        }
        if self.show_hyperlink_dialog {
            render_hyperlink_dialog(self, ctx, pal);
        }
        if self.show_cell_hyperlink_dialog {
            render_cell_hyperlink_dialog(self, ctx, pal);
        }
        if self.show_shape_overlay_dialog {
            render_shape_overlay_dialog(self, ctx, pal);
        }
        if self.show_curve_dialog {
            render_curve_dialog(self, ctx, pal);
        }
        if self.show_symbol_rename_dialog {
            render_symbol_rename_dialog(self, ctx, pal);
        }
        if self.show_symbol_manager_dialog {
            render_symbol_manager_dialog(self, ctx, pal);
        }
        if self.show_symbol_template_dialog {
            render_symbol_template_dialog(self, ctx, pal);
        }
        if self.show_preferences_dialog {
            render_preferences_dialog(self, ctx, pal);
        }
        // 7) Spellcheck dialog (v1.6).
        if self.show_spellcheck_dialog {
            render_spellcheck_dialog(self, ctx, pal);
        }
        // 8) Optional support/donation QR dialog.
        if self.show_support_dialog {
            render_support_dialog(self, ctx, pal);
        }
        // 9) First-run welcome tour (also available from Help).
        if self.show_onboarding_dialog {
            render_onboarding_dialog(self, ctx, pal);
        }
    }
}

/// Mandatory auto-save recovery prompt. Uses `dialog_window_modal` so there is **no title-bar
/// close button** (an inert X would be a dead affordance); `ui_update::cancel_top_dialog` ignores
/// Escape while the prompt is open. The only ways out are Recover (success clears the flag) and
/// Discard (explicitly deletes the auto-save).
fn render_recovery_prompt(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    // Owned copy so the window closure can borrow `app` mutably for the actions.
    let summary = app.recovery_summary.trim().to_string();
    let _ = ui_kit::dialog_window_modal(
        ctx,
        RECOVERY_WINDOW_ID,
        icons::WARNING,
        "Recover Unsaved Work?",
        RECOVERY_DIALOG_WIDTH,
        false,
        |ui| {
            ui.label(
                ui_kit::text_title("Unsaved work from your last session was found.")
                    .color(pal.text_main),
            );
            ui.add_space(SPACE_1);
            ui.add(
                egui::Label::new(ui_kit::text_muted_body(
                    &pal,
                    "Recover restores the auto-saved tabs and pages. Discard permanently deletes the auto-save and starts with the current workspace.",
                ))
                .wrap(true),
            );

            ui_kit::section_rule(ui);

            // Summary card. The app exposes the recovery summary as text (tab/page counts and
            // active tab); there is no structured tab list API, so the summary is the list.
            ui_kit::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        ui_kit::text_section(format!("{}  Auto-save summary", icons::INFO))
                            .color(pal.text_main),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui_kit::badge(ui, &pal, "Recovery required", BadgeTone::Warning);
                    });
                });
                ui.add_space(SPACE_2);
                egui::ScrollArea::vertical()
                    .id_source("oxide_recovery_summary_scroll")
                    .max_height(RECOVERY_SUMMARY_MAX_HEIGHT)
                    .show(ui, |ui| {
                        if summary.is_empty() {
                            ui.label(ui_kit::text_muted_body(
                                &pal,
                                "Auto-saved session data is available for recovery.",
                            ));
                        } else {
                            ui.add(
                                egui::Label::new(ui_kit::text_body(&summary).color(pal.text_main))
                                    .wrap(true),
                            );
                        }
                    });
            });

            ui.add_space(SPACE_2);
            ui.add(
                egui::Label::new(ui_kit::text_muted_body(
                    &pal,
                    "This prompt must be answered — choose Recover or Discard. Escape and window close requests are ignored.",
                ))
                .wrap(true),
            );

            ui_kit::dialog_footer(ui, |ui| {
                // Right-to-left footer: add the primary action first so it sits on the right.
                let recover = ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Recover");
                if recover
                    .on_hover_text("Restore the auto-saved tabs and pages into the workspace")
                    .clicked()
                {
                    // recover_autosave() notifies the concrete error and reports false on failure,
                    // in which case the prompt stays open so the user must still choose.
                    if app.recover_autosave() {
                        app.show_recovery_prompt = false;
                        app.recovery_summary.clear();
                    }
                }
                ui.add_space(SPACE_2);
                let discard = ui_kit::danger_button(ui, &pal, Some(icons::TRASH), "Discard");
                if discard
                    .on_hover_text(
                        "Permanently delete the auto-save and continue with the current workspace",
                    )
                    .clicked()
                {
                    app.clear_autosave();
                    app.show_recovery_prompt = false;
                    app.recovery_summary.clear();
                    app.notify("Auto-save discarded");
                }
            });
        },
    );
    // `dialog_window_modal` has no close button; only Recover/Discard clear
    // `show_recovery_prompt`. Nothing else to write back here.
}

fn render_support_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = true;
    let mut close_requested = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_support_dialog",
        icons::HEART,
        "Support Oxide Studio Publisher",
        700.0,
        false,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_title("Free to use. Optional support is appreciated.")
                    .color(pal.text_main),
            );
            ui.add_space(SPACE_1);
            ui.add(
                egui::Label::new(ui_kit::text_muted_body(
                    &pal,
                    "Oxide Studio Publisher is free to use. If it saves you time, you can support development with any amount. Donations are optional and do not unlock extra features.",
                ))
                .wrap(true),
            );
            ui.add_space(SPACE_2);
            ui.horizontal(|ui| {
                for (index, label) in ["BDO", "GCash", "PayPal"].iter().enumerate() {
                    let selected = app.support_qr_tab == index;
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(*label).font(semibold_font(TYPE_LABEL)),
                            )
                            .selected(selected)
                            .min_size(egui::vec2(110.0_f32, 30.0_f32)),
                        )
                        .clicked()
                    {
                        app.support_qr_tab = index;
                    }
                }
            });
            ui.add_space(SPACE_2);

            app.ensure_support_qr_texture(ctx, app.support_qr_tab);
            let texture = app.support_qr_textures[app.support_qr_tab].clone();
            let (heading, instruction) = match app.support_qr_tab {
                0 => (
                    "BDO - PrimoDeTatak",
                    "Account ending 3140. Scan with BDO Pay or an InstaPay-supported banking app. BDO-to-BDO transfers are free; fees may apply for non-BDO transfers.",
                ),
                1 => (
                    "GCash",
                    "Scan with GCash or an InstaPay-supported banking app. Transfer fees may apply.",
                ),
                _ => (
                    "PayPal",
                    "Scan with the PayPal app or your phone's camera.",
                ),
            };

            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(340.0_f32);
                    ui.vertical_centered(|ui| {
                        if let Some(texture) = texture {
                            egui::Frame::none()
                                .fill(egui::Color32::WHITE)
                                .stroke(egui::Stroke::new(1.0_f32, pal.border))
                                .rounding(egui::Rounding::same(6.0_f32))
                                .inner_margin(egui::Margin::same(4.0_f32))
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Image::new(&texture)
                                            .max_size(egui::vec2(330.0_f32, 500.0_f32)),
                                    );
                                });
                        } else {
                            ui.label(ui_kit::text_muted(&pal, "QR image could not be loaded."));
                        }
                    });
                });
                ui.add_space(SPACE_3);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(heading)
                            .font(semibold_font(TYPE_TITLE))
                            .color(pal.accent),
                    );
                    ui.add_space(SPACE_1);
                    ui.add(egui::Label::new(instruction).wrap(true));
                    ui.add_space(SPACE_2);
                    ui.label("Suggested: PHP 100, 300, or 500. Any amount is appreciated.");
                    ui.add_space(SPACE_2);
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Thank you for helping keep Oxide Studio Publisher independent.",
                    ));
                });
            });

            ui_kit::dialog_footer(ui, |ui| {
                if ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
                    close_requested = true;
                }
            });
        },
    );
    if !open || close_requested {
        app.show_support_dialog = false;
    }
}

fn render_onboarding_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = true;
    let mut next = false;
    let mut back = false;
    let mut finish = false;
    let mut open_help = false;
    let step = app.onboarding_step.min(3);
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_onboarding_dialog",
        icons::STAR,
        "Welcome to Oxide Studio Publisher",
        640.0,
        false,
        &mut open,
        |ui| {
            let (icon, title, description, tips): (&str, &str, &str, &[&str]) = match step {
                0 => (
                    icons::PAGES,
                    "Start with a page",
                    "Oxide Studio is an offline desktop-publishing workspace for flyers, certificates, labels, tickets, cards, and short print runs.",
                    &[
                        "Choose a built-in page size or a custom size.",
                        "Open an existing .oxpub project from File or from Explorer.",
                        "Use long documents with master pages, text styles, tables, and layers.",
                    ],
                ),
                1 => (
                    icons::IMAGE,
                    "Drop files onto the canvas",
                    "Drag images, Word documents, or other .oxpub projects from File Explorer directly into the app.",
                    &[
                        "Drop an image on a page to place it; drop it on an empty Picture Frame to fill it.",
                        "Drop a .docx file to import its text, tables, and images as pages.",
                        "Drop a .oxpub file to open it as a project.",
                    ],
                ),
                2 => (
                    icons::LAYERS,
                    "Build with real layout tools",
                    "This is a working layout app, not just a sticker maker.",
                    &[
                        "Use text frames, tables, shapes, guides, snapping, and layers.",
                        "Create labels and stickers with N-up imposition and automatic serial tokens like {#serial}.",
                        "Save reusable snippets and custom templates for repeat jobs.",
                    ],
                ),
                _ => (
                    icons::PRINT,
                    "Save, print, and share",
                    "Everything stays on your PC. No account or internet connection is required.",
                    &[
                        "Save one compressed .oxpub project with images embedded.",
                        "Print with crop/bleed marks, or export PDF/JPG.",
                        "Double-click an .oxpub file to reopen it in Oxide Studio.",
                    ],
                ),
            };

            ui.horizontal(|ui| {
                egui::Frame::none()
                    .fill(pal.deck_bg)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border))
                    .rounding(egui::Rounding::same(12.0_f32))
                    .inner_margin(egui::Margin::same(12.0_f32))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(icon).size(40.0_f32).color(pal.accent));
                    });
                ui.add_space(SPACE_3);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .font(semibold_font(TYPE_TITLE))
                            .color(pal.text_main),
                    );
                    ui.add_space(SPACE_1);
                    ui.add(egui::Label::new(ui_kit::text_muted_body(&pal, description)).wrap(true));
                });
            });

            ui.add_space(SPACE_3);
            egui::Frame::none()
                .fill(pal.deck_bg)
                .stroke(egui::Stroke::new(1.0_f32, pal.border))
                .rounding(egui::Rounding::same(8.0_f32))
                .inner_margin(egui::Margin::same(12.0_f32))
                .show(ui, |ui| {
                    for tip in tips {
                        ui.label(format!("•  {}", tip));
                        ui.add_space(SPACE_1);
                    }
                });

            ui.add_space(SPACE_2);
            ui.horizontal(|ui| {
                for index in 0..4 {
                    let selected = index == step;
                    let (rect, _) = ui
                        .allocate_exact_size(egui::vec2(28.0_f32, 10.0_f32), egui::Sense::hover());
                    ui.painter().rect_filled(
                        rect.shrink2(egui::vec2(4.0_f32, 3.0_f32)),
                        2.0_f32,
                        if selected { pal.accent } else { pal.border },
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let step_label = format!("Step {} of 4", step + 1);
                    ui.label(ui_kit::text_muted(&pal, &step_label));
                });
            });

            ui_kit::dialog_footer(ui, |ui| {
                if step < 3 {
                    if ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Next").clicked() {
                        next = true;
                    }
                } else if ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Finish").clicked() {
                    finish = true;
                }
                if step > 0 && ui_kit::secondary_button(ui, &pal, None, "Back").clicked() {
                    back = true;
                }
                if step == 3
                    && ui_kit::secondary_button(ui, &pal, Some(icons::INFO), "Open Help Center")
                        .clicked()
                {
                    open_help = true;
                }
                if ui_kit::ghost_button(ui, &pal, None, "Skip Tour").clicked() {
                    finish = true;
                }
            });
        },
    );
    if !open || finish {
        app.complete_onboarding(false);
    } else if open_help {
        app.complete_onboarding(true);
    } else if next {
        app.onboarding_step = (step + 1).min(3);
    } else if back {
        app.onboarding_step = step.saturating_sub(1);
    }
}

/// Non-modal background-job progress window, anchored bottom-right so it stays out of the way of
/// the document and dialogs. It is drawn every frame while `active_job` is `Some`; there is no
/// close handle (and it is not a `dialog_window`, which would centre it and add a close button),
/// so progress stays visible until the worker finishes or is cancelled.
fn render_job_progress(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let Some(job) = app.active_job.clone() else {
        return;
    };

    // Elapsed time comes from the app's job timer (reset when the job clears); refresh the
    // readout a few times per second even when the worker sends no progress events.
    let elapsed_secs = app.job_elapsed_secs().unwrap_or(0);
    ctx.request_repaint_after(JOB_REPAINT_INTERVAL);

    let window_title = job_window_title(&job.title);
    let title = egui::RichText::new(format!("{}  {}", job_kind_icon(job.kind), window_title))
        .size(TYPE_TITLE)
        .font(semibold_font(TYPE_TITLE));
    // `JobKind::label()` is the single source of truth for the badge text (jobs.rs).
    let kind_label = job.kind.label();
    let stage_label = job_stage_label(&job.stage);
    let progress_fraction = job_progress_fraction(job.current, job.total);
    let progress_text = job_progress_text(job.current, job.total);
    let elapsed_text = format_elapsed_secs(elapsed_secs);
    let cancelling = app
        .job_cancel
        .as_ref()
        .map(|flag| flag.load(Ordering::Relaxed))
        .unwrap_or(false);

    // Same frame/padding/rounding language as `ui_kit::dialog_window`, but anchored, non-modal
    // and without `.open` so it can never be dismissed while a job is running.
    let frame = egui::Frame::window(&ctx.style())
        .inner_margin(egui::Margin::same(SPACE_3))
        .rounding(egui::Rounding::same(RADIUS_LG));

    let screen = ctx.input(|input| input.screen_rect());
    let job_pos = egui::pos2(
        screen.right() - JOB_WINDOW_WIDTH - SPACE_4,
        screen.bottom() - 150.0_f32 - JOB_WINDOW_BOTTOM_OFFSET,
    );
    egui::Window::new(title)
        .id(egui::Id::new(JOB_WINDOW_ID))
        .default_pos(job_pos)
        .movable(true)
        .collapsible(false)
        .resizable(false)
        .default_width(JOB_WINDOW_WIDTH)
        .frame(frame)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui_kit::badge(ui, &pal, kind_label, BadgeTone::Accent);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(ui_kit::text_muted_body(
                        &pal,
                        format!("{}  Elapsed {}", icons::CLOCK, elapsed_text),
                    ));
                });
            });
            ui.add_space(SPACE_2);
            ui.add(
                egui::Label::new(ui_kit::text_body(&stage_label).color(pal.text_main)).wrap(true),
            );
            ui.add_space(SPACE_2);

            if let Some(fraction) = progress_fraction {
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .fill(pal.accent)
                        .text(progress_text.clone())
                        .animate(true),
                );
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(ui_kit::text_muted_body(&pal, "Working… (indeterminate)"));
                });
            }

            ui.add_space(SPACE_3);
            ui.horizontal(|ui| {
                if job.cancellable {
                    let cancel_label = if cancelling {
                        "Cancelling…"
                    } else {
                        "Cancel"
                    };
                    let cancel = ui
                        .add_enabled_ui(!cancelling, |ui| {
                            ui_kit::secondary_button(ui, &pal, Some(icons::STOP), cancel_label)
                        })
                        .inner;
                    let cancel = if cancelling {
                        cancel.on_disabled_hover_text(
                            "Cancellation requested — finishing the current step",
                        )
                    } else {
                        cancel
                            .on_hover_text("Stop the job after the current page, sheet or CSV row")
                    };
                    if cancel.clicked() {
                        app.cancel_active_job();
                    }
                } else {
                    ui.add(
                        egui::Label::new(ui_kit::text_muted_body(
                            &pal,
                            "This job runs to completion and cannot be cancelled.",
                        ))
                        .wrap(true),
                    );
                }
            });
        });
}

/// Data merge / CSV batch-export dialog. Shows the loaded CSV columns/rows (first few), where the
/// PDFs will be written and the current PDF settings. `Export N PDFs` starts the background batch
/// job through `start_csv_batch_export()` and closes the dialog once the job is active.
fn render_data_merge_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let row_count = app.doc.csv_rows.len();
    let header_count = app.doc.csv_headers.len();
    let source_path = app.csv_source_path.clone();
    let job_running = app.active_job.is_some();
    let can_export = row_count > 0 && !job_running;

    // Build the small preview snapshot before borrowing `app` mutably inside the window closure.
    let total_cols = header_count.max(app.doc.csv_rows.iter().map(Vec::len).max().unwrap_or(0));
    let preview_cols = total_cols.min(MERGE_PREVIEW_MAX_COLS);
    let headers: Vec<String> = (0..preview_cols)
        .map(|col| {
            let raw = app
                .doc
                .csv_headers
                .get(col)
                .map(String::as_str)
                .unwrap_or("");
            let cell = preview_cell(raw, MERGE_PREVIEW_HEADER_CHARS);
            if cell.is_empty() {
                format!("Column {}", col + 1)
            } else {
                cell
            }
        })
        .collect();
    let preview_rows: Vec<Vec<String>> = app
        .doc
        .csv_rows
        .iter()
        .take(MERGE_PREVIEW_MAX_ROWS)
        .map(|row| {
            (0..preview_cols)
                .map(|col| {
                    preview_cell(
                        row.get(col).map(String::as_str).unwrap_or(""),
                        MERGE_PREVIEW_CELL_CHARS,
                    )
                })
                .collect()
        })
        .collect();
    let hidden_rows = row_count.saturating_sub(preview_rows.len());
    let hidden_cols = total_cols.saturating_sub(preview_cols);

    // The folder hint uses the same helper as the batch worker so the two never disagree
    // (for a CSV loaded without a source path the fallback timestamp is computed at call time).
    let output_hint = if row_count > 0 || source_path.is_some() {
        Some(jobs::csv_merge_output_dir(source_path.as_deref()))
    } else {
        None
    };
    // Pages for 1:1, sheets for N-up/booklet; calculate_grid mirrors the batch worker's count.
    let total_units = app
        .print_setup_settings
        .calculate_grid(&app.doc)
        .total_sheets;
    let settings_summary = data_merge_settings_summary(
        &app.print_setup_settings,
        app.export_crop_marks,
        total_units,
        app.doc.unit_system,
    );
    let export_label = merge_export_button_label(row_count);

    let mut open = true;
    let mut export_clicked = false;
    let mut load_clicked = false;

    let _ = ui_kit::dialog_window(
        ctx,
        DATA_MERGE_WINDOW_ID,
        icons::CSV,
        "Data Merge & Batch Export",
        DATA_MERGE_DIALOG_WIDTH,
        false,
        &mut open,
        |ui| {
            ui.label(ui_kit::text_section("Generate one PDF per CSV row").color(pal.text_main));
            ui.add_space(SPACE_1);
            ui.add(
                egui::Label::new(ui_kit::text_muted_body(
                    &pal,
                    "Each data row is applied to the document's {#column} tokens and exported with the current PDF settings. The batch runs in the background; progress and Cancel appear in the job window.",
                ))
                .wrap(true),
            );

            ui.add_space(SPACE_3);

            // ---- CSV data preview -------------------------------------------------------
            if row_count == 0 {
                ui_kit::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    ui_kit::empty_state(
                        ui,
                        &pal,
                        icons::CSV,
                        "No CSV data loaded",
                        "Load a CSV file: the first row becomes the column headers and each following row becomes one merged PDF.",
                    );
                    ui.vertical_centered(|ui| {
                        let load = ui_kit::secondary_button(
                            ui,
                            &pal,
                            Some(icons::OPEN),
                            "Load CSV File...",
                        );
                        if load
                            .on_hover_text(
                                "Choose a .csv file; its first row supplies {#column} names",
                            )
                            .clicked()
                        {
                            load_clicked = true;
                        }
                    });
                });
            } else {
                ui_kit::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            ui_kit::text_section(format!("{}  CSV Data", icons::CSV))
                                .color(pal.text_main),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui_kit::badge(
                                ui,
                                &pal,
                                &format!("{} rows", row_count),
                                BadgeTone::Accent,
                            );
                            ui.add_space(SPACE_1);
                            ui_kit::badge(
                                ui,
                                &pal,
                                &format!("{} columns", total_cols),
                                BadgeTone::Neutral,
                            );
                        });
                    });
                    if let Some(path) = source_path
                        .as_deref()
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                    {
                        ui.add_space(SPACE_1);
                        ui.add(
                            egui::Label::new(ui_kit::text_muted_body(
                                &pal,
                                format!("{}  Source: {}", icons::PAGE, path),
                            ))
                            .wrap(true),
                        );
                    }
                    ui.add_space(SPACE_2);
                    egui::Frame::none()
                        .fill(pal.input_bg)
                        .stroke(egui::Stroke::new(1.0_f32, pal.border))
                        .rounding(egui::Rounding::same(RADIUS_SM))
                        .inner_margin(egui::Margin::same(SPACE_2))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::horizontal()
                                .id_source("oxide_merge_preview_scroll")
                                .show(ui, |ui| {
                                    egui::Grid::new("oxide_merge_preview_grid")
                                        .striped(true)
                                        .spacing([SPACE_3, SPACE_1])
                                        .show(ui, |ui| {
                                            ui.label(table_header_text(&pal, "#"));
                                            for header in &headers {
                                                ui.label(table_header_text(&pal, header));
                                            }
                                            ui.end_row();

                                            for (row_idx, row) in preview_rows.iter().enumerate() {
                                                ui.label(ui_kit::text_muted(
                                                    &pal,
                                                    (row_idx + 1).to_string(),
                                                ));
                                                for col_idx in 0..preview_cols {
                                                    let cell = row
                                                        .get(col_idx)
                                                        .map(String::as_str)
                                                        .unwrap_or("");
                                                    if cell.is_empty() {
                                                        ui.label(ui_kit::text_muted(&pal, "—"));
                                                    } else {
                                                        ui.label(
                                                            ui_kit::text_caption(cell)
                                                                .color(pal.text_main),
                                                        );
                                                    }
                                                }
                                                ui.end_row();
                                            }
                                        });
                                });
                        });
                    if hidden_rows > 0 || hidden_cols > 0 {
                        let mut notes = Vec::new();
                        if hidden_rows > 0 {
                            notes.push(format!(
                                "showing the first {} of {} rows",
                                preview_rows.len(),
                                row_count
                            ));
                        }
                        if hidden_cols > 0 {
                            notes.push(format!(
                                "the first {} of {} columns",
                                preview_cols, total_cols
                            ));
                        }
                        ui.add_space(SPACE_1);
                        ui.label(ui_kit::text_muted(
                            &pal,
                            format!("Preview: {}.", notes.join("; ")),
                        ));
                    }
                });
            }

            // ---- Output folder ----------------------------------------------------------
            ui.add_space(SPACE_3);
            ui_kit::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    ui_kit::text_section(format!("{}  Output Folder", icons::FOLDER))
                        .color(pal.text_main),
                );
                ui.add_space(SPACE_1);
                match &output_hint {
                    Some(folder) => {
                        egui::Frame::none()
                            .fill(pal.input_bg)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .rounding(egui::Rounding::same(RADIUS_SM))
                            .inner_margin(egui::Margin::symmetric(SPACE_2, SPACE_1))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(folder)
                                            .monospace()
                                            .size(TYPE_SMALL)
                                            .color(pal.text_main),
                                    )
                                    .wrap(true),
                                );
                            });
                        ui.add_space(SPACE_1);
                        ui.add(
                            egui::Label::new(ui_kit::text_muted_body(
                                &pal,
                                "One PDF per data row is written here (a _merge folder beside the CSV, or a Documents/oxide_merge_<timestamp> folder when the CSV has no source path). The folder is created if needed; failures are reported when the job finishes.",
                            ))
                            .wrap(true),
                        );
                    }
                    None => {
                        ui.add(
                            egui::Label::new(ui_kit::text_muted_body(
                                &pal,
                                "Once a CSV is loaded, PDFs are written to a _merge folder beside the CSV (or a Documents/oxide_merge_<timestamp> folder when the CSV has no source path).",
                            ))
                            .wrap(true),
                        );
                    }
                }
            });

            // ---- Current PDF settings ---------------------------------------------------
            ui.add_space(SPACE_3);
            ui_kit::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    ui_kit::text_section(format!("{}  Current PDF Settings", icons::PDF))
                        .color(pal.text_main),
                );
                ui.add_space(SPACE_1);
                ui.add(
                    egui::Label::new(ui_kit::text_body(&settings_summary).color(pal.text_main))
                        .wrap(true),
                );
                ui.add_space(SPACE_1);
                ui.add(
                    egui::Label::new(ui_kit::text_muted_body(
                        &pal,
                        "Change these in Print & Multi-Up Layout Setup before starting the batch.",
                    ))
                    .wrap(true),
                );
            });

            ui_kit::dialog_footer(ui, |ui| {
                // Right-to-left footer: primary first (right side), then Cancel.
                let export = ui
                    .add_enabled_ui(can_export, |ui| {
                        ui_kit::primary_button(ui, &pal, Some(icons::EXPORT), &export_label)
                    })
                    .inner;
                let export = if can_export {
                    export.on_hover_text("Start the background batch: one PDF per CSV row")
                } else if job_running {
                    export.on_disabled_hover_text(
                        "A background job is already running — wait for it to finish or cancel it first",
                    )
                } else {
                    export
                        .on_disabled_hover_text("Load a CSV file with at least one data row first")
                };
                if export.clicked() {
                    export_clicked = true;
                }
                ui.add_space(SPACE_2);
                let cancel = ui_kit::secondary_button(ui, &pal, None, "Cancel");
                if cancel
                    .on_hover_text("Close this dialog without exporting")
                    .clicked()
                {
                    app.show_data_merge_dialog = false;
                }
            });
        },
    );

    if !open {
        app.show_data_merge_dialog = false;
    }
    if export_clicked {
        // start_csv_batch_export() re-validates rows/job/range and notifies on refusal. Close the
        // dialog only when the job actually started (it becomes active synchronously); if the
        // start was refused, keep the dialog open so the user can fix the CSV/range and retry.
        app.start_csv_batch_export();
        if app.job_active() {
            app.show_data_merge_dialog = false;
        }
    } else if load_clicked {
        // Uses the existing native CSV chooser; it sets csv_source_path and notifies on failure.
        // The dialog stays open and the preview refreshes on the next frame.
        app.load_csv_data_merge();
    }
}

/// Facing-page spread preview. Computes the page pairs with `imposition::spread_pairs`, clamps the
/// navigation index, rasterizes both visible pages at 96 DPI through the shared page rasterizer
/// (master page included) and caches the textures in egui temp data keyed by page content hash.
/// Prev/Next are edge-disabled (non-wrapping); opening/closing stays on `show_spread_preview`.
fn render_spread_preview(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let page_count = app.doc.pages.len();
    let pairs = imposition::spread_pairs(page_count);
    let nav = spread_nav_state(pairs.len(), app.spread_preview_idx);
    // Persist the clamped index so Prev/Next and reopening stay consistent after page edits.
    if app.spread_preview_idx != nav.pair_idx {
        app.spread_preview_idx = nav.pair_idx;
    }
    let pair = pairs.get(nav.pair_idx).copied();
    let left_idx = pair.map(|(left, _)| left);
    let right_idx = pair.and_then(|(_, right)| right);

    let page_size =
        spread_preview_page_size(ctx.screen_rect().size(), app.doc.format.dimensions_pt());

    // Rasterize (or fetch cached) textures for the visible pair. On non-Windows platforms the
    // rasterizer is unavailable and the dialog shows placeholder frames instead.
    let left_tex = left_idx.and_then(|idx| spread_page_texture(app, ctx, idx));
    let right_tex = right_idx.and_then(|idx| spread_page_texture(app, ctx, idx));

    // Keep only the textures for the pair currently on screen.
    let mut keep: Vec<usize> = Vec::with_capacity(2);
    if let Some(idx) = left_idx {
        keep.push(idx);
    }
    if let Some(idx) = right_idx {
        keep.push(idx);
    }
    prune_spread_cache(ctx, &keep);

    // Page labels are owned strings so the window closure can borrow `app` mutably.
    let (left_badge, left_custom, right_badge, right_custom) = {
        let info = |idx: Option<usize>| -> (String, Option<String>) {
            let label = idx
                .and_then(|i| app.doc.pages.get(i))
                .map(|page| page.label.as_str())
                .unwrap_or("");
            let page = idx.map(|i| (i, label));
            (spread_page_badge(page), spread_page_custom_label(page))
        };
        let (left_badge, left_custom) = info(left_idx);
        let (right_badge, right_custom) = info(right_idx);
        (left_badge, left_custom, right_badge, right_custom)
    };
    let page_span = spread_page_span(left_idx, right_idx);

    // Keep the requested ~1040 px dialog on normal displays, but shrink it on small screens so
    // the two page cards (and the spread canvas) never overflow the viewport.
    let dialog_width = (ctx.screen_rect().width() - SPREAD_DIALOG_SCREEN_MARGIN)
        .clamp(SPREAD_DIALOG_MIN_WIDTH, SPREAD_DIALOG_MAX_WIDTH);

    let mut open = true;
    let mut close_clicked = false;
    let _ = ui_kit::dialog_window(
        ctx,
        SPREAD_PREVIEW_WINDOW_ID,
        icons::SPREAD,
        "Spread Preview",
        dialog_width,
        true,
        &mut open,
        |ui| {
            if pairs.is_empty() {
                ui_kit::empty_state(
                    ui,
                    &pal,
                    icons::SPREAD,
                    "No pages to preview",
                    "Add or restore a page, then open Spread Preview again.",
                );
            } else {
                // Header: page indicator badge + span, with the 96 DPI/master note on the right.
                ui.horizontal(|ui| {
                    ui_kit::badge(
                        ui,
                        &pal,
                        &format!("Spread {} of {}", nav.pair_idx + 1, nav.pair_count),
                        BadgeTone::Accent,
                    );
                    if !page_span.is_empty() {
                        ui.add_space(SPACE_2);
                        ui.label(ui_kit::text_muted_body(&pal, page_span.as_str()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(ui_kit::text_muted(
                            &pal,
                            format!("{}  96 DPI preview · master page included", icons::INFO),
                        ));
                    });
                });
                ui.add_space(SPACE_3);

                // Centre the two page cards in the dialog content width. `card` adds SPACE_3
                // padding on each side plus the 1 px border; budget for both when centring.
                let card_extra = SPACE_3 * 2.0_f32 + 2.0_f32;
                let row_width = page_size.x * 2.0_f32 + card_extra * 2.0_f32 + SPACE_3;
                let pad = ((ui.available_width() - row_width) * 0.5_f32).max(0.0_f32);
                ui.horizontal_top(|ui| {
                    ui.add_space(pad);
                    draw_spread_card(
                        ui,
                        &pal,
                        page_size,
                        &SpreadPageView {
                            side: "Left page",
                            icon: icons::PAGE,
                            badge: &left_badge,
                            custom_label: left_custom.as_deref(),
                            texture: left_tex.as_ref(),
                            is_blank: left_idx.is_none(),
                        },
                    );
                    ui.add_space(SPACE_3);
                    draw_spread_card(
                        ui,
                        &pal,
                        page_size,
                        &SpreadPageView {
                            side: "Right page",
                            icon: icons::PAGE,
                            badge: &right_badge,
                            custom_label: right_custom.as_deref(),
                            texture: right_tex.as_ref(),
                            is_blank: right_idx.is_none(),
                        },
                    );
                });

                #[cfg(not(target_os = "windows"))]
                {
                    ui.add_space(SPACE_2);
                    ui.add(
                        egui::Label::new(ui_kit::text_muted_body(
                            &pal,
                            "Page previews use the Windows GDI+ rasterizer and are not available on this platform.",
                        ))
                        .wrap(true),
                    );
                }
            }

            ui_kit::dialog_footer(ui, |ui| {
                // Right-to-left footer: Close is rightmost; Next sits left of it, then Prev, so
                // the visual order is [Prev] [Next] [Close]. Prev/Next stay edge-disabled.
                let close = ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close");
                if close.on_hover_text("Close the spread preview").clicked() {
                    close_clicked = true;
                }
                if !pairs.is_empty() {
                    ui.add_space(SPACE_2);
                    let next = ui
                        .add_enabled_ui(nav.can_next, |ui| {
                            ui_kit::secondary_button(ui, &pal, Some(icons::ARROW_RIGHT), "Next")
                        })
                        .inner;
                    let next = if nav.can_next {
                        next.on_hover_text("Next two-page spread")
                    } else {
                        next.on_disabled_hover_text("Last spread")
                    };
                    if next.clicked() {
                        app.spread_preview_idx = nav.pair_idx + 1;
                    }
                    ui.add_space(SPACE_1);
                    let prev = ui
                        .add_enabled_ui(nav.can_prev, |ui| {
                            ui_kit::secondary_button(ui, &pal, Some(icons::ARROW_LEFT), "Prev")
                        })
                        .inner;
                    let prev = if nav.can_prev {
                        prev.on_hover_text("Previous two-page spread")
                    } else {
                        prev.on_disabled_hover_text("First spread")
                    };
                    if prev.clicked() {
                        app.spread_preview_idx = nav.pair_idx.saturating_sub(1);
                    }
                }
            });
        },
    );

    if !open || close_clicked {
        app.show_spread_preview = false;
    }
    if !app.show_spread_preview {
        clear_spread_cache(ctx);
    }
}

/// Draws one side of the spread as a ui_kit card: "Left page"/"Right page" heading, page-number
/// badge (or `Blank`), optional custom page label, and the paper preview.
fn draw_spread_card(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    page_size: egui::Vec2,
    view: &SpreadPageView<'_>,
) {
    ui_kit::card(ui, pal, |ui| {
        // Constrain the whole card body to the page width. `ui.set_width` alone does not stop a
        // `horizontal` row containing a right-to-left layout from claiming the parent's full
        // available width (which made each spread card ~940 px wide instead of ~440 px).
        ui.allocate_ui_with_layout(
            egui::vec2(page_size.x, 0.0_f32),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(page_size.x);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{}  {}", view.icon, view.side))
                            .size(TYPE_SECTION)
                            .font(semibold_font(TYPE_SECTION))
                            .color(pal.text_main),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui_kit::badge(
                            ui,
                            pal,
                            view.badge,
                            if view.is_blank {
                                BadgeTone::Neutral
                            } else {
                                BadgeTone::Accent
                            },
                        );
                    });
                });
                if let Some(label) = view.custom_label {
                    ui.add_space(SPACE_1);
                    ui.add(egui::Label::new(ui_kit::text_muted_body(pal, label)).wrap(true));
                }
                ui.add_space(SPACE_2);
                draw_spread_page(ui, pal, page_size, view.texture, view.is_blank);
            },
        );
    });
}

/// Draws one page of the spread: a paper frame with drop shadow and either the rasterized page
/// texture, a "Blank" placeholder for padding sides, or a "Preview unavailable" hint when
/// rasterization failed (e.g. GDI+ could not start).
fn draw_spread_page(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    page_size: egui::Vec2,
    texture: Option<&egui::TextureHandle>,
    is_blank: bool,
) {
    let (rect, _response) = ui.allocate_exact_size(page_size, egui::Sense::hover());
    let painter = ui.painter_at(rect.expand(SPACE_1));
    painter.rect_filled(
        rect.translate(egui::vec2(2.0_f32, 3.0_f32)),
        RADIUS_SM,
        egui::Color32::from_black_alpha(36),
    );
    painter.rect_filled(rect, RADIUS_SM, pal.paper_fill);
    painter.rect_stroke(
        rect,
        RADIUS_SM,
        egui::Stroke::new(
            1.0_f32,
            if is_blank {
                pal.border
            } else {
                pal.paper_border
            },
        ),
    );
    if is_blank {
        painter.rect_stroke(
            rect.shrink(SPACE_3),
            RADIUS_SM,
            egui::Stroke::new(1.0_f32, pal.border),
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Blank",
            egui::FontId::proportional(TYPE_LABEL),
            pal.text_muted,
        );
    } else if let Some(tex) = texture {
        painter.image(
            tex.id(),
            rect.shrink(1.0_f32),
            egui::Rect::from_min_max(egui::pos2(0.0_f32, 0.0_f32), egui::pos2(1.0_f32, 1.0_f32)),
            egui::Color32::WHITE,
        );
    } else {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Preview unavailable",
            egui::FontId::proportional(TYPE_CAPTION),
            pal.text_muted,
        );
    }
}

/// Builds one display row for the Find & Replace results list from a search hit.
fn find_result_row(index: usize, hit: &FindHit, selected_index: usize) -> FindResultRow {
    let table_cell = match &hit.target {
        FindTarget::TextFrame => None,
        FindTarget::TableCell { row, col } => Some((*row, *col)),
    };
    let tag = location_tag(hit.page_index, hit.is_master, table_cell);
    let preview = hit.preview.trim();
    let tooltip = if preview.is_empty() {
        tag.clone()
    } else {
        format!("{}  ·  {}", tag, preview)
    };
    let icon = if table_cell.is_some() {
        icons::TABLE
    } else if hit.is_master {
        icons::PAGES
    } else {
        icons::PAGE
    };
    FindResultRow {
        index,
        icon,
        label: find_result_label(&tag, preview, FIND_PREVIEW_CHARS),
        tooltip,
        selected: index == selected_index,
    }
}

/// Renders a one-line status/hint with an info or warning icon. Long messages wrap inside the
/// available width; warning tone is chosen by [`status_warning_tone`].
fn status_line(ui: &mut egui::Ui, pal: &StudioPalette, text: &str) {
    let warning = status_warning_tone(text);
    let color = if warning { pal.warning } else { pal.text_muted };
    let icon = if warning { icons::WARNING } else { icons::INFO };
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icon).size(TYPE_LABEL).color(color));
        ui.add(
            egui::Label::new(egui::RichText::new(text).size(TYPE_SMALL).color(color)).wrap(true),
        );
    });
}

/// Find & Replace dialog (v1.5). All results/status are snapshotted before the window closure so
/// button handlers never hold a borrow into `app.find_hits`; actions are applied after the window
/// closes. IDs: window `oxide_find_replace_dialog`, inputs `oxide_find_query` /
/// `oxide_replace_query`, results scroll `oxide_find_results_scroll`.
fn render_find_replace_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    // Snapshot before borrowing `app` mutably inside the window closure. The hit list/status
    // refresh on the next frame after any action (the actions repaint via the click/Enter).
    let selected_index = app.find_index;
    let result_rows: Vec<FindResultRow> = app
        .find_hits
        .iter()
        .enumerate()
        .map(|(index, hit)| find_result_row(index, hit, selected_index))
        .collect();
    let result_count = app.find_hits.len();
    let find_status = app.find_status.trim().to_string();

    let mut open = true;
    let mut close_clicked = false;
    let mut action: Option<FindDialogAction> = None;
    let mut jump_to: Option<usize> = None;

    let _ = ui_kit::dialog_window(
        ctx,
        FIND_REPLACE_WINDOW_ID,
        icons::SEARCH,
        "Find & Replace",
        FIND_DIALOG_WIDTH,
        false,
        &mut open,
        |ui| {
            // ---- Query fields ------------------------------------------------------------
            // Consume the one-shot focus request first (Ctrl+F / Edit menu sets it on open).
            let want_focus = app.find_focus_requested;
            ui.label(ui_kit::text_label("Find").color(pal.text_main));
            ui.add_space(SPACE_1);
            let find_resp = ui.add(
                egui::TextEdit::singleline(&mut app.find_query)
                    .id_source("oxide_find_query")
                    .hint_text("Search text")
                    .desired_width(f32::INFINITY),
            );
            if want_focus {
                find_resp.request_focus();
                app.find_focus_requested = false;
            }
            ui.add_space(SPACE_2);
            ui.label(ui_kit::text_label("Replace with").color(pal.text_main));
            ui.add_space(SPACE_1);
            ui.add(
                egui::TextEdit::singleline(&mut app.replace_query)
                    .id_source("oxide_replace_query")
                    .hint_text("Replacement text (leave empty to delete the match)")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(SPACE_2);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut app.find_match_case, ui_kit::text_label("Match case"));
                ui.checkbox(&mut app.find_whole_word, ui_kit::text_label("Whole words"));
                ui.checkbox(
                    &mut app.find_current_page_only,
                    ui_kit::text_label("Current page only"),
                );
                ui.checkbox(
                    &mut app.find_include_master,
                    ui_kit::text_label("Include master page"),
                );
            });

            // Buttons that operate on the query are disabled while the query is empty (the app
            // also reports "Enter text to find." if called directly).
            let can_find = !app.find_query.is_empty();
            if can_find && find_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                action = Some(FindDialogAction::FindAll);
            }

            // ---- Results card ------------------------------------------------------------
            ui.add_space(SPACE_3);
            ui_kit::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        ui_kit::text_section(format!("{}  Results", icons::SEARCH))
                            .color(pal.text_main),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if result_count > 0 {
                            ui_kit::badge(
                                ui,
                                &pal,
                                &match_count_label(result_count),
                                BadgeTone::Accent,
                            );
                        }
                    });
                });
                ui.add_space(SPACE_1);
                let status_text = if !find_status.is_empty() {
                    find_status.as_str()
                } else if result_count == 0 {
                    "Enter a search term and press Enter or Find All."
                } else {
                    "Select a result to jump to it, or step through with Find Next and Find Previous."
                };
                status_line(ui, &pal, status_text);
                if !result_rows.is_empty() {
                    ui.add_space(SPACE_2);
                    egui::ScrollArea::vertical()
                        .id_source("oxide_find_results_scroll")
                        .max_height(FIND_RESULTS_MAX_HEIGHT)
                        .show(ui, |ui| {
                            for row in &result_rows {
                                if ui_kit::nav_row(ui, &pal, row.icon, &row.label, row.selected)
                                    .on_hover_text(&row.tooltip)
                                    .clicked()
                                {
                                    jump_to = Some(row.index);
                                }
                            }
                        });
                }
            });

            // ---- Footer actions ----------------------------------------------------------
            ui_kit::dialog_footer(ui, |ui| {
                // Right-to-left: Find All is primary/rightmost; Close is leftmost. Visual order:
                // [Close] [Find Previous] [Find Next] [Replace] [Replace All] [Find All].
                let find_all = ui
                    .add_enabled_ui(can_find, |ui| {
                        ui_kit::primary_button(ui, &pal, Some(icons::SEARCH), "Find All")
                    })
                    .inner;
                let find_all = if can_find {
                    find_all.on_hover_text("List every match in the document")
                } else {
                    find_all.on_disabled_hover_text("Enter text to find first")
                };
                if find_all.clicked() {
                    action = Some(FindDialogAction::FindAll);
                }
                ui.add_space(SPACE_1);
                let replace_all = ui
                    .add_enabled_ui(can_find, |ui| {
                        ui_kit::secondary_button(ui, &pal, Some(icons::CHECK), "Replace All")
                    })
                    .inner;
                let replace_all = if can_find {
                    replace_all.on_hover_text("Replace every match in the current scope")
                } else {
                    replace_all.on_disabled_hover_text("Enter text to find first")
                };
                if replace_all.clicked() {
                    action = Some(FindDialogAction::ReplaceAll);
                }
                ui.add_space(SPACE_1);
                let replace = ui
                    .add_enabled_ui(can_find, |ui| {
                        ui_kit::secondary_button(ui, &pal, Some(icons::RENAME), "Replace")
                    })
                    .inner;
                let replace = if can_find {
                    replace.on_hover_text("Replace the selected/current match")
                } else {
                    replace.on_disabled_hover_text("Enter text to find first")
                };
                if replace.clicked() {
                    action = Some(FindDialogAction::Replace);
                }
                ui.add_space(SPACE_2);
                let next = ui
                    .add_enabled_ui(can_find, |ui| {
                        ui_kit::secondary_button(ui, &pal, Some(icons::ARROW_RIGHT), "Find Next")
                    })
                    .inner;
                let next = if can_find {
                    next.on_hover_text("Refresh matches and jump to the next one")
                } else {
                    next.on_disabled_hover_text("Enter text to find first")
                };
                if next.clicked() {
                    action = Some(FindDialogAction::FindNext);
                }
                ui.add_space(SPACE_1);
                let previous = ui
                    .add_enabled_ui(can_find, |ui| {
                        ui_kit::secondary_button(ui, &pal, Some(icons::ARROW_LEFT), "Find Previous")
                    })
                    .inner;
                let previous = if can_find {
                    previous.on_hover_text("Refresh matches and jump to the previous one")
                } else {
                    previous.on_disabled_hover_text("Enter text to find first")
                };
                if previous.clicked() {
                    action = Some(FindDialogAction::FindPrevious);
                }
                ui.add_space(SPACE_2);
                let close = ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close");
                if close.on_hover_text("Close Find & Replace").clicked() {
                    close_clicked = true;
                }
            });
        },
    );

    // Apply deferred actions after the window closure. Closing via X/Close only clears the dialog
    // flag; the app's Escape path (ui_update::cancel_top_dialog) additionally clears hits/status.
    if !open || close_clicked {
        app.show_find_replace_dialog = false;
    }
    if let Some(idx) = jump_to {
        let _ = app.jump_to_find_hit(idx);
    }
    match action {
        Some(FindDialogAction::FindAll) => {
            let count = app.find_refresh();
            if count > 0 {
                let _ = app.jump_to_find_hit(0);
            }
        }
        Some(FindDialogAction::FindNext) => {
            let _ = app.find_next_hit(true);
        }
        Some(FindDialogAction::FindPrevious) => {
            let _ = app.find_next_hit(false);
        }
        Some(FindDialogAction::Replace) => {
            let _ = app.replace_current_find();
        }
        Some(FindDialogAction::ReplaceAll) => {
            let _ = app.replace_all_find();
        }
        None => {}
    }
}

/// Snippets & Templates library dialog (v1.5). Lists are re-read each frame (cheap) and cloned
/// into locals before the window closure, so entry rows never hold a borrow into `app` while
/// save/insert/delete/open actions mutate it. IDs: window `oxide_library_dialog`, inputs
/// `oxide_snippet_name_input` / `oxide_template_name_input`, list scrolls
/// `oxide_library_snippets_scroll` / `oxide_library_templates_scroll`.
/// Curated shape, text, and image looks. The gallery is a modal-style workflow window: clicking a
/// card applies that preset to every matching unlocked selected object and leaves the window open
/// so a second look can be tried immediately.
fn render_style_gallery_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    use crate::style_gallery::{GalleryCategory, GalleryPreset};

    let mut open = app.show_style_gallery;
    let mut category = app.style_gallery_category;
    let mut search = app.style_gallery_search.clone();
    let selected_count = app
        .selected_ids
        .len()
        .max(if app.selected_id.is_some() { 1 } else { 0 });
    let mut chosen: Option<GalleryPreset> = None;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_style_gallery",
        icons::SWATCHES,
        "Style Gallery",
        700.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    if selected_count == 0 {
                        "Select one or more objects, then choose a look below.".to_string()
                    } else {
                        format!(
                            "{} selected object(s). Choosing a card applies it to every matching object.",
                            selected_count
                        )
                    },
                ),
            );
            ui.add_space(SPACE_1);
            ui.horizontal_wrapped(|ui| {
                for candidate in GalleryCategory::ALL {
                    if ui
                        .selectable_label(category == *candidate, candidate.label())
                        .clicked()
                    {
                        category = *candidate;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Search:");
                ui.add(
                    egui::TextEdit::singleline(&mut search)
                        .hint_text("Search styles...")
                        .desired_width(240.0_f32),
                );
                if !search.is_empty()
                    && ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Clear").clicked()
                {
                    search.clear();
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(390.0_f32)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for &preset in GalleryPreset::ALL.iter().filter(|preset| {
                            preset.category() == category && preset.matches_search(&search)
                        }) {
                            let [r, g, b, a] = preset.swatch();
                            let fill = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
                            let luminance = (0.2126_f32 * r as f32
                                + 0.7152_f32 * g as f32
                                + 0.0722_f32 * b as f32)
                                / 255.0_f32;
                            let ink = if luminance > 0.58_f32 {
                                egui::Color32::from_rgb(20, 26, 36)
                            } else {
                                egui::Color32::from_rgb(250, 250, 248)
                            };
                            let label = format!("{}\n{}", preset.name(), preset.description());
                            let response = ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(label).color(ink).size(12.0_f32),
                                    )
                                    .fill(fill)
                                    .stroke(egui::Stroke::new(1.0_f32, pal.border))
                                    .rounding(8.0_f32)
                                    .min_size(egui::vec2(190.0_f32, 72.0_f32)),
                                )
                                .on_hover_text(format!(
                                    "{}: {}",
                                    preset.name(),
                                    preset.description()
                                ));
                            if response.clicked() {
                                chosen = Some(preset);
                            }
                            ui.add_space(4.0_f32);
                        }
                    });
                });
            ui.add_space(SPACE_1);
            ui.label(
                ui_kit::text_caption(
                    "Shape looks affect fill, stroke, and shadow. Text looks affect color, outline, and shadow. Image looks are non-destructive adjustments.",
                ),
            );
        },
    );
    app.show_style_gallery = open;
    app.style_gallery_category = category;
    app.style_gallery_search = search;
    if let Some(preset) = chosen {
        app.apply_gallery_preset_to_selected(preset);
    }
}

/// Native grouped chart editor. Charts are built from ordinary grouped shapes/text so they print
/// and export through the existing vector pipeline; the data buffer is normalized before use.
fn render_chart_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    use crate::model::{ChartKind, ChartSeries};

    let editing = app.chart_dialog_editing_group.is_some();
    let mut spec = app.chart_dialog_spec.clone();
    charts::normalize_chart_spec(&mut spec);
    let mut open = app.show_chart_dialog;
    let mut apply = false;
    let mut cancel = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_chart_dialog",
        icons::TABLE,
        if editing {
            "Edit Chart"
        } else {
            "Insert Chart"
        },
        760.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Charts are grouped native shapes and text. They print and export as vectors and can be moved, scaled, or styled like any other group.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.horizontal_wrapped(|ui| {
                ui.label("Type:");
                ui_kit::combo_box("chart_kind_combo")
                    .selected_text(spec.kind.label())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut spec.kind, ChartKind::Bar, "Bar");
                        ui.selectable_value(&mut spec.kind, ChartKind::StackedBar, "Stacked Bar");
                        ui.selectable_value(&mut spec.kind, ChartKind::Line, "Line");
                    });
                ui.label("Title:");
                ui.add(
                    egui::TextEdit::singleline(&mut spec.title)
                        .hint_text("Chart title")
                        .desired_width(250.0_f32),
                );
            });
            ui.add_space(SPACE_1);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Add Series").clicked() {
                    let name = format!("Series {}", spec.series.len() + 1);
                    spec.series.push(ChartSeries {
                        name,
                        values: vec![0.0_f32; spec.categories.len()],
                    });
                }
                if ui.button("Remove Series").clicked() && spec.series.len() > 1 {
                    spec.series.pop();
                }
                if ui.button("Add Category").clicked() {
                    spec.categories
                        .push(format!("Category {}", spec.categories.len() + 1));
                    for series in &mut spec.series {
                        series.values.push(0.0_f32);
                    }
                }
                if ui.button("Remove Category").clicked() && spec.categories.len() > 1 {
                    spec.categories.pop();
                    for series in &mut spec.series {
                        series.values.pop();
                    }
                }
                ui.label(ui_kit::text_caption(format!(
                    "{} categories - {} series",
                    spec.categories.len(),
                    spec.series.len()
                )));
            });
            ui.separator();
            egui::ScrollArea::both()
                .max_height(300.0_f32)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("chart_editor_grid")
                        .striped(true)
                        .min_col_width(86.0_f32)
                        .show(ui, |ui| {
                            ui.label(ui_kit::text_accent(&pal, "Category"));
                            for (index, series) in spec.series.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_caption(format!("S{}", index + 1)));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut series.name)
                                            .hint_text("Series name")
                                            .desired_width(95.0_f32),
                                    );
                                });
                            }
                            ui.end_row();
                            for row in 0..spec.categories.len() {
                                ui.add(
                                    egui::TextEdit::singleline(&mut spec.categories[row])
                                        .desired_width(120.0_f32),
                                );
                                for series in &mut spec.series {
                                    let value = series
                                        .values
                                        .get_mut(row)
                                        .expect("chart values are normalized");
                                    ui.add(
                                        egui::DragValue::new(value)
                                            .speed(0.5_f32)
                                            .clamp_range(-1.0e12_f32..=1.0e12_f32),
                                    );
                                }
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(SPACE_1);
            ui.label(ui_kit::text_caption(
                "Values may be negative. Pie charts are not included in this release.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::primary_button(
                    ui,
                    &pal,
                    Some(icons::TABLE),
                    if editing {
                        "Update Chart"
                    } else {
                        "Insert Chart"
                    },
                )
                .clicked()
                {
                    apply = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_chart_dialog = open;
    if apply {
        app.chart_dialog_spec = spec;
        app.apply_chart_dialog();
    } else if cancel || !open {
        app.show_chart_dialog = false;
    } else {
        app.chart_dialog_spec = spec;
    }
}

/// Node-level editor for polygon paths. The buffer is committed atomically so Cancel leaves the
/// document untouched; Insert splits the segment to the following node.
fn render_path_node_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = app.show_path_node_dialog;
    let mut buffer = app.path_node_buffer.clone();
    let mut apply = false;
    let mut cancel = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_path_node_dialog",
        icons::CROP,
        "Edit Path Nodes",
        620.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Nodes use normalized 0..1 coordinates inside the path's bounding box. Insert splits the segment toward the next node.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut buffer.closed, "Closed path");
                if ui.button("Add Node").clicked() {
                    let index = buffer.nodes.len().saturating_sub(1);
                    let next = if buffer.closed && !buffer.nodes.is_empty() {
                        0
                    } else {
                        index
                    };
                    if let (Some(a), Some(b)) = (
                        buffer.nodes.get(index).copied(),
                        buffer.nodes.get(next).copied(),
                    ) {
                        buffer.nodes.push(crate::model::PathNode {
                            x: (a.x + b.x) * 0.5_f32,
                            y: (a.y + b.y) * 0.5_f32,
                        });
                    }
                }
                if ui.button("Remove Last").clicked()
                    && buffer.nodes.len() > if buffer.closed { 3 } else { 2 }
                {
                    buffer.nodes.pop();
                }
                if ui.button("Reverse").clicked() {
                    buffer.nodes.reverse();
                }
                ui.label(ui_kit::text_caption(format!(
                    "{} nodes",
                    buffer.nodes.len()
                )));
            });
            ui.separator();
            let mut insert_after: Option<usize> = None;
            let mut remove_node: Option<usize> = None;
            egui::ScrollArea::vertical()
                .max_height(340.0_f32)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("path_nodes_grid")
                        .striped(true)
                        .min_col_width(64.0_f32)
                        .show(ui, |ui| {
                            ui.label(ui_kit::text_accent(&pal, "#"));
                            ui.label(ui_kit::text_accent(&pal, "X"));
                            ui.label(ui_kit::text_accent(&pal, "Y"));
                            ui.label("");
                            ui.end_row();
                            for (index, node) in buffer.nodes.iter_mut().enumerate() {
                                ui.label(format!("{}", index + 1));
                                ui.add(
                                    egui::DragValue::new(&mut node.x)
                                        .speed(0.005_f32)
                                        .clamp_range(0.0_f32..=1.0_f32),
                                );
                                ui.add(
                                    egui::DragValue::new(&mut node.y)
                                        .speed(0.005_f32)
                                        .clamp_range(0.0_f32..=1.0_f32),
                                );
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button("+")
                                        .on_hover_text("Insert node after")
                                        .clicked()
                                    {
                                        insert_after = Some(index);
                                    }
                                    if ui.small_button("-").on_hover_text("Remove node").clicked() {
                                        remove_node = Some(index);
                                    }
                                });
                                ui.end_row();
                            }
                        });
                });
            if let Some(index) = insert_after {
                if !buffer.nodes.is_empty() {
                    let next = if index + 1 < buffer.nodes.len() {
                        index + 1
                    } else if buffer.closed {
                        0
                    } else {
                        index
                    };
                    let a = buffer.nodes[index];
                    let b = buffer.nodes[next];
                    buffer.nodes.insert(
                        index + 1,
                        crate::model::PathNode {
                            x: (a.x + b.x) * 0.5_f32,
                            y: (a.y + b.y) * 0.5_f32,
                        },
                    );
                }
            }
            if let Some(index) = remove_node {
                let minimum = if buffer.closed { 3 } else { 2 };
                if buffer.nodes.len() > minimum {
                    buffer.nodes.remove(index);
                }
            }
            ui.add_space(SPACE_1);
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::primary_button(ui, &pal, None, "Apply Nodes").clicked() {
                    apply = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_path_node_dialog = open;
    if apply {
        app.path_node_buffer = buffer;
        app.apply_path_node_editor();
    } else if cancel || !open {
        app.show_path_node_dialog = false;
    } else {
        app.path_node_buffer = buffer;
    }
}

/// Export Studio presets for the common delivery targets. The profiles intentionally map onto
/// the existing vector/raster PDF builders; grayscale is applied by the raster builder.
fn render_export_studio_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    use crate::model::PdfJpegQuality;

    let mut open = app.show_export_studio;
    let mut selected: Option<usize> = None;
    let mut export_clicked = false;
    let mut print_setup_clicked = false;
    let mut close_clicked = false;
    let mut load_custom_icc = false;
    let mut clear_custom_icc = false;

    type ExportProfile = (
        &'static str,
        &'static str,
        f32,
        bool,
        PdfJpegQuality,
        bool,
        bool,
        bool,
    );
    let profiles: [ExportProfile; 6] = [
        (
            "Screen RGB",
            "Fast vector PDF for review",
            150.0_f32,
            true,
            PdfJpegQuality::Auto,
            false,
            false,
            false,
        ),
        (
            "Office Print",
            "Flattened 300 DPI raster",
            300.0_f32,
            false,
            PdfJpegQuality::High,
            false,
            false,
            false,
        ),
        (
            "Press Ready",
            "Vector 300 DPI with crop marks",
            300.0_f32,
            true,
            PdfJpegQuality::Maximum,
            true,
            false,
            false,
        ),
        (
            "Grayscale Proof",
            "Flattened grayscale raster",
            300.0_f32,
            false,
            PdfJpegQuality::High,
            false,
            true,
            false,
        ),
        (
            "Flattened Archival",
            "Opaque 300 DPI raster, max JPEG",
            300.0_f32,
            false,
            PdfJpegQuality::Maximum,
            false,
            false,
            false,
        ),
        (
            "Tagged Accessible",
            "Vector PDF with structure tags",
            300.0_f32,
            true,
            PdfJpegQuality::High,
            false,
            false,
            true,
        ),
    ];

    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_export_studio",
        icons::PDF,
        "Export Studio",
        640.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Choose a delivery profile, then export. Profiles set DPI, vector/raster PDF mode, JPEG quality, crop marks, grayscale, and tagging.",
                ),
            );
            ui.add_space(SPACE_1);
            for (index, profile) in profiles.iter().enumerate() {
                let (name, detail, dpi, vector, quality, marks, grayscale, tagged) = profile;
                let mode = if *vector { "vector" } else { "raster" };
                let card = format!(
                    "{}  -  {} DPI {}  -  {}\n{}",
                    name,
                    dpi.round(),
                    mode,
                    quality.label(),
                    detail
                );
                if ui
                    .add_sized(
                        [580.0_f32, 46.0_f32],
                        egui::Button::new(egui::RichText::new(card).size(12.0_f32)),
                    )
                    .on_hover_text(format!(
                        "{}: {}{}{}{}",
                        name,
                        detail,
                        if *marks { " + crop marks" } else { "" },
                        if *grayscale { " + grayscale" } else { "" },
                        if *tagged { " + tagged PDF" } else { "" }
                    ))
                    .clicked()
                {
                    selected = Some(index);
                }
                ui.add_space(3.0_f32);
            }
            ui.add_space(SPACE_1);
            ui.label(
                ui_kit::text_caption(
                    "Current build supports RGB/sRGB, custom RGB OutputIntent profiles, and flattened grayscale profiles. True CMYK conversion and certified PDF/A are not included; the optional sRGB OutputIntent declares RGB content without converting it.",
                ),
            );
            ui.checkbox(
                &mut app.export_studio_srgb_intent,
                "Embed sRGB ICC OutputIntent (from the system color profile)",
            )
            .on_hover_text(
                "Declares RGB content as sRGB in the PDF; does not convert CMYK or soft-proof other profiles.",
            );
            ui.horizontal(|ui| {
                if ui.button("Load Custom RGB ICC...").clicked() {
                    load_custom_icc = true;
                }
                if app.export_studio_custom_icc.is_some() && ui.button("Clear Custom ICC").clicked()
                {
                    clear_custom_icc = true;
                }
            });
            if let Some(name) = &app.export_studio_custom_icc_name {
                ui.label(format!(
                    "Custom OutputIntent: {} (overrides the sRGB option; RGB profiles only)",
                    name
                ));
            }
            ui.separator();
            ui.label(ui_kit::text_muted(
                &pal,
                format!(
                    "Current output: {:.0} DPI, {}, {}, crop marks {}, grayscale {}.",
                    app.print_setup_settings.print_dpi.round(),
                    if app.print_setup_settings.pdf_vector {
                        "vector"
                    } else {
                        "raster"
                    },
                    app.print_setup_settings.pdf_jpeg_quality.label(),
                    if app.export_crop_marks || app.print_setup_settings.draw_crop_marks {
                        "on"
                    } else {
                        "off"
                    },
                    if app.export_studio_grayscale {
                        "on"
                    } else {
                        "off"
                    }
                ),
            ));
            ui.add_space(SPACE_1);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(!app.job_active(), |ui| {
                        ui_kit::primary_button(ui, &pal, Some(icons::PDF), "Export PDF")
                    })
                    .inner
                    .clicked()
                {
                    export_clicked = true;
                }
                if ui_kit::secondary_button(ui, &pal, Some(icons::PRINT), "Print Setup...")
                    .clicked()
                {
                    print_setup_clicked = true;
                }
                if ui_kit::ghost_button(ui, &pal, None, "Close").clicked() {
                    close_clicked = true;
                }
            });
        },
    );
    app.show_export_studio = open;
    if load_custom_icc {
        app.load_custom_icc_output_intent();
    }
    if clear_custom_icc {
        app.clear_custom_icc_output_intent();
    }
    if let Some(index) = selected {
        let (name, _, dpi, vector, quality, marks, grayscale, tagged) = profiles[index];
        app.print_setup_settings.print_dpi = dpi;
        app.print_setup_settings.pdf_vector = vector;
        app.print_setup_settings.pdf_jpeg_quality = quality;
        app.print_setup_settings.draw_crop_marks = marks;
        app.export_crop_marks = marks;
        app.export_studio_grayscale = grayscale;
        app.print_setup_settings.pdf_tagged = tagged;
        app.export_studio_srgb_intent = matches!(name, "Press Ready" | "Flattened Archival");
        app.notify(format!("Export Studio profile: {}", name));
    }
    if export_clicked {
        app.show_export_studio = false;
        app.export_pdf_to_file(true);
    } else if print_setup_clicked {
        app.show_export_studio = false;
        app.open_print_setup_dialog();
    } else if close_clicked || !open {
        app.show_export_studio = false;
    }
}

/// Simple generated index: the user supplies terms, and Oxide searches body text and table cells
/// for whole-word matches, then inserts an editable term/page table at the page top margin.
fn render_index_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = app.show_index_dialog;
    let mut terms = app.index_terms_buffer.clone();
    let mut build = false;
    let mut cancel = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_index_dialog",
        icons::TABLE,
        "Build Index",
        620.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Enter index terms separated by commas, semicolons, or new lines. Matching is case-insensitive and whole-word across text frames and table cells.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.add(
                egui::TextEdit::multiline(&mut terms)
                    .desired_rows(10)
                    .desired_width(560.0_f32)
                    .hint_text("Term, Another term\nThird term"),
            );
            ui.add_space(SPACE_1);
            ui.label(ui_kit::text_caption(
                "The generated index is an editable table inserted at the current page's top margin. Remove unmatched terms or regenerate after text changes. Append Selected Text reads the first non-empty line of the selected text frame.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::primary_button(ui, &pal, Some(icons::TABLE), "Build Index").clicked() {
                    build = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Append Selected Text")
                    .on_hover_text(
                        "Append the first non-empty line of the selected text frame as an index term",
                    )
                    .clicked()
                {
                    app.append_selected_text_to_index_terms(&mut terms);
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_index_dialog = open;
    if build {
        app.index_terms_buffer = terms.clone();
        if app.insert_index_from_terms(&terms) {
            app.show_index_dialog = false;
        }
    } else if cancel || !open {
        app.show_index_dialog = false;
    } else {
        app.index_terms_buffer = terms;
    }
}

fn render_shape_overlay_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    let mut open = app.show_shape_overlay_dialog;
    let mut color = egui::Color32::from_rgb(
        app.shape_overlay_color[0],
        app.shape_overlay_color[1],
        app.shape_overlay_color[2],
    );
    let mut opacity = app.shape_overlay_opacity;
    let mut blend = app.shape_overlay_blend;
    let mut apply = false;
    let mut remove = false;
    let mut cancel = false;
    let selected_label = app.selected_element_name();
    let has_overlay = app.selected_shape_overlay().is_some();
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_shape_overlay_dialog",
        icons::FILL,
        "Shape Color Overlay",
        540.0_f32,
        true,
        &mut open,
        |ui| {
            if let Some(label) = &selected_label {
                ui.label(format!("Selected shape: {}", label));
            } else {
                ui.label(ui_kit::text_caption("Select a shape first."));
            }
            ui.add_space(SPACE_1);
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "The overlay blends the shape's fill and stroke colors while keeping its alpha and geometry. Shadows are not tinted.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.horizontal(|ui| {
                ui.label("Color:");
                let _ = egui::color_picker::color_edit_button_srgba(
                    ui,
                    &mut color,
                    egui::color_picker::Alpha::Opaque,
                );
            });
            ui_kit::labeled_slider(
                ui,
                "Opacity",
                egui::Slider::new(&mut opacity, 0.0_f32..=100.0_f32).suffix("%"),
            );
            ui.horizontal(|ui| {
                ui.label("Blend:");
                ui_kit::combo_box("shape_overlay_blend_cb")
                    .selected_text(blend.label())
                    .show_ui(ui, |ui| {
                        for mode in OverlayBlendMode::ALL {
                            ui.selectable_value(&mut blend, mode, mode.label());
                        }
                    });
            });
            ui.label(ui_kit::text_caption(
                "This is shape-only; text and picture color overlays are separate.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if selected_label.is_some()
                    && ui_kit::primary_button(ui, &pal, Some(icons::FILL), "Apply Overlay")
                        .clicked()
                {
                    apply = true;
                }
                if has_overlay
                    && ui_kit::secondary_button(ui, &pal, Some(icons::TRASH), "Remove Overlay")
                        .clicked()
                {
                    remove = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_shape_overlay_dialog = open;
    let bytes = color.to_array();
    app.shape_overlay_color = [bytes[0], bytes[1], bytes[2], 255];
    app.shape_overlay_opacity = opacity;
    app.shape_overlay_blend = blend;
    if apply {
        if app.apply_shape_overlay_from_selection(ColorOverlay {
            color: app.shape_overlay_color,
            opacity: opacity / 100.0_f32,
            blend,
        }) {
            app.show_shape_overlay_dialog = false;
        }
    } else if remove {
        if app.remove_shape_overlay_from_selection() {
            app.show_shape_overlay_dialog = false;
        }
    } else if cancel || !open {
        app.show_shape_overlay_dialog = false;
    }
}

fn render_preferences_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    const TABS: [(&str, &str); 7] = [
        (icons::SETTINGS, "General"),
        (icons::TRIM, "Units & Editing"),
        (icons::PALETTE, "Appearance"),
        (icons::MARGINS, "Guides & Snapping"),
        (icons::IMAGE, "Images & Assets"),
        (icons::CLOCK, "Autosave & Recovery"),
        (icons::DIAGNOSTICS, "Advanced"),
    ];
    let mut open = app.show_preferences_dialog;
    let mut settings = app.studio_settings.clone();
    let old_scale = settings.ui_scale;
    let old_dark = settings.dark_mode;
    let mut dirty = false;
    let mut close_clicked = false;
    let mut open_app_data = false;
    let mut run_print_diagnostics = false;
    let mut rebuild_font_cache = false;
    let mut replay_tour = false;
    // Keep the window height stable between tabs, but let the scroll viewport use the
    // available body height. The old fixed 340pt viewport left a large blank strip above
    // the footer while still clipping the longest tab (Guides & Snapping).
    let screen_height = ctx.input(|input| input.screen_rect().height());
    let dialog_height = 540.0_f32.min((screen_height - 80.0_f32).max(200.0_f32));
    let body_height = (dialog_height - 120.0_f32).max(100.0_f32);
    let _ = ui_kit::dialog_window_sized(
        ctx,
        "oxide_preferences_dialog_v3",
        icons::SETTINGS,
        "Preferences",
        800.0_f32,
        dialog_height,
        true,
        &mut open,
        |ui| {
            ui.label(ui_kit::text_caption(
                "Changes apply immediately and save automatically. Preferences govern new actions and workspace behavior; page size, margins, and print/PDF setup remain document-specific.",
            ));
            ui.separator();
            ui.horizontal_top(|ui| {
                egui::Frame::none()
                    .fill(pal.deck_bg)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border))
                    .rounding(egui::Rounding::same(RADIUS_MD))
                    .inner_margin(egui::Margin::same(SPACE_2))
                    .show(ui, |ui| {
                    ui.vertical(|ui| {
                    ui.set_width(175.0_f32);
                    ui.set_min_width(175.0_f32);
                    for (idx, (icon, label)) in TABS.iter().enumerate() {
                        let selected = app.preferences_tab == idx;
                        let response = ui.add(
                            egui::Button::new(
                                egui::RichText::new(format!("{}  {}", icon, label)).font(
                                    if selected {
                                        semibold_font(TYPE_LABEL)
                                    } else {
                                        egui::FontId::proportional(TYPE_LABEL)
                                    },
                                ),
                            )
                            .min_size(egui::vec2(167.0_f32, 30.0_f32))
                            .selected(selected)
                            .wrap(true),
                        );
                        if response.clicked() {
                            app.preferences_tab = idx;
                        }
                    }
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 8.0_f32).max(360.0_f32));
                    egui::ScrollArea::vertical()
                        .max_height(body_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            match app.preferences_tab {
                            0 => {
                                ui.heading("General");
                                ui.label(ui_kit::text_caption(
                                    "Startup, exit, and update behavior.",
                                ));
                                ui.add_space(6.0_f32);
                                if ui
                                    .checkbox(
                                        &mut settings.confirm_unsaved_on_exit,
                                        "Prompt before closing with unsaved documents",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "When off, unsaved work is written to recovery data before the window closes when possible.",
                                ));
                                if ui
                                    .checkbox(
                                        &mut settings.check_updates_on_startup,
                                        "Check for updates on startup",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                if ui
                                    .checkbox(
                                        &mut settings.refresh_generated_before_save,
                                        "Refresh generated TOC/Index and note frames before saving",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "Uses the current document content and does not add an undo step. Existing Page Footnotes frames are refreshed; missing frames are not auto-created by save.",
                                ));
                                if ui
                                    .checkbox(
                                        &mut settings.auto_refresh_generated_content,
                                        "Auto-refresh generated TOC/Index and note frames after edits settle",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "Off by default. Waits until text/cell editing is inactive and skips while a generated frame is selected. Does not add undo steps.",
                                ));
                                ui.add_space(10.0_f32);
                                ui.label(egui::RichText::new("Help & tours").strong());
                                if ui_kit::secondary_button(
                                    ui,
                                    &pal,
                                    Some(icons::INFO),
                                    "Replay Welcome Tour...",
                                )
                                .clicked()
                                {
                                    replay_tour = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "The tour explains the workspace, pages, guides, and basic print flow.",
                                ));
                            }
                            1 => {
                                ui.heading("Units & Editing");
                                ui.label(ui_kit::text_caption(
                                    "Defaults for newly created documents and interactions.",
                                ));
                                ui.add_space(6.0_f32);
                                ui.label("Default measurement unit for new blank documents");
                                ui_kit::combo_box("preferences_default_unit")
                                    .selected_text(settings.default_unit_system.label())
                                    .show_ui(ui, |ui| {
                                        for (unit, label) in [
                                            (crate::units::UnitSystem::Inches, "Inches (in)"),
                                            (
                                                crate::units::UnitSystem::Millimeters,
                                                "Millimeters (mm)",
                                            ),
                                            (
                                                crate::units::UnitSystem::Centimeters,
                                                "Centimeters (cm)",
                                            ),
                                            (crate::units::UnitSystem::Points, "Points (pt)"),
                                        ] {
                                            if ui
                                                .selectable_value(
                                                    &mut settings.default_unit_system,
                                                    unit,
                                                    label,
                                                )
                                                .changed()
                                            {
                                                dirty = true;
                                            }
                                        }
                                    });
                                ui.label(ui_kit::text_caption(
                                    "Existing documents keep their own units; change them in Page Setup or the inspector.",
                                ));
                                ui.add_space(8.0_f32);
                                if ui
                                    .checkbox(
                                        &mut settings.auto_select_inside_groups,
                                        "Click inside a group to select its member",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "Ctrl+click still selects a member; dragging a member still moves the whole group.",
                                ));
                            }
                            2 => {
                                ui.heading("Appearance");
                                ui.label(ui_kit::text_caption(
                                    "Workspace theme and interface scale.",
                                ));
                                ui.add_space(6.0_f32);
                                ui.horizontal(|ui| {
                                    if ui
                                        .selectable_value(
                                            &mut settings.dark_mode,
                                            false,
                                            "Light theme",
                                        )
                                        .changed()
                                    {
                                        dirty = true;
                                    }
                                    if ui
                                        .selectable_value(
                                            &mut settings.dark_mode,
                                            true,
                                            "Dark theme",
                                        )
                                        .changed()
                                    {
                                        dirty = true;
                                    }
                                });
                                ui.add_space(8.0_f32);
                                ui.label("Interface scale");
                                for (scale, label) in [
                                    (1.0_f32, "100% — Compact"),
                                    (1.15_f32, "115% — Comfortable"),
                                    (1.25_f32, "125% — High-DPI"),
                                    (1.5_f32, "150% — Largest"),
                                ] {
                                    if ui
                                        .selectable_value(&mut settings.ui_scale, scale, label)
                                        .changed()
                                    {
                                        dirty = true;
                                    }
                                }
                                ui.add_space(8.0_f32);
                                ui.label(ui_kit::text_caption(
                                    "The theme and scale also have quick controls in the main toolbar.",
                                ));
                            }
                            3 => {
                                ui.heading("Guides & Snapping");
                                ui.label(ui_kit::text_caption(
                                    "Default magnetic snapping behavior. Per-candidate controls are also available in Interaction & Snapping.",
                                ));
                                ui.add_space(6.0_f32);
                                let magnetic = settings.magnetic_snapping;
                                for (value, label) in [
                                    (&mut settings.magnetic_snapping, "Magnetic snapping"),
                                    (&mut settings.snap_to_page_edges, "Page edges"),
                                    (&mut settings.snap_to_page_centers, "Page centers"),
                                    (&mut settings.snap_to_margins, "Margin guides"),
                                    (&mut settings.snap_to_column_guides, "Column guides"),
                                    (&mut settings.snap_to_guides, "Ruler guides"),
                                    (&mut settings.snap_to_grid, "Alignment grid"),
                                    (&mut settings.snap_to_object_edges, "Object edges"),
                                    (&mut settings.snap_to_object_centers, "Object centers"),
                                ] {
                                    if ui
                                        .add_enabled(
                                            magnetic,
                                            egui::Checkbox::new(value, label),
                                        )
                                        .changed()
                                    {
                                        dirty = true;
                                    }
                                }
                                ui.add_space(8.0_f32);
                                if ui_kit::labeled_slider(
                                    ui,
                                    "Snap threshold",
                                    egui::Slider::new(
                                        &mut settings.snap_threshold_px,
                                        2.0_f32..=24.0_f32,
                                    )
                                    .suffix(" px"),
                                )
                                    .changed()
                                {
                                    dirty = true;
                                }
                            }
                            4 => {
                                ui.heading("Images & Assets");
                                ui.label(ui_kit::text_caption(
                                    "Defaults for imported images and external asset handling.",
                                ));
                                ui.add_space(6.0_f32);
                                if ui
                                    .checkbox(
                                        &mut settings.lock_picture_aspect_ratio_on_insert,
                                        "Lock aspect ratio on newly inserted pictures",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "The lock can still be toggled per picture in the inspector after insertion.",
                                ));
                                ui.add_space(8.0_f32);
                                if ui
                                    .checkbox(
                                        &mut settings.copy_external_images_to_project,
                                        "Copy external images into the project",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "When off, file imports remain linked to their original path; raster clipboard data still needs a managed file.",
                                ));
                            }
                            5 => {
                                ui.heading("Autosave & Recovery");
                                ui.label(ui_kit::text_caption(
                                    "Background recovery snapshots for tabs with unsaved edits.",
                                ));
                                ui.add_space(6.0_f32);
                                if ui
                                    .checkbox(
                                        &mut settings.autosave_enabled,
                                        "Enable background autosave",
                                    )
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.add_space(8.0_f32);
                                if ui
                                    .add_enabled_ui(settings.autosave_enabled, |ui| {
                                        ui_kit::labeled_slider(
                                            ui,
                                            "Autosave every",
                                            egui::Slider::new(
                                                &mut settings.autosave_interval_seconds,
                                                15..=1800,
                                            )
                                            .suffix(" seconds"),
                                        )
                                    })
                                    .inner
                                    .changed()
                                {
                                    dirty = true;
                                }
                                ui.label(ui_kit::text_caption(
                                    "Recovery files are written to the per-user app-data folder. If autosave is off, normal save is still available at any time.",
                                ));
                                ui.add_space(8.0_f32);
                                if ui_kit::secondary_button(
                                    ui,
                                    &pal,
                                    Some(icons::FOLDER),
                                    "Open App Data Folder",
                                )
                                .clicked()
                                {
                                    open_app_data = true;
                                }
                            }
                            _ => {
                                ui.heading("Advanced");
                                ui.label(ui_kit::text_caption(
                                    "Diagnostics, preferences storage, and maintenance.",
                                ));
                                ui.add_space(6.0_f32);
                                ui.label(format!(
                                    "Settings file: {}",
                                    crate::theme::app_data_path(crate::theme::SETTINGS_FILE).display()
                                ));
                                ui.add_space(8.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::DIAGNOSTICS),
                                        "Print Diagnostics...",
                                    )
                                    .clicked()
                                    {
                                        run_print_diagnostics = true;
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::FOLDER),
                                        "Open Crash Log / App Data",
                                    )
                                    .clicked()
                                    {
                                        open_app_data = true;
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::ROTATE_CW),
                                        "Rebuild Font Cache",
                                    )
                                    .clicked()
                                    {
                                        rebuild_font_cache = true;
                                    }
                                });
                                ui.label(ui_kit::text_caption(
                                    "Print Diagnostics writes print_diagnostics.txt to the app-data folder. Open Crash Log / App Data opens the crash log if present, otherwise the app-data folder. Rebuild Font Cache reindexes installed system fonts for immediate use. Preferences are stored separately from project files.",
                                ));
                            }
                            }
                            ui.add_space(8.0_f32);
                        });
                });
            });
            ui_kit::dialog_footer(ui, |ui| {
                if ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
                    close_clicked = true;
                }
            });
        },
    );
    let dark_changed = settings.dark_mode != old_dark;
    let scale_changed = (settings.ui_scale - old_scale).abs() > 0.001_f32;
    app.studio_settings = settings;
    if dirty {
        app.studio_settings.save();
    }
    if dark_changed {
        app.dark_mode = app.studio_settings.dark_mode;
        crate::theme::apply_studio_theme(ctx, app.dark_mode);
        ctx.request_repaint();
    }
    if scale_changed {
        app.scale_factor = app.studio_settings.ui_scale;
        ctx.set_pixels_per_point(app.scale_factor);
    }
    if close_clicked {
        open = false;
    }
    app.show_preferences_dialog = open;
    if open_app_data {
        app.open_crash_log_or_app_data();
    }
    if run_print_diagnostics {
        app.run_print_diagnostics();
    }
    if rebuild_font_cache {
        app.rebuild_font_cache();
    }
    if replay_tour {
        app.show_preferences_dialog = false;
        app.replay_onboarding();
    }
}

fn render_symbol_manager_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    let mut open = app.show_symbol_manager_dialog;
    let symbols: Vec<(u64, String, usize)> = app
        .doc
        .symbols
        .iter()
        .map(|(id, symbol)| {
            let instances = app
                .doc
                .symbol_groups
                .values()
                .filter(|linked| **linked == *id)
                .count();
            (*id, symbol.name.clone(), instances)
        })
        .collect();
    let mut insert_id: Option<u64> = None;
    let mut rename_id: Option<u64> = None;
    let mut delete_id: Option<u64> = None;
    let mut duplicate_id: Option<u64> = None;
    let mut template_id: Option<u64> = None;
    let mut cancel = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_symbol_manager_dialog",
        icons::FADERS,
        "Symbol Manager",
        620.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(ui_kit::text_muted(
                &pal,
                "Symbol definitions and linked instance counts. Insert keeps this manager open; Rename opens the rename dialog; Duplicate creates a new definition; Template opens the template editor; Delete detaches instances into normal groups.",
            ));
            ui.add_space(SPACE_1);
            if symbols.is_empty() {
                ui.label(ui_kit::text_caption("No symbols yet."));
            } else {
                egui::ScrollArea::vertical()
                    .max_height(300.0_f32)
                    .show(ui, |ui| {
                        for (id, name, instances) in &symbols {
                            ui.horizontal(|ui| {
                                ui.label(ui_kit::text_label(name));
                                ui.label(ui_kit::text_muted(
                                    &pal,
                                    format!("{} instance(s)", instances),
                                ));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui_kit::secondary_button(
                                            ui,
                                            &pal,
                                            Some(icons::TRASH),
                                            "Delete",
                                        )
                                        .clicked()
                                        {
                                            delete_id = Some(*id);
                                        }
                                        if ui_kit::secondary_button(
                                            ui,
                                            &pal,
                                            Some(icons::RENAME),
                                            "Rename...",
                                        )
                                        .clicked()
                                        {
                                            rename_id = Some(*id);
                                        }
                                        if ui_kit::secondary_button(
                                            ui,
                                            &pal,
                                            Some(icons::PLUS),
                                            "Duplicate",
                                        )
                                        .clicked()
                                        {
                                            duplicate_id = Some(*id);
                                        }
                                        if ui_kit::secondary_button(
                                            ui,
                                            &pal,
                                            Some(icons::FADERS),
                                            "Template...",
                                        )
                                        .on_hover_text(
                                            "Edit the symbol's template element names, duplicates, and removals",
                                        )
                                        .clicked()
                                        {
                                            template_id = Some(*id);
                                        }
                                        if ui_kit::secondary_button(
                                            ui,
                                            &pal,
                                            Some(icons::GROUP),
                                            "Insert",
                                        )
                                        .clicked()
                                        {
                                            insert_id = Some(*id);
                                        }
                                    },
                                );
                            });
                            ui.separator();
                        }
                    });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::secondary_button(ui, &pal, None, "Close").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_symbol_manager_dialog = open;
    if let Some(id) = insert_id {
        app.insert_symbol_instance(id);
    }
    if let Some(id) = delete_id {
        app.delete_symbol(id);
    }
    if let Some(id) = duplicate_id {
        app.duplicate_symbol(id);
    }
    if let Some(id) = rename_id {
        app.show_symbol_manager_dialog = false;
        app.open_symbol_rename_dialog(id);
    } else if let Some(id) = template_id {
        app.show_symbol_manager_dialog = false;
        app.open_symbol_template_dialog(id);
    } else if cancel || !open {
        app.show_symbol_manager_dialog = false;
    }
}

fn render_symbol_template_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    let mut open = app.show_symbol_template_dialog;
    let symbol_id = app.symbol_template_id;
    let symbol_name = symbol_id
        .and_then(|id| app.doc.symbols.get(&id))
        .map(|symbol| symbol.name.clone());
    let mut draft = app.symbol_template_draft.clone();
    let mut apply = false;
    let mut cancel = false;
    let _ = ui_kit::dialog_window_sized(
        ctx,
        "oxide_symbol_template_dialog",
        icons::FADERS,
        "Symbol Template",
        660.0_f32,
        560.0_f32,
        true,
        &mut open,
        |ui| {
            if let Some(name) = &symbol_name {
                ui.label(ui_kit::text_body(format!("Template elements for {}", name)));
            } else {
                ui.label(ui_kit::text_caption("Symbol no longer exists."));
            }
            ui.label(ui_kit::text_caption(
                "Rename, duplicate, or remove template elements here. Geometry, styling, and content are edited from an instance, then applied with Update Symbol from Selection. Applying this editor rebuilds every linked instance.",
            ));
            ui.separator();
            if draft.is_empty() {
                ui.label(ui_kit::text_caption(
                    "The template is empty. Cancel to keep the stored definition.",
                ));
            } else {
                let can_remove = draft.len() > 1;
                egui::ScrollArea::vertical()
                    .max_height(330.0_f32)
                    .show(ui, |ui| {
                        let mut duplicate_index: Option<usize> = None;
                        let mut remove_index: Option<usize> = None;
                        for (index, element) in draft.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!("Element {}", index + 1));
                                ui.add(
                                    egui::TextEdit::singleline(&mut element.name)
                                        .desired_width(190.0_f32)
                                        .hint_text("Element name"),
                                );
                                ui.label(ui_kit::text_muted(
                                    &pal,
                                    format!("{:.0} × {:.0} pt", element.width, element.height),
                                ));
                                if ui_kit::secondary_button(
                                    ui,
                                    &pal,
                                    Some(icons::PLUS),
                                    "Duplicate",
                                )
                                .clicked()
                                {
                                    duplicate_index = Some(index);
                                }
                                if ui
                                    .add_enabled(
                                        can_remove,
                                        egui::Button::new(format!("{}  Remove", icons::TRASH)),
                                    )
                                    .clicked()
                                {
                                    remove_index = Some(index);
                                }
                            });
                            ui.separator();
                        }
                        if let Some(index) = duplicate_index {
                            let mut copy = draft[index].clone();
                            copy.id = 0;
                            copy.x += 8.0_f32;
                            copy.y += 8.0_f32;
                            draft.push(copy);
                        }
                        if let Some(index) = remove_index {
                            if draft.len() > 1 {
                                draft.remove(index);
                            }
                        }
                    });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Apply Template").clicked()
                {
                    apply = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_symbol_template_dialog = open;
    app.symbol_template_draft = draft;
    if apply {
        if let Some(id) = symbol_id {
            if app.replace_symbol_template(id, app.symbol_template_draft.clone()) {
                app.show_symbol_template_dialog = false;
                app.symbol_template_id = None;
                app.symbol_template_draft.clear();
            }
        }
    } else if cancel || !open {
        app.show_symbol_template_dialog = false;
        app.symbol_template_id = None;
        app.symbol_template_draft.clear();
    }
}

fn render_symbol_rename_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    let mut open = app.show_symbol_rename_dialog;
    let mut name = app.symbol_rename_buffer.clone();
    let mut apply = false;
    let mut cancel = false;
    let symbol_id = app.symbol_rename_id;
    let current_name = symbol_id
        .and_then(|id| app.doc.symbols.get(&id))
        .map(|symbol| symbol.name.clone());
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_symbol_rename_dialog",
        icons::RENAME,
        "Rename Symbol",
        500.0_f32,
        true,
        &mut open,
        |ui| {
            if let Some(current) = &current_name {
                ui.label(format!("Current name: {}", current));
            } else {
                ui.label(ui_kit::text_caption("Symbol no longer exists."));
            }
            ui.add_space(SPACE_1);
            ui.add(
                egui::TextEdit::singleline(&mut name)
                    .desired_width(450.0_f32)
                    .hint_text("Symbol name"),
            );
            ui.label(ui_kit::text_caption(
                "Renaming keeps the symbol ID and all linked instances.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if current_name.is_some()
                    && ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Apply Rename")
                        .clicked()
                {
                    apply = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_symbol_rename_dialog = open;
    app.symbol_rename_buffer = name.clone();
    if apply {
        if let Some(id) = symbol_id {
            if app.rename_symbol(id, &name) {
                app.show_symbol_rename_dialog = false;
            }
        }
    } else if cancel || !open {
        app.show_symbol_rename_dialog = false;
    }
}

fn render_curve_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = app.show_curve_dialog;
    let mut curves = app.curve_drafts;
    let mut channel = app.curve_channel.min(3);
    let mut apply = false;
    let mut cancel = false;
    let selected_label = app.selected_element_name();
    let has_picture = app.selected_picture_curves().is_some();
    let channel_names = ["RGB", "Red", "Green", "Blue"];
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_curve_dialog",
        icons::FADERS,
        "Image Curves",
        540.0_f32,
        true,
        &mut open,
        |ui| {
            if let Some(label) = &selected_label {
                ui.label(format!("Selected picture: {}", label));
            } else {
                ui.label(ui_kit::text_caption("Select a picture first."));
            }
            ui.add_space(SPACE_1);
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Edit the master RGB curve or an individual channel curve. Drag the five control points; points are evenly spaced from shadows to highlights.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.horizontal(|ui| {
                ui.label("Channel:");
                ui_kit::combo_box("curve_channel_cb")
                    .selected_text(channel_names[channel])
                    .show_ui(ui, |ui| {
                        for (index, name) in channel_names.iter().enumerate() {
                            ui.selectable_value(&mut channel, index, *name);
                        }
                    });
            });
            ui.add_space(SPACE_1);
            let mut curve = curves[channel];
            let (response, painter) = ui.allocate_painter(
                egui::vec2(360.0_f32, 320.0_f32),
                egui::Sense::click_and_drag(),
            );
            let graph = response.rect.shrink(10.0_f32);
            if response.clicked() || response.dragged() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    let mut nearest: Option<(usize, f32)> = None;
                    for (index, value) in curve.iter().enumerate() {
                        let px = graph.left() + index as f32 / 4.0_f32 * graph.width();
                        let py = graph.bottom() - *value * graph.height();
                        let distance = (pointer.x - px).powi(2) + (pointer.y - py).powi(2);
                        if nearest.is_none_or(|(_, best)| distance < best) {
                            nearest = Some((index, distance));
                        }
                    }
                    if let Some((index, distance)) = nearest {
                        let close_enough = distance <= (graph.width() * 0.09_f32).powi(2);
                        if response.dragged() || close_enough {
                            curve[index] =
                                ((graph.bottom() - pointer.y) / graph.height()).clamp(0.0, 1.0);
                        }
                    }
                }
            }
            painter.rect_filled(graph, 4.0, pal.deck_bg);
            for step in 0..=4 {
                let t = step as f32 / 4.0_f32;
                let x = graph.left() + t * graph.width();
                let y = graph.bottom() - t * graph.height();
                painter.line_segment(
                    [egui::pos2(x, graph.top()), egui::pos2(x, graph.bottom())],
                    egui::Stroke::new(1.0_f32, pal.border),
                );
                painter.line_segment(
                    [egui::pos2(graph.left(), y), egui::pos2(graph.right(), y)],
                    egui::Stroke::new(1.0_f32, pal.border),
                );
            }
            let mut points = Vec::new();
            for step in 0..=80 {
                let x = step as f32 / 80.0_f32;
                let y = crate::image_edit::curve_value(curve, x);
                points.push(egui::pos2(
                    graph.left() + x * graph.width(),
                    graph.bottom() - y * graph.height(),
                ));
            }
            for pair in points.windows(2) {
                painter.line_segment([pair[0], pair[1]], egui::Stroke::new(2.0_f32, pal.accent));
            }
            for (index, value) in curve.iter().enumerate() {
                let x = graph.left() + index as f32 / 4.0_f32 * graph.width();
                let y = graph.bottom() - *value * graph.height();
                painter.circle_filled(egui::pos2(x, y), 5.0, pal.accent);
                painter.circle_stroke(
                    egui::pos2(x, y),
                    5.0,
                    egui::Stroke::new(1.5_f32, pal.panel_bg),
                );
            }
            ui.add_space(SPACE_1);
            ui.label(ui_kit::text_caption(
                "The master curve runs first, then the selected channel curve, after Levels and before shadow/highlight recovery. Alpha is preserved.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if has_picture
                    && ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Apply Curves")
                        .clicked()
                {
                    apply = true;
                }
                if ui_kit::secondary_button(ui, &pal, Some(icons::ROTATE_CCW), "Reset Channel")
                    .clicked()
                {
                    curve = ImageAdjustments::default().curve;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
            curves[channel] = curve;
        },
    );
    app.show_curve_dialog = open;
    app.curve_drafts = curves;
    app.curve_channel = channel;
    if apply {
        if app.apply_curves_to_selected_picture(curves) {
            app.show_curve_dialog = false;
        }
    } else if cancel || !open {
        app.show_curve_dialog = false;
    }
}

fn render_hyperlink_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = app.show_hyperlink_dialog;
    let mut url = app.hyperlink_buffer.clone();
    let mut apply = false;
    let mut remove = false;
    let mut cancel = false;
    let selected_label = app.selected_element_name();
    let has_link = app.selected_hyperlink_url().is_some();
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_hyperlink_dialog",
        icons::LINK,
        "External Hyperlink",
        560.0_f32,
        true,
        &mut open,
        |ui| {
            if let Some(label) = &selected_label {
                ui.label(format!("Selected object: {}", label));
            } else {
                ui.label(ui_kit::text_caption(
                    "Select an object first; hyperlinks apply to the whole element.",
                ));
            }
            ui.add_space(SPACE_1);
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Single-page, N-up, copies, and booklet PDF exports make the whole selected unrotated element a clickable external URL. Cross-reference tokens still use the internal page links.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.add(
                egui::TextEdit::singleline(&mut url)
                    .desired_width(500.0_f32)
                    .hint_text("https://example.com"),
            );
            ui.add_space(SPACE_1);
            ui.horizontal(|ui| {
                if selected_label.is_some()
                    && ui_kit::primary_button(ui, &pal, Some(icons::LINK), "Apply Link").clicked()
                {
                    apply = true;
                }
                if has_link
                    && ui_kit::secondary_button(ui, &pal, Some(icons::TRASH), "Remove Link")
                        .clicked()
                {
                    remove = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_hyperlink_dialog = open;
    app.hyperlink_buffer = url.clone();
    if apply {
        if app.apply_hyperlink_from_selection(&url) {
            app.show_hyperlink_dialog = false;
        }
    } else if remove {
        if app.remove_hyperlink_from_selection() {
            app.hyperlink_buffer.clear();
            app.show_hyperlink_dialog = false;
        }
    } else if cancel || !open {
        app.show_hyperlink_dialog = false;
    }
}

fn render_cell_hyperlink_dialog(
    app: &mut OxidePublisherApp,
    ctx: &egui::Context,
    pal: StudioPalette,
) {
    let mut open = app.show_cell_hyperlink_dialog;
    let mut url = app.cell_hyperlink_buffer.clone();
    let mut apply = false;
    let mut remove = false;
    let mut cancel = false;
    let address = app.selected_table_cell_address();
    let has_link = app.selected_cell_hyperlink_url().is_some();
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_cell_hyperlink_dialog",
        icons::LINK,
        "Table Cell Hyperlink",
        560.0_f32,
        true,
        &mut open,
        |ui| {
            if let Some((_, row, col)) = address {
                ui.label(format!(
                    "Selected cell: row {}, column {}",
                    row + 1,
                    col + 1
                ));
            } else {
                ui.label(ui_kit::text_caption(
                    "Select exactly one table cell first; cell hyperlinks apply to the whole cell.",
                ));
            }
            ui.add_space(SPACE_1);
            ui.label(ui_kit::text_muted(
                &pal,
                "Single-page, N-up, copies, and booklet PDFs make the whole cell a clickable external URL. Cross-reference tokens still use internal page links when no cell URL is set.",
            ));
            ui.add_space(SPACE_1);
            ui.add(
                egui::TextEdit::singleline(&mut url)
                    .desired_width(500.0_f32)
                    .hint_text("https://example.com/cell"),
            );
            ui.add_space(SPACE_1);
            ui.horizontal(|ui| {
                if address.is_some()
                    && ui_kit::primary_button(ui, &pal, Some(icons::LINK), "Apply Link").clicked()
                {
                    apply = true;
                }
                if has_link
                    && ui_kit::secondary_button(ui, &pal, Some(icons::TRASH), "Remove Link")
                        .clicked()
                {
                    remove = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_cell_hyperlink_dialog = open;
    app.cell_hyperlink_buffer = url.clone();
    if apply {
        if app.apply_cell_hyperlink_from_selection(&url) {
            app.show_cell_hyperlink_dialog = false;
        }
    } else if remove {
        if app.remove_cell_hyperlink_from_selection() {
            app.cell_hyperlink_buffer.clear();
            app.show_cell_hyperlink_dialog = false;
        }
    } else if cancel || !open {
        app.show_cell_hyperlink_dialog = false;
    }
}

fn render_warp_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = app.show_warp_dialog;
    let mut mode = app.warp_mode;
    let mut amount_percent = app.warp_amount * 100.0_f32;
    let mut frequency = app.warp_frequency;
    let mut subdivisions = app.warp_subdivisions;
    let mut apply = false;
    let mut cancel = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_warp_dialog",
        icons::CROP,
        "Warp Path",
        520.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Subdivide the selected path (or supported shape converted to a path), then bend it with a deterministic wave, arc, bulge, pinch, or twist.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.horizontal(|ui| {
                ui.radio_value(&mut mode, crate::vector_warp::WarpMode::Wave, "Wave");
                ui.radio_value(&mut mode, crate::vector_warp::WarpMode::Arc, "Arc");
                ui.radio_value(&mut mode, crate::vector_warp::WarpMode::Bulge, "Bulge");
                ui.radio_value(&mut mode, crate::vector_warp::WarpMode::Pinch, "Pinch");
                ui.radio_value(&mut mode, crate::vector_warp::WarpMode::Twist, "Twist");
            });
            ui_kit::labeled_slider(
                ui,
                "Amplitude",
                egui::Slider::new(&mut amount_percent, 0.0_f32..=25.0_f32).suffix("%"),
            );
            if mode == crate::vector_warp::WarpMode::Wave {
                ui_kit::labeled_slider(
                    ui,
                    "Frequency",
                    egui::Slider::new(&mut frequency, 0.25_f32..=4.0_f32),
                );
            }
            ui_kit::labeled_slider(
                ui,
                "Subdivisions per edge",
                egui::Slider::new(&mut subdivisions, 1..=16),
            );
            ui.label(ui_kit::text_caption(
                "Amplitude is a fraction of the path's bounding-box height. Wave/Arc clamp nodes to the element bounds; Bulge/Pinch/Twist expand the element bounds when needed. The operation is destructive (use Undo to revert).",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::primary_button(ui, &pal, Some(icons::CROP), "Apply Warp").clicked() {
                    apply = true;
                }
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.warp_mode = mode;
    app.warp_amount = (amount_percent / 100.0_f32).clamp(0.0_f32, 0.25_f32);
    app.warp_frequency = frequency;
    app.warp_subdivisions = subdivisions;
    if apply {
        if app.apply_selected_path_warp(mode, amount_percent, frequency, subdivisions) {
            app.show_warp_dialog = false;
        }
    } else if cancel || !open {
        app.show_warp_dialog = false;
    }
}

fn render_endnote_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = app.show_endnote_dialog;
    let mut notes = app.doc.endnotes.clone();
    let mut page_local_numbering = app.doc.endnote_page_local_numbering;
    let mut draft = app.endnote_draft_buffer.clone();
    let mut delete: Option<u64> = None;
    let mut go_to_reference: Option<u64> = None;
    let mut insert_marker: Option<u64> = None;
    let mut insert_list = false;
    let mut insert_page_footnotes = false;
    let mut refresh_notes = false;
    let mut renumber_notes = false;
    let mut generate_all_page_footnotes = false;
    let mut cancel = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_endnote_dialog",
        icons::TABLE,
        "Endnotes",
        650.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Markers use {#endnote:N} and resolve to [N] in the text flow. Endnote text is stored in the document; the generated Endnotes list is an editable text frame.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.checkbox(
                &mut page_local_numbering,
                "Page-local numbering for Page Footnotes",
            )
            .on_hover_text(
                "Restart note numbers at 1 on each page for the notes referenced on that page. The Endnotes list keeps document-wide order.",
            );
            ui.label(ui_kit::text_caption(
                "When enabled, each page's markers and Page Footnotes frame use that page's first-reference order. Refresh Note Frames or PDF export/print updates existing frames.",
            ));
            ui.add_space(SPACE_1);
            egui::ScrollArea::vertical()
                .max_height(260.0_f32)
                .show(ui, |ui| {
                    if notes.is_empty() {
                        ui.label(ui_kit::text_caption("No endnotes yet."));
                    }
                    for (id, text) in notes.iter_mut() {
                        ui.horizontal(|ui| {
                            ui.label(format!("Note {}", id));
                            if ui_kit::secondary_button(
                                ui,
                                &pal,
                                Some(icons::SEARCH),
                                "Go to Reference",
                            )
                            .on_hover_text(
                                "Jump to the first page and element containing this note's marker",
                            )
                            .clicked()
                            {
                                go_to_reference = Some(*id);
                            }
                            if ui_kit::secondary_button(ui, &pal, None, "Insert Marker").clicked() {
                                insert_marker = Some(*id);
                            }
                            if ui_kit::secondary_button(ui, &pal, Some(icons::TRASH), "Delete")
                                .clicked()
                            {
                                delete = Some(*id);
                            }
                        });
                        ui.add(
                            egui::TextEdit::multiline(text)
                                .desired_rows(2)
                                .desired_width(590.0_f32),
                        );
                        ui.add_space(SPACE_1);
                    }
                });
            ui.separator();
            ui.label("New endnote");
            ui.add(
                egui::TextEdit::multiline(&mut draft)
                    .desired_rows(2)
                    .desired_width(590.0_f32)
                    .hint_text("Endnote text"),
            );
            ui.horizontal_wrapped(|ui| {
                if !draft.trim().is_empty()
                    && ui_kit::primary_button(ui, &pal, Some(icons::PLUS), "Add & Insert Marker")
                        .clicked()
                {
                    let id = notes
                        .keys()
                        .copied()
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1)
                        .max(1);
                    notes.insert(id, draft.trim().to_string());
                    draft.clear();
                    insert_marker = Some(id);
                }
                if ui_kit::secondary_button(ui, &pal, Some(icons::TABLE), "Insert Endnotes List")
                    .clicked()
                {
                    insert_list = true;
                }
                if ui_kit::secondary_button(ui, &pal, Some(icons::TABLE), "Page Footnotes")
                    .clicked()
                {
                    insert_page_footnotes = true;
                }
                if ui_kit::secondary_button(ui, &pal, Some(icons::TABLE), "All Pages Footnotes")
                    .clicked()
                {
                    generate_all_page_footnotes = true;
                }
                if ui_kit::secondary_button(
                    ui,
                    &pal,
                    Some(icons::ROTATE_CCW),
                    "Refresh Note Frames",
                )
                .clicked()
                {
                    refresh_notes = true;
                }
                if ui_kit::secondary_button(
                    ui,
                    &pal,
                    Some(icons::FADERS),
                    "Renumber by Reference Order",
                )
                .clicked()
                {
                    renumber_notes = true;
                }
            });
            ui.label(ui_kit::text_caption(
                "Insert Marker appends to the selected text frame or creates a new text frame. Insert Endnotes List places all notes on the active page; Page Footnotes places only notes referenced on that page at the bottom; All Pages Footnotes creates missing page-footnote frames across the document. Refresh Note Frames updates existing Endnotes/Page Footnotes frames in place. Renumber by Reference Order rewrites note keys and markers in first-appearance order.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::secondary_button(ui, &pal, None, "Close").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_endnote_dialog = open;
    app.endnote_draft_buffer = draft;
    if page_local_numbering != app.doc.endnote_page_local_numbering {
        if !app.endnote_snapshot_taken {
            app.snapshot_for_undo();
            app.endnote_snapshot_taken = true;
        }
        app.doc.endnote_page_local_numbering = page_local_numbering;
        app.invalidate_dirty_cache();
        app.preflight_dirty = true;
        app.print_preview_tex = None;
        refresh_notes = true;
    }
    if notes != app.doc.endnotes {
        if !app.endnote_snapshot_taken {
            app.snapshot_for_undo();
            app.endnote_snapshot_taken = true;
        }
        app.doc.endnotes = notes;
        app.invalidate_dirty_cache();
        app.preflight_dirty = true;
        app.print_preview_tex = None;
    }
    if let Some(id) = delete {
        if app.doc.endnotes.remove(&id).is_some() {
            if !app.endnote_snapshot_taken {
                app.snapshot_for_undo();
                app.endnote_snapshot_taken = true;
            }
            app.invalidate_dirty_cache();
            app.preflight_dirty = true;
            app.print_preview_tex = None;
        }
    }
    if let Some(id) = insert_marker {
        app.insert_endnote_marker(id);
    }
    if let Some(id) = go_to_reference {
        if app.go_to_endnote_reference(id) {
            app.show_endnote_dialog = false;
            app.endnote_snapshot_taken = false;
        }
    }
    if insert_list {
        app.insert_endnotes_list();
    }
    if insert_page_footnotes {
        app.insert_page_footnotes();
    }
    if generate_all_page_footnotes {
        app.generate_page_footnote_frames_all_pages();
    }
    if refresh_notes {
        app.refresh_note_frames();
    }
    if renumber_notes {
        app.renumber_endnotes_by_reference_order();
    }
    if cancel || !open {
        app.show_endnote_dialog = false;
        app.endnote_snapshot_taken = false;
    }
}

fn render_anchor_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let mut open = app.show_anchor_dialog;
    let mut name = app.anchor_name_buffer.clone();
    let mut create = false;
    let mut remove: Option<String> = None;
    let mut cancel = false;
    let anchors: Vec<(String, Option<String>)> = app
        .doc
        .anchors
        .iter()
        .map(|(anchor, id)| (anchor.clone(), app.doc.element_page_reference(*id)))
        .collect();
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_anchor_dialog",
        icons::LINK,
        "Named Anchors",
        540.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Select an object, name an anchor, and create or retarget it. Cross-References can then target this anchor by name.",
                ),
            );
            ui.add_space(SPACE_1);
            ui.add(
                egui::TextEdit::singleline(&mut name)
                    .desired_width(400.0_f32)
                    .hint_text("Anchor name"),
            );
            if ui_kit::primary_button(
                ui,
                &pal,
                Some(icons::LINK),
                "Create / Update from Selection",
            )
            .clicked()
            {
                create = true;
            }
            ui.add_space(SPACE_1);
            if anchors.is_empty() {
                ui.label(ui_kit::text_caption("No named anchors yet."));
            } else {
                egui::ScrollArea::vertical()
                    .max_height(260.0_f32)
                    .show(ui, |ui| {
                        for (anchor, page_label) in &anchors {
                            ui.horizontal(|ui| {
                                let page = page_label.as_deref().unwrap_or("missing target");
                                ui.label(format!("{}  —  page {}", anchor, page));
                                if ui_kit::secondary_button(ui, &pal, None, "Remove").clicked() {
                                    remove = Some(anchor.clone());
                                }
                            });
                        }
                    });
            }
            ui.add_space(SPACE_1);
            ui.label(ui_kit::text_caption(
                "Anchors do not add visible marks. Cross-reference tokens resolve to the anchor target's current page label.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::secondary_button(ui, &pal, None, "Close").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_anchor_dialog = open;
    app.anchor_name_buffer = name.clone();
    if create {
        if app.create_or_update_anchor_from_selection(&name) {
            app.show_anchor_dialog = false;
            app.anchor_name_buffer.clear();
        }
    } else if let Some(anchor) = remove {
        app.remove_anchor(&anchor);
    } else if cancel || !open {
        app.show_anchor_dialog = false;
    }
}

fn render_xref_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let headings = publication::heading_entries(&app.doc);
    let anchors: Vec<(String, Option<String>)> = app
        .doc
        .anchors
        .iter()
        .map(|(anchor, id)| (anchor.clone(), app.doc.element_page_reference(*id)))
        .collect();
    let mut open = app.show_xref_dialog;
    let mut chosen: Option<(ElementId, String)> = None;
    let mut chosen_anchor: Option<String> = None;
    let mut insert_title = false;
    let mut cancel = false;
    let _ = ui_kit::dialog_window(
        ctx,
        "oxide_xref_dialog",
        icons::LINK,
        "Insert Cross-Reference",
        600.0_f32,
        true,
        &mut open,
        |ui| {
            ui.label(
                ui_kit::text_muted(
                    &pal,
                    "Pick a Heading 1..6 target or named anchor. The reference is a live page-number or title token: if the target page or title changes, the text updates.",
                ),
            );
            ui.add_space(SPACE_1);
            if headings.is_empty() && anchors.is_empty() {
                ui.label(ui_kit::text_caption(
                    "No heading frames or named anchors found. Apply a Heading 1..6 paragraph style or create an anchor first.",
                ));
            } else {
                egui::ScrollArea::vertical()
                    .max_height(320.0_f32)
                    .show(ui, |ui| {
                        for heading in &headings {
                            let label = format!(
                                "H{}  {}  —  page {}",
                                heading.level, heading.title, heading.page_label
                            );
                            if ui.selectable_label(false, label).clicked() {
                                chosen = Some((heading.element_id, heading.title.clone()));
                            }
                        }
                        if !anchors.is_empty() {
                            ui.separator();
                            ui.label(ui_kit::text_caption("Named Anchors"));
                            for (anchor, page_label) in &anchors {
                                let page = page_label.as_deref().unwrap_or("missing target");
                                let label = format!("Anchor: {}  —  page {}", anchor, page);
                                if ui.selectable_label(false, label).clicked() {
                                    chosen_anchor = Some(anchor.clone());
                                }
                            }
                        }
                    });
            }
            ui.checkbox(
                &mut insert_title,
                "Insert target title instead of page number",
            );
            ui.add_space(SPACE_1);
            ui.label(ui_kit::text_caption(
                "Appends to the selected text frame, or creates a new text frame when no text frame is selected.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        },
    );
    app.show_xref_dialog = open;
    if let Some((target_id, title)) = chosen {
        let inserted = if insert_title {
            app.insert_cross_reference_title(target_id)
        } else {
            app.insert_cross_reference(target_id, &title)
        };
        if inserted {
            app.show_xref_dialog = false;
        }
    } else if let Some(anchor) = chosen_anchor {
        let inserted = if insert_title {
            app.insert_cross_reference_title_anchor(&anchor)
        } else {
            app.insert_cross_reference_anchor(&anchor, &anchor)
        };
        if inserted {
            app.show_xref_dialog = false;
        }
    } else if cancel || !open {
        app.show_xref_dialog = false;
    }
}

fn render_library_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    // Re-list each frame so saves/deletes show up immediately on the next frame.
    let snippets = library::list_snippets();
    let templates = library::list_templates();
    let library_status = app.library_status.trim().to_string();

    let mut open = true;
    let mut close_clicked = false;
    let mut save_snippet = false;
    let mut insert_snippet: Option<String> = None;
    let mut delete_snippet: Option<String> = None;
    let mut save_template = false;
    let mut open_template: Option<String> = None;
    let mut delete_template: Option<String> = None;

    let _ = ui_kit::dialog_window(
        ctx,
        LIBRARY_WINDOW_ID,
        icons::FOLDER,
        "Snippets & Templates",
        LIBRARY_DIALOG_WIDTH,
        false,
        &mut open,
        |ui| {
            // ---- Snippets -----------------------------------------------------------------
            ui_kit::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        ui_kit::text_section(format!("{}  Snippets", icons::COPY))
                            .color(pal.text_main),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !snippets.is_empty() {
                            ui_kit::badge(
                                ui,
                                &pal,
                                &format!("{} saved", snippets.len()),
                                BadgeTone::Neutral,
                            );
                        }
                    });
                });
                ui.add_space(SPACE_1);
                ui.add(
                    egui::Label::new(ui_kit::text_muted_body(
                        &pal,
                        "Save the selected objects (relative positions and groups are kept) as a reusable snippet, then insert a copy onto the current page.",
                    ))
                    .wrap(true),
                );
                ui.add_space(SPACE_2);
                ui.horizontal(|ui| {
                    let field_width =
                        (ui.available_width() - LIBRARY_SAVE_BUTTON_RESERVE - SPACE_2)
                            .max(LIBRARY_SAVE_FIELD_MIN_WIDTH);
                    ui.add(
                        egui::TextEdit::singleline(&mut app.snippet_name_buffer)
                            .id_source("oxide_snippet_name_input")
                            .hint_text("Snippet name")
                            .desired_width(field_width),
                    );
                    ui.add_space(SPACE_2);
                    let save =
                        ui_kit::secondary_button(ui, &pal, Some(icons::SAVE), "Save Selection");
                    if save
                        .on_hover_text("Save the current selection as a reusable snippet")
                        .clicked()
                    {
                        save_snippet = true;
                    }
                });
                ui.add_space(SPACE_2);
                if snippets.is_empty() {
                    ui_kit::empty_state(
                        ui,
                        &pal,
                        icons::COPY,
                        "No saved snippets",
                        "Select objects on the page, enter a name above, and choose Save Selection to add one here.",
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .id_source("oxide_library_snippets_scroll")
                        .max_height(LIBRARY_LIST_MAX_HEIGHT)
                        .show(ui, |ui| {
                            for (idx, entry) in snippets.iter().enumerate() {
                                let name = entry.name.clone();
                                if idx > 0 {
                                    ui.add_space(SPACE_1);
                                }
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(icons::COPY)
                                            .size(TYPE_LABEL)
                                            .color(pal.text_muted),
                                    );
                                    ui.add_space(SPACE_1);
                                    ui.vertical(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&name)
                                                    .size(TYPE_LABEL)
                                                    .font(semibold_font(TYPE_LABEL))
                                                    .color(pal.text_main),
                                            )
                                            .wrap(false),
                                        )
                                        .on_hover_text(&name);
                                        ui.label(ui_kit::text_muted(
                                            &pal,
                                            object_count_label(entry.element_count),
                                        ));
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TRASH,
                                                &format!("Delete snippet \"{}\"", name),
                                                false,
                                            ) {
                                                delete_snippet = Some(name.clone());
                                            }
                                            ui.add_space(SPACE_1);
                                            let insert = ui_kit::secondary_button(
                                                ui,
                                                &pal,
                                                Some(icons::PLUS),
                                                "Insert",
                                            );
                                            if insert
                                                .on_hover_text(
                                                    "Insert this snippet onto the current page",
                                                )
                                                .clicked()
                                            {
                                                insert_snippet = Some(name.clone());
                                            }
                                        },
                                    );
                                });
                            }
                        });
                }
            });

            ui.add_space(SPACE_3);

            // ---- Custom templates ---------------------------------------------------------
            ui_kit::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        ui_kit::text_section(format!("{}  Custom Templates", icons::PAGES))
                            .color(pal.text_main),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !templates.is_empty() {
                            ui_kit::badge(
                                ui,
                                &pal,
                                &format!("{} saved", templates.len()),
                                BadgeTone::Neutral,
                            );
                        }
                    });
                });
                ui.add_space(SPACE_1);
                ui.add(
                    egui::Label::new(ui_kit::text_muted_body(
                        &pal,
                        "Save the whole document as a custom template, then start a new document from it. Custom templates appear under File → New → Custom Templates. Six built-in Rush ID templates are under File → New → Rush ID Templates.",
                    ))
                    .wrap(true),
                );
                ui.add_space(SPACE_2);
                ui.horizontal(|ui| {
                    let field_width =
                        (ui.available_width() - LIBRARY_SAVE_BUTTON_RESERVE - SPACE_2)
                            .max(LIBRARY_SAVE_FIELD_MIN_WIDTH);
                    ui.add(
                        egui::TextEdit::singleline(&mut app.template_name_buffer)
                            .id_source("oxide_template_name_input")
                            .hint_text("Template name")
                            .desired_width(field_width),
                    );
                    ui.add_space(SPACE_2);
                    let save = ui_kit::secondary_button(
                        ui,
                        &pal,
                        Some(icons::SAVE),
                        "Save Current Document",
                    );
                    if save
                        .on_hover_text("Save the current document as a custom template")
                        .clicked()
                    {
                        save_template = true;
                    }
                });
                ui.add_space(SPACE_2);
                if templates.is_empty() {
                    ui_kit::empty_state(
                        ui,
                        &pal,
                        icons::PAGES,
                        "No custom templates",
        "Name the current document above and choose Save Current Document; it will also appear under File → New from Custom Template.",
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .id_source("oxide_library_templates_scroll")
                        .max_height(LIBRARY_LIST_MAX_HEIGHT)
                        .show(ui, |ui| {
                            for (idx, entry) in templates.iter().enumerate() {
                                let name = entry.name.clone();
                                if idx > 0 {
                                    ui.add_space(SPACE_1);
                                }
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(icons::PAGES)
                                            .size(TYPE_LABEL)
                                            .color(pal.text_muted),
                                    );
                                    ui.add_space(SPACE_1);
                                    ui.vertical(|ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&name)
                                                    .size(TYPE_LABEL)
                                                    .font(semibold_font(TYPE_LABEL))
                                                    .color(pal.text_main),
                                            )
                                            .wrap(false),
                                        )
                                        .on_hover_text(&name);
                                        ui.label(ui_kit::text_muted(
                                            &pal,
                                            page_count_label(entry.page_count),
                                        ));
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TRASH,
                                                &format!("Delete template \"{}\"", name),
                                                false,
                                            ) {
                                                delete_template = Some(name.clone());
                                            }
                                            ui.add_space(SPACE_1);
                                            let new_doc = ui_kit::secondary_button(
                                                ui,
                                                &pal,
                                                Some(icons::NEW),
                                                "New Document",
                                            );
                                            if new_doc
                                                .on_hover_text(
                                                    "Open this template as a new document tab",
                                                )
                                                .clicked()
                                            {
                                                open_template = Some(name.clone());
                                            }
                                        },
                                    );
                                });
                            }
                        });
                }
            });

            if !library_status.is_empty() {
                ui.add_space(SPACE_3);
                status_line(ui, &pal, &library_status);
            }

            ui_kit::dialog_footer(ui, |ui| {
                let close = ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close");
                if close
                    .on_hover_text("Close the Snippets & Templates library")
                    .clicked()
                {
                    close_clicked = true;
                }
            });
        },
    );

    // Apply deferred actions after the window closure. Save/delete keep the dialog open (the
    // status line and re-listed rows update next frame); insert/new-document close on success.
    let mut close_dialog = close_clicked || !open;
    if save_snippet {
        let _ = app.save_selection_as_snippet();
    }
    if let Some(name) = insert_snippet {
        if app.insert_snippet_named(&name).is_ok() {
            close_dialog = true;
        }
    }
    if let Some(name) = delete_snippet {
        let _ = app.delete_snippet_named(&name);
    }
    if save_template {
        let _ = app.save_current_as_template();
    }
    if let Some(name) = open_template {
        if app.open_custom_template(&name).is_ok() {
            close_dialog = true;
        }
    }
    if let Some(name) = delete_template {
        let _ = app.delete_template_named(&name);
    }
    if close_dialog {
        app.show_library_dialog = false;
    }
}

/// Builds one display row for the Spellcheck issue list from a spell issue.
fn spell_issue_row(index: usize, issue: &SpellIssue, selected_index: usize) -> SpellIssueRow {
    let table_cell = match &issue.target {
        SpellTarget::TextFrame => None,
        SpellTarget::TableCell { row, col } => Some((*row, *col)),
    };
    let tag = location_tag(issue.page_index, issue.is_master, table_cell);
    let icon = if table_cell.is_some() {
        icons::TABLE
    } else if issue.is_master {
        icons::PAGES
    } else {
        icons::PAGE
    };
    let word_full = issue.word.trim();
    let context_full = issue.context.trim();
    let word = truncate_chars(word_full, SPELLCHECK_WORD_CHARS);
    let context = preview_cell(context_full, SPELLCHECK_CONTEXT_CHARS);
    let tooltip = if context_full.is_empty() {
        format!("{}  ·  {}", tag, word_full)
    } else {
        format!("{}  ·  {}  ·  {}", tag, word_full, context_full)
    };
    SpellIssueRow {
        index,
        icon,
        tag,
        word,
        context,
        tooltip,
        selected: index == selected_index,
    }
}

/// Draws one clickable Spellcheck issue row: location icon + tag, the misspelled word in semibold
/// error colour and the context preview, wrapped inside one button so the whole row is clickable.
/// Selected rows use the soft accent chip, matching `ui_kit::nav_row`.
fn draw_spell_issue_row(ui: &mut egui::Ui, pal: &StudioPalette, row: &SpellIssueRow) -> bool {
    let tag_fmt = egui::TextFormat {
        font_id: egui::FontId::proportional(TYPE_CAPTION),
        color: pal.text_muted,
        ..Default::default()
    };
    let icon_fmt = egui::TextFormat {
        font_id: egui::FontId::proportional(TYPE_LABEL),
        color: if row.selected {
            pal.accent
        } else {
            pal.text_muted
        },
        ..Default::default()
    };
    let word_fmt = egui::TextFormat {
        font_id: semibold_font(TYPE_LABEL),
        color: pal.danger,
        ..Default::default()
    };
    let context_fmt = egui::TextFormat {
        font_id: egui::FontId::proportional(TYPE_SMALL),
        color: pal.text_muted,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(row.icon, 0.0_f32, icon_fmt);
    job.append("  ", 0.0_f32, tag_fmt.clone());
    job.append(row.tag.as_str(), 0.0_f32, tag_fmt);
    job.append("  ·  ", 0.0_f32, context_fmt.clone());
    job.append(row.word.as_str(), 0.0_f32, word_fmt);
    if !row.context.is_empty() {
        job.append("  ·  ", 0.0_f32, context_fmt.clone());
        job.append(row.context.as_str(), 0.0_f32, context_fmt);
    }
    let fill = if row.selected {
        pal.accent_soft
    } else {
        egui::Color32::TRANSPARENT
    };
    let stroke = if row.selected {
        egui::Stroke::new(1.0_f32, pal.accent)
    } else {
        egui::Stroke::NONE
    };
    let button = egui::Button::new(job)
        .wrap(true)
        .fill(fill)
        .stroke(stroke)
        .rounding(egui::Rounding::same(RADIUS_MD))
        .min_size(egui::vec2(ui.available_width(), ROW_DEFAULT));
    ui.add(button).on_hover_text(row.tooltip.as_str()).clicked()
}

/// Spellcheck dialog (v1.6). Uses `app.spellcheck_available()` as the service gate; when
/// available it shows the issue list and the selected issue's suggestions. State is snapshotted
/// before the window closure and all scan/jump/replace/ignore actions are applied after it, so no
/// handler holds a borrow into `app.spell_issues`. IDs: window `oxide_spellcheck_dialog`, issue
/// scroll `oxide_spell_issues_scroll`, suggestion combo `oxide_spell_suggestion_combo`.
fn render_spellcheck_dialog(app: &mut OxidePublisherApp, ctx: &egui::Context, pal: StudioPalette) {
    let available = app.spellcheck_available();
    let status = app.spell_status.trim().to_string();
    let issue_count = app.spell_issues.len();

    // Defensive display clamps: app methods reset indices, but a stale/mismatched index must not
    // highlight the wrong row or suggestion. Write the clamped values back to keep app state in
    // sync; clicking a row still lets `spellcheck_jump_to` own the index/status update.
    let selected_issue_index = clamp_spell_issue_index(issue_count, app.spell_index);
    if app.spell_index != selected_issue_index {
        app.spell_index = selected_issue_index;
    }
    let selected_issue: Option<SpellSelectedIssue> =
        app.spell_issues.get(selected_issue_index).map(|issue| {
            let table_cell = match &issue.target {
                SpellTarget::TextFrame => None,
                SpellTarget::TableCell { row, col } => Some((*row, *col)),
            };
            SpellSelectedIssue {
                tag: location_tag(issue.page_index, issue.is_master, table_cell),
                word: issue.word.trim().to_string(),
                suggestions: issue.suggestions.clone(),
            }
        });
    let suggestions: Vec<String> = selected_issue
        .as_ref()
        .map(|selected| selected.suggestions.clone())
        .unwrap_or_default();
    let effective_suggestion_index =
        clamp_spell_suggestion_index(suggestions.len(), app.spell_suggestion_idx);
    if app.spell_suggestion_idx != effective_suggestion_index {
        app.spell_suggestion_idx = effective_suggestion_index;
    }
    let issue_rows: Vec<SpellIssueRow> = app
        .spell_issues
        .iter()
        .enumerate()
        .map(|(index, issue)| spell_issue_row(index, issue, selected_issue_index))
        .collect();
    let can_ignore = selected_issue.is_some();
    let can_change = can_ignore && !suggestions.is_empty();
    let no_issue_tip = if issue_count == 0 {
        "No spelling issues to act on"
    } else {
        "Select an issue first"
    };
    let no_suggestion_tip = if issue_count == 0 {
        "No spelling issues to act on"
    } else {
        "No suggestions for this word — edit the text or choose Ignore"
    };

    let mut open = true;
    let mut close_clicked = false;
    let mut jump_to: Option<usize> = None;
    let mut action: Option<SpellDialogAction> = None;

    let _ = ui_kit::dialog_window(
        ctx,
        SPELLCHECK_WINDOW_ID,
        icons::TEXT,
        "Spellcheck",
        SPELLCHECK_DIALOG_WIDTH,
        false,
        &mut open,
        |ui| {
            if !available {
                ui_kit::empty_state(
                    ui,
                    &pal,
                    icons::INFO,
                    "Windows Spell Checking is unavailable",
                    "Spellcheck uses the built-in Windows Spell Checking service. Install the English language / spell-checking feature in Windows Settings, then reopen Spellcheck.",
                );
                if !status.is_empty() {
                    ui.add_space(SPACE_2);
                    status_line(ui, &pal, status.as_str());
                }
                ui_kit::dialog_footer(ui, |ui| {
                    let close = ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close");
                    if close.on_hover_text("Close Spellcheck").clicked() {
                        close_clicked = true;
                    }
                });
                return;
            }

            // ---- Header: count badge + Rescan / Close -----------------------------------
            ui.horizontal(|ui| {
                ui_kit::badge(
                    ui,
                    &pal,
                    &spell_issue_count_label(issue_count),
                    if issue_count > 0 {
                        BadgeTone::Warning
                    } else {
                        BadgeTone::Success
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close = ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close");
                    if close.on_hover_text("Close Spellcheck").clicked() {
                        close_clicked = true;
                    }
                    ui.add_space(SPACE_1);
                    let rescan =
                        ui_kit::secondary_button(ui, &pal, Some(icons::RESET_ROTATION), "Rescan");
                    if rescan
                        .on_hover_text("Check the document again and refresh the issue list")
                        .clicked()
                    {
                        action = Some(SpellDialogAction::Rescan);
                    }
                });
            });
            ui.add_space(SPACE_1);
            let status_text = if !status.is_empty() {
                status.as_str()
            } else if issue_count == 0 {
                "No spelling issues found. Rescan after editing text."
            } else {
                "Review the issues below; click one to jump to it."
            };
            status_line(ui, &pal, status_text);

            // ---- Issues card ------------------------------------------------------------
            ui.add_space(SPACE_2);
            ui_kit::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    ui_kit::text_section(format!("{}  Issues", icons::SEARCH)).color(pal.text_main),
                );
                if issue_rows.is_empty() {
                    ui_kit::empty_state(
                        ui,
                        &pal,
                        icons::SUCCESS,
                        "No spelling issues",
                        "The document's text frames and tables match the Windows dictionary. Rescan after editing text.",
                    );
                } else {
                    ui.add_space(SPACE_1);
                    egui::ScrollArea::vertical()
                        .id_source("oxide_spell_issues_scroll")
                        .max_height(SPELLCHECK_ISSUES_MAX_HEIGHT)
                        .show(ui, |ui| {
                            for row in &issue_rows {
                                if draw_spell_issue_row(ui, &pal, row) {
                                    jump_to = Some(row.index);
                                }
                            }
                        });
                }
            });

            // ---- Suggestions card for the selected issue --------------------------------
            if issue_count > 0 {
                ui.add_space(SPACE_3);
                ui_kit::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        ui_kit::text_section(format!("{}  Suggestions", icons::CHECK))
                            .color(pal.text_main),
                    );
                    match &selected_issue {
                        Some(detail) => {
                            ui.add_space(SPACE_1);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(ui_kit::text_muted_body(&pal, "Selected issue:"));
                                ui.label(
                                    egui::RichText::new(format!("\"{}\"", detail.word))
                                        .size(TYPE_LABEL)
                                        .font(semibold_font(TYPE_LABEL))
                                        .color(pal.danger),
                                );
                                ui.label(ui_kit::text_muted(&pal, format!("· {}", detail.tag)));
                            });
                            ui.add_space(SPACE_2);
                            if detail.suggestions.is_empty() {
                                ui.add(
                                    egui::Label::new(ui_kit::text_muted_body(
                                        &pal,
                                        "No suggestions — edit the text manually or choose Ignore.",
                                    ))
                                    .wrap(true),
                                );
                            } else {
                                // Read the current index when drawing so a ComboBox choice is
                                // reflected on the next frame; clamping keeps a stale index safe.
                                let combo_idx = clamp_spell_suggestion_index(
                                    detail.suggestions.len(),
                                    app.spell_suggestion_idx,
                                );
                                ui_kit::combo_box("oxide_spell_suggestion_combo")
                                    .selected_text(
                                        detail
                                            .suggestions
                                            .get(combo_idx)
                                            .map(String::as_str)
                                            .unwrap_or("Choose a suggestion"),
                                    )
                                    .width(SPELLCHECK_SUGGESTION_COMBO_WIDTH)
                                    .show_ui(ui, |ui| {
                                        for (i, suggestion) in detail.suggestions.iter().enumerate()
                                        {
                                            ui.selectable_value(
                                                &mut app.spell_suggestion_idx,
                                                i,
                                                suggestion.as_str(),
                                            );
                                        }
                                    });
                                ui.add_space(SPACE_1);
                                ui.add(
                                    egui::Label::new(ui_kit::text_muted_body(
                                        &pal,
                                        "Change replaces only this occurrence; Change All replaces every occurrence of the word. Nothing is replaced until you choose a button.",
                                    ))
                                    .wrap(true),
                                );
                            }
                        }
                        None => {
                            ui.add_space(SPACE_1);
                            ui.add(
                                egui::Label::new(ui_kit::text_muted_body(
                                    &pal,
                                    "Select an issue above to see its suggestions.",
                                ))
                                .wrap(true),
                            );
                        }
                    }
                });
            }

            // ---- Footer actions ---------------------------------------------------------
            ui_kit::dialog_footer(ui, |ui| {
                // Right-to-left: Change is primary/rightmost; visual order is
                // [Ignore All] [Ignore] [Change All] [Change].
                let change = ui
                    .add_enabled_ui(can_change, |ui| {
                        ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Change")
                    })
                    .inner;
                let change = if can_change {
                    change.on_hover_text("Replace this occurrence with the selected suggestion")
                } else {
                    change.on_disabled_hover_text(no_suggestion_tip)
                };
                if change.clicked() {
                    action = Some(SpellDialogAction::Change);
                }
                ui.add_space(SPACE_1);
                let change_all = ui
                    .add_enabled_ui(can_change, |ui| {
                        ui_kit::secondary_button(ui, &pal, Some(icons::CHECK), "Change All")
                    })
                    .inner;
                let change_all = if can_change {
                    change_all.on_hover_text(
                        "Replace every occurrence of this word with the selected suggestion",
                    )
                } else {
                    change_all.on_disabled_hover_text(no_suggestion_tip)
                };
                if change_all.clicked() {
                    action = Some(SpellDialogAction::ChangeAll);
                }
                ui.add_space(SPACE_2);
                let ignore = ui
                    .add_enabled_ui(can_ignore, |ui| {
                        ui_kit::secondary_button(ui, &pal, None, "Ignore")
                    })
                    .inner;
                let ignore = if can_ignore {
                    ignore.on_hover_text("Skip this occurrence for this dialog session")
                } else {
                    ignore.on_disabled_hover_text(no_issue_tip)
                };
                if ignore.clicked() {
                    action = Some(SpellDialogAction::Ignore);
                }
                ui.add_space(SPACE_1);
                let ignore_all = ui
                    .add_enabled_ui(can_ignore, |ui| {
                        ui_kit::secondary_button(ui, &pal, None, "Ignore All")
                    })
                    .inner;
                let ignore_all = if can_ignore {
                    ignore_all.on_hover_text("Ignore this word for the rest of the dialog session")
                } else {
                    ignore_all.on_disabled_hover_text(no_issue_tip)
                };
                if ignore_all.clicked() {
                    action = Some(SpellDialogAction::IgnoreAll);
                }
            });
        },
    );

    // Apply deferred actions after the window closure. The app methods keep the dialog open and
    // refresh issues/status/index; the next frame rereads all state.
    if !open || close_clicked {
        app.show_spellcheck_dialog = false;
    }
    if let Some(idx) = jump_to {
        let _ = app.spellcheck_jump_to(idx);
    }
    match action {
        Some(SpellDialogAction::Rescan) => {
            let _ = app.spellcheck_scan();
            if !app.spell_issues.is_empty() {
                let _ = app.spellcheck_jump_to(0);
            }
            app.spell_suggestion_idx = 0;
        }
        Some(SpellDialogAction::Change) | Some(SpellDialogAction::ChangeAll) => {
            // Resolve the suggestion from current state (a ComboBox choice may have been made
            // earlier in this same frame); clamp defensively.
            let suggestion = app.spell_issues.get(app.spell_index).and_then(|issue| {
                let idx =
                    clamp_spell_suggestion_index(issue.suggestions.len(), app.spell_suggestion_idx);
                issue.suggestions.get(idx).cloned()
            });
            if let Some(suggestion) = suggestion {
                if matches!(action, Some(SpellDialogAction::Change)) {
                    let _ = app.spellcheck_replace_current(&suggestion);
                } else {
                    let _ = app.spellcheck_change_all(&suggestion);
                }
            }
        }
        Some(SpellDialogAction::Ignore) => {
            let _ = app.spellcheck_ignore_current();
        }
        Some(SpellDialogAction::IgnoreAll) => {
            let _ = app.spellcheck_ignore_all();
        }
        None => {}
    }
}

// ============================================================================
// TESTS (pure helpers only; no egui window or rasterizer is exercised)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_chars_respects_char_boundaries() {
        assert_eq!(truncate_chars("hello", 10), "hello");
        assert_eq!(truncate_chars("hello", 5), "hello");
        assert_eq!(truncate_chars("hello", 4), "hel…");
        assert_eq!(truncate_chars("héllo wörld", 6), "héllo…");
        assert_eq!(truncate_chars("anything", 0), "");
        assert_eq!(truncate_chars("", 3), "");
        // Multi-byte characters must never be split into invalid UTF-8.
        let out = truncate_chars("日本語テキスト", 3);
        assert_eq!(out, "日本…");
        assert!(out.is_char_boundary(out.len()));
    }

    #[test]
    fn preview_cell_flattens_whitespace_and_truncates() {
        assert_eq!(preview_cell("  a\nb\tc  ", 10), "a b c");
        assert_eq!(preview_cell("abcdefghij", 5), "abcd…");
        assert_eq!(preview_cell("", 8), "");
        assert_eq!(preview_cell("line1\r\nline2", 32), "line1  line2");
    }

    #[test]
    fn spread_nav_clamps_and_reports_edges() {
        let first = spread_nav_state(3, 0);
        assert_eq!(first.pair_idx, 0);
        assert_eq!(first.pair_count, 3);
        assert!(!first.can_prev);
        assert!(first.can_next);

        let middle = spread_nav_state(3, 1);
        assert_eq!(middle.pair_idx, 1);
        assert!(middle.can_prev);
        assert!(middle.can_next);

        let last = spread_nav_state(3, 2);
        assert_eq!(last.pair_idx, 2);
        assert!(last.can_prev);
        assert!(!last.can_next);

        // Out-of-range indices (e.g. after pages were deleted while the preview was open) clamp.
        let clamped = spread_nav_state(3, 99);
        assert_eq!(clamped.pair_idx, 2);
        assert!(!clamped.can_next);

        // Empty document: nothing to navigate to, no underflow.
        let empty = spread_nav_state(0, 0);
        assert_eq!(empty.pair_idx, 0);
        assert_eq!(empty.pair_count, 0);
        assert!(!empty.can_prev);
        assert!(!empty.can_next);
        assert_eq!(clamp_spread_pair_index(0, 42), 0);

        // Single spread: both buttons disabled.
        let single = spread_nav_state(1, 7);
        assert_eq!(single.pair_idx, 0);
        assert!(!single.can_prev);
        assert!(!single.can_next);

        // Edge-disabled (non-wrapping) navigation is intentional: the last pair cannot advance.
        assert!(!spread_nav_state(2, 1).can_next);
        assert!(spread_nav_state(2, 1).can_prev);
    }

    #[test]
    fn spread_page_labels_show_page_numbers_or_blank() {
        assert_eq!(spread_page_badge(None), "Blank");
        assert_eq!(spread_page_badge(Some((0, ""))), "Page 1");
        assert_eq!(spread_page_badge(Some((2, "  page 3  "))), "Page 3");

        // The default "Page N" and empty labels need no extra custom-label row.
        assert_eq!(spread_page_custom_label(None), None);
        assert_eq!(spread_page_custom_label(Some((0, ""))), None);
        assert_eq!(spread_page_custom_label(Some((0, "Page 1"))), None);
        assert_eq!(spread_page_custom_label(Some((2, "  page 3  "))), None);
        assert_eq!(
            spread_page_custom_label(Some((1, "Cover"))).as_deref(),
            Some("Cover")
        );

        // Custom labels are truncated to keep the card header compact.
        let long = "A very long custom page label that should be shortened for the caption";
        let custom = spread_page_custom_label(Some((4, long))).expect("custom label");
        assert!(custom.ends_with('…'));
        assert!(custom.chars().count() <= 28);

        assert_eq!(spread_page_span(Some(0), Some(1)), "Pages 1–2");
        assert_eq!(spread_page_span(Some(2), None), "Page 3");
        assert_eq!(spread_page_span(None, None), "");
    }

    #[test]
    fn job_progress_fraction_and_text_cover_indeterminate_jobs() {
        assert_eq!(job_progress_fraction(0, 0), None);
        assert_eq!(job_progress_fraction(5, 0), None);
        assert_eq!(job_progress_fraction(0, 4), Some(0.0));
        assert_eq!(job_progress_fraction(2, 4), Some(0.5));
        assert_eq!(job_progress_fraction(4, 4), Some(1.0));
        // A worker reporting past the total stays clamped to 100%.
        assert_eq!(job_progress_fraction(9, 4), Some(1.0));

        assert_eq!(job_progress_text(0, 0), "Working…");
        assert_eq!(job_progress_text(3, 10), "3 / 10  (30%)");
        assert_eq!(job_progress_text(10, 10), "10 / 10  (100%)");
        assert_eq!(job_progress_text(12, 10), "10 / 10  (100%)");
    }

    #[test]
    fn elapsed_time_formats_as_minutes_or_hours() {
        assert_eq!(format_elapsed_secs(0), "0:00");
        assert_eq!(format_elapsed_secs(7), "0:07");
        assert_eq!(format_elapsed_secs(59), "0:59");
        assert_eq!(format_elapsed_secs(60), "1:00");
        assert_eq!(format_elapsed_secs(65), "1:05");
        assert_eq!(format_elapsed_secs(3599), "59:59");
        assert_eq!(format_elapsed_secs(3600), "1:00:00");
        assert_eq!(format_elapsed_secs(3661), "1:01:01");
    }

    #[test]
    fn job_title_stage_and_icons_have_safe_values() {
        assert_eq!(job_window_title("Exporting PDF"), "Exporting PDF");
        assert_eq!(job_window_title("  Exporting PDF  "), "Exporting PDF");
        assert_eq!(job_window_title(""), "Background Job");
        assert_eq!(job_window_title("   "), "Background Job");

        assert_eq!(
            job_stage_label("Rasterizing page 2 of 5"),
            "Rasterizing page 2 of 5"
        );
        assert_eq!(job_stage_label(""), "Working…");
        assert_eq!(job_stage_label("  "), "Working…");

        // Every job kind maps to a non-empty semantic icon for the progress window title.
        for kind in [
            JobKind::PdfExport,
            JobKind::Print,
            JobKind::BackgroundRemoval,
            JobKind::BatchMerge,
        ] {
            assert!(!job_kind_icon(kind).is_empty());
        }
    }

    #[test]
    fn merge_export_label_matches_row_count() {
        assert_eq!(merge_export_button_label(0), "Export 0 PDFs");
        assert_eq!(merge_export_button_label(1), "Export 1 PDF");
        assert_eq!(merge_export_button_label(2), "Export 2 PDFs");
        assert_eq!(merge_export_button_label(12), "Export 12 PDFs");
    }

    #[test]
    fn spread_preview_page_size_fits_screen_and_keeps_page_aspect() {
        let screen = egui::vec2(1920.0_f32, 1080.0_f32);
        let a4 = egui::vec2(595.28_f32, 841.89_f32);
        let portrait = spread_preview_page_size(screen, a4);
        assert!(portrait.x > 0.0 && portrait.y > 0.0);
        assert!(portrait.y <= 560.0_f32 + 0.01_f32);
        assert!(portrait.x <= 440.0_f32 + 0.01_f32);
        let expected_aspect = a4.x / a4.y;
        assert!((portrait.x / portrait.y - expected_aspect).abs() < 0.01_f32);

        // Landscape pages stay landscape and still fit inside the pair budget.
        let landscape = egui::vec2(841.89_f32, 595.28_f32);
        let wide = spread_preview_page_size(screen, landscape);
        assert!(wide.x > wide.y);
        assert!(wide.y <= 560.0_f32 + 0.01_f32);
        assert!(wide.x <= 440.0_f32 + 0.01_f32);

        // The two cards + gap fit inside the 1040 px dialog content width on a wide screen.
        let card_extra = SPACE_3 * 2.0_f32 + 2.0_f32;
        assert!(
            wide.x * 2.0_f32 + card_extra * 2.0_f32 + SPACE_3
                <= SPREAD_DIALOG_MAX_WIDTH - SPACE_4 * 2.0_f32 + 0.01_f32
        );

        // Small screens shrink the preview.
        let small = spread_preview_page_size(egui::vec2(1024.0_f32, 600.0_f32), a4);
        assert!(small.y < portrait.y);

        // Invalid page dimensions fall back to a portrait-like aspect and a usable size.
        let fallback = spread_preview_page_size(screen, egui::vec2(0.0_f32, 0.0_f32));
        assert!(fallback.x > 0.0 && fallback.y > 0.0);
        assert!(fallback.x < fallback.y);
    }

    #[test]
    fn data_merge_settings_summary_mentions_layout_range_and_crop_marks() {
        let mut setup = PrintSetupSettings {
            page_range_text: String::new(),
            print_all_pages: true,
            draw_crop_marks: false,
            ..PrintSetupSettings::default()
        };
        let summary = data_merge_settings_summary(&setup, false, 3, UnitSystem::Inches);
        assert!(summary.contains("300"));
        assert!(summary.contains("One page per sheet"));
        assert!(summary.contains("All pages (3)"));
        assert!(summary.contains("Crop marks: off"));

        setup.print_all_pages = false;
        setup.page_range_text = "1-2".to_string();
        setup.layout_mode = PrintLayoutMode::MultiplePagesPerSheet;
        let summary = data_merge_settings_summary(&setup, true, 3, UnitSystem::Inches);
        assert!(summary.contains("Multiple pages per sheet (N-up)"));
        assert!(summary.contains("Custom range '1-2'"));
        assert!(summary.contains("Crop marks: on"));

        // N-up/booklet ranges count sheets, not pages.
        setup.print_all_pages = true;
        setup.page_range_text = String::new();
        let summary = data_merge_settings_summary(&setup, false, 4, UnitSystem::Inches);
        assert!(summary.contains("All sheets (4)"));
        assert!(!summary.contains("All pages"));

        // Crop marks are on when the Print Setup option is on, even if the export toggle is off.
        setup.draw_crop_marks = true;
        let summary = data_merge_settings_summary(&setup, false, 4, UnitSystem::Inches);
        assert!(summary.contains("Crop marks: on"));
        setup.draw_crop_marks = false;

        // An empty custom range must not claim "all pages".
        setup.print_all_pages = false;
        setup.page_range_text = "   ".to_string();
        let summary = data_merge_settings_summary(&setup, false, 3, UnitSystem::Inches);
        assert!(summary.contains("Custom range (not set)"));
        assert!(!summary.contains("All pages"));

        // v1.3 booklet mode and PDF quality/vector options are reflected in the hint.
        setup.layout_mode = PrintLayoutMode::Booklet;
        setup.pdf_vector = true;
        let summary = data_merge_settings_summary(&setup, false, 8, UnitSystem::Inches);
        assert!(summary.contains("Saddle-stitch booklet"));
        assert!(summary.contains("PDF vector: on (experimental)"));
        assert!(summary.contains("JPEG quality: Auto (DPI-based)"));
    }

    #[test]
    fn find_hit_tags_and_labels_cover_pages_master_and_table_cells() {
        assert_eq!(location_tag(0, false, None), "Page 1");
        assert_eq!(location_tag(2, false, None), "Page 3");
        assert_eq!(location_tag(0, true, None), "Master");
        assert_eq!(location_tag(0, false, Some((0, 0))), "Page 1  ·  Table 1,1");
        assert_eq!(location_tag(4, true, Some((4, 2))), "Master  ·  Table 5,3");

        assert_eq!(
            find_result_label("Page 1", "Hello world", 72),
            "Page 1  ·  Hello world"
        );
        // Newlines/tabs are flattened and the preview is truncated with an ellipsis.
        assert_eq!(
            find_result_label("Page 1", "line1\nline2", 72),
            "Page 1  ·  line1 line2"
        );
        assert_eq!(find_result_label("Page 1", "   ", 72), "Page 1");
        let long = "x".repeat(100);
        let label = find_result_label("Page 2", &long, 20);
        assert!(label.starts_with("Page 2  ·  "));
        assert!(label.ends_with('…'));
        assert!(label.chars().count() <= "Page 2  ·  ".chars().count() + 20);
    }

    #[test]
    fn library_and_match_count_labels_are_pluralized() {
        assert_eq!(match_count_label(0), "0 matches");
        assert_eq!(match_count_label(1), "1 match");
        assert_eq!(match_count_label(7), "7 matches");
        assert_eq!(object_count_label(1), "1 object");
        assert_eq!(object_count_label(3), "3 objects");
        assert_eq!(page_count_label(1), "1 page");
        assert_eq!(page_count_label(12), "12 pages");
    }

    #[test]
    fn status_warning_tone_distinguishes_errors_from_success() {
        assert!(status_warning_tone("Enter text to find."));
        assert!(status_warning_tone("No matches for \"foo\"."));
        assert!(status_warning_tone(
            "Match no longer valid; run Find again."
        ));
        assert!(status_warning_tone("No current match; run Find first."));
        assert!(status_warning_tone("Snippet save failed: name is empty"));
        assert!(status_warning_tone("Error: library folder missing"));
        assert!(status_warning_tone(
            "Select one or more objects to save as a snippet"
        ));
        assert!(status_warning_tone("Template load failed: corrupt file"));

        assert!(!status_warning_tone("3 match(es)."));
        assert!(!status_warning_tone("Match 1 of 3 · Page 2"));
        assert!(!status_warning_tone("Replaced 2 match(es) · 1 remaining."));
        assert!(!status_warning_tone(
            "Saved snippet \"Header\" (3 objects)."
        ));
        assert!(!status_warning_tone(
            "Inserted snippet \"Header\" (3 objects)."
        ));
        assert!(!status_warning_tone("Deleted template \"Brochure\"."));
        assert!(!status_warning_tone("Opened custom template \"Brochure\"."));

        // v1.6 Spellcheck statuses: unavailable/stale/rescanning are warnings; info/success stay
        // neutral.
        assert!(status_warning_tone(
            "Windows Spell Checking is unavailable on this system."
        ));
        assert!(status_warning_tone("Spellcheck is not available."));
        assert!(status_warning_tone("Issue is stale; rescanning."));
        assert!(status_warning_tone(
            "No matching occurrences remain; rescanning."
        ));
        assert!(!status_warning_tone("No spelling issues found."));
        assert!(!status_warning_tone("3 issue(s) found."));
        assert!(!status_warning_tone("Issue 1 of 3 · Page 2 · \"teh\""));
        assert!(!status_warning_tone("Changed \"teh\" to \"the\""));
        assert!(!status_warning_tone(
            "Changed 2 occurrence(s) of \"teh\" to \"the\""
        ));
    }

    #[test]
    fn spell_helpers_clamp_indices_and_label_issue_counts() {
        assert_eq!(spell_issue_count_label(0), "0 issues");
        assert_eq!(spell_issue_count_label(1), "1 issue");
        assert_eq!(spell_issue_count_label(4), "4 issues");

        // Issue index clamps to the list (0 when empty / single); out-of-range never panics.
        assert_eq!(clamp_spell_issue_index(0, 0), 0);
        assert_eq!(clamp_spell_issue_index(1, 7), 0);
        assert_eq!(clamp_spell_issue_index(3, 1), 1);
        assert_eq!(clamp_spell_issue_index(3, 99), 2);

        // Suggestion index clamps the same way (0 when there are no suggestions).
        assert_eq!(clamp_spell_suggestion_index(0, 5), 0);
        assert_eq!(clamp_spell_suggestion_index(1, 9), 0);
        assert_eq!(clamp_spell_suggestion_index(3, 1), 1);
        assert_eq!(clamp_spell_suggestion_index(3, 99), 2);
    }
}
