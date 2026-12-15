use crate::*;
use eframe::egui;
use std::time::Instant;

// ============================================================================
// UI HELPERS: MODAL GATING, UNDO EDIT SESSIONS, RANGE STATUS, CLIPBOARD
// ============================================================================

const EDIT_SESSION_TEMP_ID: &str = "oxide_inspector_edit_session";
const MODAL_WAS_OPEN_TEMP_ID: &str = "oxide_modal_was_open";
const PAGE_RENAME_FOCUS_TEMP_ID: &str = "oxide_page_rename_focus_flag";
const EDIT_KEY_PAGE_NUMBERING: u64 = u64::MAX - 1;
const EDIT_KEY_ABOUT_AUTHOR: u64 = u64::MAX - 2;

/// Shorten a label for the wrapping context toolbar while preserving its full text in a
/// hover tooltip. Handles multi-byte characters safely.
fn truncate_for_toolbar(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DialogFlags {
    recovery: bool,
    page_number: bool,
    insert_page: bool,
    print_setup: bool,
    print_layout_options: bool,
    page_setup: bool,
    layout_guides: bool,
    sheet_imposition: bool,
    exit_confirm: bool,
    about: bool,
    help: bool,
    pending_close: bool,
    page_rename: bool,
    data_merge: bool,
    spread_preview: bool,
}

fn any_dialog_flag(flags: &DialogFlags) -> bool {
    flags.recovery
        || flags.page_number
        || flags.insert_page
        || flags.print_setup
        || flags.print_layout_options
        || flags.page_setup
        || flags.layout_guides
        || flags.sheet_imposition
        || flags.exit_confirm
        || flags.about
        || flags.help
        || flags.pending_close
        || flags.page_rename
        || flags.data_merge
        || flags.spread_preview
}

/// Drag-and-drop payload for reordering page thumbnails in the Pages deck.
#[derive(Clone, Copy, Debug)]
struct PageDragPayload {
    from: usize,
}

/// One settled inspector edit (topbar or Properties deck) with the pre-edit state
/// needed for single- and multi-selection undo.
struct InspectorEditUndo {
    primary_id: ElementId,
    editing_master: bool,
    page_id: u64,
    before: LayoutElement,
    after: LayoutElement,
    /// When the edit came from an independent multi-selection, the pre-edit state of
    /// every selected element (including the primary). `None` for single/group edits.
    selected_before: Option<Vec<(ElementId, LayoutElement)>>,
}

/// Whether an inspector edit should propagate to all selected elements. A single
/// grouped object is treated as one unit so its members keep their relative layout.
fn inspector_propagates_to_selection(selected_count: usize, is_single_group: bool) -> bool {
    selected_count > 1 && !is_single_group
}

/// Pair index into `imposition::spread_pairs(page_count)` for the active page.
fn spread_preview_pair_index(active_page_idx: usize, page_count: usize) -> usize {
    if page_count == 0 {
        0
    } else {
        active_page_idx.min(page_count - 1) / 2
    }
}

/// Landscape counterpart of a portrait target paper, used once when the user selects
/// the saddle-stitch Booklet layout. Already-landscape targets are unchanged.
fn booklet_landscape_target(paper: PageFormat) -> PageFormat {
    let dim = paper.dimensions_pt();
    if dim.x >= dim.y {
        return paper;
    }
    match paper {
        PageFormat::LetterPortrait => PageFormat::LetterLandscape,
        PageFormat::FolioPortrait => PageFormat::FolioLandscape,
        PageFormat::LegalPortrait => PageFormat::LegalLandscape,
        PageFormat::A4Portrait => PageFormat::A4Landscape,
        PageFormat::A3Portrait => PageFormat::A3Landscape,
        // There is no TabloidLandscape preset; use the equivalent custom size.
        PageFormat::Tabloid => PageFormat::Custom {
            width_pt: dim.y,
            height_pt: dim.x,
        },
        PageFormat::Custom {
            width_pt,
            height_pt,
        } if height_pt > width_pt => PageFormat::Custom {
            width_pt: height_pt,
            height_pt: width_pt,
        },
        other => other,
    }
}

/// Validates a page label for the rename dialog: non-empty after trimming.
fn page_rename_valid_name(buffer: &str) -> Result<String, &'static str> {
    let trimmed = buffer.trim();
    if trimmed.is_empty() {
        Err("Page name cannot be empty.")
    } else {
        Ok(trimmed.to_string())
    }
}

/// Label for Print Setup's PDF image-quality combo box.
fn pdf_quality_label(q: PdfJpegQuality) -> &'static str {
    match q {
        PdfJpegQuality::Auto => "Auto (DPI-based)",
        PdfJpegQuality::Compact => "Compact (JPEG 80)",
        PdfJpegQuality::High => "High (JPEG 92)",
        PdfJpegQuality::Maximum => "Maximum (JPEG 100)",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditSessionKey {
    tab: usize,
    master: bool,
    page_id: u64,
    elem_id: u64,
}

#[derive(Clone, Copy, Debug)]
struct EditSession {
    key: EditSessionKey,
    focus_id: Option<egui::Id>,
    created_frame: u64,
}

fn clear_edit_session(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<EditSession>(egui::Id::new(EDIT_SESSION_TEMP_ID)));
}

/// A session continues when it refers to the same target/focus and a new pointer press has not
/// started a separate interaction. A session created on the current frame's press/drag is kept.
fn edit_session_continues(
    sess: &EditSession,
    key: EditSessionKey,
    focus_id: Option<egui::Id>,
    pointer_pressed: bool,
    frame_nr: u64,
) -> bool {
    sess.key == key
        && sess.focus_id == focus_id
        && !(pointer_pressed && sess.focus_id.is_none() && sess.created_frame != frame_nr)
}

/// Returns true when the caller should push a pre-edit undo snapshot.
/// The session stays active while the same widget is focused / dragged / popup-edited,
/// so a typing or dragging session produces exactly one undo step.
fn edit_session_should_snapshot(ctx: &egui::Context, key: EditSessionKey) -> bool {
    let focus_id = ctx.memory(|m| m.focused());
    let frame_nr = ctx.frame_nr();
    let (pointer_down, pointer_pressed, pointer_released) = ctx.input(|i| {
        (
            i.pointer.any_down(),
            i.pointer.any_pressed(),
            i.pointer.any_released(),
        )
    });
    let interaction = focus_id.is_some() || pointer_down || pointer_released;
    let existing = ctx.data(|d| d.get_temp::<EditSession>(egui::Id::new(EDIT_SESSION_TEMP_ID)));
    let continuing = existing
        .map(|sess| {
            edit_session_continues(&sess, key, focus_id, pointer_pressed, frame_nr) && interaction
        })
        .unwrap_or(false);
    if continuing {
        return false;
    }
    if interaction {
        ctx.data_mut(|d| {
            d.insert_temp(
                egui::Id::new(EDIT_SESSION_TEMP_ID),
                EditSession {
                    key,
                    focus_id,
                    created_frame: frame_nr,
                },
            );
        });
    } else {
        clear_edit_session(ctx);
    }
    true
}

/// Drops an edit session once keyboard/pointer interaction has ended or moved elsewhere.
fn edit_session_maintain(ctx: &egui::Context) {
    let focus_id = ctx.memory(|m| m.focused());
    let frame_nr = ctx.frame_nr();
    let (pointer_down, pointer_pressed, pointer_released) = ctx.input(|i| {
        (
            i.pointer.any_down(),
            i.pointer.any_pressed(),
            i.pointer.any_released(),
        )
    });
    let interaction = focus_id.is_some() || pointer_down || pointer_released;
    let existing = ctx.data(|d| d.get_temp::<EditSession>(egui::Id::new(EDIT_SESSION_TEMP_ID)));
    if let Some(sess) = existing {
        let valid = edit_session_continues(&sess, sess.key, focus_id, pointer_pressed, frame_nr);
        if !interaction || !valid {
            clear_edit_session(ctx);
        }
    }
}

fn layout_element_changed(before: &LayoutElement, after: &LayoutElement) -> bool {
    match (serde_json::to_string(before), serde_json::to_string(after)) {
        (Ok(a), Ok(b)) => a != b,
        _ => format!("{:?}", before) != format!("{:?}", after),
    }
}

fn document_layers_changed(before: &[DocumentLayer], after: &[DocumentLayer]) -> bool {
    match (serde_json::to_string(before), serde_json::to_string(after)) {
        (Ok(a), Ok(b)) => a != b,
        _ => format!("{:?}", before) != format!("{:?}", after),
    }
}

/// Formats the custom page-range count label plus an optional validation error.
fn range_status_label(
    result: &Result<Vec<usize>, String>,
    total_units: usize,
    unit_name: &str,
) -> (String, Option<String>) {
    match result {
        Ok(indices) => (
            format!(
                "({} of {} {})",
                indices.len(),
                total_units,
                unit_name.to_lowercase()
            ),
            None,
        ),
        Err(err) => (
            format!(
                "(invalid range — 0 of {} {})",
                total_units,
                unit_name.to_lowercase()
            ),
            Some(err.clone()),
        ),
    }
}

/// Reproduces the canvas fit semantics for the inspector Trim sliders: when a crop
/// field changes, adjust the aperture rect (and rotation-compensated centre) so the
/// full image stays pinned in place, exactly like dragging a crop bracket on canvas.
/// Returns `(new_element_rect, crop)` for the element's current rotation.
fn pin_full_image_for_new_crop(
    rect0: egui::Rect,
    rotation_deg: f32,
    flip_h: bool,
    flip_v: bool,
    crop0: &ImageCrop,
    crop_new: &ImageCrop,
) -> (egui::Rect, ImageCrop) {
    if crop0 == crop_new {
        return (rect0, *crop_new);
    }
    // Same sanitisation order as the canvas renderer: single side <= 90%,
    // combined per axis <= 95%.
    let sanitize = |c: &ImageCrop| -> (f32, f32, f32, f32) {
        let left = if c.left.is_finite() {
            c.left.clamp(0.0, 0.90)
        } else {
            0.0
        };
        let right = if c.right.is_finite() {
            c.right.clamp(0.0, (0.95 - left).max(0.0))
        } else {
            0.0
        };
        let top = if c.top.is_finite() {
            c.top.clamp(0.0, 0.90)
        } else {
            0.0
        };
        let bottom = if c.bottom.is_finite() {
            c.bottom.clamp(0.0, (0.95 - top).max(0.0))
        } else {
            0.0
        };
        (left, right, top, bottom)
    };

    let full = crate::ui_canvas::picture_full_rect(rect0, crop0, flip_h, flip_v);
    let full_w = full.width().max(0.001_f32);
    let full_h = full.height().max(0.001_f32);
    // Geometric (displayed) trims of the current aperture inside the full image.
    let old_l = ((rect0.left() - full.left()) / full_w).clamp(0.0_f32, 1.0_f32);
    let old_r = ((full.right() - rect0.right()) / full_w).clamp(0.0_f32, 1.0_f32);
    let old_t = ((rect0.top() - full.top()) / full_h).clamp(0.0_f32, 1.0_f32);
    let old_b = ((full.bottom() - rect0.bottom()) / full_h).clamp(0.0_f32, 1.0_f32);

    let (sl, sr, st, sb) = sanitize(crop_new);
    let (new_l, new_r) = if flip_h { (sr, sl) } else { (sl, sr) };
    let (new_t, new_b) = if flip_v { (sb, st) } else { (st, sb) };

    let new_w = (full_w * (1.0 - new_l - new_r)).max(0.5_f32);
    let new_h = (full_h * (1.0 - new_t - new_b)).max(0.5_f32);

    // Local centre shift of the aperture (opposite edge stays fixed).
    let qx = ((new_l - new_r) - (old_l - old_r)) * full_w * 0.5_f32;
    let qy = ((new_t - new_b) - (old_t - old_b)) * full_h * 0.5_f32;
    let rot = if rotation_deg.is_finite() {
        rotation_deg.to_radians()
    } else {
        0.0
    };
    let (sin, cos) = (rot.sin(), rot.cos());
    let c0 = rect0.center();
    // Rotation compensation (same as canvas crop_drag_update): keep the full
    // image's world-space footprint fixed for rotated pictures.
    let c1 = egui::pos2(c0.x + qx * cos - qy * sin, c0.y + qx * sin + qy * cos);
    let rect_new = egui::Rect::from_min_size(
        egui::pos2(c1.x - new_w * 0.5_f32, c1.y - new_h * 0.5_f32),
        egui::vec2(new_w, new_h),
    );
    (rect_new, *crop_new)
}

fn os_clipboard_text() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        read_windows_clipboard_text()
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Always-present, non-interactive dim backdrop. It is created on the first frame (before
/// any dialog can ever be shown), so in egui 0.27's Middle layer it always sorts below dialogs.
fn draw_modal_backdrop(ctx: &egui::Context, modal_open: bool) {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("oxide_modal_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .interactable(false)
        .show(ctx, |ui| {
            if modal_open {
                ui.painter().with_clip_rect(screen).rect_filled(
                    screen,
                    0.0_f32,
                    egui::Color32::from_black_alpha(96),
                );
            }
        });
}

impl OxidePublisherApp {
    fn dialog_flags(&self) -> DialogFlags {
        DialogFlags {
            recovery: self.show_recovery_prompt,
            page_number: self.show_page_number_dialog,
            insert_page: self.show_insert_page_dialog,
            print_setup: self.show_print_setup_dialog,
            print_layout_options: self.show_print_layout_options_subdialog,
            page_setup: self.show_page_setup_dialog,
            layout_guides: self.show_layout_guides_dialog,
            sheet_imposition: self.show_sheet_imposition_dialog,
            exit_confirm: self.show_exit_confirmation_dialog,
            about: self.show_about_dialog,
            help: self.show_help_guide_dialog,
            pending_close: self.pending_close_tab_idx.is_some(),
            page_rename: self.show_page_rename_dialog,
            data_merge: self.show_data_merge_dialog,
            spread_preview: self.show_spread_preview,
        }
    }

    fn any_dialog_open(&self) -> bool {
        any_dialog_flag(&self.dialog_flags())
    }

    /// Escape closes the topmost dialog / prompt. Returns true if something was closed.
    /// The recovery prompt is mandatory (Recover / Discard only), so Escape is ignored there.
    fn cancel_top_dialog(&mut self) -> bool {
        if self.show_recovery_prompt {
            false
        } else if self.show_page_rename_dialog {
            self.show_page_rename_dialog = false;
            self.page_rename_buffer.clear();
            true
        } else if self.show_data_merge_dialog {
            self.show_data_merge_dialog = false;
            true
        } else if self.show_spread_preview {
            self.show_spread_preview = false;
            true
        } else if self.show_help_guide_dialog {
            self.show_help_guide_dialog = false;
            true
        } else if self.show_about_dialog {
            self.show_about_dialog = false;
            true
        } else if self.show_exit_confirmation_dialog {
            self.show_exit_confirmation_dialog = false;
            true
        } else if self.pending_close_tab_idx.is_some() {
            self.pending_close_tab_idx = None;
            true
        } else if self.show_sheet_imposition_dialog {
            self.show_sheet_imposition_dialog = false;
            true
        } else if self.show_print_layout_options_subdialog {
            self.show_print_layout_options_subdialog = false;
            true
        } else if self.show_print_setup_dialog {
            self.show_print_setup_dialog = false;
            true
        } else if self.show_page_setup_dialog {
            self.show_page_setup_dialog = false;
            true
        } else if self.show_layout_guides_dialog {
            self.show_layout_guides_dialog = false;
            true
        } else if self.show_insert_page_dialog {
            self.show_insert_page_dialog = false;
            true
        } else if self.show_page_number_dialog {
            self.show_page_number_dialog = false;
            true
        } else {
            false
        }
    }

    /// Opens the page-rename modal prefilled with the page's current label.
    fn begin_page_rename(&mut self, idx: usize) {
        if let Some(page) = self.doc.pages.get(idx) {
            self.page_rename_idx = idx;
            self.page_rename_buffer = page.label.clone();
            self.show_page_rename_dialog = true;
        } else {
            self.notify("That page no longer exists");
        }
    }

    /// Opens the Spread Preview workflow window on a specific page's facing-page pair.
    fn open_spread_preview_page(&mut self, page_idx: usize) {
        self.spread_preview_idx = spread_preview_pair_index(page_idx, self.doc.pages.len());
        self.show_spread_preview = true;
    }

    /// Opens the Spread Preview workflow window on the active page's facing-page pair.
    fn open_spread_preview(&mut self) {
        self.open_spread_preview_page(self.doc.active_page_idx);
    }

    /// Collects printer/driver/DEVMODE/ONNX diagnostics, writes them to the app-data folder,
    /// notifies the path, and opens the report with the default text viewer.
    fn run_print_diagnostics(&mut self) {
        let report = print_diag::collect_print_diagnostics();
        let path = app_data_path("print_diagnostics.txt");
        match atomic_write_file(&path, report.as_bytes()) {
            Ok(()) => {
                let opened = open_path_in_default_app(path.to_string_lossy().as_ref());
                if opened {
                    self.notify(format!(
                        "Print diagnostics saved and opened: {}",
                        path.display()
                    ));
                } else {
                    self.notify(format!(
                        "Print diagnostics saved (could not open automatically): {}",
                        path.display()
                    ));
                }
            }
            Err(err) => {
                self.notify(format!("Could not write print diagnostics: {}", err));
            }
        }
    }

    /// Opens the crash log when present (written by the crash telemetry hook), otherwise
    /// opens the app-data folder. Always reports the path that was opened.
    fn open_crash_log_or_app_data(&mut self) {
        let log_path = app_data_path("oxide_publisher_crash.log");
        let (target, is_log) = if log_path.is_file() {
            (log_path.clone(), true)
        } else {
            let dir = log_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
            (dir, false)
        };
        let opened = open_path_in_default_app(target.to_string_lossy().as_ref());
        let kind = if is_log {
            "Crash log"
        } else {
            "Crash log not found; app data folder"
        };
        if opened {
            self.notify(format!("{} opened: {}", kind, target.display()));
        } else {
            self.notify(format!(
                "{} (could not open automatically): {}",
                kind,
                target.display()
            ));
        }
    }

    /// Propagates a settled inspector edit to the rest of an independent multi-selection
    /// and pushes one pre-edit undo snapshot at the start of the edit session.
    fn settle_inspector_edit(
        &mut self,
        ctx: &egui::Context,
        edit: InspectorEditUndo,
        propagate: bool,
    ) {
        if !layout_element_changed(&edit.before, &edit.after) {
            return;
        }
        // Propagate on every changed frame of a session (e.g. each step of a slider drag),
        // not only on the frame that opens the undo entry.
        if propagate {
            self.propagate_primary_edit_to_selection(
                edit.primary_id,
                &edit.before,
                &edit.after,
                edit.editing_master,
            );
        }
        // Preflight can change during a continuing typing/drag session too (the snapshot only
        // fires once, on the first changed frame).
        self.preflight_dirty = true;
        let key = EditSessionKey {
            tab: self.active_tab_idx,
            master: edit.editing_master,
            page_id: edit.page_id,
            elem_id: edit.primary_id,
        };
        if edit_session_should_snapshot(ctx, key) {
            if let Some(before_list) = edit.selected_before {
                self.push_selected_pre_edit_undo(before_list, edit.editing_master);
            } else {
                self.push_element_pre_edit_undo(edit.primary_id, edit.editing_master, edit.before);
            }
        }
    }

    /// Reads OS clipboard text before falling back to the internal/image clipboard.
    /// Also callable from the canvas context menu (DtpAction::Paste).
    pub(crate) fn paste_with_os_text(&mut self) {
        let text = os_clipboard_text();
        self.paste_clipboard_content(text);
    }

    fn push_element_pre_edit_undo(
        &mut self,
        elem_id: ElementId,
        editing_master: bool,
        before: LayoutElement,
    ) {
        self.snapshot_for_undo();
        if let Some(undo_doc) = self.undo_stack.last_mut() {
            if editing_master {
                undo_doc.master_page.elements.insert(elem_id, before);
            } else if let Some(page) = undo_doc.pages.get_mut(undo_doc.active_page_idx) {
                page.elements.insert(elem_id, before);
            }
        }
        self.preflight_dirty = true;
    }

    fn push_page_numbering_pre_edit_undo(&mut self, before: PageNumberingSettings) {
        self.snapshot_for_undo();
        if let Some(undo_doc) = self.undo_stack.last_mut() {
            undo_doc.page_numbering = before;
        }
        self.preflight_dirty = true;
    }

    fn push_author_pre_edit_undo(&mut self, before: Option<String>) {
        self.snapshot_for_undo();
        if let Some(undo_doc) = self.undo_stack.last_mut() {
            undo_doc.author = before;
        }
    }

    fn push_layers_pre_edit_undo(&mut self, before: Vec<DocumentLayer>) {
        self.snapshot_for_undo();
        if let Some(undo_doc) = self.undo_stack.last_mut() {
            undo_doc.layers = before;
        }
        self.preflight_dirty = true;
    }

    /// Drops the recovery snapshot once an explicit save leaves every tab clean, so a
    /// stale auto-save is not offered on the next launch.
    fn clear_autosave_if_workspace_clean(&mut self) {
        if !self.has_any_unsaved_changes() {
            self.clear_autosave();
        }
    }

    /// Saves every dirty tab, stopping on the first tab whose save is canceled/fails.
    /// Returns true when the whole workspace is clean.
    fn save_all_tabs_for_exit(&mut self) -> bool {
        let max_rounds = self.tabs.len().saturating_add(2);
        for _ in 0..max_rounds {
            if self.has_unsaved_changes() {
                self.save_project();
                if self.has_unsaved_changes() {
                    return false;
                }
            }
            let next_dirty = self.tabs.iter().enumerate().find_map(|(idx, tab)| {
                if idx != self.active_tab_idx && tab.is_dirty && idx < self.tabs.len() {
                    Some(idx)
                } else {
                    None
                }
            });
            if let Some(next_idx) = next_dirty {
                let previous = self.active_tab_idx;
                self.switch_to_tab(next_idx);
                if self.active_tab_idx == previous {
                    return false;
                }
                continue;
            }
            return !self.has_any_unsaved_changes();
        }
        !self.has_any_unsaved_changes()
    }
}

// 7. APPLICATION UI UPDATE LOOP & DUAL-TIER WORKSPACE
// ============================================================================

impl eframe::App for OxidePublisherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let pal = self.palette();
        // True when any dialog / confirmation prompt is open. This single flag gates every
        // global shortcut, disables all background panels and drives the modal backdrop.
        let mut modal_open = self.any_dialog_open();
        // Was there any input this frame that could mutate an inspector field? (hover-only pointer
        // movement is excluded so idle frames avoid cloning/serializing the selected element.)
        let edit_input_this_frame = ctx.input(|i| {
            i.pointer.any_down()
                || i.events
                    .iter()
                    .any(|e| !matches!(e, egui::Event::PointerMoved(_)))
        });

        // Promote fonts queued on the previous frame now that egui has rebuilt its font atlas
        if !self.pending_font_families.is_empty() {
            for fam in self.pending_font_families.drain() {
                self.valid_font_families.insert(fam);
            }
        }

        // Ensure any fonts referenced on the active page are lazy-loaded into egui
        {
            let mut missing_fonts: Vec<String> = Vec::new();
            let active_elems = if self.doc.editing_master_page {
                &self.doc.master_page.elements
            } else {
                &self.doc.pages[self.doc.active_page_idx].elements
            };
            for elem in active_elems.values() {
                if let ElementPayload::TextFrame { style, .. } = &elem.payload {
                    if !style.font_family.is_empty()
                        && !self.valid_font_families.contains(&style.font_family)
                    {
                        missing_fonts.push(style.font_family.clone());
                    }
                }
            }
            for fam in missing_fonts {
                self.ensure_font_loaded(ctx, &fam);
            }
        }

        // 1a. Drain completed background jobs early (PDF/N-up/batch/print/ONNX outcomes are
        // applied on the UI thread, with notifications, before panels read document state).
        self.poll_jobs(ctx);
        let job_active = self.job_active();
        if job_active {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        if self.active_tool == ToolKind::Eyedropper {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        // 1. Multi-threaded background image decoding: drain completed textures
        let mut loaded_any_async_image = false;
        while let Ok(res) = self.image_loader_rx.try_recv() {
            if let Ok(mut pending) = self.pending_image_loads.lock() {
                pending.remove(&res.cache_key);
            }
            let color_img =
                egui::ColorImage::from_rgba_unmultiplied([res.width, res.height], &res.rgba);
            let tex_id = format!("{}::{:?}", res.cache_key.0, res.cache_key.1);
            let tex = ctx.load_texture(&tex_id, color_img, egui::TextureOptions::LINEAR);
            self.image_texture_cache.insert(res.cache_key, tex);
            loaded_any_async_image = true;
        }
        if loaded_any_async_image {
            ctx.request_repaint();
        }

        // Automated Memory & Cache Purge:
        // Only prune when a new texture finishes loading (never every frame)
        if loaded_any_async_image && self.image_texture_cache.len() > 16 {
            self.optimize_memory();
        }

        // 1b. Background Auto-Save every 120 seconds when any tab has unsaved edits.
        // autosave_now() atomically writes the whole multi-tab session; failures are surfaced.
        if self.last_autosave.elapsed().as_secs() >= 120 {
            self.last_autosave = Instant::now();
            if self.has_any_unsaved_changes() && !self.autosave_now() {
                self.notify("Auto-save failed — could not write recovery data");
            }
        }

        // 2. Intercept window close request. While a dialog / prompt is open the close request is
        // cancelled so the user must resolve the dialog first; otherwise guard unsaved work.
        if ctx.input(|i| i.viewport().close_requested()) {
            if modal_open {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.has_any_unsaved_changes() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.show_exit_confirmation_dialog = true;
                modal_open = true;
            } else {
                // Clean exit: discard the recovery snapshot so a stale auto-save is not offered
                // on the next launch.
                self.clear_autosave();
            }
        }

        // 2b. Escape cancels the topmost dialog / prompt (unless an egui popup consumed it).
        if modal_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let popup_open = ctx.memory(|m| m.any_popup_open());
            if !popup_open {
                self.cancel_top_dialog();
                modal_open = self.any_dialog_open();
            }
        }

        // 2c. On any modal transition release background keyboard focus and close leftover
        // menus/popups, then forget inspector edit sessions (they belong to a different UI state).
        let was_modal_open = ctx
            .data(|d| d.get_temp::<bool>(egui::Id::new(MODAL_WAS_OPEN_TEMP_ID)))
            .unwrap_or(false);
        if modal_open != was_modal_open {
            ctx.memory_mut(|m| m.close_popup());
            if let Some(focused) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(focused));
            }
            clear_edit_session(ctx);
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(MODAL_WAS_OPEN_TEMP_ID), modal_open));
        }

        // Poll Win32 Ctrl+V every frame so the edge detector never fires spuriously after a modal closes.
        #[cfg(target_os = "windows")]
        let ctrl_v_poll_edge = {
            let now = is_windows_ctrl_v_down();
            let edge = now && !self.was_ctrl_v_down;
            self.was_ctrl_v_down = now;
            edge
        };

        // 2d. All global shortcuts, canvas hotkeys, clipboard handling and file drops are ignored
        // while any dialog / confirmation prompt OR an egui menu/popup (combo box, color picker,
        // context menu) is open, so shortcuts never mutate the document behind a popup.
        let background_popup_open = !modal_open && ctx.memory(|m| m.any_popup_open());
        if !modal_open && !background_popup_open {
            // 3. F1 Quick Start & User Guide shortcut
            if ctx.input(|i| i.key_pressed(egui::Key::F1)) {
                self.show_help_guide_dialog = true;
            }

            // Keyboard Shortcuts
            if ctx.input(|i| i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(egui::Key::S)) {
                self.save_project_as();
                self.clear_autosave_if_workspace_clean();
            } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
                self.save_project();
                self.clear_autosave_if_workspace_clean();
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::O)) {
                self.open_project();
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::N)) {
                self.new_document_tab(PublisherDocument::default(), "Created New Blank Document");
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::W)) {
                self.request_close_tab(self.active_tab_idx);
            }
            if self.tabs.len() > 1
                && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Tab))
            {
                let backwards = ctx.input(|i| i.modifiers.shift);
                let next_idx = if backwards {
                    if self.active_tab_idx == 0 {
                        self.tabs.len() - 1
                    } else {
                        self.active_tab_idx - 1
                    }
                } else {
                    (self.active_tab_idx + 1) % self.tabs.len()
                };
                self.switch_to_tab(next_idx);
            }
            let is_typing = self.editing_text_id.is_some()
                || self.editing_table_cell.is_some()
                || ctx.wants_keyboard_input();

            // Process egui system clipboard events & inter-app sharing
            let mut pasted_text_from_event = None;
            let mut handled_copy_event = false;
            let mut handled_cut_event = false;
            let mut handled_paste_event = false;
            let events = ctx.input(|i| i.events.clone());
            for event in &events {
                match event {
                    egui::Event::Copy => {
                        if !is_typing {
                            self.copy_selected(Some(ctx));
                            handled_copy_event = true;
                        }
                    }
                    egui::Event::Cut => {
                        if !is_typing {
                            self.cut_selected(Some(ctx));
                            handled_cut_event = true;
                        }
                    }
                    egui::Event::Paste(text) if !is_typing => {
                        pasted_text_from_event = Some(text.clone());
                        handled_paste_event = true;
                    }
                    _ => {}
                }
            }

            if let Some(p_text) = pasted_text_from_event {
                self.paste_clipboard_content(Some(p_text));
            }

            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::E)) {
                self.export_pdf_to_file(true);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::P)) {
                self.print_document();
            }

            if self.is_crop_mode
                && ctx
                    .input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape))
            {
                self.is_crop_mode = false;
                self.active_crop_handle = None;
                self.crop_initial_full_rect = None;
                self.notify("Crop Applied");
            }

            let ctrl = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
            if !is_typing {
                if ctrl && ctx.input(|i| i.key_pressed(egui::Key::D)) {
                    self.duplicate_selected();
                }
                if ctrl && ctx.input(|i| i.key_pressed(egui::Key::A)) {
                    let page = if self.doc.editing_master_page {
                        &self.doc.master_page
                    } else {
                        &self.doc.pages[self.doc.active_page_idx]
                    };
                    self.selected_ids.clear();
                    for (&eid, elem) in &page.elements {
                        let layer_ok = self
                            .doc
                            .layers
                            .iter()
                            .find(|l| l.id == elem.layer_id)
                            .map(|l| l.visible && !l.locked)
                            .unwrap_or(true);
                        if elem.visible && !elem.locked && layer_ok {
                            self.selected_ids.insert(eid);
                        }
                    }
                    self.selected_id = self.selected_ids.iter().next_back().copied();
                    let count = self.selected_ids.len();
                    self.notify(format!("Selected All ({} objects)", count));
                }
                if ctrl && ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::G)) {
                    self.ungroup_selected();
                } else if ctrl && ctx.input(|i| !i.modifiers.shift && i.key_pressed(egui::Key::G)) {
                    self.group_selected();
                }
                if !handled_copy_event && ctrl && ctx.input(|i| i.key_pressed(egui::Key::C)) {
                    self.copy_selected(Some(ctx));
                }
                if !handled_cut_event && ctrl && ctx.input(|i| i.key_pressed(egui::Key::X)) {
                    self.cut_selected(Some(ctx));
                }
                if !handled_paste_event && ctrl && ctx.input(|i| i.key_pressed(egui::Key::V)) {
                    self.paste_with_os_text();
                    handled_paste_event = true;
                }
            }

            // Fallback for Windows: egui-winit swallows Ctrl+V when the OS clipboard
            // holds an image (CF_DIB/PNG/CF_HDROP) without CF_UNICODETEXT.
            #[cfg(target_os = "windows")]
            {
                if ctrl_v_poll_edge
                    && !handled_paste_event
                    && !is_typing
                    && ctx.input(|i| i.focused)
                    && !windows_clipboard_has_text()
                {
                    self.paste_clipboard_content(None);
                }
            }

            if !is_typing {
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Z)) {
                    self.undo();
                }
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Y)) {
                    self.redo();
                }
                let ctrl_open_b = ctx.input(|i| i.modifiers.ctrl && !i.modifiers.shift && (i.key_pressed(egui::Key::OpenBracket) || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::OpenBracket, pressed: true, modifiers, .. } if modifiers.ctrl && !modifiers.shift))));
                let ctrl_close_b = ctx.input(|i| i.modifiers.ctrl && !i.modifiers.shift && (i.key_pressed(egui::Key::CloseBracket) || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::CloseBracket, pressed: true, modifiers, .. } if modifiers.ctrl && !modifiers.shift))));
                let ctrl_shift_open_b = ctx.input(|i| i.modifiers.ctrl && i.modifiers.shift && (i.key_pressed(egui::Key::OpenBracket) || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::OpenBracket, pressed: true, modifiers, .. } if modifiers.ctrl && modifiers.shift))));
                let ctrl_shift_close_b = ctx.input(|i| i.modifiers.ctrl && i.modifiers.shift && (i.key_pressed(egui::Key::CloseBracket) || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::CloseBracket, pressed: true, modifiers, .. } if modifiers.ctrl && modifiers.shift))));
                if ctrl_shift_close_b {
                    self.bring_to_front();
                } else if ctrl_shift_open_b {
                    self.send_to_back();
                } else if ctrl_open_b {
                    self.adjust_selected_font_size(-1.0_f32);
                } else if ctrl_close_b {
                    self.adjust_selected_font_size(1.0_f32);
                }
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Semicolon)) {
                    self.doc.guides.show_user_guides = !self.doc.guides.show_user_guides;
                    let msg = if self.doc.guides.show_user_guides {
                        "Ruler Guidelines Shown (Ctrl+;)"
                    } else {
                        "Ruler Guidelines Hidden (Ctrl+;)"
                    };
                    self.notify(msg);
                }
                // GIMP-Style Eyedropper Shortcut: 'I'
                if ctx.input(|i| i.key_pressed(egui::Key::I)) {
                    if self.active_tool == ToolKind::Eyedropper {
                        self.active_tool = ToolKind::Pointer;
                        self.eyedropper_page_buffer = None;
                        self.notify("Pointer Tool (V)");
                    } else {
                        self.active_tool = ToolKind::Eyedropper;
                        self.eyedropper_page_buffer = None;
                        self.clear_transient_modes();
                        self.notify(
                            "Eyedropper Tool (I): Click any element or image to pick color",
                        );
                    }
                }
            }

            // Return to Pointer on Escape from Eyedropper
            if ctx.input(|i| i.key_pressed(egui::Key::Escape))
                && self.active_tool == ToolKind::Eyedropper
            {
                self.active_tool = ToolKind::Pointer;
                self.eyedropper_loaded_color = None;
                self.eyedropper_target = None;
                self.eyedropper_page_buffer = None;
                self.notify("Pointer Tool (V)");
            }

            // Drag & Drop Single or Multiple Image / .oxpub files directly onto the canvas
            let (has_hovered, dropped_paths) = ctx.input(|i| {
                let paths: Vec<std::path::PathBuf> = i
                    .raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .collect();
                (!i.raw.hovered_files.is_empty(), paths)
            });
            if has_hovered || !dropped_paths.is_empty() {
                ctx.request_repaint();
            }
            if !dropped_paths.is_empty() {
                self.handle_dropped_files(dropped_paths);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num0)) {
                self.first_frame_fit = true;
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num1)) {
                self.viewport.zoom = 1.0_f32;
            }
            if !is_typing && ctx.input(|i| i.key_pressed(egui::Key::F2)) {
                if let Some(id) = self.selected_id {
                    let kind = {
                        let page = if self.doc.editing_master_page {
                            &self.doc.master_page
                        } else {
                            &self.doc.pages[self.doc.active_page_idx]
                        };
                        page.elements
                            .get(&id)
                            .map(|e| match e.payload {
                                ElementPayload::TextFrame { .. } => 1u8,
                                ElementPayload::Table { .. } => 2u8,
                                _ => 0u8,
                            })
                            .unwrap_or(0u8)
                    };
                    if kind == 1 {
                        self.snapshot_for_undo();
                        self.editing_text_id = Some(id);
                        self.just_started_text_edit = true;
                        self.notify("Editing Text (Esc to finish)");
                    } else if kind == 2 {
                        self.snapshot_for_undo();
                        self.editing_table_cell = Some((id, 0, 0));
                        self.just_started_table_edit = true;
                        self.notify("Editing Table Cell (Tab to next, Esc to finish)");
                    }
                }
            }

            // SAFE KEYBOARD SHORTCUTS: Only trigger when not typing in inline text editor!
            if !ctx.wants_keyboard_input()
                && self.editing_text_id.is_none()
                && self.editing_table_cell.is_none()
            {
                // Delete key: deletes selected element OR selected guideline
                if ctx.input(|i| {
                    i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)
                }) {
                    if let Some(g_idx) = self.selected_user_guide.take() {
                        if g_idx < self.doc.user_guides.len() {
                            self.snapshot_for_undo();
                            self.doc.user_guides.remove(g_idx);
                            self.notify("Deleted Guideline");
                        }
                    } else {
                        self.delete_selected();
                    }
                }
                if ctx
                    .input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter))
                {
                    if self.is_crop_mode {
                        self.is_crop_mode = false;
                        self.notify("Crop Applied");
                    }
                    self.selected_user_guide = None;
                }
                let no_ctrl_alt =
                    !ctx.input(|i| i.modifiers.ctrl || i.modifiers.command || i.modifiers.alt);
                let shift_only = no_ctrl_alt && ctx.input(|i| i.modifiers.shift);
                let plain_key = no_ctrl_alt && !ctx.input(|i| i.modifiers.shift);

                if no_ctrl_alt && ctx.input(|i| i.key_pressed(egui::Key::Home)) {
                    self.bring_to_front();
                }
                if no_ctrl_alt && ctx.input(|i| i.key_pressed(egui::Key::End)) {
                    self.send_to_back();
                }
                if shift_only && ctx.input(|i| i.key_pressed(egui::Key::H)) {
                    self.flip_selected_horizontal();
                }
                if shift_only && ctx.input(|i| i.key_pressed(egui::Key::V)) {
                    self.flip_selected_vertical();
                }
                if plain_key {
                    if ctx.input(|i| i.key_pressed(egui::Key::V)) {
                        self.active_tool = ToolKind::Pointer;
                        self.eyedropper_page_buffer = None;
                        self.notify("Pointer / Select Tool (V)");
                    } else if ctx.input(|i| i.key_pressed(egui::Key::H)) {
                        self.active_tool = ToolKind::Hand;
                        self.clear_transient_modes();
                        self.notify("Hand / Pan Tool (H)");
                    } else if ctx.input(|i| i.key_pressed(egui::Key::T)) {
                        self.active_tool = ToolKind::TextFrame;
                        self.clear_transient_modes();
                        self.notify("Text Frame Tool (T)");
                    } else if ctx.input(|i| i.key_pressed(egui::Key::P)) {
                        self.active_tool = ToolKind::PictureFrame;
                        self.clear_transient_modes();
                        self.notify("Picture Frame Tool (P)");
                    } else if ctx.input(|i| i.key_pressed(egui::Key::G)) {
                        self.active_tool = ToolKind::Table;
                        self.clear_transient_modes();
                        self.notify("Table Grid Tool (G)");
                    } else if ctx.input(|i| i.key_pressed(egui::Key::R)) {
                        self.active_tool = ToolKind::Rectangle;
                        self.clear_transient_modes();
                        self.notify("Rectangle Tool (R)");
                    } else if ctx.input(|i| i.key_pressed(egui::Key::O)) {
                        self.active_tool = ToolKind::Ellipse;
                        self.clear_transient_modes();
                        self.notify("Ellipse / Circle Tool (O)");
                    } else if ctx.input(|i| i.key_pressed(egui::Key::L)) {
                        self.active_tool = ToolKind::Line;
                        self.clear_transient_modes();
                        self.notify("Line Tool (L)");
                    }
                }
            }

            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Backslash)) {
                self.show_right_sidebar = !self.show_right_sidebar;
            }
            if !is_typing && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::M)) {
                self.doc.editing_master_page = !self.doc.editing_master_page;
                self.select_single(None);
                self.editing_text_id = None;
                self.editing_table_cell = None;
                self.eyedropper_page_buffer = None;
                self.clear_transient_modes();
                self.notify(if self.doc.editing_master_page {
                    "Entered Master Page View"
                } else {
                    "Returned to Normal View"
                });
            }

            // Keyboard Arrow Nudging
            if let Some(id) = self.selected_id {
                if !ctx.wants_keyboard_input()
                    && self.editing_text_id.is_none()
                    && self.editing_table_cell.is_none()
                {
                    let (k_l, k_r, k_u, k_d, shift) = ctx.input(|i| {
                        (
                            i.key_pressed(egui::Key::ArrowLeft),
                            i.key_pressed(egui::Key::ArrowRight),
                            i.key_pressed(egui::Key::ArrowUp),
                            i.key_pressed(egui::Key::ArrowDown),
                            i.modifiers.shift,
                        )
                    });
                    if k_l || k_r || k_u || k_d {
                        let can_nudge = {
                            let page = if self.doc.editing_master_page {
                                &self.doc.master_page
                            } else {
                                &self.doc.pages[self.doc.active_page_idx]
                            };
                            page.elements
                                .get(&id)
                                .map(|e| {
                                    let layer_locked = self
                                        .doc
                                        .layers
                                        .iter()
                                        .find(|l| l.id == e.layer_id)
                                        .map(|l| l.locked)
                                        .unwrap_or(false);
                                    !e.locked && !layer_locked
                                })
                                .unwrap_or(false)
                        };
                        if can_nudge {
                            self.snapshot_for_undo();
                            let step = if shift { 10.0_f32 } else { 1.0_f32 };
                            let mut nudge_ids: Vec<ElementId> =
                                self.selected_ids.iter().copied().collect();
                            if !nudge_ids.contains(&id) {
                                nudge_ids.push(id);
                            }
                            let page = if self.doc.editing_master_page {
                                &mut self.doc.master_page
                            } else {
                                &mut self.doc.pages[self.doc.active_page_idx]
                            };
                            for nid in nudge_ids {
                                if let Some(elem) = page.elements.get_mut(&nid) {
                                    if !elem.locked {
                                        if k_l {
                                            elem.x -= step;
                                        }
                                        if k_r {
                                            elem.x += step;
                                        }
                                        if k_u {
                                            elem.y -= step;
                                        }
                                        if k_d {
                                            elem.y += step;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } // if !modal_open

        // --------------------------------------------------------------------
        // TIER 1: MAIN MENU BAR (File, Edit, Insert, View, Page, Arrange)
        // --------------------------------------------------------------------
        egui::TopBottomPanel::top("top_tier1_standard_bar").exact_height(30.0_f32).show(ctx, |ui| {
            if modal_open {
                ui.set_enabled(false);
            }
            ui.horizontal_centered(|ui| {
                ui.label(egui::RichText::new("OXIDE STUDIO DTP").font(semibold_font(12.5_f32)).color(pal.accent));
                ui.separator();

                ui.menu_button("File", |ui| {
                    if ui.button("🔄 Rebuild Font Cache (oxide_font_cache.json)...").clicked() {
                        let cache = FontCache::build_and_save();
                        let count = cache.fonts.len();
                        let mut names: Vec<String> = cache.fonts.iter().map(|f| f.family.clone()).collect();
                        names.sort_by_key(|a| a.to_lowercase());
                        names.dedup();
                        self.font_cache = cache;
                        self.system_font_list = names;
                        self.notify(format!("Rebuilt font cache ({} fonts) — available immediately", count));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("📄 New Blank Document (Ctrl+N)").clicked() {
                        self.new_document_tab(PublisherDocument::default(), "Created New Blank Document");
                        ui.close_menu();
                    }
                    ui.menu_button("📋 New from Template ▾", |ui| {
                        let mut chosen: Option<(&'static str, PublisherDocument)> = None;
                        if ui.button("🏷 Delivery Vehicle Decal (5-Page Serial)").clicked() {
                            chosen = Some(("Delivery Vehicle Decal", PublisherDocument::create_decal_template()));
                        }
                        if ui.button("📰 Trifold Marketing Brochure").clicked() {
                            chosen = Some(("Trifold Brochure", PublisherDocument::create_brochure_template()));
                        }
                        if ui.button("💳 Calling Card Matrix (N-Up)").clicked() {
                            chosen = Some(("Calling Card Matrix", PublisherDocument::create_business_card_matrix()));
                        }
                        if ui.button("🪧 A5 Tent-Card Promotional Flyer").clicked() {
                            chosen = Some(("Tent-Card Flyer", PublisherDocument::create_tent_card_flyer()));
                        }
                        if let Some((name, tpl)) = chosen {
                            self.new_document_tab(tpl, format!("Loaded Template: {}", name));
                            ui.close_menu();
                        }
                    });
                    if ui.button("📂 Open Project... (Ctrl+O)").clicked() {
                        self.open_project();
                        ui.close_menu();
                    }
                    if !self.studio_settings.recent_files.is_empty() {
                        let recents = self.studio_settings.recent_files.clone();
                        ui.menu_button("🕘 Recent Projects ▾", |ui| {
                            for rp in &recents {
                                let label = std::path::Path::new(rp).file_name().and_then(|n| n.to_str()).unwrap_or(rp.as_str());
                                if ui.button(label).on_hover_text(rp).clicked() {
                                    self.open_project_from_path(rp);
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                    if self.autosave_available()
                        && ui
                            .button("♻ Recover Auto-Save")
                            .on_hover_text("Restore the auto-saved multi-tab session or legacy auto-save")
                            .clicked()
                        {
                            // recover_autosave() notifies when recovery is refused (e.g. unsaved work).
                            let _ = self.recover_autosave();
                            ui.close_menu();
                        }
                    ui.separator();
                    if ui.button("💾 Save Project (Ctrl+S)").clicked() {
                        self.save_project();
                        self.clear_autosave_if_workspace_clean();
                        ui.close_menu();
                    }
                    if ui.button("💾 Save Project As... (Ctrl+Shift+S)").clicked() {
                        self.save_project_as();
                        self.clear_autosave_if_workspace_clean();
                        ui.close_menu();
                    }
                    if ui.button("📦 Package Project with Images (Portable)...").on_hover_text("Copies all images into a local _assets folder and saves a portable .oxpub").clicked() {
                        self.package_project_with_images();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("🖼 Export Page Proof (300 DPI PNG / JPG)...").on_hover_text("Export current page at 300 DPI for client approval").clicked() {
                        self.export_page_proof_image();
                        ui.close_menu();
                    }
                    if ui.button("📊 Load CSV Data Merge ({#column})...").on_hover_text("Load a .csv file to populate {#column_name} tokens across pages and N-Up tiles").clicked() {
                        self.load_csv_data_merge();
                        ui.close_menu();
                    }
                    if !self.doc.csv_rows.is_empty()
                        && ui.button(format!("✕ Clear CSV Data ({} rows)", self.doc.csv_rows.len())).clicked() {
                            self.snapshot_for_undo();
                            self.doc.csv_headers.clear();
                            self.doc.csv_rows.clear();
                            self.print_preview_tex = None;
                            self.preflight_dirty = true;
                            self.notify("Cleared CSV Data Merge");
                            ui.close_menu();
                        }
                    if ui.button("🗂 Data Merge & Batch Export...").on_hover_text("Preview CSV rows and export one PDF per row into an output folder").clicked() {
                        self.show_data_merge_dialog = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    let export_label = match self.print_setup_settings.layout_mode {
                        PrintLayoutMode::OnePagePerSheet => "📑 Export PDF (Single Page) (Ctrl+E)...",
                        PrintLayoutMode::Booklet => "📑 Export Booklet PDF (Ctrl+E)...",
                        PrintLayoutMode::MultipleCopiesPerSheet | PrintLayoutMode::MultiplePagesPerSheet => {
                            "📑 Export PDF (Multi-Up Tiled Layout) (Ctrl+E)..."
                        }
                    };
                    if ui
                        .add_enabled(!job_active, egui::Button::new(export_label))
                        .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                        .clicked()
                    {
                        self.export_pdf_to_file(true);
                        ui.close_menu();
                    }
                    if ui.button("🖨 Print & Multi-Up Layout Setup (Ctrl+P)...").clicked() {
                        self.open_print_setup_dialog();
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(!job_active, egui::Button::new("📑 Export Single Pages PDF (1:1 per page)..."))
                        .on_hover_text("Exports every document page 1:1, ignoring multi-up/booklet layout. In One Page per Sheet layout, the print range applies; otherwise all pages are exported.")
                        .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                        .clicked()
                    {
                        self.export_single_pages_pdf_to_file(true);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("🩺 Print Diagnostics...").on_hover_text("Collect printer, driver, DEVMODE and runtime diagnostics into print_diagnostics.txt and open the report").clicked() {
                        self.run_print_diagnostics();
                        ui.close_menu();
                    }
                    if ui.button("🗂 Open Crash Log / App Data").on_hover_text("Open the crash log if present, otherwise the Oxide Studio Publisher app-data folder").clicked() {
                        self.open_crash_log_or_app_data();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("✖ Close (Ctrl+W)").clicked() {
                        self.request_close_tab(self.active_tab_idx);
                        ui.close_menu();
                    }
                    if ui.button("❌ Exit").clicked() {
                        if self.has_any_unsaved_changes() {
                            self.show_exit_confirmation_dialog = true;
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.close_menu();
                    }
                });

                ui.menu_button("Edit", |ui| {
                    if ui.button("↩ Undo (Ctrl+Z)").clicked() { self.undo(); ui.close_menu(); }
                    if ui.button("↪ Redo (Ctrl+Y)").clicked() { self.redo(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("✂ Cut (Ctrl+X)").clicked() { self.cut_selected(Some(ctx)); ui.close_menu(); }
                    if ui.button("📋 Copy (Ctrl+C)").clicked() { self.copy_selected(Some(ctx)); ui.close_menu(); }
                    if ui.button("📄 Paste (Ctrl+V)").clicked() { self.paste_with_os_text(); ui.close_menu(); }
                    if ui.button("⎘ Duplicate (Ctrl+D)").clicked() { self.duplicate_selected(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("🗑 Delete (Del)").clicked() { self.delete_selected(); ui.close_menu(); }
                });

                ui.menu_button("Insert", |ui| {
                    if ui.button("🔤 Text Box").clicked() {
                        self.insert_body_text();
                        ui.close_menu();
                    }
                    if ui.button("➕ Heading (32 pt)").clicked() {
                        self.insert_heading();
                        ui.close_menu();
                    }
                    if ui.button("田 Table Grid (3 × 3)").clicked() {
                        self.insert_table_direct(3, 3);
                        ui.close_menu();
                    }
                    ui.menu_button("Shapes ▾", |ui| {
                        if ui.button("▭ Rectangle").clicked() { self.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle"); ui.close_menu(); }
                        if ui.button("▢ Rounded Rectangle").clicked() { self.insert_shape_direct(ShapeKind::RoundedRect { corner_radius: 16.0 }, "Rounded Rectangle"); ui.close_menu(); }
                        if ui.button("⬭ Ellipse / Circle").clicked() { self.insert_shape_direct(ShapeKind::Ellipse, "Circle"); ui.close_menu(); }
                        if ui.button("△ Triangle").clicked() { self.insert_shape_direct(ShapeKind::Triangle, "Triangle"); ui.close_menu(); }
                        if ui.button("◇ Diamond").clicked() { self.insert_shape_direct(ShapeKind::Diamond, "Diamond"); ui.close_menu(); }
                        if ui.button("★ 5-Point Star").clicked() { self.insert_shape_direct(ShapeKind::Star5, "Star"); ui.close_menu(); }
                        if ui.button("⬡ Hexagon").clicked() { self.insert_shape_direct(ShapeKind::Hexagon, "Hexagon"); ui.close_menu(); }
                        if ui.button("🛑 Octagon").clicked() { self.insert_shape_direct(ShapeKind::Octagon, "Octagon"); ui.close_menu(); }
                        if ui.button("💬 Speech Bubble (Callout)").clicked() { self.insert_shape_direct(ShapeKind::Callout, "Speech Bubble"); ui.close_menu(); }
                        if ui.button("♥ Heart").clicked() { self.insert_shape_direct(ShapeKind::Heart, "Heart"); ui.close_menu(); }
                        if ui.button("☁ Cloud Shape").clicked() { self.insert_shape_direct(ShapeKind::Cloud, "Cloud"); ui.close_menu(); }
                        if ui.button("🎗 Ribbon Banner").clicked() { self.insert_shape_direct(ShapeKind::RibbonBanner, "Ribbon Banner"); ui.close_menu(); }
                        if ui.button("✦ 4-Point Star (Sparkle)").clicked() { self.insert_shape_direct(ShapeKind::Star4, "4-Point Star"); ui.close_menu(); }
                        if ui.button("✡ 6-Point Star (Seal)").clicked() { self.insert_shape_direct(ShapeKind::Star6, "6-Point Star"); ui.close_menu(); }
                        if ui.button("▱ Parallelogram").clicked() { self.insert_shape_direct(ShapeKind::Parallelogram, "Parallelogram"); ui.close_menu(); }
                        if ui.button("⏢ Trapezoid").clicked() { self.insert_shape_direct(ShapeKind::Trapezoid, "Trapezoid"); ui.close_menu(); }
                        if ui.button("➕ Cross / Plus").clicked() { self.insert_shape_direct(ShapeKind::Cross, "Cross"); ui.close_menu(); }
                        if ui.button("🛢 Cylinder").clicked() { self.insert_shape_direct(ShapeKind::Cylinder, "Cylinder"); ui.close_menu(); }
                        ui.separator();
                        if ui.button("╱ Straight Line").clicked() { self.insert_shape_direct(ShapeKind::Line, "Line"); ui.close_menu(); }
                        if ui.button("➔ Vector Arrow (Right)").clicked() { self.insert_shape_direct(ShapeKind::Arrow, "Arrow Right"); ui.close_menu(); }
                        if ui.button("⬅ Vector Arrow (Left)").clicked() { self.insert_shape_direct(ShapeKind::ArrowLeft, "Arrow Left"); ui.close_menu(); }
                        if ui.button("↔ Double-Headed Arrow").clicked() { self.insert_shape_direct(ShapeKind::DoubleArrow, "Double Arrow"); ui.close_menu(); }
                        if ui.button("⇹ Dimension Line").clicked() { self.insert_shape_direct(ShapeKind::DimensionLine, "Dimension Line"); ui.close_menu(); }
                        if ui.button("↳ Orthogonal Connector").clicked() { self.insert_shape_direct(ShapeKind::OrthogonalConnector, "Orthogonal Connector"); ui.close_menu(); }
                    });
                    ui.separator();
                    ui.menu_button("# Auto Page / Serial Numbers ▾", |ui| {
                        if ui.button("Top Left ({#page})").clicked() { self.insert_page_number_box(egui::Align2::LEFT_TOP); ui.close_menu(); }
                        if ui.button("Top Center ({#page})").clicked() { self.insert_page_number_box(egui::Align2::CENTER_TOP); ui.close_menu(); }
                        if ui.button("Top Right ({#page})").clicked() { self.insert_page_number_box(egui::Align2::RIGHT_TOP); ui.close_menu(); }
                        ui.separator();
                        if ui.button("Bottom Left ({#page})").clicked() { self.insert_page_number_box(egui::Align2::LEFT_BOTTOM); ui.close_menu(); }
                        if ui.button("Bottom Center ({#page})").clicked() { self.insert_page_number_box(egui::Align2::CENTER_BOTTOM); ui.close_menu(); }
                        if ui.button("Bottom Right ({#page})").clicked() { self.insert_page_number_box(egui::Align2::RIGHT_BOTTOM); ui.close_menu(); }
                        ui.separator();
                        if ui.button("🏷 Serial Number Decal ({#serial})").clicked() { self.insert_serial_decal_box(); ui.close_menu(); }
                    });
                    if ui.button("Format Page Numbers...").clicked() {
                        self.show_page_number_dialog = true;
                        ui.close_menu();
                    }
                    if !self.doc.csv_headers.is_empty() {
                        let headers = self.doc.csv_headers.clone();
                        ui.menu_button("📊 Insert CSV Field ▾", |ui| {
                            for hdr in &headers {
                                let token = format!("{{#{}}}", hdr);
                                if ui.button(format!("{}  ({})", hdr, token)).clicked() {
                                    let mut appended = false;
                                    if let Some(id) = self.selected_id {
                                        self.snapshot_for_undo();
                                        let page = if self.doc.editing_master_page { &mut self.doc.master_page } else { &mut self.doc.pages[self.doc.active_page_idx] };
                                        if let Some(elem) = page.elements.get_mut(&id) {
                                            if let ElementPayload::TextFrame { text, .. } = &mut elem.payload {
                                                text.push_str(&token);
                                                appended = true;
                                            }
                                        }
                                    }
                                    if !appended {
                                        self.snapshot_for_undo();
                                        let new_id = self.doc.next_element_id;
                                        self.doc.next_element_id += 1;
                                        let page_dim = self.doc.format.dimensions_pt();
                                        let elem = LayoutElement {
                                            id: new_id,
                                            name: format!("CSV: {}", hdr),
                                            x: (page_dim.x - 180.0_f32) * 0.5_f32,
                                            y: (page_dim.y - 32.0_f32) * 0.5_f32,
                                            width: 180.0_f32,
                                            height: 32.0_f32,
                                            rotation_deg: 0.0_f32,
                                            opacity: 1.0_f32,
                                            locked: false,
                                            visible: true,
                                            layer_id: self.doc.active_layer_id,
                                            payload: ElementPayload::TextFrame {
                                                text: token.clone(),
                                                style: TextStyle::default(),
                                                columns: 1,
                                                column_gutter_pt: 0.0_f32,
                                                padding_pt: [2.0_f32; 4],
                                                vertical_align: VerticalAlign::Center,
                                                is_overset: false,
                                            },
                                        };
                                        let page = if self.doc.editing_master_page { &mut self.doc.master_page } else { &mut self.doc.pages[self.doc.active_page_idx] };
                                        page.elements.insert(new_id, elem);
                                        self.select_single(Some(new_id));
                                    }
                                    self.notify(format!("Inserted CSV Token {}", token));
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                    ui.separator();
                    if ui.button("🖼 Picture Frame...").clicked() {
                        self.snapshot_for_undo();
                        let new_id = self.doc.next_element_id;
                        self.doc.next_element_id += 1;
                        let page_dim = self.doc.format.dimensions_pt();
                        let w = 240.0_f32;
                        let h = 160.0_f32;
                        let elem = LayoutElement {
                            id: new_id,
                            name: format!("Picture Frame #{}", new_id),
                            x: (page_dim.x - w) * 0.5_f32,
                            y: (page_dim.y - h) * 0.5_f32,
                            width: w,
                            height: h,
                            rotation_deg: 0.0_f32,
                            opacity: 1.0_f32,
                            locked: false,
                            visible: true,
                            layer_id: self.doc.active_layer_id,
                            payload: ElementPayload::PictureFrame {
                                asset_name: "image_frame.png".to_string(),
                                image_path: None,
                                effective_dpi: 300,
                                caption: "Image Asset".into(),
                                stroke: StrokeStyle { color: [175, 185, 200, 255], width: 1.5_f32, dashed: false, dotted: false, dash_pattern: DashPattern::Solid },
                                fill: FillStyle::Solid([245, 248, 252, 255]),
                                corner_radius: 0.0_f32,
                                shadow: ShadowEffect::default(),
                                crop: ImageCrop::default(),
                                color_mode: ImageColorMode::Original,
                                flip_h: false,
                                flip_v: false,
                                lock_aspect_ratio: true,
                            },
                        };
                        let page = if self.doc.editing_master_page { &mut self.doc.master_page } else { &mut self.doc.pages[self.doc.active_page_idx] };
                        page.elements.insert(new_id, elem);
                        self.select_single(Some(new_id));
                        self.notify("Inserted Picture Frame");
                        ui.close_menu();
                    }
                    if ui.button("💧 Image as Watermark...")
                        .on_hover_text("Insert an image centered in Washout watermark mode behind page content")
                        .clicked()
                    {
                        self.insert_image_watermark();
                        ui.close_menu();
                    }
                    if ui.button("📷 Image as Polaroid...")
                        .on_hover_text("Insert an image styled as a grouped Polaroid photo card with drop shadow & editable caption")
                        .clicked()
                    {
                        self.insert_image_polaroid();
                        ui.close_menu();
                    }
                });

                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut self.show_right_sidebar, "Studio Inspector (Right)");
                    ui.checkbox(&mut self.show_rulers, "Drafting Rulers");
                    ui.checkbox(&mut self.show_grid, "Alignment Grid");
                    ui.checkbox(&mut self.doc.guides.show_columns, "Layout Grid Guides (Columns & Rows)");
                    ui.checkbox(&mut self.doc.guides.show_bleed, "Bleed Boundary Guide");
                    ui.checkbox(&mut self.doc.guides.show_baseline_guides, "Typographic Baseline Grid");
                    ui.checkbox(&mut self.doc.guides.show_user_guides, "Ruler Guidelines (Ctrl+;)");
                    ui.checkbox(&mut self.doc.show_master_items, "Show Master Page Items");
                    ui.checkbox(&mut self.magnetic_snapping, "Magnetic Snapping");
                    ui.separator();
                    let is_master = self.doc.editing_master_page;
                    if ui.selectable_label(is_master, "Master Page Mode (Ctrl+M)").clicked() {
                        self.doc.editing_master_page = !is_master;
                        self.select_single(None);
                        self.editing_text_id = None;
                        self.editing_table_cell = None;
                        self.eyedropper_page_buffer = None;
                        self.clear_transient_modes();
                        self.notify(if !is_master { "Entered Master Page View" } else { "Returned to Normal View" });
                        ui.close_menu();
                    }
                    if ui.button("📖 Spread Preview...").on_hover_text("Preview the facing-page pair around the active page").clicked() {
                        self.open_spread_preview();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("⛶ Fit Page to Window (Ctrl+0)").clicked() {
                        self.first_frame_fit = true;
                        ui.close_menu();
                    }
                    if ui.button("1:1 (100% Zoom)").clicked() {
                        self.viewport.zoom = 1.0_f32;
                        self.notify("Zoom 100%");
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("🔍 UI Scale (DPI) ▾", |ui| {
                        for &(scl, lbl) in &[(1.0_f32, "100% (Compact)"), (1.15_f32, "115% (Comfortable)"), (1.25_f32, "125% (High-DPI)")] {
                            if ui.selectable_label((self.scale_factor - scl).abs() < 0.02, lbl).clicked() {
                                self.scale_factor = scl;
                                self.studio_settings.ui_scale = scl;
                                self.studio_settings.save();
                                ctx.set_pixels_per_point(scl);
                                self.notify(format!("UI Scale set to {:.0}%", scl * 100.0));
                                ui.close_menu();
                            }
                        }
                    });
                });

                ui.menu_button("Page", |ui| {
                    if ui.button("➕ Insert Pages...").on_hover_text("Add, duplicate, or position multiple pages").clicked() {
                        self.insert_page_target_idx = self.doc.active_page_idx;
                        self.insert_page_count = 1;
                        self.insert_page_mode_duplicate = false;
                        self.insert_page_position_mode = 0;
                        self.show_insert_page_dialog = true;
                        ui.close_menu();
                    }
                    if ui.button("➕ New Blank Page").on_hover_text("Add 1 blank page at end of publication").clicked() {
                        self.page_add_blank(None);
                        ui.close_menu();
                    }
                    if ui.button("⎘ Duplicate Current Page").clicked() {
                        self.page_duplicate(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui.button("✎ Rename Page...").on_hover_text("Rename the active page (also available from the Pages deck)").clicked() {
                        self.begin_page_rename(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui.button("▲ Move Current Page Up").clicked() {
                        self.page_move_up(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui.button("▼ Move Current Page Down").clicked() {
                        self.page_move_down(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui.button("🗑 Delete Current Page").clicked() {
                        self.page_delete(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("📐 Page Setup & Margins...").clicked() {
                        self.show_page_setup_dialog = true;
                        ui.close_menu();
                    }
                    if ui.button("🖨 Print Setup & Tiled Layout Options...").clicked() {
                        self.open_print_setup_dialog();
                        ui.close_menu();
                    }
                    if ui.button("📏 Layout Guides (Grid & Margin Guides)...").clicked() {
                        self.show_layout_guides_dialog = true;
                        ui.close_menu();
                    }
                    ui.menu_button("🎨 Color Scheme ▾", |ui| {
                        let schemes = [
                            ColorSchemeKind::Office,
                            ColorSchemeKind::Civic,
                            ColorSchemeKind::Apex,
                            ColorSchemeKind::Flow,
                            ColorSchemeKind::Foundry,
                            ColorSchemeKind::Trek,
                            ColorSchemeKind::Verve,
                            ColorSchemeKind::Aqua,
                        ];
                        for s in schemes {
                            if ui.selectable_label(self.doc.color_scheme == s, s.label()).clicked() {
                                self.snapshot_for_undo();
                                self.doc.apply_color_scheme(s);
                                self.notify(format!("Applied Color Scheme: {}", s.label()));
                                ui.close_menu();
                            }
                        }
                    });
                });

                ui.menu_button("Arrange", |ui| {
                    ui.label(egui::RichText::new("Object & Margin Alignment:").font(semibold_font(11.0_f32)).color(pal.text_muted));
                    ui.radio_value(&mut self.align_mode, AlignTargetMode::RelativeToMargins, "☑ Relative to Margin Guides");
                    ui.radio_value(&mut self.align_mode, AlignTargetMode::RelativeToObjects, "☑ Relative to Other Objects");
                    ui.separator();
                    if ui.button("⇤ Align Left").clicked() { self.align_selected_left(); ui.close_menu(); }
                    if ui.button("⇥⇤ Align Center Horizontal").clicked() { self.align_selected_h_center(); ui.close_menu(); }
                    if ui.button("⇥ Align Right").clicked() { self.align_selected_right(); ui.close_menu(); }
                    if ui.button("⤒ Align Top").clicked() { self.align_selected_top(); ui.close_menu(); }
                    if ui.button("↕ Align Middle Vertical").clicked() { self.align_selected_v_center(); ui.close_menu(); }
                    if ui.button("⤓ Align Bottom").clicked() { self.align_selected_bottom(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("⇹ Distribute Horizontally").clicked() { self.distribute_elements_horizontal(); ui.close_menu(); }
                    if ui.button("⇳ Distribute Vertically").clicked() { self.distribute_elements_vertical(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("⤒ Bring to Front (Home / Ctrl+Shift+])").clicked() { self.bring_to_front(); ui.close_menu(); }
                    if ui.button("⤓ Send to Back (End / Ctrl+Shift+[)").clicked() { self.send_to_back(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("⊞ Group Selected (Ctrl+G)").clicked() { self.group_selected(); ui.close_menu(); }
                    if ui.button("⊟ Ungroup Selected (Ctrl+Shift+G)").clicked() { self.ungroup_selected(); ui.close_menu(); }
                    ui.separator();
                    if ui.button("⇄ Flip Horizontal (Shift+H)").clicked() { self.flip_selected_horizontal(); ui.close_menu(); }
                    if ui.button("⇅ Flip Vertical (Shift+V)").clicked() { self.flip_selected_vertical(); ui.close_menu(); }
                    if ui.button("↶ Rotate 90° CCW").clicked() { self.rotate_selected_90_ccw(); ui.close_menu(); }
                    if ui.button("↷ Rotate 90° CW").clicked() { self.rotate_selected_90(true); ui.close_menu(); }
                    if ui.button("🔃 Invert 180°").clicked() { self.rotate_selected_180(); ui.close_menu(); }
                });

                ui.menu_button("Help", |ui| {
                    if ui.button("📖 Quick Start & User Guide (F1)").clicked() {
                        self.show_help_guide_dialog = true;
                        ui.close_menu();
                    }
                    if ui.button("ℹ About Oxide Studio Publisher...").clicked() {
                        // Show the active document's byline rather than a stale value from another tab.
                        self.author_name = self.doc.author.clone().unwrap_or_else(|| "Dan Borja".to_string());
                        self.show_about_dialog = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("🩺 Print Diagnostics...").on_hover_text("Save printer/driver/DEVMODE/runtime diagnostics to print_diagnostics.txt and open the report").clicked() {
                        self.run_print_diagnostics();
                        ui.close_menu();
                    }
                    if ui.button("🗂 Open Crash Log / App Data").on_hover_text("Open the crash log if present, otherwise the app-data folder").clicked() {
                        self.open_crash_log_or_app_data();
                        ui.close_menu();
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let dark = self.dark_mode;
                    if ui.selectable_label(dark, if dark { "🌙 Dark" } else { "☀️ Light" }).on_hover_text("Toggle Dark / Light Theme").clicked() {
                        self.dark_mode = !dark;
                        self.studio_settings.dark_mode = self.dark_mode;
                        self.studio_settings.save();
                        apply_studio_theme(ctx, self.dark_mode);
                        ctx.request_repaint();
                    }

                    ui.separator();
                    let sb_open = self.show_right_sidebar;
                    if ui.selectable_label(sb_open, "◨ Inspector").on_hover_text("Toggle Right Inspector Sidebar").clicked() {
                        self.show_right_sidebar = !sb_open;
                    }
                });
            });
        });

        // Recompute the palette after the menu bar so the rest of this frame (tabs, toolbar,
        // inspector, dialogs) uses the newly applied theme instead of the pre-toggle palette.
        let pal = self.palette();

        // --------------------------------------------------------------------
        // DOCUMENT TABS BAR (Multi-File Workspace)
        // --------------------------------------------------------------------
        let mut tab_to_select: Option<usize> = None;
        let mut tab_to_close: Option<usize> = None;
        let mut add_new_blank_tab = false;
        let tab_count = self.tabs.len();
        let active_dirty = self.has_unsaved_changes();

        egui::TopBottomPanel::top("document_tabs_bar")
            .exact_height(26.0_f32)
            .frame(
                egui::Frame::none()
                    .fill(pal.panel_bg)
                    .inner_margin(egui::Margin::symmetric(6.0_f32, 2.0_f32))
                    .stroke(egui::Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                if modal_open {
                    ui.set_enabled(false);
                }
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        for idx in 0..tab_count {
                            let is_active = idx == self.active_tab_idx;
                            let is_dirty = if is_active {
                                active_dirty
                            } else {
                                self.tabs[idx].is_dirty
                            };
                            let title = self.tab_display_title(idx);
                            let hover_path = if is_active {
                                self.current_project_path
                                    .clone()
                                    .unwrap_or_else(|| title.clone())
                            } else {
                                self.tabs[idx]
                                    .current_project_path
                                    .clone()
                                    .unwrap_or_else(|| title.clone())
                            };
                            let label_str = if is_dirty {
                                format!("● {}", title)
                            } else {
                                title
                            };

                            let tab_fill = if is_active {
                                pal.deck_bg
                            } else {
                                egui::Color32::TRANSPARENT
                            };
                            let tab_stroke = if is_active {
                                egui::Stroke::new(1.0_f32, pal.accent)
                            } else {
                                egui::Stroke::new(1.0_f32, pal.border)
                            };

                            egui::Frame::none()
                                .fill(tab_fill)
                                .stroke(tab_stroke)
                                .rounding(egui::Rounding::same(4.0_f32))
                                .inner_margin(egui::Margin::symmetric(6.0_f32, 1.0_f32))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let txt = egui::RichText::new(&label_str)
                                            .size(11.0_f32)
                                            .font(if is_active {
                                                semibold_font(11.0_f32)
                                            } else {
                                                egui::FontId::proportional(11.0_f32)
                                            })
                                            .color(if is_active {
                                                pal.accent
                                            } else {
                                                pal.text_main
                                            });
                                        let lbl_resp = ui
                                            .add(egui::Label::new(txt).sense(egui::Sense::click()))
                                            .on_hover_text(format!(
                                                "{}\n(Middle-click to close)",
                                                hover_path
                                            ));
                                        if lbl_resp.clicked() {
                                            tab_to_select = Some(idx);
                                        }
                                        if lbl_resp.middle_clicked() {
                                            tab_to_close = Some(idx);
                                        }
                                        let close_btn = egui::Button::new(
                                            egui::RichText::new("×")
                                                .size(11.0_f32)
                                                .color(pal.text_muted),
                                        )
                                        .frame(false)
                                        .min_size(egui::vec2(14.0_f32, 14.0_f32));
                                        if ui
                                            .add(close_btn)
                                            .on_hover_text("Close tab (Ctrl+W)")
                                            .clicked()
                                        {
                                            tab_to_close = Some(idx);
                                        }
                                    });
                                });
                        }

                        if ui
                            .button(egui::RichText::new("＋").size(11.5_f32))
                            .on_hover_text("New Blank Document Tab (Ctrl+N)")
                            .clicked()
                        {
                            add_new_blank_tab = true;
                        }
                    });
                });
            });

        // Tab actions are ignored while any dialog / prompt is open (the tabs bar is also disabled).
        if !modal_open {
            if let Some(idx) = tab_to_select {
                self.switch_to_tab(idx);
            } else if let Some(idx) = tab_to_close {
                self.request_close_tab(idx);
            } else if add_new_blank_tab {
                self.new_document_tab(PublisherDocument::default(), "Created New Blank Document");
            }
        }

        // --------------------------------------------------------------------
        // TIER 2: CONTEXTUAL PROPERTY & FORMATTING TOOLBAR
        // --------------------------------------------------------------------

        let mut triggered_action = None;
        let mut top_font_to_load: Option<String> = None;
        let mut topbar_add_page = false;
        let mut topbar_clear_editing_text = false;
        let mut topbar_undo: Option<InspectorEditUndo> = None;
        let track_topbar_edit = !modal_open && edit_input_this_frame;

        egui::TopBottomPanel::top("top_tier2_context_strip").show(ctx, |ui| {
            if modal_open {
                ui.set_enabled(false);
            }
            // Wrapping contextual strip: row 1 holds selection/geometry/alignment and row 2 holds
            // element-specific properties. Wrapping (instead of clipping in a fixed-height
            // horizontal scroll area) keeps the right-hand controls such as Recolor, Flip, Crop
            // and Trim fully visible at wide windows and 125% scale, and grows to more rows at
            // narrow widths instead of hiding controls off the right edge.
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.spacing_mut().button_padding = egui::vec2(5.0, 2.0);
            ui.horizontal_wrapped(|ui| {
                let topbar_master = self.doc.editing_master_page;
                // A grouped object is one logical unit; keep its members' relative layout. Any
                // selection containing group members stays primary-only (app enforces this too).
                let topbar_single_group = self.is_selection_single_group();
                let topbar_has_group = self.selected_id.map(|id| self.doc.element_groups.contains_key(&id)).unwrap_or(false)
                    || self.selected_ids.iter().any(|id| self.doc.element_groups.contains_key(id));
                let topbar_multi = track_topbar_edit
                    && inspector_propagates_to_selection(self.selected_ids.len(), topbar_single_group || topbar_has_group);
                let page = if topbar_master { &mut self.doc.master_page } else { &mut self.doc.pages[self.doc.active_page_idx] };
                let topbar_page_id = page.id;
                let u = self.doc.unit_system;

                if self.doc.editing_master_page {
                    ui.label(egui::RichText::new("👑 MASTER PAGE VIEW").font(semibold_font(11.5_f32)).color(egui::Color32::from_rgb(255, 140, 0)));
                    ui.separator();
                }

                if let Some(id) = self.selected_id {
                    let topbar_selected_before = if topbar_multi {
                        Some(multi_edit::capture_selected_before(page, &self.selected_ids, id))
                    } else {
                        None
                    };
                    if let Some(elem) = page.elements.get_mut(&id) {
                        // Snapshot lazily: only clone on frames that can actually edit, and only
                        // push an undo entry if the element really changed (see post-panel settle).
                        let elem_before = if track_topbar_edit { Some(elem.clone()) } else { None };
                        ui.label(egui::RichText::new(truncate_for_toolbar(&elem.name, 44)).font(semibold_font(11.5_f32)).color(pal.accent))
                            .on_hover_text(&elem.name);
                        let has_any_grp = self.doc.element_groups.contains_key(&id) || self.selected_ids.iter().any(|eid| self.doc.element_groups.contains_key(eid));
                        let all_one_grp = self.selected_ids.len() > 1 && self.doc.element_groups.get(&id).map(|&g| self.selected_ids.iter().all(|eid| self.doc.element_groups.get(eid) == Some(&g))).unwrap_or(false);
                        if self.selected_ids.len() > 1 || has_any_grp {
                            let grp_tag = if all_one_grp {
                                format!("[Grouped: {}]", self.selected_ids.len())
                            } else {
                                format!("[{} selected]", self.selected_ids.len().max(1))
                            };
                            ui.label(egui::RichText::new(grp_tag).size(10.5_f32).color(egui::Color32::from_rgb(16, 150, 90)));
                            if self.selected_ids.len() > 1 {
                                if topbar_single_group || topbar_has_group {
                                    ui.label(egui::RichText::new("· grouped: edits apply to primary only").size(10.0_f32).color(pal.text_muted))
                                        .on_hover_text("A single grouped object keeps its members' relative layout: topbar/Properties edits change the primary object only. Drag the group on canvas or use Arrange to transform the whole group.");
                                } else {
                                    ui.label(egui::RichText::new("· edits apply to all selected").size(10.0_f32).color(pal.text_muted))
                                        .on_hover_text("Topbar and Properties geometry, opacity and matching-payload style/fill edits are applied to every unlocked selected object. Mixed payload kinds receive geometry/opacity only; table cells/dimensions, text content and image paths are never copied.");
                                }
                            }
                            if self.selected_ids.len() > 1 && !all_one_grp && ui.button("⊞ Group").on_hover_text("Group selected objects (Ctrl+G)").clicked() {
                                triggered_action = Some(DtpAction::GroupSelected);
                            }
                            if has_any_grp && ui.button("⊟ Ungroup").on_hover_text("Ungroup objects (Ctrl+Shift+G)").clicked() {
                                triggered_action = Some(DtpAction::UngroupSelected);
                            }
                        }
                        ui.separator();

                        // Coordinates
                        let min_dim = u.from_points(10.0_f32);
                        let max_dim = u.from_points(14400.0_f32);
                        // Finite positional bounds: keeps typed "inf"/"NaN" text from entering the
                        // document (egui clamps NaN/inf to a finite range end when a range is set).
                        let max_pos = u.from_points(1_000_000.0_f32);
                        let dim_spd = match u {
                            UnitSystem::Inches => 0.05_f32,
                            UnitSystem::Millimeters => 1.0_f32,
                            UnitSystem::Points => 1.0_f32,
                        };
                        ui.label("X:");
                        let mut x_v = u.from_points(elem.x);
                        let x_r = ui.add(egui::DragValue::new(&mut x_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                        if x_r.changed() { elem.x = u.to_points(x_v); }
                        ui.label("Y:");
                        let mut y_v = u.from_points(elem.y);
                        let y_r = ui.add(egui::DragValue::new(&mut y_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                        if y_r.changed() { elem.y = u.to_points(y_v); }
                        ui.label("W:");
                        let mut w_v = u.from_points(elem.width);
                        let w_r = ui.add(egui::DragValue::new(&mut w_v).speed(dim_spd).clamp_range(min_dim..=max_dim));
                        let w_changed = w_r.changed();

                        // Aspect Ratio Lock Toggle Button directly between W and H
                        let mut is_aspect_locked = match &elem.payload {
                            ElementPayload::PictureFrame { lock_aspect_ratio, .. } => *lock_aspect_ratio,
                            _ => self.element_aspect_locked,
                        };
                        let lock_sym = if is_aspect_locked { "🔒 Lock" } else { "🔓 Free" };
                        let lock_hover = if is_aspect_locked { "Aspect Ratio Locked: Width & Height scale proportionally" } else { "Aspect Ratio Unlocked: Width & Height scale independently" };
                        if ui.selectable_label(is_aspect_locked, lock_sym).on_hover_text(lock_hover).clicked() {
                            is_aspect_locked = !is_aspect_locked;
                            if let ElementPayload::PictureFrame { lock_aspect_ratio, .. } = &mut elem.payload {
                                *lock_aspect_ratio = is_aspect_locked;
                            }
                            self.element_aspect_locked = is_aspect_locked;
                            self.status_notification = Some(((if is_aspect_locked { "Aspect Ratio Locked (Proportional)" } else { "Aspect Ratio Unlocked (Free)" }).to_string(), Instant::now()));
                        }

                        ui.label("H:");
                        let mut h_v = u.from_points(elem.height);
                        let h_r = ui.add(egui::DragValue::new(&mut h_v).speed(dim_spd).clamp_range(min_dim..=max_dim));
                        let h_changed = h_r.changed();

                        let aspect = (elem.width / elem.height.max(1.0)).max(0.001);
                        if w_changed {
                            let new_w = u.to_points(w_v).max(10.0);
                            elem.width = new_w;
                            if is_aspect_locked {
                                elem.height = (new_w / aspect).max(10.0);
                            }
                        }
                        if h_changed {
                            let new_h = u.to_points(h_v).max(10.0);
                            elem.height = new_h;
                            if is_aspect_locked {
                                elem.width = (new_h * aspect).max(10.0);
                            }
                        }
                        if w_changed || h_changed {
                            if let ElementPayload::Table { col_widths, row_heights, .. } = &mut elem.payload {
                                let sum_w: f32 = col_widths.iter().sum();
                                if sum_w > 0.0_f32 {
                                    let sw = elem.width / sum_w;
                                    for cw in col_widths.iter_mut() { *cw *= sw; }
                                }
                                let sum_h: f32 = row_heights.iter().sum();
                                if sum_h > 0.0_f32 {
                                    let sh = elem.height / sum_h;
                                    for rh in row_heights.iter_mut() { *rh *= sh; }
                                }
                            } else if let ElementPayload::PictureFrame { image_path: Some(ref p), ref crop, ref mut effective_dpi, .. } = elem.payload {
                                if let Ok((ow, oh)) = image::image_dimensions(p) {
                                    *effective_dpi = calculate_effective_dpi(ow as usize, oh as usize, elem.width, elem.height, crop);
                                }
                            }
                        }

                        ui.separator();

                        // Microsoft Publisher Alignment Controls (Toggle Margins vs Objects)
                        let is_margins = self.align_mode == AlignTargetMode::RelativeToMargins;
                        if ui.selectable_label(is_margins, if is_margins { "⚑ Margins" } else { "⛶ Objects" })
                            .on_hover_text("Toggle Alignment Mode: Relative to Margin Guides vs Relative to Objects")
                            .clicked() {
                            self.align_mode = if is_margins { AlignTargetMode::RelativeToObjects } else { AlignTargetMode::RelativeToMargins };
                        }

                        let icon_btn = |ui: &mut egui::Ui, icon: &str, tip: &str| -> bool {
                            ui.button(egui::RichText::new(icon).size(12.0_f32)).on_hover_text(tip).clicked()
                        };

                        if icon_btn(ui, "⇤", "Align Left") { triggered_action = Some(DtpAction::AlignLeft); }
                        if icon_btn(ui, "⇥⇤", "Align Center") { triggered_action = Some(DtpAction::AlignHCenter); }
                        if icon_btn(ui, "⇥", "Align Right") { triggered_action = Some(DtpAction::AlignRight); }
                        if icon_btn(ui, "⤒", "Align Top") { triggered_action = Some(DtpAction::AlignTop); }
                        if icon_btn(ui, "↕", "Align Middle") { triggered_action = Some(DtpAction::AlignVCenter); }
                        if icon_btn(ui, "⤓", "Align Bottom") { triggered_action = Some(DtpAction::AlignBottom); }
                        if icon_btn(ui, "↶", "Rotate 90° CCW") { triggered_action = Some(DtpAction::RotCcw); }
                        if icon_btn(ui, "↷", "Rotate 90° CW") { triggered_action = Some(DtpAction::RotCw); }
                        if icon_btn(ui, "🔃", "Invert 180°") { triggered_action = Some(DtpAction::Rot180); }

                        // Start the element-specific property row here. On narrow windows the
                        // wrapping layout can still break a row further; on typical widths this
                        // keeps picture/text/shape controls together on a second full-width row.
                        ui.end_row();

                        // Specific properties per element type
                        match &mut elem.payload {
                            ElementPayload::TextFrame { style, columns, vertical_align, .. } => {
                                egui::ComboBox::from_id_source("top_font_family_cb")
                                    .selected_text(&style.font_family)
                                    .width(115.0_f32)
                                    .show_ui(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label("🔍");
                                            ui.text_edit_singleline(&mut self.font_search_query);
                                        });
                                        ui.separator();
                                        let mut selected_new_font = None;
                                        egui::ScrollArea::vertical().max_height(240.0_f32).show(ui, |ui| {
                                            let q = self.font_search_query.to_lowercase();
                                            for f_name in &self.system_font_list {
                                                if (q.is_empty() || f_name.to_lowercase().contains(&q))
                                                    && ui.selectable_value(&mut style.font_family, f_name.clone(), f_name).clicked() {
                                                        selected_new_font = Some(f_name.clone());
                                                    }
                                            }
                                        });
                                        if let Some(fam) = selected_new_font {
                                            top_font_to_load = Some(fam);
                                        }
                                    });

                                ui.label("Size:");
                                ui.add(egui::DragValue::new(&mut style.font_size).speed(0.5_f32).clamp_range(6.0..=144.0).suffix(" pt"));
                                let is_shrink = style.auto_shrink_to_fit;
                                if ui.selectable_label(is_shrink, "⚡ Fit").on_hover_text("⚡ Auto-Shrink to Fit: Automatically scale down font size when text overflows frame boundaries").clicked() {
                                    style.auto_shrink_to_fit = !is_shrink;
                                    ui.ctx().request_repaint();
                                }
                                let b = style.bold;
                                if ui.selectable_label(b, egui::RichText::new("B").strong()).on_hover_text("Bold").clicked() { style.bold = !b; ui.ctx().request_repaint(); }
                                let it = style.italic;
                                if ui.selectable_label(it, egui::RichText::new("I").italics()).on_hover_text("Italic").clicked() { style.italic = !it; ui.ctx().request_repaint(); }
                                let u_line = style.underline;
                                if ui.selectable_label(u_line, egui::RichText::new("U").underline()).on_hover_text("Underline").clicked() { style.underline = !u_line; ui.ctx().request_repaint(); }
                                let s_line = style.strikethrough;
                                if ui.selectable_label(s_line, egui::RichText::new("S").strikethrough()).on_hover_text("Strikethrough").clicked() { style.strikethrough = !s_line; ui.ctx().request_repaint(); }

                                ui.separator();
                                ui.label("Color:");
                                let mut tc = egui::Color32::from_rgba_premultiplied(style.color[0], style.color[1], style.color[2], style.color[3]);
                                let tc_r = egui::color_picker::color_edit_button_srgba(ui, &mut tc, egui::color_picker::Alpha::Opaque);
                                if tc_r.changed() {
                                    style.color = [tc.r(), tc.g(), tc.b(), tc.a()];
                                }

                                ui.separator();
                                ui.label("Outline:");
                                let ow_r = ui.add(egui::DragValue::new(&mut style.outline_width).speed(0.25_f32).clamp_range(0.0..=12.0).suffix(" pt")).on_hover_text("Text Outline width (Set to 0 to disable)");
                                if ow_r.changed() {
                                    ui.ctx().request_repaint();
                                }
                                let mut oc = egui::Color32::from_rgba_premultiplied(style.outline_color[0], style.outline_color[1], style.outline_color[2], style.outline_color[3]);
                                let oc_r = egui::color_picker::color_edit_button_srgba(ui, &mut oc, egui::color_picker::Alpha::Opaque).on_hover_text("Text Outline Color (Right-click swatch in bottom palette to set)");
                                if oc_r.changed() {
                                    style.outline_color = [oc.r(), oc.g(), oc.b(), oc.a()];
                                    if style.outline_width == 0.0_f32 {
                                        style.outline_width = 1.5_f32;
                                    }
                                    ui.ctx().request_repaint();
                                }

                                ui.separator();
                                ui.label("Align:");
                                if ui.selectable_label(style.align == HorizontalAlign::Left, "⇤").on_hover_text("Align Text Left").clicked() { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Left)); }
                                if ui.selectable_label(style.align == HorizontalAlign::Center, "⇥⇤").on_hover_text("Align Text Center").clicked() { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Center)); }
                                if ui.selectable_label(style.align == HorizontalAlign::Right, "⇥").on_hover_text("Align Text Right").clicked() { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Right)); }
                                if ui.selectable_label(style.align == HorizontalAlign::Justified, "⇹").on_hover_text("Justify Text").clicked() { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Justified)); }

                                ui.separator();
                                ui.label("V-Align:");
                                if ui.selectable_label(*vertical_align == VerticalAlign::Top, "⤒").on_hover_text("Align to Top of Frame").clicked() { triggered_action = Some(DtpAction::SetTextVAlign(VerticalAlign::Top)); }
                                if ui.selectable_label(*vertical_align == VerticalAlign::Center, "↕").on_hover_text("Align to Middle of Frame").clicked() { triggered_action = Some(DtpAction::SetTextVAlign(VerticalAlign::Center)); }
                                if ui.selectable_label(*vertical_align == VerticalAlign::Bottom, "⤓").on_hover_text("Align to Bottom of Frame").clicked() { triggered_action = Some(DtpAction::SetTextVAlign(VerticalAlign::Bottom)); }

                                ui.separator();
                                ui.label("Cols:");
                                let mut cur_cols = *columns;
                                if ui.add(egui::DragValue::new(&mut cur_cols).clamp_range(1..=6)).changed() {
                                    *columns = cur_cols;
                                    topbar_clear_editing_text = true;
                                    ui.ctx().request_repaint();
                                }
                            }
                            ElementPayload::Shape { ref mut kind, fill, stroke, .. } => {
                                match kind {
                                    ShapeKind::RoundedRect { ref mut corner_radius } | ShapeKind::Rectangle { ref mut corner_radius } => {
                                        ui.label("Radius:");
                                        ui.add(egui::DragValue::new(corner_radius).speed(0.5_f32).clamp_range(0.0..=100.0).suffix(" pt"));
                                        ui.separator();
                                    }
                                    _ => {}
                                }
                                ui.label("Fill:");
                                let mut topbar_new_fill = None;
                                match fill {
                                    FillStyle::Solid(fc) => {
                                        let mut c = egui::Color32::from_rgba_premultiplied(fc[0], fc[1], fc[2], fc[3]);
                                        if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
                                            *fc = [c.r(), c.g(), c.b(), c.a()];
                                        }
                                        if ui.button("Linear ▨").on_hover_text("Switch to Linear Gradient Fill").clicked() {
                                            topbar_new_fill = Some(FillStyle::LinearGradient {
                                                start_color: *fc,
                                                end_color: [255, 255, 255, 255],
                                                angle_deg: 90.0_f32,
                                            });
                                        }
                                        if ui.button("🚫 None").clicked() { topbar_new_fill = Some(FillStyle::None); }
                                    }
                                    FillStyle::None => {
                                        if ui.button("➕ Add Fill").clicked() { topbar_new_fill = Some(FillStyle::Solid([230, 240, 255, 255])); }
                                    }
                                    FillStyle::LinearGradient { start_color, end_color, angle_deg } => {
                                        let mut c1 = egui::Color32::from_rgba_premultiplied(start_color[0], start_color[1], start_color[2], start_color[3]);
                                        if egui::color_picker::color_edit_button_srgba(ui, &mut c1, egui::color_picker::Alpha::Opaque).on_hover_text("Gradient Start Color").changed() {
                                            *start_color = [c1.r(), c1.g(), c1.b(), c1.a()];
                                        }
                                        let mut c2 = egui::Color32::from_rgba_premultiplied(end_color[0], end_color[1], end_color[2], end_color[3]);
                                        if egui::color_picker::color_edit_button_srgba(ui, &mut c2, egui::color_picker::Alpha::Opaque).on_hover_text("Gradient End Color").changed() {
                                            *end_color = [c2.r(), c2.g(), c2.b(), c2.a()];
                                        }
                                        ui.add(egui::DragValue::new(angle_deg).speed(1.0).clamp_range(0.0..=360.0).suffix("°"));
                                        if ui.button("Solid ■").on_hover_text("Switch to Solid Color Fill").clicked() {
                                            topbar_new_fill = Some(FillStyle::Solid(*start_color));
                                        }
                                        if ui.button("🚫 None").clicked() { topbar_new_fill = Some(FillStyle::None); }
                                    }
                                }
                                if let Some(nf) = topbar_new_fill { *fill = nf; }

                                ui.separator();
                                ui.label("Border:");
                                let mut s_c = egui::Color32::from_rgba_premultiplied(stroke.color[0], stroke.color[1], stroke.color[2], stroke.color[3]);
                                let sc_r = egui::color_picker::color_edit_button_srgba(ui, &mut s_c, egui::color_picker::Alpha::Opaque);
                                if sc_r.changed() {
                                    stroke.color = [s_c.r(), s_c.g(), s_c.b(), s_c.a()];
                                }
                                ui.add(egui::DragValue::new(&mut stroke.width).speed(0.25_f32).clamp_range(0.0..=24.0).suffix(" pt"));
                                draw_dash_pattern_picker(ui, "top_shape_dash", stroke);
                            }
                            ElementPayload::PictureFrame {
                                crop,
                                color_mode,
                                flip_h,
                                flip_v,
                                stroke,
                                corner_radius,
                                lock_aspect_ratio,
                                ..
                            } => {
                                ui.separator();
                                if ui.button("📂 Choose Image...").on_hover_text("Select photo or image file to insert into this frame").clicked() {
                                    triggered_action = Some(DtpAction::ChooseImage);
                                }
                                ui.menu_button("✨ Remove BG ▾", |ui| {
                                    ui.label(egui::RichText::new("AI Portrait Matte (u2netp.onnx)").font(semibold_font(11.0_f32)));
                                    ui.separator();
                                    if ui.button("✨ Transparent (PNG)").clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::Transparent)); ui.close_menu(); }
                                    if ui.button("⬜ Pure White (ID)").clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::White)); ui.close_menu(); }
                                    if ui.button("🟦 Studio Blue (ID)").clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::Blue)); ui.close_menu(); }
                                    if ui.button("🟥 ID Red").clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::Red)); ui.close_menu(); }
                                });
                                if ui.button("📐 Sheet Impose...").on_hover_text("Tile selected photo onto a print sheet with backdrop & unit controls").clicked() {
                                    self.show_sheet_imposition_dialog = true;
                                }
                                let is_locked = *lock_aspect_ratio;
                                if ui.selectable_label(is_locked, if is_locked { "🔒 Lock Aspect" } else { "🔓 Free Aspect" })
                                    .on_hover_text("When locked, resizing preserves image aspect ratio without stretching")
                                    .clicked() {
                                    *lock_aspect_ratio = !is_locked;
                                }
                                if ui.button("⚲ Ratio").on_hover_text("Reset frame height to preserve the image's original aspect ratio").clicked() {
                                    triggered_action = Some(DtpAction::ResetAspect);
                                }
                                if ui.button("1:1 Size").on_hover_text("Restore image to natural 100% pixel size").clicked() {
                                    triggered_action = Some(DtpAction::ResetOriginalSize);
                                }
                                ui.separator();
                                ui.label("Recolor:");
                                egui::ComboBox::from_id_source("top_img_mode_cb")
                                    .selected_text(color_mode.label())
                                    .width(85.0_f32)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(color_mode, ImageColorMode::Original, "Original");
                                        ui.selectable_value(color_mode, ImageColorMode::Grayscale, "Grayscale");
                                        ui.selectable_value(color_mode, ImageColorMode::BlackAndWhite, "B & W");
                                        ui.selectable_value(color_mode, ImageColorMode::WashoutWatermark, "Washout (Watermark)");
                                    });

                                ui.separator();
                                if ui.selectable_label(*flip_h, "⇄ Flip H").on_hover_text("Flip Image Horizontally (H)").clicked() { *flip_h = !*flip_h; }
                                if ui.selectable_label(*flip_v, "⇅ Flip V").on_hover_text("Flip Image Vertically (V)").clicked() { *flip_v = !*flip_v; }

                                ui.separator();
                                if ui.selectable_label(self.is_crop_mode, if self.is_crop_mode { "✂ Done Cropping" } else { "✂ Crop" })
                                    .on_hover_text("Toggle interactive crop mode on canvas")
                                    .clicked() {
                                    triggered_action = Some(DtpAction::ToggleCropMode);
                                }
                                // Trim sliders use the same "pin the full image" fit as canvas crop
                                // brackets: crop changes also adjust the frame aperture rect.
                                let trim_pin_rect = egui::Rect::from_min_size(
                                    egui::pos2(elem.x, elem.y),
                                    egui::vec2(elem.width, elem.height),
                                );
                                let trim_pin_rotation = elem.rotation_deg;
                                let trim_pin_crop = *crop;
                                let trim_pin_flip_h = *flip_h;
                                let trim_pin_flip_v = *flip_v;
                                let mut trim_pin_new_crop: Option<ImageCrop> = None;
                                ui.menu_button("✂ Trim ▾", |ui| {
                                    ui.label(egui::RichText::new("Frame Crop Margin Trimming:").font(semibold_font(11.0_f32)));
                                    let max_l = (95.0_f32 - crop.right * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                    let mut cl = (crop.left * 100.0_f32).min(max_l);
                                    if ui.add(egui::Slider::new(&mut cl, 0.0_f32..=max_l).text("Left").suffix("%")).changed() { crop.left = cl / 100.0_f32; }
                                    let max_r = (95.0_f32 - crop.left * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                    let mut cr = (crop.right * 100.0_f32).min(max_r);
                                    if ui.add(egui::Slider::new(&mut cr, 0.0_f32..=max_r).text("Right").suffix("%")).changed() { crop.right = cr / 100.0_f32; }
                                    let max_t = (95.0_f32 - crop.bottom * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                    let mut ct = (crop.top * 100.0_f32).min(max_t);
                                    if ui.add(egui::Slider::new(&mut ct, 0.0_f32..=max_t).text("Top").suffix("%")).changed() { crop.top = ct / 100.0_f32; }
                                    let max_b = (95.0_f32 - crop.top * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                    let mut cb = (crop.bottom * 100.0_f32).min(max_b);
                                    if ui.add(egui::Slider::new(&mut cb, 0.0_f32..=max_b).text("Bottom").suffix("%")).changed() { crop.bottom = cb / 100.0_f32; }
                                    if *crop != trim_pin_crop {
                                        trim_pin_new_crop = Some(*crop);
                                    }
                                    if ui.button("↺ Reset All Cropping").clicked() { triggered_action = Some(DtpAction::ResetCrop); }
                                });
                                if let Some(new_crop) = trim_pin_new_crop {
                                    let (new_rect, crop_adj) = pin_full_image_for_new_crop(
                                        trim_pin_rect,
                                        trim_pin_rotation,
                                        trim_pin_flip_h,
                                        trim_pin_flip_v,
                                        &trim_pin_crop,
                                        &new_crop,
                                    );
                                    elem.x = new_rect.min.x;
                                    elem.y = new_rect.min.y;
                                    elem.width = new_rect.width();
                                    elem.height = new_rect.height();
                                    *crop = crop_adj;
                                }

                                ui.separator();
                                ui.label("Border:");
                                let mut s_c = egui::Color32::from_rgba_premultiplied(stroke.color[0], stroke.color[1], stroke.color[2], stroke.color[3]);
                                if egui::color_picker::color_edit_button_srgba(ui, &mut s_c, egui::color_picker::Alpha::Opaque).changed() {
                                    stroke.color = [s_c.r(), s_c.g(), s_c.b(), s_c.a()];
                                }
                                ui.add(egui::DragValue::new(&mut stroke.width).speed(0.25_f32).clamp_range(0.0..=24.0).suffix(" pt"));
                                draw_dash_pattern_picker(ui, "top_pic_dash", stroke);
                                ui.label("Radius:");
                                ui.add(egui::DragValue::new(corner_radius).speed(0.5_f32).clamp_range(0.0..=48.0));
                            }
                            ElementPayload::Table { rows, cols, cells, col_widths, row_heights, border_color, border_width, header_fill, alt_row_fill, .. } => {
                                while cells.len() < *rows { cells.push(vec![String::new(); *cols]); }
                                while cells.len() > *rows { cells.pop(); }
                                for row in cells.iter_mut() {
                                    while row.len() < *cols { row.push(String::new()); }
                                    while row.len() > *cols { row.pop(); }
                                }
                                if col_widths.len() != *cols { *col_widths = vec![elem.width / (*cols as f32).max(1.0); *cols]; }
                                if row_heights.len() != *rows { *row_heights = vec![elem.height / (*rows as f32).max(1.0); *rows]; }

                                ui.separator();
                                ui.label("Rows:");
                                if ui.button("➕").on_hover_text("Add Row Below").clicked() {
                                    triggered_action = Some(DtpAction::AddTableRow);
                                }
                                ui.label(format!("{}", rows));
                                if ui.button("➖").on_hover_text("Delete Last Row").clicked() && *rows > 1 {
                                    triggered_action = Some(DtpAction::DelTableRow);
                                }

                                ui.separator();
                                ui.label("Cols:");
                                if ui.button("➕").on_hover_text("Add Column to Right").clicked() {
                                    triggered_action = Some(DtpAction::AddTableCol);
                                }
                                ui.label(format!("{}", cols));
                                if ui.button("➖").on_hover_text("Delete Last Column").clicked() && *cols > 1 {
                                    triggered_action = Some(DtpAction::DelTableCol);
                                }

                                ui.separator();
                                ui.label("Border:");
                                let mut b_c = egui::Color32::from_rgba_premultiplied(border_color[0], border_color[1], border_color[2], border_color[3]);
                                if egui::color_picker::color_edit_button_srgba(ui, &mut b_c, egui::color_picker::Alpha::Opaque).changed() {
                                    *border_color = [b_c.r(), b_c.g(), b_c.b(), b_c.a()];
                                }
                                ui.add(egui::DragValue::new(border_width).speed(0.25_f32).clamp_range(0.0..=12.0).suffix(" pt"));

                                ui.separator();
                                let has_hf = header_fill.is_some();
                                if ui.selectable_label(has_hf, "Header").on_hover_text("Toggle Header Row Fill").clicked() {
                                    *header_fill = if has_hf { None } else { Some([225, 235, 250, 255]) };
                                }
                                if let Some(hf) = header_fill {
                                    let mut h_c = egui::Color32::from_rgba_premultiplied(hf[0], hf[1], hf[2], hf[3]);
                                    if egui::color_picker::color_edit_button_srgba(ui, &mut h_c, egui::color_picker::Alpha::Opaque).changed() {
                                        *hf = [h_c.r(), h_c.g(), h_c.b(), h_c.a()];
                                    }
                                }

                                let has_af = alt_row_fill.is_some();
                                if ui.selectable_label(has_af, "Zebra").on_hover_text("Toggle Alternate Row Fill").clicked() {
                                    *alt_row_fill = if has_af { None } else { Some([248, 250, 254, 255]) };
                                }
                                if let Some(af) = alt_row_fill {
                                    let mut a_c = egui::Color32::from_rgba_premultiplied(af[0], af[1], af[2], af[3]);
                                    if egui::color_picker::color_edit_button_srgba(ui, &mut a_c, egui::color_picker::Alpha::Opaque).changed() {
                                        *af = [a_c.r(), a_c.g(), a_c.b(), a_c.a()];
                                    }
                                }
                            }
                        }

                        // Keep the Opacity label and its sized slider together: if there is not
                        // enough room left on this row, start a new row before the control.
                        // (`available_rect_before_wrap` is the remaining row width in a wrapping
                        // layout; `available_width` can report the full panel width.)
                        if ui.available_rect_before_wrap().width() < 235.0_f32 {
                            ui.end_row();
                        }
                        ui.separator();
                        ui.label("Opacity:");
                        let mut op_pct = (elem.opacity * 100.0_f32).round();
                        // A sized slider lets the wrapping layout move the whole control to the
                        // next row when it does not fit; a raw Slider lays out internally and can
                        // extend past the right edge at narrow widths.
                        let op_r = ui.add_sized(
                            [140.0_f32, ui.spacing().interact_size.y],
                            egui::Slider::new(&mut op_pct, 0.0..=100.0).suffix("%").show_value(true),
                        );
                        if op_r.changed() {
                            elem.opacity = (op_pct / 100.0_f32).clamp(0.0_f32, 1.0_f32);
                        }

                        ui.separator();
                        if ui.button("⤒ Front").clicked() { triggered_action = Some(DtpAction::BringToFront); }
                        if ui.button("⤓ Back").clicked() { triggered_action = Some(DtpAction::SendToBack); }
                        let is_locked = elem.locked;
                        if ui.selectable_label(is_locked, if is_locked { "🔒 Locked" } else { "🔓 Lock" })
                            .on_hover_text("Lock/Unlock this object (Locked objects cannot be accidentally selected or dragged on canvas)")
                            .clicked() {
                            triggered_action = Some(DtpAction::ToggleLock);
                        }
                        if ui.button("⎘ Duplicate").clicked() { triggered_action = Some(DtpAction::Duplicate); }
                        if ui.button("🗑 Delete").clicked() { triggered_action = Some(DtpAction::Delete); }
                        if let Some(before) = elem_before {
                            topbar_undo = Some(InspectorEditUndo {
                                primary_id: id,
                                editing_master: topbar_master,
                                page_id: topbar_page_id,
                                before,
                                after: elem.clone(),
                                selected_before: topbar_selected_before,
                            });
                        }
                    }
                } else {
                    ui.label(egui::RichText::new(truncate_for_toolbar(&self.doc.title, 56)).size(11.0_f32).font(semibold_font(11.0_f32)))
                        .on_hover_text(&self.doc.title);
                    ui.separator();
                    ui.label(egui::RichText::new(self.doc.format.label()).size(11.0_f32).color(pal.text_muted));
                    ui.separator();
                    ui.label(egui::RichText::new(format!("Bleed: {:.3} in", self.doc.margins.bleed / POINTS_PER_INCH)).size(11.0_f32).color(pal.text_muted));
                    ui.separator();
                    if ui.button("📐 Page Setup").clicked() { self.show_page_setup_dialog = true; }
                    if ui.button("➕ Add Page").clicked() {
                        topbar_add_page = true;
                    }
                    if ui.button("⛶ Fit Page (Ctrl+0)").clicked() { self.first_frame_fit = true; }
                }
            });
        });

        // Settle inspector edits: compare pre/post so exactly one pre-edit snapshot is pushed per
        // typing / dragging session (and none for no-op focus/click events). Independent
        // multi-selections propagate the primary edit to every selected element first.
        if let Some(edit) = topbar_undo {
            let propagate = edit.selected_before.is_some();
            self.settle_inspector_edit(ctx, edit, propagate);
        }
        if topbar_clear_editing_text {
            self.editing_text_id = None;
        }
        if topbar_add_page {
            self.page_add_blank(None);
        }

        if let Some(fam) = top_font_to_load {
            self.ensure_font_loaded(ctx, &fam);
            self.notify(format!("Applied Font: {}", fam));
            ctx.request_repaint();
        }

        match triggered_action {
            Some(DtpAction::ToggleLock) => self.toggle_lock_selected(),
            Some(DtpAction::SetTextAlign(a)) => self.set_selected_text_align(a),
            Some(DtpAction::SetTextVAlign(va)) => self.set_selected_text_valign(va),
            Some(DtpAction::SetTextColumns(c)) => self.set_selected_text_columns(c),
            Some(DtpAction::AlignLeft) => self.align_selected_left(),
            Some(DtpAction::AlignHCenter) => self.align_selected_h_center(),
            Some(DtpAction::AlignRight) => self.align_selected_right(),
            Some(DtpAction::AlignTop) => self.align_selected_top(),
            Some(DtpAction::AlignVCenter) => self.align_selected_v_center(),
            Some(DtpAction::AlignBottom) => self.align_selected_bottom(),
            Some(DtpAction::RotCcw) => self.rotate_selected_90_ccw(),
            Some(DtpAction::RotCw) => self.rotate_selected_90(true),
            Some(DtpAction::Rot180) => self.rotate_selected_180(),
            Some(DtpAction::BringToFront) => self.bring_to_front(),
            Some(DtpAction::SendToBack) => self.send_to_back(),
            Some(DtpAction::GroupSelected) => self.group_selected(),
            Some(DtpAction::UngroupSelected) => self.ungroup_selected(),
            Some(DtpAction::Duplicate) => self.duplicate_selected(),
            Some(DtpAction::Delete) => self.delete_selected(),
            Some(DtpAction::Copy) => self.copy_selected(Some(ctx)),
            Some(DtpAction::Cut) => self.cut_selected(Some(ctx)),
            Some(DtpAction::Paste) => self.paste_with_os_text(),
            Some(DtpAction::FlipH) => self.flip_selected_horizontal(),
            Some(DtpAction::FlipV) => self.flip_selected_vertical(),
            Some(DtpAction::ToggleLockAspect) => self.toggle_selected_lock_aspect(),
            Some(DtpAction::ResetAspect) => self.reset_image_aspect_ratio(),
            Some(DtpAction::ResetOriginalSize) => self.reset_image_to_original_size(),
            Some(DtpAction::ChooseImage) => self.choose_image_for_selected(),
            Some(DtpAction::ResetCrop) => self.reset_selected_crop(),
            Some(DtpAction::RemoveBg(bg)) => self.remove_bg_for_selected(bg),
            Some(DtpAction::AddTableRow) => self.table_add_row(),
            Some(DtpAction::DelTableRow) => self.table_remove_row(),
            Some(DtpAction::AddTableCol) => self.table_add_col(),
            Some(DtpAction::DelTableCol) => self.table_remove_col(),
            Some(DtpAction::ToggleCropMode) => self.toggle_crop_mode(),
            None => {}
        }

        // --------------------------------------------------------------------
        // LEFT SLIM CREATION TOOL RAIL (Single 44px vertical strip)
        // --------------------------------------------------------------------
        let mut rail_tool_selected: Option<ToolKind> = None;
        let mut dbl_insert_tool: Option<ToolKind> = None;
        egui::SidePanel::left("primary_dtp_tool_rail")
            .exact_width(44.0_f32)
            .resizable(false)
            .show(ctx, |ui| {
                if modal_open {
                    ui.set_enabled(false);
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(4.0_f32);
                        let tool_btn = |ui: &mut egui::Ui, tool: ToolKind, icon: &str, tip: &str, cur: &mut ToolKind, act: &mut Option<ToolKind>, dbl: &mut Option<ToolKind>| {
                            let is_active = *cur == tool;
                            let btn = egui::Button::new(egui::RichText::new(icon).size(14.0_f32).font(semibold_font(14.0_f32)))
                                .min_size(egui::vec2(34.0_f32, 28.0_f32))
                                .rounding(egui::Rounding::same(5.0_f32))
                                .fill(if is_active { pal.accent } else { egui::Color32::TRANSPARENT });
                            let resp = ui.add(btn).on_hover_text(format!("{}\n• Click: Select tool to draw/place on canvas\n• Double-click: Instantly insert at page center", tip));
                            if resp.clicked() {
                                *cur = tool;
                                *act = Some(tool);
                            }
                            if resp.double_clicked() {
                                *dbl = Some(tool);
                            }
                            ui.add_space(2.0_f32);
                        };

                        // 1. Navigation & Inspection Tools
                        tool_btn(ui, ToolKind::Pointer, "↖", "Pointer / Select Tool (V)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Hand, "✋", "Hand / Pan Tool (H)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Eyedropper, "💧", "Eyedropper / Color Picker (I)\nClick any element or image to pick color\n• Left-Click: Set Fill\n• Right-Click / Shift: Set Outline", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);

                        ui.add_space(3.0_f32);
                        ui.separator();
                        ui.add_space(3.0_f32);

                        // 2. Core Layout Content Frames
                        tool_btn(ui, ToolKind::TextFrame, "T", "Text Frame (T)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::PictureFrame, "🖼", "Picture Frame (P)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Table, "田", "Table Grid (G)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);

                        ui.add_space(3.0_f32);
                        ui.separator();
                        ui.add_space(3.0_f32);

                        // 3. Vector Geometry Shapes
                        tool_btn(ui, ToolKind::Rectangle, "▭", "Rectangle (R)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::RoundedRect, "▢", "Rounded Rectangle", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Ellipse, "⬭", "Ellipse / Circle (O)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Triangle, "△", "Triangle", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Diamond, "◇", "Diamond", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Star, "★", "5-Point Star", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Hexagon, "⬡", "Hexagon", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Octagon, "🛑", "Octagon (Stop Sign)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Callout, "💬", "Speech Bubble (Callout)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Heart, "♥", "Heart Shape", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Cloud, "☁", "Cloud / Thought Shape", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);

                        ui.add_space(3.0_f32);
                        ui.separator();
                        ui.add_space(3.0_f32);

                        // 4. Connectors & Drafting Lines
                        tool_btn(ui, ToolKind::Line, "╱", "Line (L)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Arrow, "➔", "Vector Arrow", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::DimensionLine, "⇹", "Dimension Line", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        ui.add_space(4.0_f32);
                    });
                });
            });

        if let Some(tool) = dbl_insert_tool {
            match tool {
                ToolKind::Rectangle => self
                    .insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle"),
                ToolKind::RoundedRect => self.insert_shape_direct(
                    ShapeKind::RoundedRect {
                        corner_radius: 16.0,
                    },
                    "Rounded Rectangle",
                ),
                ToolKind::Ellipse => self.insert_shape_direct(ShapeKind::Ellipse, "Circle"),
                ToolKind::Triangle => self.insert_shape_direct(ShapeKind::Triangle, "Triangle"),
                ToolKind::Diamond => self.insert_shape_direct(ShapeKind::Diamond, "Diamond"),
                ToolKind::Star => self.insert_shape_direct(ShapeKind::Star5, "Star"),
                ToolKind::Hexagon => self.insert_shape_direct(ShapeKind::Hexagon, "Hexagon"),
                ToolKind::Octagon => self.insert_shape_direct(ShapeKind::Octagon, "Octagon"),
                ToolKind::Callout => self.insert_shape_direct(ShapeKind::Callout, "Speech Bubble"),
                ToolKind::Heart => self.insert_shape_direct(ShapeKind::Heart, "Heart"),
                ToolKind::Cloud => self.insert_shape_direct(ShapeKind::Cloud, "Cloud"),
                ToolKind::Line => self.insert_shape_direct(ShapeKind::Line, "Line"),
                ToolKind::Arrow => self.insert_shape_direct(ShapeKind::Arrow, "Arrow Right"),
                ToolKind::DimensionLine => {
                    self.insert_shape_direct(ShapeKind::DimensionLine, "Dimension Line")
                }
                ToolKind::TextFrame => self.insert_body_text(),
                ToolKind::Table => self.insert_table_direct(3, 3),
                ToolKind::PictureFrame => {
                    if let Some(path) = open_image_file_dialog() {
                        self.handle_dropped_image(&path);
                    } else {
                        self.snapshot_for_undo();
                        let new_id = self.doc.next_element_id;
                        self.doc.next_element_id += 1;
                        let page_dim = self.doc.format.dimensions_pt();
                        let (w, h) = (240.0_f32, 160.0_f32);
                        let elem = LayoutElement {
                            id: new_id,
                            name: format!("Picture Frame #{}", new_id),
                            x: (page_dim.x - w) * 0.5_f32,
                            y: (page_dim.y - h) * 0.5_f32,
                            width: w,
                            height: h,
                            rotation_deg: 0.0_f32,
                            opacity: 1.0_f32,
                            locked: false,
                            visible: true,
                            layer_id: self.doc.active_layer_id,
                            payload: ElementPayload::PictureFrame {
                                asset_name: "image_frame.png".to_string(),
                                image_path: None,
                                effective_dpi: 300,
                                caption: "Image Asset".into(),
                                stroke: StrokeStyle {
                                    color: [175, 185, 200, 255],
                                    width: 1.5_f32,
                                    dashed: false,
                                    dotted: false,
                                    dash_pattern: DashPattern::Solid,
                                },
                                fill: FillStyle::Solid([245, 248, 252, 255]),
                                corner_radius: 0.0_f32,
                                shadow: ShadowEffect::default(),
                                crop: ImageCrop::default(),
                                color_mode: ImageColorMode::Original,
                                flip_h: false,
                                flip_v: false,
                                lock_aspect_ratio: true,
                            },
                        };
                        let page = if self.doc.editing_master_page {
                            &mut self.doc.master_page
                        } else {
                            &mut self.doc.pages[self.doc.active_page_idx]
                        };
                        page.elements.insert(new_id, elem);
                        self.select_single(Some(new_id));
                        self.notify("Inserted Picture Frame");
                    }
                    self.active_tool = ToolKind::Pointer;
                }
                _ => {}
            }
        } else if let Some(tool) = rail_tool_selected {
            if tool != ToolKind::Pointer {
                self.editing_text_id = None;
                self.editing_table_cell = None;
                self.clear_transient_modes();
            }
            match tool {
                ToolKind::Pointer => self.notify("Pointer / Select Tool (V)"),
                ToolKind::Hand => self.notify("Hand / Pan Tool (H)"),
                ToolKind::Eyedropper => {
                    self.eyedropper_page_buffer = None;
                    self.notify("Eyedropper Tool (I): Click any element or image to pick color");
                }
                t => self.notify(format!(
                    "{:?} Tool Active: Click or drag on canvas to place",
                    t
                )),
            }
        }

        // --------------------------------------------------------------------
        // RIGHT DTP STUDIO INSPECTOR (Single 260px collapsible sidebar)
        // --------------------------------------------------------------------
        let mut sb_font_to_load: Option<String> = None;
        let mut sb_eyedropper_target: Option<(EyedropperTarget, &'static str)> = None;
        let mut sb_choose_image = false;
        let mut sb_reset_crop = false;
        let mut sb_table_action: Option<DtpAction> = None;
        let mut clear_editing_text_id = false;
        let mut sb_lock_changed: Option<(ElementId, bool)> = None;
        let mut sb_undo: Option<InspectorEditUndo> = None;
        let track_sb_edit = !modal_open && edit_input_this_frame;
        if self.show_right_sidebar {
            egui::SidePanel::right("right_dtp_sidebar")
                .exact_width(310.0_f32)
                .resizable(true)
                .min_width(280.0_f32)
                .max_width(450.0_f32)
                .show(ctx, |ui| {
                    if modal_open {
                        ui.set_enabled(false);
                    }
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        let deck_tab = |ui: &mut egui::Ui, deck: SidebarDeck, icon: &str, tip: &str, cur: &mut SidebarDeck| {
                            let is_cur = *cur == deck;
                            if ui.selectable_label(is_cur, egui::RichText::new(icon).size(11.0_f32)).on_hover_text(tip).clicked() {
                                *cur = deck;
                            }
                        };
                        deck_tab(ui, SidebarDeck::Properties, "🎨 Props", "Object Properties", &mut self.active_deck);
                        deck_tab(ui, SidebarDeck::Pages, "📄 Pages", "Page Thumbnails", &mut self.active_deck);
                        deck_tab(ui, SidebarDeck::Layers, "📑 Layers", "Prepress Layers", &mut self.active_deck);
                        deck_tab(ui, SidebarDeck::Preflight, "🖨 Print", "Preflight & PDF", &mut self.active_deck);
                    });
                    ui.separator();

                    egui::ScrollArea::vertical().show(ui, |ui| {
                        match self.active_deck {
                            SidebarDeck::Properties => {
                                let sb_master = self.doc.editing_master_page;
                                // A grouped object is one logical unit; keep its members' relative
                                // layout. Any selection containing group members stays primary-only.
                                let sb_single_group = self.is_selection_single_group();
                                let sb_has_group = self.selected_id.map(|id| self.doc.element_groups.contains_key(&id)).unwrap_or(false)
                                    || self.selected_ids.iter().any(|id| self.doc.element_groups.contains_key(id));
                                let selected_count = self.selected_ids.len();
                                let sb_multi = track_sb_edit
                                    && inspector_propagates_to_selection(selected_count, sb_single_group || sb_has_group);
                                let page = if sb_master { &mut self.doc.master_page } else { &mut self.doc.pages[self.doc.active_page_idx] };
                                let sb_page_id = page.id;
                                if let Some(id) = self.selected_id {
                                    let sb_selected_before = if sb_multi {
                                        Some(multi_edit::capture_selected_before(page, &self.selected_ids, id))
                                    } else {
                                        None
                                    };
                                    if let Some(elem) = page.elements.get_mut(&id) {
                                        let sb_elem_before = if track_sb_edit { Some(elem.clone()) } else { None };
                                        ui.heading(egui::RichText::new(&elem.name).size(13.0_f32).font(semibold_font(13.0_f32)));
                                        if selected_count > 1 {
                                            if sb_single_group || sb_has_group {
                                                ui.label(egui::RichText::new(format!("Grouped selection ({}): editing primary only", selected_count)).size(10.5_f32).color(pal.text_muted))
                                                    .on_hover_text("A single grouped object keeps its members' relative layout: Properties edits change the primary object only. Drag the group on canvas or use Arrange to transform the whole group.");
                                            } else {
                                                ui.label(egui::RichText::new(format!("Editing primary + {} selected", selected_count.saturating_sub(1))).size(10.5_f32).color(pal.text_muted))
                                                    .on_hover_text("Properties geometry, opacity and matching-payload style/fill edits are applied to every unlocked selected object. Mixed payload kinds receive geometry/opacity only; table cells/dimensions, text content and image paths are never copied.");
                                            }
                                        }
                                        ui.separator();

                                        let u = self.doc.unit_system;
                                        let min_dim = u.from_points(10.0_f32);
                                        let max_dim = u.from_points(14400.0_f32);
                                        let max_pos = u.from_points(1_000_000.0_f32);
                                        let dim_spd = match u {
                                            UnitSystem::Inches => 0.05_f32,
                                            UnitSystem::Millimeters => 1.0_f32,
                                            UnitSystem::Points => 1.0_f32,
                                        };
                                        ui.collapsing("📐 Transform & Rotation", |ui| {
                                            egui::Grid::new("props_transform_grid").show(ui, |ui| {
                                                ui.label("X:");
                                                let mut x_v = u.from_points(elem.x);
                                                let x_r = ui.add(egui::DragValue::new(&mut x_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                                                if x_r.changed() { elem.x = u.to_points(x_v); }
                                                ui.end_row();

                                                ui.label("Y:");
                                                let mut y_v = u.from_points(elem.y);
                                                let y_r = ui.add(egui::DragValue::new(&mut y_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                                                if y_r.changed() { elem.y = u.to_points(y_v); }
                                                ui.end_row();

                                                ui.label("Width:");
                                                let mut w_v = u.from_points(elem.width);
                                                let w_r = ui.add(egui::DragValue::new(&mut w_v).speed(dim_spd).clamp_range(min_dim..=max_dim));
                                                let w_changed = w_r.changed();
                                                ui.end_row();

                                                ui.label("Lock Ratio:");
                                                let mut is_aspect_locked = match &elem.payload {
                                                    ElementPayload::PictureFrame { lock_aspect_ratio, .. } => *lock_aspect_ratio,
                                                    _ => self.element_aspect_locked,
                                                };
                                                let lock_sym = if is_aspect_locked { "🔒 Locked" } else { "🔓 Unlocked" };
                                                if ui.selectable_label(is_aspect_locked, lock_sym).clicked() {
                                                    is_aspect_locked = !is_aspect_locked;
                                                    if let ElementPayload::PictureFrame { lock_aspect_ratio, .. } = &mut elem.payload {
                                                        *lock_aspect_ratio = is_aspect_locked;
                                                    }
                                                    self.element_aspect_locked = is_aspect_locked;
                                                    self.status_notification = Some(((if is_aspect_locked { "Aspect Ratio Locked" } else { "Aspect Ratio Unlocked" }).to_string(), Instant::now()));
                                                }
                                                ui.end_row();

                                                ui.label("Height:");
                                                let mut h_v = u.from_points(elem.height);
                                                let h_r = ui.add(egui::DragValue::new(&mut h_v).speed(dim_spd).clamp_range(min_dim..=max_dim));
                                                let h_changed = h_r.changed();
                                                ui.end_row();

                                                let aspect = (elem.width / elem.height.max(1.0)).max(0.001);
                                                if w_changed {
                                                    let new_w = u.to_points(w_v).max(10.0);
                                                    elem.width = new_w;
                                                    if is_aspect_locked {
                                                        elem.height = (new_w / aspect).max(10.0);
                                                    }
                                                }
                                                if h_changed {
                                                    let new_h = u.to_points(h_v).max(10.0);
                                                    elem.height = new_h;
                                                    if is_aspect_locked {
                                                        elem.width = (new_h * aspect).max(10.0);
                                                    }
                                                }
                                                if w_changed || h_changed {
                                                    if let ElementPayload::Table { col_widths, row_heights, .. } = &mut elem.payload {
                                                        let sum_w: f32 = col_widths.iter().sum();
                                                        if sum_w > 0.0_f32 {
                                                            let sw = elem.width / sum_w;
                                                            for cw in col_widths.iter_mut() { *cw *= sw; }
                                                        }
                                                        let sum_h: f32 = row_heights.iter().sum();
                                                        if sum_h > 0.0_f32 {
                                                            let sh = elem.height / sum_h;
                                                            for rh in row_heights.iter_mut() { *rh *= sh; }
                                                        }
                                                    } else if let ElementPayload::PictureFrame { image_path: Some(ref p), ref crop, ref mut effective_dpi, .. } = elem.payload {
                                                        if let Ok((ow, oh)) = image::image_dimensions(p) {
                                                            *effective_dpi = calculate_effective_dpi(ow as usize, oh as usize, elem.width, elem.height, crop);
                                                        }
                                                    }
                                                }

                                                ui.label("Rotation:");
                                                ui.add(egui::DragValue::new(&mut elem.rotation_deg).speed(1.0_f32).clamp_range(-3600.0_f32..=3600.0_f32).suffix("°"));
                                                ui.end_row();

                                                ui.label("Opacity:");
                                                let mut op = (elem.opacity * 100.0_f32).round();
                                                let op_r = ui.add(egui::Slider::new(&mut op, 0.0..=100.0).suffix("%"));
                                                if op_r.changed() {
                                                    elem.opacity = (op / 100.0_f32).clamp(0.0_f32, 1.0_f32);
                                                }
                                                ui.end_row();

                                                ui.label("Lock Object:");
                                                let mut lock_v = elem.locked;
                                                if ui.checkbox(&mut lock_v, "🔒 Prevent Drag").changed() {
                                                    sb_lock_changed = Some((id, lock_v));
                                                }
                                                ui.end_row();
                                            });
                                        });

                                        match &mut elem.payload {
                                            ElementPayload::Shape { ref mut kind, fill, stroke, shadow } => {
                                                match kind {
                                                    ShapeKind::RoundedRect { ref mut corner_radius } | ShapeKind::Rectangle { ref mut corner_radius } => {
                                                        ui.collapsing("▢ Corner Rounding", |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label("Radius:");
                                                                ui.add(egui::DragValue::new(corner_radius).speed(0.5_f32).clamp_range(0.0..=100.0).suffix(" pt"));
                                                            });
                                                        });
                                                    }
                                                    _ => {}
                                                }
                                                ui.collapsing("🎨 Area & Fill Color", |ui| {
                                                    let mut switch_fill = None;
                                                    match fill {
                                                        FillStyle::Solid(fc) => {
                                                            ui.horizontal(|ui| {
                                                                ui.label("Color:");
                                                                let mut c = egui::Color32::from_rgba_premultiplied(fc[0], fc[1], fc[2], fc[3]);
                                                                if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
                                                                    *fc = [c.r(), c.g(), c.b(), c.a()];
                                                                }
                                                                if ui.button("💧 Pick").on_hover_text("Eyedropper: Pick color from canvas for Fill").clicked() {
                                                                    sb_eyedropper_target = Some((EyedropperTarget::Fill, "Eyedropper Active: Click any pixel on canvas to set Fill Color"));
                                                                }
                                                                if ui.button("Linear ▨").on_hover_text("Switch to Linear Gradient Fill").clicked() {
                                                                    switch_fill = Some(FillStyle::LinearGradient {
                                                                        start_color: *fc,
                                                                        end_color: [255, 255, 255, 255],
                                                                        angle_deg: 90.0_f32,
                                                                    });
                                                                }
                                                                if ui.button("🚫 None").clicked() { switch_fill = Some(FillStyle::None); }
                                                            });
                                                        }
                                                        FillStyle::LinearGradient { start_color, end_color, angle_deg } => {
                                                            ui.horizontal(|ui| {
                                                                ui.label("Start:");
                                                                let mut c1 = egui::Color32::from_rgba_premultiplied(start_color[0], start_color[1], start_color[2], start_color[3]);
                                                                if egui::color_picker::color_edit_button_srgba(ui, &mut c1, egui::color_picker::Alpha::Opaque).changed() {
                                                                    *start_color = [c1.r(), c1.g(), c1.b(), c1.a()];
                                                                }
                                                                ui.label("End:");
                                                                let mut c2 = egui::Color32::from_rgba_premultiplied(end_color[0], end_color[1], end_color[2], end_color[3]);
                                                                if egui::color_picker::color_edit_button_srgba(ui, &mut c2, egui::color_picker::Alpha::Opaque).changed() {
                                                                    *end_color = [c2.r(), c2.g(), c2.b(), c2.a()];
                                                                }
                                                            });
                                                            ui.horizontal(|ui| {
                                                                ui.label("Angle:");
                                                                ui.add(egui::Slider::new(angle_deg, 0.0..=360.0).suffix("°"));
                                                            });
                                                            ui.horizontal(|ui| {
                                                                if ui.button("Solid ■").on_hover_text("Switch to Solid Color Fill").clicked() {
                                                                    switch_fill = Some(FillStyle::Solid(*start_color));
                                                                }
                                                                if ui.button("🚫 None").clicked() { switch_fill = Some(FillStyle::None); }
                                                            });
                                                        }
                                                        FillStyle::None => {
                                                            if ui.button("➕ Add Solid Fill").clicked() { switch_fill = Some(FillStyle::Solid([230, 240, 255, 255])); }
                                                        }
                                                    }
                                                    if let Some(nf) = switch_fill { *fill = nf; }

                                                    ui.add_space(4.0_f32);
                                                    ui.label(egui::RichText::new("Quick Swatches:").size(10.5_f32).color(pal.text_muted));
                                                    egui::Grid::new("props_swatch_grid").spacing([3.0_f32, 3.0_f32]).show(ui, |ui| {
                                                        for (i, &sw) in CANVA_PALETTE.iter().enumerate() {
                                                            let (r_sw, resp_sw) = ui.allocate_exact_size(egui::vec2(22.0_f32, 20.0_f32), egui::Sense::click());
                                                            ui.painter().rect_filled(r_sw, 2.0_f32, egui::Color32::from_rgba_premultiplied(sw[0], sw[1], sw[2], sw[3]));
                                                            if resp_sw.clicked() {
                                                                *fill = FillStyle::Solid(sw);
                                                            }
                                                            if (i + 1) % 8 == 0 { ui.end_row(); }
                                                        }
                                                    });
                                                });

                                                ui.collapsing("✏ Line & Border", |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Width:");
                                                        ui.add(egui::DragValue::new(&mut stroke.width).speed(0.25_f32).clamp_range(0.0..=24.0).suffix(" pt"));
                                                        let mut s_c = egui::Color32::from_rgba_premultiplied(stroke.color[0], stroke.color[1], stroke.color[2], stroke.color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut s_c, egui::color_picker::Alpha::Opaque).changed() {
                                                            stroke.color = [s_c.r(), s_c.g(), s_c.b(), s_c.a()];
                                                        }
                                                        if ui.button("💧 Pick").on_hover_text("Eyedropper: Pick color from canvas for Border").clicked() {
                                                            sb_eyedropper_target = Some((EyedropperTarget::Outline, "Eyedropper Active: Click any pixel on canvas to set Border Color"));
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Dashes:");
                                                        draw_dash_pattern_picker(ui, "sb_shape_dash", stroke);
                                                    });
                                                });

                                                ui.collapsing("🌫 Drop Shadow", |ui| {
                                                    ui.checkbox(&mut shadow.enabled, "Enable Shadow");
                                                    if shadow.enabled {
                                                        ui.horizontal(|ui| {
                                                            ui.label("Offset:");
                                                            ui.add(egui::DragValue::new(&mut shadow.offset_x).speed(0.5_f32).clamp_range(-1000.0_f32..=1000.0_f32).prefix("X: "));
                                                            ui.add(egui::DragValue::new(&mut shadow.offset_y).speed(0.5_f32).clamp_range(-1000.0_f32..=1000.0_f32).prefix("Y: "));
                                                        });
                                                        ui.horizontal(|ui| {
                                                            ui.label("Blur:");
                                                            ui.add(egui::DragValue::new(&mut shadow.blur).speed(0.5_f32).clamp_range(0.0..=20.0));
                                                        });
                                                        ui.horizontal(|ui| {
                                                            ui.label("Color:");
                                                            let mut sc = egui::Color32::from_rgba_unmultiplied(shadow.color[0], shadow.color[1], shadow.color[2], shadow.color[3]);
                                                            if egui::color_picker::color_edit_button_srgba(ui, &mut sc, egui::color_picker::Alpha::BlendOrAdditive).changed() {
                                                                shadow.color = [sc.r(), sc.g(), sc.b(), sc.a()];
                                                            }
                                                        });
                                                    }
                                                });
                                            }
                                            ElementPayload::TextFrame { text, style, columns, column_gutter_pt, vertical_align, padding_pt, .. } => {
                                                ui.collapsing("🔤 Text & Typography", |ui| {
                                                    ui.label("Content:");
                                                    ui.text_edit_multiline(text);
                                                    ui.add_space(4.0_f32);
                                                    egui::ComboBox::from_id_source("sb_font_family_cb")
                                                        .selected_text(&style.font_family)
                                                        .width(180.0_f32)
                                                        .show_ui(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label("🔍");
                                                                ui.text_edit_singleline(&mut self.font_search_query);
                                                            });
                                                            ui.separator();
                                                            let mut sb_selected_new_font = None;
                                                            egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                                                                let q = self.font_search_query.to_lowercase();
                                                                for f_name in &self.system_font_list {
                                                                    if (q.is_empty() || f_name.to_lowercase().contains(&q))
                                                                        && ui.selectable_value(&mut style.font_family, f_name.clone(), f_name).clicked() {
                                                                            sb_selected_new_font = Some(f_name.clone());
                                                                        }
                                                                }
                                                            });
                                                            if let Some(fam) = sb_selected_new_font {
                                                                sb_font_to_load = Some(fam);
                                                            }
                                                        });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Size:");
                                                        ui.add(egui::DragValue::new(&mut style.font_size).speed(0.5_f32).clamp_range(6.0..=144.0).suffix(" pt"));
                                                        let mut tc = egui::Color32::from_rgba_premultiplied(style.color[0], style.color[1], style.color[2], style.color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut tc, egui::color_picker::Alpha::Opaque).changed() {
                                                            style.color = [tc.r(), tc.g(), tc.b(), tc.a()];
                                                        }
                                                        if ui.button("💧 Pick").on_hover_text("Eyedropper: Pick color from canvas for Text Color").clicked() {
                                                            sb_eyedropper_target = Some((EyedropperTarget::TextColor, "Eyedropper Active: Click any pixel on canvas to set Text Color"));
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        let b = style.bold;
                                                        if ui.selectable_label(b, egui::RichText::new("B").strong()).clicked() { style.bold = !b; ui.ctx().request_repaint(); }
                                                        let it = style.italic;
                                                        if ui.selectable_label(it, egui::RichText::new("I").italics()).clicked() { style.italic = !it; ui.ctx().request_repaint(); }
                                                        let u_line = style.underline;
                                                        if ui.selectable_label(u_line, egui::RichText::new("U").underline()).on_hover_text("Underline").clicked() { style.underline = !u_line; ui.ctx().request_repaint(); }
                                                        let s_line = style.strikethrough;
                                                        if ui.selectable_label(s_line, egui::RichText::new("S").strikethrough()).on_hover_text("Strikethrough").clicked() { style.strikethrough = !s_line; ui.ctx().request_repaint(); }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Line Height:");
                                                        if ui.add(egui::DragValue::new(&mut style.line_height_factor).speed(0.05_f32).clamp_range(0.8..=3.0)).changed() {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        if ui.checkbox(&mut style.auto_shrink_to_fit, "⚡ Auto-Shrink to Fit Frame")
                                                            .on_hover_text("Automatically reduce font size when text overflows frame boundaries")
                                                            .changed()
                                                        {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Outline:");
                                                        if ui.add(egui::DragValue::new(&mut style.outline_width).speed(0.25_f32).clamp_range(0.0..=12.0).suffix(" pt")).changed() {
                                                            ui.ctx().request_repaint();
                                                        }
                                                        let mut oc = egui::Color32::from_rgba_premultiplied(style.outline_color[0], style.outline_color[1], style.outline_color[2], style.outline_color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut oc, egui::color_picker::Alpha::Opaque).on_hover_text("Text Outline Color (Right-click swatch in bottom palette to set)").changed() {
                                                            style.outline_color = [oc.r(), oc.g(), oc.b(), oc.a()];
                                                            if style.outline_width == 0.0_f32 {
                                                                style.outline_width = 1.5_f32;
                                                            }
                                                            ui.ctx().request_repaint();
                                                        }
                                                        if ui.button("💧 Pick").on_hover_text("Eyedropper: Pick color from canvas for Text Outline").clicked() {
                                                            sb_eyedropper_target = Some((EyedropperTarget::TextOutline, "Eyedropper Active: Click any pixel on canvas to set Text Outline"));
                                                        }
                                                    });
                                                    ui.collapsing("🌫 Text Drop Shadow", |ui| {
                                                        if ui.checkbox(&mut style.shadow.enabled, "Enable Shadow").changed() {
                                                            ui.ctx().request_repaint();
                                                        }
                                                        if style.shadow.enabled {
                                                            ui.horizontal(|ui| {
                                                                ui.label("Offset:");
                                                                if ui.add(egui::DragValue::new(&mut style.shadow.offset_x).speed(0.5_f32).clamp_range(-1000.0_f32..=1000.0_f32).prefix("X: ")).changed() { ui.ctx().request_repaint(); }
                                                                if ui.add(egui::DragValue::new(&mut style.shadow.offset_y).speed(0.5_f32).clamp_range(-1000.0_f32..=1000.0_f32).prefix("Y: ")).changed() { ui.ctx().request_repaint(); }
                                                            });
                                                            ui.horizontal(|ui| {
                                                                ui.label("Shadow Color:");
                                                                let mut sc = egui::Color32::from_rgba_unmultiplied(style.shadow.color[0], style.shadow.color[1], style.shadow.color[2], style.shadow.color[3]);
                                                                if egui::color_picker::color_edit_button_srgba(ui, &mut sc, egui::color_picker::Alpha::BlendOrAdditive).changed() {
                                                                    style.shadow.color = [sc.r(), sc.g(), sc.b(), sc.a()];
                                                                    ui.ctx().request_repaint();
                                                                }
                                                            });
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("H-Align:");
                                                        if ui.selectable_label(style.align == HorizontalAlign::Left, "⇤").on_hover_text("Left").clicked() { style.align = HorizontalAlign::Left; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui.selectable_label(style.align == HorizontalAlign::Center, "⇥⇤").on_hover_text("Center").clicked() { style.align = HorizontalAlign::Center; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui.selectable_label(style.align == HorizontalAlign::Right, "⇥").on_hover_text("Right").clicked() { style.align = HorizontalAlign::Right; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui.selectable_label(style.align == HorizontalAlign::Justified, "⇹").on_hover_text("Justified").clicked() { style.align = HorizontalAlign::Justified; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("V-Align:");
                                                        if ui.selectable_label(*vertical_align == VerticalAlign::Top, "⤒").on_hover_text("Top").clicked() { *vertical_align = VerticalAlign::Top; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui.selectable_label(*vertical_align == VerticalAlign::Center, "↕").on_hover_text("Middle").clicked() { *vertical_align = VerticalAlign::Center; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui.selectable_label(*vertical_align == VerticalAlign::Bottom, "⤓").on_hover_text("Bottom").clicked() { *vertical_align = VerticalAlign::Bottom; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Columns:");
                                                        if ui.add(egui::DragValue::new(columns).clamp_range(1..=6)).changed() { clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if *columns > 1 {
                                                            ui.label("Gutter:");
                                                            if ui.add(egui::DragValue::new(column_gutter_pt).speed(0.5).clamp_range(0.0..=50.0).suffix(" pt")).changed() { clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Margins:");
                                                        ui.label("L:");
                                                        if ui.add(egui::DragValue::new(&mut padding_pt[3]).speed(0.5).clamp_range(0.0..=50.0).suffix(" pt")).changed() { clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        ui.label("R:");
                                                        if ui.add(egui::DragValue::new(&mut padding_pt[1]).speed(0.5).clamp_range(0.0..=50.0).suffix(" pt")).changed() { clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("          T:");
                                                        if ui.add(egui::DragValue::new(&mut padding_pt[0]).speed(0.5).clamp_range(0.0..=50.0).suffix(" pt")).changed() { clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        ui.label("B:");
                                                        if ui.add(egui::DragValue::new(&mut padding_pt[2]).speed(0.5).clamp_range(0.0..=50.0).suffix(" pt")).changed() { clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                    });
                                                });
                                            }
                                            ElementPayload::PictureFrame {
                                                asset_name,
                                                image_path,
                                                effective_dpi,
                                                stroke,
                                                corner_radius,
                                                shadow,
                                                crop,
                                                color_mode,
                                                flip_h,
                                                flip_v,
                                                lock_aspect_ratio,
                                                ..
                                            } => {
                                                ui.collapsing("🖼 Image File & Source", |ui| {
                                                    ui.label(format!("File: {}", asset_name));
                                                    if let Some(p) = image_path {
                                                        ui.label(egui::RichText::new(format!("Path: {}", p)).size(10.0_f32).color(pal.text_muted));
                                                    }
                                                    if ui.button("📂 Choose Image File...").clicked() {
                                                        sb_choose_image = true;
                                                    }
                                                    ui.checkbox(lock_aspect_ratio, "🔒 Lock Aspect Ratio (Default)");
                                                    ui.label(format!("Resolution: {} DPI", effective_dpi));
                                                });

                                                ui.collapsing("🎨 Recolor & Adjustments", |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Color Mode:");
                                                        egui::ComboBox::from_id_source("side_img_mode_cb")
                                                            .selected_text(color_mode.label())
                                                            .show_ui(ui, |ui| {
                                                                ui.selectable_value(color_mode, ImageColorMode::Original, "Original (Full Color)");
                                                                ui.selectable_value(color_mode, ImageColorMode::Grayscale, "Grayscale (256 Grays)");
                                                                ui.selectable_value(color_mode, ImageColorMode::BlackAndWhite, "Black & White (1-Bit)");
                                                                ui.selectable_value(color_mode, ImageColorMode::WashoutWatermark, "Washout (Watermark Background)");
                                                            });
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.checkbox(flip_h, "⇄ Flip Horizontal (H)");
                                                        ui.checkbox(flip_v, "⇅ Flip Vertical (V)");
                                                    });
                                                });

                                                // Match canvas crop-bracket semantics: changing a trim
                                                // slider also resizes/moves the aperture so the full
                                                // image stays pinned (flip- and rotation-aware).
                                                let sb_trim_rect = egui::Rect::from_min_size(
                                                    egui::pos2(elem.x, elem.y),
                                                    egui::vec2(elem.width, elem.height),
                                                );
                                                let sb_trim_rotation = elem.rotation_deg;
                                                let sb_trim_crop = *crop;
                                                let sb_trim_flip_h = *flip_h;
                                                let sb_trim_flip_v = *flip_v;
                                                let mut sb_trim_new_crop: Option<ImageCrop> = None;
                                                ui.collapsing("✂ Trimming & Frame Cropping", |ui| {
                                                    if ui.selectable_label(self.is_crop_mode, if self.is_crop_mode { "✂ Done Cropping" } else { "✂ Crop on Canvas" })
                                                        .on_hover_text("Toggle interactive image crop handles")
                                                        .clicked() {
                                                        self.is_crop_mode = !self.is_crop_mode;
                                                    }
                                                    let max_l = (95.0_f32 - crop.right * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                    let mut cl = (crop.left * 100.0_f32).min(max_l);
                                                    if ui.add(egui::Slider::new(&mut cl, 0.0_f32..=max_l).text("Crop Left").suffix("%")).changed() { crop.left = cl / 100.0_f32; }
                                                    let max_r = (95.0_f32 - crop.left * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                    let mut cr = (crop.right * 100.0_f32).min(max_r);
                                                    if ui.add(egui::Slider::new(&mut cr, 0.0_f32..=max_r).text("Crop Right").suffix("%")).changed() { crop.right = cr / 100.0_f32; }
                                                    let max_t = (95.0_f32 - crop.bottom * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                    let mut ct = (crop.top * 100.0_f32).min(max_t);
                                                    if ui.add(egui::Slider::new(&mut ct, 0.0_f32..=max_t).text("Crop Top").suffix("%")).changed() { crop.top = ct / 100.0_f32; }
                                                    let max_b = (95.0_f32 - crop.top * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                    let mut cb = (crop.bottom * 100.0_f32).min(max_b);
                                                    if ui.add(egui::Slider::new(&mut cb, 0.0_f32..=max_b).text("Crop Bottom").suffix("%")).changed() { crop.bottom = cb / 100.0_f32; }
                                                    if *crop != sb_trim_crop {
                                                        sb_trim_new_crop = Some(*crop);
                                                    }
                                                    if ui.button("↺ Reset All Cropping").clicked() {
                                                        sb_reset_crop = true;
                                                    }
                                                });
                                                if let Some(new_crop) = sb_trim_new_crop {
                                                    let (new_rect, crop_adj) = pin_full_image_for_new_crop(
                                                        sb_trim_rect,
                                                        sb_trim_rotation,
                                                        sb_trim_flip_h,
                                                        sb_trim_flip_v,
                                                        &sb_trim_crop,
                                                        &new_crop,
                                                    );
                                                    elem.x = new_rect.min.x;
                                                    elem.y = new_rect.min.y;
                                                    elem.width = new_rect.width();
                                                    elem.height = new_rect.height();
                                                    *crop = crop_adj;
                                                }

                                                ui.collapsing("✏ Picture Border & Frame", |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Border Width:");
                                                        ui.add(egui::DragValue::new(&mut stroke.width).speed(0.25_f32).clamp_range(0.0..=24.0).suffix(" pt"));
                                                        let mut s_c = egui::Color32::from_rgba_premultiplied(stroke.color[0], stroke.color[1], stroke.color[2], stroke.color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut s_c, egui::color_picker::Alpha::Opaque).changed() {
                                                            stroke.color = [s_c.r(), s_c.g(), s_c.b(), s_c.a()];
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Dashes:");
                                                        draw_dash_pattern_picker(ui, "sb_pic_dash", stroke);
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Corner Radius:");
                                                        ui.add(egui::DragValue::new(corner_radius).speed(0.5_f32).clamp_range(0.0..=48.0));
                                                    });
                                                });

                                                ui.collapsing("🌫 Drop Shadow", |ui| {
                                                    ui.checkbox(&mut shadow.enabled, "Enable Shadow");
                                                    if shadow.enabled {
                                                        ui.horizontal(|ui| {
                                                            ui.label("Offset:");
                                                            ui.add(egui::DragValue::new(&mut shadow.offset_x).speed(0.5_f32).clamp_range(-1000.0_f32..=1000.0_f32).prefix("X: "));
                                                            ui.add(egui::DragValue::new(&mut shadow.offset_y).speed(0.5_f32).clamp_range(-1000.0_f32..=1000.0_f32).prefix("Y: "));
                                                        });
                                                        ui.horizontal(|ui| {
                                                            ui.label("Color:");
                                                            let mut sc = egui::Color32::from_rgba_unmultiplied(shadow.color[0], shadow.color[1], shadow.color[2], shadow.color[3]);
                                                            if egui::color_picker::color_edit_button_srgba(ui, &mut sc, egui::color_picker::Alpha::BlendOrAdditive).changed() {
                                                                shadow.color = [sc.r(), sc.g(), sc.b(), sc.a()];
                                                            }
                                                        });
                                                    }
                                                });
                                            }
                                            ElementPayload::Table { rows, cols, cells, col_widths, row_heights, border_color, border_width, header_fill, alt_row_fill, .. } => {
                                                while cells.len() < *rows { cells.push(vec![String::new(); *cols]); }
                                                while cells.len() > *rows { cells.pop(); }
                                                for row in cells.iter_mut() {
                                                    while row.len() < *cols { row.push(String::new()); }
                                                    while row.len() > *cols { row.pop(); }
                                                }
                                                if col_widths.len() != *cols { *col_widths = vec![elem.width / (*cols as f32).max(1.0); *cols]; }
                                                if row_heights.len() != *rows { *row_heights = vec![elem.height / (*rows as f32).max(1.0); *rows]; }

                                                ui.collapsing("田 Table Grid & Cell Geometry", |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(format!("Dimensions: {} rows × {} cols", rows, cols));
                                                    });
                                                    ui.horizontal(|ui| {
                                                        if ui.button("➕ Add Row").clicked() {
                                                            sb_table_action = Some(DtpAction::AddTableRow);
                                                        }
                                                        if ui.button("🗑 Del Row").clicked() && *rows > 1 {
                                                            sb_table_action = Some(DtpAction::DelTableRow);
                                                        }
                                                        if ui.button("➕ Add Col").clicked() {
                                                            sb_table_action = Some(DtpAction::AddTableCol);
                                                        }
                                                        if ui.button("🗑 Del Col").clicked() && *cols > 1 {
                                                            sb_table_action = Some(DtpAction::DelTableCol);
                                                        }
                                                    });

                                                    ui.separator();
                                                    ui.label(egui::RichText::new("Column Widths (Adjust per column):").font(semibold_font(11.0_f32)));
                                                    let mut col_w_changed = false;
                                                    for c_idx in 0..*cols {
                                                        if let Some(cw) = col_widths.get_mut(c_idx) {
                                                            ui.horizontal(|ui| {
                                                                ui.label(format!("Col {}:", c_idx + 1));
                                                                if ui.add(egui::DragValue::new(cw).speed(1.0_f32).clamp_range(20.0..=800.0).suffix(" pt")).changed() {
                                                                    col_w_changed = true;
                                                                }
                                                            });
                                                        }
                                                    }
                                                    if col_w_changed {
                                                        elem.width = col_widths.iter().sum();
                                                    }

                                                    ui.separator();
                                                    ui.label(egui::RichText::new("Row Heights (Adjust per row):").font(semibold_font(11.0_f32)));
                                                    let mut row_h_changed = false;
                                                    for r_idx in 0..*rows {
                                                        if let Some(rh) = row_heights.get_mut(r_idx) {
                                                            ui.horizontal(|ui| {
                                                                ui.label(format!("Row {}:", r_idx + 1));
                                                                if ui.add(egui::DragValue::new(rh).speed(1.0_f32).clamp_range(16.0..=400.0).suffix(" pt")).changed() {
                                                                    row_h_changed = true;
                                                                }
                                                            });
                                                        }
                                                    }
                                                    if row_h_changed {
                                                        elem.height = row_heights.iter().sum();
                                                    }

                                                    ui.separator();
                                                    ui.label("Grid Borders:");
                                                    ui.horizontal(|ui| {
                                                        ui.label("Width:");
                                                        ui.add(egui::DragValue::new(border_width).speed(0.25_f32).clamp_range(0.0..=12.0).suffix(" pt"));
                                                        let mut b_c = egui::Color32::from_rgba_premultiplied(border_color[0], border_color[1], border_color[2], border_color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut b_c, egui::color_picker::Alpha::Opaque).changed() {
                                                            *border_color = [b_c.r(), b_c.g(), b_c.b(), b_c.a()];
                                                        }
                                                    });

                                                    ui.separator();
                                                    ui.label("Fills & Striping:");
                                                    let mut has_hf = header_fill.is_some();
                                                    if ui.checkbox(&mut has_hf, "Header Fill").changed() {
                                                        *header_fill = if has_hf { Some([225, 235, 250, 255]) } else { None };
                                                    }
                                                    let mut has_af = alt_row_fill.is_some();
                                                    if ui.checkbox(&mut has_af, "Zebra Stripe Rows").changed() {
                                                        *alt_row_fill = if has_af { Some([248, 250, 254, 255]) } else { None };
                                                    }
                                                });
                                            }
                                        }
                                        if let Some(before) = sb_elem_before {
                                            sb_undo = Some(InspectorEditUndo {
                                                primary_id: id,
                                                editing_master: sb_master,
                                                page_id: sb_page_id,
                                                before,
                                                after: elem.clone(),
                                                selected_before: sb_selected_before,
                                            });
                                        }
                                    }
                                } else {
                                    ui.heading(egui::RichText::new("Page Setup").size(13.0_f32).font(semibold_font(13.0_f32)));
                                    ui.separator();
                                    ui.label(format!("Format: {}", self.doc.format.label()));
                                    let u = self.doc.unit_system;
                                    let cur_dim = self.doc.format.dimensions_pt();
                                    let mut w_val = u.from_points(cur_dim.x);
                                    let mut h_val = u.from_points(cur_dim.y);
                                    let min_dim_val = u.from_points(36.0);
                                    let max_dim_val = u.from_points(14400.0);
                                    let spd = match u {
                                        UnitSystem::Inches => 0.05_f32,
                                        UnitSystem::Millimeters => 1.0_f32,
                                        UnitSystem::Points => 1.0_f32,
                                    };

                                    egui::Grid::new("sb_page_dim_grid").show(ui, |ui| {
                                        ui.label("Width:");
                                        let w_resp = ui.add(
                                            egui::DragValue::new(&mut w_val)
                                                .speed(spd)
                                                .clamp_range(min_dim_val..=max_dim_val)
                                                .suffix(format!(" {}", u.label()))
                                        );
                                        ui.end_row();

                                        ui.label("Height:");
                                        let h_resp = ui.add(
                                            egui::DragValue::new(&mut h_val)
                                                .speed(spd)
                                                .clamp_range(min_dim_val..=max_dim_val)
                                                .suffix(format!(" {}", u.label()))
                                        );
                                        ui.end_row();

                                        if w_resp.drag_started() || w_resp.gained_focus() || h_resp.drag_started() || h_resp.gained_focus() {
                                            self.snapshot_for_undo();
                                        }
                                        if w_resp.changed() || h_resp.changed() {
                                            let new_w_pt = u.to_points(w_val).max(36.0);
                                            let new_h_pt = u.to_points(h_val).max(36.0);
                                            self.doc.format = PageFormat::Custom { width_pt: new_w_pt, height_pt: new_h_pt };
                                            self.first_frame_fit = true;
                                        }
                                    });

                                    ui.add_space(2.0_f32);
                                    ui.horizontal(|ui| {
                                        if ui.button("3.5 × 3.5 in").on_hover_text("Set square 3.5 × 3.5 in (252 × 252 pt)").clicked() {
                                            self.snapshot_for_undo();
                                            self.doc.format = PageFormat::Custom { width_pt: 3.5 * POINTS_PER_INCH, height_pt: 3.5 * POINTS_PER_INCH };
                                            self.first_frame_fit = true;
                                        }
                                        if ui.button("🔃 Swap W↔H").on_hover_text("Swap Width and Height (Flip Orientation)").clicked() {
                                            let dim = self.doc.format.dimensions_pt();
                                            self.snapshot_for_undo();
                                            self.doc.format = PageFormat::Custom { width_pt: dim.y, height_pt: dim.x };
                                            self.first_frame_fit = true;
                                        }
                                    });

                                    ui.separator();
                                    ui.label(format!("Margins: {}", u.format(self.doc.margins.top)));
                                    ui.label(format!("Bleed: {}", u.format(self.doc.margins.bleed)));
                                    ui.separator();
                                    if ui.button("📐 Open Page Setup Dialog...").clicked() {
                                        self.show_page_setup_dialog = true;
                                    }
                                }
                            }
                            SidebarDeck::Pages => {
                                let mut page_action: Option<PagePanelAction> = None;
                                let mut page_rename_request: Option<usize> = None;
                                let mut page_reorder_request: Option<(usize, usize)> = None;
                                let mut rendered_thumb_this_frame = false;
                                let total_p = self.doc.pages.len();
                                self.selected_page_indices.retain(|&i| i < total_p);
                                // Never leave an unconsumable scroll target behind: it would make
                                // the Pages deck request a repaint every frame forever.
                                if let Some(target) = self.scroll_to_page_idx {
                                    if target >= total_p {
                                        self.scroll_to_page_idx = None;
                                    }
                                }
                                let multi_sel_count = self.selected_page_indices.len();

                                // Top Page Header with Clear Distinct Symbols & Labels
                                ui.horizontal(|ui| {
                                    ui.heading(egui::RichText::new(format!("Pages ({})", total_p)).size(13.0_f32).font(semibold_font(13.0_f32)));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.button(egui::RichText::new("📑 Insert...").size(11.0_f32))
                                            .on_hover_text("Open Insert Page Dialog (Add, duplicate, or position multiple pages)")
                                            .clicked()
                                        {
                                            self.insert_page_target_idx = self.doc.active_page_idx;
                                            self.insert_page_count = 1;
                                            self.insert_page_mode_duplicate = false;
                                            self.insert_page_position_mode = 0;
                                            self.show_insert_page_dialog = true;
                                        }
                                        if ui.button(egui::RichText::new("➕ New").size(11.0_f32))
                                            .on_hover_text("Quick Add 1 Blank Page at End")
                                            .clicked()
                                        {
                                            page_action = Some(PagePanelAction::AddBlankAfter(total_p.saturating_sub(1)));
                                        }
                                        if total_p > 0
                                            && ui
                                                .button(egui::RichText::new("📖").size(12.0_f32))
                                                .on_hover_text("Spread Preview (facing pages around the active page)")
                                                .clicked()
                                        {
                                            self.open_spread_preview();
                                        }
                                        if total_p > 0
                                            && ui
                                                .button(egui::RichText::new("✎").size(12.0_f32))
                                                .on_hover_text("Rename Current Page...")
                                                .clicked()
                                        {
                                            page_rename_request = Some(self.doc.active_page_idx);
                                        }
                                    });
                                });
                                ui.separator();

                                // Publisher-Style Master Page Toggle Bar
                                let is_master = self.doc.editing_master_page;
                                ui.horizontal(|ui| {
                                    let master_label = if is_master { "👑 Return to Normal Pages" } else { "👑 Edit Master Page" };
                                    if ui.selectable_label(is_master, master_label)
                                        .on_hover_text("Edit Master Page template (Shared background elements across all pages)")
                                        .clicked()
                                    {
                                        self.doc.editing_master_page = !is_master;
                                        self.select_single(None);
                                        self.editing_text_id = None;
                                        self.editing_table_cell = None;
                                        self.eyedropper_page_buffer = None;
                                        self.clear_transient_modes();
                                        self.notify(if !is_master { "Entered Master Page View" } else { "Returned to Normal View" });
                                    }
                                    ui.checkbox(&mut self.doc.show_master_items, "Show");
                                });
                                if multi_sel_count > 1 {
                                    ui.add_space(2.0_f32);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(format!("✓ {} pages selected", multi_sel_count))
                                                .size(11.0_f32)
                                                .font(semibold_font(11.0_f32))
                                                .color(pal.accent),
                                        );
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ui.button("✕ Clear").on_hover_text("Clear multi-page selection").clicked() {
                                                self.selected_page_indices.clear();
                                                self.selected_page_indices.insert(self.doc.active_page_idx);
                                                self.page_selection_anchor = Some(self.doc.active_page_idx);
                                            }
                                        });
                                    });
                                }
                                ui.separator();

                                for p_idx in 0..total_p {
                                    let is_active = p_idx == self.doc.active_page_idx && !self.doc.editing_master_page;
                                    let is_multi_selected = self.selected_page_indices.contains(&p_idx);
                                    let is_highlighted = is_active || is_multi_selected;
                                    let page_dim = self.doc.format.dimensions_pt();
                                    let aspect = (page_dim.y / page_dim.x.max(1.0)).clamp(0.2, 5.0);
                                    let thumb_w = 126.0_f32;
                                    let thumb_h = (thumb_w * aspect).clamp(65.0_f32, 200.0_f32);
                                    let page_label = self.doc.pages.get(p_idx).map(|p| {
                                        let cleaned = strip_copy_parentheticals(&p.label);
                                        if cleaned.is_empty() { format!("Page {}", p_idx + 1) } else { cleaned }
                                    }).unwrap_or_else(|| format!("Page {}", p_idx + 1));

                                    let card_resp = ui.group(|ui| {
                                        // Header Row: Drag Grip, Badge, Page Title & Publisher Action Buttons
                                        ui.horizontal(|ui| {
                                            let grip_resp = ui
                                                .add(
                                                    egui::Label::new(
                                                        egui::RichText::new("⋮⋮")
                                                            .size(11.0_f32)
                                                            .color(pal.text_muted),
                                                    )
                                                    .sense(egui::Sense::drag()),
                                                )
                                                .on_hover_text("Drag to reorder page — drop above or below another page card");
                                            grip_resp.dnd_set_drag_payload(PageDragPayload { from: p_idx });
                                            let badge_resp = ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(format!("[{}]", p_idx + 1))
                                                        .font(semibold_font(11.0_f32))
                                                        .color(if is_highlighted { pal.accent } else { pal.text_muted }),
                                                )
                                                .sense(egui::Sense::click()),
                                            );
                                            let title_max_w = (ui.available_width() - 118.0_f32).max(40.0_f32);
                                            let title_resp = ui.allocate_ui_with_layout(
                                                egui::vec2(title_max_w, 16.0_f32),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&page_label).font(if is_highlighted {
                                                                semibold_font(11.0_f32)
                                                            } else {
                                                                egui::FontId::proportional(11.0_f32)
                                                            }),
                                                        )
                                                        .truncate(true)
                                                        .sense(egui::Sense::click()),
                                                    )
                                                },
                                            ).inner;
                                            if badge_resp.clicked() || title_resp.clicked() {
                                                let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
                                                let shift = ui.input(|i| i.modifiers.shift);
                                                page_action = Some(PagePanelAction::Select { idx: p_idx, ctrl, shift });
                                            }
                                            if multi_sel_count > 1 && total_p > 1 {
                                                badge_resp.context_menu(|ui| {
                                                    if ui.button(format!("🗑 Delete Selected Pages ({})", multi_sel_count)).clicked() {
                                                        page_action = Some(PagePanelAction::DeleteSelected);
                                                        ui.close_menu();
                                                    }
                                                });
                                                title_resp.context_menu(|ui| {
                                                    if ui.button(format!("🗑 Delete Selected Pages ({})", multi_sel_count)).clicked() {
                                                        page_action = Some(PagePanelAction::DeleteSelected);
                                                        ui.close_menu();
                                                    }
                                                });
                                            }

                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if ui.add_enabled(total_p > 1, egui::Button::new("🗑").small()).on_hover_text("Delete Page").clicked() {
                                                    page_action = Some(PagePanelAction::Delete(p_idx));
                                                }
                                                if ui.add_enabled(p_idx + 1 < total_p, egui::Button::new("▼").small()).on_hover_text("Move Down").clicked() {
                                                    page_action = Some(PagePanelAction::MoveDown(p_idx));
                                                }
                                                if ui.add_enabled(p_idx > 0, egui::Button::new("▲").small()).on_hover_text("Move Up").clicked() {
                                                    page_action = Some(PagePanelAction::MoveUp(p_idx));
                                                }
                                                if ui.button(egui::RichText::new("⎘").size(10.5_f32)).on_hover_text("Duplicate Page").clicked() {
                                                    page_action = Some(PagePanelAction::Duplicate(p_idx));
                                                }
                                            });
                                        });

                                        ui.add_space(2.0_f32);

                                        // Thumbnail Card with Paper Drop Shadow. Dragging the thumbnail
                                        // (or the header grip) starts a page-reorder drag; a plain
                                        // click still selects the page.
                                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(thumb_w, thumb_h), egui::Sense::click_and_drag());
                                        resp.dnd_set_drag_payload(PageDragPayload { from: p_idx });
                                        if resp.clicked() {
                                            let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
                                            let shift = ui.input(|i| i.modifiers.shift);
                                            page_action = Some(PagePanelAction::Select { idx: p_idx, ctrl, shift });
                                        }

                                        // Publisher Right-Click / Secondary Click Context Menu
                                        resp.context_menu(|ui| {
                                            if multi_sel_count > 1 {
                                                ui.label(
                                                    egui::RichText::new(format!("Selected: {} pages (Page {})", multi_sel_count, p_idx + 1))
                                                        .font(semibold_font(11.0_f32))
                                                        .color(pal.accent),
                                                );
                                                ui.separator();
                                                if total_p > 1 && ui.button(format!("🗑 Delete Selected Pages ({})", multi_sel_count)).clicked() {
                                                    page_action = Some(PagePanelAction::DeleteSelected);
                                                    ui.close_menu();
                                                }
                                                ui.separator();
                                            } else {
                                                ui.label(egui::RichText::new(format!("Page {}: {}", p_idx + 1, page_label)).font(semibold_font(11.0_f32)).color(pal.accent));
                                                ui.separator();
                                            }
                                            if total_p > 0 && ui.button("✎ Rename Page...").clicked() {
                                                page_rename_request = Some(p_idx);
                                                ui.close_menu();
                                            }
                                            if total_p > 0 && ui.button("📖 Spread Preview...").on_hover_text("Preview the facing-page pair around this page").clicked() {
                                                self.open_spread_preview_page(p_idx);
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.button("➕ Insert Pages (Multi-Page Dialog)...").clicked() {
                                                self.insert_page_target_idx = p_idx;
                                                self.insert_page_count = 1;
                                                self.insert_page_mode_duplicate = false;
                                                self.insert_page_position_mode = 0;
                                                self.show_insert_page_dialog = true;
                                                ui.close_menu();
                                            }
                                            if ui.button("⎘ Duplicate Page").clicked() {
                                                page_action = Some(PagePanelAction::Duplicate(p_idx));
                                                ui.close_menu();
                                            }
                                            if ui.button("⎘ Duplicate Multiple Times...").clicked() {
                                                self.insert_page_target_idx = p_idx;
                                                self.insert_page_count = 2;
                                                self.insert_page_mode_duplicate = true;
                                                self.insert_page_position_mode = 0;
                                                self.show_insert_page_dialog = true;
                                                ui.close_menu();
                                            }
                                            if ui.button("➕ Insert Blank Page Below").clicked() {
                                                page_action = Some(PagePanelAction::AddBlankAfter(p_idx));
                                                ui.close_menu();
                                            }
                                            if p_idx > 0 && ui.button("➕ Insert Blank Page Above").clicked() {
                                                page_action = Some(PagePanelAction::AddBlankAfter(p_idx - 1));
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if p_idx > 0 && ui.button("▲ Move Page Up").clicked() {
                                                page_action = Some(PagePanelAction::MoveUp(p_idx));
                                                ui.close_menu();
                                            }
                                            if p_idx + 1 < total_p && ui.button("▼ Move Page Down").clicked() {
                                                page_action = Some(PagePanelAction::MoveDown(p_idx));
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if total_p > 1 && ui.button("🗑 Delete Page").clicked() {
                                                page_action = Some(PagePanelAction::Delete(p_idx));
                                                ui.close_menu();
                                            }
                                        });

                                        let painter = ui.painter();
                                        let shadow_r = rect.translate(egui::vec2(1.5_f32, 1.5_f32));
                                        painter.rect_filled(shadow_r, 2.0_f32, egui::Color32::from_black_alpha(25));
                                        painter.rect_filled(rect, 2.0_f32, egui::Color32::WHITE);
                                        painter.rect_stroke(rect, 2.0_f32, egui::Stroke::new(
                                            if is_active { 2.5_f32 } else if is_multi_selected { 2.0_f32 } else { 1.0_f32 },
                                            if is_highlighted { pal.accent } else { pal.border },
                                        ));

                                        // Live WYSIWYG Page Canvas Thumbnail (cached GPU texture, throttled 1/frame)
                                        if ui.is_rect_visible(rect) {
                                            let mut drew_live_thumb = false;
                                            #[cfg(target_os = "windows")]
                                            {
                                                if let Some(page_id) = self.doc.pages.get(p_idx).map(|p| p.id) {
                                                    let thumb_hash = self.compute_page_thumbnail_hash(p_idx);
                                                    let has_cached = self.page_thumbnail_cache.contains_key(&page_id);
                                                    let is_up_to_date = self
                                                        .page_thumbnail_cache
                                                        .get(&page_id)
                                                        .map(|(h, _)| *h == thumb_hash)
                                                        .unwrap_or(false);
                                                    let interactive_busy = self.active_drag.is_some()
                                                        || self.active_draw.is_some()
                                                        || self.active_crop_handle.is_some()
                                                        || self.editing_text_id.is_some()
                                                        || self.editing_table_cell.is_some();

                                                    if !is_up_to_date && (!interactive_busy || !has_cached) {
                                                        if !rendered_thumb_this_frame {
                                                            let page_max_in = (page_dim.x.max(page_dim.y) / POINTS_PER_INCH).max(0.5_f32);
                                                            let thumb_dpi = (280.0_f32 / page_max_in).clamp(16.0_f32, 96.0_f32);
                                                            if let Some((w_px, h_px, rgb)) = NativePageRasterizer::render_page_layout_to_rgb(&self.doc, p_idx, thumb_dpi) {
                                                                if w_px > 0 && h_px > 0 {
                                                                    let color_img = egui::ColorImage::from_rgb([w_px as usize, h_px as usize], &rgb);
                                                                    let tex = ctx.load_texture(
                                                                        format!("oxide_page_thumb_{}", page_id),
                                                                        color_img,
                                                                        egui::TextureOptions::LINEAR,
                                                                    );
                                                                    self.page_thumbnail_cache.insert(page_id, (thumb_hash, tex));
                                                                }
                                                            }
                                                            rendered_thumb_this_frame = true;
                                                        } else {
                                                            ctx.request_repaint();
                                                        }
                                                    }

                                                    if let Some((_, ref tex)) = self.page_thumbnail_cache.get(&page_id) {
                                                        painter.image(
                                                            tex.id(),
                                                            rect.shrink(1.0_f32),
                                                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                            egui::Color32::WHITE,
                                                        );
                                                        drew_live_thumb = true;
                                                    }
                                                }
                                            }
                                            if !drew_live_thumb {
                                                let scale_x = thumb_w / page_dim.x;
                                                let scale_y = thumb_h / page_dim.y;
                                                if let Some(pg) = self.doc.pages.get(p_idx) {
                                                    for elem in pg.elements.values() {
                                                        let layer_vis = self.doc.layers.iter().find(|l| l.id == elem.layer_id).map(|l| l.visible).unwrap_or(true);
                                                        if !elem.visible || !layer_vis { continue; }
                                                        let mini_r = egui::Rect::from_min_size(
                                                            rect.min + egui::vec2(elem.x * scale_x, elem.y * scale_y),
                                                            egui::vec2((elem.width * scale_x).max(1.5_f32), (elem.height * scale_y).max(1.5_f32)),
                                                        );
                                                        let col = match &elem.payload {
                                                            ElementPayload::TextFrame { .. } => egui::Color32::from_rgb(180, 195, 220),
                                                            ElementPayload::PictureFrame { .. } => egui::Color32::from_rgb(175, 215, 195),
                                                            ElementPayload::Table { .. } => egui::Color32::from_rgb(220, 205, 230),
                                                            ElementPayload::Shape { .. } => egui::Color32::from_rgb(215, 225, 245),
                                                        };
                                                        painter.rect_filled(mini_r, 1.0_f32, col);
                                                    }
                                                }
                                            }
                                        }
                                        if is_multi_selected && multi_sel_count > 1 {
                                            painter.rect_filled(rect, 2.0_f32, pal.accent.gamma_multiply(0.14_f32));
                                            let badge_r = egui::Rect::from_min_size(
                                                egui::pos2(rect.right() - 18.0_f32, rect.top() + 3.0_f32),
                                                egui::vec2(15.0_f32, 15.0_f32),
                                            );
                                            painter.rect_filled(badge_r, 3.0_f32, pal.accent);
                                            painter.text(
                                                badge_r.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "✓",
                                                egui::FontId::proportional(10.0_f32),
                                                egui::Color32::WHITE,
                                            );
                                        }

                                        // Active Page Left-Click Quick Actions Toolbar
                                        if is_active {
                                            ui.add_space(2.0_f32);
                                            ui.horizontal_wrapped(|ui| {
                                                if ui.button("✎ Rename").on_hover_text("Rename this page").clicked() {
                                                    page_rename_request = Some(p_idx);
                                                }
                                                if ui.button("📖 Spread").on_hover_text("Preview facing pages around this page").clicked() {
                                                    self.open_spread_preview_page(p_idx);
                                                }
                                                if ui.button("⎘ Duplicate").on_hover_text("Duplicate current page").clicked() {
                                                    page_action = Some(PagePanelAction::Duplicate(p_idx));
                                                }
                                                if ui.button("⎘ ×N").on_hover_text("Duplicate page multiple times (Multi-page dialog)").clicked() {
                                                    self.insert_page_target_idx = p_idx;
                                                    self.insert_page_count = 2;
                                                    self.insert_page_mode_duplicate = true;
                                                    self.insert_page_position_mode = 0;
                                                    self.show_insert_page_dialog = true;
                                                }
                                                if ui.button("➕ Below").on_hover_text("Insert blank page below").clicked() {
                                                    page_action = Some(PagePanelAction::AddBlankAfter(p_idx));
                                                }
                                                if total_p > 1 && ui.button("🗑 Delete").on_hover_text("Delete current page").clicked() {
                                                    page_action = Some(PagePanelAction::Delete(p_idx));
                                                }
                                            });
                                        }
                                    }).response;

                                    // Drag-and-drop reorder: paint a drop line and call page_reorder on release.
                                    let drag_hover = card_resp.dnd_hover_payload::<PageDragPayload>().is_some();
                                    let drag_drop = card_resp.dnd_release_payload::<PageDragPayload>();
                                    if drag_hover {
                                        let pointer_y = ui
                                            .ctx()
                                            .pointer_interact_pos()
                                            .or_else(|| ui.ctx().pointer_hover_pos())
                                            .map(|p| p.y)
                                            .unwrap_or(card_resp.rect.center().y);
                                        let drop_after = pointer_y > card_resp.rect.center().y;
                                        let line_y = if drop_after {
                                            card_resp.rect.bottom()
                                        } else {
                                            card_resp.rect.top()
                                        };
                                        ui.painter().line_segment(
                                            [
                                                egui::pos2(card_resp.rect.left() + 2.0_f32, line_y),
                                                egui::pos2(card_resp.rect.right() - 2.0_f32, line_y),
                                            ],
                                            egui::Stroke::new(2.5_f32, pal.accent),
                                        );
                                        if let Some(dropped) = drag_drop {
                                            let mut to = if drop_after { p_idx + 1 } else { p_idx };
                                            if dropped.from < to {
                                                to = to.saturating_sub(1);
                                            }
                                            to = to.min(total_p.saturating_sub(1));
                                            if dropped.from < total_p && dropped.from != to {
                                                page_reorder_request = Some((dropped.from, to));
                                            }
                                        }
                                    }

                                    if self.scroll_to_page_idx == Some(p_idx) {
                                        let align = if p_idx + 1 >= total_p { egui::Align::BOTTOM } else { egui::Align::Center };
                                        ui.scroll_to_rect(card_resp.rect.expand2(egui::vec2(0.0_f32, 14.0_f32)), Some(align));
                                        self.scroll_to_page_idx = None;
                                        ctx.request_repaint();
                                    }
                                    ui.add_space(6.0_f32);
                                }

                                ui.separator();
                                ui.horizontal(|ui| {
                                    if ui.button("➕ Add Blank Page").clicked() {
                                        page_action = Some(PagePanelAction::AddBlankAfter(total_p.saturating_sub(1)));
                                    }
                                    if ui.button("➕ Batch Pages...").on_hover_text("Open Insert Page Dialog to add or duplicate N pages").clicked() {
                                        self.insert_page_target_idx = self.doc.active_page_idx;
                                        self.insert_page_count = 1;
                                        self.insert_page_mode_duplicate = false;
                                        self.insert_page_position_mode = 0;
                                        self.show_insert_page_dialog = true;
                                    }
                                });

                                // Execute selected page action safely after UI pass
                                match page_action {
                                    Some(PagePanelAction::Select { idx, ctrl, shift }) => {
                                        self.select_page_with_modifiers(idx, ctrl, shift);
                                    }
                                    Some(PagePanelAction::AddBlankAfter(idx)) => {
                                        self.page_add_blank(Some(idx));
                                    }
                                    Some(PagePanelAction::AddBlankTop) => {
                                        self.page_add_blank(None);
                                    }
                                    Some(PagePanelAction::Duplicate(idx)) => {
                                        self.page_duplicate(idx);
                                    }
                                    Some(PagePanelAction::Delete(idx)) => {
                                        self.page_delete(idx);
                                    }
                                    Some(PagePanelAction::DeleteSelected) => {
                                        let to_del: Vec<usize> = self.selected_page_indices.iter().copied().collect();
                                        self.page_delete_multiple(&to_del);
                                    }
                                    Some(PagePanelAction::MoveUp(idx)) => {
                                        self.page_move_up(idx);
                                    }
                                    Some(PagePanelAction::MoveDown(idx)) => {
                                        self.page_move_down(idx);
                                    }
                                    Some(PagePanelAction::Rename(idx, label)) => {
                                        self.page_rename(idx, label);
                                    }
                                    None => {}
                                }
                                if let Some(idx) = page_rename_request {
                                    self.begin_page_rename(idx);
                                }
                                if let Some((from, to)) = page_reorder_request {
                                    self.page_reorder(from, to);
                                }
                                if self.scroll_to_page_idx.is_some() {
                                    ctx.request_repaint();
                                }
                            }
                            SidebarDeck::Layers => {
                                ui.heading(egui::RichText::new("Prepress Layers & Objects").size(13.0_f32).font(semibold_font(13.0_f32)));
                                ui.separator();
                                // Layer visibility / lock / printable toggles are undoable and mark
                                // preflight dirty; capture the layer table on input frames only.
                                let layers_before = if track_sb_edit && edit_input_this_frame {
                                    Some(self.doc.layers.clone())
                                } else {
                                    None
                                };
                                for l in &mut self.doc.layers {
                                    let is_active = l.id == self.doc.active_layer_id;
                                    ui.horizontal(|ui| {
                                        ui.checkbox(&mut l.visible, "");
                                        let (tag_rect, _) = ui.allocate_exact_size(egui::vec2(8.0_f32, 14.0_f32), egui::Sense::hover());
                                        ui.painter().rect_filled(tag_rect, 1.0_f32, egui::Color32::from_rgba_premultiplied(l.color_tag[0], l.color_tag[1], l.color_tag[2], l.color_tag[3]));
                                        if ui.selectable_label(is_active, &l.name).clicked() {
                                            self.doc.active_layer_id = l.id;
                                        }
                                        if ui.button(if l.locked { "🔒" } else { "🔓" }).on_hover_text("Lock/Unlock Layer").clicked() {
                                            l.locked = !l.locked;
                                        }
                                        if ui.selectable_label(l.printable, if l.printable { "🖨" } else { "⊘" })
                                            .on_hover_text(if l.printable { "Printable Layer (Included in Print & PDF)" } else { "Non-Printable Layer (Screen Only)" })
                                            .clicked()
                                        {
                                            l.printable = !l.printable;
                                        }
                                    });
                                }
                                if let Some(before) = layers_before {
                                    if document_layers_changed(&before, &self.doc.layers) {
                                        self.push_layers_pre_edit_undo(before);
                                    }
                                }
                                ui.add_space(8.0_f32);
                                ui.separator();
                                ui.label(egui::RichText::new("Objects on Active Page:").font(semibold_font(11.5_f32)));
                                let mut toggle_lock_id = None;
                                let mut sel_elem_id = None;
                                {
                                    let page = if self.doc.editing_master_page { &self.doc.master_page } else { &self.doc.pages[self.doc.active_page_idx] };
                                    for (&id, elem) in page.elements.iter().rev() {
                                        let is_sel = self.selected_id == Some(id);
                                        ui.horizontal(|ui| {
                                            if ui.button(if elem.locked { "🔒" } else { "🔓" }).on_hover_text("Lock/Unlock Object (Lock background images to prevent accidental drag)").clicked() {
                                                toggle_lock_id = Some(id);
                                            }
                                            if ui.selectable_label(is_sel, &elem.name).clicked() {
                                                sel_elem_id = Some(id);
                                            }
                                        });
                                    }
                                }
                                if let Some(id) = sel_elem_id {
                                    if self.selected_id != Some(id) {
                                        self.editing_text_id = None;
                                        self.editing_table_cell = None;
                                        self.clear_transient_modes();
                                    }
                                    self.select_single(Some(id));
                                }
                                if let Some(id) = toggle_lock_id {
                                    self.snapshot_for_undo();
                                    let mut notify_msg = None;
                                    let mut now_locked = false;
                                    let page = if self.doc.editing_master_page { &mut self.doc.master_page } else { &mut self.doc.pages[self.doc.active_page_idx] };
                                    if let Some(elem) = page.elements.get_mut(&id) {
                                        elem.locked = !elem.locked;
                                        now_locked = elem.locked;
                                        notify_msg = Some(if elem.locked { format!("Locked '{}'", elem.name) } else { format!("Unlocked '{}'", elem.name) });
                                    }
                                    if now_locked && self.selected_id == Some(id) {
                                        self.editing_text_id = None;
                                        self.editing_table_cell = None;
                                        self.clear_transient_modes();
                                    }
                                    if let Some(msg) = notify_msg {
                                        self.notify(msg);
                                    }
                                }
                            }
                            SidebarDeck::Preflight => {
                                self.run_preflight_if_dirty();
                                ui.horizontal(|ui| {
                                    ui.heading(egui::RichText::new("Commercial Preflight & Print").size(13.0_f32).font(semibold_font(13.0_f32)));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.button("🔄 Audit").on_hover_text("Re-run preflight checks").clicked() {
                                            self.preflight_issues = PreflightEngine::audit(&self.doc);
                                        }
                                    });
                                });
                                ui.separator();
                                let mut jump_to_issue: Option<(usize, Option<ElementId>, String, bool)> = None;
                                if self.preflight_issues.is_empty() {
                                    ui.label(egui::RichText::new("✓ No issues found by the current preflight checks (overset, image DPI/availability, bleed, hairlines).").color(egui::Color32::from_rgb(30, 160, 50)));
                                } else {
                                    for issue in &self.preflight_issues {
                                        let col = match issue.severity {
                                            PreflightSeverity::Error => egui::Color32::from_rgb(220, 45, 45),
                                            PreflightSeverity::Warning => egui::Color32::from_rgb(210, 130, 15),
                                            PreflightSeverity::Info => pal.accent,
                                        };
                                        let badge = match issue.severity {
                                            PreflightSeverity::Error => "✖",
                                            PreflightSeverity::Warning => "⚠",
                                            PreflightSeverity::Info => "ℹ",
                                        };
                                        let page_tag = if issue.is_master {
                                            // Master text overset is reported per real page (tokens like
                                            // {#serial} can fit early pages but overflow later ones);
                                            // non-text master issues are reported once at page 1.
                                            format!("Master · P{}", issue.page_index + 1)
                                        } else {
                                            format!("P{}", issue.page_index + 1)
                                        };
                                        let label = format!("{} [{}] {}", badge, page_tag, issue.title);
                                        if ui.selectable_label(false, egui::RichText::new(label).color(col).font(semibold_font(11.0_f32)))
                                            .on_hover_text(&issue.detail)
                                            .clicked()
                                        {
                                            jump_to_issue = Some((issue.page_index, issue.element_id, issue.detail.clone(), issue.is_master));
                                        }
                                        ui.label(egui::RichText::new(&issue.detail).size(10.0_f32).color(pal.text_muted));
                                    }
                                }
                                if let Some((p_idx, elem_id, detail, is_master)) = jump_to_issue {
                                    if is_master {
                                        // Master-page issues live on the master page; switch into master
                                        // view ON the reported page so canvas token expansion (e.g.
                                        // {#serial}/CSV) matches the page where the issue occurred.
                                        if p_idx < self.doc.pages.len() {
                                            self.doc.active_page_idx = p_idx;
                                        }
                                        self.doc.editing_master_page = true;
                                        self.select_single(elem_id);
                                        self.editing_text_id = None;
                                        self.editing_table_cell = None;
                                        self.eyedropper_page_buffer = None;
                                        self.clear_transient_modes();
                                        self.notify(detail);
                                    } else if p_idx < self.doc.pages.len() {
                                        self.doc.active_page_idx = p_idx;
                                        self.doc.editing_master_page = false;
                                        self.select_single(elem_id);
                                        self.editing_text_id = None;
                                        self.editing_table_cell = None;
                                        self.eyedropper_page_buffer = None;
                                        self.clear_transient_modes();
                                        self.notify(detail);
                                    }
                                }
                                ui.separator();
                                ui.checkbox(&mut self.export_crop_marks, "Include Commercial Crop & Bleed Marks");
                                ui.add_space(4.0_f32);
                                if ui
                                    .add_enabled(!job_active, egui::Button::new("📑 Export PDF (Single Pages)"))
                                    .on_hover_text("Exports every page 1:1 as a PDF via a background job. In One Page per Sheet layout the print range applies; in N-up/Booklet layouts all document pages are exported. Quality/vector options come from Print Setup.")
                                    .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                    .clicked()
                                {
                                    self.export_single_pages_pdf_to_file(true);
                                }

                                ui.add_space(6.0_f32);
                                ui.separator();
                                let is_booklet_deck = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
                                ui.heading(egui::RichText::new(if is_booklet_deck { "Booklet Imposition (2-Up Sides)" } else { "Multi-Up Tiled Imposition" }).size(12.0_f32).font(semibold_font(12.0_f32)).color(pal.accent));
                                let grid_summary = self.print_setup_settings.calculate_grid(&self.doc);
                                ui.label(egui::RichText::new(format!("Sheet: {}", self.print_setup_settings.target_paper.label())).font(semibold_font(11.0_f32)));
                                if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
                                    ui.label(format!("Booklet: 2 pages per side — {} side(s) total", grid_summary.total_sheets));
                                } else {
                                    ui.label(format!("Fitted Grid: {} × {} = {} tiles/sheet", grid_summary.cols, grid_summary.rows, grid_summary.tiles_per_sheet));
                                }
                                let mode_str = match self.print_setup_settings.layout_mode {
                                    PrintLayoutMode::OnePagePerSheet => "One page per sheet",
                                    PrintLayoutMode::MultipleCopiesPerSheet => "Multiple copies of single page",
                                    PrintLayoutMode::MultiplePagesPerSheet => "Multiple pages per sheet (N-Up)",
                                    PrintLayoutMode::Booklet => "Saddle-stitch booklet (2-up sides; print duplex)",
                                };
                                ui.label(format!("Mode: {}", mode_str));
                                ui.add_space(4.0_f32);
                                if ui.button("📐 Open Print Setup & Layout Window...").clicked() {
                                    self.open_print_setup_dialog();
                                }
                                let range_check = self.print_setup_settings.validate_page_range(grid_summary.total_sheets);
                                let tiled_export_label = if is_booklet_deck { "📑 Export Booklet PDF" } else { "📑 Export Tiled PDF" };
                                let print_sheets_label = if is_booklet_deck { "🖨 Print Sides" } else { "🖨 Print Sheets" };
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(!job_active, egui::Button::new(tiled_export_label))
                                        .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                        .clicked()
                                    {
                                        match &range_check {
                                            Ok(_) => self.export_nup_pdf_to_file(),
                                            Err(err) => self.notify(format!("Cannot export: {}", err)),
                                        }
                                    }
                                    if ui
                                        .add_enabled(!job_active, egui::Button::new(print_sheets_label))
                                        .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                        .clicked()
                                    {
                                        match &range_check {
                                            Ok(_) => self.print_nup_document(),
                                            Err(err) => self.notify(format!("Cannot print: {}", err)),
                                        }
                                    }
                                });
                            }
                        }
                    });
                });
        }

        // Settle sidebar edits: one pre-edit snapshot per typing/drag session, never per frame.
        // Independent multi-selections propagate the primary edit and undo all selected elements.
        if let Some(edit) = sb_undo {
            let propagate = edit.selected_before.is_some();
            self.settle_inspector_edit(ctx, edit, propagate);
        }
        if clear_editing_text_id {
            self.editing_text_id = None;
        }
        if let Some((lid, now_locked)) = sb_lock_changed {
            self.snapshot_for_undo();
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&lid) {
                elem.locked = now_locked;
            }
            if now_locked {
                self.editing_text_id = None;
                self.editing_table_cell = None;
                self.clear_transient_modes();
                self.notify("Locked Object (Cannot be accidentally dragged)");
            } else {
                self.notify("Unlocked Object");
            }
        }
        if sb_choose_image {
            self.choose_image_for_selected();
        }
        if sb_reset_crop {
            self.reset_selected_crop();
        }
        match sb_table_action {
            Some(DtpAction::AddTableRow) => self.table_add_row(),
            Some(DtpAction::DelTableRow) => self.table_remove_row(),
            Some(DtpAction::AddTableCol) => self.table_add_col(),
            Some(DtpAction::DelTableCol) => self.table_remove_col(),
            _ => {}
        }

        if let Some(fam) = sb_font_to_load {
            self.ensure_font_loaded(ctx, &fam);
            self.notify(format!("Applied Font: {}", fam));
            ctx.request_repaint();
        }

        if let Some((target, msg)) = sb_eyedropper_target {
            self.eyedropper_target = Some(target);
            self.active_tool = ToolKind::Eyedropper;
            self.eyedropper_page_buffer = None;
            self.notify(msg);
            ctx.request_repaint();
        }

        // --------------------------------------------------------------------
        // INKSCAPE-INSPIRED BOTTOM QUICK COLOR PALETTE BAR
        // --------------------------------------------------------------------
        egui::TopBottomPanel::bottom("inkscape_color_palette_bar").exact_height(26.0_f32).show(ctx, |ui| {
            if modal_open {
                ui.set_enabled(false);
            }
            ui.horizontal_centered(|ui| {
                // Leftmost X button: Left click = No Fill, Right click = No Border
                let (r_x, resp_x) = ui.allocate_exact_size(egui::vec2(22.0_f32, 18.0_f32), egui::Sense::click());
                let x_hover = resp_x.hovered();
                ui.painter().rect_filled(r_x, 2.0_f32, if x_hover { egui::Color32::from_rgb(240, 240, 240) } else { egui::Color32::WHITE });
                ui.painter().rect_stroke(r_x, 2.0_f32, egui::Stroke::new(1.0_f32, egui::Color32::RED));
                ui.painter().text(r_x.center(), egui::Align2::CENTER_CENTER, "✕", egui::FontId::monospace(12.0_f32), egui::Color32::RED);
                if resp_x.clicked() {
                    self.set_selected_fill(FillStyle::None);
                }
                if resp_x.secondary_clicked() {
                    self.set_selected_stroke_width(0.0_f32);
                }
                resp_x.on_hover_text("Left-click: Clear Fill | Right-click: Clear Border / Text Outline");

                ui.separator();

                let has_selection = !self.selected_ids.is_empty() || self.selected_id.is_some();

                // Active Fill Color Swatch & Color Picker (Auto-applies to selected element)
                ui.label(egui::RichText::new("Fill:").size(10.5_f32).font(semibold_font(10.5_f32)));
                let mut pick_fill = egui::Color32::from_rgba_premultiplied(self.active_fill_color[0], self.active_fill_color[1], self.active_fill_color[2], self.active_fill_color[3]);
                let fill_btn = egui::color_picker::color_edit_button_srgba(ui, &mut pick_fill, egui::color_picker::Alpha::Opaque).on_hover_text("Choose Fill Color (Auto-applies to selection)");
                if fill_btn.clicked() && has_selection {
                    self.snapshot_for_undo();
                }
                if fill_btn.changed() {
                    let rgba = [pick_fill.r(), pick_fill.g(), pick_fill.b(), pick_fill.a()];
                    self.active_fill_color = rgba;
                    if has_selection {
                        self.set_selected_color(rgba, false);
                    }
                }

                ui.separator();

                // Active Outline / Border Color Swatch & Color Picker (Auto-applies to selected element)
                ui.label(egui::RichText::new("Outline:").size(10.5_f32).font(semibold_font(10.5_f32)));
                let mut pick_stroke = egui::Color32::from_rgba_premultiplied(self.active_stroke_color[0], self.active_stroke_color[1], self.active_stroke_color[2], self.active_stroke_color[3]);
                let stroke_btn = egui::color_picker::color_edit_button_srgba(ui, &mut pick_stroke, egui::color_picker::Alpha::Opaque).on_hover_text("Choose Outline Color (Auto-applies to selection)");
                if stroke_btn.clicked() && has_selection {
                    self.snapshot_for_undo();
                }
                if stroke_btn.changed() {
                    let rgba = [pick_stroke.r(), pick_stroke.g(), pick_stroke.b(), pick_stroke.a()];
                    self.active_stroke_color = rgba;
                    if has_selection {
                        self.set_selected_color(rgba, true);
                    }
                }

                ui.separator();

                if !self.recent_colors.is_empty() {
                    ui.separator();
                    ui.label(egui::RichText::new("Recent:").size(10.0_f32));
                    let mut recent_action = None;
                    let recent_list = self.recent_colors.clone();
                    for &rc in &recent_list {
                        let (r_rc, resp_rc) = ui.allocate_exact_size(egui::vec2(16.0_f32, 16.0_f32), egui::Sense::click());
                        let col = egui::Color32::from_rgba_premultiplied(rc[0], rc[1], rc[2], rc[3]);
                        ui.painter().rect_filled(r_rc, 2.0_f32, col);
                        ui.painter().rect_stroke(r_rc, 2.0_f32, egui::Stroke::new(1.0_f32, egui::Color32::from_black_alpha(50)));
                        if resp_rc.clicked() {
                            recent_action = Some((rc, ui.input(|i| i.modifiers.shift), false));
                        }
                        if resp_rc.secondary_clicked() {
                            recent_action = Some((rc, true, true));
                        }
                        resp_rc.on_hover_text(format!("#{:02X}{:02X}{:02X} (Left: Fill, Right/Shift: Outline)", rc[0], rc[1], rc[2]));
                    }
                    if let Some((rc, is_stroke, is_sec)) = recent_action {
                        if is_sec {
                            self.active_stroke_color = rc;
                        } else {
                            self.active_fill_color = rc;
                        }
                        if has_selection {
                            self.snapshot_for_undo();
                        }
                        self.set_selected_color(rc, is_stroke);
                    }
                }

                ui.separator();

                egui::ScrollArea::horizontal().show(ui, |ui| {
                    for &sw in INKSCAPE_PALETTE.iter() {
                        let (r_sw, resp_sw) = ui.allocate_exact_size(egui::vec2(16.0_f32, 16.0_f32), egui::Sense::click());
                        let col = egui::Color32::from_rgba_premultiplied(sw[0], sw[1], sw[2], sw[3]);
                        ui.painter().rect_filled(r_sw, 1.0_f32, col);
                        ui.painter().rect_stroke(r_sw, 1.0_f32, egui::Stroke::new(0.5_f32, egui::Color32::from_black_alpha(40)));

                        if resp_sw.clicked() {
                            if has_selection {
                                self.snapshot_for_undo();
                            }
                            if ui.input(|i| i.modifiers.shift) {
                                self.active_stroke_color = sw;
                                self.set_selected_color(sw, true);
                            } else {
                                self.active_fill_color = sw;
                                self.set_selected_color(sw, false);
                            }
                        }
                        if resp_sw.secondary_clicked() {
                            if has_selection {
                                self.snapshot_for_undo();
                            }
                            self.active_stroke_color = sw;
                            self.set_selected_color(sw, true);
                        }
                        resp_sw.on_hover_text("Left-click: Set Fill / Text Color | Right-click or Shift-click: Set Border / Text Outline Color");
                    }
                });
            });
        });

        // --------------------------------------------------------------------
        // BOTTOM STATUS BAR (LibreOffice Draw Figure 4 & Figure 17 Standard)
        // --------------------------------------------------------------------
        egui::TopBottomPanel::bottom("bottom_status_bar")
            .exact_height(24.0_f32)
            .show(ctx, |ui| {
                if modal_open {
                    ui.set_enabled(false);
                }
                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Page {} of {}",
                            self.doc.active_page_idx + 1,
                            self.doc.pages.len()
                        ))
                        .size(11.0_f32),
                    );
                    ui.separator();

                    if let Some(msg) = &self.status_notification {
                        if msg.1.elapsed().as_secs_f32() < 4.0_f32 {
                            ui.label(
                                egui::RichText::new(&msg.0)
                                    .size(11.0_f32)
                                    .color(pal.accent)
                                    .font(semibold_font(11.0_f32)),
                            );
                            ui.separator();
                        }
                    }

                    let u = self.doc.unit_system;
                    ui.label(
                        egui::RichText::new(format!(
                            "Cursor: X: {}  Y: {}",
                            u.format(self.mouse_doc_pos.x),
                            u.format(self.mouse_doc_pos.y)
                        ))
                        .size(11.0_f32)
                        .color(pal.text_muted),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Inches, "in");
                        ui.selectable_value(
                            &mut self.doc.unit_system,
                            UnitSystem::Millimeters,
                            "mm",
                        );
                        ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Points, "pt");

                        ui.separator();
                        let pct = (self.viewport.zoom * 100.0_f32).round() as u32;
                        ui.label(
                            egui::RichText::new(format!("{}%", pct))
                                .size(11.0_f32)
                                .font(semibold_font(11.0_f32)),
                        );
                        if ui.button("+").clicked() {
                            self.viewport.zoom =
                                (self.viewport.zoom * 1.15_f32).clamp(0.15_f32, 6.0_f32);
                        }
                        ui.add(
                            egui::Slider::new(&mut self.viewport.zoom, 0.2_f32..=4.0_f32)
                                .show_value(false),
                        );
                        if ui.button("-").clicked() {
                            self.viewport.zoom =
                                (self.viewport.zoom * 0.85_f32).clamp(0.15_f32, 6.0_f32);
                        }

                        ui.separator();
                        if ui
                            .button("⛶ Fit Page")
                            .on_hover_text("Fit page into window (Ctrl+0)")
                            .clicked()
                        {
                            self.first_frame_fit = true;
                        }
                    });
                });
            });

        // --------------------------------------------------------------------
        // CENTRAL PASTEBOARD VIEWPORT & INTERACTIVE CANVAS
        // --------------------------------------------------------------------
        egui::CentralPanel::default().show(ctx, |ui| {
            if modal_open {
                ui.set_enabled(false);
            }
            self.render_pasteboard(ui);
        });

        // Always-present modal backdrop (painted only while a dialog/prompt is open). It is added
        // before any dialog so egui's Middle-layer ordering always keeps dialogs above the dimmer.
        draw_modal_backdrop(ctx, modal_open);

        // Modal Dialogs
        if self.show_page_number_dialog {
            let mut open = true;
            // Snapshot page-numbering changes once per typing/drag session (pre/post compare).
            let pn_before = if edit_input_this_frame {
                Some(self.doc.page_numbering)
            } else {
                None
            };
            let mut insert_page_token = false;
            egui::Window::new("Page & Serial Number Format")
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(300.0_f32)
                .show(ctx, |ui| {
                    ui.label("Number Format:");
                    let mut cur_fmt = self.doc.page_numbering.format;
                    egui::ComboBox::from_id_source("dlg_page_num_fmt")
                        .selected_text(cur_fmt.label())
                        .show_ui(ui, |ui| {
                            let fmts = [
                                PageNumberFormat::Decimal,
                                PageNumberFormat::ZeroPadded2,
                                PageNumberFormat::ZeroPadded3,
                                PageNumberFormat::ZeroPadded4,
                                PageNumberFormat::ZeroPadded5,
                                PageNumberFormat::RomanLower,
                                PageNumberFormat::RomanUpper,
                                PageNumberFormat::AlphaUpper,
                            ];
                            for f in fmts {
                                if ui.selectable_value(&mut cur_fmt, f, f.label()).clicked() {
                                    self.doc.page_numbering.format = cur_fmt;
                                }
                            }
                        });

                    ui.add_space(4.0_f32);
                    ui.horizontal(|ui| {
                        ui.label("Start numbering at:");
                        ui.add(
                            egui::DragValue::new(&mut self.doc.page_numbering.start_number)
                                .clamp_range(1..=100_000),
                        );
                    });
                    ui.checkbox(
                        &mut self.doc.page_numbering.show_on_first_page,
                        "Show on first page",
                    );

                    ui.separator();
                    if ui.button("Insert in Selected Frame").clicked() {
                        insert_page_token = true;
                    }
                });
            if !open {
                self.show_page_number_dialog = false;
            }
            if let Some(before) = pn_before {
                if self.doc.page_numbering != before {
                    let key = EditSessionKey {
                        tab: self.active_tab_idx,
                        master: false,
                        page_id: 0,
                        elem_id: EDIT_KEY_PAGE_NUMBERING,
                    };
                    if edit_session_should_snapshot(ctx, key) {
                        self.push_page_numbering_pre_edit_undo(before);
                    }
                    // Page tokens affect overset/preflight on every continuing edit frame, not
                    // only the frame that opens the undo session.
                    self.preflight_dirty = true;
                }
            }
            if insert_page_token {
                let mut did_append = false;
                if let Some(id) = self.selected_id {
                    let master = self.doc.editing_master_page;
                    let page_idx = self.doc.active_page_idx;
                    let is_text_frame = if master {
                        self.doc.master_page.elements.get(&id)
                    } else {
                        self.doc
                            .pages
                            .get(page_idx)
                            .and_then(|p| p.elements.get(&id))
                    }
                    .map(|elem| matches!(elem.payload, ElementPayload::TextFrame { .. }))
                    .unwrap_or(false);
                    if is_text_frame {
                        self.snapshot_for_undo();
                        let page = if master {
                            &mut self.doc.master_page
                        } else if let Some(p) = self.doc.pages.get_mut(page_idx) {
                            p
                        } else {
                            &mut self.doc.master_page
                        };
                        if let Some(elem) = page.elements.get_mut(&id) {
                            if let ElementPayload::TextFrame { text, .. } = &mut elem.payload {
                                text.push_str("{#page}");
                                did_append = true;
                            }
                        }
                    }
                }
                self.notify(if did_append {
                    "Appended {#page} tag"
                } else {
                    "Select a Text Frame to insert {#page}"
                });
            }
        }

        // Microsoft Publisher-Style "Insert Page / Duplicate Page" Dialog
        if self.show_insert_page_dialog {
            let mut open = true;
            let total_p = self.doc.pages.len();
            egui::Window::new("Insert Pages & Duplicate Pages")
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(360.0_f32)
                .show(ctx, |ui| {
                    ui.add_space(2.0_f32);
                    ui.label(
                        egui::RichText::new("Number of new pages:").font(semibold_font(12.0_f32)),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Count:");
                        ui.add(
                            egui::DragValue::new(&mut self.insert_page_count)
                                .clamp_range(1..=100)
                                .speed(0.25),
                        );
                        if ui.button("+1").clicked() {
                            self.insert_page_count = (self.insert_page_count + 1).min(100);
                        }
                        if ui.button("+5").clicked() {
                            self.insert_page_count = (self.insert_page_count + 5).min(100);
                        }
                        if ui.button("+10").clicked() {
                            self.insert_page_count = (self.insert_page_count + 10).min(100);
                        }
                    });

                    ui.separator();
                    ui.label(egui::RichText::new("Options:").font(semibold_font(12.0_f32)));
                    ui.radio_value(
                        &mut self.insert_page_mode_duplicate,
                        false,
                        "📄 Insert blank pages",
                    );
                    ui.radio_value(
                        &mut self.insert_page_mode_duplicate,
                        true,
                        format!(
                            "⎘ Duplicate all objects from Page {}",
                            self.insert_page_target_idx + 1
                        ),
                    );

                    ui.separator();
                    ui.label(egui::RichText::new("Position:").font(semibold_font(12.0_f32)));
                    ui.radio_value(
                        &mut self.insert_page_position_mode,
                        0,
                        format!(
                            "After current page (Page {})",
                            self.insert_page_target_idx + 1
                        ),
                    );
                    ui.radio_value(
                        &mut self.insert_page_position_mode,
                        1,
                        format!(
                            "Before current page (Page {})",
                            self.insert_page_target_idx + 1
                        ),
                    );
                    ui.radio_value(
                        &mut self.insert_page_position_mode,
                        2,
                        "At end of publication",
                    );

                    if total_p > 1 {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("Reference Page:");
                            egui::ComboBox::from_id_source("insert_page_ref_combo")
                                .selected_text(format!("Page {}", self.insert_page_target_idx + 1))
                                .show_ui(ui, |ui| {
                                    for idx in 0..total_p {
                                        let lbl = self
                                            .doc
                                            .pages
                                            .get(idx)
                                            .map(|p| p.label.clone())
                                            .unwrap_or_else(|| format!("Page {}", idx + 1));
                                        ui.selectable_value(
                                            &mut self.insert_page_target_idx,
                                            idx,
                                            format!("{}: {}", idx + 1, lbl),
                                        );
                                    }
                                });
                        });
                    }

                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .button(egui::RichText::new("✔ OK").font(semibold_font(12.0_f32)))
                            .clicked()
                        {
                            if self.insert_page_mode_duplicate {
                                self.page_duplicate_batch(
                                    self.insert_page_count,
                                    self.insert_page_position_mode,
                                    self.insert_page_target_idx,
                                );
                            } else {
                                self.page_add_batch(
                                    self.insert_page_count,
                                    self.insert_page_position_mode,
                                    self.insert_page_target_idx,
                                );
                            }
                            self.show_insert_page_dialog = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_insert_page_dialog = false;
                        }
                    });
                });
            if !open {
                self.show_insert_page_dialog = false;
            }
        }

        if self.show_print_setup_dialog {
            let mut open = true;
            let u = self.doc.unit_system;
            let grid = self.print_setup_settings.calculate_grid(&self.doc);
            self.print_preview_sheet_idx = self
                .print_preview_sheet_idx
                .min(grid.total_sheets.saturating_sub(1));

            egui::Window::new("Print & Multi-Up Layout Setup")
                .open(&mut open)
                .resizable(true)
                .collapsible(false)
                .default_size([960.0_f32, 540.0_f32])
                .min_size([800.0_f32, 460.0_f32])
                .show(ctx, |ui| {
                    // Capture the dialog's available height before entering the horizontal row:
                    // inside a horizontal layout `available_height()` is only one row tall, which
                    // previously collapsed the left scroll viewport to ~64 px and hid every control
                    // below the Print/Copies tile.
                    let dialog_h = ui.available_height();
                    ui.horizontal(|ui| {
                        // --------------------------------------------------------------------
                        // LEFT SIDEBAR: scrollable Publisher Print Pane (v1.3 adds PDF/Booklet
                        // options; the scroll area keeps Print/Export/Close reachable at any window height).
                        // --------------------------------------------------------------------
                        let left_w = 310.0_f32;
                        let left_h = (dialog_h - 4.0_f32).clamp(280.0_f32, 2000.0_f32);
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, left_h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                            ui.set_width(left_w);
                            ui.set_min_width(left_w);
                            ui.set_max_width(left_w);
                            let left_scroll_h = left_h;
                            egui::ScrollArea::vertical()
                                .id_source("pub_print_setup_left_scroll")
                                .max_height(left_scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                            ui.set_width(left_w - 14.0_f32);

                            // 1. Large Publisher Print Tile & Copies
                            ui.horizontal(|ui| {
                                let print_btn = egui::Button::new(
                                    egui::RichText::new("🖨\nPrint").size(13.0_f32).font(semibold_font(13.0_f32))
                                ).min_size(egui::vec2(68.0_f32, 50.0_f32));
                                if ui
                                    .add_enabled(!job_active, print_btn)
                                    .on_hover_text("Send publication to printer using current layout options (async spool job; range applies to pages/sides)")
                                    .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                    .clicked()
                                {
                                    match self.print_setup_settings.validate_page_range(grid.total_sheets) {
                                        Ok(_) => self.print_nup_document(),
                                        Err(err) => self.notify(format!("Cannot print: {}", err)),
                                    }
                                }

                                ui.add_space(8.0_f32);
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new("Copies of print job:").size(11.5_f32));
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(&mut self.print_setup_settings.print_job_copies).clamp_range(1..=999).speed(1));
                                        let fill = grid.tiles_per_sheet;
                                        if ui.button(format!("Fit ({})", fill)).on_hover_text(format!("Set {} tiles to fill sheet", fill)).clicked() {
                                            self.print_setup_settings.copies_count = fill;
                                        }
                                    });
                                });
                            });

                            ui.add_space(6.0_f32);
                            ui.separator();
                            ui.add_space(4.0_f32);

                            // 2. Printer Selection Section
                            ui.label(egui::RichText::new("Printer").size(12.0_f32).font(semibold_font(12.0_f32)).color(pal.text_main));
                            ui.group(|ui| {
                                ui.set_width(left_w - 20.0_f32);
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("🖨").size(16.0_f32).color(pal.accent));
                                    ui.vertical(|ui| {
                                        ui.label(egui::RichText::new("Default System Printer").font(semibold_font(11.5_f32)));
                                        ui.label(egui::RichText::new("Ready (Standard Windows Spooler)").size(10.0_f32).color(pal.text_muted));
                                    });
                                });
                            });

                            ui.add_space(6.0_f32);
                            ui.separator();
                            ui.add_space(4.0_f32);

                            // 3. Settings Section
                            ui.label(egui::RichText::new("Settings").size(12.0_f32).font(semibold_font(12.0_f32)).color(pal.text_main));

                            // 3a. Sheets / Pages to Print Dropdown (Interactive Range Controls)
                            let total_units = grid.total_sheets;
                            let is_one_page_mode = self.print_setup_settings.layout_mode == PrintLayoutMode::OnePagePerSheet;
                            let is_booklet = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
                            let unit_name = if is_one_page_mode { "Pages" } else if is_booklet { "Sides" } else { "Sheets" };
                            let unit_name_sing = if is_one_page_mode { "Page" } else if is_booklet { "Side" } else { "Sheet" };

                            let range_combo_title = if self.print_setup_settings.print_all_pages {
                                format!("Print All {} (All {} {})", unit_name, total_units, unit_name.to_lowercase())
                            } else {
                                format!("Custom {} Range", unit_name_sing)
                            };

                            egui::ComboBox::from_id_source("pub_print_range_cb")
                                .selected_text(range_combo_title)
                                .width(left_w - 20.0_f32)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(self.print_setup_settings.print_all_pages, format!("Print All {} (All {} {})", unit_name, total_units, unit_name.to_lowercase())).clicked() {
                                        self.print_setup_settings.print_all_pages = true;
                                    }
                                    if ui.selectable_label(!self.print_setup_settings.print_all_pages, format!("Custom {} Range (e.g. 1-5, 8, 11-{})", unit_name_sing, total_units)).clicked() {
                                        self.print_setup_settings.print_all_pages = false;
                                        // Default the range only on this explicit switch; never refill from the render path.
                                        if self.print_setup_settings.page_range_text.trim().is_empty() {
                                            self.print_setup_settings.page_range_text = format!("1-{}", total_units.max(1));
                                        }
                                    }
                                    if ui.selectable_label(false, format!("Current Previewed {} ({} {})", unit_name_sing, unit_name_sing, self.print_preview_sheet_idx + 1)).clicked() {
                                        self.print_setup_settings.print_all_pages = false;
                                        self.print_setup_settings.page_range_text = format!("{}", self.print_preview_sheet_idx.saturating_add(1));
                                    }
                                });

                            if !self.print_setup_settings.print_all_pages {
                                ui.add_space(2.0_f32);
                                ui.horizontal(|ui| {
                                    ui.label(format!("{}:", unit_name));
                                    ui.add(egui::TextEdit::singleline(&mut self.print_setup_settings.page_range_text).desired_width(110.0_f32))
                                        .on_hover_text(format!("Enter specific {} or ranges, e.g. 1-5, 8, 11-{}", unit_name.to_lowercase(), total_units));
                                    let range_result = self.print_setup_settings.validate_page_range(total_units);
                                    let (count_label, err) = range_status_label(&range_result, total_units, unit_name);
                                    let color = if err.is_some() {
                                        egui::Color32::from_rgb(200, 40, 40)
                                    } else {
                                        pal.accent
                                    };
                                    ui.label(egui::RichText::new(count_label).size(10.5_f32).color(color).font(semibold_font(10.5_f32)));
                                });
                                let range_result = self.print_setup_settings.validate_page_range(total_units);
                                if let Err(err) = range_result {
                                    ui.label(egui::RichText::new(format!("⚠ {}", err)).size(10.5_f32).color(egui::Color32::from_rgb(200, 40, 40)));
                                }
                            }
                            if is_booklet {
                                ui.label(
                                    egui::RichText::new("Scope: All sides / Custom side range / Current previewed side — used by Print, Export Booklet PDF and N-up export. Each output side is one page; print duplex and fold along the spine.")
                                        .size(10.0_f32)
                                        .color(pal.text_muted),
                                );
                            } else {
                                ui.label(
                                    egui::RichText::new(if is_one_page_mode {
                                        "Scope: All pages / Custom page range / Current previewed page — used by Print and PDF export."
                                    } else {
                                        "Scope: All sheets / Custom sheet range / Current previewed sheet — used by Print and PDF export."
                                    })
                                    .size(10.0_f32)
                                    .color(pal.text_muted),
                                );
                            }

                            ui.add_space(3.0_f32);
                            ui.horizontal(|ui| {
                                ui.label("Resolution:");
                                let is_300 = self.print_setup_settings.print_dpi <= 300.0_f32;
                                if ui.selectable_label(is_300, "300 DPI (Fast Press)").on_hover_text("Standard 300 DPI commercial press quality: 4x faster rendering, 75% less memory").clicked() {
                                    self.print_setup_settings.print_dpi = 300.0_f32;
                                }
                                if ui.selectable_label(!is_300, "600 DPI (Ultra)").on_hover_text("600 DPI ultra-high resolution output for fine lines and small micro-text").clicked() {
                                    self.print_setup_settings.print_dpi = 600.0_f32;
                                }
                            });

                            ui.add_space(2.0_f32);
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut self.print_setup_settings.mirror_image, "⇄ Mirror Output (Decals / Heat Transfer)")
                                    .on_hover_text("Horizontally flip sheets during rasterization so stickers adhere to inside vehicle glass or for heat transfer / sublimation paper");
                            });

                            ui.add_space(3.0_f32);
                            // PDF export options (single-page + N-up/booklet exporters read these from PrintSetupSettings).
                            ui.horizontal(|ui| {
                                ui.label("PDF image quality:");
                                egui::ComboBox::from_id_source("pub_print_pdf_quality_cb")
                                    .selected_text(pdf_quality_label(self.print_setup_settings.pdf_jpeg_quality))
                                    .width(170.0_f32)
                                    .show_ui(ui, |ui| {
                                        for q in [
                                            PdfJpegQuality::Auto,
                                            PdfJpegQuality::Compact,
                                            PdfJpegQuality::High,
                                            PdfJpegQuality::Maximum,
                                        ] {
                                            ui.selectable_value(
                                                &mut self.print_setup_settings.pdf_jpeg_quality,
                                                q,
                                                pdf_quality_label(q),
                                            );
                                        }
                                    });
                            });
                            ui.checkbox(
                                &mut self.print_setup_settings.pdf_vector,
                                "Vector PDF (experimental)",
                            )
                            .on_hover_text("Uses the vector PDF builder even on Windows. Experimental: complex effects may still rasterize. Applies to PDF exports, not to printer output.");
                            ui.label(
                                egui::RichText::new("PDF options apply to single-page, N-up and booklet exports. Printing always uses the selected DPI.")
                                    .size(10.0_f32)
                                    .color(pal.text_muted),
                            );

                            ui.add_space(4.0_f32);

                            // 3b. Imposition Layout Option Dropdown (Microsoft Publisher Standard)
                            let layout_mode_name = match self.print_setup_settings.layout_mode {
                                PrintLayoutMode::MultiplePagesPerSheet => "Multiple pages per sheet",
                                PrintLayoutMode::MultipleCopiesPerSheet => "Multiple copies per sheet",
                                PrintLayoutMode::OnePagePerSheet => "One page per sheet",
                                PrintLayoutMode::Booklet => "Saddle-stitch booklet (2-up sides; duplex)",
                            };

                            egui::ComboBox::from_id_source("pub_print_layout_mode_cb")
                                .selected_text(layout_mode_name)
                                .width(left_w - 20.0_f32)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(self.print_setup_settings.layout_mode == PrintLayoutMode::MultipleCopiesPerSheet, "Multiple copies per sheet (Step & Repeat)").clicked() {
                                        self.print_setup_settings.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
                                        let g_fill = self.print_setup_settings.calculate_grid(&self.doc);
                                        if self.print_setup_settings.copies_count <= 1 && g_fill.tiles_per_sheet > 1 {
                                            self.print_setup_settings.copies_count = g_fill.tiles_per_sheet;
                                        }
                                        self.print_preview_sheet_idx = 0;
                                    }
                                    if ui.selectable_label(self.print_setup_settings.layout_mode == PrintLayoutMode::MultiplePagesPerSheet, "Multiple pages per sheet (Sequential N-up)").clicked() {
                                        self.print_setup_settings.layout_mode = PrintLayoutMode::MultiplePagesPerSheet;
                                        self.print_preview_sheet_idx = 0;
                                    }
                                    if ui.selectable_label(self.print_setup_settings.layout_mode == PrintLayoutMode::OnePagePerSheet, "One page per sheet (1:1 centered)").clicked() {
                                        self.print_setup_settings.layout_mode = PrintLayoutMode::OnePagePerSheet;
                                        self.print_preview_sheet_idx = 0;
                                    }
                                    if ui.selectable_label(self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet, "Saddle-stitch booklet (2-up sides; print duplex)").clicked() {
                                        let entering_booklet = self.print_setup_settings.layout_mode != PrintLayoutMode::Booklet;
                                        self.print_setup_settings.layout_mode = PrintLayoutMode::Booklet;
                                        self.print_preview_sheet_idx = 0;
                                        // Flip a portrait target paper to its landscape counterpart once,
                                        // only when entering Booklet (later manual orientation choices stick).
                                        if entering_booklet {
                                            let target = booklet_landscape_target(self.print_setup_settings.target_paper);
                                            if target != self.print_setup_settings.target_paper {
                                                self.print_setup_settings.target_paper = target;
                                                self.notify(format!(
                                                    "Booklet: target paper switched to {}",
                                                    self.print_setup_settings.target_paper.label()
                                                ));
                                            }
                                        }
                                    }
                                });

                            if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
                                ui.add_space(3.0_f32);
                                ui.group(|ui| {
                                    ui.set_width(left_w - 14.0_f32);
                                    ui.label(egui::RichText::new("🧷 Saddle-Stitch Booklet").font(semibold_font(11.0_f32)).color(pal.accent));
                                    ui.horizontal(|ui| {
                                        ui.label("Creep compensation:");
                                        ui.add(
                                            egui::DragValue::new(&mut self.print_setup_settings.booklet_creep_pt)
                                                .speed(0.1_f32)
                                                .clamp_range(0.0_f32..=72.0_f32)
                                                .suffix(" pt"),
                                        )
                                        .on_hover_text("Maximum inner-page shift toward the spine (0 = off). Compensates for folded paper thickness; outermost sheet is not shifted.");
                                    });
                                    ui.label(
                                        egui::RichText::new("Duplex: each output side is one booklet side (front/back alternate per physical sheet). Print duplex — flip on short edge — and fold along the spine; the printer dialog controls duplexing.")
                                            .size(10.0_f32)
                                            .color(pal.text_muted),
                                    );
                                    ui.label(
                                        egui::RichText::new("Fixed 2-up grid: Auto-Yield, Auto-fit grid, margins and First-Sheet start row/column are ignored for Booklet.")
                                            .size(10.0_f32)
                                            .color(pal.text_muted),
                                    );
                                    let fits_sheet = grid.sheet_dim.x + 0.5_f32
                                        >= grid.page_dim.x * 2.0_f32
                                        && grid.sheet_dim.y + 0.5_f32 >= grid.page_dim.y;
                                    if !fits_sheet {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "⚠ Two {:.2} × {:.2} in pages do not fit the {:.2} × {:.2} in target sheet. Choose a larger landscape sheet (e.g., A3 landscape for A4 pages, Tabloid for Letter pages) before printing/exporting.",
                                                grid.page_dim.x / POINTS_PER_INCH,
                                                grid.page_dim.y / POINTS_PER_INCH,
                                                grid.sheet_dim.x / POINTS_PER_INCH,
                                                grid.sheet_dim.y / POINTS_PER_INCH,
                                            ))
                                            .size(10.5_f32)
                                            .color(egui::Color32::from_rgb(200, 40, 40)),
                                        );
                                    }
                                });
                            }

                            ui.add_space(4.0_f32);
                            ui.horizontal(|ui| {
                                // 3c. Dedicated Microsoft Publisher "Layout Options" Button
                                let lo_btn = egui::Button::new(
                                    egui::RichText::new("⚙ Layout Options...").font(semibold_font(11.5_f32))
                                ).min_size(egui::vec2(130.0_f32, 24.0_f32));
                                if ui.add(lo_btn).on_hover_text("Open Multi-Up Layout Options dialog (Gaps, Margins, First Sheet Start)").clicked() {
                                    self.show_print_layout_options_subdialog = true;
                                }

                                if self.print_setup_settings.layout_mode == PrintLayoutMode::MultipleCopiesPerSheet {
                                    ui.label("Total tiles:");
                                    ui.add(egui::DragValue::new(&mut self.print_setup_settings.copies_count).clamp_range(1..=9999));
                                    if self.doc.pages.len() > 1 {
                                        ui.add_space(4.0_f32);
                                        ui.label("Page:");
                                        let total_p = self.doc.pages.len();
                                        let mut cur_p = self.print_setup_settings.source_page_idx + 1;
                                        if ui.add(egui::DragValue::new(&mut cur_p).clamp_range(1..=total_p)).changed() {
                                            self.print_setup_settings.source_page_idx = cur_p.saturating_sub(1);
                                            self.print_preview_sheet_idx = 0;
                                        }
                                    }
                                }
                            });

                            ui.add_space(4.0_f32);

                            // 3d. Paper Size Dropdown (Matches Publisher's paper dropdown with dimensions)
                            let cur_paper = self.print_setup_settings.target_paper;
                            let paper_dim = cur_paper.dimensions_pt();
                            let paper_label = format!("{} ({:.2} × {:.2} in)", cur_paper.label(), paper_dim.x / POINTS_PER_INCH, paper_dim.y / POINTS_PER_INCH);

                            egui::ComboBox::from_id_source("pub_print_paper_cb")
                                .selected_text(paper_label)
                                .width(left_w - 20.0_f32)
                                .show_ui(ui, |ui| {
                                    let presets = [
                                        PageFormat::A4Portrait,
                                        PageFormat::A4Landscape,
                                        PageFormat::LetterPortrait,
                                        PageFormat::LetterLandscape,
                                        PageFormat::FolioPortrait,
                                        PageFormat::FolioLandscape,
                                        PageFormat::LegalPortrait,
                                        PageFormat::LegalLandscape,
                                        PageFormat::A3Portrait,
                                        PageFormat::A3Landscape,
                                        PageFormat::Tabloid,
                                    ];
                                    for p in &presets {
                                        let is_sel = self.print_setup_settings.target_paper.is_same_preset(p);
                                        let p_dim = p.dimensions_pt();
                                        let desc = format!("{} ({:.2} × {:.2} in)", p.label(), p_dim.x / POINTS_PER_INCH, p_dim.y / POINTS_PER_INCH);
                                        if ui.selectable_label(is_sel, desc).clicked() {
                                            self.print_setup_settings.target_paper = *p;
                                            self.print_preview_sheet_idx = 0;
                                        }
                                    }
                                });

                            ui.add_space(4.0_f32);

                            // 3e. Orientation Dropdown
                            let is_portrait = paper_dim.y >= paper_dim.x;
                            egui::ComboBox::from_id_source("pub_print_orient_cb")
                                .selected_text(if is_portrait { "Portrait Orientation" } else { "Landscape Orientation" })
                                .width(left_w - 20.0_f32)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(is_portrait, "Portrait Orientation").clicked() {
                                        self.print_setup_settings.target_paper = match cur_paper {
                                            PageFormat::A4Landscape => PageFormat::A4Portrait,
                                            PageFormat::LetterLandscape => PageFormat::LetterPortrait,
                                            PageFormat::FolioLandscape => PageFormat::FolioPortrait,
                                            PageFormat::LegalLandscape => PageFormat::LegalPortrait,
                                            PageFormat::A3Landscape => PageFormat::A3Portrait,
                                            PageFormat::Custom { width_pt, height_pt } if width_pt > height_pt => {
                                                PageFormat::Custom { width_pt: height_pt, height_pt: width_pt }
                                            }
                                            p => p,
                                        };
                                        self.print_preview_sheet_idx = 0;
                                    }
                                    if ui.selectable_label(!is_portrait, "Landscape Orientation").clicked() {
                                        self.print_setup_settings.target_paper = match cur_paper {
                                            PageFormat::A4Portrait => PageFormat::A4Landscape,
                                            PageFormat::LetterPortrait => PageFormat::LetterLandscape,
                                            PageFormat::FolioPortrait => PageFormat::FolioLandscape,
                                            PageFormat::LegalPortrait => PageFormat::LegalLandscape,
                                            PageFormat::A3Portrait => PageFormat::A3Landscape,
                                            PageFormat::Custom { width_pt, height_pt } if height_pt > width_pt => {
                                                PageFormat::Custom { width_pt: height_pt, height_pt: width_pt }
                                            }
                                            p => p,
                                        };
                                        self.print_preview_sheet_idx = 0;
                                    }
                                });

                            ui.add_space(4.0_f32);

                            // 3f. Automated Sheet Yield & Imposition Optimizer (disabled for Booklet:
                            // its 2-up grid is fixed by the saddle-stitch side order).
                            if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
                                ui.group(|ui| {
                                    ui.set_width(left_w - 20.0_f32);
                                    ui.label(egui::RichText::new("⚡ Auto-Yield Optimizer").font(semibold_font(11.0_f32)).color(pal.text_muted));
                                    ui.label(
                                        egui::RichText::new("Disabled for Booklet: the 2-up saddle-stitch grid is fixed, so auto-fit/auto-yield choices do not apply.")
                                            .size(10.5_f32)
                                            .color(pal.text_muted),
                                    );
                                    ui.add_enabled(
                                        false,
                                        egui::Button::new(egui::RichText::new("⚡ Apply Optimal Orientation").font(semibold_font(11.0_f32))),
                                    )
                                    .on_disabled_hover_text("Auto-Yield is disabled while Saddle-Stitch Booklet layout is selected");
                                });
                            } else {
                                let (opt_format, opt_tiles, _opt_sheets, _opt_cov, opt_advice) = self.print_setup_settings.find_optimal_yield(&self.doc);
                                let is_already_optimal = opt_format == self.print_setup_settings.target_paper;

                                ui.group(|ui| {
                                    ui.set_width(left_w - 20.0_f32);
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new("⚡ Auto-Yield Optimizer").font(semibold_font(11.0_f32)).color(pal.accent));
                                        if is_already_optimal {
                                            ui.label(egui::RichText::new("✔ Maximum Yield").size(10.0_f32).color(egui::Color32::from_rgb(40, 180, 80)));
                                        }
                                    });
                                    ui.label(egui::RichText::new(&opt_advice).size(10.5_f32).color(if is_already_optimal { pal.text_muted } else { pal.accent }));
                                    if !is_already_optimal {
                                        ui.add_space(2.0_f32);
                                        if ui.button(egui::RichText::new("⚡ Apply Optimal Orientation").font(semibold_font(11.0_f32)))
                                            .on_hover_text("Automatically switch sheet orientation to maximize stickers/decals per sheet and minimize paper waste")
                                            .clicked()
                                        {
                                            self.print_setup_settings.target_paper = opt_format;
                                            self.print_setup_settings.auto_calculate_grid = true;
                                            self.print_preview_sheet_idx = 0;
                                            self.notify(format!("Applied optimal layout: {} ({} tiles/sheet)", opt_format.label(), opt_tiles));
                                        }
                                    }
                                });
                            }

                            ui.add_space(8.0_f32);
                            ui.separator();
                            ui.add_space(4.0_f32);

                            // Action Buttons: Export PDF & Close (all exports go through the app's async
                            // job methods; no direct builder calls from the UI).
                            ui.horizontal(|ui| {
                                let export_label = if self.print_setup_settings.layout_mode == PrintLayoutMode::OnePagePerSheet {
                                    "📑 Export PDF..."
                                } else if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
                                    "📑 Export Booklet PDF..."
                                } else {
                                    "📑 Export Imposed PDF..."
                                };
                                if ui
                                    .add_enabled(
                                        !job_active,
                                        egui::Button::new(egui::RichText::new(export_label).font(semibold_font(11.5_f32))),
                                    )
                                    .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                    .clicked()
                                {
                                    match self.print_setup_settings.validate_page_range(grid.total_sheets) {
                                        Ok(_) => {
                                            if self.print_setup_settings.layout_mode == PrintLayoutMode::OnePagePerSheet {
                                                self.export_pdf_to_file(true);
                                            } else {
                                                self.export_nup_pdf_to_file();
                                            }
                                        }
                                        Err(err) => self.notify(format!("Cannot export: {}", err)),
                                    }
                                }
                                if ui.button("Close").clicked() {
                                    self.show_print_setup_dialog = false;
                                    self.show_print_layout_options_subdialog = false;
                                }
                            });
                                });
                        });

                        ui.separator();

                        // --------------------------------------------------------------------
                        // RIGHT PREVIEW AREA: Large Microsoft Publisher True Sheet & Dimension Rulers
                        // --------------------------------------------------------------------
                        ui.vertical(|ui| {
                            let is_booklet_preview = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
                            let preview_unit = if is_booklet_preview { "Side" } else { "Sheet" };
                            // Top Preview Toolbar: Sheet Navigation & Dimension Breadcrumb
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("Print Preview").size(13.0_f32).font(semibold_font(13.0_f32)));
                                ui.add_space(12.0_f32);

                                let can_prev = self.print_preview_sheet_idx > 0;
                                if ui.add_enabled(can_prev, egui::Button::new("◀ Prev")).clicked() {
                                    self.print_preview_sheet_idx = self.print_preview_sheet_idx.saturating_sub(1);
                                }
                                ui.label(egui::RichText::new(format!("{} {} of {}", preview_unit, self.print_preview_sheet_idx + 1, grid.total_sheets)).font(semibold_font(11.5_f32)));
                                let can_next = self.print_preview_sheet_idx + 1 < grid.total_sheets;
                                if ui.add_enabled(can_next, egui::Button::new("Next ▶")).clicked() {
                                    self.print_preview_sheet_idx += 1;
                                }

                                if !self.print_setup_settings.print_all_pages {
                                    match self.print_setup_settings.validate_page_range(grid.total_sheets) {
                                        Ok(indices) => {
                                            if indices.contains(&self.print_preview_sheet_idx) {
                                                ui.label(egui::RichText::new("✔ Will Print").size(10.5_f32).color(egui::Color32::from_rgb(0, 160, 90)).font(semibold_font(10.5_f32)));
                                            } else {
                                                ui.label(egui::RichText::new("⊘ Skipped").size(10.5_f32).color(pal.text_muted));
                                            }
                                        }
                                        Err(err) => {
                                            ui.label(egui::RichText::new(format!("⚠ Invalid range: {}", err)).size(10.5_f32).color(egui::Color32::from_rgb(200, 40, 40)));
                                        }
                                    }
                                }

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let grid_label = if is_booklet_preview {
                                        format!("Booklet: 2 pages/side — {} side(s)", grid.total_sheets)
                                    } else {
                                        format!(
                                            "Grid: {} cols × {} rows = {} tiles/sheet",
                                            grid.cols, grid.rows, grid.tiles_per_sheet
                                        )
                                    };
                                    ui.label(
                                        egui::RichText::new(grid_label).size(11.5_f32).font(semibold_font(11.5_f32)).color(pal.accent)
                                    );
                                });
                            });
                            ui.separator();

                            // Canvas Area for True Sheet Geometry with Publisher Rulers
                            let avail_w = ui.available_width().max(420.0);
                            let avail_h = ui.available_height().max(380.0);
                            let (p_rect, _resp) = ui.allocate_exact_size(egui::vec2(avail_w, avail_h), egui::Sense::hover());

                            let painter = ui.painter_at(p_rect);
                            painter.rect_filled(p_rect, 4.0_f32, if self.dark_mode { egui::Color32::from_rgb(26, 30, 38) } else { egui::Color32::from_rgb(235, 238, 244) });
                            painter.rect_stroke(p_rect, 4.0_f32, egui::Stroke::new(1.0_f32, pal.border));

                            let sheet_dim = grid.sheet_dim;
                            let pad = 36.0_f32;
                            let scale = ((p_rect.width() - pad * 2.0) / sheet_dim.x).min((p_rect.height() - pad * 2.0) / sheet_dim.y).max(0.01);
                            let sw = sheet_dim.x * scale;
                            let sh = sheet_dim.y * scale;
                            let sheet_rect = egui::Rect::from_center_size(p_rect.center(), egui::vec2(sw, sh));

                            // 1. Publisher Top & Left Dimension Rulers
                            let w_in_str = format!("{:.2}\"", sheet_dim.x / POINTS_PER_INCH);
                            let h_in_str = format!("{:.2}\"", sheet_dim.y / POINTS_PER_INCH);
                            let ruler_col = if self.dark_mode { egui::Color32::from_rgb(140, 155, 175) } else { egui::Color32::from_rgb(110, 120, 135) };
                            let ruler_stroke = egui::Stroke::new(1.0_f32, ruler_col);

                            // Top width dimension line
                            let ry_top = sheet_rect.top() - 14.0_f32;
                            painter.line_segment([egui::pos2(sheet_rect.left(), ry_top), egui::pos2(sheet_rect.right(), ry_top)], ruler_stroke);
                            painter.line_segment([egui::pos2(sheet_rect.left(), ry_top - 4.0), egui::pos2(sheet_rect.left(), ry_top + 4.0)], ruler_stroke);
                            painter.line_segment([egui::pos2(sheet_rect.right(), ry_top - 4.0), egui::pos2(sheet_rect.right(), ry_top + 4.0)], ruler_stroke);
                            painter.text(egui::pos2(sheet_rect.center().x, ry_top - 8.0), egui::Align2::CENTER_CENTER, w_in_str, egui::FontId::proportional(10.0_f32), ruler_col);

                            // Left height dimension line
                            let rx_left = sheet_rect.left() - 14.0_f32;
                            painter.line_segment([egui::pos2(rx_left, sheet_rect.top()), egui::pos2(rx_left, sheet_rect.bottom())], ruler_stroke);
                            painter.line_segment([egui::pos2(rx_left - 4.0, sheet_rect.top()), egui::pos2(rx_left + 4.0, sheet_rect.top())], ruler_stroke);
                            painter.line_segment([egui::pos2(rx_left - 4.0, sheet_rect.bottom()), egui::pos2(rx_left + 4.0, sheet_rect.bottom())], ruler_stroke);
                            painter.text(egui::pos2(rx_left - 16.0, sheet_rect.center().y), egui::Align2::CENTER_CENTER, h_in_str, egui::FontId::proportional(10.0_f32), ruler_col);

                            // 2. Physical Sheet Drop Shadow & Pure White Paper
                            painter.rect_filled(sheet_rect.translate(egui::vec2(4.0, 5.0)), 2.0_f32, egui::Color32::from_black_alpha(45));
                            painter.rect_filled(sheet_rect, 0.0_f32, egui::Color32::WHITE);
                            painter.rect_stroke(sheet_rect, 0.0_f32, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(170, 180, 195)));

                            let cur_sheet = self.print_preview_sheet_idx.min(grid.total_sheets.saturating_sub(1));

                            // True WYSIWYG 96-DPI Print Preview. The cache key covers document
                            // content (via per-page thumbnail hashes), format, layers, CSV, page
                            // numbering and every print setting that affects the rendered sheet.
                            #[cfg(target_os = "windows")]
                            {
                                use std::hash::{Hash, Hasher};
                                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                                cur_sheet.hash(&mut hasher);
                                let page_count = self.doc.pages.len();
                                page_count.hash(&mut hasher);
                                for p_idx in 0..page_count {
                                    self.compute_page_thumbnail_hash(p_idx).hash(&mut hasher);
                                }
                                let dim = self.doc.format.dimensions_pt();
                                dim.x.to_bits().hash(&mut hasher);
                                dim.y.to_bits().hash(&mut hasher);
                                for l in &self.doc.layers {
                                    l.id.hash(&mut hasher);
                                    l.visible.hash(&mut hasher);
                                    l.printable.hash(&mut hasher);
                                }
                                for header in &self.doc.csv_headers {
                                    header.hash(&mut hasher);
                                }
                                self.doc.page_numbering.start_number.hash(&mut hasher);
                                (self.doc.page_numbering.format as u8).hash(&mut hasher);
                                self.doc.page_numbering.show_on_first_page.hash(&mut hasher);
                                (self.print_setup_settings.layout_mode as u8).hash(&mut hasher);
                                self.print_setup_settings.center_on_sheet.hash(&mut hasher);
                                self.print_setup_settings.auto_calculate_grid.hash(&mut hasher);
                                self.print_setup_settings.manual_cols.hash(&mut hasher);
                                self.print_setup_settings.manual_rows.hash(&mut hasher);
                                self.print_setup_settings.copies_count.hash(&mut hasher);
                                self.print_setup_settings.source_page_idx.hash(&mut hasher);
                                self.print_setup_settings.start_row.hash(&mut hasher);
                                self.print_setup_settings.start_col.hash(&mut hasher);
                                self.print_setup_settings.draw_cut_guides.hash(&mut hasher);
                                self.print_setup_settings.draw_crop_marks.hash(&mut hasher);
                                self.print_setup_settings.mirror_image.hash(&mut hasher);
                                (self.print_setup_settings.booklet_creep_pt.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_left.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_top.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_right.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_bottom.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.tile_gap_h.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.tile_gap_v.to_bits()).hash(&mut hasher);
                                (grid.sheet_dim.x.to_bits()).hash(&mut hasher);
                                (grid.sheet_dim.y.to_bits()).hash(&mut hasher);
                                (grid.page_dim.x.to_bits()).hash(&mut hasher);
                                (grid.page_dim.y.to_bits()).hash(&mut hasher);
                                let preview_key = hasher.finish();

                                let needs_render = self.print_preview_tex.as_ref().map(|(k, _)| *k != preview_key).unwrap_or(true);
                                if needs_render {
                                    if let Some((w_px, h_px, rgb)) = NativePageRasterizer::render_sheet_layout_to_rgb(&self.doc, &self.print_setup_settings, cur_sheet, 96.0_f32) {
                                        let color_img = egui::ColorImage::from_rgb([w_px as usize, h_px as usize], &rgb);
                                        let tex = ctx.load_texture("oxide_wysiwyg_print_preview", color_img, egui::TextureOptions::LINEAR);
                                        self.print_preview_tex = Some((preview_key, tex));
                                    }
                                }
                                if let Some((_, ref tex)) = self.print_preview_tex {
                                    painter.image(
                                        tex.id(),
                                        sheet_rect,
                                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                        egui::Color32::WHITE,
                                    );
                                }
                            }

                            // Printable margin guide outline (multi-up tiling only; Booklet ignores margins)
                            if self.print_setup_settings.layout_mode != PrintLayoutMode::OnePagePerSheet
                                && self.print_setup_settings.layout_mode != PrintLayoutMode::Booklet
                            {
                                let ml = sheet_rect.left() + self.print_setup_settings.sheet_margin_left * scale;
                                let mr = sheet_rect.right() - self.print_setup_settings.sheet_margin_right * scale;
                                let mt = sheet_rect.top() + self.print_setup_settings.sheet_margin_top * scale;
                                let mb = sheet_rect.bottom() - self.print_setup_settings.sheet_margin_bottom * scale;
                                painter.rect_stroke(
                                    egui::Rect::from_min_max(egui::pos2(ml, mt), egui::pos2(mr, mb)),
                                    0.0_f32,
                                    egui::Stroke::new(0.8_f32, egui::Color32::from_rgba_unmultiplied(0, 120, 215, 80))
                                );
                            }
                            // Booklet sides are ordered by output-side index; side `cur_sheet` maps
                            // directly to left/right document pages (None = blank padding).
                            let booklet_side = if is_booklet_preview {
                                imposition::booklet_sides(self.doc.pages.len()).get(cur_sheet).copied()
                            } else {
                                None
                            };
                            let start_slot_all = if is_booklet_preview {
                                0
                            } else {
                                (self.print_setup_settings.start_row.clamp(1, grid.rows) - 1) * grid.cols
                                    + (self.print_setup_settings.start_col.clamp(1, grid.cols) - 1)
                            };

                            for r in 0..grid.rows {
                                for c in 0..grid.cols {
                                    let slot = r * grid.cols + c;
                                    let global_slot = cur_sheet * grid.tiles_per_sheet + slot;
                                    let (tx, ty) = if is_booklet_preview {
                                        let (left_shift, right_shift) = imposition::booklet_creep_for_side(
                                            cur_sheet,
                                            grid.total_sheets,
                                            self.print_setup_settings.booklet_creep_pt,
                                        );
                                        let x_off = if c == 0 {
                                            grid.start_x + left_shift
                                        } else {
                                            grid.start_x + grid.page_dim.x + right_shift
                                        };
                                        (
                                            sheet_rect.left() + x_off * scale,
                                            sheet_rect.top() + grid.start_y * scale,
                                        )
                                    } else {
                                        (
                                            sheet_rect.left() + (grid.start_x + (c as f32) * grid.step_x) * scale,
                                            sheet_rect.top() + (grid.start_y + (r as f32) * grid.step_y) * scale,
                                        )
                                    };
                                    let tw = grid.page_dim.x * scale;
                                    let th = grid.page_dim.y * scale;
                                    let tile_rect = egui::Rect::from_min_size(egui::pos2(tx, ty), egui::vec2(tw, th));

                                    let (target_page_idx, tile_item_idx) = if is_booklet_preview {
                                        let p = booklet_side.and_then(|s| if c == 0 { s.left } else { s.right });
                                        (p, 0)
                                    } else if global_slot < start_slot_all {
                                        (None, 0) // Slot skipped by First Sheet Start row/column
                                    } else {
                                        let item_idx = global_slot - start_slot_all;
                                        let total_pages = self.doc.pages.len();
                                        let p = match self.print_setup_settings.layout_mode {
                                            PrintLayoutMode::OnePagePerSheet => {
                                                if cur_sheet < total_pages { Some(cur_sheet) } else { None }
                                            }
                                            PrintLayoutMode::MultipleCopiesPerSheet => {
                                                if item_idx < self.print_setup_settings.copies_count.max(1) {
                                                    Some(self.print_setup_settings.source_page_idx.min(total_pages.saturating_sub(1)))
                                                } else {
                                                    None
                                                }
                                            }
                                            PrintLayoutMode::MultiplePagesPerSheet => {
                                                if item_idx < total_pages { Some(item_idx) } else { None }
                                            }
                                            PrintLayoutMode::Booklet => None,
                                        };
                                        (p, item_idx)
                                    };

                                    if let Some(p_idx) = target_page_idx {
                                        if self.print_preview_tex.is_none() {
                                        painter.rect_filled(tile_rect, 0.0_f32, egui::Color32::WHITE);
                                        if let Some(pg) = self.doc.pages.get(p_idx) {
                                            let scale_elem_x = tw / grid.page_dim.x;
                                            let scale_elem_y = th / grid.page_dim.y;
                                            // Master page items are always part of printed output/preview
                                            // (show_master_items is a canvas-only view toggle).
                                            let master_iter = &self.doc.master_page.elements;
                                            let mirrored = self.print_setup_settings.mirror_image;
                                            for elem in master_iter.values().chain(pg.elements.values()) {
                                                let layer_ok = self.doc.layers.iter().find(|l| l.id == elem.layer_id).map(|l| l.visible && l.printable).unwrap_or(true);
                                                if !elem.visible || !layer_ok { continue; }
                                                let ex = if mirrored { (grid.page_dim.x - elem.x - elem.width) * scale_elem_x } else { elem.x * scale_elem_x };
                                                let mini_r = egui::Rect::from_min_size(
                                                    tile_rect.min + egui::vec2(ex, elem.y * scale_elem_y),
                                                    egui::vec2((elem.width * scale_elem_x).max(1.0_f32), (elem.height * scale_elem_y).max(1.0_f32)),
                                                );
                                                let col = match &elem.payload {
                                                    ElementPayload::TextFrame { .. } => egui::Color32::from_rgb(0, 102, 204),
                                                    ElementPayload::PictureFrame { .. } => egui::Color32::from_rgb(20, 160, 120),
                                                    ElementPayload::Table { .. } => egui::Color32::from_rgb(140, 100, 190),
                                                    ElementPayload::Shape { .. } => egui::Color32::from_rgb(230, 140, 20),
                                                };
                                                painter.rect_filled(mini_r, 1.0_f32, col);
                                            }
                                        }

                                        let badge = match self.print_setup_settings.layout_mode {
                                            PrintLayoutMode::MultipleCopiesPerSheet => format!("#{}", tile_item_idx + 1),
                                            _ => format!("P{}", p_idx + 1),
                                        };
                                        painter.rect_filled(egui::Rect::from_min_size(tile_rect.left_top(), egui::vec2(22.0, 13.0)), 1.0_f32, egui::Color32::from_black_alpha(130));
                                        painter.text(tile_rect.left_top() + egui::vec2(11.0, 6.5), egui::Align2::CENTER_CENTER, badge, egui::FontId::monospace(8.0_f32), egui::Color32::WHITE);
                                        }
                                    } else if is_booklet_preview && booklet_side.is_some() {
                                        // Booklet padding page: the side still prints, with a blank half.
                                        painter.rect_filled(tile_rect, 1.0_f32, egui::Color32::WHITE);
                                        painter.rect_stroke(tile_rect, 0.0_f32, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(220, 224, 230)));
                                        painter.text(tile_rect.center(), egui::Align2::CENTER_CENTER, "Blank", egui::FontId::proportional(8.0_f32), egui::Color32::from_rgb(180, 186, 196));
                                    } else {
                                        // Hatched empty / unused slot
                                        painter.rect_filled(tile_rect, 1.0_f32, egui::Color32::from_rgb(245, 246, 248));
                                        painter.line_segment([tile_rect.left_top(), tile_rect.right_bottom()], egui::Stroke::new(0.5_f32, egui::Color32::from_rgb(220, 224, 230)));
                                    }

                                    // Cut borders (multi-up tiling only; 1:1 full-page uses sheet edge)
                                    if self.print_setup_settings.layout_mode != PrintLayoutMode::OnePagePerSheet {
                                        if self.print_setup_settings.draw_cut_guides {
                                            painter.rect_stroke(tile_rect, 0.0_f32, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0, 120, 215)));
                                        } else {
                                            painter.rect_stroke(tile_rect, 0.0_f32, egui::Stroke::new(0.5_f32, egui::Color32::from_rgb(215, 220, 230)));
                                        }
                                    }

                                    // Corner crop marks
                                    if self.print_setup_settings.draw_crop_marks && target_page_idx.is_some() {
                                        let tl = (9.0_f32 * scale).max(3.5_f32);
                                        let cs = egui::Stroke::new(0.8_f32, egui::Color32::BLACK);
                                        let (x0, x1, y0, y1) = (tile_rect.left(), tile_rect.right(), tile_rect.top(), tile_rect.bottom());
                                        painter.line_segment([egui::pos2(x0 - tl, y0), egui::pos2(x0, y0)], cs);
                                        painter.line_segment([egui::pos2(x0, y0 - tl), egui::pos2(x0, y0)], cs);
                                        painter.line_segment([egui::pos2(x1, y0), egui::pos2(x1 + tl, y0)], cs);
                                        painter.line_segment([egui::pos2(x1, y0 - tl), egui::pos2(x1, y0)], cs);
                                        painter.line_segment([egui::pos2(x0 - tl, y1), egui::pos2(x0, y1)], cs);
                                        painter.line_segment([egui::pos2(x0, y1), egui::pos2(x0, y1 + tl)], cs);
                                        painter.line_segment([egui::pos2(x1, y1), egui::pos2(x1 + tl, y1)], cs);
                                        painter.line_segment([egui::pos2(x1, y1), egui::pos2(x1, y1 + tl)], cs);
                                    }
                                }
                            }

                            // Bottom Status Line
                            let range_summary = match self.print_setup_settings.validate_page_range(grid.total_sheets) {
                                Ok(indices) => format!(
                                    "{} {}{}",
                                    indices.len(),
                                    preview_unit,
                                    if indices.len() == 1 { "" } else { "s" }
                                ),
                                Err(err) => format!("⚠ Invalid range ({})", err),
                            };
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Paper: {} ({} × {})  |  Page: {} × {}  |  {}",
                                        self.print_setup_settings.target_paper.label(),
                                        u.format(sheet_dim.x), u.format(sheet_dim.y),
                                        u.format(grid.page_dim.x), u.format(grid.page_dim.y),
                                        range_summary
                                    )).size(11.0_f32).color(pal.text_muted)
                                );
                            });
                        });
                    });
                });
            if !open {
                self.show_print_setup_dialog = false;
                self.show_print_layout_options_subdialog = false;
            }
        }

        // --------------------------------------------------------------------
        // MICROSOFT PUBLISHER SPECIFICATION: "LAYOUT OPTIONS" MODAL DIALOG
        // (Exact replica of Microsoft Publisher Screenshot_2026-11-20_104048.png)
        // --------------------------------------------------------------------
        if self.show_print_layout_options_subdialog {
            let mut lo_open = true;
            let u = self.doc.unit_system;
            egui::Window::new("Layout Options")
                .open(&mut lo_open)
                .resizable(false)
                .collapsible(false)
                .default_width(380.0_f32)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_width(360.0_f32);
                    ui.style_mut().spacing.item_spacing = egui::vec2(8.0, 8.0);
                    let lo_booklet = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
                    if lo_booklet {
                        ui.label(
                            egui::RichText::new("Booklet layout: First-Sheet start and auto/manual grid controls are ignored (fixed 2-up sides).")
                                .size(10.5_f32)
                                .color(pal.accent),
                        );
                    }

                    ui.horizontal(|ui| {
                        // Left Group: First Sheet start coordinates
                        ui.group(|ui| {
                            ui.set_width(135.0_f32);
                            ui.label(egui::RichText::new("First Sheet:").font(semibold_font(11.5_f32)));
                            ui.add_space(2.0_f32);
                            egui::Grid::new("lo_first_sheet_grid").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
                                ui.label("Start row:");
                                ui.add_enabled(
                                    !lo_booklet,
                                    egui::DragValue::new(&mut self.print_setup_settings.start_row).clamp_range(1..=12),
                                );
                                ui.end_row();

                                ui.label("Start column:");
                                ui.add_enabled(
                                    !lo_booklet,
                                    egui::DragValue::new(&mut self.print_setup_settings.start_col).clamp_range(1..=12),
                                );
                                ui.end_row();
                            });
                        });

                        // Right Group: All Sheets Margins & Gaps (ignored by fixed 2-up Booklet layout)
                        ui.group(|ui| {
                            ui.set_width(195.0_f32);
                            if lo_booklet {
                                ui.set_enabled(false);
                            }
                            ui.label(egui::RichText::new("All Sheets:").font(semibold_font(11.5_f32)));
                            ui.add_space(2.0_f32);
                            let lo_spd = match u {
                                UnitSystem::Inches => 0.05_f32,
                                UnitSystem::Millimeters => 0.5_f32,
                                UnitSystem::Points => 1.0_f32,
                            };
                            egui::Grid::new("lo_all_sheets_grid").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
                                ui.label("Side margin:");
                                let mut sm = u.from_points(self.print_setup_settings.sheet_margin_left);
                                if ui.add(egui::DragValue::new(&mut sm).speed(lo_spd).clamp_range(0.0..=u.from_points(72.0)).suffix(format!(" {}", u.label()))).changed() {
                                    self.print_setup_settings.sheet_margin_left = u.to_points(sm);
                                    self.print_setup_settings.sheet_margin_right = u.to_points(sm);
                                }
                                ui.end_row();

                                ui.label("Top margin:");
                                let mut tm = u.from_points(self.print_setup_settings.sheet_margin_top);
                                if ui.add(egui::DragValue::new(&mut tm).speed(lo_spd).clamp_range(0.0..=u.from_points(72.0)).suffix(format!(" {}", u.label()))).changed() {
                                    self.print_setup_settings.sheet_margin_top = u.to_points(tm);
                                    self.print_setup_settings.sheet_margin_bottom = u.to_points(tm);
                                }
                                ui.end_row();

                                ui.label("Horizontal gap:");
                                let mut hg = u.from_points(self.print_setup_settings.tile_gap_h);
                                if ui.add(egui::DragValue::new(&mut hg).speed(lo_spd).clamp_range(0.0..=u.from_points(72.0)).suffix(format!(" {}", u.label()))).changed() {
                                    self.print_setup_settings.tile_gap_h = u.to_points(hg);
                                }
                                ui.end_row();

                                ui.label("Vertical gap:");
                                let mut vg = u.from_points(self.print_setup_settings.tile_gap_v);
                                if ui.add(egui::DragValue::new(&mut vg).speed(lo_spd).clamp_range(0.0..=u.from_points(72.0)).suffix(format!(" {}", u.label()))).changed() {
                                    self.print_setup_settings.tile_gap_v = u.to_points(vg);
                                }
                                ui.end_row();
                            });
                        });
                    });

                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.add_enabled(
                            !lo_booklet,
                            egui::Checkbox::new(&mut self.print_setup_settings.auto_calculate_grid, "Auto-fit grid"),
                        )
                        .on_hover_text("Automatically choose the column/row grid that fits the most pages/tiles on each sheet")
                        .on_disabled_hover_text("Auto-fit grid is disabled for Booklet (fixed 2 × 1 sides)");
                        if lo_booklet {
                            ui.label(egui::RichText::new("Booklet: fixed 2 × 1 grid").size(10.0_f32).color(pal.text_muted));
                        } else if !self.print_setup_settings.auto_calculate_grid {
                            ui.label("Cols:");
                            ui.add(egui::DragValue::new(&mut self.print_setup_settings.manual_cols).clamp_range(1..=12));
                            ui.label("Rows:");
                            ui.add(egui::DragValue::new(&mut self.print_setup_settings.manual_rows).clamp_range(1..=12));
                        }
                    });

                    ui.add_space(4.0_f32);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.print_setup_settings.draw_cut_guides, "Draw cut borders");
                        ui.checkbox(&mut self.print_setup_settings.draw_crop_marks, "Draw crop marks");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new(egui::RichText::new("Close").font(semibold_font(11.5_f32))).min_size(egui::vec2(70.0, 22.0))).clicked() {
                                self.show_print_layout_options_subdialog = false;
                            }
                        });
                    });
                });
            if !lo_open {
                self.show_print_layout_options_subdialog = false;
            }
        }

        // --------------------------------------------------------------------
        // PAGE RENAME MODAL (Page menu / Pages deck)
        // --------------------------------------------------------------------
        if !self.show_page_rename_dialog {
            ctx.data_mut(|d| d.remove::<bool>(egui::Id::new(PAGE_RENAME_FOCUS_TEMP_ID)));
        }
        if self.show_page_rename_dialog {
            let mut open = true;
            let mut confirm = false;
            let mut cancel = false;
            let page_count = self.doc.pages.len();
            let idx = self.page_rename_idx;
            let original_label = self
                .doc
                .pages
                .get(idx)
                .map(|p| p.label.clone())
                .unwrap_or_default();
            // The modal-transition cleanup surrenders all focus on the frame after this dialog
            // opens (to release a background inline editor); re-request focus once on that frame
            // so the rename field keeps its autofocus without stealing Tab focus on later frames.
            let modal_transitioned = modal_open && !was_modal_open;
            egui::Window::new("✎ Rename Page")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(360.0_f32)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_width(330.0_f32);
                    let page_exists = idx < page_count;
                    ui.label(
                        egui::RichText::new(if page_exists {
                            format!("Page {} of {}", idx + 1, page_count)
                        } else {
                            "That page no longer exists".to_string()
                        })
                        .font(semibold_font(11.5_f32))
                        .color(pal.accent),
                    );
                    if page_exists {
                        ui.label(
                            egui::RichText::new(format!("Current name: {}", original_label))
                                .size(10.5_f32)
                                .color(pal.text_muted),
                        );
                    }
                    ui.add_space(4.0_f32);
                    let edit_id = egui::Id::new("oxide_page_rename_edit");
                    let focus_flag = egui::Id::new(PAGE_RENAME_FOCUS_TEMP_ID);
                    let first_frame =
                        !ctx.data(|d| d.get_temp::<bool>(focus_flag).unwrap_or(false));
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.page_rename_buffer)
                            .id(edit_id)
                            .hint_text("Page name")
                            .desired_width(320.0_f32),
                    );
                    if (first_frame || modal_transitioned) && !resp.has_focus() {
                        resp.request_focus();
                        ctx.data_mut(|d| d.insert_temp(focus_flag, true));
                    }
                    let valid_now = page_rename_valid_name(&self.page_rename_buffer);
                    if resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && valid_now.is_ok()
                        && page_exists
                    {
                        confirm = true;
                    }
                    match &valid_now {
                        Ok(_) if page_exists => {
                            ui.label(
                                egui::RichText::new(
                                    "Press Enter to rename. Leading/trailing spaces are trimmed.",
                                )
                                .size(10.0_f32)
                                .color(pal.text_muted),
                            );
                        }
                        Ok(_) => {}
                        Err(err) => {
                            ui.label(
                                egui::RichText::new(format!("⚠ {}", err))
                                    .size(10.5_f32)
                                    .color(egui::Color32::from_rgb(200, 40, 40)),
                            );
                        }
                    }
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                valid_now.is_ok() && page_exists,
                                egui::Button::new("✔ Rename"),
                            )
                            .clicked()
                        {
                            confirm = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if !open || cancel {
                self.show_page_rename_dialog = false;
                self.page_rename_buffer.clear();
            } else if confirm {
                match page_rename_valid_name(&self.page_rename_buffer) {
                    Ok(name) if idx < self.doc.pages.len() => {
                        self.page_rename(idx, name);
                        self.show_page_rename_dialog = false;
                        self.page_rename_buffer.clear();
                    }
                    _ => {
                        // Invalid/empty name or vanished page: keep the modal open; inline
                        // validation above explains what to fix.
                    }
                }
            }
        }

        if self.show_page_setup_dialog {
            let mut open = true;
            let u = self.doc.unit_system;
            let min_dim_val = u.from_points(36.0); // 0.5 in minimum
            let max_dim_val = u.from_points(14400.0); // 200 in maximum
            let spd = match u {
                UnitSystem::Inches => 0.05_f32,
                UnitSystem::Millimeters => 1.0_f32,
                UnitSystem::Points => 1.0_f32,
            };

            egui::Window::new("Page Setup (Dimensions & Margins)")
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(360.0_f32)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Measurement Units:").font(semibold_font(11.5_f32)),
                        );
                        ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Inches, "in");
                        ui.selectable_value(
                            &mut self.doc.unit_system,
                            UnitSystem::Millimeters,
                            "mm",
                        );
                        ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Points, "pt");
                    });
                    ui.separator();

                    ui.label(egui::RichText::new("Page Presets:").font(semibold_font(12.0_f32)));
                    let presets = [
                        PageFormat::LetterPortrait,
                        PageFormat::LetterLandscape,
                        PageFormat::FolioPortrait,
                        PageFormat::FolioLandscape,
                        PageFormat::LegalPortrait,
                        PageFormat::LegalLandscape,
                        PageFormat::A4Portrait,
                        PageFormat::A4Landscape,
                        PageFormat::A3Portrait,
                        PageFormat::Tabloid,
                        PageFormat::BusinessCardUS,
                        PageFormat::Custom {
                            width_pt: 252.0_f32,
                            height_pt: 252.0_f32,
                        }, // 3.5 × 3.5 in Square
                        PageFormat::Custom {
                            width_pt: 288.0_f32,
                            height_pt: 288.0_f32,
                        }, // 4.0 × 4.0 in Square
                        PageFormat::Custom {
                            width_pt: 288.0_f32,
                            height_pt: 432.0_f32,
                        }, // 4.0 × 6.0 in Photo
                        PageFormat::Custom {
                            width_pt: 360.0_f32,
                            height_pt: 504.0_f32,
                        }, // 5.0 × 7.0 in Invitation
                        PageFormat::VehicleDecal, // 4.5 × 4.0 in
                    ];
                    egui::ScrollArea::vertical()
                        .max_height(140.0_f32)
                        .show(ui, |ui| {
                            for p in presets {
                                let is_sel = self.doc.format.is_same_preset(&p);
                                if ui.selectable_label(is_sel, p.label()).clicked() {
                                    self.snapshot_for_undo();
                                    self.doc.format = p;
                                    self.first_frame_fit = true;
                                }
                            }
                        });

                    ui.separator();
                    ui.label(
                        egui::RichText::new("Custom Page Dimensions:")
                            .font(semibold_font(12.0_f32)),
                    );
                    let cur_dim = self.doc.format.dimensions_pt();
                    let mut w_val = u.from_points(cur_dim.x);
                    let mut h_val = u.from_points(cur_dim.y);

                    egui::Grid::new("page_dimensions_setup_grid").show(ui, |ui| {
                        ui.label("Page Width:");
                        let w_resp = ui.add(
                            egui::DragValue::new(&mut w_val)
                                .speed(spd)
                                .clamp_range(min_dim_val..=max_dim_val)
                                .suffix(format!(" {}", u.label())),
                        );
                        ui.end_row();

                        ui.label("Page Height:");
                        let h_resp = ui.add(
                            egui::DragValue::new(&mut h_val)
                                .speed(spd)
                                .clamp_range(min_dim_val..=max_dim_val)
                                .suffix(format!(" {}", u.label())),
                        );
                        ui.end_row();

                        if w_resp.drag_started()
                            || w_resp.gained_focus()
                            || h_resp.drag_started()
                            || h_resp.gained_focus()
                        {
                            self.snapshot_for_undo();
                        }
                        if w_resp.changed() || h_resp.changed() {
                            let new_w_pt = u.to_points(w_val).max(36.0);
                            let new_h_pt = u.to_points(h_val).max(36.0);
                            self.doc.format = PageFormat::Custom {
                                width_pt: new_w_pt,
                                height_pt: new_h_pt,
                            };
                            self.first_frame_fit = true;
                        }
                    });

                    ui.add_space(2.0_f32);
                    ui.horizontal(|ui| {
                        ui.label("Quick Sizes:");
                        if ui
                            .button("3.5 × 3.5 in")
                            .on_hover_text("Set square 3.5 × 3.5 in (252 × 252 pt)")
                            .clicked()
                        {
                            self.snapshot_for_undo();
                            self.doc.format = PageFormat::Custom {
                                width_pt: 3.5 * POINTS_PER_INCH,
                                height_pt: 3.5 * POINTS_PER_INCH,
                            };
                            self.first_frame_fit = true;
                        }
                        if ui.button("4 × 6 in").clicked() {
                            self.snapshot_for_undo();
                            self.doc.format = PageFormat::Custom {
                                width_pt: 4.0 * POINTS_PER_INCH,
                                height_pt: 6.0 * POINTS_PER_INCH,
                            };
                            self.first_frame_fit = true;
                        }
                        if ui.button("5 × 7 in").clicked() {
                            self.snapshot_for_undo();
                            self.doc.format = PageFormat::Custom {
                                width_pt: 5.0 * POINTS_PER_INCH,
                                height_pt: 7.0 * POINTS_PER_INCH,
                            };
                            self.first_frame_fit = true;
                        }
                        if ui
                            .button("🔃 Swap W↔H")
                            .on_hover_text("Swap Width and Height (Flip Orientation)")
                            .clicked()
                        {
                            let dim = self.doc.format.dimensions_pt();
                            self.snapshot_for_undo();
                            self.doc.format = PageFormat::Custom {
                                width_pt: dim.y,
                                height_pt: dim.x,
                            };
                            self.first_frame_fit = true;
                        }
                    });

                    ui.separator();
                    ui.label(egui::RichText::new("Margins:").font(semibold_font(12.0_f32)));
                    let cur_dim_for_margins = self.doc.format.dimensions_pt();
                    let max_margin_pt =
                        (cur_dim_for_margins.x.min(cur_dim_for_margins.y) * 0.45_f32).max(1.0);
                    let max_m_val = u.from_points(max_margin_pt);

                    egui::Grid::new("page_margins_setup_grid").show(ui, |ui| {
                        ui.label("Top:");
                        let mut top_v = u.from_points(self.doc.margins.top);
                        let top_r = ui.add(
                            egui::DragValue::new(&mut top_v)
                                .speed(spd * 0.5)
                                .clamp_range(0.0..=max_m_val)
                                .suffix(format!(" {}", u.label())),
                        );
                        if top_r.drag_started() || top_r.gained_focus() {
                            self.snapshot_for_undo();
                        }
                        if top_r.changed() {
                            self.doc.margins.top = u.to_points(top_v);
                        }
                        ui.end_row();

                        ui.label("Bottom:");
                        let mut bot_v = u.from_points(self.doc.margins.bottom);
                        let bot_r = ui.add(
                            egui::DragValue::new(&mut bot_v)
                                .speed(spd * 0.5)
                                .clamp_range(0.0..=max_m_val)
                                .suffix(format!(" {}", u.label())),
                        );
                        if bot_r.drag_started() || bot_r.gained_focus() {
                            self.snapshot_for_undo();
                        }
                        if bot_r.changed() {
                            self.doc.margins.bottom = u.to_points(bot_v);
                        }
                        ui.end_row();

                        ui.label("Left:");
                        let mut left_v = u.from_points(self.doc.margins.inside_left);
                        let left_r = ui.add(
                            egui::DragValue::new(&mut left_v)
                                .speed(spd * 0.5)
                                .clamp_range(0.0..=max_m_val)
                                .suffix(format!(" {}", u.label())),
                        );
                        if left_r.drag_started() || left_r.gained_focus() {
                            self.snapshot_for_undo();
                        }
                        if left_r.changed() {
                            self.doc.margins.inside_left = u.to_points(left_v);
                        }
                        ui.end_row();

                        ui.label("Right:");
                        let mut right_v = u.from_points(self.doc.margins.outside_right);
                        let right_r = ui.add(
                            egui::DragValue::new(&mut right_v)
                                .speed(spd * 0.5)
                                .clamp_range(0.0..=max_m_val)
                                .suffix(format!(" {}", u.label())),
                        );
                        if right_r.drag_started() || right_r.gained_focus() {
                            self.snapshot_for_undo();
                        }
                        if right_r.changed() {
                            self.doc.margins.outside_right = u.to_points(right_v);
                        }
                        ui.end_row();

                        ui.label("Bleed:");
                        let mut bl_v = u.from_points(self.doc.margins.bleed);
                        let bl_r = ui.add(
                            egui::DragValue::new(&mut bl_v)
                                .speed(spd * 0.2)
                                .clamp_range(0.0..=u.from_points(72.0))
                                .suffix(format!(" {}", u.label())),
                        );
                        if bl_r.drag_started() || bl_r.gained_focus() {
                            self.snapshot_for_undo();
                        }
                        if bl_r.changed() {
                            self.doc.margins.bleed = u.to_points(bl_v);
                        }
                        ui.end_row();
                    });

                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("✔ Apply & Fit Page").clicked() {
                            self.first_frame_fit = true;
                            self.show_page_setup_dialog = false;
                        }
                        if ui.button("Close").clicked() {
                            self.show_page_setup_dialog = false;
                        }
                    });
                });
            if !open {
                self.show_page_setup_dialog = false;
            }
        }

        if self.show_layout_guides_dialog {
            let mut open = true;
            let page_dim = self.doc.format.dimensions_pt();
            egui::Window::new("Layout Guides (Grid, Columns & Margin Guides)")
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(340.0_f32)
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new("Grid Guides:").font(semibold_font(12.0_f32)));
                    let mut guide_changed = false;
                    if ui
                        .checkbox(
                            &mut self.doc.guides.show_columns,
                            "Show Grid Guides on Page (Columns & Rows)",
                        )
                        .changed()
                    {
                        guide_changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label("Columns:");
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.doc.guides.columns_count)
                                    .clamp_range(1..=12),
                            )
                            .changed()
                        {
                            guide_changed = true;
                        }
                        let max_gut = self.doc.unit_system.from_points(144.0_f32);
                        let gut_spd = match self.doc.unit_system {
                            UnitSystem::Inches => 0.05_f32,
                            UnitSystem::Millimeters => 0.5_f32,
                            UnitSystem::Points => 1.0_f32,
                        };
                        let gut_suf = format!(" {}", self.doc.unit_system.label());
                        ui.label("Gutter:");
                        let mut gut_v = self
                            .doc
                            .unit_system
                            .from_points(self.doc.guides.column_gutter_pt);
                        if ui
                            .add(
                                egui::DragValue::new(&mut gut_v)
                                    .speed(gut_spd)
                                    .clamp_range(0.0..=max_gut)
                                    .suffix(&gut_suf),
                            )
                            .changed()
                        {
                            self.doc.guides.column_gutter_pt =
                                self.doc.unit_system.to_points(gut_v);
                            guide_changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        let max_gut = self.doc.unit_system.from_points(144.0_f32);
                        let gut_spd = match self.doc.unit_system {
                            UnitSystem::Inches => 0.05_f32,
                            UnitSystem::Millimeters => 0.5_f32,
                            UnitSystem::Points => 1.0_f32,
                        };
                        let gut_suf = format!(" {}", self.doc.unit_system.label());
                        ui.label("Rows:");
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.doc.guides.row_guides_count)
                                    .clamp_range(1..=12),
                            )
                            .changed()
                        {
                            guide_changed = true;
                        }
                        ui.label("Gutter:");
                        let mut rgut_v = self
                            .doc
                            .unit_system
                            .from_points(self.doc.guides.row_gutter_pt);
                        if ui
                            .add(
                                egui::DragValue::new(&mut rgut_v)
                                    .speed(gut_spd)
                                    .clamp_range(0.0..=max_gut)
                                    .suffix(&gut_suf),
                            )
                            .changed()
                        {
                            self.doc.guides.row_gutter_pt = self.doc.unit_system.to_points(rgut_v);
                            guide_changed = true;
                        }
                    });
                    if ui
                        .checkbox(
                            &mut self.doc.guides.show_row_center_guides,
                            "Add center guide between columns and rows",
                        )
                        .changed()
                    {
                        guide_changed = true;
                    }
                    if guide_changed {
                        ui.ctx().request_repaint();
                    }
                    ui.separator();
                    if ui
                        .button("⚡ Convert to Draggable Ruler Guidelines")
                        .on_hover_text(
                            "Generate movable ruler guidelines matching this column and row grid",
                        )
                        .clicked()
                    {
                        self.snapshot_for_undo();
                        self.doc.guides.show_columns = false; // Turn off static lines to avoid duplicate overlapping lines
                        self.doc.user_guides.clear();
                        let m = self.doc.margins;
                        let usable_w = (page_dim.x - m.inside_left - m.outside_right).max(10.0);
                        let cols = (self.doc.guides.columns_count as f32).max(1.0);
                        let col_gut = self.doc.guides.column_gutter_pt;
                        let col_w = if cols > 1.0 {
                            ((usable_w - col_gut * (cols - 1.0)) / cols).max(10.0)
                        } else {
                            usable_w
                        };

                        for c in 0..self.doc.guides.columns_count {
                            let lx = m.inside_left + c as f32 * (col_w + col_gut);
                            let rx = lx + col_w;
                            self.doc.user_guides.push(UserGuideLine {
                                orientation: GuideOrientation::Vertical,
                                position_pt: lx,
                            });
                            self.doc.user_guides.push(UserGuideLine {
                                orientation: GuideOrientation::Vertical,
                                position_pt: rx,
                            });
                            if self.doc.guides.show_center_guides
                                || self.doc.guides.show_row_center_guides
                            {
                                self.doc.user_guides.push(UserGuideLine {
                                    orientation: GuideOrientation::Vertical,
                                    position_pt: lx + col_w * 0.5,
                                });
                            }
                        }

                        let usable_h = (page_dim.y - m.top - m.bottom).max(10.0);
                        let rows = (self.doc.guides.row_guides_count as f32).max(1.0);
                        let row_gut = self.doc.guides.row_gutter_pt;
                        let row_h = if rows > 1.0 {
                            ((usable_h - row_gut * (rows - 1.0)) / rows).max(10.0)
                        } else {
                            usable_h
                        };

                        for r in 0..self.doc.guides.row_guides_count {
                            let ty = m.top + r as f32 * (row_h + row_gut);
                            let by = ty + row_h;
                            self.doc.user_guides.push(UserGuideLine {
                                orientation: GuideOrientation::Horizontal,
                                position_pt: ty,
                            });
                            self.doc.user_guides.push(UserGuideLine {
                                orientation: GuideOrientation::Horizontal,
                                position_pt: by,
                            });
                            if self.doc.guides.show_center_guides
                                || self.doc.guides.show_row_center_guides
                            {
                                self.doc.user_guides.push(UserGuideLine {
                                    orientation: GuideOrientation::Horizontal,
                                    position_pt: ty + row_h * 0.5,
                                });
                            }
                        }
                        self.notify("Converted Grid into Draggable Ruler Guidelines");
                        self.show_layout_guides_dialog = false;
                    }
                    if ui.button("Clear All Ruler Guidelines").clicked() {
                        if !self.doc.user_guides.is_empty() {
                            self.snapshot_for_undo();
                        }
                        self.doc.user_guides.clear();
                        self.selected_user_guide = None;
                        self.notify("Cleared All Guidelines");
                    }
                    if ui.button("Close").clicked() {
                        self.show_layout_guides_dialog = false;
                    }
                });
            if !open {
                self.show_layout_guides_dialog = false;
            }
        }

        // ====================================================================
        // UNSAVED TAB CLOSE CONFIRMATION MODAL
        // ====================================================================
        if let Some(close_idx) = self.pending_close_tab_idx {
            if close_idx != self.active_tab_idx || close_idx >= self.tabs.len() {
                // Safety: the prompt must always refer to the currently active tab (all tab
                // switching is blocked while the prompt is open). Cancel rather than risk
                // saving or closing the wrong tab.
                self.pending_close_tab_idx = None;
            } else {
                let mut open = true;
                egui::Window::new("Save Changes Before Closing?")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                .default_width(400.0_f32)
                .show(ctx, |ui| {
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("⚠️").size(28.0_f32));
                        ui.add_space(8.0_f32);
                        ui.vertical(|ui| {
                            let fname = if self.doc.title.is_empty() { "Untitled Document" } else { &self.doc.title };
                            ui.label(egui::RichText::new(format!("Save changes to '{}' before closing?", fname)).font(semibold_font(13.0_f32)));
                            ui.add_space(4.0_f32);
                            ui.label(egui::RichText::new("Unsaved edits in this tab will be lost if you close without saving.").size(11.0_f32).color(pal.text_muted));
                        });
                    });
                    ui.add_space(14.0_f32);
                    ui.separator();
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        let save_btn = egui::Button::new(egui::RichText::new("💾 Save").font(semibold_font(12.0_f32)).color(egui::Color32::WHITE))
                            .fill(pal.accent)
                            .min_size(egui::vec2(85.0_f32, 28.0_f32));
                        if ui.add(save_btn).clicked() {
                            if self.pending_close_tab_idx == Some(close_idx) && self.active_tab_idx == close_idx {
                                self.save_project();
                                if !self.has_unsaved_changes() && self.active_tab_idx == close_idx {
                                    self.clear_autosave_if_workspace_clean();
                                    self.pending_close_tab_idx = None;
                                    self.force_close_tab(close_idx);
                                }
                            } else {
                                self.pending_close_tab_idx = None;
                            }
                        }

                        let discard_btn = egui::Button::new(egui::RichText::new("Don't Save").size(12.0_f32))
                            .min_size(egui::vec2(95.0_f32, 28.0_f32));
                        if ui.add(discard_btn).clicked() {
                            self.pending_close_tab_idx = None;
                            // Only close the tab the prompt was actually created for.
                            if self.active_tab_idx == close_idx {
                                self.force_close_tab(close_idx);
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let cancel_btn = egui::Button::new(egui::RichText::new("Cancel").size(12.0_f32))
                                .min_size(egui::vec2(75.0_f32, 28.0_f32));
                            if ui.add(cancel_btn).clicked() {
                                self.pending_close_tab_idx = None;
                            }
                        });
                    });
                });
                if !open {
                    self.pending_close_tab_idx = None;
                }
            }
        }

        // ====================================================================
        // UNSAVED CHANGES EXIT CONFIRMATION MODAL
        // ====================================================================

        if self.show_sheet_imposition_dialog {
            let mut open = true;
            egui::Window::new("Batch / ID Sheet Imposition")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                .default_width(390.0_f32)
                .show(ctx, |ui| {
                    let prev_unit = self.sheet_imposition_cfg.unit;
                    ui.horizontal(|ui| {
                        ui.label("Units:");
                        for u in [SheetUnit::Points, SheetUnit::Inches, SheetUnit::Millimeters] {
                            if ui
                                .selectable_label(self.sheet_imposition_cfg.unit == u, u.label())
                                .clicked()
                                && prev_unit != u
                            {
                                let c = &mut self.sheet_imposition_cfg;
                                c.sheet_w =
                                    (u.from_pt(prev_unit.to_pt(c.sheet_w)) * 100.0).round() / 100.0;
                                c.sheet_h =
                                    (u.from_pt(prev_unit.to_pt(c.sheet_h)) * 100.0).round() / 100.0;
                                c.item_w =
                                    (u.from_pt(prev_unit.to_pt(c.item_w)) * 100.0).round() / 100.0;
                                c.item_h =
                                    (u.from_pt(prev_unit.to_pt(c.item_h)) * 100.0).round() / 100.0;
                                c.margin =
                                    (u.from_pt(prev_unit.to_pt(c.margin)) * 100.0).round() / 100.0;
                                c.gap_x =
                                    (u.from_pt(prev_unit.to_pt(c.gap_x)) * 100.0).round() / 100.0;
                                c.gap_y =
                                    (u.from_pt(prev_unit.to_pt(c.gap_y)) * 100.0).round() / 100.0;
                                c.unit = u;
                            }
                        }
                    });
                    ui.separator();

                    let unit_lbl = self.sheet_imposition_cfg.unit.label();
                    let mut dims_changed = false;
                    ui.horizontal(|ui| {
                        ui.label(format!("Sheet ({}):", unit_lbl));
                        dims_changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.sheet_imposition_cfg.sheet_w)
                                    .speed(0.1)
                                    .clamp_range(0.5..=2000.0)
                                    .prefix("W "),
                            )
                            .changed();
                        dims_changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.sheet_imposition_cfg.sheet_h)
                                    .speed(0.1)
                                    .clamp_range(0.5..=2000.0)
                                    .prefix("H "),
                            )
                            .changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label(format!("Photo ({}):", unit_lbl));
                        dims_changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.sheet_imposition_cfg.item_w)
                                    .speed(0.05)
                                    .clamp_range(0.1..=2000.0)
                                    .prefix("W "),
                            )
                            .changed();
                        dims_changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.sheet_imposition_cfg.item_h)
                                    .speed(0.05)
                                    .clamp_range(0.1..=2000.0)
                                    .prefix("H "),
                            )
                            .changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label(format!("Margin / Gap ({}):", unit_lbl));
                        dims_changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.sheet_imposition_cfg.margin)
                                    .speed(0.02)
                                    .clamp_range(0.0..=500.0)
                                    .prefix("M "),
                            )
                            .changed();
                        dims_changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.sheet_imposition_cfg.gap_x)
                                    .speed(0.02)
                                    .clamp_range(0.0..=500.0)
                                    .prefix("GX "),
                            )
                            .changed();
                        dims_changed |= ui
                            .add(
                                egui::DragValue::new(&mut self.sheet_imposition_cfg.gap_y)
                                    .speed(0.02)
                                    .clamp_range(0.0..=500.0)
                                    .prefix("GY "),
                            )
                            .changed();
                    });
                    if dims_changed {
                        self.sheet_imposition_cfg.auto_fit_grid();
                    }
                    ui.horizontal(|ui| {
                        ui.label("Grid:");
                        ui.add(
                            egui::DragValue::new(&mut self.sheet_imposition_cfg.rows)
                                .clamp_range(1..=50)
                                .prefix("Rows "),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.sheet_imposition_cfg.cols)
                                .clamp_range(1..=50)
                                .prefix("Cols "),
                        );
                        if ui
                            .button("Auto-Fit")
                            .on_hover_text(
                                "Recalculate maximum rows & columns that fit inside sheet margins",
                            )
                            .clicked()
                        {
                            self.sheet_imposition_cfg.auto_fit_grid();
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Backdrop:");
                        egui::ComboBox::from_id_source("sheet_impose_backdrop")
                            .selected_text(self.sheet_imposition_cfg.backdrop.label())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.sheet_imposition_cfg.backdrop,
                                    SheetBackdropChoice::KeepCurrent,
                                    "Keep Current Image",
                                );
                                ui.selectable_value(
                                    &mut self.sheet_imposition_cfg.backdrop,
                                    SheetBackdropChoice::Backdrop(IdBackdrop::Transparent),
                                    "Transparent",
                                );
                                ui.selectable_value(
                                    &mut self.sheet_imposition_cfg.backdrop,
                                    SheetBackdropChoice::Backdrop(IdBackdrop::White),
                                    "Pure White",
                                );
                                ui.selectable_value(
                                    &mut self.sheet_imposition_cfg.backdrop,
                                    SheetBackdropChoice::Backdrop(IdBackdrop::Blue),
                                    "Studio Blue",
                                );
                                ui.selectable_value(
                                    &mut self.sheet_imposition_cfg.backdrop,
                                    SheetBackdropChoice::Backdrop(IdBackdrop::Red),
                                    "ID Red",
                                );
                            });
                    });

                    ui.checkbox(
                        &mut self.sheet_imposition_cfg.draw_cut_marks,
                        "Draw corner cut marks",
                    );
                    ui.add_space(8.0_f32);
                    ui.horizontal(|ui| {
                        if ui.button("Generate Sheet Tab").clicked() {
                            self.show_sheet_imposition_dialog = false;
                            self.apply_sheet_imposition();
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_sheet_imposition_dialog = false;
                        }
                    });
                });
            if !open {
                self.show_sheet_imposition_dialog = false;
            }
        }

        if self.show_exit_confirmation_dialog {
            let mut open = true;
            let dirty_active = self.has_unsaved_changes();
            let dirty_tabs_count = (if dirty_active { 1 } else { 0 })
                + self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| *i != self.active_tab_idx && t.is_dirty)
                    .count();
            // Name a tab that is actually dirty rather than always the active one.
            let dirty_example_title = if dirty_active {
                self.doc.title.clone()
            } else {
                self.tabs
                    .iter()
                    .enumerate()
                    .find_map(|(i, t)| {
                        if i != self.active_tab_idx && t.is_dirty {
                            Some(t.doc.title.clone())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| self.doc.title.clone())
            };
            let fname_owned = if dirty_example_title.is_empty() {
                "Untitled Document".to_string()
            } else {
                dirty_example_title
            };
            let save_label = if dirty_tabs_count > 1 {
                "💾 Save All"
            } else {
                "💾 Save"
            };
            egui::Window::new("Save Changes Before Exiting?")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                .default_width(400.0_f32)
                .show(ctx, |ui| {
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("⚠️").size(28.0_f32));
                        ui.add_space(8.0_f32);
                        ui.vertical(|ui| {
                            let prompt = if dirty_tabs_count > 1 {
                                format!("You have {} unsaved tabs (including '{}'). Save all before exiting?", dirty_tabs_count, fname_owned)
                            } else {
                                format!("Do you want to save changes to '{}'?", fname_owned)
                            };
                            ui.label(egui::RichText::new(prompt).font(semibold_font(13.0_f32)));
                            ui.add_space(4.0_f32);
                            ui.label(egui::RichText::new("Your recent layout edits, element modifications, or page additions will be permanently lost if you exit without saving.").size(11.0_f32).color(pal.text_muted));
                        });
                    });
                    ui.add_space(14.0_f32);
                    ui.separator();
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        let save_btn = egui::Button::new(egui::RichText::new(save_label).font(semibold_font(12.0_f32)).color(egui::Color32::WHITE))
                            .fill(pal.accent)
                            .min_size(egui::vec2(85.0_f32, 28.0_f32));
                        if ui.add(save_btn).on_hover_text("Save every dirty tab, then exit").clicked() {
                            if self.save_all_tabs_for_exit() {
                                self.clear_autosave();
                                self.show_exit_confirmation_dialog = false;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            } else {
                                self.notify("Exit paused — the current tab's save was canceled or failed");
                            }
                        }

                        let discard_btn = egui::Button::new(egui::RichText::new("Don't Save").size(12.0_f32))
                            .min_size(egui::vec2(95.0_f32, 28.0_f32));
                        if ui.add(discard_btn).on_hover_text("Exit and discard unsaved modifications").clicked() {
                            self.show_exit_confirmation_dialog = false;
                            self.pending_close_tab_idx = None;
                            // The content-only baseline excludes view/session state (active page,
                            // master view, guides, units) so the app cannot re-prompt on close.
                            self.last_saved_state_json = self.doc.content_json(&self.print_setup_settings);
                            for tab in &mut self.tabs {
                                tab.last_saved_state_json = tab.doc.content_json(&tab.print_setup_settings);
                                tab.is_dirty = false;
                            }
                            self.clear_autosave();
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let cancel_btn = egui::Button::new(egui::RichText::new("Cancel").size(12.0_f32))
                                .min_size(egui::vec2(75.0_f32, 28.0_f32));
                            if ui.add(cancel_btn).on_hover_text("Return to document").clicked() {
                                self.show_exit_confirmation_dialog = false;
                            }
                        });
                    });
                });
            if !open {
                self.show_exit_confirmation_dialog = false;
            }
        }

        // ====================================================================
        // ABOUT OXIDE STUDIO PUBLISHER MODAL
        // ====================================================================
        if self.show_about_dialog {
            let mut open = true;
            // Author metadata edits are undoable (one snapshot per typing session).
            let author_before = if edit_input_this_frame {
                Some(self.doc.author.clone())
            } else {
                None
            };
            egui::Window::new("About Oxide Studio Publisher")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(580.0_f32)
                .default_height(520.0_f32)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        // Header Card
                        egui::Frame::none()
                            .fill(pal.deck_bg)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .rounding(egui::Rounding::same(6.0_f32))
                            .inner_margin(egui::Margin::same(12.0_f32))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("📐").size(38.0_f32));
                                    ui.add_space(6.0_f32);
                                    ui.vertical(|ui| {
                                        ui.label(egui::RichText::new("Oxide Studio Publisher Pro").font(semibold_font(18.0_f32)).color(pal.accent));
                                        ui.label(egui::RichText::new("Desktop Publishing (DTP) & Commercial Prepress Suite").size(12.0_f32).color(pal.text_main));
                                        ui.label(egui::RichText::new("Version 1.2.7  •  Native Rust (eframe / egui / Win32 GDI+ / PDF 1.7)").size(10.5_f32).color(pal.text_muted));
                                    });
                                });
                            });

                        ui.add_space(10.0_f32);

                        // Author & Attribution Card
                        egui::Frame::none()
                            .fill(pal.deck_bg)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .rounding(egui::Rounding::same(6.0_f32))
                            .inner_margin(egui::Margin::same(10.0_f32))
                            .show(ui, |ui| {
                                egui::Grid::new("about_author_grid").num_columns(2).spacing([12.0_f32, 6.0_f32]).show(ui, |ui| {
                                    ui.label(egui::RichText::new("Author & Creator:").font(semibold_font(12.0_f32)));
                                    ui.label(egui::RichText::new("Dan Borja").font(semibold_font(12.5_f32)).color(pal.accent));
                                    ui.end_row();

                                    ui.label(egui::RichText::new("Project Byline:").size(11.5_f32).color(pal.text_muted));
                                    if ui.text_edit_singleline(&mut self.author_name)
                                        .on_hover_text("Author attribution saved in document metadata")
                                        .changed()
                                    {
                                        self.doc.author = Some(self.author_name.clone());
                                    }
                                    ui.end_row();

                                    ui.label(egui::RichText::new("Deployment:").size(11.5_f32).color(pal.text_muted));
                                    ui.label(egui::RichText::new("100% Local Offline Binary  •  Zero Telemetry  •  Instant Startup").size(11.0_f32));
                                    ui.end_row();
                                });
                            });

                        ui.add_space(10.0_f32);

                        // Introduction & Overview
                        ui.label(egui::RichText::new("Introduction & Overview").font(semibold_font(13.5_f32)).color(pal.accent));
                        ui.add_space(4.0_f32);
                        ui.label("Oxide Studio Publisher Pro is a native desktop publishing and commercial prepress suite created by Dan Borja as a direct, high-precision replacement following Microsoft's retirement of Microsoft Publisher after October 2026.");
                        ui.add_space(4.0_f32);
                        ui.label("Built for print shops, municipal offices, signmakers, and independent publishers, it combines a freeform vector pasteboard, multi-column typography, Master Pages, 4-tier prepress layers, automated sequential numbering ({#serial}), and N-Up imposition into a single lightweight executable.");

                        ui.add_space(10.0_f32);

                        // Core Engine Specifications
                        ui.label(egui::RichText::new("Core Engine Specifications").font(semibold_font(13.5_f32)).color(pal.accent));
                        ui.add_space(4.0_f32);
                        egui::Grid::new("about_specs_grid").striped(true).num_columns(2).spacing([14.0_f32, 4.0_f32]).show(ui, |ui| {
                            ui.label(egui::RichText::new("Prepress Output").font(semibold_font(11.0_f32)));
                            ui.label("300 / 600 DPI Win32 GDI+ Rasterizer & Native PDF 1.7 with Trim/Bleed Marks");
                            ui.end_row();

                            ui.label(egui::RichText::new("Direct Printing").font(semibold_font(11.0_f32)));
                            ui.label("Native Windows Print Spooler (1:1 physical scale, N-Up tiling, mirror mode)");
                            ui.end_row();

                            ui.label(egui::RichText::new("Media Pipeline").font(semibold_font(11.0_f32)));
                            ui.label("Async multi-threaded SVG (resvg), WebP, HEIC/HEIF (WIC), PNG, JPG, TIFF, BMP");
                            ui.end_row();

                            ui.label(egui::RichText::new("Layout Engine").font(semibold_font(11.0_f32)));
                            ui.label("20+ vector shapes, linear gradients, dash styles, rulers, guides & magnetic snapping");
                            ui.end_row();
                        });

                        ui.add_space(12.0_f32);
                        ui.separator();
                        ui.add_space(6.0_f32);

                        ui.horizontal(|ui| {
                            if ui.button("📖 Open Help Center (F1)").clicked() {
                                self.help_guide_tab = 0;
                                self.show_about_dialog = false;
                                self.show_help_guide_dialog = true;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("Close").clicked() {
                                    self.show_about_dialog = false;
                                }
                            });
                        });
                    });
                });
            if !open {
                self.show_about_dialog = false;
            }
            if let Some(before) = author_before {
                if self.doc.author != before {
                    let key = EditSessionKey {
                        tab: self.active_tab_idx,
                        master: false,
                        page_id: 0,
                        elem_id: EDIT_KEY_ABOUT_AUTHOR,
                    };
                    if edit_session_should_snapshot(ctx, key) {
                        self.push_author_pre_edit_undo(before);
                    }
                }
            }
        }

        // ====================================================================
        // DESKTOP PUBLISHING HELP CENTER (TWO-PANE TOC + DOCUMENTATION VIEW)
        // ====================================================================
        if self.show_help_guide_dialog {
            let mut open = true;
            const HELP_CHAPTERS: [(&str, &str); 9] = [
                ("🏠", "1. Introduction & Overview"),
                ("🖥", "2. Workspace & Interface"),
                ("📄", "3. Pages & Master Pages"),
                ("🔤", "4. Frames, Shapes & Type"),
                ("📏", "5. Rulers, Guides & Layers"),
                ("🎨", "6. Color & Eyedropper"),
                ("🏷", "7. Serials & Decals"),
                ("🖨", "8. Prepress, Preflight & Print"),
                ("⌨", "9. Keyboard Shortcuts"),
            ];
            if self.help_guide_tab >= HELP_CHAPTERS.len() {
                self.help_guide_tab = 0;
            }

            egui::Window::new("📖 Oxide Studio Publisher — Help Center")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(820.0_f32)
                .default_height(600.0_f32)
                .min_width(680.0_f32)
                .min_height(460.0_f32)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        // LEFT PANE: Table of Contents (Standard DTP Help Sidebar)
                        ui.vertical(|ui| {
                            ui.set_width(210.0_f32);
                            ui.set_min_width(210.0_f32);
                            ui.label(egui::RichText::new("CONTENTS").font(semibold_font(10.5_f32)).color(pal.text_muted));
                            ui.add_space(4.0_f32);
                            for (idx, (icon, title)) in HELP_CHAPTERS.iter().enumerate() {
                                let is_sel = self.help_guide_tab == idx;
                                let btn_text = format!("{}  {}", icon, title);
                                let resp = ui.add_sized(
                                    [204.0_f32, 28.0_f32],
                                    egui::SelectableLabel::new(
                                        is_sel,
                                        egui::RichText::new(btn_text).font(if is_sel { semibold_font(11.5_f32) } else { egui::FontId::proportional(11.5_f32) }),
                                    ),
                                );
                                if resp.clicked() {
                                    self.help_guide_tab = idx;
                                }
                            }
                            ui.add_space(12.0_f32);
                            ui.separator();
                            ui.add_space(4.0_f32);
                            ui.label(egui::RichText::new("Oxide Studio Publisher Pro\nVersion 1.2.7\nAuthor: Dan Borja").size(10.0_f32).color(pal.text_muted));
                            ui.add_space(4.0_f32);
                            if ui.add_sized([204.0_f32, 26.0_f32], egui::Button::new("ℹ About Oxide Publisher...")).clicked() {
                                self.author_name = self.doc.author.clone().unwrap_or_else(|| "Dan Borja".to_string());
                                self.show_help_guide_dialog = false;
                                self.show_about_dialog = true;
                            }
                        });

                        ui.separator();

                        // RIGHT PANE: Scrollable Chapter Documentation
                        ui.vertical(|ui| {
                            let content_h = (ui.available_height() - 36.0_f32).max(200.0_f32);
                            egui::ScrollArea::vertical().max_height(content_h).show(ui, |ui| {
                                ui.set_width(ui.available_width().max(420.0_f32));
                                match self.help_guide_tab {
                                    0 => {
                                        ui.heading(egui::RichText::new("Introduction & Overview").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.label(egui::RichText::new("Welcome to Oxide Studio Publisher Pro  •  Created by Dan Borja").size(11.5_f32).color(pal.text_muted));
                                        ui.add_space(8.0_f32);

                                        ui.label("Oxide Studio Publisher Pro is a native Windows desktop publishing (DTP) and commercial prepress application designed to replace Microsoft Publisher with a fast, offline, print-shop-ready workflow.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("What Makes It Different from Word Processors").font(semibold_font(12.5_f32)));
                                        ui.label("• Freeform Vector Pasteboard: Position text frames, shapes, tables, and images with exact physical coordinates (inches, millimeters, or typographic points).");
                                        ui.label("• Prepress Architecture: built-in bleed zones, crop/trim marks, 4-tier printable/non-printable layers, and on-demand Preflight auditing (including master-page content and expanded CSV tokens).");
                                        ui.label("• Native Serial Numbering & N-Up Imposition: Design one decal, ticket, or calling card and automatically tile and consecutively number hundreds of copies across A4, Letter, or A3 sheets.");
                                        ui.label("• 1:1 Physical Print Fidelity: Direct Win32 GDI+ 300/600 DPI rendering and native Windows Print Spooler output eliminate browser scaling errors.");
                                        ui.add_space(8.0_f32);

                                        ui.label(egui::RichText::new("Recommended Quick-Start Workflow").font(semibold_font(12.5_f32)));
                                        ui.label("1. Start from File -> New Blank Document (Ctrl+N) or choose a starter template under File -> New from Template.");
                                        ui.label("2. Configure page dimensions, units, margins, and bleed in Page -> Page Setup.");
                                        ui.label("3. Place text, images, tables, and vector shapes using the left tool rail or Insert menu.");
                                        ui.label("4. Review the Print / Preflight deck in the right inspector to catch low-DPI images, overset text, or bleed gaps.");
                                        ui.label("5. Open File -> Print & Multi-Up Layout Setup (Ctrl+P) to tile onto your target paper and print or export PDF (Ctrl+E).");
                                    }
                                    1 => {
                                        ui.heading(egui::RichText::new("Workspace & Interface").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);
                                        ui.label("The workspace follows standard desktop publishing ergonomics so your canvas stays front and center:");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("• Top Menu Bar (Tier 1):").strong());
                                        ui.label("  File, Edit, Insert, View, Page, Arrange, and Help menus, plus Light/Dark theme and Inspector visibility toggles.");
                                        ui.label(egui::RichText::new("• Contextual Property Strip (Tier 2):").strong());
                                        ui.label("  Adapts automatically to your selection — showing X/Y/W/H, aspect lock, alignment, rotation, typography, fill/border, table rows/cols, or picture crop/recolor.");
                                        ui.label(egui::RichText::new("• Left Tool Rail:").strong());
                                        ui.label("  Pointer (V), Hand (H), Eyedropper (I), Content Frames (Text, Picture, Table), Vector Shapes, and Lines/Connectors. Click once to draw on canvas, or double-click any tool icon to insert immediately at page center.");
                                        ui.label(egui::RichText::new("• Central Pasteboard & Drafting Rulers:").strong());
                                        ui.label("  Pan with Space + Drag, Middle-Click Drag, or Hand (H). Zoom with Ctrl + Scroll, Ctrl+0 (Fit Page), or Ctrl+1 (100%).");
                                        ui.label(egui::RichText::new("• Right Studio Inspector (Ctrl+\\):").strong());
                                        ui.label("  Four switchable decks: Props (detailed object/page settings), Pages (thumbnail sorter & Master Page), Layers (4-tier prepress layers & object list), and Print (Preflight audit & PDF/Imposition summary).");
                                        ui.label(egui::RichText::new("• Bottom Color Palette & Status Bar:").strong());
                                        ui.label("  1-click Fill/Outline swatches, recent colors, active page indicator, cursor coordinates, unit switcher (in / mm / pt), and zoom slider.");
                                    }
                                    2 => {
                                        ui.heading(egui::RichText::new("Pages & Master Pages").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Page Setup & Units").font(semibold_font(12.5_f32)));
                                        ui.label("• Open Page -> Page Setup & Margins to pick standard presets (Letter, A4, A3, Tabloid, US Calling Card, Vehicle Decal, 3.5×3.5, 4×6, 5×7) or enter custom Width/Height.");
                                        ui.label("• Click 'Swap W↔H' to flip orientation, or click the top-left ruler corner to cycle between Inches (in), Millimeters (mm), and Points (pt).");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Multi-Page Management").font(semibold_font(12.5_f32)));
                                        ui.label("• Use the Pages deck in the right inspector or the Page menu to add or duplicate pages, reorder pages up/down, select multiple pages, or delete pages.");
                                        ui.label("• Use Page -> Insert Pages... to batch-insert or batch-duplicate up to 100 pages before, after, or at the end of the publication.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Master Pages (Ctrl+M)").font(semibold_font(12.5_f32)));
                                        ui.label("• Toggle Master Page View via View -> Master Page Mode (Ctrl+M) or '👑 Edit Master Page' in the Pages deck.");
                                        ui.label("• Elements placed on the Master Page (headers, footers, watermarks, security borders, page number tokens) automatically appear behind every normal page.");
                                        ui.label("• Toggle 'Show Master Page Items' in View or the Pages deck to preview pages with or without master artwork.");
                                    }
                                    3 => {
                                        ui.heading(egui::RichText::new("Frames, Shapes & Typography").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Text Frames & Typography").font(semibold_font(12.5_f32)));
                                        ui.label("• Double-click a Text Frame (or press F2) to edit inline; press Esc to finish.");
                                        ui.label("• Supports multi-column flow (1–6 columns with custom gutter), inset margins, horizontal/vertical alignment, Bold/Italic/Underline/Strikethrough, and '⚡ Auto-Shrink to Fit'.");
                                        ui.label("• Two-Tone Typography: Add a Text Outline (rendered cleanly behind glyph fills with rounded joints) and Text Drop Shadow.");
                                        ui.label("• System fonts are indexed in oxide_font_cache.json and lazy-loaded on demand. Use File -> Rebuild Font Cache after installing new Windows fonts.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Vector Shapes, Lines & Tables").font(semibold_font(12.5_f32)));
                                        ui.label("• 20+ native vector shapes (Rectangles, Rounded Rects, Ellipses, Triangles, Stars 4/5/6, Callouts, Hearts, Clouds, Ribbon Banners, Cylinders, Arrows, Dimension Lines, Orthogonal Connectors).");
                                        ui.label("• Supports Solid fills, 2-color Linear Gradients with angle control, 8 dash/dot border styles, and shape-accurate drop shadows.");
                                        ui.label("• Tables: Double-click any cell (or press F2) to edit, press Tab to advance cells, and add/remove rows or columns from the toolbar, inspector, or right-click menu.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Picture Frames & Non-Destructive Cropping").font(semibold_font(12.5_f32)));
                                        ui.label("• Drag & drop image files (PNG, JPG, WebP, SVG, HEIC/HEIF, TIFF, BMP, GIF) directly onto the canvas, or double-click a Picture Frame to browse.");
                                        ui.label("• Click '✂ Crop' to trim edges directly on the canvas with black Publisher-style crop brackets while keeping the image stationary underneath. Press Enter/Esc to apply.");
                                        ui.label("• Recolor modes: Original, Grayscale, Black & White, and Washout (Watermark).");
                                    }
                                    4 => {
                                        ui.heading(egui::RichText::new("Rulers, Guides & Prepress Layers").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Drafting Rulers & Drag-Out Guidelines").font(semibold_font(12.5_f32)));
                                        ui.label("• Drag downward from the top ruler to create a horizontal guideline, or rightward from the left ruler for a vertical guideline.");
                                        ui.label("• Drag any existing guideline to reposition it; drag it back onto the ruler (or select it and press Delete) to remove it. Toggle visibility with Ctrl+;.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Layout Grid Guides & Magnetic Snapping").font(semibold_font(12.5_f32)));
                                        ui.label("• Open Page -> Layout Guides to configure column/row grids with gutters and center dividers, or convert them into draggable ruler guidelines.");
                                        ui.label("• Magnetic Snapping aligns dragged objects to page edges, margins, centers, guidelines, grid ticks, and neighboring objects.");
                                        ui.label("• Use the Arrange menu or top toolbar to align relative to Margin Guides or Other Objects, and to distribute 3+ objects evenly.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("4-Tier Prepress Layer Architecture").font(semibold_font(12.5_f32)));
                                        ui.label("• Layer 0 (Master Layer): Persistent master template elements.");
                                        ui.label("• Layer 1 (Layout & Artwork): Primary publication content.");
                                        ui.label("• Layer 2 (Annotations & Specs): Dimension lines and job notes.");
                                        ui.label("• Layer 3 (Guides & Slugs): Fold/score lines and die-cut paths (non-printable by default).");
                                        ui.label("• Each layer has independent Visibility, Lock (🔒), and Printable (🖨/⊘) toggles.");
                                    }
                                    5 => {
                                        ui.heading(egui::RichText::new("Color Management & Eyedropper").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Bottom Quick Color Palette").font(semibold_font(12.5_f32)));
                                        ui.label("• Left-click any swatch to set Fill / Text Color. Right-click or Shift + Left-click to set Border / Text Outline Color.");
                                        ui.label("• Click the leftmost '✕' button to clear Fill (left-click) or clear Border / Text Outline (right-click).");
                                        ui.label("• Use the Fill and Outline color pickers for custom RGBA values, or switch document palettes via Page -> Color Scheme.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Precision Raster Eyedropper (I)").font(semibold_font(12.5_f32)));
                                        ui.label("• Press 'I' or click '💧' on the left tool rail to activate the Eyedropper.");
                                        ui.label("• Hover over any element, photo, seal, gradient, or outlined text to inspect its exact #RRGGBB color in the floating magnifier badge.");
                                        ui.label("• Left-click samples into Active Fill (and applies to the current selection); Right-click or Shift-click samples into Active Outline.");
                                        ui.label("• You can also click '💧 Pick' next to any color property in the right Properties Inspector for a targeted 1-click sample.");
                                    }
                                    6 => {
                                        ui.heading(egui::RichText::new("Serialized Decals & Dynamic Tokens").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);
                                        ui.label("Oxide Studio Publisher natively automates sequential numbering for municipal delivery vehicle stickers, tickets, permits, and receipts — no mail merge required.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Supported Dynamic Tokens").font(semibold_font(12.5_f32)));
                                        ui.label("• {#serial} — Consecutive serial number (increments per page or per imposed N-Up tile).");
                                        ui.label("• {#page} or {#p} — Formatted page number (respects 'Show on first page').");
                                        ui.label("• {#total} — Total page count in the publication.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Step-by-Step Serialized Decal Production").font(semibold_font(12.5_f32)));
                                        ui.label("1. Open Page -> Page Setup and set your decal size (e.g., 3.5 × 3.5 in or 4.5 × 4.0 in) with 0.125 in (9 pt) bleed.");
                                        ui.label("2. Design your single decal artwork and insert a serial box via Insert -> # Auto Page / Serial Numbers -> Serial Number Decal ({#serial}).");
                                        ui.label("3. Open Insert -> Format Page Numbers..., pick 'Zero-Padded 5-Digit (00001)', and set your starting number (e.g., 841).");
                                        ui.label("4. Press Ctrl+P, select A4 paper, choose 'Multiple copies per sheet', and enter the total tiles needed.");
                                        ui.label("5. Export PDF or Print — every tile across every sheet automatically increments (#00841, #00842, #00843...).");
                                    }
                                    7 => {
                                        ui.heading(egui::RichText::new("Prepress, Preflight & Print Imposition").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Bleed, Trim & Safe Zones").font(semibold_font(12.5_f32)));
                                        ui.label("• Trim Line: Exact finished cut size of your piece.");
                                        ui.label("• Bleed Zone (9 pt / 0.125 in): Extend full-bleed backgrounds and photos past the trim edge to prevent white slivers after guillotine cutting.");
                                        ui.label("• Safe Zone (Margins): Keep text, logos, and serial numbers inside the cyan margin guide.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Preflight Quality Audit").font(semibold_font(12.5_f32)));
                                        ui.label("• Open the '🖨 Print' deck in the right inspector to check for Overset Text, Low Image DPI (< 200 / 300 DPI), Hairline Strokes (< 0.35 pt), and Bleed Boundary Alerts. Click any issue to jump straight to the element.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Print & Multi-Up Layout Setup (Ctrl+P)").font(semibold_font(12.5_f32)));
                                        ui.label("• Modes: One page per sheet (1:1), Multiple copies per sheet (Step & Repeat), or Multiple pages per sheet (Sequential N-Up).");
                                        ui.label("• Auto-Yield Optimizer: Automatically tests Portrait vs. Landscape sheet orientation to maximize tiles per sheet and reduce paper waste.");
                                        ui.label("• Layout Options: Configure First Sheet start row/column (for partially used sticker sheets), side/top margins, tile gaps, cut borders, and crop marks.");
                                        ui.label("• Output Options: Choose 300 DPI (Fast Press) or 600 DPI (Ultra), and enable '⇄ Mirror Output' for inside-glass decals or heat-transfer/sublimation printing.");
                                    }
                                    _ => {
                                        ui.heading(egui::RichText::new("Keyboard Shortcuts Reference").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);
                                        egui::Grid::new("guide_shortcuts_grid").striped(true).min_col_width(175.0_f32).show(ui, |ui| {
                                            ui.label(egui::RichText::new("Shortcut").font(semibold_font(11.5_f32)));
                                            ui.label(egui::RichText::new("Action").font(semibold_font(11.5_f32)));
                                            ui.end_row();

                                            ui.label("V"); ui.label("Pointer / Selection Tool"); ui.end_row();
                                            ui.label("Esc"); ui.label("Exit Eyedropper / Crop Mode, finish inline editing, cancel dialogs & prompts"); ui.end_row();
                                            ui.label("H / Space + Drag"); ui.label("Hand / Pan Canvas Viewport"); ui.end_row();
                                            ui.label("I"); ui.label("Eyedropper Color Picker Tool"); ui.end_row();
                                            ui.label("T / P / G"); ui.label("Text Frame / Picture Frame / Table Grid"); ui.end_row();
                                            ui.label("R / O / L"); ui.label("Rectangle / Ellipse / Line Tool"); ui.end_row();
                                            ui.label("F1"); ui.label("Open Help Center"); ui.end_row();
                                            ui.label("F2"); ui.label("Edit Selected Text Frame or Table Cell"); ui.end_row();
                                            ui.label("Ctrl + [ / Ctrl + ]"); ui.label("Decrease / Increase Font Size by 1 pt"); ui.end_row();
                                            ui.label("Ctrl + M"); ui.label("Toggle Master Page Editing View"); ui.end_row();
                                            ui.label("Ctrl + ;"); ui.label("Toggle Ruler Guidelines Visibility"); ui.end_row();
                                            ui.label("Ctrl + \\"); ui.label("Toggle Right Studio Inspector"); ui.end_row();
                                            ui.label("Ctrl + 0 / Ctrl + 1"); ui.label("Fit Page to Window / 100% Zoom"); ui.end_row();
                                            ui.label("Ctrl + N / O"); ui.label("New Blank Document / Open Project"); ui.end_row();
                                            ui.label("Ctrl + S / Ctrl + Shift + S"); ui.label("Save Project / Save Project As (.oxpub)"); ui.end_row();
                                            ui.label("Ctrl + E / Ctrl + P"); ui.label("Export PDF / Print & Multi-Up Setup"); ui.end_row();
                                            ui.label("Ctrl + Z / Ctrl + Y"); ui.label("Undo / Redo"); ui.end_row();
                                            ui.label("Ctrl + C / X / V / D"); ui.label("Copy / Cut / Paste / Duplicate"); ui.end_row();
                                            ui.label("Arrow / Shift + Arrow"); ui.label("Nudge Selected Object 1 pt / 10 pt"); ui.end_row();
                                            ui.label("Delete / Backspace"); ui.label("Delete Selected Element or Guideline"); ui.end_row();
                                            ui.label("Home / Ctrl + Shift + ]"); ui.label("Bring Selected Element to Front"); ui.end_row();
                                            ui.label("End / Ctrl + Shift + ["); ui.label("Send Selected Element to Back"); ui.end_row();
                                            ui.label("Shift + H / Shift + V"); ui.label("Flip Selected Element Horizontal / Vertical"); ui.end_row();
                                        });
                                    }
                                }
                            });

                            ui.separator();
                            ui.horizontal(|ui| {
                                let can_prev = self.help_guide_tab > 0;
                                if ui.add_enabled(can_prev, egui::Button::new("◀ Previous")).clicked() {
                                    self.help_guide_tab -= 1;
                                }
                                let can_next = self.help_guide_tab + 1 < HELP_CHAPTERS.len();
                                if ui.add_enabled(can_next, egui::Button::new("Next ▶")).clicked() {
                                    self.help_guide_tab += 1;
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.button("Close").clicked() {
                                        self.show_help_guide_dialog = false;
                                    }
                                });
                            });
                        });
                    });
                });
            if !open {
                self.show_help_guide_dialog = false;
            }
        }

        // Workflow windows owned by ui_workflow.rs: mandatory recovery prompt, background job
        // progress/cancel, Data Merge dialog and Spread Preview. Called unconditionally each frame
        // (it checks its own flags); drawn after the local dialogs so recovery/progress sit on top.
        self.render_workflow_windows(ctx);

        // Expire inspector edit sessions once focus / pointer interaction ends.
        edit_session_maintain(ctx);
    }
}

#[cfg(test)]
mod ui_helper_tests {
    use super::*;

    #[test]
    fn modal_flags_default_to_closed() {
        assert!(!any_dialog_flag(&DialogFlags::default()));
    }

    #[test]
    fn toolbar_label_truncation_is_unicode_safe() {
        assert_eq!(truncate_for_toolbar("Short", 10), "Short");
        assert_eq!(truncate_for_toolbar("1234567890", 10), "1234567890");
        let truncated = truncate_for_toolbar("1234567890X", 10);
        assert_eq!(truncated.chars().count(), 10);
        assert!(truncated.ends_with('…'));
        // Multi-byte characters must not panic or be split mid-codepoint.
        let unicode = truncate_for_toolbar("Picture: 日本語のファイル名.png", 12);
        assert!(unicode.chars().count() <= 12);
        assert!(unicode.ends_with('…'));
    }

    #[test]
    fn each_dialog_flag_opens_modal_state() {
        let variants: [fn(&mut DialogFlags); 15] = [
            |f| f.recovery = true,
            |f| f.page_number = true,
            |f| f.insert_page = true,
            |f| f.print_setup = true,
            |f| f.print_layout_options = true,
            |f| f.page_setup = true,
            |f| f.layout_guides = true,
            |f| f.sheet_imposition = true,
            |f| f.exit_confirm = true,
            |f| f.about = true,
            |f| f.help = true,
            |f| f.pending_close = true,
            |f| f.page_rename = true,
            |f| f.data_merge = true,
            |f| f.spread_preview = true,
        ];
        for set in variants {
            let mut flags = DialogFlags::default();
            set(&mut flags);
            assert!(any_dialog_flag(&flags));
        }
    }

    #[test]
    fn valid_range_status_shows_count() {
        let result: Result<Vec<usize>, String> = Ok(vec![0, 1, 2]);
        let (label, err) = range_status_label(&result, 5, "Sheets");
        assert_eq!(label, "(3 of 5 sheets)");
        assert!(err.is_none());
    }

    #[test]
    fn invalid_range_status_exposes_error() {
        let result: Result<Vec<usize>, String> = Err("bad range 'x'".to_string());
        let (label, err) = range_status_label(&result, 5, "Pages");
        assert_eq!(label, "(invalid range — 0 of 5 pages)");
        assert_eq!(err.as_deref(), Some("bad range 'x'"));
    }

    #[test]
    fn drag_session_spans_frames_but_a_new_press_starts_a_new_snapshot() {
        let key = EditSessionKey {
            tab: 0,
            master: false,
            page_id: 1,
            elem_id: 2,
        };
        let drag = EditSession {
            key,
            focus_id: None,
            created_frame: 7,
        };
        // Same frame the press created the session: keep it (slider/drag press changes the value).
        assert!(edit_session_continues(&drag, key, None, true, 7));
        // A later pointer press starts a separate interaction => a new undo snapshot.
        assert!(!edit_session_continues(&drag, key, None, true, 8));
        // While dragging, no press event => same session.
        assert!(edit_session_continues(&drag, key, None, false, 8));
    }

    #[test]
    fn focused_field_session_ends_when_focus_moves_or_is_lost() {
        let key = EditSessionKey {
            tab: 0,
            master: false,
            page_id: 1,
            elem_id: 2,
        };
        let field_id = egui::Id::new("field");
        let session = EditSession {
            key,
            focus_id: Some(field_id),
            created_frame: 1,
        };
        assert!(edit_session_continues(
            &session,
            key,
            Some(field_id),
            true,
            9
        ));
        assert!(!edit_session_continues(
            &session,
            key,
            Some(egui::Id::new("other")),
            false,
            9
        ));
        assert!(!edit_session_continues(&session, key, None, false, 9));
    }

    #[test]
    fn trim_slider_pins_full_image_unrotated() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let crop0 = ImageCrop::default();
        let crop_new = ImageCrop {
            left: 0.2,
            ..ImageCrop::default()
        };
        let (new_rect, crop) =
            pin_full_image_for_new_crop(rect, 0.0, false, false, &crop0, &crop_new);
        assert!((new_rect.left() - 20.0).abs() < 1e-3);
        assert!((new_rect.right() - 100.0).abs() < 1e-3);
        assert!((new_rect.width() - 80.0).abs() < 1e-3);
        assert_eq!(crop, crop_new);
        let full_new = crate::ui_canvas::picture_full_rect(new_rect, &crop, false, false);
        assert!((full_new.left() - 0.0).abs() < 1e-3);
        assert!((full_new.width() - 100.0).abs() < 1e-3);
        assert!((full_new.height() - 100.0).abs() < 1e-3);
    }

    #[test]
    fn trim_slider_pins_full_image_with_flip() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let crop0 = ImageCrop::default();
        let crop_new = ImageCrop {
            left: 0.2,
            ..ImageCrop::default()
        };
        let (new_rect, crop) =
            pin_full_image_for_new_crop(rect, 0.0, true, false, &crop0, &crop_new);
        // Flip H: image-space left trim is displayed on the right -> right edge moves left.
        assert!((new_rect.left() - 0.0).abs() < 1e-3);
        assert!((new_rect.right() - 80.0).abs() < 1e-3);
        let full_new = crate::ui_canvas::picture_full_rect(new_rect, &crop, true, false);
        assert!((full_new.left() - 0.0).abs() < 1e-3);
        assert!((full_new.width() - 100.0).abs() < 1e-3);
    }

    #[test]
    fn trim_slider_rotated_full_image_footprint_stays_fixed() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(100.0, 100.0));
        let crop0 = ImageCrop::default();
        let crop_new = ImageCrop {
            right: 0.2,
            ..ImageCrop::default()
        };
        let rotation = 90.0_f32;
        let full0 = crate::ui_canvas::picture_full_rect(rect, &crop0, false, false);
        let (new_rect, crop) =
            pin_full_image_for_new_crop(rect, rotation, false, false, &crop0, &crop_new);
        let full1 = crate::ui_canvas::picture_full_rect(new_rect, &crop, false, false);
        let world_corners = |r: egui::Rect, full: egui::Rect| -> Vec<(i32, i32)> {
            let c = r.center();
            let rad = rotation.to_radians();
            let (s, co) = (rad.sin(), rad.cos());
            let mut pts: Vec<(i32, i32)> = [
                full.left_top(),
                full.right_top(),
                full.right_bottom(),
                full.left_bottom(),
            ]
            .into_iter()
            .map(|p| {
                let dx = p.x - c.x;
                let dy = p.y - c.y;
                let x = c.x + dx * co - dy * s;
                let y = c.y + dx * s + dy * co;
                ((x * 100.0).round() as i32, (y * 100.0).round() as i32)
            })
            .collect();
            pts.sort();
            pts
        };
        assert_eq!(world_corners(rect, full0), world_corners(new_rect, full1));
    }

    #[test]
    fn spread_pair_index_uses_facing_page_pairs() {
        assert_eq!(spread_preview_pair_index(0, 5), 0);
        assert_eq!(spread_preview_pair_index(1, 5), 0);
        assert_eq!(spread_preview_pair_index(2, 5), 1);
        assert_eq!(spread_preview_pair_index(4, 5), 2);
        assert_eq!(spread_preview_pair_index(99, 4), 1);
        assert_eq!(spread_preview_pair_index(0, 0), 0);
    }

    #[test]
    fn booklet_selection_flips_only_portrait_targets() {
        assert_eq!(
            booklet_landscape_target(PageFormat::A4Portrait),
            PageFormat::A4Landscape
        );
        assert_eq!(
            booklet_landscape_target(PageFormat::LetterPortrait),
            PageFormat::LetterLandscape
        );
        assert_eq!(
            booklet_landscape_target(PageFormat::A4Landscape),
            PageFormat::A4Landscape
        );
        match booklet_landscape_target(PageFormat::Tabloid) {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => assert!(width_pt > height_pt),
            other => panic!("expected landscape custom Tabloid, got {:?}", other),
        }
        match booklet_landscape_target(PageFormat::Custom {
            width_pt: 300.0,
            height_pt: 500.0,
        }) {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => {
                assert_eq!(width_pt, 500.0);
                assert_eq!(height_pt, 300.0);
            }
            other => panic!("expected swapped custom page, got {:?}", other),
        }
    }

    #[test]
    fn page_rename_validation_trims_and_rejects_empty_names() {
        assert_eq!(page_rename_valid_name("  Cover  "), Ok("Cover".to_string()));
        assert!(page_rename_valid_name("   ").is_err());
        assert!(page_rename_valid_name("").is_err());
    }

    #[test]
    fn inspector_propagation_skips_single_group_but_covers_multi_selection() {
        assert!(!inspector_propagates_to_selection(1, false));
        assert!(!inspector_propagates_to_selection(3, true));
        assert!(inspector_propagates_to_selection(2, false));
        assert!(inspector_propagates_to_selection(5, false));
    }

    #[test]
    fn pdf_quality_labels_cover_all_presets() {
        for q in [
            PdfJpegQuality::Auto,
            PdfJpegQuality::Compact,
            PdfJpegQuality::High,
            PdfJpegQuality::Maximum,
        ] {
            assert!(!pdf_quality_label(q).is_empty());
        }
    }
}
