//! Workflow dialogs: recovery, job progress, data merge and spread preview (v1.3/v1.4).
//!
//! `OxidePublisherApp::render_workflow_windows` is called unconditionally once per frame from
//! `ui_update`, after the regular modal dialogs. It draws, in order:
//!
//! 1. the mandatory auto-save recovery prompt (no close affordance; Recover / Discard only),
//! 2. the non-modal background-job progress window (title, stage, progress, elapsed, Cancel),
//! 3. the data-merge / CSV batch-export dialog,
//! 4. the facing-page spread preview (two pages side by side at 96 DPI, cached by content hash).
//!
//! The windows use the shared v1.4 design system (`crate::ui_kit`, `crate::icons` and
//! `crate::theme::tokens`) for framing, typography, buttons, badges and cards. The module never
//! builds PDFs/print jobs itself: exports are started through the app methods added by
//! state-persistence, and page previews use the shared `NativePageRasterizer` so master page
//! content is included exactly like the printed output.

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

/// egui temp-data key for the spread-preview texture cache.
const SPREAD_CACHE_TEMP_ID: &str = "oxide_spread_preview_cache";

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
        format!("Paper: {}", settings.target_paper.label()),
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

// ============================================================================
// SPREAD PREVIEW TEXTURE CACHE
// ============================================================================

/// Rasterizes one page at 96 DPI and caches the egui texture in temp data. The cache key is the
/// page index + `compute_page_thumbnail_hash` (page + master content, layers, CSV row, page
/// numbering). `NativePageRasterizer` always includes master-page content.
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
        // Validate the page index before doing any hash/raster work.
        app.doc.pages.get(page_idx)?;
        let cache_id = egui::Id::new(SPREAD_CACHE_TEMP_ID);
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

        let (w_px, h_px, rgb) = NativePageRasterizer::render_page_layout_to_rgb(
            &app.doc,
            page_idx,
            SPREAD_PREVIEW_DPI,
        )?;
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
        let texture = ctx.load_texture(
            format!("oxide_spread_preview_page_{}", page_idx),
            color_img,
            egui::TextureOptions::LINEAR,
        );
        let handle = texture.clone();
        ctx.data_mut(|d| {
            let cache = d.get_temp_mut_or_default::<SpreadPreviewCache>(cache_id);
            cache.entries.insert(page_idx, (content_hash, texture));
        });
        Some(handle)
    }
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

    egui::Window::new(title)
        .id(egui::Id::new(JOB_WINDOW_ID))
        .anchor(
            egui::Align2::RIGHT_BOTTOM,
            egui::vec2(-SPACE_4, -JOB_WINDOW_BOTTOM_OFFSET),
        )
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
        let summary = data_merge_settings_summary(&setup, false, 3);
        assert!(summary.contains("300"));
        assert!(summary.contains("One page per sheet"));
        assert!(summary.contains("All pages (3)"));
        assert!(summary.contains("Crop marks: off"));

        setup.print_all_pages = false;
        setup.page_range_text = "1-2".to_string();
        setup.layout_mode = PrintLayoutMode::MultiplePagesPerSheet;
        let summary = data_merge_settings_summary(&setup, true, 3);
        assert!(summary.contains("Multiple pages per sheet (N-up)"));
        assert!(summary.contains("Custom range '1-2'"));
        assert!(summary.contains("Crop marks: on"));

        // N-up/booklet ranges count sheets, not pages.
        setup.print_all_pages = true;
        setup.page_range_text = String::new();
        let summary = data_merge_settings_summary(&setup, false, 4);
        assert!(summary.contains("All sheets (4)"));
        assert!(!summary.contains("All pages"));

        // Crop marks are on when the Print Setup option is on, even if the export toggle is off.
        setup.draw_crop_marks = true;
        let summary = data_merge_settings_summary(&setup, false, 4);
        assert!(summary.contains("Crop marks: on"));
        setup.draw_crop_marks = false;

        // An empty custom range must not claim "all pages".
        setup.print_all_pages = false;
        setup.page_range_text = "   ".to_string();
        let summary = data_merge_settings_summary(&setup, false, 3);
        assert!(summary.contains("Custom range (not set)"));
        assert!(!summary.contains("All pages"));

        // v1.3 booklet mode and PDF quality/vector options are reflected in the hint.
        setup.layout_mode = PrintLayoutMode::Booklet;
        setup.pdf_vector = true;
        let summary = data_merge_settings_summary(&setup, false, 8);
        assert!(summary.contains("Saddle-stitch booklet"));
        assert!(summary.contains("PDF vector: on (experimental)"));
        assert!(summary.contains("JPEG quality: Auto (DPI-based)"));
    }
}
