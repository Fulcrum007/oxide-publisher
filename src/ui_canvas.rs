use crate::icons;
use crate::rich_text::{FlowFrameSpec, RichFrameLayout, RichLine, RichSpan, StyledRange};
use crate::text_layout::{self, TextMeasurer};
use crate::text_story::{StoryChainLayout, StoryFrameLayout};
use crate::theme::tokens::*;
use crate::ui_kit;
use crate::*;
use eframe::egui;
use std::collections::BTreeMap;

fn pending_inline_text_editor_focus_id(edit_id: ElementId) -> egui::Id {
    egui::Id::new(("oxide_pending_inline_text_editor_focus", edit_id))
}

/// Queue a focus handoff for the next editor frame. This must not request focus directly: the
/// editor widget does not exist yet in the click frame, and focusing an unrendered widget makes
/// egui emit an AccessKit focus node that is absent from the same frame's tree.
fn mark_pending_inline_text_editor_focus(ctx: &egui::Context, edit_id: ElementId) {
    ctx.data_mut(|d| {
        d.insert_temp(pending_inline_text_editor_focus_id(edit_id), true);
    });
}

fn pending_inline_text_editor_focus(ctx: &egui::Context, edit_id: ElementId) -> bool {
    ctx.data(|d| {
        d.get_temp::<bool>(pending_inline_text_editor_focus_id(edit_id))
            .unwrap_or(false)
    })
}

fn clear_pending_inline_text_editor_focus(ctx: &egui::Context, edit_id: ElementId) {
    ctx.data_mut(|d| {
        d.insert_temp(pending_inline_text_editor_focus_id(edit_id), false);
    });
}

impl OxidePublisherApp {
    /// Resolve which frame should host the inline editor for a threaded story: the frame that
    /// contains the caret (or the last frame with content when the caret is at the story end).
    /// Returns the anchor frame and the raw byte offset where that frame's text begins.
    fn resolve_text_edit_anchor(&mut self, ctx: &egui::Context) -> Option<(ElementId, usize)> {
        let edit_id = self.editing_text_id?;
        let resolved = {
            let (elements, page_index, active_container) = if self.doc.editing_master_page {
                (
                    &self.doc.master_page.elements,
                    self.doc.active_page_idx,
                    crate::text_story::StoryContainer::Master,
                )
            } else {
                (
                    &self.doc.pages.get(self.doc.active_page_idx)?.elements,
                    self.doc.active_page_idx,
                    crate::text_story::StoryContainer::Page(self.doc.active_page_idx),
                )
            };
            // The inline editor edits the story head; it is shown on the head's page. For a
            // cross-page continuation click the editor begins by switching to that page, so a
            // different active page here means the user navigated away: end editing safely.
            let scope = crate::text_story::StoryScope::new(&self.doc);
            if scope.container_of(edit_id) != Some(active_container) {
                return None;
            }
            let elem = elements.get(&edit_id)?;
            let ElementPayload::TextFrame { text, .. } = &elem.payload else {
                return None;
            };
            let raw_len = text.len();
            // The caret offset is set by the click that opened the editor (or defaults to the
            // story end for F2 / insert actions); start-editing frames use it too so a click at a
            // character anchors the editor in that character's frame.
            let mut caret = self.text_edit_caret.unwrap_or(raw_len).min(raw_len);
            while caret > 0 && !text.is_char_boundary(caret) {
                caret -= 1;
            }
            let (head, chain) = scope.chain(edit_id);
            if head != edit_id {
                return None;
            }
            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &self.valid_font_families,
                zoom: self.viewport.zoom,
            };
            // Last frame of this story shown on the active page that currently displays lines.
            let last_active_frame_with_lines = || -> Option<(ElementId, usize)> {
                for fid in chain.iter().rev() {
                    if scope.container_of(*fid) != Some(active_container) {
                        continue;
                    }
                    if let Some(layout) = scope.layout_frame(page_index, *fid, &measurer) {
                        if let Some(first) = layout.lines.first() {
                            return Some((*fid, first.source_start));
                        }
                    }
                }
                None
            };
            let mut resolved = if chain.len() <= 1 {
                (edit_id, 0usize)
            } else {
                match scope.frame_at_story_offset(page_index, head, caret, &measurer) {
                    Some((fid, start)) => {
                        let on_active_page = scope.container_of(fid) == Some(active_container);
                        let rotated = elements
                            .get(&fid)
                            .map(|e| e.rotation_deg.abs() > 0.001_f32)
                            .unwrap_or(true);
                        if on_active_page && !rotated {
                            (fid, start)
                        } else if on_active_page {
                            // Rotated frames edit in an upright centred card; keep those on the
                            // head (the historical behaviour).
                            (edit_id, 0)
                        } else {
                            // The caret moved into a continuation on another page. Automatic page
                            // following is not part of cross-page threading: stay on this page and
                            // show the last frame of the story that is visible here.
                            last_active_frame_with_lines().unwrap_or((edit_id, 0))
                        }
                    }
                    None => (edit_id, 0),
                }
            };
            // Keep the editor in the frame the user clicked while the caret still sits on that
            // frame's boundary (or was set there by a click below its text): the boundary byte is
            // also the next frame's start, but the clicked frame is the natural host. Ignore the
            // hint for frames with no laid-out lines (empty continuations) and rotated frames,
            // which fall back to the story head as before.
            let story_has_tokens = scope
                .element(head)
                .map(|elem| match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => text.contains("{#"),
                    _ => false,
                })
                .unwrap_or(false);
            if let Some(pref) = self.text_edit_preferred_frame {
                // Token stories stay head-anchored: rich line source offsets are into expanded
                // text, so the editor's raw-text scroll cannot use a continuation's anchor.
                if !story_has_tokens
                    && pref != resolved.0
                    && chain.contains(&pref)
                    && scope.container_of(pref) == Some(active_container)
                {
                    let rotated = elements
                        .get(&pref)
                        .map(|e| e.rotation_deg.abs() > 0.001_f32)
                        .unwrap_or(true);
                    if !rotated {
                        if let Some(first_start) = scope
                            .layout_frame(page_index, pref, &measurer)
                            .and_then(|layout| layout.lines.first().map(|line| line.source_start))
                        {
                            resolved = (pref, first_start);
                        }
                    }
                }
            }
            resolved
        };
        self.text_edit_frame_id = Some(resolved.0);
        Some(resolved)
    }

    pub(crate) fn render_pasteboard(&mut self, ui: &mut egui::Ui) {
        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let canvas_rect = response.rect;
        let pal = self.palette();
        // Affinity-style frame-to-text sizing: keep standalone auto-size/artistic text frames in
        // sync with their content before layout, hit-testing and painting. Skip while a drag is in
        // flight so a manual handle drag is not fought mid-gesture; the next idle frame re-fits.
        if self.active_drag.is_none() {
            let page_index = self.doc.active_page_idx;
            let editing_master = self.doc.editing_master_page;
            let has_auto_size = {
                let elements = if editing_master {
                    &self.doc.master_page.elements
                } else {
                    self.doc
                        .pages
                        .get(page_index)
                        .map(|p| &p.elements)
                        .unwrap_or(&self.doc.master_page.elements)
                };
                elements.iter().any(|(&id, elem)| {
                    matches!(
                        elem.payload,
                        ElementPayload::TextFrame { auto_size, .. }
                            if auto_size != crate::model::TextAutoSize::Fixed
                    ) && crate::text_story::text_frame_auto_size_active(elements, id)
                })
            };
            if has_auto_size {
                // The measurer borrows the font-family set; clone it so the document can be
                // mutated by the auto-size pass in the same frame.
                let valid_families = self.valid_font_families.clone();
                let measurer = EguiRichTextMeasurer {
                    ctx: ui.ctx(),
                    valid_font_families: &valid_families,
                    zoom: self.viewport.zoom,
                };
                let changed = crate::text_story::autosize_text_frames_on_page(
                    &mut self.doc,
                    page_index,
                    editing_master,
                    &measurer,
                );
                if changed > 0 {
                    self.preflight_dirty = true;
                    ui.ctx().request_repaint();
                }
            }
        }
        // v1.6.1: while editing a threaded story, the inline editor follows the caret into the
        // linked frame that contains it. Resolve the anchor before painting so only that frame's
        // rich text is suppressed in favour of the editor overlay.
        let edit_anchor = self.resolve_text_edit_anchor(ui.ctx());
        if edit_anchor.is_none() {
            self.text_edit_frame_id = None;
        }
        // Screen rect of the active inline editor overlay (set while it renders). Canvas clicks
        // inside it belong to the TextEdit, not to element selection.
        let mut inline_editor_screen_rect: Option<egui::Rect> = None;

        let ruler_thickness = 20.0_f32;
        // Use the press origin while a button is held so a drag that started in a ruler keeps
        // being treated as a ruler interaction after the pointer crosses onto the page.
        let ruler_probe_pos = ui.input(|i| {
            if i.pointer.any_down() {
                i.pointer.press_origin().or_else(|| i.pointer.hover_pos())
            } else {
                i.pointer.hover_pos()
            }
        });
        let in_ruler_zone = if self.show_rulers {
            if let Some(pos) = ruler_probe_pos {
                pos.x < canvas_rect.min.x + ruler_thickness
                    || pos.y < canvas_rect.min.y + ruler_thickness
            } else {
                false
            }
        } else {
            false
        };

        self.active_snap_lines_x.clear();
        self.active_snap_lines_y.clear();

        // ANCHOR VIEWPORT ORIGIN TO VISIBLE CANVAS RECT
        // A selection or inline-edit start can change the height of the wrapping context strip
        // above us, moving the canvas rect between two clicks of a double-click. Keep the document
        // stationary on screen across that layout change so the second click still lands on the
        // same frame and the editor does not end before typing can reach it. Initial Fit/scroll
        // layout stays authoritative because first_frame_fit is handled just below.
        let previous_canvas_origin = self.viewport.canvas_origin;
        if !self.first_frame_fit
            && previous_canvas_origin != egui::Pos2::ZERO
            && previous_canvas_origin != canvas_rect.min
        {
            self.viewport.pan += previous_canvas_origin - canvas_rect.min;
        }
        self.viewport.canvas_origin = canvas_rect.min;

        // Keep modal canvas state consistent (stale editors, crop mode, guide selection).
        self.reconcile_canvas_state();

        // Auto-fit page to center once viewport layout has settled (skip unsettled frame-0 probe).
        // Only request the initial settle repaint (bounded); if the canvas never reaches the
        // minimum size, leave the flag set so a later natural repaint (e.g. window resize)
        // still fits the page, instead of spinning at 100% CPU forever.
        if self.first_frame_fit {
            let valid_rect = canvas_rect.width().is_finite()
                && canvas_rect.height().is_finite()
                && canvas_rect.width() >= 200.0_f32
                && canvas_rect.width() < 8000.0_f32
                && canvas_rect.height() >= 200.0_f32
                && canvas_rect.height() < 8000.0_f32;
            if valid_rect && ui.ctx().frame_nr() >= 1 {
                self.fit_page_to_window(canvas_rect);
                self.first_frame_fit = false;
            } else if ui.ctx().frame_nr() < 2 {
                ui.ctx().request_repaint();
            }
        }

        // 1. Mouse Wheel Zoom & Viewport Pan
        let zoom_delta = ui.input(|i| i.zoom_delta());
        if zoom_delta != 1.0_f32 && response.hovered() {
            if let Some(mouse) = ui.input(|i| i.pointer.hover_pos()) {
                let doc_before = self.viewport.screen_to_doc(mouse);
                self.viewport.zoom = (self.viewport.zoom * zoom_delta).clamp(0.15_f32, 6.0_f32);
                let doc_after = self.viewport.screen_to_doc(mouse);
                self.viewport.pan += (doc_after - doc_before) * self.viewport.zoom;
            }
        }

        let scroll_delta = ui.input(|i| i.raw_scroll_delta);
        if (scroll_delta.x != 0.0 || scroll_delta.y != 0.0) && response.hovered() {
            if ui.input(|i| i.modifiers.shift) {
                // egui-winit converts Shift+wheel into a horizontal Scroll(x + y, 0); accept both
                // components so horizontal pan works on every platform/wheel driver.
                self.viewport.pan.x += scroll_delta.x + scroll_delta.y;
            } else {
                // Ctrl+wheel / pinch arrives as Event::Zoom and is handled by `zoom_delta` above.
                self.viewport.pan += scroll_delta;
            }
        }

        // Rock-Solid Panning: Spacebar drag, Middle-click drag, or Hand tool!
        // (Removed unconditioned pointer drag so dragging elements NEVER causes canvas flicker or jumps!)
        let is_space_drag = response.dragged_by(egui::PointerButton::Primary)
            && ui.input(|i| i.key_down(egui::Key::Space));
        let is_middle_drag = response.dragged_by(egui::PointerButton::Middle);
        let is_hand_tool =
            self.active_tool == ToolKind::Hand && response.dragged_by(egui::PointerButton::Primary);

        if is_space_drag || is_middle_drag || is_hand_tool {
            self.viewport.pan += response.drag_delta();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }

        let pointer_pos = ui.input(|i| i.pointer.latest_pos().or_else(|| i.pointer.hover_pos()));
        if let Some(pos) = pointer_pos {
            self.mouse_doc_pos = self.viewport.screen_to_doc(pos);
        }

        // Fill Pasteboard Background
        painter.rect_filled(canvas_rect, 0.0_f32, pal.canvas_bg);

        // Printable Paper Geometry
        let page_dim = self.doc.format.dimensions_pt();
        let page_doc_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, page_dim);
        let page_screen_rect = self.viewport.doc_rect_to_screen(page_doc_rect);

        // Facing Pages view (View menu toggle; off by default). The facing page is drawn from a
        // cached 96-DPI raster beside the active paper, before the active page itself. It is a
        // read-only preview: no element rendering, handles or hit-testing run for it. A primary
        // click on the facing page only activates that page (handled below); it never reaches the
        // active page's tools. The spread pairing comes from the shared `spread_pairs` rules.
        let facing_layout = self.facing_layout();
        let facing_slot_screen_rect =
            facing_layout.map(|layout| self.viewport.doc_rect_to_screen(layout.facing_rect));
        match (facing_layout, facing_slot_screen_rect) {
            (Some(layout), Some(slot_rect)) if canvas_rect.intersects(slot_rect) => {
                match layout.neighbor {
                    Some(neighbor) => {
                        // Heading above the sheet and a drop shadow make the preview read as the
                        // separate facing page rather than as part of the active page's paper.
                        painter.text(
                            egui::pos2(slot_rect.left(), slot_rect.top() - 5.0_f32),
                            egui::Align2::LEFT_BOTTOM,
                            format!("Facing page · Page {}", neighbor.page_idx + 1),
                            egui::FontId::proportional(TYPE_CAPTION),
                            pal.text_muted,
                        );
                        let facing_shadow = slot_rect.translate(egui::vec2(5.0_f32, 6.0_f32));
                        painter.rect_filled(
                            facing_shadow,
                            0.0_f32,
                            egui::Color32::from_black_alpha(32),
                        );
                        painter.rect_filled(slot_rect, 0.0_f32, pal.paper_fill);
                        if let Some(texture) = crate::ui_workflow::facing_page_texture(
                            self,
                            ui.ctx(),
                            neighbor.page_idx,
                        ) {
                            painter.image(
                                texture.id(),
                                slot_rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0_f32, 0.0_f32),
                                    egui::pos2(1.0_f32, 1.0_f32),
                                ),
                                egui::Color32::WHITE,
                            );
                        } else {
                            // The GDI+ rasterizer is unavailable (non-Windows) or failed: keep
                            // the sheet and state the preview shortage instead of an empty page.
                            painter.text(
                                slot_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "Preview unavailable",
                                egui::FontId::proportional(TYPE_LABEL),
                                pal.text_muted,
                            );
                        }
                        painter.rect_stroke(
                            slot_rect,
                            0.0_f32,
                            egui::Stroke::new(1.0_f32, pal.paper_border),
                        );
                    }
                    None => {
                        // Last unpaired left page (odd page count) or a single-page document:
                        // reserve the facing slot and show a clear no-image status.
                        painter.rect_filled(slot_rect, 0.0_f32, pal.surface);
                        painter.rect_stroke(
                            slot_rect,
                            0.0_f32,
                            egui::Stroke::new(1.0_f32, pal.border),
                        );
                        let (title, detail) = if self.doc.pages.len() <= 1 {
                            ("Single page", "No facing page in this document")
                        } else {
                            ("No facing page", "This is the last, unpaired page")
                        };
                        painter.text(
                            slot_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            title,
                            egui::FontId::proportional(TYPE_LABEL),
                            pal.text_muted,
                        );
                        painter.text(
                            slot_rect.center() + egui::vec2(0.0_f32, 18.0_f32),
                            egui::Align2::CENTER_CENTER,
                            detail,
                            egui::FontId::proportional(TYPE_CAPTION),
                            pal.text_muted,
                        );
                    }
                }
            }
            _ => {}
        }
        // Release the facing texture whenever no real facing page is shown, so GPU memory stays
        // bounded to the single page currently on screen. (No-op while the view is off.)
        if facing_layout.and_then(|layout| layout.neighbor).is_none() {
            crate::ui_workflow::clear_facing_page_cache(ui.ctx());
        }

        // Remember whether the current primary press started on the facing preview. egui clears
        // `press_origin` on release, so this survives to the click frame and stops that click from
        // falling through to the active page's tools. It is cleared at the end of the release
        // frame (see the end of this function).
        if ui.input(|i| i.pointer.primary_pressed()) {
            let press_origin = ui.input(|i| i.pointer.press_origin());
            self.facing_press_origin = match (facing_layout, press_origin) {
                (Some(layout), Some(origin))
                    if !in_ruler_zone
                        && facing_page_at_screen_pos(&self.viewport, &layout, origin).is_some() =>
                {
                    Some(origin)
                }
                _ => None,
            };
        }
        let facing_press_started = facing_layout.is_some_and(|layout| layout.neighbor.is_some())
            && self.facing_press_origin.is_some();
        let facing_hover = facing_layout.is_some_and(|layout| {
            !in_ruler_zone
                && response.hover_pos().is_some_and(|pos| {
                    facing_page_at_screen_pos(&self.viewport, &layout, pos).is_some()
                })
        });

        // Paper Drop Shadow
        let shadow_rect = page_screen_rect.translate(egui::vec2(5.0_f32, 6.0_f32));
        painter.rect_filled(shadow_rect, 0.0_f32, egui::Color32::from_black_alpha(45));

        // White Paper Sheet
        painter.rect_filled(page_screen_rect, 0.0_f32, pal.paper_fill);
        painter.rect_stroke(
            page_screen_rect,
            0.0_f32,
            egui::Stroke::new(1.0_f32, pal.paper_border),
        );

        // Alignment Grid (High-Visibility Engineering & DTP Grid Drawn ON Paper & Pasteboard)
        // Low-end optimization: culls grid lines strictly to the visible canvas_rect intersection!
        if self.show_grid {
            let (step_pt, major_mult) = match self.doc.unit_system {
                UnitSystem::Inches => (18.0_f32, 4), // 0.25 in minor, 1.0 in major (72 pt)
                UnitSystem::Millimeters => (5.0_f32 * POINTS_PER_MM, 2), // 5 mm minor, 10 mm major (~28.35 pt)
                UnitSystem::Points => (18.0_f32, 4),
            };

            let step_screen = step_pt * self.viewport.zoom;
            let draw_minor = step_screen >= 7.0_f32;
            let effective_step = if draw_minor {
                step_pt
            } else {
                step_pt * major_mult as f32
            };

            // The grid is drawn on the paper (white in both themes); palette border tokens give
            // a quiet light-mode grid and a crisp slate grid in dark mode without RGB literals.
            let minor_color = pal.border;
            let major_color = pal.paper_border;

            // Cull to visible document region
            let vis_doc_min = self.viewport.screen_to_doc(canvas_rect.min);
            let vis_doc_max = self.viewport.screen_to_doc(canvas_rect.max);
            let start_gx = (vis_doc_min.x.max(0.0_f32) / effective_step).floor() * effective_step;
            let end_gx = (vis_doc_max.x.min(page_dim.x) / effective_step).ceil() * effective_step;

            let mut gx = start_gx;
            while gx <= end_gx + 0.1_f32 {
                let is_major = ((gx / step_pt).round() as usize).is_multiple_of(major_mult);
                let sx = page_screen_rect.left() + gx * self.viewport.zoom;
                let stroke_w = if is_major { 1.0_f32 } else { 0.5_f32 };
                let stroke_c = if is_major { major_color } else { minor_color };
                painter.line_segment(
                    [
                        egui::pos2(sx, page_screen_rect.top()),
                        egui::pos2(sx, page_screen_rect.bottom()),
                    ],
                    egui::Stroke::new(stroke_w, stroke_c),
                );
                gx += effective_step;
            }

            let start_gy = (vis_doc_min.y.max(0.0_f32) / effective_step).floor() * effective_step;
            let end_gy = (vis_doc_max.y.min(page_dim.y) / effective_step).ceil() * effective_step;

            let mut gy = start_gy;
            while gy <= end_gy + 0.1_f32 {
                let is_major = ((gy / step_pt).round() as usize).is_multiple_of(major_mult);
                let sy = page_screen_rect.top() + gy * self.viewport.zoom;
                let stroke_w = if is_major { 1.0_f32 } else { 0.5_f32 };
                let stroke_c = if is_major { major_color } else { minor_color };
                painter.line_segment(
                    [
                        egui::pos2(page_screen_rect.left(), sy),
                        egui::pos2(page_screen_rect.right(), sy),
                    ],
                    egui::Stroke::new(stroke_w, stroke_c),
                );
                gy += effective_step;
            }

            // Subtle pasteboard grid dots outside paper (culled to visible canvas)
            let pb_step = 72.0_f32; // 1 in pasteboard dots
            let start_px = (vis_doc_min.x / pb_step).floor() * pb_step;
            let end_px = (vis_doc_max.x / pb_step).ceil() * pb_step;
            let start_py = (vis_doc_min.y / pb_step).floor() * pb_step;
            let end_py = (vis_doc_max.y / pb_step).ceil() * pb_step;

            let mut px = start_px;
            while px <= end_px {
                let mut py = start_py;
                while py <= end_py {
                    let in_paper = px >= 0.0 && px <= page_dim.x && py >= 0.0 && py <= page_dim.y;
                    if !in_paper {
                        let s = self.viewport.doc_to_screen(egui::pos2(px, py));
                        painter.circle_filled(s, 1.0_f32, egui::Color32::from_black_alpha(35));
                    }
                    py += pb_step;
                }
                px += pb_step;
            }
        }

        // Margin Safe Zone Guides
        if self.doc.guides.show_margins {
            let m = self.doc.margins;
            let margin_doc = egui::Rect::from_min_max(
                egui::pos2(m.inside_left, m.top),
                egui::pos2(page_dim.x - m.outside_right, page_dim.y - m.bottom),
            );
            painter.rect_stroke(
                self.viewport.doc_rect_to_screen(margin_doc),
                0.0_f32,
                egui::Stroke::new(1.0_f32, pal.margin_guide),
            );
        }

        // Commercial Bleed Boundary Guide
        if self.doc.guides.show_bleed && self.doc.margins.bleed > 0.0_f32 {
            let b = self.doc.margins.bleed;
            let bleed_doc = egui::Rect::from_min_max(
                egui::pos2(-b, -b),
                egui::pos2(page_dim.x + b, page_dim.y + b),
            );
            painter.rect_stroke(
                self.viewport.doc_rect_to_screen(bleed_doc),
                0.0_f32,
                egui::Stroke::new(1.0_f32, pal.bleed_guide),
            );
        }

        // Typographic Baseline Alignment Grid
        if self.doc.guides.show_baseline_guides {
            let spacing = self.doc.guides.baseline_spacing_pt.max(4.0_f32);
            let m = self.doc.margins;
            let x0 = self
                .viewport
                .doc_to_screen(egui::pos2(m.inside_left, 0.0))
                .x;
            let x1 = self
                .viewport
                .doc_to_screen(egui::pos2(page_dim.x - m.outside_right, 0.0))
                .x;
            let mut y = m.top;
            while y <= page_dim.y - m.bottom {
                let sy = self.viewport.doc_to_screen(egui::pos2(0.0, y)).y;
                if sy >= canvas_rect.top() && sy <= canvas_rect.bottom() {
                    painter.line_segment(
                        [egui::pos2(x0, sy), egui::pos2(x1, sy)],
                        egui::Stroke::new(0.6_f32, pal.baseline_guide),
                    );
                }
                y += spacing;
            }
        }

        // Layout Grid Guides (Columns & Rows with Gutters following Publisher settings)
        if self.doc.guides.show_columns {
            let m = self.doc.margins;
            let usable_w = (page_dim.x - m.inside_left - m.outside_right).max(10.0);
            let usable_h = (page_dim.y - m.top - m.bottom).max(10.0);
            let guide_stroke = egui::Stroke::new(1.0_f32, pal.column_guide);

            // Columns Guide Lines
            let cols = (self.doc.guides.columns_count as f32).max(1.0);
            let col_gut = self.doc.guides.column_gutter_pt;
            let col_w = if cols > 1.0 {
                ((usable_w - col_gut * (cols - 1.0)) / cols).max(1.0)
            } else {
                usable_w
            };
            let top_y = m.top;
            let bot_y = page_dim.y - m.bottom;

            for c in 0..self.doc.guides.columns_count {
                let lx = m.inside_left + c as f32 * (col_w + col_gut);
                let rx = lx + col_w;

                // Column boundary guide lines from top margin to bottom margin
                let p0_l = self.viewport.doc_to_screen(egui::pos2(lx, top_y));
                let p1_l = self.viewport.doc_to_screen(egui::pos2(lx, bot_y));
                painter.line_segment([p0_l, p1_l], guide_stroke);

                let p0_r = self.viewport.doc_to_screen(egui::pos2(rx, top_y));
                let p1_r = self.viewport.doc_to_screen(egui::pos2(rx, bot_y));
                painter.line_segment([p0_r, p1_r], guide_stroke);

                if self.doc.guides.show_center_guides || self.doc.guides.show_row_center_guides {
                    let cx = lx + col_w * 0.5;
                    let p0 = self.viewport.doc_to_screen(egui::pos2(cx, top_y));
                    let p1 = self.viewport.doc_to_screen(egui::pos2(cx, bot_y));
                    painter.line_segment([p0, p1], egui::Stroke::new(1.0_f32, pal.center_guide));
                }
            }

            // Rows Guide Lines
            let rows = (self.doc.guides.row_guides_count as f32).max(1.0);
            let row_gut = self.doc.guides.row_gutter_pt;
            let row_h = if rows > 1.0 {
                ((usable_h - row_gut * (rows - 1.0)) / rows).max(1.0)
            } else {
                usable_h
            };
            let left_x = m.inside_left;
            let right_x = page_dim.x - m.outside_right;

            for r in 0..self.doc.guides.row_guides_count {
                let ty = m.top + r as f32 * (row_h + row_gut);
                let by = ty + row_h;

                let p0_t = self.viewport.doc_to_screen(egui::pos2(left_x, ty));
                let p1_t = self.viewport.doc_to_screen(egui::pos2(right_x, ty));
                painter.line_segment([p0_t, p1_t], guide_stroke);

                let p0_b = self.viewport.doc_to_screen(egui::pos2(left_x, by));
                let p1_b = self.viewport.doc_to_screen(egui::pos2(right_x, by));
                painter.line_segment([p0_b, p1_b], guide_stroke);

                if self.doc.guides.show_center_guides || self.doc.guides.show_row_center_guides {
                    let cy = ty + row_h * 0.5;
                    let p0 = self.viewport.doc_to_screen(egui::pos2(left_x, cy));
                    let p1 = self.viewport.doc_to_screen(egui::pos2(right_x, cy));
                    painter.line_segment([p0, p1], egui::Stroke::new(1.0_f32, pal.center_guide));
                }
            }
        }

        // Render User Guidelines (Optional, Selectable, and Draggable)
        if self.doc.guides.show_user_guides {
            for (g_idx, ug) in self.doc.user_guides.iter().enumerate() {
                let is_sel = self.selected_user_guide == Some(g_idx);
                // Selected guides stay distinct from royal-blue user guides: amber in light mode,
                // and the strong paper-safe handle ink in dark mode (amber would wash out on white).
                let g_col = if is_sel {
                    if self.dark_mode {
                        pal.handle_border
                    } else {
                        pal.warning
                    }
                } else {
                    pal.user_guide
                };
                let g_width = if is_sel { 1.8_f32 } else { 1.0_f32 };
                let stroke = egui::Stroke::new(g_width, g_col);

                match ug.orientation {
                    GuideOrientation::Horizontal => {
                        let s_y = self
                            .viewport
                            .doc_to_screen(egui::pos2(0.0_f32, ug.position_pt))
                            .y;
                        painter.line_segment(
                            [
                                egui::pos2(canvas_rect.left(), s_y),
                                egui::pos2(canvas_rect.right(), s_y),
                            ],
                            stroke,
                        );
                        if is_sel {
                            painter.circle_filled(
                                egui::pos2(page_screen_rect.left(), s_y),
                                3.5_f32,
                                g_col,
                            );
                            painter.circle_filled(
                                egui::pos2(page_screen_rect.right(), s_y),
                                3.5_f32,
                                g_col,
                            );
                        }
                    }
                    GuideOrientation::Vertical => {
                        let s_x = self
                            .viewport
                            .doc_to_screen(egui::pos2(ug.position_pt, 0.0_f32))
                            .x;
                        painter.line_segment(
                            [
                                egui::pos2(s_x, canvas_rect.top()),
                                egui::pos2(s_x, canvas_rect.bottom()),
                            ],
                            stroke,
                        );
                        if is_sel {
                            painter.circle_filled(
                                egui::pos2(s_x, page_screen_rect.top()),
                                3.5_f32,
                                g_col,
                            );
                            painter.circle_filled(
                                egui::pos2(s_x, page_screen_rect.bottom()),
                                3.5_f32,
                                g_col,
                            );
                        }
                    }
                }
            }
        }

        // Render Master Page Elements (dimmed background, rotation-aware, frustum culled)
        if self.doc.show_master_items && !self.doc.editing_master_page {
            for elem in self.doc.master_page.elements.values() {
                let is_layer_visible = self
                    .doc
                    .layers
                    .iter()
                    .find(|l| l.id == elem.layer_id)
                    .map(|l| l.visible)
                    .unwrap_or(true);
                if !elem.visible || !is_layer_visible {
                    continue;
                }
                let r_screen = self.viewport.doc_rect_to_screen(elem.rect());
                // Low-end optimization: cull off-screen master page elements (rotation slack included)!
                let cull_expand = (r_screen.width().max(r_screen.height())) * 0.6_f32;
                if !canvas_rect.intersects(r_screen.expand(cull_expand)) {
                    continue;
                }
                let center = r_screen.center();
                let rad = elem.rotation_deg.to_radians();
                let rot_pt = |p: egui::Pos2| -> egui::Pos2 {
                    let dx = p.x - center.x;
                    let dy = p.y - center.y;
                    egui::pos2(
                        center.x + dx * rad.cos() - dy * rad.sin(),
                        center.y + dx * rad.sin() + dy * rad.cos(),
                    )
                };
                let rot_rect_pts = |r: egui::Rect| -> Vec<egui::Pos2> {
                    vec![
                        rot_pt(r.left_top()),
                        rot_pt(r.right_top()),
                        rot_pt(r.right_bottom()),
                        rot_pt(r.left_bottom()),
                    ]
                };
                match &elem.payload {
                    ElementPayload::TextFrame {
                        text,
                        style,
                        columns,
                        column_gutter_pt,
                        vertical_align,
                        padding_pt,
                        ..
                    } => {
                        let display_text = self
                            .doc
                            .format_text_for_page(text, self.doc.active_page_idx);
                        if !display_text.is_empty() {
                            let font_family = resolve_safe_font_family(
                                &self.valid_font_families,
                                &style.font_family,
                                style.bold,
                                style.italic,
                            );
                            // Dimmed master text uses the same shared wrapping / columns / auto-fit
                            // as the active page, so master headers/footers line up with page text.
                            let text_layout = layout_canvas_text(
                                ui.ctx(),
                                self.viewport.zoom,
                                &font_family,
                                &display_text,
                                style,
                                elem.width,
                                elem.height,
                                *padding_pt,
                                *columns,
                                *column_gutter_pt,
                            );
                            let metrics = text_layout.metrics;
                            let zoom = self.viewport.zoom;
                            let fitted = text_layout.result.font_size;
                            let font_id = egui::FontId::new(fitted * zoom, font_family.clone());
                            let tc = egui::Color32::from_rgba_unmultiplied(
                                style.color[0],
                                style.color[1],
                                style.color[2],
                                120,
                            );
                            let underline_stroke = if style.underline {
                                egui::Stroke::new(1.2_f32 * zoom, tc)
                            } else {
                                egui::Stroke::NONE
                            };
                            let lines = &text_layout.result.lines;
                            let col_heights = text_column_heights(
                                lines,
                                metrics.column_count,
                                metrics.padding[0],
                            );
                            let justify_flags = if style.align == HorizontalAlign::Justified {
                                justified_line_flags(
                                    lines,
                                    &text_layout.meta,
                                    metrics.column_count,
                                    metrics.column_width,
                                )
                            } else {
                                Vec::new()
                            };
                            let measurer = EguiTextMeasurer {
                                ctx: ui.ctx(),
                                font_family,
                                zoom,
                            };
                            for (line_index, line) in lines.iter().enumerate() {
                                if line.text.is_empty() {
                                    continue;
                                }
                                let c = line.column.min(metrics.column_count.saturating_sub(1));
                                let used_h = col_heights.get(c).copied().unwrap_or(0.0_f32);
                                let v_shift_pt = text_vertical_shift(
                                    *vertical_align,
                                    metrics.content_height,
                                    used_h,
                                );
                                let align_offset_pt = text_align_offset(
                                    style.align,
                                    metrics.column_width,
                                    line.width,
                                );
                                let anchor_unrotated = egui::pos2(
                                    r_screen.left() + (line.x + align_offset_pt) * zoom,
                                    r_screen.top() + (line.y + v_shift_pt) * zoom,
                                );
                                let anchor = CanvasTextAnchor::new(
                                    anchor_unrotated,
                                    rad != 0.0_f32,
                                    rad,
                                    center,
                                );
                                let line_height_px = line.line_height * zoom;
                                let justified = style.align == HorizontalAlign::Justified
                                    && justify_flags.get(line_index).copied().unwrap_or(false);
                                if justified {
                                    if let Some(placements) =
                                        justify_line_words(&line.text, metrics.column_width, |t| {
                                            measurer.measure_width(t, fitted)
                                        })
                                    {
                                        let mut underline_y: Option<f32> = None;
                                        for (word, offset_pt) in &placements {
                                            let word_anchor = CanvasTextAnchor::new(
                                                anchor_unrotated
                                                    + egui::vec2(offset_pt * zoom, 0.0_f32),
                                                rad != 0.0_f32,
                                                rad,
                                                center,
                                            );
                                            let galley = build_text_line_galley(
                                                &painter,
                                                word,
                                                &font_id,
                                                line_height_px,
                                                style.italic,
                                                egui::Stroke::NONE,
                                            );
                                            if underline_y.is_none() {
                                                underline_y = galley
                                                    .rows
                                                    .first()
                                                    .and_then(|row| row.glyphs.first())
                                                    .map(|g| g.logical_rect().bottom());
                                            }
                                            // Dimmed master text: no shadow/outline/faux-bold/strike.
                                            paint_text_run(
                                                &painter,
                                                word_anchor,
                                                &galley,
                                                tc,
                                                None,
                                                None,
                                                None,
                                            );
                                        }
                                        if style.underline {
                                            if let Some(uy) = underline_y {
                                                paint_text_underline(
                                                    &painter,
                                                    anchor,
                                                    uy,
                                                    0.0_f32,
                                                    metrics.column_width * zoom,
                                                    underline_stroke,
                                                );
                                            }
                                        }
                                        continue;
                                    }
                                }
                                let galley = build_text_line_galley(
                                    &painter,
                                    &line.text,
                                    &font_id,
                                    line_height_px,
                                    style.italic,
                                    underline_stroke,
                                );
                                paint_text_run(&painter, anchor, &galley, tc, None, None, None);
                            }
                        }
                    }
                    ElementPayload::Shape { fill, stroke, .. } => {
                        let dim = |c: [u8; 4]| {
                            egui::Color32::from_rgba_unmultiplied(
                                c[0],
                                c[1],
                                c[2],
                                (c[3] as f32 * 0.45_f32) as u8,
                            )
                        };
                        let pts = rot_rect_pts(r_screen);
                        match fill {
                            FillStyle::Solid(fc) => {
                                painter.add(egui::Shape::convex_polygon(
                                    pts.clone(),
                                    dim(*fc),
                                    egui::Stroke::NONE,
                                ));
                            }
                            FillStyle::LinearGradient { start_color, .. } => {
                                painter.add(egui::Shape::convex_polygon(
                                    pts.clone(),
                                    dim(*start_color),
                                    egui::Stroke::NONE,
                                ));
                            }
                            FillStyle::None => {}
                        }
                        if stroke.width > 0.0_f32 {
                            painter.add(egui::Shape::closed_line(
                                pts,
                                egui::Stroke::new(
                                    stroke.width * self.viewport.zoom,
                                    dim(stroke.color),
                                ),
                            ));
                        }
                    }
                    ElementPayload::PictureFrame {
                        image_path,
                        color_mode,
                        ..
                    } => {
                        let mut drew_img = false;
                        if let Some(path) = image_path {
                            let key = (path.clone(), *color_mode);
                            if let Some(tex) = self.image_texture_cache.get(&key) {
                                let tint =
                                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 130);
                                let mut mesh = egui::Mesh::with_texture(tex.id());
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(r_screen.left_top()),
                                    uv: egui::pos2(0.0, 0.0),
                                    color: tint,
                                });
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(r_screen.right_top()),
                                    uv: egui::pos2(1.0, 0.0),
                                    color: tint,
                                });
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(r_screen.right_bottom()),
                                    uv: egui::pos2(1.0, 1.0),
                                    color: tint,
                                });
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(r_screen.left_bottom()),
                                    uv: egui::pos2(0.0, 1.0),
                                    color: tint,
                                });
                                mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
                                painter.add(egui::Shape::mesh(mesh));
                                drew_img = true;
                            }
                        }
                        if !drew_img {
                            painter.add(egui::Shape::closed_line(
                                rot_rect_pts(r_screen),
                                egui::Stroke::new(1.0_f32, egui::Color32::from_black_alpha(50)),
                            ));
                        }
                    }
                    ElementPayload::Table { border_color, .. } => {
                        let bc = egui::Color32::from_rgba_unmultiplied(
                            border_color[0],
                            border_color[1],
                            border_color[2],
                            100,
                        );
                        painter.add(egui::Shape::closed_line(
                            rot_rect_pts(r_screen),
                            egui::Stroke::new(1.0_f32, bc),
                        ));
                    }
                }
            }
        }

        // Multi-threaded background image loading: dispatch pending images to worker threads
        // Zero-allocation iterator poll: avoids allocating heap vectors and cloning strings every frame on low-end CPUs!
        {
            let empty_map = BTreeMap::new();
            let (primary_elems, master_elems) = if self.doc.editing_master_page {
                (&self.doc.master_page.elements, &empty_map)
            } else if self.doc.show_master_items {
                (
                    &self.doc.pages[self.doc.active_page_idx].elements,
                    &self.doc.master_page.elements,
                )
            } else {
                (
                    &self.doc.pages[self.doc.active_page_idx].elements,
                    &empty_map,
                )
            };

            for e in primary_elems.values().chain(master_elems.values()) {
                if let ElementPayload::PictureFrame {
                    image_path: Some(ref p),
                    color_mode,
                    ..
                } = e.payload
                {
                    let cache_key = (p.clone(), color_mode);
                    let already_failed = self
                        .failed_image_loads
                        .lock()
                        .map(|f| f.contains(&cache_key))
                        .unwrap_or(false);
                    if !self.image_texture_cache.contains_key(&cache_key) && !already_failed {
                        if let Ok(mut pending) = self.pending_image_loads.lock() {
                            if !pending.contains(&cache_key) {
                                pending.insert(cache_key.clone());
                                let tx = self.image_loader_tx.clone();
                                let ctx_clone = ui.ctx().clone();
                                let pending_clone =
                                    std::sync::Arc::clone(&self.pending_image_loads);
                                let failed_clone = std::sync::Arc::clone(&self.failed_image_loads);
                                let path_str = p.clone();
                                let mode = color_mode;
                                std::thread::Builder::new()
                                    .name("oxide-img-decode".into())
                                    .spawn(move || {
                                        let key_tuple = (path_str.clone(), mode);
                                        if let Some((w, h, mut rgba)) = load_image_bytes(&path_str)
                                        {
                                            apply_color_mode_to_pixels(&mut rgba, mode);
                                            let (dw, dh, drgba) =
                                                downsample_rgba_if_needed(w, h, rgba, 1280);
                                            let _ = tx.send(DecodedImageResult {
                                                cache_key: key_tuple,
                                                width: dw,
                                                height: dh,
                                                rgba: drgba,
                                            });
                                        } else {
                                            if let Ok(mut lock) = pending_clone.lock() {
                                                lock.remove(&key_tuple);
                                            }
                                            if let Ok(mut lock) = failed_clone.lock() {
                                                lock.insert(key_tuple);
                                            }
                                        }
                                        ctx_clone.request_repaint();
                                    })
                                    .ok();
                            }
                        }
                    }
                }
            }
        }

        // Render Active Page Elements (Rotated around center with opacity support!)
        let story_scope = crate::text_story::StoryScope::new(&self.doc);
        let elements_map = if self.doc.editing_master_page {
            &self.doc.master_page.elements
        } else {
            &self.doc.pages[self.doc.active_page_idx].elements
        };
        for (&id, elem) in elements_map {
            let is_layer_visible = self
                .doc
                .layers
                .iter()
                .find(|l| l.id == elem.layer_id)
                .map(|l| l.visible)
                .unwrap_or(true);
            let is_layer_locked = self
                .doc
                .layers
                .iter()
                .find(|l| l.id == elem.layer_id)
                .map(|l| l.locked)
                .unwrap_or(false);
            if !elem.visible || !is_layer_visible {
                continue;
            }
            let r_screen = self.viewport.doc_rect_to_screen(elem.rect());
            // Acceleration / Frustum Culling: skip element processing if outside canvas view
            let cull_expand = (r_screen.width().max(r_screen.height())) * 0.6_f32;
            if !canvas_rect.intersects(r_screen.expand(cull_expand)) {
                continue;
            }
            let center = r_screen.center();
            let rad = elem.rotation_deg.to_radians();
            let rot_pt = |p: egui::Pos2| -> egui::Pos2 {
                let dx = p.x - center.x;
                let dy = p.y - center.y;
                egui::pos2(
                    center.x + dx * rad.cos() - dy * rad.sin(),
                    center.y + dx * rad.sin() + dy * rad.cos(),
                )
            };

            let op = elem.opacity.clamp(0.0_f32, 1.0_f32);
            let apply_op = |c: [u8; 4]| -> egui::Color32 {
                let a = ((c[3] as f32) * op).round() as u8;
                egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a)
            };

            match &elem.payload {
                ElementPayload::Shape {
                    kind,
                    fill,
                    stroke,
                    shadow,
                } => {
                    let fill_c = match fill {
                        FillStyle::Solid(c) => apply_op(*c),
                        FillStyle::LinearGradient { start_color, .. } => apply_op(*start_color),
                        FillStyle::None => egui::Color32::TRANSPARENT,
                    };
                    let stroke_c = apply_op(stroke.color);
                    let stroke_obj = egui::Stroke::new(stroke.width * self.viewport.zoom, stroke_c);
                    let dash_pat = stroke.effective_dash_pattern();

                    // Draw Drop Shadow
                    if shadow.enabled {
                        let offset = egui::vec2(
                            shadow.offset_x * self.viewport.zoom,
                            shadow.offset_y * self.viewport.zoom,
                        );
                        let s_color = apply_op(shadow.color);
                        match kind {
                            ShapeKind::Rectangle { corner_radius }
                            | ShapeKind::RoundedRect { corner_radius } => {
                                let max_r =
                                    (r_screen.width() * 0.5_f32).min(r_screen.height() * 0.5_f32);
                                let effective_r = (*corner_radius * self.viewport.zoom)
                                    .min(max_r)
                                    .max(0.0_f32);
                                if effective_r > 0.5_f32 {
                                    let s_pts = rounded_rect_points(
                                        r_screen.translate(offset),
                                        effective_r,
                                        &rot_pt,
                                    );
                                    painter.add(egui::Shape::convex_polygon(
                                        s_pts,
                                        s_color,
                                        egui::Stroke::NONE,
                                    ));
                                } else {
                                    let p_pts = vec![
                                        rot_pt(r_screen.left_top() + offset),
                                        rot_pt(r_screen.right_top() + offset),
                                        rot_pt(r_screen.right_bottom() + offset),
                                        rot_pt(r_screen.left_bottom() + offset),
                                    ];
                                    painter.add(egui::Shape::convex_polygon(
                                        p_pts,
                                        s_color,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            ShapeKind::Ellipse | ShapeKind::Circle => {
                                let rx = r_screen.width() * 0.5_f32;
                                let ry = r_screen.height() * 0.5_f32;
                                let mut s_pts = Vec::with_capacity(32);
                                for i in 0..32 {
                                    let angle = (i as f32) * (std::f32::consts::TAU / 32.0_f32);
                                    let p = egui::pos2(
                                        center.x + angle.cos() * rx,
                                        center.y + angle.sin() * ry,
                                    ) + offset;
                                    s_pts.push(rot_pt(p));
                                }
                                painter.add(egui::Shape::convex_polygon(
                                    s_pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Triangle => {
                                let pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.center().x, r_screen.top()) + offset,
                                    ),
                                    rot_pt(r_screen.right_bottom() + offset),
                                    rot_pt(r_screen.left_bottom() + offset),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::RightTriangle => {
                                let pts = vec![
                                    rot_pt(r_screen.left_top() + offset),
                                    rot_pt(r_screen.right_bottom() + offset),
                                    rot_pt(r_screen.left_bottom() + offset),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Diamond => {
                                let pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.center().x, r_screen.top()) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right(), r_screen.center().y) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.center().x, r_screen.bottom()) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.left(), r_screen.center().y) + offset,
                                    ),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Hexagon => {
                                let (rx, ry) =
                                    (r_screen.width() * 0.5_f32, r_screen.height() * 0.5_f32);
                                let pts: Vec<egui::Pos2> = (0..6)
                                    .map(|i| {
                                        let a = std::f32::consts::PI / 3.0_f32 * i as f32;
                                        rot_pt(
                                            egui::pos2(
                                                center.x + a.cos() * rx,
                                                center.y + a.sin() * ry,
                                            ) + offset,
                                        )
                                    })
                                    .collect();
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Octagon => {
                                let (w, h, k) = (r_screen.width(), r_screen.height(), 0.29289_f32);
                                let pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.left() + w * k, r_screen.top())
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right() - w * k, r_screen.top())
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right(), r_screen.top() + h * k)
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right(), r_screen.bottom() - h * k)
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right() - w * k, r_screen.bottom())
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.left() + w * k, r_screen.bottom())
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.left(), r_screen.bottom() - h * k)
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.left(), r_screen.top() + h * k)
                                            + offset,
                                    ),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Star4 | ShapeKind::Star5 | ShapeKind::Star6 => {
                                let points = match kind {
                                    ShapeKind::Star4 => 4,
                                    ShapeKind::Star5 => 5,
                                    _ => 6,
                                };
                                let inner = match points {
                                    4 => 0.38_f32,
                                    5 => 0.381966_f32,
                                    _ => 0.55_f32,
                                };
                                let (rx, ry) =
                                    (r_screen.width() * 0.5_f32, r_screen.height() * 0.5_f32);
                                let total = points * 2;
                                let sc = rot_pt(center + offset);
                                let pts: Vec<egui::Pos2> = (0..total)
                                    .map(|i| {
                                        let a = (i as f32) * (std::f32::consts::TAU / total as f32)
                                            - std::f32::consts::FRAC_PI_2;
                                        let m = if i % 2 == 0 { 1.0_f32 } else { inner };
                                        rot_pt(
                                            egui::pos2(
                                                center.x + a.cos() * rx * m,
                                                center.y + a.sin() * ry * m,
                                            ) + offset,
                                        )
                                    })
                                    .collect();
                                for i in 0..total {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![sc, pts[i], pts[(i + 1) % total]],
                                        s_color,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            ShapeKind::Heart => {
                                let sc = rot_pt(center + offset);
                                let pts: Vec<egui::Pos2> = (0..36)
                                    .map(|i| {
                                        let t = (i as f32) * (std::f32::consts::TAU / 36.0_f32);
                                        let rx = 16.0_f32 * t.sin().powi(3);
                                        let ry = -(13.0_f32 * t.cos()
                                            - 5.0_f32 * (2.0_f32 * t).cos()
                                            - 2.0_f32 * (3.0_f32 * t).cos()
                                            - (4.0_f32 * t).cos());
                                        rot_pt(
                                            egui::pos2(
                                                r_screen.left()
                                                    + ((rx + 16.0_f32) / 32.0_f32)
                                                        * r_screen.width(),
                                                r_screen.top()
                                                    + ((ry + 17.0_f32) / 29.0_f32)
                                                        * r_screen.height(),
                                            ) + offset,
                                        )
                                    })
                                    .collect();
                                for i in 0..36 {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![sc, pts[i], pts[(i + 1) % 36]],
                                        s_color,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            ShapeKind::Cloud => {
                                let (x, y, w, h) = (
                                    r_screen.left(),
                                    r_screen.top(),
                                    r_screen.width(),
                                    r_screen.height(),
                                );
                                let beziers: &[CubicBezier] = &[
                                    ((0.18, 0.82), (0.35, 0.88), (0.65, 0.88), (0.82, 0.82)),
                                    ((0.82, 0.82), (1.00, 0.82), (1.00, 0.52), (0.86, 0.44)),
                                    ((0.86, 0.44), (0.92, 0.22), (0.70, 0.16), (0.60, 0.24)),
                                    ((0.60, 0.24), (0.58, 0.04), (0.32, 0.04), (0.30, 0.25)),
                                    ((0.30, 0.25), (0.18, 0.16), (0.06, 0.32), (0.12, 0.48)),
                                    ((0.12, 0.48), (-0.02, 0.54), (-0.02, 0.78), (0.18, 0.82)),
                                ];
                                let sc = rot_pt(center + offset);
                                let mut pts = Vec::with_capacity(36);
                                for &(p0, p1, p2, p3) in beziers {
                                    for s in 0..6 {
                                        let t = s as f32 / 6.0_f32;
                                        let omt = 1.0_f32 - t;
                                        let bx = omt * omt * omt * p0.0
                                            + 3.0 * omt * omt * t * p1.0
                                            + 3.0 * omt * t * t * p2.0
                                            + t * t * t * p3.0;
                                        let by = omt * omt * omt * p0.1
                                            + 3.0 * omt * omt * t * p1.1
                                            + 3.0 * omt * t * t * p2.1
                                            + t * t * t * p3.1;
                                        pts.push(rot_pt(
                                            egui::pos2(x + bx * w, y + by * h) + offset,
                                        ));
                                    }
                                }
                                for i in 0..pts.len() {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![sc, pts[i], pts[(i + 1) % pts.len()]],
                                        s_color,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            ShapeKind::Callout => {
                                let by = r_screen.top() + r_screen.height() * 0.78_f32;
                                let cr = (8.0_f32 * self.viewport.zoom)
                                    .min(r_screen.height() * 0.15_f32);
                                let cb = rot_pt(
                                    egui::pos2(
                                        r_screen.center().x,
                                        (r_screen.top() + by) * 0.5_f32,
                                    ) + offset,
                                );
                                let pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.left() + cr, r_screen.top()) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right() - cr, r_screen.top()) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right(), r_screen.top() + cr) + offset,
                                    ),
                                    rot_pt(egui::pos2(r_screen.right(), by - cr) + offset),
                                    rot_pt(egui::pos2(r_screen.right() - cr, by) + offset),
                                    rot_pt(
                                        egui::pos2(
                                            r_screen.left() + r_screen.width() * 0.45_f32,
                                            by,
                                        ) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(
                                            r_screen.left() + r_screen.width() * 0.18_f32,
                                            r_screen.bottom(),
                                        ) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(
                                            r_screen.left() + r_screen.width() * 0.28_f32,
                                            by,
                                        ) + offset,
                                    ),
                                    rot_pt(egui::pos2(r_screen.left() + cr, by) + offset),
                                    rot_pt(egui::pos2(r_screen.left(), by - cr) + offset),
                                    rot_pt(
                                        egui::pos2(r_screen.left(), r_screen.top() + cr) + offset,
                                    ),
                                ];
                                for (i, j) in [
                                    (0, 1),
                                    (1, 2),
                                    (2, 3),
                                    (3, 4),
                                    (4, 5),
                                    (5, 7),
                                    (7, 8),
                                    (8, 9),
                                    (9, 10),
                                    (10, 0),
                                ] {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![cb, pts[i], pts[j]],
                                        s_color,
                                        egui::Stroke::NONE,
                                    ));
                                }
                                painter.add(egui::Shape::convex_polygon(
                                    vec![pts[6], pts[7], pts[5]],
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::RibbonBanner => {
                                let (w, h) = (r_screen.width(), r_screen.height());
                                let sc = rot_pt(center + offset);
                                let pts = [
                                    rot_pt(r_screen.left_top() + offset),
                                    rot_pt(r_screen.right_top() + offset),
                                    rot_pt(
                                        egui::pos2(
                                            r_screen.right() - w * 0.08_f32,
                                            r_screen.top() + h * 0.5_f32,
                                        ) + offset,
                                    ),
                                    rot_pt(r_screen.right_bottom() + offset),
                                    rot_pt(r_screen.left_bottom() + offset),
                                    rot_pt(
                                        egui::pos2(
                                            r_screen.left() + w * 0.08_f32,
                                            r_screen.top() + h * 0.5_f32,
                                        ) + offset,
                                    ),
                                ];
                                for i in 0..pts.len() {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![sc, pts[i], pts[(i + 1) % pts.len()]],
                                        s_color,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            ShapeKind::Trapezoid => {
                                let w = r_screen.width();
                                let pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.left() + w * 0.2_f32, r_screen.top())
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right() - w * 0.2_f32, r_screen.top())
                                            + offset,
                                    ),
                                    rot_pt(r_screen.right_bottom() + offset),
                                    rot_pt(r_screen.left_bottom() + offset),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Parallelogram => {
                                let w = r_screen.width();
                                let pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.left() + w * 0.25_f32, r_screen.top())
                                            + offset,
                                    ),
                                    rot_pt(r_screen.right_top() + offset),
                                    rot_pt(
                                        egui::pos2(
                                            r_screen.right() - w * 0.25_f32,
                                            r_screen.bottom(),
                                        ) + offset,
                                    ),
                                    rot_pt(r_screen.left_bottom() + offset),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Cross => {
                                let (w3, h3) =
                                    (r_screen.width() / 3.0_f32, r_screen.height() / 3.0_f32);
                                let v_pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.left() + w3, r_screen.top()) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right() - w3, r_screen.top()) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right() - w3, r_screen.bottom())
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.left() + w3, r_screen.bottom())
                                            + offset,
                                    ),
                                ];
                                let h_pts = vec![
                                    rot_pt(
                                        egui::pos2(r_screen.left(), r_screen.top() + h3) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right(), r_screen.top() + h3) + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.right(), r_screen.bottom() - h3)
                                            + offset,
                                    ),
                                    rot_pt(
                                        egui::pos2(r_screen.left(), r_screen.bottom() - h3)
                                            + offset,
                                    ),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    v_pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                                painter.add(egui::Shape::convex_polygon(
                                    h_pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Cylinder => {
                                let (w, h) = (r_screen.width(), r_screen.height());
                                let rx = w * 0.5_f32;
                                let ry = (h * 0.18_f32).min(w * 0.35_f32).max(2.0_f32);
                                let (cy_top, cy_bot) =
                                    (r_screen.top() + ry, r_screen.bottom() - ry);
                                let mut pts = Vec::with_capacity(36);
                                pts.push(rot_pt(egui::pos2(r_screen.left(), cy_top) + offset));
                                pts.push(rot_pt(egui::pos2(r_screen.left(), cy_bot) + offset));
                                for i in 1..=15 {
                                    let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                    pts.push(rot_pt(
                                        egui::pos2(center.x - a.cos() * rx, cy_bot + a.sin() * ry)
                                            + offset,
                                    ));
                                }
                                pts.push(rot_pt(egui::pos2(r_screen.right(), cy_bot) + offset));
                                pts.push(rot_pt(egui::pos2(r_screen.right(), cy_top) + offset));
                                for i in 1..=15 {
                                    let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                    pts.push(rot_pt(
                                        egui::pos2(center.x + a.cos() * rx, cy_top - a.sin() * ry)
                                            + offset,
                                    ));
                                }
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    s_color,
                                    egui::Stroke::NONE,
                                ));
                            }
                            ShapeKind::Line
                            | ShapeKind::Arrow
                            | ShapeKind::ArrowLeft
                            | ShapeKind::DoubleArrow
                            | ShapeKind::DimensionLine
                            | ShapeKind::OrthogonalConnector => {
                                let s_stroke = egui::Stroke::new(
                                    (stroke.width * self.viewport.zoom).max(1.0_f32),
                                    s_color,
                                );
                                if matches!(kind, ShapeKind::OrthogonalConnector) {
                                    let mid_x = r_screen.center().x;
                                    painter.add(egui::Shape::line(
                                        vec![
                                            rot_pt(r_screen.left_top() + offset),
                                            rot_pt(egui::pos2(mid_x, r_screen.top()) + offset),
                                            rot_pt(egui::pos2(mid_x, r_screen.bottom()) + offset),
                                            rot_pt(r_screen.right_bottom() + offset),
                                        ],
                                        s_stroke,
                                    ));
                                } else if matches!(kind, ShapeKind::DimensionLine) {
                                    painter.line_segment(
                                        [
                                            rot_pt(
                                                egui::pos2(r_screen.left(), r_screen.center().y)
                                                    + offset,
                                            ),
                                            rot_pt(
                                                egui::pos2(r_screen.right(), r_screen.center().y)
                                                    + offset,
                                            ),
                                        ],
                                        s_stroke,
                                    );
                                } else {
                                    painter.line_segment(
                                        [
                                            rot_pt(r_screen.left_top() + offset),
                                            rot_pt(r_screen.right_bottom() + offset),
                                        ],
                                        s_stroke,
                                    );
                                }
                            }
                        }
                    }

                    match kind {
                        ShapeKind::Rectangle { corner_radius }
                        | ShapeKind::RoundedRect { corner_radius } => {
                            let max_r =
                                (r_screen.width() * 0.5_f32).min(r_screen.height() * 0.5_f32);
                            let effective_r = (*corner_radius * self.viewport.zoom)
                                .min(max_r)
                                .max(0.0_f32);
                            if effective_r <= 0.5_f32 {
                                let pts = vec![
                                    rot_pt(r_screen.left_top()),
                                    rot_pt(r_screen.right_top()),
                                    rot_pt(r_screen.right_bottom()),
                                    rot_pt(r_screen.left_bottom()),
                                ];
                                if let FillStyle::LinearGradient {
                                    start_color,
                                    end_color,
                                    angle_deg,
                                } = fill
                                {
                                    let ang = angle_deg.to_radians();
                                    let (dx, dy) = (ang.cos(), ang.sin());
                                    let norm_corners = [
                                        (-0.5_f32, -0.5_f32),
                                        (0.5_f32, -0.5_f32),
                                        (0.5_f32, 0.5_f32),
                                        (-0.5_f32, 0.5_f32),
                                    ];
                                    let lerp_c = |t: f32| -> egui::Color32 {
                                        let u = t.clamp(0.0_f32, 1.0_f32);
                                        let r = (start_color[0] as f32
                                            + (end_color[0] as f32 - start_color[0] as f32) * u)
                                            .round()
                                            as u8;
                                        let g = (start_color[1] as f32
                                            + (end_color[1] as f32 - start_color[1] as f32) * u)
                                            .round()
                                            as u8;
                                        let b = (start_color[2] as f32
                                            + (end_color[2] as f32 - start_color[2] as f32) * u)
                                            .round()
                                            as u8;
                                        let a = (start_color[3] as f32
                                            + (end_color[3] as f32 - start_color[3] as f32) * u)
                                            .round()
                                            as u8;
                                        apply_op([r, g, b, a])
                                    };
                                    let mut mesh = egui::Mesh::default();
                                    for (i, &(nx, ny)) in norm_corners.iter().enumerate() {
                                        let t = (nx * dx + ny * dy) + 0.5_f32;
                                        mesh.vertices.push(egui::epaint::Vertex {
                                            pos: pts[i],
                                            uv: egui::epaint::WHITE_UV,
                                            color: lerp_c(t),
                                        });
                                    }
                                    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
                                    painter.add(egui::Shape::mesh(mesh));
                                    paint_styled_polyline(
                                        &painter, &pts, true, stroke_obj, dash_pat,
                                    );
                                } else {
                                    paint_styled_polygon(
                                        &painter, pts, fill_c, stroke_obj, dash_pat,
                                    );
                                }
                            } else if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                let pts = rounded_rect_points(r_screen, effective_r, &rot_pt);
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else if rad == 0.0_f32 {
                                if fill_c != egui::Color32::TRANSPARENT {
                                    painter.rect_filled(r_screen, effective_r, fill_c);
                                }
                                if stroke_obj.width > 0.0_f32
                                    && stroke_obj.color != egui::Color32::TRANSPARENT
                                {
                                    if dash_pat == DashPattern::Solid {
                                        painter.rect_stroke(r_screen, effective_r, stroke_obj);
                                    } else {
                                        let pts =
                                            rounded_rect_points(r_screen, effective_r, &rot_pt);
                                        paint_styled_polyline(
                                            &painter, &pts, true, stroke_obj, dash_pat,
                                        );
                                    }
                                }
                            } else {
                                let pts = rounded_rect_points(r_screen, effective_r, &rot_pt);
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::Ellipse | ShapeKind::Circle => {
                            let rx = r_screen.width() * 0.5_f32;
                            let ry = r_screen.height() * 0.5_f32;
                            let mut pts = Vec::with_capacity(32);
                            for i in 0..32 {
                                let angle = (i as f32) * (std::f32::consts::TAU / 32.0_f32);
                                let p = egui::pos2(
                                    center.x + angle.cos() * rx,
                                    center.y + angle.sin() * ry,
                                );
                                pts.push(rot_pt(p));
                            }
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::Triangle => {
                            let pts = vec![
                                rot_pt(egui::pos2(r_screen.center().x, r_screen.top())),
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.left_bottom()),
                            ];
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::RightTriangle => {
                            let pts = vec![
                                rot_pt(r_screen.left_top()),
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.left_bottom()),
                            ];
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::Diamond => {
                            let pts = vec![
                                rot_pt(egui::pos2(r_screen.center().x, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right(), r_screen.center().y)),
                                rot_pt(egui::pos2(r_screen.center().x, r_screen.bottom())),
                                rot_pt(egui::pos2(r_screen.left(), r_screen.center().y)),
                            ];
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::Star5 => {
                            let rx_out = r_screen.width() * 0.5_f32;
                            let ry_out = r_screen.height() * 0.5_f32;
                            let inner_ratio = 0.381966_f32;
                            let rx_in = rx_out * inner_ratio;
                            let ry_in = ry_out * inner_ratio;

                            let mut pts = Vec::with_capacity(10);
                            for i in 0..10 {
                                let angle = (i as f32) * (std::f32::consts::TAU / 10.0_f32)
                                    - std::f32::consts::FRAC_PI_2;
                                let rx = if i % 2 == 0 { rx_out } else { rx_in };
                                let ry = if i % 2 == 0 { ry_out } else { ry_in };
                                let unrot_p = egui::pos2(
                                    center.x + angle.cos() * rx,
                                    center.y + angle.sin() * ry,
                                );
                                pts.push(rot_pt(unrot_p));
                            }

                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                            } else if fill_c != egui::Color32::TRANSPARENT {
                                for i in 0..10 {
                                    let next = (i + 1) % 10;
                                    let tri = vec![center, pts[i], pts[next]];
                                    painter.add(egui::Shape::convex_polygon(
                                        tri,
                                        fill_c,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                        }
                        ShapeKind::Hexagon => {
                            let rx = r_screen.width() * 0.5_f32;
                            let ry = r_screen.height() * 0.5_f32;
                            let mut pts = Vec::with_capacity(6);
                            for i in 0..6 {
                                let angle = std::f32::consts::PI / 3.0_f32 * i as f32;
                                pts.push(rot_pt(egui::pos2(
                                    center.x + angle.cos() * rx,
                                    center.y + angle.sin() * ry,
                                )));
                            }
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::Octagon => {
                            let w = r_screen.width();
                            let h = r_screen.height();
                            let k = 0.29289_f32;
                            let pts = vec![
                                rot_pt(egui::pos2(r_screen.left() + w * k, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right() - w * k, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right(), r_screen.top() + h * k)),
                                rot_pt(egui::pos2(r_screen.right(), r_screen.bottom() - h * k)),
                                rot_pt(egui::pos2(r_screen.right() - w * k, r_screen.bottom())),
                                rot_pt(egui::pos2(r_screen.left() + w * k, r_screen.bottom())),
                                rot_pt(egui::pos2(r_screen.left(), r_screen.bottom() - h * k)),
                                rot_pt(egui::pos2(r_screen.left(), r_screen.top() + h * k)),
                            ];
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::Star4 | ShapeKind::Star6 => {
                            let points = if matches!(kind, ShapeKind::Star4) {
                                4
                            } else {
                                6
                            };
                            let rx_out = r_screen.width() * 0.5_f32;
                            let ry_out = r_screen.height() * 0.5_f32;
                            let inner_ratio = if points == 4 { 0.38_f32 } else { 0.55_f32 };
                            let rx_in = rx_out * inner_ratio;
                            let ry_in = ry_out * inner_ratio;
                            let total = points * 2;
                            let mut pts = Vec::with_capacity(total);
                            for i in 0..total {
                                let angle = (i as f32) * (std::f32::consts::TAU / total as f32)
                                    - std::f32::consts::FRAC_PI_2;
                                let rx = if i % 2 == 0 { rx_out } else { rx_in };
                                let ry = if i % 2 == 0 { ry_out } else { ry_in };
                                let unrot_p = egui::pos2(
                                    center.x + angle.cos() * rx,
                                    center.y + angle.sin() * ry,
                                );
                                pts.push(rot_pt(unrot_p));
                            }
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                            } else if fill_c != egui::Color32::TRANSPARENT {
                                for i in 0..total {
                                    let next = (i + 1) % total;
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![center, pts[i], pts[next]],
                                        fill_c,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                        }
                        ShapeKind::Callout => {
                            let by = r_screen.top() + r_screen.height() * 0.78_f32;
                            let cr =
                                (8.0_f32 * self.viewport.zoom).min(r_screen.height() * 0.15_f32);
                            let center_body = rot_pt(egui::pos2(
                                r_screen.center().x,
                                (r_screen.top() + by) * 0.5_f32,
                            ));
                            let pts = vec![
                                rot_pt(egui::pos2(r_screen.left() + cr, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right() - cr, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right(), r_screen.top() + cr)),
                                rot_pt(egui::pos2(r_screen.right(), by - cr)),
                                rot_pt(egui::pos2(r_screen.right() - cr, by)),
                                rot_pt(egui::pos2(
                                    r_screen.left() + r_screen.width() * 0.45_f32,
                                    by,
                                )),
                                rot_pt(egui::pos2(
                                    r_screen.left() + r_screen.width() * 0.18_f32,
                                    r_screen.bottom(),
                                )),
                                rot_pt(egui::pos2(
                                    r_screen.left() + r_screen.width() * 0.28_f32,
                                    by,
                                )),
                                rot_pt(egui::pos2(r_screen.left() + cr, by)),
                                rot_pt(egui::pos2(r_screen.left(), by - cr)),
                                rot_pt(egui::pos2(r_screen.left(), r_screen.top() + cr)),
                            ];

                            if fill_c != egui::Color32::TRANSPARENT {
                                let body_edges = [
                                    (0, 1),
                                    (1, 2),
                                    (2, 3),
                                    (3, 4),
                                    (4, 5),
                                    (5, 7),
                                    (7, 8),
                                    (8, 9),
                                    (9, 10),
                                    (10, 0),
                                ];
                                for (i, j) in body_edges {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![center_body, pts[i], pts[j]],
                                        fill_c,
                                        egui::Stroke::NONE,
                                    ));
                                }
                                painter.add(egui::Shape::convex_polygon(
                                    vec![pts[6], pts[7], pts[5]],
                                    fill_c,
                                    egui::Stroke::NONE,
                                ));
                            }
                            paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                        }
                        ShapeKind::Heart => {
                            let mut pts = Vec::with_capacity(36);
                            for i in 0..36 {
                                let t = (i as f32) * (std::f32::consts::TAU / 36.0_f32);
                                let raw_x = 16.0_f32 * t.sin().powi(3);
                                let raw_y = -(13.0_f32 * t.cos()
                                    - 5.0_f32 * (2.0_f32 * t).cos()
                                    - 2.0_f32 * (3.0_f32 * t).cos()
                                    - (4.0_f32 * t).cos());
                                let norm_x = (raw_x + 16.0_f32) / 32.0_f32;
                                let norm_y = (raw_y + 17.0_f32) / 29.0_f32;
                                let p = egui::pos2(
                                    r_screen.left() + norm_x * r_screen.width(),
                                    r_screen.top() + norm_y * r_screen.height(),
                                );
                                pts.push(rot_pt(p));
                            }
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                            } else if fill_c != egui::Color32::TRANSPARENT {
                                for i in 0..36 {
                                    let next = (i + 1) % 36;
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![center, pts[i], pts[next]],
                                        fill_c,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                        }
                        ShapeKind::Cloud => {
                            let x = r_screen.left();
                            let y = r_screen.top();
                            let w = r_screen.width();
                            let h = r_screen.height();

                            let beziers: &[CubicBezier] = &[
                                ((0.18, 0.82), (0.35, 0.88), (0.65, 0.88), (0.82, 0.82)),
                                ((0.82, 0.82), (1.00, 0.82), (1.00, 0.52), (0.86, 0.44)),
                                ((0.86, 0.44), (0.92, 0.22), (0.70, 0.16), (0.60, 0.24)),
                                ((0.60, 0.24), (0.58, 0.04), (0.32, 0.04), (0.30, 0.25)),
                                ((0.30, 0.25), (0.18, 0.16), (0.06, 0.32), (0.12, 0.48)),
                                ((0.12, 0.48), (-0.02, 0.54), (-0.02, 0.78), (0.18, 0.82)),
                            ];

                            let mut pts = Vec::with_capacity(36);
                            for &(p0, p1, p2, p3) in beziers {
                                for s in 0..6 {
                                    let t = s as f32 / 6.0_f32;
                                    let omt = 1.0_f32 - t;
                                    let bx = omt * omt * omt * p0.0
                                        + 3.0 * omt * omt * t * p1.0
                                        + 3.0 * omt * t * t * p2.0
                                        + t * t * t * p3.0;
                                    let by = omt * omt * omt * p0.1
                                        + 3.0 * omt * omt * t * p1.1
                                        + 3.0 * omt * t * t * p2.1
                                        + t * t * t * p3.1;
                                    pts.push(rot_pt(egui::pos2(x + bx * w, y + by * h)));
                                }
                            }

                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                            } else if fill_c != egui::Color32::TRANSPARENT {
                                for i in 0..pts.len() {
                                    let next = (i + 1) % pts.len();
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![center, pts[i], pts[next]],
                                        fill_c,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                        }
                        ShapeKind::RibbonBanner => {
                            let w = r_screen.width();
                            let h = r_screen.height();
                            let pts = vec![
                                rot_pt(r_screen.left_top()),
                                rot_pt(r_screen.right_top()),
                                rot_pt(egui::pos2(
                                    r_screen.right() - w * 0.08_f32,
                                    r_screen.top() + h * 0.5_f32,
                                )),
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.left_bottom()),
                                rot_pt(egui::pos2(
                                    r_screen.left() + w * 0.08_f32,
                                    r_screen.top() + h * 0.5_f32,
                                )),
                            ];
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                            } else if fill_c != egui::Color32::TRANSPARENT {
                                for i in 0..pts.len() {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![center, pts[i], pts[(i + 1) % pts.len()]],
                                        fill_c,
                                        egui::Stroke::NONE,
                                    ));
                                }
                            }
                            paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                        }
                        ShapeKind::Trapezoid => {
                            let w = r_screen.width();
                            let pts = vec![
                                rot_pt(egui::pos2(r_screen.left() + w * 0.2_f32, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right() - w * 0.2_f32, r_screen.top())),
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.left_bottom()),
                            ];
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::Parallelogram => {
                            let w = r_screen.width();
                            let pts = vec![
                                rot_pt(egui::pos2(r_screen.left() + w * 0.25_f32, r_screen.top())),
                                rot_pt(r_screen.right_top()),
                                rot_pt(egui::pos2(
                                    r_screen.right() - w * 0.25_f32,
                                    r_screen.bottom(),
                                )),
                                rot_pt(r_screen.left_bottom()),
                            ];
                            if let FillStyle::LinearGradient {
                                start_color,
                                end_color,
                                angle_deg,
                            } = fill
                            {
                                paint_gradient_polygon(
                                    &painter,
                                    &pts,
                                    center,
                                    r_screen,
                                    *start_color,
                                    *end_color,
                                    *angle_deg,
                                    rad,
                                    op,
                                );
                                paint_styled_polyline(&painter, &pts, true, stroke_obj, dash_pat);
                            } else {
                                paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);
                            }
                        }
                        ShapeKind::ArrowLeft => {
                            let p0 = rot_pt(r_screen.right_bottom());
                            let p1 = rot_pt(r_screen.left_top());
                            paint_styled_polyline(&painter, &[p0, p1], false, stroke_obj, dash_pat);
                            let dir = (p1 - p0).normalized();
                            let norm = egui::vec2(-dir.y, dir.x);
                            let arrow_len = 10.0_f32 * self.viewport.zoom;
                            let a1 = p1 - dir * arrow_len + norm * (arrow_len * 0.4_f32);
                            let a2 = p1 - dir * arrow_len - norm * (arrow_len * 0.4_f32);
                            painter.add(egui::Shape::convex_polygon(
                                vec![p1, a1, a2],
                                stroke_c,
                                egui::Stroke::NONE,
                            ));
                        }
                        ShapeKind::Cross => {
                            let w3 = r_screen.width() / 3.0_f32;
                            let h3 = r_screen.height() / 3.0_f32;
                            if fill_c != egui::Color32::TRANSPARENT {
                                let v_pts = vec![
                                    rot_pt(egui::pos2(r_screen.left() + w3, r_screen.top())),
                                    rot_pt(egui::pos2(r_screen.right() - w3, r_screen.top())),
                                    rot_pt(egui::pos2(r_screen.right() - w3, r_screen.bottom())),
                                    rot_pt(egui::pos2(r_screen.left() + w3, r_screen.bottom())),
                                ];
                                let h_pts = vec![
                                    rot_pt(egui::pos2(r_screen.left(), r_screen.top() + h3)),
                                    rot_pt(egui::pos2(r_screen.right(), r_screen.top() + h3)),
                                    rot_pt(egui::pos2(r_screen.right(), r_screen.bottom() - h3)),
                                    rot_pt(egui::pos2(r_screen.left(), r_screen.bottom() - h3)),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    v_pts,
                                    fill_c,
                                    egui::Stroke::NONE,
                                ));
                                painter.add(egui::Shape::convex_polygon(
                                    h_pts,
                                    fill_c,
                                    egui::Stroke::NONE,
                                ));
                            }
                            let outline = vec![
                                rot_pt(egui::pos2(r_screen.left() + w3, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right() - w3, r_screen.top())),
                                rot_pt(egui::pos2(r_screen.right() - w3, r_screen.top() + h3)),
                                rot_pt(egui::pos2(r_screen.right(), r_screen.top() + h3)),
                                rot_pt(egui::pos2(r_screen.right(), r_screen.bottom() - h3)),
                                rot_pt(egui::pos2(r_screen.right() - w3, r_screen.bottom() - h3)),
                                rot_pt(egui::pos2(r_screen.right() - w3, r_screen.bottom())),
                                rot_pt(egui::pos2(r_screen.left() + w3, r_screen.bottom())),
                                rot_pt(egui::pos2(r_screen.left() + w3, r_screen.bottom() - h3)),
                                rot_pt(egui::pos2(r_screen.left(), r_screen.bottom() - h3)),
                                rot_pt(egui::pos2(r_screen.left(), r_screen.top() + h3)),
                                rot_pt(egui::pos2(r_screen.left() + w3, r_screen.top() + h3)),
                            ];
                            paint_styled_polyline(&painter, &outline, true, stroke_obj, dash_pat);
                        }
                        ShapeKind::Cylinder => {
                            let w = r_screen.width();
                            let h = r_screen.height();
                            let rx = w * 0.5_f32;
                            let ry = (h * 0.18_f32).min(w * 0.35_f32).max(2.0_f32);
                            let cy_top = r_screen.top() + ry;
                            let cy_bot = r_screen.bottom() - ry;
                            let cx = center.x;

                            let mut body_pts = Vec::with_capacity(36);
                            body_pts.push(rot_pt(egui::pos2(r_screen.left(), cy_top)));
                            body_pts.push(rot_pt(egui::pos2(r_screen.left(), cy_bot)));
                            for i in 1..=15 {
                                let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                let p = egui::pos2(cx - a.cos() * rx, cy_bot + a.sin() * ry);
                                body_pts.push(rot_pt(p));
                            }
                            body_pts.push(rot_pt(egui::pos2(r_screen.right(), cy_bot)));
                            body_pts.push(rot_pt(egui::pos2(r_screen.right(), cy_top)));
                            for i in 1..=15 {
                                let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                let p = egui::pos2(cx + a.cos() * rx, cy_top - a.sin() * ry);
                                body_pts.push(rot_pt(p));
                            }

                            if fill_c != egui::Color32::TRANSPARENT {
                                painter.add(egui::Shape::convex_polygon(
                                    body_pts,
                                    fill_c,
                                    egui::Stroke::NONE,
                                ));
                            }

                            if stroke_obj.width > 0.0_f32
                                && stroke_obj.color != egui::Color32::TRANSPARENT
                            {
                                paint_styled_polyline(
                                    &painter,
                                    &[
                                        rot_pt(egui::pos2(r_screen.left(), cy_top)),
                                        rot_pt(egui::pos2(r_screen.left(), cy_bot)),
                                    ],
                                    false,
                                    stroke_obj,
                                    dash_pat,
                                );
                                paint_styled_polyline(
                                    &painter,
                                    &[
                                        rot_pt(egui::pos2(r_screen.right(), cy_top)),
                                        rot_pt(egui::pos2(r_screen.right(), cy_bot)),
                                    ],
                                    false,
                                    stroke_obj,
                                    dash_pat,
                                );
                                let mut bot_arc = Vec::with_capacity(17);
                                for i in 0..=16 {
                                    let a = (i as f32) * (std::f32::consts::PI / 16.0_f32);
                                    let p = egui::pos2(cx - a.cos() * rx, cy_bot + a.sin() * ry);
                                    bot_arc.push(rot_pt(p));
                                }
                                paint_styled_polyline(
                                    &painter, &bot_arc, false, stroke_obj, dash_pat,
                                );
                            }

                            let mut top_cap = Vec::with_capacity(32);
                            for i in 0..32 {
                                let a = (i as f32) * (std::f32::consts::TAU / 32.0_f32);
                                let p = egui::pos2(cx + a.cos() * rx, cy_top + a.sin() * ry);
                                top_cap.push(rot_pt(p));
                            }
                            let top_fill = if fill_c != egui::Color32::TRANSPARENT {
                                let r = fill_c.r().saturating_add(15);
                                let g = fill_c.g().saturating_add(15);
                                let b = fill_c.b().saturating_add(15);
                                egui::Color32::from_rgba_premultiplied(r, g, b, fill_c.a())
                            } else {
                                egui::Color32::TRANSPARENT
                            };
                            paint_styled_polygon(&painter, top_cap, top_fill, stroke_obj, dash_pat);
                        }
                        ShapeKind::Line => {
                            paint_styled_polyline(
                                &painter,
                                &[rot_pt(r_screen.left_top()), rot_pt(r_screen.right_bottom())],
                                false,
                                stroke_obj,
                                dash_pat,
                            );
                        }
                        ShapeKind::Arrow => {
                            let p0 = rot_pt(r_screen.left_top());
                            let p1 = rot_pt(r_screen.right_bottom());
                            paint_styled_polyline(&painter, &[p0, p1], false, stroke_obj, dash_pat);
                            let dir = (p1 - p0).normalized();
                            let norm = egui::vec2(-dir.y, dir.x);
                            let arrow_len = 10.0_f32 * self.viewport.zoom;
                            let a1 = p1 - dir * arrow_len + norm * (arrow_len * 0.4_f32);
                            let a2 = p1 - dir * arrow_len - norm * (arrow_len * 0.4_f32);
                            painter.add(egui::Shape::convex_polygon(
                                vec![p1, a1, a2],
                                stroke_c,
                                egui::Stroke::NONE,
                            ));
                        }
                        ShapeKind::DoubleArrow => {
                            let p0 = rot_pt(r_screen.left_top());
                            let p1 = rot_pt(r_screen.right_bottom());
                            paint_styled_polyline(&painter, &[p0, p1], false, stroke_obj, dash_pat);
                            let dir = (p1 - p0).normalized();
                            let norm = egui::vec2(-dir.y, dir.x);
                            let arrow_len = 10.0_f32 * self.viewport.zoom;
                            let a1 = p1 - dir * arrow_len + norm * (arrow_len * 0.4_f32);
                            let a2 = p1 - dir * arrow_len - norm * (arrow_len * 0.4_f32);
                            painter.add(egui::Shape::convex_polygon(
                                vec![p1, a1, a2],
                                stroke_c,
                                egui::Stroke::NONE,
                            ));
                            let b1 = p0 + dir * arrow_len + norm * (arrow_len * 0.4_f32);
                            let b2 = p0 + dir * arrow_len - norm * (arrow_len * 0.4_f32);
                            painter.add(egui::Shape::convex_polygon(
                                vec![p0, b1, b2],
                                stroke_c,
                                egui::Stroke::NONE,
                            ));
                        }
                        ShapeKind::DimensionLine => {
                            let p0 = rot_pt(egui::pos2(r_screen.left(), r_screen.center().y));
                            let p1 = rot_pt(egui::pos2(r_screen.right(), r_screen.center().y));
                            paint_styled_polyline(&painter, &[p0, p1], false, stroke_obj, dash_pat);
                            let readout = self.doc.unit_system.format(elem.width);
                            painter.text(
                                rot_pt(r_screen.center() - egui::vec2(0.0_f32, 10.0_f32)),
                                egui::Align2::CENTER_CENTER,
                                readout,
                                egui::FontId::monospace(10.0_f32 * self.viewport.zoom),
                                stroke_c,
                            );
                        }
                        ShapeKind::OrthogonalConnector => {
                            let p0 = rot_pt(r_screen.left_top());
                            let p2 = rot_pt(r_screen.right_bottom());
                            let mid_x = r_screen.center().x;
                            let p1a = rot_pt(egui::pos2(mid_x, r_screen.top()));
                            let p1b = rot_pt(egui::pos2(mid_x, r_screen.bottom()));
                            paint_styled_polyline(
                                &painter,
                                &[p0, p1a, p1b, p2],
                                false,
                                stroke_obj,
                                dash_pat,
                            );
                        }
                    }
                }
                ElementPayload::TextFrame {
                    text,
                    style,
                    columns,
                    column_gutter_pt,
                    vertical_align,
                    padding_pt,
                    is_overset,
                    flow_prev,
                    ..
                } => {
                    // Suppress the frame that hosts the inline editor overlay (the caret frame
                    // for a threaded story), not necessarily the story head.
                    let is_being_edited = self
                        .editing_text_id
                        .map(|eid| self.text_edit_frame_id.unwrap_or(eid) == id)
                        .unwrap_or(false);
                    let zoom = self.viewport.zoom;
                    // Frame geometry (padding / columns / gutter) is shared by the legacy and rich
                    // paths and matches both layout cores' column formula.
                    let metrics = canvas_frame_metrics(
                        elem.width,
                        elem.height,
                        *padding_pt,
                        *columns,
                        *column_gutter_pt,
                    );
                    let pad_t = metrics.padding[0] * zoom;
                    let pad_b = metrics.padding[2] * zoom;
                    let pad_l = metrics.padding[3] * zoom;
                    let usable_h = metrics.content_height * zoom;
                    let col_count = metrics.column_count;
                    let col_gutter = metrics.column_gutter * zoom;
                    let col_w = metrics.column_width * zoom;
                    let mut show_overset = *is_overset;

                    // v1.6: frames with inline runs, hyphenation or flow links use the shared
                    // rich/threaded engine; plain frames keep the legacy text_layout path below.
                    let rich_layout = if crate::text_story::renders_with_rich_path(elem)
                        || crate::text_story::page_has_text_wrap_obstacles(&self.doc, elements_map)
                    {
                        let measurer = EguiRichTextMeasurer {
                            ctx: ui.ctx(),
                            valid_font_families: &self.valid_font_families,
                            zoom,
                        };
                        story_scope.layout_frame(self.doc.active_page_idx, id, &measurer)
                    } else {
                        None
                    };
                    let rich_active = rich_layout.is_some();
                    if let Some(rich) = rich_layout {
                        show_overset |= rich.overflow;
                        if !is_being_edited {
                            if rich.empty_story {
                                // Placeholder only on the story head; continuation frames never
                                // show a placeholder. Checking `flow_prev` as well keeps broken
                                // links (degraded single-frame chains) from hinting on a frame
                                // that is still a continuation.
                                let story_head = !rich.is_continuation && flow_prev.is_none();
                                if story_head {
                                    let base = &rich.base_style;
                                    let hint_family = resolve_safe_font_family(
                                        &self.valid_font_families,
                                        &base.font_family,
                                        base.bold,
                                        base.italic,
                                    );
                                    let hint_font_id =
                                        egui::FontId::new(rich.font_size * zoom, hint_family);
                                    paint_text_placeholder_hint(
                                        &painter,
                                        r_screen,
                                        pad_l,
                                        pad_t,
                                        col_w,
                                        hint_font_id,
                                        pal.text_disabled,
                                    );
                                }
                            } else if !rich.lines.is_empty() {
                                paint_rich_text_lines(
                                    &painter,
                                    op,
                                    &rich.lines,
                                    r_screen,
                                    zoom,
                                    rad,
                                    center,
                                    metrics,
                                    &self.valid_font_families,
                                );
                                if self.show_formatting_marks {
                                    paint_rich_formatting_marks(
                                        &painter,
                                        &rich.lines,
                                        r_screen,
                                        zoom,
                                        rad,
                                        center,
                                        pal.text_muted,
                                    );
                                }
                            }
                        }
                    }

                    // Legacy plain-text path (unchanged behavior for frames that do not use rich
                    // text, hyphenation or flow links; also the safe fallback if story resolution
                    // returns None).
                    if !rich_active {
                        let is_empty = text.trim().is_empty();
                        let display_text = if is_empty {
                            String::new()
                        } else {
                            self.doc
                                .format_text_for_page(text, self.doc.active_page_idx)
                        };
                        let tc = if is_empty {
                            pal.text_disabled
                        } else {
                            apply_op(style.color)
                        };

                        let font_family = resolve_safe_font_family(
                            &self.valid_font_families,
                            &style.font_family,
                            style.bold,
                            style.italic,
                        );

                        // Shared text layout core (text_layout.rs): wrapping, column assignment,
                        // vertical metrics and auto-shrink are the exact algorithm preflight/export use.
                        let text_layout = layout_canvas_text(
                            ui.ctx(),
                            zoom,
                            &font_family,
                            &display_text,
                            style,
                            elem.width,
                            elem.height,
                            *padding_pt,
                            *columns,
                            *column_gutter_pt,
                        );
                        let fitted_font_size = text_layout.result.font_size;
                        let font_id =
                            egui::FontId::new(fitted_font_size * zoom, font_family.clone());
                        show_overset = *is_overset || text_layout.result.overflow;

                        // Render columns if not currently in inline text edit mode
                        if !is_being_edited {
                            if text.trim().is_empty() {
                                // Placeholder hint sits on paper; text_disabled keeps it quiet but
                                // readable in both themes (and matches the empty-frame placeholder ink).
                                paint_text_placeholder_hint(
                                    &painter,
                                    r_screen,
                                    pad_l,
                                    pad_t,
                                    col_w,
                                    font_id.clone(),
                                    pal.text_disabled,
                                );
                            } else if !text_layout.result.lines.is_empty() {
                                let lines = &text_layout.result.lines;
                                let col_heights =
                                    text_column_heights(lines, col_count, metrics.padding[0]);
                                let justify_flags = if style.align == HorizontalAlign::Justified {
                                    justified_line_flags(
                                        lines,
                                        &text_layout.meta,
                                        col_count,
                                        metrics.column_width,
                                    )
                                } else {
                                    Vec::new()
                                };
                                let measurer = EguiTextMeasurer {
                                    ctx: ui.ctx(),
                                    font_family: font_family.clone(),
                                    zoom,
                                };
                                let underline_stroke = if style.underline {
                                    egui::Stroke::new(1.2_f32 * zoom, tc)
                                } else {
                                    egui::Stroke::NONE
                                };
                                let shadow = if style.shadow.enabled {
                                    Some((
                                        egui::vec2(
                                            style.shadow.offset_x * zoom,
                                            style.shadow.offset_y * zoom,
                                        ),
                                        apply_op(style.shadow.color),
                                    ))
                                } else {
                                    None
                                };
                                let outline = if style.outline_width > 0.0_f32
                                    && style.outline_color[3] > 0
                                {
                                    Some((
                                        (style.outline_width * zoom).max(0.5_f32),
                                        apply_op(style.outline_color),
                                    ))
                                } else {
                                    None
                                };
                                let faux_bold = if style.bold
                                    && !self
                                        .valid_font_families
                                        .contains(&format!("{}-Bold", style.font_family))
                                {
                                    Some(egui::vec2(0.6_f32 * zoom, 0.0_f32))
                                } else {
                                    None
                                };
                                let strike = if style.strikethrough {
                                    Some(egui::Stroke::new(
                                        (fitted_font_size * 0.08_f32 * zoom).max(1.2_f32),
                                        tc,
                                    ))
                                } else {
                                    None
                                };

                                for (line_index, line) in lines.iter().enumerate() {
                                    if line.text.is_empty() {
                                        continue;
                                    }
                                    let c = line.column.min(col_count.saturating_sub(1));
                                    let used_h = col_heights.get(c).copied().unwrap_or(0.0_f32);
                                    let v_shift_pt = text_vertical_shift(
                                        *vertical_align,
                                        metrics.content_height,
                                        used_h,
                                    );
                                    let align_offset_pt = text_align_offset(
                                        style.align,
                                        metrics.column_width,
                                        line.width,
                                    );
                                    let anchor_unrotated = egui::pos2(
                                        r_screen.left() + (line.x + align_offset_pt) * zoom,
                                        r_screen.top() + (line.y + v_shift_pt) * zoom,
                                    );
                                    let anchor = CanvasTextAnchor::new(
                                        anchor_unrotated,
                                        rad != 0.0_f32,
                                        rad,
                                        center,
                                    );
                                    let line_height_px = line.line_height * zoom;
                                    let col_painter = if rad == 0.0_f32 {
                                        let col_left_screen = r_screen.left() + line.x * zoom;
                                        let col_clip = egui::Rect::from_min_size(
                                            egui::pos2(
                                                col_left_screen - 1.0_f32,
                                                r_screen.top() + pad_t,
                                            ),
                                            egui::vec2(col_w + 2.0_f32, usable_h),
                                        )
                                        .intersect(r_screen.expand(1.0_f32));
                                        painter.with_clip_rect(col_clip)
                                    } else {
                                        painter.clone()
                                    };

                                    // Justified lines are rendered word-by-word so the gaps stretch to the
                                    // column width; last-in-paragraph / last-in-column lines stay left aligned
                                    // (same rule egui's per-column justified LayoutJob used before).
                                    let justified = style.align == HorizontalAlign::Justified
                                        && justify_flags.get(line_index).copied().unwrap_or(false);
                                    if justified {
                                        if let Some(placements) = justify_line_words(
                                            &line.text,
                                            metrics.column_width,
                                            |t| measurer.measure_width(t, fitted_font_size),
                                        ) {
                                            let mut strike_y = line_height_px * 0.5_f32;
                                            let mut underline_y: Option<f32> = None;
                                            let mut first_word = true;
                                            for (word, offset_pt) in &placements {
                                                let word_anchor = CanvasTextAnchor::new(
                                                    anchor_unrotated
                                                        + egui::vec2(offset_pt * zoom, 0.0_f32),
                                                    rad != 0.0_f32,
                                                    rad,
                                                    center,
                                                );
                                                // Underline is drawn as one continuous segment below (egui's
                                                // underline spans gaps between glyphs; per-word formats would
                                                // leave gaps at the stretched justification spaces).
                                                let galley = build_text_line_galley(
                                                    &col_painter,
                                                    word,
                                                    &font_id,
                                                    line_height_px,
                                                    style.italic,
                                                    egui::Stroke::NONE,
                                                );
                                                if first_word {
                                                    if let Some(row) = galley.rows.first() {
                                                        strike_y = row.rect.center().y;
                                                        underline_y = row
                                                            .glyphs
                                                            .first()
                                                            .map(|g| g.logical_rect().bottom());
                                                    }
                                                    first_word = false;
                                                }
                                                paint_text_run(
                                                    &col_painter,
                                                    word_anchor,
                                                    &galley,
                                                    tc,
                                                    shadow,
                                                    outline,
                                                    faux_bold,
                                                );
                                            }
                                            if style.underline {
                                                if let Some(uy) = underline_y {
                                                    paint_text_underline(
                                                        &col_painter,
                                                        anchor,
                                                        uy,
                                                        0.0_f32,
                                                        col_w,
                                                        underline_stroke,
                                                    );
                                                }
                                            }
                                            if let Some(st_stroke) = strike {
                                                paint_text_strikethrough(
                                                    &col_painter,
                                                    anchor,
                                                    &[(0.0_f32, col_w, strike_y)],
                                                    st_stroke,
                                                );
                                            }
                                            continue;
                                        }
                                    }

                                    let galley = build_text_line_galley(
                                        &col_painter,
                                        &line.text,
                                        &font_id,
                                        line_height_px,
                                        style.italic,
                                        underline_stroke,
                                    );
                                    paint_text_run(
                                        &col_painter,
                                        anchor,
                                        &galley,
                                        tc,
                                        shadow,
                                        outline,
                                        faux_bold,
                                    );
                                    if let Some(st_stroke) = strike {
                                        let spans: Vec<(f32, f32, f32)> = galley
                                            .rows
                                            .iter()
                                            .map(|row| {
                                                (
                                                    row.rect.min.x,
                                                    row.rect.max.x,
                                                    row.rect.center().y,
                                                )
                                            })
                                            .collect();
                                        paint_text_strikethrough(
                                            &col_painter,
                                            anchor,
                                            &spans,
                                            st_stroke,
                                        );
                                    }
                                }
                            }
                        }
                        if self.show_formatting_marks
                            && !is_being_edited
                            && !text.trim().is_empty()
                            && !text_layout.result.lines.is_empty()
                        {
                            let legacy_col_heights = text_column_heights(
                                &text_layout.result.lines,
                                col_count,
                                metrics.padding[0],
                            );
                            paint_legacy_formatting_marks(
                                &painter,
                                &text_layout.result.lines,
                                &text_layout.meta,
                                r_screen,
                                zoom,
                                rad,
                                center,
                                metrics,
                                style,
                                *vertical_align,
                                &legacy_col_heights,
                                pal.text_muted,
                            );
                        }
                    } // if !rich_active

                    // Faint column division guidelines when frame is selected
                    if self.selected_id == Some(id) && col_count > 1 {
                        let col_div_stroke = egui::Stroke::new(
                            1.0_f32,
                            egui::Color32::from_rgba_unmultiplied(
                                pal.column_guide.r(),
                                pal.column_guide.g(),
                                pal.column_guide.b(),
                                110,
                            ),
                        );
                        for c in 0..col_count - 1 {
                            let gx1 =
                                r_screen.left() + pad_l + c as f32 * (col_w + col_gutter) + col_w;
                            let gx2 = gx1 + col_gutter;
                            painter.line_segment(
                                [
                                    rot_pt(egui::pos2(gx1, r_screen.top() + pad_t)),
                                    rot_pt(egui::pos2(gx1, r_screen.bottom() - pad_b)),
                                ],
                                col_div_stroke,
                            );
                            if col_gutter > 2.0_f32 {
                                painter.line_segment(
                                    [
                                        rot_pt(egui::pos2(gx2, r_screen.top() + pad_t)),
                                        rot_pt(egui::pos2(gx2, r_screen.bottom() - pad_b)),
                                    ],
                                    col_div_stroke,
                                );
                            }
                        }
                    }

                    if show_overset {
                        let badge_rect = egui::Rect::from_min_size(
                            rot_pt(r_screen.right_bottom()) - egui::vec2(14.0_f32, 14.0_f32),
                            egui::vec2(14.0_f32, 14.0_f32),
                        );
                        painter.rect_filled(badge_rect, RADIUS_SM, pal.danger);
                        painter.rect_stroke(
                            badge_rect,
                            RADIUS_SM,
                            egui::Stroke::new(1.0_f32, pal.paper_fill),
                        );
                        painter.text(
                            badge_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            icons::WARNING,
                            egui::FontId::new(9.5_f32, egui::FontFamily::Proportional),
                            pal.on_accent,
                        );
                    }
                }
                ElementPayload::Table {
                    rows,
                    cols,
                    cells,
                    col_widths,
                    row_heights,
                    cell_padding_pt,
                    border_color,
                    border_width,
                    header_fill,
                    alt_row_fill,
                    merged_cells,
                    cell_formats,
                    ..
                } => {
                    let stroke_c = apply_op(*border_color);
                    let cell_pad = *cell_padding_pt * self.viewport.zoom;
                    let stroke_obj = egui::Stroke::new(border_width * self.viewport.zoom, stroke_c);

                    let eff_cols = *cols;
                    let eff_rows = *rows;
                    let eff_col_w: Vec<f32> = if col_widths.len() == eff_cols {
                        col_widths.clone()
                    } else {
                        vec![r_screen.width() / (eff_cols as f32).max(1.0); eff_cols]
                    };
                    let eff_row_h: Vec<f32> = if row_heights.len() == eff_rows {
                        row_heights.clone()
                    } else {
                        vec![r_screen.height() / (eff_rows as f32).max(1.0); eff_rows]
                    };

                    let total_w_unscaled: f32 = eff_col_w.iter().sum();
                    let total_h_unscaled: f32 = eff_row_h.iter().sum();
                    let scale_w = if total_w_unscaled > 0.0 {
                        r_screen.width() / total_w_unscaled
                    } else {
                        1.0
                    };
                    let scale_h = if total_h_unscaled > 0.0 {
                        r_screen.height() / total_h_unscaled
                    } else {
                        1.0
                    };
                    let mut col_x: Vec<f32> = Vec::with_capacity(eff_cols + 1);
                    let mut cx_acc = r_screen.left();
                    col_x.push(cx_acc);
                    for c in 0..eff_cols {
                        cx_acc += eff_col_w.get(c).copied().unwrap_or(80.0) * scale_w;
                        col_x.push(cx_acc);
                    }
                    let mut row_y: Vec<f32> = Vec::with_capacity(eff_rows + 1);
                    let mut cy_acc = r_screen.top();
                    row_y.push(cy_acc);
                    for r in 0..eff_rows {
                        cy_acc += eff_row_h.get(r).copied().unwrap_or(24.0) * scale_h;
                        row_y.push(cy_acc);
                    }
                    let selection_range = self
                        .table_cell_selection
                        .filter(|s| s.table_id == id)
                        .map(|s| s.normalized());
                    let selection_fill = egui::Color32::from_rgba_unmultiplied(
                        pal.accent.r(),
                        pal.accent.g(),
                        pal.accent.b(),
                        42,
                    );
                    let selection_stroke =
                        egui::Stroke::new((1.4_f32 * self.viewport.zoom).max(1.0_f32), pal.accent);

                    for cell in crate::table_ops::visible_cells(eff_rows, eff_cols, merged_cells) {
                        let r = cell.row;
                        let c = cell.col;
                        let r_end = (r + cell.row_span).min(eff_rows);
                        let c_end = (c + cell.col_span).min(eff_cols);
                        if r >= r_end || c >= c_end {
                            continue;
                        }
                        let cell_rect = egui::Rect::from_min_max(
                            egui::pos2(col_x[c], row_y[r]),
                            egui::pos2(col_x[c_end], row_y[r_end]),
                        );
                        let cell_pts = vec![
                            rot_pt(cell_rect.left_top()),
                            rot_pt(cell_rect.right_top()),
                            rot_pt(cell_rect.right_bottom()),
                            rot_pt(cell_rect.left_bottom()),
                        ];
                        let cell_format = crate::table_ops::format_at(cell_formats, r, c);
                        let default_fill = if r == 0 {
                            header_fill
                                .map(apply_op)
                                .unwrap_or(egui::Color32::TRANSPARENT)
                        } else if r % 2 == 1 {
                            alt_row_fill
                                .map(apply_op)
                                .unwrap_or(egui::Color32::TRANSPARENT)
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        let cell_fill = cell_format.fill.map(apply_op).unwrap_or(default_fill);
                        painter.add(egui::Shape::convex_polygon(
                            cell_pts.clone(),
                            cell_fill,
                            stroke_obj,
                        ));

                        if let Some((sr0, sc0, sr1, sc1)) = selection_range {
                            if r <= sr1 && r_end > sr0 && c <= sc1 && c_end > sc0 {
                                painter.add(egui::Shape::convex_polygon(
                                    cell_pts.clone(),
                                    selection_fill,
                                    selection_stroke,
                                ));
                            }
                        }

                        let is_editing_this_cell = self
                            .editing_table_cell
                            .map(|(tid, er, ec)| tid == id && er == r && ec == c)
                            .unwrap_or(false);
                        if is_editing_this_cell {
                            continue;
                        }
                        if let Some(txt) = cells.get(r).and_then(|row| row.get(c)) {
                            if !txt.is_empty() {
                                let tc = apply_op(cell_format.color.unwrap_or([30, 35, 45, 255]));
                                let fam = resolve_safe_font_family(
                                    &self.valid_font_families,
                                    "Segoe UI",
                                    cell_format.bold,
                                    cell_format.italic,
                                );
                                let font_id = egui::FontId::new(11.0_f32 * self.viewport.zoom, fam);
                                let mut job = egui::text::LayoutJob::default();
                                job.wrap.max_width =
                                    (cell_rect.width() - 2.0_f32 * cell_pad).max(1.0_f32);
                                job.wrap.break_anywhere = false;
                                job.append(
                                    txt,
                                    0.0,
                                    egui::TextFormat {
                                        font_id,
                                        color: tc,
                                        underline: if cell_format.underline {
                                            egui::Stroke::new(
                                                (1.0_f32 * self.viewport.zoom).max(1.0_f32),
                                                tc,
                                            )
                                        } else {
                                            egui::Stroke::NONE
                                        },
                                        ..Default::default()
                                    },
                                );
                                let galley = painter.layout_job(job);
                                let text_w = galley.size().x;
                                let x_local = match cell_format
                                    .align
                                    .unwrap_or(crate::table_ops::TableCellAlign::Left)
                                {
                                    crate::table_ops::TableCellAlign::Left => {
                                        cell_rect.left() + cell_pad
                                    }
                                    crate::table_ops::TableCellAlign::Center => {
                                        cell_rect.center().x - text_w * 0.5_f32
                                    }
                                    crate::table_ops::TableCellAlign::Right => {
                                        cell_rect.right() - cell_pad - text_w
                                    }
                                };
                                let local_anchor = egui::pos2(x_local, cell_rect.top() + cell_pad)
                                    - r_screen.center();
                                let world_anchor = center
                                    + egui::vec2(
                                        local_anchor.x * rad.cos() - local_anchor.y * rad.sin(),
                                        local_anchor.x * rad.sin() + local_anchor.y * rad.cos(),
                                    );
                                let mut ts = egui::epaint::TextShape::new(world_anchor, galley, tc);
                                ts.override_text_color = Some(tc);
                                if rad != 0.0_f32 {
                                    ts.angle = rad;
                                    painter.add(egui::Shape::Text(ts));
                                } else {
                                    painter
                                        .with_clip_rect(cell_rect.expand(1.0_f32))
                                        .add(egui::Shape::Text(ts));
                                }
                            }
                        }
                    }
                }
                ElementPayload::PictureFrame {
                    asset_name,
                    image_path,
                    effective_dpi,
                    fill,
                    stroke,
                    corner_radius,
                    shadow,
                    crop,
                    color_mode,
                    flip_h,
                    flip_v,
                    ..
                } => {
                    if shadow.enabled {
                        let offset = egui::vec2(
                            shadow.offset_x * self.viewport.zoom,
                            shadow.offset_y * self.viewport.zoom,
                        );
                        let s_color = apply_op(shadow.color);
                        let max_sr = (r_screen.width() * 0.5_f32).min(r_screen.height() * 0.5_f32);
                        let eff_sr = (*corner_radius * self.viewport.zoom)
                            .min(max_sr)
                            .max(0.0_f32);
                        let s_pts = if eff_sr > 0.5_f32 {
                            rounded_rect_points(r_screen.translate(offset), eff_sr, &rot_pt)
                        } else {
                            vec![
                                rot_pt(r_screen.left_top() + offset),
                                rot_pt(r_screen.right_top() + offset),
                                rot_pt(r_screen.right_bottom() + offset),
                                rot_pt(r_screen.left_bottom() + offset),
                            ]
                        };
                        painter.add(egui::Shape::convex_polygon(
                            s_pts,
                            s_color,
                            egui::Stroke::NONE,
                        ));
                    }
                    let mut rendered_image = false;
                    if let Some(path) = image_path {
                        let cache_key = (path.clone(), *color_mode);
                        if let Some(tex) = self.image_texture_cache.get(&cache_key) {
                            let tex_sz = tex.size();
                            let _orig_w = (tex_sz[0] as f32).max(1.0);
                            let _orig_h = (tex_sz[1] as f32).max(1.0);

                            // Proportional crop: trim percentage of UVs without distorting pixel aspect ratio
                            let crop_sides = effective_crop_sides(crop);
                            let crop_l = crop_sides.left;
                            let crop_r = crop_sides.right;
                            let crop_t = crop_sides.top;
                            let crop_b = crop_sides.bottom;

                            let uv_min = egui::pos2(
                                if *flip_h { 1.0_f32 - crop_r } else { crop_l },
                                if *flip_v { 1.0_f32 - crop_b } else { crop_t },
                            );
                            let uv_max = egui::pos2(
                                if *flip_h { crop_l } else { 1.0_f32 - crop_r },
                                if *flip_v { crop_t } else { 1.0_f32 - crop_b },
                            );

                            let uv_tl = egui::pos2(uv_min.x, uv_min.y);
                            let uv_tr = egui::pos2(uv_max.x, uv_min.y);
                            let uv_br = egui::pos2(uv_max.x, uv_max.y);
                            let uv_bl = egui::pos2(uv_min.x, uv_max.y);

                            // In Crop Mode: Render the full uncropped context picture dimmed behind the
                            // aperture. Flip-aware: the dim image is flipped exactly like the aperture and
                            // picture_full_rect() places the aperture at the flipped offset inside it, so the
                            // dimmed context lines up with the cropped window in both orientations.
                            if self.is_crop_mode && self.selected_id == Some(id) {
                                let full_r = picture_full_rect(r_screen, crop, *flip_h, *flip_v);
                                let dim_tint = crop_chrome(&pal).dim;
                                let (u_l, u_r) = if *flip_h {
                                    (1.0_f32, 0.0_f32)
                                } else {
                                    (0.0_f32, 1.0_f32)
                                };
                                let (v_t, v_b) = if *flip_v {
                                    (1.0_f32, 0.0_f32)
                                } else {
                                    (0.0_f32, 1.0_f32)
                                };
                                let mut dim_mesh = egui::Mesh::with_texture(tex.id());
                                let d_idx = dim_mesh.vertices.len() as u32;
                                dim_mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(full_r.left_top()),
                                    uv: egui::pos2(u_l, v_t),
                                    color: dim_tint,
                                });
                                dim_mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(full_r.right_top()),
                                    uv: egui::pos2(u_r, v_t),
                                    color: dim_tint,
                                });
                                dim_mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(full_r.right_bottom()),
                                    uv: egui::pos2(u_r, v_b),
                                    color: dim_tint,
                                });
                                dim_mesh.vertices.push(egui::epaint::Vertex {
                                    pos: rot_pt(full_r.left_bottom()),
                                    uv: egui::pos2(u_l, v_b),
                                    color: dim_tint,
                                });
                                dim_mesh.indices.extend_from_slice(&[
                                    d_idx,
                                    d_idx + 1,
                                    d_idx + 2,
                                    d_idx,
                                    d_idx + 2,
                                    d_idx + 3,
                                ]);
                                painter.add(egui::Shape::mesh(dim_mesh));
                            }

                            // Publisher aperture standard: frame vertices define visible window, UVs map cropped bounds
                            let (p_tl, p_tr, p_br, p_bl) = (
                                rot_pt(r_screen.left_top()),
                                rot_pt(r_screen.right_top()),
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.left_bottom()),
                            );

                            let tint_rgba = match fill {
                                FillStyle::Solid(c) => *c,
                                _ => [255, 255, 255, 255],
                            };
                            let tint = apply_op(tint_rgba);

                            let max_img_r =
                                (r_screen.width() * 0.5_f32).min(r_screen.height() * 0.5_f32);
                            let eff_img_r = (*corner_radius * self.viewport.zoom)
                                .min(max_img_r)
                                .max(0.0_f32);
                            let mut mesh = egui::Mesh::with_texture(tex.id());
                            if eff_img_r > 0.5_f32 {
                                let unrot_pts = rounded_rect_points(r_screen, eff_img_r, &|p| p);
                                let uv_c = egui::pos2(
                                    (uv_min.x + uv_max.x) * 0.5_f32,
                                    (uv_min.y + uv_max.y) * 0.5_f32,
                                );
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: center,
                                    uv: uv_c,
                                    color: tint,
                                });
                                let inv_w = 1.0_f32 / r_screen.width().max(1.0_f32);
                                let inv_h = 1.0_f32 / r_screen.height().max(1.0_f32);
                                for &up in &unrot_pts {
                                    let fx =
                                        ((up.x - r_screen.left()) * inv_w).clamp(0.0_f32, 1.0_f32);
                                    let fy =
                                        ((up.y - r_screen.top()) * inv_h).clamp(0.0_f32, 1.0_f32);
                                    let uv = egui::pos2(
                                        uv_min.x + (uv_max.x - uv_min.x) * fx,
                                        uv_min.y + (uv_max.y - uv_min.y) * fy,
                                    );
                                    mesh.vertices.push(egui::epaint::Vertex {
                                        pos: rot_pt(up),
                                        uv,
                                        color: tint,
                                    });
                                }
                                let n = unrot_pts.len() as u32;
                                for i in 0..n {
                                    let next = (i + 1) % n;
                                    mesh.indices.extend_from_slice(&[0, 1 + i, 1 + next]);
                                }
                            } else {
                                let idx0 = mesh.vertices.len() as u32;
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: p_tl,
                                    uv: uv_tl,
                                    color: tint,
                                });
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: p_tr,
                                    uv: uv_tr,
                                    color: tint,
                                });
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: p_br,
                                    uv: uv_br,
                                    color: tint,
                                });
                                mesh.vertices.push(egui::epaint::Vertex {
                                    pos: p_bl,
                                    uv: uv_bl,
                                    color: tint,
                                });
                                mesh.indices.extend_from_slice(&[
                                    idx0,
                                    idx0 + 1,
                                    idx0 + 2,
                                    idx0,
                                    idx0 + 2,
                                    idx0 + 3,
                                ]);
                            }
                            painter.add(egui::Shape::mesh(mesh));

                            if stroke.width > 0.0_f32 {
                                let stroke_c = apply_op(stroke.color);
                                let stroke_obj =
                                    egui::Stroke::new(stroke.width * self.viewport.zoom, stroke_c);
                                let dash_pat = stroke.effective_dash_pattern();
                                let max_r =
                                    (r_screen.width() * 0.5_f32).min(r_screen.height() * 0.5_f32);
                                let effective_r = (*corner_radius * self.viewport.zoom)
                                    .min(max_r)
                                    .max(0.0_f32);
                                if effective_r > 0.5_f32 {
                                    if dash_pat == DashPattern::Solid
                                        && elem.rotation_deg == 0.0_f32
                                    {
                                        painter.rect_stroke(r_screen, effective_r, stroke_obj);
                                    } else {
                                        let pts =
                                            rounded_rect_points(r_screen, effective_r, &rot_pt);
                                        paint_styled_polyline(
                                            &painter, &pts, true, stroke_obj, dash_pat,
                                        );
                                    }
                                } else {
                                    let pts = vec![
                                        rot_pt(r_screen.left_top()),
                                        rot_pt(r_screen.right_top()),
                                        rot_pt(r_screen.right_bottom()),
                                        rot_pt(r_screen.left_bottom()),
                                    ];
                                    paint_styled_polyline(
                                        &painter, &pts, true, stroke_obj, dash_pat,
                                    );
                                }
                            }
                            rendered_image = true;
                        }
                    }

                    if !rendered_image {
                        let fill_c = match fill {
                            FillStyle::Solid(fc) => apply_op(*fc),
                            FillStyle::LinearGradient { start_color, .. } => apply_op(*start_color),
                            FillStyle::None => egui::Color32::from_rgb(245, 246, 250),
                        };
                        let stroke_c = apply_op(stroke.color);
                        let stroke_obj =
                            egui::Stroke::new(stroke.width * self.viewport.zoom, stroke_c);
                        let dash_pat = stroke.effective_dash_pattern();
                        let max_r = (r_screen.width() * 0.5_f32).min(r_screen.height() * 0.5_f32);
                        let effective_r = (*corner_radius * self.viewport.zoom)
                            .min(max_r)
                            .max(0.0_f32);
                        let pts = if effective_r > 0.5_f32 {
                            rounded_rect_points(r_screen, effective_r, &rot_pt)
                        } else {
                            vec![
                                rot_pt(r_screen.left_top()),
                                rot_pt(r_screen.right_top()),
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.left_bottom()),
                            ]
                        };
                        paint_styled_polygon(&painter, pts, fill_c, stroke_obj, dash_pat);

                        let is_pending = if let Some(ref p) = image_path {
                            let key = (p.clone(), *color_mode);
                            self.pending_image_loads
                                .lock()
                                .map(|lock| lock.contains(&key))
                                .unwrap_or(false)
                        } else {
                            false
                        };

                        if is_pending {
                            painter.text(
                                rot_pt(r_screen.center()),
                                egui::Align2::CENTER_CENTER,
                                format!("{}  Loading {}...", icons::HOURGLASS, asset_name),
                                egui::FontId::proportional(TYPE_BODY),
                                pal.handle_border,
                            );
                        } else {
                            painter.line_segment(
                                [rot_pt(r_screen.left_top()), rot_pt(r_screen.right_bottom())],
                                egui::Stroke::new(1.0_f32, egui::Color32::from_black_alpha(40)),
                            );
                            painter.line_segment(
                                [rot_pt(r_screen.right_top()), rot_pt(r_screen.left_bottom())],
                                egui::Stroke::new(1.0_f32, egui::Color32::from_black_alpha(40)),
                            );
                            painter.text(
                                rot_pt(r_screen.center()),
                                egui::Align2::CENTER_CENTER,
                                format!(
                                    "{}\n({} DPI)\n[Double-click to Choose Image]",
                                    asset_name, effective_dpi
                                ),
                                egui::FontId::proportional(12.0_f32),
                                egui::Color32::DARK_GRAY,
                            );
                        }
                    }
                }
            }

            let elem_editable = !elem.locked && is_layer_visible && !is_layer_locked;

            // Per-element outlines while multiple objects are selected. The primary keeps the
            // stronger outline; secondary members stay slightly softer. The combined selection
            // box and its handles are drawn once after this loop.
            if self.selected_ids.len() > 1 && self.selected_ids.contains(&id) {
                let is_primary = self.selected_id == Some(id);
                let box_pts = vec![
                    rot_pt(r_screen.left_top()),
                    rot_pt(r_screen.right_top()),
                    rot_pt(r_screen.right_bottom()),
                    rot_pt(r_screen.left_bottom()),
                ];
                let chrome = selection_chrome(&pal, elem_editable, self.dark_mode);
                let stroke_col = if elem_editable {
                    if self.dark_mode {
                        if is_primary {
                            pal.selection_box
                        } else {
                            pal.accent_hover
                        }
                    } else if is_primary {
                        pal.selection_box
                    } else {
                        pal.accent_hover
                    }
                } else {
                    chrome.outline
                };
                let width = if is_primary {
                    chrome.outline_width
                } else {
                    (chrome.outline_width - 0.3_f32).max(1.0_f32)
                };
                painter.add(egui::Shape::closed_line(
                    box_pts,
                    egui::Stroke::new(width, stroke_col),
                ));
            }

            // Selection Bounding Box & 8 Transform Handles / Publisher Crop Brackets & Rotation Stalk.
            // For a multi-selection these per-element handles are replaced by the combined box below.
            if self.selected_id == Some(id) && self.selected_ids.len() <= 1 {
                let chrome = selection_chrome(&pal, elem_editable, self.dark_mode);
                let box_pts = vec![
                    rot_pt(r_screen.left_top()),
                    rot_pt(r_screen.right_top()),
                    rot_pt(r_screen.right_bottom()),
                    rot_pt(r_screen.left_bottom()),
                ];
                if !elem_editable {
                    // Locked object / locked or hidden layer: never show live handles or the rotation
                    // stalk (the canvas also swallows presses inside this area, so nothing falls through
                    // to marquee/deselect). A muted outline + label explains the state.
                    painter.add(egui::Shape::closed_line(
                        box_pts,
                        egui::Stroke::new(chrome.outline_width, chrome.outline),
                    ));
                    painter.text(
                        rot_pt(r_screen.left_top()) + egui::vec2(0.0_f32, -5.0_f32),
                        egui::Align2::LEFT_BOTTOM,
                        format!("{}  Locked", icons::LOCK),
                        egui::FontId::proportional(TYPE_CAPTION),
                        chrome.outline,
                    );
                } else {
                    if self.is_crop_mode
                        && matches!(elem.payload, ElementPayload::PictureFrame { .. })
                    {
                        // Publisher-style heavy crop brackets & edge T-bars, tinted with the
                        // handle accent so crop mode reads as part of the selection chrome.
                        let crop = crop_chrome(&pal);
                        let b_stroke = egui::Stroke::new(crop.bracket_width, crop.bracket);
                        let arm = crop.arm;

                        painter.line_segment(
                            [
                                rot_pt(r_screen.left_top()),
                                rot_pt(r_screen.left_top() + egui::vec2(arm, 0.0)),
                            ],
                            b_stroke,
                        );
                        painter.line_segment(
                            [
                                rot_pt(r_screen.left_top()),
                                rot_pt(r_screen.left_top() + egui::vec2(0.0, arm)),
                            ],
                            b_stroke,
                        );

                        painter.line_segment(
                            [
                                rot_pt(r_screen.right_top()),
                                rot_pt(r_screen.right_top() - egui::vec2(arm, 0.0)),
                            ],
                            b_stroke,
                        );
                        painter.line_segment(
                            [
                                rot_pt(r_screen.right_top()),
                                rot_pt(r_screen.right_top() + egui::vec2(0.0, arm)),
                            ],
                            b_stroke,
                        );

                        painter.line_segment(
                            [
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.right_bottom() - egui::vec2(arm, 0.0)),
                            ],
                            b_stroke,
                        );
                        painter.line_segment(
                            [
                                rot_pt(r_screen.right_bottom()),
                                rot_pt(r_screen.right_bottom() - egui::vec2(0.0, arm)),
                            ],
                            b_stroke,
                        );

                        painter.line_segment(
                            [
                                rot_pt(r_screen.left_bottom()),
                                rot_pt(r_screen.left_bottom() + egui::vec2(arm, 0.0)),
                            ],
                            b_stroke,
                        );
                        painter.line_segment(
                            [
                                rot_pt(r_screen.left_bottom()),
                                rot_pt(r_screen.left_bottom() - egui::vec2(0.0, arm)),
                            ],
                            b_stroke,
                        );

                        painter.line_segment(
                            [
                                rot_pt(r_screen.center_top() - egui::vec2(arm * 0.5, 0.0)),
                                rot_pt(r_screen.center_top() + egui::vec2(arm * 0.5, 0.0)),
                            ],
                            b_stroke,
                        );
                        painter.line_segment(
                            [
                                rot_pt(r_screen.center_bottom() - egui::vec2(arm * 0.5, 0.0)),
                                rot_pt(r_screen.center_bottom() + egui::vec2(arm * 0.5, 0.0)),
                            ],
                            b_stroke,
                        );
                        painter.line_segment(
                            [
                                rot_pt(r_screen.left_center() - egui::vec2(0.0, arm * 0.5)),
                                rot_pt(r_screen.left_center() + egui::vec2(0.0, arm * 0.5)),
                            ],
                            b_stroke,
                        );
                        painter.line_segment(
                            [
                                rot_pt(r_screen.right_center() - egui::vec2(0.0, arm * 0.5)),
                                rot_pt(r_screen.right_center() + egui::vec2(0.0, arm * 0.5)),
                            ],
                            b_stroke,
                        );
                    }
                    painter.add(egui::Shape::closed_line(
                        box_pts,
                        egui::Stroke::new(chrome.outline_width, chrome.outline),
                    ));

                    let handle_points = [
                        (ResizeHandle::TopLeft, rot_pt(r_screen.left_top())),
                        (ResizeHandle::TopCenter, rot_pt(r_screen.center_top())),
                        (ResizeHandle::TopRight, rot_pt(r_screen.right_top())),
                        (ResizeHandle::RightCenter, rot_pt(r_screen.right_center())),
                        (ResizeHandle::BottomRight, rot_pt(r_screen.right_bottom())),
                        (ResizeHandle::BottomCenter, rot_pt(r_screen.center_bottom())),
                        (ResizeHandle::BottomLeft, rot_pt(r_screen.left_bottom())),
                        (ResizeHandle::LeftCenter, rot_pt(r_screen.left_center())),
                    ];

                    // Round surface-filled handles with an accent ring; positions and the 14px
                    // hit radius in `selected_handle_at` are unchanged.
                    for (_h_kind, h_pt) in &handle_points {
                        painter.circle_filled(*h_pt, chrome.handle_radius, chrome.handle_fill);
                        painter.circle_stroke(
                            *h_pt,
                            chrome.handle_radius,
                            egui::Stroke::new(chrome.handle_stroke, chrome.handle_border),
                        );
                    }

                    // Dedicated Rotation Stalk extending perpendicular to the top edge
                    let up_vec = egui::vec2(rad.sin(), -rad.cos());
                    let stalk_base = rot_pt(r_screen.center_top());
                    let stalk_tip = stalk_base + up_vec * 36.0_f32;
                    painter.line_segment(
                        [stalk_base, stalk_tip],
                        egui::Stroke::new(1.5_f32, chrome.outline),
                    );
                    // Round rotation grip in the same surface + accent language as the handles;
                    // its position (36px above the top edge) and hit radius stay unchanged.
                    let stalk_radius = 8.0_f32;
                    painter.circle_filled(stalk_tip, stalk_radius, chrome.handle_fill);
                    painter.circle_stroke(
                        stalk_tip,
                        stalk_radius,
                        egui::Stroke::new(2.0_f32, chrome.handle_border),
                    );
                    painter.text(
                        stalk_tip,
                        egui::Align2::CENTER_CENTER,
                        icons::ROTATE_CW,
                        egui::FontId::new(11.0_f32, egui::FontFamily::Proportional),
                        chrome.handle_border,
                    );
                }
            }
        }

        // Combined multi-selection box and resize handles. Dragging any of the eight handles scales
        // every selected element together about the opposite side/corner; the rotation stalk is
        // intentionally omitted for multi-selection (use the topbar/menu rotation for groups).
        if self.selected_ids.len() > 1 && !self.is_crop_mode {
            if let Some(bounds) = self.selection_bounds_doc(true) {
                let r = self.viewport.doc_rect_to_screen(bounds);
                let chrome = selection_chrome(&pal, true, self.dark_mode);
                let box_pts = vec![
                    r.left_top(),
                    r.right_top(),
                    r.right_bottom(),
                    r.left_bottom(),
                ];
                painter.add(egui::Shape::closed_line(
                    box_pts,
                    egui::Stroke::new(chrome.outline_width, chrome.outline),
                ));
                let handle_points = [
                    r.left_top(),
                    r.center_top(),
                    r.right_top(),
                    r.right_center(),
                    r.right_bottom(),
                    r.center_bottom(),
                    r.left_bottom(),
                    r.left_center(),
                ];
                for h_pt in handle_points {
                    painter.circle_filled(h_pt, chrome.handle_radius, chrome.handle_fill);
                    painter.circle_stroke(
                        h_pt,
                        chrome.handle_radius,
                        egui::Stroke::new(chrome.handle_stroke, chrome.handle_border),
                    );
                }
            }
        }

        // In-Place Microsoft Publisher-Style Inline Text Box Editing
        if let Some(edit_id) = self.editing_text_id {
            let mut finish_editing = false;
            let mut did_focus = false;
            // Stable widget id so we can seed the TextEdit cursor at the clicked character before
            // its first frame (the default would jump to the end of the story).
            let editor_id = ui.make_persistent_id(("oxide_inline_text_editor", edit_id));
            // A just-started edit queues focus for the frame in which the editor widget will
            // exist. The queue is consumed as "focus this frame" but is only retired after a
            // frame boundary confirms that the editor actually retained focus. That retry is
            // important in a real eframe window, where the first request can be undone by a
            // pointer press or another focus transition in the same frame.
            let mut pending_focus = pending_inline_text_editor_focus(ui.ctx(), edit_id);
            if self.just_started_text_edit && !pending_focus {
                mark_pending_inline_text_editor_focus(ui.ctx(), edit_id);
                pending_focus = true;
            }
            let editor_was_focused = ui.memory(|mem| mem.has_focus(editor_id));
            if pending_focus && editor_was_focused {
                clear_pending_inline_text_editor_focus(ui.ctx(), edit_id);
                pending_focus = false;
            }
            // A press inside the active editor, or inside the text area of another frame in the
            // same story, is a same-story reposition/re-focus gesture. egui's TextEdit surrenders
            // focus on any pointer press outside its widget, so don't treat that lost focus as
            // "finish editing": the release click will move the caret (preserving TextEdit undo
            // history) instead of tearing the editor down and starting a new one.
            let keep_editing_on_pointer = {
                let press = ui
                    .input(|i| i.pointer.press_origin())
                    .or_else(|| ui.input(|i| i.pointer.interact_pos()));
                press
                    .map(|p| {
                        if inline_editor_screen_rect
                            .map(|r| r.contains(p))
                            .unwrap_or(false)
                        {
                            return true;
                        }
                        let doc_pos = self.viewport.screen_to_doc(p);
                        match self.editable_text_frame_zone_at(doc_pos) {
                            Some((frame_id, true)) => {
                                Some(
                                    crate::text_story::story_chain_in_document(&self.doc, frame_id)
                                        .0,
                                ) == self.editing_text_id
                            }
                            _ => false,
                        }
                    })
                    .unwrap_or(false)
            };
            let outside_pointer_press =
                ui.input(|i| i.pointer.any_pressed()) && !keep_editing_on_pointer;
            let should_focus = (self.just_started_text_edit || pending_focus)
                && !outside_pointer_press
                && ui.is_enabled();
            // Updated from the TextEdit cursor each frame; applied after the page borrow ends so a
            // stale selection never outlives its editor or ranges past the edited text.
            let mut pending_text_selection: Option<Option<TextEditSelection>> = None;
            let mut pending_text_caret: Option<usize> = None;
            // Set when the editor clears placeholder text or the TextEdit mutates the story this
            // frame; the pending click-into-edit undo base is pushed after the page borrow ends.
            let mut text_edit_mutated_this_frame = false;
            // Preview of what the committed frame will display (tokens expanded, placeholder = empty)
            // so the editor's auto-fit size and column geometry match the canvas rendering.
            let edit_preview_text = {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                page.elements
                    .get(&edit_id)
                    .and_then(|e| match &e.payload {
                        ElementPayload::TextFrame { text, .. } => {
                            let is_placeholder = text_is_placeholder_content(text);
                            Some(if is_placeholder {
                                String::new()
                            } else {
                                self.doc
                                    .format_text_for_page(text, self.doc.active_page_idx)
                            })
                        }
                        _ => None,
                    })
                    .unwrap_or_default()
            };
            // Phase 5 WYSIWYG: capture the committed rich layout for the active anchor frame (the
            // underlay), all frame specs for a threaded story, and the mapping source before the
            // mutable page borrow. Everything outside the supported subset leaves `wysiwyg_plan`
            // empty and keeps the existing egui editor path unchanged.
            let story_chain = story_scope.chain(edit_id).1;
            let wysiwyg_plan: Option<WysiwygEditorPlan> = if story_chain.len() > 1 {
                if elements_map.contains_key(&edit_id) {
                    if let Some((anchor_id, _)) = edit_anchor {
                        let measurer = EguiRichTextMeasurer {
                            ctx: ui.ctx(),
                            valid_font_families: &self.valid_font_families,
                            zoom: self.viewport.zoom,
                        };
                        build_wysiwyg_thread_plan(
                            &story_scope,
                            edit_id,
                            anchor_id,
                            self.doc.active_page_idx,
                            &measurer,
                        )
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else if edit_anchor
                .map(|(anchor_id, _)| anchor_id)
                .unwrap_or(edit_id)
                == edit_id
            {
                elements_map
                    .get(&edit_id)
                    .filter(|elem| {
                        let rich_active = crate::text_story::renders_with_rich_path(elem)
                            || crate::text_story::page_has_text_wrap_obstacles(
                                &self.doc,
                                elements_map,
                            );
                        let chain_len = story_chain.len();
                        wysiwyg_editor_static_eligible(elem, chain_len, rich_active)
                    })
                    .and_then(|elem| {
                        let measurer = EguiRichTextMeasurer {
                            ctx: ui.ctx(),
                            valid_font_families: &self.valid_font_families,
                            zoom: self.viewport.zoom,
                        };
                        let spec = story_scope.flow_spec_for_frame(edit_id)?;
                        let mut underlay = story_scope.layout_frame(
                            self.doc.active_page_idx,
                            edit_id,
                            &measurer,
                        )?;
                        let ElementPayload::TextFrame {
                            text, auto_size, ..
                        } = &elem.payload
                        else {
                            return None;
                        };
                        // The committed engine emits no lines for an empty story. Synthesize the
                        // caret-only first line for the editor (never painted: it has no spans).
                        if text.is_empty() && underlay.lines.is_empty() {
                            underlay.lines.push(crate::rich_text::empty_story_line(
                                &underlay.base_style,
                                &spec,
                            )?);
                        }
                        if !wysiwyg_layout_supported(text, &underlay.lines, &spec) {
                            return None;
                        }
                        Some(WysiwygEditorPlan {
                            spec,
                            underlay,
                            raw_text: text.clone(),
                            auto_size: *auto_size,
                            chain_specs: Vec::new(),
                            anchor_index: 0,
                        })
                    })
            } else {
                None
            };
            {
                let (anchor_id, anchor_start_byte) = edit_anchor.unwrap_or((edit_id, 0));
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                let anchor_geom = page.elements.get(&anchor_id).cloned();
                if let Some(elem) = page.elements.get_mut(&edit_id) {
                    let anchor_rect = anchor_geom
                        .as_ref()
                        .map(|e| e.rect())
                        .unwrap_or_else(|| elem.rect());
                    let anchor_rotation = anchor_geom
                        .as_ref()
                        .map(|e| e.rotation_deg)
                        .unwrap_or(elem.rotation_deg);
                    let anchor_opacity = anchor_geom
                        .as_ref()
                        .map(|e| e.opacity)
                        .unwrap_or(elem.opacity);
                    let r_screen = self.viewport.doc_rect_to_screen(anchor_rect);
                    // Rotated frames can't host a rotated egui TextEdit; edit upright in an overlay card
                    // centred on the rotated frame's AABB, using the local wrap width/height so the text
                    // wraps the same way it will when committed.
                    let overlay_center = if anchor_rotation.abs() > 0.001_f32 {
                        anchor_geom
                            .as_ref()
                            .map(|e| self.viewport.doc_rect_to_screen(e.rotated_aabb()).center())
                    } else {
                        None
                    };
                    let is_rotated_edit = overlay_center.is_some();
                    if let ElementPayload::TextFrame {
                        text,
                        style,
                        columns,
                        column_gutter_pt,
                        vertical_align,
                        padding_pt,
                        runs,
                        ..
                    } = &mut elem.payload
                    {
                        // Geometry comes from the caret frame (anchor); style and text come from
                        // the story head. Threaded continuations are repaired to the head's style.
                        let (a_columns, a_gutter, a_padding, a_vertical) = anchor_geom
                            .as_ref()
                            .and_then(|e| match &e.payload {
                                ElementPayload::TextFrame {
                                    columns,
                                    column_gutter_pt,
                                    padding_pt,
                                    vertical_align,
                                    ..
                                } => Some((
                                    *columns,
                                    *column_gutter_pt,
                                    *padding_pt,
                                    *vertical_align,
                                )),
                                _ => None,
                            })
                            .unwrap_or((*columns, *column_gutter_pt, *padding_pt, *vertical_align));
                        let style = style.clone();
                        let columns = a_columns;
                        let column_gutter_pt = a_gutter;
                        let padding_pt = a_padding;
                        let vertical_align = a_vertical;
                        // Instantly clear any placeholder text the moment the user clicks into the text box.
                        // Placeholder text is not real user content, so drop any runs that referenced it
                        // instead of trying to remap them onto the cleared text.
                        if text_is_placeholder_content(text) {
                            text.clear();
                            runs.clear();
                            text_edit_mutated_this_frame = true;
                        }
                        // Snapshot the raw head text before TextEdit mutates it so inline character
                        // runs can be shifted/clipped to follow the edit (model diff helper), and so
                        // the layouter can tell when its string no longer matches the run offsets.
                        let old_text = text.clone();
                        // The underlay was laid out for the pre-clear raw text; only use it while
                        // that text is still the exact string the editor is about to edit.
                        let wysiwyg_active = wysiwyg_plan
                            .as_ref()
                            .is_some_and(|plan| plan.raw_text == old_text);
                        let wysiwyg_thread = wysiwyg_active
                            && wysiwyg_plan
                                .as_ref()
                                .is_some_and(|plan| plan.chain_specs.len() > 1);
                        let wysiwyg_chain_multicolumn = wysiwyg_active
                            && wysiwyg_plan.as_ref().is_some_and(|plan| {
                                wysiwyg_thread_has_multicolumn(&plan.chain_specs)
                            });

                        let font_family = resolve_safe_font_family(
                            &self.valid_font_families,
                            &style.font_family,
                            style.bold,
                            style.italic,
                        );
                        let tc = egui::Color32::from_rgba_unmultiplied(
                            style.color[0],
                            style.color[1],
                            style.color[2],
                            style.color[3],
                        );

                        // Shared layout: same frame/padding/columns/gutter/style inputs and the same
                        // egui measurer as the canvas painter, so the editor's auto-fit size and column
                        // width match what will be painted on commit.
                        let text_layout = layout_canvas_text(
                            ui.ctx(),
                            self.viewport.zoom,
                            &font_family,
                            &edit_preview_text,
                            &style,
                            anchor_rect.width(),
                            anchor_rect.height(),
                            padding_pt,
                            columns,
                            column_gutter_pt,
                        );
                        let metrics = text_layout.metrics;
                        let fitted_size = text_layout.result.font_size;
                        let zoom = self.viewport.zoom;
                        let pad_t = metrics.padding[0] * zoom;
                        let pad_b = metrics.padding[2] * zoom;
                        let pad_l = metrics.padding[3] * zoom;
                        let usable_w = metrics.content_width * zoom;
                        let usable_h = metrics.content_height * zoom;
                        let col_count = metrics.column_count;
                        let col_w = metrics.column_width * zoom;

                        let halign = match style.align {
                            HorizontalAlign::Center => egui::Align::Center,
                            HorizontalAlign::Right => egui::Align::RIGHT,
                            HorizontalAlign::Left | HorizontalAlign::Justified => egui::Align::LEFT,
                        };

                        let font_id = egui::FontId::new(fitted_size * zoom, font_family);
                        // Match the line height of the committed shared layout (fallback to the style
                        // factor for an empty frame where there are no lines yet).
                        let editor_line_height_pt = text_layout
                            .result
                            .lines
                            .first()
                            .map(|line| line.line_height)
                            .unwrap_or_else(|| {
                                let factor = if style.line_height_factor.is_finite()
                                    && style.line_height_factor > 0.0_f32
                                {
                                    style.line_height_factor.clamp(0.05_f32, 100.0_f32)
                                } else {
                                    1.0_f32
                                };
                                fitted_size * factor
                            });
                        // Compute vertical offset and text height inside frame so inline editing respects v-align immediately
                        let edit_line_h = Some(editor_line_height_pt * zoom);
                        let is_justified = style.align == HorizontalAlign::Justified;
                        // Character-run styling context for the editor overlay. Runs are UTF-8 byte
                        // offsets into `text` (the raw string the TextEdit edits), so each resolved
                        // section can be styled without changing the string, its line breaks or the
                        // galley's byte/char indices: egui's cursor and selection mapping stays valid.
                        let editor_base_style = crate::model::resolve_character_style(
                            &style,
                            &crate::model::CharacterStyleOverrides::default(),
                        );
                        let editor_runs = runs.clone();
                        let editor_character_styles = if editor_runs.is_empty() {
                            Vec::new()
                        } else {
                            self.doc.character_styles.clone()
                        };
                        let editor_font_families = if editor_runs.is_empty() {
                            std::collections::HashSet::new()
                        } else {
                            self.valid_font_families.clone()
                        };
                        let editor_context = InlineEditorStyleContext {
                            base_style: editor_base_style.clone(),
                            base_font_id: font_id.clone(),
                            base_color: tc,
                            runs: editor_runs,
                            character_styles: editor_character_styles,
                            valid_font_families: editor_font_families,
                            font_scale: inline_editor_font_scale(fitted_size, &editor_base_style),
                            zoom,
                            line_height_px: edit_line_h,
                        };
                        // Measure job: same run sections as the visible overlay, so vertical placement
                        // and the live shadow/outline underneath see the styled runs; its colour is a
                        // placeholder that the shadow/outline TextShapes recolour.
                        let measure_job = build_inline_editor_job(&InlineEditorJobSpec {
                            context: &editor_context,
                            text,
                            wrap_max_width: col_w,
                            halign,
                            justify: is_justified,
                            color_override: Some(egui::Color32::PLACEHOLDER),
                            decorations: false,
                            use_run_style: inline_editor_use_run_styling(
                                text,
                                &old_text,
                                &editor_context.runs,
                            ),
                        });
                        let measure_galley = ui.painter().layout_job(measure_job);
                        let measure_size = measure_galley.size();
                        let text_h = measure_size.y;
                        let _text_w = measure_size.x;
                        let v_offset = match vertical_align {
                            VerticalAlign::Top => pad_t,
                            VerticalAlign::Center => {
                                pad_t + (usable_h - text_h).max(0.0_f32) * 0.5_f32
                            }
                            VerticalAlign::Bottom => {
                                (r_screen.height() - pad_b - text_h).max(pad_t)
                            }
                        };

                        // WYSIWYG multi-column rows carry absolute column x positions, so the edit
                        // rect/response must span the whole content width, not one column. The
                        // legacy/fallback editor keeps its per-column edit rect.
                        let target_wrap_w = if wysiwyg_active || col_count == 1 {
                            usable_w
                        } else {
                            col_w
                        };
                        // WYSIWYG layouter inputs: the underlay's rich layout for the pre-edit
                        // string and everything needed to re-run it for egui's live string.
                        let wysiwyg_context = if wysiwyg_active {
                            wysiwyg_plan.as_ref().map(|plan| WysiwygEditorContext {
                                spec: plan.spec.clone(),
                                chain_specs: plan.chain_specs.clone(),
                                anchor_index: plan.anchor_index,
                                auto_size: plan.auto_size,
                                base_style: style.clone(),
                                runs: editor_context.runs.clone(),
                                character_styles: editor_context.character_styles.clone(),
                                valid_font_families: self.valid_font_families.clone(),
                                zoom,
                                run_indexed_text: old_text.clone(),
                                legacy_context: editor_context.clone(),
                            })
                        } else {
                            None
                        };
                        // When the caret frame is a continuation, scroll the whole-story editor so
                        // that frame's first visible line sits at the frame top. The editor clip
                        // then shows exactly the part of the story that belongs to this frame;
                        // typing at the bottom naturally spills into the next linked frame.
                        let anchor_scroll =
                            if !wysiwyg_active && anchor_id != edit_id && !is_rotated_edit {
                                let mut start = anchor_start_byte.min(text.len());
                                while start > 0 && !text.is_char_boundary(start) {
                                    start -= 1;
                                }
                                let char_idx = text[..start].chars().count();
                                // Use the row that *starts* at this character; `pos_from_ccursor`
                                // returns the previous row for a character exactly at a wrap boundary,
                                // which would show the last line of the previous frame here.
                                galley_row_top_for_char(&measure_galley, char_idx)
                            } else {
                                0.0_f32
                            };
                        // WYSIWYG rows carry the rich line's final y (including center/bottom
                        // vertical alignment) relative to the content top, so the edit rect must
                        // start at the content top rather than applying the legacy vertical shift.
                        let base_top = if wysiwyg_active || anchor_id != edit_id {
                            r_screen.top() + pad_t
                        } else {
                            (r_screen.top() + v_offset).max(r_screen.top() + pad_t)
                        };
                        let edit_top = base_top - anchor_scroll;
                        let edit_left = r_screen.left() + pad_l;
                        let edit_bottom = if wysiwyg_thread {
                            (r_screen.bottom() - pad_b).max(edit_top + 20.0_f32)
                        } else {
                            (r_screen.bottom() - pad_b).max(edit_top + text_h.max(20.0_f32))
                        };
                        let mut edit_rect = egui::Rect::from_min_max(
                            egui::pos2(edit_left, edit_top),
                            egui::pos2(edit_left + target_wrap_w, edit_bottom),
                        );
                        if let Some(center) = overlay_center {
                            // Upright edit card centred on the rotated frame; local wrap width & height.
                            edit_rect = egui::Rect::from_center_size(
                                center,
                                egui::vec2(target_wrap_w, usable_h.max(40.0_f32)),
                            );
                        }
                        let edit_clip = if is_rotated_edit {
                            canvas_rect
                        } else if wysiwyg_thread {
                            edit_rect.intersect(canvas_rect)
                        } else {
                            r_screen.intersect(canvas_rect)
                        };

                        // `old_text` is the raw string the runs index. The layouter falls back to
                        // base-only styling if egui hands it a different string (see
                        // `inline_editor_use_run_styling`).
                        let wysiwyg_interaction_context = wysiwyg_context.clone();
                        let old_text_snapshot: &str = old_text.as_str();

                        let text_pos = match style.align {
                            HorizontalAlign::Left | HorizontalAlign::Justified => {
                                egui::pos2(edit_rect.left(), edit_rect.top())
                            }
                            HorizontalAlign::Center => {
                                egui::pos2(edit_rect.center().x, edit_rect.top())
                            }
                            HorizontalAlign::Right => {
                                egui::pos2(edit_rect.right(), edit_rect.top())
                            }
                        };

                        let elem_op = anchor_opacity.clamp(0.0_f32, 1.0_f32);
                        let apply_op = |c: [u8; 4]| -> egui::Color32 {
                            let a = ((c[3] as f32) * elem_op).round() as u8;
                            egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a)
                        };

                        // WYSIWYG rich underlay: the committed rich layout (per-span styles, runs,
                        // alignment, paragraph gaps, hyphenation, wrap-obstacle indents, shadow/
                        // outline) is painted beneath the TextEdit. The TextEdit galley for this
                        // frame has blank visuals and only contributes cursor/selection/IME
                        // behavior, so the rich text is never painted twice.
                        if wysiwyg_active {
                            if let Some(plan) = &wysiwyg_plan {
                                if !plan.underlay.lines.is_empty() {
                                    let underlay_metrics = canvas_frame_metrics(
                                        plan.spec.width,
                                        plan.spec.height,
                                        plan.spec.padding_pt,
                                        plan.spec.columns,
                                        plan.spec.column_gutter_pt,
                                    );
                                    paint_rich_text_lines(
                                        &painter,
                                        elem_op,
                                        &plan.underlay.lines,
                                        r_screen,
                                        zoom,
                                        0.0_f32,
                                        r_screen.center(),
                                        underlay_metrics,
                                        &self.valid_font_families,
                                    );
                                }
                            }
                        }

                        if is_rotated_edit {
                            // Make it obvious this upright card is an editor overlaying the rotated frame,
                            // and label it so the orientation change while editing isn't misleading.
                            let card = edit_rect.expand(4.0_f32);
                            paint_canvas_callout(
                                ui.painter(),
                                &pal,
                                self.dark_mode,
                                card,
                                RADIUS_MD,
                                pal.handle_border,
                            );
                            ui.painter().text(
                                egui::pos2(card.center().x, card.top() - 4.0_f32),
                                egui::Align2::CENTER_BOTTOM,
                                format!("{}  Editing rotated frame (upright)", icons::TEXT),
                                egui::FontId::proportional(TYPE_CAPTION),
                                pal.handle_border,
                            );
                        }

                        // Live Text Drop Shadow rendered underneath active text editor. The rich
                        // underlay already carries per-span shadow/outline for the WYSIWYG path.
                        if !wysiwyg_active && style.shadow.enabled {
                            let s_off = egui::vec2(
                                style.shadow.offset_x * zoom,
                                style.shadow.offset_y * zoom,
                            );
                            let s_col = apply_op(style.shadow.color);
                            let mut ts_shadow = egui::epaint::TextShape::new(
                                text_pos + s_off,
                                measure_galley.clone(),
                                s_col,
                            );
                            ts_shadow.override_text_color = Some(s_col);
                            ui.painter()
                                .with_clip_rect(edit_clip)
                                .add(egui::Shape::Text(ts_shadow));
                        }

                        // Live Text Outline rendered underneath active text editor.
                        if !wysiwyg_active
                            && style.outline_width > 0.0_f32
                            && style.outline_color[3] > 0
                        {
                            let ow = (style.outline_width * zoom).max(0.5_f32);
                            let out_c = apply_op(style.outline_color);
                            let d = ow * std::f32::consts::FRAC_1_SQRT_2;
                            let offsets = [
                                egui::vec2(-ow, 0.0_f32),
                                egui::vec2(ow, 0.0_f32),
                                egui::vec2(0.0_f32, -ow),
                                egui::vec2(0.0_f32, ow),
                                egui::vec2(-d, -d),
                                egui::vec2(d, -d),
                                egui::vec2(-d, d),
                                egui::vec2(d, d),
                            ];
                            for off in offsets {
                                let mut ts_out = egui::epaint::TextShape::new(
                                    text_pos + off,
                                    measure_galley.clone(),
                                    out_c,
                                );
                                ts_out.override_text_color = Some(out_c);
                                ui.painter()
                                    .with_clip_rect(edit_clip)
                                    .add(egui::Shape::Text(ts_out));
                            }
                        }

                        let mut child_ui =
                            ui.child_ui(edit_rect, egui::Layout::top_down(egui::Align::LEFT));
                        child_ui.set_clip_rect(edit_clip);
                        if should_focus {
                            // Start the TextEdit cursor at the click-mapped raw offset (or the end
                            // for F2 / insert actions that did not supply one). Raw byte offsets are
                            // converted to char indices and clamped to a UTF-8 boundary.
                            let raw = self.text_edit_caret.unwrap_or(text.len()).min(text.len());
                            let char_idx = raw_byte_to_char_index(text.as_str(), raw);
                            // New edits start with a clean TextEdit undo history; re-seeding after
                            // a same-story reposition/re-focus keeps the existing history and only
                            // moves the cursor.
                            let mut state = if self.text_edit_seed_fresh {
                                self.text_edit_seed_fresh = false;
                                egui::widgets::text_edit::TextEditState::default()
                            } else {
                                egui::widgets::text_edit::TextEditState::load(ui.ctx(), editor_id)
                                    .unwrap_or_default()
                            };
                            // A click that lands on the first character of a wrapped row must show
                            // the caret at the start of that row, not at the end of the previous row.
                            // Story-end / F2 / insert placements keep the default (end) row preference.
                            state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::one(
                                    egui::text::CCursor {
                                        index: char_idx,
                                        prefer_next_row: raw < text.len(),
                                    },
                                )));
                            state.store(ui.ctx(), editor_id);
                            // Focus before showing so the first frame can accept typing (and draw the
                            // caret) instead of waiting for the post-show request_focus.
                            ui.memory_mut(|mem| mem.request_focus(editor_id));
                        }
                        // Multi-column WYSIWYG interaction layer. egui's native TextEdit cursor
                        // mapping picks the first reading-order row at the pointer's y, so clicks and
                        // Up/Down cannot distinguish rows in different columns. The rich layout's
                        // point mapper is column-aware; this layer maps pointer/keyboard gestures
                        // through it and suppresses TextEdit's own pointer/vertical handlers.
                        let mut restore_events: Option<Vec<egui::Event>> = None;
                        let mut multi_col_pointer_handled = false;
                        let mut multi_col_pointer_focus = false;
                        let mut multi_col_overlay_rect: Option<egui::Rect> = None;
                        let mut suppress_text_edit_pointer = false;
                        let mut wysiwyg_prebuilt: Option<(String, std::sync::Arc<egui::Galley>)> =
                            None;
                        // A chain needs the column-aware layer if any linked frame has multiple
                        // columns, even when the current anchor is a single-column frame: keyboard
                        // navigation can cross into a later frame's columns.
                        if wysiwyg_active && (col_count > 1 || wysiwyg_chain_multicolumn) {
                            if let Some(context) = wysiwyg_interaction_context.as_ref() {
                                // The foreground overlay owns pointer hit-testing for the whole
                                // editor (all columns). It is invisible; the rich underlay paints
                                // the text and the TextEdit below paints cursor/selection/IME.
                                // The geometry is rebuilt only on pointer/keyboard interaction frames
                                // and then reused by the TextEdit layouter (see `wysiwyg_prebuilt`).
                                let default_font = egui::TextStyle::Body.resolve(ui.style());
                                let default_row_height =
                                    ui.fonts(|fonts| fonts.row_height(&default_font));
                                // A threaded overlay may only own the active anchor frame's
                                // content: extending it into a neighboring frame would swallow the
                                // click meant to re-anchor there. Standalone frames keep the legacy
                                // four-row hit area for short frames.
                                let overlay_height = if wysiwyg_thread {
                                    usable_h
                                } else {
                                    edit_rect.height().max(4.0 * default_row_height)
                                };
                                let overlay_rect = egui::Rect::from_min_size(
                                    edit_rect.min,
                                    egui::vec2(edit_rect.width(), overlay_height),
                                );
                                let overlay_area_id = ui.make_persistent_id((
                                    "oxide_wysiwyg_multicolumn_overlay_area",
                                    edit_id,
                                ));
                                let overlay_widget_id = ui.make_persistent_id((
                                    "oxide_wysiwyg_multicolumn_overlay",
                                    edit_id,
                                ));
                                let overlay_response = egui::Area::new(overlay_area_id)
                                    // Above the background panel that owns the TextEdit, but below
                                    // menus/tooltips and later middle-order modal windows.
                                    .order(egui::Order::Middle)
                                    .fixed_pos(edit_rect.min)
                                    .movable(false)
                                    .interactable(true)
                                    .show(ui.ctx(), |ui| {
                                        ui.interact(
                                            overlay_rect,
                                            overlay_widget_id,
                                            egui::Sense {
                                                click: true,
                                                drag: true,
                                                focusable: false,
                                            },
                                        )
                                    })
                                    .inner;
                                multi_col_overlay_rect = Some(overlay_rect);
                                if overlay_response.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                                }
                                let pointer_claim = wysiwyg_multicolumn_pointer_claim(
                                    ui,
                                    editor_id,
                                    &overlay_response,
                                    overlay_rect,
                                    should_focus,
                                );
                                let pointer_handling = pointer_claim.pointer_handled;
                                multi_col_pointer_handled = pointer_claim.pointer_handled;
                                multi_col_pointer_focus = pointer_claim.pointer_focus;
                                suppress_text_edit_pointer =
                                    pointer_claim.suppress_text_edit_pointer;
                                let nav_requested = ui.memory(|mem| mem.has_focus(editor_id))
                                    && ui.input(|i| {
                                        i.events.iter().any(|event| {
                                            matches!(
                                                event,
                                                egui::Event::Key {
                                                    key,
                                                    pressed: true,
                                                    ..
                                                } if matches!(
                                                    key,
                                                    egui::Key::ArrowUp
                                                        | egui::Key::ArrowDown
                                                        | egui::Key::Home
                                                        | egui::Key::End
                                                )
                                            )
                                        })
                                    });
                                if pointer_handling || nav_requested {
                                    if let Some(geometry) =
                                        build_wysiwyg_editor_geometry(ui, text.as_str(), context)
                                    {
                                        let mut state =
                                            egui::widgets::text_edit::TextEditState::load(
                                                ui.ctx(),
                                                editor_id,
                                            )
                                            .unwrap_or_default();
                                        if state.cursor.char_range().is_none() {
                                            state.cursor.set_char_range(Some(
                                                egui::text::CCursorRange::one(
                                                    geometry.galley.end().ccursor,
                                                ),
                                            ));
                                        }
                                        let row_geometries = wysiwyg_row_geometries(&geometry);
                                        if pointer_handling {
                                            wysiwyg_multicolumn_apply_pointer(
                                                ui,
                                                &overlay_response,
                                                &mut state,
                                                text.as_str(),
                                                r_screen,
                                                context,
                                                &geometry,
                                            );
                                        }
                                        // Column-aware navigation keys are applied here; their events
                                        // are removed only for this TextEdit's event read and restored
                                        // afterwards for the rest of the frame.
                                        let original_events = ui.input(|i| i.events.clone());
                                        let mut suppressed_events: Vec<usize> = Vec::new();
                                        if ui.memory(|mem| mem.has_focus(editor_id)) {
                                            if let Some(mut range) = state.cursor.char_range() {
                                                for (index, event) in
                                                    original_events.iter().enumerate()
                                                {
                                                    if let egui::Event::Key {
                                                        key,
                                                        pressed: true,
                                                        modifiers,
                                                        ..
                                                    } = event
                                                    {
                                                        if matches!(
                                                            key,
                                                            egui::Key::ArrowUp
                                                                | egui::Key::ArrowDown
                                                                | egui::Key::Home
                                                                | egui::Key::End
                                                        ) {
                                                            if let Some(next) =
                                                                wysiwyg_multicolumn_key_range_rows(
                                                                    &geometry.galley,
                                                                    &row_geometries,
                                                                    context.zoom,
                                                                    range,
                                                                    *key,
                                                                    *modifiers,
                                                                )
                                                            {
                                                                range = next;
                                                                suppressed_events.push(index);
                                                            }
                                                        }
                                                    }
                                                }
                                                if !suppressed_events.is_empty() {
                                                    state.cursor.set_char_range(Some(range));
                                                }
                                            }
                                        }
                                        state.store(ui.ctx(), editor_id);
                                        if !suppressed_events.is_empty() {
                                            let mut remaining = original_events.clone();
                                            for index in suppressed_events.into_iter().rev() {
                                                remaining.remove(index);
                                            }
                                            ui.input_mut(|i| i.events = remaining);
                                            restore_events = Some(original_events);
                                        }
                                        wysiwyg_prebuilt =
                                            Some((text.to_string(), geometry.galley.clone()));
                                    }
                                }
                            }
                        }
                        let mut layouter = move |ui: &egui::Ui, string: &str, _wrap_width: f32| {
                            // Reuse the galley already built for this frame's multi-column
                            // pointer/keyboard interaction when the text has not changed.
                            if let Some((prebuilt_text, prebuilt_galley)) = &wysiwyg_prebuilt {
                                if prebuilt_text == string {
                                    return prebuilt_galley.clone();
                                }
                            }
                            if let Some(wysiwyg) = &wysiwyg_context {
                                if let Some(galley) =
                                    build_wysiwyg_editor_galley(ui, string, wysiwyg)
                                {
                                    return galley;
                                }
                            }
                            let job = build_inline_editor_job(&InlineEditorJobSpec {
                                context: &editor_context,
                                text: string,
                                wrap_max_width: target_wrap_w,
                                halign: egui::Align::LEFT,
                                justify: is_justified,
                                color_override: None,
                                decorations: true,
                                // TextEdit re-lays out after mutating its string while the runs
                                // still describe the pre-edit text. Until the end-of-frame run
                                // adjustment catches up, use the base style rather than placing
                                // run offsets on an edited string they no longer match.
                                use_run_style: inline_editor_use_run_styling(
                                    string,
                                    old_text_snapshot,
                                    &editor_context.runs,
                                ),
                            });
                            if wysiwyg_context.is_some() {
                                // egui just mutated the string out of the WYSIWYG subset. Hide the
                                // legacy glyphs this frame: the rich underlay still paints the
                                // pre-edit text. The next frame's plan either maps the new text or
                                // switches wholesale to the legacy editor.
                                return ui
                                    .fonts(|f| galley_without_text_visuals(f.layout_job(job)));
                            }
                            ui.fonts(|f| f.layout_job(job))
                        };
                        // The WYSIWYG galley already carries alignment in its row/glyph x
                        // positions (relative to the edit rect's top-left), so the TextEdit must
                        // place the galley at the rect origin rather than re-aligning it.
                        let text_edit_halign = if wysiwyg_active {
                            egui::Align::LEFT
                        } else {
                            halign
                        };
                        // Our overlay, not TextEdit, owns pointer gestures while it is active.
                        // Hide the pointer state from the TextEdit during its show so it neither
                        // runs its native (row-order) pointer handler nor treats the press as a
                        // click-elsewhere and surrenders focus. Keyboard events are unaffected, so
                        // a keystroke delivered with the same press is still processed.
                        let edit_output = with_text_edit_pointer_suppressed(
                            ui,
                            suppress_text_edit_pointer,
                            || {
                                egui::TextEdit::multiline(text)
                                    .id(editor_id)
                                    .layouter(&mut layouter)
                                    .horizontal_align(text_edit_halign)
                                    .margin(egui::Vec2::ZERO)
                                    .frame(false)
                                    .desired_width(target_wrap_w)
                                    // Publisher/Word-style editing: Tab advances the caret
                                    // instead of moving keyboard focus out of the text frame.
                                    // Table-cell editing keeps its Tab-to-next-cell behavior
                                    // separately.
                                    .lock_focus(true)
                                    .show(&mut child_ui)
                            },
                        );
                        if let Some(events) = restore_events {
                            ui.input_mut(|i| i.events = events);
                        }
                        if multi_col_pointer_focus {
                            // The overlay owns pointer input. Keep the editor focused and make sure
                            // the multiline focus-lock filter is installed even if TextEdit had to
                            // be (re)focused on this press frame.
                            ui.memory_mut(|mem| {
                                mem.request_focus(editor_id);
                                // Restore the same focus-lock filter TextEdit installs for the
                                // multiline editor (arrows + Tab stay in the editor, Escape does
                                // not), so the next frame's arrow keys cannot move focus before
                                // TextEdit gets a chance to reinstall it.
                                mem.set_focus_lock_filter(
                                    editor_id,
                                    egui::EventFilter {
                                        horizontal_arrows: true,
                                        vertical_arrows: true,
                                        tab: true,
                                        escape: false,
                                    },
                                );
                            });
                        }
                        let cursor_range = edit_output.cursor_range;
                        let resp = edit_output.response;
                        if resp.gained_focus() {
                            // egui 0.27 installs TextEdit's arrow/Tab focus-lock filter only after
                            // the widget had focus on the preceding frame. Schedule that frame now
                            // so the first navigation key cannot move focus out of the editor.
                            ui.ctx().request_repaint();
                        }
                        // Clicks on the actual TextEdit widget belong to the editor. For upright
                        // frames the surrounding frame interior is guarded separately so border-band
                        // clicks can still select the frame; rotated frames edit in an upright card
                        // outside their own geometry, so guard that whole card.
                        inline_editor_screen_rect = Some(if is_rotated_edit {
                            edit_rect.expand(4.0_f32)
                        } else if let Some(overlay_rect) = multi_col_overlay_rect {
                            resp.rect.union(overlay_rect)
                        } else if wysiwyg_thread {
                            resp.rect.intersect(edit_rect)
                        } else {
                            resp.rect
                        });
                        if resp.changed() {
                            // Keep inline runs attached to the same characters while typing; only
                            // the story head carries runs, and runs are always byte offsets into the
                            // raw edited text (not the token-expanded preview).
                            if !runs.is_empty() {
                                crate::model::adjust_text_runs_for_edit(runs, &old_text, text);
                            }
                            text_edit_mutated_this_frame = true;
                            ui.ctx().request_repaint();
                        }
                        // Expose the selected character range to the sidebar/character-style actions
                        // as UTF-8 byte offsets on the NEW text. Cursor indices can arrive in either
                        // order, so char_range_to_byte_range sorts and clamps them.
                        let text_selection = cursor_range.and_then(|range| {
                            let start_char = range.primary.ccursor.index;
                            let end_char = range.secondary.ccursor.index;
                            let (start, end) =
                                char_range_to_byte_range(text.as_str(), start_char, end_char);
                            if start < end {
                                Some(TextEditSelection {
                                    element_id: edit_id,
                                    start,
                                    end,
                                })
                            } else {
                                None
                            }
                        });
                        // Primary cursor byte offset drives which linked frame hosts the editor
                        // next frame (including auto-advancing into the next frame as text spills).
                        pending_text_caret = cursor_range.map(|range| {
                            let idx = range.primary.ccursor.index;
                            char_range_to_byte_range(text.as_str(), idx, idx).0
                        });
                        // Clicking an Inspector button collapses the TextEdit cursor before the
                        // button's click is delivered; keep the last non-empty selection when the
                        // pointer is outside the editor so character-style Apply/Capture still see
                        // it. Clicking/typing inside the editor clears a stale range as usual.
                        let pointer_in_editor = ui
                            .input(|i| i.pointer.interact_pos())
                            .map(|p| edit_rect.contains(p))
                            .unwrap_or(false);
                        if text_selection.is_some() || pointer_in_editor {
                            pending_text_selection = Some(text_selection);
                        }
                        if should_focus {
                            resp.request_focus();
                            did_focus = true;
                        }
                        if child_ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            finish_editing = true;
                        }
                        // A press outside the active editor/story is an intentional focus
                        // change. Finish even when the editor never managed to gain focus, which
                        // the historical lost_focus check cannot detect.
                        if outside_pointer_press {
                            finish_editing = true;
                        }
                        // Losing focus (clicking the Inspector, a panel, the ruler, etc.) must end inline
                        // editing; otherwise a stale editing_text_id silently disables global shortcuts
                        // (Ctrl+Z, Delete, Ctrl+C/V, ...) until the user clicks the canvas again.
                        if resp.lost_focus()
                            && !should_focus
                            && !keep_editing_on_pointer
                            && !multi_col_pointer_handled
                        {
                            finish_editing = true;
                        }
                    } else {
                        finish_editing = true;
                    }
                } else {
                    finish_editing = true;
                }
            }
            if text_edit_mutated_this_frame {
                self.text_edit_preferred_frame = None;
                self.commit_text_edit_undo_pending();
            }
            if did_focus {
                self.just_started_text_edit = false;
            }
            if finish_editing {
                clear_pending_inline_text_editor_focus(ui.ctx(), edit_id);
                self.editing_text_id = None;
                self.just_started_text_edit = false;
                // Keep `text_edit_selection` so an Inspector character-style action clicked in
                // this frame can still use it; selection changes/new edits clear it.
                self.text_edit_frame_id = None;
                self.text_edit_caret = None;
                self.text_edit_undo_pending = None;
                self.text_edit_preferred_frame = None;
                self.text_edit_seed_fresh = false;
                self.eyedropper_page_buffer = None;
                self.preflight_dirty = true;
            } else {
                if let Some(caret) = pending_text_caret {
                    // Once the caret leaves the click-seeded position (typing, arrows, a click in
                    // the editor), normal caret-frame following takes over.
                    if Some(caret) != self.text_edit_caret {
                        self.text_edit_preferred_frame = None;
                    }
                    self.text_edit_caret = Some(caret);
                }
                if let Some(selection) = pending_text_selection {
                    self.text_edit_selection = selection;
                }
            }
        }

        // In-Place Inline Table Cell Editing
        if let Some((table_id, cell_r, cell_c)) = self.editing_table_cell {
            let mut finish_table_edit = false;
            let mut table_cell_text_changed = false;
            {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&table_id) {
                    let r_screen = self.viewport.doc_rect_to_screen(elem.rect());
                    let table_rad = elem.rotation_deg.to_radians();
                    let table_rotated = elem.rotation_deg.abs() > 0.001_f32;
                    if let ElementPayload::Table {
                        rows,
                        cols,
                        cells,
                        col_widths,
                        row_heights,
                        merged_cells,
                        ..
                    } = &mut elem.payload
                    {
                        if cell_r < *rows && cell_c < *cols {
                            let span = crate::table_ops::cell_span_at(
                                *rows,
                                *cols,
                                merged_cells,
                                cell_r,
                                cell_c,
                            );
                            let (base_r, base_c) =
                                span.map(|s| (s.row, s.col)).unwrap_or((cell_r, cell_c));
                            let span_rows = span.map(|s| s.row_span).unwrap_or(1).max(1);
                            let span_cols = span.map(|s| s.col_span).unwrap_or(1).max(1);
                            let eff_cols = *cols;
                            let eff_rows = *rows;
                            let eff_col_w: Vec<f32> = if col_widths.len() == eff_cols {
                                col_widths.clone()
                            } else {
                                vec![elem.width / (eff_cols as f32).max(1.0); eff_cols]
                            };
                            let eff_row_h: Vec<f32> = if row_heights.len() == eff_rows {
                                row_heights.clone()
                            } else {
                                vec![elem.height / (eff_rows as f32).max(1.0); eff_rows]
                            };

                            let total_w_unscaled: f32 = eff_col_w.iter().sum();
                            let total_h_unscaled: f32 = eff_row_h.iter().sum();
                            let scale_w = if total_w_unscaled > 0.0 {
                                elem.width / total_w_unscaled
                            } else {
                                1.0
                            };
                            let scale_h = if total_h_unscaled > 0.0 {
                                elem.height / total_h_unscaled
                            } else {
                                1.0
                            };

                            let x_off: f32 = eff_col_w.iter().take(base_c).sum::<f32>() * scale_w;
                            let y_off: f32 = eff_row_h.iter().take(base_r).sum::<f32>() * scale_h;
                            let c_w = eff_col_w.iter().skip(base_c).take(span_cols).sum::<f32>()
                                * scale_w
                                * self.viewport.zoom;
                            let c_h = eff_row_h.iter().skip(base_r).take(span_rows).sum::<f32>()
                                * scale_h
                                * self.viewport.zoom;
                            let cell_screen_rect = egui::Rect::from_min_size(
                                r_screen.min
                                    + egui::vec2(
                                        x_off * self.viewport.zoom,
                                        y_off * self.viewport.zoom,
                                    ),
                                egui::vec2(c_w, c_h),
                            );

                            if base_r < cells.len() && base_c < cells[base_r].len() {
                                // Rotated tables: egui cannot rotate a TextEdit, so edit upright in a card
                                // centred on the rotated cell (unrotated cell size), with a visible hint.
                                // Hit-testing / cell mapping already goes through the inverse rotation.
                                let edit_rect = if table_rotated {
                                    let local_center =
                                        cell_screen_rect.center() - r_screen.center();
                                    let world_center = r_screen.center()
                                        + egui::vec2(
                                            local_center.x * table_rad.cos()
                                                - local_center.y * table_rad.sin(),
                                            local_center.x * table_rad.sin()
                                                + local_center.y * table_rad.cos(),
                                        );
                                    egui::Rect::from_center_size(
                                        world_center,
                                        egui::vec2(c_w.max(40.0_f32), c_h.max(20.0_f32)),
                                    )
                                } else {
                                    cell_screen_rect
                                };
                                if table_rotated {
                                    let card = edit_rect.expand(2.0_f32);
                                    paint_canvas_callout(
                                        ui.painter(),
                                        &pal,
                                        self.dark_mode,
                                        card,
                                        RADIUS_SM,
                                        pal.handle_border,
                                    );
                                    ui.painter().text(
                                        egui::pos2(card.center().x, card.top() - 3.0_f32),
                                        egui::Align2::CENTER_BOTTOM,
                                        format!(
                                            "{}  Editing rotated table cell (upright)",
                                            icons::TABLE
                                        ),
                                        egui::FontId::proportional(TYPE_CAPTION),
                                        pal.handle_border,
                                    );
                                }
                                let mut cell_text = cells[base_r][base_c].clone();
                                let should_focus = self.just_started_table_edit;
                                // Note: no extra clip rect here â€” child_ui inherits the canvas clip, and
                                // clipping to the cell would cut off the singleline editor in short rows.
                                let mut child_ui = ui
                                    .child_ui(edit_rect, egui::Layout::top_down(egui::Align::LEFT));
                                let resp = child_ui.add(
                                    egui::TextEdit::singleline(&mut cell_text)
                                        .font(egui::FontId::proportional(
                                            11.0_f32 * self.viewport.zoom,
                                        ))
                                        .frame(true)
                                        .desired_width(edit_rect.width()),
                                );
                                if should_focus {
                                    resp.request_focus();
                                    self.just_started_table_edit = false;
                                }
                                if resp.changed() {
                                    cells[base_r][base_c] = cell_text;
                                    table_cell_text_changed = true;
                                }
                                // End cell editing when focus is lost (clicked a panel/tab) so global
                                // shortcuts aren't silently disabled by a stale editing_table_cell.
                                if resp.lost_focus() && !should_focus {
                                    finish_table_edit = true;
                                }
                                if child_ui.input(|i| {
                                    i.key_pressed(egui::Key::Escape)
                                        || i.key_pressed(egui::Key::Enter)
                                }) {
                                    finish_table_edit = true;
                                }
                                if child_ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                                    // Tab explicitly moves to the next cell; ignore the focus loss it causes.
                                    finish_table_edit = false;
                                    if cell_c + 1 < *cols {
                                        self.editing_table_cell =
                                            Some((table_id, cell_r, cell_c + 1));
                                        self.just_started_table_edit = true;
                                    } else if cell_r + 1 < *rows {
                                        self.editing_table_cell = Some((table_id, cell_r + 1, 0));
                                        self.just_started_table_edit = true;
                                    } else {
                                        finish_table_edit = true;
                                    }
                                }
                            } else {
                                finish_table_edit = true;
                            }
                        } else {
                            finish_table_edit = true;
                        }
                    } else {
                        finish_table_edit = true;
                    }
                } else {
                    finish_table_edit = true;
                }
            }
            // Cell text commits on every change in the existing inline editor; refresh auto-mode
            // row heights/frame height in the same edit (and the same pre-edit undo snapshot).
            if table_cell_text_changed {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&table_id) {
                    crate::table_ops::refresh_auto_fit_row_heights(elem);
                }
            }
            if finish_table_edit {
                self.editing_table_cell = None;
                self.just_started_table_edit = false;
            }
        }

        // Shape / Frame Creation Dragging
        let is_creating = matches!(
            self.active_tool,
            ToolKind::Rectangle
                | ToolKind::RoundedRect
                | ToolKind::Ellipse
                | ToolKind::Triangle
                | ToolKind::Diamond
                | ToolKind::Star
                | ToolKind::Hexagon
                | ToolKind::Octagon
                | ToolKind::Callout
                | ToolKind::Heart
                | ToolKind::Cloud
                | ToolKind::Line
                | ToolKind::Arrow
                | ToolKind::DimensionLine
                | ToolKind::TextFrame
                | ToolKind::Table
                | ToolKind::PictureFrame
        );

        // Set when a creation drag commits an element this frame. The pointer-release frame must
        // not also be interpreted as a transform-handle drag on the brand-new element (the release
        // point is exactly where its end handle now lives).
        let mut created_element_this_frame = false;
        if is_creating && !in_ruler_zone && !facing_press_started {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            let mut spawn_bounds: Option<CreationGeometry> = None;
            let is_line_tool = matches!(
                self.active_tool,
                ToolKind::Line | ToolKind::Arrow | ToolKind::DimensionLine
            );

            if response.drag_started() {
                if let Some(pos) = response.hover_pos() {
                    self.active_draw = Some(ActiveDrawState {
                        start_doc_pos: self.viewport.screen_to_doc(pos),
                    });
                }
            }
            if let Some(draw) = &self.active_draw {
                let cur_doc = self.mouse_doc_pos;
                let draw_rect = egui::Rect::from_two_pos(draw.start_doc_pos, cur_doc);
                let draw_screen = self.viewport.doc_rect_to_screen(draw_rect);
                painter.rect_stroke(draw_screen, 0.0_f32, egui::Stroke::new(1.5_f32, pal.accent));
            }
            if response.drag_stopped() {
                if let Some(draw) = self.active_draw.take() {
                    let cur_doc = self.mouse_doc_pos;
                    // Click-vs-drag is decided by pointer travel, not by the two axis spans: a
                    // 400x8 rectangle strip is a real drag, while a tiny wobble is a click.
                    let drag_dist = (cur_doc - draw.start_doc_pos).length();
                    if drag_dist < 3.0_f32 {
                        // Click or tiny drag: standard 100x100 pt shape centered at click
                        let w = if is_line_tool { 150.0_f32 } else { 100.0_f32 };
                        let h = if is_line_tool { 2.0_f32 } else { 100.0_f32 };
                        spawn_bounds = Some(CreationGeometry {
                            x: draw.start_doc_pos.x - w * 0.5_f32,
                            y: draw.start_doc_pos.y - h * 0.5_f32,
                            width: w,
                            height: h,
                            rotation_deg: 0.0_f32,
                        });
                    } else {
                        // Lines/arrows are stored as a thin rotated rect so arrowheads always point
                        // at the release point; other tools keep the dragged AABB (thin strips stay thin).
                        spawn_bounds = Some(drag_creation_geometry(
                            self.active_tool,
                            draw.start_doc_pos,
                            cur_doc,
                        ));
                    }
                }
            } else if response.clicked() && self.active_draw.is_none() {
                let click_doc = self.mouse_doc_pos;
                let w = if is_line_tool { 150.0_f32 } else { 100.0_f32 };
                let h = if is_line_tool { 2.0_f32 } else { 100.0_f32 };
                spawn_bounds = Some(CreationGeometry {
                    x: click_doc.x - w * 0.5_f32,
                    y: click_doc.y - h * 0.5_f32,
                    width: w,
                    height: h,
                    rotation_deg: 0.0_f32,
                });
            }

            if let Some(geo) = spawn_bounds {
                let (min_x, min_y, w, h) = (geo.x, geo.y, geo.width, geo.height);
                let spawn_rotation = geo.rotation_deg;
                self.snapshot_for_undo();

                let new_id = self.doc.next_element_id;
                self.doc.next_element_id += 1;

                let payload = match self.active_tool {
                    ToolKind::TextFrame => ElementPayload::TextFrame {
                        text: String::new(),
                        style: TextStyle::default(),
                        columns: 1,
                        column_gutter_pt: 12.0_f32,
                        padding_pt: [2.0_f32; 4],
                        vertical_align: VerticalAlign::Top,
                        is_overset: false,
                        paragraph_style_id: None,
                        runs: Vec::new(),
                        hyphenate: false,
                        flow_prev: None,
                        flow_next: None,
                        artistic: false,
                        auto_size: crate::model::TextAutoSize::Fixed,
                        first_line_indent_pt: 0.0,
                    },
                    ToolKind::Table => ElementPayload::Table {
                        rows: 3,
                        cols: 3,
                        cells: vec![
                            vec![String::new(), String::new(), String::new()],
                            vec![String::new(), String::new(), String::new()],
                            vec![String::new(), String::new(), String::new()],
                        ],
                        col_widths: vec![w / 3.0, w / 3.0, w / 3.0],
                        row_heights: vec![h / 3.0, h / 3.0, h / 3.0],
                        auto_row_heights: false,
                        header_rows: 0,
                        cell_padding_pt: 4.0_f32,
                        border_color: [180, 200, 225, 255],
                        border_width: 1.0_f32,
                        header_fill: Some([225, 235, 250, 255]),
                        alt_row_fill: Some([248, 250, 254, 255]),
                        merged_cells: Vec::new(),
                        cell_formats: Vec::new(),
                    },
                    ToolKind::Rectangle => ElementPayload::Shape {
                        kind: ShapeKind::Rectangle {
                            corner_radius: 0.0_f32,
                        },
                        fill: FillStyle::Solid([240, 245, 255, 255]),
                        stroke: StrokeStyle::default(),
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::RoundedRect => ElementPayload::Shape {
                        kind: ShapeKind::RoundedRect {
                            corner_radius: 16.0_f32,
                        },
                        fill: FillStyle::Solid([240, 245, 255, 255]),
                        stroke: StrokeStyle::default(),
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Ellipse => ElementPayload::Shape {
                        kind: ShapeKind::Ellipse,
                        fill: FillStyle::Solid([255, 245, 240, 255]),
                        stroke: StrokeStyle {
                            color: [220, 90, 40, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Triangle => ElementPayload::Shape {
                        kind: ShapeKind::Triangle,
                        fill: FillStyle::Solid([245, 255, 240, 255]),
                        stroke: StrokeStyle {
                            color: [40, 160, 60, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Diamond => ElementPayload::Shape {
                        kind: ShapeKind::Diamond,
                        fill: FillStyle::Solid([255, 250, 235, 255]),
                        stroke: StrokeStyle {
                            color: [220, 140, 20, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Star => ElementPayload::Shape {
                        kind: ShapeKind::Star5,
                        fill: FillStyle::Solid([255, 250, 200, 255]),
                        stroke: StrokeStyle {
                            color: [200, 130, 0, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Hexagon => ElementPayload::Shape {
                        kind: ShapeKind::Hexagon,
                        fill: FillStyle::Solid([240, 240, 255, 255]),
                        stroke: StrokeStyle {
                            color: [100, 70, 200, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Callout => ElementPayload::Shape {
                        kind: ShapeKind::Callout,
                        fill: FillStyle::Solid([255, 255, 240, 255]),
                        stroke: StrokeStyle {
                            color: [50, 80, 140, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Heart => ElementPayload::Shape {
                        kind: ShapeKind::Heart,
                        fill: FillStyle::Solid([255, 230, 235, 255]),
                        stroke: StrokeStyle {
                            color: [220, 30, 60, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Cloud => ElementPayload::Shape {
                        kind: ShapeKind::Cloud,
                        fill: FillStyle::Solid([240, 248, 255, 255]),
                        stroke: StrokeStyle {
                            color: [70, 130, 200, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Octagon => ElementPayload::Shape {
                        kind: ShapeKind::Octagon,
                        fill: FillStyle::Solid([255, 235, 235, 255]),
                        stroke: StrokeStyle {
                            color: [200, 30, 30, 255],
                            ..Default::default()
                        },
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Line => ElementPayload::Shape {
                        kind: ShapeKind::Line,
                        fill: FillStyle::None,
                        stroke: StrokeStyle::default(),
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::Arrow => ElementPayload::Shape {
                        kind: ShapeKind::Arrow,
                        fill: FillStyle::None,
                        stroke: StrokeStyle::default(),
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::DimensionLine => ElementPayload::Shape {
                        kind: ShapeKind::DimensionLine,
                        fill: FillStyle::None,
                        stroke: StrokeStyle::default(),
                        shadow: ShadowEffect::default(),
                    },
                    ToolKind::PictureFrame => ElementPayload::PictureFrame {
                        asset_name: "image_frame.png".to_string(),
                        image_path: None,
                        effective_dpi: 300,
                        caption: "Image Caption".into(),
                        alt_text: String::new(),
                        decorative: false,
                        fill: FillStyle::Solid([245, 246, 250, 255]),
                        stroke: StrokeStyle {
                            color: [175, 182, 195, 255],
                            width: 1.0_f32,
                            dashed: false,
                            dotted: false,
                            dash_pattern: DashPattern::Solid,
                        },
                        corner_radius: 0.0_f32,
                        shadow: ShadowEffect::default(),
                        crop: ImageCrop::default(),
                        color_mode: ImageColorMode::Original,
                        flip_h: false,
                        flip_v: false,
                        lock_aspect_ratio: true,
                    },
                    _ => ElementPayload::Shape {
                        kind: ShapeKind::Rectangle {
                            corner_radius: 0.0_f32,
                        },
                        fill: FillStyle::None,
                        stroke: StrokeStyle::default(),
                        shadow: ShadowEffect::default(),
                    },
                };

                let is_text_frame = matches!(payload, ElementPayload::TextFrame { .. });
                let elem = LayoutElement {
                    id: new_id,
                    name: format!("{:?} #{}", self.active_tool, new_id),
                    x: min_x,
                    y: min_y,
                    width: w,
                    height: h,
                    rotation_deg: spawn_rotation,
                    opacity: 1.0_f32,
                    locked: false,
                    visible: true,
                    layer_id: self.doc.active_layer_id,
                    text_wrap: Default::default(),
                    payload,
                };

                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                page.elements.insert(new_id, elem);
                self.select_single(Some(new_id));
                self.active_tool = ToolKind::Pointer;
                created_element_this_frame = true;
                self.preflight_issues = PreflightEngine::audit(&self.doc);
                if is_text_frame {
                    // Publisher-style: a freshly drawn text frame is immediately editable, so
                    // typing after the create click lands in the new frame without a second click.
                    // The creation snapshot above undoes the whole frame; the pending base taken
                    // here is pushed on the first typed character so Undo first reverts the text
                    // to the empty frame and a second Undo removes the frame.
                    self.clear_inline_editors();
                    self.select_single(Some(new_id));
                    self.text_edit_undo_pending = Some(self.doc.clone());
                    self.text_edit_preferred_frame = Some(new_id);
                    self.text_edit_seed_fresh = true;
                    self.editing_text_id = Some(new_id);
                    self.just_started_text_edit = true;
                    self.text_edit_selection = None;
                    self.text_edit_frame_id = None;
                    self.text_edit_caret = Some(0);
                    self.notify("Created Text Frame — type to edit (Esc to finish)");
                    mark_pending_inline_text_editor_focus(ui.ctx(), new_id);
                    ui.ctx().request_repaint();
                } else {
                    self.notify("Created Element on Canvas");
                }
            }
        }

        // Facing Pages: a primary click whose press started on the read-only facing preview only
        // activates that page. It is consumed here, before any active-page tool sees the click;
        // the pan compensation keeps the clicked page under the pointer and the old active page
        // becomes the facing page in its previous screen position.
        if response.clicked() && facing_press_started {
            if let Some(neighbor) = facing_layout.and_then(|layout| layout.neighbor) {
                if self.activate_facing_neighbor(neighbor) {
                    ui.ctx().request_repaint();
                }
            }
        }

        // Selection, Handle Hit-Testing & Interactive Transformations. Skip the creation frame:
        // the drag that just drew the shape must not also start/stop a resize handle on it.
        if self.active_tool == ToolKind::Pointer && !is_space_drag && !created_element_this_frame {
            // Hover cursor icon logic: handles/stalk first, then guides only over empty canvas.
            let mut hovered_guide_idx = None;
            let mut hover_handle_cursor: Option<egui::CursorIcon> = None;
            let mut hover_text_interior = false;
            let mut hover_text_border_frame: Option<ElementId> = None;
            let mut alt_cycle_hover: Option<ElementId> = None;
            // Hover feedback (I-beam, border outline, handle cursor) belongs to the editable active
            // page only; skip it while the pointer is over the read-only facing preview.
            if let Some(hover_pos) = response.hover_pos().filter(|_| !facing_hover) {
                let doc_pos = self.viewport.screen_to_doc(hover_pos);
                // Handles/crop brackets of the selected editable element (crop mode uses the same points).
                if let Some(h) = self.selected_handle_at(hover_pos, !self.is_crop_mode) {
                    hover_handle_cursor = Some(handle_cursor_icon(h));
                }
                // Text-frame hover feedback: I-beam over the text area (single click edits there),
                // move cursor over the border band (single click/drag selects, moves or resizes).
                // Shift/Ctrl-click keeps its selection meaning, so don't promise text editing then.
                let hover_mods = ui.input(|i| i.modifiers);
                let in_editor_rect = inline_editor_screen_rect
                    .map(|r| r.contains(hover_pos))
                    .unwrap_or(false);
                if hover_mods.alt && !in_editor_rect {
                    alt_cycle_hover = self
                        .alt_cycle_target(doc_pos)
                        .map(|(candidate, _, _)| candidate);
                }
                if hover_handle_cursor.is_none()
                    && !self.is_crop_mode
                    && !in_editor_rect
                    && !hover_mods.shift
                    && !hover_mods.ctrl
                    && !hover_mods.command
                    && !hover_mods.alt
                {
                    if let Some((id, interior)) = self.editable_text_frame_zone_at(doc_pos) {
                        if interior {
                            hover_text_interior = true;
                        } else {
                            hover_text_border_frame = Some(id);
                        }
                    } else if let Some(id) = self.text_frame_border_at(doc_pos) {
                        hover_text_border_frame = Some(id);
                    }
                }
                // Guides only get hover feedback when no element is under the cursor at all (and no
                // handle is being hovered), so guides never preempt objects/handles/crop brackets.
                if hover_handle_cursor.is_none()
                    && !self.any_visible_element_at(doc_pos)
                    && self.doc.guides.show_user_guides
                {
                    for (g_idx, ug) in self.doc.user_guides.iter().enumerate() {
                        match ug.orientation {
                            GuideOrientation::Horizontal => {
                                let s_y = self
                                    .viewport
                                    .doc_to_screen(egui::pos2(0.0, ug.position_pt))
                                    .y;
                                if (hover_pos.y - s_y).abs() < 5.0 {
                                    hovered_guide_idx = Some((g_idx, ug.orientation));
                                    break;
                                }
                            }
                            GuideOrientation::Vertical => {
                                let s_x = self
                                    .viewport
                                    .doc_to_screen(egui::pos2(ug.position_pt, 0.0))
                                    .x;
                                if (hover_pos.x - s_x).abs() < 5.0 {
                                    hovered_guide_idx = Some((g_idx, ug.orientation));
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if let Some(cursor) = hover_handle_cursor {
                ui.ctx().set_cursor_icon(cursor);
            } else if let Some((_, orient)) = hovered_guide_idx {
                ui.ctx().set_cursor_icon(match orient {
                    GuideOrientation::Horizontal => egui::CursorIcon::ResizeRow,
                    GuideOrientation::Vertical => egui::CursorIcon::ResizeColumn,
                });
            } else if hover_text_interior {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            } else if hover_text_border_frame.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
            }
            // Make the border selection band visible while the pointer is on it, so it is clear
            // that a click here will select the frame rather than place the text caret.
            if let Some(frame_id) = hover_text_border_frame {
                if let Some(elem) = self.current_canvas_page().elements.get(&frame_id) {
                    let r = self
                        .viewport
                        .doc_rect_to_screen(elem.rotated_aabb())
                        .expand(1.0_f32);
                    ui.painter()
                        .rect_stroke(r, RADIUS_SM, egui::Stroke::new(1.2_f32, pal.accent));
                }
            }
            // While Alt is held, outline the object an Alt+click would select next, so cycling
            // through stacked objects is predictable before committing the click.
            if let Some(id) = alt_cycle_hover {
                if let Some(elem) = self.current_canvas_page().elements.get(&id) {
                    let r = self
                        .viewport
                        .doc_rect_to_screen(elem.rotated_aabb())
                        .expand(3.0_f32);
                    ui.painter()
                        .rect_stroke(r, RADIUS_SM, egui::Stroke::new(1.6_f32, pal.accent));
                }
            }

            // Drag started: crop brackets, transform handles and elements take priority over guides;
            // presses on a locked selected element are swallowed, everything else starts a marquee.
            if response.drag_started_by(egui::PointerButton::Primary)
                && !is_middle_drag
                && !in_ruler_zone
                && !facing_press_started
            {
                let press_pos = ui
                    .input(|i| i.pointer.press_origin())
                    .or_else(|| response.hover_pos());
                if let Some(pos) = press_pos {
                    let mouse_doc = self.viewport.screen_to_doc(pos);
                    let mut handled_press = false;

                    // 1. Crop brackets (only editable PictureFrames; reconcile_canvas_state guarantees this).
                    if !handled_press && self.is_crop_mode {
                        if let Some(h_kind) = self.selected_handle_at(pos, false) {
                            let info: Option<(ElementId, egui::Rect, f32, egui::Rect)> = {
                                let page = if self.doc.editing_master_page {
                                    &self.doc.master_page
                                } else {
                                    &self.doc.pages[self.doc.active_page_idx]
                                };
                                self.selected_id.and_then(|id| {
                                    page.elements.get(&id).and_then(|elem| {
                                        if let ElementPayload::PictureFrame {
                                            crop,
                                            flip_h,
                                            flip_v,
                                            ..
                                        } = &elem.payload
                                        {
                                            let rect = elem.rect();
                                            Some((
                                                id,
                                                rect,
                                                elem.rotation_deg,
                                                picture_full_rect(rect, crop, *flip_h, *flip_v),
                                            ))
                                        } else {
                                            None
                                        }
                                    })
                                })
                            };
                            if let Some((id, rect, rot, full_r)) = info {
                                self.snapshot_for_undo();
                                self.active_crop_handle = Some(h_kind);
                                self.crop_initial_full_rect = Some(full_r);
                                self.active_drag = Some(ActiveDragState {
                                    initial_mouse_doc: mouse_doc,
                                    initial_elem_rect: rect,
                                    initial_rotation: rot,
                                    handle: Some(h_kind),
                                    // Sentinel: keeps the crop target ID for the whole drag even if the
                                    // selection changes mid-drag (transform handle drags leave this empty).
                                    multi_origins: vec![(id, 0.0_f32, 0.0_f32)],
                                    multi_resize: Vec::new(),
                                    multi_resize_all_locked: false,
                                });
                                self.selected_id = Some(id);
                                self.selected_user_guide = None;
                                self.clear_inline_editors();
                                handled_press = true;
                            }
                        }
                    }

                    // 2. Transform handles / rotation stalk of the selected editable element.
                    if !handled_press && !self.is_crop_mode {
                        if let Some(h_kind) = self.selected_handle_at(pos, true) {
                            let mut started = false;
                            if self.selected_ids.len() > 1 {
                                // Multi-selection: snapshot every editable selected element and
                                // resize the whole group about the combined box's opposite side.
                                let (origins, all_locked) = {
                                    let page = if self.doc.editing_master_page {
                                        &self.doc.master_page
                                    } else {
                                        &self.doc.pages[self.doc.active_page_idx]
                                    };
                                    let mut origins: Vec<(ElementId, egui::Rect, f32)> = Vec::new();
                                    let mut all_locked = true;
                                    for id in &self.selected_ids {
                                        let Some(elem) = page.elements.get(id) else {
                                            continue;
                                        };
                                        if !self.elem_editable(elem) {
                                            continue;
                                        }
                                        all_locked &=
                                            element_aspect_locked(elem, self.element_aspect_locked);
                                        origins.push((*id, elem.rect(), elem.rotation_deg));
                                    }
                                    (origins, all_locked)
                                };
                                if origins.len() >= 2 {
                                    if let Some(bounds) = self.selection_bounds_doc(true) {
                                        self.snapshot_for_undo();
                                        self.active_drag = Some(ActiveDragState {
                                            initial_mouse_doc: mouse_doc,
                                            initial_elem_rect: bounds,
                                            initial_rotation: 0.0_f32,
                                            handle: Some(h_kind),
                                            multi_origins: Vec::new(),
                                            multi_resize: origins,
                                            multi_resize_all_locked: all_locked,
                                        });
                                        self.selected_user_guide = None;
                                        self.clear_inline_editors();
                                        handled_press = true;
                                        started = true;
                                    }
                                }
                            }
                            if !started {
                                let info: Option<(egui::Rect, f32)> = {
                                    let page = if self.doc.editing_master_page {
                                        &self.doc.master_page
                                    } else {
                                        &self.doc.pages[self.doc.active_page_idx]
                                    };
                                    self.selected_id
                                        .and_then(|id| page.elements.get(&id))
                                        .filter(|e| self.elem_editable(e))
                                        .map(|e| (e.rect(), e.rotation_deg))
                                };
                                if let Some((e_rect, e_rot)) = info {
                                    self.snapshot_for_undo();
                                    self.active_drag = Some(ActiveDragState {
                                        initial_mouse_doc: mouse_doc,
                                        initial_elem_rect: e_rect,
                                        initial_rotation: e_rot,
                                        handle: Some(h_kind),
                                        multi_origins: Vec::new(),
                                        multi_resize: Vec::new(),
                                        multi_resize_all_locked: false,
                                    });
                                    self.selected_user_guide = None;
                                    self.clear_inline_editors();
                                    handled_press = true;
                                }
                            }
                        }
                    }

                    // 2b. Shift+drag inside the selected table selects a cell range.
                    if !handled_press && !self.is_crop_mode && ui.input(|i| i.modifiers.shift) {
                        if let Some(table_id) = self.selected_id {
                            let table_hit = {
                                let page = if self.doc.editing_master_page {
                                    &self.doc.master_page
                                } else {
                                    &self.doc.pages[self.doc.active_page_idx]
                                };
                                page.elements.get(&table_id).and_then(|elem| {
                                    table_cell_hit_merged(elem, mouse_doc)
                                        .map(|(r, c)| (table_id, r, c))
                                })
                            };
                            if let Some((tid, r, c)) = table_hit {
                                self.table_cell_selection = Some(TableCellSelection {
                                    table_id: tid,
                                    anchor_row: r,
                                    anchor_col: c,
                                    focus_row: r,
                                    focus_col: c,
                                });
                                self.table_selection_dragging = true;
                                self.selected_user_guide = None;
                                self.clear_inline_editors();
                                self.active_drag = None;
                                handled_press = true;
                            }
                        }
                    }

                    // 3. Element hit test (objects win over guides). The 4 px outside text-frame
                    // border band is also a move target, matching its hover cursor/outline; without
                    // this a press just outside a frame would clear the selection and start a marquee.
                    if !handled_press {
                        let hit = self.editable_element_at(mouse_doc).or_else(|| {
                            let id = self.text_frame_border_at(mouse_doc)?;
                            let page = if self.doc.editing_master_page {
                                &self.doc.master_page
                            } else {
                                &self.doc.pages[self.doc.active_page_idx]
                            };
                            page.elements
                                .get(&id)
                                .map(|elem| (id, elem.rect(), elem.rotation_deg))
                        });
                        if let Some((id, e_rect, e_rot)) = hit {
                            // Alt+click is a select-behind/cycle gesture: don't start a drag or
                            // change selection on press; the release click handler picks the next
                            // overlapping candidate.
                            if ui.input(|i| i.modifiers.alt) {
                                self.clear_inline_editors();
                                self.active_drag = None;
                                self.active_crop_handle = None;
                                self.crop_initial_full_rect = None;
                                self.selected_user_guide = None;
                                handled_press = true;
                            }
                            if !handled_press {
                                if self.selected_id != Some(id) {
                                    if self.is_crop_mode {
                                        self.exit_crop_mode();
                                        self.notify("Crop applied");
                                    }
                                    self.active_drag = None;
                                }
                                self.clear_inline_editors();
                                self.selected_user_guide = None;
                                let press_mods = ui.input(|i| i.modifiers);
                                let deep_select_member = self.doc.element_groups.contains_key(&id)
                                    && (press_mods.ctrl
                                        || press_mods.command
                                        || (self.studio_settings.auto_select_inside_groups
                                            && !press_mods.shift));
                                if !self.selected_ids.contains(&id) {
                                    if deep_select_member {
                                        self.select_leaf_single(Some(id));
                                    } else {
                                        self.select_single(Some(id));
                                    }
                                } else {
                                    self.selected_id = Some(id);
                                }
                                // Group drags move every editable group member together (locked/
                                // layer-locked/hidden members are never added by the canvas), even
                                // when a member is leaf-selected for property editing.
                                self.expand_selected_group_for_canvas();
                                let multi_origins: Vec<(ElementId, f32, f32)> = {
                                    let page = if self.doc.editing_master_page {
                                        &self.doc.master_page
                                    } else {
                                        &self.doc.pages[self.doc.active_page_idx]
                                    };
                                    self.selected_ids
                                        .iter()
                                        .filter_map(|&mid| {
                                            page.elements
                                                .get(&mid)
                                                .filter(|e| {
                                                    e.visible
                                                        && !e.locked
                                                        && self.layer_visible_by_id(e.layer_id)
                                                        && !self.layer_locked_by_id(e.layer_id)
                                                })
                                                .map(|e| (mid, e.x, e.y))
                                        })
                                        .collect()
                                };
                                self.snapshot_for_undo();
                                self.active_drag = Some(ActiveDragState {
                                    initial_mouse_doc: mouse_doc,
                                    initial_elem_rect: e_rect,
                                    initial_rotation: e_rot,
                                    handle: None,
                                    multi_origins,
                                    multi_resize: Vec::new(),
                                    multi_resize_all_locked: false,
                                });
                                handled_press = true;
                            }
                        }
                    }

                    // 4. Locked selected element: swallow the press instead of falling through to a
                    // marquee that would clear the selection. Handles/stalk are not drawn in this state.
                    if !handled_press && self.press_on_locked_selected(pos, mouse_doc) {
                        self.selected_user_guide = None;
                        handled_press = true;
                    }

                    // 5. User guidelines: only when the press is not on any object (empty canvas).
                    if !handled_press
                        && self.doc.guides.show_user_guides
                        && !self.any_visible_element_at(mouse_doc)
                    {
                        for (g_idx, ug) in self.doc.user_guides.iter().enumerate() {
                            let is_hit = match ug.orientation {
                                GuideOrientation::Horizontal => {
                                    let s_y = self
                                        .viewport
                                        .doc_to_screen(egui::pos2(0.0, ug.position_pt))
                                        .y;
                                    (pos.y - s_y).abs() < 8.0_f32
                                }
                                GuideOrientation::Vertical => {
                                    let s_x = self
                                        .viewport
                                        .doc_to_screen(egui::pos2(ug.position_pt, 0.0))
                                        .x;
                                    (pos.x - s_x).abs() < 8.0_f32
                                }
                            };
                            if is_hit {
                                self.snapshot_for_undo();
                                self.selected_user_guide = Some(g_idx);
                                self.dragging_user_guide = Some(g_idx);
                                self.select_single(None);
                                self.clear_inline_editors();
                                handled_press = true;
                                break;
                            }
                        }
                    }

                    // 6. Empty canvas: start marquee rubber-band selection.
                    if !handled_press {
                        if !ui.input(|i| i.modifiers.shift) {
                            self.selected_id = None;
                            self.selected_ids.clear();
                        }
                        self.clear_inline_editors();
                        self.active_drag = None;
                        self.active_crop_handle = None;
                        self.crop_initial_full_rect = None;
                        self.selected_user_guide = None;
                        if self.is_crop_mode {
                            self.exit_crop_mode();
                            self.notify("Crop applied");
                        }
                        self.marquee_start = Some(mouse_doc);
                    }
                }
            } else if response.double_clicked() && !in_ruler_zone && !facing_press_started {
                if let Some(pos) = response.hover_pos() {
                    let doc_pos = self.viewport.screen_to_doc(pos);
                    // Resolve the target while borrowing the page, then mutate self. Double-clicks go
                    // through select_single() so a group is never silently reduced to one member (which
                    // would let the next drag tear the group apart).
                    let mut hit: Option<(ElementId, DoubleClickTarget)> = None;
                    if let Some((id, _rect, _rot)) = self.editable_element_at(doc_pos) {
                        let target = {
                            let page = if self.doc.editing_master_page {
                                &self.doc.master_page
                            } else {
                                &self.doc.pages[self.doc.active_page_idx]
                            };
                            page.elements.get(&id).map(|elem| match &elem.payload {
                                ElementPayload::TextFrame { .. } => DoubleClickTarget::Text,
                                ElementPayload::PictureFrame { .. } => DoubleClickTarget::Picture,
                                ElementPayload::Table { .. } => {
                                    let (r, c) =
                                        table_cell_hit_merged(elem, doc_pos).unwrap_or((0, 0));
                                    DoubleClickTarget::Table(r, c)
                                }
                                ElementPayload::Shape { .. } => DoubleClickTarget::Shape,
                            })
                        };
                        if let Some(t) = target {
                            hit = Some((id, t));
                        }
                    }
                    if let Some((id, target)) = hit {
                        // A double-click on another element ends crop mode; starting a text/table/shape
                        // edit must not leave crop mode attached to a non-picture selection.
                        if self.is_crop_mode
                            && (self.selected_id != Some(id)
                                || !matches!(target, DoubleClickTarget::Picture))
                        {
                            self.exit_crop_mode();
                            self.notify("Crop applied");
                        }
                        self.selected_user_guide = None;
                        self.active_drag = None;
                        self.active_crop_handle = None;
                        match target {
                            DoubleClickTarget::Text => {
                                // Resolve the story head so double-clicking a continuation frame
                                // edits the story's text/runs at its first frame. If this story is
                                // already being edited (the first click of a normal double-click
                                // inside its text area starts the editor), leave the second click to
                                // the inline TextEdit so it selects the clicked word instead of
                                // re-seeding the cursor.
                                let edit_id =
                                    crate::text_story::story_chain_in_document(&self.doc, id).0;
                                if self.editing_text_id != Some(edit_id) {
                                    let raw_offset = self
                                        .text_frame_click_offset(id, doc_pos, ui.ctx())
                                        .unwrap_or_else(|| self.fallback_text_edit_offset(id));
                                    self.begin_text_edit_at_frame_offset(id, raw_offset, true);
                                    if let Some(edit_id) = self.editing_text_id {
                                        mark_pending_inline_text_editor_focus(ui.ctx(), edit_id);
                                    }
                                    ui.ctx().request_repaint();
                                }
                            }
                            DoubleClickTarget::Picture => {
                                self.clear_inline_editors();
                                self.select_single(Some(id));
                                self.choose_image_for_selected();
                            }
                            DoubleClickTarget::Table(r, c) => {
                                self.snapshot_for_undo();
                                self.select_single(Some(id));
                                self.editing_text_id = None;
                                self.just_started_text_edit = false;
                                self.text_edit_selection = None;
                                self.table_cell_selection = None;
                                self.table_selection_dragging = false;
                                self.editing_table_cell = Some((id, r, c));
                                self.just_started_table_edit = true;
                                self.notify("Editing Table Cell (Tab to next, Esc to finish)");
                            }
                            DoubleClickTarget::Shape => {
                                self.clear_inline_editors();
                                self.select_single(Some(id));
                                self.active_deck = SidebarDeck::Properties;
                                let name = {
                                    let page = if self.doc.editing_master_page {
                                        &self.doc.master_page
                                    } else {
                                        &self.doc.pages[self.doc.active_page_idx]
                                    };
                                    page.elements
                                        .get(&id)
                                        .map(|e| e.name.clone())
                                        .unwrap_or_else(|| "Shape".to_string())
                                };
                                self.notify(format!("Selected Shape '{}'", name));
                            }
                        }
                    }
                }
            } else if response.clicked()
                && self.active_drag.is_none()
                && !in_ruler_zone
                && !facing_press_started
            {
                if let Some(pos) = response.hover_pos() {
                    let doc_pos = self.viewport.screen_to_doc(pos);

                    // 1. Clicks on the selected element's transform/crop handles are consumed (no selection change).
                    let clicked_handle = self.selected_handle_at(pos, !self.is_crop_mode).is_some();

                    if !clicked_handle {
                        // 1b. Publisher-style direct text editing: an unmodified click inside an
                        // editable, ungrouped text frame's text area opens the inline editor at the
                        // clicked character. Border-band clicks, Shift (multi-select), Ctrl/Cmd
                        // (select frame without editing), grouped frames and crop mode fall through
                        // to the existing selection logic below.
                        let modifiers = ui.input(|i| i.modifiers);
                        let inside_active_editor = inline_editor_screen_rect
                            .map(|r| r.contains(pos))
                            .unwrap_or(false);
                        // Shift/Ctrl/Cmd-click outside the TextEdit is a selection gesture: leave
                        // inline editing first, even when the click lands on the selected story
                        // head (where the ordinary selection branch would keep the editor alive).
                        if !inside_active_editor
                            && self.editing_text_id.is_some()
                            && (modifiers.shift
                                || modifiers.ctrl
                                || modifiers.command
                                || modifiers.alt)
                        {
                            self.clear_inline_editors();
                        }
                        let alt_cycle_click = if modifiers.alt && !inside_active_editor {
                            self.alt_cycle_target(doc_pos)
                        } else {
                            None
                        };
                        // Text-frame border (inside band, or the just-outside band on empty canvas):
                        // a selection/move gesture, not text editing. It also ends inline editing
                        // first, even when the border belongs to the selected story head.
                        let border_frame = if inside_active_editor {
                            None
                        } else {
                            self.text_frame_border_at(doc_pos)
                        };
                        if border_frame.is_some()
                            && (self.editing_text_id.is_some() || self.editing_table_cell.is_some())
                        {
                            self.clear_inline_editors();
                        }
                        // Clicking elsewhere in the story that is already being edited (outside the
                        // TextEdit widget, e.g. a lower empty area, another column, or another
                        // linked frame) repositions the existing editor's caret without restarting
                        // the edit or adding an undo snapshot.
                        let same_story_click = if !inside_active_editor
                            && border_frame.is_none()
                            && self.editing_text_id.is_some()
                            && !modifiers.shift
                            && !modifiers.ctrl
                            && !modifiers.command
                            && !modifiers.alt
                        {
                            match self.editable_text_frame_zone_at(doc_pos) {
                                Some((frame_id, true)) => {
                                    let head = crate::text_story::story_chain_in_document(
                                        &self.doc, frame_id,
                                    )
                                    .0;
                                    if Some(head) == self.editing_text_id {
                                        let raw = self
                                            .text_frame_click_offset(frame_id, doc_pos, ui.ctx())
                                            .unwrap_or_else(|| {
                                                self.fallback_text_edit_offset(frame_id)
                                            });
                                        Some((frame_id, raw))
                                    } else {
                                        None
                                    }
                                }
                                _ => None,
                            }
                        } else {
                            None
                        };
                        let edit_target = if !inside_active_editor
                            && border_frame.is_none()
                            && same_story_click.is_none()
                            && !modifiers.shift
                            && !modifiers.ctrl
                            && !modifiers.command
                            && !modifiers.alt
                        {
                            self.single_click_text_edit_target(doc_pos, ui.ctx())
                        } else {
                            None
                        };
                        if inside_active_editor {
                            // The inline TextEdit owns this click (caret, selection, word-select).
                        } else if let Some((cycle_id, cycle_index, cycle_total)) = alt_cycle_click {
                            self.select_overlap_candidate(cycle_id);
                            let name = self
                                .current_canvas_page()
                                .elements
                                .get(&cycle_id)
                                .map(|e| e.name.clone())
                                .unwrap_or_else(|| "Object".to_string());
                            self.notify(format!(
                                "Selected '{}'  ({}/{} overlapping · Alt+click cycles)",
                                name, cycle_index, cycle_total
                            ));
                        } else if let Some(frame_id) = border_frame {
                            self.selected_user_guide = None;
                            self.active_drag = None;
                            self.active_crop_handle = None;
                            self.crop_initial_full_rect = None;
                            if ui.input(|i| i.modifiers.shift) {
                                self.toggle_select_multi(frame_id);
                                self.normalize_group_selection_after_toggle(frame_id);
                            } else {
                                self.select_single(Some(frame_id));
                            }
                        } else if let Some((frame_id, raw_offset)) = same_story_click {
                            self.text_edit_caret = Some(raw_offset);
                            self.just_started_text_edit = true;
                            self.text_edit_selection = None;
                            self.text_edit_frame_id = None;
                            self.text_edit_preferred_frame = Some(frame_id);
                            if let Some(edit_id) = self.editing_text_id {
                                mark_pending_inline_text_editor_focus(ui.ctx(), edit_id);
                            }
                            ui.ctx().request_repaint();
                        } else if let Some((frame_id, raw_offset)) = edit_target {
                            self.begin_text_edit_at_frame_offset(frame_id, raw_offset, true);
                            if let Some(edit_id) = self.editing_text_id {
                                mark_pending_inline_text_editor_focus(ui.ctx(), edit_id);
                            }
                            ui.ctx().request_repaint();
                        } else {
                            // 2. Objects win over guides: clicking any editable element selects/toggles it.
                            if let Some((hit_id, _rect, _rot)) = self.editable_element_at(doc_pos) {
                                self.selected_user_guide = None;
                                if Some(hit_id) != self.selected_id {
                                    self.clear_inline_editors();
                                    self.active_drag = None;
                                    self.active_crop_handle = None;
                                    self.crop_initial_full_rect = None;
                                    if self.is_crop_mode {
                                        self.exit_crop_mode();
                                        self.notify("Crop Applied");
                                    }
                                }
                                if ui.input(|i| i.modifiers.shift) {
                                    // Shift-click inside the selected table picks one cell instead of
                                    // toggling the table's membership in a multi-selection.
                                    let cell_hit = if self.selected_id == Some(hit_id) {
                                        let page = if self.doc.editing_master_page {
                                            &self.doc.master_page
                                        } else {
                                            &self.doc.pages[self.doc.active_page_idx]
                                        };
                                        page.elements
                                            .get(&hit_id)
                                            .and_then(|elem| table_cell_hit_merged(elem, doc_pos))
                                    } else {
                                        None
                                    };
                                    if let Some((r, c)) = cell_hit {
                                        self.table_cell_selection = Some(TableCellSelection {
                                            table_id: hit_id,
                                            anchor_row: r,
                                            anchor_col: c,
                                            focus_row: r,
                                            focus_col: c,
                                        });
                                        self.table_selection_dragging = false;
                                        self.selected_user_guide = None;
                                    } else {
                                        self.toggle_select_multi(hit_id);
                                        // Keep groups whole: adding adds all editable members, removing removes the group.
                                        self.normalize_group_selection_after_toggle(hit_id);
                                    }
                                } else {
                                    // Ctrl/Cmd+click always picks a member inside a group; a plain
                                    // click does too when Auto-select inside groups is enabled.
                                    let deep_select_member = self
                                        .doc
                                        .element_groups
                                        .contains_key(&hit_id)
                                        && (ui.input(|i| i.modifiers.ctrl || i.modifiers.command)
                                            || self.studio_settings.auto_select_inside_groups);
                                    if deep_select_member {
                                        self.select_leaf_single(Some(hit_id));
                                    } else {
                                        self.select_single(Some(hit_id));
                                    }
                                }
                            } else if self.press_on_locked_selected(pos, doc_pos) {
                                // Locked selected element: keep the selection. Dragging its (hidden) handle area
                                // must not fall through to marquee/selection clearing either.
                                self.selected_user_guide = None;
                            } else {
                                // 3. Empty canvas: guides can only be picked here (never over objects/handles).
                                let mut clicked_guide = false;
                                if self.doc.guides.show_user_guides
                                    && !self.any_visible_element_at(doc_pos)
                                {
                                    for (g_idx, ug) in self.doc.user_guides.iter().enumerate() {
                                        let guide_pos_pt = ug.position_pt;
                                        let is_hit = match ug.orientation {
                                            GuideOrientation::Horizontal => {
                                                let s_y = self
                                                    .viewport
                                                    .doc_to_screen(egui::pos2(0.0, guide_pos_pt))
                                                    .y;
                                                (pos.y - s_y).abs() < 8.0_f32
                                            }
                                            GuideOrientation::Vertical => {
                                                let s_x = self
                                                    .viewport
                                                    .doc_to_screen(egui::pos2(guide_pos_pt, 0.0))
                                                    .x;
                                                (pos.x - s_x).abs() < 8.0_f32
                                            }
                                        };
                                        if is_hit {
                                            self.selected_user_guide = Some(g_idx);
                                            self.selected_id = None;
                                            self.selected_ids.clear();
                                            self.clear_inline_editors();
                                            self.active_drag = None;
                                            self.active_crop_handle = None;
                                            self.crop_initial_full_rect = None;
                                            if self.is_crop_mode {
                                                self.exit_crop_mode();
                                            }
                                            self.notify(format!(
                                                "Selected Guideline at {:.2} in",
                                                guide_pos_pt / POINTS_PER_INCH
                                            ));
                                            clicked_guide = true;
                                            break;
                                        }
                                    }
                                }
                                if !clicked_guide {
                                    self.selected_user_guide = None;
                                }
                                // Clicking empty canvas ends editing/crop; shift-click keeps element selection.
                                self.clear_inline_editors();
                                self.active_drag = None;
                                self.active_crop_handle = None;
                                self.crop_initial_full_rect = None;
                                if self.is_crop_mode {
                                    self.exit_crop_mode();
                                    self.notify("Crop Applied");
                                }
                                if !ui.input(|i| i.modifiers.shift) && !clicked_guide {
                                    self.select_single(None);
                                }
                            }
                        }
                    }
                }
            }

            if response.dragged() {
                // Shift+drag cell range: follow the pointer across the table's merged cells.
                if self.table_selection_dragging {
                    if let Some(sel) = self.table_cell_selection {
                        let cell_hit = {
                            let page = if self.doc.editing_master_page {
                                &self.doc.master_page
                            } else {
                                &self.doc.pages[self.doc.active_page_idx]
                            };
                            page.elements
                                .get(&sel.table_id)
                                .and_then(|elem| table_cell_hit_merged(elem, self.mouse_doc_pos))
                        };
                        if let Some((r, c)) = cell_hit {
                            self.table_cell_selection = Some(TableCellSelection {
                                table_id: sel.table_id,
                                anchor_row: sel.anchor_row,
                                anchor_col: sel.anchor_col,
                                focus_row: r,
                                focus_col: c,
                            });
                        }
                    }
                }

                // Dragging guideline
                if let Some(g_idx) = self.dragging_user_guide {
                    if g_idx < self.doc.user_guides.len() {
                        let ug = &mut self.doc.user_guides[g_idx];
                        match ug.orientation {
                            GuideOrientation::Horizontal => {
                                ug.position_pt = self.mouse_doc_pos.y;
                            }
                            GuideOrientation::Vertical => {
                                ug.position_pt = self.mouse_doc_pos.x;
                            }
                        }
                    }
                }

                // Dragging Publisher crop handles: flip-aware aperture trimming with the full image
                // pinned in world space (works for rotated pictures too; crop_drag_update never panics).
                if self.active_crop_handle.is_some() && self.crop_initial_full_rect.is_some() {
                    // The crop target ID rides along as the sentinel in `multi_origins` (see drag start).
                    let init_state = self.active_drag.as_ref().and_then(|d| {
                        d.multi_origins.first().map(|&(drag_id, _, _)| {
                            (drag_id, d.initial_elem_rect, d.initial_rotation)
                        })
                    });
                    if let (Some((id, init_rect, init_rotation)), Some(h_kind), Some(full_r0)) = (
                        init_state,
                        self.active_crop_handle,
                        self.crop_initial_full_rect,
                    ) {
                        let raw_m = self.mouse_doc_pos;
                        {
                            let page = if self.doc.editing_master_page {
                                &mut self.doc.master_page
                            } else {
                                &mut self.doc.pages[self.doc.active_page_idx]
                            };
                            if let Some(elem) = page.elements.get_mut(&id) {
                                if let ElementPayload::PictureFrame {
                                    crop,
                                    flip_h,
                                    flip_v,
                                    ..
                                } = &mut elem.payload
                                {
                                    let update = crop_drag_update(
                                        init_rect,
                                        init_rotation,
                                        full_r0,
                                        *flip_h,
                                        *flip_v,
                                        h_kind,
                                        raw_m,
                                    );
                                    elem.x = update.rect.min.x;
                                    elem.y = update.rect.min.y;
                                    elem.width = update.rect.width();
                                    elem.height = update.rect.height();
                                    *crop = update.crop;
                                }
                            }
                        }
                    }
                } else if let Some(drag) = &self.active_drag {
                    // Crop drags carry a sentinel in `multi_origins` with a handle; if they somehow reach
                    // this branch (crop mode cancelled mid-drag) they must not be treated as a transform
                    // handle drag on whatever happens to be selected.
                    let active_transform_drag =
                        drag.handle.is_none() || drag.multi_origins.is_empty();
                    if active_transform_drag && !drag.multi_resize.is_empty() {
                        // Multi-selection resize: scale every selected element about the fixed
                        // opposite side/corner of the combined selection box.
                        if let Some(h_kind) = drag.handle {
                            // Shift mirrors the single-element lock toggle, evaluated live so it
                            // can be pressed/released mid-drag just like single-object resizing.
                            let shift = ui.input(|i| i.modifiers.shift);
                            let uniform = if shift {
                                !drag.multi_resize_all_locked
                            } else {
                                drag.multi_resize_all_locked
                            };
                            let (_, anchor, sx, sy) = multi_selection_resize_transform(
                                drag.initial_elem_rect,
                                h_kind,
                                drag.initial_mouse_doc,
                                self.mouse_doc_pos,
                                uniform,
                            );
                            if sx.is_finite() && sy.is_finite() && sx > 0.0_f32 && sy > 0.0_f32 {
                                let page = if self.doc.editing_master_page {
                                    &mut self.doc.master_page
                                } else {
                                    &mut self.doc.pages[self.doc.active_page_idx]
                                };
                                apply_multi_resize(
                                    &mut page.elements,
                                    &drag.multi_resize,
                                    anchor,
                                    sx,
                                    sy,
                                );
                            }
                        }
                    } else if let Some(id) = self.selected_id.filter(|_| active_transform_drag) {
                        let cur_mouse = self.mouse_doc_pos;
                        // Snap targets use each object's visual (rotated) AABB and ignore objects on
                        // hidden/locked layers. Build the axis-independent target bases before
                        // borrowing the page mutably; grid candidates are appended once the
                        // dragged edge positions are known inside the move arm.
                        let other_elem_rects: Vec<egui::Rect> =
                            if drag.handle.is_none() && self.studio_settings.magnetic_snapping {
                                let page = if self.doc.editing_master_page {
                                    &self.doc.master_page
                                } else {
                                    &self.doc.pages[self.doc.active_page_idx]
                                };
                                page.elements
                                    .iter()
                                    .filter(|(&oid, oe)| {
                                        oid != id
                                            && !self.selected_ids.contains(&oid)
                                            && oe.visible
                                            && self
                                                .doc
                                                .layers
                                                .iter()
                                                .find(|l| l.id == oe.layer_id)
                                                .map(|l| l.visible && !l.locked)
                                                .unwrap_or(true)
                                    })
                                    .map(|(_, oe)| oe.rotated_aabb())
                                    .collect()
                            } else {
                                Vec::new()
                            };
                        let snap_base_x =
                            if drag.handle.is_none() && self.studio_settings.magnetic_snapping {
                                collect_x_snap_targets(
                                    &self.studio_settings,
                                    &self.doc,
                                    page_dim,
                                    &other_elem_rects,
                                )
                            } else {
                                Vec::new()
                            };
                        let snap_base_y =
                            if drag.handle.is_none() && self.studio_settings.magnetic_snapping {
                                collect_y_snap_targets(
                                    &self.studio_settings,
                                    &self.doc,
                                    page_dim,
                                    &other_elem_rects,
                                )
                            } else {
                                Vec::new()
                            };
                        let snap_grid_unit = self.doc.unit_system;
                        let page = if self.doc.editing_master_page {
                            &mut self.doc.master_page
                        } else {
                            &mut self.doc.pages[self.doc.active_page_idx]
                        };
                        if let Some(elem) = page.elements.get_mut(&id) {
                            match drag.handle {
                                Some(ResizeHandle::RotateStalk) => {
                                    let center_doc = drag.initial_elem_rect.center();
                                    let snap_to_15 = ui.input(|i| i.modifiers.shift);
                                    // Preserve the grab offset: rotate by the cursor delta from the press
                                    // angle instead of snapping to the cursor's absolute angle (no jump).
                                    let deg = rotation_stalk_result(
                                        drag.initial_rotation,
                                        center_doc,
                                        drag.initial_mouse_doc,
                                        cur_mouse,
                                        snap_to_15,
                                    );
                                    elem.rotation_deg = deg;
                                }
                                Some(h) => {
                                    let orig = drag.initial_elem_rect;
                                    let raw_dx = cur_mouse.x - drag.initial_mouse_doc.x;
                                    let raw_dy = cur_mouse.y - drag.initial_mouse_doc.y;
                                    let (dx, dy) = if drag.initial_rotation.abs() > 0.001_f32 {
                                        let r = -drag.initial_rotation.to_radians();
                                        (
                                            raw_dx * r.cos() - raw_dy * r.sin(),
                                            raw_dx * r.sin() + raw_dy * r.cos(),
                                        )
                                    } else {
                                        (raw_dx, raw_dy)
                                    };
                                    let min_sz = 12.0_f32;

                                    let is_locked = match &elem.payload {
                                        ElementPayload::PictureFrame {
                                            lock_aspect_ratio, ..
                                        } => *lock_aspect_ratio,
                                        _ => self.element_aspect_locked,
                                    };
                                    let lock_ratio = if ui.input(|i| i.modifiers.shift) {
                                        !is_locked
                                    } else {
                                        is_locked
                                    };
                                    let aspect = (orig.width() / orig.height().max(1.0)).max(0.01);

                                    if lock_ratio {
                                        match h {
                                            ResizeHandle::BottomRight => {
                                                let delta = if dx.abs() > dy.abs() {
                                                    dx
                                                } else {
                                                    dy * aspect
                                                };
                                                let new_w = (orig.width() + delta).max(min_sz);
                                                let new_h = (new_w / aspect).max(min_sz);
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::TopLeft => {
                                                let delta = if dx.abs() > dy.abs() {
                                                    dx
                                                } else {
                                                    dy * aspect
                                                };
                                                let new_w = (orig.width() - delta).max(min_sz);
                                                let new_h = (new_w / aspect).max(min_sz);
                                                elem.x = orig.max.x - new_w;
                                                elem.y = orig.max.y - new_h;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::TopRight => {
                                                let delta = if dx.abs() > dy.abs() {
                                                    dx
                                                } else {
                                                    -dy * aspect
                                                };
                                                let new_w = (orig.width() + delta).max(min_sz);
                                                let new_h = (new_w / aspect).max(min_sz);
                                                elem.y = orig.max.y - new_h;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::BottomLeft => {
                                                let delta = if dx.abs() > dy.abs() {
                                                    -dx
                                                } else {
                                                    dy * aspect
                                                };
                                                let new_w = (orig.width() + delta).max(min_sz);
                                                let new_h = (new_w / aspect).max(min_sz);
                                                elem.x = orig.max.x - new_w;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::RightCenter => {
                                                let new_w = (orig.width() + dx).max(min_sz);
                                                let new_h = (new_w / aspect).max(min_sz);
                                                let dh = new_h - orig.height();
                                                elem.y = orig.min.y - dh * 0.5_f32;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::LeftCenter => {
                                                let new_w = (orig.width() - dx).max(min_sz);
                                                let new_h = (new_w / aspect).max(min_sz);
                                                let dh = new_h - orig.height();
                                                elem.x = orig.max.x - new_w;
                                                elem.y = orig.min.y - dh * 0.5_f32;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::BottomCenter => {
                                                let new_h = (orig.height() + dy).max(min_sz);
                                                let new_w = (new_h * aspect).max(min_sz);
                                                let dw = new_w - orig.width();
                                                elem.x = orig.min.x - dw * 0.5_f32;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::TopCenter => {
                                                let new_h = (orig.height() - dy).max(min_sz);
                                                let new_w = (new_h * aspect).max(min_sz);
                                                let dw = new_w - orig.width();
                                                elem.x = orig.min.x - dw * 0.5_f32;
                                                elem.y = orig.max.y - new_h;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            _ => {}
                                        }
                                    } else {
                                        match h {
                                            ResizeHandle::BottomRight => {
                                                elem.width = (orig.width() + dx).max(min_sz);
                                                elem.height = (orig.height() + dy).max(min_sz);
                                            }
                                            ResizeHandle::RightCenter => {
                                                elem.width = (orig.width() + dx).max(min_sz);
                                            }
                                            ResizeHandle::BottomCenter => {
                                                elem.height = (orig.height() + dy).max(min_sz);
                                            }
                                            ResizeHandle::TopLeft => {
                                                let new_w = (orig.width() - dx).max(min_sz);
                                                let new_h = (orig.height() - dy).max(min_sz);
                                                elem.x = orig.max.x - new_w;
                                                elem.y = orig.max.y - new_h;
                                                elem.width = new_w;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::TopCenter => {
                                                let new_h = (orig.height() - dy).max(min_sz);
                                                elem.y = orig.max.y - new_h;
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::LeftCenter => {
                                                let new_w = (orig.width() - dx).max(min_sz);
                                                elem.x = orig.max.x - new_w;
                                                elem.width = new_w;
                                            }
                                            ResizeHandle::TopRight => {
                                                let new_h = (orig.height() - dy).max(min_sz);
                                                elem.y = orig.max.y - new_h;
                                                elem.width = (orig.width() + dx).max(min_sz);
                                                elem.height = new_h;
                                            }
                                            ResizeHandle::BottomLeft => {
                                                let new_w = (orig.width() - dx).max(min_sz);
                                                elem.x = orig.max.x - new_w;
                                                elem.width = new_w;
                                                elem.height = (orig.height() + dy).max(min_sz);
                                            }
                                            _ => {}
                                        }
                                    }
                                    if drag.initial_rotation.abs() > 0.001_f32 {
                                        let orig_c = orig.center();
                                        let lc_dx = (elem.x + elem.width * 0.5_f32) - orig_c.x;
                                        let lc_dy = (elem.y + elem.height * 0.5_f32) - orig_c.y;
                                        let r = drag.initial_rotation.to_radians();
                                        let wc_dx = lc_dx * r.cos() - lc_dy * r.sin();
                                        let wc_dy = lc_dx * r.sin() + lc_dy * r.cos();
                                        elem.x = orig_c.x + wc_dx - elem.width * 0.5_f32;
                                        elem.y = orig_c.y + wc_dy - elem.height * 0.5_f32;
                                    }
                                }
                                None => {
                                    // Moving element with multi-point magnetic smart guides. Snapping works
                                    // on the object's visual (rotated) AABB, so rotated objects snap by the
                                    // edges/centres the user actually sees.
                                    let mut dx = cur_mouse.x - drag.initial_mouse_doc.x;
                                    let mut dy = cur_mouse.y - drag.initial_mouse_doc.y;

                                    if self.studio_settings.magnetic_snapping {
                                        let base_aabb = rotated_rect_aabb(
                                            drag.initial_elem_rect,
                                            drag.initial_rotation,
                                        );
                                        let cand_l = base_aabb.left() + dx;
                                        let cand_r = base_aabb.right() + dx;
                                        let cand_t = base_aabb.top() + dy;
                                        let cand_b = base_aabb.bottom() + dy;
                                        let snap_thresh = snap_threshold_doc(
                                            self.studio_settings.snap_threshold_px,
                                            self.viewport.zoom,
                                        );

                                        // Candidate targets are filtered by the Interaction & Snapping
                                        // manager: page/margins/guides/grid/object edges/centres.
                                        let mut targets_x = snap_base_x.clone();
                                        push_grid_snap_targets(
                                            &self.studio_settings,
                                            snap_grid_unit,
                                            cand_l,
                                            cand_r,
                                            &mut targets_x,
                                        );

                                        if let Some((snapped_dx, tx)) = snap_axis_delta(
                                            base_aabb,
                                            true,
                                            dx,
                                            &targets_x,
                                            snap_thresh,
                                        ) {
                                            dx = snapped_dx;
                                            self.active_snap_lines_x.push(tx);
                                        }

                                        let mut targets_y = snap_base_y.clone();
                                        push_grid_snap_targets(
                                            &self.studio_settings,
                                            snap_grid_unit,
                                            cand_t,
                                            cand_b,
                                            &mut targets_y,
                                        );

                                        if let Some((snapped_dy, ty)) = snap_axis_delta(
                                            base_aabb,
                                            false,
                                            dy,
                                            &targets_y,
                                            snap_thresh,
                                        ) {
                                            dy = snapped_dy;
                                            self.active_snap_lines_y.push(ty);
                                        }
                                    }

                                    elem.x = drag.initial_elem_rect.min.x + dx;
                                    elem.y = drag.initial_elem_rect.min.y + dy;
                                    for &(mid, ox, oy) in &drag.multi_origins {
                                        if mid != id {
                                            if let Some(me) = page.elements.get_mut(&mid) {
                                                me.x = ox + dx;
                                                me.y = oy + dy;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if self.is_crop_mode
                && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape))
            {
                self.exit_crop_mode();
                // Also drop any in-flight crop drag so the remaining frames don't fall through to
                // the generic handle/move branch after crop mode was cancelled.
                self.active_drag = None;
                self.notify("Crop applied");
            }

            // Draw live Marquee / Rubber-Band selection rectangle while dragging on empty canvas
            if let Some(m_start) = self.marquee_start {
                let m_doc = egui::Rect::from_two_pos(m_start, self.mouse_doc_pos);
                let m_screen = self.viewport.doc_rect_to_screen(m_doc);
                let chrome = selection_chrome(&pal, true, self.dark_mode);
                painter.rect_filled(m_screen, chrome.marquee_rounding, chrome.marquee_fill);
                painter.rect_stroke(m_screen, chrome.marquee_rounding, chrome.marquee_stroke);
            }

            if response.drag_stopped() {
                self.table_selection_dragging = false;
                if let Some(m_start) = self.marquee_start.take() {
                    let m_doc = egui::Rect::from_two_pos(m_start, self.mouse_doc_pos);
                    if m_doc.width() > 3.0_f32 || m_doc.height() > 3.0_f32 {
                        let additive = ui.input(|i| i.modifiers.shift);
                        if !additive {
                            self.selected_ids.clear();
                            self.selected_id = None;
                        }
                        self.selected_user_guide = None;
                        // Marquee selection is strict containment: an element touching
                        // or partially crossing the selection frame is not selected.
                        // Groups are selected only when all of their editable members
                        // are fully enclosed (see `marquee_selection_ids`).
                        let add_ids = {
                            let elements = if self.doc.editing_master_page {
                                &self.doc.master_page.elements
                            } else {
                                &self.doc.pages[self.doc.active_page_idx].elements
                            };
                            marquee_selection_ids(
                                elements,
                                &self.doc.layers,
                                &self.doc.element_groups,
                                m_doc,
                            )
                        };
                        for id in add_ids {
                            self.selected_ids.insert(id);
                        }
                        self.selected_id = self.selected_ids.iter().next_back().copied();
                        if !self.selected_ids.is_empty() {
                            let n = self.selected_ids.len();
                            self.notify(if n == 1 {
                                "Selected 1 object".to_string()
                            } else {
                                format!("Selected {} objects (Ctrl+G to Group)", n)
                            });
                        }
                    }
                }
                // Multi-resize drags carry the exact set of transformed elements; finalize all of
                // them (effective DPI, table tracks, preflight), not just the primary selection.
                let multi_resize_ids: Vec<ElementId> = self
                    .active_drag
                    .as_ref()
                    .filter(|d| !d.multi_resize.is_empty())
                    .map(|d| d.multi_resize.iter().map(|(id, _, _)| *id).collect())
                    .unwrap_or_default();
                let was_transforming =
                    self.active_drag.is_some() || self.active_crop_handle.is_some();
                self.active_drag = None;
                self.active_crop_handle = None;
                self.crop_initial_full_rect = None;
                if was_transforming {
                    let finalize_ids: Vec<ElementId> = if multi_resize_ids.is_empty() {
                        self.selected_id.into_iter().collect()
                    } else {
                        multi_resize_ids
                    };
                    if !finalize_ids.is_empty() {
                        let page = if self.doc.editing_master_page {
                            &mut self.doc.master_page
                        } else {
                            &mut self.doc.pages[self.doc.active_page_idx]
                        };
                        for id in finalize_ids {
                            if let Some(elem) = page.elements.get_mut(&id) {
                                if let ElementPayload::PictureFrame {
                                    image_path: Some(ref p),
                                    ref crop,
                                    ref mut effective_dpi,
                                    ..
                                } = elem.payload
                                {
                                    if let Ok((ow, oh)) = image::image_dimensions(p) {
                                        *effective_dpi = calculate_effective_dpi(
                                            ow as usize,
                                            oh as usize,
                                            elem.width,
                                            elem.height,
                                            crop,
                                        );
                                    }
                                } else if let ElementPayload::Table {
                                    col_widths,
                                    row_heights,
                                    ..
                                } = &mut elem.payload
                                {
                                    let sum_w: f32 = col_widths.iter().sum();
                                    if sum_w > 0.0_f32 {
                                        let sw = elem.width / sum_w;
                                        for cw in col_widths.iter_mut() {
                                            *cw *= sw;
                                        }
                                    }
                                    let sum_h: f32 = row_heights.iter().sum();
                                    if sum_h > 0.0_f32 {
                                        let sh = elem.height / sum_h;
                                        for rh in row_heights.iter_mut() {
                                            *rh *= sh;
                                        }
                                    }
                                }
                                // Auto-fit table rows follow their content again once a transform
                                // ends; legacy tables are untouched.
                                crate::table_ops::refresh_auto_fit_row_heights(elem);
                            }
                        }
                        self.preflight_issues = PreflightEngine::audit(&self.doc);
                    }
                }
                if let Some(g_idx) = self.dragging_user_guide.take() {
                    let ptr_pos =
                        ui.input(|i| i.pointer.latest_pos().or_else(|| i.pointer.hover_pos()));
                    if let Some(pos) = ptr_pos {
                        let ruler_thickness = 20.0_f32;
                        if g_idx < self.doc.user_guides.len() {
                            let ug = &self.doc.user_guides[g_idx];
                            let should_remove = match ug.orientation {
                                GuideOrientation::Horizontal => {
                                    pos.y < canvas_rect.min.y + ruler_thickness
                                }
                                GuideOrientation::Vertical => {
                                    pos.x < canvas_rect.min.x + ruler_thickness
                                }
                            };
                            if should_remove {
                                self.doc.user_guides.remove(g_idx);
                                self.selected_user_guide = None;
                                self.notify("Removed Guideline");
                            }
                        }
                    }
                }
            }

            // Defensive cleanup for drags whose release never reached `drag_stopped` (window focus
            // loss, release outside the app, ...): don't leave a marquee/guide/crop drag stuck.
            // `dragging_new_guide` is intentionally not touched here; the ruler block below commits it.
            if !ui.input(|i| i.pointer.any_down())
                && (self.active_drag.is_some()
                    || self.marquee_start.is_some()
                    || self.dragging_user_guide.is_some())
            {
                self.active_drag = None;
                self.active_crop_handle = None;
                self.crop_initial_full_rect = None;
                self.marquee_start = None;
                self.dragging_user_guide = None;
            }
        }

        // Dual Drafting Rulers & Ruler Guideline Drag-Out Interaction
        // Right Click Context Menu Interaction (Active ONLY in Pointer tool mode so Eyedropper can use right-click for outlines)
        let mut ctx_action: Option<DtpAction> = None;
        if self.active_tool == ToolKind::Pointer {
            if response.secondary_clicked() && !in_ruler_zone && !facing_hover {
                if let Some(pos) = response.hover_pos() {
                    let doc_pos = self.viewport.screen_to_doc(pos);
                    if let Some((id, _rect, _rot)) = self.editable_element_at(doc_pos) {
                        self.selected_user_guide = None;
                        if !self.selected_ids.contains(&id) {
                            self.select_single(Some(id));
                        } else {
                            self.selected_id = Some(id);
                        }
                    }
                }
            }

            // Right-clicking the facing preview must not open the active page's object menu.
            if !facing_hover {
                response.context_menu(|ui| {
                    ui.set_min_width(200.0_f32);
                    if let Some(id) = self.selected_id {
                        let page = if self.doc.editing_master_page {
                            &self.doc.master_page
                        } else {
                            &self.doc.pages[self.doc.active_page_idx]
                        };
                        let elem_name = page
                            .elements
                            .get(&id)
                            .map(|e| e.name.clone())
                            .unwrap_or_else(|| "Object".into());
                        ui.label(ui_kit::text_accent(&pal, &elem_name));
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::TRIM, "Cut", Some("Ctrl+X")).clicked() {
                            ctx_action = Some(DtpAction::Cut);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::COPY, "Copy", Some("Ctrl+C")).clicked() {
                            ctx_action = Some(DtpAction::Copy);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::PASTE, "Paste", Some("Ctrl+V")).clicked() {
                            ctx_action = Some(DtpAction::Paste);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::COPY, "Duplicate", Some("Ctrl+D")).clicked()
                        {
                            ctx_action = Some(DtpAction::Duplicate);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::TRASH, "Delete", Some("Del")).clicked() {
                            ctx_action = Some(DtpAction::Delete);
                            ui.close_menu();
                        }
                        ui.separator();
                        let is_locked = page.elements.get(&id).map(|e| e.locked).unwrap_or(false);
                        if ui_kit::menu_item(
                            ui,
                            if is_locked {
                                icons::UNLOCK
                            } else {
                                icons::LOCK
                            },
                            if is_locked {
                                "Unlock Object"
                            } else {
                                "Lock Object"
                            },
                            None,
                        )
                        .clicked()
                        {
                            ctx_action = Some(DtpAction::ToggleLock);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::FRONT, "Bring to Front", Some("Home"))
                            .clicked()
                        {
                            ctx_action = Some(DtpAction::BringToFront);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::BACK, "Send to Back", Some("End")).clicked()
                        {
                            ctx_action = Some(DtpAction::SendToBack);
                            ui.close_menu();
                        }
                        let ctx_has_grp = self.selection_has_any_group();
                        let ctx_all_one_grp = self.is_selection_single_group();
                        if self.selected_ids.len() > 1
                            && !ctx_all_one_grp
                            && ui_kit::menu_item(ui, icons::GROUP, "Group Selected", Some("Ctrl+G"))
                                .clicked()
                        {
                            ctx_action = Some(DtpAction::GroupSelected);
                            ui.close_menu();
                        }
                        if ctx_has_grp
                            && ui_kit::menu_item(
                                ui,
                                icons::UNGROUP,
                                "Ungroup",
                                Some("Ctrl+Shift+G"),
                            )
                            .clicked()
                        {
                            ctx_action = Some(DtpAction::UngroupSelected);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::FLIP_H, "Flip Horizontal", Some("Shift+H"))
                            .clicked()
                        {
                            ctx_action = Some(DtpAction::FlipH);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::FLIP_V, "Flip Vertical", Some("Shift+V"))
                            .clicked()
                        {
                            ctx_action = Some(DtpAction::FlipV);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::ROTATE_CCW, "Rotate 90Â° CCW", None)
                            .clicked()
                        {
                            ctx_action = Some(DtpAction::RotCcw);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::ROTATE_CW, "Rotate 90Â° CW", None).clicked()
                        {
                            ctx_action = Some(DtpAction::RotCw);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::ROTATE_180, "Invert 180Â°", None).clicked()
                        {
                            ctx_action = Some(DtpAction::Rot180);
                            ui.close_menu();
                        }

                        // Element-specific context items
                        if let Some(elem) = page.elements.get(&id) {
                            match &elem.payload {
                                ElementPayload::PictureFrame {
                                    lock_aspect_ratio, ..
                                } => {
                                    ui.separator();
                                    if ui_kit::menu_item(
                                        ui,
                                        icons::CROP,
                                        if self.is_crop_mode {
                                            "Done Cropping"
                                        } else {
                                            "Crop Image"
                                        },
                                        None,
                                    )
                                    .clicked()
                                    {
                                        ctx_action = Some(DtpAction::ToggleCropMode);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(
                                        ui,
                                        if *lock_aspect_ratio {
                                            icons::UNLOCK
                                        } else {
                                            icons::LOCK
                                        },
                                        if *lock_aspect_ratio {
                                            "Unlock Aspect Ratio"
                                        } else {
                                            "Lock Aspect Ratio"
                                        },
                                        None,
                                    )
                                    .clicked()
                                    {
                                        ctx_action = Some(DtpAction::ToggleLockAspect);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(
                                        ui,
                                        icons::RESET_ROTATION,
                                        "Reset Aspect Ratio",
                                        None,
                                    )
                                    .clicked()
                                    {
                                        ctx_action = Some(DtpAction::ResetAspect);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(
                                        ui,
                                        icons::NATURAL_SIZE,
                                        "1:1 Natural Size",
                                        None,
                                    )
                                    .clicked()
                                    {
                                        ctx_action = Some(DtpAction::ResetOriginalSize);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(
                                        ui,
                                        icons::IMAGE_FILE,
                                        "Choose Image...",
                                        None,
                                    )
                                    .clicked()
                                    {
                                        ctx_action = Some(DtpAction::ChooseImage);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(
                                        ui,
                                        icons::RESET_ROTATION,
                                        "Reset All Cropping",
                                        None,
                                    )
                                    .clicked()
                                    {
                                        ctx_action = Some(DtpAction::ResetCrop);
                                        ui.close_menu();
                                    }
                                    ui.menu_button(
                                        format!(
                                            "{}  Remove BG (AI)  {}",
                                            icons::MAGIC,
                                            icons::CHEVRON_RIGHT
                                        ),
                                        |ui| {
                                            if ui_kit::menu_item(
                                                ui,
                                                icons::TRANSPARENT,
                                                "Transparent (PNG)",
                                                None,
                                            )
                                            .clicked()
                                            {
                                                ctx_action = Some(DtpAction::RemoveBg(
                                                    IdBackdrop::Transparent,
                                                ));
                                                ui.close_menu();
                                            }
                                            if ui_kit::menu_item(
                                                ui,
                                                icons::SWATCHES,
                                                "Pure White (ID)",
                                                None,
                                            )
                                            .clicked()
                                            {
                                                ctx_action =
                                                    Some(DtpAction::RemoveBg(IdBackdrop::White));
                                                ui.close_menu();
                                            }
                                            if ui_kit::menu_item(
                                                ui,
                                                icons::SWATCHES,
                                                "Studio Blue (ID)",
                                                None,
                                            )
                                            .clicked()
                                            {
                                                ctx_action =
                                                    Some(DtpAction::RemoveBg(IdBackdrop::Blue));
                                                ui.close_menu();
                                            }
                                            if ui_kit::menu_item(
                                                ui,
                                                icons::SWATCHES,
                                                "ID Red",
                                                None,
                                            )
                                            .clicked()
                                            {
                                                ctx_action =
                                                    Some(DtpAction::RemoveBg(IdBackdrop::Red));
                                                ui.close_menu();
                                            }
                                        },
                                    );
                                }
                                ElementPayload::TextFrame { style, .. } => {
                                    ui.separator();
                                    ui.label(ui_kit::text_muted(&pal, "Text Alignment:"));
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = SPACE_1;
                                        if ui_kit::icon_button(
                                            ui,
                                            &pal,
                                            icons::TEXT_LEFT,
                                            "Align Text Left",
                                            style.align == HorizontalAlign::Left,
                                        ) {
                                            ctx_action = Some(DtpAction::SetTextAlign(
                                                HorizontalAlign::Left,
                                            ));
                                            ui.close_menu();
                                        }
                                        if ui_kit::icon_button(
                                            ui,
                                            &pal,
                                            icons::TEXT_CENTER,
                                            "Align Text Center",
                                            style.align == HorizontalAlign::Center,
                                        ) {
                                            ctx_action = Some(DtpAction::SetTextAlign(
                                                HorizontalAlign::Center,
                                            ));
                                            ui.close_menu();
                                        }
                                        if ui_kit::icon_button(
                                            ui,
                                            &pal,
                                            icons::TEXT_RIGHT,
                                            "Align Text Right",
                                            style.align == HorizontalAlign::Right,
                                        ) {
                                            ctx_action = Some(DtpAction::SetTextAlign(
                                                HorizontalAlign::Right,
                                            ));
                                            ui.close_menu();
                                        }
                                    });
                                }
                                ElementPayload::Table { .. } => {
                                    ui.separator();
                                    if ui_kit::menu_item(ui, icons::PLUS, "Add Row Below", None)
                                        .clicked()
                                    {
                                        ctx_action = Some(DtpAction::AddTableRow);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(ui, icons::MINUS, "Delete Row", None)
                                        .clicked()
                                    {
                                        ctx_action = Some(DtpAction::DelTableRow);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(ui, icons::PLUS, "Add Column Right", None)
                                        .clicked()
                                    {
                                        ctx_action = Some(DtpAction::AddTableCol);
                                        ui.close_menu();
                                    }
                                    if ui_kit::menu_item(ui, icons::MINUS, "Delete Column", None)
                                        .clicked()
                                    {
                                        ctx_action = Some(DtpAction::DelTableCol);
                                        ui.close_menu();
                                    }
                                }
                                _ => {}
                            }
                        }
                    } else {
                        // Canvas empty context menu
                        if ui_kit::menu_item(ui, icons::PASTE, "Paste", Some("Ctrl+V")).clicked() {
                            ctx_action = Some(DtpAction::Paste);
                            ui.close_menu();
                        }
                        ui.separator();
                        let fit_label = if self.facing_pages_visible() {
                            "Fit Spread to Window"
                        } else {
                            "Fit Page to Window"
                        };
                        if ui_kit::menu_item(ui, icons::FIT_PAGE, fit_label, Some("Ctrl+0"))
                            .clicked()
                        {
                            self.first_frame_fit = true;
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::SEARCH, "1:1 Zoom (100%)", Some("Ctrl+1"))
                            .clicked()
                        {
                            self.viewport.zoom = 1.0_f32;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::SAVE, "Save Project", Some("Ctrl+S"))
                            .clicked()
                        {
                            self.save_project();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::PDF, "Export PDF", Some("Ctrl+E")).clicked()
                        {
                            self.export_pdf_to_file(true);
                            ui.close_menu();
                        }
                    }
                });
            }
        } // End if self.active_tool == ToolKind::Pointer

        if let Some(action) = ctx_action {
            match action {
                DtpAction::ToggleLock => self.toggle_lock_selected(),
                DtpAction::SetTextAlign(a) => self.set_selected_text_align(a),
                DtpAction::AlignLeft => self.align_selected_left(),
                DtpAction::AlignHCenter => self.align_selected_h_center(),
                DtpAction::AlignRight => self.align_selected_right(),
                DtpAction::AlignTop => self.align_selected_top(),
                DtpAction::AlignVCenter => self.align_selected_v_center(),
                DtpAction::AlignBottom => self.align_selected_bottom(),
                DtpAction::Copy => self.copy_selected(Some(ui.ctx())),
                DtpAction::Cut => self.cut_selected(Some(ui.ctx())),
                // Context-menu Paste must honour OS clipboard text too (right-click has no Event::Paste).
                DtpAction::Paste => self.paste_with_os_text(),
                DtpAction::Duplicate => self.duplicate_selected(),
                DtpAction::Delete => self.delete_selected(),
                DtpAction::BringToFront => self.bring_to_front(),
                DtpAction::SendToBack => self.send_to_back(),
                DtpAction::GroupSelected => self.group_selected(),
                DtpAction::UngroupSelected => self.ungroup_selected(),
                DtpAction::FlipH => self.flip_selected_horizontal(),
                DtpAction::FlipV => self.flip_selected_vertical(),
                DtpAction::RotCcw => self.rotate_selected_90_ccw(),
                DtpAction::RotCw => self.rotate_selected_90(true),
                DtpAction::Rot180 => self.rotate_selected_180(),
                DtpAction::ToggleLockAspect => self.toggle_selected_lock_aspect(),
                DtpAction::ResetAspect => self.reset_image_aspect_ratio(),
                DtpAction::ResetOriginalSize => self.reset_image_to_original_size(),
                DtpAction::ChooseImage => self.choose_image_for_selected(),
                DtpAction::ResetCrop => self.reset_selected_crop(),
                DtpAction::RemoveBg(bg) => self.remove_bg_for_selected(bg),
                DtpAction::ToggleCropMode => self.toggle_crop_mode(),
                DtpAction::AddTableRow => self.table_add_row(),
                DtpAction::DelTableRow => self.table_remove_row(),
                DtpAction::AddTableCol => self.table_add_col(),
                DtpAction::DelTableCol => self.table_remove_col(),
                _ => {}
            }
        }

        // Draw Active Smart Guides & Magnetic Snapping Feedback Lines
        for &sx_doc in &self.active_snap_lines_x {
            let s_pt = self.viewport.doc_to_screen(egui::pos2(sx_doc, 0.0_f32));
            painter.line_segment(
                [
                    egui::pos2(s_pt.x, canvas_rect.top()),
                    egui::pos2(s_pt.x, canvas_rect.bottom()),
                ],
                egui::Stroke::new(1.2_f32, pal.snap_line),
            );
            painter.circle_filled(
                egui::pos2(s_pt.x, page_screen_rect.top()),
                3.0_f32,
                pal.snap_line,
            );
            painter.circle_filled(
                egui::pos2(s_pt.x, page_screen_rect.bottom()),
                3.0_f32,
                pal.snap_line,
            );
        }
        for &sy_doc in &self.active_snap_lines_y {
            let s_pt = self.viewport.doc_to_screen(egui::pos2(0.0_f32, sy_doc));
            painter.line_segment(
                [
                    egui::pos2(canvas_rect.left(), s_pt.y),
                    egui::pos2(canvas_rect.right(), s_pt.y),
                ],
                egui::Stroke::new(1.2_f32, pal.snap_line),
            );
            painter.circle_filled(
                egui::pos2(page_screen_rect.left(), s_pt.y),
                3.0_f32,
                pal.snap_line,
            );
            painter.circle_filled(
                egui::pos2(page_screen_rect.right(), s_pt.y),
                3.0_f32,
                pal.snap_line,
            );
        }

        if self.show_rulers {
            let ruler_thickness = 20.0_f32;
            let corner_rect = egui::Rect::from_min_size(
                canvas_rect.min,
                egui::vec2(ruler_thickness, ruler_thickness),
            );
            let top_ruler_rect = egui::Rect::from_min_max(
                egui::pos2(canvas_rect.min.x + ruler_thickness, canvas_rect.min.y),
                egui::pos2(canvas_rect.max.x, canvas_rect.min.y + ruler_thickness),
            );
            let left_ruler_rect = egui::Rect::from_min_max(
                egui::pos2(canvas_rect.min.x, canvas_rect.min.y + ruler_thickness),
                egui::pos2(canvas_rect.min.x + ruler_thickness, canvas_rect.max.y),
            );

            // Background fills. The paper-border token gives the ruler a crisp edge against both
            // the light and dark pasteboard instead of blending into it.
            painter.rect_filled(top_ruler_rect, 0.0_f32, pal.ruler_bg);
            painter.line_segment(
                [top_ruler_rect.left_bottom(), top_ruler_rect.right_bottom()],
                egui::Stroke::new(1.0_f32, pal.paper_border),
            );

            painter.rect_filled(left_ruler_rect, 0.0_f32, pal.ruler_bg);
            painter.line_segment(
                [left_ruler_rect.right_top(), left_ruler_rect.right_bottom()],
                egui::Stroke::new(1.0_f32, pal.paper_border),
            );

            // Corner junction square with unit indicator (acts as the unit-cycle button)
            painter.rect_filled(corner_rect, 0.0_f32, pal.surface);
            painter.rect_stroke(
                corner_rect,
                0.0_f32,
                egui::Stroke::new(1.0_f32, pal.paper_border),
            );

            let unit_label = match self.doc.unit_system {
                UnitSystem::Inches => "in",
                UnitSystem::Millimeters => "mm",
                UnitSystem::Points => "pt",
            };
            painter.text(
                corner_rect.center(),
                egui::Align2::CENTER_CENTER,
                unit_label,
                egui::FontId::monospace(TYPE_CAPTION),
                pal.accent,
            );

            // Clicking corner unit button cycles unit system!
            if response.clicked() {
                if let Some(pos) = response.hover_pos() {
                    if corner_rect.contains(pos) {
                        self.doc.unit_system = match self.doc.unit_system {
                            UnitSystem::Inches => UnitSystem::Millimeters,
                            UnitSystem::Millimeters => UnitSystem::Points,
                            UnitSystem::Points => UnitSystem::Inches,
                        };
                        self.notify(format!(
                            "Ruler Unit Switched To: {:?}",
                            self.doc.unit_system
                        ));
                    }
                }
            }

            let doc_zero_screen = self.viewport.doc_to_screen(egui::pos2(0.0_f32, 0.0_f32));

            // Determine measuring marks step and subdivisions
            let (major_step_pt, sub_divisions, unit_factor) = match self.doc.unit_system {
                UnitSystem::Inches => {
                    let step = if self.viewport.zoom >= 0.5 {
                        72.0
                    } else if self.viewport.zoom >= 0.25 {
                        144.0
                    } else {
                        360.0
                    };
                    let subs = if self.viewport.zoom >= 1.4 {
                        8
                    } else if self.viewport.zoom >= 0.7 {
                        4
                    } else if self.viewport.zoom >= 0.35 {
                        2
                    } else {
                        1
                    };
                    (step, subs, POINTS_PER_INCH)
                }
                UnitSystem::Millimeters => {
                    let step = if self.viewport.zoom >= 0.6 {
                        10.0 * POINTS_PER_MM
                    } else if self.viewport.zoom >= 0.3 {
                        20.0 * POINTS_PER_MM
                    } else {
                        50.0 * POINTS_PER_MM
                    };
                    let subs = if self.viewport.zoom >= 1.4 {
                        10
                    } else if self.viewport.zoom >= 0.7 {
                        5
                    } else if self.viewport.zoom >= 0.35 {
                        2
                    } else {
                        1
                    };
                    (step, subs, POINTS_PER_MM)
                }
                UnitSystem::Points => {
                    let step = if self.viewport.zoom >= 1.4 {
                        36.0
                    } else if self.viewport.zoom >= 0.6 {
                        72.0
                    } else if self.viewport.zoom >= 0.3 {
                        144.0
                    } else {
                        288.0
                    };
                    let subs = if self.viewport.zoom >= 0.9 { 4 } else { 2 };
                    (step, subs, 1.0_f32)
                }
            };

            // 1. Draw Top Horizontal Ruler Measuring Marks & Numbers
            let doc_x_min = (top_ruler_rect.left() - doc_zero_screen.x) / self.viewport.zoom;
            let doc_x_max = (top_ruler_rect.right() - doc_zero_screen.x) / self.viewport.zoom;
            let start_major_x = (doc_x_min / major_step_pt).floor() * major_step_pt;

            let mut cur_major_x = start_major_x;
            while cur_major_x <= doc_x_max + major_step_pt {
                let sx = doc_zero_screen.x + cur_major_x * self.viewport.zoom;
                if sx >= top_ruler_rect.left() && sx <= top_ruler_rect.right() {
                    // Major tick: stronger text ink keeps the measuring marks readable on both
                    // ruler backgrounds; subdivisions stay lighter.
                    painter.line_segment(
                        [
                            egui::pos2(sx, top_ruler_rect.bottom() - 11.0_f32),
                            egui::pos2(sx, top_ruler_rect.bottom()),
                        ],
                        egui::Stroke::new(1.0_f32, pal.text_muted),
                    );

                    let val = (cur_major_x / unit_factor).round() as i32;
                    painter.text(
                        egui::pos2(sx + 2.5_f32, top_ruler_rect.top() + 1.0_f32),
                        egui::Align2::LEFT_TOP,
                        format!("{}", val),
                        egui::FontId::monospace(TYPE_CAPTION),
                        pal.text_muted,
                    );
                }

                // Subdivisions
                if sub_divisions > 1 {
                    let sub_step = major_step_pt / sub_divisions as f32;
                    for s in 1..sub_divisions {
                        let sub_x = cur_major_x + s as f32 * sub_step;
                        let sub_sx = doc_zero_screen.x + sub_x * self.viewport.zoom;
                        if sub_sx >= top_ruler_rect.left() && sub_sx <= top_ruler_rect.right() {
                            let tick_h = if sub_divisions % 2 == 0 && s == sub_divisions / 2 {
                                7.0_f32
                            } else if sub_divisions % 4 == 0
                                && (s == sub_divisions / 4 || s == sub_divisions * 3 / 4)
                            {
                                4.5_f32
                            } else {
                                2.5_f32
                            };
                            painter.line_segment(
                                [
                                    egui::pos2(sub_sx, top_ruler_rect.bottom() - tick_h),
                                    egui::pos2(sub_sx, top_ruler_rect.bottom()),
                                ],
                                egui::Stroke::new(0.5_f32, pal.ruler_tick),
                            );
                        }
                    }
                }
                cur_major_x += major_step_pt;
            }

            // 2. Draw Left Vertical Ruler Measuring Marks & Numbers
            let doc_y_min = (left_ruler_rect.top() - doc_zero_screen.y) / self.viewport.zoom;
            let doc_y_max = (left_ruler_rect.bottom() - doc_zero_screen.y) / self.viewport.zoom;
            let start_major_y = (doc_y_min / major_step_pt).floor() * major_step_pt;

            let mut cur_major_y = start_major_y;
            while cur_major_y <= doc_y_max + major_step_pt {
                let sy = doc_zero_screen.y + cur_major_y * self.viewport.zoom;
                if sy >= left_ruler_rect.top() && sy <= left_ruler_rect.bottom() {
                    // Major tick (same stronger ink as the top ruler)
                    painter.line_segment(
                        [
                            egui::pos2(left_ruler_rect.right() - 11.0_f32, sy),
                            egui::pos2(left_ruler_rect.right(), sy),
                        ],
                        egui::Stroke::new(1.0_f32, pal.text_muted),
                    );

                    let val = (cur_major_y / unit_factor).round() as i32;
                    painter.text(
                        egui::pos2(left_ruler_rect.left() + 2.0_f32, sy - 1.0_f32),
                        egui::Align2::LEFT_BOTTOM,
                        format!("{}", val),
                        // Compact data label: 4-digit values still fit the 20px vertical band.
                        egui::FontId::monospace(9.0_f32),
                        pal.text_muted,
                    );
                }

                // Subdivisions
                if sub_divisions > 1 {
                    let sub_step = major_step_pt / sub_divisions as f32;
                    for s in 1..sub_divisions {
                        let sub_y = cur_major_y + s as f32 * sub_step;
                        let sub_sy = doc_zero_screen.y + sub_y * self.viewport.zoom;
                        if sub_sy >= left_ruler_rect.top() && sub_sy <= left_ruler_rect.bottom() {
                            let tick_w = if sub_divisions % 2 == 0 && s == sub_divisions / 2 {
                                7.0_f32
                            } else if sub_divisions % 4 == 0
                                && (s == sub_divisions / 4 || s == sub_divisions * 3 / 4)
                            {
                                4.5_f32
                            } else {
                                2.5_f32
                            };
                            painter.line_segment(
                                [
                                    egui::pos2(left_ruler_rect.right() - tick_w, sub_sy),
                                    egui::pos2(left_ruler_rect.right(), sub_sy),
                                ],
                                egui::Stroke::new(0.5_f32, pal.ruler_tick),
                            );
                        }
                    }
                }
                cur_major_y += major_step_pt;
            }

            // Real-time cursor tracking indicator marks on rulers
            if let Some(mouse) = ui.input(|i| i.pointer.hover_pos()) {
                if canvas_rect.contains(mouse) {
                    let tx = mouse.x.clamp(top_ruler_rect.left(), top_ruler_rect.right());
                    let tri_top = vec![
                        egui::pos2(tx - 3.5_f32, top_ruler_rect.bottom()),
                        egui::pos2(tx + 3.5_f32, top_ruler_rect.bottom()),
                        egui::pos2(tx, top_ruler_rect.bottom() - 4.5_f32),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        tri_top,
                        pal.accent,
                        egui::Stroke::NONE,
                    ));
                    painter.line_segment(
                        [
                            egui::pos2(tx, top_ruler_rect.top()),
                            egui::pos2(tx, top_ruler_rect.bottom()),
                        ],
                        egui::Stroke::new(1.0_f32, pal.accent),
                    );

                    let ty = mouse
                        .y
                        .clamp(left_ruler_rect.top(), left_ruler_rect.bottom());
                    let tri_left = vec![
                        egui::pos2(left_ruler_rect.right(), ty - 3.5_f32),
                        egui::pos2(left_ruler_rect.right(), ty + 3.5_f32),
                        egui::pos2(left_ruler_rect.right() - 4.5_f32, ty),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        tri_left,
                        pal.accent,
                        egui::Stroke::NONE,
                    ));
                    painter.line_segment(
                        [
                            egui::pos2(left_ruler_rect.left(), ty),
                            egui::pos2(left_ruler_rect.right(), ty),
                        ],
                        egui::Stroke::new(1.0_f32, pal.accent),
                    );
                }
            }

            // Drag out new guideline from rulers. The PRESS ORIGIN decides whether this is a ruler
            // drag, so a fast drag that leaves the 20px ruler band before egui reports drag_started
            // still creates a guide instead of falling through to the canvas selection logic.
            if response.drag_started() {
                let ruler_press = ui
                    .input(|i| i.pointer.press_origin())
                    .or_else(|| response.hover_pos());
                if let Some(pos) = ruler_press {
                    if top_ruler_rect.contains(pos) {
                        self.dragging_new_guide = Some(GuideOrientation::Horizontal);
                    } else if left_ruler_rect.contains(pos) {
                        self.dragging_new_guide = Some(GuideOrientation::Vertical);
                    }
                }
            }
        }

        // New guideline preview + commit (kept outside the show_rulers block so toggling rulers
        // mid-drag cannot leave `dragging_new_guide` stuck).
        if let Some(orient) = self.dragging_new_guide {
            match orient {
                GuideOrientation::Horizontal => {
                    let y = snap_guide_position(
                        self.mouse_doc_pos.y,
                        true,
                        self.viewport.zoom,
                        &self.studio_settings,
                        &self.doc,
                        page_dim,
                    );
                    let s_y = self.viewport.doc_to_screen(egui::pos2(0.0_f32, y)).y;
                    painter.line_segment(
                        [
                            egui::pos2(canvas_rect.left(), s_y),
                            egui::pos2(canvas_rect.right(), s_y),
                        ],
                        egui::Stroke::new(1.2_f32, pal.user_guide),
                    );
                }
                GuideOrientation::Vertical => {
                    let x = snap_guide_position(
                        self.mouse_doc_pos.x,
                        false,
                        self.viewport.zoom,
                        &self.studio_settings,
                        &self.doc,
                        page_dim,
                    );
                    let s_x = self.viewport.doc_to_screen(egui::pos2(x, 0.0_f32)).x;
                    painter.line_segment(
                        [
                            egui::pos2(s_x, canvas_rect.top()),
                            egui::pos2(s_x, canvas_rect.bottom()),
                        ],
                        egui::Stroke::new(1.2_f32, pal.user_guide),
                    );
                }
            }

            if response.drag_stopped() {
                self.snapshot_for_undo();
                match orient {
                    GuideOrientation::Horizontal => {
                        let y = snap_guide_position(
                            self.mouse_doc_pos.y,
                            true,
                            self.viewport.zoom,
                            &self.studio_settings,
                            &self.doc,
                            page_dim,
                        );
                        self.doc.user_guides.push(UserGuideLine {
                            orientation: GuideOrientation::Horizontal,
                            position_pt: y,
                        });
                        self.notify(format!(
                            "Added Horizontal Guide at {:.2} in",
                            y / POINTS_PER_INCH
                        ));
                    }
                    GuideOrientation::Vertical => {
                        let x = snap_guide_position(
                            self.mouse_doc_pos.x,
                            false,
                            self.viewport.zoom,
                            &self.studio_settings,
                            &self.doc,
                            page_dim,
                        );
                        self.doc.user_guides.push(UserGuideLine {
                            orientation: GuideOrientation::Vertical,
                            position_pt: x,
                        });
                        self.notify(format!(
                            "Added Vertical Guide at {:.2} in",
                            x / POINTS_PER_INCH
                        ));
                    }
                }
                self.dragging_new_guide = None;
            }
        }

        // GIMP-Style Eyedropper / Color Picker Tool Interaction
        if self.active_tool == ToolKind::Eyedropper {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);

            let pointer_pos = response.hover_pos();
            let in_canvas = response.hovered()
                && pointer_pos
                    .map(|p| canvas_rect.contains(p) && !in_ruler_zone)
                    .unwrap_or(false);

            if in_canvas {
                if let Some(hover) = pointer_pos {
                    let doc_pt = self.viewport.screen_to_doc(hover);
                    let (sample_c, sample_name) = self.sample_color_at_doc_pt(doc_pt);
                    let c_egui = egui::Color32::from_rgba_premultiplied(
                        sample_c[0],
                        sample_c[1],
                        sample_c[2],
                        sample_c[3],
                    );
                    let hex = format!("#{:02X}{:02X}{:02X}", sample_c[0], sample_c[1], sample_c[2]);

                    // High-visibility precision visual crosshair reticle drawn on canvas directly under cursor
                    let ch_len = 12.0_f32;
                    painter.line_segment(
                        [
                            egui::pos2(hover.x - ch_len, hover.y),
                            egui::pos2(hover.x + ch_len, hover.y),
                        ],
                        egui::Stroke::new(2.0_f32, egui::Color32::BLACK),
                    );
                    painter.line_segment(
                        [
                            egui::pos2(hover.x, hover.y - ch_len),
                            egui::pos2(hover.x, hover.y + ch_len),
                        ],
                        egui::Stroke::new(2.0_f32, egui::Color32::BLACK),
                    );
                    painter.line_segment(
                        [
                            egui::pos2(hover.x - ch_len + 1.0, hover.y),
                            egui::pos2(hover.x + ch_len - 1.0, hover.y),
                        ],
                        egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                    );
                    painter.line_segment(
                        [
                            egui::pos2(hover.x, hover.y - ch_len + 1.0),
                            egui::pos2(hover.x, hover.y + ch_len - 1.0),
                        ],
                        egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                    );
                    painter.circle_stroke(
                        hover,
                        5.0_f32,
                        egui::Stroke::new(1.2_f32, egui::Color32::WHITE),
                    );
                    painter.circle_stroke(
                        hover,
                        6.0_f32,
                        egui::Stroke::new(0.8_f32, egui::Color32::BLACK),
                    );

                    // Floating color preview magnifier badge next to crosshair cursor
                    let badge_pos = hover + egui::vec2(18.0_f32, 18.0_f32);
                    let badge_rect =
                        egui::Rect::from_min_size(badge_pos, egui::vec2(220.0_f32, 48.0_f32));
                    // Use the shared card surface + soft shadow so the picker reads as a floating
                    // tool panel in both light and dark modes.
                    let badge_shadow = badge_rect
                        .translate(egui::vec2(0.0_f32, 2.0_f32))
                        .expand(1.5_f32);
                    painter.rect_filled(
                        badge_shadow,
                        RADIUS_MD,
                        egui::Color32::from_black_alpha(if self.dark_mode { 110 } else { 38 }),
                    );
                    painter.rect_filled(badge_rect, RADIUS_MD, pal.surface);
                    painter.rect_stroke(
                        badge_rect,
                        RADIUS_MD,
                        egui::Stroke::new(1.0_f32, pal.border),
                    );

                    // Live Color Swatch Square
                    let swatch_rect = egui::Rect::from_min_size(
                        badge_pos + egui::vec2(8.0, 8.0),
                        egui::vec2(32.0, 32.0),
                    );
                    // Soft keyline + adaptive muted ring keep the sample visible whether it matches
                    // the surface (white on light, black on dark) or any other color.
                    let swatch_shadow = swatch_rect
                        .translate(egui::vec2(0.0_f32, 1.0_f32))
                        .expand(1.0_f32);
                    painter.rect_filled(
                        swatch_shadow,
                        RADIUS_SM,
                        egui::Color32::from_black_alpha(if self.dark_mode { 120 } else { 45 }),
                    );
                    painter.rect_filled(swatch_rect, RADIUS_SM, c_egui);
                    painter.rect_stroke(
                        swatch_rect,
                        RADIUS_SM,
                        egui::Stroke::new(1.0_f32, pal.text_muted),
                    );

                    // Color HEX & Origin / Target label
                    painter.text(
                        badge_pos + egui::vec2(48.0, 6.0),
                        egui::Align2::LEFT_TOP,
                        hex.clone(),
                        egui::FontId::monospace(13.5_f32),
                        pal.text_main,
                    );
                    let tip = match self.eyedropper_target {
                        Some(EyedropperTarget::TextColor) => "Click: Set Text Color",
                        Some(EyedropperTarget::TextOutline) => "Click: Set Text Outline",
                        Some(EyedropperTarget::Fill) => "Click: Set Fill Color",
                        Some(EyedropperTarget::Outline) => "Click: Set Border Color",
                        None => {
                            if sample_name.is_empty() {
                                "Left: Pick Fill | Right: Pick Outline"
                            } else {
                                &sample_name
                            }
                        }
                    };
                    let short_tip: String = tip.chars().take(24).collect();
                    painter.text(
                        badge_pos + egui::vec2(48.0, 24.0),
                        egui::Align2::LEFT_TOP,
                        &short_tip,
                        egui::FontId::proportional(TYPE_CAPTION),
                        pal.text_muted,
                    );

                    // Click detection: strictly on canvas click, preventing button-click leak from outside
                    if (response.clicked() || response.secondary_clicked())
                        && !facing_press_started
                        && !facing_hover
                    {
                        let is_outline =
                            response.secondary_clicked() || ui.input(|i| i.modifiers.shift);
                        self.apply_eyedropper_color(sample_c, is_outline);
                        ui.ctx().request_repaint();
                    }
                }
            }
        }

        // The release frame has now consumed any facing-page click; forget the press origin so a
        // later click on the active page behaves normally.
        if !ui.input(|i| i.pointer.primary_down()) {
            self.facing_press_origin = None;
        }
    }
}

// ============================================================================
// 7b. CANVAS STATE HELPERS (lock/group/editor/crop coherence)
// ============================================================================

impl OxidePublisherApp {
    fn layer_visible_by_id(&self, layer_id: u8) -> bool {
        self.doc
            .layers
            .iter()
            .find(|l| l.id == layer_id)
            .map(|l| l.visible)
            .unwrap_or(true)
    }

    fn layer_locked_by_id(&self, layer_id: u8) -> bool {
        self.doc
            .layers
            .iter()
            .find(|l| l.id == layer_id)
            .map(|l| l.locked)
            .unwrap_or(false)
    }

    /// An element may be selected/dragged/resized/cropped only when it is visible,
    /// not object-locked, on a visible layer and on an unlocked layer.
    fn elem_editable(&self, elem: &LayoutElement) -> bool {
        elem.visible
            && !elem.locked
            && self.layer_visible_by_id(elem.layer_id)
            && !self.layer_locked_by_id(elem.layer_id)
    }

    fn exit_crop_mode(&mut self) {
        self.is_crop_mode = false;
        self.active_crop_handle = None;
        self.crop_initial_full_rect = None;
    }

    pub(crate) fn clear_inline_editors(&mut self) {
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.just_started_text_edit = false;
        self.just_started_table_edit = false;
        // v1.6: an inline-editor selection is only valid while its text editor is active.
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = None;
        self.text_edit_undo_pending = None;
        self.text_edit_preferred_frame = None;
        self.text_edit_seed_fresh = false;
    }

    /// Keep modal canvas state coherent before painting/interacting:
    /// * drop editors whose element vanished or changed type, and never keep two editors alive
    /// * drop crop mode when the selection is not an editable PictureFrame
    /// * drop stale guide indices and clear a guide selection once elements are selected
    fn reconcile_canvas_state(&mut self) {
        // Inline editors: validate targets against the current page/master.
        {
            let (text_ok, table_ok, selection_ok) = {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                let text_ok = self
                    .editing_text_id
                    .and_then(|id| page.elements.get(&id))
                    .map(|e| matches!(e.payload, ElementPayload::TextFrame { .. }))
                    .unwrap_or(false);
                let table_ok = self
                    .editing_table_cell
                    .map(|(id, r, c)| {
                        page.elements
                            .get(&id)
                            .map(|e| match &e.payload {
                                ElementPayload::Table { rows, cols, .. } => r < *rows && c < *cols,
                                _ => false,
                            })
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                // v1.6: a text selection stays valid while its frame is the primary selection,
                // even after the inline editor ends (so Inspector character-style actions can be
                // clicked); offsets must still fall on UTF-8 boundaries inside the current text.
                let selection_ok = match self.text_edit_selection {
                    Some(sel)
                        if sel.start < sel.end
                            && (self.editing_text_id == Some(sel.element_id)
                                || self.selected_id == Some(sel.element_id)) =>
                    {
                        page.elements
                            .get(&sel.element_id)
                            .map(|e| match &e.payload {
                                ElementPayload::TextFrame { text, .. } => {
                                    sel.end <= text.len()
                                        && text.is_char_boundary(sel.start)
                                        && text.is_char_boundary(sel.end)
                                }
                                _ => false,
                            })
                            .unwrap_or(false)
                    }
                    _ => false,
                };
                (text_ok, table_ok, selection_ok)
            };
            if !text_ok {
                self.editing_text_id = None;
                self.just_started_text_edit = false;
                self.text_edit_undo_pending = None;
                self.text_edit_preferred_frame = None;
                self.text_edit_seed_fresh = false;
            }
            if !table_ok {
                self.editing_table_cell = None;
                self.just_started_table_edit = false;
            }
            // Starting a text edit (canvas double-click or an app "insert text" action) always
            // begins with no active inline selection.
            if !selection_ok || self.just_started_text_edit {
                self.text_edit_selection = None;
            }
            if self.editing_text_id.is_some() && self.editing_table_cell.is_some() {
                let text_matches_selection = self.editing_text_id == self.selected_id;
                let table_matches_selection =
                    self.editing_table_cell.map(|(t, _, _)| t) == self.selected_id;
                if table_matches_selection && !text_matches_selection {
                    self.editing_text_id = None;
                    self.just_started_text_edit = false;
                    self.text_edit_undo_pending = None;
                    self.text_edit_preferred_frame = None;
                    self.text_edit_seed_fresh = false;
                } else {
                    self.editing_table_cell = None;
                    self.just_started_table_edit = false;
                }
            }
        }

        // Crop mode only makes sense for an editable PictureFrame selected on the active page.
        if self.is_crop_mode {
            let valid = {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                self.selected_id
                    .and_then(|id| page.elements.get(&id))
                    .map(|e| {
                        matches!(e.payload, ElementPayload::PictureFrame { .. })
                            && e.visible
                            && !e.locked
                            && self.layer_visible_by_id(e.layer_id)
                            && !self.layer_locked_by_id(e.layer_id)
                    })
                    .unwrap_or(false)
            };
            if !valid {
                self.exit_crop_mode();
            }
        }
        // Keep an in-flight crop drag consistent even if crop mode itself is toggled off mid-drag;
        // it is cleared when the drag stops (or via Escape).
        if self.active_crop_handle.is_some() && !self.is_crop_mode && self.active_drag.is_none() {
            self.active_crop_handle = None;
            self.crop_initial_full_rect = None;
        }

        // Guide state sanity.
        if let Some(idx) = self.selected_user_guide {
            if idx >= self.doc.user_guides.len() {
                self.selected_user_guide = None;
            }
        }
        if let Some(idx) = self.dragging_user_guide {
            if idx >= self.doc.user_guides.len() {
                self.dragging_user_guide = None;
            }
        }
        // Element selection and guide selection are mutually exclusive; a guide left selected after
        // marquee/Ctrl+A/insert/double-click is stale and would steal Delete/Backspace.
        if (!self.selected_ids.is_empty() || self.selected_id.is_some())
            && self.selected_user_guide.is_some()
        {
            self.selected_user_guide = None;
        }

        // A drawing preview only makes sense while a creation tool is active; if the tool changed
        // mid-drag (keyboard shortcut), drop the stale preview so it can't spawn later.
        let creating_tool = matches!(
            self.active_tool,
            ToolKind::Rectangle
                | ToolKind::RoundedRect
                | ToolKind::Ellipse
                | ToolKind::Triangle
                | ToolKind::Diamond
                | ToolKind::Star
                | ToolKind::Hexagon
                | ToolKind::Octagon
                | ToolKind::Callout
                | ToolKind::Heart
                | ToolKind::Cloud
                | ToolKind::Line
                | ToolKind::Arrow
                | ToolKind::DimensionLine
                | ToolKind::TextFrame
                | ToolKind::Table
                | ToolKind::PictureFrame
        );
        if self.active_draw.is_some() && !creating_tool {
            self.active_draw = None;
        }
    }

    /// Hit test an element in document space. Thin line/arrow elements get a screen-space
    /// click tolerance so they remain easy to select (they are stored as 2pt-thick rotated rects).
    fn elem_hit_by_doc_pt(&self, elem: &LayoutElement, doc_pos: egui::Pos2) -> bool {
        if elem.contains_doc_pt(doc_pos) {
            return true;
        }
        if let ElementPayload::Shape { kind, .. } = &elem.payload {
            if is_line_like_shape(kind) {
                let r = elem.rect();
                let c = r.center();
                let rot = elem.rotation_deg;
                let (p0, p1) = if matches!(kind, ShapeKind::DimensionLine) {
                    (
                        rotate_point_about(c, egui::pos2(r.left(), c.y), rot),
                        rotate_point_about(c, egui::pos2(r.right(), c.y), rot),
                    )
                } else {
                    (
                        rotate_point_about(c, r.left_top(), rot),
                        rotate_point_about(c, r.right_bottom(), rot),
                    )
                };
                let tol = (9.0_f32 / self.viewport.zoom.max(0.05_f32)).clamp(4.0_f32, 16.0_f32);
                return distance_point_to_segment(doc_pos, p0, p1) <= tol;
            }
        }
        false
    }

    /// Topmost editable element under a document point (reverse z-order, same order as painting).
    /// Visible, editable objects under a document point in paint order (topmost first). With
    /// Auto-select inside groups off, each group contributes only its topmost hit member so
    /// Alt+click cycles groups/objects as units; with it on, every hit member is a candidate.
    fn overlapping_selection_candidates(&self, doc_pos: egui::Pos2) -> Vec<ElementId> {
        let page = self.current_canvas_page();
        let auto = self.studio_settings.auto_select_inside_groups;
        let mut seen_groups = std::collections::HashSet::new();
        let mut candidates = Vec::new();
        for (&id, elem) in page.elements.iter().rev() {
            if !(self.elem_editable(elem) && self.elem_hit_by_doc_pt(elem, doc_pos)) {
                continue;
            }
            if !auto {
                if let Some(&gid) = self.doc.element_groups.get(&id) {
                    if !seen_groups.insert(gid) {
                        continue;
                    }
                }
            }
            candidates.push(id);
        }
        candidates
    }

    /// Identity used when matching the current selection against overlap candidates.
    fn overlap_selection_key(&self, id: ElementId) -> (Option<u64>, ElementId) {
        if self.studio_settings.auto_select_inside_groups {
            (None, id)
        } else {
            (self.doc.element_groups.get(&id).copied(), id)
        }
    }

    /// Next object under `doc_pos` for Alt+click cycling: `(target, 1-based position, total)`.
    /// Starts at the topmost candidate when nothing matching is selected, otherwise moves to the
    /// object beneath the current selection and wraps around.
    fn alt_cycle_target(&self, doc_pos: egui::Pos2) -> Option<(ElementId, usize, usize)> {
        let candidates = self.overlapping_selection_candidates(doc_pos);
        if candidates.is_empty() {
            return None;
        }
        let current_key = self.selected_id.map(|id| self.overlap_selection_key(id));
        let current_index = current_key.and_then(|key| {
            candidates
                .iter()
                .position(|&id| self.overlap_selection_key(id) == key)
        });
        let next = next_overlap_index(candidates.len(), current_index)?;
        Some((candidates[next], next + 1, candidates.len()))
    }

    /// Select an Alt+click candidate, preserving whole groups unless Auto-select inside groups is
    /// enabled (then a grouped member is selected leaf-only for property editing).
    fn select_overlap_candidate(&mut self, id: ElementId) {
        self.clear_inline_editors();
        self.active_drag = None;
        self.active_crop_handle = None;
        self.crop_initial_full_rect = None;
        self.selected_user_guide = None;
        if self.studio_settings.auto_select_inside_groups
            && self.doc.element_groups.contains_key(&id)
        {
            self.select_leaf_single(Some(id));
        } else {
            self.select_single(Some(id));
        }
    }

    fn editable_element_at(&self, doc_pos: egui::Pos2) -> Option<(ElementId, egui::Rect, f32)> {
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        };
        for (&id, elem) in page.elements.iter().rev() {
            if self.elem_editable(elem) && self.elem_hit_by_doc_pt(elem, doc_pos) {
                return Some((id, elem.rect(), elem.rotation_deg));
            }
        }
        None
    }

    /// Any visible element under a document point (editable or locked). Objects/handles take
    /// priority over user guidelines; guides are only hovered/clicked/dragged over empty canvas.
    fn any_visible_element_at(&self, doc_pos: egui::Pos2) -> bool {
        self.top_visible_element_at(doc_pos).is_some()
    }

    /// Topmost visible element under a document point (reverse paint order), editable or locked.
    fn top_visible_element_at(&self, doc_pos: egui::Pos2) -> Option<ElementId> {
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.iter().rev().find_map(|(&id, elem)| {
            (elem.visible
                && self.layer_visible_by_id(elem.layer_id)
                && self.elem_hit_by_doc_pt(elem, doc_pos))
            .then_some(id)
        })
    }

    /// The current canvas page (normal page or master page), for read-only lookup.
    fn current_canvas_page(&self) -> &crate::model::DocumentPage {
        if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        }
    }

    /// Text-frame click zone under a document point:
    /// `Some((frame, true))` = editable, ungrouped text frame's text area;
    /// `Some((frame, false))` = its border band (select/move zone);
    /// `None` = not an editable text frame (or part of a group, which keeps group behavior).
    fn editable_text_frame_zone_at(&self, doc_pos: egui::Pos2) -> Option<(ElementId, bool)> {
        let id = self.top_visible_element_at(doc_pos)?;
        let elem = self.current_canvas_page().elements.get(&id)?;
        if !matches!(elem.payload, ElementPayload::TextFrame { .. }) || !self.elem_editable(elem) {
            return None;
        }
        if self.doc.element_groups.contains_key(&id) {
            return None;
        }
        let local = element_local_point(elem, doc_pos);
        let interior =
            point_in_text_frame_interior(local, elem.width, elem.height, self.viewport.zoom);
        Some((id, interior))
    }

    /// Map a click inside a text frame to a raw byte offset in the story head's text.
    fn text_frame_click_offset(
        &self,
        frame_id: ElementId,
        doc_pos: egui::Pos2,
        ctx: &egui::Context,
    ) -> Option<usize> {
        let page = self.current_canvas_page();
        let elem = page.elements.get(&frame_id)?;
        if !matches!(elem.payload, ElementPayload::TextFrame { .. }) {
            return None;
        }
        let local = element_local_point(elem, doc_pos);
        let measurer = EguiRichTextMeasurer {
            ctx,
            valid_font_families: &self.valid_font_families,
            zoom: self.viewport.zoom,
        };
        crate::text_story::story_offset_at_point_in_document(
            &self.doc,
            self.doc.active_page_idx,
            frame_id,
            local.x,
            local.y,
            &measurer,
        )
    }

    /// Safe fallback when exact click mapping is unavailable: story end for non-empty stories,
    /// start for empty stories (matches the old double-click behavior without crashing).
    fn fallback_text_edit_offset(&self, frame_id: ElementId) -> usize {
        let scope = crate::text_story::StoryScope::new(&self.doc);
        let (head, _chain) = scope.chain(frame_id);
        scope
            .element(head)
            .and_then(|elem| match &elem.payload {
                ElementPayload::TextFrame { text, .. } => Some(text.len()),
                _ => None,
            })
            .unwrap_or(0)
    }

    /// Text-frame select/move border under a document point: either the border band inside an
    /// ungrouped editable text frame (border is inside, text area is interior), or—when no visible
    /// element is under the point—the band just outside such a frame's edge. Returns `None` for
    /// interior text-area hits, grouped/locked/hidden frames, crop mode, and non-text elements.
    fn text_frame_border_at(&self, doc_pos: egui::Pos2) -> Option<ElementId> {
        if self.is_crop_mode {
            return None;
        }
        if let Some((id, interior)) = self.editable_text_frame_zone_at(doc_pos) {
            return (!interior).then_some(id);
        }
        // A visible non-text element (or a locked/grouped text frame) under the point keeps its
        // normal selection/context behavior; only truly empty canvas can match the outside band.
        if self.top_visible_element_at(doc_pos).is_some() {
            return None;
        }
        let page = self.current_canvas_page();
        let zoom = if self.viewport.zoom.is_finite() && self.viewport.zoom > 0.01_f32 {
            self.viewport.zoom
        } else {
            1.0_f32
        };
        let band = (TEXT_FRAME_OUTSIDE_BAND_PX / zoom).max(0.0_f32);
        for (&id, elem) in page.elements.iter().rev() {
            if !matches!(elem.payload, ElementPayload::TextFrame { .. })
                || !elem.visible
                || !self.elem_editable(elem)
                || self.doc.element_groups.contains_key(&id)
            {
                continue;
            }
            let local = element_local_point(elem, doc_pos);
            if local.x >= -band
                && local.x <= elem.width + band
                && local.y >= -band
                && local.y <= elem.height + band
            {
                return Some(id);
            }
        }
        None
    }

    /// Unmodified single click inside an editable, ungrouped text frame's text area: returns the
    /// frame and caret offset to start editing. Clicks on the border band, with Shift/Ctrl, in crop
    /// mode, or inside the currently edited anchor frame (handled by the inline TextEdit) do not
    /// start an edit here.
    fn single_click_text_edit_target(
        &self,
        doc_pos: egui::Pos2,
        ctx: &egui::Context,
    ) -> Option<(ElementId, usize)> {
        if self.is_crop_mode {
            return None;
        }
        let (frame_id, interior) = self.editable_text_frame_zone_at(doc_pos)?;
        if !interior {
            return None;
        }
        // A click inside the frame currently hosting the editor belongs to that TextEdit widget
        // (caret placement, drag-selection, double-click word selection).
        if self.editing_text_id.is_some() && self.text_edit_frame_id == Some(frame_id) {
            return None;
        }
        let raw_offset = self
            .text_frame_click_offset(frame_id, doc_pos, ctx)
            .unwrap_or_else(|| self.fallback_text_edit_offset(frame_id));
        Some((frame_id, raw_offset))
    }

    /// Start inline editing the story containing `clicked_frame` with the caret at `raw_offset`.
    /// Optionally takes the pre-edit undo snapshot. Ends any other inline editor/table edit and
    /// selects the story head (the element that owns the text/runs).
    fn begin_text_edit_at_frame_offset(
        &mut self,
        clicked_frame: ElementId,
        raw_offset: usize,
        take_snapshot: bool,
    ) {
        let (head, head_container) = {
            let scope = crate::text_story::StoryScope::new(&self.doc);
            let (head, _chain) = scope.chain(clicked_frame);
            (head, scope.container_of(head))
        };
        self.clear_inline_editors();
        // Defer the undo snapshot until the first real mutation so browsing frames with single
        // clicks does not fill the undo history with identical snapshots.
        self.text_edit_undo_pending = if take_snapshot {
            Some(self.doc.clone())
        } else {
            None
        };
        // A cross-page continuation lives on a different page than the story head. Inline editing
        // always edits the head's text/runs/style, and selection/inspector/character-style
        // actions all expect the edited head to be the primary selection on the active page.
        // Switch to the head's page when the story is on normal pages so editing a continuation
        // opens the shared story editor at its head page. (Master-page stories keep master mode.)
        if !self.doc.editing_master_page {
            if let Some(crate::text_story::StoryContainer::Page(page_index)) = head_container {
                if page_index < self.doc.pages.len() && page_index != self.doc.active_page_idx {
                    self.doc.active_page_idx = page_index;
                    self.scroll_to_page_idx = Some(page_index);
                    self.selected_page_indices.clear();
                    self.selected_page_indices.insert(page_index);
                    self.page_selection_anchor = Some(page_index);
                }
            }
        }
        // A clicked frame that is now off the active page (cross-page head switch) cannot host the
        // editor; let the caret resolver choose the active page's frame instead.
        self.text_edit_preferred_frame = self
            .current_canvas_page()
            .elements
            .contains_key(&clicked_frame)
            .then_some(clicked_frame);
        self.text_edit_seed_fresh = true;
        self.selected_user_guide = None;
        self.active_drag = None;
        self.active_crop_handle = None;
        self.crop_initial_full_rect = None;
        self.table_cell_selection = None;
        self.table_selection_dragging = false;
        self.select_single(Some(head));
        self.editing_table_cell = None;
        self.just_started_table_edit = false;
        self.editing_text_id = Some(head);
        self.just_started_text_edit = true;
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = Some(raw_offset);
        if head != clicked_frame {
            self.notify("Editing Threaded Story (Esc to finish)");
        } else {
            self.notify("Editing Text (Esc to finish)");
        }
    }

    /// Combined document-space bounding box of the current selection. With `editable_only` the
    /// union covers only elements the canvas may transform (locked/hidden members are ignored).
    /// Used by multi-selection handles and resize; a single selection keeps the existing
    /// per-element rotated handles.
    fn selection_bounds_doc(&self, editable_only: bool) -> Option<egui::Rect> {
        let elements = if self.doc.editing_master_page {
            &self.doc.master_page.elements
        } else {
            &self.doc.pages[self.doc.active_page_idx].elements
        };
        let mut bounds: Option<egui::Rect> = None;
        for id in &self.selected_ids {
            let Some(elem) = elements.get(id) else {
                continue;
            };
            if editable_only && !self.elem_editable(elem) {
                continue;
            }
            let r = elem.rotated_aabb();
            bounds = Some(match bounds {
                Some(existing) => existing.union(r),
                None => r,
            });
        }
        bounds
    }

    /// Hit-test the transform handles (and optionally the rotation stalk) of the selected editable
    /// element. In crop mode callers pass `include_stalk = false` because the eight bracket points
    /// are the crop handles.
    ///
    /// Multi-selection exposes one combined axis-aligned box with eight handles (no rotation
    /// stalk): dragging any handle scales every selected element together.
    fn selected_handle_at(
        &self,
        screen_pos: egui::Pos2,
        include_stalk: bool,
    ) -> Option<ResizeHandle> {
        if self.selected_ids.len() > 1 {
            // Crop brackets are single-picture only; don't expose multi handles while cropping.
            if !include_stalk {
                return None;
            }
            let bounds = self.selection_bounds_doc(true)?;
            let r = self.viewport.doc_rect_to_screen(bounds);
            let handles: [(ResizeHandle, egui::Pos2); 8] = [
                (ResizeHandle::TopLeft, r.left_top()),
                (ResizeHandle::TopCenter, r.center_top()),
                (ResizeHandle::TopRight, r.right_top()),
                (ResizeHandle::RightCenter, r.right_center()),
                (ResizeHandle::BottomRight, r.right_bottom()),
                (ResizeHandle::BottomCenter, r.center_bottom()),
                (ResizeHandle::BottomLeft, r.left_bottom()),
                (ResizeHandle::LeftCenter, r.left_center()),
            ];
            for (kind, pt) in handles {
                if (screen_pos - pt).length() < 14.0_f32 {
                    return Some(kind);
                }
            }
            return None;
        }
        let id = self.selected_id?;
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        };
        let elem = page.elements.get(&id)?;
        if !self.elem_editable(elem) {
            return None;
        }
        let r_screen = self.viewport.doc_rect_to_screen(elem.rect());
        let center = r_screen.center();
        let rad = elem.rotation_deg.to_radians();
        let rot_pt = |p: egui::Pos2| -> egui::Pos2 {
            let dx = p.x - center.x;
            let dy = p.y - center.y;
            egui::pos2(
                center.x + dx * rad.cos() - dy * rad.sin(),
                center.y + dx * rad.sin() + dy * rad.cos(),
            )
        };
        if include_stalk {
            let up_vec = egui::vec2(rad.sin(), -rad.cos());
            let stalk_tip = rot_pt(r_screen.center_top()) + up_vec * 36.0_f32;
            if (screen_pos - stalk_tip).length() < 14.0_f32 {
                return Some(ResizeHandle::RotateStalk);
            }
        }
        let handles: [(ResizeHandle, egui::Pos2); 8] = [
            (ResizeHandle::TopLeft, rot_pt(r_screen.left_top())),
            (ResizeHandle::TopCenter, rot_pt(r_screen.center_top())),
            (ResizeHandle::TopRight, rot_pt(r_screen.right_top())),
            (ResizeHandle::RightCenter, rot_pt(r_screen.right_center())),
            (ResizeHandle::BottomRight, rot_pt(r_screen.right_bottom())),
            (ResizeHandle::BottomCenter, rot_pt(r_screen.center_bottom())),
            (ResizeHandle::BottomLeft, rot_pt(r_screen.left_bottom())),
            (ResizeHandle::LeftCenter, rot_pt(r_screen.left_center())),
        ];
        for (kind, pt) in handles {
            if (screen_pos - pt).length() < 14.0_f32 {
                return Some(kind);
            }
        }
        None
    }

    /// True when the press point is on the currently selected element (body, transform handle or
    /// rotation stalk) and that element cannot be edited (locked or on a locked/hidden layer).
    /// Such presses are swallowed so dragging where a handle "would" be neither starts a marquee
    /// nor clears the selection.
    fn press_on_locked_selected(&self, screen_pos: egui::Pos2, doc_pos: egui::Pos2) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get(&id) else {
            return false;
        };
        if self.elem_editable(elem) {
            return false;
        }
        if self.elem_hit_by_doc_pt(elem, doc_pos) {
            return true;
        }
        let r_screen = self.viewport.doc_rect_to_screen(elem.rect());
        let center = r_screen.center();
        let rad = elem.rotation_deg.to_radians();
        let rot_pt = |p: egui::Pos2| -> egui::Pos2 {
            let dx = p.x - center.x;
            let dy = p.y - center.y;
            egui::pos2(
                center.x + dx * rad.cos() - dy * rad.sin(),
                center.y + dx * rad.sin() + dy * rad.cos(),
            )
        };
        let up_vec = egui::vec2(rad.sin(), -rad.cos());
        let stalk_tip = rot_pt(r_screen.center_top()) + up_vec * 36.0_f32;
        if (screen_pos - stalk_tip).length() < 14.0_f32 {
            return true;
        }
        let test_handles = [
            rot_pt(r_screen.left_top()),
            rot_pt(r_screen.center_top()),
            rot_pt(r_screen.right_top()),
            rot_pt(r_screen.right_center()),
            rot_pt(r_screen.right_bottom()),
            rot_pt(r_screen.center_bottom()),
            rot_pt(r_screen.left_bottom()),
            rot_pt(r_screen.left_center()),
        ];
        test_handles
            .iter()
            .any(|p| (screen_pos - *p).length() < 14.0_f32)
    }

    /// Ensure every selected element that belongs to a group drags together with all of the
    /// group's editable members on the active page (locked / layer-locked / hidden members are
    /// never added). Also repairs `selected_id` if it is not in the selection.
    fn expand_selected_group_for_canvas(&mut self) {
        let gids: Vec<u64> = self
            .selected_ids
            .iter()
            .filter_map(|id| self.doc.element_groups.get(id).copied())
            .collect();
        if !gids.is_empty() {
            let add: Vec<ElementId> = {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                self.doc
                    .element_groups
                    .iter()
                    .filter_map(|(&eid, &g)| {
                        if !gids.contains(&g) {
                            return None;
                        }
                        let e = page.elements.get(&eid)?;
                        if e.visible
                            && !e.locked
                            && self.layer_visible_by_id(e.layer_id)
                            && !self.layer_locked_by_id(e.layer_id)
                        {
                            Some(eid)
                        } else {
                            None
                        }
                    })
                    .collect()
            };
            for id in add {
                self.selected_ids.insert(id);
            }
        }
        if let Some(sid) = self.selected_id {
            if !self.selected_ids.contains(&sid) {
                self.selected_id = self.selected_ids.iter().next_back().copied();
            }
        }
    }

    /// After a Shift-click toggle: adding a group member adds the whole editable group; removing
    /// a group member removes the whole group, so a group is never left partially selected (which
    /// would let a subsequent drag tear the group apart).
    fn normalize_group_selection_after_toggle(&mut self, eid: ElementId) {
        if let Some(gid) = self.doc.element_groups.get(&eid).copied() {
            if self.selected_ids.contains(&eid) {
                self.expand_selected_group_for_canvas();
            } else {
                let members: Vec<ElementId> = self
                    .doc
                    .element_groups
                    .iter()
                    .filter(|(_, &g)| g == gid)
                    .map(|(&id, _)| id)
                    .collect();
                for m in members {
                    self.selected_ids.remove(&m);
                }
            }
        }
        if let Some(sid) = self.selected_id {
            if !self.selected_ids.contains(&sid) {
                self.selected_id = self.selected_ids.iter().next_back().copied();
            }
        } else if !self.selected_ids.is_empty() {
            self.selected_id = self.selected_ids.iter().next_back().copied();
        }
        if self.selected_ids.is_empty() {
            self.selected_id = None;
        }
    }
}

// ============================================================================
// 8. PURE CANVAS GEOMETRY / STATE HELPERS
// (kept free of egui context so they can be unit-tested without a window)
// ============================================================================

/// Minimum aperture size (in document points) that crop handles try to keep.
const CROP_MIN_SIZE_PT: f32 = 20.0_f32;
/// The renderer clamps a single crop side to this fraction, and the combined
/// crop of an axis to `MAX_TOTAL_CROP`. Crop drags enforce the same limits so
/// what is stored is exactly what the renderer uses (keeps the "full image
/// fixed" invariant exact).
const MAX_SINGLE_CROP: f32 = 0.90_f32;
const MAX_TOTAL_CROP: f32 = 0.95_f32;
/// Minimum width/height for freely dragged shapes/frames (thin strips such as
/// 400x8 stay 400x8; this only prevents degenerate zero-sized elements).
const MIN_DRAG_DIMENSION_PT: f32 = 4.0_f32;
/// Thickness of a drag-created line/arrow element.
const LINE_THICKNESS_PT: f32 = 2.0_f32;

/// Cubic bezier control points `(p0, p1, p2, p3)` used by the cloud shape paths.
type CubicBezier = ((f32, f32), (f32, f32), (f32, f32), (f32, f32));

/// True when the element's visible outline (its rotated AABB) lies completely
/// inside the marquee rectangle. A marquee must fully enclose an object to
/// select it; merely touching or partially crossing an edge is not enough.
fn marquee_fully_contains(marquee: egui::Rect, elem: &LayoutElement) -> bool {
    marquee.contains_rect(elem.rotated_aabb())
}

fn marquee_layer_allows_edit(elem: &LayoutElement, layers: &[DocumentLayer]) -> bool {
    elem.visible
        && !elem.locked
        && layers
            .iter()
            .find(|l| l.id == elem.layer_id)
            .map(|l| l.visible && !l.locked)
            .unwrap_or(true)
}

/// Compute the element IDs selected by a marquee.
///
/// * An element is selected only if it is editable and **fully inside** the marquee.
/// * A group is selected only if **all of its editable members** are fully inside; a
///   group that only partially intersects the marquee selects nothing (avoiding
///   half-selected groups and avoiding dragging in members that were outside the
///   user's selection frame). Locked/hidden members are never selected and do not
///   block the group.
fn marquee_selection_ids(
    elements: &BTreeMap<ElementId, LayoutElement>,
    layers: &[DocumentLayer],
    groups: &BTreeMap<ElementId, u64>,
    marquee: egui::Rect,
) -> Vec<ElementId> {
    let editable_inside = |elem: &LayoutElement| {
        marquee_layer_allows_edit(elem, layers) && marquee_fully_contains(marquee, elem)
    };

    let mut out: Vec<ElementId> = Vec::new();
    for (&eid, elem) in elements {
        if !editable_inside(elem) {
            continue;
        }
        let Some(&gid) = groups.get(&eid) else {
            out.push(eid);
            continue;
        };
        let members: Vec<(&ElementId, &LayoutElement)> = groups
            .iter()
            .filter(|(_, g)| **g == gid)
            .filter_map(|(mid, _)| elements.get(mid).map(|m| (mid, m)))
            .collect();
        // Every editable member must be fully enclosed; otherwise this group is
        // only partially inside the marquee and must not be selected at all.
        let all_editable_inside = members.iter().all(|(_, m)| {
            !marquee_layer_allows_edit(m, layers) || marquee_fully_contains(marquee, m)
        });
        if !all_editable_inside {
            continue;
        }
        for (mid, m) in members {
            if marquee_layer_allows_edit(m, layers) {
                out.push(*mid);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn normalize_deg(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0_f32;
    }
    let mut d = deg % 360.0_f32;
    if d < 0.0_f32 {
        d += 360.0_f32;
    }
    if d >= 360.0_f32 {
        d -= 360.0_f32;
    }
    d
}

/// Clamp `v` into `[lo, hi]`, returning `fallback` when the bounds are inverted
/// or non-finite. `f32::clamp` panics when `min > max`; crop handles used to
/// call it with `lo = 20.0` and `hi = element_width`, crashing on pictures
/// smaller than the 20pt floor.
fn clamp_or_fallback(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if !v.is_finite() || !lo.is_finite() || !hi.is_finite() || lo > hi {
        fallback
    } else {
        v.clamp(lo, hi)
    }
}

fn sanitize_crop_side(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0_f32, MAX_SINGLE_CROP)
    } else {
        0.0_f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CropSides {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

/// Effective crop fractions exactly as the canvas renderer interprets them
/// (single side <= 90%, combined <= 95%, clamped in the same order).
fn effective_crop_sides(crop: &ImageCrop) -> CropSides {
    let left = sanitize_crop_side(crop.left);
    let right = if crop.right.is_finite() {
        crop.right
            .clamp(0.0_f32, (MAX_TOTAL_CROP - left).max(0.0_f32))
    } else {
        0.0_f32
    };
    let top = sanitize_crop_side(crop.top);
    let bottom = if crop.bottom.is_finite() {
        crop.bottom
            .clamp(0.0_f32, (MAX_TOTAL_CROP - top).max(0.0_f32))
    } else {
        0.0_f32
    };
    CropSides {
        left,
        right,
        top,
        bottom,
    }
}

/// Full (uncropped) picture rectangle in the same coordinate space as
/// `elem_rect`. `crop.left` / `crop.right` are image-space trims. When
/// `flip_h` is set, the image's left side is displayed on the right, so the
/// visible aperture sits at a different offset inside the full image; the
/// geometric offsets therefore swap left/right (and top/bottom when `flip_v`).
///
/// `app.rs` (reset crop, sidebar trims) should use this helper too so the
/// full-image placement stays flip-aware everywhere.
pub(crate) fn picture_full_rect(
    elem_rect: egui::Rect,
    crop: &ImageCrop,
    flip_h: bool,
    flip_v: bool,
) -> egui::Rect {
    let c = effective_crop_sides(crop);
    let full_w = elem_rect.width() / (1.0_f32 - c.left - c.right).max(0.05_f32);
    let full_h = elem_rect.height() / (1.0_f32 - c.top - c.bottom).max(0.05_f32);
    let eff_left = if flip_h { c.right } else { c.left };
    let eff_top = if flip_v { c.bottom } else { c.top };
    egui::Rect::from_min_size(
        egui::pos2(
            elem_rect.left() - eff_left * full_w,
            elem_rect.top() - eff_top * full_h,
        ),
        egui::vec2(full_w, full_h),
    )
}

#[derive(Clone, Copy, Debug)]
struct CropDragUpdate {
    rect: egui::Rect,
    crop: ImageCrop,
}

/// Update a picture frame's aperture rect + crop while dragging one of its crop
/// brackets.
///
/// Properties preserved for any rotation:
/// * the full image stays fixed in world space (`R_{C'}(full') == R_C(full)`),
/// * the opposite aperture edge stays fixed in world space,
/// * the dragged edge tracks the cursor's component perpendicular to the edge,
/// * `crop.left/right/top/bottom` stay within renderer limits (<=90% each,
///   <=95% per axis), so the rendered full image matches `picture_full_rect`.
///
/// `initial_full_rect` must be computed with `picture_full_rect` for the same
/// element rect/crop/flip at drag start. The function never panics, even for
/// pictures smaller than `CROP_MIN_SIZE_PT`.
#[allow(clippy::too_many_arguments)]
fn crop_drag_update(
    initial_rect: egui::Rect,
    initial_rotation_deg: f32,
    initial_full_rect: egui::Rect,
    flip_h: bool,
    flip_v: bool,
    handle: ResizeHandle,
    mouse_doc: egui::Pos2,
) -> CropDragUpdate {
    let full_w = initial_full_rect.width().max(0.001_f32);
    let full_h = initial_full_rect.height().max(0.001_f32);
    let old_l = ((initial_rect.left() - initial_full_rect.left()) / full_w).clamp(0.0_f32, 1.0_f32);
    let old_r =
        ((initial_full_rect.right() - initial_rect.right()) / full_w).clamp(0.0_f32, 1.0_f32);
    let old_t = ((initial_rect.top() - initial_full_rect.top()) / full_h).clamp(0.0_f32, 1.0_f32);
    let old_b =
        ((initial_full_rect.bottom() - initial_rect.bottom()) / full_h).clamp(0.0_f32, 1.0_f32);

    let w0 = initial_rect.width();
    let h0 = initial_rect.height();
    let rot = initial_rotation_deg.to_radians();
    let (sin, cos) = (rot.sin(), rot.cos());
    let c0 = initial_rect.center();

    // Cursor mapped into the *initial* unrotated local frame. Using the initial
    // frame (not the moving frame) keeps the drag stable while the aperture shifts.
    let dx = mouse_doc.x - c0.x;
    let dy = mouse_doc.y - c0.y;
    let local_mouse = egui::pos2(c0.x + dx * cos + dy * sin, c0.y - dx * sin + dy * cos);

    let is_left = matches!(
        handle,
        ResizeHandle::LeftCenter | ResizeHandle::TopLeft | ResizeHandle::BottomLeft
    );
    let is_right = matches!(
        handle,
        ResizeHandle::RightCenter | ResizeHandle::TopRight | ResizeHandle::BottomRight
    );
    let is_top = matches!(
        handle,
        ResizeHandle::TopCenter | ResizeHandle::TopLeft | ResizeHandle::TopRight
    );
    let is_bottom = matches!(
        handle,
        ResizeHandle::BottomCenter | ResizeHandle::BottomLeft | ResizeHandle::BottomRight
    );

    let mut sx = 0.0_f32;
    let mut sy = 0.0_f32;
    let mut new_l = old_l;
    let mut new_r = old_r;
    let mut new_t = old_t;
    let mut new_b = old_b;

    if is_left || is_right {
        let (old_this, old_other) = if is_left {
            (old_l, old_r)
        } else {
            (old_r, old_l)
        };
        let cursor_s = if is_left {
            local_mouse.x - initial_rect.left()
        } else {
            initial_rect.right() - local_mouse.x
        };
        // The changed side can grow up to min(90%, 95% - other side, current + room to keep 20pt).
        let mut max_eff = MAX_SINGLE_CROP
            .min(MAX_TOTAL_CROP - old_other)
            .min(old_this + (w0 - CROP_MIN_SIZE_PT) / full_w);
        if max_eff < old_this {
            // Already below the 20pt floor (or legacy out-of-range crop): never force a shrink,
            // but still allow dragging outward to reveal more of the image. (NaN lands in the
            // clamp_or_fallback fallback below, keeping the current geometry.)
            max_eff = old_this;
        }
        let target = old_this + cursor_s / full_w;
        let eff = clamp_or_fallback(target, 0.0_f32, max_eff, old_this);
        sx = (eff - old_this) * full_w;
        if is_left {
            new_l = eff;
        } else {
            new_r = eff;
        }
    }

    if is_top || is_bottom {
        let (old_this, old_other) = if is_top {
            (old_t, old_b)
        } else {
            (old_b, old_t)
        };
        let cursor_s = if is_top {
            local_mouse.y - initial_rect.top()
        } else {
            initial_rect.bottom() - local_mouse.y
        };
        let mut max_eff = MAX_SINGLE_CROP
            .min(MAX_TOTAL_CROP - old_other)
            .min(old_this + (h0 - CROP_MIN_SIZE_PT) / full_h);
        if max_eff < old_this {
            max_eff = old_this;
        }
        let target = old_this + cursor_s / full_h;
        let eff = clamp_or_fallback(target, 0.0_f32, max_eff, old_this);
        sy = (eff - old_this) * full_h;
        if is_top {
            new_t = eff;
        } else {
            new_b = eff;
        }
    }

    let new_w = (w0 - sx).max(0.5_f32);
    let new_h = (h0 - sy).max(0.5_f32);

    // Local centre shift: the opposite edge stays put, the dragged edge moves.
    let qx = if is_left {
        sx * 0.5_f32
    } else if is_right {
        -sx * 0.5_f32
    } else {
        0.0_f32
    };
    let qy = if is_top {
        sy * 0.5_f32
    } else if is_bottom {
        -sy * 0.5_f32
    } else {
        0.0_f32
    };
    let c1 = egui::pos2(c0.x + qx * cos - qy * sin, c0.y + qx * sin + qy * cos);
    let rect = egui::Rect::from_min_size(
        egui::pos2(c1.x - new_w * 0.5_f32, c1.y - new_h * 0.5_f32),
        egui::vec2(new_w, new_h),
    );

    // Geometric effective trims -> stored image-space trims (swap under flip).
    let crop = ImageCrop {
        left: if flip_h { new_r } else { new_l },
        right: if flip_h { new_l } else { new_r },
        top: if flip_v { new_b } else { new_t },
        bottom: if flip_v { new_t } else { new_b },
    };

    CropDragUpdate { rect, crop }
}

/// Rotation from a rotation-stalk drag, preserving the grab offset: the element
/// rotates by the delta between the initial press angle and the current cursor
/// angle instead of snapping the element to the cursor's absolute angle.
fn rotation_stalk_result(
    initial_rotation_deg: f32,
    center_doc: egui::Pos2,
    press_doc: egui::Pos2,
    current_doc: egui::Pos2,
    snap_to_15: bool,
) -> f32 {
    let press_angle = (press_doc.y - center_doc.y)
        .atan2(press_doc.x - center_doc.x)
        .to_degrees()
        + 90.0_f32;
    let current_angle = (current_doc.y - center_doc.y)
        .atan2(current_doc.x - center_doc.x)
        .to_degrees()
        + 90.0_f32;
    let mut deg = initial_rotation_deg + (current_angle - press_angle);
    if snap_to_15 {
        deg = (deg / 15.0_f32).round() * 15.0_f32;
    }
    normalize_deg(deg)
}

fn rotate_point_about(center: egui::Pos2, p: egui::Pos2, rotation_deg: f32) -> egui::Pos2 {
    let rad = rotation_deg.to_radians();
    let (sin, cos) = (rad.sin(), rad.cos());
    let dx = p.x - center.x;
    let dy = p.y - center.y;
    egui::pos2(
        center.x + dx * cos - dy * sin,
        center.y + dx * sin + dy * cos,
    )
}

/// Screen-space band just inside a text frame's edge that behaves as its border for selection
/// rather than as text for caret placement. Capped to 30% of the frame's smaller dimension so tiny
/// frames keep a clickable text area.
const TEXT_FRAME_BORDER_BAND_PX: f32 = 5.0_f32;

/// Screen-space band just outside a text frame's edge that also selects/moves it. This gives a
/// border target even while the inline TextEdit covers the frame's padding, and makes the frame
/// outline easy to grab.
const TEXT_FRAME_OUTSIDE_BAND_PX: f32 = 4.0_f32;

/// Document point -> element-local point (origin at the frame's top-left, rotation undone).
fn element_local_point(elem: &LayoutElement, doc_pos: egui::Pos2) -> egui::Pos2 {
    let rect = elem.rect();
    let p = if elem.rotation_deg.abs() > 0.001_f32 {
        rotate_point_about(rect.center(), doc_pos, -elem.rotation_deg)
    } else {
        doc_pos
    };
    egui::pos2(p.x - rect.left(), p.y - rect.top())
}

/// True when a frame-local point lies in the text area (inside the border selection band). The
/// band is measured in screen pixels and converted through the current zoom.
fn point_in_text_frame_interior(local: egui::Pos2, width: f32, height: f32, zoom: f32) -> bool {
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return false;
    }
    if !(local.x.is_finite() && local.y.is_finite()) {
        return false;
    }
    let zoom = if zoom.is_finite() && zoom > 0.01_f32 {
        zoom
    } else {
        1.0_f32
    };
    let band = (TEXT_FRAME_BORDER_BAND_PX / zoom)
        .min(width * 0.3_f32)
        .min(height * 0.3_f32)
        .max(0.0_f32);
    local.x > band && local.x < width - band && local.y > band && local.y < height - band
}

/// Byte offset -> char index for an egui TextEdit cursor, clamping to UTF-8 boundaries.
fn raw_byte_to_char_index(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    text[..byte].chars().count()
}

/// Axis-aligned bounding box of a rotated rectangle (mirrors
/// `LayoutElement::rotated_aabb` for a bare rect; used by snapping).
fn rotated_rect_aabb(rect: egui::Rect, rotation_deg: f32) -> egui::Rect {
    if rotation_deg.abs() < 0.001_f32 {
        return rect;
    }
    let c = rect.center();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for corner in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ] {
        let p = rotate_point_about(c, corner, rotation_deg);
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    egui::Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
}

/// Return the new drag delta and the snapped guide coordinate when one of the
/// (rotated) element's AABB edges or centre is within `threshold` of a target.
/// Mirrors the old min -> centre -> max priority, but works on the visual AABB.
fn snap_axis_delta(
    base_aabb: egui::Rect,
    horizontal: bool,
    current_delta: f32,
    targets: &[f32],
    threshold: f32,
) -> Option<(f32, f32)> {
    if !current_delta.is_finite() || !threshold.is_finite() || threshold <= 0.0_f32 {
        return None;
    }
    let (base_min, base_center, base_max) = if horizontal {
        (base_aabb.left(), base_aabb.center().x, base_aabb.right())
    } else {
        (base_aabb.top(), base_aabb.center().y, base_aabb.bottom())
    };
    let cand_min = base_min + current_delta;
    let cand_center = base_center + current_delta;
    let cand_max = base_max + current_delta;
    for &target in targets {
        if !target.is_finite() {
            continue;
        }
        if (cand_min - target).abs() < threshold {
            return Some((target - base_min, target));
        }
        if (cand_center - target).abs() < threshold {
            return Some((target - base_center, target));
        }
        if (cand_max - target).abs() < threshold {
            return Some((target - base_max, target));
        }
    }
    None
}

/// Next overlap-cycling index: start at the topmost candidate when the current selection isn't in
/// the stack, otherwise go one deeper and wrap.
fn next_overlap_index(candidate_count: usize, current_index: Option<usize>) -> Option<usize> {
    if candidate_count == 0 {
        return None;
    }
    Some(match current_index {
        Some(index) => (index + 1) % candidate_count,
        None => 0,
    })
}

/// Document-space snap threshold from the user's screen-pixel preference.
fn snap_threshold_doc(threshold_px: f32, zoom: f32) -> f32 {
    let px = if threshold_px.is_finite() {
        threshold_px.clamp(2.0_f32, 24.0_f32)
    } else {
        8.5_f32
    };
    let zoom = if zoom.is_finite() && zoom > 0.01_f32 {
        zoom
    } else {
        1.0_f32
    };
    (px / zoom).clamp(0.5_f32, 48.0_f32)
}

/// Alignment-grid step in points for the current unit system (matches the painted grid).
fn alignment_grid_step_pt(unit: crate::units::UnitSystem) -> f32 {
    match unit {
        crate::units::UnitSystem::Inches => 18.0_f32,
        crate::units::UnitSystem::Millimeters => 5.0_f32 * POINTS_PER_MM,
        crate::units::UnitSystem::Points => 18.0_f32,
    }
}

/// Append grid candidates for a dragged candidate coordinate. Grid snapping is independent of the
/// painted grid's visibility; `snap_to_grid` is its own toggle.
fn push_grid_snap_targets(
    settings: &crate::theme::StudioSettings,
    unit: crate::units::UnitSystem,
    candidate_a: f32,
    candidate_b: f32,
    targets: &mut Vec<f32>,
) {
    if !settings.snap_to_grid {
        return;
    }
    let step = alignment_grid_step_pt(unit);
    if step > 0.01_f32 && step.is_finite() {
        targets.push((candidate_a / step).round() * step);
        targets.push((candidate_b / step).round() * step);
    }
}

/// Build the X snap candidates for a move drag, honoring every per-candidate toggle in
/// [`StudioSettings`]. Guides are only candidates while their guide layer is visible, so the app
/// never snaps to invisible geometry; the alignment grid is a candidate independently of whether
/// the grid is painted (`snap_to_grid` is its own toggle).
fn collect_x_snap_targets(
    settings: &crate::theme::StudioSettings,
    doc: &crate::model::PublisherDocument,
    page_dim: egui::Vec2,
    other_rects: &[egui::Rect],
) -> Vec<f32> {
    let mut targets = Vec::new();
    if settings.snap_to_page_edges {
        targets.push(0.0_f32);
        targets.push(page_dim.x);
    }
    if settings.snap_to_page_centers {
        targets.push(page_dim.x * 0.5_f32);
        targets.push((doc.margins.inside_left + page_dim.x - doc.margins.outside_right) * 0.5_f32);
    }
    if settings.snap_to_margins {
        targets.push(doc.margins.inside_left);
        targets.push(page_dim.x - doc.margins.outside_right);
    }
    if settings.snap_to_column_guides && doc.guides.show_columns && doc.guides.columns_count > 1 {
        let cols = doc.guides.columns_count as f32;
        let gutter = doc.guides.column_gutter_pt;
        let usable_w = page_dim.x - doc.margins.inside_left - doc.margins.outside_right;
        let col_w = (usable_w - (gutter * (cols - 1.0_f32))) / cols;
        for c in 0..doc.guides.columns_count {
            let lx = doc.margins.inside_left + c as f32 * (col_w + gutter);
            targets.push(lx);
            targets.push(lx + col_w);
            targets.push(lx + col_w * 0.5_f32);
        }
    }
    if settings.snap_to_guides && doc.guides.show_user_guides {
        for ug in &doc.user_guides {
            if ug.orientation == crate::model::GuideOrientation::Vertical {
                targets.push(ug.position_pt);
            }
        }
    }
    for r in other_rects {
        if settings.snap_to_object_edges {
            targets.push(r.min.x);
            targets.push(r.max.x);
        }
        if settings.snap_to_object_centers {
            targets.push(r.center().x);
        }
    }
    targets
}

/// Y counterpart of [`collect_x_snap_targets`].
fn collect_y_snap_targets(
    settings: &crate::theme::StudioSettings,
    doc: &crate::model::PublisherDocument,
    page_dim: egui::Vec2,
    other_rects: &[egui::Rect],
) -> Vec<f32> {
    let mut targets = Vec::new();
    if settings.snap_to_page_edges {
        targets.push(0.0_f32);
        targets.push(page_dim.y);
    }
    if settings.snap_to_page_centers {
        targets.push(page_dim.y * 0.5_f32);
        targets.push((doc.margins.top + page_dim.y - doc.margins.bottom) * 0.5_f32);
    }
    if settings.snap_to_margins {
        targets.push(doc.margins.top);
        targets.push(page_dim.y - doc.margins.bottom);
    }
    if settings.snap_to_column_guides && doc.guides.show_columns && doc.guides.row_guides_count > 1
    {
        let rows = doc.guides.row_guides_count as f32;
        let gutter = doc.guides.row_gutter_pt;
        let usable_h = page_dim.y - doc.margins.top - doc.margins.bottom;
        let row_h = ((usable_h - (gutter * (rows - 1.0_f32))) / rows).max(10.0_f32);
        for r in 0..doc.guides.row_guides_count {
            let ty = doc.margins.top + r as f32 * (row_h + gutter);
            let by = ty + row_h;
            targets.push(ty);
            targets.push(by);
            targets.push(ty + row_h * 0.5_f32);
        }
    }
    if settings.snap_to_guides && doc.guides.show_user_guides {
        for ug in &doc.user_guides {
            if ug.orientation == crate::model::GuideOrientation::Horizontal {
                targets.push(ug.position_pt);
            }
        }
    }
    for r in other_rects {
        if settings.snap_to_object_edges {
            targets.push(r.min.y);
            targets.push(r.max.y);
        }
        if settings.snap_to_object_centers {
            targets.push(r.center().y);
        }
    }
    targets
}

/// Snap a new or dragged ruler guide to the enabled page/margin/centre/guide/grid candidates.
fn snap_guide_position(
    position: f32,
    horizontal: bool,
    zoom: f32,
    settings: &crate::theme::StudioSettings,
    doc: &crate::model::PublisherDocument,
    page_dim: egui::Vec2,
) -> f32 {
    if !settings.magnetic_snapping {
        return position;
    }
    let mut targets = if horizontal {
        collect_y_snap_targets(settings, doc, page_dim, &[])
    } else {
        collect_x_snap_targets(settings, doc, page_dim, &[])
    };
    push_grid_snap_targets(settings, doc.unit_system, position, position, &mut targets);
    let threshold = snap_threshold_doc(settings.snap_threshold_px, zoom);
    for target in targets {
        if (position - target).abs() < threshold {
            return target;
        }
    }
    position
}

/// Shortest distance from a point to a line segment (used for generous hit testing of
/// thin line/arrow/dimension-line elements, which are stored as 2pt-thick rotated rects).
fn distance_point_to_segment(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let len_sq = ab.x * ab.x + ab.y * ab.y;
    if len_sq <= 1e-9_f32 {
        return (p - a).length();
    }
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len_sq).clamp(0.0_f32, 1.0_f32);
    let proj = egui::pos2(a.x + ab.x * t, a.y + ab.y * t);
    (p - proj).length()
}

fn is_line_like_shape(kind: &ShapeKind) -> bool {
    kind.is_line_like()
}

fn handle_cursor_icon(handle: ResizeHandle) -> egui::CursorIcon {
    match handle {
        ResizeHandle::TopLeft | ResizeHandle::BottomRight => egui::CursorIcon::ResizeNwSe,
        ResizeHandle::TopRight | ResizeHandle::BottomLeft => egui::CursorIcon::ResizeNeSw,
        ResizeHandle::TopCenter | ResizeHandle::BottomCenter => egui::CursorIcon::ResizeRow,
        ResizeHandle::LeftCenter | ResizeHandle::RightCenter => egui::CursorIcon::ResizeColumn,
        ResizeHandle::RotateStalk => egui::CursorIcon::Crosshair,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CreationGeometry {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    rotation_deg: f32,
}

/// Minimum size for a multi-selection resize (document points). Individual elements additionally
/// respect their own editing floor (1 pt for thin lines, 10 pt for area shapes).
const MULTI_RESIZE_MIN_PT: f32 = 2.0_f32;

/// Whether an element's aspect ratio is locked for canvas resizing. Pictures carry their own
/// lock flag; other elements use the global lock toggle (default on).
fn element_aspect_locked(elem: &LayoutElement, global_lock: bool) -> bool {
    match &elem.payload {
        ElementPayload::PictureFrame {
            lock_aspect_ratio, ..
        } => *lock_aspect_ratio,
        _ => global_lock,
    }
}

/// Transform for a multi-selection handle drag.
///
/// `orig` is the combined selection AABB at drag start. Returns
/// `(new_bounds, anchor, sx, sy)` where `anchor` is the fixed opposite point and `sx`/`sy` scale
/// selected element centers and dimensions about it. Mirrors the single-element handle rules:
/// corners choose the dominant axis when uniform, edges scale one axis, Shift toggles the lock.
fn multi_selection_resize_transform(
    orig: egui::Rect,
    handle: ResizeHandle,
    initial_mouse: egui::Pos2,
    cur_mouse: egui::Pos2,
    uniform: bool,
) -> (egui::Rect, egui::Pos2, f32, f32) {
    let dx = cur_mouse.x - initial_mouse.x;
    let dy = cur_mouse.y - initial_mouse.y;
    let ow = orig.width().max(1.0_f32);
    let oh = orig.height().max(1.0_f32);
    let aspect = (ow / oh).max(0.001_f32);
    let min_sz = MULTI_RESIZE_MIN_PT;

    // Resolve the new size and the fixed opposite point for each handle.
    let (new_w, new_h, anchor) = match handle {
        ResizeHandle::RightCenter => {
            let nw = (ow + dx).max(min_sz);
            let nh = if uniform {
                (nw / aspect).max(min_sz)
            } else {
                oh
            };
            (nw, nh, egui::pos2(orig.left(), orig.center().y))
        }
        ResizeHandle::LeftCenter => {
            let nw = (ow - dx).max(min_sz);
            let nh = if uniform {
                (nw / aspect).max(min_sz)
            } else {
                oh
            };
            (nw, nh, egui::pos2(orig.right(), orig.center().y))
        }
        ResizeHandle::TopCenter => {
            let nh = (oh - dy).max(min_sz);
            let nw = if uniform {
                (nh * aspect).max(min_sz)
            } else {
                ow
            };
            (nw, nh, egui::pos2(orig.center().x, orig.bottom()))
        }
        ResizeHandle::BottomCenter => {
            let nh = (oh + dy).max(min_sz);
            let nw = if uniform {
                (nh * aspect).max(min_sz)
            } else {
                ow
            };
            (nw, nh, egui::pos2(orig.center().x, orig.top()))
        }
        ResizeHandle::BottomRight => {
            if uniform {
                let delta = if dx.abs() > dy.abs() { dx } else { dy * aspect };
                let nw = (ow + delta).max(min_sz);
                (nw, (nw / aspect).max(min_sz), orig.left_top())
            } else {
                (
                    (ow + dx).max(min_sz),
                    (oh + dy).max(min_sz),
                    orig.left_top(),
                )
            }
        }
        ResizeHandle::BottomLeft => {
            if uniform {
                let delta = if dx.abs() > dy.abs() {
                    -dx
                } else {
                    dy * aspect
                };
                let nw = (ow + delta).max(min_sz);
                (nw, (nw / aspect).max(min_sz), orig.right_top())
            } else {
                (
                    (ow - dx).max(min_sz),
                    (oh + dy).max(min_sz),
                    orig.right_top(),
                )
            }
        }
        ResizeHandle::TopRight => {
            if uniform {
                let delta = if dx.abs() > dy.abs() {
                    dx
                } else {
                    -dy * aspect
                };
                let nw = (ow + delta).max(min_sz);
                (nw, (nw / aspect).max(min_sz), orig.left_bottom())
            } else {
                (
                    (ow + dx).max(min_sz),
                    (oh - dy).max(min_sz),
                    orig.left_bottom(),
                )
            }
        }
        ResizeHandle::TopLeft => {
            if uniform {
                let delta = if dx.abs() > dy.abs() { dx } else { dy * aspect };
                let nw = (ow - delta).max(min_sz);
                (nw, (nw / aspect).max(min_sz), orig.right_bottom())
            } else {
                (
                    (ow - dx).max(min_sz),
                    (oh - dy).max(min_sz),
                    orig.right_bottom(),
                )
            }
        }
        ResizeHandle::RotateStalk => (ow, oh, orig.min),
    };

    // Position the new bounds so the anchor (opposite side/corner) stays fixed and edges that do
    // not resize keep their centre/opposite edge.
    let min = match handle {
        ResizeHandle::RightCenter => egui::pos2(orig.left(), orig.center().y - new_h * 0.5_f32),
        ResizeHandle::LeftCenter => {
            egui::pos2(orig.right() - new_w, orig.center().y - new_h * 0.5_f32)
        }
        ResizeHandle::TopCenter => {
            egui::pos2(orig.center().x - new_w * 0.5_f32, orig.bottom() - new_h)
        }
        ResizeHandle::BottomCenter => egui::pos2(orig.center().x - new_w * 0.5_f32, orig.top()),
        ResizeHandle::BottomRight => orig.left_top(),
        ResizeHandle::BottomLeft => egui::pos2(orig.right() - new_w, orig.top()),
        ResizeHandle::TopRight => egui::pos2(orig.left(), orig.bottom() - new_h),
        ResizeHandle::TopLeft => egui::pos2(orig.right() - new_w, orig.bottom() - new_h),
        ResizeHandle::RotateStalk => orig.min,
    };
    let new_bounds = egui::Rect::from_min_size(min, egui::vec2(new_w, new_h));
    (new_bounds, anchor, new_w / ow, new_h / oh)
}

/// Scale all selected elements about `anchor` using the multi-selection factors. Element centers
/// (and therefore relative layout) scale with the selection; local width/height scale by `sx`/`sy`.
/// Table column widths and row heights are rescaled live so the grid follows the frame.
fn apply_multi_resize(
    elements: &mut BTreeMap<ElementId, LayoutElement>,
    origins: &[(ElementId, egui::Rect, f32)],
    anchor: egui::Pos2,
    sx: f32,
    sy: f32,
) -> usize {
    if !sx.is_finite() || !sy.is_finite() || sx <= 0.0_f32 || sy <= 0.0_f32 {
        return 0;
    }
    let mut applied = 0usize;
    for &(id, orig, _rot) in origins {
        let Some(elem) = elements.get_mut(&id) else {
            continue;
        };
        let old_center = orig.center();
        let new_center = egui::pos2(
            anchor.x + (old_center.x - anchor.x) * sx,
            anchor.y + (old_center.y - anchor.y) * sy,
        );
        let min_dim = elem.min_edit_dimension_pt();
        let new_w = (orig.width() * sx).max(min_dim);
        let new_h = (orig.height() * sy).max(min_dim);
        elem.x = new_center.x - new_w * 0.5_f32;
        elem.y = new_center.y - new_h * 0.5_f32;
        elem.width = new_w;
        elem.height = new_h;
        if let ElementPayload::Table {
            col_widths,
            row_heights,
            ..
        } = &mut elem.payload
        {
            let sum_w: f32 = col_widths.iter().sum();
            if sum_w > 0.0_f32 {
                let factor = new_w / sum_w;
                for cw in col_widths.iter_mut() {
                    *cw *= factor;
                }
            }
            let sum_h: f32 = row_heights.iter().sum();
            if sum_h > 0.0_f32 {
                let factor = new_h / sum_h;
                for rh in row_heights.iter_mut() {
                    *rh *= factor;
                }
            }
        }
        applied += 1;
    }
    applied
}

fn line_shape_kind_for_tool(tool: ToolKind) -> Option<ShapeKind> {
    match tool {
        ToolKind::Line => Some(ShapeKind::Line),
        ToolKind::Arrow => Some(ShapeKind::Arrow),
        ToolKind::DimensionLine => Some(ShapeKind::DimensionLine),
        _ => None,
    }
}

/// ArrowLeft draws its head at the local top-left corner; rotating the element
/// by an extra 180 degrees puts that head at the drag end.
fn line_direction_offset_deg(kind: ShapeKind) -> f32 {
    match kind {
        ShapeKind::ArrowLeft => 180.0_f32,
        _ => 0.0_f32,
    }
}

/// Geometry for a shape/frame created by dragging from `start` to `end`.
/// Lines/arrows are stored as a thin rotated rect (length = drag distance,
/// rotation = drag direction), so arrowheads render at the release point for
/// every drag quadrant; non-line tools keep the dragged AABB (thin strips stay
/// thin). Click-vs-drag defaults are handled by the caller.
fn drag_creation_geometry_for_kind(
    line_kind: Option<ShapeKind>,
    start: egui::Pos2,
    end: egui::Pos2,
) -> CreationGeometry {
    if let Some(kind) = line_kind {
        let delta = end - start;
        let length = delta.length().max(1.0_f32);
        let mid = start + delta * 0.5_f32;
        let angle = delta.y.atan2(delta.x).to_degrees();
        CreationGeometry {
            x: mid.x - length * 0.5_f32,
            y: mid.y - LINE_THICKNESS_PT * 0.5_f32,
            width: length,
            height: LINE_THICKNESS_PT,
            rotation_deg: normalize_deg(angle + line_direction_offset_deg(kind)),
        }
    } else {
        CreationGeometry {
            x: start.x.min(end.x),
            y: start.y.min(end.y),
            width: (end.x - start.x).abs().max(MIN_DRAG_DIMENSION_PT),
            height: (end.y - start.y).abs().max(MIN_DRAG_DIMENSION_PT),
            rotation_deg: 0.0_f32,
        }
    }
}

fn drag_creation_geometry(tool: ToolKind, start: egui::Pos2, end: egui::Pos2) -> CreationGeometry {
    drag_creation_geometry_for_kind(line_shape_kind_for_tool(tool), start, end)
}

/// egui-backed [`crate::text_layout::TextMeasurer`] for the shared text layout core.
///
/// Widths are measured with the same egui fonts / font family that paint the canvas text,
/// at the *current* canvas zoom (`font_size_pt * zoom` pixels) and converted back to
/// document points. This matches what is actually drawn on screen (epaint glyph advances
/// are rounded per glyph, so measuring at 1pt = 1px would drift by a few percent from the
/// rendered width), and it preserves the existing canvas behaviour where wrapping and
/// auto-fit are evaluated at the on-screen type size. Repeated (text, size) measures are
/// memoized by egui's own galley cache.
struct EguiTextMeasurer<'a> {
    ctx: &'a egui::Context,
    font_family: egui::FontFamily,
    zoom: f32,
}

impl TextMeasurer for EguiTextMeasurer<'_> {
    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        if text.is_empty() {
            return 0.0_f32;
        }
        let zoom = if self.zoom.is_finite() {
            self.zoom.max(0.01_f32)
        } else {
            1.0_f32
        };
        let pt_size = if font_size.is_finite() {
            font_size.max(0.5_f32)
        } else {
            12.0_f32
        };
        let font_id = egui::FontId::new((pt_size * zoom).max(0.5_f32), self.font_family.clone());
        let pixel_width = self.ctx.fonts(|fonts| {
            fonts
                .layout_no_wrap(text.to_owned(), font_id, egui::Color32::PLACEHOLDER)
                .size()
                .x
        });
        pixel_width / zoom
    }
}

/// egui-backed [`crate::rich_text::RichTextMeasurer`] for the v1.6 rich/threaded layout engine.
///
/// The rich engine hands us each span's final (auto-shrink-scaled) style and sums the measured
/// widths itself, so this adapter resolves the same font family/bold/italic combination that the
/// rich canvas renderer uses to paint the span, lays out the span on one line at
/// `style.font_size * zoom` pixels, and converts the pixel advance back to document points.
/// Measuring at the on-screen size keeps wrap/auto-fit decisions consistent with what is painted,
/// and egui's galley cache memoizes repeated (text, style) measurements.
struct EguiRichTextMeasurer<'a> {
    ctx: &'a egui::Context,
    valid_font_families: &'a std::collections::HashSet<String>,
    zoom: f32,
}

impl crate::rich_text::RichTextMeasurer for EguiRichTextMeasurer<'_> {
    fn measure(&self, text: &str, style: &TextStyle) -> f32 {
        if text.is_empty() {
            return 0.0_f32;
        }
        let zoom = if self.zoom.is_finite() {
            self.zoom.max(0.01_f32)
        } else {
            1.0_f32
        };
        let pt_size = if style.font_size.is_finite() {
            style.font_size.max(0.5_f32)
        } else {
            12.0_f32
        };
        let font_family = resolve_safe_font_family(
            self.valid_font_families,
            &style.font_family,
            style.bold,
            style.italic,
        );
        let font_id = egui::FontId::new((pt_size * zoom).max(0.5_f32), font_family);
        let pixel_width = self.ctx.fonts(|fonts| {
            fonts
                .layout_no_wrap(text.to_owned(), font_id, egui::Color32::PLACEHOLDER)
                .size()
                .x
        });
        pixel_width / zoom
    }
}

// ============================================================================
// 8a. CANVAS CHROME TOKENS (selection, marquee, crop overlay)
// ============================================================================

/// Visual tokens for canvas selection chrome, derived from the studio palette so light/dark
/// parity stays auditable. Hit-testing geometry lives in `selected_handle_at` and is unchanged.
#[derive(Clone, Copy, Debug)]
struct SelectionChrome {
    outline: egui::Color32,
    outline_width: f32,
    handle_fill: egui::Color32,
    handle_border: egui::Color32,
    handle_radius: f32,
    handle_stroke: f32,
    marquee_fill: egui::Color32,
    marquee_stroke: egui::Stroke,
    marquee_rounding: f32,
}

/// Muted chrome ink for content drawn directly on the document paper (white in both themes).
/// Dark-theme `text_muted` is tuned for dark panels, so on paper we use `text_disabled`, which
/// keeps locked labels/outlines legible; light theme uses `text_muted` as before.
fn on_paper_muted(pal: &StudioPalette, dark_mode: bool) -> egui::Color32 {
    if dark_mode {
        pal.text_disabled
    } else {
        pal.text_muted
    }
}

fn selection_chrome(pal: &StudioPalette, editable: bool, dark_mode: bool) -> SelectionChrome {
    // Selection chrome is painted over the white page in both themes. Dark-mode `selection_box`
    // is a light blue tuned for dark panels (low contrast on paper), so the outline uses the
    // stronger `handle_border` ink there; light mode keeps the classic `selection_box` blue.
    let outline = if editable {
        if dark_mode {
            pal.handle_border
        } else {
            pal.selection_box
        }
    } else {
        on_paper_muted(pal, dark_mode)
    };
    SelectionChrome {
        outline,
        outline_width: if editable { 1.5_f32 } else { 1.2_f32 },
        handle_fill: pal.surface,
        handle_border: pal.handle_border,
        // Visual handles are round and a touch larger than the old 9px squares; the 14px
        // hit radius in `selected_handle_at` is intentionally unchanged.
        handle_radius: 5.0_f32,
        handle_stroke: 1.6_f32,
        marquee_fill: pal.accent.gamma_multiply(0.12_f32),
        marquee_stroke: egui::Stroke::new(1.5_f32, outline),
        marquee_rounding: RADIUS_SM,
    }
}

/// Visual tokens for the crop-mode aperture: dimmed full-image context wash and heavy
/// bracket/T-bar affordances. The document paper is white in both themes, so brackets use the
/// strong handle ink rather than theme-dependent text colors.
#[derive(Clone, Copy, Debug)]
struct CropChrome {
    dim: egui::Color32,
    bracket: egui::Color32,
    bracket_width: f32,
    arm: f32,
}

fn crop_chrome(pal: &StudioPalette) -> CropChrome {
    CropChrome {
        dim: egui::Color32::from_rgba_unmultiplied(
            pal.paper_fill.r(),
            pal.paper_fill.g(),
            pal.paper_fill.b(),
            90,
        ),
        bracket: pal.handle_border,
        bracket_width: 3.0_f32,
        arm: 14.0_f32,
    }
}

/// Paint the shell of a floating canvas callout (inline editor cards and similar overlays):
/// soft shadow, paper surface and an accent ring. Used for rotated-frame/table edit cards so
/// they sit calmly above the pasteboard without hard-coded white RGBA values.
fn paint_canvas_callout(
    painter: &egui::Painter,
    pal: &StudioPalette,
    dark_mode: bool,
    rect: egui::Rect,
    rounding: f32,
    ring: egui::Color32,
) {
    let shadow = rect.translate(egui::vec2(0.0_f32, 2.0_f32)).expand(1.5_f32);
    painter.rect_filled(
        shadow,
        rounding,
        egui::Color32::from_black_alpha(if dark_mode { 110 } else { 38 }),
    );
    painter.rect_filled(rect, rounding, pal.paper_fill);
    painter.rect_stroke(rect, rounding, egui::Stroke::new(1.2_f32, ring));
}

// ============================================================================
// 8b. SHARED TEXT-LAYOUT INTEGRATION (canvas rendering helpers)
// ============================================================================

/// Column/padding geometry used by the shared layout core for one text frame, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TextFrameMetrics {
    /// `[top, right, bottom, left]` (sanitized, points).
    padding: [f32; 4],
    content_width: f32,
    content_height: f32,
    column_count: usize,
    column_gutter: f32,
    column_width: f32,
}

impl TextFrameMetrics {
    fn from_input(input: &text_layout::TextLayoutInput<'_>) -> Self {
        Self {
            padding: input.padding(),
            content_width: input.content_width(),
            content_height: input.content_height(),
            column_count: input.resolved_columns(),
            column_gutter: input.column_gutter(),
            column_width: input.column_width(),
        }
    }

    /// Left edge of `column` relative to the frame's left edge (points; padding included).
    fn column_x(&self, column: usize) -> f32 {
        let col = column.min(self.column_count.saturating_sub(1));
        self.padding[3] + col as f32 * (self.column_width + self.column_gutter)
    }
}

/// Column/padding geometry for one canvas TextFrame, derived from the same sanitized inputs the
/// shared layout cores use (`text_layout` and `rich_text` share this column formula). Used by the
/// rich/threaded renderer, column dividers and clips without running the legacy layout.
fn canvas_frame_metrics(
    frame_width_pt: f32,
    frame_height_pt: f32,
    padding_pt: [f32; 4],
    columns: usize,
    column_gutter_pt: f32,
) -> TextFrameMetrics {
    let input = text_layout::TextLayoutInput {
        text: "",
        frame_width: frame_width_pt,
        frame_height: frame_height_pt,
        padding_pt,
        columns,
        column_gutter_pt,
        font_size: 12.0_f32,
        line_height_factor: 1.0_f32,
        auto_shrink: false,
    };
    TextFrameMetrics::from_input(&input)
}

/// Result of laying out one canvas text frame with the shared core.
struct CanvasTextLayout {
    result: text_layout::TextLayoutResult,
    meta: Vec<text_layout::LineMeta>,
    metrics: TextFrameMetrics,
}

/// Build [`text_layout::TextLayoutInput`] for a canvas TextFrame, run the shared layout core
/// (wrapping, columns, auto-shrink) with the egui-backed measurer, and return both the result
/// and the geometry helpers needed for alignment / dividers / inline editing.
///
/// `frame_width_pt`/`frame_height_pt` and `padding_pt` are document points; measurement happens
/// at `font_size * zoom` pixels and is converted back to points (see [`EguiTextMeasurer`]).
#[allow(clippy::too_many_arguments)]
fn layout_canvas_text(
    ctx: &egui::Context,
    zoom: f32,
    font_family: &egui::FontFamily,
    text: &str,
    style: &TextStyle,
    frame_width_pt: f32,
    frame_height_pt: f32,
    padding_pt: [f32; 4],
    columns: usize,
    column_gutter_pt: f32,
) -> CanvasTextLayout {
    let measurer = EguiTextMeasurer {
        ctx,
        font_family: font_family.clone(),
        zoom,
    };
    let input = text_layout::TextLayoutInput {
        text,
        frame_width: frame_width_pt,
        frame_height: frame_height_pt,
        padding_pt,
        columns,
        column_gutter_pt,
        font_size: style.font_size,
        line_height_factor: style.line_height_factor,
        auto_shrink: style.auto_shrink_to_fit,
    };
    let metrics = TextFrameMetrics::from_input(&input);
    let (result, meta) = text_layout::layout_text_with_meta(&input, &measurer);
    CanvasTextLayout {
        result,
        meta,
        metrics,
    }
}

/// Horizontal offset (points) of a line of width `line_width_pt` inside its column.
/// Mirrors the core contract: `line.x` is the column's left edge, `line.width` the line's
/// advance width; alignment is applied by the consumer.
fn text_align_offset(align: HorizontalAlign, column_width_pt: f32, line_width_pt: f32) -> f32 {
    match align {
        HorizontalAlign::Left | HorizontalAlign::Justified => 0.0_f32,
        HorizontalAlign::Center => (column_width_pt - line_width_pt) * 0.5_f32,
        HorizontalAlign::Right => column_width_pt - line_width_pt,
    }
}

/// Vertical offset (points) for a column whose used height is `used_height_pt`.
/// Matches the historical canvas behaviour: each column is aligned inside the content height,
/// and overflowing columns are pinned to the top rather than shifted above the frame.
fn text_vertical_shift(align: VerticalAlign, content_height_pt: f32, used_height_pt: f32) -> f32 {
    match align {
        VerticalAlign::Top => 0.0_f32,
        VerticalAlign::Center => ((content_height_pt - used_height_pt) * 0.5_f32).max(0.0_f32),
        VerticalAlign::Bottom => (content_height_pt - used_height_pt).max(0.0_f32),
    }
}

/// Used height (points) of every column: `last_line.y + line_height - pad_top`.
fn text_column_heights(
    lines: &[text_layout::TextLayoutLine],
    column_count: usize,
    padding_top_pt: f32,
) -> Vec<f32> {
    let cols = column_count.max(1);
    let mut heights = vec![0.0_f32; cols];
    for line in lines {
        let c = line.column.min(cols - 1);
        let used = (line.y + line.line_height - padding_top_pt).max(0.0_f32);
        if used > heights[c] {
            heights[c] = used;
        }
    }
    heights
}

/// Which core lines should be stretched for `HorizontalAlign::Justified`.
///
/// Matches egui's historical justify behaviour: stretch lines that are not the last line of
/// their paragraph, not the last line of their column (each column was laid out as its own
/// justified job before), have at least two words, and actually have room to stretch.
fn justified_line_flags(
    lines: &[text_layout::TextLayoutLine],
    meta: &[text_layout::LineMeta],
    column_count: usize,
    column_width_pt: f32,
) -> Vec<bool> {
    let cols = column_count.max(1);
    let mut last_in_column = vec![usize::MAX; cols];
    for (i, line) in lines.iter().enumerate() {
        let c = line.column.min(cols - 1);
        last_in_column[c] = i;
    }
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let c = line.column.min(cols - 1);
            let not_last_in_paragraph = meta
                .get(i)
                .map(|m| !m.is_last_in_paragraph)
                .unwrap_or(false);
            let not_last_in_column = last_in_column[c] != i;
            let has_gap = column_width_pt - line.width > 0.05_f32;
            not_last_in_paragraph
                && not_last_in_column
                && has_gap
                && line.text.split_whitespace().count() >= 2
        })
        .collect()
}

/// Word placements for one justified line: `(word, x_offset_pt)` relative to the line start.
///
/// Inter-word whitespace is preserved in the natural width and the remaining space up to
/// `target_width_pt` is distributed evenly across the gaps. Returns `None` when the line has
/// fewer than two words or already fills the target (nothing to stretch).
fn justify_line_words<F: Fn(&str) -> f32>(
    line_text: &str,
    target_width_pt: f32,
    measure: F,
) -> Option<Vec<(String, f32)>> {
    if !target_width_pt.is_finite() || target_width_pt <= 0.0_f32 {
        return None;
    }
    let mut words: Vec<&str> = Vec::new();
    let mut separators: Vec<&str> = Vec::new();
    let mut rest = line_text;

    // Preserve leading whitespace (indentation at the start of a paragraph).
    let leading_len = rest.len() - rest.trim_start().len();
    let leading = &rest[..leading_len];
    rest = &rest[leading_len..];

    while !rest.is_empty() {
        let word_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, after) = rest.split_at(word_end);
        if word.is_empty() {
            break;
        }
        words.push(word);
        let ws_len = after.len() - after.trim_start().len();
        let (ws, after_ws) = after.split_at(ws_len);
        separators.push(ws);
        rest = after_ws;
    }
    if words.len() < 2 {
        return None;
    }

    let lead_w = if leading.is_empty() {
        0.0_f32
    } else {
        measure(leading).max(0.0_f32)
    };
    let word_widths: Vec<f32> = words.iter().map(|w| measure(w).max(0.0_f32)).collect();
    let sep_widths: Vec<f32> = separators
        .iter()
        .take(words.len() - 1)
        .map(|s| {
            if s.is_empty() {
                0.0_f32
            } else {
                measure(s).max(0.0_f32)
            }
        })
        .collect();
    let natural: f32 = lead_w + word_widths.iter().sum::<f32>() + sep_widths.iter().sum::<f32>();
    let extra = target_width_pt - natural;
    if extra <= 0.05_f32 {
        return None;
    }
    let gap_extra = extra / (words.len() - 1) as f32;

    let mut placements: Vec<(String, f32)> = Vec::with_capacity(words.len());
    let mut x = lead_w;
    for (i, word) in words.iter().enumerate() {
        placements.push(((*word).to_string(), x));
        x += word_widths[i];
        if i + 1 < words.len() {
            x += sep_widths[i] + gap_extra;
        }
    }
    Some(placements)
}

/// Screen-space anchor for a run of text, handling unrotated vs element-rotated placement.
#[derive(Clone, Copy, Debug)]
struct CanvasTextAnchor {
    /// Unrotated screen position of the run's top-left corner.
    anchor_unrotated: egui::Pos2,
    rotated: bool,
    rad: f32,
    center: egui::Pos2,
}

impl CanvasTextAnchor {
    fn new(anchor_unrotated: egui::Pos2, rotated: bool, rad: f32, center: egui::Pos2) -> Self {
        Self {
            anchor_unrotated,
            rotated,
            rad,
            center,
        }
    }

    /// World anchor of the glyph run (rotated about `center` when the element is rotated).
    fn world(&self) -> egui::Pos2 {
        if self.rotated {
            let local = self.anchor_unrotated - self.center;
            self.center
                + egui::vec2(
                    local.x * self.rad.cos() - local.y * self.rad.sin(),
                    local.x * self.rad.sin() + local.y * self.rad.cos(),
                )
        } else {
            self.anchor_unrotated
        }
    }

    /// Rotate an unrotated offset vector into world space.
    fn vec(&self, v: egui::Vec2) -> egui::Vec2 {
        if self.rotated {
            egui::vec2(
                v.x * self.rad.cos() - v.y * self.rad.sin(),
                v.x * self.rad.sin() + v.y * self.rad.cos(),
            )
        } else {
            v
        }
    }

    /// Rotate a run-local point (glyph-local pixels) into world space.
    fn point(&self, local: egui::Pos2) -> egui::Pos2 {
        self.world() + self.vec(local.to_vec2())
    }
}

/// Lay out one already-wrapped line (or one justified word) as a no-wrap galley with the
/// shared line height. `underline` is applied through egui's TextFormat (as before).
fn build_text_line_galley(
    painter: &egui::Painter,
    text: &str,
    font_id: &egui::FontId,
    line_height_px: f32,
    italic: bool,
    underline: egui::Stroke,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.wrap.break_anywhere = false;
    job.append(
        text,
        0.0_f32,
        egui::TextFormat {
            font_id: font_id.clone(),
            color: egui::Color32::PLACEHOLDER,
            italics: italic,
            underline,
            line_height: Some(line_height_px),
            ..Default::default()
        },
    );
    painter.layout_job(job)
}

/// Paint a text run with the historical canvas effects: drop shadow, 8-direction outline,
/// optional faux-bold second pass, all rotated with the element. The main text is drawn last.
#[allow(clippy::too_many_arguments)]
fn paint_text_run(
    painter: &egui::Painter,
    anchor: CanvasTextAnchor,
    galley: &std::sync::Arc<egui::Galley>,
    color: egui::Color32,
    shadow: Option<(egui::Vec2, egui::Color32)>,
    outline: Option<(f32, egui::Color32)>,
    faux_bold: Option<egui::Vec2>,
) {
    let world = anchor.world();
    let emit = |offset_unrotated: egui::Vec2, col: egui::Color32| {
        let mut ts =
            egui::epaint::TextShape::new(world + anchor.vec(offset_unrotated), galley.clone(), col);
        ts.override_text_color = Some(col);
        if anchor.rotated {
            ts.angle = anchor.rad;
        }
        painter.add(egui::Shape::Text(ts));
    };
    if let Some((off, s_col)) = shadow {
        emit(off, s_col);
    }
    if let Some((ow, out_c)) = outline {
        let d = ow * std::f32::consts::FRAC_1_SQRT_2;
        for (dx, dy) in [
            (-ow, 0.0_f32),
            (ow, 0.0_f32),
            (0.0_f32, -ow),
            (0.0_f32, ow),
            (-d, -d),
            (d, -d),
            (-d, d),
            (d, d),
        ] {
            emit(egui::vec2(dx, dy), out_c);
        }
    }
    emit(egui::vec2(0.0_f32, 0.0_f32), color);
    if let Some(off) = faux_bold {
        emit(off, color);
    }
}

/// Draw a single manual underline segment (used for justified lines, where per-word
/// formatting would leave gaps at the stretched word spaces).
fn paint_text_underline(
    painter: &egui::Painter,
    anchor: CanvasTextAnchor,
    y_local: f32,
    x0: f32,
    x1: f32,
    stroke: egui::Stroke,
) {
    if x1 > x0 && stroke.width > 0.0_f32 {
        painter.line_segment(
            [
                anchor.point(egui::pos2(x0, y_local)),
                anchor.point(egui::pos2(x1, y_local)),
            ],
            stroke,
        );
    }
}

/// Draw the manual strikethrough segments for a line. Each span is `(x0, x1, y)` in
/// run-local pixels (glyph row coordinates) relative to the run's unrotated anchor.
fn paint_text_strikethrough(
    painter: &egui::Painter,
    anchor: CanvasTextAnchor,
    spans: &[(f32, f32, f32)],
    stroke: egui::Stroke,
) {
    for &(x0, x1, y) in spans {
        painter.line_segment(
            [
                anchor.point(egui::pos2(x0, y)),
                anchor.point(egui::pos2(x1, y)),
            ],
            stroke,
        );
    }
}

/// Per-span line box height (screen pixels) for the rich renderer.
///
/// `RichSpan::style` carries the base line-height factor and the span's final font size. Each
/// span is painted as its own galley, so using the span's own font size (rather than the line's
/// maximum height) keeps underline/strikethrough aligned with that span's glyphs; glyphs are
/// top-aligned at `line.y`, matching the rich engine's line-box contract.
fn rich_span_line_height_px(style: &TextStyle, zoom: f32) -> f32 {
    let factor = if style.line_height_factor.is_finite() && style.line_height_factor > 0.0_f32 {
        style.line_height_factor.clamp(0.05_f32, 100.0_f32)
    } else {
        1.0_f32
    };
    let size = if style.font_size.is_finite() {
        style.font_size.max(0.5_f32)
    } else {
        12.0_f32
    };
    ((size * factor).max(0.01_f32)) * zoom.max(0.01_f32)
}

/// Paint the empty-frame placeholder hint shared by the legacy and rich render paths.
fn paint_text_placeholder_hint(
    painter: &egui::Painter,
    r_screen: egui::Rect,
    pad_l: f32,
    pad_t: f32,
    wrap_width: f32,
    font_id: egui::FontId,
    color: egui::Color32,
) {
    let mut hint_job = egui::text::LayoutJob::default();
    hint_job.wrap.max_width = wrap_width;
    let hint_fmt = egui::TextFormat {
        font_id,
        color,
        italics: true,
        ..Default::default()
    };
    hint_job.append("Type your text content here...", 0.0, hint_fmt);
    let hint_galley = painter.layout_job(hint_job);
    let shape = egui::epaint::TextShape::new(
        egui::pos2(r_screen.left() + pad_l, r_screen.top() + pad_t),
        hint_galley,
        color,
    );
    painter.add(egui::Shape::Text(shape));
}

/// Paint the rich-layout lines of one frame.
///
/// `RichSpan::x` / `RichLine::y` are final frame-relative points (padding, column, alignment,
/// justification, vertical alignment and auto-shrink already applied), so each span is drawn
/// independently at `(span.x, line.y)`. Per-span font family/size/bold/italic/color (with element
/// opacity), shadow, outline, underline, strikethrough and faux-bold are honored; rotations use
/// the same `CanvasTextAnchor` math as the legacy path. Unrotated text is clipped to its column
/// and rotated text is unclipped, matching legacy parity.
#[allow(clippy::too_many_arguments)]
/// Draw one Word-style nonprinting mark at a frame-local point. The glyph stays upright even in a
/// rotated frame, matching the "it's a diagnostic overlay, not part of the text" intent.
fn paint_formatting_mark_at(
    painter: &egui::Painter,
    r_screen: egui::Rect,
    zoom: f32,
    rad: f32,
    center: egui::Pos2,
    local_x: f32,
    local_y: f32,
    glyph: &str,
    color: egui::Color32,
) {
    let anchor = CanvasTextAnchor::new(
        egui::pos2(
            r_screen.left() + local_x * zoom,
            r_screen.top() + local_y * zoom,
        ),
        rad != 0.0_f32,
        rad,
        center,
    );
    painter.text(
        anchor.world(),
        egui::Align2::LEFT_CENTER,
        glyph,
        egui::FontId::new(
            (9.0_f32 * zoom).max(6.0_f32),
            egui::FontFamily::Proportional,
        ),
        color,
    );
}

/// Word-like Show/Hide marks on rich text: a pilcrow at the end of every paragraph and a middle
/// dot for every space/tab cell. View-only; never exported.
#[allow(clippy::too_many_arguments)]
fn paint_rich_formatting_marks(
    painter: &egui::Painter,
    lines: &[crate::rich_text::RichLine],
    r_screen: egui::Rect,
    zoom: f32,
    rad: f32,
    center: egui::Pos2,
    color: egui::Color32,
) {
    let dot_radius = (0.9_f32 * zoom).max(0.5_f32);
    for line in lines {
        let mark_y = line.y + line.height * 0.55_f32;
        if line.is_last_in_paragraph {
            paint_formatting_mark_at(
                painter,
                r_screen,
                zoom,
                rad,
                center,
                line.x + line.width + 2.0_f32,
                mark_y,
                "¶",
                color,
            );
        }
        for span in &line.spans {
            if span.text.is_empty()
                || !span
                    .text
                    .chars()
                    .all(|ch| ch == ' ' || ch == '\t' || ch == '\u{00A0}')
            {
                continue;
            }
            let count = span.text.chars().count().max(1) as f32;
            for index in 0..(count as usize) {
                let local_x = span.x + span.width * (index as f32 + 0.5_f32) / count;
                let anchor = CanvasTextAnchor::new(
                    egui::pos2(
                        r_screen.left() + local_x * zoom,
                        r_screen.top() + mark_y * zoom,
                    ),
                    rad != 0.0_f32,
                    rad,
                    center,
                );
                painter.circle_filled(anchor.world(), dot_radius, color);
            }
        }
    }
}

/// Show/Hide paragraph marks for the legacy plain-text painter. Space dots stay a rich-text
/// refinement because legacy lines expose only one pre-measured string, not whitespace spans.
#[allow(clippy::too_many_arguments)]
fn paint_legacy_formatting_marks(
    painter: &egui::Painter,
    lines: &[text_layout::TextLayoutLine],
    meta: &[text_layout::LineMeta],
    r_screen: egui::Rect,
    zoom: f32,
    rad: f32,
    center: egui::Pos2,
    metrics: TextFrameMetrics,
    style: &TextStyle,
    vertical_align: VerticalAlign,
    col_heights: &[f32],
    color: egui::Color32,
) {
    for (index, line) in lines.iter().enumerate() {
        if !meta
            .get(index)
            .map(|info| info.is_last_in_paragraph)
            .unwrap_or(false)
        {
            continue;
        }
        let column = line.column.min(metrics.column_count.saturating_sub(1));
        let used_h = col_heights.get(column).copied().unwrap_or(0.0_f32);
        let v_shift = text_vertical_shift(vertical_align, metrics.content_height, used_h);
        let align_offset = text_align_offset(style.align, metrics.column_width, line.width);
        paint_formatting_mark_at(
            painter,
            r_screen,
            zoom,
            rad,
            center,
            line.x + align_offset + line.width + 2.0_f32,
            line.y + v_shift + line.line_height * 0.55_f32,
            "¶",
            color,
        );
    }
}

/// Build the no-wrap layout job the rich painter uses for one span. The WYSIWYG editor galley
/// reuses this exact job for its per-span glyph metrics, so caret/selection geometry follows the
/// glyph advances the underlay actually paints. Returns the job and the span's line-box height
/// (screen pixels) for underline placement.
fn rich_span_layout_job(
    span: &RichSpan,
    zoom: f32,
    valid_font_families: &std::collections::HashSet<String>,
) -> (egui::text::LayoutJob, f32) {
    let style = &span.style;
    let font_family = resolve_safe_font_family(
        valid_font_families,
        &style.font_family,
        style.bold,
        style.italic,
    );
    let font_size_px = (if style.font_size.is_finite() {
        style.font_size.max(0.5_f32)
    } else {
        12.0_f32
    }) * zoom;
    let font_id = egui::FontId::new(font_size_px.max(0.5_f32), font_family);
    let line_height_px = rich_span_line_height_px(style, zoom);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.wrap.break_anywhere = false;
    job.append(
        &span.text,
        0.0_f32,
        egui::TextFormat {
            font_id,
            color: egui::Color32::PLACEHOLDER,
            italics: style.italic,
            underline: egui::Stroke::NONE,
            line_height: Some(line_height_px),
            ..Default::default()
        },
    );
    (job, line_height_px)
}

#[allow(clippy::too_many_arguments)]
fn paint_rich_text_lines(
    painter: &egui::Painter,
    elem_op: f32,
    lines: &[crate::rich_text::RichLine],
    r_screen: egui::Rect,
    zoom: f32,
    rad: f32,
    center: egui::Pos2,
    metrics: TextFrameMetrics,
    valid_font_families: &std::collections::HashSet<String>,
) {
    let opacity = elem_op.clamp(0.0_f32, 1.0_f32);
    let apply_op = |c: [u8; 4]| -> egui::Color32 {
        let a = ((c[3] as f32) * opacity).round() as u8;
        egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a)
    };
    let zoom = if zoom.is_finite() {
        zoom.max(0.01_f32)
    } else {
        1.0_f32
    };
    let rotated = rad != 0.0_f32;
    let pad_t_screen = metrics.padding[0] * zoom;
    let usable_h_screen = metrics.content_height * zoom;
    let col_w_screen = metrics.column_width * zoom;

    for line in lines {
        if line.spans.is_empty() {
            continue;
        }
        let column = line.column.min(metrics.column_count.saturating_sub(1));
        let col_painter = if rotated {
            painter.clone()
        } else {
            let col_left_screen = r_screen.left() + metrics.column_x(column) * zoom;
            let col_clip = egui::Rect::from_min_size(
                egui::pos2(col_left_screen - 1.0_f32, r_screen.top() + pad_t_screen),
                egui::vec2(col_w_screen + 2.0_f32, usable_h_screen),
            )
            .intersect(r_screen.expand(1.0_f32));
            painter.with_clip_rect(col_clip)
        };
        let line_top_screen = r_screen.top() + line.y * zoom;
        for span in &line.spans {
            if span.text.is_empty() {
                continue;
            }
            let style = &span.style;
            let span_anchor = egui::pos2(r_screen.left() + span.x * zoom, line_top_screen);
            let anchor = CanvasTextAnchor::new(span_anchor, rotated, rad, center);
            // Decorations are drawn manually across the span's laid-out width below, because rich
            // whitespace spans can be widened by justification.
            let (layout_job, line_height_px) =
                rich_span_layout_job(span, zoom, valid_font_families);
            let galley = col_painter.layout_job(layout_job);
            let tc = apply_op(style.color);
            let shadow = if style.shadow.enabled {
                Some((
                    egui::vec2(style.shadow.offset_x * zoom, style.shadow.offset_y * zoom),
                    apply_op(style.shadow.color),
                ))
            } else {
                None
            };
            let outline = if style.outline_width > 0.0_f32 && style.outline_color[3] > 0 {
                Some((
                    (style.outline_width * zoom).max(0.5_f32),
                    apply_op(style.outline_color),
                ))
            } else {
                None
            };
            let faux_bold = if style.bold
                && !valid_font_families.contains(&format!("{}-Bold", style.font_family))
            {
                Some(egui::vec2(0.6_f32 * zoom, 0.0_f32))
            } else {
                None
            };
            paint_text_run(
                &col_painter,
                anchor,
                &galley,
                tc,
                shadow,
                outline,
                faux_bold,
            );

            if style.underline || style.strikethrough {
                if let Some(row) = galley.rows.first() {
                    let underline_y = row
                        .glyphs
                        .first()
                        .map(|glyph| glyph.logical_rect().bottom())
                        .unwrap_or(line_height_px * 0.9_f32);
                    let strike_y = row.rect.center().y;
                    let span_width_px = (span.width * zoom).max(0.0_f32);
                    if style.underline {
                        paint_text_underline(
                            &col_painter,
                            anchor,
                            underline_y,
                            0.0_f32,
                            span_width_px,
                            egui::Stroke::new(1.2_f32 * zoom, tc),
                        );
                    }
                    if style.strikethrough {
                        paint_text_strikethrough(
                            &col_painter,
                            anchor,
                            &[(0.0_f32, span_width_px, strike_y)],
                            egui::Stroke::new((style.font_size * 0.08_f32 * zoom).max(1.2_f32), tc),
                        );
                    }
                }
            }
        }
    }
}

/// Character-run styling inputs shared by the inline editor overlay's measure job and its visible
/// `TextEdit` job. Runs are UTF-8 byte offsets into the raw story text (the string the `TextEdit`
/// edits), so the overlay can style each resolved section without changing the string or its line
/// breaks; egui's caret/selection indices therefore stay aligned with the raw text.
#[derive(Clone)]
struct InlineEditorStyleContext {
    /// Sanitized base style the runs resolve against.
    base_style: TextStyle,
    /// Base font already scaled by auto-fit and zoom, so run-free text keeps the exact metrics of
    /// the shared canvas layout.
    base_font_id: egui::FontId,
    /// Base text colour of the editor overlay (element opacity is applied when painting shadows/
    /// outlines, not here).
    base_color: egui::Color32,
    /// Inline runs indexed into the raw story text.
    runs: Vec<TextStyleRun>,
    /// Document character styles the runs resolve against.
    character_styles: Vec<DocumentCharacterStyle>,
    /// Registered font families used to resolve a run's bold/italic family variant.
    valid_font_families: std::collections::HashSet<String>,
    /// Auto-fit scale relative to the base style (fitted size / base size), applied to run sizes so
    /// the editor keeps the committed size ratios.
    font_scale: f32,
    /// Canvas zoom (screen px per document pt).
    zoom: f32,
    /// Fixed line height (screen px) shared by every section so differing run sizes never make the
    /// editor's rows uneven. `None` keeps egui's font metrics (tests / callers without a fixed
    /// height).
    line_height_px: Option<f32>,
}

/// Per-job layout settings. The measure job and the visible `TextEdit` job share one
/// [`InlineEditorStyleContext`] but differ in wrap width, alignment, colour override and
/// decorations.
struct InlineEditorJobSpec<'a> {
    context: &'a InlineEditorStyleContext,
    text: &'a str,
    wrap_max_width: f32,
    halign: egui::Align,
    justify: bool,
    /// Replaces every section's colour. The measure job uses `Color32::PLACEHOLDER` so the live
    /// shadow/outline `TextShape`s can recolour it; the visible job keeps the resolved run colours.
    color_override: Option<egui::Color32>,
    /// Emit decorative styling: underline/strikethrough strokes and egui's synthetic italic slant.
    /// The measure galley only feeds the shadow/outline pass, so it leaves these off, matching the
    /// pre-run editor (bold/italic still select the corresponding font family there).
    decorations: bool,
    /// True only when `text` is the raw story string the runs index; false falls back to base-only
    /// styling for the whole string.
    use_run_style: bool,
}

/// Decide whether the inline editor may apply run styling to `layout_text`.
///
/// Runs are byte offsets into the raw story text. The editor's `TextEdit` shows that raw string
/// (tokens unexpanded), so the two line up and runs are used. A token-expanded preview string, or a
/// string that no longer matches the pre-edit snapshot the runs were captured against (egui
/// re-lays out after mutating the text within the same frame), has different offsets; mapping runs
/// onto it would put styles on the wrong characters, so those cases fall back to base-only styling
/// for that layout and the adjusted runs are picked up on the next frame.
fn inline_editor_use_run_styling(
    layout_text: &str,
    run_indexed_text: &str,
    runs: &[TextStyleRun],
) -> bool {
    !runs.is_empty() && layout_text == run_indexed_text
}

/// Auto-fit scale (fitted / base font size) applied to run sizes in the editor overlay. Degenerate
/// sizes fall back to `1.0` so a bad style can never scale text to zero/NaN.
fn inline_editor_font_scale(fitted_size: f32, base_style: &TextStyle) -> f32 {
    let base_size = base_style.font_size;
    if fitted_size.is_finite()
        && fitted_size > 0.0_f32
        && base_size.is_finite()
        && base_size > 0.0_f32
    {
        let scale = fitted_size / base_size;
        if scale.is_finite() && scale > 0.0_f32 {
            scale
        } else {
            1.0_f32
        }
    } else {
        1.0_f32
    }
}

/// Build one egui `TextFormat` for a section resolved by [`build_inline_editor_job`].
fn inline_editor_text_format(
    style: &TextStyle,
    is_base: bool,
    spec: &InlineEditorJobSpec<'_>,
) -> egui::TextFormat {
    let context = spec.context;
    let color = spec.color_override.unwrap_or_else(|| {
        if is_base {
            context.base_color
        } else {
            egui::Color32::from_rgba_unmultiplied(
                style.color[0],
                style.color[1],
                style.color[2],
                style.color[3],
            )
        }
    });
    let font_id = if is_base {
        // Keep the exact base font (family encoding bold/italic, fitted size, zoom) so text with
        // no runs renders byte-identically to the pre-run editor.
        context.base_font_id.clone()
    } else {
        let family = resolve_safe_font_family(
            &context.valid_font_families,
            &style.font_family,
            style.bold,
            style.italic,
        );
        let mut size_px = style.font_size * context.font_scale * context.zoom;
        if !size_px.is_finite() || size_px <= 0.0_f32 {
            size_px = context.base_font_id.size.max(0.5_f32);
        }
        egui::FontId::new(size_px.max(0.5_f32), family)
    };
    let decoration = |on: bool| -> egui::Stroke {
        if spec.decorations && on {
            egui::Stroke::new(1.2_f32 * context.zoom, color)
        } else {
            egui::Stroke::NONE
        }
    };
    egui::TextFormat {
        font_id,
        color,
        italics: spec.decorations && style.italic,
        underline: decoration(style.underline),
        strikethrough: decoration(style.strikethrough),
        line_height: context.line_height_px,
        ..Default::default()
    }
}

/// Build a `LayoutJob` for the inline editor overlay from the resolved character-run sections.
///
/// Sections only split the job's string; the text itself (and therefore every newline, token and
/// byte/char offset) is untouched, so egui's caret and selection mapping still matches the edited
/// string. Offsets come from [`crate::model::resolve_text_runs`], which resolves the base style plus
/// character-style overrides per range and defensively clips runs to the text length, snaps them to
/// UTF-8 boundaries, resolves overlaps last-wins, drops unknown style ids and merges touching
/// same-style runs. If the resolved sections do not tile `text`, or `use_run_style` is false (token
/// preview / stale runs), the whole string uses the base style. An empty string still gets one
/// (empty) base section so a fixed line height keeps the caret row visible.
fn build_inline_editor_job(spec: &InlineEditorJobSpec<'_>) -> egui::text::LayoutJob {
    let context = spec.context;
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = spec.wrap_max_width;
    job.wrap.break_anywhere = false;
    job.halign = spec.halign;
    job.justify = spec.justify;

    let mut sections: Vec<(usize, usize, TextStyle)> =
        if spec.use_run_style && !context.runs.is_empty() {
            crate::model::resolve_text_runs(
                spec.text,
                &context.base_style,
                &context.runs,
                &context.character_styles,
            )
        } else {
            Vec::new()
        };
    let tiles_text = !sections.is_empty()
        && sections.first().is_some_and(|(start, _, _)| *start == 0)
        && sections
            .last()
            .is_some_and(|(_, end, _)| *end == spec.text.len())
        && sections.windows(2).all(|pair| pair[0].1 == pair[1].0)
        && sections
            .iter()
            .all(|(start, end, _)| start < end && spec.text.get(*start..*end).is_some());
    if !tiles_text {
        sections = vec![(0, spec.text.len(), context.base_style.clone())];
    }
    for (start, end, style) in sections {
        let Some(section_text) = spec.text.get(start..end) else {
            continue;
        };
        let is_base = style == context.base_style;
        let format = inline_editor_text_format(&style, is_base, spec);
        job.append(section_text, 0.0_f32, format);
    }
    job
}

// ============================================================================
// Phase 5 WYSIWYG inline editor: committed rich layout as the editor's geometry
// ============================================================================

/// Captured before the mutable page borrow. `spec` is the active anchor frame's flow spec and
/// `underlay` its committed rich layout for the pre-edit text (painted as the underlay; an empty
/// story gets one synthetic caret-only line with no spans). Threaded stories also carry every
/// chain frame's spec and the anchor's index. The layouter re-runs the rich engine across the
/// whole chain for the live string, so cursor/selection geometry never lags an in-frame edit.
struct WysiwygEditorPlan {
    spec: FlowFrameSpec,
    underlay: StoryFrameLayout,
    raw_text: String,
    /// Auto-size mode of the frame; the layouter recomputes fitted dimensions live for the string
    /// egui currently holds, then lays that string out with the fitted spec.
    /// Threaded plans store `Fixed` because linked chains ignore their frames' stored auto-size.
    auto_size: crate::model::TextAutoSize,
    /// All flow specs for a threaded story in story order; empty for the standalone editor path.
    chain_specs: Vec<FlowFrameSpec>,
    /// Index of the active caret/underlay frame in `chain_specs` (0 for standalone).
    anchor_index: usize,
}

/// Capture the pre-edit thread plan for one active anchor frame. The story head supplies the raw
/// text/style body and runs; every chain frame supplies its own spec/layout, and the anchor frame
/// supplies the underlay lines actually painted under the editor.
fn build_wysiwyg_thread_plan(
    scope: &crate::text_story::StoryScope<'_>,
    head_id: ElementId,
    anchor_id: ElementId,
    render_page_index: usize,
    measurer: &dyn crate::rich_text::RichTextMeasurer,
) -> Option<WysiwygEditorPlan> {
    let (story_head, chain) = scope.chain(head_id);
    if story_head != head_id || chain.len() < 2 {
        return None;
    }
    if !wysiwyg_thread_static_eligible(scope, head_id, &chain) {
        return None;
    }
    let head_elem = scope.element(head_id)?;
    let ElementPayload::TextFrame { text, style, .. } = &head_elem.payload else {
        return None;
    };
    let chain_layout: StoryChainLayout =
        scope.layout_chain(render_page_index, head_id, measurer)?;
    if chain_layout.chain.len() != chain.len()
        || chain_layout.specs.len() != chain.len()
        || chain_layout.layouts.len() != chain.len()
    {
        return None;
    }
    let anchor_index = chain_layout.chain.iter().position(|id| *id == anchor_id)?;
    let frame_lines = wysiwyg_thread_frame_lines(
        text,
        &chain_layout.specs,
        &chain_layout.layouts,
        anchor_index,
        style,
    )?;
    let spec = chain_layout.specs.get(anchor_index)?.clone();
    let anchor_layout = chain_layout.layouts.get(anchor_index)?;
    let underlay = StoryFrameLayout {
        head_id,
        frame_index: anchor_index,
        chain_len: chain.len(),
        is_continuation: anchor_index > 0,
        empty_story: chain_layout.empty_story,
        lines: frame_lines.get(anchor_index)?.clone(),
        font_size: anchor_layout.font_size,
        overflow: anchor_layout.overflow,
        has_more: anchor_layout.has_more,
        base_style: style.clone(),
    };
    Some(WysiwygEditorPlan {
        spec,
        underlay,
        raw_text: text.clone(),
        // Linked stories ignore per-frame stored auto-size; only the chain geometry participates.
        auto_size: crate::model::TextAutoSize::Fixed,
        chain_specs: chain_layout.specs,
        anchor_index,
    })
}

/// Placeholder hint text inserted by the app; the editor clears it on the first click, so it must
/// never enter the WYSIWYG raw-to-glyph mapping.
fn text_is_placeholder_content(text: &str) -> bool {
    text.contains("Type your text content")
        || text.contains("Type type your content")
        || text.contains("Add a heading")
        || text.contains("Add a little bit of body text")
}

/// Text-level constraints for the WYSIWYG editor. A token (`{#...}`) expands to different text
/// before the committed layout runs and placeholder hints are cleared on click, so both keep the
/// legacy editor. Tabs stay raw characters: the rich engine measures a kept tab as egui's fixed
/// tab-advance glyph, and the WYSIWYG rows represent every raw tab exactly once (dropped whitespace
/// stays hidden); no custom tab stops are introduced.
fn wysiwyg_text_eligible(text: &str) -> bool {
    !text.contains("{#") && !text_is_placeholder_content(text)
}

/// Static frame subset whose committed layout is the rich layout and can be mapped onto raw
/// characters: one standalone, unrotated text frame with 1..=6 columns. Vertical alignment
/// (top/center/bottom), justified alignment, auto-shrink-to-fit, auto-size (FitHeight/FitBoth),
/// artistic/no-wrap and multi-column frames are supported by the geometry below; geometric fit,
/// multi-column caret/selection interaction and live auto-size fitting are validated per string.
///
/// `rich_active` mirrors the canvas renderer's decision to paint this frame through the rich/flow
/// engine. Plain frames (legacy text layout) and every feature not listed here keep the existing
/// editor bit-for-bit. Character runs, hyphenation, wrap obstacles, first-line indent, paragraph
/// spacing, justification, auto-shrink, auto-size, artistic/no-wrap, shadow/outline, empty stories
/// and master-page frames (when token-free) are supported by the row mapping below.
fn wysiwyg_editor_static_eligible(
    elem: &LayoutElement,
    chain_len: usize,
    rich_active: bool,
) -> bool {
    if !rich_active || chain_len != 1 {
        return false;
    }
    if !elem.rotation_deg.is_finite() || elem.rotation_deg.abs() > 0.001_f32 {
        return false;
    }
    let ElementPayload::TextFrame {
        text,
        columns,
        flow_prev,
        flow_next,
        ..
    } = &elem.payload
    else {
        return false;
    };
    flow_prev.is_none()
        && flow_next.is_none()
        && (1..=crate::rich_text::MAX_RICH_COLUMNS).contains(columns)
        && wysiwyg_text_eligible(text)
}

/// Static subset for threaded WYSIWYG stories. Each linked frame must stay in the simple geometry
/// envelope: 1..=6 columns, unrotated, positive finite size, no negative hanging indent, and every
/// linked frame must exist. Linked stories ignore artistic/no-wrap and stored auto-size modes; the
/// chain uses each frame's stored width/height, so those modes are treated as fixed here. Story
/// text is the head frame's raw text; continuation payload text is ignored by the story engine and
/// therefore not part of this mapping. Overflow, column usability and empty-frame geometry are
/// checked per string by the layout validation below.
///
/// Cross-page chains are accepted. The editor stays hosted on the story head's active page and
/// does not auto-navigate when the caret moves into a continuation on another page; that preserves
/// the existing threaded editor's anchor/page behavior.
fn wysiwyg_thread_static_eligible(
    scope: &crate::text_story::StoryScope<'_>,
    head_id: ElementId,
    chain: &[ElementId],
) -> bool {
    if chain.len() < 2 {
        return false;
    }
    let Some(head_elem) = scope.element(head_id) else {
        return false;
    };
    let ElementPayload::TextFrame { text, .. } = &head_elem.payload else {
        return false;
    };
    if !wysiwyg_text_eligible(text) {
        return false;
    }
    for id in chain {
        let Some(elem) = scope.element(*id) else {
            return false;
        };
        if !elem.rotation_deg.is_finite() || elem.rotation_deg.abs() > 0.001_f32 {
            return false;
        }
        if !elem.width.is_finite()
            || !elem.height.is_finite()
            || elem.width <= 0.0_f32
            || elem.height <= 0.0_f32
        {
            return false;
        }
        let ElementPayload::TextFrame {
            columns,
            first_line_indent_pt,
            ..
        } = &elem.payload
        else {
            return false;
        };
        if !(1..=crate::rich_text::MAX_RICH_COLUMNS).contains(columns) {
            return false;
        }
        if !first_line_indent_pt.is_finite() || *first_line_indent_pt < 0.0_f32 {
            return false;
        }
    }
    true
}

/// True when any frame in a threaded chain uses more than one column. Such chains need the
/// column-aware interaction layer even while the active anchor frame itself has one column,
/// because keyboard navigation can cross into a later frame's columns.
fn wysiwyg_thread_has_multicolumn(specs: &[FlowFrameSpec]) -> bool {
    specs.iter().any(|spec| spec.resolved_columns() > 1)
}

/// One raw character's place in a WYSIWYG editor row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WysiwygGlyphPlan {
    /// The character is painted by `spans[span_index].text` at char index `char_index`.
    Span {
        span_index: usize,
        char_index: usize,
        ch: char,
    },
    /// The character has no painted glyph (soft hyphen, dropped whitespace, `\r` of a CRLF break).
    /// The galley positions it at the next painted glyph's x, or at the row's right edge when no
    /// painted glyph follows (after any inserted hyphen).
    Hidden { ch: char },
}

/// One visual line of the editor galley derived from a rich line: every raw character it owns, in
/// source order, plus whether a paragraph newline follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WysiwygRowPlan {
    glyphs: Vec<WysiwygGlyphPlan>,
    ends_with_newline: bool,
}

/// Regroup the raw story characters onto the rich layout's visual lines.
///
/// A line owns the raw bytes from the previous line's `source_resume` through its own
/// `source_resume` (the final line must reach `text.len()`), minus a trailing `\n` paragraph break,
/// which becomes the row's implicit newline. Leading/trailing dropped whitespace and soft hyphens
/// become [`WysiwygGlyphPlan::Hidden`] glyphs; visible characters map 1:1 onto the line's span text
/// (which has soft hyphens removed and may carry an inserted hyphenation `-` with no raw source
/// character). The returned rows rebuild the raw text exactly; `None` means the layout cannot be
/// represented losslessly and the caller must fall back to the legacy editor.
fn plan_wysiwyg_rows(text: &str, lines: &[RichLine]) -> Option<Vec<WysiwygRowPlan>> {
    let lines: Vec<&RichLine> = lines.iter().collect();
    plan_wysiwyg_rows_refs(text, &lines)
}

fn plan_wysiwyg_rows_refs(text: &str, lines: &[&RichLine]) -> Option<Vec<WysiwygRowPlan>> {
    let mut rows: Vec<WysiwygRowPlan> = Vec::with_capacity(lines.len());
    let mut previous_end = 0usize;
    for line in lines {
        let resume = line.source_resume;
        if resume < previous_end || resume > text.len() || !text.is_char_boundary(resume) {
            return None;
        }
        // A paragraph's last line consumes the newline that closes its raw segment; the newline is
        // represented by `ends_with_newline` rather than a glyph (egui's row contract). A `\r`
        // before it stays a hidden glyph of this row.
        let mut glyph_end = resume;
        let ends_with_newline = line.is_last_in_paragraph
            && glyph_end > previous_end
            && text.as_bytes().get(glyph_end - 1) == Some(&b'\n');
        if ends_with_newline {
            glyph_end -= 1;
        }
        if glyph_end < previous_end || !text.is_char_boundary(glyph_end) {
            return None;
        }
        let (source_start, source_end) = (line.source_start, line.source_end);
        if source_start < previous_end
            || source_end < source_start
            || source_end > glyph_end
            || !text.is_char_boundary(source_start)
            || !text.is_char_boundary(source_end)
        {
            return None;
        }
        let row_source = &text[previous_end..glyph_end];
        // A visual line never owns a hard newline; the only newline in a line's segment is the
        // paragraph break stripped above.
        if row_source.contains('\n') {
            return None;
        }
        let visible_raw = &text[source_start..source_end];
        let mut visible = String::with_capacity(visible_raw.len());
        for ch in visible_raw.chars() {
            if ch != '\u{00AD}' {
                visible.push(ch);
            }
        }
        // Rendered characters in span order. Spans strip soft hyphens; a used hyphenation break
        // appends a `-` to the last span without a raw source character.
        let mut rendered: Vec<(usize, usize, char)> = Vec::new();
        for (span_index, span) in line.spans.iter().enumerate() {
            for (char_index, ch) in span.text.chars().enumerate() {
                rendered.push((span_index, char_index, ch));
            }
        }
        let rendered_text: String = rendered.iter().map(|(_, _, ch)| *ch).collect();
        let visible_chars = visible.chars().count();
        let synthetic_hyphen = if rendered_text == visible {
            false
        } else if rendered.len() == visible_chars + 1
            && rendered_text.ends_with('-')
            && rendered_text[..rendered_text.len() - 1] == visible
        {
            true
        } else {
            return None;
        };
        if rendered.len() != visible_chars + usize::from(synthetic_hyphen) {
            return None;
        }
        let mut glyphs = Vec::with_capacity(row_source.chars().count());
        // Bytes before the first visible character (dropped leading whitespace / soft hyphens)
        // stay at the start of this row.
        for ch in text[previous_end..source_start].chars() {
            glyphs.push(WysiwygGlyphPlan::Hidden { ch });
        }
        let mut visible_index = 0usize;
        for ch in visible_raw.chars() {
            if ch == '\u{00AD}' {
                glyphs.push(WysiwygGlyphPlan::Hidden { ch });
                continue;
            }
            let (span_index, char_index, rendered_ch) = *rendered.get(visible_index)?;
            if rendered_ch != ch {
                return None;
            }
            glyphs.push(WysiwygGlyphPlan::Span {
                span_index,
                char_index,
                ch,
            });
            visible_index += 1;
        }
        if visible_index != visible_chars {
            return None;
        }
        // Bytes after the last visible character (dropped trailing whitespace, trailing soft
        // hyphens, the `\r` of a CRLF break) close the row.
        for ch in text[source_end..glyph_end].chars() {
            glyphs.push(WysiwygGlyphPlan::Hidden { ch });
        }
        rows.push(WysiwygRowPlan {
            glyphs,
            ends_with_newline,
        });
        previous_end = resume;
    }
    if previous_end != text.len() {
        return None;
    }
    // Lossless-cover invariant: rebuild the raw story from the rows. This catches byte/char order
    // or newline placement mistakes before egui's cursor mapping can see them.
    let mut rebuilt = String::with_capacity(text.len());
    for row in &rows {
        for glyph in &row.glyphs {
            rebuilt.push(match glyph {
                WysiwygGlyphPlan::Span { ch, .. } | WysiwygGlyphPlan::Hidden { ch } => *ch,
            });
        }
        if row.ends_with_newline {
            rebuilt.push('\n');
        }
    }
    if rebuilt != text {
        return None;
    }
    Some(rows)
}

/// Fit check for the custom galley: every rich line box must lie inside the frame's content box.
/// The editor maps rows relative to the content box and has no scroll, so lines that hang into the
/// padding (e.g. a negative first-line indent), or overflow horizontally or vertically, fall back.
fn wysiwyg_row_geometry_supported(lines: &[RichLine], spec: &FlowFrameSpec) -> bool {
    if lines.is_empty() {
        return false;
    }
    let padding = spec.padding();
    let content_width = spec.content_width();
    let content_height = spec.content_height();
    const EPS: f32 = 0.05_f32;
    for line in lines {
        if line.column >= spec.resolved_columns() {
            return false;
        }
        if !line.x.is_finite()
            || !line.y.is_finite()
            || !line.width.is_finite()
            || !line.height.is_finite()
        {
            return false;
        }
        let left = line.x - padding[3];
        let right = left + line.width;
        let top = line.y - padding[0];
        let bottom = top + line.height;
        if left < -EPS || right > content_width + EPS || top < -EPS || bottom > content_height + EPS
        {
            return false;
        }
    }
    true
}

/// True when the current text's rich layout can drive the WYSIWYG editor. Static frame
/// eligibility is checked by the caller; this per-string validation runs when planning the underlay
/// and again inside the layouter, where egui may already have applied this frame's edits.
fn wysiwyg_layout_supported(text: &str, lines: &[RichLine], spec: &FlowFrameSpec) -> bool {
    if !wysiwyg_text_eligible(text)
        || spec.columns == 0
        || spec.columns > crate::rich_text::MAX_RICH_COLUMNS
    {
        return false;
    }
    plan_wysiwyg_rows(text, lines).is_some() && wysiwyg_row_geometry_supported(lines, spec)
}

/// Validate and return the effective rich lines for every frame of a threaded WYSIWYG story. The
/// combined lines must cover the complete raw story exactly once, every frame's lines must stay
/// inside that frame's content box, and an empty story keeps one synthetic caret-only line in its
/// active anchor frame. Any overflow (including the last frame's overset marker) falls back.
fn wysiwyg_thread_frame_lines(
    text: &str,
    specs: &[FlowFrameSpec],
    layouts: &[RichFrameLayout],
    anchor_index: usize,
    base_style: &TextStyle,
) -> Option<Vec<Vec<RichLine>>> {
    if specs.len() != layouts.len()
        || specs.len() < 2
        || anchor_index >= specs.len()
        || !wysiwyg_text_eligible(text)
    {
        return None;
    }
    if layouts.iter().any(|layout| layout.overflow) {
        return None;
    }
    let mut frame_lines: Vec<Vec<RichLine>> =
        layouts.iter().map(|layout| layout.lines.clone()).collect();
    if text.is_empty() {
        for (index, lines) in frame_lines.iter_mut().enumerate() {
            if index == anchor_index {
                *lines = vec![crate::rich_text::empty_story_line(
                    base_style,
                    &specs[anchor_index],
                )?];
            } else {
                lines.clear();
            }
        }
    }
    for (lines, spec) in frame_lines.iter().zip(specs.iter()) {
        if !spec.column_width().is_finite() || spec.column_width() <= 0.0_f32 {
            return None;
        }
        if lines.is_empty() {
            // An empty frame can still be the anchor for a synthetic caret row or an inert
            // continuation. Obstacles or unusable column geometry make its empty caret geometry
            // unreliable, so keep the legacy editor in that case.
            crate::rich_text::empty_story_line(base_style, spec)?;
        } else if !wysiwyg_row_geometry_supported(lines, spec) {
            return None;
        }
    }
    let combined: Vec<RichLine> = frame_lines
        .iter()
        .flat_map(|lines| lines.iter().cloned())
        .collect();
    plan_wysiwyg_rows(text, &combined)?;
    Some(frame_lines)
}

/// Captured inputs the WYSIWYG layouter needs to re-run the committed rich layout for whatever
/// string egui currently holds (before or after an in-frame mutation).
#[derive(Clone)]
struct WysiwygEditorContext {
    /// Exact flow spec of this frame (geometry, columns, hyphenation, obstacles, ...).
    spec: FlowFrameSpec,
    /// Full chain specs for a threaded story, in story order; empty for standalone frames.
    chain_specs: Vec<FlowFrameSpec>,
    /// Active caret frame index within `chain_specs`.
    anchor_index: usize,
    /// Auto-size mode of the frame (Fixed / FitHeight / FitBoth). Fit modes re-fit width/height
    /// inside the layouter for the live string, mirroring the next auto-size pass.
    auto_size: crate::model::TextAutoSize,
    /// Head style; the rich engine sanitizes it the same way the canvas layout does.
    base_style: TextStyle,
    /// Raw-text run ranges indexing `run_indexed_text`.
    runs: Vec<TextStyleRun>,
    character_styles: Vec<DocumentCharacterStyle>,
    /// Full registered font-family set, used for both rich measurement and the rich painter's font
    /// resolution (not just character runs).
    valid_font_families: std::collections::HashSet<String>,
    zoom: f32,
    /// Pre-edit raw text the captured runs index.
    run_indexed_text: String,
    /// Legacy context used only to build the job whose `text` is the raw string; the custom
    /// galley's glyphs carry the geometry and its visuals stay empty.
    legacy_context: InlineEditorStyleContext,
}

/// Job whose text is the raw story string. Only `job.text` is represented in the custom galley's
/// output; glyphs/visuals are replaced, so nothing is painted from this job.
fn wysiwyg_galley_job(raw: &str, base_font_id: &egui::FontId) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.append(
        raw,
        0.0_f32,
        egui::TextFormat {
            font_id: base_font_id.clone(),
            color: egui::Color32::PLACEHOLDER,
            ..Default::default()
        },
    );
    job
}

/// Inputs for [`build_wysiwyg_galley`].
struct WysiwygGalleyInput<'a> {
    /// Raw story text; must equal the job text and the lines' source.
    text: &'a str,
    /// Final rich layout lines for one frame (frame-relative point geometry).
    lines: &'a [RichLine],
    zoom: f32,
    /// Frame padding (points): rich coordinates are converted relative to the frame's content
    /// origin, which is the edit rect's top-left.
    pad_left_pt: f32,
    pad_top_pt: f32,
    valid_font_families: &'a std::collections::HashSet<String>,
    /// Job carrying the raw text.
    job: egui::text::LayoutJob,
}

/// One frame's row source for a multi-frame (threaded) editor galley.
struct WysiwygGalleyFrameInput<'a> {
    lines: &'a [RichLine],
    pad_left_pt: f32,
    pad_top_pt: f32,
    /// Screen-pixel y of this frame's content origin relative to the active anchor frame's content
    /// origin. Frames before the anchor are negative and frames after it are positive.
    y_offset_px: f32,
}

/// Inputs for the generalized (one or more frame) WYSIWYG galley builder.
struct WysiwygGalleyMultiInput<'a> {
    text: &'a str,
    frames: &'a [WysiwygGalleyFrameInput<'a>],
    zoom: f32,
    valid_font_families: &'a std::collections::HashSet<String>,
    job: egui::text::LayoutJob,
    /// For threaded stories, keep the TextEdit's reported size/rect pinned to the active anchor
    /// frame's content rect while rows for other frames sit outside it.
    fixed_rect: Option<egui::Rect>,
}

/// Build an editor [`egui::Galley`] whose rows follow the rich layout's visual lines exactly.
///
/// Row geometry (x/width/y/height) is the rich line box relative to the content origin; glyph
/// positions are each span's own no-wrap glyphs (the same job as the underlay painter) offset to
/// the span's rich x/line y. Raw characters that the rich layout does not paint (dropped wrap
/// whitespace, soft hyphens, `\r`) remain as zero-advance hidden glyphs so `job.text`, row char
/// counts and egui's character-index cursor mapping stay exact. Rows have no text visuals, so the
/// `TextEdit` contributes only cursor/selection/IME behavior over the painted rich underlay.
fn build_wysiwyg_galley(
    fonts: &egui::text::Fonts,
    input: WysiwygGalleyInput<'_>,
) -> Option<std::sync::Arc<egui::Galley>> {
    let WysiwygGalleyInput {
        text,
        lines,
        zoom,
        pad_left_pt,
        pad_top_pt,
        valid_font_families,
        job,
    } = input;
    let frame = WysiwygGalleyFrameInput {
        lines,
        pad_left_pt,
        pad_top_pt,
        y_offset_px: 0.0_f32,
    };
    build_wysiwyg_galley_inner(
        fonts,
        WysiwygGalleyMultiInput {
            text,
            frames: std::slice::from_ref(&frame),
            zoom,
            valid_font_families,
            job,
            fixed_rect: None,
        },
    )
}

fn build_wysiwyg_galley_inner(
    fonts: &egui::text::Fonts,
    input: WysiwygGalleyMultiInput<'_>,
) -> Option<std::sync::Arc<egui::Galley>> {
    let WysiwygGalleyMultiInput {
        text,
        frames,
        zoom,
        valid_font_families,
        job,
        fixed_rect,
    } = input;
    if frames.is_empty() {
        return None;
    }
    // egui's caret/selection indices are char indices into the job text; it must be the exact
    // raw string the rows were planned from.
    if job.text != text {
        return None;
    }
    let mut all_lines: Vec<&RichLine> = Vec::new();
    let mut row_frames: Vec<&WysiwygGalleyFrameInput<'_>> = Vec::new();
    for frame in frames {
        for line in frame.lines {
            all_lines.push(line);
            row_frames.push(frame);
        }
    }
    if all_lines.is_empty() {
        return None;
    }
    let plans = plan_wysiwyg_rows_refs(text, &all_lines)?;
    if plans.len() != all_lines.len() {
        return None;
    }
    let zoom = wysiwyg_zoom(zoom);
    let mut rows: Vec<egui::epaint::text::Row> = Vec::with_capacity(all_lines.len());
    let mut max_right = 0.0_f32;
    let mut max_bottom = 0.0_f32;
    for ((line, plan), frame) in all_lines.iter().zip(plans.iter()).zip(row_frames.iter()) {
        let row_left = (line.x - frame.pad_left_pt) * zoom;
        let row_top = frame.y_offset_px + (line.y - frame.pad_top_pt) * zoom;
        let row_right = row_left + line.width * zoom;
        let row_bottom = row_top + line.height * zoom;
        if !(row_left.is_finite()
            && row_top.is_finite()
            && row_right.is_finite()
            && row_bottom.is_finite())
        {
            return None;
        }
        // Layout only the spans that paint a raw character in this row, with the underlay's exact
        // font/line-height inputs so glyph advances match.
        let mut span_galleys: Vec<Option<std::sync::Arc<egui::Galley>>> =
            vec![None; line.spans.len()];
        for glyph in &plan.glyphs {
            if let WysiwygGlyphPlan::Span { span_index, .. } = glyph {
                let span = line.spans.get(*span_index)?;
                if span_galleys[*span_index].is_none() {
                    let (job, _) = rich_span_layout_job(span, zoom, valid_font_families);
                    span_galleys[*span_index] = Some(fonts.layout_job(job));
                }
            }
        }
        let row_height = (row_bottom - row_top).max(0.0_f32);
        let mut glyphs: Vec<egui::epaint::text::Glyph> = Vec::with_capacity(plan.glyphs.len());
        let mut glyph_x: Vec<f32> = vec![f32::NAN; plan.glyphs.len()];
        for (index, source) in plan.glyphs.iter().enumerate() {
            match source {
                WysiwygGlyphPlan::Span {
                    span_index,
                    char_index,
                    ch,
                } => {
                    let span = line.spans.get(*span_index)?;
                    let span_galley = span_galleys[*span_index].as_ref()?;
                    if span_galley.rows.len() != 1 {
                        return None;
                    }
                    let reference = span_galley.rows[0].glyphs.get(*char_index)?;
                    if reference.chr != *ch {
                        return None;
                    }
                    // Justification widens a whitespace span's `span.width` beyond its natural
                    // glyph advances. This applies to spans containing tabs as well as spaces:
                    // epaint lays each tab as its fixed-advance glyph, and the rich span may then
                    // stretch that advance. Rescale the natural prefix advances to the span width
                    // so caret/selection boundaries and click thresholds match the rich span's
                    // stretched geometry; non-stretched (and all non-justified) spans keep the
                    // painter's natural glyph positions unchanged.
                    let natural_width = span_galley.size().x;
                    let target_width = span.width * zoom;
                    let stretched_whitespace = !span.text.is_empty()
                        && span.text.chars().all(|ch| ch.is_whitespace())
                        && natural_width > 0.0_f32
                        && target_width > natural_width + 0.05_f32;
                    let (pos_x, glyph_width) = if stretched_whitespace {
                        // Rescale the span's natural prefix advances to its stretched width, the
                        // same distribution the rich caret mapping uses for widened whitespace.
                        let scale = target_width / natural_width;
                        (
                            (span.x - frame.pad_left_pt) * zoom + reference.pos.x * scale,
                            reference.size.x * scale,
                        )
                    } else {
                        (
                            (span.x - frame.pad_left_pt) * zoom + reference.pos.x,
                            reference.size.x,
                        )
                    };
                    let pos = egui::pos2(pos_x, row_top + reference.pos.y);
                    glyph_x[index] = pos.x;
                    glyphs.push(egui::epaint::text::Glyph {
                        chr: *ch,
                        pos,
                        ascent: reference.ascent,
                        size: egui::vec2(glyph_width, reference.size.y),
                        uv_rect: reference.uv_rect,
                        section_index: 0,
                    });
                }
                WysiwygGlyphPlan::Hidden { ch } => {
                    // x is filled from the next painted glyph (or the row right edge) below.
                    glyphs.push(egui::epaint::text::Glyph {
                        chr: *ch,
                        pos: egui::pos2(0.0_f32, row_bottom),
                        ascent: row_height,
                        size: egui::vec2(0.0_f32, row_height),
                        uv_rect: Default::default(),
                        section_index: 0,
                    });
                }
            }
        }
        // Hidden characters sit on the caret boundary they represent: immediately before the next
        // painted glyph, or at the row's right edge (after an inserted hyphen) when none follows.
        let mut next_visible_x: Option<f32> = None;
        for index in (0..plan.glyphs.len()).rev() {
            if let WysiwygGlyphPlan::Span { .. } = plan.glyphs[index] {
                next_visible_x = Some(glyph_x[index]);
            } else {
                glyphs[index].pos.x = next_visible_x.unwrap_or(row_right);
            }
        }
        max_right = max_right.max(row_right);
        max_bottom = max_bottom.max(row_bottom);
        rows.push(egui::epaint::text::Row {
            section_index_at_start: 0,
            glyphs,
            rect: egui::Rect::from_min_max(
                egui::pos2(row_left, row_top),
                egui::pos2(row_right, row_bottom),
            ),
            visuals: Default::default(),
            ends_with_newline: plan.ends_with_newline,
        });
    }
    let galley = egui::Galley {
        job: std::sync::Arc::new(job),
        rows,
        elided: false,
        rect: fixed_rect.unwrap_or_else(|| {
            egui::Rect::from_min_max(
                egui::pos2(0.0_f32, 0.0_f32),
                egui::pos2(max_right.max(0.0_f32), max_bottom.max(0.0_f32)),
            )
        }),
        mesh_bounds: egui::Rect::NOTHING,
        num_vertices: 0,
        num_indices: 0,
        pixels_per_point: fonts.pixels_per_point(),
    };
    Some(std::sync::Arc::new(galley))
}

/// Live WYSIWYG geometry for the string egui currently holds.
struct WysiwygLiveGeometry {
    /// Spec used for this layout (auto-size frames use the live-fitted width/height).
    spec: FlowFrameSpec,
    /// Effective rich lines, including a synthetic empty first line for empty text.
    lines: Vec<RichLine>,
    /// Custom editor galley carrying the full story rows: `lines` for standalone frames or every
    /// row in `frame_lines` for a threaded chain.
    galley: std::sync::Arc<egui::Galley>,
    /// For threaded geometry, every chain frame's flow spec/effective lines. Empty for the
    /// standalone editor path, where `spec`/`lines` are the single frame.
    frame_specs: Vec<FlowFrameSpec>,
    frame_lines: Vec<Vec<RichLine>>,
    /// Active anchor frame index in `frame_specs`/`frame_lines`.
    anchor_index: usize,
}

/// Re-run the rich layout for `raw` and build the WYSIWYG geometry (spec, effective lines and
/// galley). `None` means the current string cannot be mapped; the layouter hides the legacy glyphs
/// for this frame meanwhile.
fn build_wysiwyg_editor_geometry(
    ui: &egui::Ui,
    raw: &str,
    context: &WysiwygEditorContext,
) -> Option<WysiwygLiveGeometry> {
    if context.chain_specs.len() > 1 {
        return build_wysiwyg_thread_geometry(ui, raw, context);
    }
    if !wysiwyg_text_eligible(raw) {
        return None;
    }
    // Runs index the pre-edit raw text. As in the legacy editor, use base-only styling for the
    // layout egui re-runs after mutating the string this frame; adjusted runs arrive next frame.
    let use_runs = inline_editor_use_run_styling(raw, &context.run_indexed_text, &context.runs);
    let styled: Vec<StyledRange> = if use_runs {
        crate::model::resolve_text_runs(
            raw,
            &context.base_style,
            &context.runs,
            &context.character_styles,
        )
        .into_iter()
        .map(|(start, end, style)| StyledRange { start, end, style })
        .collect()
    } else {
        Vec::new()
    };
    let measurer = EguiRichTextMeasurer {
        ctx: ui.ctx(),
        valid_font_families: &context.valid_font_families,
        zoom: context.zoom,
    };
    // Live auto-size: for FitHeight/FitBoth frames, re-fit width/height for the string egui
    // currently holds (the same calculation the next auto-size pass will apply) and lay that
    // string out with the fitted spec. Rows and carets therefore follow the geometry the frame is
    // about to have; the stored frame rect and underlay catch up on the next repaint, and the
    // current frame's edit clip may clip newly grown lines for that single frame.
    let (layout_spec, layout) = if context.auto_size == crate::model::TextAutoSize::Fixed {
        let layouts = crate::rich_text::layout_rich_frames(
            raw,
            &context.base_style,
            &styled,
            std::slice::from_ref(&context.spec),
            &measurer,
        );
        (context.spec.clone(), layouts.into_iter().next()?)
    } else {
        let (width, height) = crate::text_story::auto_size_dimensions_for_styled(
            raw,
            &context.base_style,
            &styled,
            &context.spec,
            context.auto_size,
            &measurer,
        )?;
        let mut live_spec = context.spec.clone();
        live_spec.width = width;
        live_spec.height = height;
        let layouts = crate::rich_text::layout_rich_frames(
            raw,
            &context.base_style,
            &styled,
            std::slice::from_ref(&live_spec),
            &measurer,
        );
        (live_spec, layouts.into_iter().next()?)
    };
    // An empty story has no committed lines; synthesize the caret-only first line so the editor
    // can show/seed a caret and accept typing even before the first character exists.
    let lines = if raw.is_empty() && layout.lines.is_empty() {
        vec![crate::rich_text::empty_story_line(
            &context.base_style,
            &layout_spec,
        )?]
    } else {
        layout.lines
    };
    if !wysiwyg_layout_supported(raw, &lines, &layout_spec) {
        return None;
    }
    let job = wysiwyg_galley_job(raw, &context.legacy_context.base_font_id);
    let galley = ui.fonts(|fonts| {
        build_wysiwyg_galley(
            fonts,
            WysiwygGalleyInput {
                text: raw,
                lines: &lines,
                zoom: context.zoom,
                pad_left_pt: layout_spec.padding()[3],
                pad_top_pt: layout_spec.padding()[0],
                valid_font_families: &context.valid_font_families,
                job,
            },
        )
    })?;
    Some(WysiwygLiveGeometry {
        spec: layout_spec,
        lines,
        galley,
        frame_specs: Vec::new(),
        frame_lines: Vec::new(),
        anchor_index: 0,
    })
}

/// Threaded live geometry: lay out every linked frame, then build one editor galley whose rows
/// contain all frames in story order. The active anchor frame's rows sit at its content origin;
/// rows from frames before/after it are shifted out of the visible edit clip by at least one
/// anchor-content height. The galley's reported rect stays pinned to the anchor frame so the
/// TextEdit does not grow to the whole story height.
fn build_wysiwyg_thread_geometry(
    ui: &egui::Ui,
    raw: &str,
    context: &WysiwygEditorContext,
) -> Option<WysiwygLiveGeometry> {
    if !wysiwyg_text_eligible(raw)
        || context.chain_specs.len() < 2
        || context.anchor_index >= context.chain_specs.len()
    {
        return None;
    }
    let anchor_index = context.anchor_index;
    let use_runs = inline_editor_use_run_styling(raw, &context.run_indexed_text, &context.runs);
    let styled: Vec<StyledRange> = if use_runs {
        crate::model::resolve_text_runs(
            raw,
            &context.base_style,
            &context.runs,
            &context.character_styles,
        )
        .into_iter()
        .map(|(start, end, style)| StyledRange { start, end, style })
        .collect()
    } else {
        Vec::new()
    };
    let measurer = EguiRichTextMeasurer {
        ctx: ui.ctx(),
        valid_font_families: &context.valid_font_families,
        zoom: context.zoom,
    };
    let layouts = crate::rich_text::layout_rich_frames(
        raw,
        &context.base_style,
        &styled,
        &context.chain_specs,
        &measurer,
    );
    let frame_lines = wysiwyg_thread_frame_lines(
        raw,
        &context.chain_specs,
        &layouts,
        anchor_index,
        &context.base_style,
    )?;
    let anchor_spec = context.chain_specs.get(anchor_index)?.clone();
    let anchor_lines = frame_lines.get(anchor_index)?.clone();
    let zoom = wysiwyg_zoom(context.zoom);
    let content_width = anchor_spec.content_width() * zoom;
    let content_height = anchor_spec.content_height() * zoom;
    let fixed_rect =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(content_width, content_height));
    let mut offsets = vec![0.0_f32; context.chain_specs.len()];
    // Keep at least one anchor-content height between non-anchor rows and the anchor's content
    // window, so raw native TextEdit pointer mapping cannot choose a neighboring frame's row when
    // clicking in empty space below/above the anchor frame's lines.
    let gap = content_height;
    let mut y = 0.0_f32;
    for index in (0..anchor_index).rev() {
        y -= context.chain_specs[index].height.max(0.0_f32) * zoom + gap;
        offsets[index] = y;
    }
    let mut y = 0.0_f32;
    for (index, offset) in offsets.iter_mut().enumerate().skip(anchor_index + 1) {
        y += context.chain_specs[index - 1].height.max(0.0_f32) * zoom + gap;
        *offset = y;
    }
    let galley_frames: Vec<WysiwygGalleyFrameInput<'_>> = context
        .chain_specs
        .iter()
        .zip(frame_lines.iter())
        .enumerate()
        .map(|(index, (spec, lines))| WysiwygGalleyFrameInput {
            lines,
            pad_left_pt: spec.padding()[3],
            pad_top_pt: spec.padding()[0],
            y_offset_px: offsets[index],
        })
        .collect();
    let job = wysiwyg_galley_job(raw, &context.legacy_context.base_font_id);
    let galley = ui.fonts(|fonts| {
        build_wysiwyg_galley_inner(
            fonts,
            WysiwygGalleyMultiInput {
                text: raw,
                frames: &galley_frames,
                zoom: context.zoom,
                valid_font_families: &context.valid_font_families,
                job,
                fixed_rect: Some(fixed_rect),
            },
        )
    })?;
    Some(WysiwygLiveGeometry {
        spec: anchor_spec,
        lines: anchor_lines,
        galley,
        frame_specs: context.chain_specs.clone(),
        frame_lines,
        anchor_index,
    })
}

/// Build only the editor galley for the layouter.
fn build_wysiwyg_editor_galley(
    ui: &egui::Ui,
    raw: &str,
    context: &WysiwygEditorContext,
) -> Option<std::sync::Arc<egui::Galley>> {
    build_wysiwyg_editor_geometry(ui, raw, context).map(|geometry| geometry.galley)
}

/// Canvas zoom sanitized the same way the custom galley normalizes it.
fn wysiwyg_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.max(0.01_f32)
    } else {
        1.0_f32
    }
}

/// Convert a frame-local document point to a raw caret character index using the rich layout's
/// column-aware point mapping and the editor galley's row structure. The returned CCursor is
/// forced onto the chosen rich line's row (via `prefer_next_row`), which is what makes clicks in
/// later columns land in those columns instead of the first reading-order row at that y.
fn wysiwyg_multicolumn_pointer_cursor(
    galley: &egui::Galley,
    text: &str,
    lines: &[RichLine],
    frame_point: egui::Pos2,
    measurer: &dyn crate::rich_text::RichTextMeasurer,
) -> Option<egui::text::CCursor> {
    if galley.rows.len() != lines.len() {
        return None;
    }
    wysiwyg_multicolumn_pointer_cursor_in_frame(galley, text, lines, 0, frame_point, measurer)
}

/// Thread-aware pointer mapping: `lines` are the active anchor frame's rows, while `row_offset` is
/// that frame's first row in the composite galley (sum of all earlier frames' row counts). Raw
/// offsets returned by the rich point mapper remain story-global.
fn wysiwyg_multicolumn_pointer_cursor_in_frame(
    galley: &egui::Galley,
    text: &str,
    lines: &[RichLine],
    row_offset: usize,
    frame_point: egui::Pos2,
    measurer: &dyn crate::rich_text::RichTextMeasurer,
) -> Option<egui::text::CCursor> {
    if lines.is_empty() {
        return None;
    }
    let end_row = row_offset.checked_add(lines.len())?;
    if end_row > galley.rows.len() {
        return None;
    }
    if text.is_empty() {
        return Some(egui::text::CCursor {
            index: 0,
            prefer_next_row: false,
        });
    }
    let (line_index, byte) = crate::rich_text::source_line_offset_at_point_with_source(
        text,
        lines,
        frame_point.x,
        frame_point.y,
        measurer,
    )?;
    let char_index = raw_byte_to_char_index(text, byte);
    if line_index >= lines.len() {
        return None;
    }
    let row_index = row_offset + line_index;
    let row = galley.rows.get(row_index)?;
    let row_start = wysiwyg_row_start_char(galley, row_index);
    let glyph_count = row.char_count_excluding_newline();
    // The mapper returns a caret boundary on the chosen line; keep it on that line even when the
    // same raw offset is also the start of the next row (hyphenation / wraps without dropped space).
    if char_index < row_start || char_index > row_start + glyph_count {
        return None;
    }
    let column = char_index - row_start;
    Some(egui::text::CCursor {
        index: row_start + column,
        prefer_next_row: column == 0,
    })
}

/// One visual row of the composite editor galley together with the flow spec of the frame that
/// owns it. Used by the column-aware navigation layer so rows from different frame widths,
/// gutters and column counts keep their own geometry.
#[derive(Clone, Copy)]
struct WysiwygRowGeometry<'a> {
    spec: &'a FlowFrameSpec,
    line: &'a RichLine,
}

/// Row geometry in composite reading order. Standalone geometry keeps its single spec/lines; a
/// threaded geometry uses every frame's rows.
fn wysiwyg_row_geometries(geometry: &WysiwygLiveGeometry) -> Vec<WysiwygRowGeometry<'_>> {
    if geometry.frame_lines.is_empty() {
        return geometry
            .lines
            .iter()
            .map(|line| WysiwygRowGeometry {
                spec: &geometry.spec,
                line,
            })
            .collect();
    }
    if geometry.frame_specs.len() != geometry.frame_lines.len() {
        return Vec::new();
    }
    geometry
        .frame_specs
        .iter()
        .zip(geometry.frame_lines.iter())
        .flat_map(|(spec, lines)| {
            lines
                .iter()
                .map(move |line| WysiwygRowGeometry { spec, line })
        })
        .collect()
}

/// Active anchor frame, its lines, and its first row index in a threaded composite galley.
fn wysiwyg_geometry_anchor(
    geometry: &WysiwygLiveGeometry,
) -> Option<(&FlowFrameSpec, &[RichLine], usize)> {
    if geometry.frame_lines.is_empty() {
        return Some((&geometry.spec, &geometry.lines, 0));
    }
    if geometry.frame_specs.len() != geometry.frame_lines.len()
        || geometry.anchor_index >= geometry.frame_lines.len()
    {
        return None;
    }
    let row_offset = geometry.frame_lines[..geometry.anchor_index]
        .iter()
        .map(Vec::len)
        .sum();
    Some((
        &geometry.frame_specs[geometry.anchor_index],
        &geometry.frame_lines[geometry.anchor_index],
        row_offset,
    ))
}

/// Apply a pointer gesture to the persisted TextEdit cursor, mapping through the rich layout. The
/// TextEdit itself is shown without pointer state afterwards, so this is the only pointer-to-caret
/// path while the multi-column overlay is active.
fn wysiwyg_multicolumn_apply_pointer(
    ui: &egui::Ui,
    overlay_response: &egui::Response,
    state: &mut egui::widgets::text_edit::TextEditState,
    text: &str,
    frame_rect: egui::Rect,
    context: &WysiwygEditorContext,
    geometry: &WysiwygLiveGeometry,
) {
    let Some(pointer_pos) = ui.input(|i| i.pointer.interact_pos()) else {
        return;
    };
    let zoom = if context.zoom.is_finite() && context.zoom > 0.0 {
        context.zoom
    } else {
        1.0_f32
    };
    let frame_point = egui::pos2(
        (pointer_pos.x - frame_rect.left()) / zoom,
        (pointer_pos.y - frame_rect.top()) / zoom,
    );
    let measurer = EguiRichTextMeasurer {
        ctx: ui.ctx(),
        valid_font_families: &context.valid_font_families,
        zoom: context.zoom,
    };
    let Some((_anchor_spec, anchor_lines, row_offset)) = wysiwyg_geometry_anchor(geometry) else {
        return;
    };
    let cursor = if geometry.frame_lines.is_empty() {
        wysiwyg_multicolumn_pointer_cursor(
            &geometry.galley,
            text,
            anchor_lines,
            frame_point,
            &measurer,
        )
    } else {
        wysiwyg_multicolumn_pointer_cursor_in_frame(
            &geometry.galley,
            text,
            anchor_lines,
            row_offset,
            frame_point,
            &measurer,
        )
    };
    let Some(ccursor) = cursor else {
        return;
    };
    let cursor_at_pointer = geometry.galley.from_ccursor(ccursor);
    if state.cursor.pointer_interaction(
        ui,
        overlay_response,
        cursor_at_pointer,
        &geometry.galley,
        overlay_response.dragged(),
    ) {
        if let Some(range) = state.cursor.range(&geometry.galley) {
            state.cursor.set_char_range(Some(range.as_ccursor_range()));
        }
    }
}

/// Direction for the column-aware vertical cursor movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WysiwygVerticalMove {
    Up,
    Down,
}

/// Column left edge relative to the content origin, in editor-galley pixels.
fn wysiwyg_column_left(column: usize, spec: &FlowFrameSpec, zoom: f32) -> f32 {
    column as f32 * (spec.column_width() + spec.column_gutter()) * zoom
}

/// Raw character index at the start of `row`.
fn wysiwyg_row_start_char(galley: &egui::Galley, row: usize) -> usize {
    galley.rows[..row]
        .iter()
        .map(|row| row.char_count_including_newline())
        .sum()
}

/// Column-aware Up/Down: move to the previous/next visual line in reading order (the next line in
/// the same column, crossing to the previous/next column at column boundaries) while preserving
/// the caret's horizontal position **relative to its column**. This fixes the native row-index
/// mapping, which compares an absolute x across columns. At the first/last line this matches
/// egui's native begin/end behavior.
#[cfg(test)]
fn wysiwyg_vertical_cursor(
    galley: &egui::Galley,
    lines: &[RichLine],
    spec: &FlowFrameSpec,
    zoom: f32,
    cursor: egui::text::CCursor,
    direction: WysiwygVerticalMove,
) -> egui::text::CCursor {
    let rows: Vec<WysiwygRowGeometry<'_>> = lines
        .iter()
        .map(|line| WysiwygRowGeometry { spec, line })
        .collect();
    wysiwyg_vertical_cursor_rows(galley, &rows, zoom, cursor, direction)
}

/// Column-aware Up/Down across a composite row list. Each row uses its own frame's columns, so
/// navigation can cross column boundaries inside a frame and frame boundaries in a threaded story
/// while preserving the caret's horizontal offset inside its column.
fn wysiwyg_vertical_cursor_rows(
    galley: &egui::Galley,
    rows: &[WysiwygRowGeometry<'_>],
    zoom: f32,
    cursor: egui::text::CCursor,
    direction: WysiwygVerticalMove,
) -> egui::text::CCursor {
    if galley.rows.is_empty() || rows.len() != galley.rows.len() {
        return cursor;
    }
    let current = galley.from_ccursor(cursor);
    let current_row = current.rcursor.row.min(galley.rows.len() - 1);
    let target_row = match direction {
        WysiwygVerticalMove::Up => {
            if current_row == 0 {
                return galley.begin().ccursor;
            }
            current_row - 1
        }
        WysiwygVerticalMove::Down => {
            if current_row + 1 >= galley.rows.len() {
                return galley.end().ccursor;
            }
            current_row + 1
        }
    };
    let zoom = wysiwyg_zoom(zoom);
    let Some(current_geometry) = rows.get(current_row) else {
        return cursor;
    };
    let Some(target_geometry) = rows.get(target_row) else {
        return cursor;
    };
    let current_column = current_geometry.line.column;
    let target_column = target_geometry.line.column;
    let cursor_x = galley.pos_from_cursor(&current).center().x;
    let relative_x = cursor_x - wysiwyg_column_left(current_column, current_geometry.spec, zoom);
    let target_x = wysiwyg_column_left(target_column, target_geometry.spec, zoom) + relative_x;
    let target = &galley.rows[target_row];
    let column = target
        .char_at(target_x)
        .min(target.char_count_excluding_newline());
    egui::text::CCursor {
        index: wysiwyg_row_start_char(galley, target_row) + column,
        prefer_next_row: column == 0,
    }
}

/// Visual-line Home/End for a multi-column galley. `ctrl` jumps to the story start/end, matching
/// egui's native Ctrl+Home/End.
fn wysiwyg_line_cursor(
    galley: &egui::Galley,
    cursor: egui::text::CCursor,
    end: bool,
    ctrl: bool,
) -> egui::text::CCursor {
    if galley.rows.is_empty() {
        return cursor;
    }
    if ctrl {
        return if end {
            galley.end().ccursor
        } else {
            galley.begin().ccursor
        };
    }
    let current = galley.from_ccursor(cursor);
    let row_index = current.rcursor.row.min(galley.rows.len() - 1);
    let row = &galley.rows[row_index];
    let row_start = wysiwyg_row_start_char(galley, row_index);
    if end {
        egui::text::CCursor {
            index: row_start + row.char_count_excluding_newline(),
            prefer_next_row: false,
        }
    } else {
        egui::text::CCursor {
            index: row_start,
            prefer_next_row: true,
        }
    }
}

/// Apply a multi-column navigation key to a selection range. Returns `None` for keys this layer
/// does not own (typing, deletion, horizontal arrows, clipboard and undo stay with TextEdit).
#[cfg(test)]
fn wysiwyg_multicolumn_key_range(
    galley: &egui::Galley,
    lines: &[RichLine],
    spec: &FlowFrameSpec,
    zoom: f32,
    range: egui::text::CCursorRange,
    key: egui::Key,
    modifiers: egui::Modifiers,
) -> Option<egui::text::CCursorRange> {
    let rows: Vec<WysiwygRowGeometry<'_>> = lines
        .iter()
        .map(|line| WysiwygRowGeometry { spec, line })
        .collect();
    wysiwyg_multicolumn_key_range_rows(galley, &rows, zoom, range, key, modifiers)
}

/// Apply a multi-column navigation key to a composite threaded/standalone row list.
fn wysiwyg_multicolumn_key_range_rows(
    galley: &egui::Galley,
    rows: &[WysiwygRowGeometry<'_>],
    zoom: f32,
    range: egui::text::CCursorRange,
    key: egui::Key,
    modifiers: egui::Modifiers,
) -> Option<egui::text::CCursorRange> {
    let new_primary = match key {
        egui::Key::ArrowUp => {
            if modifiers.command {
                galley.begin().ccursor
            } else {
                wysiwyg_vertical_cursor_rows(
                    galley,
                    rows,
                    zoom,
                    range.primary,
                    WysiwygVerticalMove::Up,
                )
            }
        }
        egui::Key::ArrowDown => {
            if modifiers.command {
                galley.end().ccursor
            } else {
                wysiwyg_vertical_cursor_rows(
                    galley,
                    rows,
                    zoom,
                    range.primary,
                    WysiwygVerticalMove::Down,
                )
            }
        }
        egui::Key::Home => wysiwyg_line_cursor(galley, range.primary, false, modifiers.ctrl),
        egui::Key::End => wysiwyg_line_cursor(galley, range.primary, true, modifiers.ctrl),
        _ => return None,
    };
    let mut next = range;
    next.primary = new_primary;
    if !modifiers.shift {
        next.secondary = new_primary;
    }
    Some(next)
}

/// Show the inline TextEdit with its pointer state temporarily replaced. The multi-column
/// overlay owns pointer input; hiding the pointer from TextEdit prevents its native (row-order)
/// pointer handler from running and prevents a press on the overlay from being treated as a
/// "click elsewhere" that surrenders focus. Keyboard events are untouched.
fn with_text_edit_pointer_suppressed<R>(
    ui: &egui::Ui,
    suppress_pointer: bool,
    add_contents: impl FnOnce() -> R,
) -> R {
    if !suppress_pointer {
        return add_contents();
    }
    let saved_pointer = ui.input_mut(|i| std::mem::take(&mut i.pointer));
    let result = add_contents();
    ui.input_mut(|i| i.pointer = saved_pointer);
    result
}

/// Focus/suppression decision for a multi-column editor frame.
struct WysiwygPointerClaim {
    pointer_handled: bool,
    pointer_focus: bool,
    suppress_text_edit_pointer: bool,
}

/// Decide whether the overlay owns this frame's pointer gesture and whether TextEdit's pointer
/// state must be hidden during its show. A press on the overlay must focus the editor before
/// TextEdit runs so that even a keystroke delivered with the press keeps focus. Presses inside the
/// editor rect also re-focus the editor when the overlay is not in the previous frame's hit-test
/// yet (for example, the first editor frame or an extra-fast double-click), while foreground layers
/// and disabled UIs are left alone so menus, dialogs, and other fields keep their focus.
fn wysiwyg_multicolumn_pointer_claim(
    ui: &egui::Ui,
    editor_id: egui::Id,
    overlay_response: &egui::Response,
    overlay_rect: egui::Rect,
    should_focus: bool,
) -> WysiwygPointerClaim {
    let ui_enabled = ui.is_enabled();
    let any_pressed = ui_enabled && ui.input(|i| i.pointer.any_pressed());
    let pointer_handling = ui_enabled
        && ((overlay_response.hovered() && any_pressed)
            || overlay_response.dragged()
            || overlay_response.clicked()
            || overlay_response.double_clicked()
            || overlay_response.triple_clicked());
    let press_pos = ui.input(|i| i.pointer.interact_pos());
    // A foreground menu/popup above the editor may own the press, so only layers above the overlay
    // suppress the fallback focus. Disabled UIs (modals) are also left alone.
    let press_over_higher_layer = press_pos
        .and_then(|pos| ui.ctx().layer_id_at(pos))
        .is_some_and(|layer| layer.order > egui::Order::Middle);
    let press_inside_editor = any_pressed
        && !press_over_higher_layer
        && press_pos.is_some_and(|pos| overlay_rect.contains(pos));
    let pointer_focus = pointer_handling || press_inside_editor;
    let suppress_text_edit_pointer = pointer_handling || (should_focus && press_inside_editor);
    if pointer_focus {
        ui.memory_mut(|mem| mem.request_focus(editor_id));
    }
    WysiwygPointerClaim {
        pointer_handled: pointer_handling,
        pointer_focus,
        suppress_text_edit_pointer,
    }
}

/// Clone a laid-out galley and blank its text visuals. Used for the one-frame fallback when egui
/// has just mutated the string out of the WYSIWYG subset: the rich underlay still paints the
/// pre-edit text, so the legacy glyphs must not duplicate it; the next frame switches paths.
fn galley_without_text_visuals(
    galley: std::sync::Arc<egui::Galley>,
) -> std::sync::Arc<egui::Galley> {
    let mut own = (*galley).clone();
    for row in &mut own.rows {
        row.visuals = Default::default();
    }
    own.mesh_bounds = egui::Rect::NOTHING;
    own.num_vertices = 0;
    own.num_indices = 0;
    std::sync::Arc::new(own)
}

/// Map a character-index selection (egui cursor indices, in either order and possibly out of
/// range) to sorted UTF-8 byte offsets on `text`. Indices past the end clamp to `text.len()`.
fn char_range_to_byte_range(text: &str, start_char: usize, end_char: usize) -> (usize, usize) {
    let (lo, hi) = if start_char <= end_char {
        (start_char, end_char)
    } else {
        (end_char, start_char)
    };
    let byte_at = |char_index: usize| -> usize {
        text.char_indices()
            .nth(char_index)
            .map(|(byte_index, _)| byte_index)
            .unwrap_or(text.len())
    };
    (byte_at(lo), byte_at(hi))
}

/// Renders a UTC timestamp in ISO-8601 form without pulling in a date crate
/// (used by the crash telemetry hook).
fn format_utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let (hour, minute, second) = (
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60,
    );
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hour, minute, second
    )
}

/// Top y of the galley row containing `char_idx` (a character index into the laid-out text).
/// Unlike `Galley::pos_from_ccursor`, a character that starts a new wrapped row resolves to that
/// new row instead of the previous row's end, so scrolling a whole-story editor to a continuation
/// frame begins exactly at the frame's first line.
fn galley_row_top_for_char(galley: &egui::Galley, char_idx: usize) -> f32 {
    let mut offset = 0usize;
    for row in &galley.rows {
        let visible = row.char_count_excluding_newline();
        if char_idx < offset + visible {
            return row.min_y();
        }
        if row.ends_with_newline && char_idx == offset + visible {
            return row.min_y();
        }
        offset += row.char_count_including_newline();
    }
    galley.rows.last().map(|r| r.min_y()).unwrap_or(0.0_f32)
}

/// Map a document point onto a table cell, honouring element rotation.
/// Returns `None` if the element is not a table or has no cells. Points on the
/// right/bottom border and slightly-out floating-point overshoots saturate to
/// the last row/column instead of falling back to cell (0, 0).
fn table_cell_at_doc_pt(elem: &LayoutElement, doc_pos: egui::Pos2) -> Option<(usize, usize)> {
    let ElementPayload::Table {
        rows,
        cols,
        col_widths,
        row_heights,
        ..
    } = &elem.payload
    else {
        return None;
    };
    let rows = *rows;
    let cols = *cols;
    if rows == 0 || cols == 0 {
        return None;
    }
    let unrot_pos = if elem.rotation_deg.abs() > 0.001_f32 {
        let c = egui::pos2(
            elem.x + elem.width * 0.5_f32,
            elem.y + elem.height * 0.5_f32,
        );
        let r = -elem.rotation_deg.to_radians();
        let dx = doc_pos.x - c.x;
        let dy = doc_pos.y - c.y;
        egui::pos2(
            c.x + dx * r.cos() - dy * r.sin(),
            c.y + dx * r.sin() + dy * r.cos(),
        )
    } else {
        doc_pos
    };
    let local_x = (unrot_pos.x - elem.x).clamp(0.0_f32, elem.width.max(0.0_f32));
    let local_y = (unrot_pos.y - elem.y).clamp(0.0_f32, elem.height.max(0.0_f32));
    let eff_col_w: Vec<f32> = if col_widths.len() == cols {
        col_widths.clone()
    } else {
        vec![elem.width / (cols as f32).max(1.0_f32); cols]
    };
    let eff_row_h: Vec<f32> = if row_heights.len() == rows {
        row_heights.clone()
    } else {
        vec![elem.height / (rows as f32).max(1.0_f32); rows]
    };
    let total_w: f32 = eff_col_w.iter().sum();
    let total_h: f32 = eff_row_h.iter().sum();
    let scale_w = if total_w > 0.0_f32 {
        elem.width / total_w
    } else {
        1.0_f32
    };
    let scale_h = if total_h > 0.0_f32 {
        elem.height / total_h
    } else {
        1.0_f32
    };

    let mut click_c = cols - 1;
    let mut accum_x = 0.0_f32;
    for (ci, &cw) in eff_col_w.iter().enumerate() {
        let sc_w = cw * scale_w;
        if local_x <= accum_x + sc_w || ci + 1 == cols {
            click_c = ci;
            break;
        }
        accum_x += sc_w;
    }
    let mut click_r = rows - 1;
    let mut accum_y = 0.0_f32;
    for (ri, &rh) in eff_row_h.iter().enumerate() {
        let sc_h = rh * scale_h;
        if local_y <= accum_y + sc_h || ri + 1 == rows {
            click_r = ri;
            break;
        }
        accum_y += sc_h;
    }
    Some((click_r.min(rows - 1), click_c.min(cols - 1)))
}

/// Like [`table_cell_at_doc_pt`], but maps a point inside a merged cell to the merge's top-left
/// cell. Used for selecting, editing and Shift-drag cell ranges.
fn table_cell_hit_merged(elem: &LayoutElement, doc_pos: egui::Pos2) -> Option<(usize, usize)> {
    let (r, c) = table_cell_at_doc_pt(elem, doc_pos)?;
    if let ElementPayload::Table {
        rows,
        cols,
        merged_cells,
        ..
    } = &elem.payload
    {
        if let Some(span) = crate::table_ops::cell_span_at(*rows, *cols, merged_cells, r, c) {
            return Some((span.row, span.col));
        }
    }
    Some((r, c))
}

#[derive(Clone, Copy)]
enum DoubleClickTarget {
    Text,
    Picture,
    Shape,
    Table(usize, usize),
}

// ============================================================================
// 9. APPLICATION ENTRY POINT
// ============================================================================

static CRASH_HOOK_IN_PROGRESS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn install_crash_telemetry_hook() {
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        // Re-entrancy guard: if formatting/writing the report itself panics,
        // don't recurse into the hook forever. One report per process is enough.
        if CRASH_HOOK_IN_PROGRESS.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "runtime panic".to_string()
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let thread = std::thread::current()
            .name()
            .unwrap_or("unknown")
            .to_string();
        let report = format!(
            "OXIDE PUBLISHER RUNTIME PANIC\nTimestamp: {} (unix {})\nVersion: {} {}\nThread: {}\nLocation: {}\nReason: {}\n\n",
            format_utc_timestamp(now),
            now,
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION"),
            thread,
            loc,
            payload
        );
        // Append so a previous crash report is not overwritten; best-effort only.
        let path = app_data_path("oxide_publisher_crash.log");
        let mut written = false;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            written = file.write_all(report.as_bytes()).is_ok();
        }
        if !written {
            let _ = std::fs::write(&path, report.as_bytes());
        }
        // `eprintln!` panics if stderr is a broken pipe; write manually and ignore errors.
        let stderr = std::io::stderr();
        let mut lock = stderr.lock();
        let _ = lock.write_all(report.as_bytes());
        let _ = lock.flush();
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_text::RichTextMeasurer;
    use crate::text_layout::TextMeasurer;

    fn approx(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    fn pos_near(a: egui::Pos2, b: egui::Pos2, eps: f32) -> bool {
        (a - b).length() <= eps
    }

    fn geometry_rect(g: &CreationGeometry) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(g.x, g.y), egui::vec2(g.width, g.height))
    }

    /// World endpoints of the rendered line (left_top -> right_bottom).
    fn rendered_line_endpoints(g: &CreationGeometry) -> (egui::Pos2, egui::Pos2) {
        let r = geometry_rect(g);
        (
            rotate_point_about(r.center(), r.left_top(), g.rotation_deg),
            rotate_point_about(r.center(), r.right_bottom(), g.rotation_deg),
        )
    }

    #[test]
    fn clamp_or_fallback_never_panics_on_inverted_or_invalid_bounds() {
        assert_eq!(clamp_or_fallback(5.0, 20.0, 12.0, 12.0), 12.0);
        assert_eq!(clamp_or_fallback(50.0, 20.0, 12.0, 12.0), 12.0);
        assert_eq!(clamp_or_fallback(30.0, 20.0, 40.0, 12.0), 30.0);
        assert_eq!(clamp_or_fallback(10.0, 20.0, 40.0, 12.0), 20.0);
        assert_eq!(clamp_or_fallback(f32::NAN, 0.0, 1.0, 0.5), 0.5);
        assert_eq!(clamp_or_fallback(0.5, f32::NAN, 1.0, 0.7), 0.7);
    }

    #[test]
    fn crop_drag_small_picture_never_panics_for_any_handle() {
        let handles = [
            ResizeHandle::TopLeft,
            ResizeHandle::TopCenter,
            ResizeHandle::TopRight,
            ResizeHandle::RightCenter,
            ResizeHandle::BottomRight,
            ResizeHandle::BottomCenter,
            ResizeHandle::BottomLeft,
            ResizeHandle::LeftCenter,
        ];
        // 10pt and 12pt pictures are both reachable (Inspector min 10, resize min 12).
        for dim in [10.0_f32, 12.0_f32] {
            let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(dim, dim));
            let full = picture_full_rect(rect, &ImageCrop::default(), false, false);
            for handle in handles {
                for mouse in [
                    egui::pos2(0.0, 0.0),
                    egui::pos2(100.0, 100.0),
                    egui::pos2(200.0, 200.0),
                    egui::pos2(-500.0, 400.0),
                ] {
                    let update = crop_drag_update(rect, 0.0, full, false, false, handle, mouse);
                    assert!(update.rect.width().is_finite() && update.rect.width() >= 1.0);
                    assert!(update.rect.height().is_finite() && update.rect.height() >= 1.0);
                    assert!(update.crop.left.is_finite() && update.crop.right.is_finite());
                    assert!(update.crop.top.is_finite() && update.crop.bottom.is_finite());
                }
            }
            // Dragging a bracket either way on a sub-20pt picture must not change its geometry
            // (the 20pt floor is unreachable, so there is no room to shrink).
            let update = crop_drag_update(
                rect,
                0.0,
                full,
                false,
                false,
                ResizeHandle::RightCenter,
                egui::pos2(50.0, 100.0),
            );
            assert!(approx(update.rect.width(), dim, 1e-3));
            assert!(approx(update.rect.left(), rect.left(), 1e-3));
        }
    }

    #[test]
    fn crop_drag_unrotated_trims_and_keeps_full_image_fixed() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let full = picture_full_rect(rect, &ImageCrop::default(), false, false);
        // Drag right bracket left by 20pt.
        let update = crop_drag_update(
            rect,
            0.0,
            full,
            false,
            false,
            ResizeHandle::RightCenter,
            egui::pos2(80.0, 50.0),
        );
        assert!(approx(update.rect.left(), 0.0, 1e-3));
        assert!(approx(update.rect.width(), 80.0, 1e-3));
        assert!(approx(update.crop.right, 0.2, 1e-4));
        assert!(approx(update.crop.left, 0.0, 1e-4));
        let new_full = picture_full_rect(update.rect, &update.crop, false, false);
        assert!(approx(new_full.left(), full.left(), 1e-3));
        assert!(approx(new_full.top(), full.top(), 1e-3));
        assert!(approx(new_full.width(), full.width(), 1e-3));
        assert!(approx(new_full.height(), full.height(), 1e-3));

        // Shrinking to the 20pt floor keeps the full image fixed.
        let update = crop_drag_update(
            rect,
            0.0,
            full,
            false,
            false,
            ResizeHandle::RightCenter,
            egui::pos2(5.0, 50.0),
        );
        assert!(approx(update.rect.width(), 20.0, 1e-3));
        assert!(approx(update.crop.right, 0.8, 1e-4));
        let new_full = picture_full_rect(update.rect, &update.crop, false, false);
        assert!(approx(new_full.left(), 0.0, 1e-3));
        assert!(approx(new_full.width(), 100.0, 1e-3));

        // Left bracket right by 20pt: opposite (right) edge fixed, full image fixed.
        let update = crop_drag_update(
            rect,
            0.0,
            full,
            false,
            false,
            ResizeHandle::LeftCenter,
            egui::pos2(20.0, 50.0),
        );
        assert!(approx(update.rect.left(), 20.0, 1e-3));
        assert!(approx(update.rect.right(), 100.0, 1e-3));
        assert!(approx(update.crop.left, 0.2, 1e-4));
        let new_full = picture_full_rect(update.rect, &update.crop, false, false);
        assert!(approx(new_full.left(), 0.0, 1e-3));
        assert!(approx(new_full.width(), 100.0, 1e-3));
    }

    #[test]
    fn crop_drag_flip_horizontal_maps_displayed_edges() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let crop0 = ImageCrop::default();
        let full = picture_full_rect(rect, &crop0, true, false);
        // Flipped: the displayed-right handle drags the image's LEFT trim.
        let update = crop_drag_update(
            rect,
            0.0,
            full,
            true,
            false,
            ResizeHandle::RightCenter,
            egui::pos2(80.0, 50.0),
        );
        assert!(approx(update.rect.left(), 0.0, 1e-3));
        assert!(approx(update.rect.width(), 80.0, 1e-3));
        assert!(approx(update.crop.left, 0.2, 1e-4));
        assert!(approx(update.crop.right, 0.0, 1e-4));
        let new_full = picture_full_rect(update.rect, &update.crop, true, false);
        assert!(approx(new_full.left(), 0.0, 1e-3));
        assert!(approx(new_full.width(), 100.0, 1e-3));

        // Displayed-left handle drags the image's RIGHT trim.
        let update = crop_drag_update(
            rect,
            0.0,
            full,
            true,
            false,
            ResizeHandle::LeftCenter,
            egui::pos2(20.0, 50.0),
        );
        assert!(approx(update.rect.left(), 20.0, 1e-3));
        assert!(approx(update.rect.width(), 80.0, 1e-3));
        assert!(approx(update.crop.right, 0.2, 1e-4));
        assert!(approx(update.crop.left, 0.0, 1e-4));
        let new_full = picture_full_rect(update.rect, &update.crop, true, false);
        assert!(approx(new_full.left(), 0.0, 1e-3));
        assert!(approx(new_full.width(), 100.0, 1e-3));

        // Flipped + already cropped: aperture offsets swap in picture_full_rect.
        let crop = ImageCrop {
            left: 0.25,
            ..ImageCrop::default()
        };
        let rect_c = egui::Rect::from_min_size(egui::pos2(50.0, 0.0), egui::vec2(75.0, 100.0));
        let full_c = picture_full_rect(rect_c, &crop, true, false);
        // flip_h: eff_left = crop.right = 0, eff_right = crop.left = 0.25
        assert!(approx(full_c.left(), 50.0, 1e-3));
        assert!(approx(full_c.width(), 100.0, 1e-3));
    }

    #[test]
    fn crop_drag_rotated_picture_keeps_full_image_fixed_in_world() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let full = picture_full_rect(rect, &ImageCrop::default(), false, false);
        let rotation = 90.0_f32;
        let c0 = rect.center();
        // LeftCentre bracket of the 90Â°-rotated frame is at world (50, 0); drag it down 10pt.
        let update = crop_drag_update(
            rect,
            rotation,
            full,
            false,
            false,
            ResizeHandle::LeftCenter,
            egui::pos2(50.0, 10.0),
        );
        // Expected geometry from the derivation: crop left 10%, centre shifts down 5pt.
        assert!(approx(update.crop.left, 0.1, 1e-4));
        assert!(approx(update.crop.right, 0.0, 1e-4));
        assert!(approx(update.rect.width(), 90.0, 1e-3));
        assert!(approx(update.rect.center().x, 50.0, 1e-3));
        assert!(approx(update.rect.center().y, 55.0, 1e-3));
        // Bracket tracks the cursor for a normal-direction drag.
        let new_left_center = egui::pos2(update.rect.left(), update.rect.center().y);
        let world_bracket = rotate_point_about(update.rect.center(), new_left_center, rotation);
        assert!(
            pos_near(world_bracket, egui::pos2(50.0, 10.0), 1e-3),
            "bracket at {world_bracket:?}"
        );
        // Full image is fixed in world space: the rotated corners of the *new* full rect (about the
        // new centre) must cover exactly the same world region as the rotated corners of the
        // *original* full rect (about the original centre). Compare as sets: cropping can shift
        // which local corner maps to which world corner.
        let new_full = picture_full_rect(update.rect, &update.crop, false, false);
        assert!(approx(new_full.width(), 100.0, 1e-3));
        assert!(approx(new_full.height(), 100.0, 1e-3));
        let c1 = update.rect.center();
        let initial_world: Vec<egui::Pos2> = [
            full.left_top(),
            full.right_top(),
            full.right_bottom(),
            full.left_bottom(),
        ]
        .into_iter()
        .map(|p| rotate_point_about(c0, p, rotation))
        .collect();
        let moved_world: Vec<egui::Pos2> = [
            new_full.left_top(),
            new_full.right_top(),
            new_full.right_bottom(),
            new_full.left_bottom(),
        ]
        .into_iter()
        .map(|p| rotate_point_about(c1, p, rotation))
        .collect();
        for moved in &moved_world {
            assert!(
                initial_world.iter().any(|w| pos_near(*moved, *w, 1e-2)),
                "world corner {moved:?} not covered by initial world corners {initial_world:?}"
            );
        }
    }

    #[test]
    fn rotation_stalk_grab_offset_does_not_jump() {
        let center = egui::pos2(0.0, 0.0);
        let press = egui::pos2(10.0, -36.0); // off-axis grab of the rotation knob
                                             // Pressing without moving must leave the element rotation untouched.
        assert!(approx(
            rotation_stalk_result(0.0, center, press, press, false),
            0.0,
            1e-4
        ));
        assert!(approx(
            rotation_stalk_result(30.0, center, press, press, false),
            30.0,
            1e-4
        ));
        // Moving the cursor by a known world angle adds exactly that delta.
        let r = 36.0_f32;
        let press_top = egui::pos2(0.0, -r);
        let cur_right = egui::pos2(r, 0.0); // +90Â° around the up-vector
        assert!(approx(
            rotation_stalk_result(0.0, center, press_top, cur_right, false),
            90.0,
            1e-3
        ));
        assert!(approx(
            rotation_stalk_result(350.0, center, press_top, cur_right, false),
            80.0,
            1e-3
        ));
        // Shift snaps to 15Â° steps.
        let cur_slight = egui::pos2(10.0, -36.0);
        assert!(approx(
            rotation_stalk_result(0.0, center, press_top, cur_slight, true),
            15.0,
            1e-3
        ));
    }

    #[test]
    fn line_drag_geometry_preserves_direction_and_thin_aspect() {
        // Thin rectangles must keep their dragged dimensions.
        let thin = drag_creation_geometry(
            ToolKind::Rectangle,
            egui::pos2(100.0, 100.0),
            egui::pos2(500.0, 108.0),
        );
        assert_eq!(
            (thin.x, thin.y, thin.width, thin.height, thin.rotation_deg),
            (100.0, 100.0, 400.0, 8.0, 0.0)
        );

        // Arrow dragged up-left: arrowhead must land at the release point.
        let start = egui::pos2(300.0, 300.0);
        let end = egui::pos2(100.0, 100.0);
        let arrow = drag_creation_geometry(ToolKind::Arrow, start, end);
        let (a, tip) = rendered_line_endpoints(&arrow);
        assert!(pos_near(a, start, 2.0), "start {a:?} vs {start:?}");
        assert!(pos_near(tip, end, 2.0), "tip {tip:?} vs {end:?}");

        // Arrow dragged up-right.
        let start = egui::pos2(100.0, 300.0);
        let end = egui::pos2(400.0, 100.0);
        let arrow = drag_creation_geometry(ToolKind::Arrow, start, end);
        let (a, tip) = rendered_line_endpoints(&arrow);
        assert!(pos_near(a, start, 2.0), "start {a:?} vs {start:?}");
        assert!(pos_near(tip, end, 2.0), "tip {tip:?} vs {end:?}");

        // Plain line likewise points from press to release.
        let line = drag_creation_geometry(ToolKind::Line, start, end);
        let (a, b) = rendered_line_endpoints(&line);
        assert!(pos_near(a, start, 2.0), "start {a:?} vs {start:?}");
        assert!(pos_near(b, end, 2.0), "end {b:?} vs {end:?}");

        // ArrowLeft draws its head at the local top-left, so the extra 180Â° puts it at the end.
        let left_arrow = drag_creation_geometry_for_kind(Some(ShapeKind::ArrowLeft), start, end);
        let (tip, tail) = rendered_line_endpoints(&left_arrow);
        assert!(pos_near(tip, end, 2.0), "left-arrow tip {tip:?} vs {end:?}");
        assert!(
            pos_near(tail, start, 2.0),
            "left-arrow tail {tail:?} vs {start:?}"
        );

        // DoubleArrow has heads at both ends.
        let dbl = drag_creation_geometry_for_kind(Some(ShapeKind::DoubleArrow), start, end);
        let (a, b) = rendered_line_endpoints(&dbl);
        assert!(pos_near(a, start, 2.0));
        assert!(pos_near(b, end, 2.0));

        // DimensionLine is drawn along the local horizontal axis through the rect centre.
        let dim = drag_creation_geometry(ToolKind::DimensionLine, start, end);
        let r = geometry_rect(&dim);
        let p0 = rotate_point_about(
            r.center(),
            egui::pos2(r.left(), r.center().y),
            dim.rotation_deg,
        );
        let p1 = rotate_point_about(
            r.center(),
            egui::pos2(r.right(), r.center().y),
            dim.rotation_deg,
        );
        assert!(pos_near(p0, start, 1e-2), "dim start {p0:?} vs {start:?}");
        assert!(pos_near(p1, end, 1e-2), "dim end {p1:?} vs {end:?}");
    }

    #[test]
    fn snap_axis_delta_uses_rotated_aabb() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(100.0, 100.0));
        let aabb = rotated_rect_aabb(rect, 45.0);
        assert!(approx(aabb.width(), 141.421, 0.05));
        assert!(approx(aabb.center().x, 150.0, 1e-3));
        // Candidate left edge (aabb.left + delta) snaps to a target 3pt away.
        let target = aabb.left() + 3.0;
        let (delta, snapped) =
            snap_axis_delta(aabb, true, 0.0, &[target], 8.5).expect("should snap");
        assert!(approx(snapped, target, 1e-4));
        assert!(approx(aabb.left() + delta, target, 1e-3));
        // Centre snapping works too.
        let centre_target = aabb.center().x + 1.0;
        let (delta, snapped) =
            snap_axis_delta(aabb, true, 0.0, &[centre_target], 8.5).expect("centre snap");
        assert!(approx(snapped, centre_target, 1e-4));
        assert!(approx(aabb.center().x + delta, centre_target, 1e-3));
        // Outside the threshold nothing snaps.
        assert!(snap_axis_delta(aabb, true, 0.0, &[aabb.left() + 20.0], 8.5).is_none());
        // Vertical axis.
        let top_target = aabb.top() - 2.0;
        let (delta, snapped) =
            snap_axis_delta(aabb, false, 0.0, &[top_target], 8.5).expect("vertical snap");
        assert!(approx(snapped, top_target, 1e-4));
        assert!(approx(aabb.top() + delta, top_target, 1e-3));
    }

    #[test]
    fn point_to_segment_distance_supports_thin_line_hit_tolerance() {
        let a = egui::pos2(0.0, 0.0);
        let b = egui::pos2(100.0, 0.0);
        assert!(approx(
            distance_point_to_segment(egui::pos2(50.0, 3.0), a, b),
            3.0,
            1e-4
        ));
        assert!(approx(
            distance_point_to_segment(egui::pos2(50.0, 0.0), a, b),
            0.0,
            1e-4
        ));
        // Beyond either end, distance is measured to the nearest endpoint.
        assert!(approx(
            distance_point_to_segment(egui::pos2(-10.0, 0.0), a, b),
            10.0,
            1e-4
        ));
        assert!(approx(
            distance_point_to_segment(egui::pos2(110.0, 0.0), a, b),
            10.0,
            1e-4
        ));
        assert!(approx(
            distance_point_to_segment(egui::pos2(-3.0, 4.0), a, b),
            5.0,
            1e-4
        ));
        // Degenerate segment behaves like a point.
        assert!(approx(
            distance_point_to_segment(egui::pos2(3.0, 4.0), a, a),
            5.0,
            1e-4
        ));
    }

    #[test]
    fn egui_text_measurer_uses_egui_fonts_and_current_zoom_size() {
        let ctx = egui::Context::default();
        let family = egui::FontFamily::Proportional;
        let probe = "The quick brown fox jumps over 13 lazy dogs";
        let mut w13_1x = 0.0_f32;
        let mut w13_2x = 0.0_f32;
        let mut w13_1x_again = 0.0_f32;
        let mut w_empty = -1.0_f32;
        let mut w_space = 0.0_f32;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let m1 = EguiTextMeasurer {
                ctx,
                font_family: family.clone(),
                zoom: 1.0,
            };
            let m2 = EguiTextMeasurer {
                ctx,
                font_family: family.clone(),
                zoom: 2.0,
            };
            w13_1x = m1.measure_width(probe, 13.0);
            w13_1x_again = m1.measure_width(probe, 13.0);
            w13_2x = m2.measure_width(probe, 13.0);
            w_empty = m1.measure_width("", 13.0);
            w_space = m1.measure_width(" ", 13.0);
            // Must agree with a direct egui layout at the same font family/size.
            let direct = ctx.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        probe.to_owned(),
                        egui::FontId::new(13.0, family.clone()),
                        egui::Color32::PLACEHOLDER,
                    )
                    .size()
                    .x
            });
            assert!(
                (w13_1x - direct).abs() < 1e-3_f32,
                "adapter {w13_1x} vs egui {direct}"
            );
            // At zoom 2 the measurement is taken at 26px and converted back to points.
            let direct_2x = ctx.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        probe.to_owned(),
                        egui::FontId::new(26.0, family.clone()),
                        egui::Color32::PLACEHOLDER,
                    )
                    .size()
                    .x
            });
            assert!(
                (w13_2x - direct_2x / 2.0).abs() < 1e-3_f32,
                "2x adapter {w13_2x} vs egui {direct_2x}/2"
            );
        });
        assert!(w13_1x > 50.0_f32, "expected a readable width, got {w13_1x}");
        assert_eq!(w13_1x, w13_1x_again, "measurement must be deterministic");
        assert_eq!(w_empty, 0.0_f32);
        assert!(w_space > 0.0_f32 && w_space < w13_1x);
        // Sanity: the on-screen measurement is close to (but not exactly) proportional scaling.
        assert!(
            (w13_2x - w13_1x).abs() < 0.12_f32 * w13_1x,
            "expected near-proportional measurement: 1x={w13_1x}, 2x={w13_2x}"
        );
    }

    fn text_style_for_layout(font_size: f32) -> TextStyle {
        TextStyle {
            font_size,
            line_height_factor: 1.25_f32,
            auto_shrink_to_fit: false,
            ..TextStyle::default()
        }
    }

    #[test]
    fn text_alignment_helpers_follow_core_geometry() {
        // Left/justify: no offset. Center: half the slack. Right: full slack.
        assert_eq!(text_align_offset(HorizontalAlign::Left, 100.0, 40.0), 0.0);
        assert_eq!(
            text_align_offset(HorizontalAlign::Justified, 100.0, 40.0),
            0.0
        );
        assert_eq!(
            text_align_offset(HorizontalAlign::Center, 100.0, 40.0),
            30.0
        );
        assert_eq!(text_align_offset(HorizontalAlign::Right, 100.0, 40.0), 60.0);
        // A line wider than its column keeps natural alignment semantics (no clamp).
        assert_eq!(
            text_align_offset(HorizontalAlign::Center, 40.0, 100.0),
            -30.0
        );
        assert_eq!(
            text_align_offset(HorizontalAlign::Right, 40.0, 100.0),
            -60.0
        );

        // Vertical: top pins to the top; center/bottom clamp overflowing columns to zero shift.
        assert_eq!(text_vertical_shift(VerticalAlign::Top, 100.0, 40.0), 0.0);
        assert_eq!(
            text_vertical_shift(VerticalAlign::Center, 100.0, 40.0),
            30.0
        );
        assert_eq!(
            text_vertical_shift(VerticalAlign::Bottom, 100.0, 40.0),
            60.0
        );
        assert_eq!(text_vertical_shift(VerticalAlign::Center, 40.0, 100.0), 0.0);
        assert_eq!(text_vertical_shift(VerticalAlign::Bottom, 40.0, 100.0), 0.0);
    }

    #[test]
    fn selection_and_crop_chrome_use_palette_tokens_and_soft_marquee() {
        for (pal, dark_mode) in [(PALETTE_LIGHT, false), (PALETTE_DARK, true)] {
            let editable = selection_chrome(&pal, true, dark_mode);
            // Chrome is painted on white paper: light mode uses selection_box, dark mode uses the
            // stronger handle_border so the outline stays readable against the page.
            let expected_outline = if dark_mode {
                pal.handle_border
            } else {
                pal.selection_box
            };
            assert_eq!(editable.outline, expected_outline);
            assert_eq!(editable.outline_width, 1.5_f32);
            assert_eq!(editable.handle_fill, pal.surface);
            assert_eq!(editable.handle_border, pal.handle_border);
            assert!(editable.handle_radius >= 4.5_f32);
            assert!(editable.handle_stroke > 1.0_f32);
            // Marquee: soft accent wash, 1.5px outline and token rounding (no hard-coded RGB).
            assert_eq!(editable.marquee_stroke.width, 1.5_f32);
            assert_eq!(editable.marquee_stroke.color, expected_outline);
            assert_eq!(editable.marquee_rounding, RADIUS_SM);
            assert!(editable.marquee_fill.a() > 0 && editable.marquee_fill.a() < 60);

            let locked = selection_chrome(&pal, false, dark_mode);
            assert_eq!(locked.outline, on_paper_muted(&pal, dark_mode));
            assert_eq!(
                locked.outline,
                if dark_mode {
                    pal.text_disabled
                } else {
                    pal.text_muted
                }
            );
            assert!(locked.outline_width < editable.outline_width);

            let crop = crop_chrome(&pal);
            assert_eq!(crop.bracket, pal.handle_border);
            assert_eq!(crop.bracket_width, 3.0_f32);
            assert_eq!(crop.arm, 14.0_f32);
            assert_eq!(crop.dim.a(), 90);
            // `from_rgba_unmultiplied` premultiplies in linear space: the paper wash keeps equal
            // RGB channels and stays a translucent version of the paper fill in both themes.
            assert_eq!(crop.dim.r(), crop.dim.g());
            assert_eq!(crop.dim.g(), crop.dim.b());
            assert!(crop.dim.r() > 0);
            assert_ne!(crop.bracket, crop.dim);
        }
    }

    #[test]
    fn text_column_heights_and_justify_flags() {
        let line =
            |text: &str, column: usize, y: f32, width: f32, lh: f32| text_layout::TextLayoutLine {
                text: text.to_string(),
                column,
                x: 0.0,
                y,
                width,
                line_height: lh,
            };
        // 2 columns, pad_top = 5, line height 10: col 0 has 2 lines, col 1 has 1 line.
        let lines = vec![
            line("alpha beta", 0, 5.0, 40.0, 10.0),
            line("gamma", 0, 15.0, 20.0, 10.0),
            line("delta epsilon", 1, 5.0, 45.0, 10.0),
        ];
        let heights = text_column_heights(&lines, 2, 5.0);
        assert!(
            (heights[0] - 20.0).abs() < 1e-4,
            "col0 height {}",
            heights[0]
        );
        assert!(
            (heights[1] - 10.0).abs() < 1e-4,
            "col1 height {}",
            heights[1]
        );

        let meta = vec![
            text_layout::LineMeta {
                paragraph: 0,
                is_last_in_paragraph: false,
            },
            text_layout::LineMeta {
                paragraph: 0,
                is_last_in_paragraph: true,
            },
            text_layout::LineMeta {
                paragraph: 1,
                is_last_in_paragraph: false,
            },
        ];
        // col width 50: line0 (40) has slack, not last in para, not last in col -> justify.
        // line1 is last in col -> no. line2 is last in col -> no.
        let flags = justified_line_flags(&lines, &meta, 2, 50.0);
        assert_eq!(flags, vec![true, false, false]);

        // With a third line in column 1, line2 becomes justified (not last in para or col).
        let mut lines2 = lines.clone();
        lines2.push(line("zeta", 1, 15.0, 15.0, 10.0));
        let meta2 = vec![
            text_layout::LineMeta {
                paragraph: 0,
                is_last_in_paragraph: false,
            },
            text_layout::LineMeta {
                paragraph: 0,
                is_last_in_paragraph: true,
            },
            text_layout::LineMeta {
                paragraph: 1,
                is_last_in_paragraph: false,
            },
            text_layout::LineMeta {
                paragraph: 1,
                is_last_in_paragraph: true,
            },
        ];
        assert_eq!(
            justified_line_flags(&lines2, &meta2, 2, 50.0),
            vec![true, false, true, false]
        );

        // Full-width lines and last-in-paragraph lines are never stretched.
        let full = vec![
            line("alpha beta", 0, 5.0, 50.0, 10.0),
            line("gamma", 0, 15.0, 20.0, 10.0),
        ];
        let full_meta = vec![
            text_layout::LineMeta {
                paragraph: 0,
                is_last_in_paragraph: false,
            },
            text_layout::LineMeta {
                paragraph: 0,
                is_last_in_paragraph: true,
            },
        ];
        assert_eq!(
            justified_line_flags(&full, &full_meta, 1, 50.0),
            vec![false, false]
        );
    }

    #[test]
    fn justify_line_words_stretches_gaps_and_preserves_indent() {
        // 5pt per char at font size 10 (0.5em fake measurer).
        let measure = |t: &str| t.chars().count() as f32 * 5.0;
        // "aa bb cc" natural 40pt -> target 61pt => extra 21 over 2 gaps (+10.5 each).
        let placements = justify_line_words("aa bb cc", 61.0, measure).expect("stretch");
        assert_eq!(
            placements,
            vec![
                ("aa".to_string(), 0.0),
                ("bb".to_string(), 25.5),
                ("cc".to_string(), 51.0)
            ]
        );
        let last = placements.last().unwrap();
        assert!((last.1 + measure(&last.0) - 61.0).abs() < 1e-3);

        // Multiple spaces are preserved in the natural width.
        let placements = justify_line_words("aa  bb", 50.0, measure).expect("stretch");
        assert_eq!(
            placements,
            vec![("aa".to_string(), 0.0), ("bb".to_string(), 40.0)]
        );
        // Leading indentation is preserved and included in the natural width.
        let placements = justify_line_words("  aa bb", 40.0, measure).expect("stretch");
        assert_eq!(
            placements,
            vec![("aa".to_string(), 10.0), ("bb".to_string(), 30.0)]
        );
        // Single word or already-full line: nothing to justify ("aa bb" = 10+5+10 = 25pt).
        assert!(justify_line_words("word", 100.0, measure).is_none());
        assert!(justify_line_words("aa bb", 25.0, measure).is_none());
        assert!(justify_line_words("aa bb", 24.0, measure).is_none());
        assert!(justify_line_words("", 100.0, measure).is_none());
        assert!(justify_line_words("aa bb", f32::NAN, measure).is_none());
        // A small positive gap is still stretched ("aa bb" at 30pt => +5pt gap).
        let stretched = justify_line_words("aa bb", 30.0, measure).expect("stretch");
        assert_eq!(
            stretched,
            vec![("aa".to_string(), 0.0), ("bb".to_string(), 20.0)]
        );
    }

    #[test]
    fn shared_layout_assigns_columns_and_positions_from_core_coordinates() {
        let ctx = egui::Context::default();
        let family = egui::FontFamily::Proportional;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            // 100x40 frame, no padding, 2 columns, 10pt gutter -> column width (100-10)/2 = 45.
            // 10pt * 1.25 = 12.5pt line height -> 3 lines per column (40 / 12.5 = 3.2).
            let style = text_style_for_layout(10.0);
            let layout = layout_canvas_text(
                ctx,
                1.0,
                &family,
                "one\ntwo\nthree\nfour",
                &style,
                100.0,
                40.0,
                [0.0; 4],
                2,
                10.0,
            );
            assert_eq!(layout.metrics.column_count, 2);
            assert!(
                (layout.metrics.column_width - 45.0).abs() < 1e-3,
                "col width {}",
                layout.metrics.column_width
            );
            assert!((layout.metrics.column_gutter - 10.0).abs() < 1e-3);
            assert_eq!(layout.result.font_size, 10.0);
            assert!(!layout.result.overflow);
            assert_eq!(layout.result.max_lines, 6);
            let summary: Vec<(&str, usize, f32, f32)> = layout
                .result
                .lines
                .iter()
                .map(|l| (l.text.as_str(), l.column, l.x, l.y))
                .collect();
            assert_eq!(
                summary,
                vec![
                    ("one", 0, 0.0, 0.0),
                    ("two", 0, 0.0, 12.5),
                    ("three", 0, 0.0, 25.0),
                    ("four", 1, 55.0, 0.0),
                ]
            );

            // Content wider than a column wraps, and the assignment stays sequential.
            let layout = layout_canvas_text(
                ctx,
                1.0,
                &family,
                "alpha beta gamma delta epsilon zeta eta theta",
                &style,
                60.0,
                200.0,
                [0.0; 4],
                2,
                10.0,
            );
            assert_eq!(layout.metrics.column_width, 25.0);
            let mut last_col = 0usize;
            for line in &layout.result.lines {
                assert!(
                    line.column >= last_col,
                    "columns must be filled sequentially"
                );
                assert_eq!(line.x, if line.column == 0 { 0.0 } else { 35.0 });
                assert!(
                    line.width <= 25.0 + 0.5,
                    "line {:?} too wide: {}",
                    line.text,
                    line.width
                );
                last_col = line.column;
            }
        });
    }

    #[test]
    fn shared_layout_auto_fits_with_egui_measurer_and_respects_frame() {
        let ctx = egui::Context::default();
        let family = egui::FontFamily::Proportional;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let text = "The quick brown fox jumps over the lazy dog again and again and again";
            let mut style = text_style_for_layout(20.0);
            style.auto_shrink_to_fit = true;
            // 120x44 frame, 2pt padding, 2 columns, 8pt gutter -> content 116x40, col width 54.
            let layout = layout_canvas_text(
                ctx, 1.0, &family, text, &style, 120.0, 44.0, [2.0; 4], 2, 8.0,
            );
            assert_eq!(layout.metrics.column_count, 2);
            assert!((layout.metrics.content_width - 116.0).abs() < 1e-3);
            assert!((layout.metrics.content_height - 40.0).abs() < 1e-3);
            assert!((layout.metrics.column_width - 54.0).abs() < 1e-3);
            assert_eq!(layout.result.lines.len(), layout.meta.len());
            assert_eq!(layout.result.total_lines, layout.result.lines.len());
            assert_eq!(
                layout.result.overflow,
                layout.result.total_lines > layout.result.max_lines
            );
            assert!(
                layout.result.font_size < 20.0,
                "auto-fit should shrink, got {}",
                layout.result.font_size
            );
            assert!(layout.result.font_size >= 5.0);
            assert!(!layout.result.lines.is_empty());

            let expected_lh = layout.result.font_size * style.line_height_factor;
            for line in &layout.result.lines {
                assert!((line.line_height - expected_lh).abs() < 1e-3);
                assert!(line.x >= 2.0 - 1e-3 && line.x < 120.0);
                assert!(line.y >= 2.0 - 1e-3);
                let expected_x = if line.column == 0 {
                    2.0
                } else {
                    2.0 + 54.0 + 8.0
                };
                assert!((line.x - expected_x).abs() < 1e-3);
                if !layout.result.overflow {
                    assert!(
                        line.width <= 54.0 + 0.5,
                        "line {:?} too wide: {}",
                        line.text,
                        line.width
                    );
                }
            }

            // Vertical alignment uses the per-column used height from the core line coordinates.
            let heights = text_column_heights(&layout.result.lines, 2, 2.0);
            for h in &heights {
                if layout.result.overflow {
                    assert!(*h >= 0.0);
                } else {
                    assert!(
                        *h <= layout.metrics.content_height + 0.5,
                        "used height {h} > content"
                    );
                }
            }
            if !layout.result.overflow {
                let col0_shift = text_vertical_shift(
                    VerticalAlign::Center,
                    layout.metrics.content_height,
                    heights[0],
                );
                assert!(
                    col0_shift >= 0.0 && col0_shift <= layout.metrics.content_height * 0.5 + 0.5
                );
            }

            // Without auto-shrink the requested size is preserved and overflow is reported.
            let mut fixed_style = text_style_for_layout(20.0);
            fixed_style.auto_shrink_to_fit = false;
            let fixed = layout_canvas_text(
                ctx,
                1.0,
                &family,
                text,
                &fixed_style,
                120.0,
                44.0,
                [2.0; 4],
                2,
                8.0,
            );
            assert_eq!(fixed.result.font_size, 20.0);
            assert!(
                fixed.result.overflow,
                "long text at 20pt should overflow the tiny frame"
            );
        });
    }

    #[test]
    fn rendered_line_galleys_match_core_measured_widths() {
        let ctx = egui::Context::default();
        let family = egui::FontFamily::Proportional;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let painter = ui.painter().clone();
                let mut style = text_style_for_layout(14.0);
                style.align = HorizontalAlign::Center;
                let text = "Layout parity check: wrapped lines should render at the width the shared core measured, so center alignment stays exact across zoom levels.";
                let zoom = 1.5_f32;
                let layout = layout_canvas_text(ctx, zoom, &family, text, &style, 180.0, 70.0, [3.0; 4], 2, 8.0);
                assert!(!layout.result.lines.is_empty());
                assert!(layout.metrics.column_width > 10.0);
                let font_id = egui::FontId::new(layout.result.font_size * zoom, family.clone());
                for line in &layout.result.lines {
                    // A line laid out no-wrap at the core's font size must have the width the core
                    // measured (this is what Center/Right offsets and justified gaps rely on).
                    let galley = build_text_line_galley(
                        &painter,
                        &line.text,
                        &font_id,
                        line.line_height * zoom,
                        style.italic,
                        egui::Stroke::NONE,
                    );
                    let rendered_pt = galley.size().x / zoom;
                    assert!(
                        (rendered_pt - line.width).abs() <= 0.25_f32,
                        "line {:?}: rendered {rendered_pt}pt vs core {}pt",
                        line.text,
                        line.width
                    );
                    let offset = text_align_offset(style.align, layout.metrics.column_width, line.width);
                    let left = line.x + offset;
                    let right = left + rendered_pt;
                    let col_right = line.x + layout.metrics.column_width;
                    assert!(left >= layout.metrics.padding[3] - 0.5, "line {:?} left {left}", line.text);
                    assert!(right <= col_right + 0.5, "line {:?} right {right} > column right {col_right}", line.text);
                }
            });
        });
    }

    #[test]
    fn inline_editor_char_selection_maps_to_utf8_byte_offsets() {
        assert_eq!(char_range_to_byte_range("", 0, 0), (0, 0));
        assert_eq!(char_range_to_byte_range("abcdef", 1, 4), (1, 4));
        // Egui cursor ends can arrive in either order.
        assert_eq!(char_range_to_byte_range("abcdef", 4, 1), (1, 4));
        assert_eq!(char_range_to_byte_range("abcdef", 2, 2), (2, 2));
        // 'a' 0..1, 'é' 1..3, '😀' 3..7, 'z' 7..8.
        let unicode = "aé😀z";
        assert_eq!(char_range_to_byte_range(unicode, 0, 4), (0, 8));
        assert_eq!(char_range_to_byte_range(unicode, 1, 3), (1, 7));
        assert_eq!(char_range_to_byte_range(unicode, 3, 1), (1, 7));
        assert_eq!(char_range_to_byte_range(unicode, 2, 4), (3, 8));
        // Out-of-range cursor indices clamp to the end instead of panicking.
        assert_eq!(char_range_to_byte_range(unicode, 0, 99), (0, 8));
        assert_eq!(char_range_to_byte_range(unicode, 99, 100), (8, 8));
    }

    #[test]
    fn inline_editor_runs_follow_edits_and_selection_stays_on_char_boundaries() {
        // "aé😀z": a=0..1, é=1..3, 😀=3..7, z=7..8. Style the "é😀" run (bytes 1..7).
        let old_text = "aé😀z";
        let mut runs = vec![TextStyleRun {
            start: 1,
            end: 7,
            style_id: 3,
        }];

        // Typing "X" right after "a" (char 1 / byte 1) extends the run to include X, matching the
        // style-of-character-to-the-right rule of adjust_text_runs_for_edit.
        let new_text = "aXé😀z"; // a=0, X=1, é=2..4, 😀=4..8, z=8..9
        crate::model::adjust_text_runs_for_edit(&mut runs, old_text, new_text);
        assert_eq!(
            runs,
            vec![TextStyleRun {
                start: 1,
                end: 8,
                style_id: 3,
            }]
        );
        // A selection over "Xé" (chars 1..3, cursor ends reversed) becomes bytes 1..4.
        let (start, end) = char_range_to_byte_range(new_text, 3, 1);
        assert_eq!((start, end), (1, 4));
        assert!(new_text.is_char_boundary(start) && new_text.is_char_boundary(end));
        let selection = TextEditSelection {
            element_id: 42,
            start,
            end,
        };
        assert_eq!(selection.element_id, 42);
        assert!(selection.start < selection.end);

        // Deleting the emoji (bytes 3..7 of the original) clips the run to "é" (bytes 1..3) in the
        // resulting "aéz".
        let mut runs = vec![TextStyleRun {
            start: 1,
            end: 7,
            style_id: 3,
        }];
        let deleted = "aéz";
        crate::model::adjust_text_runs_for_edit(&mut runs, old_text, deleted);
        assert_eq!(
            runs,
            vec![TextStyleRun {
                start: 1,
                end: 3,
                style_id: 3,
            }]
        );
        assert_eq!(char_range_to_byte_range(deleted, 1, 2), (1, 3));
    }

    #[test]
    fn galley_row_top_prefers_the_new_row_at_a_wrap_boundary() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = 80.0;
            job.append(
                "one two three four five six seven eight nine",
                0.0,
                egui::TextFormat {
                    font_id: egui::FontId::proportional(14.0),
                    ..Default::default()
                },
            );
            let galley = ctx.fonts(|f| f.layout_job(job));
            assert!(galley.rows.len() >= 2, "text should wrap to multiple rows");
            let second_row_char = galley.rows[0].char_count_excluding_newline();
            let top = galley_row_top_for_char(&galley, second_row_char);
            let expected = galley.rows[1].min_y();
            assert!(
                (top - expected).abs() < 0.01,
                "first char of row 2 should scroll to row 2 (got {top}, expected {expected})"
            );
        });
    }

    #[test]
    fn egui_rich_text_measurer_matches_direct_egui_layout_and_scales_with_zoom() {
        let ctx = egui::Context::default();
        let families: std::collections::HashSet<String> = std::collections::HashSet::new();
        let probe = "Rich text 123 – café";
        let style = TextStyle {
            font_family: "Segoe UI".to_string(),
            font_size: 14.0,
            bold: false,
            italic: false,
            ..TextStyle::default()
        };
        let mut w_1x = 0.0_f32;
        let mut w_2x = 0.0_f32;
        let mut w_empty = -1.0_f32;
        let mut w_space = 0.0_f32;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let m1 = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            let m2 = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 2.0,
            };
            w_1x = m1.measure(probe, &style);
            w_2x = m2.measure(probe, &style);
            w_empty = m1.measure("", &style);
            w_space = m1.measure(" ", &style);
            // Empty valid-font set resolves to egui's proportional family for this style.
            let direct = ctx.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        probe.to_owned(),
                        egui::FontId::new(14.0, egui::FontFamily::Proportional),
                        egui::Color32::PLACEHOLDER,
                    )
                    .size()
                    .x
            });
            assert!(
                (w_1x - direct).abs() < 1e-3_f32,
                "adapter {w_1x} vs egui {direct}"
            );
            let direct_2x = ctx.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        probe.to_owned(),
                        egui::FontId::new(28.0, egui::FontFamily::Proportional),
                        egui::Color32::PLACEHOLDER,
                    )
                    .size()
                    .x
            });
            assert!(
                (w_2x - direct_2x / 2.0).abs() < 1e-3_f32,
                "2x adapter {w_2x} vs egui {direct_2x}/2"
            );
        });
        assert_eq!(w_empty, 0.0_f32);
        assert!(w_space > 0.0_f32 && w_space < w_1x);
        assert!(w_1x > 50.0_f32);
        assert!((w_2x - w_1x).abs() < 0.12_f32 * w_1x);
    }

    #[test]
    fn canvas_frame_metrics_matches_text_layout_and_rich_column_geometry() {
        let padding = [4.0_f32, 6.0_f32, 8.0_f32, 10.0_f32];
        let metrics = canvas_frame_metrics(300.0, 120.0, padding, 3, 12.0);
        let input = text_layout::TextLayoutInput {
            text: "",
            frame_width: 300.0,
            frame_height: 120.0,
            padding_pt: padding,
            columns: 3,
            column_gutter_pt: 12.0,
            font_size: 12.0,
            line_height_factor: 1.0,
            auto_shrink: false,
        };
        let spec = crate::rich_text::FlowFrameSpec {
            width: 300.0,
            height: 120.0,
            padding_pt: padding,
            columns: 3,
            column_gutter_pt: 12.0,
            vertical_align: VerticalAlign::Top,
            auto_shrink: false,
            hyphenate: false,
            no_wrap: false,
            wrap_obstacles: Vec::new(),
            first_line_indent_pt: 0.0,
        };
        assert_eq!(metrics.column_count, input.resolved_columns());
        assert_eq!(metrics.column_count, spec.resolved_columns());
        assert_eq!(metrics.column_count, 3);
        assert!((metrics.column_width - input.column_width()).abs() < 1e-4_f32);
        assert!((metrics.column_width - spec.column_width()).abs() < 1e-4_f32);
        assert!((metrics.column_x(2) - spec.column_x(2)).abs() < 1e-4_f32);
        assert!((metrics.content_height - input.content_height()).abs() < 1e-4_f32);
        assert!((metrics.content_height - spec.content_height()).abs() < 1e-4_f32);
        // Rich span line height honors the base factor and stays finite for degenerate styles.
        let styled = TextStyle {
            font_size: 16.0,
            line_height_factor: 1.5,
            ..TextStyle::default()
        };
        assert!((rich_span_line_height_px(&styled, 2.0) - 48.0_f32).abs() < 1e-3_f32);
        let degenerate = TextStyle {
            font_size: f32::NAN,
            line_height_factor: f32::NAN,
            ..TextStyle::default()
        };
        let height = rich_span_line_height_px(&degenerate, f32::NAN);
        assert!(height.is_finite() && height > 0.0_f32);
    }

    #[test]
    fn rich_story_spans_render_at_the_widths_the_rich_engine_measured() {
        let ctx = egui::Context::default();
        // Register the custom semibold family like app startup, so bold spans resolve and paint
        // without needing system fonts in this headless test.
        let mut fonts = egui::FontDefinitions::default();
        if let Some(proportional) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("SegoeSemibold".into()), proportional);
        }
        ctx.set_fonts(fonts);
        let valid_families: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
        doc.character_styles.push(DocumentCharacterStyle {
            id: 7,
            name: "Accent".to_string(),
            overrides: CharacterStyleOverrides {
                font_size: Some(20.0),
                bold: Some(true),
                italic: Some(true),
                underline: Some(true),
                color: Some([200, 40, 40, 255]),
                ..CharacterStyleOverrides::default()
            },
        });
        let frame = LayoutElement {
            id: 1,
            name: "Rich".to_string(),
            x: 0.0,
            y: 0.0,
            width: 170.0,
            height: 90.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Plain styled words wrap nicely".to_string(),
                style: TextStyle {
                    font_size: 13.0,
                    ..TextStyle::default()
                },
                columns: 1,
                column_gutter_pt: 0.0,
                padding_pt: [3.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: vec![TextStyleRun {
                    start: 6,
                    end: 12,
                    style_id: 7,
                }],
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
            },
        };
        let elements: BTreeMap<ElementId, LayoutElement> = BTreeMap::from([(1, frame)]);
        doc.pages[0].elements = elements.clone();
        assert!(crate::text_story::renders_with_rich_path(&elements[&1]));
        let mut plain = elements[&1].clone();
        if let ElementPayload::TextFrame {
            runs,
            hyphenate,
            flow_prev,
            flow_next,
            ..
        } = &mut plain.payload
        {
            runs.clear();
            *hyphenate = false;
            *flow_prev = None;
            *flow_next = None;
        }
        assert!(!crate::text_story::renders_with_rich_path(&plain));

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let painter = ui.painter().clone();
                let zoom = 1.25_f32;
                let measurer = EguiRichTextMeasurer {
                    ctx,
                    valid_font_families: &valid_families,
                    zoom,
                };
                let layout =
                    crate::text_story::layout_story_for_frame(&doc, &elements, 0, 1, &measurer)
                        .expect("rich story layout");
                assert!(!layout.lines.is_empty());
                assert!(layout.lines.iter().all(|line| !line.spans.is_empty()));
                let mut styled_spans = 0usize;
                for line in &layout.lines {
                    for span in &line.spans {
                        let style = &span.style;
                        let family = resolve_safe_font_family(
                            &valid_families,
                            &style.font_family,
                            style.bold,
                            style.italic,
                        );
                        let font_id = egui::FontId::new(style.font_size * zoom, family);
                        let galley = build_text_line_galley(
                            &painter,
                            &span.text,
                            &font_id,
                            rich_span_line_height_px(style, zoom),
                            style.italic,
                            egui::Stroke::NONE,
                        );
                        let rendered_pt = galley.size().x / zoom;
                        assert!(
                            (rendered_pt - span.width).abs() <= 0.25_f32,
                            "span {:?}: rendered {rendered_pt}pt vs engine {}pt",
                            span.text,
                            span.width
                        );
                        if style.bold && style.font_size > 13.5_f32 {
                            styled_spans += 1;
                        }
                    }
                }
                assert!(
                    styled_spans > 0,
                    "the character-style run should produce bold, larger spans"
                );
            });
        });
    }

    #[test]
    fn table_cell_hit_mapping_handles_rotation_and_borders() {
        let make_table = |rotation_deg: f32| LayoutElement {
            id: 1,
            name: "Table".to_string(),
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
            rotation_deg,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: 2,
                cols: 2,
                cells: vec![
                    vec![String::new(), String::new()],
                    vec![String::new(), String::new()],
                ],
                col_widths: vec![50.0, 50.0],
                row_heights: vec![50.0, 50.0],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 4.0,
                border_color: [0, 0, 0, 255],
                border_width: 1.0,
                header_fill: None,
                alt_row_fill: None,
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
        };
        let table = make_table(0.0);
        assert_eq!(
            table_cell_at_doc_pt(&table, egui::pos2(10.0, 10.0)),
            Some((0, 0))
        );
        assert_eq!(
            table_cell_at_doc_pt(&table, egui::pos2(90.0, 10.0)),
            Some((0, 1))
        );
        assert_eq!(
            table_cell_at_doc_pt(&table, egui::pos2(90.0, 90.0)),
            Some((1, 1))
        );
        // Border overshoot saturates to the last cell instead of (0, 0).
        assert_eq!(
            table_cell_at_doc_pt(&table, egui::pos2(100.0, 100.0)),
            Some((1, 1))
        );

        // 90Â° rotated: local cell (0,0) centre (25,25) maps to world (75,25).
        let rotated = make_table(90.0);
        assert_eq!(
            table_cell_at_doc_pt(&rotated, egui::pos2(75.0, 25.0)),
            Some((0, 0))
        );
        // local cell (1,1) centre (75,75) -> world (25,75).
        assert_eq!(
            table_cell_at_doc_pt(&rotated, egui::pos2(25.0, 75.0)),
            Some((1, 1))
        );

        // Non-table payload yields None.
        let text = LayoutElement {
            id: 2,
            name: "Text".to_string(),
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: String::new(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0,
                padding_pt: [0.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
            },
        };
        assert!(table_cell_at_doc_pt(&text, egui::pos2(5.0, 5.0)).is_none());
    }

    #[test]
    fn utc_timestamp_formats_epoch_and_known_date() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_utc_timestamp(951_782_400), "2000-02-29T00:00:00Z");
    }

    fn marquee_elem(
        id: ElementId,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        rotation_deg: f32,
        locked: bool,
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Marquee {id}"),
            x,
            y,
            width,
            height,
            rotation_deg,
            opacity: 1.0,
            locked,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle { corner_radius: 0.0 },
                fill: FillStyle::Solid([200, 200, 200, 255]),
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },
        }
    }

    #[test]
    fn marquee_selects_only_elements_fully_inside_the_frame() {
        let layers = PublisherDocument::create_blank_document(PageFormat::A4Portrait).layers;
        let mut elements = BTreeMap::new();
        // Fully inside (16x16 at 10,10).
        elements.insert(1, marquee_elem(1, 10.0, 10.0, 16.0, 16.0, 0.0, false));
        // Partially intersected from the right: touches/crosses the marquee edge.
        elements.insert(2, marquee_elem(2, 50.0, 10.0, 30.0, 16.0, 0.0, false));
        // Partially intersected from below.
        elements.insert(3, marquee_elem(3, 10.0, 60.0, 16.0, 30.0, 0.0, false));
        // Completely outside.
        elements.insert(4, marquee_elem(4, 80.0, 80.0, 10.0, 10.0, 0.0, false));
        // Rotated element whose rotated AABB crosses the right edge (40..74 > 70).
        elements.insert(5, marquee_elem(5, 60.0, 35.0, 20.0, 20.0, 45.0, false));
        // Locked element fully inside must not be selected.
        elements.insert(6, marquee_elem(6, 20.0, 25.0, 10.0, 10.0, 0.0, true));
        // Exactly touching the inside edge: contained (right edge == marquee right).
        elements.insert(7, marquee_elem(7, 54.0, 30.0, 16.0, 16.0, 0.0, false));

        let marquee = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(70.0, 70.0));
        let hits = marquee_selection_ids(&elements, &layers, &BTreeMap::new(), marquee);
        assert_eq!(
            hits,
            vec![1, 7],
            "only fully contained unlocked elements selected"
        );

        // A group that straddles the marquee edge selects nothing; a fully enclosed group
        // selects all editable members. Locked members are ignored and do not block a group.
        let mut grouped = BTreeMap::new();
        grouped.insert(1, marquee_elem(1, 10.0, 10.0, 16.0, 16.0, 0.0, false));
        grouped.insert(2, marquee_elem(2, 60.0, 10.0, 30.0, 16.0, 0.0, false)); // partial
        grouped.insert(3, marquee_elem(3, 10.0, 40.0, 16.0, 16.0, 0.0, false));
        grouped.insert(4, marquee_elem(4, 30.0, 40.0, 16.0, 16.0, 0.0, false));
        grouped.insert(5, marquee_elem(5, 60.0, 40.0, 16.0, 16.0, 0.0, true)); // locked, inside
        let mut groups = BTreeMap::new();
        groups.insert(1, 100u64);
        groups.insert(2, 100u64);
        groups.insert(3, 200u64);
        groups.insert(4, 200u64);
        groups.insert(5, 200u64);
        let hits = marquee_selection_ids(&grouped, &layers, &groups, marquee);
        assert_eq!(
            hits,
            vec![3, 4],
            "partial group 100 is skipped; enclosed group 200 selects editable members only"
        );
        // Hidden/locked members are never selected and do not block the remaining editable
        // member; moving member 4 outside and hiding it leaves only member 3 selectable.
        let mut hidden = grouped.clone();
        hidden.get_mut(&4).unwrap().visible = false;
        hidden.get_mut(&4).unwrap().x = 80.0;
        let hits = marquee_selection_ids(&hidden, &layers, &groups, marquee);
        assert_eq!(
            hits,
            vec![3],
            "hidden members are ignored; member 3 is fully inside"
        );
    }

    #[test]
    fn multi_resize_transform_keeps_the_opposite_anchor_and_scale() {
        let orig = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(200.0, 100.0));
        // Free bottom-right: both axes follow the mouse, top-left stays fixed.
        let (r, anchor, sx, sy) = multi_selection_resize_transform(
            orig,
            ResizeHandle::BottomRight,
            egui::pos2(300.0, 200.0),
            egui::pos2(400.0, 300.0),
            false,
        );
        assert!(pos_near(anchor, egui::pos2(100.0, 100.0), 1e-3));
        assert!(approx(r.width(), 300.0, 1e-3) && approx(r.height(), 200.0, 1e-3));
        assert!(approx(r.left(), 100.0, 1e-3) && approx(r.top(), 100.0, 1e-3));
        assert!(approx(sx, 1.5, 1e-4) && approx(sy, 2.0, 1e-4));

        // Uniform bottom-right: dominant vertical drag scales width by dy * aspect (2).
        let (r, anchor, sx, sy) = multi_selection_resize_transform(
            orig,
            ResizeHandle::BottomRight,
            egui::pos2(300.0, 200.0),
            egui::pos2(320.0, 300.0),
            true,
        );
        assert!(pos_near(anchor, egui::pos2(100.0, 100.0), 1e-3));
        assert!(approx(r.width(), 400.0, 1e-3) && approx(r.height(), 200.0, 1e-3));
        assert!(approx(sx, 2.0, 1e-4) && approx(sy, 2.0, 1e-4));

        // Uniform right-center scales around the vertical centre and keeps the left edge fixed.
        let (r, anchor, sx, sy) = multi_selection_resize_transform(
            orig,
            ResizeHandle::RightCenter,
            egui::pos2(300.0, 150.0),
            egui::pos2(350.0, 150.0),
            true,
        );
        assert!(pos_near(anchor, egui::pos2(100.0, 150.0), 1e-3));
        assert!(approx(r.width(), 250.0, 1e-3) && approx(r.height(), 125.0, 1e-3));
        assert!(approx(r.left(), 100.0, 1e-3));
        assert!(approx(r.center().y, 150.0, 1e-3));
        assert!(approx(sx, 1.25, 1e-4) && approx(sy, 1.25, 1e-4));

        // Free top-center pulls the top edge and anchors the bottom edge.
        let (r, anchor, sx, sy) = multi_selection_resize_transform(
            orig,
            ResizeHandle::TopCenter,
            egui::pos2(200.0, 100.0),
            egui::pos2(200.0, 50.0),
            false,
        );
        assert!(pos_near(anchor, egui::pos2(200.0, 200.0), 1e-3));
        assert!(approx(r.height(), 150.0, 1e-3) && approx(r.top(), 50.0, 1e-3));
        assert!(approx(sx, 1.0, 1e-4) && approx(sy, 1.5, 1e-4));

        // Free top-left anchors the bottom-right corner.
        let (r, anchor, _, _) = multi_selection_resize_transform(
            orig,
            ResizeHandle::TopLeft,
            egui::pos2(100.0, 100.0),
            egui::pos2(150.0, 120.0),
            false,
        );
        assert!(pos_near(anchor, egui::pos2(300.0, 200.0), 1e-3));
        assert!(approx(r.right(), 300.0, 1e-3) && approx(r.bottom(), 200.0, 1e-3));
        assert!(approx(r.width(), 150.0, 1e-3) && approx(r.height(), 80.0, 1e-3));

        // Shrinking cannot produce a degenerate/negative selection box.
        let (r, _, sx, sy) = multi_selection_resize_transform(
            orig,
            ResizeHandle::BottomRight,
            egui::pos2(300.0, 200.0),
            egui::pos2(-1000.0, -1000.0),
            false,
        );
        assert!(r.width() >= MULTI_RESIZE_MIN_PT && r.height() >= MULTI_RESIZE_MIN_PT);
        assert!(sx > 0.0 && sy > 0.0 && sx.is_finite() && sy.is_finite());
    }

    #[test]
    fn multi_resize_scales_every_selected_object_and_table_tracks() {
        let mut elements = BTreeMap::new();
        elements.insert(1, marquee_elem(1, 100.0, 100.0, 100.0, 50.0, 0.0, false));
        elements.insert(2, marquee_elem(2, 250.0, 150.0, 50.0, 50.0, 0.0, false));
        // Rotated element: its centre must scale about the same anchor while its local size
        // scales; rotation is preserved.
        elements.insert(3, marquee_elem(3, 300.0, 100.0, 40.0, 20.0, 90.0, false));
        let mut table = marquee_elem(4, 100.0, 250.0, 100.0, 50.0, 0.0, false);
        table.payload = ElementPayload::Table {
            rows: 2,
            cols: 2,
            cells: vec![vec![String::new(); 2]; 2],
            col_widths: vec![50.0, 50.0],
            row_heights: vec![25.0, 25.0],
            auto_row_heights: false,
            header_rows: 0,
            cell_padding_pt: 4.0,
            border_color: [180, 200, 225, 255],
            border_width: 1.0,
            header_fill: None,
            alt_row_fill: None,
            merged_cells: Vec::new(),
            cell_formats: Vec::new(),
        };
        elements.insert(4, table);

        let origins: Vec<(ElementId, egui::Rect, f32)> = elements
            .iter()
            .map(|(&id, e)| (id, e.rect(), e.rotation_deg))
            .collect();
        // Anchor at the top-left of the combined box, scale 2x in both axes.
        let applied = apply_multi_resize(
            &mut elements,
            &origins,
            egui::pos2(100.0, 100.0),
            2.0_f32,
            2.0_f32,
        );
        assert_eq!(applied, 4);

        let e1 = elements.get(&1).unwrap();
        assert!(approx(e1.x, 100.0, 1e-3) && approx(e1.y, 100.0, 1e-3));
        assert!(approx(e1.width, 200.0, 1e-3) && approx(e1.height, 100.0, 1e-3));

        // Element 2's centre (275,175) maps to (450,250): a 100x100 square centred there.
        let e2 = elements.get(&2).unwrap();
        assert!(approx(e2.x, 400.0, 1e-3) && approx(e2.y, 200.0, 1e-3));
        assert!(approx(e2.width, 100.0, 1e-3) && approx(e2.height, 100.0, 1e-3));

        // Rotated element 3: centre (320,110) -> (540,120), local size 80x40, rotation kept.
        let e3 = elements.get(&3).unwrap();
        assert!(approx(e3.rect().center().x, 540.0, 1e-3));
        assert!(approx(e3.rect().center().y, 120.0, 1e-3));
        assert!(approx(e3.width, 80.0, 1e-3) && approx(e3.height, 40.0, 1e-3));
        assert!(approx(e3.rotation_deg, 90.0, 1e-3));

        // Table frame grows 2x and its column widths / row heights follow the frame.
        let t = elements.get(&4).unwrap();
        assert!(approx(t.x, 100.0, 1e-3) && approx(t.y, 400.0, 1e-3));
        assert!(approx(t.width, 200.0, 1e-3) && approx(t.height, 100.0, 1e-3));
        if let ElementPayload::Table {
            col_widths,
            row_heights,
            ..
        } = &t.payload
        {
            assert_eq!(col_widths, &vec![100.0_f32, 100.0_f32]);
            assert_eq!(row_heights, &vec![50.0_f32, 50.0_f32]);
        } else {
            panic!("expected table payload");
        }
    }

    #[test]
    fn text_frame_interior_band_tracks_zoom_and_small_frames() {
        // At 1x a 5 px band is reserved on each side of a 200x100 frame.
        assert!(!point_in_text_frame_interior(
            egui::pos2(4.0, 50.0),
            200.0,
            100.0,
            1.0
        ));
        assert!(!point_in_text_frame_interior(
            egui::pos2(50.0, 4.0),
            200.0,
            100.0,
            1.0
        ));
        assert!(!point_in_text_frame_interior(
            egui::pos2(196.0, 50.0),
            200.0,
            100.0,
            1.0
        ));
        assert!(point_in_text_frame_interior(
            egui::pos2(6.0, 6.0),
            200.0,
            100.0,
            1.0
        ));
        assert!(point_in_text_frame_interior(
            egui::pos2(100.0, 50.0),
            200.0,
            100.0,
            1.0
        ));
        // At 2x zoom the band is 2.5 document points, so (3, 50) is text area.
        assert!(point_in_text_frame_interior(
            egui::pos2(3.0, 50.0),
            200.0,
            100.0,
            2.0
        ));
        // The band is capped at 30% of a tiny frame's dimension: 10x10 -> band 3.
        assert!(!point_in_text_frame_interior(
            egui::pos2(2.0, 5.0),
            10.0,
            10.0,
            1.0
        ));
        assert!(point_in_text_frame_interior(
            egui::pos2(5.0, 5.0),
            10.0,
            10.0,
            1.0
        ));
        // Degenerate or non-finite data is never an interior hit.
        assert!(!point_in_text_frame_interior(
            egui::pos2(5.0, 5.0),
            0.0,
            10.0,
            1.0
        ));
        assert!(!point_in_text_frame_interior(
            egui::pos2(f32::NAN, 5.0),
            100.0,
            100.0,
            1.0
        ));
    }

    #[test]
    fn element_local_point_undoes_rotation_about_center() {
        let elem = LayoutElement {
            id: 1,
            name: "Rotated".to_string(),
            x: 100.0,
            y: 100.0,
            width: 100.0,
            height: 50.0,
            rotation_deg: 90.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: String::new(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 12.0,
                padding_pt: [2.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
            },
        };
        // Center maps to the frame-local center regardless of rotation.
        let center = element_local_point(&elem, elem.rect().center());
        assert!(approx(center.x, 50.0, 1e-3) && approx(center.y, 25.0, 1e-3));
        // The rotated top-left corner (175, 75) maps back to local (0, 0).
        let corner = element_local_point(&elem, egui::pos2(175.0, 75.0));
        assert!(approx(corner.x, 0.0, 1e-3) && approx(corner.y, 0.0, 1e-3));
        // Unrotated point subtraction.
        let mut plain = elem.clone();
        plain.rotation_deg = 0.0;
        let local = element_local_point(&plain, egui::pos2(130.0, 140.0));
        assert!(approx(local.x, 30.0, 1e-3) && approx(local.y, 40.0, 1e-3));
    }

    #[test]
    fn raw_byte_to_char_index_clamps_utf8_boundaries() {
        let text = "aé😀z";
        assert_eq!(raw_byte_to_char_index(text, 0), 0);
        assert_eq!(raw_byte_to_char_index(text, 1), 1);
        // Byte 2 is inside 'é' (bytes 1..3): clamp back to byte 1.
        assert_eq!(raw_byte_to_char_index(text, 2), 1);
        assert_eq!(raw_byte_to_char_index(text, 3), 2);
        // Byte 5 is inside the emoji (bytes 3..7): clamp back to byte 3.
        assert_eq!(raw_byte_to_char_index(text, 5), 2);
        assert_eq!(raw_byte_to_char_index(text, 7), 3);
        assert_eq!(raw_byte_to_char_index(text, 8), 4);
        assert_eq!(raw_byte_to_char_index(text, 999), 4);
        assert_eq!(raw_byte_to_char_index("", 10), 0);
    }

    #[test]
    fn snap_candidate_toggles_filter_page_margin_object_and_guide_targets() {
        let mut doc = crate::model::PublisherDocument::default();
        let mut settings = crate::theme::StudioSettings::default();
        let page = egui::vec2(1000.0_f32, 800.0_f32);
        let other = egui::Rect::from_min_max(egui::pos2(100.0, 200.0), egui::pos2(300.0, 400.0));

        let all = collect_x_snap_targets(&settings, &doc, page, std::slice::from_ref(&other));
        assert!(all.contains(&0.0) && all.contains(&1000.0));
        assert!(all.contains(&500.0));
        assert!(all.contains(&doc.margins.inside_left));
        let margins_center = doc.margins.inside_left
            + (1000.0_f32 - doc.margins.inside_left - doc.margins.outside_right) * 0.5;
        assert!(all.contains(&margins_center));
        assert!(all.contains(&100.0) && all.contains(&300.0) && all.contains(&200.0));

        settings.snap_to_page_edges = false;
        let no_page_edges =
            collect_x_snap_targets(&settings, &doc, page, std::slice::from_ref(&other));
        assert!(!no_page_edges.contains(&0.0) && !no_page_edges.contains(&1000.0));
        settings.snap_to_page_centers = false;
        let no_page_centers =
            collect_x_snap_targets(&settings, &doc, page, std::slice::from_ref(&other));
        assert!(!no_page_centers.contains(&500.0));
        settings.snap_to_margins = false;
        let no_margins =
            collect_x_snap_targets(&settings, &doc, page, std::slice::from_ref(&other));
        assert!(!no_margins.contains(&doc.margins.inside_left));
        settings.snap_to_object_edges = false;
        let no_object_edges =
            collect_x_snap_targets(&settings, &doc, page, std::slice::from_ref(&other));
        assert!(!no_object_edges.contains(&100.0) && !no_object_edges.contains(&300.0));
        assert!(no_object_edges.contains(&200.0));
        settings.snap_to_object_centers = false;
        let no_objects =
            collect_x_snap_targets(&settings, &doc, page, std::slice::from_ref(&other));
        assert!(!no_objects.contains(&200.0));

        // Ruler guides only snap while shown and enabled.
        doc.guides.show_user_guides = true;
        doc.user_guides.push(crate::model::UserGuideLine {
            orientation: crate::model::GuideOrientation::Vertical,
            position_pt: 123.0,
        });
        settings.snap_to_guides = true;
        assert!(collect_x_snap_targets(&settings, &doc, page, &[]).contains(&123.0));
        settings.snap_to_guides = false;
        assert!(!collect_x_snap_targets(&settings, &doc, page, &[]).contains(&123.0));
        settings.snap_to_guides = true;
        doc.guides.show_user_guides = false;
        assert!(!collect_x_snap_targets(&settings, &doc, page, &[]).contains(&123.0));

        // Grid candidates are appended independently of the painted grid's visibility.
        doc.unit_system = crate::units::UnitSystem::Points;
        settings = crate::theme::StudioSettings::default();
        settings.snap_to_grid = true;
        let mut grid_targets = Vec::new();
        push_grid_snap_targets(&settings, doc.unit_system, 10.0, 200.0, &mut grid_targets);
        assert!(grid_targets.contains(&18.0) && grid_targets.contains(&198.0));
    }

    #[test]
    fn snap_threshold_and_guide_snapping_honor_settings() {
        assert_eq!(snap_threshold_doc(8.5, 1.0), 8.5);
        assert_eq!(snap_threshold_doc(8.5, 2.0), 4.25);
        assert_eq!(snap_threshold_doc(f32::NAN, 1.0), 8.5);
        assert_eq!(snap_threshold_doc(1000.0, 1.0), 24.0);

        let mut doc = crate::model::PublisherDocument::default();
        let settings = crate::theme::StudioSettings::default();
        let page = egui::vec2(1000.0_f32, 800.0_f32);
        assert_eq!(
            snap_guide_position(5.0, true, 1.0, &settings, &doc, page),
            0.0
        );
        let mut disabled = settings.clone();
        disabled.snap_to_page_edges = false;
        disabled.snap_to_margins = false;
        disabled.snap_to_page_centers = false;
        disabled.snap_to_column_guides = false;
        disabled.snap_to_guides = false;
        disabled.snap_to_grid = false;
        assert_eq!(
            snap_guide_position(5.0, true, 1.0, &disabled, &doc, page),
            5.0
        );
        disabled.magnetic_snapping = false;
        assert_eq!(
            snap_guide_position(5.0, true, 1.0, &disabled, &doc, page),
            5.0
        );
        // A guide can still snap to the alignment grid when that candidate is the only one on.
        doc.unit_system = crate::units::UnitSystem::Points;
        let mut grid_only = disabled;
        grid_only.magnetic_snapping = true;
        grid_only.snap_to_grid = true;
        assert_eq!(
            snap_guide_position(19.0, true, 1.0, &grid_only, &doc, page),
            18.0
        );
    }

    #[test]
    fn overlap_cycle_starts_at_topmost_and_wraps() {
        assert_eq!(next_overlap_index(0, None), None);
        assert_eq!(next_overlap_index(3, None), Some(0));
        assert_eq!(next_overlap_index(3, Some(0)), Some(1));
        assert_eq!(next_overlap_index(3, Some(2)), Some(0));
        assert_eq!(next_overlap_index(1, Some(0)), Some(0));
    }

    /// Editor styling context for tests: base font size in px = base size, zoom 1, auto-fit scale 1
    /// and a fixed 20px editor row height.
    fn inline_editor_test_context(
        base: TextStyle,
        runs: Vec<TextStyleRun>,
        character_styles: Vec<DocumentCharacterStyle>,
        families: &[&str],
    ) -> InlineEditorStyleContext {
        let valid_font_families: std::collections::HashSet<String> = families
            .iter()
            .map(|family| (*family).to_string())
            .collect();
        let base_style = crate::model::resolve_character_style(
            &base,
            &crate::model::CharacterStyleOverrides::default(),
        );
        let base_font_id = egui::FontId::new(
            base.font_size,
            resolve_safe_font_family(
                &valid_font_families,
                &base_style.font_family,
                base_style.bold,
                base_style.italic,
            ),
        );
        let base_color = egui::Color32::from_rgba_unmultiplied(
            base.color[0],
            base.color[1],
            base.color[2],
            base.color[3],
        );
        InlineEditorStyleContext {
            base_style,
            base_font_id,
            base_color,
            runs,
            character_styles,
            valid_font_families,
            font_scale: 1.0,
            zoom: 1.0,
            line_height_px: Some(20.0),
        }
    }

    fn inline_editor_test_job<'a>(
        context: &'a InlineEditorStyleContext,
        text: &'a str,
        use_run_style: bool,
    ) -> egui::text::LayoutJob {
        build_inline_editor_job(&InlineEditorJobSpec {
            context,
            text,
            wrap_max_width: 120.0,
            halign: egui::Align::LEFT,
            justify: false,
            color_override: None,
            decorations: true,
            use_run_style,
        })
    }

    fn editor_character_style(
        id: u64,
        overrides: CharacterStyleOverrides,
    ) -> DocumentCharacterStyle {
        DocumentCharacterStyle {
            id,
            name: format!("Style {id}"),
            overrides,
        }
    }

    fn job_sections(job: &egui::text::LayoutJob) -> Vec<(usize, usize, egui::TextFormat)> {
        job.sections
            .iter()
            .map(|section| {
                (
                    section.byte_range.start,
                    section.byte_range.end,
                    section.format.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn inline_editor_job_without_runs_is_a_single_base_section() {
        let base = TextStyle {
            font_family: "Segoe UI".to_string(),
            font_size: 14.0,
            color: [30, 35, 45, 255],
            bold: true,
            italic: true,
            underline: true,
            strikethrough: true,
            ..TextStyle::default()
        };
        let context = inline_editor_test_context(base, Vec::new(), Vec::new(), &["Segoe UI"]);
        let text = "Plain text with no runs";
        let job = inline_editor_test_job(&context, text, true);
        assert_eq!(job.text, text);
        assert_eq!(job.wrap.max_width, 120.0);
        let sections = job_sections(&job);
        assert_eq!(sections.len(), 1);
        assert_eq!((sections[0].0, sections[0].1), (0, text.len()));
        let format = &sections[0].2;
        assert_eq!(format.font_id, context.base_font_id);
        assert_eq!(format.color, context.base_color);
        assert!(format.italics);
        assert_eq!(
            format.underline,
            egui::Stroke::new(1.2_f32, context.base_color)
        );
        assert_eq!(
            format.strikethrough,
            egui::Stroke::new(1.2_f32, context.base_color)
        );
        assert_eq!(format.line_height, Some(20.0));
    }

    #[test]
    fn inline_editor_job_maps_run_font_color_and_decorations() {
        let base = TextStyle {
            font_family: "Segoe UI".to_string(),
            font_size: 14.0,
            color: [30, 35, 45, 255],
            ..TextStyle::default()
        };
        let styles = vec![editor_character_style(
            7,
            CharacterStyleOverrides {
                font_family: Some("Georgia".to_string()),
                font_size: Some(20.0),
                color: Some([200, 40, 40, 255]),
                bold: Some(true),
                italic: Some(true),
                underline: Some(true),
                strikethrough: Some(true),
            },
        )];
        let text = "bold run then plain";
        let runs = vec![TextStyleRun {
            start: 0,
            end: 8,
            style_id: 7,
        }];
        let mut context = inline_editor_test_context(
            base,
            runs,
            styles,
            &["Georgia-BoldItalic", "Segoe UI", "Segoe UI-BoldItalic"],
        );
        // Simulate auto-fit shrinking the base 14pt to 7pt and a 2x zoom: the 20pt run becomes
        // 20 * 0.5 * 2 = 20px and the fitted base font stays 14px.
        context.font_scale = 0.5;
        context.zoom = 2.0;
        context.base_font_id = egui::FontId::new(14.0, context.base_font_id.family.clone());
        context.line_height_px = Some(24.0);
        let job = inline_editor_test_job(&context, text, true);
        assert_eq!(job.text, text);
        let sections = job_sections(&job);
        assert_eq!(sections.len(), 2);
        assert_eq!((sections[0].0, sections[0].1), (0, 8));
        assert_eq!((sections[1].0, sections[1].1), (8, text.len()));
        let run = &sections[0].2;
        assert_eq!(
            run.font_id.family,
            egui::FontFamily::Name("Georgia-BoldItalic".into())
        );
        assert_eq!(run.font_id.size, 20.0);
        assert_eq!(
            run.color,
            egui::Color32::from_rgba_unmultiplied(200, 40, 40, 255)
        );
        assert!(run.italics);
        assert_eq!(run.underline, egui::Stroke::new(2.4_f32, run.color));
        assert_eq!(run.strikethrough, egui::Stroke::new(2.4_f32, run.color));
        assert_eq!(run.line_height, Some(24.0));
        // The base section keeps the precomputed fitted font and base colour; its fixed line height
        // matches the run's so mixed sizes cannot make the editor's rows uneven.
        let base_format = &sections[1].2;
        assert_eq!(base_format.font_id, context.base_font_id);
        assert_eq!(base_format.color, context.base_color);
        assert_eq!(base_format.line_height, Some(24.0));
        assert_eq!(base_format.underline, egui::Stroke::NONE);
    }

    #[test]
    fn inline_editor_measure_job_sees_run_metrics_but_not_decorations() {
        let base = TextStyle {
            font_family: "Segoe UI".to_string(),
            font_size: 14.0,
            italic: true,
            underline: true,
            strikethrough: true,
            ..TextStyle::default()
        };
        let styles = vec![editor_character_style(
            1,
            CharacterStyleOverrides {
                font_size: Some(24.0),
                bold: Some(true),
                italic: Some(true),
                underline: Some(true),
                strikethrough: Some(true),
                ..CharacterStyleOverrides::default()
            },
        )];
        let context = inline_editor_test_context(
            base,
            vec![TextStyleRun {
                start: 0,
                end: 7,
                style_id: 1,
            }],
            styles,
            &["Segoe UI", "Segoe UI-Bold", "Segoe UI-BoldItalic"],
        );
        let job = build_inline_editor_job(&InlineEditorJobSpec {
            context: &context,
            text: "measure me",
            wrap_max_width: 80.0,
            halign: egui::Align::LEFT,
            justify: false,
            color_override: Some(egui::Color32::PLACEHOLDER),
            decorations: false,
            use_run_style: true,
        });
        let sections = job_sections(&job);
        assert_eq!(sections.len(), 2);
        // The measure job keeps the run's font family/size so wrapping and vertical placement see
        // the styled runs, but its placeholder colour suppresses decorations (the shadow/outline
        // TextShapes recolour it).
        assert_eq!(sections[0].2.font_id.size, 24.0);
        assert_eq!(
            sections[0].2.font_id.family,
            egui::FontFamily::Name("Segoe UI-BoldItalic".into())
        );
        assert_eq!(sections[0].2.color, egui::Color32::PLACEHOLDER);
        assert!(!sections[0].2.italics);
        assert_eq!(sections[0].2.underline, egui::Stroke::NONE);
        assert_eq!(sections[0].2.strikethrough, egui::Stroke::NONE);
        // The base section keeps the precomputed base font and also omits synthetic italic slant.
        assert_eq!(sections[1].2.font_id, context.base_font_id);
        assert!(!sections[1].2.italics);
    }

    #[test]
    fn inline_editor_job_booleans_follow_run_overrides_over_base_decorations() {
        let base = TextStyle {
            font_size: 12.0,
            underline: true,
            strikethrough: true,
            ..TextStyle::default()
        };
        let styles = vec![editor_character_style(
            1,
            CharacterStyleOverrides {
                bold: Some(false),
                italic: Some(false),
                underline: Some(false),
                strikethrough: Some(false),
                ..CharacterStyleOverrides::default()
            },
        )];
        let context = inline_editor_test_context(
            base,
            vec![TextStyleRun {
                start: 0,
                end: 3,
                style_id: 1,
            }],
            styles,
            &[],
        );
        let job = inline_editor_test_job(&context, "abcdef", true);
        let sections = job_sections(&job);
        assert_eq!(sections.len(), 2);
        assert_eq!((sections[0].0, sections[0].1), (0, 3));
        assert_eq!((sections[1].0, sections[1].1), (3, 6));
        // Run overrides turn off the base decorations.
        assert_eq!(sections[0].2.underline, egui::Stroke::NONE);
        assert_eq!(sections[0].2.strikethrough, egui::Stroke::NONE);
        // The uncovered base section keeps them.
        assert_ne!(sections[1].2.underline, egui::Stroke::NONE);
        assert_ne!(sections[1].2.strikethrough, egui::Stroke::NONE);
    }

    #[test]
    fn inline_editor_job_handles_adjacent_and_overlapping_runs() {
        let base = TextStyle {
            font_size: 12.0,
            ..TextStyle::default()
        };
        let styles = vec![
            editor_character_style(
                1,
                CharacterStyleOverrides {
                    color: Some([255, 0, 0, 255]),
                    ..CharacterStyleOverrides::default()
                },
            ),
            editor_character_style(
                2,
                CharacterStyleOverrides {
                    color: Some([0, 0, 255, 255]),
                    ..CharacterStyleOverrides::default()
                },
            ),
        ];
        let text = "abcdef";
        // Adjacent runs with different styles stay separate sections; the text is untouched.
        let adjacent = vec![
            TextStyleRun {
                start: 0,
                end: 2,
                style_id: 1,
            },
            TextStyleRun {
                start: 2,
                end: 4,
                style_id: 2,
            },
        ];
        let context = inline_editor_test_context(base.clone(), adjacent, styles.clone(), &[]);
        let job = inline_editor_test_job(&context, text, true);
        let sections = job_sections(&job);
        assert_eq!(job.text, text);
        assert_eq!(
            sections
                .iter()
                .map(|(start, end, _)| (*start, *end))
                .collect::<Vec<_>>(),
            vec![(0, 2), (2, 4), (4, 6)]
        );
        assert_eq!(
            sections[1].2.color,
            egui::Color32::from_rgba_unmultiplied(0, 0, 255, 255)
        );
        assert_eq!(sections[2].2.font_id, context.base_font_id);
        // Touching runs with the same style id merge into one section.
        let merged = vec![
            TextStyleRun {
                start: 0,
                end: 2,
                style_id: 1,
            },
            TextStyleRun {
                start: 2,
                end: 4,
                style_id: 1,
            },
        ];
        let context = inline_editor_test_context(base.clone(), merged, styles.clone(), &[]);
        let job = inline_editor_test_job(&context, text, true);
        assert_eq!(
            job_sections(&job)
                .iter()
                .map(|(start, end, _)| (*start, *end))
                .collect::<Vec<_>>(),
            vec![(0, 4), (4, 6)]
        );
        // Overlapping runs resolve last-wins: id 2 overwrites 2..6, leaving 0..2 to id 1.
        let overlapping = vec![
            TextStyleRun {
                start: 0,
                end: 4,
                style_id: 1,
            },
            TextStyleRun {
                start: 2,
                end: 6,
                style_id: 2,
            },
        ];
        let context = inline_editor_test_context(base, overlapping, styles, &[]);
        let job = inline_editor_test_job(&context, text, true);
        let sections = job_sections(&job);
        assert_eq!(job.text, text);
        assert_eq!(
            sections
                .iter()
                .map(|(start, end, _)| (*start, *end))
                .collect::<Vec<_>>(),
            vec![(0, 2), (2, 6)]
        );
        assert_eq!(
            sections[0].2.color,
            egui::Color32::from_rgba_unmultiplied(255, 0, 0, 255)
        );
        assert_eq!(
            sections[1].2.color,
            egui::Color32::from_rgba_unmultiplied(0, 0, 255, 255)
        );
        // Sections tile the raw string, so egui's byte/char indices are unchanged.
        assert!(sections.windows(2).all(|pair| pair[0].1 == pair[1].0));
    }

    #[test]
    fn inline_editor_job_clips_out_of_range_and_non_boundary_run_offsets() {
        let base = TextStyle {
            font_size: 12.0,
            ..TextStyle::default()
        };
        let styles = vec![
            editor_character_style(
                1,
                CharacterStyleOverrides {
                    color: Some([255, 0, 0, 255]),
                    ..CharacterStyleOverrides::default()
                },
            ),
            editor_character_style(
                2,
                CharacterStyleOverrides {
                    color: Some([0, 0, 255, 255]),
                    ..CharacterStyleOverrides::default()
                },
            ),
        ];
        // "aé😀z": a=0..1, é=1..3, 😀=3..7, z=7..8.
        let text = "aé😀z";
        let runs = vec![
            // Start inside "é" (byte 2) snaps back to 1; end past the text clips to 8.
            TextStyleRun {
                start: 2,
                end: 99,
                style_id: 2,
            },
            // Entirely out of range: dropped.
            TextStyleRun {
                start: 50,
                end: 60,
                style_id: 1,
            },
            // Reversed (empty after snapping) run: ignored by the model resolver.
            TextStyleRun {
                start: 7,
                end: 3,
                style_id: 1,
            },
        ];
        let context = inline_editor_test_context(base.clone(), runs, styles.clone(), &[]);
        let job = inline_editor_test_job(&context, text, true);
        assert_eq!(job.text, text);
        let sections = job_sections(&job);
        assert_eq!(sections.len(), 2);
        assert_eq!((sections[0].0, sections[0].1), (0, 1));
        assert_eq!((sections[1].0, sections[1].1), (1, text.len()));
        assert!(sections
            .iter()
            .all(|(start, end, _)| text.is_char_boundary(*start) && text.is_char_boundary(*end)));
        assert_eq!(
            sections[1].2.color,
            egui::Color32::from_rgba_unmultiplied(0, 0, 255, 255)
        );
        // A run entirely inside the emoji's bytes collapses to an empty range instead of splitting
        // the character: the job falls back to one base section over the untouched string.
        let inside_emoji = vec![TextStyleRun {
            start: 4,
            end: 6,
            style_id: 1,
        }];
        let context = inline_editor_test_context(base.clone(), inside_emoji, styles, &[]);
        let job = inline_editor_test_job(&context, text, true);
        assert_eq!(job.text, text);
        let sections = job_sections(&job);
        assert!(sections
            .iter()
            .all(|(start, end, _)| text.is_char_boundary(*start) && text.is_char_boundary(*end)));
        assert_eq!(sections.first().map(|(start, _, _)| *start), Some(0));
        assert_eq!(sections.last().map(|(_, end, _)| *end), Some(text.len()));
        // Empty text still gets an empty base section so the fixed line height keeps the caret row.
        let context = inline_editor_test_context(base, Vec::new(), Vec::new(), &[]);
        let job = inline_editor_test_job(&context, "", false);
        let sections = job_sections(&job);
        assert_eq!(sections.len(), 1);
        assert_eq!((sections[0].0, sections[0].1), (0, 0));
        assert_eq!(sections[0].2.line_height, Some(20.0));
        // Even with a (now out-of-range) run and run styling enabled, empty text keeps one empty
        // base section rather than producing a zero-section job with no caret row height.
        let styles = vec![editor_character_style(
            3,
            CharacterStyleOverrides {
                color: Some([1, 2, 3, 255]),
                ..CharacterStyleOverrides::default()
            },
        )];
        let context = inline_editor_test_context(
            TextStyle::default(),
            vec![TextStyleRun {
                start: 0,
                end: 4,
                style_id: 3,
            }],
            styles,
            &[],
        );
        let job = inline_editor_test_job(&context, "", true);
        let sections = job_sections(&job);
        assert_eq!(sections.len(), 1);
        assert_eq!((sections[0].0, sections[0].1), (0, 0));
        assert_eq!(sections[0].2.font_id, context.base_font_id);
    }

    #[test]
    fn inline_editor_token_preview_and_stale_strings_fall_back_to_base_style() {
        let runs = vec![TextStyleRun {
            start: 0,
            end: 1,
            style_id: 1,
        }];
        // The editor lays out the raw story string the runs index.
        assert!(inline_editor_use_run_styling("Hello", "Hello", &runs));
        // A token-expanded preview has different offsets (and often length): never map runs onto it.
        assert!(!inline_editor_use_run_styling("Page 3", "{#page}", &runs));
        // A string that no longer matches the pre-edit snapshot (egui re-lays out after mutating
        // the TextEdit's string) also falls back instead of shifting styles.
        assert!(!inline_editor_use_run_styling("Hello!", "Hello", &runs));
        // No runs: nothing to apply.
        assert!(!inline_editor_use_run_styling("Hello", "Hello", &[]));

        let base = TextStyle {
            font_size: 12.0,
            color: [1, 2, 3, 255],
            ..TextStyle::default()
        };
        let styles = vec![editor_character_style(
            1,
            CharacterStyleOverrides {
                color: Some([200, 0, 0, 255]),
                ..CharacterStyleOverrides::default()
            },
        )];
        let context = inline_editor_test_context(base, runs, styles, &[]);
        // With use_run_style false the run is ignored and the job is one base section.
        let job = inline_editor_test_job(&context, "Hello", false);
        let sections = job_sections(&job);
        assert_eq!(job.text, "Hello");
        assert_eq!(sections.len(), 1);
        assert_eq!((sections[0].0, sections[0].1), (0, 5));
        assert_eq!(sections[0].2.color, context.base_color);
        assert_eq!(sections[0].2.font_id, context.base_font_id);
    }

    #[test]
    fn inline_editor_font_scale_tracks_auto_shrink_and_guards_degenerate_sizes() {
        let base = TextStyle {
            font_size: 14.0,
            ..TextStyle::default()
        };
        assert_eq!(inline_editor_font_scale(14.0, &base), 1.0);
        assert_eq!(inline_editor_font_scale(7.0, &base), 0.5);
        assert_eq!(inline_editor_font_scale(f32::NAN, &base), 1.0);
        assert_eq!(inline_editor_font_scale(0.0, &base), 1.0);
        assert_eq!(inline_editor_font_scale(f32::INFINITY, &base), 1.0);
        let zero = TextStyle {
            font_size: 0.0,
            ..TextStyle::default()
        };
        assert_eq!(inline_editor_font_scale(12.0, &zero), 1.0);
    }

    // -----------------------------------------------------------------------
    // Phase 5 WYSIWYG editor geometry (rich-layout-driven custom galley)
    // -----------------------------------------------------------------------

    fn wysiwyg_test_frame(
        id: ElementId,
        text: &str,
        width: f32,
        height: f32,
        style: TextStyle,
        padding: [f32; 4],
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: "Text".to_string(),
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
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style,
                columns: 1,
                column_gutter_pt: 0.0,
                padding_pt: padding,
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn wysiwyg_test_multicolumn_frame(
        id: ElementId,
        text: &str,
        columns: usize,
        width: f32,
        height: f32,
        style: TextStyle,
        padding: [f32; 4],
        gutter: f32,
    ) -> LayoutElement {
        let mut frame = wysiwyg_test_frame(id, text, width, height, style, padding);
        if let ElementPayload::TextFrame {
            columns: frame_columns,
            column_gutter_pt,
            ..
        } = &mut frame.payload
        {
            *frame_columns = columns;
            *column_gutter_pt = gutter;
        }
        frame
    }

    fn wysiwyg_test_doc(
        frames: Vec<LayoutElement>,
        character_styles: Vec<DocumentCharacterStyle>,
    ) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
        doc.character_styles = character_styles;
        for frame in frames {
            doc.pages[0].elements.insert(frame.id, frame);
        }
        doc
    }

    fn wysiwyg_test_rich_layout(
        ctx: &egui::Context,
        doc: &PublisherDocument,
        frame_id: ElementId,
        zoom: f32,
    ) -> (StoryFrameLayout, FlowFrameSpec) {
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx,
            valid_font_families: &families,
            zoom,
        };
        let scope = crate::text_story::StoryScope::new(doc);
        let spec = scope.flow_spec_for_frame(frame_id).expect("flow spec");
        let layout = scope
            .layout_frame(0, frame_id, &measurer)
            .expect("rich layout");
        (layout, spec)
    }

    /// Plan rows and the raw char index where each row starts (including its implicit newline).
    fn wysiwyg_test_plans(text: &str, lines: &[RichLine]) -> (Vec<WysiwygRowPlan>, Vec<usize>) {
        let plans = plan_wysiwyg_rows(text, lines).expect("row plan covers the raw text");
        let mut starts = Vec::with_capacity(plans.len());
        let mut offset = 0usize;
        for plan in &plans {
            starts.push(offset);
            offset += plan.glyphs.len() + usize::from(plan.ends_with_newline);
        }
        assert_eq!(offset, text.chars().count());
        (plans, starts)
    }

    fn plans_rebuild_text(plans: &[WysiwygRowPlan]) -> String {
        let mut rebuilt = String::new();
        for plan in plans {
            for glyph in &plan.glyphs {
                rebuilt.push(match glyph {
                    WysiwygGlyphPlan::Span { ch, .. } | WysiwygGlyphPlan::Hidden { ch } => *ch,
                });
            }
            if plan.ends_with_newline {
                rebuilt.push('\n');
            }
        }
        rebuilt
    }

    /// AccessKit's consumer asserts that the focused node id is present in the same tree update.
    /// Focus is only safe to request in a frame where the target widget is actually rendered.
    fn assert_accesskit_focus_is_valid(output: &egui::FullOutput) {
        if let Some(update) = &output.platform_output.accesskit_update {
            assert!(
                update
                    .nodes
                    .iter()
                    .any(|(node_id, _)| *node_id == update.focus),
                "AccessKit focus {:?} is missing from the emitted node set",
                update.focus
            );
        }
    }

    fn wysiwyg_test_galley(
        ctx: &egui::Context,
        text: &str,
        lines: &[RichLine],
        spec: &FlowFrameSpec,
        zoom: f32,
    ) -> std::sync::Arc<egui::Galley> {
        let families = std::collections::HashSet::new();
        let job = wysiwyg_galley_job(text, &egui::FontId::proportional(12.0));
        ctx.fonts(|fonts| {
            build_wysiwyg_galley(
                fonts,
                WysiwygGalleyInput {
                    text,
                    lines,
                    zoom,
                    pad_left_pt: spec.padding()[3],
                    pad_top_pt: spec.padding()[0],
                    valid_font_families: &families,
                    job,
                },
            )
        })
        .expect("wysiwyg galley")
    }

    fn wysiwyg_test_context(
        spec: FlowFrameSpec,
        auto_size: crate::model::TextAutoSize,
        base_style: TextStyle,
        run_indexed_text: &str,
    ) -> WysiwygEditorContext {
        WysiwygEditorContext {
            spec,
            chain_specs: Vec::new(),
            anchor_index: 0,
            auto_size,
            base_style: base_style.clone(),
            runs: Vec::new(),
            character_styles: Vec::new(),
            valid_font_families: std::collections::HashSet::new(),
            zoom: 1.0,
            run_indexed_text: run_indexed_text.to_string(),
            legacy_context: inline_editor_test_context(base_style, Vec::new(), Vec::new(), &[]),
        }
    }

    fn link_wysiwyg_test_frames(prev: &mut LayoutElement, next: &mut LayoutElement) {
        let (prev_id, next_id) = (prev.id, next.id);
        if let ElementPayload::TextFrame { flow_next, .. } = &mut prev.payload {
            *flow_next = Some(next_id);
        }
        if let ElementPayload::TextFrame { flow_prev, .. } = &mut next.payload {
            *flow_prev = Some(prev_id);
        }
    }

    fn wysiwyg_test_two_frame_thread(head_text: &str) -> (PublisherDocument, TextStyle) {
        let style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut head = wysiwyg_test_frame(1, head_text, 180.0, 40.0, style.clone(), [4.0; 4]);
        let mut continuation = wysiwyg_test_frame(2, "", 180.0, 80.0, style.clone(), [4.0; 4]);
        head.x = 50.0;
        head.y = 50.0;
        continuation.x = 260.0;
        continuation.y = 50.0;
        link_wysiwyg_test_frames(&mut head, &mut continuation);
        (wysiwyg_test_doc(vec![head, continuation], vec![]), style)
    }

    fn wysiwyg_test_multicolumn_thread(
        head_text: &str,
        head_columns: usize,
        head_height: f32,
        continuation_columns: usize,
        continuation_height: f32,
    ) -> (PublisherDocument, TextStyle) {
        let style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut head = wysiwyg_test_multicolumn_frame(
            1,
            head_text,
            head_columns,
            180.0,
            head_height,
            style.clone(),
            [4.0; 4],
            8.0,
        );
        let mut continuation = wysiwyg_test_multicolumn_frame(
            2,
            "",
            continuation_columns,
            260.0,
            continuation_height,
            style.clone(),
            [4.0; 4],
            8.0,
        );
        head.x = 40.0;
        head.y = 50.0;
        continuation.x = 240.0;
        continuation.y = 50.0;
        link_wysiwyg_test_frames(&mut head, &mut continuation);
        (wysiwyg_test_doc(vec![head, continuation], vec![]), style)
    }

    const WYSIWYG_THREAD_TEXT: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa \
        lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega";

    const WYSIWYG_MULTICOLUMN_THREAD_TEXT: &str =
        "alpha\nbeta\ngamma\ndelta\nepsilon\nzeta\neta\ntheta\niota\nkappa\nlambda\nmu";

    const WYSIWYG_MIXED_COLUMN_THREAD_TEXT: &str =
        "alpha\nbeta\ngamma\ndelta\nepsilon\nzeta\neta\ntheta\niota";

    fn wysiwyg_test_thread_context(
        specs: Vec<FlowFrameSpec>,
        anchor_index: usize,
        base_style: TextStyle,
        run_indexed_text: &str,
    ) -> WysiwygEditorContext {
        let mut context = wysiwyg_test_context(
            specs[anchor_index].clone(),
            crate::model::TextAutoSize::Fixed,
            base_style,
            run_indexed_text,
        );
        context.chain_specs = specs;
        context.anchor_index = anchor_index;
        context
    }

    fn wysiwyg_test_thread_eligible_after(mutate: &dyn Fn(&mut PublisherDocument)) -> bool {
        let (mut doc, _) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        mutate(&mut doc);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        head == 1 && chain.len() >= 2 && wysiwyg_thread_static_eligible(&scope, head, &chain)
    }

    fn wysiwyg_test_live_thread_geometry(
        ctx: &egui::Context,
        text: &str,
        context: &WysiwygEditorContext,
    ) -> WysiwygLiveGeometry {
        let mut geometry = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                geometry = build_wysiwyg_editor_geometry(ui, text, context);
            });
        });
        geometry.expect("threaded live geometry")
    }

    fn wysiwyg_test_autosize(ctx: &egui::Context, doc: &mut PublisherDocument) -> usize {
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        crate::text_story::autosize_text_frames_on_page(doc, 0, false, &measurer)
    }

    fn wysiwyg_test_set_frame_text(doc: &mut PublisherDocument, id: ElementId, text: &str) {
        if let ElementPayload::TextFrame { text: slot, .. } = &mut doc.pages[0]
            .elements
            .get_mut(&id)
            .expect("test frame")
            .payload
        {
            *slot = text.to_string();
        }
    }

    #[test]
    fn wysiwyg_editor_eligibility_is_narrow_and_automatic() {
        assert!(wysiwyg_text_eligible(
            "Plain text\nwith newlines and a soft\u{AD}hyphen and spaces."
        ));
        assert!(!wysiwyg_text_eligible("Page {#page} of {#total}"));
        assert!(wysiwyg_text_eligible("Tab\there"));
        assert!(!wysiwyg_text_eligible("Type your text content here..."));

        let base_style = TextStyle {
            font_size: 12.0,
            ..TextStyle::default()
        };
        let frame =
            || wysiwyg_test_frame(1, "Hello world", 200.0, 80.0, base_style.clone(), [4.0; 4]);
        assert!(wysiwyg_editor_static_eligible(&frame(), 1, true));
        assert!(
            !wysiwyg_editor_static_eligible(&frame(), 1, false),
            "plain frames must keep the legacy editor"
        );
        assert!(
            !wysiwyg_editor_static_eligible(&frame(), 2, true),
            "the standalone eligibility helper must stay scoped to one frame; threads use the chain check"
        );

        // Rich-only features the row mapping covers remain eligible.
        let mut supported = frame();
        if let ElementPayload::TextFrame {
            style,
            runs,
            hyphenate,
            first_line_indent_pt,
            ..
        } = &mut supported.payload
        {
            style.align = HorizontalAlign::Center;
            style.space_before_pt = 4.0;
            style.space_after_pt = 6.0;
            style.underline = true;
            style.strikethrough = true;
            style.shadow.enabled = true;
            style.outline_width = 1.0;
            *hyphenate = true;
            *first_line_indent_pt = 12.0;
            runs.push(TextStyleRun {
                start: 0,
                end: 5,
                style_id: 3,
            });
        }
        assert!(wysiwyg_editor_static_eligible(&supported, 1, true));
        if let ElementPayload::TextFrame { style, .. } = &mut supported.payload {
            style.align = HorizontalAlign::Right;
        }
        assert!(wysiwyg_editor_static_eligible(&supported, 1, true));
        // Increment 2: justified alignment, auto-shrink and center/bottom vertical alignment are
        // supported by the rich-line geometry.
        if let ElementPayload::TextFrame {
            style,
            vertical_align,
            ..
        } = &mut supported.payload
        {
            style.align = HorizontalAlign::Justified;
            style.auto_shrink_to_fit = true;
            *vertical_align = VerticalAlign::Center;
        }
        assert!(wysiwyg_editor_static_eligible(&supported, 1, true));
        if let ElementPayload::TextFrame { vertical_align, .. } = &mut supported.payload {
            *vertical_align = VerticalAlign::Bottom;
        }
        assert!(wysiwyg_editor_static_eligible(&supported, 1, true));
        // Increment 3: auto-size (FitHeight/FitBoth) and artistic/no-wrap frames are statically
        // eligible; the per-string geometry check decides whether the fitted lines are safe.
        if let ElementPayload::TextFrame {
            auto_size,
            artistic,
            ..
        } = &mut supported.payload
        {
            *auto_size = crate::model::TextAutoSize::FitHeight;
            *artistic = true;
        }
        assert!(wysiwyg_editor_static_eligible(&supported, 1, true));
        if let ElementPayload::TextFrame { auto_size, .. } = &mut supported.payload {
            *auto_size = crate::model::TextAutoSize::FitBoth;
        }
        assert!(wysiwyg_editor_static_eligible(&supported, 1, true));
        if let ElementPayload::TextFrame {
            auto_size,
            artistic,
            ..
        } = &mut supported.payload
        {
            *auto_size = crate::model::TextAutoSize::Fixed;
            *artistic = true;
        }
        assert!(wysiwyg_editor_static_eligible(&supported, 1, true));

        // Multi-column standalone frames are supported for 1..=6 columns.
        for columns in 2..=crate::rich_text::MAX_RICH_COLUMNS {
            let mut multi = frame();
            if let ElementPayload::TextFrame { columns: count, .. } = &mut multi.payload {
                *count = columns;
            }
            assert!(
                wysiwyg_editor_static_eligible(&multi, 1, true),
                "{columns} columns must use the WYSIWYG editor"
            );
        }

        // Each unsupported frame feature falls back to the existing editor.
        let assert_rejected = |label: &str, mutate: &dyn Fn(&mut LayoutElement)| {
            let mut elem = frame();
            mutate(&mut elem);
            assert!(
                !wysiwyg_editor_static_eligible(&elem, 1, true),
                "{label} must fall back to the legacy editor"
            );
        };
        assert_rejected("zero columns", &|elem| {
            if let ElementPayload::TextFrame { columns, .. } = &mut elem.payload {
                *columns = 0;
            }
        });
        assert_rejected("too many columns", &|elem| {
            if let ElementPayload::TextFrame { columns, .. } = &mut elem.payload {
                *columns = crate::rich_text::MAX_RICH_COLUMNS + 1;
            }
        });
        assert_rejected("token text", &|elem| {
            if let ElementPayload::TextFrame { text, .. } = &mut elem.payload {
                *text = "Page {#page}".to_string();
            }
        });
        let mut tab_frame = frame();
        if let ElementPayload::TextFrame { text, .. } = &mut tab_frame.payload {
            *text = "a\tb".to_string();
        }
        assert!(
            wysiwyg_editor_static_eligible(&tab_frame, 1, true),
            "tabs must use the WYSIWYG editor"
        );
        assert_rejected("placeholder hint", &|elem| {
            if let ElementPayload::TextFrame { text, .. } = &mut elem.payload {
                *text = "Add a heading".to_string();
            }
        });
        assert_rejected("rotated frame", &|elem| elem.rotation_deg = 15.0);
        assert_rejected("incoming flow link", &|elem| {
            if let ElementPayload::TextFrame { flow_prev, .. } = &mut elem.payload {
                *flow_prev = Some(2);
            }
        });
        assert_rejected("outgoing flow link", &|elem| {
            if let ElementPayload::TextFrame { flow_next, .. } = &mut elem.payload {
                *flow_next = Some(2);
            }
        });
    }

    #[test]
    fn wysiwyg_tab_rows_map_leading_middle_and_adjacent_tabs_exactly() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let text = "a\tb\tc\n\tlead\tmid\t\ttail";
            let frame = wysiwyg_test_frame(1, text, 240.0, 120.0, base_style.clone(), [2.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(
                layout.lines.len() >= 2,
                "tabs must not collapse the line structure"
            );
            assert!(!layout.overflow);
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let (plans, _) = wysiwyg_test_plans(text, &layout.lines);
            assert_eq!(plans_rebuild_text(&plans), text);
            let raw_tabs = text.chars().filter(|&ch| ch == '\t').count();
            assert_eq!(raw_tabs, 6);
            let plan_tabs = plans
                .iter()
                .flat_map(|plan| plan.glyphs.iter())
                .filter(|glyph| {
                    matches!(
                        glyph,
                        WysiwygGlyphPlan::Span { ch: '\t', .. }
                            | WysiwygGlyphPlan::Hidden { ch: '\t' }
                    )
                })
                .count();
            assert_eq!(plan_tabs, raw_tabs);
            assert!(
                plans.iter().any(|plan| matches!(
                    plan.glyphs.first(),
                    Some(WysiwygGlyphPlan::Span { ch: '\t', .. })
                )),
                "a paragraph-leading tab must remain a visible glyph"
            );
            assert!(
                layout
                    .lines
                    .iter()
                    .any(|line| line.spans.iter().any(|span| span.text == "\t\t")),
                "adjacent tabs must stay a single whitespace span rather than becoming spaces"
            );
            let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
            assert_eq!(galley.job.text, text);
            assert_eq!(galley.rows.len(), layout.lines.len());
            let families: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut visible_tabs = 0usize;
            let mut hidden_tabs = 0usize;
            for ((row, line), plan) in galley.rows.iter().zip(&layout.lines).zip(&plans) {
                for (glyph, source) in row.glyphs.iter().zip(&plan.glyphs) {
                    match source {
                        WysiwygGlyphPlan::Span {
                            span_index,
                            char_index,
                            ch: '\t',
                        } => {
                            visible_tabs += 1;
                            let span = &line.spans[*span_index];
                            let (job, _) = rich_span_layout_job(span, 1.0, &families);
                            let reference = ctx.fonts(|fonts| fonts.layout_job(job));
                            let reference_glyph = &reference.rows[0].glyphs[*char_index];
                            assert_eq!(glyph.chr, '\t');
                            assert!(approx(
                                glyph.pos.x,
                                (span.x - spec.padding()[3]) + reference_glyph.pos.x,
                                0.02
                            ));
                            assert!(approx(glyph.size.x, reference_glyph.size.x, 0.02));
                            assert!(glyph.size.x > 0.0);
                        }
                        WysiwygGlyphPlan::Hidden { ch: '\t' } => {
                            hidden_tabs += 1;
                            assert_eq!(glyph.chr, '\t');
                            assert_eq!(glyph.size.x, 0.0);
                        }
                        _ => {}
                    }
                }
            }
            assert!(visible_tabs > 0);
            assert_eq!(visible_tabs + hidden_tabs, raw_tabs);
            let galley_tabs = galley
                .rows
                .iter()
                .flat_map(|row| row.glyphs.iter())
                .filter(|glyph| glyph.chr == '\t')
                .count();
            assert_eq!(galley_tabs, raw_tabs);
        });
    }

    #[test]
    fn wysiwyg_justified_tabs_scale_carets_clicks_and_selection_like_rich_layout() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                ..TextStyle::default()
            };
            let style = TextStyle {
                align: HorizontalAlign::Justified,
                ..base_style.clone()
            };
            let text = "one\t\ttwo\t\tthree\t\tfour\t\tfive\t\tsix\t\tseven\t\teight\t\tnine\t\tten\t\televen\t\ttwelve\t\tthirteen\t\tfourteen\t\tfifteen\t\tsixteen\t\tseventeen";
            let frame = wysiwyg_test_frame(1, text, 220.0, 300.0, style, [3.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(layout.lines.len() >= 2, "text should wrap");
            assert!(!layout.overflow);
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let (plans, starts) = wysiwyg_test_plans(text, &layout.lines);
            assert_eq!(plans_rebuild_text(&plans), text);
            let raw_tabs = text.chars().filter(|&ch| ch == '\t').count();
            let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
            assert_eq!(galley.rows.len(), layout.lines.len());
            let families: std::collections::HashSet<String> = std::collections::HashSet::new();
            let natural_galley = |span: &RichSpan| {
                let (job, _) = rich_span_layout_job(span, 1.0, &families);
                ctx.fonts(|fonts| fonts.layout_job(job))
            };

            let mut stretched_tab_glyphs = 0usize;
            let mut hidden_tabs = 0usize;
            for ((row, line), plan) in galley.rows.iter().zip(&layout.lines).zip(&plans) {
                for (glyph, source) in row.glyphs.iter().zip(&plan.glyphs) {
                    match source {
                        WysiwygGlyphPlan::Span {
                            span_index,
                            char_index,
                            ch: '\t',
                        } => {
                            let span = &line.spans[*span_index];
                            let reference = natural_galley(span);
                            let natural = reference.size().x;
                            let scale = if natural > 0.0_f32
                                && span.width > natural + 0.05_f32
                            {
                                stretched_tab_glyphs += 1;
                                span.width / natural
                            } else {
                                1.0_f32
                            };
                            let reference_glyph = &reference.rows[0].glyphs[*char_index];
                            assert!(approx(
                                glyph.pos.x,
                                (span.x - spec.padding()[3]) + reference_glyph.pos.x * scale,
                                0.02
                            ));
                            assert!(approx(
                                glyph.size.x,
                                reference_glyph.size.x * scale,
                                0.02
                            ));
                        }
                        WysiwygGlyphPlan::Hidden { ch: '\t' } => {
                            hidden_tabs += 1;
                            assert_eq!(glyph.chr, '\t');
                            assert_eq!(glyph.size.x, 0.0);
                        }
                        _ => {}
                    }
                }
            }
            assert!(stretched_tab_glyphs > 0, "justification must stretch tabs");
            assert!(hidden_tabs > 0, "wrapping drops a tab gap at a line break");
            let galley_tabs = galley
                .rows
                .iter()
                .flat_map(|row| row.glyphs.iter())
                .filter(|glyph| glyph.chr == '\t')
                .count();
            assert_eq!(galley_tabs, raw_tabs);

            let mut stretched_gap = None;
            for (line_index, line) in layout.lines.iter().enumerate() {
                if line.is_last_in_paragraph {
                    continue;
                }
                for (span_index, span) in line.spans.iter().enumerate() {
                    if span.text != "\t\t" {
                        continue;
                    }
                    let natural = natural_galley(span).size().x;
                    if span.width > natural + 0.05_f32 {
                        stretched_gap = Some((line_index, span_index));
                        break;
                    }
                }
                if stretched_gap.is_some() {
                    break;
                }
            }
            let (line_index, span_index) =
                stretched_gap.expect("a stretched two-tab gap on a non-final justified line");
            let line = &layout.lines[line_index];
            let span = &line.spans[span_index];
            let reference = natural_galley(span);
            let natural = reference.size().x;
            let scale = span.width / natural;
            assert!(scale > 1.0_f32);
            let mapped: Vec<(usize, usize)> = plans[line_index]
                .glyphs
                .iter()
                .enumerate()
                .filter_map(|(glyph_index, glyph)| match glyph {
                    WysiwygGlyphPlan::Span {
                        span_index: hit,
                        char_index,
                        ..
                    } if *hit == span_index => Some((glyph_index, *char_index)),
                    _ => None,
                })
                .collect();
            assert_eq!(mapped.len(), 2);
            assert!(
                mapped
                    .iter()
                    .all(|(_, char_index)| reference.rows[0].glyphs[*char_index].chr == '\t')
            );

            // Caret boundaries before each tab and after the last one use the same scaled
            // advances as the rich span (and its click mapper).
            for (glyph_index, char_index) in &mapped {
                let raw_index = starts[line_index] + *glyph_index;
                let cursor = galley.from_ccursor(egui::text::CCursor {
                    index: raw_index,
                    prefer_next_row: false,
                });
                assert_eq!(
                    (cursor.rcursor.row, cursor.rcursor.column),
                    (line_index, *glyph_index)
                );
                let expected_x = (span.x - spec.padding()[3])
                    + reference.rows[0].glyphs[*char_index].pos.x * scale;
                assert!(approx(
                    galley.pos_from_cursor(&cursor).center().x,
                    expected_x,
                    0.02
                ));
                assert!(approx(
                    galley.rows[line_index].x_offset(*glyph_index),
                    expected_x,
                    0.02
                ));
            }
            let (last_glyph_index, _) = *mapped.last().expect("two mapped tabs");
            let raw_end = starts[line_index] + last_glyph_index + 1;
            let end_cursor = galley.from_ccursor(egui::text::CCursor {
                index: raw_end,
                prefer_next_row: false,
            });
            assert_eq!(
                (end_cursor.rcursor.row, end_cursor.rcursor.column),
                (line_index, last_glyph_index + 1)
            );
            assert!(approx(
                galley.pos_from_cursor(&end_cursor).center().x,
                span.x + span.width - spec.padding()[3],
                0.02
            ));
            let raw_start = starts[line_index] + mapped[0].0;
            let selected: String = text
                .chars()
                .skip(raw_start)
                .take(raw_end - raw_start)
                .collect();
            assert_eq!(
                selected, "\t\t",
                "a selection spanning the two tabs must cover their raw characters exactly once"
            );

            // Click thresholds inside the stretched two-tab span agree with the committed rich
            // caret mapping, including each internal tab boundary.
            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            let click_y = line.y + line.height * 0.5;
            for (fraction, relative_char) in
                [(0.1_f32, 0usize), (0.4, 1), (0.6, 1), (0.9, 2)]
            {
                let click_frame_x = span.x + span.width * fraction;
                let expected_char = starts[line_index] + mapped[0].0 + relative_char;
                let byte = crate::rich_text::source_offset_at_point_with_source(
                    text,
                    &layout.lines,
                    click_frame_x,
                    click_y,
                    &measurer,
                )
                .expect("rich click mapping");
                assert!(text.is_char_boundary(byte));
                assert_eq!(
                    text[..byte].chars().count(),
                    expected_char,
                    "rich click at fraction {fraction}"
                );
                let local = egui::vec2(
                    click_frame_x - spec.padding()[3],
                    click_y - spec.padding()[0],
                );
                let click = galley.cursor_from_pos(local);
                assert_eq!(
                    click.ccursor.index, expected_char,
                    "editor click at fraction {fraction}"
                );
            }
        });
    }

    #[test]
    fn wysiwyg_tabs_map_and_click_across_multicolumn_columns() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let text = "alpha\tbeta\ngamma\tdelta\nepsilon\tzeta\neta\ttheta\niota\tkappa\nlambda\tmu\nnu\txi\nomicron\tpi\nrho\tsigma\ntau\tupsilon\nphi\tchi\npsi\tomega";
            let frame = wysiwyg_test_multicolumn_frame(
                1,
                text,
                2,
                260.0,
                100.0,
                base_style.clone(),
                [2.0; 4],
                8.0,
            );
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert_eq!(layout.lines.len(), 12);
            assert!(!layout.overflow);
            assert!(layout.lines.iter().any(|line| line.column == 1));
            assert!(
                layout
                    .lines
                    .iter()
                    .filter(|line| line.column == 1)
                    .any(|line| line.spans.iter().any(|span| span.text.contains('\t'))),
                "the continuation column must contain tab spans"
            );
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let (plans, starts) = wysiwyg_test_plans(text, &layout.lines);
            assert_eq!(plans_rebuild_text(&plans), text);
            let raw_tabs = text.chars().filter(|&ch| ch == '\t').count();
            assert_eq!(raw_tabs, 12);
            let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
            let galley_tabs = galley
                .rows
                .iter()
                .flat_map(|row| row.glyphs.iter())
                .filter(|glyph| glyph.chr == '\t')
                .count();
            assert_eq!(galley_tabs, raw_tabs);

            let families: std::collections::HashSet<String> = std::collections::HashSet::new();
            let line_index = layout
                .lines
                .iter()
                .position(|line| {
                    line.column == 1
                        && line.spans.iter().any(|span| span.text.contains('\t'))
                })
                .expect("a tabbed line in the second column");
            let line = &layout.lines[line_index];
            let span_index = line
                .spans
                .iter()
                .position(|span| span.text.contains('\t'))
                .expect("tab span");
            let span = &line.spans[span_index];
            assert!(span.text.chars().all(|ch| ch.is_whitespace()));
            assert!(
                plans[line_index].glyphs.iter().any(|glyph| matches!(
                    glyph,
                    WysiwygGlyphPlan::Span {
                        span_index: hit,
                        ch: '\t',
                        ..
                    } if *hit == span_index
                )),
                "the second-column tab must map to a real editor glyph"
            );
            let reference = {
                let (job, _) = rich_span_layout_job(span, 1.0, &families);
                ctx.fonts(|fonts| fonts.layout_job(job))
            };
            let tab_glyph_index = plans[line_index]
                .glyphs
                .iter()
                .position(|glyph| {
                    matches!(
                        glyph,
                        WysiwygGlyphPlan::Span {
                            span_index: hit,
                            ch: '\t',
                            ..
                        } if *hit == span_index
                    )
                })
                .expect("tab glyph");
            let char_index = plans[line_index]
                .glyphs
                .iter()
                .find_map(|glyph| match glyph {
                    WysiwygGlyphPlan::Span {
                        span_index: hit,
                        char_index,
                        ..
                    } if *hit == span_index => Some(*char_index),
                    _ => None,
                })
                .expect("tab char index");
            let expected_x = (span.x - spec.padding()[3])
                + reference.rows[0].glyphs[char_index].pos.x;
            assert!(approx(
                galley.rows[line_index].glyphs[tab_glyph_index].pos.x,
                expected_x,
                0.02
            ));
            assert!(approx(
                galley.rows[line_index].glyphs[tab_glyph_index].size.x,
                reference.rows[0].glyphs[char_index].size.x,
                0.02
            ));

            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            let row_start = starts[line_index];
            let row_end = row_start + plans[line_index].glyphs.len();
            for fraction in [0.25_f32, 0.75] {
                let frame_point =
                    egui::pos2(span.x + span.width * fraction, line.y + line.height * 0.5);
                let byte = crate::rich_text::source_offset_at_point_with_source(
                    text,
                    &layout.lines,
                    frame_point.x,
                    frame_point.y,
                    &measurer,
                )
                .expect("rich click mapping in the second column");
                let expected_char = text[..byte].chars().count();
                assert!(expected_char >= row_start && expected_char <= row_end);
                let cursor =
                    wysiwyg_multicolumn_pointer_cursor(&galley, text, &layout.lines, frame_point, &measurer)
                        .expect("column-aware pointer mapping");
                assert_eq!(cursor.index, expected_char);
            }
        });
    }

    #[test]
    fn wysiwyg_tabs_map_across_threaded_anchor_and_continuation() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let text = "alpha\tbeta\ngamma\tdelta\nepsilon\tzeta\neta\ttheta\niota\tkappa\nlambda\tmu\nnu\txi\nomicron\tpi\nrho\tsigma\ntau\tupsilon\nphi\tchi\npsi\tomega";
            let (mut doc, style) = wysiwyg_test_multicolumn_thread(text, 2, 55.0, 3, 40.0);
            for (id, auto_size) in [
                (1, crate::model::TextAutoSize::FitHeight),
                (2, crate::model::TextAutoSize::FitBoth),
            ] {
                if let ElementPayload::TextFrame { auto_size: slot, .. } =
                    &mut doc.pages[0]
                        .elements
                        .get_mut(&id)
                        .expect("thread frame")
                        .payload
                {
                    *slot = auto_size;
                }
            }
            let scope = crate::text_story::StoryScope::new(&doc);
            let (head, chain) = scope.chain(1);
            assert_eq!(head, 1);
            assert_eq!(chain, vec![1, 2]);
            assert!(wysiwyg_thread_static_eligible(&scope, head, &chain));
            let families = std::collections::HashSet::new();
            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            let layout = scope
                .layout_chain(0, 1, &measurer)
                .expect("tabbed thread layout");
            assert_eq!(layout.specs.len(), 2);
            assert!(layout.layouts.iter().all(|layout| !layout.overflow));
            assert!(
                layout.layouts[0]
                    .lines
                    .iter()
                    .any(|line| line.spans.iter().any(|span| span.text.contains('\t'))),
                "the head must contain tab spans"
            );
            assert!(
                layout.layouts[1]
                    .lines
                    .iter()
                    .any(|line| line.spans.iter().any(|span| span.text.contains('\t'))),
                "the continuation must contain tab spans"
            );
            let frame_lines = wysiwyg_thread_frame_lines(
                text,
                &layout.specs,
                &layout.layouts,
                1,
                &style,
            )
            .expect("tabbed thread frame rows");
            let combined: Vec<RichLine> = frame_lines
                .iter()
                .flat_map(|lines| lines.iter().cloned())
                .collect();
            let plans =
                plan_wysiwyg_rows(text, &combined).expect("tabbed thread row plan");
            assert_eq!(plans_rebuild_text(&plans), text);
            let raw_tabs = text.chars().filter(|&ch| ch == '\t').count();
            let plan_tabs = plans
                .iter()
                .flat_map(|plan| plan.glyphs.iter())
                .filter(|glyph| {
                    matches!(
                        glyph,
                        WysiwygGlyphPlan::Span { ch: '\t', .. }
                            | WysiwygGlyphPlan::Hidden { ch: '\t' }
                    )
                })
                .count();
            assert_eq!(plan_tabs, raw_tabs);

            for (anchor_index, anchor_id) in [(0usize, 1), (1, 2)] {
                let plan = build_wysiwyg_thread_plan(&scope, 1, anchor_id, 0, &measurer)
                    .expect("tabbed thread plan");
                assert_eq!(plan.auto_size, crate::model::TextAutoSize::Fixed);
                let context = wysiwyg_test_thread_context(
                    layout.specs.clone(),
                    anchor_index,
                    style.clone(),
                    text,
                );
                let geometry = wysiwyg_test_live_thread_geometry(ctx, text, &context);
                assert_eq!(geometry.anchor_index, anchor_index);
                assert_eq!(geometry.frame_specs, layout.specs);
                assert_eq!(geometry.frame_lines, frame_lines);
                let galley_tabs = geometry
                    .galley
                    .rows
                    .iter()
                    .flat_map(|row| row.glyphs.iter())
                    .filter(|glyph| glyph.chr == '\t')
                    .count();
                assert_eq!(galley_tabs, raw_tabs);
            }

            let anchor_index = 1usize;
            let anchor_lines = &frame_lines[anchor_index];
            let row_offset = frame_lines[0].len();
            let line_index = anchor_lines
                .iter()
                .position(|line| line.spans.iter().any(|span| span.text.contains('\t')))
                .expect("tabbed continuation line");
            let line = &anchor_lines[line_index];
            let span = line
                .spans
                .iter()
                .find(|span| span.text.contains('\t'))
                .expect("continuation tab span");
            let frame_point =
                egui::pos2(span.x + span.width * 0.25, line.y + line.height * 0.5);
            let byte = crate::rich_text::source_offset_at_point_with_source(
                text,
                anchor_lines,
                frame_point.x,
                frame_point.y,
                &measurer,
            )
            .expect("continuation rich click mapping");
            let expected_char = text[..byte].chars().count();
            let context = wysiwyg_test_thread_context(
                layout.specs.clone(),
                anchor_index,
                style.clone(),
                text,
            );
            let geometry = wysiwyg_test_live_thread_geometry(ctx, text, &context);
            let cursor = wysiwyg_multicolumn_pointer_cursor_in_frame(
                &geometry.galley,
                text,
                anchor_lines,
                row_offset,
                frame_point,
                &measurer,
            )
            .expect("continuation pointer mapping");
            assert_eq!(cursor.index, expected_char);
        });
    }

    #[test]
    fn wysiwyg_tabs_work_with_auto_size_and_auto_shrink() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let text = "A\tB\tC\n\tD\t\tE";
            for (mode, width, height) in [
                (crate::model::TextAutoSize::FitHeight, 120.0_f32, 20.0_f32),
                (crate::model::TextAutoSize::FitBoth, 30.0_f32, 20.0_f32),
            ] {
                let mut frame =
                    wysiwyg_test_frame(1, text, width, height, base_style.clone(), [3.0; 4]);
                if let ElementPayload::TextFrame { auto_size, .. } = &mut frame.payload {
                    *auto_size = mode;
                }
                let mut doc = wysiwyg_test_doc(vec![frame], vec![]);
                let _ = wysiwyg_test_autosize(ctx, &mut doc);
                let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                assert!(!layout.overflow, "{mode:?} frame must fit after auto-size");
                assert!(
                    wysiwyg_layout_supported(text, &layout.lines, &spec),
                    "{mode:?} with tabs must stay on the WYSIWYG path"
                );
                let (plans, _) = wysiwyg_test_plans(text, &layout.lines);
                assert_eq!(plans_rebuild_text(&plans), text);
                let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
                assert_eq!(
                    galley
                        .rows
                        .iter()
                        .flat_map(|row| row.glyphs.iter())
                        .filter(|glyph| glyph.chr == '\t')
                        .count(),
                    text.chars().filter(|&ch| ch == '\t').count(),
                    "{mode:?} must preserve every raw tab"
                );
            }

            let shrink_text = "Auto\tshrink\twith\ttabs\tfits\tsmaller.";
            let shrink_base = TextStyle {
                font_size: 28.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let shrink_style = TextStyle {
                auto_shrink_to_fit: true,
                ..shrink_base.clone()
            };
            let frame = wysiwyg_test_frame(2, shrink_text, 150.0, 70.0, shrink_style, [3.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            assert!(layout.font_size < shrink_base.font_size);
            assert!(!layout.overflow, "the tabbed auto-shrink frame must fit");
            assert!(wysiwyg_layout_supported(shrink_text, &layout.lines, &spec));
            let (plans, _) = wysiwyg_test_plans(shrink_text, &layout.lines);
            assert_eq!(plans_rebuild_text(&plans), shrink_text);
            let galley = wysiwyg_test_galley(ctx, shrink_text, &layout.lines, &spec, 1.0);
            assert_eq!(
                galley
                    .rows
                    .iter()
                    .flat_map(|row| row.glyphs.iter())
                    .filter(|glyph| glyph.chr == '\t')
                    .count(),
                shrink_text.chars().filter(|&ch| ch == '\t').count()
            );
        });
    }

    #[test]
    fn wysiwyg_tab_overflow_still_falls_back() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let text = "word\t".repeat(60);
            let frame = wysiwyg_test_frame(1, &text, 80.0, 40.0, base_style, [4.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(layout.overflow);
            assert!(
                !wysiwyg_layout_supported(&text, &layout.lines, &spec),
                "overflowing tab text must keep the legacy editor"
            );
        });
    }

    #[test]
    fn wysiwyg_row_plan_maps_every_raw_character_across_layout_features() {
        let ctx = egui::Context::default();
        // Bold styles without a registered "-Bold" family resolve to egui's Semibold family;
        // register it like app startup so the bold run in this test can be laid out headlessly.
        let mut fonts = egui::FontDefinitions::default();
        if let Some(proportional) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("SegoeSemibold".into()), proportional);
        }
        ctx.set_fonts(fonts);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                ..TextStyle::default()
            };

            // Wrapped paragraphs with spacing, first-line indent, a character run and a soft
            // hyphen (possibly used as a break).
            let wrapped = "A paragraph with a soft\u{AD}hyphen and enough words to wrap across lines.\n\nSecond paragraph with its own trailing newline.\n";
            let mut frame = wysiwyg_test_frame(
                1,
                wrapped,
                150.0,
                220.0,
                TextStyle {
                    space_before_pt: 5.0,
                    space_after_pt: 7.0,
                    ..base_style.clone()
                },
                [4.0, 5.0, 6.0, 7.0],
            );
            if let ElementPayload::TextFrame {
                first_line_indent_pt,
                runs,
                ..
            } = &mut frame.payload
            {
                *first_line_indent_pt = 9.0;
                runs.push(TextStyleRun {
                    start: 0,
                    end: 11,
                    style_id: 1,
                });
            }
            let doc = wysiwyg_test_doc(
                vec![frame],
                vec![editor_character_style(
                    1,
                    CharacterStyleOverrides {
                        bold: Some(true),
                        font_size: Some(15.0),
                        color: Some([200, 20, 20, 255]),
                        ..CharacterStyleOverrides::default()
                    },
                )],
            );
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            let (plans, _) = wysiwyg_test_plans(wrapped, &layout.lines);
            assert_eq!(plans_rebuild_text(&plans), wrapped);
            assert_eq!(plans.len(), layout.lines.len());
            assert!(layout.lines.len() > 3);
            // Paragraph spacing opens a vertical gap before the second paragraph.
            assert!(layout
                .lines
                .windows(2)
                .any(|pair| pair[1].y - (pair[0].y + pair[0].height) > 0.1));
            // First-line indent applies to the first physical line of each paragraph.
            assert!((layout.lines[0].x - spec.padding()[3] - 9.0).abs() < 0.01);
            // The raw soft hyphen is represented (hidden), and the trailing newline produces a
            // final non-newline row.
            assert!(plans.iter().any(|plan| plan.glyphs.iter().any(|glyph| {
                matches!(glyph, WysiwygGlyphPlan::Hidden { ch } if *ch == '\u{00AD}')
            })));
            assert!(plans.last().is_some_and(|plan| !plan.ends_with_newline));
            assert!(wysiwyg_layout_supported(wrapped, &layout.lines, &spec));

            // CRLF, empty paragraphs and a trailing empty paragraph: every raw newline is an
            // implicit row newline except the final one (which opens the trailing empty row).
            let crlf = "one\r\n\r\ntwo\n";
            let frame = wysiwyg_test_frame(2, crlf, 120.0, 100.0, base_style.clone(), [2.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, _) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            let (plans, _) = wysiwyg_test_plans(crlf, &layout.lines);
            assert_eq!(plans_rebuild_text(&plans), crlf);
            assert_eq!(plans.len(), 4);
            assert_eq!(plans.iter().filter(|plan| plan.ends_with_newline).count(), 3);
            assert!(plans.iter().any(|plan| plan.glyphs.iter().any(|glyph| {
                matches!(glyph, WysiwygGlyphPlan::Hidden { ch } if *ch == '\r')
            })));

            // Completely empty text produces no committed rich lines; the editor synthesizes a
            // single caret-only first line from the frame spec.
            let frame = wysiwyg_test_frame(3, "", 120.0, 60.0, base_style.clone(), [2.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 3, 1.0);
            assert!(layout.lines.is_empty());
            let empty_line =
                crate::rich_text::empty_story_line(&base_style, &spec).expect("empty first line");
            assert_eq!(
                plan_wysiwyg_rows("", std::slice::from_ref(&empty_line)),
                Some(vec![WysiwygRowPlan {
                    glyphs: Vec::new(),
                    ends_with_newline: false,
                }])
            );
            assert!(wysiwyg_layout_supported(
                "",
                std::slice::from_ref(&empty_line),
                &spec
            ));

            // A layout produced for another string cannot be mapped (stale runs/layout protection).
            let frame = wysiwyg_test_frame(
                4,
                "one two",
                120.0,
                80.0,
                base_style.clone(),
                [2.0; 4],
            );
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, _) = wysiwyg_test_rich_layout(ctx, &doc, 4, 1.0);
            assert!(plan_wysiwyg_rows("one two three", &layout.lines).is_none());
            assert!(plan_wysiwyg_rows("one tw", &layout.lines).is_none());

            // A wrap obstacle pushes lines sideways; the mapping stays lossless.
            let obstacle_text = "word word word word word word word word word word word word word word word word word word";
            let frame = wysiwyg_test_frame(
                5,
                obstacle_text,
                240.0,
                200.0,
                TextStyle {
                    align: HorizontalAlign::Center,
                    ..base_style.clone()
                },
                [4.0; 4],
            );
            let mut obstacle = wysiwyg_test_frame(6, "", 60.0, 40.0, base_style.clone(), [0.0; 4]);
            obstacle.x = 90.0;
            obstacle.y = 20.0;
            obstacle.text_wrap = crate::model::TextWrapSettings {
                mode: crate::model::TextWrapMode::Square,
                ..Default::default()
            };
            let doc = wysiwyg_test_doc(vec![frame, obstacle], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 5, 1.0);
            assert!(!spec.wrap_obstacles.is_empty());
            let (plans, _) = wysiwyg_test_plans(obstacle_text, &layout.lines);
            assert_eq!(plans_rebuild_text(&plans), obstacle_text);
            assert!(
                wysiwyg_layout_supported(obstacle_text, &layout.lines, &spec),
                "wrapped lines beside an obstacle stay inside the content box"
            );
        });
    }

    #[test]
    fn wysiwyg_galley_rows_and_glyphs_match_the_rich_underlay_geometry() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let base_style = TextStyle {
                    font_size: 13.0,
                    line_height_factor: 1.25,
                    ..TextStyle::default()
                };
                let text = "Centered text wraps into several lines with a soft\u{AD}hyphen and trailing words.";
                let zoom = 1.5_f32;
                let families: std::collections::HashSet<String> = std::collections::HashSet::new();
                for align in [
                    HorizontalAlign::Left,
                    HorizontalAlign::Center,
                    HorizontalAlign::Right,
                ] {
                    let mut frame = wysiwyg_test_frame(
                        1,
                        text,
                        180.0,
                        170.0,
                        TextStyle {
                            align,
                            space_before_pt: 3.0,
                            space_after_pt: 4.0,
                            ..base_style.clone()
                        },
                        [6.0, 5.0, 4.0, 7.0],
                    );
                    if let ElementPayload::TextFrame {
                        first_line_indent_pt,
                        ..
                    } = &mut frame.payload
                    {
                        *first_line_indent_pt = 10.0;
                    }
                    let doc = wysiwyg_test_doc(vec![frame], vec![]);
                    let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, zoom);
                    assert!(
                        wysiwyg_layout_supported(text, &layout.lines, &spec),
                        "alignment {align:?} should be supported"
                    );
                    let (plans, _) = wysiwyg_test_plans(text, &layout.lines);
                    let job = wysiwyg_galley_job(text, &egui::FontId::proportional(12.0));
                    let galley = ctx
                        .fonts(|fonts| {
                            build_wysiwyg_galley(
                                fonts,
                                WysiwygGalleyInput {
                                    text,
                                    lines: &layout.lines,
                                    zoom,
                                    pad_left_pt: spec.padding()[3],
                                    pad_top_pt: spec.padding()[0],
                                    valid_font_families: &families,
                                    job,
                                },
                            )
                        })
                        .expect("wysiwyg galley");
                    assert_eq!(galley.job.text, text);
                    assert_eq!(galley.rows.len(), layout.lines.len());
                    assert_eq!(galley.rows.len(), plans.len());
                    assert_eq!(galley.rect.min, egui::pos2(0.0, 0.0));
                    assert_eq!(galley.mesh_bounds, egui::Rect::NOTHING);
                    assert_eq!(galley.num_vertices, 0);
                    assert_eq!(galley.num_indices, 0);
                    for ((row, line), plan) in
                        galley.rows.iter().zip(&layout.lines).zip(&plans)
                    {
                        assert!(approx(
                            row.rect.left(),
                            (line.x - spec.padding()[3]) * zoom,
                            0.01
                        ));
                        assert!(approx(
                            row.rect.right(),
                            (line.x + line.width - spec.padding()[3]) * zoom,
                            0.01
                        ));
                        assert!(approx(
                            row.rect.top(),
                            (line.y - spec.padding()[0]) * zoom,
                            0.01
                        ));
                        assert!(approx(
                            row.rect.bottom(),
                            (line.y + line.height - spec.padding()[0]) * zoom,
                            0.01
                        ));
                        assert_eq!(row.ends_with_newline, plan.ends_with_newline);
                        assert_eq!(row.glyphs.len(), plan.glyphs.len());
                        // The hidden galley must never paint text over the rich underlay.
                        assert!(row.visuals.mesh.vertices.is_empty());
                        assert!(row.visuals.mesh.indices.is_empty());
                        assert_eq!(row.visuals.mesh_bounds, egui::Rect::NOTHING);
                        for (glyph, source) in row.glyphs.iter().zip(&plan.glyphs) {
                            match source {
                                WysiwygGlyphPlan::Span {
                                    span_index,
                                    char_index,
                                    ch,
                                } => {
                                    assert_eq!(glyph.chr, *ch);
                                    let span = &line.spans[*span_index];
                                    let family = resolve_safe_font_family(
                                        &families,
                                        &span.style.font_family,
                                        span.style.bold,
                                        span.style.italic,
                                    );
                                    let font_id =
                                        egui::FontId::new(span.style.font_size * zoom, family);
                                    // The actual underlay painter's per-span galley.
                                    let reference = build_text_line_galley(
                                        ui.painter(),
                                        &span.text,
                                        &font_id,
                                        rich_span_line_height_px(&span.style, zoom),
                                        span.style.italic,
                                        egui::Stroke::NONE,
                                    );
                                    let reference_glyph = &reference.rows[0].glyphs[*char_index];
                                    assert!(approx(
                                        glyph.pos.x,
                                        (span.x - spec.padding()[3]) * zoom
                                            + reference_glyph.pos.x,
                                        0.01
                                    ));
                                    assert!(approx(
                                        glyph.pos.y,
                                        (line.y - spec.padding()[0]) * zoom
                                            + reference_glyph.pos.y,
                                        0.01
                                    ));
                                }
                                WysiwygGlyphPlan::Hidden { ch } => {
                                    assert_eq!(glyph.chr, *ch);
                                    assert_eq!(glyph.size.x, 0.0);
                                }
                            }
                        }
                    }
                }
            });
        });
    }

    #[test]
    fn wysiwyg_galley_cursor_and_click_mapping_follow_wrapped_rows_and_newlines() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu\nsecond paragraph after a newline with many more words to wrap";
            let base_style = TextStyle {
                font_size: 12.0,
                ..TextStyle::default()
            };
            let frame = wysiwyg_test_frame(1, text, 60.0, 320.0, base_style, [2.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let (plans, starts) = wysiwyg_test_plans(text, &layout.lines);
            let galley = {
                let families = std::collections::HashSet::new();
                let job = wysiwyg_galley_job(text, &egui::FontId::proportional(12.0));
                ctx.fonts(|fonts| {
                    build_wysiwyg_galley(
                        fonts,
                        WysiwygGalleyInput {
                            text,
                            lines: &layout.lines,
                            zoom: 1.0,
                            pad_left_pt: spec.padding()[3],
                            pad_top_pt: spec.padding()[0],
                            valid_font_families: &families,
                            job,
                        },
                    )
                })
                .expect("wysiwyg galley")
            };
            assert!(galley.rows.len() >= 2);
            let char_count = text.chars().count();

            // Every row starts at the raw index of its first glyph and ends at its glyph count.
            for (row_index, (row, plan)) in galley.rows.iter().zip(&plans).enumerate() {
                let start = starts[row_index];
                let cursor = galley.from_ccursor(egui::text::CCursor {
                    index: start,
                    prefer_next_row: true,
                });
                assert_eq!(cursor.rcursor.row, row_index);
                assert_eq!(cursor.rcursor.column, 0);
                let pos = galley.pos_from_cursor(&cursor);
                assert!(approx(pos.min.y, row.rect.top(), 0.01));

                let end_index = start + plan.glyphs.len();
                let end_cursor = galley.from_ccursor(egui::text::CCursor {
                    index: end_index,
                    prefer_next_row: false,
                });
                assert_eq!(end_cursor.rcursor.row, row_index);
                assert_eq!(end_cursor.rcursor.column, plan.glyphs.len());
                let end_pos = galley.pos_from_cursor(&end_cursor);
                assert!(approx(end_pos.center().x, row.rect.right(), 0.01));

                // A click inside the row resolves into that row's raw range.
                let click = galley.cursor_from_pos(row.rect.center().to_vec2());
                assert_eq!(click.rcursor.row, row_index);
                assert!(click.ccursor.index >= start && click.ccursor.index <= end_index);
            }
            // Clicks above/below all text clamp to the story start/end.
            let first = &galley.rows[0];
            assert_eq!(
                galley
                    .cursor_from_pos(egui::vec2(0.0, first.rect.top() - 5.0))
                    .ccursor
                    .index,
                0
            );
            let last = galley.rows.last().unwrap();
            assert_eq!(
                galley
                    .cursor_from_pos(egui::vec2(0.0, last.rect.bottom() + 10.0))
                    .ccursor
                    .index,
                char_count
            );
            assert_eq!(galley.end().ccursor.index, char_count);

            // Dropped whitespace at a wrap boundary is a hidden trailing glyph of the previous
            // row: the caret before it sits at that row's right edge, and the caret after it
            // resolves to the next row (prefer_next_row) or the row end (prefer_previous_row).
            let wrap_rows: Vec<usize> = (0..plans.len() - 1)
                .filter(|&i| {
                    !plans[i].ends_with_newline
                        && matches!(
                            plans[i].glyphs.last(),
                            Some(WysiwygGlyphPlan::Hidden { ch }) if ch.is_whitespace()
                        )
                })
                .collect();
            assert!(
                !wrap_rows.is_empty(),
                "narrow frame should wrap at dropped whitespace"
            );
            for i in wrap_rows {
                let row = &galley.rows[i];
                let before = starts[i] + row.glyphs.len() - 1;
                let after = before + 1;
                let cursor_before = galley.from_ccursor(egui::text::CCursor {
                    index: before,
                    prefer_next_row: true,
                });
                assert_eq!(cursor_before.rcursor.row, i);
                assert_eq!(cursor_before.rcursor.column, row.glyphs.len() - 1);
                let pos = galley.pos_from_cursor(&cursor_before);
                assert!(approx(pos.center().x, row.rect.right(), 0.01));
                let cursor_after_next = galley.from_ccursor(egui::text::CCursor {
                    index: after,
                    prefer_next_row: true,
                });
                assert_eq!(cursor_after_next.rcursor.row, i + 1);
                assert_eq!(cursor_after_next.rcursor.column, 0);
                let cursor_after_end = galley.from_ccursor(egui::text::CCursor {
                    index: after,
                    prefer_next_row: false,
                });
                assert_eq!(cursor_after_end.rcursor.row, i);
                assert_eq!(cursor_after_end.rcursor.column, row.glyphs.len());
            }

            // A hard newline ends a row and opens the next; the newline itself consumes one raw
            // char between the row end and the next row start.
            let newline_rows: Vec<usize> = (0..plans.len())
                .filter(|&i| plans[i].ends_with_newline)
                .collect();
            assert!(!newline_rows.is_empty());
            for i in newline_rows {
                let row = &galley.rows[i];
                let newline = starts[i] + row.glyphs.len();
                assert_eq!(text.chars().nth(newline), Some('\n'));
                let before_newline = galley.from_ccursor(egui::text::CCursor {
                    index: newline,
                    prefer_next_row: true,
                });
                assert_eq!(before_newline.rcursor.row, i);
                assert_eq!(before_newline.rcursor.column, row.glyphs.len());
                let after_newline = galley.from_ccursor(egui::text::CCursor {
                    index: newline + 1,
                    prefer_next_row: true,
                });
                assert_eq!(after_newline.rcursor.row, i + 1);
                assert_eq!(after_newline.rcursor.column, 0);
            }
        });
    }

    #[test]
    fn wysiwyg_hidden_soft_hyphens_and_inserted_hyphens_sit_on_caret_boundaries() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                ..TextStyle::default()
            };
            let families: std::collections::HashSet<String> = std::collections::HashSet::new();

            // An unused soft hyphen inside a line: hidden, positioned at the next visible glyph so
            // both sides of it map to the same caret boundary.
            let text = "hy\u{AD}phen";
            let frame = wysiwyg_test_frame(1, text, 200.0, 80.0, base_style.clone(), [2.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            let (plans, starts) = wysiwyg_test_plans(text, &layout.lines);
            let plan = &plans[0];
            let hidden_index = plan
                .glyphs
                .iter()
                .position(
                    |glyph| matches!(glyph, WysiwygGlyphPlan::Hidden { ch } if *ch == '\u{00AD}'),
                )
                .expect("soft hyphen is a hidden glyph");
            assert!(matches!(
                plan.glyphs[hidden_index + 1],
                WysiwygGlyphPlan::Span { .. }
            ));
            let job = wysiwyg_galley_job(text, &egui::FontId::proportional(12.0));
            let galley = ctx
                .fonts(|fonts| {
                    build_wysiwyg_galley(
                        fonts,
                        WysiwygGalleyInput {
                            text,
                            lines: &layout.lines,
                            zoom: 1.0,
                            pad_left_pt: spec.padding()[3],
                            pad_top_pt: spec.padding()[0],
                            valid_font_families: &families,
                            job,
                        },
                    )
                })
                .expect("wysiwyg galley");
            let row = &galley.rows[0];
            assert_eq!(row.glyphs.len(), plan.glyphs.len());
            assert!(approx(
                row.glyphs[hidden_index].pos.x,
                row.glyphs[hidden_index + 1].pos.x,
                0.01
            ));
            let raw_index = starts[0] + hidden_index;
            let before_sh = galley.pos_from_ccursor(egui::text::CCursor {
                index: raw_index,
                prefer_next_row: false,
            });
            let after_sh = galley.pos_from_ccursor(egui::text::CCursor {
                index: raw_index + 1,
                prefer_next_row: false,
            });
            assert!(approx(before_sh.center().x, after_sh.center().x, 0.01));
            assert_eq!(row.visuals.mesh.vertices.len(), 0);

            // Dictionary hyphenation: the inserted hyphen is painted by the underlay only. The raw
            // text has no '-' and the hidden galley has no glyph for it, yet the row's right edge
            // (end-of-row caret) includes the hyphen advance.
            let word = "extraordinary";
            let word_width = ctx.fonts(|fonts| {
                fonts
                    .layout_no_wrap(
                        word.to_owned(),
                        egui::FontId::new(12.0, egui::FontFamily::Proportional),
                        egui::Color32::PLACEHOLDER,
                    )
                    .size()
                    .x
            });
            let frame_width = word_width * 0.65 + 4.0;
            let mut frame =
                wysiwyg_test_frame(2, word, frame_width, 120.0, base_style.clone(), [2.0; 4]);
            if let ElementPayload::TextFrame { hyphenate, .. } = &mut frame.payload {
                *hyphenate = true;
            }
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            assert!(
                layout.lines.len() >= 2,
                "word should hyphenate across lines"
            );
            let first_rendered: String = layout.lines[0]
                .spans
                .iter()
                .map(|span| span.text.as_str())
                .collect();
            assert!(
                first_rendered.ends_with('-'),
                "expected an inserted hyphen, got {first_rendered:?}"
            );
            let (plans, starts) = wysiwyg_test_plans(word, &layout.lines);
            let raw_visible = plans[0]
                .glyphs
                .iter()
                .filter(|glyph| matches!(glyph, WysiwygGlyphPlan::Span { .. }))
                .count();
            let rendered_chars = first_rendered.chars().count();
            assert_eq!(rendered_chars, raw_visible + 1, "one synthetic hyphen");
            let job = wysiwyg_galley_job(word, &egui::FontId::proportional(12.0));
            let galley = ctx
                .fonts(|fonts| {
                    build_wysiwyg_galley(
                        fonts,
                        WysiwygGalleyInput {
                            text: word,
                            lines: &layout.lines,
                            zoom: 1.0,
                            pad_left_pt: spec.padding()[3],
                            pad_top_pt: spec.padding()[0],
                            valid_font_families: &families,
                            job,
                        },
                    )
                })
                .expect("wysiwyg galley");
            assert!(galley
                .rows
                .iter()
                .all(|row| { row.glyphs.iter().all(|glyph| glyph.chr != '-') }));
            let row0 = &galley.rows[0];
            let last_visible = row0.glyphs.last().expect("row has glyphs");
            assert!(
                row0.rect.right() - (last_visible.pos.x + last_visible.size.x) > 0.1,
                "row right edge must include the inserted hyphen advance"
            );
            let break_index = starts[1];
            let end_of_row = galley.pos_from_ccursor(egui::text::CCursor {
                index: break_index,
                prefer_next_row: false,
            });
            assert!(approx(end_of_row.center().x, row0.rect.right(), 0.01));
        });
    }

    #[test]
    fn wysiwyg_layout_validation_rejects_padding_hanging_and_overflow() {
        let spec = FlowFrameSpec {
            width: 100.0,
            height: 50.0,
            padding_pt: [5.0, 5.0, 5.0, 10.0],
            columns: 1,
            ..FlowFrameSpec::default()
        };
        let line = |x: f32, y: f32, width: f32, height: f32| RichLine {
            spans: Vec::new(),
            x,
            y,
            width,
            height,
            column: 0,
            is_last_in_paragraph: true,
            source_start: 0,
            source_end: 0,
            source_resume: 0,
        };
        // Content box is x=10..95, y=5..45.
        assert!(wysiwyg_row_geometry_supported(
            &[line(10.0, 5.0, 85.0, 12.0)],
            &spec
        ));
        assert!(!wysiwyg_row_geometry_supported(
            &[line(9.0, 5.0, 80.0, 12.0)],
            &spec
        ));
        assert!(!wysiwyg_row_geometry_supported(
            &[line(10.0, 5.0, 86.0, 12.0)],
            &spec
        ));
        assert!(!wysiwyg_row_geometry_supported(
            &[line(10.0, 5.0, 80.0, 41.0)],
            &spec
        ));
        assert!(!wysiwyg_row_geometry_supported(
            &[line(10.0, 4.0, 80.0, 12.0)],
            &spec
        ));
        assert!(!wysiwyg_row_geometry_supported(&[], &spec));

        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                ..TextStyle::default()
            };

            // Fits: a normal frame.
            let frame = wysiwyg_test_frame(1, "short", 120.0, 80.0, base_style.clone(), [4.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(wysiwyg_layout_supported("short", &layout.lines, &spec));
            // Tabs are mappable raw characters; tokens remain ineligible even when the layout is
            // otherwise well-formed.
            let tab_text = "short\there";
            let tab_frame =
                wysiwyg_test_frame(1, tab_text, 120.0, 80.0, base_style.clone(), [4.0; 4]);
            let tab_doc = wysiwyg_test_doc(vec![tab_frame], vec![]);
            let (tab_layout, tab_spec) = wysiwyg_test_rich_layout(ctx, &tab_doc, 1, 1.0);
            assert!(wysiwyg_layout_supported(
                tab_text,
                &tab_layout.lines,
                &tab_spec
            ));
            assert!(!wysiwyg_layout_supported("{#page}", &layout.lines, &spec));

            // Vertical overflow: lines extend below the content box.
            let long = "word ".repeat(60);
            let frame = wysiwyg_test_frame(2, &long, 80.0, 40.0, base_style.clone(), [4.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            assert!(layout.lines.last().is_some_and(
                |line| line.y + line.height > spec.padding()[0] + spec.content_height()
            ));
            assert!(!wysiwyg_layout_supported(&long, &layout.lines, &spec));

            // A hanging first line reaches into the left padding: the content-origin mapping
            // cannot represent it, so the editor falls back.
            let hanging = "wrapped words with a hanging first line and more words";
            let mut frame = wysiwyg_test_frame(
                3,
                hanging,
                100.0,
                160.0,
                base_style.clone(),
                [4.0, 4.0, 4.0, 10.0],
            );
            if let ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } = &mut frame.payload
            {
                *first_line_indent_pt = -10.0;
            }
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 3, 1.0);
            assert!(layout.lines[0].x < spec.padding()[3]);
            assert!(!wysiwyg_layout_supported(hanging, &layout.lines, &spec));

            // A positive first-line indent stays inside the content box and is supported.
            let indented = "wrapped words with an indented first line and more words";
            let mut frame =
                wysiwyg_test_frame(4, indented, 150.0, 160.0, base_style.clone(), [4.0; 4]);
            if let ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } = &mut frame.payload
            {
                *first_line_indent_pt = 12.0;
            }
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 4, 1.0);
            assert!(approx(layout.lines[0].x, spec.padding()[3] + 12.0, 0.01));
            assert!(wysiwyg_layout_supported(indented, &layout.lines, &spec));

            // Multi-column vertical overflow still falls back: the final column's lines extend
            // past the content box even though the columns themselves are supported.
            let long = "word ".repeat(120);
            let frame =
                wysiwyg_test_multicolumn_frame(5, &long, 2, 160.0, 40.0, base_style, [4.0; 4], 8.0);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 5, 1.0);
            assert!(layout.lines.iter().any(|line| line.column == 1));
            assert!(layout.lines.last().is_some_and(
                |line| line.y + line.height > spec.padding()[0] + spec.content_height()
            ));
            assert!(!wysiwyg_layout_supported(&long, &layout.lines, &spec));
        });
    }

    #[test]
    fn wysiwyg_master_page_token_free_frame_uses_the_committed_rich_spec() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                ..TextStyle::default()
            };
            let text = "Master heading text that wraps onto a second line";
            let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
            doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
            doc.master_page = DocumentPage::new(1, "Master".to_string());
            let mut frame = wysiwyg_test_frame(1, text, 130.0, 90.0, base_style, [3.0; 4]);
            if let ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } = &mut frame.payload
            {
                *first_line_indent_pt = 6.0;
            }
            doc.master_page.elements.insert(1, frame);
            let families = std::collections::HashSet::new();
            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            let scope = crate::text_story::StoryScope::new(&doc);
            let spec = scope
                .flow_spec_for_frame(1)
                .expect("master frame flow spec");
            assert_eq!(spec.width, 130.0);
            assert_eq!(spec.first_line_indent_pt, 6.0);
            let layout = scope
                .layout_frame(0, 1, &measurer)
                .expect("master frame rich layout");
            assert!(wysiwyg_editor_static_eligible(
                scope.element(1).unwrap(),
                1,
                true
            ));
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            assert!(scope.flow_spec_for_frame(999).is_none());
        });
    }

    #[test]
    fn wysiwyg_galley_integrates_with_text_edit_cursor_seeding() {
        let ctx = egui::Context::default();
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu\nsecond paragraph after a newline with words";
        let base_style = TextStyle {
            font_size: 12.0,
            ..TextStyle::default()
        };
        let frame = wysiwyg_test_frame(1, text, 100.0, 320.0, base_style.clone(), [2.0; 4]);
        let doc = wysiwyg_test_doc(vec![frame], vec![]);
        let (lines, spec) = {
            let mut lines: Vec<RichLine> = Vec::new();
            let mut spec_out: Option<FlowFrameSpec> = None;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                lines = layout.lines.clone();
                spec_out = Some(spec);
            });
            (lines, spec_out.expect("flow spec"))
        };
        assert!(wysiwyg_layout_supported(text, &lines, &spec));
        let (plans, starts) = wysiwyg_test_plans(text, &lines);
        let target_row = 1usize;
        let context = WysiwygEditorContext {
            spec: spec.clone(),
            chain_specs: Vec::new(),
            anchor_index: 0,
            auto_size: crate::model::TextAutoSize::Fixed,
            base_style: base_style.clone(),
            runs: Vec::new(),
            character_styles: Vec::new(),
            valid_font_families: std::collections::HashSet::new(),
            zoom: 1.0,
            run_indexed_text: text.to_string(),
            legacy_context: inline_editor_test_context(base_style, Vec::new(), Vec::new(), &[]),
        };
        let editor_id = egui::Id::new("wysiwyg_editor_integration_test");
        let mut edit_text = text.to_string();
        let mut observed_row = None;
        let mut observed_galley_rows = 0usize;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            // Seed the persisted caret at the first raw character of the second visual row; the
            // TextEdit must resolve it through the custom galley's row mapping.
            let mut state = egui::widgets::text_edit::TextEditState::default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor {
                    index: starts[target_row],
                    prefer_next_row: true,
                })));
            state.store(ctx, editor_id);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.memory_mut(|mem| mem.request_focus(editor_id));
                let mut layouter = |ui: &egui::Ui, string: &str, _wrap_width: f32| {
                    build_wysiwyg_editor_galley(ui, string, &context)
                        .expect("live string maps onto the rich layout")
                };
                let output = egui::TextEdit::multiline(&mut edit_text)
                    .id(editor_id)
                    .layouter(&mut layouter)
                    .horizontal_align(egui::Align::LEFT)
                    .margin(egui::Vec2::ZERO)
                    .frame(false)
                    .desired_width(spec.content_width())
                    .show(ui);
                observed_galley_rows = output.galley.rows.len();
                observed_row = output.cursor_range.map(|range| range.primary.rcursor.row);
                assert_eq!(output.galley.job.text, text);
            });
        });
        assert_eq!(observed_galley_rows, plans.len());
        assert_eq!(
            observed_row,
            Some(target_row),
            "TextEdit must resolve a seeded raw caret through the custom row mapping"
        );
    }

    #[test]
    fn wysiwyg_empty_story_builds_a_caret_row_at_the_content_position() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let padding = [4.0, 5.0, 6.0, 7.0];
            for (halign, valign) in [
                (HorizontalAlign::Left, VerticalAlign::Top),
                (HorizontalAlign::Center, VerticalAlign::Center),
                (HorizontalAlign::Right, VerticalAlign::Bottom),
            ] {
                let line_style = TextStyle {
                    align: halign,
                    ..base_style.clone()
                };
                let mut frame = wysiwyg_test_frame(1, "", 120.0, 80.0, line_style.clone(), padding);
                if let ElementPayload::TextFrame { vertical_align, .. } = &mut frame.payload {
                    *vertical_align = valign;
                }
                let doc = wysiwyg_test_doc(vec![frame], vec![]);
                let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                assert!(
                    layout.lines.is_empty(),
                    "an empty story has no committed lines"
                );
                let line = crate::rich_text::empty_story_line(&line_style, &spec)
                    .expect("synthetic caret line");
                // Content box: x 7..115 (108 wide), y 4..74 (70 high); one 15pt line.
                let expected_x = match halign {
                    HorizontalAlign::Left | HorizontalAlign::Justified => 7.0,
                    HorizontalAlign::Center => 7.0 + 108.0 * 0.5,
                    HorizontalAlign::Right => 7.0 + 108.0,
                };
                let expected_y = 4.0
                    + match valign {
                        VerticalAlign::Top => 0.0,
                        VerticalAlign::Center => (70.0 - 15.0) * 0.5,
                        VerticalAlign::Bottom => 70.0 - 15.0,
                    };
                assert!(
                    approx(line.x, expected_x, 0.01),
                    "{halign:?}/{valign:?}: empty line x {} vs expected {expected_x}",
                    line.x
                );
                assert!(approx(line.y, expected_y, 0.01));
                assert!(approx(line.height, 15.0, 0.01));
                assert!(line.spans.is_empty());
                let lines = [line];
                assert!(wysiwyg_layout_supported("", &lines, &spec));
                let galley = wysiwyg_test_galley(ctx, "", &lines, &spec, 1.0);
                assert_eq!(galley.job.text, "");
                assert_eq!(galley.rows.len(), 1);
                let row = &galley.rows[0];
                assert!(row.glyphs.is_empty());
                assert!(!row.ends_with_newline);
                assert!(row.visuals.mesh.vertices.is_empty());
                assert!(approx(row.rect.left(), expected_x - 7.0, 0.01));
                assert!(approx(row.rect.right(), expected_x - 7.0, 0.01));
                assert!(approx(row.rect.top(), expected_y - 4.0, 0.01));
                assert!(approx(row.rect.bottom(), expected_y - 4.0 + 15.0, 0.01));
                let cursor = galley.from_ccursor(egui::text::CCursor {
                    index: 0,
                    prefer_next_row: true,
                });
                assert_eq!(cursor.rcursor.row, 0);
                assert_eq!(cursor.rcursor.column, 0);
                let caret = galley.pos_from_cursor(&cursor);
                assert!(approx(caret.min.y, row.rect.top(), 0.01));
                assert!(approx(caret.center().x, row.rect.right(), 0.01));
                assert_eq!(galley.end().ccursor.index, 0);
                let click = galley.cursor_from_pos(row.rect.center().to_vec2());
                assert_eq!(click.rcursor.row, 0);
                assert_eq!(click.ccursor.index, 0);
            }

            // Empty text with auto-shrink still uses the base line height (empty text is never
            // shrunk).
            let mut style = base_style.clone();
            style.auto_shrink_to_fit = true;
            let frame = wysiwyg_test_frame(2, "", 120.0, 80.0, style.clone(), padding);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            assert!(layout.lines.is_empty());
            let line =
                crate::rich_text::empty_story_line(&style, &spec).expect("empty auto-shrink line");
            assert!(approx(line.height, 15.0, 0.01));
            assert!(wysiwyg_layout_supported(
                "",
                std::slice::from_ref(&line),
                &spec
            ));
            let _ = wysiwyg_test_galley(ctx, "", std::slice::from_ref(&line), &spec, 1.0);

            // A positive first-line indent moves the empty caret line.
            let mut frame = wysiwyg_test_frame(3, "", 120.0, 80.0, base_style.clone(), padding);
            if let ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } = &mut frame.payload
            {
                *first_line_indent_pt = 10.0;
            }
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (_, spec) = wysiwyg_test_rich_layout(ctx, &doc, 3, 1.0);
            let line = crate::rich_text::empty_story_line(&base_style, &spec)
                .expect("indented empty line");
            assert!(approx(line.x, 17.0, 0.01));
            assert!(wysiwyg_layout_supported(
                "",
                std::slice::from_ref(&line),
                &spec
            ));

            // Empty text with a wrap obstacle keeps the legacy editor: the obstacle-aware caret
            // position cannot be derived from a committed line that has no spans.
            let mut spec_with_obstacle = spec;
            spec_with_obstacle.wrap_obstacles = vec![crate::rich_text::WrapObstacle::new(
                10.0,
                10.0,
                20.0,
                20.0,
                &crate::model::TextWrapSettings {
                    mode: crate::model::TextWrapMode::Square,
                    ..Default::default()
                },
            )];
            assert!(crate::rich_text::empty_story_line(&base_style, &spec_with_obstacle).is_none());
        });
    }

    #[test]
    fn wysiwyg_vertical_alignment_maps_rich_line_y_into_rows_and_carets() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let text = "Centered";
            for valign in [
                VerticalAlign::Top,
                VerticalAlign::Center,
                VerticalAlign::Bottom,
            ] {
                let mut frame = wysiwyg_test_frame(
                    1,
                    text,
                    200.0,
                    120.0,
                    base_style.clone(),
                    [5.0, 6.0, 7.0, 8.0],
                );
                if let ElementPayload::TextFrame { vertical_align, .. } = &mut frame.payload {
                    *vertical_align = valign;
                }
                let doc = wysiwyg_test_doc(vec![frame], vec![]);
                let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                assert_eq!(layout.lines.len(), 1, "short line for {valign:?}");
                let line = &layout.lines[0];
                let content_h = 120.0 - 5.0 - 7.0;
                let shift = match valign {
                    VerticalAlign::Top => 0.0,
                    VerticalAlign::Center => (content_h - line.height) * 0.5,
                    VerticalAlign::Bottom => content_h - line.height,
                };
                assert!(approx(line.y, 5.0 + shift, 0.01));
                assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
                let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
                let row = &galley.rows[0];
                // Rows use the rich line y relative to the content top; no second vertical shift.
                assert!(approx(row.rect.top(), line.y - 5.0, 0.01));
                assert!(approx(row.rect.top(), shift, 0.01));
                assert!(approx(row.rect.bottom(), line.y + line.height - 5.0, 0.01));
                assert!(approx(row.rect.left(), line.x - 8.0, 0.01));
                let cursor = galley.from_ccursor(egui::text::CCursor {
                    index: 0,
                    prefer_next_row: true,
                });
                assert_eq!(cursor.rcursor.row, 0);
                assert!(approx(
                    galley.pos_from_cursor(&cursor).min.y,
                    row.rect.top(),
                    0.01
                ));
                let click = galley.cursor_from_pos(row.rect.center().to_vec2());
                assert_eq!(click.rcursor.row, 0);
                if valign != VerticalAlign::Top {
                    // Content above a centered/bottom line clamps to the story start.
                    let above = galley.cursor_from_pos(egui::vec2(0.0, 0.0));
                    assert_eq!(above.rcursor.row, 0);
                    assert_eq!(above.ccursor.index, 0);
                }
            }
        });
    }

    #[test]
    fn wysiwyg_justified_rows_stretch_whitespace_and_match_rich_click_mapping() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                ..TextStyle::default()
            };
            let text = "Justified  text stretches every inter-word space on all but the final line of a paragraph while the last line stays natural.";
            let style = TextStyle {
                align: HorizontalAlign::Justified,
                ..base_style.clone()
            };
            let frame = wysiwyg_test_frame(1, text, 190.0, 240.0, style, [3.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(layout.lines.len() >= 2, "text should wrap");
            assert!(!layout.overflow);
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let (plans, starts) = wysiwyg_test_plans(text, &layout.lines);
            let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
            assert_eq!(galley.rows.len(), layout.lines.len());
            let families: std::collections::HashSet<String> = std::collections::HashSet::new();
            let natural_galley = |span: &RichSpan| {
                let (job, _) = rich_span_layout_job(span, 1.0, &families);
                ctx.fonts(|fonts| fonts.layout_job(job))
            };

            // Row boxes still match the rich line boxes; stretched lines fill the column.
            for (row, line) in galley.rows.iter().zip(&layout.lines) {
                assert!(approx(
                    row.rect.left(),
                    line.x - spec.padding()[3],
                    0.01
                ));
                assert!(approx(
                    row.rect.right(),
                    line.x + line.width - spec.padding()[3],
                    0.01
                ));
                assert!(approx(row.rect.top(), line.y - spec.padding()[0], 0.01));
                assert!(approx(
                    row.rect.bottom(),
                    line.y + line.height - spec.padding()[0],
                    0.01
                ));
            }

            // Find a single-space gap stretched on a non-final line; the final line must keep
            // natural whitespace widths.
            let mut stretched_gap: Option<(usize, usize)> = None;
            let mut stretched_wide_gap: Option<(usize, usize)> = None;
            for (line_index, line) in layout.lines.iter().enumerate() {
                for (span_index, span) in line.spans.iter().enumerate() {
                    if span.text.is_empty() || !span.text.chars().all(|ch| ch.is_whitespace()) {
                        continue;
                    }
                    let natural = natural_galley(span).size().x;
                    let stretched = span.width > natural + 0.05;
                    if line.is_last_in_paragraph {
                        assert!(
                            !stretched,
                            "the last line of a justified paragraph must keep natural whitespace"
                        );
                    } else if span.text == " " && stretched && stretched_gap.is_none() {
                        stretched_gap = Some((line_index, span_index));
                    } else if span.text.chars().count() > 1
                        && stretched
                        && stretched_wide_gap.is_none()
                    {
                        stretched_wide_gap = Some((line_index, span_index));
                    }
                }
            }
            let (line_index, span_index) = stretched_gap
                .expect("a stretched single-space gap on a non-final justified line");
            let line = &layout.lines[line_index];
            let span = &line.spans[span_index];
            let plan = &plans[line_index];
            let row = &galley.rows[line_index];
            assert!(approx(line.width, spec.content_width(), 0.01));
            let reference = natural_galley(span);
            let natural = reference.size().x;
            assert!(span.width > natural + 0.05);
            let mapped: Vec<(usize, usize)> = plan
                .glyphs
                .iter()
                .enumerate()
                .filter_map(|(gi, glyph)| match glyph {
                    WysiwygGlyphPlan::Span {
                        span_index: si,
                        char_index,
                        ..
                    } if *si == span_index => Some((gi, *char_index)),
                    _ => None,
                })
                .collect();
            assert_eq!(mapped.len(), 1, "single-space span maps to one raw glyph");
            let (glyph_index, char_index) = mapped[0];
            let reference_glyph = &reference.rows[0].glyphs[char_index];
            let scale = span.width / natural;
            let expected_x = (span.x - spec.padding()[3]) + reference_glyph.pos.x * scale;
            let expected_width = reference_glyph.size.x * scale;
            let glyph = &row.glyphs[glyph_index];
            assert!(approx(glyph.pos.x, expected_x, 0.02));
            assert!(approx(glyph.size.x, expected_width, 0.02));
            assert!(approx(glyph.pos.x, span.x - spec.padding()[3], 0.02));

            // A multi-character whitespace span is stretched by rescaling each natural prefix
            // advance, so its internal caret boundaries also match the rich span geometry.
            let (wide_line_index, wide_span_index) =
                stretched_wide_gap.expect("the double-space gap should stretch on a non-final line");
            let wide_line = &layout.lines[wide_line_index];
            let wide_span = &wide_line.spans[wide_span_index];
            let wide_plan = &plans[wide_line_index];
            let wide_row = &galley.rows[wide_line_index];
            let wide_reference = natural_galley(wide_span);
            let wide_natural = wide_reference.size().x;
            assert!(wide_span.width > wide_natural + 0.05);
            let wide_scale = wide_span.width / wide_natural;
            let wide_mapped: Vec<(usize, usize)> = wide_plan
                .glyphs
                .iter()
                .enumerate()
                .filter_map(|(gi, glyph)| match glyph {
                    WysiwygGlyphPlan::Span {
                        span_index,
                        char_index,
                        ..
                    } if *span_index == wide_span_index =>
                    {
                        Some((gi, *char_index))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(wide_mapped.len(), wide_span.text.chars().count());
            for (gi, ci) in wide_mapped {
                let reference_glyph = &wide_reference.rows[0].glyphs[ci];
                let glyph = &wide_row.glyphs[gi];
                assert!(approx(
                    glyph.pos.x,
                    (wide_span.x - spec.padding()[3]) + reference_glyph.pos.x * wide_scale,
                    0.02
                ));
                assert!(approx(
                    glyph.size.x,
                    reference_glyph.size.x * wide_scale,
                    0.02
                ));
            }

            // Raw caret/selection boundaries around the stretched space: left edge of the space
            // span and left edge of the next word (span.x + span.width).
            let raw_before = starts[line_index] + glyph_index;
            let raw_after = raw_before + 1;
            let before = galley.from_ccursor(egui::text::CCursor {
                index: raw_before,
                prefer_next_row: false,
            });
            let after = galley.from_ccursor(egui::text::CCursor {
                index: raw_after,
                prefer_next_row: false,
            });
            assert_eq!(
                (before.rcursor.row, before.rcursor.column),
                (line_index, glyph_index)
            );
            assert_eq!(
                (after.rcursor.row, after.rcursor.column),
                (line_index, glyph_index + 1)
            );
            let before_x = galley.pos_from_cursor(&before).center().x;
            let after_x = galley.pos_from_cursor(&after).center().x;
            assert!(approx(before_x, span.x - spec.padding()[3], 0.02));
            assert!(approx(
                after_x,
                span.x + span.width - spec.padding()[3],
                0.02
            ));
            assert!(approx(
                row.x_offset(glyph_index),
                span.x - spec.padding()[3],
                0.02
            ));
            assert!(approx(
                row.x_offset(glyph_index + 1),
                span.x + span.width - spec.padding()[3],
                0.02
            ));

            // Click thresholds inside the stretched gap agree with the rich caret mapping.
            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            let click_y = line.y + line.height * 0.5;
            for (fraction, expected_char) in [(0.25_f32, raw_before), (0.75_f32, raw_after)] {
                let click_frame_x = span.x + span.width * fraction;
                let byte = crate::rich_text::source_offset_at_point_with_source(
                    text,
                    &layout.lines,
                    click_frame_x,
                    click_y,
                    &measurer,
                )
                .expect("rich click mapping");
                assert!(text.is_char_boundary(byte));
                assert_eq!(
                    text[..byte].chars().count(),
                    expected_char,
                    "rich click at fraction {fraction}"
                );
                let local = egui::vec2(
                    click_frame_x - spec.padding()[3],
                    click_y - spec.padding()[0],
                );
                let click = galley.cursor_from_pos(local);
                assert_eq!(
                    click.ccursor.index, expected_char,
                    "editor click at fraction {fraction}"
                );
            }

            // The final line's whitespace glyphs keep the natural (un-stretched) span geometry.
            let last_index = layout
                .lines
                .iter()
                .rposition(|line| line.is_last_in_paragraph)
                .expect("last line of the paragraph");
            let last_line = &layout.lines[last_index];
            let last_plan = &plans[last_index];
            let last_row = &galley.rows[last_index];
            for (si, span) in last_line.spans.iter().enumerate() {
                if span.text.is_empty() || !span.text.chars().all(|ch| ch.is_whitespace()) {
                    continue;
                }
                let reference = natural_galley(span);
                assert!(span.width <= reference.size().x + 0.05);
                let mapped = last_plan.glyphs.iter().enumerate().find_map(|(gi, glyph)| {
                    match glyph {
                        WysiwygGlyphPlan::Span {
                            span_index,
                            char_index,
                            ..
                        } if *span_index == si => Some((gi, *char_index)),
                        _ => None,
                    }
                });
                if let Some((gi, ci)) = mapped {
                    let reference_glyph = &reference.rows[0].glyphs[ci];
                    let glyph = &last_row.glyphs[gi];
                    assert!(approx(
                        glyph.pos.x,
                        (span.x - spec.padding()[3]) + reference_glyph.pos.x,
                        0.02
                    ));
                    assert!(approx(glyph.size.x, reference_glyph.size.x, 0.02));
                }
            }
        });
    }

    #[test]
    fn wysiwyg_auto_shrink_uses_the_rich_fitted_font_size() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 28.0,
                ..TextStyle::default()
            };
            let text =
                "Auto shrink this paragraph so the fitted font is smaller than the requested size.";
            let style = TextStyle {
                auto_shrink_to_fit: true,
                ..base_style.clone()
            };
            let frame = wysiwyg_test_frame(1, text, 150.0, 70.0, style.clone(), [3.0; 4]);
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(
                layout.font_size < base_style.font_size,
                "expected auto-shrink, got fitted size {}",
                layout.font_size
            );
            assert!(layout.font_size >= 5.0);
            assert!(!layout.overflow, "test frame must fit after shrinking");
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let (plans, _) = wysiwyg_test_plans(text, &layout.lines);
            let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
            assert_eq!(galley.rows.len(), layout.lines.len());
            for (row, line) in galley.rows.iter().zip(&layout.lines) {
                assert!(approx(row.rect.left(), line.x - spec.padding()[3], 0.01));
                assert!(approx(
                    row.rect.right(),
                    line.x + line.width - spec.padding()[3],
                    0.01
                ));
                assert!(approx(row.rect.top(), line.y - spec.padding()[0], 0.01));
                assert!(approx(
                    row.rect.bottom(),
                    line.y + line.height - spec.padding()[0],
                    0.01
                ));
            }
            // Glyph metrics come from the fitted span styles (the same job as the underlay), not
            // from the requested base size.
            let families: std::collections::HashSet<String> = std::collections::HashSet::new();
            let line = &layout.lines[0];
            let plan = &plans[0];
            let (glyph_index, span_index, char_index) = plan
                .glyphs
                .iter()
                .enumerate()
                .find_map(|(gi, glyph)| match glyph {
                    WysiwygGlyphPlan::Span {
                        span_index,
                        char_index,
                        ..
                    } => Some((gi, *span_index, *char_index)),
                    _ => None,
                })
                .expect("visible glyph");
            let span = &line.spans[span_index];
            assert!(approx(span.style.font_size, layout.font_size, 0.001));
            let (job, _) = rich_span_layout_job(span, 1.0, &families);
            let reference = ctx.fonts(|fonts| fonts.layout_job(job));
            let reference_glyph = &reference.rows[0].glyphs[char_index];
            let glyph = &galley.rows[0].glyphs[glyph_index];
            assert!(approx(
                glyph.pos.x,
                span.x - spec.padding()[3] + reference_glyph.pos.x,
                0.02
            ));
            assert!(approx(
                glyph.pos.y,
                line.y - spec.padding()[0] + reference_glyph.pos.y,
                0.02
            ));
            assert!(approx(glyph.ascent, reference_glyph.ascent, 0.001));

            // If even the minimum auto-shrink size cannot fit, the layout still overflows and the
            // editor keeps the legacy fallback.
            let long = "word ".repeat(80);
            let tiny = wysiwyg_test_frame(2, &long, 40.0, 24.0, style, [2.0; 4]);
            let doc = wysiwyg_test_doc(vec![tiny], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            assert!(
                layout.overflow,
                "tiny frame should still overflow after auto-shrink"
            );
            assert!(!wysiwyg_layout_supported(&long, &layout.lines, &spec));
        });
    }

    #[test]
    fn wysiwyg_empty_story_galley_integrates_with_text_edit() {
        let ctx = egui::Context::default();
        let line_style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.25,
            align: HorizontalAlign::Center,
            ..TextStyle::default()
        };
        let mut frame = wysiwyg_test_frame(
            1,
            "",
            160.0,
            100.0,
            line_style.clone(),
            [4.0, 5.0, 6.0, 7.0],
        );
        if let ElementPayload::TextFrame { vertical_align, .. } = &mut frame.payload {
            *vertical_align = VerticalAlign::Center;
        }
        let doc = wysiwyg_test_doc(vec![frame], vec![]);
        let spec = {
            let mut spec_out: Option<FlowFrameSpec> = None;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                assert!(layout.lines.is_empty());
                spec_out = Some(spec);
            });
            spec_out.expect("flow spec")
        };
        let context = WysiwygEditorContext {
            spec: spec.clone(),
            chain_specs: Vec::new(),
            anchor_index: 0,
            auto_size: crate::model::TextAutoSize::Fixed,
            base_style: line_style.clone(),
            runs: Vec::new(),
            character_styles: Vec::new(),
            valid_font_families: std::collections::HashSet::new(),
            zoom: 1.0,
            run_indexed_text: String::new(),
            legacy_context: inline_editor_test_context(line_style, Vec::new(), Vec::new(), &[]),
        };
        let editor_id = egui::Id::new("wysiwyg_empty_editor_integration_test");
        let mut edit_text = String::new();
        let mut observed_rows = 0usize;
        let mut observed_cursor_row = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let mut state = egui::widgets::text_edit::TextEditState::default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor {
                    index: 0,
                    prefer_next_row: false,
                })));
            state.store(ctx, editor_id);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.memory_mut(|mem| mem.request_focus(editor_id));
                let mut layouter = |ui: &egui::Ui, string: &str, _wrap_width: f32| {
                    build_wysiwyg_editor_galley(ui, string, &context)
                        .expect("empty story still yields a caret row")
                };
                let output = egui::TextEdit::multiline(&mut edit_text)
                    .id(editor_id)
                    .layouter(&mut layouter)
                    .horizontal_align(egui::Align::LEFT)
                    .margin(egui::Vec2::ZERO)
                    .frame(false)
                    .desired_width(spec.content_width())
                    .show(ui);
                observed_rows = output.galley.rows.len();
                observed_cursor_row = output.cursor_range.map(|range| range.primary.rcursor.row);
                assert_eq!(output.galley.job.text, "");
            });
        });
        assert_eq!(observed_rows, 1, "empty story exposes one caret row");
        assert_eq!(
            observed_cursor_row,
            Some(0),
            "TextEdit must resolve the empty-story caret through the synthesized row"
        );
    }

    #[test]
    fn wysiwyg_auto_size_fit_height_follows_live_fitted_height() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let old_text = "One short line";
            let new_text = "This longer text wraps onto several lines so the fitted height grows";
            let mut frame =
                wysiwyg_test_frame(1, old_text, 120.0, 40.0, base_style.clone(), [3.0; 4]);
            if let ElementPayload::TextFrame {
                auto_size,
                vertical_align,
                first_line_indent_pt,
                ..
            } = &mut frame.payload
            {
                *auto_size = crate::model::TextAutoSize::FitHeight;
                *vertical_align = VerticalAlign::Center;
                *first_line_indent_pt = 8.0;
            }
            let mut doc = wysiwyg_test_doc(vec![frame], vec![]);
            let _ = wysiwyg_test_autosize(ctx, &mut doc);
            let old_height = doc.pages[0].elements[&1].height;
            let (old_layout, old_spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(wysiwyg_layout_supported(
                old_text,
                &old_layout.lines,
                &old_spec
            ));
            let context = wysiwyg_test_context(
                old_spec,
                crate::model::TextAutoSize::FitHeight,
                base_style.clone(),
                old_text,
            );

            // Authoritative geometry after typing: run the same auto-size pass on the new text.
            let mut new_doc = doc.clone();
            wysiwyg_test_set_frame_text(&mut new_doc, 1, new_text);
            let _ = wysiwyg_test_autosize(ctx, &mut new_doc);
            let new_frame = &new_doc.pages[0].elements[&1];
            assert!(
                new_frame.height > old_height + 0.01,
                "typing should grow a FitHeight frame"
            );
            assert!(
                approx(new_frame.width, 120.0, 0.001),
                "FitHeight keeps its width"
            );
            let (new_layout, new_spec) = wysiwyg_test_rich_layout(ctx, &new_doc, 1, 1.0);
            assert!(new_layout.lines.len() > old_layout.lines.len());
            assert!(wysiwyg_layout_supported(
                new_text,
                &new_layout.lines,
                &new_spec
            ));
            // The captured (old) height cannot contain the new layout; only live re-fitting makes
            // the edit frame valid without waiting for the next auto-size pass.
            assert!(!wysiwyg_layout_supported(
                new_text,
                &new_layout.lines,
                &context.spec
            ));
            egui::CentralPanel::default().show(ctx, |ui| {
                let galley = build_wysiwyg_editor_galley(ui, new_text, &context)
                    .expect("live FitHeight auto-size galley");
                assert_eq!(galley.rows.len(), new_layout.lines.len());
                for (row, line) in galley.rows.iter().zip(&new_layout.lines) {
                    assert!(approx(
                        row.rect.left(),
                        line.x - new_spec.padding()[3],
                        0.01
                    ));
                    assert!(approx(
                        row.rect.right(),
                        line.x + line.width - new_spec.padding()[3],
                        0.01
                    ));
                    assert!(approx(row.rect.top(), line.y - new_spec.padding()[0], 0.01));
                    assert!(approx(
                        row.rect.bottom(),
                        line.y + line.height - new_spec.padding()[0],
                        0.01
                    ));
                }
                let last_line = new_layout.lines.last().expect("new layout has lines");
                let cursor = galley.from_ccursor(egui::text::CCursor {
                    index: new_text.chars().count(),
                    prefer_next_row: false,
                });
                assert_eq!(cursor.rcursor.row, new_layout.lines.len() - 1);
                assert!(approx(
                    galley.pos_from_cursor(&cursor).min.y,
                    last_line.y - new_spec.padding()[0],
                    0.01
                ));
            });
        });
    }

    #[test]
    fn wysiwyg_auto_size_fit_both_reflows_and_expands_for_live_text() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                align: HorizontalAlign::Center,
                ..TextStyle::default()
            };
            let old_text = "Hi";
            let new_text = "First much longer line\nshort";
            for artistic in [false, true] {
                let mut frame =
                    wysiwyg_test_frame(1, old_text, 20.0, 20.0, base_style.clone(), [3.0; 4]);
                if let ElementPayload::TextFrame {
                    auto_size,
                    artistic: art,
                    vertical_align,
                    ..
                } = &mut frame.payload
                {
                    *auto_size = crate::model::TextAutoSize::FitBoth;
                    *art = artistic;
                    *vertical_align = VerticalAlign::Center;
                }
                let mut doc = wysiwyg_test_doc(vec![frame], vec![]);
                let _ = wysiwyg_test_autosize(ctx, &mut doc);
                let old_width = doc.pages[0].elements[&1].width;
                let (old_layout, old_spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                assert!(
                    wysiwyg_layout_supported(old_text, &old_layout.lines, &old_spec),
                    "artistic={artistic}"
                );
                let context = wysiwyg_test_context(
                    old_spec,
                    crate::model::TextAutoSize::FitBoth,
                    base_style.clone(),
                    old_text,
                );
                let mut new_doc = doc.clone();
                wysiwyg_test_set_frame_text(&mut new_doc, 1, new_text);
                let _ = wysiwyg_test_autosize(ctx, &mut new_doc);
                let new_frame = &new_doc.pages[0].elements[&1];
                assert!(
                    new_frame.width > old_width + 0.01,
                    "FitBoth should expand for the wider line (artistic={artistic})"
                );
                let (new_layout, new_spec) = wysiwyg_test_rich_layout(ctx, &new_doc, 1, 1.0);
                assert_eq!(new_layout.lines.len(), 2);
                assert!(
                    wysiwyg_layout_supported(new_text, &new_layout.lines, &new_spec),
                    "artistic={artistic}"
                );
                // The old narrow width cannot contain the new first line.
                assert!(!wysiwyg_layout_supported(
                    new_text,
                    &new_layout.lines,
                    &context.spec
                ));
                egui::CentralPanel::default().show(ctx, |ui| {
                    let galley = build_wysiwyg_editor_galley(ui, new_text, &context)
                        .expect("live FitBoth auto-size galley");
                    assert_eq!(galley.rows.len(), 2);
                    for (row, line) in galley.rows.iter().zip(&new_layout.lines) {
                        assert!(approx(
                            row.rect.left(),
                            line.x - new_spec.padding()[3],
                            0.01
                        ));
                        assert!(approx(
                            row.rect.right(),
                            line.x + line.width - new_spec.padding()[3],
                            0.01
                        ));
                        assert!(approx(row.rect.top(), line.y - new_spec.padding()[0], 0.01));
                        assert!(approx(
                            row.rect.bottom(),
                            line.y + line.height - new_spec.padding()[0],
                            0.01
                        ));
                    }
                    let second = &new_layout.lines[1];
                    assert!(
                        second.x > new_spec.padding()[3] + 1.0,
                        "center alignment should offset the shorter line in the expanded width"
                    );
                    assert!(approx(
                        galley.rows[1].rect.left(),
                        second.x - new_spec.padding()[3],
                        0.01
                    ));
                    let second_start = new_text.chars().count() - "short".chars().count();
                    let cursor = galley.from_ccursor(egui::text::CCursor {
                        index: second_start,
                        prefer_next_row: true,
                    });
                    assert_eq!(cursor.rcursor.row, 1);
                });
            }

            // Empty FitBoth frames auto-size to a base-line-height square content box and keep a
            // valid caret row.
            let mut empty = wysiwyg_test_frame(9, "", 20.0, 20.0, base_style.clone(), [3.0; 4]);
            if let ElementPayload::TextFrame {
                auto_size,
                vertical_align,
                ..
            } = &mut empty.payload
            {
                *auto_size = crate::model::TextAutoSize::FitBoth;
                *vertical_align = VerticalAlign::Center;
            }
            let mut doc = wysiwyg_test_doc(vec![empty], vec![]);
            let _ = wysiwyg_test_autosize(ctx, &mut doc);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 9, 1.0);
            assert!(layout.lines.is_empty());
            let line = crate::rich_text::empty_story_line(&base_style, &spec)
                .expect("empty FitBoth caret line");
            assert!(approx(line.height, 14.4, 0.01));
            assert!(wysiwyg_layout_supported(
                "",
                std::slice::from_ref(&line),
                &spec
            ));
            let _ = wysiwyg_test_galley(ctx, "", std::slice::from_ref(&line), &spec, 1.0);
        });
    }

    #[test]
    fn wysiwyg_artistic_no_wrap_fits_and_falls_back_when_lines_exceed_content() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                ..TextStyle::default()
            };
            let text = "No wrap line";
            let mut frame = wysiwyg_test_frame(1, text, 200.0, 60.0, base_style.clone(), [3.0; 4]);
            if let ElementPayload::TextFrame { artistic, .. } = &mut frame.payload {
                *artistic = true;
            }
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert_eq!(layout.lines.len(), 1);
            assert!(spec.no_wrap);
            assert!(wysiwyg_editor_static_eligible(
                doc.pages[0].elements.get(&1).unwrap(),
                1,
                true
            ));
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let galley = wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0);
            let row = &galley.rows[0];
            assert!(approx(
                row.rect.left(),
                layout.lines[0].x - spec.padding()[3],
                0.01
            ));
            assert!(approx(
                row.rect.right(),
                layout.lines[0].x + layout.lines[0].width - spec.padding()[3],
                0.01
            ));
            let click = galley.cursor_from_pos(row.rect.center().to_vec2());
            assert_eq!(click.rcursor.row, 0);
            assert!(click.ccursor.index <= text.chars().count());

            // Empty artistic frames still get a safe no-wrap caret line.
            let mut empty = wysiwyg_test_frame(2, "", 120.0, 80.0, base_style.clone(), [3.0; 4]);
            if let ElementPayload::TextFrame { artistic, .. } = &mut empty.payload {
                *artistic = true;
            }
            let doc = wysiwyg_test_doc(vec![empty], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            assert!(layout.lines.is_empty());
            let line = crate::rich_text::empty_story_line(&base_style, &spec)
                .expect("empty artistic caret line");
            assert!(wysiwyg_layout_supported(
                "",
                std::slice::from_ref(&line),
                &spec
            ));
            let _ = wysiwyg_test_galley(ctx, "", std::slice::from_ref(&line), &spec, 1.0);

            // A fixed artistic line wider than the content box is not representable -> fallback.
            let wide = "This artistic line is much wider than the narrow frame content box";
            let mut narrow = wysiwyg_test_frame(3, wide, 60.0, 60.0, base_style.clone(), [3.0; 4]);
            if let ElementPayload::TextFrame { artistic, .. } = &mut narrow.payload {
                *artistic = true;
            }
            let doc = wysiwyg_test_doc(vec![narrow], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 3, 1.0);
            assert!(layout.lines.iter().any(|line| {
                line.x + line.width > spec.padding()[3] + spec.content_width() + 0.05
            }));
            assert!(!wysiwyg_layout_supported(wide, &layout.lines, &spec));

            // Artistic FitHeight keeps the fixed width, so an over-wide line still falls back
            // even though the height auto-fits it.
            let mut fit_height =
                wysiwyg_test_frame(4, wide, 60.0, 20.0, base_style.clone(), [3.0; 4]);
            if let ElementPayload::TextFrame {
                auto_size,
                artistic,
                ..
            } = &mut fit_height.payload
            {
                *auto_size = crate::model::TextAutoSize::FitHeight;
                *artistic = true;
            }
            let mut doc = wysiwyg_test_doc(vec![fit_height], vec![]);
            let _ = wysiwyg_test_autosize(ctx, &mut doc);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 4, 1.0);
            assert!(wysiwyg_editor_static_eligible(
                doc.pages[0].elements.get(&4).unwrap(),
                1,
                true
            ));
            assert!(layout.lines.iter().any(|line| {
                line.x + line.width > spec.padding()[3] + spec.content_width() + 0.05
            }));
            assert!(!wysiwyg_layout_supported(wide, &layout.lines, &spec));
        });
    }

    #[test]
    fn wysiwyg_fit_both_first_line_indent_supported_and_hanging_indent_rejected() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                ..TextStyle::default()
            };
            let old_text = "Hi";
            let new_text = "First line\nsecond";
            let mut frame =
                wysiwyg_test_frame(1, old_text, 20.0, 20.0, base_style.clone(), [3.0; 4]);
            if let ElementPayload::TextFrame {
                auto_size,
                first_line_indent_pt,
                ..
            } = &mut frame.payload
            {
                *auto_size = crate::model::TextAutoSize::FitBoth;
                *first_line_indent_pt = 8.0;
            }
            let mut doc = wysiwyg_test_doc(vec![frame], vec![]);
            let _ = wysiwyg_test_autosize(ctx, &mut doc);
            let (old_layout, old_spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(wysiwyg_layout_supported(
                old_text,
                &old_layout.lines,
                &old_spec
            ));
            let context = wysiwyg_test_context(
                old_spec,
                crate::model::TextAutoSize::FitBoth,
                base_style.clone(),
                old_text,
            );
            let mut new_doc = doc.clone();
            wysiwyg_test_set_frame_text(&mut new_doc, 1, new_text);
            let _ = wysiwyg_test_autosize(ctx, &mut new_doc);
            let (new_layout, new_spec) = wysiwyg_test_rich_layout(ctx, &new_doc, 1, 1.0);
            assert_eq!(new_layout.lines.len(), 2);
            assert!(new_layout.lines[0].x > new_spec.padding()[3] + 1.0);
            assert!(wysiwyg_layout_supported(
                new_text,
                &new_layout.lines,
                &new_spec
            ));
            egui::CentralPanel::default().show(ctx, |ui| {
                let galley = build_wysiwyg_editor_galley(ui, new_text, &context)
                    .expect("live indented FitBoth galley");
                assert_eq!(galley.rows.len(), 2);
                for (row, line) in galley.rows.iter().zip(&new_layout.lines) {
                    assert!(approx(
                        row.rect.left(),
                        line.x - new_spec.padding()[3],
                        0.01
                    ));
                    assert!(approx(
                        row.rect.right(),
                        line.x + line.width - new_spec.padding()[3],
                        0.01
                    ));
                    assert!(approx(row.rect.top(), line.y - new_spec.padding()[0], 0.01));
                    assert!(approx(
                        row.rect.bottom(),
                        line.y + line.height - new_spec.padding()[0],
                        0.01
                    ));
                }
            });

            // A hanging first line that reaches into the left padding is still rejected.
            let hanging_text = "Hanging line\nsecond";
            let mut hanging = wysiwyg_test_frame(
                2,
                hanging_text,
                60.0,
                40.0,
                base_style.clone(),
                [3.0, 3.0, 3.0, 10.0],
            );
            if let ElementPayload::TextFrame {
                auto_size,
                first_line_indent_pt,
                ..
            } = &mut hanging.payload
            {
                *auto_size = crate::model::TextAutoSize::FitBoth;
                *first_line_indent_pt = -10.0;
            }
            let mut doc = wysiwyg_test_doc(vec![hanging], vec![]);
            let _ = wysiwyg_test_autosize(ctx, &mut doc);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 2, 1.0);
            assert!(layout.lines[0].x < spec.padding()[3]);
            assert!(!wysiwyg_layout_supported(
                hanging_text,
                &layout.lines,
                &spec
            ));
        });
    }

    #[test]
    fn wysiwyg_multicolumn_rows_pointer_and_navigation_follow_columns() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                ..TextStyle::default()
            };
            // Five explicit paragraphs, short enough to stay on one row, with a frame that holds
            // three rows per column: 3 rows in column 0 and 2 rows in column 1.
            let text = "alpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa";
            let frame = wysiwyg_test_multicolumn_frame(
                1,
                text,
                2,
                260.0,
                60.0,
                base_style.clone(),
                [4.0; 4],
                12.0,
            );
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            let lines = layout.lines;
            assert_eq!(
                lines.len(),
                5,
                "expected three rows in column 0 and two in column 1"
            );
            assert_eq!(lines.iter().filter(|line| line.column == 0).count(), 3);
            assert_eq!(lines.iter().filter(|line| line.column == 1).count(), 2);
            assert!(wysiwyg_layout_supported(text, &lines, &spec));
            let (plans, starts) = wysiwyg_test_plans(text, &lines);
            let galley = wysiwyg_test_galley(ctx, text, &lines, &spec, 1.0);
            assert_eq!(galley.rows.len(), plans.len());
            for (row, line) in galley.rows.iter().zip(&lines) {
                assert!(approx(row.rect.left(), line.x - spec.padding()[3], 0.01));
                assert!(approx(
                    row.rect.right(),
                    line.x + line.width - spec.padding()[3],
                    0.01
                ));
                assert!(approx(row.rect.top(), line.y - spec.padding()[0], 0.01));
                assert!(approx(
                    row.rect.bottom(),
                    line.y + line.height - spec.padding()[0],
                    0.01
                ));
            }

            let families: std::collections::HashSet<String> = std::collections::HashSet::new();
            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            // Clicking the left edge and the middle of every row must choose that row, even when
            // another column has a row at the same y.
            for (index, line) in lines.iter().enumerate() {
                let row_mid_y = line.y + line.height * 0.5;
                for x in [line.x + 0.05, line.x + line.width * 0.5] {
                    let point = egui::pos2(x, row_mid_y);
                    let cursor =
                        wysiwyg_multicolumn_pointer_cursor(&galley, text, &lines, point, &measurer)
                            .unwrap_or_else(|| panic!("row {index} point {point:?} must map"));
                    let mapped = galley.from_ccursor(cursor);
                    assert_eq!(
                        mapped.rcursor.row, index,
                        "row {index} in column {} must not map to another column's row",
                        line.column
                    );
                    if x <= line.x + 0.05 {
                        let expected = raw_byte_to_char_index(text, line.source_start);
                        assert_eq!(
                            cursor.index, expected,
                            "left edge of row {index} must map to its source start"
                        );
                    }
                }
            }

            // Clicking below the last row of the final column, at a y where earlier columns still
            // have text, resolves to the end of the final column rather than mid-story column 0.
            let last_col0_index = lines.iter().rposition(|line| line.column == 0).unwrap();
            let last_col1_index = lines.iter().rposition(|line| line.column == 1).unwrap();
            let col0_bottom = lines[last_col0_index].y + lines[last_col0_index].height;
            let col1_bottom = lines[last_col1_index].y + lines[last_col1_index].height;
            assert!(col0_bottom > col1_bottom + 1.0);
            let x = spec.padding()[3]
                + spec.column_width()
                + spec.column_gutter()
                + spec.column_width() * 0.5;
            let y = (col0_bottom + col1_bottom) * 0.5;
            let column_end = wysiwyg_multicolumn_pointer_cursor(
                &galley,
                text,
                &lines,
                egui::pos2(x, y),
                &measurer,
            )
            .expect("click below the final column");
            assert_eq!(galley.from_ccursor(column_end).rcursor.row, last_col1_index);
            let expected_byte =
                crate::rich_text::source_offset_at_point_with_source(text, &lines, x, y, &measurer)
                    .expect("rich mapper resolves the final column");
            assert_eq!(
                column_end.index,
                raw_byte_to_char_index(text, expected_byte)
            );

            // A click below every column resolves to the true end of the story.
            let max_bottom = lines
                .iter()
                .map(|line| line.y + line.height)
                .fold(f32::NEG_INFINITY, f32::max);
            let story_end = wysiwyg_multicolumn_pointer_cursor(
                &galley,
                text,
                &lines,
                egui::pos2(spec.padding()[3] + 5.0, max_bottom + 5.0),
                &measurer,
            )
            .expect("click below all text");
            assert_eq!(galley.from_ccursor(story_end).rcursor.row, lines.len() - 1);
            assert_eq!(story_end.index, text.chars().count());

            // Up/Down preserve the caret's x relative to its column and cross column boundaries
            // through the first/last row of the adjacent column.
            let first_col1_index = lines.iter().position(|line| line.column == 1).unwrap();
            assert_eq!(last_col0_index + 1, first_col1_index);
            let cursor_for = |row_index: usize, relative_x: f32| -> egui::text::CCursor {
                let row = &galley.rows[row_index];
                let column = lines[row_index].column;
                let x = wysiwyg_column_left(column, &spec, 1.0) + relative_x;
                let caret = row.char_at(x).min(row.char_count_excluding_newline());
                egui::text::CCursor {
                    index: starts[row_index] + caret,
                    prefer_next_row: caret == 0,
                }
            };
            let boundary_rel = 0.25
                * galley.rows[last_col0_index]
                    .rect
                    .width()
                    .min(galley.rows[first_col1_index].rect.width());
            assert!(boundary_rel > 0.0);
            let down_source = cursor_for(last_col0_index, boundary_rel);
            let down_source_x = galley
                .pos_from_cursor(&galley.from_ccursor(down_source))
                .center()
                .x
                - wysiwyg_column_left(0, &spec, 1.0);
            let down = wysiwyg_vertical_cursor(
                &galley,
                &lines,
                &spec,
                1.0,
                down_source,
                WysiwygVerticalMove::Down,
            );
            let down_cursor = galley.from_ccursor(down);
            assert_eq!(down_cursor.rcursor.row, first_col1_index);
            let expected_down_column = galley.rows[first_col1_index]
                .char_at(wysiwyg_column_left(1, &spec, 1.0) + down_source_x)
                .min(galley.rows[first_col1_index].char_count_excluding_newline());
            assert_eq!(down_cursor.rcursor.column, expected_down_column);

            let up_source = cursor_for(first_col1_index, boundary_rel);
            let up_source_x = galley
                .pos_from_cursor(&galley.from_ccursor(up_source))
                .center()
                .x
                - wysiwyg_column_left(1, &spec, 1.0);
            let up = wysiwyg_vertical_cursor(
                &galley,
                &lines,
                &spec,
                1.0,
                up_source,
                WysiwygVerticalMove::Up,
            );
            let up_cursor = galley.from_ccursor(up);
            assert_eq!(up_cursor.rcursor.row, last_col0_index);
            let expected_up_column = galley.rows[last_col0_index]
                .char_at(wysiwyg_column_left(0, &spec, 1.0) + up_source_x)
                .min(galley.rows[last_col0_index].char_count_excluding_newline());
            assert_eq!(up_cursor.rcursor.column, expected_up_column);

            let second_col1_index = first_col1_index + 1;
            assert_eq!(lines[second_col1_index].column, 1);
            let column_rel = 0.25
                * galley.rows[first_col1_index]
                    .rect
                    .width()
                    .min(galley.rows[second_col1_index].rect.width());
            let within_column = wysiwyg_vertical_cursor(
                &galley,
                &lines,
                &spec,
                1.0,
                cursor_for(first_col1_index, column_rel),
                WysiwygVerticalMove::Down,
            );
            assert_eq!(
                galley.from_ccursor(within_column).rcursor.row,
                second_col1_index
            );

            let row0_width = galley.rows[0].rect.width();
            let top = wysiwyg_vertical_cursor(
                &galley,
                &lines,
                &spec,
                1.0,
                cursor_for(0, row0_width * 0.5),
                WysiwygVerticalMove::Up,
            );
            assert_eq!(top.index, 0);
            assert_eq!(galley.from_ccursor(top).rcursor.row, 0);

            let last_row_index = galley.rows.len() - 1;
            let bottom = wysiwyg_vertical_cursor(
                &galley,
                &lines,
                &spec,
                1.0,
                cursor_for(
                    last_row_index,
                    galley.rows[last_row_index].rect.width() * 0.5,
                ),
                WysiwygVerticalMove::Down,
            );
            assert_eq!(bottom.index, text.chars().count());
            assert_eq!(galley.from_ccursor(bottom).rcursor.row, last_row_index);

            // Home/End stay on the visual row; Ctrl+Home/End jump to story bounds. Shift keeps the
            // existing selection anchor.
            let row = first_col1_index;
            let glyphs = galley.rows[row].char_count_excluding_newline();
            let interior_column = (glyphs / 2).min(glyphs.saturating_sub(1));
            let interior = egui::text::CCursor {
                index: starts[row] + interior_column,
                prefer_next_row: interior_column == 0,
            };
            let one = egui::text::CCursorRange::one(interior);
            let home = wysiwyg_multicolumn_key_range(
                &galley,
                &lines,
                &spec,
                1.0,
                one,
                egui::Key::Home,
                egui::Modifiers::default(),
            )
            .expect("Home is owned by the multi-column layer");
            assert_eq!(
                home.primary,
                egui::text::CCursor {
                    index: starts[row],
                    prefer_next_row: true
                }
            );
            assert_eq!(home.secondary, home.primary);
            let end = wysiwyg_multicolumn_key_range(
                &galley,
                &lines,
                &spec,
                1.0,
                one,
                egui::Key::End,
                egui::Modifiers::default(),
            )
            .expect("End is owned by the multi-column layer");
            assert_eq!(
                end.primary,
                egui::text::CCursor {
                    index: starts[row] + glyphs,
                    prefer_next_row: false
                }
            );
            let ctrl = egui::Modifiers {
                ctrl: true,
                ..egui::Modifiers::default()
            };
            let ctrl_home = wysiwyg_multicolumn_key_range(
                &galley,
                &lines,
                &spec,
                1.0,
                one,
                egui::Key::Home,
                ctrl,
            )
            .expect("Ctrl+Home");
            assert_eq!(ctrl_home.primary, galley.begin().ccursor);
            let ctrl_end = wysiwyg_multicolumn_key_range(
                &galley,
                &lines,
                &spec,
                1.0,
                one,
                egui::Key::End,
                ctrl,
            )
            .expect("Ctrl+End");
            assert_eq!(ctrl_end.primary, galley.end().ccursor);

            let anchor = egui::text::CCursor {
                index: starts[0],
                prefer_next_row: true,
            };
            let selection = egui::text::CCursorRange {
                primary: interior,
                secondary: anchor,
            };
            let shift = egui::Modifiers {
                shift: true,
                ..egui::Modifiers::default()
            };
            let shifted_down = wysiwyg_multicolumn_key_range(
                &galley,
                &lines,
                &spec,
                1.0,
                selection,
                egui::Key::ArrowDown,
                shift,
            )
            .expect("Shift+Down");
            let plain_down = wysiwyg_multicolumn_key_range(
                &galley,
                &lines,
                &spec,
                1.0,
                one,
                egui::Key::ArrowDown,
                egui::Modifiers::default(),
            )
            .expect("Down");
            assert_eq!(shifted_down.secondary, anchor);
            assert_eq!(shifted_down.primary, plain_down.primary);
            let ctrl_shift = egui::Modifiers {
                ctrl: true,
                shift: true,
                ..egui::Modifiers::default()
            };
            let shifted_end = wysiwyg_multicolumn_key_range(
                &galley,
                &lines,
                &spec,
                1.0,
                selection,
                egui::Key::End,
                ctrl_shift,
            )
            .expect("Ctrl+Shift+End");
            assert_eq!(shifted_end.primary, galley.end().ccursor);
            assert_eq!(shifted_end.secondary, anchor);
        });
    }

    #[test]
    fn wysiwyg_empty_multicolumn_story_builds_the_caret_in_the_first_column() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.25,
                ..TextStyle::default()
            };
            let frame = wysiwyg_test_multicolumn_frame(
                1,
                "",
                2,
                200.0,
                80.0,
                base_style.clone(),
                [4.0, 5.0, 6.0, 7.0],
                10.0,
            );
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert!(layout.lines.is_empty());
            let context = wysiwyg_test_context(
                spec.clone(),
                crate::model::TextAutoSize::Fixed,
                base_style,
                "",
            );
            egui::CentralPanel::default().show(ctx, |ui| {
                let geometry = build_wysiwyg_editor_geometry(ui, "", &context)
                    .expect("empty multi-column geometry");
                assert_eq!(geometry.lines.len(), 1);
                assert_eq!(geometry.lines[0].column, 0);
                assert!(approx(geometry.lines[0].x, spec.padding()[3], 0.01));
                assert_eq!(geometry.galley.rows.len(), 1);
                assert!(approx(geometry.galley.rows[0].rect.left(), 0.0, 0.01));
                let families: std::collections::HashSet<String> = std::collections::HashSet::new();
                let measurer = EguiRichTextMeasurer {
                    ctx,
                    valid_font_families: &families,
                    zoom: 1.0,
                };
                let cursor = wysiwyg_multicolumn_pointer_cursor(
                    &geometry.galley,
                    "",
                    &geometry.lines,
                    egui::pos2(spec.padding()[3] + 2.0, spec.padding()[0] + 2.0),
                    &measurer,
                )
                .expect("empty multi-column pointer mapping");
                assert_eq!(cursor.index, 0);
                assert_eq!(geometry.galley.from_ccursor(cursor).rcursor.row, 0);
            });
        });
    }

    #[test]
    fn wysiwyg_multicolumn_text_edit_resolves_seeded_cursor_and_selection_rows() {
        let ctx = egui::Context::default();
        let base_style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.2,
            ..TextStyle::default()
        };
        let text = "alpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa";
        let frame = wysiwyg_test_multicolumn_frame(
            1,
            text,
            2,
            260.0,
            60.0,
            base_style.clone(),
            [4.0; 4],
            12.0,
        );
        let doc = wysiwyg_test_doc(vec![frame], vec![]);
        let (lines, spec) = {
            let mut lines: Vec<RichLine> = Vec::new();
            let mut spec_out: Option<FlowFrameSpec> = None;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                lines = layout.lines.clone();
                spec_out = Some(spec);
            });
            (lines, spec_out.expect("flow spec"))
        };
        assert_eq!(lines.iter().filter(|line| line.column == 1).count(), 2);
        let (_plans, starts) = wysiwyg_test_plans(text, &lines);
        let target_row = lines.iter().position(|line| line.column == 1).unwrap();
        let context = wysiwyg_test_context(
            spec.clone(),
            crate::model::TextAutoSize::Fixed,
            base_style,
            text,
        );
        let editor_id = egui::Id::new("wysiwyg_multicolumn_editor_test");
        let mut edit_text = text.to_string();
        let mut observed = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let mut state = egui::widgets::text_edit::TextEditState::default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange {
                primary: egui::text::CCursor {
                    index: starts[target_row],
                    prefer_next_row: true,
                },
                secondary: egui::text::CCursor {
                    index: starts[0],
                    prefer_next_row: true,
                },
            }));
            state.store(ctx, editor_id);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.memory_mut(|mem| mem.request_focus(editor_id));
                let mut layouter = |ui: &egui::Ui, string: &str, _wrap_width: f32| {
                    build_wysiwyg_editor_galley(ui, string, &context)
                        .expect("multi-column live string maps onto the rich layout")
                };
                let output = egui::TextEdit::multiline(&mut edit_text)
                    .id(editor_id)
                    .layouter(&mut layouter)
                    .horizontal_align(egui::Align::LEFT)
                    .margin(egui::Vec2::ZERO)
                    .frame(false)
                    .desired_width(spec.content_width())
                    .show(ui);
                observed = output.cursor_range.map(|range| {
                    (
                        range.primary.rcursor.row,
                        range.secondary.rcursor.row,
                        output.galley.rows.len(),
                    )
                });
                assert_eq!(output.galley.job.text, text);
            });
        });
        assert_eq!(
            observed,
            Some((target_row, 0, lines.len())),
            "TextEdit must resolve both ends of a cross-column selection through the custom rows"
        );
    }

    #[test]
    fn wysiwyg_multicolumn_fit_height_live_geometry_uses_both_columns() {
        let ctx = egui::Context::default();
        let text = "alpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa";
        let base_style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.2,
            ..TextStyle::default()
        };
        let mut frame = wysiwyg_test_multicolumn_frame(
            1,
            text,
            2,
            200.0,
            20.0,
            base_style.clone(),
            [4.0; 4],
            10.0,
        );
        if let ElementPayload::TextFrame { auto_size, .. } = &mut frame.payload {
            *auto_size = crate::model::TextAutoSize::FitHeight;
        }
        let mut doc = wysiwyg_test_doc(vec![frame], vec![]);
        let before = doc.pages[0].elements[&1].height;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let _ = wysiwyg_test_autosize(ctx, &mut doc);
        });
        let after = doc.pages[0].elements[&1].height;
        assert!(after > before + 1.0, "FitHeight must grow the frame");

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            assert_eq!(layout.lines.len(), 5);
            assert!(layout.lines.iter().any(|line| line.column == 0));
            assert!(layout.lines.iter().any(|line| line.column == 1));
            assert!(wysiwyg_layout_supported(text, &layout.lines, &spec));
            let context = wysiwyg_test_context(
                spec.clone(),
                crate::model::TextAutoSize::FitHeight,
                base_style,
                text,
            );
            egui::CentralPanel::default().show(ctx, |ui| {
                let geometry = build_wysiwyg_editor_geometry(ui, text, &context)
                    .expect("live FitHeight multi-column geometry");
                assert_eq!(geometry.lines.len(), layout.lines.len());
                assert!(geometry.lines.iter().any(|line| line.column == 1));
                assert!(approx(geometry.spec.height, spec.height, 0.01));
                assert_eq!(geometry.galley.rows.len(), geometry.lines.len());
            });
        });
    }

    #[test]
    fn wysiwyg_multicolumn_overlay_blocks_native_text_edit_hover() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::pos2(50.0, 40.0), egui::vec2(140.0, 70.0));
        let pointer_pos = rect.center();
        let screen_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let area_id = egui::Id::new("wysiwyg_multicolumn_overlay_hover_area");
        let overlay_id = egui::Id::new("wysiwyg_multicolumn_overlay_hover_widget");
        let editor_id = egui::Id::new("wysiwyg_multicolumn_overlay_hover_editor");
        let mut text = "alpha beta\ngamma delta".to_string();
        let mut overlay_hovered = false;
        let mut text_hovered = false;
        let mut text_rect = egui::Rect::NOTHING;
        for _ in 0..2 {
            let mut input = egui::RawInput {
                screen_rect: Some(screen_rect),
                ..egui::RawInput::default()
            };
            input.events.push(egui::Event::PointerMoved(pointer_pos));
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let overlay_response = egui::Area::new(area_id)
                        .order(egui::Order::Middle)
                        .fixed_pos(rect.min)
                        .movable(false)
                        .show(ctx, |ui| {
                            ui.interact(
                                rect,
                                overlay_id,
                                egui::Sense {
                                    click: true,
                                    drag: true,
                                    focusable: false,
                                },
                            )
                        })
                        .inner;
                    let text_response = ui.put(
                        rect,
                        egui::TextEdit::multiline(&mut text)
                            .id(editor_id)
                            .frame(false)
                            .desired_width(rect.width()),
                    );
                    overlay_hovered = overlay_response.hovered();
                    text_hovered = text_response.hovered();
                    text_rect = text_response.rect;
                });
                let screen = ctx.screen_rect();
                egui::Area::new(egui::Id::new("overlay_hover_test_modal_backdrop"))
                    .order(egui::Order::Middle)
                    .fixed_pos(screen.min)
                    .interactable(false)
                    .show(ctx, |_ui| {});
            });
        }
        assert!(
            text_rect.contains(pointer_pos),
            "the pointer must be over the TextEdit so only the overlay explains the miss"
        );
        assert!(
            overlay_hovered,
            "the foreground overlay must receive the pointer hit"
        );
        assert!(
            !text_hovered,
            "the TextEdit must not be hovered while the interactive overlay owns the editor"
        );
    }

    #[test]
    fn wysiwyg_multicolumn_pointer_mapping_handles_wrapped_text_whitespace_and_soft_hyphens() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let base_style = TextStyle {
                font_size: 12.0,
                line_height_factor: 1.2,
                ..TextStyle::default()
            };
            let phrase = "alpha  beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega super\u{ad}califragilistic";
            let text = format!("{phrase} {phrase} {phrase}");
            let frame = wysiwyg_test_multicolumn_frame(
                1,
                &text,
                2,
                260.0,
                220.0,
                base_style,
                [4.0; 4],
                10.0,
            );
            let doc = wysiwyg_test_doc(vec![frame], vec![]);
            let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
            let lines = layout.lines;
            assert!(
                lines.iter().any(|line| line.column == 1),
                "wrapped text must flow into the second column"
            );
            assert!(wysiwyg_layout_supported(&text, &lines, &spec));
            let galley = wysiwyg_test_galley(ctx, &text, &lines, &spec, 1.0);
            let families: std::collections::HashSet<String> = std::collections::HashSet::new();
            let measurer = EguiRichTextMeasurer {
                ctx,
                valid_font_families: &families,
                zoom: 1.0,
            };
            for (index, line) in lines.iter().enumerate() {
                let y = line.y + line.height * 0.5;
                for x in [line.x + 0.05, line.x + line.width * 0.5] {
                    let cursor = wysiwyg_multicolumn_pointer_cursor(
                        &galley,
                        &text,
                        &lines,
                        egui::pos2(x, y),
                        &measurer,
                    )
                    .unwrap_or_else(|| {
                        panic!("wrapped row {index} at ({x}, {y}) must map onto its source row")
                    });
                    assert_eq!(galley.from_ccursor(cursor).rcursor.row, index);
                }
            }
        });
    }

    #[test]
    fn wysiwyg_multicolumn_initial_focus_survives_overlay_and_accepts_typing() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let base_style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.2,
            ..TextStyle::default()
        };
        let text = "alpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa";
        let frame = wysiwyg_test_multicolumn_frame(
            1,
            text,
            2,
            260.0,
            60.0,
            base_style.clone(),
            [4.0; 4],
            12.0,
        );
        let doc = wysiwyg_test_doc(vec![frame], vec![]);
        let spec = {
            let mut spec_out: Option<FlowFrameSpec> = None;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                let (_layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                spec_out = Some(spec);
            });
            assert_accesskit_focus_is_valid(&output);
            spec_out.expect("flow spec")
        };
        let context = wysiwyg_test_context(
            spec.clone(),
            crate::model::TextAutoSize::Fixed,
            base_style,
            text,
        );
        let editor_id = egui::Id::new("wysiwyg_multicolumn_focus_editor");
        let area_id = egui::Id::new("wysiwyg_multicolumn_focus_area");
        let overlay_id = egui::Id::new("wysiwyg_multicolumn_focus_overlay");
        let rect = egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(260.0, 80.0));
        let screen_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let pointer_pos = rect.center();
        // Warm up the canvas widget and then start editing with a real single click on it, as
        // the canvas's clicked() handler does at the end of its frame.
        let mut click_started_editing = false;
        for click_frame in 0..2 {
            let mut input = egui::RawInput {
                screen_rect: Some(screen_rect),
                ..egui::RawInput::default()
            };
            input.events.push(egui::Event::PointerMoved(pointer_pos));
            if click_frame == 1 {
                input.events.push(egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                });
                input.events.push(egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                });
            }
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (canvas_response, _painter) =
                        ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
                    if click_frame == 1 && canvas_response.clicked() {
                        click_started_editing = true;
                    }
                });
                let screen = ctx.screen_rect();
                egui::Area::new(egui::Id::new("focus_test_modal_backdrop"))
                    .order(egui::Order::Middle)
                    .fixed_pos(screen.min)
                    .interactable(false)
                    .show(ctx, |_ui| {});
            });
            assert_accesskit_focus_is_valid(&output);
        }
        assert!(
            click_started_editing,
            "the simulated canvas single click must start editing"
        );
        let mut edit_text = text.to_string();
        let mut observed: Vec<(bool, bool, bool)> = Vec::new();
        let mut texts: Vec<String> = Vec::new();
        let mut claimed_pointer = false;
        for frame_index in 0..4 {
            let should_focus = frame_index == 0;
            let mut input = egui::RawInput {
                screen_rect: Some(screen_rect),
                ..egui::RawInput::default()
            };
            input.events.push(egui::Event::PointerMoved(pointer_pos));
            if frame_index == 0 {
                // Also exercise a keystroke arriving in the editor's very first frame.
                input.events.push(egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                });
                input.events.push(egui::Event::Text("A".to_string()));
                input.events.push(egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                });
            }
            if frame_index == 2 {
                input.events.push(egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                });
                input.events.push(egui::Event::Text("X".to_string()));
                input.events.push(egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::default(),
                });
            }
            if frame_index == 3 {
                input.events.push(egui::Event::Text("Y".to_string()));
            }
            let output = ctx.run(input, |ctx| {
                if should_focus {
                    let mut state = egui::widgets::text_edit::TextEditState::default();
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor {
                            index: 0,
                            prefer_next_row: false,
                        })));
                    state.store(ctx, editor_id);
                    ctx.memory_mut(|mem| mem.request_focus(editor_id));
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    let _canvas =
                        ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
                    let overlay_response = egui::Area::new(area_id)
                        .order(egui::Order::Middle)
                        .fixed_pos(rect.min)
                        .movable(false)
                        .show(ctx, |ui| {
                            ui.interact(
                                rect,
                                overlay_id,
                                egui::Sense {
                                    click: true,
                                    drag: true,
                                    focusable: false,
                                },
                            )
                        })
                        .inner;
                    let pointer_claim = wysiwyg_multicolumn_pointer_claim(
                        ui,
                        editor_id,
                        &overlay_response,
                        rect,
                        should_focus,
                    );
                    if pointer_claim.pointer_handled && pointer_claim.suppress_text_edit_pointer {
                        claimed_pointer = true;
                    }
                    let mut child_ui = ui.child_ui(rect, egui::Layout::top_down(egui::Align::LEFT));
                    child_ui.set_clip_rect(rect);
                    let mut layouter = |ui: &egui::Ui, string: &str, _wrap_width: f32| {
                        build_wysiwyg_editor_galley(ui, string, &context)
                            .expect("multi-column galley")
                    };
                    let output = with_text_edit_pointer_suppressed(
                        ui,
                        pointer_claim.suppress_text_edit_pointer,
                        || {
                            egui::TextEdit::multiline(&mut edit_text)
                                .id(editor_id)
                                .layouter(&mut layouter)
                                .horizontal_align(egui::Align::LEFT)
                                .margin(egui::Vec2::ZERO)
                                .frame(false)
                                .desired_width(spec.content_width())
                                .lock_focus(true)
                                .show(&mut child_ui)
                        },
                    );
                    if should_focus {
                        output.response.request_focus();
                    }
                    observed.push((
                        output.response.has_focus(),
                        output.cursor_range.is_some(),
                        ctx.memory(|mem| mem.has_focus(editor_id)),
                    ));
                    texts.push(edit_text.clone());
                });
                let screen = ctx.screen_rect();
                egui::Area::new(egui::Id::new("focus_test_modal_backdrop"))
                    .order(egui::Order::Middle)
                    .fixed_pos(screen.min)
                    .interactable(false)
                    .show(ctx, |_ui| {});
            });
            assert_accesskit_focus_is_valid(&output);
        }
        assert!(
            claimed_pointer,
            "a press on the overlay must be claimed and suppress TextEdit's pointer handling"
        );
        assert!(
            observed.iter().all(|&(response, cursor, memory)| response && cursor && memory),
            "focused TextEdit with a caret must persist across the initial overlay frames: {observed:?}"
        );
        assert_eq!(
            texts,
            vec![
                "Aalpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa".to_string(),
                "Aalpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa".to_string(),
                "AXalpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa".to_string(),
                "AXYalpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa".to_string(),
            ],
            "typing on the first editor frame and on an overlay-press frame must be inserted"
        );
    }

    #[test]
    fn wysiwyg_multicolumn_overlay_click_moves_caret_in_the_clicked_column() {
        let ctx = egui::Context::default();
        let base_style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.2,
            ..TextStyle::default()
        };
        let text = "alpha beta\ngamma delta\nepsilon zeta\neta theta\niota kappa";
        let frame = wysiwyg_test_multicolumn_frame(
            1,
            text,
            2,
            260.0,
            60.0,
            base_style.clone(),
            [4.0; 4],
            12.0,
        );
        let doc = wysiwyg_test_doc(vec![frame], vec![]);
        let (lines, spec, galley) = {
            let mut lines: Vec<RichLine> = Vec::new();
            let mut spec_out: Option<FlowFrameSpec> = None;
            let mut galley_out = None;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                let (layout, spec) = wysiwyg_test_rich_layout(ctx, &doc, 1, 1.0);
                galley_out = Some(wysiwyg_test_galley(ctx, text, &layout.lines, &spec, 1.0));
                lines = layout.lines;
                spec_out = Some(spec);
            });
            (
                lines,
                spec_out.expect("flow spec"),
                galley_out.expect("editor galley"),
            )
        };
        let first_col1_index = lines.iter().position(|line| line.column == 1).unwrap();
        assert_eq!(lines.iter().filter(|line| line.column == 1).count(), 2);
        let geometry = WysiwygLiveGeometry {
            spec: spec.clone(),
            lines: lines.clone(),
            galley,
            frame_specs: Vec::new(),
            frame_lines: Vec::new(),
            anchor_index: 0,
        };
        let context = wysiwyg_test_context(
            spec.clone(),
            crate::model::TextAutoSize::Fixed,
            base_style,
            text,
        );
        let frame_rect =
            egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(260.0, 120.0));
        let target_line = &lines[first_col1_index];
        let frame_point = egui::pos2(
            target_line.x + target_line.width * 0.5,
            target_line.y + target_line.height * 0.5,
        );
        let pointer_pos = egui::pos2(
            frame_rect.left() + frame_point.x,
            frame_rect.top() + frame_point.y,
        );
        let area_id = egui::Id::new("wysiwyg_multicolumn_click_area");
        let overlay_id = egui::Id::new("wysiwyg_multicolumn_click_overlay");
        let mut state = egui::widgets::text_edit::TextEditState::default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor {
                index: 0,
                prefer_next_row: false,
            })));
        let mut observed = None;
        for frame_index in 0..3 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 300.0),
                )),
                ..egui::RawInput::default()
            };
            input.events.push(egui::Event::PointerMoved(pointer_pos));
            if frame_index == 2 {
                input.events.push(egui::Event::PointerButton {
                    pos: pointer_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                });
            }
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let overlay_response = egui::Area::new(area_id)
                        .order(egui::Order::Middle)
                        .fixed_pos(frame_rect.min)
                        .movable(false)
                        .show(ctx, |ui| {
                            ui.interact(
                                frame_rect,
                                overlay_id,
                                egui::Sense {
                                    click: true,
                                    drag: true,
                                    focusable: false,
                                },
                            )
                        })
                        .inner;
                    if frame_index == 2 {
                        wysiwyg_multicolumn_apply_pointer(
                            ui,
                            &overlay_response,
                            &mut state,
                            text,
                            frame_rect,
                            &context,
                            &geometry,
                        );
                        let families: std::collections::HashSet<String> =
                            std::collections::HashSet::new();
                        let measurer = EguiRichTextMeasurer {
                            ctx,
                            valid_font_families: &families,
                            zoom: 1.0,
                        };
                        let expected = wysiwyg_multicolumn_pointer_cursor(
                            &geometry.galley,
                            text,
                            &geometry.lines,
                            frame_point,
                            &measurer,
                        )
                        .expect("pointer maps onto a column row");
                        observed = state
                            .cursor
                            .char_range()
                            .map(|range| (range.primary, expected));
                    }
                });
            });
        }
        let (primary, expected) = observed.expect("the overlay press must set the caret");
        assert_eq!(
            primary.index, expected.index,
            "clicking the second column must place the caret at the rich-mapped offset"
        );
        assert_eq!(
            geometry.galley.from_ccursor(primary).rcursor.row,
            first_col1_index,
            "the caret must land on the clicked second-column row"
        );
        assert_eq!(
            state.cursor.char_range().unwrap().secondary,
            primary,
            "a plain click must collapse any selection"
        );
    }

    #[test]
    fn inline_text_editor_focus_is_deferred_until_the_accesskit_node_exists() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let edit_id: ElementId = 4242;
        let editor_id = egui::Id::new("pending_accesskit_focus_editor");
        let mut text = "alpha".to_string();

        // This is the click frame that starts editing. The editor widget is not rendered yet, so
        // only a pending focus marker may be set. Requesting focus here would make egui publish an
        // AccessKit focus id that is absent from this frame's node set.
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            mark_pending_inline_text_editor_focus(ctx, edit_id);
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("no editor yet");
            });
        });
        assert!(
            output.platform_output.accesskit_update.is_some(),
            "AccessKit must be generating updates for this regression test"
        );
        assert_accesskit_focus_is_valid(&output);

        // The editor frame sees the marker, requests focus before showing the widget (so its
        // AccessKit node is part of the same update), and the editor takes focus. The marker stays
        // armed until a later frame boundary confirms the focus actually stuck.
        let mut pending_at_start = false;
        let mut focused = false;
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            pending_at_start = pending_inline_text_editor_focus(ctx, edit_id);
            if pending_at_start {
                ctx.memory_mut(|mem| mem.request_focus(editor_id));
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                let response = ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .id(editor_id)
                        .frame(false)
                        .desired_width(100.0),
                );
                focused = response.has_focus();
            });
        });
        assert!(pending_at_start, "the queued focus marker must be seen");
        assert!(
            focused,
            "the editor must own focus in the frame it is shown"
        );
        assert_accesskit_focus_is_valid(&output);

        // Once the next frame starts with the editor still focused, the retry marker is retired;
        // normal frames do not keep requesting focus.
        let mut pending_again = false;
        let mut cleared = false;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            pending_again = pending_inline_text_editor_focus(ctx, edit_id);
            if pending_again && ctx.memory(|mem| mem.has_focus(editor_id)) {
                clear_pending_inline_text_editor_focus(ctx, edit_id);
                cleared = true;
            }
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .id(editor_id)
                        .frame(false)
                        .desired_width(100.0),
                );
            });
        });
        assert!(
            pending_again,
            "focus confirmation is observed a frame later"
        );
        assert!(cleared, "retained focus must retire the marker");
        assert!(
            !pending_inline_text_editor_focus(&ctx, edit_id),
            "queued focus must be cleared after confirmation"
        );
    }

    fn primary_click_events(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            },
        ]
    }

    struct RealAppHarness {
        ctx: egui::Context,
        app: OxidePublisherApp,
        screen_rect: egui::Rect,
        time: f64,
    }

    impl RealAppHarness {
        fn new(columns: usize) -> Self {
            Self::create(columns, true)
        }

        fn new_without_accesskit(columns: usize) -> Self {
            Self::create(columns, false)
        }

        fn from_doc(doc: crate::model::PublisherDocument, accesskit: bool) -> Self {
            let ctx = egui::Context::default();
            if accesskit {
                ctx.enable_accesskit();
            }
            let mut app = OxidePublisherApp::new_with_ctx(&ctx);
            app.show_recovery_prompt = false;
            app.tabs[0].doc = doc.clone();
            app.doc = doc;
            app.first_frame_fit = true;
            let mut harness = Self {
                ctx,
                app,
                screen_rect: egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 1000.0),
                ),
                time: 0.0,
            };
            for _ in 0..5 {
                if !harness.app.first_frame_fit {
                    break;
                }
                harness.run(Vec::new());
            }
            assert!(
                !harness.app.first_frame_fit,
                "viewport must settle before clicking"
            );
            harness
        }

        fn create(columns: usize, accesskit: bool) -> Self {
            let ctx = egui::Context::default();
            if accesskit {
                ctx.enable_accesskit();
            }
            let mut app = OxidePublisherApp::new_with_ctx(&ctx);
            app.show_recovery_prompt = false;
            let text = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi \
                        omicron pi rho sigma tau upsilon phi chi psi omega. The quick brown fox \
                        jumps over the lazy dog. "
                .repeat(3);
            let mut frame = wysiwyg_test_multicolumn_frame(
                1,
                &text,
                columns,
                400.0,
                260.0,
                TextStyle::default(),
                [2.0; 4],
                18.0,
            );
            frame.x = 100.0;
            frame.y = 100.0;
            if let crate::model::ElementPayload::TextFrame { runs, .. } = &mut frame.payload {
                // Force the rich/flow path so multi-column frames use the WYSIWYG interaction layer.
                runs.push(crate::model::TextStyleRun {
                    start: 0,
                    end: 5,
                    style_id: 1,
                });
            }
            let doc = wysiwyg_test_doc(
                vec![frame],
                vec![crate::model::DocumentCharacterStyle {
                    id: 1,
                    name: "Strong".to_string(),
                    overrides: crate::model::CharacterStyleOverrides {
                        bold: Some(true),
                        ..Default::default()
                    },
                }],
            );
            app.tabs[0].doc = doc.clone();
            app.doc = doc;
            app.first_frame_fit = true;
            let mut harness = Self {
                ctx,
                app,
                screen_rect: egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 1000.0),
                ),
                time: 0.0,
            };
            for _ in 0..5 {
                if !harness.app.first_frame_fit {
                    break;
                }
                harness.run(Vec::new());
            }
            assert!(
                !harness.app.first_frame_fit,
                "viewport must settle before clicking"
            );
            harness
        }

        fn run(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let Self {
                ctx,
                app,
                screen_rect,
                time,
            } = self;
            *time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(*screen_rect),
                focused: true,
                events,
                time: Some(*time),
                ..egui::RawInput::default()
            };
            let output = ctx.run(input, |ctx| app.update_ui(ctx));
            assert_accesskit_focus_is_valid(&output);
            output
        }

        fn text_frame_click_point(&self) -> egui::Pos2 {
            self.frame_click_point(1)
        }

        fn frame_click_point(&self, id: ElementId) -> egui::Pos2 {
            let columns = match &self.app.doc.pages[self.app.doc.active_page_idx]
                .elements
                .get(&id)
                .expect("text frame")
                .payload
            {
                crate::model::ElementPayload::TextFrame { columns, .. } => *columns,
                _ => panic!("fixture element must be a text frame"),
            };
            self.frame_column_click_point(id, columns.saturating_sub(1), 0.4)
        }

        fn frame_column_click_point(
            &self,
            id: ElementId,
            column: usize,
            y_fraction: f32,
        ) -> egui::Pos2 {
            let elem = self.app.doc.pages[self.app.doc.active_page_idx]
                .elements
                .get(&id)
                .expect("text frame");
            let crate::model::ElementPayload::TextFrame {
                columns,
                column_gutter_pt,
                padding_pt,
                ..
            } = &elem.payload
            else {
                panic!("fixture element must be a text frame");
            };
            let content_w = elem.width - padding_pt[1] - padding_pt[3];
            let column_w = if *columns > 1 {
                (content_w - column_gutter_pt * (*columns - 1) as f32) / *columns as f32
            } else {
                content_w
            };
            let content_h = elem.height - padding_pt[0] - padding_pt[2];
            let column = column.min((*columns).saturating_sub(1));
            let doc_pos = egui::pos2(
                elem.x
                    + padding_pt[3]
                    + column as f32 * (column_w + column_gutter_pt)
                    + column_w * 0.5,
                elem.y + padding_pt[0] + content_h * y_fraction,
            );
            self.app.viewport.doc_to_screen(doc_pos)
        }

        fn text(&self) -> String {
            match &self.app.doc.pages[self.app.doc.active_page_idx]
                .elements
                .get(&1)
                .expect("text frame")
                .payload
            {
                crate::model::ElementPayload::TextFrame { text, .. } => text.clone(),
                _ => panic!("fixture element must be a text frame"),
            }
        }
    }

    #[test]
    fn real_app_inline_editing_accepts_typing_after_single_and_double_clicks() {
        // Q does not occur in the fixture text.
        let cases = [
            (1, false, false),
            (1, true, false),
            (1, true, true),
            (2, false, false),
            (2, true, false),
            (2, true, true),
        ];
        for (columns, double_click, settle_between_clicks) in cases {
            let mut harness = RealAppHarness::new(columns);
            let target = harness.text_frame_click_point();
            harness.run(vec![egui::Event::PointerMoved(target)]);
            harness.run(primary_click_events(target));
            assert!(
                harness.app.editing_text_id.is_some(),
                "single click must start editing (columns={columns})"
            );
            if double_click {
                if settle_between_clicks {
                    harness.run(Vec::new());
                }
                harness.run(primary_click_events(target));
            }
            harness.run(vec![egui::Event::Text("Q".to_string())]);
            let after = harness.text();
            assert!(
                after.contains('Q'),
                "typing must reach the editor (columns={columns}, double_click={double_click}, settle_between_clicks={settle_between_clicks})"
            );
            assert!(
                harness.ctx.wants_keyboard_input(),
                "the editor must keep keyboard focus (columns={columns}, double_click={double_click}, settle_between_clicks={settle_between_clicks})"
            );
            assert!(
                harness.app.editing_text_id.is_some(),
                "editing must remain active (columns={columns}, double_click={double_click}, settle_between_clicks={settle_between_clicks})"
            );
        }
    }

    #[test]
    fn real_app_inline_editor_retries_focus_after_the_first_request_is_lost() {
        let mut harness = RealAppHarness::new_without_accesskit(2);
        let target = harness.text_frame_click_point();
        harness.run(vec![egui::Event::PointerMoved(target)]);
        harness.run(primary_click_events(target));
        // First editor frame: focus is requested and acquired, but the marker intentionally stays
        // armed until the next frame boundary confirms it.
        harness.run(Vec::new());
        let editor_id = harness
            .ctx
            .memory(|mem| mem.focused())
            .expect("editor must have focus after its first frame");
        assert!(
            pending_inline_text_editor_focus(&harness.ctx, 1),
            "the retry marker must remain armed until focus is confirmed"
        );

        // Simulate a same-frame focus transition undoing the first request before it is observed
        // at the next frame boundary. AccessKit is disabled here because the thief has no widget
        // node; the AccessKit-valid focus handoff is covered by the other tests.
        harness
            .ctx
            .memory_mut(|mem| mem.request_focus(egui::Id::new("inline_focus_thief")));
        harness.run(Vec::new());
        assert_eq!(
            harness.ctx.memory(|mem| mem.focused()),
            Some(editor_id),
            "the editor must retry focus while the marker is armed"
        );
        assert!(pending_inline_text_editor_focus(&harness.ctx, 1));

        // A frame that starts with the editor focused confirms and retires the marker.
        harness.run(Vec::new());
        assert!(!pending_inline_text_editor_focus(&harness.ctx, 1));

        harness.run(vec![egui::Event::Text("Q".to_string())]);
        assert!(
            harness.text().contains('Q'),
            "typing must work after the focus retry"
        );
        assert!(harness.app.editing_text_id.is_some());
    }

    #[test]
    fn real_app_threaded_editing_accepts_clicks_in_head_and_continuation() {
        for anchor_id in [1, 2] {
            let (doc, _style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
            let mut harness = RealAppHarness::from_doc(doc, true);
            let target = harness.frame_click_point(anchor_id);
            harness.run(vec![egui::Event::PointerMoved(target)]);
            harness.run(primary_click_events(target));
            harness.run(Vec::new());
            assert_eq!(
                harness.app.editing_text_id,
                Some(1),
                "threaded editing must target the story head"
            );
            assert_eq!(
                harness.app.text_edit_frame_id,
                Some(anchor_id),
                "the clicked frame must host the inline editor"
            );
            harness.run(vec![egui::Event::Text("Q".to_string())]);
            assert!(
                harness.text().contains('Q'),
                "typing must reach the editor when anchored in frame {anchor_id}"
            );
            assert_eq!(harness.app.editing_text_id, Some(1));
        }
    }

    #[test]
    fn real_app_threaded_typing_redistributes_rows_and_follows_the_caret_frame() {
        let style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut head = wysiwyg_test_frame(1, "", 180.0, 80.0, style.clone(), [4.0; 4]);
        let mut continuation = wysiwyg_test_frame(2, "", 180.0, 200.0, style.clone(), [4.0; 4]);
        head.x = 50.0;
        head.y = 50.0;
        continuation.x = 260.0;
        continuation.y = 50.0;
        link_wysiwyg_test_frames(&mut head, &mut continuation);
        let doc = wysiwyg_test_doc(vec![head, continuation], vec![]);
        let mut harness = RealAppHarness::from_doc(doc, true);
        let target = harness.frame_click_point(1);
        harness.run(vec![egui::Event::PointerMoved(target)]);
        harness.run(primary_click_events(target));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(1));

        let typed = "x".repeat(180);
        harness.run(vec![egui::Event::Text(typed.clone())]);
        assert_eq!(
            harness.text(),
            typed,
            "typing must edit the story head even when rows span multiple frames"
        );
        // The caret is now beyond the head frame's capacity. Resolving the next frame moves the
        // editor anchor to the continuation while preserving the single story edit session.
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(
            harness.app.text_edit_frame_id,
            Some(2),
            "the editor must follow the caret into the continuation frame"
        );
        harness.run(vec![egui::Event::Text("Z".to_string())]);
        assert!(
            harness.text().ends_with('Z'),
            "typing must keep working after the anchor switches frames"
        );
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(2));
        // The active page did not change; anchor following stays on the head's page for same-page
        // threads.
        assert_eq!(harness.app.doc.active_page_idx, 0);
    }

    #[test]
    fn real_app_thread_continuation_double_click_survives_context_strip_layout_shift() {
        let (doc, _style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let mut harness = RealAppHarness::from_doc(doc, true);
        let screen_target = {
            let frame = &harness.app.doc.pages[0].elements[&2];
            harness
                .app
                .viewport
                .doc_to_screen(egui::pos2(frame.x + frame.width * 0.5, frame.y + 12.0))
        };
        let expected_doc = harness.app.viewport.screen_to_doc(screen_target);
        harness.run(vec![egui::Event::PointerMoved(screen_target)]);
        harness.run(primary_click_events(screen_target));
        let origin_after_first_click = harness.app.viewport.canvas_origin;
        harness.run(primary_click_events(screen_target));
        let origin_after_second_click = harness.app.viewport.canvas_origin;
        harness.run(Vec::new());
        assert_ne!(
            origin_after_first_click, origin_after_second_click,
            "fixture must exercise a context-strip height change after the first click"
        );
        assert_eq!(
            harness.app.editing_text_id,
            Some(1),
            "the second click of the double-click must not end the edit"
        );
        assert_eq!(harness.app.text_edit_frame_id, Some(2));
        assert!(harness.ctx.wants_keyboard_input());
        let mapped_after = harness.app.viewport.screen_to_doc(screen_target);
        assert!(
            (mapped_after - expected_doc).length() < 0.01_f32,
            "the document under the pointer must stay fixed across the layout change"
        );
        harness.run(vec![egui::Event::Text("w".to_string())]);
        assert!(
            harness.text().contains('w'),
            "typing must reach the continuation editor after the layout change"
        );
        assert_eq!(harness.app.editing_text_id, Some(1));
    }

    #[test]
    fn wysiwyg_thread_geometry_refits_rows_when_the_string_changes() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let (doc, style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let scope = crate::text_story::StoryScope::new(&doc);
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("thread chain layout");
        let long_context = wysiwyg_test_thread_context(
            chain_layout.specs.clone(),
            0,
            style.clone(),
            WYSIWYG_THREAD_TEXT,
        );
        let short_text = "alpha beta";
        let short_context =
            wysiwyg_test_thread_context(chain_layout.specs.clone(), 0, style.clone(), short_text);
        let mut short_geometry = None;
        let mut long_geometry = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                short_geometry = build_wysiwyg_editor_geometry(ui, short_text, &short_context);
                long_geometry =
                    build_wysiwyg_editor_geometry(ui, WYSIWYG_THREAD_TEXT, &long_context);
            });
        });
        let short_geometry = short_geometry.expect("short live geometry");
        let long_geometry = long_geometry.expect("long live geometry");
        assert_eq!(short_geometry.galley.job.text, short_text);
        assert_eq!(long_geometry.galley.job.text, WYSIWYG_THREAD_TEXT);
        assert!(
            short_geometry.galley.rows.len() < long_geometry.galley.rows.len(),
            "typing must change how rows are distributed across the chain"
        );
        let head_content_height = chain_layout.specs[0].content_height();
        assert!(short_geometry
            .galley
            .rows
            .iter()
            .all(|row| row.rect.min.y < head_content_height));
        assert!(long_geometry
            .galley
            .rows
            .iter()
            .any(|row| row.rect.min.y >= head_content_height));
    }

    #[test]
    fn wysiwyg_thread_empty_story_and_empty_continuation_keep_caret_rows() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let families = std::collections::HashSet::new();

        let (doc, style) = wysiwyg_test_two_frame_thread("");
        let scope = crate::text_story::StoryScope::new(&doc);
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("empty thread layout");
        assert!(chain_layout
            .layouts
            .iter()
            .all(|layout| layout.lines.is_empty() && !layout.overflow));
        let frame_lines =
            wysiwyg_thread_frame_lines("", &chain_layout.specs, &chain_layout.layouts, 0, &style)
                .expect("empty thread must still map a caret row");
        assert_eq!(frame_lines[0].len(), 1);
        assert!(frame_lines[0][0].spans.is_empty());
        assert!(frame_lines[1].is_empty());
        let plan =
            build_wysiwyg_thread_plan(&scope, 1, 1, 0, &measurer).expect("empty thread plan");
        assert_eq!(plan.underlay.lines, frame_lines[0]);
        assert_eq!(plan.underlay.frame_index, 0);

        let context = wysiwyg_test_thread_context(chain_layout.specs, 0, style.clone(), "");
        let mut geometry = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                geometry = build_wysiwyg_editor_geometry(ui, "", &context);
            });
        });
        let geometry = geometry.expect("empty thread live geometry");
        assert_eq!(geometry.galley.rows.len(), 1);
        assert_eq!(geometry.galley.job.text, "");
        assert_eq!(geometry.lines, frame_lines[0]);

        // A continuation frame may legitimately hold no rows while all text still fits in the head.
        let short_text = "alpha beta";
        let (short_doc, short_style) = wysiwyg_test_two_frame_thread(short_text);
        let short_scope = crate::text_story::StoryScope::new(&short_doc);
        let short_layout = short_scope
            .layout_chain(0, 1, &measurer)
            .expect("short thread layout");
        assert!(!short_layout.layouts[0].lines.is_empty());
        assert!(short_layout.layouts[1].lines.is_empty());
        assert!(short_layout.layouts.iter().all(|layout| !layout.overflow));
        let short_lines = wysiwyg_thread_frame_lines(
            short_text,
            &short_layout.specs,
            &short_layout.layouts,
            0,
            &short_style,
        )
        .expect("short thread mapping");
        assert!(!short_lines[0].is_empty());
        assert!(short_lines[1].is_empty());
        let short_plan =
            build_wysiwyg_thread_plan(&short_scope, 1, 1, 0, &measurer).expect("short thread plan");
        assert_eq!(short_plan.underlay.lines, short_lines[0]);
    }

    #[test]
    fn wysiwyg_thread_static_eligibility_is_narrow() {
        assert!(wysiwyg_test_thread_eligible_after(&|_| {}));
        assert!(
            wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { columns, .. } = &mut doc.pages[0]
                    .elements
                    .get_mut(&2)
                    .expect("continuation")
                    .payload
                {
                    *columns = 2;
                }
            }),
            "threaded multi-column must use the WYSIWYG editor"
        );
        assert!(
            !wysiwyg_test_thread_eligible_after(&|doc| {
                doc.pages[0]
                    .elements
                    .get_mut(&2)
                    .expect("continuation")
                    .rotation_deg = 15.0;
            }),
            "rotated thread frames remain fallback"
        );
        assert!(
            wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { auto_size, .. } = &mut doc.pages[0]
                    .elements
                    .get_mut(&2)
                    .expect("continuation")
                    .payload
                {
                    *auto_size = crate::model::TextAutoSize::FitHeight;
                }
            }),
            "the chain ignores stored auto-size, so FitHeight remains eligible"
        );
        assert!(
            wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { auto_size, .. } = &mut doc.pages[0]
                    .elements
                    .get_mut(&2)
                    .expect("continuation")
                    .payload
                {
                    *auto_size = crate::model::TextAutoSize::FitBoth;
                }
            }),
            "the chain ignores stored auto-size, so FitBoth remains eligible"
        );
        assert!(
            !wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { columns, .. } = &mut doc.pages[0]
                    .elements
                    .get_mut(&2)
                    .expect("continuation")
                    .payload
                {
                    *columns = 0;
                }
            }),
            "zero columns remain fallback"
        );
        assert!(
            !wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { columns, .. } = &mut doc.pages[0]
                    .elements
                    .get_mut(&2)
                    .expect("continuation")
                    .payload
                {
                    *columns = crate::rich_text::MAX_RICH_COLUMNS + 1;
                }
            }),
            "out-of-range column counts remain fallback"
        );
        assert!(
            !wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame {
                    first_line_indent_pt,
                    ..
                } = &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
                {
                    *first_line_indent_pt = -4.0;
                }
            }),
            "negative hanging indent remains fallback"
        );
        assert!(
            !wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { text, .. } =
                    &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
                {
                    *text = "Page {#page}".to_string();
                }
            }),
            "token stories remain fallback"
        );
        assert!(
            wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { text, .. } =
                    &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
                {
                    *text = "tab\there".to_string();
                }
            }),
            "tab stories must use the WYSIWYG editor"
        );
        assert!(
            !wysiwyg_test_thread_eligible_after(&|doc| {
                if let ElementPayload::TextFrame { text, .. } =
                    &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
                {
                    *text = "Add a heading".to_string();
                }
            }),
            "placeholder hints remain fallback"
        );
        assert!(
            !wysiwyg_test_thread_eligible_after(&|doc| {
                doc.pages[0]
                    .elements
                    .get_mut(&2)
                    .expect("continuation")
                    .width = 0.0;
            }),
            "zero-width thread frames remain fallback"
        );

        // Cross-page chains are still eligible: page following is explicitly not automatic, so
        // the active-page anchor behavior is preserved rather than changed by the WYSIWYG path.
        let (mut doc, _) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let continuation = doc.pages[0].elements.remove(&2).expect("continuation");
        doc.pages
            .push(crate::model::DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1].elements.insert(2, continuation);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert_eq!(head, 1);
        assert_eq!(chain, vec![1, 2]);
        assert!(wysiwyg_thread_static_eligible(&scope, 1, &chain));
    }

    #[test]
    fn wysiwyg_thread_overflow_falls_back_to_the_legacy_editor() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let (mut doc, style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        doc.pages[0]
            .elements
            .get_mut(&2)
            .expect("continuation")
            .height = 10.0;
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert_eq!(head, 1);
        assert!(wysiwyg_thread_static_eligible(&scope, head, &chain));
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("overflow thread layout");
        assert!(
            chain_layout.layouts.iter().any(|layout| layout.overflow),
            "the test story must overflow the tiny continuation"
        );
        assert!(wysiwyg_thread_frame_lines(
            WYSIWYG_THREAD_TEXT,
            &chain_layout.specs,
            &chain_layout.layouts,
            0,
            &style,
        )
        .is_none());
        assert!(build_wysiwyg_thread_plan(&scope, 1, 1, 0, &measurer).is_none());
    }

    #[test]
    fn real_app_cross_page_thread_typing_stays_on_the_active_page() {
        let style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut head = wysiwyg_test_frame(1, "", 180.0, 80.0, style.clone(), [4.0; 4]);
        let mut continuation = wysiwyg_test_frame(2, "", 180.0, 200.0, style.clone(), [4.0; 4]);
        head.x = 50.0;
        head.y = 50.0;
        continuation.x = 50.0;
        continuation.y = 50.0;
        link_wysiwyg_test_frames(&mut head, &mut continuation);
        let mut doc = wysiwyg_test_doc(vec![head, continuation], vec![]);
        let continuation = doc.pages[0].elements.remove(&2).expect("continuation");
        doc.pages
            .push(crate::model::DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1].elements.insert(2, continuation);
        let mut harness = RealAppHarness::from_doc(doc, true);
        let target = harness.frame_click_point(1);
        harness.run(vec![egui::Event::PointerMoved(target)]);
        harness.run(primary_click_events(target));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(1));

        let typed = "y".repeat(180);
        harness.run(vec![egui::Event::Text(typed.clone())]);
        assert_eq!(harness.text(), typed);
        harness.run(Vec::new());
        assert_eq!(
            harness.app.doc.active_page_idx, 0,
            "typing into an off-page continuation must not navigate away from the head page"
        );
        assert_eq!(harness.app.text_edit_frame_id, Some(1));
        assert_eq!(harness.app.editing_text_id, Some(1));
        // Confirm the story really did spill onto page 2; the editor staying on page 1 is the
        // existing cross-page anchor behavior, not a missing layout row.
        let scope = crate::text_story::StoryScope::new(&harness.app.doc);
        let measurer = EguiRichTextMeasurer {
            ctx: &harness.ctx,
            valid_font_families: &harness.app.valid_font_families,
            zoom: harness.app.viewport.zoom,
        };
        let continuation_layout = scope
            .layout_frame(harness.app.doc.active_page_idx, 2, &measurer)
            .expect("off-page continuation layout");
        assert!(
            !continuation_layout.lines.is_empty(),
            "the typed story must flow onto the continuation page"
        );
    }

    #[test]
    fn real_app_clicking_an_off_page_continuation_edits_on_the_head_page() {
        let (mut doc, _style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let continuation = doc.pages[0].elements.remove(&2).expect("continuation");
        doc.pages
            .push(crate::model::DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1].elements.insert(2, continuation);
        doc.active_page_idx = 1;
        let mut harness = RealAppHarness::from_doc(doc, true);
        let target = harness.frame_click_point(2);
        harness.run(vec![egui::Event::PointerMoved(target)]);
        harness.run(primary_click_events(target));
        harness.run(Vec::new());
        assert_eq!(
            harness.app.doc.active_page_idx, 0,
            "editing a cross-page continuation must open on the story head's page"
        );
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(1));
        harness.run(vec![egui::Event::Text("Q".to_string())]);
        assert!(harness.text().contains('Q'));
        assert_eq!(harness.app.editing_text_id, Some(1));
    }

    #[test]
    fn property_commit_does_not_cancel_a_just_started_text_edit() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.editing_text_id = Some(1);
        app.just_started_text_edit = true;
        app.clear_editing_text_for_property_change();
        assert_eq!(
            app.editing_text_id,
            Some(1),
            "a property commit from the edit-start frame must not cancel the edit"
        );
        app.just_started_text_edit = false;
        app.clear_editing_text_for_property_change();
        assert_eq!(app.editing_text_id, None);
    }

    #[test]
    fn wysiwyg_thread_rows_cover_the_story_across_frames() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let (doc, style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert_eq!(head, 1);
        assert_eq!(chain, vec![1, 2]);
        assert!(wysiwyg_thread_static_eligible(&scope, 1, &chain));

        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("thread chain layout");
        assert_eq!(chain_layout.chain, chain);
        assert_eq!(chain_layout.specs.len(), 2);
        assert_eq!(chain_layout.layouts.len(), 2);
        assert!(
            chain_layout.layouts.iter().all(|layout| !layout.overflow),
            "the test story must fit completely for the WYSIWYG path"
        );
        assert!(!chain_layout.layouts[0].lines.is_empty());
        assert!(
            !chain_layout.layouts[1].lines.is_empty(),
            "the test story must spill into the continuation frame"
        );

        let frame_lines = wysiwyg_thread_frame_lines(
            WYSIWYG_THREAD_TEXT,
            &chain_layout.specs,
            &chain_layout.layouts,
            0,
            &style,
        )
        .expect("thread rows must map losslessly");
        let combined: Vec<RichLine> = frame_lines
            .iter()
            .flat_map(|lines| lines.iter().cloned())
            .collect();
        let plans = plan_wysiwyg_rows(WYSIWYG_THREAD_TEXT, &combined).expect("row plan");
        assert_eq!(plans_rebuild_text(&plans), WYSIWYG_THREAD_TEXT);
        assert_eq!(plans.len(), frame_lines.iter().map(Vec::len).sum::<usize>());

        // Every raw code point appears exactly once: hidden glyphs cover dropped whitespace/soft
        // hyphens, painted glyphs cover visible characters, and implicit row newlines cover the
        // paragraph breaks. Synthetic hyphenation glyphs are not raw characters and are not in
        // `glyphs`.
        let glyphs: usize = plans.iter().map(|plan| plan.glyphs.len()).sum();
        let newlines: usize = plans.iter().filter(|plan| plan.ends_with_newline).count();
        assert_eq!(glyphs + newlines, WYSIWYG_THREAD_TEXT.chars().count());
    }

    #[test]
    fn wysiwyg_thread_plan_selects_anchor_underlay_and_all_chain_specs() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let (doc, style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let scope = crate::text_story::StoryScope::new(&doc);
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("thread chain layout");
        let frame_lines = wysiwyg_thread_frame_lines(
            WYSIWYG_THREAD_TEXT,
            &chain_layout.specs,
            &chain_layout.layouts,
            0,
            &style,
        )
        .expect("thread rows");

        let head_plan = build_wysiwyg_thread_plan(&scope, 1, 1, 0, &measurer)
            .expect("head-anchored thread plan");
        assert_eq!(head_plan.chain_specs, chain_layout.specs);
        assert_eq!(head_plan.anchor_index, 0);
        assert_eq!(head_plan.spec, chain_layout.specs[0]);
        assert_eq!(head_plan.underlay.frame_index, 0);
        assert_eq!(head_plan.underlay.lines, frame_lines[0]);
        assert_eq!(head_plan.raw_text, WYSIWYG_THREAD_TEXT);

        let continuation_plan = build_wysiwyg_thread_plan(&scope, 1, 2, 0, &measurer)
            .expect("continuation-anchored thread plan");
        assert_eq!(continuation_plan.chain_specs, chain_layout.specs);
        assert_eq!(continuation_plan.anchor_index, 1);
        assert_eq!(continuation_plan.spec, chain_layout.specs[1]);
        assert_eq!(continuation_plan.underlay.frame_index, 1);
        assert_eq!(continuation_plan.underlay.lines, frame_lines[1]);
        assert!(continuation_plan.underlay.is_continuation);
    }

    #[test]
    fn wysiwyg_thread_rows_cover_a_three_frame_chain_and_middle_anchor() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let text = format!("{WYSIWYG_THREAD_TEXT} {WYSIWYG_THREAD_TEXT}");
        let mut head = wysiwyg_test_frame(1, &text, 180.0, 40.0, style.clone(), [4.0; 4]);
        let mut middle = wysiwyg_test_frame(2, "", 180.0, 40.0, style.clone(), [4.0; 4]);
        let mut tail = wysiwyg_test_frame(3, "", 180.0, 80.0, style.clone(), [4.0; 4]);
        head.x = 50.0;
        head.y = 50.0;
        middle.x = 260.0;
        middle.y = 50.0;
        tail.x = 470.0;
        tail.y = 50.0;
        link_wysiwyg_test_frames(&mut head, &mut middle);
        link_wysiwyg_test_frames(&mut middle, &mut tail);
        let doc = wysiwyg_test_doc(vec![head, middle, tail], vec![]);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head_id, chain) = scope.chain(1);
        assert_eq!(head_id, 1);
        assert_eq!(chain, vec![1, 2, 3]);
        assert!(wysiwyg_thread_static_eligible(&scope, 1, &chain));
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("three-frame thread layout");
        assert_eq!(chain_layout.specs.len(), 3);
        assert!(chain_layout.layouts.iter().all(|layout| !layout.overflow));
        assert!(
            chain_layout
                .layouts
                .iter()
                .all(|layout| !layout.lines.is_empty()),
            "the test story must use all three frames"
        );
        let frame_lines = wysiwyg_thread_frame_lines(
            &text,
            &chain_layout.specs,
            &chain_layout.layouts,
            1,
            &style,
        )
        .expect("three-frame row mapping");
        let combined: Vec<RichLine> = frame_lines
            .iter()
            .flat_map(|lines| lines.iter().cloned())
            .collect();
        let plans = plan_wysiwyg_rows(&text, &combined).expect("three-frame row plan");
        assert_eq!(plans_rebuild_text(&plans), text);
        let glyphs: usize = plans.iter().map(|plan| plan.glyphs.len()).sum();
        let newlines: usize = plans.iter().filter(|plan| plan.ends_with_newline).count();
        assert_eq!(glyphs + newlines, text.chars().count());

        let middle_plan = build_wysiwyg_thread_plan(&scope, 1, 2, 0, &measurer)
            .expect("middle-anchored thread plan");
        assert_eq!(middle_plan.chain_specs.len(), 3);
        assert_eq!(middle_plan.anchor_index, 1);
        assert_eq!(middle_plan.spec, chain_layout.specs[1]);
        assert_eq!(middle_plan.underlay.frame_index, 1);
        assert_eq!(middle_plan.underlay.lines, frame_lines[1]);
    }

    #[test]
    fn wysiwyg_thread_mapping_preserves_per_frame_rich_features() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let rich_text =
            "alpha beta gamma delta\nepsilon zeta eta theta iota kappa lambda mu nu xi \
            omicron pi rho sigma tau";
        let (mut doc, mut style) = wysiwyg_test_two_frame_thread(rich_text);
        style.align = HorizontalAlign::Justified;
        style.space_after_pt = 6.0;
        doc.character_styles
            .push(crate::model::DocumentCharacterStyle {
                id: 1,
                name: "Accent".to_string(),
                overrides: crate::model::CharacterStyleOverrides {
                    color: Some([200, 0, 0, 255]),
                    underline: Some(true),
                    ..Default::default()
                },
            });
        if let ElementPayload::TextFrame {
            style: head_style,
            runs,
            hyphenate,
            first_line_indent_pt,
            ..
        } = &mut doc.pages[0].elements.get_mut(&1).expect("head").payload
        {
            *head_style = style.clone();
            runs.push(crate::model::TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            });
            *hyphenate = true;
            *first_line_indent_pt = 5.0;
        }
        if let ElementPayload::TextFrame {
            style: continuation_style,
            hyphenate,
            vertical_align,
            ..
        } = &mut doc.pages[0]
            .elements
            .get_mut(&2)
            .expect("continuation")
            .payload
        {
            *continuation_style = style.clone();
            *hyphenate = true;
            *vertical_align = VerticalAlign::Center;
        }
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert_eq!(head, 1);
        assert!(wysiwyg_thread_static_eligible(&scope, head, &chain));
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("feature-rich thread layout");
        assert!(
            chain_layout.layouts.iter().all(|layout| !layout.overflow),
            "the feature-rich test story must fit completely"
        );
        assert!(!chain_layout.layouts[0].lines.is_empty());
        assert!(!chain_layout.layouts[1].lines.is_empty());
        let frame_lines = wysiwyg_thread_frame_lines(
            rich_text,
            &chain_layout.specs,
            &chain_layout.layouts,
            0,
            &style,
        )
        .expect("feature-rich thread rows");
        let combined: Vec<RichLine> = frame_lines
            .iter()
            .flat_map(|lines| lines.iter().cloned())
            .collect();
        let plans = plan_wysiwyg_rows(rich_text, &combined).expect("feature-rich row plan");
        assert_eq!(plans_rebuild_text(&plans), rich_text);
        assert!(plans
            .iter()
            .flat_map(|plan| plan.glyphs.iter())
            .any(|glyph| matches!(glyph, WysiwygGlyphPlan::Span { .. })));
    }

    #[test]
    fn wysiwyg_thread_geometry_keeps_only_the_anchor_frame_visible() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let (doc, style) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let scope = crate::text_story::StoryScope::new(&doc);
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("thread chain layout");
        let frame_lines = wysiwyg_thread_frame_lines(
            WYSIWYG_THREAD_TEXT,
            &chain_layout.specs,
            &chain_layout.layouts,
            0,
            &style,
        )
        .expect("thread rows");
        let head_len = frame_lines[0].len();
        let continuation_len = frame_lines[1].len();
        let head_context = wysiwyg_test_thread_context(
            chain_layout.specs.clone(),
            0,
            style.clone(),
            WYSIWYG_THREAD_TEXT,
        );
        let continuation_context = wysiwyg_test_thread_context(
            chain_layout.specs.clone(),
            1,
            style.clone(),
            WYSIWYG_THREAD_TEXT,
        );
        let mut head_geometry = None;
        let mut continuation_geometry = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                head_geometry =
                    build_wysiwyg_editor_geometry(ui, WYSIWYG_THREAD_TEXT, &head_context);
                continuation_geometry =
                    build_wysiwyg_editor_geometry(ui, WYSIWYG_THREAD_TEXT, &continuation_context);
            });
        });

        let head_geometry = head_geometry.expect("head-anchored geometry");
        assert_eq!(head_geometry.spec, chain_layout.specs[0]);
        assert_eq!(head_geometry.lines, frame_lines[0]);
        assert_eq!(head_geometry.galley.rows.len(), head_len + continuation_len);
        let head_rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(
                chain_layout.specs[0].content_width(),
                chain_layout.specs[0].content_height(),
            ),
        );
        assert_eq!(head_geometry.galley.rect, head_rect);
        let head_content_height = chain_layout.specs[0].content_height();
        for row in head_geometry.galley.rows.iter().take(head_len) {
            assert!(row.rect.min.y >= -0.01_f32);
            assert!(row.rect.max.y <= head_content_height + 0.01_f32);
        }
        for row in head_geometry.galley.rows.iter().skip(head_len) {
            assert!(
                row.rect.min.y >= head_content_height - 0.01_f32,
                "non-anchor continuation rows must sit outside the visible anchor clip"
            );
        }
        let head_chars: usize = head_geometry
            .galley
            .rows
            .iter()
            .take(head_len)
            .map(|row| row.char_count_including_newline())
            .sum();
        let empty_area_click = head_geometry.galley.cursor_from_pos(egui::vec2(
            chain_layout.specs[0].content_width() * 0.5_f32,
            (head_content_height - 1.0_f32).max(0.0_f32),
        ));
        assert!(
            empty_area_click.ccursor.index <= head_chars,
            "clicking the empty lower area of the anchor frame must not jump into a later frame"
        );

        let continuation_geometry = continuation_geometry.expect("continuation-anchored geometry");
        assert_eq!(continuation_geometry.spec, chain_layout.specs[1]);
        assert_eq!(continuation_geometry.lines, frame_lines[1]);
        assert_eq!(
            continuation_geometry.galley.rows.len(),
            head_len + continuation_len
        );
        let continuation_rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(
                chain_layout.specs[1].content_width(),
                chain_layout.specs[1].content_height(),
            ),
        );
        assert_eq!(continuation_geometry.galley.rect, continuation_rect);
        let continuation_content_height = chain_layout.specs[1].content_height();
        for row in continuation_geometry.galley.rows.iter().take(head_len) {
            assert!(
                row.rect.max.y <= 0.01_f32,
                "frames before the anchor must sit above the visible anchor clip"
            );
        }
        for row in continuation_geometry.galley.rows.iter().skip(head_len) {
            assert!(row.rect.min.y >= -0.01_f32);
            assert!(row.rect.max.y <= continuation_content_height + 0.01_f32);
        }
    }

    #[test]
    fn wysiwyg_multicolumn_thread_mapping_covers_each_frames_columns() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let text = WYSIWYG_MULTICOLUMN_THREAD_TEXT;
        let (doc, style) = wysiwyg_test_multicolumn_thread(text, 2, 55.0, 3, 40.0);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head_id, chain) = scope.chain(1);
        assert_eq!(head_id, 1);
        assert_eq!(chain, vec![1, 2]);
        assert!(wysiwyg_thread_static_eligible(&scope, head_id, &chain));
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("multi-column thread layout");
        assert_eq!(chain_layout.specs[0].columns, 2);
        assert_eq!(chain_layout.specs[1].columns, 3);
        assert!(chain_layout.layouts.iter().all(|layout| !layout.overflow));
        assert_eq!(chain_layout.layouts[0].lines.len(), 6);
        assert_eq!(chain_layout.layouts[1].lines.len(), 6);
        assert_eq!(
            (0..2)
                .map(|column| chain_layout.layouts[0]
                    .lines
                    .iter()
                    .filter(|line| line.column == column)
                    .count())
                .collect::<Vec<_>>(),
            vec![3, 3],
            "frame 1 must fill both columns"
        );
        assert_eq!(
            (0..3)
                .map(|column| chain_layout.layouts[1]
                    .lines
                    .iter()
                    .filter(|line| line.column == column)
                    .count())
                .collect::<Vec<_>>(),
            vec![2, 2, 2],
            "the continuation must fill all three of its columns"
        );

        let frame_lines =
            wysiwyg_thread_frame_lines(text, &chain_layout.specs, &chain_layout.layouts, 1, &style)
                .expect("multi-column thread rows");
        let combined: Vec<RichLine> = frame_lines
            .iter()
            .flat_map(|lines| lines.iter().cloned())
            .collect();
        let plans = plan_wysiwyg_rows(text, &combined).expect("multi-column thread row plan");
        assert_eq!(plans_rebuild_text(&plans), text);
        let glyphs: usize = plans.iter().map(|plan| plan.glyphs.len()).sum();
        let newlines: usize = plans.iter().filter(|plan| plan.ends_with_newline).count();
        assert_eq!(glyphs + newlines, text.chars().count());

        let continuation_plan = build_wysiwyg_thread_plan(&scope, 1, 2, 0, &measurer)
            .expect("continuation-anchored multi-column plan");
        assert_eq!(continuation_plan.anchor_index, 1);
        assert_eq!(continuation_plan.spec, chain_layout.specs[1]);
        assert_eq!(continuation_plan.spec.columns, 3);
        assert_eq!(continuation_plan.underlay.lines, frame_lines[1]);
        assert!(continuation_plan
            .underlay
            .lines
            .iter()
            .any(|line| line.column == 2));

        let context =
            wysiwyg_test_thread_context(chain_layout.specs.clone(), 1, style.clone(), text);
        let geometry = wysiwyg_test_live_thread_geometry(&ctx, text, &context);
        assert_eq!(geometry.frame_specs, chain_layout.specs);
        assert_eq!(geometry.frame_lines, frame_lines);
        assert_eq!(geometry.anchor_index, 1);
        assert_eq!(geometry.spec, chain_layout.specs[1]);
        assert_eq!(geometry.lines, frame_lines[1]);
        assert_eq!(geometry.galley.rows.len(), combined.len());
        let anchor_rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(
                chain_layout.specs[1].content_width(),
                chain_layout.specs[1].content_height(),
            ),
        );
        assert_eq!(geometry.galley.rect, anchor_rect);
        let row_offset = frame_lines[0].len();
        let head_padding = chain_layout.specs[0].padding();
        for (line, row) in frame_lines[0]
            .iter()
            .zip(geometry.galley.rows.iter().take(row_offset))
        {
            assert!(approx(row.rect.left(), line.x - head_padding[3], 0.01));
            assert!(approx(
                row.rect.right(),
                line.x + line.width - head_padding[3],
                0.01
            ));
        }
        let padding = chain_layout.specs[1].padding();
        for (line, row) in frame_lines[1]
            .iter()
            .zip(geometry.galley.rows.iter().skip(row_offset))
        {
            assert!(approx(row.rect.left(), line.x - padding[3], 0.01));
            assert!(approx(
                row.rect.right(),
                line.x + line.width - padding[3],
                0.01
            ));
            assert!(approx(row.rect.top(), line.y - padding[0], 0.01));
            assert!(approx(
                row.rect.bottom(),
                line.y + line.height - padding[0],
                0.01
            ));
        }
        let anchor_content_height = chain_layout.specs[1].content_height();
        for row in geometry.galley.rows.iter().take(row_offset) {
            assert!(row.rect.max.y <= 0.01_f32);
        }
        for row in geometry.galley.rows.iter().skip(row_offset) {
            assert!(row.rect.min.y >= -0.01_f32);
            assert!(row.rect.max.y <= anchor_content_height + 0.01_f32);
        }
    }

    #[test]
    fn wysiwyg_multicolumn_thread_pointer_mapping_uses_continuation_columns() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let text = WYSIWYG_MULTICOLUMN_THREAD_TEXT;
        let (doc, style) = wysiwyg_test_multicolumn_thread(text, 2, 55.0, 3, 40.0);
        let scope = crate::text_story::StoryScope::new(&doc);
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("multi-column thread layout");
        let context =
            wysiwyg_test_thread_context(chain_layout.specs.clone(), 1, style.clone(), text);
        let geometry = wysiwyg_test_live_thread_geometry(&ctx, text, &context);
        let (anchor_spec, anchor_lines, row_offset) =
            wysiwyg_geometry_anchor(&geometry).expect("thread anchor geometry");
        assert_eq!(anchor_spec.columns, 3);
        assert_eq!(row_offset, 6);
        let frame_lines = &geometry.frame_lines[1];
        assert_eq!(anchor_lines, frame_lines.as_slice());
        for (line_index, line) in anchor_lines.iter().enumerate() {
            let frame_point = egui::pos2(line.x + 0.05, line.y + line.height * 0.5);
            let cursor = wysiwyg_multicolumn_pointer_cursor_in_frame(
                &geometry.galley,
                text,
                anchor_lines,
                row_offset,
                frame_point,
                &measurer,
            )
            .unwrap_or_else(|| panic!("continuation row {line_index} must map"));
            assert_eq!(
                geometry.galley.from_ccursor(cursor).rcursor.row,
                row_offset + line_index
            );
            assert_eq!(
                cursor.index,
                raw_byte_to_char_index(text, line.source_start),
                "left edge of continuation row {line_index} must map to its source start"
            );
            let mid_point = egui::pos2(line.x + line.width * 0.5, line.y + line.height * 0.5);
            let mid_cursor = wysiwyg_multicolumn_pointer_cursor_in_frame(
                &geometry.galley,
                text,
                anchor_lines,
                row_offset,
                mid_point,
                &measurer,
            )
            .expect("mid-row pointer mapping");
            assert_eq!(
                geometry.galley.from_ccursor(mid_cursor).rcursor.row,
                row_offset + line_index
            );
        }
    }

    #[test]
    fn wysiwyg_multicolumn_thread_navigation_crosses_columns_and_frames() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let text = WYSIWYG_MULTICOLUMN_THREAD_TEXT;
        let (doc, style) = wysiwyg_test_multicolumn_thread(text, 2, 55.0, 3, 40.0);
        let scope = crate::text_story::StoryScope::new(&doc);
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let chain_layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("multi-column thread layout");
        let context =
            wysiwyg_test_thread_context(chain_layout.specs.clone(), 1, style.clone(), text);
        let geometry = wysiwyg_test_live_thread_geometry(&ctx, text, &context);
        let rows = wysiwyg_row_geometries(&geometry);
        assert_eq!(rows.len(), geometry.galley.rows.len());
        assert_eq!(rows.len(), 12);
        let cursor_at = |row_index: usize, relative_x: f32| -> egui::text::CCursor {
            let row = &geometry.galley.rows[row_index];
            let row_geometry = rows[row_index];
            let x =
                wysiwyg_column_left(row_geometry.line.column, row_geometry.spec, 1.0) + relative_x;
            let column = row.char_at(x).min(row.char_count_excluding_newline());
            egui::text::CCursor {
                index: wysiwyg_row_start_char(&geometry.galley, row_index) + column,
                prefer_next_row: column == 0,
            }
        };
        let key = |cursor: egui::text::CCursor,
                   key: egui::Key,
                   shift: bool,
                   ctrl: bool|
         -> egui::text::CCursorRange {
            let modifiers = egui::Modifiers {
                shift,
                ctrl,
                ..Default::default()
            };
            wysiwyg_multicolumn_key_range_rows(
                &geometry.galley,
                &rows,
                1.0,
                egui::text::CCursorRange::one(cursor),
                key,
                modifiers,
            )
            .expect("navigation key")
        };

        // Down from the last row of frame 1 enters the continuation's first column.
        let down = key(cursor_at(5, 12.0), egui::Key::ArrowDown, false, false);
        assert_eq!(geometry.galley.from_ccursor(down.primary).rcursor.row, 6);
        assert_eq!(down.secondary, down.primary);
        // Down from the last row of continuation column 0 enters column 1.
        let down = key(cursor_at(7, 12.0), egui::Key::ArrowDown, false, false);
        assert_eq!(geometry.galley.from_ccursor(down.primary).rcursor.row, 8);
        // Up from column 1 enters the previous column, then the preceding frame.
        let up = key(cursor_at(8, 12.0), egui::Key::ArrowUp, false, false);
        assert_eq!(geometry.galley.from_ccursor(up.primary).rcursor.row, 7);
        let up = key(cursor_at(6, 12.0), egui::Key::ArrowUp, false, false);
        assert_eq!(geometry.galley.from_ccursor(up.primary).rcursor.row, 5);
        // Story boundaries still clamp to begin/end.
        let top = key(cursor_at(0, 12.0), egui::Key::ArrowUp, false, false);
        assert_eq!(top.primary, geometry.galley.begin().ccursor);
        let bottom = key(cursor_at(11, 12.0), egui::Key::ArrowDown, false, false);
        assert_eq!(bottom.primary, geometry.galley.end().ccursor);

        // Home/End stay on the visual row; Ctrl+Home/End jump to story boundaries.
        let home = key(cursor_at(8, 12.0), egui::Key::Home, false, false);
        assert_eq!(
            home.primary,
            egui::text::CCursor {
                index: wysiwyg_row_start_char(&geometry.galley, 8),
                prefer_next_row: true,
            }
        );
        let end = key(cursor_at(8, 12.0), egui::Key::End, false, false);
        assert_eq!(
            end.primary,
            egui::text::CCursor {
                index: wysiwyg_row_start_char(&geometry.galley, 8)
                    + geometry.galley.rows[8].char_count_excluding_newline(),
                prefer_next_row: false,
            }
        );
        let ctrl_home = key(cursor_at(6, 12.0), egui::Key::Home, false, true);
        assert_eq!(ctrl_home.primary, geometry.galley.begin().ccursor);
        let ctrl_end = key(cursor_at(10, 12.0), egui::Key::End, false, true);
        assert_eq!(ctrl_end.primary, geometry.galley.end().ccursor);

        // Shift+Down extends the selection across the column/frame boundary; a plain key
        // collapses it.
        let start = cursor_at(7, 12.0);
        let shifted = key(start, egui::Key::ArrowDown, true, false);
        assert_eq!(geometry.galley.from_ccursor(shifted.primary).rcursor.row, 8);
        assert_eq!(shifted.secondary, start);
        let collapsed = key(start, egui::Key::ArrowDown, false, false);
        assert_eq!(collapsed.secondary, collapsed.primary);
    }

    #[test]
    fn real_app_multicolumn_thread_continuation_edit_keeps_focus_and_types() {
        let (doc, _style) =
            wysiwyg_test_multicolumn_thread(WYSIWYG_MULTICOLUMN_THREAD_TEXT, 2, 55.0, 3, 40.0);
        let mut harness = RealAppHarness::from_doc(doc, true);
        let target = harness.frame_click_point(2);
        harness.run(vec![egui::Event::PointerMoved(target)]);
        harness.run(primary_click_events(target));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(2));
        assert!(
            harness.ctx.wants_keyboard_input(),
            "the continuation's multi-column editor must own keyboard focus"
        );
        let before = harness.text();
        harness.run(vec![egui::Event::Text("Q".to_string())]);
        let after = harness.text();
        assert_ne!(before, after);
        assert!(after.contains('Q'));
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(2));
    }

    #[test]
    fn real_app_multicolumn_thread_click_moves_anchor_to_continuation_and_types() {
        let (doc, _style) =
            wysiwyg_test_multicolumn_thread(WYSIWYG_MULTICOLUMN_THREAD_TEXT, 2, 55.0, 3, 40.0);
        let mut harness = RealAppHarness::from_doc(doc, true);
        let head_target = harness.frame_click_point(1);
        harness.run(vec![egui::Event::PointerMoved(head_target)]);
        harness.run(primary_click_events(head_target));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(1));

        // Move past egui's double-click interval: a continuation click is a new gesture, not the
        // second half of the head click.
        for _ in 0..10 {
            harness.run(Vec::new());
        }
        let continuation_target = harness.frame_column_click_point(2, 1, 0.25);
        let continuation_doc = harness.app.viewport.screen_to_doc(continuation_target);
        let expected_offset = harness
            .app
            .text_frame_click_offset(2, continuation_doc, &harness.ctx)
            .expect("continuation column click must map to a raw offset");
        harness.run(vec![egui::Event::PointerMoved(continuation_target)]);
        harness.run(primary_click_events(continuation_target));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(
            harness.app.text_edit_frame_id,
            Some(2),
            "clicking a continuation column must move the anchor to that frame"
        );
        assert!(harness.ctx.wants_keyboard_input());
        assert_eq!(harness.app.text_edit_caret, Some(expected_offset));
        let before = harness.text();
        harness.run(vec![egui::Event::Text("Q".to_string())]);
        let expected = format!(
            "{}{}{}",
            &before[..expected_offset],
            'Q',
            &before[expected_offset..]
        );
        assert_eq!(harness.text(), expected);
        assert_eq!(harness.app.editing_text_id, Some(1));
    }

    #[test]
    fn real_app_multicolumn_thread_pointer_selection_and_drag_follow_columns() {
        let (doc, _style) =
            wysiwyg_test_multicolumn_thread(WYSIWYG_MULTICOLUMN_THREAD_TEXT, 2, 55.0, 3, 40.0);
        let mut harness = RealAppHarness::from_doc(doc, true);
        let enter = harness.frame_column_click_point(2, 0, 0.6);
        harness.run(vec![egui::Event::PointerMoved(enter)]);
        harness.run(primary_click_events(enter));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(2));
        for _ in 0..10 {
            harness.run(Vec::new());
        }

        let double_target = harness.frame_column_click_point(2, 1, 0.4);
        harness.run(vec![egui::Event::PointerMoved(double_target)]);
        harness.run(primary_click_events(double_target));
        harness.run(primary_click_events(double_target));
        assert!(
            harness.app.text_edit_selection.is_some(),
            "double-clicking the continuation must select a word in that column"
        );
        harness.run(primary_click_events(double_target));
        assert!(
            harness.app.text_edit_selection.is_some(),
            "triple-clicking the continuation must keep a line selection"
        );
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(2));
        assert!(harness.ctx.wants_keyboard_input());

        // A new press-drag-release gesture across the continuation's columns must select the
        // spanned text through the overlay, not be mistaken for another click.
        let (doc, _style) =
            wysiwyg_test_multicolumn_thread(WYSIWYG_MULTICOLUMN_THREAD_TEXT, 2, 55.0, 3, 40.0);
        let mut drag_harness = RealAppHarness::from_doc(doc, true);
        let enter = drag_harness.frame_column_click_point(2, 0, 0.25);
        drag_harness.run(vec![egui::Event::PointerMoved(enter)]);
        drag_harness.run(primary_click_events(enter));
        drag_harness.run(Vec::new());
        for _ in 0..10 {
            drag_harness.run(Vec::new());
        }
        let start = drag_harness.frame_column_click_point(2, 0, 0.6);
        let end = drag_harness.frame_column_click_point(2, 2, 0.6);
        drag_harness.run(vec![egui::Event::PointerMoved(start)]);
        drag_harness.run(vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }]);
        drag_harness.run(vec![egui::Event::PointerMoved(end)]);
        drag_harness.run(vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }]);
        let selection = drag_harness
            .app
            .text_edit_selection
            .expect("drag across continuation columns must create a selection");
        assert!(selection.start < selection.end);
        assert_eq!(drag_harness.app.editing_text_id, Some(1));
        assert_eq!(drag_harness.app.text_edit_frame_id, Some(2));
        assert!(drag_harness.ctx.wants_keyboard_input());
    }

    #[test]
    fn real_app_mixed_column_thread_keyboard_navigation_switches_anchor() {
        let (doc, _style) =
            wysiwyg_test_multicolumn_thread(WYSIWYG_MIXED_COLUMN_THREAD_TEXT, 1, 55.0, 3, 40.0);
        let mut harness = RealAppHarness::from_doc(doc, true);
        let head_target = harness.frame_click_point(1);
        harness.run(vec![egui::Event::PointerMoved(head_target)]);
        harness.run(primary_click_events(head_target));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(1));

        // The focus frame requests this follow-up repaint. Running it here mirrors eframe and lets
        // TextEdit install its focus-lock filter before the first navigation key.
        harness.run(Vec::new());
        let arrow_down = || {
            vec![
                egui::Event::Key {
                    key: egui::Key::ArrowDown,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::default(),
                },
                egui::Event::Key {
                    key: egui::Key::ArrowDown,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: egui::Modifiers::default(),
                },
            ]
        };
        for _ in 0..5 {
            harness.run(arrow_down());
        }
        harness.run(Vec::new());
        assert_eq!(
            harness.app.text_edit_frame_id,
            Some(2),
            "moving down past the head's last row must re-anchor the editor at the continuation"
        );
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert!(harness.ctx.wants_keyboard_input());
        let before = harness.text();
        harness.run(vec![egui::Event::Text("Q".to_string())]);
        let after = harness.text();
        assert_ne!(before, after);
        assert!(after.contains('Q'));
        assert_eq!(harness.app.editing_text_id, Some(1));
    }

    #[test]
    fn real_app_tabs_click_type_and_insert_tab_in_wysiwyg() {
        let text = "alpha\tbeta\tgamma";
        let base_style = TextStyle {
            font_size: 12.0,
            line_height_factor: 1.25,
            ..TextStyle::default()
        };
        let mut frame = wysiwyg_test_frame(1, text, 240.0, 80.0, base_style, [2.0; 4]);
        frame.x = 50.0;
        frame.y = 50.0;
        if let ElementPayload::TextFrame { runs, .. } = &mut frame.payload {
            // Force the committed rich/flow path for this otherwise simple frame.
            runs.push(crate::model::TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            });
        }
        let doc = wysiwyg_test_doc(
            vec![frame],
            vec![crate::model::DocumentCharacterStyle {
                id: 1,
                name: "Accent".to_string(),
                overrides: crate::model::CharacterStyleOverrides {
                    color: Some([200, 40, 40, 255]),
                    ..Default::default()
                },
            }],
        );
        let measure_ctx = egui::Context::default();
        let _ = measure_ctx.run(egui::RawInput::default(), |_ctx| {});
        let (layout, _) = wysiwyg_test_rich_layout(&measure_ctx, &doc, 1, 1.0);
        assert_eq!(
            layout.lines.len(),
            1,
            "the tabbed fixture should stay on one line"
        );
        let line = &layout.lines[0];
        let tab_span = line
            .spans
            .iter()
            .find(|span| span.text.contains('\t'))
            .expect("tab span");
        let elem = &doc.pages[0].elements[&1];
        let frame_origin = egui::pos2(elem.x, elem.y);
        let point_at = |fraction: f32| {
            egui::pos2(
                frame_origin.x + tab_span.x + tab_span.width * fraction,
                frame_origin.y + line.y + line.height * 0.5,
            )
        };
        let first_doc = point_at(0.75);
        let second_doc = point_at(0.25);

        let mut harness = RealAppHarness::from_doc(doc, true);
        let expected_first = harness
            .app
            .text_frame_click_offset(1, first_doc, &harness.ctx)
            .expect("first tab click mapping");
        let first_screen = harness.app.viewport.doc_to_screen(first_doc);
        harness.run(vec![egui::Event::PointerMoved(first_screen)]);
        harness.run(primary_click_events(first_screen));
        harness.run(Vec::new());
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert_eq!(harness.app.text_edit_frame_id, Some(1));
        assert_eq!(harness.app.text_edit_caret, Some(expected_first));
        assert!(harness.ctx.wants_keyboard_input());
        for _ in 0..10 {
            harness.run(Vec::new());
        }

        let expected_second = harness
            .app
            .text_frame_click_offset(1, second_doc, &harness.ctx)
            .expect("second tab click mapping");
        assert_ne!(expected_first, expected_second);
        let second_screen = harness.app.viewport.doc_to_screen(second_doc);
        harness.run(vec![egui::Event::PointerMoved(second_screen)]);
        harness.run(primary_click_events(second_screen));
        harness.run(Vec::new());
        assert_eq!(
            harness.app.text_edit_caret,
            Some(expected_second),
            "the native editor click inside a tab must match the committed rich offset"
        );

        let before_x = harness.text();
        let after_x = format!(
            "{}{}{}",
            &before_x[..expected_second],
            'X',
            &before_x[expected_second..]
        );
        harness.run(vec![egui::Event::Text("X".to_string())]);
        assert_eq!(harness.text(), after_x);
        assert_eq!(harness.app.editing_text_id, Some(1));
        harness.run(Vec::new());
        let caret_after_x = expected_second + 1;
        assert_eq!(harness.app.text_edit_caret, Some(caret_after_x));

        let expected_after_tab = format!(
            "{}{}{}",
            &after_x[..caret_after_x],
            '\t',
            &after_x[caret_after_x..]
        );
        harness.run(vec![
            egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            },
            egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            },
        ]);
        assert_eq!(
            harness.text(),
            expected_after_tab,
            "the Tab key must insert one raw tab character and keep the editor alive"
        );
        assert_eq!(harness.app.editing_text_id, Some(1));
        assert!(harness.ctx.wants_keyboard_input());

        let caret_after_tab = caret_after_x + 1;
        let expected_after_y = format!(
            "{}{}{}",
            &expected_after_tab[..caret_after_tab],
            'Y',
            &expected_after_tab[caret_after_tab..]
        );
        harness.run(vec![egui::Event::Text("Y".to_string())]);
        assert_eq!(harness.text(), expected_after_y);
        assert_eq!(harness.app.editing_text_id, Some(1));
    }

    #[test]
    fn wysiwyg_thread_stored_autosize_modes_are_treated_as_fixed() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let text = WYSIWYG_MULTICOLUMN_THREAD_TEXT;
        let (mut doc, style) = wysiwyg_test_multicolumn_thread(text, 2, 55.0, 3, 40.0);
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let fixed_layout = {
            let scope = crate::text_story::StoryScope::new(&doc);
            scope
                .layout_chain(0, 1, &measurer)
                .expect("fixed thread layout")
        };
        let before_geometry: Vec<(f32, f32)> = [1, 2]
            .into_iter()
            .map(|id| {
                let elem = &doc.pages[0].elements[&id];
                (elem.width, elem.height)
            })
            .collect();
        for (id, auto_size) in [
            (1, crate::model::TextAutoSize::FitHeight),
            (2, crate::model::TextAutoSize::FitBoth),
        ] {
            if let ElementPayload::TextFrame {
                auto_size: stored, ..
            } = &mut doc.pages[0]
                .elements
                .get_mut(&id)
                .expect("thread frame")
                .payload
            {
                *stored = auto_size;
            }
        }
        assert!(!crate::text_story::text_frame_auto_size_active(
            &doc.pages[0].elements,
            1
        ));
        assert!(!crate::text_story::text_frame_auto_size_active(
            &doc.pages[0].elements,
            2
        ));
        assert_eq!(
            wysiwyg_test_autosize(&ctx, &mut doc),
            0,
            "linked frames must ignore their stored auto-size modes"
        );
        let after_geometry: Vec<(f32, f32)> = [1, 2]
            .into_iter()
            .map(|id| {
                let elem = &doc.pages[0].elements[&id];
                (elem.width, elem.height)
            })
            .collect();
        assert_eq!(before_geometry, after_geometry);

        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert!(wysiwyg_thread_static_eligible(&scope, head, &chain));
        let layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("auto-size-moded thread layout");
        assert_eq!(layout.specs, fixed_layout.specs);
        assert_eq!(layout.layouts[0].lines.len(), 6);
        assert_eq!(layout.layouts[1].lines.len(), 6);
        let frame_lines =
            wysiwyg_thread_frame_lines(text, &layout.specs, &layout.layouts, 1, &style)
                .expect("auto-size-moded thread rows");
        assert_eq!(
            frame_lines,
            fixed_layout
                .layouts
                .iter()
                .map(|layout| layout.lines.clone())
                .collect::<Vec<_>>()
        );
        let plan = build_wysiwyg_thread_plan(&scope, 1, 2, 0, &measurer)
            .expect("auto-size-moded thread plan");
        assert_eq!(
            plan.auto_size,
            crate::model::TextAutoSize::Fixed,
            "the thread plan must treat stored auto-size modes as fixed"
        );
        assert_eq!(plan.spec, layout.specs[1]);
        assert_eq!(plan.underlay.lines, frame_lines[1]);
        let context = wysiwyg_test_thread_context(layout.specs.clone(), 1, style.clone(), text);
        let geometry = wysiwyg_test_live_thread_geometry(&ctx, text, &context);
        assert_eq!(geometry.frame_specs, layout.specs);
        assert_eq!(geometry.frame_lines, frame_lines);
        assert_eq!(geometry.spec, layout.specs[1]);
    }

    #[test]
    fn wysiwyg_mixed_column_thread_uses_the_column_overlay() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let text = WYSIWYG_MIXED_COLUMN_THREAD_TEXT;
        let (doc, style) = wysiwyg_test_multicolumn_thread(text, 1, 55.0, 3, 40.0);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert!(wysiwyg_thread_static_eligible(&scope, head, &chain));
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("mixed-column thread layout");
        assert_eq!(layout.specs[0].columns, 1);
        assert_eq!(layout.specs[1].columns, 3);
        assert_eq!(layout.layouts[0].lines.len(), 3);
        assert_eq!(layout.layouts[1].lines.len(), 6);
        assert_eq!(
            (0..3)
                .map(|column| layout.layouts[1]
                    .lines
                    .iter()
                    .filter(|line| line.column == column)
                    .count())
                .collect::<Vec<_>>(),
            vec![2, 2, 2]
        );
        assert!(wysiwyg_thread_has_multicolumn(&layout.specs));
        assert!(
            build_wysiwyg_thread_plan(&scope, 1, 1, 0, &measurer).is_some(),
            "the head-anchored mixed chain must stay on the WYSIWYG path"
        );
        assert!(
            build_wysiwyg_thread_plan(&scope, 1, 2, 0, &measurer).is_some(),
            "the continuation-anchored mixed chain must stay on the WYSIWYG path"
        );
        let context = wysiwyg_test_thread_context(layout.specs.clone(), 0, style.clone(), text);
        let geometry = wysiwyg_test_live_thread_geometry(&ctx, text, &context);
        assert_eq!(geometry.anchor_index, 0);
        assert_eq!(geometry.frame_specs, layout.specs);
        assert_eq!(geometry.frame_lines[0].len(), 3);
        assert_eq!(geometry.frame_lines[1].len(), 6);

        let (single_column_doc, _) = wysiwyg_test_two_frame_thread(WYSIWYG_THREAD_TEXT);
        let single_scope = crate::text_story::StoryScope::new(&single_column_doc);
        let single_layout = single_scope
            .layout_chain(0, 1, &measurer)
            .expect("single-column thread layout");
        assert!(!wysiwyg_thread_has_multicolumn(&single_layout.specs));
    }

    #[test]
    fn wysiwyg_multicolumn_thread_cross_page_mapping_stays_eligible() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let text = WYSIWYG_MULTICOLUMN_THREAD_TEXT;
        let (mut doc, style) = wysiwyg_test_multicolumn_thread(text, 2, 55.0, 3, 40.0);
        let continuation = doc.pages[0].elements.remove(&2).expect("continuation");
        doc.pages
            .push(crate::model::DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1].elements.insert(2, continuation);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert_eq!(head, 1);
        assert_eq!(chain, vec![1, 2]);
        assert!(wysiwyg_thread_static_eligible(&scope, head, &chain));
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("cross-page multi-column thread layout");
        assert_eq!(layout.layouts[0].lines.len(), 6);
        assert_eq!(layout.layouts[1].lines.len(), 6);
        let frame_lines =
            wysiwyg_thread_frame_lines(text, &layout.specs, &layout.layouts, 0, &style)
                .expect("cross-page multi-column thread rows");
        assert!(build_wysiwyg_thread_plan(&scope, 1, 1, 0, &measurer).is_some());
        assert!(build_wysiwyg_thread_plan(&scope, 1, 2, 0, &measurer).is_some());
        assert!(frame_lines[1].iter().any(|line| line.column == 2));
    }

    #[test]
    fn wysiwyg_thread_empty_obstacle_and_unusable_column_frames_fall_back() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |_ctx| {});
        let families = std::collections::HashSet::new();
        let measurer = EguiRichTextMeasurer {
            ctx: &ctx,
            valid_font_families: &families,
            zoom: 1.0,
        };
        let text = "alpha\nbeta\ngamma";
        let (mut doc, style) = wysiwyg_test_multicolumn_thread(text, 2, 55.0, 3, 40.0);
        let mut obstacle = wysiwyg_test_frame(3, "", 40.0, 40.0, style.clone(), [0.0; 4]);
        obstacle.x = 50.0;
        obstacle.y = 60.0;
        obstacle.text_wrap = crate::model::TextWrapSettings {
            mode: crate::model::TextWrapMode::Square,
            ..Default::default()
        };
        doc.pages[0].elements.insert(3, obstacle);
        let scope = crate::text_story::StoryScope::new(&doc);
        let (head, chain) = scope.chain(1);
        assert_eq!(head, 1);
        assert_eq!(chain, vec![1, 2]);
        assert!(wysiwyg_thread_static_eligible(&scope, head, &chain));
        let layout = scope
            .layout_chain(0, 1, &measurer)
            .expect("thread layout with empty continuation obstacle");
        assert!(!layout.specs[1].wrap_obstacles.is_empty());
        assert!(layout.layouts[1].lines.is_empty());
        assert!(
            wysiwyg_thread_frame_lines(text, &layout.specs, &layout.layouts, 1, &style,).is_none()
        );
        assert!(build_wysiwyg_thread_plan(&scope, 1, 2, 0, &measurer).is_none());

        let (mut unusable_doc, unusable_style) =
            wysiwyg_test_multicolumn_thread("alpha", 2, 55.0, 3, 40.0);
        unusable_doc.pages[0]
            .elements
            .get_mut(&2)
            .expect("continuation")
            .width = 20.0;
        let unusable_scope = crate::text_story::StoryScope::new(&unusable_doc);
        let (unusable_head, unusable_chain) = unusable_scope.chain(1);
        assert!(wysiwyg_thread_static_eligible(
            &unusable_scope,
            unusable_head,
            &unusable_chain
        ));
        assert!(
            build_wysiwyg_thread_plan(&unusable_scope, 1, 2, 0, &measurer).is_none(),
            "an empty frame with zero usable column width must fall back"
        );
        let _ = unusable_style;
    }
}
