use crate::icons;
use crate::theme::tokens::*;
use crate::ui_kit::{self, BadgeTone};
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

/// Which Image Adjustments subsections currently differ from the default stack. The
/// "Modified groups only" filter uses this to hide untouched groups in the crowded Properties
/// panel while still keeping the top-level presets, Auto, and Reset controls available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ImageAdjustmentGroupFlags {
    light_color: bool,
    detail_effects: bool,
    geometry: bool,
    color_grading: bool,
    mask_levels: bool,
}

fn image_adjustment_group_flags(adjustments: &ImageAdjustments) -> ImageAdjustmentGroupFlags {
    let d = ImageAdjustments::default();
    ImageAdjustmentGroupFlags {
        light_color: adjustments.brightness != d.brightness
            || adjustments.contrast != d.contrast
            || adjustments.exposure != d.exposure
            || adjustments.saturation != d.saturation
            || adjustments.hue_shift != d.hue_shift
            || adjustments.lightness != d.lightness
            || adjustments.vibrance != d.vibrance
            || adjustments.clarity != d.clarity
            || adjustments.temperature != d.temperature
            || adjustments.tint != d.tint
            || adjustments.highlights != d.highlights
            || adjustments.shadows != d.shadows
            || adjustments.curve != d.curve
            || adjustments.curve_red != d.curve_red
            || adjustments.curve_green != d.curve_green
            || adjustments.curve_blue != d.curve_blue,
        detail_effects: adjustments.sharpen != d.sharpen
            || adjustments.blur != d.blur
            || adjustments.denoise != d.denoise
            || adjustments.glow != d.glow
            || adjustments.grain != d.grain
            || adjustments.bevel != d.bevel
            || adjustments.bevel_angle_deg != d.bevel_angle_deg
            || adjustments.bevel_width != d.bevel_width
            || adjustments.vignette != d.vignette
            || adjustments.threshold != d.threshold
            || adjustments.posterize_levels != d.posterize_levels,
        geometry: adjustments.straighten_deg != d.straighten_deg
            || adjustments.perspective_v != d.perspective_v
            || adjustments.perspective_h != d.perspective_h,
        color_grading: adjustments.lut_id != d.lut_id
            || adjustments.lut_amount != d.lut_amount
            || adjustments.overlay_color != d.overlay_color
            || adjustments.overlay_opacity != d.overlay_opacity
            || adjustments.overlay_blend != d.overlay_blend
            || adjustments.duotone_shadow != d.duotone_shadow
            || adjustments.duotone_highlight != d.duotone_highlight
            || adjustments.duotone_amount != d.duotone_amount
            || adjustments.split_shadow != d.split_shadow
            || adjustments.split_highlight != d.split_highlight
            || adjustments.split_amount != d.split_amount
            || adjustments.color_balance_shadow != d.color_balance_shadow
            || adjustments.color_balance_mid != d.color_balance_mid
            || adjustments.color_balance_highlight != d.color_balance_highlight
            || adjustments.color_balance_amount != d.color_balance_amount,
        mask_levels: adjustments.levels_black != d.levels_black
            || adjustments.levels_white != d.levels_white
            || adjustments.gamma != d.gamma
            || adjustments.mask_shape != d.mask_shape
            || adjustments.mask_feather != d.mask_feather
            || adjustments.mask_invert != d.mask_invert,
    }
}

/// Top-level menus can be taller than the screen at high UI scales. Keep their popup compact by
/// limiting it to the visible screen and allowing the menu contents to scroll.
fn menu_scroll_max_height(screen_height: f32) -> f32 {
    (screen_height - 80.0_f32).max(240.0_f32)
}

/// Inner height for the Print Setup dialog. Keeping it well below the workspace height leaves
/// room to drag the window vertically instead of pinning it to the available screen height.
fn print_setup_dialog_height(screen_height: f32) -> f32 {
    (screen_height - 180.0_f32).clamp(460.0_f32, 560.0_f32)
}

/// The drag-and-drop hint is a compact centered card, not a full-width banner. Keep its content
/// width bounded while still shrinking on small windows.
fn drop_overlay_content_width(screen_width: f32) -> f32 {
    (screen_width - 120.0_f32).clamp(240.0_f32, 340.0_f32)
}

/// Drag speed for measurements entered in the document's selected unit.
fn unit_drag_speed(u: UnitSystem) -> f32 {
    match u {
        UnitSystem::Inches => 0.05_f32,
        UnitSystem::Millimeters => 0.5_f32,
        UnitSystem::Centimeters => 0.05_f32,
        UnitSystem::Points => 1.0_f32,
    }
}

/// Build a bounded custom print-sheet format from width/height values in points.
fn print_custom_paper_format(width_pt: f32, height_pt: f32) -> PageFormat {
    let width_pt = if width_pt.is_finite() {
        width_pt.clamp(0.25_f32 * POINTS_PER_INCH, 120.0_f32 * POINTS_PER_INCH)
    } else {
        8.5_f32 * POINTS_PER_INCH
    };
    let height_pt = if height_pt.is_finite() {
        height_pt.clamp(0.25_f32 * POINTS_PER_INCH, 120.0_f32 * POINTS_PER_INCH)
    } else {
        11.0_f32 * POINTS_PER_INCH
    };
    PageFormat::Custom {
        width_pt,
        height_pt,
    }
}

/// Quick-add presets for the mixed-size tile list. Passport is pre-set to Fill so a square
/// 1x1 or 2x2 source page is automatically center-cropped to the 35 x 45 mm passport frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MixedTilePreset {
    OneInch,
    TwoInch,
    Passport,
    Custom,
}

impl MixedTilePreset {
    fn size_pt(self) -> (f32, f32) {
        match self {
            Self::OneInch => (MIXED_TILE_ONE_INCH_PT, MIXED_TILE_ONE_INCH_PT),
            Self::TwoInch => (MIXED_TILE_TWO_INCH_PT, MIXED_TILE_TWO_INCH_PT),
            Self::Passport => (MIXED_TILE_PASSPORT_W_PT, MIXED_TILE_PASSPORT_H_PT),
            Self::Custom => (MIXED_TILE_ONE_INCH_PT, MIXED_TILE_ONE_INCH_PT),
        }
    }

    fn fill(self) -> bool {
        matches!(self, Self::Passport)
    }

    fn to_spec(self, source_page_idx: usize) -> MixedTileSpec {
        let (width_pt, height_pt) = self.size_pt();
        MixedTileSpec {
            source_page_idx,
            width_pt,
            height_pt,
            copies: 1,
            fill: self.fill(),
        }
    }
}

#[cfg(target_os = "windows")]
fn os_cursor_viewport_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
    }
    let mut point = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    let inner = ctx.input(|i| i.viewport().inner_rect)?;
    let pixels_per_point = ctx.pixels_per_point();
    if !pixels_per_point.is_finite() || pixels_per_point <= 0.0 {
        return None;
    }
    let local = egui::pos2(
        point.x as f32 / pixels_per_point - inner.min.x,
        point.y as f32 / pixels_per_point - inner.min.y,
    );
    ctx.screen_rect()
        .expand(8.0_f32)
        .contains(local)
        .then_some(local)
}

#[cfg(not(target_os = "windows"))]
fn os_cursor_viewport_pos(_ctx: &egui::Context) -> Option<egui::Pos2> {
    None
}

fn scrollable_menu_button<R>(
    ui: &mut egui::Ui,
    title: impl Into<egui::WidgetText>,
    id_source: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.menu_button(title, |ui| {
        let max_height = menu_scroll_max_height(ui.ctx().screen_rect().height());
        egui::ScrollArea::vertical()
            .id_source(id_source)
            .max_height(max_height)
            .auto_shrink([true, true])
            .show(ui, add_contents)
            .inner
    })
}

/// One-shot action buttons in the non-modal Style Manager window (applied after the window
/// closes its egui borrow so document mutations use the normal undo path).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StyleManagerAction {
    Rename,
    ApplyChanges,
    Duplicate,
    Delete,
    ApplyToSelection,
    UpdateFromSelection,
}

/// Compact style usage text for the Style Manager list: total linked frames and where they live
/// (distinct normal pages / master page).
fn style_usage_label(usage: TextStyleUsage) -> String {
    if usage.frames() == 0 {
        return "unused".to_string();
    }
    let total = usage.frames();
    let mut label = format!("{} frame{}", total, if total == 1 { "" } else { "s" });
    if usage.pages > 0 {
        label.push_str(&format!(
            " · {} page{}",
            usage.pages,
            if usage.pages == 1 { "" } else { "s" }
        ));
    }
    if usage.master_frames > 0 {
        label.push_str(&format!(" · {} master", usage.master_frames));
    }
    label
}

/// One-shot action buttons in the non-modal Character Style Manager window (applied after the
/// window closes its egui borrow so document mutations use the normal undo path).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharacterStyleManagerAction {
    Rename,
    ApplyChanges,
    Duplicate,
    Delete,
    ApplyToSelection,
}

/// Compact character-style usage text for the Character Style Manager list: valid inline runs and
/// where they live (frames, distinct normal pages / master page).
fn character_style_usage_label(usage: CharacterStyleUsage) -> String {
    if usage.runs == 0 {
        return "unused".to_string();
    }
    let mut label = format!(
        "{} run{}",
        usage.runs,
        if usage.runs == 1 { "" } else { "s" }
    );
    let frames = usage.frames();
    if frames > 0 {
        label.push_str(&format!(
            " · {} frame{}",
            frames,
            if frames == 1 { "" } else { "s" }
        ));
    }
    if usage.pages > 0 {
        label.push_str(&format!(
            " · {} page{}",
            usage.pages,
            if usage.pages == 1 { "" } else { "s" }
        ));
    }
    if usage.master_frames > 0 {
        label.push_str(&format!(" · {} master", usage.master_frames));
    }
    label
}

/// Effect summary used when a character style is deleted: valid runs and frames whose runs will
/// fall back to the base style.
fn character_style_delete_effect_label(usage: CharacterStyleUsage) -> String {
    if usage.runs == 0 {
        return "no inline runs".to_string();
    }
    format!(
        "{} inline run{} in {} frame{} cleared",
        usage.runs,
        if usage.runs == 1 { "" } else { "s" },
        usage.frames(),
        if usage.frames() == 1 { "" } else { "s" }
    )
}

/// Tri-state Boolean override control (Inherit / On / Off) used for bold, italic, underline and
/// strikethrough in the Character Style Manager. `None` inherits from the paragraph/base style.
fn tri_state_bool_control(ui: &mut egui::Ui, value: &mut Option<bool>) {
    ui.selectable_value(value, None, "Inherit");
    ui.selectable_value(value, Some(true), "On");
    ui.selectable_value(value, Some(false), "Off");
}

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

/// Tool-rail button: the kit's soft-accent chip and Phosphor icon, with the rail's
/// click-select / double-click-insert interaction. Kept local because `ui_kit::icon_button`
/// deliberately returns only a click bool and the rail also needs `double_clicked`.
fn rail_tool_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: &str,
    tooltip: &str,
    active: bool,
) -> (bool, bool) {
    let interactive = ui.is_enabled();
    let desired = egui::vec2(ICON_BUTTON, ICON_BUTTON);
    let (rect, response) = ui.allocate_exact_size(
        desired,
        if interactive {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = interactive && response.hovered();
    let focused = response.has_focus();
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if active {
            pal.accent_soft
        } else if hovered {
            pal.surface_hover
        } else {
            egui::Color32::TRANSPARENT
        };
        let stroke = if active {
            egui::Stroke::new(1.0_f32, pal.accent)
        } else if hovered {
            egui::Stroke::new(1.0_f32, pal.border)
        } else {
            egui::Stroke::NONE
        };
        painter.rect(rect.shrink(1.0_f32), RADIUS_SM, fill, stroke);
        if focused {
            painter.rect_stroke(
                rect.shrink(1.0_f32),
                RADIUS_SM,
                egui::Stroke::new(1.5_f32, pal.focus_ring),
            );
        }
        let color = if !interactive {
            pal.text_disabled
        } else if active {
            pal.accent
        } else {
            pal.text_main
        };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::new(ICON_MD, egui::FontFamily::Proportional),
            color,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, format!("{} tool", tooltip))
    });
    let response = response.on_hover_text(format!(
        "{}\n• Click: Select tool to draw/place on canvas\n• Double-click: Instantly insert at page center",
        tooltip
    ));
    let key_activate = focused
        && interactive
        && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
    let clicked = interactive && (response.clicked() || key_activate);
    let double_clicked = interactive && response.double_clicked();
    (clicked, double_clicked)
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
    onboarding: bool,
    about: bool,
    support: bool,
    help: bool,
    preferences: bool,
    pending_close: bool,
    page_rename: bool,
    data_merge: bool,
    spread_preview: bool,
    find_replace: bool,
    library: bool,
    style_gallery: bool,
    chart: bool,
    path_nodes: bool,
    export_studio: bool,
    index: bool,
    xref: bool,
    anchor: bool,
    endnote: bool,
    warp: bool,
    hyperlink: bool,
    cell_hyperlink: bool,
    shape_overlay: bool,
    curve: bool,
    symbol_rename: bool,
    symbol_manager: bool,
    symbol_template: bool,
    spellcheck: bool,
    update: bool,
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
        || flags.onboarding
        || flags.about
        || flags.support
        || flags.help
        || flags.preferences
        || flags.pending_close
        || flags.page_rename
        || flags.data_merge
        || flags.spread_preview
        || flags.find_replace
        || flags.library
        || flags.style_gallery
        || flags.chart
        || flags.path_nodes
        || flags.export_studio
        || flags.index
        || flags.xref
        || flags.anchor
        || flags.endnote
        || flags.warp
        || flags.hyperlink
        || flags.cell_hyperlink
        || flags.shape_overlay
        || flags.curve
        || flags.symbol_rename
        || flags.symbol_manager
        || flags.symbol_template
        || flags.spellcheck
        || flags.update
}

/// Drag-and-drop payload for reordering page thumbnails in the Pages deck.
#[derive(Clone, Copy, Debug)]
struct PageDragPayload {
    from: usize,
}

/// A deferred table/Cell-selection command. Applies to the current table cell selection and is
/// executed after the sidebar pass, once the element/page borrow has ended.
#[derive(Clone, Copy, Debug)]
enum TableCellCommand {
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    Fill([u8; 4]),
    ClearFill,
    TextColor([u8; 4]),
    Align(crate::table_ops::TableCellAlign),
    ClearFormatting,
}

/// Read-only text-flow status for the primary TextFrame in the Properties inspector.
struct TextFlowInfo {
    is_continuation: bool,
    has_next: bool,
    chain_len: usize,
    head_name: String,
    selected_text_count: usize,
    selected_editable_text_count: usize,
    selected_linked_count: usize,
}

/// Inspect the current page's text frames to derive the story role and selection counts used by
/// the Text Flow section. The story chain itself is resolved across the whole document so a frame
/// on this page can belong to a story whose head (or tail) is on another page.
fn text_flow_info(
    doc: &PublisherDocument,
    page: &DocumentPage,
    primary_id: ElementId,
    selected_ids: &std::collections::BTreeSet<ElementId>,
) -> Option<TextFlowInfo> {
    let primary = page.elements.get(&primary_id)?;
    let ElementPayload::TextFrame {
        flow_prev,
        flow_next,
        ..
    } = &primary.payload
    else {
        return None;
    };
    let scope = crate::text_story::StoryScope::new(doc);
    let (head_id, chain) = scope.chain(primary_id);
    let head_name = scope
        .element(head_id)
        .map(|elem| elem.name.clone())
        .unwrap_or_else(|| "Text frame".to_string());
    let mut ids: Vec<ElementId> = selected_ids.iter().copied().collect();
    if !ids.contains(&primary_id) {
        ids.push(primary_id);
    }
    let mut selected_text_count = 0usize;
    let mut selected_editable_text_count = 0usize;
    let mut selected_linked_count = 0usize;
    for id in ids {
        if let Some(elem) = page.elements.get(&id) {
            if let ElementPayload::TextFrame {
                flow_prev,
                flow_next,
                ..
            } = &elem.payload
            {
                selected_text_count += 1;
                if elem.visible && !elem.locked {
                    selected_editable_text_count += 1;
                }
                if flow_prev.is_some() || flow_next.is_some() {
                    selected_linked_count += 1;
                }
            }
        }
    }
    Some(TextFlowInfo {
        is_continuation: flow_prev.is_some(),
        has_next: flow_next.is_some(),
        chain_len: chain.len(),
        head_name,
        selected_text_count,
        selected_editable_text_count,
        selected_linked_count,
    })
}

/// Compact one-line summary of a character style's overrides for the inspector list.
fn character_style_summary(overrides: &CharacterStyleOverrides) -> String {
    let mut parts: Vec<String> = Vec::new();
    if overrides.bold == Some(true) {
        parts.push("Bold".to_string());
    }
    if overrides.italic == Some(true) {
        parts.push("Italic".to_string());
    }
    if overrides.underline == Some(true) {
        parts.push("Underline".to_string());
    }
    if overrides.strikethrough == Some(true) {
        parts.push("Strike".to_string());
    }
    if let Some(size) = overrides.font_size {
        parts.push(format!("{} pt", size));
    }
    if let Some(scale) = overrides.font_scale {
        parts.push(format!("{}x scale", scale));
    }
    if let Some(tracking) = overrides.tracking_pt {
        parts.push(format!("{} pt tracking", tracking));
    }
    if let Some(spacing) = overrides.word_spacing_pt {
        parts.push(format!("{} pt word spacing", spacing));
    }
    if let Some(shift) = overrides.baseline_shift_pt {
        parts.push(format!("{} pt baseline", shift));
    }
    if overrides.color.is_some() {
        parts.push("Color".to_string());
    }
    if overrides.font_family.is_some() {
        parts.push("Font".to_string());
    }
    if parts.is_empty() {
        "No overrides".to_string()
    } else {
        parts.join(" · ")
    }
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

/// Auto-mode table edits are primary-only in a multi-selection: the primary's content-driven
/// height must not be copied onto other tables, whose rows/cells differ. Enabling, disabling or
/// editing an auto-mode table therefore skips the generic inspector propagation (legacy table
/// edits keep their historical propagation behavior).
fn table_auto_rows_edit_is_primary_only(before: &LayoutElement, after: &LayoutElement) -> bool {
    let before_auto = matches!(
        &before.payload,
        ElementPayload::Table {
            auto_row_heights: true,
            ..
        }
    );
    let after_auto = matches!(
        &after.payload,
        ElementPayload::Table {
            auto_row_heights: true,
            ..
        }
    );
    before_auto || after_auto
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
        PageFormat::A5Portrait => PageFormat::A5Landscape,
        PageFormat::A6Portrait => PageFormat::A6Landscape,
        PageFormat::Photo3RPortrait => PageFormat::Photo3RLandscape,
        PageFormat::Photo4RPortrait => PageFormat::Photo4RLandscape,
        PageFormat::Photo5RPortrait => PageFormat::Photo5RLandscape,
        PageFormat::Photo8RPortrait => PageFormat::Photo8RLandscape,
        PageFormat::Photo10RPortrait => PageFormat::Photo10RLandscape,
        // There is no TabloidLandscape preset; use the equivalent custom size.
        PageFormat::Tabloid => PageFormat::Custom {
            width_pt: dim.y,
            height_pt: dim.x,
        },
        PageFormat::PvcIdSheet => PageFormat::PvcIdSheetLandscape,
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

/// Resolve the target-paper preset for Print Setup's orientation control. Paired formats keep
/// their named portrait/landscape variants; unpaired or custom formats rotate as Custom.
fn print_orientation_target(paper: PageFormat, portrait: bool) -> PageFormat {
    if portrait {
        match paper {
            PageFormat::A4Landscape => PageFormat::A4Portrait,
            PageFormat::A5Landscape => PageFormat::A5Portrait,
            PageFormat::A6Landscape => PageFormat::A6Portrait,
            PageFormat::LetterLandscape => PageFormat::LetterPortrait,
            PageFormat::FolioLandscape => PageFormat::FolioPortrait,
            PageFormat::LegalLandscape => PageFormat::LegalPortrait,
            PageFormat::A3Landscape => PageFormat::A3Portrait,
            PageFormat::Photo3RLandscape => PageFormat::Photo3RPortrait,
            PageFormat::Photo4RLandscape => PageFormat::Photo4RPortrait,
            PageFormat::Photo5RLandscape => PageFormat::Photo5RPortrait,
            PageFormat::Photo8RLandscape => PageFormat::Photo8RPortrait,
            PageFormat::Photo10RLandscape => PageFormat::Photo10RPortrait,
            PageFormat::PvcIdSheetLandscape => PageFormat::PvcIdSheet,
            PageFormat::Custom {
                width_pt,
                height_pt,
            } if width_pt > height_pt => PageFormat::Custom {
                width_pt: height_pt,
                height_pt: width_pt,
            }
            .normalize_standard(),
            p => p,
        }
    } else {
        match paper {
            PageFormat::A4Portrait => PageFormat::A4Landscape,
            PageFormat::A5Portrait => PageFormat::A5Landscape,
            PageFormat::A6Portrait => PageFormat::A6Landscape,
            PageFormat::LetterPortrait => PageFormat::LetterLandscape,
            PageFormat::FolioPortrait => PageFormat::FolioLandscape,
            PageFormat::LegalPortrait => PageFormat::LegalLandscape,
            PageFormat::A3Portrait => PageFormat::A3Landscape,
            PageFormat::Photo3RPortrait => PageFormat::Photo3RLandscape,
            PageFormat::Photo4RPortrait => PageFormat::Photo4RLandscape,
            PageFormat::Photo5RPortrait => PageFormat::Photo5RLandscape,
            PageFormat::Photo8RPortrait => PageFormat::Photo8RLandscape,
            PageFormat::Photo10RPortrait => PageFormat::Photo10RLandscape,
            PageFormat::PvcIdSheet => PageFormat::PvcIdSheetLandscape,
            PageFormat::Custom {
                width_pt,
                height_pt,
            } if height_pt > width_pt => PageFormat::Custom {
                width_pt: height_pt,
                height_pt: width_pt,
            }
            .normalize_standard(),
            p => p,
        }
    }
}

/// Final trim size, enlarged print size, and whether the example is for the first mixed tile.
fn cutting_bleed_preview_sizes(
    settings: &PrintSetupSettings,
    doc: &PublisherDocument,
) -> (egui::Vec2, egui::Vec2, bool) {
    let mixed = settings.layout_mode == PrintLayoutMode::MixedTiles;
    let final_dim = if mixed {
        settings
            .mixed_tiles
            .first()
            .map(|tile| egui::vec2(tile.width_pt, tile.height_pt))
            .unwrap_or_else(|| doc.format.dimensions_pt())
    } else {
        doc.format.dimensions_pt()
    };
    let bleed = settings.effective_cutting_bleed_pt();
    (
        final_dim,
        egui::vec2(final_dim.x + bleed * 2.0_f32, final_dim.y + bleed * 2.0_f32),
        mixed,
    )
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

/// Reproduces the canvas fit semantics for the inspector crop sliders: when a crop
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

/// Center-crop presets shared by the Crop menu and Inspector crop section. `None` means the
/// source image's original aspect ratio.
pub(crate) const CROP_ASPECT_PRESETS: [(&str, Option<f32>); 9] = [
    ("Original", None),
    ("Square 1:1", Some(1.0_f32)),
    ("Landscape 4:3", Some(4.0_f32 / 3.0_f32)),
    ("Landscape 3:2", Some(3.0_f32 / 2.0_f32)),
    ("Landscape 16:9", Some(16.0_f32 / 9.0_f32)),
    ("Landscape 5:4", Some(5.0_f32 / 4.0_f32)),
    ("Portrait 3:4", Some(3.0_f32 / 4.0_f32)),
    ("Portrait 2:3", Some(2.0_f32 / 3.0_f32)),
    ("Portrait 9:16", Some(9.0_f32 / 16.0_f32)),
];

/// Validate an entered custom width:height ratio.
fn custom_crop_aspect(width: f32, height: f32) -> Option<f32> {
    if width.is_finite() && height.is_finite() && width > 0.0_f32 && height > 0.0_f32 {
        let aspect = width / height;
        if aspect.is_finite() && aspect > 0.0_f32 {
            return Some(aspect);
        }
    }
    None
}

/// Aspect-ratio controls in the Crop menu and Inspector. Selecting a ratio enters crop mode
/// with that ratio locked; it does not immediately alter the stored crop. The user then drags
/// the aspect-locked handles and commits with Done Cropping or a canvas click.
fn crop_aspect_ratio_menu(
    ui: &mut egui::Ui,
    source_size: Option<(usize, usize)>,
    crop_aspect_lock: &mut Option<f32>,
    crop_mode: &mut bool,
    custom_aspect: &mut [f32; 2],
) {
    let free_selected = crop_aspect_lock.is_none();
    let free_icon = if free_selected {
        icons::CHECK
    } else {
        icons::UNLOCK
    };
    if ui_kit::menu_item(ui, free_icon, "Free (unlocked)", None).clicked() {
        *crop_aspect_lock = None;
        *crop_mode = true;
        ui.ctx().request_repaint();
        ui.close_menu();
    }
    ui.separator();
    if let Some((source_w, source_h)) = source_size {
        let source_aspect = source_w as f32 / source_h as f32;
        for (label, target_aspect) in CROP_ASPECT_PRESETS {
            let aspect = target_aspect.unwrap_or(source_aspect);
            let selected =
                crop_aspect_lock.is_some_and(|locked| (locked - aspect).abs() <= 1e-4_f32);
            let icon = if selected { icons::CHECK } else { icons::CROP };
            if ui_kit::menu_item(ui, icon, label, None).clicked() {
                *crop_aspect_lock = Some(aspect);
                *crop_mode = true;
                ui.ctx().request_repaint();
                ui.close_menu();
            }
        }
    } else {
        ui.label(ui_kit::text_caption(
            "Load a picture to use aspect-ratio presets.",
        ));
    }
    let active = *crop_aspect_lock;
    let preset_selected = active.is_some_and(|locked| {
        source_size.is_some_and(|(source_w, source_h)| {
            let source_aspect = source_w as f32 / source_h as f32;
            CROP_ASPECT_PRESETS.iter().any(|(_, target_aspect)| {
                let aspect = target_aspect.unwrap_or(source_aspect);
                (locked - aspect).abs() <= 1e-4_f32
            })
        })
    });
    let custom_selected = active.is_some() && !preset_selected;
    ui.separator();
    let custom_label = if custom_selected {
        format!("{}  Custom (width : height)", icons::CHECK)
    } else {
        "Custom (width : height)".to_string()
    };
    ui.label(ui_kit::text_caption(custom_label));
    ui.horizontal(|ui| {
        ui.add_sized(
            [58.0_f32, ui.spacing().interact_size.y],
            egui::DragValue::new(&mut custom_aspect[0])
                .speed(0.1_f32)
                .clamp_range(0.01_f32..=1000.0_f32)
                .min_decimals(1)
                .max_decimals(4),
        )
        .on_hover_text("Custom aspect ratio width");
        ui.label(":");
        ui.add_sized(
            [58.0_f32, ui.spacing().interact_size.y],
            egui::DragValue::new(&mut custom_aspect[1])
                .speed(0.1_f32)
                .clamp_range(0.01_f32..=1000.0_f32)
                .min_decimals(1)
                .max_decimals(4),
        )
        .on_hover_text("Custom aspect ratio height");
        let aspect = custom_crop_aspect(custom_aspect[0], custom_aspect[1]);
        if ui
            .add_enabled(aspect.is_some(), egui::Button::new("Apply"))
            .clicked()
        {
            if let Some(aspect) = aspect {
                *crop_aspect_lock = Some(aspect);
                *crop_mode = true;
                ui.ctx().request_repaint();
                ui.close_menu();
            }
        }
    });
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
            onboarding: self.show_onboarding_dialog,
            about: self.show_about_dialog,
            support: self.show_support_dialog,
            help: self.show_help_guide_dialog,
            pending_close: self.pending_close_tab_idx.is_some(),
            page_rename: self.show_page_rename_dialog,
            data_merge: self.show_data_merge_dialog,
            spread_preview: self.show_spread_preview,
            find_replace: self.show_find_replace_dialog,
            library: self.show_library_dialog,
            style_gallery: self.show_style_gallery,
            chart: self.show_chart_dialog,
            preferences: self.show_preferences_dialog,
            path_nodes: self.show_path_node_dialog,
            export_studio: self.show_export_studio,
            index: self.show_index_dialog,
            xref: self.show_xref_dialog,
            anchor: self.show_anchor_dialog,
            endnote: self.show_endnote_dialog,
            warp: self.show_warp_dialog,
            hyperlink: self.show_hyperlink_dialog,
            cell_hyperlink: self.show_cell_hyperlink_dialog,
            shape_overlay: self.show_shape_overlay_dialog,
            curve: self.show_curve_dialog,
            symbol_rename: self.show_symbol_rename_dialog,
            symbol_manager: self.show_symbol_manager_dialog,
            symbol_template: self.show_symbol_template_dialog,
            spellcheck: self.show_spellcheck_dialog,
            update: self.update_dialog_open,
        }
    }

    fn any_dialog_open(&self) -> bool {
        any_dialog_flag(&self.dialog_flags())
    }

    /// Text-frame property controls clear the inline editor when they change. A control can
    /// commit on focus loss a frame after the user has already started a new edit, so ignore a
    /// commit while that new edit is still acquiring focus.
    pub(crate) fn clear_editing_text_for_property_change(&mut self) {
        if !self.just_started_text_edit {
            self.editing_text_id = None;
        }
    }

    /// Escape closes the topmost dialog / prompt. Returns true if something was closed.
    /// The recovery prompt is mandatory (Recover / Discard only), so Escape is ignored there.
    fn cancel_top_dialog(&mut self) -> bool {
        if self.show_recovery_prompt {
            false
        } else if self.show_find_replace_dialog {
            self.show_find_replace_dialog = false;
            self.find_hits.clear();
            self.find_status.clear();
            true
        } else if self.show_library_dialog {
            self.show_library_dialog = false;
            true
        } else if self.show_style_gallery {
            self.show_style_gallery = false;
            true
        } else if self.show_chart_dialog {
            self.show_chart_dialog = false;
            true
        } else if self.show_path_node_dialog {
            self.show_path_node_dialog = false;
            true
        } else if self.show_export_studio {
            self.show_export_studio = false;
            true
        } else if self.show_index_dialog {
            self.show_index_dialog = false;
            true
        } else if self.show_xref_dialog {
            self.show_xref_dialog = false;
            true
        } else if self.show_anchor_dialog {
            self.show_anchor_dialog = false;
            true
        } else if self.show_endnote_dialog {
            self.show_endnote_dialog = false;
            true
        } else if self.show_warp_dialog {
            self.show_warp_dialog = false;
            true
        } else if self.show_hyperlink_dialog {
            self.show_hyperlink_dialog = false;
            true
        } else if self.show_cell_hyperlink_dialog {
            self.show_cell_hyperlink_dialog = false;
            true
        } else if self.show_shape_overlay_dialog {
            self.show_shape_overlay_dialog = false;
            true
        } else if self.show_curve_dialog {
            self.show_curve_dialog = false;
            true
        } else if self.show_symbol_rename_dialog {
            self.show_symbol_rename_dialog = false;
            true
        } else if self.show_symbol_manager_dialog {
            self.show_symbol_manager_dialog = false;
            true
        } else if self.show_symbol_template_dialog {
            self.show_symbol_template_dialog = false;
            true
        } else if self.show_spellcheck_dialog {
            // Keep the issue list for reopening; the dialog rescans on open.
            self.show_spellcheck_dialog = false;
            self.spell_status.clear();
            true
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
        } else if self.show_preferences_dialog {
            self.show_preferences_dialog = false;
            true
        } else if self.show_onboarding_dialog {
            self.complete_onboarding(false);
            true
        } else if self.show_about_dialog {
            self.show_about_dialog = false;
            true
        } else if self.update_dialog_open {
            self.update_dialog_open = false;
            true
        } else if self.show_support_dialog {
            self.show_support_dialog = false;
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
    pub(crate) fn run_print_diagnostics(&mut self) {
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
    pub(crate) fn open_crash_log_or_app_data(&mut self) {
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

    /// Rebuild the on-disk system-font index and make it available immediately.
    pub(crate) fn rebuild_font_cache(&mut self) -> bool {
        let cache = FontCache::build_and_save();
        let count = cache.fonts.len();
        let mut names: Vec<String> = cache.fonts.iter().map(|f| f.family.clone()).collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup();
        self.font_cache = cache;
        self.system_font_list = names;
        self.notify(format!(
            "Rebuilt font cache ({} fonts) - available immediately",
            count
        ));
        true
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
        // Turning auto-fit rows on/off changes the primary table's height; copying that height (or
        // the mode) onto other selected tables would distort their own rows. Keep these edits on
        // the primary table; legacy tables still propagate as before.
        let propagate =
            propagate && !table_auto_rows_edit_is_primary_only(&edit.before, &edit.after);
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
    pub(crate) fn paste_with_os_text(&mut self, ctx: &egui::Context) {
        let text = os_clipboard_text();
        let pointer = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()));
        self.paste_clipboard_content_at(text, pointer);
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

    fn push_page_numbering_pre_edit_undo(
        &mut self,
        before_numbering: PageNumberingSettings,
        before_sections: Vec<PageSection>,
    ) {
        self.snapshot_for_undo();
        if let Some(undo_doc) = self.undo_stack.last_mut() {
            undo_doc.page_numbering = before_numbering;
            undo_doc.sections = before_sections;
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

impl OxidePublisherApp {
    /// Execute one Style Manager button action after the window closure released its borrow.
    /// Document mutations go through the normal app methods (one undo snapshot, dirty/preflight
    /// invalidation, status notification).
    fn run_style_manager_action(&mut self, action: StyleManagerAction) {
        let Some(style_id) = self.style_manager_selected_id else {
            return;
        };
        match action {
            StyleManagerAction::Rename => {
                let name = self.style_manager_name_buffer.clone();
                if let Ok(applied) = self.rename_text_style(style_id, &name) {
                    self.style_manager_name_buffer = applied.clone();
                    self.style_manager_base_name = applied;
                }
            }
            StyleManagerAction::ApplyChanges => {
                let edited = self.style_manager_style.clone();
                let based_on = self.style_manager_based_on;
                let next_style = self.style_manager_next_style;
                if self
                    .update_text_style_definition_with_based_on_and_next_style(
                        style_id, &edited, based_on, next_style,
                    )
                    .is_ok()
                {
                    self.style_manager_load_editor();
                }
            }
            StyleManagerAction::Duplicate => {
                if let Ok(new_id) = self.duplicate_text_style(style_id) {
                    self.style_manager_selected_id = Some(new_id);
                    self.style_manager_load_editor();
                }
            }
            StyleManagerAction::Delete => {
                let name = self
                    .doc
                    .text_style_by_id(style_id)
                    .map(|style| style.name.clone());
                if self.delete_text_style(style_id) {
                    self.style_manager_selected_id =
                        self.doc.text_styles.first().map(|style| style.id);
                    self.style_manager_load_editor();
                    self.style_manager_status = format!(
                        "Deleted paragraph style \"{}\". Linked frames keep their current look.",
                        name.unwrap_or_default()
                    );
                } else {
                    self.style_manager_status = TextStyleManagerError::NotFound.message();
                }
            }
            StyleManagerAction::ApplyToSelection => {
                let Some(name) = self
                    .doc
                    .text_style_by_id(style_id)
                    .map(|style| style.name.clone())
                else {
                    self.style_manager_status = TextStyleManagerError::NotFound.message();
                    return;
                };
                let count = self.apply_text_style_to_selection(style_id);
                if count == 0 {
                    self.style_manager_status =
                        "No text frame was linked. Select one or more text frames first."
                            .to_string();
                } else {
                    self.style_manager_status = format!(
                        "Applied paragraph style \"{}\" to {} frame(s).",
                        name, count
                    );
                }
            }
            StyleManagerAction::UpdateFromSelection => {
                if self.update_text_style_from_selection(style_id).is_ok() {
                    self.style_manager_load_editor();
                }
            }
        }
    }

    /// Execute one Character Style Manager button action after the window closure released its
    /// borrow. Document mutations go through the normal app methods (one undo snapshot,
    /// dirty/preflight invalidation, status notification).
    fn run_character_style_manager_action(&mut self, action: CharacterStyleManagerAction) {
        let Some(style_id) = self.character_style_manager_selected_id else {
            return;
        };
        match action {
            CharacterStyleManagerAction::Rename => {
                let name = self.character_style_manager_name_buffer.clone();
                if let Ok(applied) = self.rename_character_style(style_id, &name) {
                    self.character_style_manager_name_buffer = applied.clone();
                    self.character_style_manager_base_name = applied;
                }
            }
            CharacterStyleManagerAction::ApplyChanges => {
                let edited = self.character_style_manager_overrides.clone();
                if self
                    .update_character_style_overrides(style_id, &edited)
                    .is_ok()
                {
                    self.character_style_manager_load_editor();
                }
            }
            CharacterStyleManagerAction::Duplicate => {
                if let Ok(new_id) = self.duplicate_character_style(style_id) {
                    self.character_style_manager_selected_id = Some(new_id);
                    self.character_style_manager_load_editor();
                }
            }
            CharacterStyleManagerAction::Delete => {
                let name = self
                    .doc
                    .character_style_by_id(style_id)
                    .map(|style| style.name.clone());
                let usage = self.doc.character_style_usage(style_id);
                if self.delete_character_style(style_id) {
                    self.character_style_manager_selected_id =
                        self.doc.character_styles.first().map(|style| style.id);
                    self.character_style_manager_load_editor();
                    self.character_style_manager_status = format!(
                        "Deleted character style \"{}\" ({}; ranges fall back to the base style).",
                        name.unwrap_or_default(),
                        character_style_delete_effect_label(usage)
                    );
                } else {
                    self.character_style_manager_status =
                        CharacterStyleManagerError::NotFound.message();
                }
            }
            CharacterStyleManagerAction::ApplyToSelection => {
                let Some(name) = self
                    .doc
                    .character_style_by_id(style_id)
                    .map(|style| style.name.clone())
                else {
                    self.character_style_manager_status =
                        CharacterStyleManagerError::NotFound.message();
                    return;
                };
                if self.apply_character_style_to_text_selection(style_id) {
                    let usage = self.doc.character_style_usage(style_id);
                    self.character_style_manager_status = format!(
                        "Applied character style \"{}\" to the selected text (now {}).",
                        name,
                        character_style_usage_label(usage)
                    );
                } else {
                    self.character_style_manager_status = "No text is selected. Click a text frame, drag to select text, then click Apply to Selection.".to_string();
                }
            }
        }
    }
}

// 7. APPLICATION UI UPDATE LOOP & DUAL-TIER WORKSPACE
// ============================================================================

impl eframe::App for OxidePublisherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.restore_window_maximized {
            self.restore_window_maximized = false;
            // Some window managers ignore a startup "maximized" hint when an explicit
            // position/size is also supplied; applying it once after creation is reliable.
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        self.remember_window_geometry(ctx);
        self.update_ui(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.studio_settings.save();
    }
}

impl OxidePublisherApp {
    /// Full application UI update, independent of the eframe frame handle so tests can drive the
    /// real panel/canvas stack headlessly.
    pub(crate) fn update_ui(&mut self, ctx: &egui::Context) {
        self.open_pending_initial_project();
        if !self.doc.chart_groups.is_empty() {
            let active_chart_groups: std::collections::HashSet<u64> =
                self.doc.element_groups.values().copied().collect();
            self.doc
                .chart_groups
                .retain(|group_id, _| active_chart_groups.contains(group_id));
        }
        if self.doc.refresh_smart_connectors() {
            self.invalidate_dirty_cache();
            self.print_preview_tex = None;
        }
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
        self.poll_updates(ctx);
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
            let tex_id = format!(
                "{}::{:?}::{:016x}",
                res.cache_key.0, res.cache_key.1, res.cache_key.2
            );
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

        // 1b. Background Auto-Save at the interval configured in Preferences when any tab has
        // unsaved edits. autosave_now() atomically writes the whole multi-tab session; failures
        // are surfaced.
        if self.studio_settings.autosave_enabled
            && self.last_autosave.elapsed().as_secs()
                >= self.studio_settings.effective_autosave_interval_secs()
        {
            self.last_autosave = Instant::now();
            if self.has_any_unsaved_changes() && !self.autosave_now() {
                self.notify("Auto-save failed — could not write recovery data");
            }
        }

        // 1c. Optional post-edit refresh of generated TOC/Index tables and note frames.
        if self.studio_settings.auto_refresh_generated_content {
            if self.last_generated_auto_refresh.elapsed() >= std::time::Duration::from_millis(1500)
            {
                self.last_generated_auto_refresh = Instant::now();
                if !modal_open
                    && self.editing_text_id.is_none()
                    && self.editing_table_cell.is_none()
                    && !self.selection_touches_generated_content()
                {
                    let _ = self.refresh_generated_content_before_save();
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(1500));
        }

        // 2. Intercept window close request. While a dialog / prompt is open the close request is
        // cancelled so the user must resolve the dialog first; otherwise guard unsaved work.
        if ctx.input(|i| i.viewport().close_requested()) {
            if modal_open {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.studio_settings.confirm_unsaved_on_exit && self.has_any_unsaved_changes()
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.show_exit_confirmation_dialog = true;
                modal_open = true;
            } else if self.has_any_unsaved_changes() {
                // Explicitly opted out of the close prompt: keep recovery data so the next
                // launch can still recover unsaved work, then allow the window to close.
                let _ = self.autosave_now();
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
        } else if self.show_assets_fonts_window
            && !modal_open
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && !ctx.memory(|m| m.any_popup_open())
        {
            // Assets & Fonts is a non-modal tool window (like Navigation/Statistics), so give
            // it the same Esc-to-close convenience without gating shortcuts or other dialogs.
            self.show_assets_fonts_window = false;
        } else if self.show_history_window
            && !modal_open
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && !ctx.memory(|m| m.any_popup_open())
        {
            self.show_history_window = false;
        } else if self.show_style_manager
            && !modal_open
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && !ctx.memory(|m| m.any_popup_open())
        {
            // Non-modal tool window: Esc closes only the Style Manager and never gates other
            // dialogs or global shortcuts.
            self.show_style_manager = false;
        } else if self.show_character_style_manager
            && !modal_open
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && !ctx.memory(|m| m.any_popup_open())
        {
            // Non-modal Character Style Manager: Esc closes only this window.
            self.show_character_style_manager = false;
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
            // The Find & Replace dialog autofocuses its query field on the frame it opens
            // (Ctrl+F / Edit menu), consuming `find_focus_requested`. The modal transition runs
            // on the following frame and surrenders that focus, so request one re-focus.
            if self.show_find_replace_dialog {
                self.find_focus_requested = true;
            }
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
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Comma)) {
                self.show_preferences_dialog = true;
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
                self.new_blank_document_with_preferences();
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
                let pointer =
                    ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()));
                self.paste_clipboard_content_at(Some(p_text), pointer);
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
                self.crop_aspect_lock = None;
                self.active_crop_handle = None;
                self.crop_initial_full_rect = None;
                self.notify("Crop Applied");
            }

            let ctrl = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
            // Find & Replace is intentionally available while typing/inline-editing (unlike the
            // canvas tool shortcuts); it is still inside the outer modal/popup gate above.
            if ctrl && ctx.input(|i| !i.modifiers.shift && i.key_pressed(egui::Key::F)) {
                self.show_find_replace_dialog = true;
                self.find_focus_requested = true;
                self.library_status.clear();
            }
            // F7 opens Spellcheck from anywhere, including while typing/editing.
            if ctx.input(|i| i.key_pressed(egui::Key::F7)) {
                self.spellcheck_open();
            }
            if !is_typing {
                if ctrl && ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::I)) {
                    self.select_all_pictures();
                }
                if ctrl && ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::T)) {
                    self.select_all_text_frames();
                }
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
                    self.paste_with_os_text(ctx);
                    handled_paste_event = true;
                }
            }

            // Fallback for Windows: egui-winit swallows Ctrl+V when the OS clipboard
            // holds an image (CF_DIB/PNG/CF_HDROP) without CF_UNICODETEXT.
            #[cfg(target_os = "windows")]
            {
                if ctrl_v_poll_edge
                    && !handled_paste_event
                    // A canvas inline text/table edit cannot receive an image from TextEdit.
                    // Finish that edit and let paste create a picture frame instead of silently
                    // dropping the gesture. Other focused text widgets still keep native paste.
                    && (!is_typing
                        || self.editing_text_id.is_some()
                        || self.editing_table_cell.is_some())
                    && ctx.input(|i| i.focused)
                    && !windows_clipboard_has_text()
                {
                    let pointer =
                        ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()));
                    self.paste_clipboard_content_at(None, pointer);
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
                let alt_open_b = ctx.input(|i| i.modifiers.alt && !i.modifiers.ctrl && !i.modifiers.shift && (i.key_pressed(egui::Key::OpenBracket) || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::OpenBracket, pressed: true, modifiers, .. } if modifiers.alt && !modifiers.ctrl && !modifiers.shift))));
                let alt_close_b = ctx.input(|i| i.modifiers.alt && !i.modifiers.ctrl && !i.modifiers.shift && (i.key_pressed(egui::Key::CloseBracket) || i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::CloseBracket, pressed: true, modifiers, .. } if modifiers.alt && !modifiers.ctrl && !modifiers.shift))));
                if ctrl_shift_close_b {
                    self.bring_to_front();
                } else if ctrl_shift_open_b {
                    self.send_to_back();
                } else if ctrl_open_b {
                    self.adjust_selected_font_size(-1.0_f32);
                } else if ctrl_close_b {
                    self.adjust_selected_font_size(1.0_f32);
                } else if alt_close_b {
                    self.bring_forward();
                } else if alt_open_b {
                    self.send_backward();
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
                // GIMP-Style Eyedropper Shortcut: 'I' (plain key only, so Ctrl+Shift+I can
                // select all images without also toggling the eyedropper).
                let plain_i = !ctx.input(|i| {
                    i.modifiers.ctrl || i.modifiers.command || i.modifiers.alt || i.modifiers.shift
                });
                if plain_i && ctx.input(|i| i.key_pressed(egui::Key::I)) {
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
                // Explorer/OLE drops do not carry a pointer position in winit's DroppedFile
                // event, and egui's last pointer position can be stale from before the drag.
                // Prefer the real OS cursor when the window/viewport rect is known.
                let drop_screen = os_cursor_viewport_pos(ctx).or_else(|| {
                    ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()))
                });
                self.handle_dropped_files_at(dropped_paths, drop_screen);
            }
            if has_hovered && !modal_open {
                egui::Area::new(egui::Id::new("oxide_drop_files_overlay"))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                    .interactable(false)
                    .show(ctx, |ui| {
                        let content_width =
                            drop_overlay_content_width(ui.ctx().screen_rect().width());
                        egui::Frame::none()
                            .fill(pal.deck_bg)
                            .stroke(egui::Stroke::new(2.0_f32, pal.accent))
                            .rounding(egui::Rounding::same(12.0_f32))
                            .inner_margin(egui::Margin::same(22.0_f32))
                            .show(ui, |ui| {
                                ui.set_width(content_width);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new(icons::IMAGE)
                                            .size(36.0_f32)
                                            .color(pal.accent),
                                    );
                                    ui.label(
                                        egui::RichText::new("Drop files to add")
                                            .font(semibold_font(TYPE_TITLE))
                                            .color(pal.text_main),
                                    );
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        "Images place on the canvas",
                                    ));
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        "DOCX imports as pages  •  .oxpub opens as a project",
                                    ));
                                });
                            });
                    });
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
                                ElementPayload::TextFrame { .. } => {
                                    if e.visible && !self.element_is_locked_for_edit(e) {
                                        1u8
                                    } else {
                                        0u8
                                    }
                                }
                                ElementPayload::Table { .. } => 2u8,
                                _ => 0u8,
                            })
                            .unwrap_or(0u8)
                    };
                    if kind == 1 {
                        let (head, threaded, head_container, chain) = {
                            let scope = crate::text_story::StoryScope::new(&self.doc);
                            let (head, chain) = scope.chain(id);
                            (head, head != id, scope.container_of(head), chain)
                        };
                        let last_frame = chain.last().copied().unwrap_or(head);
                        let last_container = {
                            let scope = crate::text_story::StoryScope::new(&self.doc);
                            scope.container_of(last_frame)
                        };
                        self.snapshot_for_undo();
                        // F2 opens the story at its end. For a cross-page story, move to the last
                        // linked frame so typing continues where the story leaves off instead of
                        // bouncing back to the head page.
                        if !self.doc.editing_master_page {
                            if let Some(crate::text_story::StoryContainer::Page(page_index)) =
                                last_container
                            {
                                if page_index < self.doc.pages.len()
                                    && page_index != self.doc.active_page_idx
                                {
                                    self.doc.active_page_idx = page_index;
                                    self.scroll_to_page_idx = Some(page_index);
                                    self.selected_page_indices.clear();
                                    self.selected_page_indices.insert(page_index);
                                    self.page_selection_anchor = Some(page_index);
                                }
                            }
                        }
                        // Editing text requires the Pointer interaction mode; otherwise a later
                        // border click would draw another element instead of selecting the frame.
                        self.active_tool = ToolKind::Pointer;
                        let active_container = if self.doc.editing_master_page {
                            crate::text_story::StoryContainer::Master
                        } else {
                            crate::text_story::StoryContainer::Page(self.doc.active_page_idx)
                        };
                        let selection = if head_container == Some(active_container) {
                            head
                        } else {
                            last_frame
                        };
                        self.select_single(Some(selection));
                        self.editing_table_cell = None;
                        self.just_started_table_edit = false;
                        self.editing_text_id = Some(head);
                        self.just_started_text_edit = true;
                        self.text_edit_selection = None;
                        self.text_edit_frame_id = None;
                        self.text_edit_caret = None;
                        self.text_edit_preferred_frame = Some(last_frame);
                        self.text_edit_seed_fresh = true;
                        if threaded {
                            self.notify("Editing Threaded Story (Esc to finish)");
                        } else {
                            self.notify("Editing Text (Esc to finish)");
                        }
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
                        self.crop_aspect_lock = None;
                        self.active_crop_handle = None;
                        self.crop_initial_full_rect = None;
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
                // Facing Pages hides in master-page editing; refit so the canvas re-centers for
                // the single master page and again for the spread on returning to normal view.
                if self.show_facing_pages {
                    self.first_frame_fit = true;
                }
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

                // Menus read as a calm text bar at rest; the standard hover/open treatment returns
                // when a menu is used. Scoped so buttons elsewhere keep their filled style.
                ui.scope(|ui| {
                    let visuals = ui.visuals_mut();
                    visuals.widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
                    visuals.widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                    visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;

                scrollable_menu_button(ui, "File", "top_file_menu_scroll", |ui| {
                    ui.menu_button(format!("{}  New", icons::NEW), |ui| {
                        if ui_kit::menu_item(ui, icons::NEW, "New Blank Document", Some("Ctrl+N")).clicked() {
                            self.new_blank_document_with_preferences();
                            ui.close_menu();
                        }
                        ui.separator();
                        ui.menu_button(format!("{}  Rush ID Templates", icons::PAGES), |ui| {
                            for template in crate::builtin_templates::RUSH_ID_TEMPLATES {
                                if ui_kit::menu_item(ui, icons::PAGE, template.name, None)
                                    .on_hover_text(template.description)
                                    .clicked()
                                {
                                    if let Err(err) = self.open_builtin_rush_id_template(template) {
                                        self.notify(format!("Could not open Rush ID template: {}", err));
                                    }
                                    ui.close_menu();
                                }
                            }
                        });
                        let custom_templates = library::list_templates();
                        if !custom_templates.is_empty() {
                            ui.separator();
                            ui.label(egui::RichText::new("Custom Templates").size(10.5_f32).color(pal.text_muted));
                            for entry in custom_templates {
                                let name = entry.name.clone();
                                let label = format!(
                                    "{}  ({} page{})",
                                    name,
                                    entry.page_count,
                                    if entry.page_count == 1 { "" } else { "s" }
                                );
                                if ui_kit::menu_item(ui, icons::PAGE, &label, None).clicked()
                                    && self.open_custom_template(&name).is_ok()
                                {
                                    ui.close_menu();
                                }
                            }
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::STAR, "Templates & Snippets...", None).clicked() {
                            self.show_library_dialog = true;
                            self.library_status.clear();
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(format!("{}  Open", icons::OPEN), |ui| {
                        if ui_kit::menu_item(ui, icons::OPEN, "Open Project...", Some("Ctrl+O")).clicked() {
                            self.open_project();
                            ui.close_menu();
                        }
                        let recents = self.studio_settings.recent_files.clone();
                        if !recents.is_empty() {
                            ui.separator();
                            for rp in &recents {
                                let label = std::path::Path::new(rp).file_name().and_then(|n| n.to_str()).unwrap_or(rp.as_str());
                                if ui.button(label).on_hover_text(rp).clicked() {
                                    self.open_project_from_path(rp);
                                    ui.close_menu();
                                }
                            }
                        }
                        if self.autosave_available() {
                            ui.separator();
                            if ui_kit::menu_item(ui, icons::ROTATE_CCW, "Recover Auto-Save", None)
                                .on_hover_text("Restore the auto-saved multi-tab session or legacy auto-save")
                                .clicked()
                            {
                                // recover_autosave() notifies when recovery is refused (e.g. unsaved work).
                                let _ = self.recover_autosave();
                                ui.close_menu();
                            }
                        }
                    });
                    ui.menu_button(format!("{}  Save", icons::SAVE), |ui| {
                        if ui_kit::menu_item(ui, icons::SAVE, "Save Project", Some("Ctrl+S")).clicked() {
                            self.save_project();
                            self.clear_autosave_if_workspace_clean();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::SAVE, "Save Project As...", Some("Ctrl+Shift+S")).clicked() {
                            self.save_project_as();
                            self.clear_autosave_if_workspace_clean();
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    ui.menu_button(format!("{}  Import", icons::OPEN), |ui| {
                        if ui_kit::menu_item(ui, icons::OPEN, "Import Word Document (.docx)...", None)
                            .on_hover_text("Convert Word paragraphs, styles, tables, images and page setup into editable Publisher pages")
                            .clicked()
                        {
                            self.import_docx();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::PDF, "Import PDF Pages...", None)
                            .on_hover_text("Render selected pages at 150/300/600 DPI into a new document or the current page")
                            .clicked()
                        {
                            self.import_pdf_pages();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::CSV, "Load CSV Data Merge ({#column})...", None)
                            .on_hover_text("Load a .csv file to populate {#column_name} tokens across pages and N-Up tiles")
                            .clicked()
                        {
                            self.load_csv_data_merge();
                            ui.close_menu();
                        }
                        if !self.doc.csv_rows.is_empty() {
                            let clear_label = format!("Clear CSV Data ({} rows)", self.doc.csv_rows.len());
                            if ui_kit::menu_item(ui, icons::CLOSE, &clear_label, None).clicked() {
                                self.snapshot_for_undo();
                                self.doc.csv_headers.clear();
                                self.doc.csv_rows.clear();
                                self.print_preview_tex = None;
                                self.preflight_dirty = true;
                                self.notify("Cleared CSV Data Merge");
                                ui.close_menu();
                            }
                        }
                    });
                    ui.menu_button(format!("{}  Export", icons::EXPORT), |ui| {
                        if ui_kit::menu_item(ui, icons::EXPORT, "Export Page Proof (300 DPI PNG / JPG)...", None)
                            .on_hover_text("Export current page at 300 DPI for client approval")
                            .clicked()
                        {
                            self.export_page_proof_image();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::FOLDER, "Data Merge & Batch Export...", None)
                            .on_hover_text("Preview CSV rows and export one PDF per row into an output folder")
                            .clicked()
                        {
                            self.show_data_merge_dialog = true;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::PDF, "Export Studio...", None)
                            .on_hover_text("Choose a screen, office print, press, grayscale, or flattened archival profile")
                            .clicked()
                        {
                            self.show_export_studio = true;
                            ui.close_menu();
                        }
                        let export_label = match self.print_setup_settings.layout_mode {
                            PrintLayoutMode::OnePagePerSheet => "Export PDF (Single Page)",
                            PrintLayoutMode::Booklet => "Export Booklet PDF",
                            PrintLayoutMode::MultipleCopiesPerSheet
                            | PrintLayoutMode::MultiplePagesPerSheet
                            | PrintLayoutMode::MixedTiles => "Export PDF (Multi-Up Tiled Layout)",
                        };
                        if ui
                            .add_enabled_ui(!job_active, |ui| {
                                ui_kit::menu_item(ui, icons::PDF, export_label, Some("Ctrl+E"))
                            })
                            .inner
                            .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                            .clicked()
                        {
                            self.export_pdf_to_file(true);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled_ui(!job_active, |ui| {
                                ui_kit::menu_item(ui, icons::PDF, "Export Single Pages PDF (1:1 per page)...", None)
                            })
                            .inner
                            .on_hover_text("Exports every document page 1:1, ignoring multi-up/booklet layout. In One Page per Sheet layout, the print range applies; otherwise all pages are exported.")
                            .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                            .clicked()
                        {
                            self.export_single_pages_pdf_to_file(true);
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(format!("{}  Print", icons::PRINT), |ui| {
                        if ui_kit::menu_item(ui, icons::PRINT, "Print...", Some("Ctrl+P")).clicked() {
                            self.print_document();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::PRINT, "Print & Multi-Up Layout Setup...", None).clicked() {
                            self.open_print_setup_dialog();
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::CLOSE, "Close", Some("Ctrl+W")).clicked() {
                        self.request_close_tab(self.active_tab_idx);
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::ARROW_RIGHT, "Exit", None).clicked() {
                        if self.has_any_unsaved_changes() {
                            self.show_exit_confirmation_dialog = true;
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.close_menu();
                    }
                });

                scrollable_menu_button(ui, "Edit", "top_edit_menu_scroll", |ui| {
                    if ui_kit::menu_item(ui, icons::ROTATE_CCW, "Undo", Some("Ctrl+Z")).clicked() { self.undo(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ROTATE_CW, "Redo", Some("Ctrl+Y")).clicked() { self.redo(); ui.close_menu(); }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::TRIM, "Cut", Some("Ctrl+X")).clicked() { self.cut_selected(Some(ctx)); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::COPY, "Copy", Some("Ctrl+C")).clicked() { self.copy_selected(Some(ctx)); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::NEW, "Paste", Some("Ctrl+V")).clicked() { self.paste_with_os_text(ctx); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::COPY, "Duplicate", Some("Ctrl+D")).clicked() { self.duplicate_selected(); ui.close_menu(); }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::TRASH, "Delete", Some("Del")).clicked() { self.delete_selected(); ui.close_menu(); }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::SEARCH, "Find & Replace...", Some("Ctrl+F")).clicked() {
                        self.show_find_replace_dialog = true;
                        self.find_focus_requested = true;
                        self.library_status.clear();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::CHECK, "Spellcheck...", Some("F7")).clicked() {
                        self.spellcheck_open();
                        ui.close_menu();
                    }
                    ui.menu_button(format!("{}  Select All", icons::SELECT), |ui| {
                        if ui_kit::menu_item(ui, icons::SELECT, "All Objects", Some("Ctrl+A")).clicked() {
                            self.select_all_objects();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::IMAGE, "Images", Some("Ctrl+Shift+I")).clicked() {
                            self.select_all_pictures();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::TEXT, "Text Frames", Some("Ctrl+Shift+T")).clicked() {
                            self.select_all_text_frames();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::RECTANGLE, "Shapes", None).clicked() {
                            self.select_all_shapes();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::TABLE, "Tables", None).clicked() {
                            self.select_all_tables();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::OBJECTS, "Same Type as Primary", None).clicked() {
                            self.select_all_same_type();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::LAYERS, "Active Layer", None).clicked() {
                            self.select_all_on_active_layer();
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::SETTINGS, "Preferences...", Some("Ctrl+,"))
                        .on_hover_text(
                            "Defaults for measurement, picture ratio locking, appearance, snapping, autosave and updates",
                        )
                        .clicked()
                    {
                        self.show_preferences_dialog = true;
                        ui.close_menu();
                    }
                });

                scrollable_menu_button(ui, "Insert", "top_insert_menu_scroll", |ui| {
                    ui.menu_button(format!("{}  Tables & Charts", icons::TABLE), |ui| {
                        if ui_kit::menu_item(ui, icons::TABLE, "Table Grid (3 × 3)", None).clicked() {
                            self.insert_table_direct(3, 3);
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::TABLE, "Chart...", None)
                            .on_hover_text("Insert a native grouped bar, stacked bar, or line chart")
                            .clicked()
                        {
                            self.open_new_chart_dialog();
                            ui.close_menu();
                        }
                        if self.selected_chart_group().is_some()
                            && ui_kit::menu_item(ui, icons::TABLE, "Edit Selected Chart...", None).clicked()
                        {
                            self.open_edit_chart_dialog();
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(format!("{}  Shapes", icons::RECTANGLE), |ui| {
                        if ui_kit::menu_item(ui, icons::RECTANGLE, "Rectangle", None).clicked() { self.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::ROUNDED_RECT, "Rounded Rectangle", None).clicked() { self.insert_shape_direct(ShapeKind::RoundedRect { corner_radius: 16.0 }, "Rounded Rectangle"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::ELLIPSE, "Ellipse / Circle", None).clicked() { self.insert_shape_direct(ShapeKind::Ellipse, "Circle"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::TRIANGLE, "Triangle", None).clicked() { self.insert_shape_direct(ShapeKind::Triangle, "Triangle"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::DIAMOND, "Diamond", None).clicked() { self.insert_shape_direct(ShapeKind::Diamond, "Diamond"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::STAR, "5-Point Star", None).clicked() { self.insert_shape_direct(ShapeKind::Star5, "Star"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::HEXAGON, "Hexagon", None).clicked() { self.insert_shape_direct(ShapeKind::Hexagon, "Hexagon"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::OCTAGON, "Octagon", None).clicked() { self.insert_shape_direct(ShapeKind::Octagon, "Octagon"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::CALLOUT, "Speech Bubble (Callout)", None).clicked() { self.insert_shape_direct(ShapeKind::Callout, "Speech Bubble"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::HEART, "Heart", None).clicked() { self.insert_shape_direct(ShapeKind::Heart, "Heart"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::CLOUD, "Cloud Shape", None).clicked() { self.insert_shape_direct(ShapeKind::Cloud, "Cloud"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::RECTANGLE, "Ribbon Banner", None).clicked() { self.insert_shape_direct(ShapeKind::RibbonBanner, "Ribbon Banner"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::STAR, "4-Point Star (Sparkle)", None).clicked() { self.insert_shape_direct(ShapeKind::Star4, "4-Point Star"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::STAR, "6-Point Star (Seal)", None).clicked() { self.insert_shape_direct(ShapeKind::Star6, "6-Point Star"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::RECTANGLE, "Parallelogram", None).clicked() { self.insert_shape_direct(ShapeKind::Parallelogram, "Parallelogram"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::TRIANGLE, "Trapezoid", None).clicked() { self.insert_shape_direct(ShapeKind::Trapezoid, "Trapezoid"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::PLUS, "Cross / Plus", None).clicked() { self.insert_shape_direct(ShapeKind::Cross, "Cross"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::ELLIPSE, "Cylinder", None).clicked() { self.insert_shape_direct(ShapeKind::Cylinder, "Cylinder"); ui.close_menu(); }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::LINE, "Straight Line", None).clicked() { self.insert_shape_direct(ShapeKind::Line, "Line"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::ARROW, "Vector Arrow (Right)", None).clicked() { self.insert_shape_direct(ShapeKind::Arrow, "Arrow Right"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::ARROW_LEFT, "Vector Arrow (Left)", None).clicked() { self.insert_shape_direct(ShapeKind::ArrowLeft, "Arrow Left"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::DIMENSION, "Double-Headed Arrow", None).clicked() { self.insert_shape_direct(ShapeKind::DoubleArrow, "Double Arrow"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::DIMENSION, "Dimension Line", None).clicked() { self.insert_shape_direct(ShapeKind::DimensionLine, "Dimension Line"); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::LINK, "Orthogonal Connector", None).clicked() { self.insert_shape_direct(ShapeKind::OrthogonalConnector, "Orthogonal Connector"); ui.close_menu(); }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::FILL, "Shape Color Overlay...", None)
                            .on_hover_text("Apply a non-destructive color overlay to the selected shape's fill and stroke")
                            .clicked()
                        {
                            let overlay = self.selected_shape_overlay().unwrap_or_default();
                            self.shape_overlay_color = overlay.color;
                            self.shape_overlay_color[3] = 255;
                            self.shape_overlay_opacity = overlay.opacity * 100.0_f32;
                            self.shape_overlay_blend = overlay.blend;
                            self.show_shape_overlay_dialog = true;
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(format!("{}  References & Notes", icons::LINK), |ui| {
                        if ui_kit::menu_item(ui, icons::TABLE, "Table of Contents", None)
                            .on_hover_text("Generate an editable contents table from Heading 1..6 paragraph styles")
                            .clicked()
                        {
                            self.insert_table_of_contents();
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::TABLE, "Index...", None)
                            .on_hover_text("Build an index table for terms you choose from the document text")
                            .clicked()
                        {
                            self.show_index_dialog = true;
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::ROTATE_CW, "Update Generated Tables", None)
                            .on_hover_text("Refresh Table of Contents and Index rows from current document content")
                            .clicked()
                        {
                            self.refresh_generated_tables();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::LINK, "Cross-Reference...", None)
                            .on_hover_text("Insert a live page reference to a heading (Heading 1..6)")
                            .clicked()
                        {
                            self.show_xref_dialog = true;
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::LINK, "Hyperlink...", None)
                            .on_hover_text("Attach or remove an external URL on the selected object")
                            .clicked()
                        {
                            self.hyperlink_buffer = self.selected_hyperlink_url().unwrap_or_default();
                            self.show_hyperlink_dialog = true;
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::LINK, "Table Cell Hyperlink...", None)
                            .on_hover_text("Attach or remove an external URL on exactly one selected table cell")
                            .clicked()
                        {
                            if self.selected_table_cell_address().is_some() {
                                self.cell_hyperlink_buffer = self.selected_cell_hyperlink_url().unwrap_or_default();
                                self.show_cell_hyperlink_dialog = true;
                            } else {
                                self.notify("Select exactly one table cell first");
                            }
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::LINK, "Anchors...", None)
                            .on_hover_text("Create, retarget, or remove user-named anchors")
                            .clicked()
                        {
                            self.show_anchor_dialog = true;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::TABLE, "Endnotes...", None)
                            .on_hover_text("Manage endnote text, markers, and the endnotes list")
                            .clicked()
                        {
                            self.show_endnote_dialog = true;
                            self.endnote_snapshot_taken = false;
                            ui.close_menu();
                        }
                    });
                    ui.menu_button(format!("{}  Page Numbers & Serial Numbers", icons::PAGE), |ui| {
                        if ui_kit::menu_item(ui, icons::TEXT_LEFT, "Top Left ({#page})", None).clicked() { self.insert_page_number_box(egui::Align2::LEFT_TOP); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::TEXT_CENTER, "Top Center ({#page})", None).clicked() { self.insert_page_number_box(egui::Align2::CENTER_TOP); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::TEXT_RIGHT, "Top Right ({#page})", None).clicked() { self.insert_page_number_box(egui::Align2::RIGHT_TOP); ui.close_menu(); }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::TEXT_LEFT, "Bottom Left ({#page})", None).clicked() { self.insert_page_number_box(egui::Align2::LEFT_BOTTOM); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::TEXT_CENTER, "Bottom Center ({#page})", None).clicked() { self.insert_page_number_box(egui::Align2::CENTER_BOTTOM); ui.close_menu(); }
                        if ui_kit::menu_item(ui, icons::TEXT_RIGHT, "Bottom Right ({#page})", None).clicked() { self.insert_page_number_box(egui::Align2::RIGHT_BOTTOM); ui.close_menu(); }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::PAGE, "Serial Number Decal ({#serial})", None).clicked() { self.insert_serial_decal_box(); ui.close_menu(); }
                        ui.separator();
                        if ui_kit::menu_item(ui, icons::SETTINGS, "Format Page Numbers...", None).clicked() {
                            self.show_page_number_dialog = true;
                            ui.close_menu();
                        }
                    });
                    let symbol_items: Vec<(u64, String)> = self
                        .doc
                        .symbols
                        .iter()
                        .map(|(id, symbol)| (*id, symbol.name.clone()))
                        .collect();
                    let selected_symbol = self.selected_symbol_instance().map(|(_, id)| id);
                    ui.menu_button(format!("{}  Symbols", icons::GROUP), |ui| {
                        if ui_kit::menu_item(ui, icons::FADERS, "Manage Symbols...", None)
                            .on_hover_text("List symbol definitions, instance counts, insert/rename/delete actions")
                            .clicked()
                        {
                            self.show_symbol_manager_dialog = true;
                            ui.close_menu();
                        }
                        if ui_kit::menu_item(ui, icons::GROUP, "Create Symbol from Selection", None)
                            .on_hover_text("Capture the selected group as a linked reusable Symbol")
                            .clicked()
                        {
                            self.create_symbol_from_selection();
                            ui.close_menu();
                        }
                        if selected_symbol.is_some() {
                            if ui_kit::menu_item(ui, icons::GROUP, "Update Symbol from Selection", None)
                                .on_hover_text("Use this instance's current layout as the Symbol template and refresh the other instances")
                                .clicked()
                            {
                                self.update_selected_symbol();
                                ui.close_menu();
                            }
                            if ui_kit::menu_item(ui, icons::UNGROUP, "Detach Symbol", None).clicked() {
                                self.detach_selected_symbol();
                                ui.close_menu();
                            }
                            if ui_kit::menu_item(ui, icons::RENAME, "Rename Selected Symbol...", None)
                                .on_hover_text("Rename the selected symbol definition")
                                .clicked()
                            {
                                self.open_symbol_rename_dialog(selected_symbol.unwrap_or(0));
                                ui.close_menu();
                            }
                            if ui_kit::menu_item(ui, icons::TRASH, "Delete Selected Symbol", None)
                                .on_hover_text("Delete the selected symbol definition and detach its instances into normal groups (Undo restores)")
                                .clicked()
                            {
                                self.delete_symbol(selected_symbol.unwrap_or(0));
                                ui.close_menu();
                            }
                        }
                        if symbol_items.is_empty() {
                            ui.label(ui_kit::text_caption("No symbols yet"));
                        } else {
                            ui.separator();
                            for (id, name) in &symbol_items {
                                if ui_kit::menu_item(ui, icons::GROUP, name, None).clicked() {
                                    self.insert_symbol_instance(*id);
                                    ui.close_menu();
                                }
                            }
                        }
                    });
                    if !self.doc.csv_headers.is_empty() {
                        let headers = self.doc.csv_headers.clone();
                        ui.menu_button(format!("{}  CSV Field", icons::CSV), |ui| {
                            for hdr in &headers {
                                let token = format!("{{#{}}}", hdr);
                                let field_label = format!("{}  ({})", hdr, token);
                                if ui_kit::menu_item(ui, icons::CSV, &field_label, None).clicked() {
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
                                            text_wrap: Default::default(),
                                            payload: ElementPayload::TextFrame {
                                                text: token.clone(),
                                                style: TextStyle::default(),
                                                columns: 1,
                                                column_gutter_pt: 0.0_f32,
                                                padding_pt: [2.0_f32; 4],
                                                vertical_align: VerticalAlign::Center,
                                                is_overset: false,
                                                paragraph_style_id: None,
                                                runs: Vec::new(),
                                                hyphenate: false,
                                                flow_prev: None,
                                                flow_next: None,
                                                artistic: false,
                                                auto_size: crate::model::TextAutoSize::Fixed,
                                                first_line_indent_pt: 0.0,
                                                text_path: None,
                                            },
                                            smart_connector: None,
                                            vector_path: None,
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
                    if ui_kit::menu_item(ui, icons::STAR, "Templates & Snippets...", None)
                        .on_hover_text("Open the saved templates and reusable snippets library")
                        .clicked()
                    {
                        self.show_library_dialog = true;
                        self.library_status.clear();
                        ui.close_menu();
                    }
                });

                scrollable_menu_button(ui, "Images", "top_images_menu_scroll", |ui| {
                    if ui_kit::menu_item(ui, icons::IMAGE, "Picture Frame...", None).clicked() {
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
                            text_wrap: Default::default(),
                            payload: ElementPayload::PictureFrame {
                                asset_name: "image_frame.png".to_string(),
                                image_path: None,
                                effective_dpi: 300,
                                caption: "Image Asset".into(),
                                alt_text: String::new(),
                                decorative: false,
                                stroke: StrokeStyle {
                                    color: crate::app::DEFAULT_PICTURE_STROKE,
                                    width: 1.5_f32,
                                    dashed: false,
                                    dotted: false,
                                    dash_pattern: DashPattern::Solid,
                                },
                                fill: FillStyle::Solid(crate::app::DEFAULT_PICTURE_FILL),
                                corner_radius: 0.0_f32,
                                shadow: ShadowEffect::default(),
                                crop: ImageCrop::default(),
                                color_mode: ImageColorMode::Original,
                                flip_h: false,
                                flip_v: false,
                                lock_aspect_ratio: self
                                    .studio_settings
                                    .lock_picture_aspect_ratio_on_insert,
                                adjustments: Default::default(),
                            },
                            smart_connector: None,
                            vector_path: None,
                        };
                        let page = if self.doc.editing_master_page {
                            &mut self.doc.master_page
                        } else {
                            &mut self.doc.pages[self.doc.active_page_idx]
                        };
                        page.elements.insert(new_id, elem);
                        self.select_single(Some(new_id));
                        self.notify("Inserted Picture Frame");
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::IMAGE, "Image as Watermark...", None)
                        .on_hover_text(
                            "Insert an image centered in Washout watermark mode behind page content",
                        )
                        .clicked()
                    {
                        self.insert_image_watermark();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::IMAGE_FILE, "Image as Polaroid...", None)
                        .on_hover_text(
                            "Insert an image styled as a grouped Polaroid photo card with drop shadow & editable caption",
                        )
                        .clicked()
                    {
                        self.insert_image_polaroid();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::IMAGE, "Load LUT for Selected Picture...", None)
                        .on_hover_text("Import a .cube 3D LUT and apply it to the selected picture")
                        .clicked()
                    {
                        self.import_lut_for_selected_picture();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::FADERS, "Clear LUT from Selected Picture", None)
                        .clicked()
                    {
                        self.clear_lut_from_selected_picture();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::FADERS, "Image Curves...", None)
                        .on_hover_text(
                            "Edit RGB or per-channel five-point tone curves for the selected picture",
                        )
                        .clicked()
                    {
                        let identity = ImageAdjustments::default().curve;
                        self.curve_drafts = self
                            .selected_picture_curves()
                            .unwrap_or([identity; 4]);
                        self.curve_channel = 0;
                        self.show_curve_dialog = true;
                        ui.close_menu();
                    }
                });

                scrollable_menu_button(ui, "Text", "top_text_menu_scroll", |ui| {
                    if ui_kit::menu_item(ui, icons::TEXT, "Text Box", None).clicked() {
                        self.insert_body_text();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::PLUS, "Heading (32 pt)", None)
                        .on_hover_text(
                            "Create a Heading 1 paragraph-style frame so it appears in Table of Contents, bookmarks, and navigation",
                        )
                        .clicked()
                    {
                        self.insert_heading();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::TEXT, "Artistic Text (auto-size)", None)
                        .on_hover_text(
                            "Single-line heading/caption that grows and shrinks with its text without wrapping",
                        )
                        .clicked()
                    {
                        self.insert_artistic_text();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::TEXT, "Curved Text (Arc)", None)
                        .on_hover_text("Add text on an arc/circle for logos, badges, and seals")
                        .clicked()
                    {
                        self.insert_curved_text();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::TEXT, "Next-Style Paragraph (new frame)", None)
                        .on_hover_text(
                            "Create a new independent text frame after the selected frame's story using its paragraph style's Next style; set Next style in Style Manager. Use it after a heading.",
                        )
                        .clicked()
                    {
                        self.insert_next_style_paragraph();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::TEXT, "Drop Cap (selected frame)", None)
                        .on_hover_text(
                            "Move the first character of the selected standalone text frame into a wrap obstacle",
                        )
                        .clicked()
                    {
                        self.apply_drop_cap_to_selection();
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button(format!("{}  Change Case", icons::TEXT), |ui| {
                        for (label, mode) in [
                            ("UPPERCASE", crate::text_case::TextCaseMode::Upper),
                            ("lowercase", crate::text_case::TextCaseMode::Lower),
                            ("Title Case", crate::text_case::TextCaseMode::Title),
                        ] {
                            if ui_kit::menu_item(ui, icons::TEXT, label, None).clicked() {
                                self.change_selected_text_case(mode);
                                ui.close_menu();
                            }
                        }
                    });
                });

                scrollable_menu_button(ui, "View", "top_view_menu_scroll", |ui| {
                    ui.menu_button("Display & Panels", |ui| {
                    ui.checkbox(&mut self.show_right_sidebar, "Studio Inspector (Right)");
                    ui.checkbox(&mut self.show_rulers, "Drafting Rulers");
                    ui.checkbox(&mut self.show_grid, "Alignment Grid");
                    ui.checkbox(&mut self.doc.guides.show_columns, "Layout Grid Guides (Columns & Rows)");
                    ui.checkbox(&mut self.doc.guides.show_bleed, "Bleed Boundary Guide");
                    ui.checkbox(&mut self.doc.guides.show_baseline_guides, "Typographic Baseline Grid");
                    ui.checkbox(&mut self.doc.guides.show_user_guides, "Ruler Guidelines (Ctrl+;)");
                    ui.checkbox(&mut self.doc.show_master_items, "Show Master Page Items");
                    // Facing Pages view (session-only, never saved to .oxpub). It is disabled while
                    // editing the master page (which has no facing page); the flag is kept so the
                    // view returns when leaving master-page editing.
                    let facing_available = !self.doc.editing_master_page;
                    let mut show_facing = self.show_facing_pages;
                    let facing_resp = ui.add_enabled(
                        facing_available,
                        egui::Checkbox::new(&mut show_facing, "Facing Pages"),
                    );
                    let facing_resp = if facing_available {
                        facing_resp.on_hover_text(
                            "Show the active page beside its facing page at the same scale. Click the facing page to make it the active page; the master page has no facing page.",
                        )
                    } else {
                        facing_resp.on_disabled_hover_text(
                            "Facing Pages is hidden while editing the master page (leave Master Page Mode to use it)",
                        )
                    };
                    if facing_resp.changed() {
                        self.set_facing_pages_view(show_facing);
                    }
                    if ui
                        .checkbox(&mut self.studio_settings.magnetic_snapping, "Magnetic Snapping")
                        .changed()
                    {
                        self.studio_settings.save();
                    }
                    if ui_kit::menu_item(ui, icons::SETTINGS, "Interaction & Snapping...", None)
                        .on_hover_text("Auto-select inside groups, snap candidates and snap threshold")
                        .clicked()
                    {
                        self.show_snap_manager = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(
                        ui,
                        icons::SWATCHES,
                        "Style Gallery...",
                        None,
                    )
                    .on_hover_text(
                        "Apply curated shape, text, and image looks to the selected objects",
                    )
                    .clicked()
                    {
                        self.show_style_gallery = true;
                        ui.close_menu();
                    }
                    ui.checkbox(&mut self.show_formatting_marks, "Show Formatting Marks (¶)")
                        .on_hover_text("Show paragraph marks and space dots on the pasteboard (view only; not printed)");
                    });
                    ui.separator();
                    ui.menu_button("Managers", |ui| {
                    if ui_kit::menu_item(ui, icons::SEARCH, "Navigation...", None)
                        .on_hover_text("List headings from paragraph styles and jump to them")
                        .clicked()
                    {
                        self.show_navigation_window = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::INFO, "Document Statistics...", None)
                        .on_hover_text("Word/character counts, pages, frames, tables and images")
                        .clicked()
                    {
                        self.show_document_stats = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::CLOCK, "History...", None)
                        .on_hover_text("Browse undo/redo states and jump to one")
                        .clicked()
                    {
                        self.show_history_window = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::SWATCHES, "Style Manager...", None)
                        .on_hover_text(
                            "Rename, edit, duplicate, delete and apply named paragraph styles",
                        )
                        .clicked()
                    {
                        self.show_style_manager = true;
                        self.style_manager_status.clear();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::FADERS, "Character Style Manager...", None)
                        .on_hover_text(
                            "Rename, edit overrides, duplicate, delete and apply named character styles",
                        )
                        .clicked()
                    {
                        self.show_character_style_manager = true;
                        self.character_style_manager_status.clear();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::IMAGE_FILE, "Assets & Fonts...", None)
                        .on_hover_text("Check missing image links and font families; relink images or replace missing fonts")
                        .clicked()
                    {
                        self.show_assets_fonts_window = true;
                        ui.close_menu();
                    }
                    });
                    ui.separator();
                    let is_master = self.doc.editing_master_page;
                    if ui_kit::menu_item(
                        ui,
                        if is_master { icons::CHECK } else { icons::PAGE },
                        "Master Page Mode",
                        Some("Ctrl+M"),
                    )
                    .clicked()
                    {
                        self.doc.editing_master_page = !is_master;
                        self.select_single(None);
                        self.editing_text_id = None;
                        self.editing_table_cell = None;
                        self.eyedropper_page_buffer = None;
                        self.clear_transient_modes();
                        // Facing Pages hides in master-page editing; refit the now single-page
                        // canvas, and refit the spread again when returning to normal view.
                        if self.show_facing_pages {
                            self.first_frame_fit = true;
                        }
                        self.notify(if !is_master { "Entered Master Page View" } else { "Returned to Normal View" });
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::SPREAD, "Spread Preview...", None).on_hover_text("Preview the facing-page pair around the active page").clicked() {
                        self.open_spread_preview();
                        ui.close_menu();
                    }
                    ui.separator();
                    let fit_label = if self.facing_pages_visible() {
                        "Fit Spread to Window"
                    } else {
                        "Fit Page to Window"
                    };
                    if ui_kit::menu_item(ui, icons::FIT_PAGE, fit_label, Some("Ctrl+0")).clicked() {
                        self.first_frame_fit = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::SEARCH, "1:1 (100% Zoom)", None).clicked() {
                        self.viewport.zoom = 1.0_f32;
                        self.notify("Zoom 100%");
                        ui.close_menu();
                    }
                });

                scrollable_menu_button(ui, "Page", "top_page_menu_scroll", |ui| {
                    ui.menu_button("Pages", |ui| {
                    if ui_kit::menu_item(ui, icons::ADD_PAGE, "Insert Pages...", None).on_hover_text("Add, duplicate, or position multiple pages").clicked() {
                        self.insert_page_target_idx = self.doc.active_page_idx;
                        self.insert_page_count = 1;
                        self.insert_page_mode_duplicate = false;
                        self.insert_page_position_mode = 0;
                        self.show_insert_page_dialog = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::PLUS, "New Blank Page", None).on_hover_text("Add 1 blank page at end of publication").clicked() {
                        self.page_add_blank(None);
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::COPY, "Duplicate Current Page", None).clicked() {
                        self.page_duplicate(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::RENAME, "Rename Page...", None).on_hover_text("Rename the active page (also available from the Pages deck)").clicked() {
                        self.begin_page_rename(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::FRONT, "Move Current Page Up", None).clicked() {
                        self.page_move_up(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::BACK, "Move Current Page Down", None).clicked() {
                        self.page_move_down(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::TRASH, "Delete Current Page", None).clicked() {
                        self.page_delete(self.doc.active_page_idx);
                        ui.close_menu();
                    }
                    });
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::SETTINGS, "Format Page Numbers & Sections...", None)
                        .on_hover_text("Format page/serial numbers and manage page-numbering sections")
                        .clicked()
                    {
                        self.show_page_number_dialog = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::PAGES, "Auto-Paginate Tables", None)
                        .on_hover_text("Split every native table that overflows its page, repeating each table's saved header rows. Master-page tables and tables that fit are skipped.")
                        .clicked()
                    {
                        self.auto_paginate_tables();
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Setup & Output", |ui| {
                    if ui_kit::menu_item(ui, icons::PAGE_SETUP, "Page Setup & Margins...", None).clicked() {
                        self.show_page_setup_dialog = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::PRINT, "Print Setup & Tiled Layout Options...", None).clicked() {
                        self.open_print_setup_dialog();
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::MARGINS, "Layout Guides (Grid & Margin Guides)...", None).clicked() {
                        self.show_layout_guides_dialog = true;
                        ui.close_menu();
                    }
                    });
                    ui.menu_button(format!("{}  Color Scheme", icons::PALETTE), |ui| {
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

                scrollable_menu_button(ui, "Arrange", "top_arrange_menu_scroll", |ui| {
                    ui.menu_button("Align & Distribute", |ui| {
                    ui.label(ui_kit::text_muted(&pal, "Object & Margin Alignment:"));
                    ui.radio_value(&mut self.align_mode, AlignTargetMode::RelativeToMargins, "Relative to Margin Guides");
                    ui.radio_value(&mut self.align_mode, AlignTargetMode::RelativeToObjects, "Relative to Other Objects");
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::ALIGN_LEFT, "Align Left", None).clicked() { self.align_selected_left(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ALIGN_HCENTER, "Align Center Horizontal", None).clicked() { self.align_selected_h_center(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ALIGN_RIGHT, "Align Right", None).clicked() { self.align_selected_right(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ALIGN_TOP, "Align Top", None).clicked() { self.align_selected_top(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ALIGN_VCENTER, "Align Middle Vertical", None).clicked() { self.align_selected_v_center(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ALIGN_BOTTOM, "Align Bottom", None).clicked() { self.align_selected_bottom(); ui.close_menu(); }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::ALIGN_HCENTER, "Distribute Horizontally", None).clicked() { self.distribute_elements_horizontal(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ALIGN_VCENTER, "Distribute Vertically", None).clicked() { self.distribute_elements_vertical(); ui.close_menu(); }
                    });
                    ui.separator();
                    ui.menu_button("Order", |ui| {
                    if ui_kit::menu_item(ui, icons::FRONT, "Bring to Front", Some("Home / Ctrl+Shift+]")).clicked() { self.bring_to_front(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::FRONT, "Bring Forward", Some("Alt+]")).clicked() { self.bring_forward(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::BACK, "Send Backward", Some("Alt+[")).clicked() { self.send_backward(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::BACK, "Send to Back", Some("End / Ctrl+Shift+[")).clicked() { self.send_to_back(); ui.close_menu(); }
                    });
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::GROUP, "Group Selected", Some("Ctrl+G")).clicked() { self.group_selected(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::UNGROUP, "Ungroup Selected", Some("Ctrl+Shift+G")).clicked() { self.ungroup_selected(); ui.close_menu(); }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::FLIP_H, "Flip Horizontal", Some("Shift+H")).clicked() { self.flip_selected_horizontal(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::FLIP_V, "Flip Vertical", Some("Shift+V")).clicked() { self.flip_selected_vertical(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ROTATE_CCW, "Rotate 90° CCW", None).clicked() { self.rotate_selected_90_ccw(); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ROTATE_CW, "Rotate 90° CW", None).clicked() { self.rotate_selected_90(true); ui.close_menu(); }
                    if ui_kit::menu_item(ui, icons::ROTATE_180, "Invert 180°", None).clicked() { self.rotate_selected_180(); ui.close_menu(); }
                });

                ui.menu_button("Help", |ui| {
                    if ui_kit::menu_item(ui, icons::INFO, "Help Center & Search...", Some("F1")).clicked() {
                        self.help_search_query.clear();
                        self.help_guide_tab = 0;
                        self.show_help_guide_dialog = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::SETTINGS, "Preferences & Customization", None)
                        .on_hover_text("Open the help chapter for Preferences, defaults, and workspace setup")
                        .clicked()
                    {
                        self.help_search_query.clear();
                        self.help_guide_tab = 9;
                        self.show_help_guide_dialog = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::INFO, "Limits & Troubleshooting", None)
                        .on_hover_text("Known limitations, common fixes, and where to find diagnostics")
                        .clicked()
                    {
                        self.help_search_query.clear();
                        self.help_guide_tab = 10;
                        self.show_help_guide_dialog = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::SETTINGS, "Keyboard Shortcuts", None).clicked() {
                        self.help_search_query.clear();
                        self.help_guide_tab = 8;
                        self.show_help_guide_dialog = true;
                        ui.close_menu();
                    }
                    if ui_kit::menu_item(ui, icons::STAR, "Replay Welcome Tour...", None).clicked() {
                        self.replay_onboarding();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::ROTATE_180, "Check for Updates...", None).on_hover_text("Check GitHub Releases for a newer version").clicked() {
                        self.check_for_updates();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui_kit::menu_item(ui, icons::INFO, "About Oxide Studio Publisher...", None).clicked() {
                        // Show the active document's byline rather than a stale value from another tab.
                        self.author_name = self.doc.author.clone().unwrap_or_else(|| "Dan Borja".to_string());
                        self.show_about_dialog = true;
                        ui.close_menu();
                    }
                });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let dark = self.dark_mode;
                    if ui_kit::icon_button(
                        ui,
                        &pal,
                        if dark { icons::DARK } else { icons::LIGHT },
                        if dark { "Dark theme — switch to Light" } else { "Light theme — switch to Dark" },
                        dark,
                    ) {
                        self.dark_mode = !dark;
                        self.studio_settings.dark_mode = self.dark_mode;
                        self.studio_settings.save();
                        apply_studio_theme(ctx, self.dark_mode);
                        ctx.request_repaint();
                    }

                    ui.separator();
                    let sb_open = self.show_right_sidebar;
                    if ui_kit::icon_button(ui, &pal, icons::INSPECTOR, "Toggle Right Inspector Sidebar", sb_open) {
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
                                .rounding(egui::Rounding::same(RADIUS_SM))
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
                                            egui::RichText::new(icons::CLOSE)
                                                .size(10.0_f32)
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
                            .button(egui::RichText::new(icons::PLUS).size(11.5_f32))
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
                self.new_blank_document_with_preferences();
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
        let topbar_connect_available = self.can_create_smart_connector();
        let topbar_selected_attached = self.selected_has_smart_connector();

        egui::TopBottomPanel::top("top_tier2_context_strip").show(ctx, |ui| {
            if modal_open {
                ui.set_enabled(false);
            }
            // Wrapping contextual strip: row 1 holds selection/geometry/alignment and row 2 holds
            // element-specific properties. Wrapping (instead of clipping in a fixed-height
            // horizontal scroll area) keeps the right-hand controls such as Recolor, Flip, and
            // Crop fully visible at wide windows and 125% scale, and grows to more rows at narrow
            // widths instead of hiding controls off the right edge.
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
                    ui.label(ui_kit::text_accent(&pal, format!("{}  Master Page", icons::PAGE)).color(pal.warning))
                        .on_hover_text("MASTER PAGE VIEW — editing the shared master page");
                    ui_kit::toolbar_separator(ui);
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
                        ui.label(ui_kit::text_accent(&pal, truncate_for_toolbar(&elem.name, 24)))
                            .on_hover_text(&elem.name);
                        if topbar_selected_attached {
                            ui_kit::badge(ui, &pal, "Smart Connector - attached", BadgeTone::Accent);
                            if ui_kit::icon_button(
                                ui,
                                &pal,
                                icons::LINK,
                                "Detach Smart Connector (keep the current route)",
                                false,
                            ) {
                                triggered_action = Some(DtpAction::DetachSmartConnector);
                            }
                        }
                        let has_any_grp = self.doc.element_groups.contains_key(&id) || self.selected_ids.iter().any(|eid| self.doc.element_groups.contains_key(eid));
                        let all_one_grp = self.selected_ids.len() > 1 && self.doc.element_groups.get(&id).map(|&g| self.selected_ids.iter().all(|eid| self.doc.element_groups.get(eid) == Some(&g))).unwrap_or(false);
                        if self.selected_ids.len() > 1 || has_any_grp {
                            let grp_tag = if all_one_grp {
                                format!("Grouped · {}", self.selected_ids.len())
                            } else {
                                format!("{} selected", self.selected_ids.len().max(1))
                            };
                            ui_kit::badge(ui, &pal, &grp_tag, BadgeTone::Accent);
                            if self.selected_ids.len() > 1 {
                                if topbar_single_group || topbar_has_group {
                                    ui_kit::badge(ui, &pal, "edits: primary only", BadgeTone::Neutral)
                                        .on_hover_text("A grouped selection keeps its members' relative layout: topbar/Properties edits change the primary object only. Drag the group on canvas or use Arrange to transform the whole group.");
                                } else {
                                    ui_kit::badge(ui, &pal, "edits: all selected", BadgeTone::Neutral)
                                        .on_hover_text("Topbar and Properties geometry, opacity and matching-payload style/fill edits are applied to every unlocked selected object. Mixed payload kinds receive geometry/opacity only; table cells/dimensions, text content and image paths are never copied.");
                                }
                            }
                            if self.selected_ids.len() > 1
                                && !all_one_grp
                                && ui_kit::icon_button(ui, &pal, icons::GROUP, "Group selected objects (Ctrl+G)", false)
                            {
                                triggered_action = Some(DtpAction::GroupSelected);
                            }
                            if topbar_connect_available
                                && ui_kit::icon_button(
                                    ui,
                                    &pal,
                                    icons::LINK,
                                    "Connect the two selected objects with a routed Smart Connector",
                                    false,
                                )
                            {
                                triggered_action = Some(DtpAction::ConnectSmartConnector);
                            }
                            if has_any_grp
                                && ui_kit::icon_button(ui, &pal, icons::UNGROUP, "Ungroup objects (Ctrl+Shift+G)", false)
                            {
                                triggered_action = Some(DtpAction::UngroupSelected);
                            }
                        }
                        ui_kit::toolbar_separator(ui);

                        // Coordinates. Line-like shapes are thin rotated rects (2 pt thickness);
                        // clamping their height to 10 pt used to scale the length 5× when aspect
                        // lock was on, so they get a 1 pt editing floor and no ratio lock.
                        let line_like = elem.is_thin_line();
                        let min_dim_pt = elem.min_edit_dimension_pt();
                        let min_dim = u.from_points(min_dim_pt);
                        let max_dim = u.from_points(14400.0_f32);
                        // Finite positional bounds: keeps typed "inf"/"NaN" text from entering the
                        // document (egui clamps NaN/inf to a finite range end when a range is set).
                        let max_pos = u.from_points(1_000_000.0_f32);
                        let dim_spd = match u {
                            UnitSystem::Inches => 0.05_f32,
                            UnitSystem::Millimeters => 1.0_f32,
                            UnitSystem::Centimeters => 0.1_f32,
                            UnitSystem::Points => 1.0_f32,
                        };
                        ui.label(ui_kit::text_label("X:"));
                        let mut x_v = u.from_points(elem.x);
                        let x_r = ui.add(egui::DragValue::new(&mut x_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                        if x_r.changed() { elem.x = u.to_points(x_v); }
                        ui.label(ui_kit::text_label("Y:"));
                        let mut y_v = u.from_points(elem.y);
                        let y_r = ui.add(egui::DragValue::new(&mut y_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                        if y_r.changed() { elem.y = u.to_points(y_v); }
                        ui.label(ui_kit::text_label("W:"));
                        let mut w_v = u.from_points(elem.width);
                        let w_r = ui.add(egui::DragValue::new(&mut w_v).speed(dim_spd).clamp_range(min_dim..=max_dim));
                        let w_changed = w_r.changed();

                        // Aspect Ratio Lock toggle directly between W and H. Lines use length ×
                        // thickness, so ratio locking is disabled for them.
                        let mut is_aspect_locked = if line_like {
                            false
                        } else {
                            match &elem.payload {
                                ElementPayload::PictureFrame { lock_aspect_ratio, .. } => *lock_aspect_ratio,
                                _ => self.element_aspect_locked,
                            }
                        };
                        let lock_hover = if line_like {
                            "Lines use length × thickness; aspect-ratio locking is not applied"
                        } else if is_aspect_locked {
                            "Aspect Ratio Locked: Width & Height scale proportionally"
                        } else {
                            "Aspect Ratio Unlocked: Width & Height scale independently"
                        };
                        if ui_kit::icon_button_enabled(ui, &pal, if is_aspect_locked { icons::LOCK } else { icons::UNLOCK }, lock_hover, is_aspect_locked, !line_like) {
                            is_aspect_locked = !is_aspect_locked;
                            if let ElementPayload::PictureFrame { lock_aspect_ratio, .. } = &mut elem.payload {
                                *lock_aspect_ratio = is_aspect_locked;
                            }
                            self.element_aspect_locked = is_aspect_locked;
                            self.status_notification = Some(((if is_aspect_locked { "Aspect Ratio Locked (Proportional)" } else { "Aspect Ratio Unlocked (Free)" }).to_string(), Instant::now()));
                        }

                        ui.label(ui_kit::text_label("H:"));
                        let auto_rows_table = matches!(
                            &elem.payload,
                            ElementPayload::Table {
                                auto_row_heights: true,
                                ..
                            }
                        );
                        let mut h_v = u.from_points(elem.height);
                        let h_r = ui
                            .add_enabled_ui(!auto_rows_table, |ui| {
                                ui.add(egui::DragValue::new(&mut h_v).speed(dim_spd).clamp_range(min_dim..=max_dim))
                            })
                            .inner
                            .on_disabled_hover_text(
                                "Height follows wrapped cell content while Auto-fit rows is on",
                            );
                        let h_changed = h_r.changed();

                        let aspect = (elem.width / elem.height.max(1.0)).max(0.001);
                        if w_changed {
                            let new_w = u.to_points(w_v).max(min_dim_pt);
                            elem.width = new_w;
                            if is_aspect_locked && !auto_rows_table {
                                elem.height = (new_w / aspect).max(min_dim_pt);
                            }
                        }
                        if h_changed {
                            let new_h = u.to_points(h_v).max(min_dim_pt);
                            elem.height = new_h;
                            if is_aspect_locked {
                                elem.width = (new_h * aspect).max(min_dim_pt);
                            }
                        }
                        if w_changed || h_changed {
                            let mut auto_table_edited = false;
                            if let ElementPayload::Table { col_widths, row_heights, auto_row_heights, .. } = &mut elem.payload {
                                auto_table_edited = *auto_row_heights;
                                let sum_w: f32 = col_widths.iter().sum();
                                if sum_w > 0.0_f32 {
                                    let sw = elem.width / sum_w;
                                    for cw in col_widths.iter_mut() { *cw *= sw; }
                                }
                                if !auto_table_edited {
                                    let sum_h: f32 = row_heights.iter().sum();
                                    if sum_h > 0.0_f32 {
                                        let sh = elem.height / sum_h;
                                        for rh in row_heights.iter_mut() { *rh *= sh; }
                                    }
                                }
                            } else if let ElementPayload::PictureFrame { image_path: Some(ref p), ref crop, ref mut effective_dpi, .. } = elem.payload {
                                if let Ok((ow, oh)) = image::image_dimensions(p) {
                                    *effective_dpi = calculate_effective_dpi(ow as usize, oh as usize, elem.width, elem.height, crop);
                                }
                            }
                            if auto_table_edited {
                                crate::table_ops::refresh_auto_fit_row_heights(elem);
                            }
                        }

                        ui_kit::toolbar_separator(ui);

                        // Alignment target (margins vs other objects) and align/rotate actions.
                        let is_margins = self.align_mode == AlignTargetMode::RelativeToMargins;
                        if ui_kit::icon_button(
                            ui,
                            &pal,
                            if is_margins { icons::MARGINS } else { icons::OBJECTS },
                            if is_margins {
                                "Alignment: Relative to Margin Guides (click to switch to Other Objects)"
                            } else {
                                "Alignment: Relative to Other Objects (click to switch to Margin Guides)"
                            },
                            is_margins,
                        ) {
                            self.align_mode = if is_margins { AlignTargetMode::RelativeToObjects } else { AlignTargetMode::RelativeToMargins };
                        }

                        let icon_btn = |ui: &mut egui::Ui, icon: &str, tip: &str| -> bool {
                            ui_kit::icon_button(ui, &pal, icon, tip, false)
                        };

                        if icon_btn(ui, icons::ALIGN_LEFT, "Align Left") { triggered_action = Some(DtpAction::AlignLeft); }
                        if icon_btn(ui, icons::ALIGN_HCENTER, "Align Center") { triggered_action = Some(DtpAction::AlignHCenter); }
                        if icon_btn(ui, icons::ALIGN_RIGHT, "Align Right") { triggered_action = Some(DtpAction::AlignRight); }
                        if icon_btn(ui, icons::ALIGN_TOP, "Align Top") { triggered_action = Some(DtpAction::AlignTop); }
                        if icon_btn(ui, icons::ALIGN_VCENTER, "Align Middle") { triggered_action = Some(DtpAction::AlignVCenter); }
                        if icon_btn(ui, icons::ALIGN_BOTTOM, "Align Bottom") { triggered_action = Some(DtpAction::AlignBottom); }
                        if icon_btn(ui, icons::ROTATE_CCW, "Rotate 90° CCW") { triggered_action = Some(DtpAction::RotCcw); }
                        if icon_btn(ui, icons::ROTATE_CW, "Rotate 90° CW") { triggered_action = Some(DtpAction::RotCw); }
                        if icon_btn(ui, icons::ROTATE_180, "Invert 180°") { triggered_action = Some(DtpAction::Rot180); }

                        // Row 2 starts here: element-specific properties + the More overflow menu.
                        // Everything that used to trail this row (opacity, stack, lock, duplicate,
                        // delete) now lives in "More", keeping this row within 1400px.
                        ui.end_row();

                        // Specific properties per element type
                        match &mut elem.payload {
                            ElementPayload::TextFrame { style, columns, vertical_align, .. } => {
                                ui_kit::combo_box("top_font_family_cb")
                                    .selected_text(&style.font_family)
                                    .width(115.0_f32)
                                    .show_ui(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(egui::RichText::new(icons::SEARCH).color(pal.text_muted));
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

                                ui.label(ui_kit::text_label("Size:"));
                                ui.add(egui::DragValue::new(&mut style.font_size).speed(0.5_f32).clamp_range(6.0..=144.0).suffix(" pt"));
                                let is_shrink = style.auto_shrink_to_fit;
                                if ui_kit::toolbar_button(ui, &pal, icons::MAGIC, "Fit", "Auto-Shrink to Fit: Automatically scale down font size when text overflows frame boundaries", is_shrink).clicked() {
                                    style.auto_shrink_to_fit = !is_shrink;
                                    ui.ctx().request_repaint();
                                }
                                let b = style.bold;
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_BOLD, "Bold", b) { style.bold = !b; ui.ctx().request_repaint(); }
                                let it = style.italic;
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_ITALIC, "Italic", it) { style.italic = !it; ui.ctx().request_repaint(); }
                                let u_line = style.underline;
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_UNDERLINE, "Underline", u_line) { style.underline = !u_line; ui.ctx().request_repaint(); }
                                let s_line = style.strikethrough;
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_STRIKETHROUGH, "Strikethrough", s_line) { style.strikethrough = !s_line; ui.ctx().request_repaint(); }

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Color:"));
                                let mut tc = egui::Color32::from_rgba_premultiplied(style.color[0], style.color[1], style.color[2], style.color[3]);
                                let tc_r = egui::color_picker::color_edit_button_srgba(ui, &mut tc, egui::color_picker::Alpha::Opaque);
                                if tc_r.changed() {
                                    style.color = [tc.r(), tc.g(), tc.b(), tc.a()];
                                }

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Outline:"));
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

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Align:"));
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_LEFT, "Align Text Left", style.align == HorizontalAlign::Left) { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Left)); }
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_CENTER, "Align Text Center", style.align == HorizontalAlign::Center) { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Center)); }
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_RIGHT, "Align Text Right", style.align == HorizontalAlign::Right) { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Right)); }
                                if ui_kit::icon_button(ui, &pal, icons::TEXT_JUSTIFY, "Justify Text", style.align == HorizontalAlign::Justified) { triggered_action = Some(DtpAction::SetTextAlign(HorizontalAlign::Justified)); }

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("V-Align:"));
                                if ui_kit::icon_button(ui, &pal, icons::ALIGN_TOP, "Align to Top of Frame", *vertical_align == VerticalAlign::Top) { triggered_action = Some(DtpAction::SetTextVAlign(VerticalAlign::Top)); }
                                if ui_kit::icon_button(ui, &pal, icons::ALIGN_VCENTER, "Align to Middle of Frame", *vertical_align == VerticalAlign::Center) { triggered_action = Some(DtpAction::SetTextVAlign(VerticalAlign::Center)); }
                                if ui_kit::icon_button(ui, &pal, icons::ALIGN_BOTTOM, "Align to Bottom of Frame", *vertical_align == VerticalAlign::Bottom) { triggered_action = Some(DtpAction::SetTextVAlign(VerticalAlign::Bottom)); }

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Cols:"));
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
                                        ui.label(ui_kit::text_label("Radius:"));
                                        ui.add(egui::DragValue::new(corner_radius).speed(0.5_f32).clamp_range(0.0..=100.0).suffix(" pt"));
                                        ui_kit::toolbar_separator(ui);
                                    }
                                    _ => {}
                                }
                                ui.label(ui_kit::text_label("Fill:"));
                                let mut topbar_new_fill = None;
                                match fill {
                                    FillStyle::Solid(fc) => {
                                        let mut c = egui::Color32::from_rgba_premultiplied(fc[0], fc[1], fc[2], fc[3]);
                                        if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
                                            *fc = [c.r(), c.g(), c.b(), c.a()];
                                        }
                                        if ui_kit::ghost_button(ui, &pal, Some(icons::FADERS), "Linear").on_hover_text("Switch to Linear Gradient Fill").clicked() {
                                            topbar_new_fill = Some(FillStyle::LinearGradient {
                                                start_color: *fc,
                                                end_color: [255, 255, 255, 255],
                                                angle_deg: 90.0_f32,
                                            });
                                        }
                                        if ui_kit::ghost_button(ui, &pal, Some(icons::MINUS), "None").clicked() { topbar_new_fill = Some(FillStyle::None); }
                                    }
                                    FillStyle::None => {
                                        if ui_kit::toolbar_button(ui, &pal, icons::PLUS, "Add Fill", "Add a solid fill", false).clicked() {
                                            topbar_new_fill = Some(FillStyle::Solid(crate::app::DEFAULT_SHAPE_FILL));
                                        }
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
                                        if ui_kit::ghost_button(ui, &pal, Some(icons::FILL), "Solid").on_hover_text("Switch to Solid Color Fill").clicked() {
                                            topbar_new_fill = Some(FillStyle::Solid(*start_color));
                                        }
                                        if ui_kit::ghost_button(ui, &pal, Some(icons::MINUS), "None").clicked() { topbar_new_fill = Some(FillStyle::None); }
                                    }
                                }
                                if let Some(nf) = topbar_new_fill { *fill = nf; }

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Border:"));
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
                                image_path,
                                color_mode,
                                adjustments,
                                flip_h,
                                flip_v,
                                stroke,
                                corner_radius,
                                lock_aspect_ratio,
                                ..
                            } => {
                                ui_kit::toolbar_separator(ui);
                                if ui_kit::toolbar_button(ui, &pal, icons::IMAGE_FILE, "Image", "Choose Image... (select a photo or image file for this frame)", false).clicked() {
                                    triggered_action = Some(DtpAction::ChooseImage);
                                }
                                ui.menu_button(ui_kit::dropdown_label_with_icon(icons::MAGIC, "Remove BG"), |ui| {
                                    ui.label(ui_kit::text_section("AI Portrait Matte (u2netp.onnx)"));
                                    ui.separator();
                                    if ui_kit::menu_item(ui, icons::SWATCHES, "Transparent (PNG)", None).clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::Transparent)); ui.close_menu(); }
                                    if ui_kit::menu_item(ui, icons::SWATCHES, "Pure White (ID)", None).clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::White)); ui.close_menu(); }
                                    if ui_kit::menu_item(ui, icons::SWATCHES, "Studio Blue (ID)", None).clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::Blue)); ui.close_menu(); }
                                    if ui_kit::menu_item(ui, icons::SWATCHES, "ID Red", None).clicked() { triggered_action = Some(DtpAction::RemoveBg(IdBackdrop::Red)); ui.close_menu(); }
                                });
                                if ui_kit::icon_button(ui, &pal, icons::PRINT, "Sheet Impose... (tile selected photo onto a print sheet with backdrop & unit controls)", false) {
                                    self.show_sheet_imposition_dialog = true;
                                }
                                let is_locked = *lock_aspect_ratio;
                                if ui_kit::icon_button(ui, &pal, if is_locked { icons::LOCK } else { icons::UNLOCK }, "Lock/Unlock Aspect Ratio: when locked, resizing preserves the image aspect ratio without stretching", is_locked) {
                                    *lock_aspect_ratio = !is_locked;
                                }
                                if ui_kit::icon_button(ui, &pal, icons::LINK, "Reset frame height to preserve the image's original aspect ratio", false) {
                                    triggered_action = Some(DtpAction::ResetAspect);
                                }
                                if ui_kit::icon_button(ui, &pal, icons::FIT_PAGE, "Restore image to natural 100% pixel size", false) {
                                    triggered_action = Some(DtpAction::ResetOriginalSize);
                                }
                                ui_kit::toolbar_separator(ui);
                                ui.label(egui::RichText::new(icons::PALETTE).color(pal.text_muted)).on_hover_text("Recolor / Image Color Mode");
                                ui_kit::combo_box("top_img_mode_cb")
                                    .selected_text(color_mode.label())
                                    .width(85.0_f32)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(color_mode, ImageColorMode::Original, "Original");
                                        ui.selectable_value(color_mode, ImageColorMode::Grayscale, "Grayscale");
                                        ui.selectable_value(color_mode, ImageColorMode::BlackAndWhite, "B & W");
                                        ui.selectable_value(color_mode, ImageColorMode::WashoutWatermark, "Washout (Watermark)");
                                    });
                                ui.menu_button(ui_kit::dropdown_label_with_icon(icons::FADERS, "Adjust"), |ui| {
                                    if ui_kit::menu_item(ui, icons::ROTATE_CCW, "Reset Adjustments", None).clicked() {
                                        *adjustments = ImageAdjustments::default();
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    for preset in crate::image_edit::ImagePreset::ALL {
                                        if ui_kit::menu_item(ui, icons::FADERS, preset.label(), None).clicked() {
                                            *adjustments = preset.adjustments();
                                            ui.close_menu();
                                        }
                                    }
                                });

                                ui_kit::toolbar_separator(ui);
                                if ui_kit::icon_button(ui, &pal, icons::FLIP_H, "Flip Image Horizontally (H)", *flip_h) { *flip_h = !*flip_h; }
                                if ui_kit::icon_button(ui, &pal, icons::FLIP_V, "Flip Image Vertically (V)", *flip_v) { *flip_v = !*flip_v; }

                                ui_kit::toolbar_separator(ui);
                                // Crop controls use the same "pin the full image" fit as canvas crop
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
                                let crop_source_size = image_path
                                    .as_deref()
                                    .and_then(crate::probe_image_dimensions);
                                ui.menu_button(ui_kit::dropdown_label_with_icon(icons::CROP, if self.is_crop_mode { "Cropping" } else { "Crop" }), |ui| {
                                    if ui_kit::menu_item(ui, icons::CROP, if self.is_crop_mode { "Done Cropping" } else { "Crop on Canvas" }, None).clicked() {
                                        triggered_action = Some(DtpAction::ToggleCropMode);
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    ui.menu_button("Aspect Ratio", |ui| {
                                        crop_aspect_ratio_menu(ui, crop_source_size, &mut self.crop_aspect_lock, &mut self.is_crop_mode, &mut self.crop_custom_aspect);
                                    });
                                    ui.separator();
                                    let margins_enabled = self.crop_aspect_lock.is_none();
                                    ui.add_enabled_ui(margins_enabled, |ui| {
                                        ui.label(ui_kit::text_section("Crop Margins"));
                                        let max_l = (95.0_f32 - crop.right * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                        let mut cl = (crop.left * 100.0_f32).min(max_l);
                                        if ui_kit::labeled_slider(ui, "Left", egui::Slider::new(&mut cl, 0.0_f32..=max_l).suffix("%")).changed() { crop.left = cl / 100.0_f32; }
                                        let max_r = (95.0_f32 - crop.left * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                        let mut cr = (crop.right * 100.0_f32).min(max_r);
                                        if ui_kit::labeled_slider(ui, "Right", egui::Slider::new(&mut cr, 0.0_f32..=max_r).suffix("%")).changed() { crop.right = cr / 100.0_f32; }
                                        let max_t = (95.0_f32 - crop.bottom * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                        let mut ct = (crop.top * 100.0_f32).min(max_t);
                                        if ui_kit::labeled_slider(ui, "Top", egui::Slider::new(&mut ct, 0.0_f32..=max_t).suffix("%")).changed() { crop.top = ct / 100.0_f32; }
                                        let max_b = (95.0_f32 - crop.top * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                        let mut cb = (crop.bottom * 100.0_f32).min(max_b);
                                        if ui_kit::labeled_slider(ui, "Bottom", egui::Slider::new(&mut cb, 0.0_f32..=max_b).suffix("%")).changed() { crop.bottom = cb / 100.0_f32; }
                                    });
                                    if !margins_enabled {
                                        ui.label(ui_kit::text_caption("Aspect ratio locked — drag crop handles or choose Free (unlocked)."));
                                    }
                                    ui.separator();
                                    if ui_kit::menu_item(ui, icons::ROTATE_CCW, "Reset All Cropping", None).clicked() {
                                        triggered_action = Some(DtpAction::ResetCrop);
                                        ui.close_menu();
                                    }
                                });
                                if *crop != trim_pin_crop {
                                    trim_pin_new_crop = Some(*crop);
                                }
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

                                ui_kit::toolbar_separator(ui);
                                ui.label(egui::RichText::new(icons::BORDER).color(pal.text_muted)).on_hover_text("Border");
                                let mut s_c = egui::Color32::from_rgba_premultiplied(stroke.color[0], stroke.color[1], stroke.color[2], stroke.color[3]);
                                if egui::color_picker::color_edit_button_srgba(ui, &mut s_c, egui::color_picker::Alpha::Opaque).changed() {
                                    stroke.color = [s_c.r(), s_c.g(), s_c.b(), s_c.a()];
                                }
                                ui.add(egui::DragValue::new(&mut stroke.width).speed(0.25_f32).clamp_range(0.0..=24.0).suffix(" pt"));
                                draw_dash_pattern_picker(ui, "top_pic_dash", stroke);
                                ui.label(egui::RichText::new(icons::ROUNDED_RECT).color(pal.text_muted)).on_hover_text("Corner Radius");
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

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Rows:"));
                                if ui_kit::icon_button(ui, &pal, icons::PLUS, "Add Row Below", false) {
                                    triggered_action = Some(DtpAction::AddTableRow);
                                }
                                ui.label(ui_kit::text_label(format!("{}", rows)));
                                if ui_kit::icon_button_enabled(ui, &pal, icons::MINUS, "Delete Last Row", false, *rows > 1) {
                                    triggered_action = Some(DtpAction::DelTableRow);
                                }

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Cols:"));
                                if ui_kit::icon_button(ui, &pal, icons::PLUS, "Add Column to Right", false) {
                                    triggered_action = Some(DtpAction::AddTableCol);
                                }
                                ui.label(ui_kit::text_label(format!("{}", cols)));
                                if ui_kit::icon_button_enabled(ui, &pal, icons::MINUS, "Delete Last Column", false, *cols > 1) {
                                    triggered_action = Some(DtpAction::DelTableCol);
                                }

                                ui_kit::toolbar_separator(ui);
                                ui.label(ui_kit::text_label("Border:"));
                                let mut b_c = egui::Color32::from_rgba_premultiplied(border_color[0], border_color[1], border_color[2], border_color[3]);
                                if egui::color_picker::color_edit_button_srgba(ui, &mut b_c, egui::color_picker::Alpha::Opaque).changed() {
                                    *border_color = [b_c.r(), b_c.g(), b_c.b(), b_c.a()];
                                }
                                ui.add(egui::DragValue::new(border_width).speed(0.25_f32).clamp_range(0.0..=12.0).suffix(" pt"));

                                ui_kit::toolbar_separator(ui);
                                let has_hf = header_fill.is_some();
                                if ui_kit::toolbar_button(ui, &pal, icons::TABLE, "Header", "Toggle Header Row Fill", has_hf).clicked() {
                                    *header_fill = if has_hf { None } else { Some([225, 235, 250, 255]) };
                                }
                                if let Some(hf) = header_fill {
                                    let mut h_c = egui::Color32::from_rgba_premultiplied(hf[0], hf[1], hf[2], hf[3]);
                                    if egui::color_picker::color_edit_button_srgba(ui, &mut h_c, egui::color_picker::Alpha::Opaque).changed() {
                                        *hf = [h_c.r(), h_c.g(), h_c.b(), h_c.a()];
                                    }
                                }

                                let has_af = alt_row_fill.is_some();
                                if ui_kit::toolbar_button(ui, &pal, icons::SWATCHES, "Zebra", "Toggle Alternate Row Fill", has_af).clicked() {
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

                        // Row-2 overflow: opacity + stacking/lock/duplicate/delete live here so the
                        // contextual strip stays two rows at 1400px. Every former trailing action is
                        // preserved with the same undo/triggered-action path.
                        ui_kit::toolbar_separator(ui);
                        ui.menu_button(ui_kit::dropdown_label_with_icon(icons::MORE, "More"), |ui| {
                            ui.set_min_width(220.0_f32);
                            ui.label(ui_kit::icon_text(icons::FADERS, "Opacity"));
                            let mut op_pct = (elem.opacity * 100.0_f32).round();
                            let op_r = ui.add_sized(
                                [190.0_f32, ui.spacing().interact_size.y],
                                egui::Slider::new(&mut op_pct, 0.0..=100.0).suffix("%").show_value(true),
                            );
                            if op_r.changed() {
                                elem.opacity = (op_pct / 100.0_f32).clamp(0.0_f32, 1.0_f32);
                            }
                            ui.separator();
                            if ui_kit::menu_item(ui, icons::FRONT, "Bring to Front", Some("Home")).clicked() {
                                triggered_action = Some(DtpAction::BringToFront);
                                ui.close_menu();
                            }
                            if ui_kit::menu_item(ui, icons::FRONT, "Bring Forward", Some("Alt+]")).clicked() {
                                triggered_action = Some(DtpAction::BringForward);
                                ui.close_menu();
                            }
                            if ui_kit::menu_item(ui, icons::BACK, "Send Backward", Some("Alt+[")).clicked() {
                                triggered_action = Some(DtpAction::SendBackward);
                                ui.close_menu();
                            }
                            if ui_kit::menu_item(ui, icons::BACK, "Send to Back", Some("End")).clicked() {
                                triggered_action = Some(DtpAction::SendToBack);
                                ui.close_menu();
                            }
                            let is_locked = elem.locked;
                            if ui_kit::menu_item(
                                ui,
                                if is_locked { icons::UNLOCK } else { icons::LOCK },
                                if is_locked { "Unlock Object" } else { "Lock Object" },
                                None,
                            )
                            .on_hover_text("Lock/Unlock this object (Locked objects cannot be accidentally selected or dragged on canvas)")
                            .clicked()
                            {
                                triggered_action = Some(DtpAction::ToggleLock);
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui_kit::menu_item(ui, icons::COPY, "Duplicate", Some("Ctrl+D")).clicked() {
                                triggered_action = Some(DtpAction::Duplicate);
                                ui.close_menu();
                            }
                            if ui_kit::menu_item(ui, icons::TRASH, "Delete", Some("Del")).clicked() {
                                triggered_action = Some(DtpAction::Delete);
                                ui.close_menu();
                            }
                        });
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
                    ui.label(
                        egui::RichText::new(truncate_for_toolbar(&self.doc.title, 52))
                            .font(semibold_font(TYPE_LABEL))
                            .color(pal.text_main),
                    )
                        .on_hover_text(&self.doc.title);
                    ui_kit::toolbar_separator(ui);
                    ui.label(ui_kit::text_muted(&pal, self.doc.format.label_in_unit(self.doc.unit_system)));
                    ui_kit::toolbar_separator(ui);
                    ui.label(ui_kit::text_muted(&pal, format!("Bleed: {}", self.doc.unit_system.format(self.doc.margins.bleed))));
                    ui_kit::toolbar_separator(ui);
                    if ui_kit::toolbar_button(ui, &pal, icons::PAGE_SETUP, "Page Setup", "Open Page Setup (dimensions & margins)", false).clicked() {
                        self.show_page_setup_dialog = true;
                    }
                    if ui_kit::toolbar_button(ui, &pal, icons::ADD_PAGE, "Add Page", "Add a blank page at the end", false).clicked() {
                        topbar_add_page = true;
                    }
                    let fit_spread = self.facing_pages_visible();
                    let fit_label = if fit_spread { "Fit Spread" } else { "Fit Page" };
                    let fit_tip = if fit_spread {
                        "Fit the facing-page spread into the window (Ctrl+0)"
                    } else {
                        "Fit Page to Window (Ctrl+0)"
                    };
                    if ui_kit::toolbar_button(ui, &pal, icons::FIT_PAGE, fit_label, fit_tip, false).clicked() {
                        self.first_frame_fit = true;
                    }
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
            self.clear_editing_text_for_property_change();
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
            Some(DtpAction::BringForward) => self.bring_forward(),
            Some(DtpAction::SendBackward) => self.send_backward(),
            Some(DtpAction::SendToBack) => self.send_to_back(),
            Some(DtpAction::GroupSelected) => self.group_selected(),
            Some(DtpAction::UngroupSelected) => self.ungroup_selected(),
            Some(DtpAction::ConnectSmartConnector) => {
                self.connect_selected_with_smart_connector();
            }
            Some(DtpAction::DetachSmartConnector) => {
                self.detach_selected_smart_connector();
            }
            Some(DtpAction::ClipImageToShape) => self.clip_selected_image_to_shape(),
            Some(DtpAction::Duplicate) => self.duplicate_selected(),
            Some(DtpAction::Delete) => self.delete_selected(),
            Some(DtpAction::Copy) => self.copy_selected(Some(ctx)),
            Some(DtpAction::CopySource) => {
                self.copy_selected_source();
            }
            Some(DtpAction::Cut) => self.cut_selected(Some(ctx)),
            Some(DtpAction::Paste) => self.paste_with_os_text(ctx),
            Some(DtpAction::FlipH) => self.flip_selected_horizontal(),
            Some(DtpAction::FlipV) => self.flip_selected_vertical(),
            Some(DtpAction::ToggleLockAspect) => self.toggle_selected_lock_aspect(),
            Some(DtpAction::ResetAspect) => self.reset_image_aspect_ratio(),
            Some(DtpAction::ResetOriginalSize) => self.reset_image_to_original_size(),
            Some(DtpAction::ChooseImage) => self.choose_image_for_selected(),
            Some(DtpAction::MakeImageLocal) => {
                self.make_selected_image_local();
            }
            Some(DtpAction::FitFrameToImage) => self.fit_picture_frame_to_image(),
            Some(DtpAction::FillFrameWithImage) => self.fill_picture_frame_with_image(),
            Some(DtpAction::ResetPicture) => self.reset_picture_to_original(),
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
        // LEFT CREATION TOOL RAIL (48px Phosphor icon rail, soft-accent active chip)
        // --------------------------------------------------------------------
        let mut rail_tool_selected: Option<ToolKind> = None;
        let mut dbl_insert_tool: Option<ToolKind> = None;
        egui::SidePanel::left("primary_dtp_tool_rail")
            .exact_width(TOOL_RAIL_WIDTH)
            .resizable(false)
            .show(ctx, |ui| {
                if modal_open {
                    ui.set_enabled(false);
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(SPACE_2);
                        let tool_btn = |ui: &mut egui::Ui, tool: ToolKind, icon: &str, tip: &str, cur: &mut ToolKind, act: &mut Option<ToolKind>, dbl: &mut Option<ToolKind>| {
                            let (clicked, double_clicked) = rail_tool_button(ui, &pal, icon, tip, *cur == tool);
                            if clicked {
                                *cur = tool;
                                *act = Some(tool);
                            }
                            if double_clicked {
                                *cur = tool;
                                *dbl = Some(tool);
                            }
                            ui.add_space(SPACE_1);
                        };

                        // 1. Navigation & Inspection Tools
                        tool_btn(ui, ToolKind::Pointer, icons::SELECT, "Pointer / Select Tool (V)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Hand, icons::HAND, "Hand / Pan Tool (H)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Eyedropper, icons::EYEDROPPER, "Eyedropper / Color Picker (I)\nClick any element or image to pick color\n• Left-Click: Set Fill\n• Right-Click / Shift: Set Outline", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);

                        ui.add_space(SPACE_1);
                        ui.separator();
                        ui.add_space(SPACE_1);

                        // 2. Core Layout Content Frames
                        tool_btn(ui, ToolKind::TextFrame, icons::TEXT, "Text Frame (T)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::PictureFrame, icons::IMAGE, "Picture Frame (P)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Table, icons::TABLE, "Table Grid (G)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);

                        ui.add_space(SPACE_1);
                        ui.separator();
                        ui.add_space(SPACE_1);

                        // 3. Vector Geometry Shapes
                        tool_btn(ui, ToolKind::Rectangle, icons::RECTANGLE, "Rectangle (R)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::RoundedRect, icons::ROUNDED_RECT, "Rounded Rectangle", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Ellipse, icons::ELLIPSE, "Ellipse / Circle (O)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Triangle, icons::TRIANGLE, "Triangle", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Diamond, icons::DIAMOND, "Diamond", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Star, icons::STAR, "5-Point Star", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Hexagon, icons::HEXAGON, "Hexagon", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Octagon, icons::OCTAGON, "Octagon (Stop Sign)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Callout, icons::CALLOUT, "Speech Bubble (Callout)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Heart, icons::HEART, "Heart Shape", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Cloud, icons::CLOUD, "Cloud / Thought Shape", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);

                        ui.add_space(SPACE_1);
                        ui.separator();
                        ui.add_space(SPACE_1);

                        // 4. Connectors & Drafting Lines
                        tool_btn(ui, ToolKind::Line, icons::LINE, "Line (L)", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::Arrow, icons::ARROW, "Vector Arrow", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        tool_btn(ui, ToolKind::DimensionLine, icons::DIMENSION, "Dimension Line", &mut self.active_tool, &mut rail_tool_selected, &mut dbl_insert_tool);
                        ui.add_space(SPACE_2);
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
                            text_wrap: Default::default(),
                            payload: ElementPayload::PictureFrame {
                                asset_name: "image_frame.png".to_string(),
                                image_path: None,
                                effective_dpi: 300,
                                caption: "Image Asset".into(),
                                alt_text: String::new(),
                                decorative: false,
                                stroke: StrokeStyle {
                                    color: crate::app::DEFAULT_PICTURE_STROKE,
                                    width: 1.5_f32,
                                    dashed: false,
                                    dotted: false,
                                    dash_pattern: DashPattern::Solid,
                                },
                                fill: FillStyle::Solid(crate::app::DEFAULT_PICTURE_FILL),
                                corner_radius: 0.0_f32,
                                shadow: ShadowEffect::default(),
                                crop: ImageCrop::default(),
                                color_mode: ImageColorMode::Original,
                                flip_h: false,
                                flip_v: false,
                                lock_aspect_ratio: true,
                                adjustments: Default::default(),
                            },
                            smart_connector: None,

                            vector_path: None,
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
        let mut sb_apply_text_style: Option<u64> = None;
        let mut sb_delete_text_style: Option<u64> = None;
        let mut sb_save_text_style = false;
        let mut sb_manage_styles = false;
        let mut sb_manage_character_styles = false;
        let mut sb_detach_paragraph_style = false;
        let mut sb_save_character_style = false;
        let mut sb_add_starter_character_styles = false;
        let mut sb_apply_character_style: Option<u64> = None;
        let mut sb_clear_character_style = false;
        let mut sb_delete_character_style: Option<u64> = None;
        let mut sb_thread_text_frames = false;
        let mut sb_unlink_text_frames = false;
        let mut sb_continue_story_next_page = false;
        let mut sb_insert_next_style_paragraph = false;
        let mut sb_set_text_hyphenation: Option<bool> = None;
        let mut sb_import_table_csv = false;
        let mut sb_paste_table_clipboard = false;
        let mut sb_autofit_table_columns = false;
        let mut sb_autofit_table_rows = false;
        let mut sb_table_auto_refit = false;
        let mut sb_table_auto_row_toggle: Option<bool> = None;
        let mut sb_merge_table_cells = false;
        let mut sb_split_table_cell = false;
        let mut sb_split_table_across_pages = false;
        let mut sb_auto_paginate_tables = false;
        let mut sb_table_cell_command: Option<TableCellCommand> = None;
        let mut sb_table_action: Option<DtpAction> = None;
        let mut clear_editing_text_id = false;
        let mut sb_lock_changed: Option<(ElementId, bool)> = None;
        let mut sb_undo: Option<InspectorEditUndo> = None;
        let track_sb_edit = !modal_open && edit_input_this_frame;
        if self.show_right_sidebar {
            egui::SidePanel::right("right_dtp_sidebar")
                .exact_width(SIDEBAR_WIDTH)
                .resizable(true)
                .min_width(280.0_f32)
                .max_width(450.0_f32)
                .show(ctx, |ui| {
                    if modal_open {
                        ui.set_enabled(false);
                    }
                    ui.add_space(SPACE_2);
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_1;
                        ui.spacing_mut().button_padding = egui::vec2(SPACE_1, 2.0_f32);
                        ui.horizontal(|ui| {
                            let deck_tab = |ui: &mut egui::Ui, deck: SidebarDeck, icon: &str, label: &str, tip: &str, cur: &mut SidebarDeck| {
                                let is_cur = *cur == deck;
                                if ui_kit::toolbar_button(ui, &pal, icon, label, tip, is_cur).clicked() {
                                    *cur = deck;
                                }
                            };
                            deck_tab(ui, SidebarDeck::Properties, icons::PROPS, "Props", "Object Properties", &mut self.active_deck);
                            deck_tab(ui, SidebarDeck::Pages, icons::PAGES, "Pages", "Page Thumbnails", &mut self.active_deck);
                            deck_tab(ui, SidebarDeck::Layers, icons::LAYERS, "Layers", "Layout Layers", &mut self.active_deck);
                            deck_tab(ui, SidebarDeck::Preflight, icons::PRINT, "Print", "Preflight & PDF", &mut self.active_deck);
                        });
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
                                // Clone the document's style names/ids before taking the mutable page/element
                                // borrow; Apply/Delete/Save calls are deferred until after the sidebar pass.
                                let sb_text_style_rows: Vec<(u64, String)> = self
                                    .doc
                                    .text_styles
                                    .iter()
                                    .map(|style| (style.id, style.name.clone()))
                                    .collect();
                                let sb_character_style_rows: Vec<(u64, String, String)> = self
                                    .doc
                                    .character_styles
                                    .iter()
                                    .map(|style| {
                                        (
                                            style.id,
                                            style.name.clone(),
                                            character_style_summary(&style.overrides),
                                        )
                                    })
                                    .collect();
                                // A text selection stays usable for character-style actions even
                                // after the inline editor closes on an Inspector click, as long as
                                // its frame is still the primary selection (see
                                // `active_text_edit_selection` in app.rs).
                                let sb_character_sel = self.text_edit_selection.filter(|sel| {
                                    sel.start < sel.end
                                        && self.selected_id == Some(sel.element_id)
                                });
                                let (sb_text_flow, sb_paragraph_style_id) = {
                                    let page_ref = if sb_master {
                                        Some(&self.doc.master_page)
                                    } else {
                                        self.doc.pages.get(self.doc.active_page_idx)
                                    };
                                    match page_ref {
                                        Some(page_ref) => {
                                            let pstyle = self
                                                .selected_id
                                                .and_then(|id| page_ref.elements.get(&id))
                                                .and_then(|elem| match &elem.payload {
                                                    ElementPayload::TextFrame {
                                                        paragraph_style_id,
                                                        ..
                                                    } => *paragraph_style_id,
                                                    _ => None,
                                                });
                                            let flow = self.selected_id.and_then(|id| {
                                                text_flow_info(
                                                    &self.doc,
                                                    page_ref,
                                                    id,
                                                    &self.selected_ids,
                                                )
                                            });
                                            (flow, pstyle)
                                        }
                                        None => (None, None),
                                    }
                                };
                                let sb_linked_style_snapshot: Option<(String, TextStyle)> =
                                    sb_paragraph_style_id.and_then(|id| {
                                        self.doc
                                            .text_style_by_id(id)
                                            .map(|style| (style.name.clone(), style.style.clone()))
                                    });
                                let sb_linked_style_name: Option<String> =
                                    sb_paragraph_style_id.map(|id| {
                                        self.doc
                                            .text_style_by_id(id)
                                            .map(|style| style.name.clone())
                                            .unwrap_or_else(|| "Paragraph Style".to_string())
                                    });
                                let sb_table_split_available = if sb_master {
                                    None
                                } else {
                                    self.selected_table_split_availability()
                                };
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
                                        let (type_icon, type_label) = match &elem.payload {
                                            ElementPayload::TextFrame { .. } => (icons::TEXT, "Text"),
                                            ElementPayload::Shape { .. } => (icons::RECTANGLE, "Shape"),
                                            ElementPayload::PictureFrame { .. } => (icons::IMAGE, "Image"),
                                            ElementPayload::Table { .. } => (icons::TABLE, "Table"),
                                        };
                                        let _ = ui_kit::card(ui, &pal, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(egui::RichText::new(type_icon).size(ICON_LG).color(pal.accent));
                                                ui.label(
                                                    ui_kit::text_label(truncate_for_toolbar(&elem.name, 16))
                                                        .font(semibold_font(TYPE_LABEL)),
                                                )
                                                .on_hover_text(&elem.name);
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    if selected_count > 1 {
                                                        let grp_tag = if sb_single_group || sb_has_group {
                                                            format!("Grouped · {}", selected_count)
                                                        } else {
                                                            format!("{} selected", selected_count)
                                                        };
                                                        ui_kit::badge(ui, &pal, &grp_tag, BadgeTone::Accent);
                                                    }
                                                    ui_kit::badge(ui, &pal, type_label, BadgeTone::Neutral);
                                                });
                                            });
                                            if selected_count > 1 {
                                                ui.add_space(SPACE_1);
                                                if sb_single_group || sb_has_group {
                                                    ui_kit::badge(ui, &pal, "edits: primary only", BadgeTone::Neutral)
                                                        .on_hover_text("A grouped selection keeps its members' relative layout: Properties edits change the primary object only. Drag the group on canvas or use Arrange to transform the whole group.");
                                                } else {
                                                    ui_kit::badge(ui, &pal, "edits: all selected", BadgeTone::Neutral)
                                                        .on_hover_text("Properties geometry, opacity and matching-payload style/fill edits are applied to every unlocked selected object. Mixed payload kinds receive geometry/opacity only; table cells/dimensions, text content and image paths are never copied.");
                                                }
                                            }
                                        });
                                        ui.add_space(SPACE_2);

                                        let u = self.doc.unit_system;
                                        // Lines keep their 2 pt thickness envelope; area shapes use
                                        // the 10 pt editing floor. See LayoutElement::min_edit_dimension_pt.
                                        let line_like = elem.is_thin_line();
                                        let min_dim_pt = elem.min_edit_dimension_pt();
                                        let min_dim = u.from_points(min_dim_pt);
                                        let max_dim = u.from_points(14400.0_f32);
                                        let max_pos = u.from_points(1_000_000.0_f32);
                                        let dim_spd = match u {
                                            UnitSystem::Inches => 0.05_f32,
                                            UnitSystem::Millimeters => 1.0_f32,
                                            UnitSystem::Centimeters => 0.1_f32,
                                            UnitSystem::Points => 1.0_f32,
                                        };
                                        let _ = ui_kit::section(ui, &pal, icons::OBJECTS, "Transform & Rotation", true, |ui| {
                                            egui::Grid::new("props_transform_grid").show(ui, |ui| {
                                                ui.label(ui_kit::text_label("X:"));
                                                let mut x_v = u.from_points(elem.x);
                                                let x_r = ui.add(egui::DragValue::new(&mut x_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                                                if x_r.changed() { elem.x = u.to_points(x_v); }
                                                ui.end_row();

                                                ui.label(ui_kit::text_label("Y:"));
                                                let mut y_v = u.from_points(elem.y);
                                                let y_r = ui.add(egui::DragValue::new(&mut y_v).speed(dim_spd).clamp_range(-max_pos..=max_pos));
                                                if y_r.changed() { elem.y = u.to_points(y_v); }
                                                ui.end_row();

                                                ui.label(ui_kit::text_label("Width:"));
                                                let mut w_v = u.from_points(elem.width);
                                                let w_r = ui.add(egui::DragValue::new(&mut w_v).speed(dim_spd).clamp_range(min_dim..=max_dim));
                                                let w_changed = w_r.changed();
                                                ui.end_row();

                                                ui.label(ui_kit::text_label("Lock Ratio:"));
                                                let mut is_aspect_locked = if line_like {
                                                    false
                                                } else {
                                                    match &elem.payload {
                                                        ElementPayload::PictureFrame { lock_aspect_ratio, .. } => *lock_aspect_ratio,
                                                        _ => self.element_aspect_locked,
                                                    }
                                                };
                                                let lock_tip = if line_like {
                                                    "Lines use length × thickness; aspect-ratio locking is not applied"
                                                } else if is_aspect_locked {
                                                    "Aspect Ratio Locked: Width & Height scale proportionally"
                                                } else {
                                                    "Aspect Ratio Unlocked: Width & Height scale independently"
                                                };
                                                if ui_kit::icon_button_enabled(
                                                    ui,
                                                    &pal,
                                                    if is_aspect_locked { icons::LOCK } else { icons::UNLOCK },
                                                    lock_tip,
                                                    is_aspect_locked,
                                                    !line_like,
                                                ) {
                                                    is_aspect_locked = !is_aspect_locked;
                                                    if let ElementPayload::PictureFrame { lock_aspect_ratio, .. } = &mut elem.payload {
                                                        *lock_aspect_ratio = is_aspect_locked;
                                                    }
                                                    self.element_aspect_locked = is_aspect_locked;
                                                    self.status_notification = Some(((if is_aspect_locked { "Aspect Ratio Locked" } else { "Aspect Ratio Unlocked" }).to_string(), Instant::now()));
                                                }
                                                ui.end_row();

                                                ui.label(ui_kit::text_label("Height:"));
                                                let auto_rows_table = matches!(
                                                    &elem.payload,
                                                    ElementPayload::Table {
                                                        auto_row_heights: true,
                                                        ..
                                                    }
                                                );
                                                let mut h_v = u.from_points(elem.height);
                                                let h_r = ui
                                                    .add_enabled_ui(!auto_rows_table, |ui| {
                                                        ui.add(
                                                            egui::DragValue::new(&mut h_v)
                                                                .speed(dim_spd)
                                                                .clamp_range(min_dim..=max_dim),
                                                        )
                                                    })
                                                    .inner
                                                    .on_disabled_hover_text(
                                                        "Height follows wrapped cell content while Auto-fit rows is on",
                                                    );
                                                let h_changed = h_r.changed();
                                                ui.end_row();

                                                let aspect = (elem.width / elem.height.max(1.0)).max(0.001);
                                                if w_changed {
                                                    let new_w = u.to_points(w_v).max(min_dim_pt);
                                                    elem.width = new_w;
                                                    if is_aspect_locked && !auto_rows_table {
                                                        elem.height = (new_w / aspect).max(min_dim_pt);
                                                    }
                                                }
                                                if h_changed {
                                                    let new_h = u.to_points(h_v).max(min_dim_pt);
                                                    elem.height = new_h;
                                                    if is_aspect_locked {
                                                        elem.width = (new_h * aspect).max(min_dim_pt);
                                                    }
                                                }
                                                if w_changed || h_changed {
                                                    let mut auto_table_edited = false;
                                                    if let ElementPayload::Table { col_widths, row_heights, auto_row_heights, .. } = &mut elem.payload {
                                                        auto_table_edited = *auto_row_heights;
                                                        let sum_w: f32 = col_widths.iter().sum();
                                                        if sum_w > 0.0_f32 {
                                                            let sw = elem.width / sum_w;
                                                            for cw in col_widths.iter_mut() { *cw *= sw; }
                                                        }
                                                        if !auto_table_edited {
                                                            let sum_h: f32 = row_heights.iter().sum();
                                                            if sum_h > 0.0_f32 {
                                                                let sh = elem.height / sum_h;
                                                                for rh in row_heights.iter_mut() { *rh *= sh; }
                                                            }
                                                        }
                                                    } else if let ElementPayload::PictureFrame { image_path: Some(ref p), ref crop, ref mut effective_dpi, .. } = elem.payload {
                                                        if let Ok((ow, oh)) = image::image_dimensions(p) {
                                                            *effective_dpi = calculate_effective_dpi(ow as usize, oh as usize, elem.width, elem.height, crop);
                                                        }
                                                    }
                                                    if auto_table_edited {
                                                        // Width changes alter wrapping (height changes are
                                                        // overridden by the content-driven height).
                                                        sb_table_auto_refit = true;
                                                    }
                                                }

                                                ui.label(ui_kit::text_label("Rotation:"));
                                                ui.add(egui::DragValue::new(&mut elem.rotation_deg).speed(1.0_f32).clamp_range(-3600.0_f32..=3600.0_f32).suffix("°"));
                                                ui.end_row();

                                                ui.label(ui_kit::text_label("Opacity:"));
                                                let mut op = (elem.opacity * 100.0_f32).round();
                                                let op_r = ui.add(egui::Slider::new(&mut op, 0.0..=100.0).suffix("%"));
                                                if op_r.changed() {
                                                    elem.opacity = (op / 100.0_f32).clamp(0.0_f32, 1.0_f32);
                                                }
                                                ui.end_row();

                                                ui.label(ui_kit::text_label("Lock Object:"));
                                                let mut lock_v = elem.locked;
                                                if ui.checkbox(&mut lock_v, "Prevent drag").changed() {
                                                    sb_lock_changed = Some((id, lock_v));
                                                }
                                                ui.end_row();
                                            });
                                        });

                                        match &mut elem.payload {
                                            ElementPayload::Shape { ref mut kind, fill, stroke, shadow } => {
                                                match kind {
                                                    ShapeKind::RoundedRect { ref mut corner_radius } | ShapeKind::Rectangle { ref mut corner_radius } => {
                                                        let _ = ui_kit::section(ui, &pal, icons::ROUNDED_RECT, "Corner Rounding", false, |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label("Radius:");
                                                                ui.add(egui::DragValue::new(corner_radius).speed(0.5_f32).clamp_range(0.0..=100.0).suffix(" pt"));
                                                            });
                                                        });
                                                    }
                                                    _ => {}
                                                }
                                                let _ = ui_kit::section(ui, &pal, icons::FILL, "Area & Fill Color", true, |ui| {
                                                    let mut switch_fill = None;
                                                    match fill {
                                                        FillStyle::Solid(fc) => {
                                                            ui.horizontal(|ui| {
                                                                ui.label("Color:");
                                                                let mut c = egui::Color32::from_rgba_premultiplied(fc[0], fc[1], fc[2], fc[3]);
                                                                if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
                                                                    *fc = [c.r(), c.g(), c.b(), c.a()];
                                                                }
                                                                if ui_kit::icon_button(ui, &pal, icons::EYEDROPPER, "Eyedropper: Pick color from canvas for Fill", false) {
                                                                    sb_eyedropper_target = Some((EyedropperTarget::Fill, "Eyedropper Active: Click any pixel on canvas to set Fill Color"));
                                                                }
                                                                if ui_kit::ghost_button(ui, &pal, Some(icons::FADERS), "Linear").on_hover_text("Switch to Linear Gradient Fill").clicked() {
                                                                    switch_fill = Some(FillStyle::LinearGradient {
                                                                        start_color: *fc,
                                                                        end_color: [255, 255, 255, 255],
                                                                        angle_deg: 90.0_f32,
                                                                    });
                                                                }
                                                                if ui_kit::ghost_button(ui, &pal, Some(icons::MINUS), "None").clicked() { switch_fill = Some(FillStyle::None); }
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
                                                            ui_kit::labeled_slider(ui, "Angle", egui::Slider::new(angle_deg, 0.0..=360.0).suffix("°"));
                                                            ui.horizontal(|ui| {
                                                                if ui_kit::ghost_button(ui, &pal, Some(icons::FILL), "Solid").on_hover_text("Switch to Solid Color Fill").clicked() {
                                                                    switch_fill = Some(FillStyle::Solid(*start_color));
                                                                }
                                                                if ui_kit::ghost_button(ui, &pal, Some(icons::MINUS), "None").clicked() { switch_fill = Some(FillStyle::None); }
                                                            });
                                                        }
                                                        FillStyle::None => {
                                                            if ui_kit::toolbar_button(ui, &pal, icons::PLUS, "Add Solid Fill", "Add a solid fill", false).clicked() {
                                                                switch_fill = Some(FillStyle::Solid(crate::app::DEFAULT_SHAPE_FILL));
                                                            }
                                                        }
                                                    }
                                                    if let Some(nf) = switch_fill { *fill = nf; }

                                                    ui.add_space(SPACE_1);
                                                    ui.label(ui_kit::text_muted(&pal, "Quick Swatches:"));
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

                                                let _ = ui_kit::section(ui, &pal, icons::BORDER, "Line & Border", false, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Width:");
                                                        ui.add(egui::DragValue::new(&mut stroke.width).speed(0.25_f32).clamp_range(0.0..=24.0).suffix(" pt"));
                                                        let mut s_c = egui::Color32::from_rgba_premultiplied(stroke.color[0], stroke.color[1], stroke.color[2], stroke.color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut s_c, egui::color_picker::Alpha::Opaque).changed() {
                                                            stroke.color = [s_c.r(), s_c.g(), s_c.b(), s_c.a()];
                                                        }
                                                        if ui_kit::icon_button(ui, &pal, icons::EYEDROPPER, "Eyedropper: Pick color from canvas for Border", false) {
                                                            sb_eyedropper_target = Some((EyedropperTarget::Outline, "Eyedropper Active: Click any pixel on canvas to set Border Color"));
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Dashes:");
                                                        draw_dash_pattern_picker(ui, "sb_shape_dash", stroke);
                                                    });
                                                });

                                                let _ = ui_kit::section(ui, &pal, icons::LAYERS, "Drop Shadow", false, |ui| {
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
                                                draw_text_wrap_section(ui, &pal, &mut elem.text_wrap);
                                            }
                                            ElementPayload::TextFrame { style, columns, column_gutter_pt, vertical_align, padding_pt, hyphenate, artistic, auto_size, runs, first_line_indent_pt, text_path, .. } => {
                                                let is_continuation = sb_text_flow.as_ref().map(|info| info.is_continuation).unwrap_or(false);
                                                if is_continuation {
                                                    ui.label(ui_kit::text_muted(
                                                        &pal,
                                                        "Continuation frame — click inside this frame or any frame in the story to edit inline.",
                                                    ));
                                                    ui.label(ui_kit::text_muted(
                                                        &pal,
                                                        "Formatting is controlled by the head frame; move or resize this frame here or on the canvas to change where the story continues.",
                                                    ));
                                                    ui.add_space(SPACE_2);
                                                } else {
                                                let _ = ui_kit::section(ui, &pal, icons::TEXT, "Curved Text", true, |ui| {
                                                    let mut enabled = text_path.is_some();
                                                    if ui.checkbox(&mut enabled, "Arc / circular text")
                                                        .on_hover_text("Render this frame's text along an arc or circle. The frame's width/height define the path circle.")
                                                        .changed()
                                                    {
                                                        if enabled {
                                                            *text_path = Some(crate::model::TextPathSettings::default());
                                                        } else {
                                                            *text_path = None;
                                                        }
                                                    }
                                                    if let Some(path) = text_path.as_mut() {
                                                        ui.horizontal(|ui| {
                                                            ui.label(ui_kit::text_label("Preset:"));
                                                            if ui.button("Top arc").clicked() {
                                                                path.mode = crate::model::TextPathMode::Arc;
                                                                path.start_angle_deg = -180.0_f32;
                                                                path.sweep_angle_deg = 180.0_f32;
                                                            }
                                                            if ui.button("Bottom arc").clicked() {
                                                                path.mode = crate::model::TextPathMode::Arc;
                                                                path.start_angle_deg = 180.0_f32;
                                                                path.sweep_angle_deg = -180.0_f32;
                                                            }
                                                            if ui.button("Full circle").clicked() {
                                                                path.mode = crate::model::TextPathMode::Circle;
                                                                path.start_angle_deg = 90.0_f32;
                                                                path.sweep_angle_deg = 360.0_f32;
                                                            }
                                                        });
                                                        let previous_mode = path.mode;
                                                        ui.horizontal(|ui| {
                                                            ui.label(ui_kit::text_label("Path:"));
                                                            ui_kit::combo_box("text_path_mode_cb")
                                                                .selected_text(match path.mode {
                                                                    crate::model::TextPathMode::Arc => "Arc",
                                                                    crate::model::TextPathMode::Circle => "Circle",
                                                                })
                                                                .show_ui(ui, |ui| {
                                                                    ui.selectable_value(&mut path.mode, crate::model::TextPathMode::Arc, "Arc");
                                                                    ui.selectable_value(&mut path.mode, crate::model::TextPathMode::Circle, "Circle");
                                                                });
                                                        });
                                                        if path.mode != previous_mode {
                                                            match path.mode {
                                                                crate::model::TextPathMode::Arc => {
                                                                    path.start_angle_deg = -180.0_f32;
                                                                    path.sweep_angle_deg = 180.0_f32;
                                                                }
                                                                crate::model::TextPathMode::Circle => {
                                                                    path.start_angle_deg = 90.0_f32;
                                                                    path.sweep_angle_deg = 360.0_f32;
                                                                }
                                                            }
                                                        }
                                                        ui.horizontal(|ui| {
                                                            ui.label(ui_kit::text_label("Start:"));
                                                            ui.add(egui::DragValue::new(&mut path.start_angle_deg).speed(1.0_f32).suffix("°"));
                                                            ui.label(ui_kit::text_label("Sweep:"));
                                                            ui.add(egui::DragValue::new(&mut path.sweep_angle_deg).speed(1.0_f32).clamp_range(-720.0_f32..=720.0_f32).suffix("°"));
                                                        });
                                                        ui.horizontal(|ui| {
                                                            ui.label(ui_kit::text_label("Baseline offset:"));
                                                            ui.add(egui::DragValue::new(&mut path.baseline_offset_pt).speed(0.25_f32).clamp_range(-100.0_f32..=100.0_f32).suffix(" pt"));
                                                        });
                                                        ui.horizontal(|ui| {
                                                            ui.label(ui_kit::text_label("Tracking:"));
                                                            ui.add(egui::DragValue::new(&mut path.tracking_pt).speed(0.1_f32).clamp_range(-20.0_f32..=100.0_f32).suffix(" pt"));
                                                        });
                                                        ui.horizontal(|ui| {
                                                            ui.label(ui_kit::text_label("Align:"));
                                                            ui_kit::combo_box("text_path_align_cb")
                                                                .selected_text(match path.align {
                                                                    crate::model::TextPathAlign::Start => "Start",
                                                                    crate::model::TextPathAlign::Center => "Center",
                                                                    crate::model::TextPathAlign::End => "End",
                                                                })
                                                                .show_ui(ui, |ui| {
                                                                    ui.selectable_value(&mut path.align, crate::model::TextPathAlign::Start, "Start");
                                                                    ui.selectable_value(&mut path.align, crate::model::TextPathAlign::Center, "Center");
                                                                    ui.selectable_value(&mut path.align, crate::model::TextPathAlign::End, "End");
                                                                });
                                                        });
                                                        ui.checkbox(&mut path.fit_to_path, "Fit text to path")
                                                            .on_hover_text("Shrink the font when the text is longer than the requested arc or circle.");
                                                        ui.label(ui_kit::text_caption(
                                                            "Single-line path text. Radius is half of the smaller frame dimension; glyphs may extend beyond the frame box. Click inside to edit inline; the canvas shows a flat preview until editing finishes. Underline/strikethrough are not applied to curved glyphs.",
                                                        ));
                                                    }
                                                });
                                                ui.add_space(SPACE_1);
                                                let _ = ui_kit::section(ui, &pal, icons::TEXT, "Text & Typography", true, |ui| {
                                                    ui.label(ui_kit::text_caption(
                                                        "Text is edited inline on the page. Click inside a frame or press F2; Esc finishes editing. Use this panel for styling and story properties.",
                                                    ));
                                                    ui.add_space(SPACE_1);
                                                    ui_kit::combo_box("sb_font_family_cb")
                                                        .selected_text(&style.font_family)
                                                        .width(180.0_f32)
                                                        .show_ui(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(egui::RichText::new(icons::SEARCH).color(pal.text_muted));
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
                                                        ui.label(ui_kit::text_label("Size:"));
                                                        ui.add(egui::DragValue::new(&mut style.font_size).speed(0.5_f32).clamp_range(6.0..=144.0).suffix(" pt"));
                                                        let mut tc = egui::Color32::from_rgba_premultiplied(style.color[0], style.color[1], style.color[2], style.color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut tc, egui::color_picker::Alpha::Opaque).changed() {
                                                            style.color = [tc.r(), tc.g(), tc.b(), tc.a()];
                                                        }
                                                        if ui_kit::icon_button(ui, &pal, icons::EYEDROPPER, "Eyedropper: Pick color from canvas for Text Color", false) {
                                                            sb_eyedropper_target = Some((EyedropperTarget::TextColor, "Eyedropper Active: Click any pixel on canvas to set Text Color"));
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        let b = style.bold;
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_BOLD, "Bold", b) { style.bold = !b; ui.ctx().request_repaint(); }
                                                        let it = style.italic;
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_ITALIC, "Italic", it) { style.italic = !it; ui.ctx().request_repaint(); }
                                                        let u_line = style.underline;
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_UNDERLINE, "Underline", u_line) { style.underline = !u_line; ui.ctx().request_repaint(); }
                                                        let s_line = style.strikethrough;
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_STRIKETHROUGH, "Strikethrough", s_line) { style.strikethrough = !s_line; ui.ctx().request_repaint(); }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Line Height:"));
                                                        if ui.add(egui::DragValue::new(&mut style.line_height_factor).speed(0.05_f32).clamp_range(0.8..=3.0)).changed() {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Tracking:"));
                                                        if ui
                                                            .add(
                                                                egui::DragValue::new(
                                                                    &mut style.tracking_pt,
                                                                )
                                                                .speed(0.1_f32)
                                                                .clamp_range(-20.0_f32..=100.0_f32)
                                                                .suffix(" pt"),
                                                            )
                                                            .on_hover_text(
                                                                "Extra advance after each character except the last; negative tightens, positive loosens",
                                                            )
                                                            .changed()
                                                        {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Word Spacing:"));
                                                        if ui
                                                            .add(
                                                                egui::DragValue::new(
                                                                    &mut style.word_spacing_pt,
                                                                )
                                                                .speed(0.1_f32)
                                                                .clamp_range(-20.0_f32..=100.0_f32)
                                                                .suffix(" pt"),
                                                            )
                                                            .on_hover_text(
                                                                "Extra advance added after each space character; negative tightens, positive loosens",
                                                            )
                                                            .changed()
                                                        {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        if ui
                                                            .checkbox(
                                                                &mut style.kerning_enabled,
                                                                "Kerning & Ligatures",
                                                            )
                                                            .on_hover_text(
                                                                "Preserve font kerning and ligatures; disable to measure and paint characters independently",
                                                            )
                                                            .changed()
                                                        {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Baseline Shift:"));
                                                        if ui
                                                            .add(
                                                                egui::DragValue::new(
                                                                    &mut style.baseline_shift_pt,
                                                                )
                                                                .speed(0.25_f32)
                                                                .clamp_range(-200.0_f32..=200.0_f32)
                                                                .suffix(" pt"),
                                                            )
                                                            .on_hover_text(
                                                                "Raise or lower text relative to the baseline; pair with a smaller font size for superscript/subscript",
                                                            )
                                                            .changed()
                                                        {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        if ui.checkbox(&mut style.auto_shrink_to_fit, "Fit text to frame (shrink font)")
                                                            .on_hover_text("Automatically reduce font size when text overflows frame boundaries (the frame stays the same size)")
                                                            .changed()
                                                        {
                                                            clear_editing_text_id = true;
                                                            ui.ctx().request_repaint();
                                                        }
                                                    });
                                                    ui.separator();
                                                    let mut sizing_changed = false;
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Text type:"));
                                                        if ui.selectable_label(!*artistic, "Frame text")
                                                            .on_hover_text("Wraps to the frame width; reposition/resize the frame to control the flow")
                                                            .clicked()
                                                            && *artistic
                                                        {
                                                            *artistic = false;
                                                            sizing_changed = true;
                                                        }
                                                        if ui.selectable_label(*artistic, "Artistic")
                                                            .on_hover_text("Single-line heading/caption that never wraps and grows/shrinks with its text")
                                                            .clicked()
                                                            && !*artistic
                                                        {
                                                            *artistic = true;
                                                            if *auto_size == crate::model::TextAutoSize::Fixed {
                                                                *auto_size = crate::model::TextAutoSize::FitBoth;
                                                            }
                                                            sizing_changed = true;
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Auto-size:"));
                                                        let mut size_mode = *auto_size;
                                                        ui_kit::combo_box("sb_text_auto_size_cb")
                                                            .selected_text(match size_mode {
                                                                crate::model::TextAutoSize::Fixed => "Fixed frame size",
                                                                crate::model::TextAutoSize::FitHeight => "Fit frame height to text",
                                                                crate::model::TextAutoSize::FitBoth => "Fit frame to text (W & H)",
                                                            })
                                                            .width(190.0_f32)
                                                            .show_ui(ui, |ui| {
                                                                ui.selectable_value(
                                                                    &mut size_mode,
                                                                    crate::model::TextAutoSize::Fixed,
                                                                    "Fixed frame size",
                                                                );
                                                                ui.selectable_value(
                                                                    &mut size_mode,
                                                                    crate::model::TextAutoSize::FitHeight,
                                                                    "Fit frame height to text",
                                                                );
                                                                ui.selectable_value(
                                                                    &mut size_mode,
                                                                    crate::model::TextAutoSize::FitBoth,
                                                                    "Fit frame to text (W & H)",
                                                                );
                                                            });
                                                        if size_mode != *auto_size {
                                                            *auto_size = size_mode;
                                                            sizing_changed = true;
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("First-line indent:"));
                                                        if ui
                                                            .add(
                                                                egui::DragValue::new(first_line_indent_pt)
                                                                    .speed(0.5_f32)
                                                                    .clamp_range(-1000.0_f32..=1000.0_f32)
                                                                    .suffix(" pt"),
                                                            )
                                                            .on_hover_text(
                                                                "Positive indents the first line of each paragraph; negative creates a hanging indent (first line further left, subsequent lines at the frame's normal left). 0 = flush.",
                                                            )
                                                            .changed()
                                                        {
                                                            sizing_changed = true;
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Space before:"));
                                                        if ui
                                                            .add(
                                                                egui::DragValue::new(&mut style.space_before_pt)
                                                                    .speed(0.5_f32)
                                                                    .clamp_range(0.0_f32..=crate::model::MAX_TEXT_PARAGRAPH_SPACE_PT)
                                                                    .suffix(" pt"),
                                                            )
                                                            .on_hover_text(
                                                                "Space before each paragraph. It is added between paragraphs (after the previous paragraph's Space after) and is suppressed at the top of a frame/column and before the story's first paragraph. 0 = none.",
                                                            )
                                                            .changed()
                                                        {
                                                            sizing_changed = true;
                                                        }
                                                        ui.label(ui_kit::text_label("Space after:"));
                                                        if ui
                                                            .add(
                                                                egui::DragValue::new(&mut style.space_after_pt)
                                                                    .speed(0.5_f32)
                                                                    .clamp_range(0.0_f32..=crate::model::MAX_TEXT_PARAGRAPH_SPACE_PT)
                                                                    .suffix(" pt"),
                                                            )
                                                            .on_hover_text(
                                                                "Space after each paragraph. It is added before the next paragraph's Space before and is suppressed at the bottom of the story and at a frame/column break. 0 = none.",
                                                            )
                                                            .changed()
                                                        {
                                                            sizing_changed = true;
                                                        }
                                                    });
                                                    ui.label(ui_kit::text_muted(
                                                        &pal,
                                                        "Fit frame height keeps the width and grows/shrinks height to all lines. Fit frame text (W & H) uses the natural unwrapped size. Auto-size and Artistic apply to standalone frames; linked stories keep their frame geometry. First-line indent applies to each paragraph in this story (negative = hanging) and is used by the Word importer. Paragraph spacing is the sum of Space after + Space before between paragraphs; it applies only between paragraphs of this story (no gap before the first or after the last, and none at the top of a new frame/column). Ctrl+Z restores geometry changes.",
                                                    ));
                                                    if sizing_changed {
                                                        clear_editing_text_id = true;
                                                        ui.ctx().request_repaint();
                                                    }
                                                    let _ = ui_kit::section(ui, &pal, icons::FADERS, "Text Effects", true, |ui| {
                                                        ui.horizontal_wrapped(|ui| {
                                                            for preset in crate::style_gallery::GalleryPreset::ALL
                                                                .iter()
                                                                .copied()
                                                                .filter(|preset| {
                                                                    preset.category()
                                                                        == crate::style_gallery::GalleryCategory::Text
                                                                })
                                                            {
                                                                if ui.button(preset.name()).clicked() {
                                                                    crate::style_gallery::apply_text_preset(
                                                                        preset, style,
                                                                    );
                                                                    ui.ctx().request_repaint();
                                                                }
                                                            }
                                                        });
                                                        ui.label(ui_kit::text_caption(
                                                            "One-click text looks. Outline width/color and Text Drop Shadow below remain editable.",
                                                        ));
                                                    });
                                                    ui.separator();
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Outline:"));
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
                                                        if ui_kit::icon_button(ui, &pal, icons::EYEDROPPER, "Eyedropper: Pick color from canvas for Text Outline", false) {
                                                            sb_eyedropper_target = Some((EyedropperTarget::TextOutline, "Eyedropper Active: Click any pixel on canvas to set Text Outline"));
                                                        }
                                                    });
                                                    let _ = ui_kit::section(ui, &pal, icons::LAYERS, "Text Drop Shadow", false, |ui| {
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
                                                        ui.label(ui_kit::text_label("H-Align:"));
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_LEFT, "Left", style.align == HorizontalAlign::Left) { style.align = HorizontalAlign::Left; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_CENTER, "Center", style.align == HorizontalAlign::Center) { style.align = HorizontalAlign::Center; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_RIGHT, "Right", style.align == HorizontalAlign::Right) { style.align = HorizontalAlign::Right; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui_kit::icon_button(ui, &pal, icons::TEXT_JUSTIFY, "Justified", style.align == HorizontalAlign::Justified) { style.align = HorizontalAlign::Justified; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("V-Align:"));
                                                        if ui_kit::icon_button(ui, &pal, icons::ALIGN_TOP, "Top", *vertical_align == VerticalAlign::Top) { *vertical_align = VerticalAlign::Top; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui_kit::icon_button(ui, &pal, icons::ALIGN_VCENTER, "Middle", *vertical_align == VerticalAlign::Center) { *vertical_align = VerticalAlign::Center; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                        if ui_kit::icon_button(ui, &pal, icons::ALIGN_BOTTOM, "Bottom", *vertical_align == VerticalAlign::Bottom) { *vertical_align = VerticalAlign::Bottom; clear_editing_text_id = true; ui.ctx().request_repaint(); }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Columns:"));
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
                                                    ui.separator();
                                                    ui.add_enabled_ui(!sb_master, |ui| {
                                                        if ui_kit::secondary_button(ui, &pal, Some(icons::TEXT), "Insert Next-Style Paragraph")
                                                            .on_hover_text("Creates a new independent text frame below this story using the paragraph style's Next style — not an in-frame paragraph. Use it after a heading; set Next style in Style Manager. If Next style is none or missing, the same style is reused.")
                                                            .clicked()
                                                        {
                                                            sb_insert_next_style_paragraph = true;
                                                        }
                                                    });
                                                    ui.label(ui_kit::text_muted(
                                                        &pal,
                                                        "Next style inserts a new independent frame after this story (new page if it does not fit); it does not add a paragraph inside this frame.",
                                                    ));
                                                });
                                                }
                                                // Text Flow: story role, threading, unlink and hyphenation.
                                                // App calls are deferred via sb_* so we never borrow `self`
                                                // mutably while the element/page borrow is active.
                                                if let Some(flow) = sb_text_flow.as_ref() {
                                                    let _ = ui_kit::section(ui, &pal, icons::LINK, "Text Flow", true, |ui| {
                                                        ui.horizontal_wrapped(|ui| {
                                                            let (role, tone) = if flow.is_continuation {
                                                                ("Continuation", BadgeTone::Neutral)
                                                            } else if flow.has_next {
                                                                ("Head", BadgeTone::Accent)
                                                            } else {
                                                                ("Standalone", BadgeTone::Neutral)
                                                            };
                                                            let _ = ui_kit::badge(ui, &pal, role, tone);
                                                            ui.label(ui_kit::text_muted(
                                                                &pal,
                                                                format!(
                                                                    "{} frame{} · {} selected · {} linked",
                                                                    flow.chain_len,
                                                                    if flow.chain_len == 1 { "" } else { "s" },
                                                                    flow.selected_text_count,
                                                                    flow.selected_linked_count
                                                                ),
                                                            ));
                                                        });
                                                        ui.label(ui_kit::text_label(format!(
                                                            "Head frame: {}",
                                                            truncate_for_toolbar(&flow.head_name, 24)
                                                        )))
                                                        .on_hover_text(&flow.head_name);
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "Selected frames thread top-to-bottom, then left-to-right; continuation frames use the head frame's text & style and may live on later pages (Continue Story on Next Page). Click a frame border, Ctrl+click, or Shift+click to select frames without editing.",
                                                        ));
                                                        ui.add_space(SPACE_1);
                                                        ui.add_enabled_ui(flow.selected_editable_text_count >= 2, |ui| {
                                                            if ui_kit::secondary_button(ui, &pal, Some(icons::LINK), "Thread Selected Frames")
                                                                .on_hover_text("Thread the selected editable text frames top-to-bottom / left-to-right")
                                                                .clicked()
                                                            {
                                                                sb_thread_text_frames = true;
                                                            }
                                                        });
                                                        ui.add_enabled_ui(!sb_master, |ui| {
                                                            if ui_kit::secondary_button(ui, &pal, Some(icons::LINK), "Continue Story on Next Page")
                                                                .on_hover_text("Append an empty continuation TextFrame for this story on the page after its last frame (adds a page if needed). Overflow never creates pages automatically; this command does.")
                                                                .clicked()
                                                            {
                                                                sb_continue_story_next_page = true;
                                                            }
                                                        });
                                                        ui.add_enabled_ui(
                                                            !sb_master
                                                                && flow.selected_text_count == 1
                                                                && flow.selected_editable_text_count == 1,
                                                            |ui| {
                                                                if ui_kit::secondary_button(ui, &pal, Some(icons::TEXT), "Insert Next-Style Paragraph")
                                                                    .on_hover_text("Creates a new independent text frame after this story using the head paragraph style's Next style — not an in-frame paragraph. Use it after a heading; set Next style in Style Manager. If Next style is none or missing, the same style is reused.")
                                                                    .clicked()
                                                                {
                                                                    sb_insert_next_style_paragraph = true;
                                                                }
                                                            },
                                                        );
                                                        ui.add_enabled_ui(flow.selected_linked_count > 0, |ui| {
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::LINK_BREAK), "Unlink")
                                                                .on_hover_text("Break the flow links; story text remains in the head frame")
                                                                .clicked()
                                                            {
                                                                sb_unlink_text_frames = true;
                                                            }
                                                        });
                                                        ui.add_space(SPACE_1);
                                                        let mut hyphenate_checked = *hyphenate;
                                                        if ui.checkbox(&mut hyphenate_checked, "Hyphenate (English)")
                                                            .on_hover_text("Enable automatic English hyphenation for this story")
                                                            .changed()
                                                        {
                                                            sb_set_text_hyphenation = Some(hyphenate_checked);
                                                        }
                                                    });
                                                }
                                                if !is_continuation {
                                                    // Paragraph styles: apply links selected story heads; saving
                                                    // updates linked frames. App calls stay deferred.
                                                    let _ = ui_kit::section(ui, &pal, icons::SWATCHES, "Paragraph Styles", true, |ui| {
                                                        if let Some(linked_name) = &sb_linked_style_name {
                                                            ui.horizontal(|ui| {
                                                                let _ = ui_kit::badge(
                                                                    ui,
                                                                    &pal,
                                                                    &format!("Linked: {}", truncate_for_toolbar(linked_name, 16)),
                                                                    BadgeTone::Accent,
                                                                )
                                                                .on_hover_text(format!("Linked paragraph style: {}", linked_name));
                                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                    if ui_kit::ghost_button(ui, &pal, Some(icons::LINK_BREAK), "Detach")
                                                                        .on_hover_text("Detach selected frames from the paragraph style; current look is kept")
                                                                        .clicked()
                                                                    {
                                                                        sb_detach_paragraph_style = true;
                                                                    }
                                                                });
                                                            });
                                                        } else {
                                                            ui.label(ui_kit::text_muted(
                                                                &pal,
                                                                "Not linked to a paragraph style. Apply a style to link selected frames.",
                                                            ));
                                                        }
                                                        if sb_text_style_rows.is_empty() {
                                                            ui.label(ui_kit::text_muted(
                                                                &pal,
                                                                "No paragraph styles yet. Format the primary text frame, name the style, and choose Save Current.",
                                                            ));
                                                        } else {
                                                            for (style_id, style_name) in &sb_text_style_rows {
                                                                ui.horizontal(|ui| {
                                                                    ui.label(ui_kit::text_label(truncate_for_toolbar(style_name, 16)))
                                                                        .on_hover_text(style_name.as_str());
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        if ui_kit::icon_button(ui, &pal, icons::TRASH, "Delete paragraph style", false) {
                                                                            sb_delete_text_style = Some(*style_id);
                                                                        }
                                                                        if ui_kit::ghost_button(ui, &pal, Some(icons::CHECK), "Apply")
                                                                            .on_hover_text("Apply this paragraph style to selected frames and link them")
                                                                            .clicked()
                                                                        {
                                                                            sb_apply_text_style = Some(*style_id);
                                                                        }
                                                                    });
                                                                });
                                                            }
                                                        }
                                                        ui.add_space(SPACE_1);
                                                        ui.horizontal(|ui| {
                                                            ui.add(
                                                                egui::TextEdit::singleline(&mut self.new_text_style_name)
                                                                    .hint_text("New style name")
                                                                    .desired_width(135.0_f32),
                                                            );
                                                            if ui_kit::secondary_button(ui, &pal, Some(icons::SAVE), "Save Current")
                                                                .on_hover_text("Save the primary frame's typography as a paragraph style; selected and linked frames are updated")
                                                                .clicked()
                                                            {
                                                                sb_save_text_style = true;
                                                            }
                                                        });
                                                        if ui_kit::secondary_button(ui, &pal, Some(icons::SWATCHES), "Manage Styles...")
                                                            .on_hover_text("Open the Style Manager to rename, edit, duplicate, delete or apply paragraph styles")
                                                            .clicked()
                                                        {
                                                            sb_manage_styles = true;
                                                        }
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "Applying links selected frames; re-saving updates linked frames. Continuation frames follow the head frame.",
                                                        ));
                                                    });

                                                    // Character styles: inline runs in the edited text frame.
                                                    let _ = ui_kit::section(ui, &pal, icons::FADERS, "Character Styles", true, |ui| {
                                                        let sel_len = sb_character_sel
                                                            .map(|sel| sel.end.saturating_sub(sel.start))
                                                            .unwrap_or(0);
                                                        let sel_can_apply = sb_character_sel.is_some() && sel_len > 0;
                                                        if sb_character_sel.is_some() {
                                                            ui.label(ui_kit::text_accent(
                                                                &pal,
                                                                format!("Selection: {} chars — choose a style", sel_len),
                                                            ));
                                                        } else {
                                                            ui.label(ui_kit::text_muted(
                                                                &pal,
                                                                "Click text to edit, drag to select some, then apply a style.",
                                                            ));
                                                        }
                                                        ui.add_space(SPACE_1);
                                                        ui.add(
                                                            egui::TextEdit::singleline(&mut self.new_character_style_name)
                                                                .hint_text("Character style name")
                                                                .desired_width(220.0_f32),
                                                        );
                                                        ui.add_enabled_ui(sel_can_apply, |ui| {
                                                            if ui_kit::secondary_button(ui, &pal, Some(icons::SAVE), "Capture Selection")
                                                                .on_hover_text("Capture the selected text's formatting as a reusable character style (blank name auto-names)")
                                                                .clicked()
                                                            {
                                                                sb_save_character_style = true;
                                                            }
                                                        });
                                                        if sb_character_style_rows.is_empty() {
                                                            ui.label(ui_kit::text_muted(
                                                                &pal,
                                                                "No character styles yet. Select text and Capture Selection, or add starter styles.",
                                                            ));
                                                        } else {
                                                            for (style_id, style_name, summary) in &sb_character_style_rows {
                                                                ui.horizontal(|ui| {
                                                                    ui.label(ui_kit::text_label(truncate_for_toolbar(style_name, 20)))
                                                                        .on_hover_text(style_name.as_str());
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        if ui_kit::icon_button(ui, &pal, icons::TRASH, "Delete character style", false) {
                                                                            sb_delete_character_style = Some(*style_id);
                                                                        }
                                                                    });
                                                                });
                                                                ui.horizontal(|ui| {
                                                                    ui.label(ui_kit::text_muted(&pal, truncate_for_toolbar(summary, 16)))
                                                                        .on_hover_text(summary.as_str());
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        ui.add_enabled_ui(sel_can_apply, |ui| {
                                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Clear")
                                                                                .on_hover_text("Clear character-style runs in the selected text")
                                                                                .clicked()
                                                                            {
                                                                                sb_clear_character_style = true;
                                                                            }
                                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::CHECK), "Apply")
                                                                                .on_hover_text("Apply this character style to the selected text")
                                                                                .clicked()
                                                                            {
                                                                                sb_apply_character_style = Some(*style_id);
                                                                            }
                                                                        });
                                                                    });
                                                                });
                                                                ui.add_space(SPACE_1);
                                                            }
                                                        }
                                                        if sb_character_style_rows.len() < 5 {
                                                            ui.horizontal(|ui| {
                                                                if ui_kit::ghost_button(ui, &pal, Some(icons::MAGIC), "Add Starter Styles")
                                    .on_hover_text(
                                        "Add starter character styles: Strong, Emphasis, Underline, Accent, Strong Accent, Superscript, Subscript",
                                    )
                                                                    .clicked()
                                                                {
                                                                    sb_add_starter_character_styles = true;
                                                                }
                                                            });
                                                        }
                                                        ui.add_space(SPACE_1);
                                                        if ui_kit::secondary_button(
                                                            ui,
                                                            &pal,
                                                            Some(icons::FADERS),
                                                            "Manage Character Styles...",
                                                        )
                                                        .on_hover_text(
                                                            "Open the Character Style Manager to rename, edit overrides, duplicate, delete or apply character styles",
                                                        )
                                                        .clicked()
                                                        {
                                                            sb_manage_character_styles = true;
                                                        }
                                                    });
                                                }
                                                let _ = ui_kit::section(ui, &pal, icons::INFO, "Reveal Formatting", false, |ui| {
                                                    ui.label(format!(
                                                        "Paragraph style: {}",
                                                        sb_linked_style_name.as_deref().unwrap_or("None (direct formatting)")
                                                    ));
                                                    ui.label(format!(
                                                        "Font: {}  {:.1} pt  •  line height {:.2}×  •  align {:?}",
                                                        style.font_family, style.font_size, style.line_height_factor, style.align
                                                    ));
                                                    ui.label(format!(
                                                        "Colour: #{:02X}{:02X}{:02X}{:02X}  •  Bold {}  Italic {}  Underline {}  Strike {}",
                                                        style.color[0], style.color[1], style.color[2], style.color[3],
                                                        style.bold, style.italic, style.underline, style.strikethrough
                                                    ));
                                                    if let Some((_, named)) = &sb_linked_style_snapshot {
                                                        ui.label(direct_format_overrides_summary(style, named));
                                                    } else {
                                                        ui.label("No paragraph style linked — all typography here is direct formatting.");
                                                    }
                                                    ui.label(format!(
                                                        "Inline runs: {}  •  Columns: {}  •  Gutter {:.1} pt  •  Padding T{:.1}/R{:.1}/B{:.1}/L{:.1} pt  •  First-line indent {:.1} pt  •  Paragraph space before/after {:.1}/{:.1} pt",
                                                        runs.len(),
                                                        columns,
                                                        column_gutter_pt,
                                                        padding_pt[0], padding_pt[1], padding_pt[2], padding_pt[3],
                                                        first_line_indent_pt,
                                                        style.space_before_pt,
                                                        style.space_after_pt
                                                    ));
                                                    ui.label(format!(
                                                        "Auto-size: {}  •  Artistic: {}  •  Hyphenate: {}  •  Wrap: {}/{}",
                                                        match auto_size {
                                                            crate::model::TextAutoSize::Fixed => "Fixed",
                                                            crate::model::TextAutoSize::FitHeight => "Fit height to text",
                                                            crate::model::TextAutoSize::FitBoth => "Fit frame to text (W & H)",
                                                        },
                                                        if *artistic { "on" } else { "off" },
                                                        if *hyphenate { "on" } else { "off" },
                                                        elem.text_wrap.mode.label(),
                                                        elem.text_wrap.side.label()
                                                    ));
                                                    if sb_text_flow.as_ref().map(|f| f.is_continuation).unwrap_or(false) {
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "Continuation frame: character/paragraph formatting comes from the story head; frame geometry and wrap are local.",
                                                        ));
                                                    }
                                                });
                                                draw_text_wrap_section(ui, &pal, &mut elem.text_wrap);
                                            }
                                            ElementPayload::PictureFrame {
                                                asset_name,
                                                image_path,
                                                effective_dpi,
                                                alt_text,
                                                decorative,
                                                stroke,
                                                corner_radius,
                                                shadow,
                                                crop,
                                                color_mode,
                                                adjustments,
                                                flip_h,
                                                flip_v,
                                                lock_aspect_ratio,
                                                ..
                                            } => {
                                                let _ = ui_kit::section(ui, &pal, icons::IMAGE_FILE, "Image File & Source", true, |ui| {
                                                    ui.label(ui_kit::text_label(format!("File: {}", asset_name)));
                                                    if let Some(p) = image_path {
                                                        ui.label(ui_kit::text_muted(&pal, format!("Path: {}", p)));
                                                    }
                                                    if ui_kit::secondary_button(ui, &pal, Some(icons::IMAGE_FILE), "Choose Image File...").clicked() {
                                                        sb_choose_image = true;
                                                    }
                                                    ui.checkbox(lock_aspect_ratio, "Lock Aspect Ratio (Default)");
                                                    ui.label(ui_kit::text_muted(&pal, format!("Resolution: {} DPI", effective_dpi)));
                                                });

                                                let _ = ui_kit::section(ui, &pal, icons::INFO, "Accessibility", true, |ui| {
                                                    ui.checkbox(
                                                        decorative,
                                                        "Decorative image (no alt text required)",
                                                    )
                                                    .on_hover_text(
                                                        "Mark purely decorative pictures (backgrounds, flourishes) so assistive technology skips them and preflight does not ask for alt text.",
                                                    );
                                                    ui.add_enabled_ui(!*decorative, |ui| {
                                                        ui.label(ui_kit::text_label("Alt text:"));
                                                        ui.add(
                                                            egui::TextEdit::multiline(&mut *alt_text)
                                                                .desired_width(ui.available_width().max(80.0_f32))
                                                                .desired_rows(2)
                                                                .hint_text("Describe the image for screen readers"),
                                                        )
                                                        .on_hover_text(
                                                            "Short description of what the picture shows or conveys. It is stored with the image and is independent of the visual caption.",
                                                        );
                                                    });
                                                    if *decorative {
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "Alt text is disabled for decorative images. The saved text is kept in case you turn this off.",
                                                        ));
                                                    } else if alt_text.trim().is_empty() {
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "No alt text yet — preflight reports this image as an accessibility reminder.",
                                                        ));
                                                    }
                                                    if selected_count > 1 {
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "Accessibility applies to the primary image only; alt text describes this specific picture.",
                                                        ));
                                                    }
                                                });

                                                let _ = ui_kit::section(ui, &pal, icons::PALETTE, "Recolor & Flip", false, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Color Mode:");
                                                        ui_kit::combo_box("side_img_mode_cb")
                                                            .selected_text(color_mode.label())
                                                            .show_ui(ui, |ui| {
                                                                ui.selectable_value(color_mode, ImageColorMode::Original, "Original (Full Color)");
                                                                ui.selectable_value(color_mode, ImageColorMode::Grayscale, "Grayscale (256 Grays)");
                                                                ui.selectable_value(color_mode, ImageColorMode::BlackAndWhite, "Black & White (1-Bit)");
                                                                ui.selectable_value(color_mode, ImageColorMode::WashoutWatermark, "Washout (Watermark Background)");
                                                            });
                                                    });
                                                    ui.horizontal(|ui| {
                                                        if ui_kit::toolbar_button(ui, &pal, icons::FLIP_H, "Flip H", "Flip Image Horizontally (H)", *flip_h).clicked() {
                                                            *flip_h = !*flip_h;
                                                        }
                                                        if ui_kit::toolbar_button(ui, &pal, icons::FLIP_V, "Flip V", "Flip Image Vertically (V)", *flip_v).clicked() {
                                                            *flip_v = !*flip_v;
                                                        }
                                                    });
                                                });

                                                let _ = ui_kit::section(ui, &pal, icons::FADERS, "Image Adjustments", true, |ui| {
                                                    let mut auto_tone = false;
                                                    let mut auto_white_balance = false;
                                                    let modified_only_id = ui.make_persistent_id("oxide_image_adjustments_modified_only");
                                                    let mut modified_only = ui.memory(|mem| {
                                                        mem.data
                                                            .get_temp::<bool>(modified_only_id)
                                                            .unwrap_or(false)
                                                    });
                                                    ui.horizontal_wrapped(|ui| {
                                                        if ui.button("Reset").clicked() {
                                                            *adjustments = ImageAdjustments::default();
                                                        }
                                                        if ui
                                                            .button("Auto Tone")
                                                            .on_hover_text(
                                                                "Histogram-based exposure and contrast suggestion from the source image",
                                                            )
                                                            .clicked()
                                                        {
                                                            auto_tone = true;
                                                        }
                                                        if ui
                                                            .button("Auto White Balance")
                                                            .on_hover_text(
                                                                "Gray-world temperature/tint suggestion from the source image",
                                                            )
                                                            .clicked()
                                                        {
                                                            auto_white_balance = true;
                                                        }
                                                        ui.menu_button(ui_kit::dropdown_label("Presets"), |ui| {
                                                            for preset in
                                                                crate::image_edit::ImagePreset::ALL
                                                            {
                                                                if ui.button(preset.label()).clicked() {
                                                                    *adjustments = preset.adjustments();
                                                                    ui.close_menu();
                                                                }
                                                            }
                                                        });
                                                        if ui
                                                            .checkbox(
                                                                &mut modified_only,
                                                                "Modified groups only",
                                                            )
                                                            .on_hover_text(
                                                                "Hide adjustment groups that still match the default values",
                                                            )
                                                            .changed()
                                                        {
                                                            ui.memory_mut(|mem| {
                                                                mem.data.insert_temp(
                                                                    modified_only_id,
                                                                    modified_only,
                                                                );
                                                            });
                                                        }
                                                    });
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.label("White Balance:");
                                                        ui.menu_button(ui_kit::dropdown_label("Presets"), |ui| {
                                                            for preset in
                                                                crate::image_edit::WhiteBalancePreset::ALL
                                                            {
                                                                if ui.button(preset.label()).clicked() {
                                                                    let (temperature, tint) =
                                                                        preset.temperature_tint();
                                                                    adjustments.temperature =
                                                                        temperature;
                                                                    adjustments.tint = tint;
                                                                    ui.close_menu();
                                                                }
                                                            }
                                                        });
                                                    });
                                                    if auto_tone || auto_white_balance {
                                                        if let Some(path) = image_path {
                                                            if let Some((w, h, rgba)) =
                                                                crate::win32_media::load_image_bytes(path)
                                                            {
                                                                if auto_tone {
                                                                    let (exposure, contrast) =
                                                                        crate::image_edit::auto_tone_parameters(
                                                                            &rgba, w, h,
                                                                        );
                                                                    adjustments.exposure = exposure;
                                                                    adjustments.contrast = contrast;
                                                                }
                                                                if auto_white_balance {
                                                                    let (temperature, tint) =
                                                                        crate::image_edit::auto_white_balance_parameters(
                                                                            &rgba, w, h,
                                                                        );
                                                                    adjustments.temperature =
                                                                        temperature;
                                                                    adjustments.tint = tint;
                                                                }
                                                            }
                                                        }
                                                    }
                                                    let groups = image_adjustment_group_flags(adjustments);
                                                    let any_group = groups.light_color
                                                        || groups.detail_effects
                                                        || groups.geometry
                                                        || groups.color_grading
                                                        || groups.mask_levels;
                                                    if modified_only && !any_group {
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "No modified adjustment groups.",
                                                        ));
                                                    }
                                                    if !modified_only || groups.light_color {
                                                        let _ = ui_kit::subsection(
                                                            ui,
                                                            "image_light_color",
                                                            "Light & Color",
                                                            true,
                                                            |ui| {
                                                                ui.columns(2, |cols| {
                                                                    ui_kit::labeled_slider(&mut cols[0], "Brightness", egui::Slider::new(&mut adjustments.brightness, -100.0_f32..=100.0_f32));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Contrast", egui::Slider::new(&mut adjustments.contrast, -100.0_f32..=100.0_f32));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Exposure", egui::Slider::new(&mut adjustments.exposure, -3.0_f32..=3.0_f32).suffix(" EV"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Saturation", egui::Slider::new(&mut adjustments.saturation, 0.0_f32..=200.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Hue", egui::Slider::new(&mut adjustments.hue_shift, -180.0_f32..=180.0_f32).suffix("°"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Lightness", egui::Slider::new(&mut adjustments.lightness, -100.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Vibrance", egui::Slider::new(&mut adjustments.vibrance, -100.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Clarity", egui::Slider::new(&mut adjustments.clarity, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Temperature", egui::Slider::new(&mut adjustments.temperature, -100.0_f32..=100.0_f32));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Tint", egui::Slider::new(&mut adjustments.tint, -100.0_f32..=100.0_f32));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Highlights", egui::Slider::new(&mut adjustments.highlights, -100.0_f32..=100.0_f32));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Shadows", egui::Slider::new(&mut adjustments.shadows, -100.0_f32..=100.0_f32));
                                                                });
                                                            },
                                                        );
                                                    }
                                                    if !modified_only || groups.detail_effects {
                                                        let _ = ui_kit::subsection(
                                                            ui,
                                                            "image_detail_effects",
                                                            "Detail & Effects",
                                                            true,
                                                            |ui| {
                                                                ui.columns(2, |cols| {
                                                                    ui_kit::labeled_slider(&mut cols[0], "Sharpen", egui::Slider::new(&mut adjustments.sharpen, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Blur", egui::Slider::new(&mut adjustments.blur, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Denoise", egui::Slider::new(&mut adjustments.denoise, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Glow", egui::Slider::new(&mut adjustments.glow, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Grain", egui::Slider::new(&mut adjustments.grain, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Bevel", egui::Slider::new(&mut adjustments.bevel, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Vignette", egui::Slider::new(&mut adjustments.vignette, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Threshold (0 off)", egui::Slider::new(&mut adjustments.threshold, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[0], "Posterize (0 off)", egui::Slider::new(&mut adjustments.posterize_levels, 0u32..=32u32));
                                                                });
                                                                ui.add_space(4.0_f32);
                                                                ui.label(ui_kit::text_label("Bevel Light"));
                                                                ui.columns(2, |cols| {
                                                                    ui_kit::labeled_slider(&mut cols[0], "Angle", egui::Slider::new(&mut adjustments.bevel_angle_deg, 0.0_f32..=360.0_f32).suffix("°"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "Width", egui::Slider::new(&mut adjustments.bevel_width, 0.0_f32..=100.0_f32).suffix("%"));
                                                                });
                                                            },
                                                        );
                                                    }
                                                    if !modified_only || groups.geometry {
                                                        let _ = ui_kit::subsection(
                                                            ui,
                                                            "image_geometry",
                                                            "Geometry",
                                                            false,
                                                            |ui| {
                                                                ui_kit::labeled_slider(ui, "Straighten", egui::Slider::new(&mut adjustments.straighten_deg, -45.0_f32..=45.0_f32).suffix("°"))
                                                                    .on_hover_text(
                                                                        "Rotates around the center and zooms to cover the frame; no transparent corners.",
                                                                    );
                                                                ui.label(ui_kit::text_label("Perspective"));
                                                                ui.columns(2, |cols| {
                                                                    ui_kit::labeled_slider(&mut cols[0], "Vertical", egui::Slider::new(&mut adjustments.perspective_v, -100.0_f32..=100.0_f32))
                                                                        .on_hover_text(
                                                                            "Keystone correction; positive enlarges the bottom/right edge.",
                                                                        );
                                                                    ui_kit::labeled_slider(&mut cols[1], "Horizontal", egui::Slider::new(&mut adjustments.perspective_h, -100.0_f32..=100.0_f32))
                                                                        .on_hover_text(
                                                                            "Keystone correction; positive enlarges the bottom/right edge. Not a four-corner perspective crop.",
                                                                        );
                                                                });
                                                            },
                                                        );
                                                    }
                                                    if !modified_only || groups.color_grading {
                                                        let _ = ui_kit::subsection(
                                                            ui,
                                                            "image_color_grading",
                                                            "Overlay & Color Grading",
                                                            false,
                                                            |ui| {
                                                                ui.label(ui_kit::text_label("Color Overlay"));
                                                                ui.horizontal_wrapped(|ui| {
                                                                    let mut overlay = egui::Color32::from_rgb(
                                                                        adjustments.overlay_color[0],
                                                                        adjustments.overlay_color[1],
                                                                        adjustments.overlay_color[2],
                                                                    );
                                                                    if egui::color_picker::color_edit_button_srgba(
                                                                        ui,
                                                                        &mut overlay,
                                                                        egui::color_picker::Alpha::Opaque,
                                                                    )
                                                                    .on_hover_text("Overlay color")
                                                                    .changed()
                                                                    {
                                                                        adjustments.overlay_color =
                                                                            overlay.to_array();
                                                                        adjustments.overlay_color[3] = 255;
                                                                    }
                                                                    ui.label(ui_kit::text_caption("Blend"));
                                                                    ui_kit::combo_box(
                                                                        "image_overlay_blend_mode",
                                                                    )
                                                                    .selected_text(
                                                                        adjustments.overlay_blend.label(),
                                                                    )
                                                                    .show_ui(ui, |ui| {
                                                                        for mode in
                                                                            crate::model::OverlayBlendMode::ALL
                                                                        {
                                                                            ui.selectable_value(
                                                                                &mut adjustments.overlay_blend,
                                                                                mode,
                                                                                mode.label(),
                                                                            );
                                                                        }
                                                                    });
                                                                });
                                                                ui_kit::labeled_slider(ui, "Overlay", egui::Slider::new(&mut adjustments.overlay_opacity, 0.0_f32..=100.0_f32).suffix("%"));
                                                                if adjustments.lut_id != 0 {
                                                                    ui.label(ui_kit::text_label("LUT"));
                                                                    ui_kit::labeled_slider(ui, "Amount", egui::Slider::new(&mut adjustments.lut_amount, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    if ui.button("Clear LUT").clicked() {
                                                                        adjustments.lut_id = 0;
                                                                        adjustments.lut_amount = 100.0_f32;
                                                                    }
                                                                }
                                                                ui.label(ui_kit::text_label("Duotone Gradient"));
                                                                ui.horizontal_wrapped(|ui| {
                                                                    ui.label(ui_kit::text_caption("Shadow"));
                                                                    let mut shadow = egui::Color32::from_rgb(
                                                                        adjustments.duotone_shadow[0],
                                                                        adjustments.duotone_shadow[1],
                                                                        adjustments.duotone_shadow[2],
                                                                    );
                                                                    if egui::color_picker::color_edit_button_srgba(
                                                                        ui,
                                                                        &mut shadow,
                                                                        egui::color_picker::Alpha::Opaque,
                                                                    )
                                                                    .on_hover_text("Gradient-map shadow color")
                                                                    .changed()
                                                                    {
                                                                        adjustments.duotone_shadow =
                                                                            shadow.to_array();
                                                                        adjustments.duotone_shadow[3] = 255;
                                                                    }
                                                                    ui.label(ui_kit::text_caption("Highlight"));
                                                                    let mut highlight = egui::Color32::from_rgb(
                                                                        adjustments.duotone_highlight[0],
                                                                        adjustments.duotone_highlight[1],
                                                                        adjustments.duotone_highlight[2],
                                                                    );
                                                                    if egui::color_picker::color_edit_button_srgba(
                                                                        ui,
                                                                        &mut highlight,
                                                                        egui::color_picker::Alpha::Opaque,
                                                                    )
                                                                    .on_hover_text("Gradient-map highlight color")
                                                                    .changed()
                                                                    {
                                                                        adjustments.duotone_highlight =
                                                                            highlight.to_array();
                                                                        adjustments.duotone_highlight[3] = 255;
                                                                    }
                                                                });
                                                                ui_kit::labeled_slider(ui, "Amount", egui::Slider::new(&mut adjustments.duotone_amount, 0.0_f32..=100.0_f32).suffix("%"));
                                                                ui.label(ui_kit::text_label("Split Toning"));
                                                                ui.horizontal_wrapped(|ui| {
                                                                    ui.label(ui_kit::text_caption("Shadows"));
                                                                    let mut shadow = egui::Color32::from_rgb(
                                                                        adjustments.split_shadow[0],
                                                                        adjustments.split_shadow[1],
                                                                        adjustments.split_shadow[2],
                                                                    );
                                                                    if egui::color_picker::color_edit_button_srgba(
                                                                        ui,
                                                                        &mut shadow,
                                                                        egui::color_picker::Alpha::Opaque,
                                                                    )
                                                                    .on_hover_text("Shadow tint color")
                                                                    .changed()
                                                                    {
                                                                        adjustments.split_shadow =
                                                                            shadow.to_array();
                                                                        adjustments.split_shadow[3] = 255;
                                                                    }
                                                                    ui.label(ui_kit::text_caption("Highlights"));
                                                                    let mut highlight = egui::Color32::from_rgb(
                                                                        adjustments.split_highlight[0],
                                                                        adjustments.split_highlight[1],
                                                                        adjustments.split_highlight[2],
                                                                    );
                                                                    if egui::color_picker::color_edit_button_srgba(
                                                                        ui,
                                                                        &mut highlight,
                                                                        egui::color_picker::Alpha::Opaque,
                                                                    )
                                                                    .on_hover_text("Highlight tint color")
                                                                    .changed()
                                                                    {
                                                                        adjustments.split_highlight =
                                                                            highlight.to_array();
                                                                        adjustments.split_highlight[3] = 255;
                                                                    }
                                                                });
                                                                ui_kit::labeled_slider(ui, "Amount", egui::Slider::new(&mut adjustments.split_amount, 0.0_f32..=100.0_f32).suffix("%"));
                                                                ui.label(ui_kit::text_label("Color Balance"));
                                                                ui.horizontal_wrapped(|ui| {
                                                                    for (label, color, hover) in [
                                                                        (
                                                                            "Shadows",
                                                                            &mut adjustments.color_balance_shadow,
                                                                            "Color-balance shadow tint",
                                                                        ),
                                                                        (
                                                                            "Midtones",
                                                                            &mut adjustments.color_balance_mid,
                                                                            "Color-balance midtone tint",
                                                                        ),
                                                                        (
                                                                            "Highlights",
                                                                            &mut adjustments.color_balance_highlight,
                                                                            "Color-balance highlight tint",
                                                                        ),
                                                                    ] {
                                                                        ui.label(ui_kit::text_caption(label));
                                                                        let mut picker = egui::Color32::from_rgb(
                                                                            color[0], color[1], color[2],
                                                                        );
                                                                        if egui::color_picker::color_edit_button_srgba(
                                                                            ui,
                                                                            &mut picker,
                                                                            egui::color_picker::Alpha::Opaque,
                                                                        )
                                                                        .on_hover_text(hover)
                                                                        .changed()
                                                                        {
                                                                            *color = picker.to_array();
                                                                            color[3] = 255;
                                                                        }
                                                                    }
                                                                });
                                                                ui_kit::labeled_slider(ui, "Amount", egui::Slider::new(&mut adjustments.color_balance_amount, 0.0_f32..=100.0_f32).suffix("%"));
                                                            },
                                                        );
                                                    }
                                                    if !modified_only || groups.mask_levels {
                                                        let _ = ui_kit::subsection(
                                                            ui,
                                                            "image_mask_levels",
                                                            "Mask & Levels",
                                                            false,
                                                            |ui| {
                                                                ui.horizontal_wrapped(|ui| {
                                                                    ui.label(ui_kit::text_label("Picture Mask"));
                                                                    ui_kit::combo_box(
                                                                        "image_mask_shape_cb",
                                                                    )
                                                                    .selected_text(
                                                                        adjustments.mask_shape.label(),
                                                                    )
                                                                    .show_ui(ui, |ui| {
                                                                        for shape in
                                                                            crate::model::PictureMaskShape::ALL
                                                                        {
                                                                            ui.selectable_value(
                                                                                &mut adjustments.mask_shape,
                                                                                shape,
                                                                                shape.label(),
                                                                            );
                                                                        }
                                                                    });
                                                                    ui.add_enabled(
                                                                        adjustments.mask_shape
                                                                            != crate::model::PictureMaskShape::None,
                                                                        egui::Checkbox::new(
                                                                            &mut adjustments.mask_invert,
                                                                            "Invert",
                                                                        ),
                                                                    );
                                                                });
                                                                ui.add_enabled_ui(
                                                                    adjustments.mask_shape
                                                                        != crate::model::PictureMaskShape::None,
                                                                    |ui| {
                                                                        ui_kit::labeled_slider(ui, "Feather", egui::Slider::new(&mut adjustments.mask_feather, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    },
                                                                );
                                                                ui.label(ui_kit::text_label("Levels"));
                                                                ui.columns(2, |cols| {
                                                                    ui_kit::labeled_slider(&mut cols[0], "Black", egui::Slider::new(&mut adjustments.levels_black, 0.0_f32..=100.0_f32).suffix("%"));
                                                                    ui_kit::labeled_slider(&mut cols[1], "White", egui::Slider::new(&mut adjustments.levels_white, 0.0_f32..=100.0_f32).suffix("%"));
                                                                });
                                                                ui_kit::labeled_slider(ui, "Gamma", egui::Slider::new(&mut adjustments.gamma, 0.1_f32..=5.0_f32));
                                                                if adjustments.levels_white < adjustments.levels_black {
                                                                    adjustments.levels_white =
                                                                        adjustments.levels_black;
                                                                }
                                                            },
                                                        );
                                                    }
                                                    ui.label(ui_kit::text_caption("Non-destructive. Applied live on the canvas and in print, PDF, and copied images."));
                                                });

                                                // Match canvas crop-bracket semantics: changing a crop
                                                // control also resizes/moves the aperture so the full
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
                                                let _ = ui_kit::section(ui, &pal, icons::CROP, "Crop & Aspect Ratio", false, |ui| {
                                                    let crop_source_size = image_path
                                                        .as_deref()
                                                        .and_then(crate::probe_image_dimensions);
                                                    ui.horizontal_wrapped(|ui| {
                                                        if ui_kit::toolbar_button(ui, &pal, icons::CROP, if self.is_crop_mode { "Done Cropping" } else { "Crop on Canvas" }, "Toggle interactive image crop handles", self.is_crop_mode).clicked() {
                                                            self.is_crop_mode = !self.is_crop_mode;
                                                            self.crop_aspect_lock = None;
                                                            self.active_crop_handle = None;
                                                            self.crop_initial_full_rect = None;
                                                        }
                                                        ui.menu_button(ui_kit::dropdown_label("Aspect Ratio"), |ui| {
                                                            crop_aspect_ratio_menu(ui, crop_source_size, &mut self.crop_aspect_lock, &mut self.is_crop_mode, &mut self.crop_custom_aspect);
                                                        });
                                                    });
                                                    let margins_enabled = self.crop_aspect_lock.is_none();
                                                    ui.add_enabled_ui(margins_enabled, |ui| {
                                                        let max_l = (95.0_f32 - crop.right * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                        let mut cl = (crop.left * 100.0_f32).min(max_l);
                                                        if ui_kit::labeled_slider(ui, "Left", egui::Slider::new(&mut cl, 0.0_f32..=max_l).suffix("%")).changed() { crop.left = cl / 100.0_f32; }
                                                        let max_r = (95.0_f32 - crop.left * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                        let mut cr = (crop.right * 100.0_f32).min(max_r);
                                                        if ui_kit::labeled_slider(ui, "Right", egui::Slider::new(&mut cr, 0.0_f32..=max_r).suffix("%")).changed() { crop.right = cr / 100.0_f32; }
                                                        let max_t = (95.0_f32 - crop.bottom * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                        let mut ct = (crop.top * 100.0_f32).min(max_t);
                                                        if ui_kit::labeled_slider(ui, "Top", egui::Slider::new(&mut ct, 0.0_f32..=max_t).suffix("%")).changed() { crop.top = ct / 100.0_f32; }
                                                        let max_b = (95.0_f32 - crop.top * 100.0_f32).clamp(0.0_f32, 85.0_f32);
                                                        let mut cb = (crop.bottom * 100.0_f32).min(max_b);
                                                        if ui_kit::labeled_slider(ui, "Bottom", egui::Slider::new(&mut cb, 0.0_f32..=max_b).suffix("%")).changed() { crop.bottom = cb / 100.0_f32; }
                                                    });
                                                    if !margins_enabled {
                                                        ui.label(ui_kit::text_muted(&pal, "Aspect ratio locked — drag crop handles or choose Free (unlocked)."));
                                                    }
                                                    if *crop != sb_trim_crop {
                                                        sb_trim_new_crop = Some(*crop);
                                                    }
                                                    if ui_kit::ghost_button(ui, &pal, Some(icons::ROTATE_CCW), "Reset All Cropping").clicked() {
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

                                                let _ = ui_kit::section(ui, &pal, icons::BORDER, "Picture Border & Frame", false, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Border Width:"));
                                                        ui.add(egui::DragValue::new(&mut stroke.width).speed(0.25_f32).clamp_range(0.0..=24.0).suffix(" pt"));
                                                        let mut s_c = egui::Color32::from_rgba_premultiplied(stroke.color[0], stroke.color[1], stroke.color[2], stroke.color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut s_c, egui::color_picker::Alpha::Opaque).changed() {
                                                            stroke.color = [s_c.r(), s_c.g(), s_c.b(), s_c.a()];
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Dashes:"));
                                                        draw_dash_pattern_picker(ui, "sb_pic_dash", stroke);
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Corner Radius:"));
                                                        ui.add(egui::DragValue::new(corner_radius).speed(0.5_f32).clamp_range(0.0..=48.0));
                                                    });
                                                });

                                                let _ = ui_kit::section(ui, &pal, icons::LAYERS, "Drop Shadow", false, |ui| {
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
                                                draw_text_wrap_section(ui, &pal, &mut elem.text_wrap);
                                            }
                                            ElementPayload::Table { rows, cols, cells, col_widths, row_heights, auto_row_heights, header_rows, border_color, border_width, header_fill, alt_row_fill, cell_formats, .. } => {
                                                while cells.len() < *rows { cells.push(vec![String::new(); *cols]); }
                                                while cells.len() > *rows { cells.pop(); }
                                                for row in cells.iter_mut() {
                                                    while row.len() < *cols { row.push(String::new()); }
                                                    while row.len() > *cols { row.pop(); }
                                                }
                                                if col_widths.len() != *cols { *col_widths = vec![elem.width / (*cols as f32).max(1.0); *cols]; }
                                                if row_heights.len() != *rows { *row_heights = vec![elem.height / (*rows as f32).max(1.0); *rows]; }
                                                *header_rows = (*header_rows).min(*rows);

                                                // Cell selection is only active when it belongs to this table.
                                                let table_cell_range = self
                                                    .table_cell_selection
                                                    .filter(|sel| sel.table_id == elem.id)
                                                    .map(|sel| sel.normalized());
                                                let table_cell_area = table_cell_range
                                                    .map(|(r0, c0, r1, c1)| {
                                                        (r1.saturating_sub(r0) + 1)
                                                            * (c1.saturating_sub(c0) + 1)
                                                    })
                                                    .unwrap_or(0);
                                                let table_cell_active = table_cell_range.is_some() && table_cell_area > 0;
                                                let table_cell_format = match table_cell_range {
                                                    Some((r0, c0, _, _)) => {
                                                        crate::table_ops::format_at(cell_formats, r0, c0)
                                                    }
                                                    None => crate::table_ops::TableCellFormat::default(),
                                                };
                                                let table_align = table_cell_format
                                                    .align
                                                    .unwrap_or(crate::table_ops::TableCellAlign::Left);
                                                let table_fill_color = self.active_fill_color;
                                                let table_text_color = self.active_stroke_color;
                                                let _ = ui_kit::section(ui, &pal, icons::TABLE, "Table Grid & Cell Geometry", true, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label(format!("Dimensions: {} rows × {} cols", rows, cols)));
                                                    });
                                                    ui.horizontal(|ui| {
                                                        if ui_kit::ghost_button(ui, &pal, Some(icons::PLUS), "Add Row").clicked() {
                                                            sb_table_action = Some(DtpAction::AddTableRow);
                                                        }
                                                        if ui_kit::icon_button_enabled(ui, &pal, icons::TRASH, "Delete Last Row", false, *rows > 1) {
                                                            sb_table_action = Some(DtpAction::DelTableRow);
                                                        }
                                                        if ui_kit::ghost_button(ui, &pal, Some(icons::PLUS), "Add Col").clicked() {
                                                            sb_table_action = Some(DtpAction::AddTableCol);
                                                        }
                                                        if ui_kit::icon_button_enabled(ui, &pal, icons::TRASH, "Delete Last Column", false, *cols > 1) {
                                                            sb_table_action = Some(DtpAction::DelTableCol);
                                                        }
                                                    });
                                                    ui.horizontal(|ui| {
                                                        if ui_kit::secondary_button(ui, &pal, Some(icons::CSV), "Import CSV...")
                                                            .on_hover_text("Replace this table with CSV data (header row included)")
                                                            .clicked()
                                                        {
                                                            sb_import_table_csv = true;
                                                        }
                                                    });
                                                    ui.horizontal_wrapped(|ui| {
                                                        if ui_kit::ghost_button(ui, &pal, Some(icons::PASTE), "Paste Clipboard (TSV/CSV)")
                                                            .on_hover_text("Replace this table with TSV/CSV text from the clipboard (header row included)")
                                                            .clicked()
                                                        {
                                                            sb_paste_table_clipboard = true;
                                                        }
                                                        if ui_kit::ghost_button(ui, &pal, Some(icons::MAGIC), "Auto-fit Columns")
                                                            .on_hover_text("Resize columns to fit their contents")
                                                            .clicked()
                                                        {
                                                            sb_autofit_table_columns = true;
                                                        }
                                                        if ui_kit::ghost_button(ui, &pal, Some(icons::MAGIC), "Auto-fit Rows")
                                                            .on_hover_text("Resize rows to fit their contents")
                                                            .clicked()
                                                        {
                                                            sb_autofit_table_rows = true;
                                                        }
                                                    });
                                                    ui.label(ui_kit::text_muted(
                                                        &pal,
                                                        "Structural edits (add/delete/import) clear cell merges and formatting.",
                                                    ));

                                                    ui_kit::section_rule(ui);
                                                    ui.label(ui_kit::text_label("Cell Selection & Formatting"));
                                                    if let Some((r0, c0, r1, c1)) = table_cell_range {
                                                        ui.label(ui_kit::text_label(format!(
                                                            "Cells: rows {}–{}, cols {}–{} ({} cells)",
                                                            r0 + 1,
                                                            r1 + 1,
                                                            c0 + 1,
                                                            c1 + 1,
                                                            table_cell_area
                                                        )));
                                                    } else {
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "Shift+drag across cells on the canvas to select a range.",
                                                        ));
                                                    }
                                                    ui.horizontal(|ui| {
                                                        ui.add_enabled_ui(table_cell_area > 1, |ui| {
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::GROUP), "Merge Cells")
                                                                .on_hover_text("Merge the selected cell range into one cell")
                                                                .clicked()
                                                            {
                                                                sb_merge_table_cells = true;
                                                            }
                                                        });
                                                        ui.add_enabled_ui(table_cell_active, |ui| {
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::UNGROUP), "Split Cell")
                                                                .on_hover_text("Split the merged cell at the selection's top-left corner")
                                                                .clicked()
                                                            {
                                                                sb_split_table_cell = true;
                                                            }
                                                        });
                                                    });
                                                    ui.add_enabled_ui(table_cell_active, |ui| {
                                                        ui.horizontal_wrapped(|ui| {
                                                            if ui_kit::icon_button(ui, &pal, icons::TEXT_BOLD, "Toggle Bold on selected cells", table_cell_format.bold) {
                                                                sb_table_cell_command = Some(TableCellCommand::ToggleBold);
                                                            }
                                                            if ui_kit::icon_button(ui, &pal, icons::TEXT_ITALIC, "Toggle Italic on selected cells", table_cell_format.italic) {
                                                                sb_table_cell_command = Some(TableCellCommand::ToggleItalic);
                                                            }
                                                            if ui_kit::icon_button(ui, &pal, icons::TEXT_UNDERLINE, "Toggle Underline on selected cells", table_cell_format.underline) {
                                                                sb_table_cell_command = Some(TableCellCommand::ToggleUnderline);
                                                            }
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::FILL), "Fill (Active Color)")
                                                                .on_hover_text("Apply the active fill color to selected cells")
                                                                .clicked()
                                                            {
                                                                sb_table_cell_command = Some(TableCellCommand::Fill(table_fill_color));
                                                            }
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Clear Fill")
                                                                .on_hover_text("Remove the fill from selected cells")
                                                                .clicked()
                                                            {
                                                                sb_table_cell_command = Some(TableCellCommand::ClearFill);
                                                            }
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::COLOR), "Text (Active Color)")
                                                                .on_hover_text("Apply the active text/outline color to selected cells")
                                                                .clicked()
                                                            {
                                                                sb_table_cell_command = Some(TableCellCommand::TextColor(table_text_color));
                                                            }
                                                            if ui_kit::icon_button(ui, &pal, icons::TEXT_LEFT, "Align selected cell text left", table_align == crate::table_ops::TableCellAlign::Left) {
                                                                sb_table_cell_command = Some(TableCellCommand::Align(crate::table_ops::TableCellAlign::Left));
                                                            }
                                                            if ui_kit::icon_button(ui, &pal, icons::TEXT_CENTER, "Align selected cell text center", table_align == crate::table_ops::TableCellAlign::Center) {
                                                                sb_table_cell_command = Some(TableCellCommand::Align(crate::table_ops::TableCellAlign::Center));
                                                            }
                                                            if ui_kit::icon_button(ui, &pal, icons::TEXT_RIGHT, "Align selected cell text right", table_align == crate::table_ops::TableCellAlign::Right) {
                                                                sb_table_cell_command = Some(TableCellCommand::Align(crate::table_ops::TableCellAlign::Right));
                                                            }
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Clear Formatting")
                                                                .on_hover_text("Clear cell formatting in the selection")
                                                                .clicked()
                                                            {
                                                                sb_table_cell_command = Some(TableCellCommand::ClearFormatting);
                                                            }
                                                        });
                                                    });

                                                    ui_kit::section_rule(ui);
                                                    ui.label(ui_kit::text_label("Column Widths (Adjust per column):"));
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
                                                        if *auto_row_heights {
                                                            // Changing column widths changes wrapping; refresh the
                                                            // content-driven row heights before the element snapshot.
                                                            sb_table_auto_refit = true;
                                                        }
                                                    }

                                                    ui_kit::section_rule(ui);
                                                    ui.label(ui_kit::text_label("Row Heights:"));
                                                    ui.horizontal(|ui| {
                                                        let mut auto_v = *auto_row_heights;
                                                        if ui
                                                            .checkbox(&mut auto_v, "Auto-fit rows to content")
                                                            .on_hover_text("When on, row heights and the table height follow the wrapped 11 pt cell text (merged cells use their merged width). Enabling recalculates heights immediately; later cell, column-width, merge, paste, CSV and find/replace edits recalc them too. Manual row heights are disabled while this is on. Turning it off keeps the current heights and stops recalculation. In a multi-selection, auto-mode table edits apply to the primary table only.")
                                                            .changed()
                                                        {
                                                            sb_table_auto_row_toggle = Some(auto_v);
                                                        }
                                                    });
                                                    if *auto_row_heights {
                                                        ui.label(ui_kit::text_muted(
                                                            &pal,
                                                            "Row heights are derived from cell content; per-row height controls are disabled. Turn this off to keep the current heights and edit rows by hand.",
                                                        ));
                                                    }
                                                    let mut row_h_changed = false;
                                                    for r_idx in 0..*rows {
                                                        if let Some(rh) = row_heights.get_mut(r_idx) {
                                                            ui.horizontal(|ui| {
                                                                ui.label(format!("Row {}:", r_idx + 1));
                                                                if ui.add_enabled(!*auto_row_heights, egui::DragValue::new(rh).speed(1.0_f32).clamp_range(16.0..=400.0).suffix(" pt")).changed() {
                                                                    row_h_changed = true;
                                                                }
                                                            });
                                                        }
                                                    }
                                                    if row_h_changed {
                                                        elem.height = row_heights.iter().sum();
                                                    }

                                                    if !sb_master {
                                                        ui_kit::section_rule(ui);
                                                        ui.label(ui_kit::text_label("Pagination"));
                                                        let (needs_split, _) = sb_table_split_available
                                                            .unwrap_or((false, *rows));
                                                        let can_split = needs_split && *rows >= 2;
                                                        ui.horizontal(|ui| {
                                                            ui.label(ui_kit::text_label("Header rows to repeat:"));
                                                            ui.add(
                                                                egui::DragValue::new(header_rows)
                                                                    .speed(1.0_f32)
                                                                    .clamp_range(0..=*rows),
                                                            )
                                                            .on_hover_text("Number of leading rows repeated at the top of each continuation page. Saved with the table and used by both Split Table Across Pages and Auto-Paginate Tables.");
                                                        });
                                                        ui.add_enabled_ui(can_split, |ui| {
                                                            if ui_kit::ghost_button(ui, &pal, Some(icons::PAGES), "Split Table Across Pages")
                                                                .on_hover_text("One-time split: move the rows that overflow the page onto new pages and repeat this table's saved top header rows on each continuation.")
                                                                .clicked()
                                                            {
                                                                sb_split_table_across_pages = true;
                                                            }
                                                        });
                                                        if ui_kit::ghost_button(ui, &pal, Some(icons::PAGES), "Auto-Paginate All Tables")
                                                            .on_hover_text("Scan all normal pages and split every native table that overflows its page, using each table's saved header-row count. Tables that fit and master-page tables are skipped; page/ID limits are reported. One undo step.")
                                                            .clicked()
                                                        {
                                                            sb_auto_paginate_tables = true;
                                                        }
                                                        if can_split {
                                                            ui.label(ui_kit::text_muted(&pal, "Header rows are saved with the table. Explicit one-time operations; other objects and later edits are not reflowed automatically."));
                                                        } else if *rows < 2 {
                                                            ui.label(ui_kit::text_muted(&pal, "A table needs at least two rows to split across pages."));
                                                        } else {
                                                            ui.label(ui_kit::text_muted(&pal, "The table already fits in the remaining space on this page."));
                                                        }
                                                    }

                                                    ui_kit::section_rule(ui);
                                                    ui.label(ui_kit::text_label("Grid Borders:"));
                                                    ui.horizontal(|ui| {
                                                        ui.label(ui_kit::text_label("Width:"));
                                                        ui.add(egui::DragValue::new(border_width).speed(0.25_f32).clamp_range(0.0..=12.0).suffix(" pt"));
                                                        let mut b_c = egui::Color32::from_rgba_premultiplied(border_color[0], border_color[1], border_color[2], border_color[3]);
                                                        if egui::color_picker::color_edit_button_srgba(ui, &mut b_c, egui::color_picker::Alpha::Opaque).changed() {
                                                            *border_color = [b_c.r(), b_c.g(), b_c.b(), b_c.a()];
                                                        }
                                                    });

                                                    ui_kit::section_rule(ui);
                                                    ui.label(ui_kit::text_label("Fills & Striping:"));
                                                    let mut has_hf = header_fill.is_some();
                                                    if ui.checkbox(&mut has_hf, "Header Fill").changed() {
                                                        *header_fill = if has_hf { Some([225, 235, 250, 255]) } else { None };
                                                    }
                                                    let mut has_af = alt_row_fill.is_some();
                                                    if ui.checkbox(&mut has_af, "Zebra Stripe Rows").changed() {
                                                        *alt_row_fill = if has_af { Some([248, 250, 254, 255]) } else { None };
                                                    }
                                                });
                                                draw_text_wrap_section(ui, &pal, &mut elem.text_wrap);
                                            }
                                        }
                                        if let Some(enabled) = sb_table_auto_row_toggle.take() {
                                            crate::table_ops::set_table_auto_row_heights(elem, enabled);
                                        }
                                        if sb_table_auto_refit {
                                            crate::table_ops::refresh_auto_fit_row_heights(elem);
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
                                    ui_kit::empty_state(
                                        ui,
                                        &pal,
                                        icons::SELECT,
                                        "No element selected",
                                        "Select or marquee an object to edit its properties. Page setup stays available below.",
                                    );
                                    ui_kit::section_rule(ui);
                                    ui.label(ui_kit::text_section(format!("{}  Page Setup", icons::PAGE_SETUP)));
                                    ui.add_space(SPACE_1);
                                    ui.label(ui_kit::text_muted(&pal, format!("Format: {}", self.doc.format.label_in_unit(self.doc.unit_system))));
                                    let u = self.doc.unit_system;
                                    let cur_dim = self.doc.format.dimensions_pt();
                                    let mut w_val = u.from_points(cur_dim.x);
                                    let mut h_val = u.from_points(cur_dim.y);
                                    let min_dim_val = u.from_points(36.0);
                                    let max_dim_val = u.from_points(14400.0);
                                    let spd = match u {
                                        UnitSystem::Inches => 0.05_f32,
                                        UnitSystem::Millimeters => 1.0_f32,
                                        UnitSystem::Centimeters => 0.1_f32,
                                        UnitSystem::Points => 1.0_f32,
                                    };

                                    egui::Grid::new("sb_page_dim_grid").show(ui, |ui| {
                                        ui.label(ui_kit::text_label("Width:"));
                                        let w_resp = ui.add(
                                            egui::DragValue::new(&mut w_val)
                                                .speed(spd)
                                                .clamp_range(min_dim_val..=max_dim_val)
                                                .suffix(format!(" {}", u.label()))
                                        );
                                        ui.end_row();

                                        ui.label(ui_kit::text_label("Height:"));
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
                                        if ui_kit::toolbar_button(ui, &pal, icons::ROTATE_180, "Swap W↔H", "Swap Width and Height (Flip Orientation)", false).clicked() {
                                            let dim = self.doc.format.dimensions_pt();
                                            self.snapshot_for_undo();
                                            self.doc.format = PageFormat::Custom { width_pt: dim.y, height_pt: dim.x };
                                            self.first_frame_fit = true;
                                        }
                                    });

                                    ui_kit::section_rule(ui);
                                    ui.label(ui_kit::text_muted(&pal, format!("Margins: {}", u.format(self.doc.margins.top))));
                                    ui.label(ui_kit::text_muted(&pal, format!("Bleed: {}", u.format(self.doc.margins.bleed))));
                                    ui_kit::section_rule(ui);
                                    if ui_kit::secondary_button(ui, &pal, Some(icons::PAGE_SETUP), "Open Page Setup Dialog...").clicked() {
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

                                // Top Page Header
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_section(format!("{}  Pages ({})", icons::PAGES, total_p)));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui_kit::icon_button(ui, &pal, icons::ADD_PAGE, "Insert Pages... (add, duplicate, or position multiple pages)", false) {
                                            self.insert_page_target_idx = self.doc.active_page_idx;
                                            self.insert_page_count = 1;
                                            self.insert_page_mode_duplicate = false;
                                            self.insert_page_position_mode = 0;
                                            self.show_insert_page_dialog = true;
                                        }
                                        if ui_kit::icon_button(ui, &pal, icons::PLUS, "Quick Add 1 Blank Page at End", false) {
                                            page_action = Some(PagePanelAction::AddBlankAfter(total_p.saturating_sub(1)));
                                        }
                                        if total_p > 0
                                            && ui_kit::icon_button(ui, &pal, icons::SPREAD, "Spread Preview (facing pages around the active page)", false)
                                        {
                                            self.open_spread_preview();
                                        }
                                        if total_p > 0
                                            && ui_kit::icon_button(ui, &pal, icons::RENAME, "Rename Current Page...", false)
                                        {
                                            page_rename_request = Some(self.doc.active_page_idx);
                                        }
                                        if ui_kit::icon_button(
                                            ui,
                                            &pal,
                                            icons::SETTINGS,
                                            "Format Page Numbers & Sections...",
                                            false,
                                        ) {
                                            self.show_page_number_dialog = true;
                                        }
                                    });
                                });
                                ui.separator();

                                // Publisher-Style Master Page Toggle Bar
                                let is_master = self.doc.editing_master_page;
                                ui.horizontal(|ui| {
                                    let master_label = if is_master { "Return to Pages" } else { "Edit Master Page" };
                                    if ui_kit::toolbar_button(
                                        ui,
                                        &pal,
                                        icons::LAYERS,
                                        master_label,
                                        "Edit Master Page template (shared background elements across all pages)",
                                        is_master,
                                    )
                                    .clicked()
                                    {
                                        self.doc.editing_master_page = !is_master;
                                        self.select_single(None);
                                        self.editing_text_id = None;
                                        self.editing_table_cell = None;
                                        self.eyedropper_page_buffer = None;
                                        self.clear_transient_modes();
                                        // Facing Pages hides in master-page editing; refit the
                                        // canvas for the master page and the spread on return.
                                        if self.show_facing_pages {
                                            self.first_frame_fit = true;
                                        }
                                        self.notify(if !is_master { "Entered Master Page View" } else { "Returned to Normal View" });
                                    }
                                    ui.checkbox(&mut self.doc.show_master_items, "Show");
                                });
                                if multi_sel_count > 1 {
                                    ui.add_space(SPACE_1);
                                    ui.horizontal(|ui| {
                                        ui_kit::badge(ui, &pal, &format!("{} pages selected", multi_sel_count), BadgeTone::Accent);
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Clear").on_hover_text("Clear multi-page selection").clicked() {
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
                                            let title_max_w = (ui.available_width() - 140.0_f32).max(40.0_f32);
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
                                                let del_label = format!("Delete Selected Pages ({})", multi_sel_count);
                                                badge_resp.context_menu(|ui| {
                                                    if ui_kit::menu_item(ui, icons::TRASH, &del_label, None).clicked() {
                                                        page_action = Some(PagePanelAction::DeleteSelected);
                                                        ui.close_menu();
                                                    }
                                                });
                                                title_resp.context_menu(|ui| {
                                                    if ui_kit::menu_item(ui, icons::TRASH, &del_label, None).clicked() {
                                                        page_action = Some(PagePanelAction::DeleteSelected);
                                                        ui.close_menu();
                                                    }
                                                });
                                            }

                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.spacing_mut().item_spacing.x = SPACE_1;
                                                if ui_kit::icon_button_enabled(ui, &pal, icons::TRASH, "Delete Page", false, total_p > 1) {
                                                    page_action = Some(PagePanelAction::Delete(p_idx));
                                                }
                                                if ui_kit::icon_button_enabled(ui, &pal, icons::BACK, "Move Down", false, p_idx + 1 < total_p) {
                                                    page_action = Some(PagePanelAction::MoveDown(p_idx));
                                                }
                                                if ui_kit::icon_button_enabled(ui, &pal, icons::FRONT, "Move Up", false, p_idx > 0) {
                                                    page_action = Some(PagePanelAction::MoveUp(p_idx));
                                                }
                                                if ui_kit::icon_button(ui, &pal, icons::COPY, "Duplicate Page", false) {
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
                                                    ui_kit::text_accent(&pal, format!("Selected: {} pages (Page {})", multi_sel_count, p_idx + 1)),
                                                );
                                                ui.separator();
                                                let del_label = format!("Delete Selected Pages ({})", multi_sel_count);
                                                if total_p > 1 && ui_kit::menu_item(ui, icons::TRASH, &del_label, None).clicked() {
                                                    page_action = Some(PagePanelAction::DeleteSelected);
                                                    ui.close_menu();
                                                }
                                                ui.separator();
                                            } else {
                                                ui.label(ui_kit::text_accent(&pal, format!("Page {}: {}", p_idx + 1, page_label)));
                                                ui.separator();
                                            }
                                            if total_p > 0 && ui_kit::menu_item(ui, icons::RENAME, "Rename Page...", None).clicked() {
                                                page_rename_request = Some(p_idx);
                                                ui.close_menu();
                                            }
                                            if total_p > 0 && ui_kit::menu_item(ui, icons::SPREAD, "Spread Preview...", None).on_hover_text("Preview the facing-page pair around this page").clicked() {
                                                self.open_spread_preview_page(p_idx);
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui_kit::menu_item(ui, icons::ADD_PAGE, "Insert Pages (Multi-Page Dialog)...", None).clicked() {
                                                self.insert_page_target_idx = p_idx;
                                                self.insert_page_count = 1;
                                                self.insert_page_mode_duplicate = false;
                                                self.insert_page_position_mode = 0;
                                                self.show_insert_page_dialog = true;
                                                ui.close_menu();
                                            }
                                            if ui_kit::menu_item(ui, icons::COPY, "Duplicate Page", None).clicked() {
                                                page_action = Some(PagePanelAction::Duplicate(p_idx));
                                                ui.close_menu();
                                            }
                                            if ui_kit::menu_item(ui, icons::COPY, "Duplicate Multiple Times...", None).clicked() {
                                                self.insert_page_target_idx = p_idx;
                                                self.insert_page_count = 2;
                                                self.insert_page_mode_duplicate = true;
                                                self.insert_page_position_mode = 0;
                                                self.show_insert_page_dialog = true;
                                                ui.close_menu();
                                            }
                                            if ui_kit::menu_item(ui, icons::ADD_PAGE, "Insert Blank Page Below", None).clicked() {
                                                page_action = Some(PagePanelAction::AddBlankAfter(p_idx));
                                                ui.close_menu();
                                            }
                                            if p_idx > 0 && ui_kit::menu_item(ui, icons::ADD_PAGE, "Insert Blank Page Above", None).clicked() {
                                                page_action = Some(PagePanelAction::AddBlankAfter(p_idx - 1));
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if p_idx > 0 && ui_kit::menu_item(ui, icons::FRONT, "Move Page Up", None).clicked() {
                                                page_action = Some(PagePanelAction::MoveUp(p_idx));
                                                ui.close_menu();
                                            }
                                            if p_idx + 1 < total_p && ui_kit::menu_item(ui, icons::BACK, "Move Page Down", None).clicked() {
                                                page_action = Some(PagePanelAction::MoveDown(p_idx));
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if total_p > 1 && ui_kit::menu_item(ui, icons::TRASH, "Delete Page", None).clicked() {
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
                                                icons::CHECK,
                                                egui::FontId::proportional(10.0_f32),
                                                egui::Color32::WHITE,
                                            );
                                        }

                                        // Active Page Left-Click Quick Actions Toolbar. Icon-only rows keep the
                                        // 316px sidebar from squeezing labels into a one-character column; every
                                        // action is still directly reachable with a descriptive tooltip.
                                        if is_active {
                                            ui.add_space(SPACE_1);
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = SPACE_1;
                                                if ui_kit::icon_button(ui, &pal, icons::RENAME, "Rename Page", false) {
                                                    page_rename_request = Some(p_idx);
                                                }
                                                if ui_kit::icon_button(ui, &pal, icons::SPREAD, "Spread Preview", false) {
                                                    self.open_spread_preview_page(p_idx);
                                                }
                                                if ui_kit::icon_button(ui, &pal, icons::COPY, "Duplicate Page", false) {
                                                    page_action = Some(PagePanelAction::Duplicate(p_idx));
                                                }
                                                if ui_kit::icon_button(ui, &pal, icons::PLUS, "Duplicate Multiple Times...", false) {
                                                    self.insert_page_target_idx = p_idx;
                                                    self.insert_page_count = 2;
                                                    self.insert_page_mode_duplicate = true;
                                                    self.insert_page_position_mode = 0;
                                                    self.show_insert_page_dialog = true;
                                                }
                                                if ui_kit::icon_button(ui, &pal, icons::ADD_PAGE, "Insert Blank Page Below", false) {
                                                    page_action = Some(PagePanelAction::AddBlankAfter(p_idx));
                                                }
                                                if ui_kit::icon_button_enabled(ui, &pal, icons::TRASH, "Delete Page", false, total_p > 1) {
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
                                    if ui_kit::secondary_button(ui, &pal, Some(icons::ADD_PAGE), "Add Blank Page").clicked() {
                                        page_action = Some(PagePanelAction::AddBlankAfter(total_p.saturating_sub(1)));
                                    }
                                    if ui_kit::ghost_button(ui, &pal, Some(icons::ADD_PAGE), "Batch Pages...").on_hover_text("Open Insert Page Dialog to add or duplicate N pages").clicked() {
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
        ui.label(ui_kit::text_section(format!("{}  Layout Layers & Objects", icons::LAYERS)));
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
                                        if ui_kit::icon_button(ui, &pal, if l.locked { icons::LOCK } else { icons::UNLOCK }, "Lock/Unlock Layer", l.locked) {
                                            l.locked = !l.locked;
                                        }
                                        if ui_kit::icon_button(
                                            ui,
                                            &pal,
                                            icons::PRINT,
                                            if l.printable { "Printable Layer (Included in Print & PDF)" } else { "Non-Printable Layer (Screen Only)" },
                                            l.printable,
                                        ) {
                                            l.printable = !l.printable;
                                        }
                                    });
                                }
                                if let Some(before) = layers_before {
                                    if document_layers_changed(&before, &self.doc.layers) {
                                        self.push_layers_pre_edit_undo(before);
                                    }
                                }
                                ui.add_space(SPACE_2);
                                ui.separator();
                                ui.label(ui_kit::text_label("Objects on Active Page:"));
                                let mut toggle_lock_id = None;
                                let mut sel_elem_id = None;
                                {
                                    let page = if self.doc.editing_master_page { &self.doc.master_page } else { &self.doc.pages[self.doc.active_page_idx] };
                                    for (&id, elem) in page.elements.iter().rev() {
                                        let is_sel = self.selected_id == Some(id);
                                        ui.horizontal(|ui| {
                                            if ui_kit::icon_button(ui, &pal, if elem.locked { icons::LOCK } else { icons::UNLOCK }, "Lock/Unlock Object (lock background images to prevent accidental drag)", elem.locked) {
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
                                    ui.label(ui_kit::text_section(format!("{}  Preflight & Print", icons::PRINT)))
                                        .on_hover_text("Preflight & Print");
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui_kit::ghost_button(ui, &pal, Some(icons::ROTATE_CCW), "Audit").on_hover_text("Re-run preflight checks").clicked() {
                                            self.preflight_issues = PreflightEngine::audit(&self.doc);
                                        }
                                    });
                                });
                                ui.separator();
                                let mut jump_to_issue: Option<(usize, Option<ElementId>, String, bool)> = None;
                                if self.preflight_issues.is_empty() {
                                    ui_kit::badge(ui, &pal, "No issues found", BadgeTone::Success);
                                    ui.label(ui_kit::text_muted(&pal, "No overset, low-DPI/unavailable images, bleed, hairline or missing alt-text issues in the current checks."));
                                } else {
                                    for issue in &self.preflight_issues {
                                        let (col, badge_icon) = match issue.severity {
                                            PreflightSeverity::Error => (pal.danger, icons::ERROR),
                                            PreflightSeverity::Warning => (pal.warning, icons::WARNING),
                                            PreflightSeverity::Info => (pal.accent, icons::INFO),
                                        };
                                        let page_tag = if issue.is_master {
                                            // Master text overset is reported per real page (tokens like
                                            // {#serial} can fit early pages but overflow later ones);
                                            // non-text master issues are reported once at page 1.
                                            format!("Master · P{}", issue.page_index + 1)
                                        } else {
                                            format!("P{}", issue.page_index + 1)
                                        };
                                        let label = format!("{} [{}] {}", badge_icon, page_tag, issue.title);
                                        if ui.selectable_label(false, egui::RichText::new(label).color(col).font(semibold_font(TYPE_SMALL)))
                                            .on_hover_text(&issue.detail)
                                            .clicked()
                                        {
                                            jump_to_issue = Some((issue.page_index, issue.element_id, issue.detail.clone(), issue.is_master));
                                        }
                                        ui.label(ui_kit::text_muted(&pal, &issue.detail));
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
                                ui.checkbox(&mut self.export_crop_marks, "Include Crop & Bleed Marks");
                                ui.add_space(SPACE_1);
                                if ui
                                    .add_enabled_ui(!job_active, |ui| {
                                        ui_kit::primary_button(ui, &pal, Some(icons::PDF), "Export PDF (Single Pages)")
                                    })
                                    .inner
                                    .on_hover_text("Exports every page 1:1 as a PDF via a background job. In One Page per Sheet layout the print range applies; in N-up/Booklet layouts all document pages are exported. Quality/vector options come from Print Setup.")
                                    .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                    .clicked()
                                {
                                    self.export_single_pages_pdf_to_file(true);
                                }

                                ui.add_space(SPACE_3);
                                ui_kit::section_rule(ui);
                                let is_booklet_deck = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
                                let is_mixed_deck = self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles;
                                ui.label(ui_kit::text_section(format!(
                                    "{}  {}",
                                    icons::PRINT,
                                    if is_booklet_deck {
                                        "Booklet Imposition (2-Up Sides)"
                                    } else if is_mixed_deck {
                                        "Mixed-Size Tile Imposition"
                                    } else {
                                        "Multi-Up Tiled Imposition"
                                    }
                                )));
                                let grid_summary = self.print_setup_settings.calculate_grid(&self.doc);
                                let mixed_deck = if is_mixed_deck {
                                    Some(self.print_setup_settings.calculate_mixed_layout(&self.doc))
                                } else {
                                    None
                                };
                                ui.label(ui_kit::text_label(format!("Sheet: {}", self.print_setup_settings.target_paper.label_in_unit(self.doc.unit_system))));
                                if let Some(mixed) = &mixed_deck {
                                    if let Some(err) = &mixed.error {
                                        ui.label(ui_kit::text_caption(format!("{} {}", icons::WARNING, err)).color(pal.danger));
                                    } else {
                                        ui.label(ui_kit::text_muted(&pal, format!("Mixed tiles: {} tile(s) across {} sheet(s)", mixed.total_tiles, mixed.sheets.len())));
                                    }
                                } else if is_booklet_deck {
                                    ui.label(ui_kit::text_muted(&pal, format!("Booklet: 2 pages per side — {} side(s) total", grid_summary.total_sheets)));
                                } else {
                                    ui.label(ui_kit::text_muted(&pal, format!("Fitted Grid: {} × {} = {} tiles/sheet", grid_summary.cols, grid_summary.rows, grid_summary.tiles_per_sheet)));
                                }
                                let mode_str = match self.print_setup_settings.layout_mode {
                                    PrintLayoutMode::OnePagePerSheet => "One page per sheet",
                                    PrintLayoutMode::MultipleCopiesPerSheet => "Multiple copies of single page",
                                    PrintLayoutMode::MultiplePagesPerSheet => "Multiple pages per sheet (N-Up)",
                                    PrintLayoutMode::Booklet => "Saddle-stitch booklet (2-up sides; print duplex)",
                                    PrintLayoutMode::MixedTiles => "Mixed-size tiles (Rush ID / photo sheet)",
                                };
                                ui.label(ui_kit::text_muted(&pal, format!("Mode: {}", mode_str)));
                                ui.add_space(SPACE_1);
                                if ui_kit::secondary_button(ui, &pal, Some(icons::SETTINGS), "Open Print Setup...").on_hover_text("Open Print Setup & Layout Window...").clicked() {
                                    self.open_print_setup_dialog();
                                }
                                let range_check = self.print_setup_settings.validate_page_range(grid_summary.total_sheets);
                                let tiled_export_label = if is_booklet_deck { "Export Booklet PDF" } else if is_mixed_deck { "Export Mixed-Size PDF" } else { "Export Tiled PDF" };
                                let print_sheets_label = if is_booklet_deck { "Print Sides" } else { "Print Sheets" };
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled_ui(!job_active, |ui| {
                                            ui_kit::primary_button(ui, &pal, Some(icons::PDF), tiled_export_label)
                                        })
                                        .inner
                                        .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                        .clicked()
                                    {
                                        match &range_check {
                                            Ok(_) => self.export_nup_pdf_to_file(),
                                            Err(err) => self.notify(format!("Cannot export: {}", err)),
                                        }
                                    }
                                    if ui
                                        .add_enabled_ui(!job_active, |ui| {
                                            ui_kit::secondary_button(ui, &pal, Some(icons::PRINT), print_sheets_label)
                                        })
                                        .inner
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
            self.clear_editing_text_for_property_change();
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
        if let Some(style_id) = sb_apply_text_style {
            let _ = self.apply_text_style_to_selection(style_id);
        }
        if let Some(style_id) = sb_delete_text_style {
            let _ = self.delete_text_style(style_id);
        }
        if sb_save_text_style {
            let _ = self.save_selected_as_text_style();
        }
        if sb_manage_styles {
            self.show_style_manager = true;
            self.style_manager_status.clear();
        }
        if sb_manage_character_styles {
            self.show_character_style_manager = true;
            self.character_style_manager_status.clear();
        }
        if sb_detach_paragraph_style {
            let _ = self.detach_selected_paragraph_style();
        }
        if sb_save_character_style {
            let _ = self.save_selection_as_character_style();
        }
        if sb_add_starter_character_styles {
            let _ = self.add_starter_character_styles();
        }
        if let Some(style_id) = sb_apply_character_style {
            let _ = self.apply_character_style_to_text_selection(style_id);
        }
        if sb_clear_character_style {
            let _ = self.clear_character_style_from_text_selection();
        }
        if let Some(style_id) = sb_delete_character_style {
            let _ = self.delete_character_style(style_id);
        }
        if sb_thread_text_frames {
            let _ = self.thread_selected_text_frames();
        }
        if sb_unlink_text_frames {
            let _ = self.unlink_selected_text_frames();
        }
        if sb_continue_story_next_page {
            let _ = self.continue_story_on_next_page();
        }
        if sb_insert_next_style_paragraph {
            let _ = self.insert_next_style_paragraph();
        }
        if let Some(enabled) = sb_set_text_hyphenation {
            let _ = self.set_selected_text_hyphenation(enabled);
        }
        if sb_import_table_csv {
            let _ = self.import_csv_into_selected_table();
        }
        if sb_paste_table_clipboard {
            let _ = self.paste_clipboard_into_selected_table();
        }
        if sb_autofit_table_columns {
            let _ = self.auto_fit_selected_table_columns();
        }
        if sb_autofit_table_rows {
            let _ = self.auto_fit_selected_table_rows();
        }
        if sb_merge_table_cells {
            let _ = self.merge_selected_table_cells();
        }
        if sb_split_table_cell {
            let _ = self.split_selected_table_cell();
        }
        if sb_split_table_across_pages {
            let _ = self.split_selected_table_across_pages();
        }
        if sb_auto_paginate_tables {
            let _ = self.auto_paginate_tables();
        }
        if let Some(command) = sb_table_cell_command {
            match command {
                TableCellCommand::ToggleBold => {
                    let _ = self.toggle_table_selection_bold();
                }
                TableCellCommand::ToggleItalic => {
                    let _ = self.toggle_table_selection_italic();
                }
                TableCellCommand::ToggleUnderline => {
                    let _ = self.toggle_table_selection_underline();
                }
                TableCellCommand::Fill(color) => {
                    let _ = self.set_table_selection_fill(color);
                }
                TableCellCommand::ClearFill => {
                    let _ = self.clear_table_selection_fill();
                }
                TableCellCommand::TextColor(color) => {
                    let _ = self.set_table_selection_text_color(color);
                }
                TableCellCommand::Align(align) => {
                    let _ = self.set_table_selection_align(align);
                }
                TableCellCommand::ClearFormatting => {
                    let _ = self.clear_table_selection_formatting();
                }
            }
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
                ui.painter().text(r_x.center(), egui::Align2::CENTER_CENTER, icons::CLOSE, egui::FontId::proportional(11.0_f32), egui::Color32::RED);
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
                ui.label(ui_kit::icon_text(icons::FILL, "Fill:"));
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
                ui.label(ui_kit::icon_text(icons::BORDER, "Outline:"));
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
                    ui.label(ui_kit::text_caption("Recent:"));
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
                            // Reserve room for the cursor readout and the right-aligned zoom/unit
                            // controls; long job messages (e.g. a full CSV output path) otherwise
                            // collide with them in the status bar. Full text stays in the tooltip.
                            let reserve = 480.0_f32 + 300.0_f32;
                            let budget = (ui.available_width() - reserve).max(80.0_f32);
                            let max_chars = ((budget / 6.4_f32).floor() as usize).clamp(16, 96);
                            let shown = truncate_for_toolbar(&msg.0, max_chars);
                            ui.label(
                                egui::RichText::new(shown)
                                    .size(11.0_f32)
                                    .color(pal.accent)
                                    .font(semibold_font(11.0_f32)),
                            )
                            .on_hover_text(&msg.0);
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
                        ui.selectable_value(
                            &mut self.doc.unit_system,
                            UnitSystem::Centimeters,
                            "cm",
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
                        let fit_spread = self.facing_pages_visible();
                        let fit_label = if fit_spread { "Fit Spread" } else { "Fit Page" };
                        let fit_tip = if fit_spread {
                            "Fit the facing-page spread into the window (Ctrl+0)"
                        } else {
                            "Fit page into window (Ctrl+0)"
                        };
                        if ui
                            .button(format!("{}  {}", icons::FIT_PAGE, fit_label))
                            .on_hover_text(fit_tip)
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
            // The section list is captured too: section edits and section start/remove commands
            // share the page-numbering undo session key.
            let pn_before = if edit_input_this_frame {
                Some((self.doc.page_numbering, self.doc.sections.clone()))
            } else {
                None
            };
            let active_page_idx = self
                .doc
                .active_page_idx
                .min(self.doc.pages.len().saturating_sub(1));
            // The dialog edits whichever section governs the active page. Legacy documents with
            // no sections edit the document-wide settings, exactly as before.
            let edit_section_idx = self.doc.section_index_containing_page(active_page_idx);
            let original_numbering = self.doc.page_numbering_for_page(active_page_idx);
            let mut numbering = original_numbering;
            let section_count = self.doc.sections.len();
            let section_context_label = match edit_section_idx {
                Some(section_idx) => {
                    let start_page = self
                        .doc
                        .section_start_page_idx(section_idx)
                        .map(|idx| idx + 1)
                        .unwrap_or(active_page_idx + 1);
                    format!(
                        "Editing Section {} of {} (starts on Page {})",
                        section_idx + 1,
                        section_count,
                        start_page
                    )
                }
                None => "Editing document-wide page numbering (no sections)".to_string(),
            };
            let section_starts_summary = {
                let starts: Vec<String> = self
                    .doc
                    .sections
                    .iter()
                    .filter_map(|section| {
                        self.doc
                            .pages
                            .iter()
                            .position(|page| page.id == section.start_page_id)
                    })
                    .map(|idx| format!("Page {}", idx + 1))
                    .collect();
                if starts.is_empty() {
                    "No sections: numbering is document-wide.".to_string()
                } else {
                    format!("Section starts: {}", starts.join(", "))
                }
            };
            let mut insert_page_token = false;
            let mut start_section = false;
            let mut remove_section_start = false;
            egui::Window::new(format!("{}  Page & Serial Number Format", icons::SETTINGS))
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(360.0_f32)
                .show(ctx, |ui| {
                    ui.label(ui_kit::text_label(&section_context_label));
                    ui.label(ui_kit::text_muted(
                        &pal,
                        format!("Current page: Page {}", active_page_idx + 1),
                    ));
                    ui.add_space(SPACE_1);
                    ui.label(ui_kit::text_label("Number Format:"));
                    let mut cur_fmt = numbering.format;
                    ui_kit::combo_box("dlg_page_num_fmt")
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
                                ui.selectable_value(&mut cur_fmt, f, f.label());
                            }
                        });
                    numbering.format = cur_fmt;

                    ui.add_space(SPACE_1);
                    ui.horizontal(|ui| {
                        ui.label(ui_kit::text_label("Start numbering at:"));
                        ui.add(
                            egui::DragValue::new(&mut numbering.start_number)
                                .clamp_range(1..=100_000),
                        );
                    });
                    ui.checkbox(
                        &mut numbering.show_on_first_page,
                        "Show number on the first page of this section",
                    );

                    ui.add_space(SPACE_1);
                    ui.separator();
                    ui.label(ui_kit::text_label("Sections:"));
                    ui.label(ui_kit::text_muted(&pal, &section_starts_summary));
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "A section restarts numbering with its own format/start number. It governs the pages from its start page up to the next section start.",
                    ));
                    ui.horizontal(|ui| {
                        if ui_kit::secondary_button(
                            ui,
                            &pal,
                            Some(icons::PLUS),
                            "Start New Section Here",
                        )
                        .on_hover_text(
                            "Start a new section on the current page. Its numbering continues from the current value, so page numbers do not change until you edit this section's settings.",
                        )
                        .clicked()
                        {
                            start_section = true;
                        }
                        if ui_kit::secondary_button(
                            ui,
                            &pal,
                            Some(icons::TRASH),
                            "Remove Section Start Here",
                        )
                        .on_hover_text(
                            "Remove the section start on the current page; its pages join the previous section (or the document returns to document-wide numbering when the last section is removed).",
                        )
                        .clicked()
                        {
                            remove_section_start = true;
                        }
                    });

                    ui_kit::dialog_footer(ui, |ui| {
                        if ui_kit::primary_button(
                            ui,
                            &pal,
                            Some(icons::PLUS),
                            "Insert in Selected Frame",
                        )
                        .clicked()
                        {
                            insert_page_token = true;
                        }
                        if ui_kit::secondary_button(ui, &pal, None, "Close").clicked() {
                            self.show_page_number_dialog = false;
                        }
                    });
                });
            if !open {
                self.show_page_number_dialog = false;
            }
            // Apply inline settings edits to the section that was being edited (or to the
            // document-wide settings for a legacy document). This happens before section
            // commands so a section started in the same frame inherits the edited settings.
            let settings_changed = numbering != original_numbering;
            if settings_changed {
                match edit_section_idx {
                    Some(section_idx) => {
                        if let Some(section) = self.doc.sections.get_mut(section_idx) {
                            section.page_numbering = numbering;
                        } else {
                            self.doc.page_numbering = numbering;
                        }
                    }
                    None => self.doc.page_numbering = numbering,
                }
            }
            if start_section {
                match self.doc.start_section_at_page(active_page_idx) {
                    Ok(()) => self.notify(format!(
                        "Started a section at Page {} ({} section(s) total)",
                        active_page_idx + 1,
                        self.doc.sections.len()
                    )),
                    Err(message) => self.notify(message),
                }
            }
            if remove_section_start {
                match self.doc.remove_section_start_at_page(active_page_idx) {
                    Ok(()) => {
                        if self.doc.sections.is_empty() {
                            self.notify(
                                "Page numbering returned to document-wide mode (no sections)",
                            );
                        } else {
                            self.notify(format!(
                                "Removed the section start at Page {}",
                                active_page_idx + 1
                            ));
                        }
                    }
                    Err(message) => self.notify(message),
                }
            }
            if settings_changed || start_section || remove_section_start {
                // Section boundaries/settings change the rendered tokens on every page.
                self.preflight_dirty = true;
                self.invalidate_dirty_cache();
            }
            if let Some(before) = pn_before {
                if self.doc.page_numbering != before.0 || self.doc.sections != before.1 {
                    let key = EditSessionKey {
                        tab: self.active_tab_idx,
                        master: false,
                        page_id: 0,
                        elem_id: EDIT_KEY_PAGE_NUMBERING,
                    };
                    if edit_session_should_snapshot(ctx, key) {
                        self.push_page_numbering_pre_edit_undo(before.0, before.1);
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
            egui::Window::new(format!(
                "{}  Insert Pages & Duplicate Pages",
                icons::ADD_PAGE
            ))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(360.0_f32)
            .show(ctx, |ui| {
                ui.add_space(SPACE_1);
                ui.label(ui_kit::text_label("Number of new pages:"));
                ui.horizontal(|ui| {
                    ui.label(ui_kit::text_label("Count:"));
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

                ui_kit::section_rule(ui);
                ui.label(ui_kit::text_label("Options:"));
                ui.radio_value(
                    &mut self.insert_page_mode_duplicate,
                    false,
                    "Insert blank pages",
                );
                ui.radio_value(
                    &mut self.insert_page_mode_duplicate,
                    true,
                    format!(
                        "Duplicate all objects from Page {}",
                        self.insert_page_target_idx + 1
                    ),
                );

                ui_kit::section_rule(ui);
                ui.label(ui_kit::text_label("Position:"));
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
                        ui_kit::combo_box("insert_page_ref_combo")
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

                ui_kit::dialog_footer(ui, |ui| {
                    if ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "OK").clicked() {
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
                    if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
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
            let unit_step = unit_drag_speed(u);
            let grid = self.print_setup_settings.calculate_grid(&self.doc);
            self.print_preview_sheet_idx = self
                .print_preview_sheet_idx
                .min(grid.total_sheets.saturating_sub(1));

            // Keep this dialog shorter than the screen so it can be dragged in both axes.
            // Using the full `ui.available_height()` for the left pane and preview made the
            // window as tall as the workspace, leaving only horizontal movement.
            let max_dialog_h = print_setup_dialog_height(ctx.screen_rect().height());
            egui::Window::new(format!("{}  Print & Multi-Up Layout Setup", icons::PRINT))
                .id(egui::Id::new("Print & Multi-Up Layout Setup"))
                .open(&mut open)
                .resizable(true)
                .collapsible(false)
                .default_size([960.0_f32, max_dialog_h])
                .min_size([800.0_f32, 460.0_f32])
                .max_height(max_dialog_h)
                // Allow the dialog to reach the top/bottom of the app window instead of
                // stopping at the workspace's central area between the menus and status bar.
                .constrain_to(ctx.screen_rect())
                .show(ctx, |ui| {
                    // Fixed height keeps the window movable; inside a horizontal row
                    // `available_height()` is only one row tall, so the sidebar uses this value.
                    let dialog_h = max_dialog_h;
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
                            // Leave room for the always-visible export/close footer below the
                            // scroll area so dialog controls are never clipped at the bottom.
                            let left_scroll_h = (left_h - 80.0_f32).max(120.0_f32);
                            egui::ScrollArea::vertical()
                                .id_source("pub_print_setup_left_scroll")
                                .max_height(left_scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                            ui.set_width(left_w - 14.0_f32);

                            // 1. Print Action & Copies
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled_ui(!job_active, |ui| {
                                        ui_kit::primary_button(ui, &pal, Some(icons::PRINT), "Print")
                                    })
                                    .inner
                                    .on_hover_text("Send publication to printer using current layout options (async spool job; range applies to pages/sides)")
                                    .on_disabled_hover_text("A background job is already running — wait for it or cancel it in the job window")
                                    .clicked()
                                {
                                    match self.print_setup_settings.validate_page_range(grid.total_sheets) {
                                        Ok(_) => self.print_nup_document(),
                                        Err(err) => self.notify(format!("Cannot print: {}", err)),
                                    }
                                }

                                ui.add_space(SPACE_2);
                                ui.vertical(|ui| {
                                    ui.label(ui_kit::text_label("Copies of print job:"));
                                    ui.horizontal(|ui| {
                                        ui.add(egui::DragValue::new(&mut self.print_setup_settings.print_job_copies).clamp_range(1..=999).speed(1));
                                        if self.print_setup_settings.layout_mode != PrintLayoutMode::MixedTiles {
                                            let fill = grid.tiles_per_sheet;
                                            let fit_label = format!("Fit ({})", fill);
                                            if ui_kit::ghost_button(ui, &pal, None, &fit_label).on_hover_text(format!("Set {} tiles to fill sheet", fill)).clicked() {
                                                self.print_setup_settings.copies_count = fill;
                                            }
                                        }
                                    });
                                });
                            });

                            ui.add_space(SPACE_2);
                            ui.separator();
                            ui.add_space(SPACE_1);

                            // 3. Settings Section
                            ui.label(ui_kit::text_label("Settings"));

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

                            ui_kit::combo_box("pub_print_range_cb")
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
                                        pal.danger
                                    } else {
                                        pal.accent
                                    };
                                    ui.label(ui_kit::text_caption(count_label).color(color).font(semibold_font(TYPE_CAPTION)));
                                });
                                let range_result = self.print_setup_settings.validate_page_range(total_units);
                                if let Err(err) = range_result {
                                    ui.label(ui_kit::text_caption(format!("{} {}", icons::WARNING, err)).color(pal.danger));
                                }
                            }
                            if is_booklet {
                                ui.label(ui_kit::text_muted(&pal, "Scope: All sides / Custom side range / Current previewed side — used by Print, Export Booklet PDF and N-up export. Each output side is one page; print duplex and fold along the spine."));
                            } else {
                                ui.label(ui_kit::text_muted(
                                    &pal,
                                    if is_one_page_mode {
                                        "Scope: All pages / Custom page range / Current previewed page — used by Print and PDF export."
                                    } else {
                                        "Scope: All sheets / Custom sheet range / Current previewed sheet — used by Print and PDF export."
                                    },
                                ));
                            }

                            ui.add_space(SPACE_1);
                            ui.horizontal(|ui| {
                                ui.label(ui_kit::text_label("Resolution:"));
                                let is_300 = self.print_setup_settings.print_dpi <= 300.0_f32;
                                if ui.selectable_label(is_300, "300 DPI (Fast Press)").on_hover_text("Standard 300 DPI print quality: 4x faster rendering, 75% less memory").clicked() {
                                    self.print_setup_settings.print_dpi = 300.0_f32;
                                }
                                if ui.selectable_label(!is_300, "600 DPI (Ultra)").on_hover_text("600 DPI ultra-high resolution output for fine lines and small micro-text").clicked() {
                                    self.print_setup_settings.print_dpi = 600.0_f32;
                                }
                            });

                            ui.add_space(SPACE_1);
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut self.print_setup_settings.mirror_image, "Mirror Output (Decals / Heat Transfer)")
                                    .on_hover_text("Horizontally flip sheets during rasterization so stickers adhere to inside vehicle glass or for heat transfer / sublimation paper");
                            });

                            ui.add_space(SPACE_1);
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut self.soft_proof_grayscale, "Soft Proof Preview (grayscale)")
                                    .on_hover_text(
                                        "Preview sheets as grayscale using the same luma conversion as Grayscale Proof export. This is preview-only; print/PDF output and ICC/CMYK handling are unchanged.",
                                    );
                            });

                            ui.add_space(SPACE_1);
                            ui.horizontal_wrapped(|ui| {
                                let has_proof = self.soft_proof_icc.is_some();
                                let proof_name = self.soft_proof_icc_name.clone();
                                let proof_kind = self.soft_proof_icc_kind;
                                ui.add_enabled(
                                    has_proof,
                                    egui::Checkbox::new(
                                        &mut self.soft_proof_icc_enabled,
                                        "Soft Proof Preview (ICC)",
                                    ),
                                )
                                .on_hover_text(
                                    "Preview sheets through an RGB or CMYK ICC profile and back to sRGB. Preview-only; print/PDF bytes are unchanged. An approximate gamut warning can overlay magenta.",
                                );
                                ui.add_enabled(
                                    has_proof && self.soft_proof_icc_enabled,
                                    egui::Checkbox::new(
                                        &mut self.soft_proof_gamut_warning,
                                        "Gamut warning",
                                    ),
                                )
                                .on_hover_text(
                                    "Overlays magenta on preview pixels whose ICC round trip shifts by more than 16 levels. Approximate warning, not a profile gamut map.",
                                );
                                if ui.button("Load Proof ICC...").clicked() {
                                    self.load_soft_proof_icc();
                                }
                                if has_proof && ui.button("Clear Proof ICC").clicked() {
                                    self.clear_soft_proof_icc();
                                }
                                if let Some(name) = proof_name {
                                    let kind = proof_kind.unwrap_or("ICC");
                                    ui.label(ui_kit::text_caption(format!("{} ({})", name, kind)));
                                } else {
                                    ui.label(ui_kit::text_caption("No proof ICC loaded"));
                                }
                            });

                            ui.add_space(SPACE_1);
                            let _ = ui_kit::card(ui, &pal, |ui| {
                                ui.set_width(left_w - 38.0_f32);
                                ui.label(
                                    ui_kit::text_section(format!(
                                        "{}  Duplex Registration",
                                        icons::PRINT
                                    ))
                                    .color(pal.accent),
                                );
                                ui.checkbox(
                                    &mut self.print_setup_settings.back_side_offset_enabled,
                                    "Compensate back-side alignment (print only)",
                                )
                                .on_hover_text(
                                    "Shifts every odd output sheet index (the back side of a duplex sheet). Turn off for single-sided jobs.",
                                );
                                let mut offset_x =
                                    u.from_points(self.print_setup_settings.back_side_offset_x_pt);
                                let mut offset_y =
                                    u.from_points(self.print_setup_settings.back_side_offset_y_pt);
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_label("Back X:"));
                                    let x_changed = ui
                                        .add_enabled(
                                            self.print_setup_settings.back_side_offset_enabled,
                                            egui::DragValue::new(&mut offset_x)
                                                .speed(unit_step)
                                                .clamp_range(
                                                    -u.from_points(POINTS_PER_INCH)
                                                        ..=u.from_points(POINTS_PER_INCH),
                                                )
                                                .suffix(format!(" {}", u.label())),
                                        )
                                        .on_hover_text(
                                            "Positive moves back-side content right; negative moves it left.",
                                        )
                                        .changed();
                                    ui.label(ui_kit::text_label("Y:"));
                                    let y_changed = ui
                                        .add_enabled(
                                            self.print_setup_settings.back_side_offset_enabled,
                                            egui::DragValue::new(&mut offset_y)
                                                .speed(unit_step)
                                                .clamp_range(
                                                    -u.from_points(POINTS_PER_INCH)
                                                        ..=u.from_points(POINTS_PER_INCH),
                                                )
                                                .suffix(format!(" {}", u.label())),
                                        )
                                        .on_hover_text(
                                            "Positive moves back-side content down; negative moves it up.",
                                        )
                                        .changed();
                                    if x_changed {
                                        self.print_setup_settings.back_side_offset_x_pt =
                                            u.to_points(offset_x);
                                    }
                                    if y_changed {
                                        self.print_setup_settings.back_side_offset_y_pt =
                                            u.to_points(offset_y);
                                    }
                                });
                                ui.label(ui_kit::text_caption(
                                    "Positive X shifts back-side content right; negative left. Positive Y shifts down. Applies to odd output sheet indices in Print and Print Preview; PDF export is not shifted.",
                                ));
                                ui.label(ui_kit::text_caption(
                                    "Use only for duplex or manual-duplex jobs. Save profiles by keeping different document templates.",
                                ));
                            });

                            ui.add_space(SPACE_1);
                            // PDF export options (single-page + N-up/booklet exporters read these from PrintSetupSettings).
                            ui.horizontal(|ui| {
                                ui.label(ui_kit::text_label("PDF image quality:"));
                                ui_kit::combo_box("pub_print_pdf_quality_cb")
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
                                &mut self.print_setup_settings.auto_create_page_footnotes,
                                "Auto-create Page Footnotes on export/print",
                            )
                            .on_hover_text(
                                "Before export/print, create missing Page Footnotes frames on pages that contain endnote markers, then refresh existing note frames",
                            );
                            let is_mixed_pdf = self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles;
                            if is_mixed_pdf {
                                // Mixed-size tiles use the Windows raster builder in this release.
                                self.print_setup_settings.pdf_vector = false;
                                self.print_setup_settings.pdf_tagged = false;
                                self.print_setup_settings.pdf_anchor_bookmarks = false;
                            }
                            let _ = ui.add_enabled_ui(!is_mixed_pdf, |ui| {
                                ui.checkbox(
                                    &mut self.print_setup_settings.pdf_anchor_bookmarks,
                                    "Include Named Anchors as PDF Bookmarks",
                                )
                                .on_hover_text(
                                    "Add each named anchor as a top-level PDF bookmark alongside heading bookmarks",
                                );
                                let vector_toggle = ui.checkbox(
                                    &mut self.print_setup_settings.pdf_vector,
                                    "Vector PDF (experimental)",
                                )
                                .on_hover_text("Uses the vector PDF builder even on Windows. Experimental: complex effects may still rasterize. Applies to PDF exports, not to printer output.");
                                if vector_toggle.changed() && !self.print_setup_settings.pdf_vector {
                                    // Vector PDF is a prerequisite for tagged PDF: clearing it also
                                    // clears the tagged option so the two can never disagree.
                                    self.print_setup_settings.pdf_tagged = false;
                                }
                                let tagged_toggle = ui.checkbox(
                                    &mut self.print_setup_settings.pdf_tagged,
                                    "Tagged PDF (experimental, requires Vector PDF)",
                                )
                                .on_hover_text("Adds a tagged-PDF structure tree and marked content for screen readers: linked paragraph styles named Heading 1-6/Title/Subtitle produce /H1../H6/Title/Subtitle roles, and tables produce /Table -> /TR -> /TH or /TD (with merged-cell spans). Requires Vector PDF and single-page exports (One page per sheet). Not PDF/UA: fonts stay base-14/not embedded, heading detection is style-name-only, and shapes are artifacts. Applies to PDF exports, not to printer output.");
                                if tagged_toggle.changed() && self.print_setup_settings.pdf_tagged {
                                    // Checking Tagged PDF auto-enables Vector PDF.
                                    self.print_setup_settings.pdf_vector = true;
                                }
                                if self.print_setup_settings.pdf_tagged {
                                    // Repair an inconsistent loaded/crafted state: tagged always
                                    // implies vector, so the two options can never disagree.
                                    self.print_setup_settings.pdf_vector = true;
                                }
                            });
                            if is_mixed_pdf {
                                ui.label(ui_kit::text_caption("Mixed-size tiles export as raster PDF; vector/tagged PDF and PDF bookmark options are not available in this mode."));
                            }
                            ui.horizontal(|ui| {
                                ui.label(ui_kit::text_label("PDF language:"));
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.print_setup_settings.pdf_language,
                                    )
                                    .desired_width(76.0_f32),
                                )
                                .on_hover_text("Language tag written to tagged PDF /Lang (for example en-US). Leave blank to use en-US.");
                            });
                            ui.label(ui_kit::text_muted(&pal, "PDF options apply to single-page, N-up and booklet exports; Tagged PDF applies to single-page vector exports only. Printing always uses the selected DPI."));

                            ui.add_space(SPACE_1);

                            // 3b. Imposition Layout Option Dropdown (Microsoft Publisher Standard)
                            let layout_mode_name = match self.print_setup_settings.layout_mode {
                                PrintLayoutMode::MultiplePagesPerSheet => "Multiple pages per sheet",
                                PrintLayoutMode::MultipleCopiesPerSheet => "Multiple copies per sheet",
                                PrintLayoutMode::OnePagePerSheet => "One page per sheet",
                                PrintLayoutMode::Booklet => "Saddle-stitch booklet (2-up sides; duplex)",
                                PrintLayoutMode::MixedTiles => "Mixed-size tiles (Rush ID / photo sheet)",
                            };

                            ui_kit::combo_box("pub_print_layout_mode_cb")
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
                                    if ui.selectable_label(self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles, "Mixed-size tiles (Rush ID / photo sheet)").clicked() {
                                        let previous_mode = self.print_setup_settings.layout_mode;
                                        self.print_setup_settings.layout_mode = PrintLayoutMode::MixedTiles;
                                        if self.print_setup_settings.mixed_tiles.is_empty() {
                                            let dim = self.doc.format.dimensions_pt();
                                            let copies = if previous_mode == PrintLayoutMode::MultipleCopiesPerSheet {
                                                self.print_setup_settings.copies_count
                                            } else {
                                                1
                                            };
                                            let source_page_idx = self.print_setup_settings.source_page_idx.min(self.doc.pages.len().saturating_sub(1));
                                            self.print_setup_settings.mixed_tiles.push(MixedTileSpec {
                                                source_page_idx,
                                                width_pt: dim.x,
                                                height_pt: dim.y,
                                                copies: copies.clamp(1, MAX_MIXED_TILE_COPIES),
                                                fill: false,
                                            });
                                        }
                                        self.print_setup_settings.ensure_mixed_tiles(&self.doc);
                                        self.print_setup_settings.pdf_vector = false;
                                        self.print_setup_settings.pdf_tagged = false;
                                        self.print_setup_settings.pdf_anchor_bookmarks = false;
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
                                                    self.print_setup_settings.target_paper.label_in_unit(u)
                                                ));
                                            }
                                        }
                                    }
                                });

                            if self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles {
                                ui.add_space(SPACE_1);
                                self.print_setup_settings.ensure_mixed_tiles(&self.doc);
                                let total_pages = self.doc.pages.len().max(1);
                                let source_default = self
                                    .print_setup_settings
                                    .source_page_idx
                                    .min(total_pages.saturating_sub(1));
                                let mut tile_changed = false;
                                let mut remove_tile_idx: Option<usize> = None;
                                let mut add_tile: Option<MixedTilePreset> = None;
                                {
                                    let tiles = &mut self.print_setup_settings.mixed_tiles;
                                    let tile_count = tiles.len();
                                    let _ = ui_kit::card(ui, &pal, |ui| {
                                        ui.set_width(left_w - 38.0_f32);
                                        ui.label(ui_kit::text_section(format!("{}  Mixed-Size Tiles", icons::IMAGE)).color(pal.accent));
                                        ui.label(ui_kit::text_muted(&pal, "Each tile can use its own source page and physical size. Tiles are packed automatically; turn Fill on to scale and crop a page to cover the tile. The Passport preset enables Fill automatically."));
                                        ui.add_space(SPACE_1);
                                        for (idx, tile) in tiles.iter_mut().enumerate() {
                                            ui.separator();
                                            ui.horizontal(|ui| {
                                                ui.label(ui_kit::text_label(format!("Tile {}", idx + 1)));
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    if tile_count > 1
                                                        && ui_kit::icon_button(ui, &pal, icons::TRASH, "Remove tile", false)
                                                    {
                                                        remove_tile_idx = Some(idx);
                                                    }
                                                });
                                            });
                                            ui.horizontal(|ui| {
                                                ui.label("Page:");
                                                if total_pages > 1 {
                                                    let mut page_num = tile.source_page_idx.min(total_pages - 1) + 1;
                                                    if ui
                                                        .add(egui::DragValue::new(&mut page_num).clamp_range(1..=total_pages))
                                                        .changed()
                                                    {
                                                        tile.source_page_idx = page_num.saturating_sub(1);
                                                        tile_changed = true;
                                                    }
                                                } else {
                                                    tile.source_page_idx = 0;
                                                    ui.label("1");
                                                }
                                                ui.label("Copies:");
                                                if ui
                                                    .add(egui::DragValue::new(&mut tile.copies).clamp_range(1..=MAX_MIXED_TILE_COPIES))
                                                    .changed()
                                                {
                                                    tile_changed = true;
                                                }
                                            });
                                            let min_tile = u.from_points(MIN_MIXED_TILE_PT);
                                            let max_tile = u.from_points(MAX_MIXED_TILE_PT);
                                            let mut w = u.from_points(tile.width_pt);
                                            let mut h = u.from_points(tile.height_pt);
                                            ui.horizontal(|ui| {
                                                ui.label("W:");
                                                if ui
                                                    .add(
                                                        egui::DragValue::new(&mut w)
                                                            .speed(unit_step)
                                                            .clamp_range(min_tile..=max_tile)
                                                            .max_decimals(3)
                                                            .suffix(format!(" {}", u.label())),
                                                    )
                                                    .changed()
                                                {
                                                    tile.width_pt = u.to_points(w);
                                                    tile_changed = true;
                                                }
                                                ui.label("H:");
                                                if ui
                                                    .add(
                                                        egui::DragValue::new(&mut h)
                                                            .speed(unit_step)
                                                            .clamp_range(min_tile..=max_tile)
                                                            .max_decimals(3)
                                                            .suffix(format!(" {}", u.label())),
                                                    )
                                                    .changed()
                                                {
                                                    tile.height_pt = u.to_points(h);
                                                    tile_changed = true;
                                                }
                                            });
                                            if ui
                                                .checkbox(&mut tile.fill, "Fill tile (crop overflow)")
                                                .on_hover_text("Off: fit the whole source page inside the tile. On: scale to cover the tile and clip the overflow. Passport tiles start with this on.")
                                                .changed()
                                            {
                                                tile_changed = true;
                                            }
                                        }
                                        ui.separator();
                                        ui.horizontal_wrapped(|ui| {
                                            let add_enabled = tile_count < MAX_MIXED_TILE_SPECS;
                                            if ui.add_enabled(add_enabled, egui::Button::new("+ 1×1").small()).on_hover_text("Add a 1 × 1 in tile").clicked() {
                                                add_tile = Some(MixedTilePreset::OneInch);
                                            }
                                            if ui.add_enabled(add_enabled, egui::Button::new("+ 2×2").small()).on_hover_text("Add a 2 × 2 in tile").clicked() {
                                                add_tile = Some(MixedTilePreset::TwoInch);
                                            }
                                            if ui.add_enabled(add_enabled, egui::Button::new("+ Passport (35×45 mm)").small()).on_hover_text("Add a Philippine passport 35 × 45 mm tile. Auto-crop is enabled so a 1×1 or 2×2 source is center-cropped to fit.").clicked() {
                                                add_tile = Some(MixedTilePreset::Passport);
                                            }
                                            if ui.add_enabled(add_enabled, egui::Button::new("+ Custom").small()).on_hover_text("Add a custom tile (starts at 1 × 1 in; edit W/H)").clicked() {
                                                add_tile = Some(MixedTilePreset::Custom);
                                            }
                                        });
                                        ui.label(ui_kit::text_caption("Use W and H for custom measurements. Each spec can have multiple copies."));
                                    });
                                }
                                if let Some(idx) = remove_tile_idx {
                                    if idx < self.print_setup_settings.mixed_tiles.len()
                                        && self.print_setup_settings.mixed_tiles.len() > 1
                                    {
                                        self.print_setup_settings.mixed_tiles.remove(idx);
                                        tile_changed = true;
                                    }
                                }
                                if let Some(preset) = add_tile {
                                    if self.print_setup_settings.mixed_tiles.len() < MAX_MIXED_TILE_SPECS {
                                        self.print_setup_settings
                                            .mixed_tiles
                                            .push(preset.to_spec(source_default));
                                        tile_changed = true;
                                    }
                                }
                                if tile_changed {
                                    self.print_preview_sheet_idx = 0;
                                    self.print_preview_tex = None;
                                }
                                let probe = self.print_setup_settings.calculate_mixed_layout(&self.doc);
                                if let Some(err) = &probe.error {
                                    ui.label(
                                        ui_kit::text_caption(format!("{} {}", icons::WARNING, err))
                                            .color(pal.danger),
                                    );
                                } else {
                                    ui.label(ui_kit::text_caption(format!(
                                        "Mixed layout: {} tile(s) on {} sheet(s).",
                                        probe.total_tiles,
                                        probe.sheets.len()
                                    )));
                                }
                            }

                            if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
                                ui.add_space(SPACE_1);
                                let _ = ui_kit::card(ui, &pal, |ui| {
                                    ui.set_width(left_w - 38.0_f32);
                                    ui.label(ui_kit::text_section(format!("{}  Saddle-Stitch Booklet", icons::SPREAD)).color(pal.accent));
                                    ui.horizontal(|ui| {
                                        ui.label(ui_kit::text_label("Creep compensation:"));
                                        let mut creep =
                                            u.from_points(self.print_setup_settings.booklet_creep_pt);
                                        let creep_response = ui
                                            .add(
                                                egui::DragValue::new(&mut creep)
                                                    .speed(unit_step)
                                                    .clamp_range(
                                                        0.0_f32..=u.from_points(72.0_f32),
                                                    )
                                                    .suffix(format!(" {}", u.label())),
                                            )
                                            .on_hover_text("Maximum inner-page shift toward the spine (0 = off). Compensates for folded paper thickness; outermost sheet is not shifted.");
                                        if creep_response.changed() {
                                            self.print_setup_settings.booklet_creep_pt =
                                                u.to_points(creep);
                                        }
                                    });
                                    ui.label(ui_kit::text_muted(&pal, "Duplex: each output side is one booklet side (front/back alternate per physical sheet). Print duplex — flip on short edge — and fold along the spine; the printer dialog controls duplexing."));
                                    ui.label(ui_kit::text_muted(&pal, "Fixed 2-up grid: Auto-Yield, Auto-fit grid, margins and First-Sheet start row/column are ignored for Booklet."));
                                    let fits_sheet = grid.sheet_dim.x + 0.5_f32
                                        >= grid.page_dim.x * 2.0_f32
                                        && grid.sheet_dim.y + 0.5_f32 >= grid.page_dim.y;
                                    if !fits_sheet {
                                        ui.label(
                                            ui_kit::text_caption(format!(
                                                "{} Two {} pages do not fit the {} target sheet. Choose a larger landscape sheet (e.g., A3 landscape for A4 pages, Tabloid for Letter pages) before printing/exporting.",
                                                icons::WARNING,
                                                u.format_pair(grid.page_dim.x, grid.page_dim.y),
                                                u.format_pair(grid.sheet_dim.x, grid.sheet_dim.y),
                                            ))
                                            .color(pal.danger),
                                        );
                                    }
                                });
                            }

                            ui.add_space(SPACE_1);
                            ui.horizontal(|ui| {
                                // 3c. Dedicated "Layout Options" button
                                if ui_kit::secondary_button(ui, &pal, Some(icons::SETTINGS), "Layout Options...").on_hover_text("Open Multi-Up Layout Options dialog (Gaps, Margins, Cutting Bleed, First Sheet Start)").clicked() {
                                    self.show_print_layout_options_subdialog = true;
                                }

                                if self.print_setup_settings.layout_mode == PrintLayoutMode::MultipleCopiesPerSheet {
                                    ui.label(ui_kit::text_label("Total tiles:"));
                                    ui.add(egui::DragValue::new(&mut self.print_setup_settings.copies_count).clamp_range(1..=9999));
                                    if self.doc.pages.len() > 1 {
                                        ui.add_space(SPACE_1);
                                        ui.label(ui_kit::text_label("Page:"));
                                        let total_p = self.doc.pages.len();
                                        let mut cur_p = self.print_setup_settings.source_page_idx + 1;
                                        if ui.add(egui::DragValue::new(&mut cur_p).clamp_range(1..=total_p)).changed() {
                                            self.print_setup_settings.source_page_idx = cur_p.saturating_sub(1);
                                            self.print_preview_sheet_idx = 0;
                                        }
                                    }
                                }
                            });

                            if self.print_setup_settings.supports_cutting_bleed() {
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_label("Cutting bleed:"));
                                    let mut bleed =
                                        u.from_points(self.print_setup_settings.cutting_bleed_pt);
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut bleed)
                                                .speed(unit_step)
                                                .clamp_range(
                                                    0.0..=u.from_points(MAX_CUTTING_BLEED_PT),
                                                )
                                                .max_decimals(2)
                                                .suffix(format!(" {}", u.label())),
                                        )
                                        .on_hover_text(
                                            "Per-side bleed added around each printed tile for cutting. The listed page/tile size stays the final trim size.",
                                        )
                                        .changed()
                                    {
                                        self.print_setup_settings.cutting_bleed_pt =
                                            u.to_points(bleed);
                                    }
                                    if ui
                                        .small_button("1 mm")
                                        .on_hover_text("Set 1.0 mm per side")
                                        .clicked()
                                    {
                                        self.print_setup_settings.cutting_bleed_pt = POINTS_PER_MM;
                                    }
                                });
                                let (final_dim, print_dim, mixed_example) =
                                    cutting_bleed_preview_sizes(
                                        &self.print_setup_settings,
                                        &self.doc,
                                    );
                                let prefix = if mixed_example { "First tile" } else { "Final" };
                                ui.label(ui_kit::text_caption(format!(
                                    "{} {} → print {}; trim remains the listed size.",
                                    prefix,
                                    u.format_pair(final_dim.x, final_dim.y),
                                    u.format_pair(print_dim.x, print_dim.y),
                                )));
                            }

                            ui.add_space(4.0_f32);

                            // 3d. Paper Size Dropdown
                            let paper_label = self.print_setup_settings.target_paper.label_in_unit(u);

                            ui_kit::combo_box("pub_print_paper_cb")
                                .selected_text(paper_label)
                                .width(left_w - 20.0_f32)
                                .show_ui(ui, |ui| {
                                    let standard_presets = [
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
                                    for p in &standard_presets {
                                        let is_sel = self.print_setup_settings.target_paper == *p;
                                        if ui.selectable_label(is_sel, p.label_in_unit(u)).clicked() {
                                            self.print_setup_settings.target_paper = *p;
                                            self.print_preview_sheet_idx = 0;
                                        }
                                    }
                                    ui.separator();
                                    ui.label(ui_kit::text_caption("Photo & small formats"));
                                    let small_presets = [
                                        PageFormat::Photo3RPortrait,
                                        PageFormat::Photo3RLandscape,
                                        PageFormat::Photo4RPortrait,
                                        PageFormat::Photo4RLandscape,
                                        PageFormat::Photo5RPortrait,
                                        PageFormat::Photo5RLandscape,
                                        PageFormat::Photo8RPortrait,
                                        PageFormat::Photo8RLandscape,
                                        PageFormat::Photo10RPortrait,
                                        PageFormat::Photo10RLandscape,
                                        PageFormat::A5Portrait,
                                        PageFormat::A5Landscape,
                                        PageFormat::A6Portrait,
                                        PageFormat::A6Landscape,
                                        PageFormat::PvcIdSheet,
                                        PageFormat::PvcIdSheetLandscape,
                                    ];
                                    for p in &small_presets {
                                        let is_sel = self.print_setup_settings.target_paper == *p;
                                        if ui.selectable_label(is_sel, p.label_in_unit(u)).clicked() {
                                            self.print_setup_settings.target_paper = *p;
                                            self.print_preview_sheet_idx = 0;
                                        }
                                    }
                                    ui.separator();
                                    let custom_selected = matches!(
                                        self.print_setup_settings.target_paper,
                                        PageFormat::Custom { .. }
                                    );
                                    if ui.selectable_label(custom_selected, "Custom Size...").clicked() {
                                        if !custom_selected {
                                            let dim = self.print_setup_settings.target_paper.dimensions_pt();
                                            self.print_setup_settings.target_paper =
                                                PageFormat::Custom {
                                                    width_pt: dim.x,
                                                    height_pt: dim.y,
                                                };
                                        }
                                        self.print_preview_sheet_idx = 0;
                                    }
                                });

                            if let PageFormat::Custom { width_pt, height_pt } =
                                self.print_setup_settings.target_paper
                            {
                                let mut custom_w = u.from_points(width_pt);
                                let mut custom_h = u.from_points(height_pt);
                                ui.add_space(4.0_f32);
                                ui.label(ui_kit::text_label("Custom sheet size:"));
                                ui.horizontal(|ui| {
                                    ui.label("W:");
                                    let w_changed = ui
                                        .add(
                                            egui::DragValue::new(&mut custom_w)
                                                .speed(unit_step)
                                                .clamp_range(
                                                    0.25_f32 * POINTS_PER_INCH
                                                        ..=120.0_f32 * POINTS_PER_INCH,
                                                )
                                                .max_decimals(3)
                                                .suffix(format!(" {}", u.label())),
                                        )
                                        .changed();
                                    ui.label("H:");
                                    let h_changed = ui
                                        .add(
                                            egui::DragValue::new(&mut custom_h)
                                                .speed(unit_step)
                                                .clamp_range(
                                                    0.25_f32 * POINTS_PER_INCH
                                                        ..=120.0_f32 * POINTS_PER_INCH,
                                                )
                                                .max_decimals(3)
                                                .suffix(format!(" {}", u.label())),
                                        )
                                        .changed();
                                    if w_changed || h_changed {
                                        self.print_setup_settings.target_paper =
                                            print_custom_paper_format(
                                                u.to_points(custom_w),
                                                u.to_points(custom_h),
                                            );
                                        self.print_preview_sheet_idx = 0;
                                    }
                                });
                            }

                            ui.add_space(4.0_f32);

                            // 3e. Orientation Dropdown
                            let cur_paper = self.print_setup_settings.target_paper;
                            let paper_dim = cur_paper.dimensions_pt();
                            let is_portrait = paper_dim.y >= paper_dim.x;
                            ui_kit::combo_box("pub_print_orient_cb")
                                .selected_text(if is_portrait { "Portrait Orientation" } else { "Landscape Orientation" })
                                .width(left_w - 20.0_f32)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(is_portrait, "Portrait Orientation").clicked() {
                                        self.print_setup_settings.target_paper =
                                            print_orientation_target(cur_paper, true);
                                        self.print_preview_sheet_idx = 0;
                                    }
                                    if ui.selectable_label(!is_portrait, "Landscape Orientation").clicked() {
                                        self.print_setup_settings.target_paper =
                                            print_orientation_target(cur_paper, false);
                                        self.print_preview_sheet_idx = 0;
                                    }
                                });

                            ui.add_space(4.0_f32);

                            // 3f. Automated Sheet Yield & Imposition Optimizer (disabled for Booklet:
                            // its 2-up grid is fixed by the saddle-stitch side order).
                            if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
                                let _ = ui_kit::card(ui, &pal, |ui| {
                                    ui.set_width(left_w - 38.0_f32);
                                    ui.label(ui_kit::text_label(format!("{}  Auto-Yield Optimizer", icons::MAGIC)).color(pal.text_muted));
                                    ui.label(ui_kit::text_muted(&pal, "Disabled for Booklet: the 2-up saddle-stitch grid is fixed, so auto-fit/auto-yield choices do not apply."));
                                    ui.add_enabled_ui(false, |ui| {
                                        ui_kit::secondary_button(ui, &pal, Some(icons::MAGIC), "Apply Optimal Orientation")
                                    })
                                    .inner
                                    .on_disabled_hover_text("Auto-Yield is disabled while Saddle-Stitch Booklet layout is selected");
                                });
                            } else if self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles {
                                let _ = ui_kit::card(ui, &pal, |ui| {
                                    ui.set_width(left_w - 38.0_f32);
                                    ui.label(ui_kit::text_label(format!("{}  Auto-Yield Optimizer", icons::MAGIC)).color(pal.text_muted));
                                    ui.label(ui_kit::text_muted(&pal, "Disabled for Mixed-size tiles: the tile list and automatic packer determine the layout."));
                                    ui.add_enabled_ui(false, |ui| {
                                        ui_kit::secondary_button(ui, &pal, Some(icons::MAGIC), "Apply Optimal Orientation")
                                    })
                                    .inner
                                    .on_disabled_hover_text("Auto-Yield is disabled while Mixed-size tiles layout is selected");
                                });
                            } else {
                                let (opt_format, opt_tiles, _opt_sheets, _opt_cov, opt_advice) = self.print_setup_settings.find_optimal_yield(&self.doc, u);
                                let is_already_optimal = opt_format == self.print_setup_settings.target_paper;

                                let _ = ui_kit::card(ui, &pal, |ui| {
                                    ui.set_width(left_w - 38.0_f32);
                                    ui.horizontal(|ui| {
                                        ui.label(ui_kit::text_label(format!("{}  Auto-Yield Optimizer", icons::MAGIC)).color(pal.accent));
                                        if is_already_optimal {
                                            ui_kit::badge(ui, &pal, "Maximum Yield", BadgeTone::Success);
                                        }
                                    });
                                    ui.label(if is_already_optimal { ui_kit::text_muted(&pal, &opt_advice) } else { ui_kit::text_caption(&opt_advice).color(pal.accent) });
                                    if !is_already_optimal {
                                        ui.add_space(SPACE_1);
                                        if ui_kit::secondary_button(ui, &pal, Some(icons::MAGIC), "Apply Optimal Orientation")
                                            .on_hover_text("Automatically switch sheet orientation to maximize stickers/decals per sheet and minimize paper waste")
                                            .clicked()
                                        {
                                            self.print_setup_settings.target_paper = opt_format;
                                            self.print_setup_settings.auto_calculate_grid = true;
                                            self.print_preview_sheet_idx = 0;
                                            self.notify(format!("Applied optimal layout: {} ({} tiles/sheet)", opt_format.label_in_unit(u), opt_tiles));
                                        }
                                    }
                                });
                            }

                                });
                        ui.separator();
                        // Export/Close stay pinned below the settings scroll area.
                        ui.horizontal(|ui| {
                            let export_label = if self.print_setup_settings.layout_mode == PrintLayoutMode::OnePagePerSheet {
                                "Export PDF..."
                            } else if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
                                "Export Booklet PDF..."
                            } else {
                                "Export Imposed PDF..."
                            };
                            if ui
                                .add_enabled_ui(!job_active, |ui| {
                                    ui_kit::secondary_button(ui, &pal, Some(icons::PDF), export_label)
                                })
                                .inner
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
                            if ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
                                self.show_print_setup_dialog = false;
                                self.show_print_layout_options_subdialog = false;
                            }
                        });
                    });

                        ui.separator();

                        // --------------------------------------------------------------------
                        // RIGHT PREVIEW AREA: Large Microsoft Publisher True Sheet & Dimension Rulers
                        // --------------------------------------------------------------------
                        ui.vertical(|ui| {
                            let is_booklet_preview = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
                            let is_mixed_preview = self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles;
                            let mixed_preview = if is_mixed_preview {
                                Some(self.print_setup_settings.calculate_mixed_layout(&self.doc))
                            } else {
                                None
                            };
                            let preview_total_sheets = mixed_preview
                                .as_ref()
                                .map(|m| m.sheets.len().max(1))
                                .unwrap_or(grid.total_sheets);
                            if self.print_preview_sheet_idx >= preview_total_sheets {
                                self.print_preview_sheet_idx = preview_total_sheets.saturating_sub(1);
                            }
                            let preview_unit = if is_booklet_preview { "Side" } else { "Sheet" };
                            // Top Preview Toolbar: Sheet Navigation & Dimension Breadcrumb
                            ui.horizontal(|ui| {
                                ui.label(ui_kit::text_section(format!("{}  Print Preview", icons::PRINT)));
                                ui.add_space(SPACE_3);

                                let can_prev = self.print_preview_sheet_idx > 0;
                                if ui.add_enabled(can_prev, egui::Button::new(format!("{}  Prev", icons::ARROW_LEFT))).clicked() {
                                    self.print_preview_sheet_idx = self.print_preview_sheet_idx.saturating_sub(1);
                                }
                                ui.label(ui_kit::text_label(format!("{} {} of {}", preview_unit, self.print_preview_sheet_idx + 1, preview_total_sheets)));
                                let can_next = self.print_preview_sheet_idx + 1 < preview_total_sheets;
                                if ui.add_enabled(can_next, egui::Button::new(format!("Next  {}", icons::ARROW_RIGHT))).clicked() {
                                    self.print_preview_sheet_idx += 1;
                                }

                                if !self.print_setup_settings.print_all_pages {
                                    match self.print_setup_settings.validate_page_range(preview_total_sheets) {
                                        Ok(indices) => {
                                            if indices.contains(&self.print_preview_sheet_idx) {
                                                ui_kit::badge(ui, &pal, &format!("{}  Will Print", icons::CHECK), BadgeTone::Success);
                                            } else {
                                                ui_kit::badge(ui, &pal, "Skipped", BadgeTone::Neutral);
                                            }
                                        }
                                        Err(err) => {
                                            ui.label(ui_kit::text_caption(format!("{} Invalid range: {}", icons::WARNING, err)).color(pal.danger));
                                        }
                                    }
                                }

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let grid_label = if is_booklet_preview {
                                        format!("Booklet: 2 pages/side — {} side(s)", preview_total_sheets)
                                    } else if let Some(mixed) = &mixed_preview {
                                        if mixed.error.is_some() {
                                            "Mixed-size tiles: layout error".to_string()
                                        } else {
                                            format!("Mixed: {} tile(s) max/sheet", mixed.max_tiles_per_sheet)
                                        }
                                    } else {
                                        format!(
                                            "Grid: {} cols × {} rows = {} tiles/sheet",
                                            grid.cols, grid.rows, grid.tiles_per_sheet
                                        )
                                    };
                                    ui.label(ui_kit::text_label(grid_label).color(pal.accent));
                                });
                            });
                            ui.separator();

                            // Canvas Area for True Sheet Geometry with Publisher Rulers
                            let avail_w = ui.available_width().max(420.0);
                            let avail_h = (dialog_h - 80.0_f32).max(380.0_f32);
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
                            let w_str = u.format(sheet_dim.x);
                            let h_str = u.format(sheet_dim.y);
                            let ruler_col = if self.dark_mode { egui::Color32::from_rgb(140, 155, 175) } else { egui::Color32::from_rgb(110, 120, 135) };
                            let ruler_stroke = egui::Stroke::new(1.0_f32, ruler_col);

                            // Top width dimension line
                            let ry_top = sheet_rect.top() - 14.0_f32;
                            painter.line_segment([egui::pos2(sheet_rect.left(), ry_top), egui::pos2(sheet_rect.right(), ry_top)], ruler_stroke);
                            painter.line_segment([egui::pos2(sheet_rect.left(), ry_top - 4.0), egui::pos2(sheet_rect.left(), ry_top + 4.0)], ruler_stroke);
                            painter.line_segment([egui::pos2(sheet_rect.right(), ry_top - 4.0), egui::pos2(sheet_rect.right(), ry_top + 4.0)], ruler_stroke);
                            painter.text(egui::pos2(sheet_rect.center().x, ry_top - 8.0), egui::Align2::CENTER_CENTER, w_str, egui::FontId::proportional(10.0_f32), ruler_col);

                            // Left height dimension line
                            let rx_left = sheet_rect.left() - 14.0_f32;
                            painter.line_segment([egui::pos2(rx_left, sheet_rect.top()), egui::pos2(rx_left, sheet_rect.bottom())], ruler_stroke);
                            painter.line_segment([egui::pos2(rx_left - 4.0, sheet_rect.top()), egui::pos2(rx_left + 4.0, sheet_rect.top())], ruler_stroke);
                            painter.line_segment([egui::pos2(rx_left - 4.0, sheet_rect.bottom()), egui::pos2(rx_left + 4.0, sheet_rect.bottom())], ruler_stroke);
                            painter.text(egui::pos2(rx_left - 16.0, sheet_rect.center().y), egui::Align2::CENTER_CENTER, h_str, egui::FontId::proportional(10.0_f32), ruler_col);

                            // 2. Physical Sheet Drop Shadow & Pure White Paper
                            painter.rect_filled(sheet_rect.translate(egui::vec2(4.0, 5.0)), 2.0_f32, egui::Color32::from_black_alpha(45));
                            painter.rect_filled(sheet_rect, 0.0_f32, egui::Color32::WHITE);
                            painter.rect_stroke(sheet_rect, 0.0_f32, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(170, 180, 195)));

                            let cur_sheet = self.print_preview_sheet_idx.min(preview_total_sheets.saturating_sub(1));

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
                                for tile in &self.print_setup_settings.mixed_tiles {
                                    tile.source_page_idx.hash(&mut hasher);
                                    tile.width_pt.to_bits().hash(&mut hasher);
                                    tile.height_pt.to_bits().hash(&mut hasher);
                                    tile.copies.hash(&mut hasher);
                                    tile.fill.hash(&mut hasher);
                                }
                                self.print_setup_settings.start_row.hash(&mut hasher);
                                self.print_setup_settings.start_col.hash(&mut hasher);
                                self.print_setup_settings.draw_cut_guides.hash(&mut hasher);
                                self.print_setup_settings.draw_crop_marks.hash(&mut hasher);
                                self.print_setup_settings.mirror_image.hash(&mut hasher);
                                (self.print_setup_settings.booklet_creep_pt.to_bits()).hash(&mut hasher);
                                self.print_setup_settings.back_side_offset_enabled.hash(&mut hasher);
                                (self.print_setup_settings.back_side_offset_x_pt.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.back_side_offset_y_pt.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_left.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_top.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_right.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.sheet_margin_bottom.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.tile_gap_h.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.tile_gap_v.to_bits()).hash(&mut hasher);
                                (self.print_setup_settings.cutting_bleed_pt.to_bits())
                                    .hash(&mut hasher);
                                (grid.sheet_dim.x.to_bits()).hash(&mut hasher);
                                (grid.sheet_dim.y.to_bits()).hash(&mut hasher);
                                (grid.page_dim.x.to_bits()).hash(&mut hasher);
                                (grid.page_dim.y.to_bits()).hash(&mut hasher);
                                (grid.print_page_dim.x.to_bits()).hash(&mut hasher);
                                (grid.print_page_dim.y.to_bits()).hash(&mut hasher);
                                self.soft_proof_grayscale.hash(&mut hasher);
                                self.soft_proof_icc_enabled.hash(&mut hasher);
                                self.soft_proof_icc.hash(&mut hasher);
                                self.soft_proof_gamut_warning.hash(&mut hasher);
                                let preview_key = hasher.finish();

                                let needs_render = self.print_preview_tex.as_ref().map(|(k, _)| *k != preview_key).unwrap_or(true);
                                if needs_render {
                                    if let Some((w_px, h_px, mut rgb)) = NativePageRasterizer::render_sheet_layout_to_rgb(&self.doc, &self.print_setup_settings, cur_sheet, 96.0_f32, true) {
                                        if self.soft_proof_grayscale {
                                            crate::pdf_export::grayscale_soft_proof_rgb(&mut rgb);
                                        }
                                        if self.soft_proof_icc_enabled {
                                            if let Some(bytes) = &self.soft_proof_icc {
                                                let _ = crate::pdf_export::soft_proof_rgb_with_icc_and_gamut(
                                                    &mut rgb,
                                                    bytes,
                                                    self.soft_proof_gamut_warning,
                                                );
                                            }
                                        }
                                        let color_img = egui::ColorImage::from_rgb([w_px as usize, h_px as usize], &rgb);
                                        let tex = ctx.load_texture("oxide_wysiwyg_print_preview", color_img, egui::TextureOptions::LINEAR);
                                        self.print_preview_tex = Some((preview_key, tex));
                                    } else if is_mixed_preview {
                                        self.print_preview_tex = None;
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

                            if let Some(mixed) = &mixed_preview {
                                if let Some(sheet) = mixed.sheets.get(cur_sheet) {
                                    for p in &sheet.placements {
                                        let tile_rect = egui::Rect::from_min_size(
                                            egui::pos2(
                                                sheet_rect.left() + p.x_pt * scale,
                                                sheet_rect.top() + p.y_pt * scale,
                                            ),
                                            egui::vec2(p.width_pt * scale, p.height_pt * scale),
                                        );
                                        if self.print_preview_tex.is_none() {
                                            painter.rect_filled(tile_rect, 0.0_f32, egui::Color32::WHITE);
                                            if let Some(pg) = self.doc.pages.get(p.source_page_idx) {
                                                let page_w = grid.page_dim.x.max(0.01_f32);
                                                let page_h = grid.page_dim.y.max(0.01_f32);
                                                let sx = p.width_pt / page_w;
                                                let sy = p.height_pt / page_h;
                                                let content_scale = if p.fill { sx.max(sy) } else { sx.min(sy) };
                                                let drawn_w = page_w * content_scale;
                                                let drawn_h = page_h * content_scale;
                                                let off_x = (p.width_pt - drawn_w) * 0.5_f32;
                                                let off_y = (p.height_pt - drawn_h) * 0.5_f32;
                                                let content_origin = tile_rect.min
                                                    + egui::vec2(off_x * scale, off_y * scale);
                                                let tile_painter = painter.with_clip_rect(tile_rect);
                                                let master_iter = &self.doc.master_page.elements;
                                                let mirrored = self.print_setup_settings.mirror_image;
                                                for elem in master_iter.values().chain(pg.elements.values()) {
                                                    let layer_ok = self.doc.layers.iter()
                                                        .find(|l| l.id == elem.layer_id)
                                                        .map(|l| l.visible && l.printable)
                                                        .unwrap_or(true);
                                                    if !elem.visible || !layer_ok {
                                                        continue;
                                                    }
                                                    let ex = if mirrored {
                                                        (page_w - elem.x - elem.width) * content_scale
                                                    } else {
                                                        elem.x * content_scale
                                                    };
                                                    let mini_r = egui::Rect::from_min_size(
                                                        content_origin
                                                            + egui::vec2(
                                                                ex * scale,
                                                                elem.y * content_scale * scale,
                                                            ),
                                                        egui::vec2(
                                                            (elem.width * content_scale * scale).max(1.0_f32),
                                                            (elem.height * content_scale * scale).max(1.0_f32),
                                                        ),
                                                    );
                                                    let col = match &elem.payload {
                                                        ElementPayload::TextFrame { .. } => egui::Color32::from_rgb(0, 102, 204),
                                                        ElementPayload::PictureFrame { .. } => egui::Color32::from_rgb(20, 160, 120),
                                                        ElementPayload::Table { .. } => egui::Color32::from_rgb(140, 100, 190),
                                                        ElementPayload::Shape { .. } => egui::Color32::from_rgb(230, 140, 20),
                                                    };
                                                    tile_painter.rect_filled(mini_r, 1.0_f32, col);
                                                }
                                            }
                                        }

                                        let badge = format!("P{}", p.source_page_idx + 1);
                                        painter.rect_filled(egui::Rect::from_min_size(tile_rect.left_top(), egui::vec2(22.0, 13.0)), 1.0_f32, egui::Color32::from_black_alpha(130));
                                        painter.text(tile_rect.left_top() + egui::vec2(11.0, 6.5), egui::Align2::CENTER_CENTER, badge, egui::FontId::monospace(8.0_f32), egui::Color32::WHITE);

                                        if self.print_setup_settings.draw_cut_guides {
                                            painter.rect_stroke(tile_rect, 0.0_f32, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0, 120, 215)));
                                        } else {
                                            painter.rect_stroke(tile_rect, 0.0_f32, egui::Stroke::new(0.5_f32, egui::Color32::from_rgb(215, 220, 230)));
                                        }

                                        if self.print_setup_settings.draw_crop_marks {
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
                            } else {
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
                                            PrintLayoutMode::MixedTiles => None,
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
                            }

                            // Bottom Status Line
                            let range_summary = match self.print_setup_settings.validate_page_range(preview_total_sheets) {
                                Ok(indices) => format!(
                                    "{} {}{}",
                                    indices.len(),
                                    preview_unit,
                                    if indices.len() == 1 { "" } else { "s" }
                                ),
                                Err(err) => format!("{} Invalid range ({})", icons::WARNING, err),
                            };
                            ui.horizontal(|ui| {
                                ui.label(ui_kit::text_muted(&pal, format!(
                                    "Paper: {}  |  Page: {}  |  {}",
                                    self.print_setup_settings.target_paper.label_in_unit(u),
                                    u.format_pair(grid.page_dim.x, grid.page_dim.y),
                                    range_summary
                                )));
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
            egui::Window::new(format!("{}  Layout Options", icons::SETTINGS))
                .id(egui::Id::new("Layout Options"))
                .open(&mut lo_open)
                .resizable(false)
                .collapsible(false)
                .default_width(380.0_f32)
                .default_pos(ui_kit::centered_window_pos(ctx, egui::vec2(380.0_f32, 420.0_f32)))
                .show(ctx, |ui| {
                    ui.set_width(360.0_f32);
                    ui.style_mut().spacing.item_spacing = egui::vec2(8.0, 8.0);
                    let lo_booklet = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
                    let lo_mixed = self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles;
                    if lo_booklet {
                        ui.label(ui_kit::text_caption("Booklet layout: First-Sheet start and auto/manual grid controls are ignored (fixed 2-up sides).").color(pal.accent));
                    } else if lo_mixed {
                        ui.label(ui_kit::text_caption("Mixed-size tiles: First-Sheet start and grid controls are ignored; margins and gaps apply to automatic packing.").color(pal.accent));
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
                                    !lo_booklet && !lo_mixed,
                                    egui::DragValue::new(&mut self.print_setup_settings.start_row).clamp_range(1..=12),
                                );
                                ui.end_row();

                                ui.label("Start column:");
                                ui.add_enabled(
                                    !lo_booklet && !lo_mixed,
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
                                UnitSystem::Centimeters => 0.05_f32,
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

                    let lo_bleed_enabled = self.print_setup_settings.supports_cutting_bleed();
                    ui.horizontal(|ui| {
                        ui.label(ui_kit::text_label("Cutting bleed (per side):"));
                        let mut bleed =
                            u.from_points(self.print_setup_settings.cutting_bleed_pt);
                        if ui
                            .add_enabled(
                                lo_bleed_enabled,
                                egui::DragValue::new(&mut bleed)
                                    .speed(unit_drag_speed(u))
                                    .clamp_range(0.0..=u.from_points(MAX_CUTTING_BLEED_PT))
                                    .max_decimals(2)
                                    .suffix(format!(" {}", u.label())),
                            )
                            .on_hover_text(
                                "Per-side bleed added around each printed tile for cutting. The listed page/tile size stays the final trim size.",
                            )
                            .changed()
                        {
                            self.print_setup_settings.cutting_bleed_pt = u.to_points(bleed);
                        }
                        if ui
                            .add_enabled(lo_bleed_enabled, egui::Button::new("1 mm").small())
                            .on_hover_text("Set 1.0 mm per side")
                            .clicked()
                        {
                            self.print_setup_settings.cutting_bleed_pt = POINTS_PER_MM;
                        }
                        if ui
                            .add_enabled(lo_bleed_enabled, egui::Button::new("0").small())
                            .on_hover_text("Disable cutting bleed")
                            .clicked()
                        {
                            self.print_setup_settings.cutting_bleed_pt = 0.0_f32;
                        }
                    });
                    if lo_bleed_enabled {
                        let (final_dim, print_dim, mixed_example) =
                            cutting_bleed_preview_sizes(
                                &self.print_setup_settings,
                                &self.doc,
                            );
                        let prefix = if mixed_example { "First tile" } else { "Final" };
                        ui.label(ui_kit::text_caption(format!(
                            "{} {} → print {}; trim remains the listed size.",
                            prefix,
                            u.format_pair(final_dim.x, final_dim.y),
                            u.format_pair(print_dim.x, print_dim.y),
                        )));
                        ui.label(ui_kit::text_caption(
                            "Tiles are packed by their enlarged print footprint; gaps apply between printed bleed edges. Cut borders and crop marks mark the final trim.",
                        ));
                    } else {
                        ui.label(ui_kit::text_caption(
                            "Cutting bleed applies to Multiple Copies, Multiple Pages, and Mixed-size tiles.",
                        ));
                    }

                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.add_enabled(
                            !lo_booklet && !lo_mixed,
                            egui::Checkbox::new(&mut self.print_setup_settings.auto_calculate_grid, "Auto-fit grid"),
                        )
                        .on_hover_text("Automatically choose the column/row grid that fits the most pages/tiles on each sheet")
                        .on_disabled_hover_text("Auto-fit grid is disabled for Booklet and Mixed-size tiles");
                        if lo_booklet {
                            ui.label(ui_kit::text_muted(&pal, "Booklet: fixed 2 × 1 grid"));
                        } else if lo_mixed {
                            ui.label(ui_kit::text_muted(&pal, "Mixed-size tiles: packed automatically"));
                        } else if !self.print_setup_settings.auto_calculate_grid {
                            ui.label(ui_kit::text_label("Cols:"));
                            ui.add(egui::DragValue::new(&mut self.print_setup_settings.manual_cols).clamp_range(1..=12));
                            ui.label(ui_kit::text_label("Rows:"));
                            ui.add(egui::DragValue::new(&mut self.print_setup_settings.manual_rows).clamp_range(1..=12));
                        }
                    });

                    ui.add_space(4.0_f32);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.print_setup_settings.draw_cut_guides, "Draw cut borders");
                        ui.checkbox(&mut self.print_setup_settings.draw_crop_marks, "Draw crop marks");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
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
            egui::Window::new(format!("{}  Rename Page", icons::RENAME))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(360.0_f32)
                .default_pos(ui_kit::centered_window_pos(
                    ctx,
                    egui::vec2(360.0_f32, 210.0_f32),
                ))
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
                        ui.label(ui_kit::text_muted(
                            &pal,
                            format!("Current name: {}", original_label),
                        ));
                    }
                    ui.add_space(SPACE_1);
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
                            ui.label(ui_kit::text_muted(
                                &pal,
                                "Press Enter to rename. Leading/trailing spaces are trimmed.",
                            ));
                        }
                        Ok(_) => {}
                        Err(err) => {
                            ui.label(
                                ui_kit::text_caption(format!("{} {}", icons::WARNING, err))
                                    .color(pal.danger),
                            );
                        }
                    }
                    ui_kit::dialog_footer(ui, |ui| {
                        let can_confirm = valid_now.is_ok() && page_exists;
                        if ui
                            .add_enabled_ui(can_confirm, |ui| {
                                ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Rename")
                            })
                            .inner
                            .clicked()
                        {
                            confirm = true;
                        }
                        if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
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

        if let Some(mut dialog) = self.pdf_import_dialog.clone() {
            let mut open = true;
            let mut import_clicked = false;
            let mut cancel_clicked = false;
            let fname = std::path::Path::new(&dialog.path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("document.pdf")
                .to_string();
            egui::Window::new(format!("{}  Import PDF Pages", icons::PDF))
                .id(egui::Id::new("Import PDF Pages"))
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(430.0_f32)
                .default_pos(ui_kit::centered_window_pos(ctx, egui::vec2(430.0_f32, 300.0_f32)))
                .show(ctx, |ui| {
                    ui.label(format!("File: {}", fname));
                    ui.label(format!("Pages in PDF: {}", dialog.page_count));
                    ui.horizontal(|ui| {
                        ui.label("Pages to import:");
                        ui.add(
                            egui::TextEdit::singleline(&mut dialog.page_range)
                                .desired_width(220.0_f32),
                        );
                    });
                    ui.label(ui_kit::text_caption(
                        "Examples: 1, 1-5, 2,4,7-9, or all (maximum 200 pages).",
                    ));
                    ui.horizontal(|ui| {
                        ui.label("Resolution:");
                        ui.selectable_value(&mut dialog.dpi, 150.0_f32, "150 DPI");
                        ui.selectable_value(&mut dialog.dpi, 300.0_f32, "300 DPI");
                        ui.selectable_value(&mut dialog.dpi, 600.0_f32, "600 DPI");
                    });
                    ui.radio_value(
                        &mut dialog.destination,
                        PdfImportDestination::NewDocument,
                        "New document (one page per selected PDF page)",
                    );
                    ui.radio_value(
                        &mut dialog.destination,
                        PdfImportDestination::CurrentPage,
                        "Current page (single selected page only)",
                    );
                    ui.label(ui_kit::text_caption(
                        "Pages are flattened raster images; text and vectors are not editable. Large ranges at 600 DPI may take a while.",
                    ));
                    if !dialog.status.is_empty() {
                        ui.colored_label(pal.danger, &dialog.status);
                    }
                    ui.add_space(4.0_f32);
                    ui.horizontal(|ui| {
                        if ui_kit::primary_button(ui, &pal, None, "Import").clicked() {
                            import_clicked = true;
                        }
                        if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                            cancel_clicked = true;
                        }
                    });
                });
            if import_clicked {
                self.pdf_import_dialog = Some(dialog);
                match self.confirm_pdf_import() {
                    Ok(()) => {
                        self.pdf_import_dialog = None;
                    }
                    Err(err) => {
                        if let Some(dialog) = self.pdf_import_dialog.as_mut() {
                            dialog.status = err;
                        }
                    }
                }
            } else if cancel_clicked || !open {
                self.pdf_import_dialog = None;
            } else {
                self.pdf_import_dialog = Some(dialog);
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
                UnitSystem::Centimeters => 0.1_f32,
                UnitSystem::Points => 1.0_f32,
            };

            egui::Window::new(format!(
                "{}  Page Setup (Dimensions & Margins)",
                icons::PAGE_SETUP
            ))
            .id(egui::Id::new("Page Setup (Dimensions & Margins)"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(360.0_f32)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(ui_kit::text_label("Measurement Units:"));
                    ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Inches, "in");
                    ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Millimeters, "mm");
                    ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Centimeters, "cm");
                    ui.selectable_value(&mut self.doc.unit_system, UnitSystem::Points, "pt");
                });
                ui.separator();

                ui.label(ui_kit::text_label("Page Presets:"));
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
                    PageFormat::VehicleDecal,        // 4.5 × 4.0 in
                    PageFormat::PvcIdSheet,          // 200 × 300 mm
                    PageFormat::PvcIdSheetLandscape, // 300 × 200 mm
                ];
                egui::ScrollArea::vertical()
                    .max_height(140.0_f32)
                    .show(ui, |ui| {
                        for p in presets {
                            let is_sel = self.doc.format.is_same_preset(&p);
                            if ui.selectable_label(is_sel, p.label_in_unit(u)).clicked() {
                                self.snapshot_for_undo();
                                self.doc.format = p;
                                self.first_frame_fit = true;
                            }
                        }
                    });

                ui.separator();
                ui.label(
                    egui::RichText::new("Custom Page Dimensions:").font(semibold_font(12.0_f32)),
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
                        .add(egui::Button::new(format!(
                            "{}  Swap W↔H",
                            icons::ROTATE_180
                        )))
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

                ui_kit::section_rule(ui);
                ui.label(ui_kit::text_label("Margins:"));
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

                ui_kit::dialog_footer(ui, |ui| {
                    if ui_kit::primary_button(ui, &pal, Some(icons::CHECK), "Apply & Fit Page")
                        .clicked()
                    {
                        self.first_frame_fit = true;
                        self.show_page_setup_dialog = false;
                    }
                    if ui_kit::secondary_button(ui, &pal, None, "Close").clicked() {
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
            egui::Window::new(format!(
                "{}  Layout Guides (Grid, Columns & Margin Guides)",
                icons::MARGINS
            ))
            .id(egui::Id::new(
                "Layout Guides (Grid, Columns & Margin Guides)",
            ))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(340.0_f32)
            .show(ctx, |ui| {
                ui.label(ui_kit::text_label("Grid Guides:"));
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
                        UnitSystem::Centimeters => 0.05_f32,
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
                        self.doc.guides.column_gutter_pt = self.doc.unit_system.to_points(gut_v);
                        guide_changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    let max_gut = self.doc.unit_system.from_points(144.0_f32);
                    let gut_spd = match self.doc.unit_system {
                        UnitSystem::Inches => 0.05_f32,
                        UnitSystem::Millimeters => 0.5_f32,
                        UnitSystem::Centimeters => 0.05_f32,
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
                if ui_kit::secondary_button(
                    ui,
                    &pal,
                    Some(icons::MAGIC),
                    "Convert to Draggable Ruler Guidelines",
                )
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
                if ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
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
                egui::Window::new(format!("{}  Save Changes Before Closing?", icons::WARNING))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                .default_width(400.0_f32)
                // Start at the content height instead of egui's 420pt default; otherwise the
                // short tab-close prompt keeps a large blank strip above its buttons.
                .default_height(0.0_f32)
                .show(ctx, |ui| {
                    ui.add_space(SPACE_2);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(icons::WARNING).size(28.0_f32).color(pal.warning));
                        ui.add_space(SPACE_2);
                        ui.vertical(|ui| {
                            let fname = if self.doc.title.is_empty() { "Untitled Document" } else { &self.doc.title };
                            ui.label(ui_kit::text_title(format!("Save changes to '{}' before closing?", fname)));
                            ui.add_space(SPACE_1);
                            ui.label(ui_kit::text_muted(&pal, "Unsaved edits in this tab will be lost if you close without saving."));
                        });
                    });
                    ui_kit::dialog_footer(ui, |ui| {
                        if ui_kit::primary_button(ui, &pal, Some(icons::SAVE), "Save").clicked() {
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
                        if ui_kit::danger_button(ui, &pal, Some(icons::CLOSE), "Don't Save").clicked() {
                            self.pending_close_tab_idx = None;
                            // Only close the tab the prompt was actually created for.
                            if self.active_tab_idx == close_idx {
                                self.force_close_tab(close_idx);
                            }
                        }
                        if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
                            self.pending_close_tab_idx = None;
                        }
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
            egui::Window::new(format!("{}  Batch / ID Sheet Imposition", icons::SPREAD))
                .id(egui::Id::new("Batch / ID Sheet Imposition"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_pos(ui_kit::centered_window_pos(
                    ctx,
                    egui::vec2(390.0_f32, 380.0_f32),
                ))
                .default_width(390.0_f32)
                .show(ctx, |ui| {
                    let prev_unit = self.sheet_imposition_cfg.unit;
                    ui.horizontal(|ui| {
                        ui.label("Units:");
                        for u in [
                            SheetUnit::Inches,
                            SheetUnit::Millimeters,
                            SheetUnit::Centimeters,
                            SheetUnit::Points,
                        ] {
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
                            .add(egui::Button::new(format!("{}  Auto-Fit", icons::MAGIC)))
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
                        ui_kit::combo_box("sheet_impose_backdrop")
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
                    ui_kit::dialog_footer(ui, |ui| {
                        if ui_kit::primary_button(
                            ui,
                            &pal,
                            Some(icons::CHECK),
                            "Generate Sheet Tab",
                        )
                        .clicked()
                        {
                            self.show_sheet_imposition_dialog = false;
                            self.apply_sheet_imposition();
                        }
                        if ui_kit::secondary_button(ui, &pal, None, "Cancel").clicked() {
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
                "Save All"
            } else {
                "Save"
            };
            egui::Window::new(format!("{}  Save Changes Before Exiting?", icons::WARNING))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0_f32, 0.0_f32))
                .default_width(400.0_f32)
                // Start at the content height instead of egui's 420pt default; otherwise the
                // short confirmation dialog keeps a large blank strip above its buttons.
                .default_height(0.0_f32)
                .show(ctx, |ui| {
                    ui.add_space(SPACE_2);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(icons::WARNING).size(28.0_f32).color(pal.warning));
                        ui.add_space(SPACE_2);
                        ui.vertical(|ui| {
                            let prompt = if dirty_tabs_count > 1 {
                                format!("You have {} unsaved tabs (including '{}'). Save all before exiting?", dirty_tabs_count, fname_owned)
                            } else {
                                format!("Do you want to save changes to '{}'?", fname_owned)
                            };
                            ui.label(ui_kit::text_title(prompt));
                            ui.add_space(SPACE_1);
                            ui.label(ui_kit::text_muted(&pal, "Your recent layout edits, element modifications, or page additions will be permanently lost if you exit without saving."));
                        });
                    });
                    ui_kit::dialog_footer(ui, |ui| {
                        if ui_kit::primary_button(ui, &pal, Some(icons::SAVE), save_label).on_hover_text("Save every dirty tab, then exit").clicked() {
                            if self.save_all_tabs_for_exit() {
                                self.clear_autosave();
                                self.show_exit_confirmation_dialog = false;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            } else {
                                self.notify("Exit paused — the current tab's save was canceled or failed");
                            }
                        }
                        if ui_kit::danger_button(ui, &pal, Some(icons::CLOSE), "Don't Save").on_hover_text("Exit and discard unsaved modifications").clicked() {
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
                        if ui_kit::secondary_button(ui, &pal, None, "Cancel").on_hover_text("Return to document").clicked() {
                            self.show_exit_confirmation_dialog = false;
                        }
                    });
                });
            if self.show_exit_confirmation_dialog {
                // Let the window settle to its content height on the next frame.
                ctx.request_repaint();
            }
            if !open {
                self.show_exit_confirmation_dialog = false;
            }
        }

        // ====================================================================
        // INTERACTION & SNAPPING MANAGER
        // ====================================================================
        if self.show_snap_manager {
            let mut open = true;
            let mut changed = false;
            let settings = &mut self.studio_settings;
            egui::Window::new(format!("{}  Interaction & Snapping", icons::SETTINGS))
                .id(egui::Id::new("Oxide Interaction and Snapping Manager"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(360.0_f32)
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new("Selection").font(semibold_font(12.5_f32)));
                    changed |= ui
                        .checkbox(
                            &mut settings.auto_select_inside_groups,
                            "Auto-select objects inside groups",
                        )
                        .on_hover_text(
                            "When on, a plain click on a grouped object selects that member for property editing. Off: the group is selected; Ctrl+click picks the member. Dragging a member still moves the whole group.",
                        )
                        .changed();
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Alt+click cycles through overlapping objects under the pointer. Ctrl+click picks a group member. Shift+click keeps group multi-select.",
                    ));
                    ui.add_space(6.0_f32);
                    ui.separator();
                    ui.label(egui::RichText::new("Snap candidates").font(semibold_font(12.5_f32)));
                    changed |= ui
                        .checkbox(&mut settings.magnetic_snapping, "Magnetic snapping (master)")
                        .changed();
                    ui.add_enabled_ui(settings.magnetic_snapping, |ui| {
                        changed |= ui
                            .checkbox(&mut settings.snap_to_page_edges, "Page edges")
                            .changed();
                        changed |= ui
                            .checkbox(&mut settings.snap_to_page_centers, "Page centres")
                            .changed();
                        changed |= ui
                            .checkbox(&mut settings.snap_to_margins, "Margins")
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut settings.snap_to_column_guides,
                                "Column & row layout guides",
                            )
                            .changed();
                        changed |= ui
                            .checkbox(&mut settings.snap_to_guides, "Ruler guides")
                            .changed();
                        changed |= ui
                            .checkbox(&mut settings.snap_to_grid, "Alignment grid")
                            .changed();
                        changed |= ui
                            .checkbox(&mut settings.snap_to_object_edges, "Object edges")
                            .changed();
                        changed |= ui
                            .checkbox(&mut settings.snap_to_object_centers, "Object centres")
                            .changed();
                        changed |= ui_kit::labeled_slider(
                            ui,
                            "Threshold (screen px)",
                            egui::Slider::new(&mut settings.snap_threshold_px, 2.0_f32..=24.0_f32),
                        )
                            .on_hover_text(
                                "How close the pointer must be before a candidate snaps, measured in screen pixels; zooming out widens the document-space threshold.",
                            )
                            .changed();
                    });
                    ui.add_space(4.0_f32);
                    if ui_kit::secondary_button(ui, &pal, None, "Reset snapping & selection")
                        .on_hover_text("Restore the default snap candidates and group selection behavior")
                        .clicked()
                    {
                        let defaults = StudioSettings::default();
                        settings.magnetic_snapping = defaults.magnetic_snapping;
                        settings.snap_to_page_edges = defaults.snap_to_page_edges;
                        settings.snap_to_page_centers = defaults.snap_to_page_centers;
                        settings.snap_to_margins = defaults.snap_to_margins;
                        settings.snap_to_column_guides = defaults.snap_to_column_guides;
                        settings.snap_to_guides = defaults.snap_to_guides;
                        settings.snap_to_grid = defaults.snap_to_grid;
                        settings.snap_to_object_edges = defaults.snap_to_object_edges;
                        settings.snap_to_object_centers = defaults.snap_to_object_centers;
                        settings.snap_threshold_px = defaults.snap_threshold_px;
                        settings.auto_select_inside_groups = defaults.auto_select_inside_groups;
                        changed = true;
                    }
                });
            if changed {
                self.studio_settings.save();
            }
            if !open {
                self.show_snap_manager = false;
            }
        }

        // ====================================================================
        // NAVIGATION / OUTLINE WINDOW
        // ====================================================================
        if self.show_navigation_window {
            let mut open = true;
            let mut jump: Option<(usize, ElementId)> = None;
            let headings = navigation_headings(&self.doc);
            egui::Window::new(format!("{}  Navigation", icons::SEARCH))
                .id(egui::Id::new("Oxide Navigation Window"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(340.0_f32)
                .default_height(420.0_f32)
                .show(ctx, |ui| {
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Headings come from paragraph styles (Heading 1–6, Title, Subtitle) and bold large text. Click one to jump to its page and frame.",
                    ));
                    ui.separator();
                    if headings.is_empty() {
                        ui.label("No headings found yet. Apply a named Heading paragraph style (or use Text → Heading / Artistic Text) to build the outline.");
                    } else {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (page, id, level, label) in &headings {
                                    let indent = (*level as f32) * 12.0_f32;
                                    ui.horizontal(|ui| {
                                        ui.add_space(indent);
                                        let selected = self.doc.active_page_idx == *page
                                            && self.selected_id == Some(*id);
                                        let text = format!("P{}  {}", page + 1, label);
                                        if ui.selectable_label(selected, text).clicked() {
                                            jump = Some((*page, *id));
                                        }
                                    });
                                }
                            });
                    }
                });
            if let Some((page_idx, id)) = jump {
                if page_idx < self.doc.pages.len() {
                    self.doc.active_page_idx = page_idx;
                    self.doc.editing_master_page = false;
                    self.selected_page_indices.clear();
                    self.selected_page_indices.insert(page_idx);
                    self.page_selection_anchor = Some(page_idx);
                    self.scroll_to_page_idx = Some(page_idx);
                    self.clear_transient_modes();
                    self.select_single(Some(id));
                    self.editing_text_id = None;
                    self.editing_table_cell = None;
                    let name = self
                        .doc
                        .pages
                        .get(page_idx)
                        .and_then(|p| p.elements.get(&id))
                        .map(|e| e.name.clone())
                        .unwrap_or_else(|| "Heading".to_string());
                    self.notify(format!("Jumped to '{}' on page {}", name, page_idx + 1));
                }
            }
            if !open {
                self.show_navigation_window = false;
            }
        }

        // ====================================================================
        // DOCUMENT STATISTICS
        // ====================================================================
        if self.show_document_stats {
            let mut open = true;
            let stats = document_statistics(&self.doc);
            egui::Window::new(format!("{}  Document Statistics", icons::INFO))
                .id(egui::Id::new("Oxide Document Statistics"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .default_width(320.0_f32)
                .show(ctx, |ui| {
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Counts cover normal pages (not master-page items); tokens count as text.",
                    ));
                    ui.separator();
                    egui::Grid::new("doc_stats_grid")
                        .num_columns(2)
                        .spacing([20.0_f32, 6.0_f32])
                        .show(ui, |ui| {
                            let rows = [
                                ("Pages", stats.pages),
                                ("Text frames", stats.text_frames),
                                ("Tables", stats.tables),
                                ("Pictures", stats.pictures),
                                ("Shapes", stats.shapes),
                                ("Words", stats.words),
                                ("Characters (with spaces)", stats.characters),
                                ("Characters (no spaces)", stats.characters_no_spaces),
                            ];
                            for (label, value) in rows {
                                ui.label(label);
                                ui.label(egui::RichText::new(value.to_string()).strong());
                                ui.end_row();
                            }
                        });
                });
            if !open {
                self.show_document_stats = false;
            }
        }

        // ====================================================================
        // WORD DOCX IMPORT REPORT
        // ====================================================================
        if self.show_docx_import_report {
            let mut open = true;
            let mut close_requested = false;
            let summary = &self.docx_import_summary;
            let warnings = &self.docx_import_warnings;
            egui::Window::new(format!("{}  Word Import Report", icons::INFO))
                .id(egui::Id::new("Oxide DOCX Import Report"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(560.0_f32)
                .default_height(380.0_f32)
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new(summary).strong());
                    ui.add_space(4.0_f32);
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "The document is editable. Items below were approximated, flattened or skipped; check them before publishing.",
                    ));
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(260.0_f32)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for warning in warnings {
                                ui.label(format!("• {}", warning));
                            }
                        });
                    ui.add_space(4.0_f32);
                    if ui_kit::secondary_button(ui, &pal, None, "Close").clicked() {
                        close_requested = true;
                    }
                });
            if close_requested || !open {
                self.show_docx_import_report = false;
            }
        }

        // ====================================================================
        // UNDO / REDO HISTORY WINDOW
        // ====================================================================
        if self.show_history_window {
            let mut open = true;
            let mut restore_past: Option<usize> = None;
            let mut restore_future: Option<usize> = None;
            let past: Vec<String> = self.undo_stack.iter().map(history_state_summary).collect();
            let current = history_state_summary(&self.doc);
            let future: Vec<String> = self
                .redo_stack
                .iter()
                .rev()
                .map(history_state_summary)
                .collect();
            egui::Window::new(format!("{}  History", icons::CLOCK))
                .id(egui::Id::new("Oxide History Window"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(380.0_f32)
                .default_height(440.0_f32)
                .show(ctx, |ui| {
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Undo snapshots for this tab (newest last). Jumping uses the normal undo/redo path; action names are not stored. Up to 40 states are kept.",
                    ));
                    ui.separator();
                    if past.is_empty() && future.is_empty() {
                        ui.label("No undo history yet. Edit something to create the first snapshot.");
                    } else {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .max_height(340.0_f32)
                            .show(ui, |ui| {
                                if !past.is_empty() {
                                    ui.label(egui::RichText::new("Earlier states").strong());
                                    for (index, summary) in past.iter().enumerate() {
                                        if ui
                                            .selectable_label(
                                                false,
                                                format!("State {} — {}", index + 1, summary),
                                            )
                                            .clicked()
                                        {
                                            restore_past = Some(index);
                                        }
                                    }
                                }
                                ui.add_space(4.0_f32);
                                ui.label(
                                    egui::RichText::new(format!("Current — {}", current))
                                        .strong()
                                        .color(pal.accent),
                                );
                                if !future.is_empty() {
                                    ui.add_space(4.0_f32);
                                    ui.label(egui::RichText::new("Later states").strong());
                                    for (offset, summary) in future.iter().enumerate() {
                                        if ui
                                            .selectable_label(
                                                false,
                                                format!("Redo {} — {}", offset + 1, summary),
                                            )
                                            .clicked()
                                        {
                                            restore_future = Some(offset);
                                        }
                                    }
                                }
                            });
                    }
                });
            if let Some(index) = restore_past {
                self.restore_history_past(index);
            }
            if let Some(offset) = restore_future {
                self.restore_history_future(offset);
            }
            if !open {
                self.show_history_window = false;
            }
        }

        // ====================================================================
        // STYLE MANAGER (NON-MODAL PARAGRAPH STYLE EDITOR)
        // ====================================================================
        if self.show_style_manager {
            self.style_manager_sync_editor();
            let mut open = true;
            let mut select_style: Option<u64> = None;
            let mut action: Option<StyleManagerAction> = None;
            let selected_id = self.style_manager_selected_id;
            let style_usages = self.doc.text_style_usages();
            let mut style_rows: Vec<(u64, String, TextStyleUsage)> =
                Vec::with_capacity(self.doc.text_styles.len());
            for style in &self.doc.text_styles {
                let usage = style_usages.get(&style.id).copied().unwrap_or_default();
                style_rows.push((style.id, style.name.clone(), usage));
            }
            let base_candidates = selected_id
                .map(|id| self.doc.text_style_base_candidates(id))
                .unwrap_or_default();
            let next_candidates: Vec<(u64, String)> = selected_id
                .map(|id| self.doc.text_style_next_style_candidates(id))
                .unwrap_or_default();
            let font_families = self.system_font_list.clone();
            egui::Window::new(format!("{}  Style Manager", icons::SWATCHES))
                .id(egui::Id::new("Oxide Style Manager"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(700.0_f32)
                .default_height(560.0_f32)
                .show(ctx, |ui| {
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Named paragraph styles. Edits (including Based on and Next style) are staged in this window and applied only when you click Rename or Apply Changes; the definition, inheritance and every linked frame update in one undo step. Next style is used by Insert Next-Style Paragraph to create a new independent frame after a story; it is a style-definition property (not a TextStyle field and not inherited through Based on), and this app has no paragraph-by-paragraph styles. Keep/tabs controls are not part of this window. Character styles have their own Character Style Manager (Character Styles inspector or View menu).",
                    ));
                    ui.separator();
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(230.0_f32);
                            ui.label(egui::RichText::new("Paragraph styles").strong());
                            ui.add_space(SPACE_1);
                            egui::ScrollArea::vertical()
                                .id_source("style_manager_list_scroll")
                                .auto_shrink([false, false])
                                .max_width(230.0_f32)
                                .max_height(430.0_f32)
                                .show(ui, |ui| {
                                    if style_rows.is_empty() {
                                        ui.label(ui_kit::text_muted(
                                            &pal,
                                            "No paragraph styles yet. Format a text frame in the Paragraph Styles inspector and choose Save Current to create one.",
                                        ));
                                    } else {
                                        for (id, name, usage) in &style_rows {
                                            let selected = selected_id == Some(*id);
                                            let usage_text = style_usage_label(*usage);
                                            let label = format!(
                                                "{}  ·  {}",
                                                truncate_for_toolbar(name, 22),
                                                usage_text
                                            );
                                            if ui
                                                .selectable_label(selected, label)
                                                .on_hover_text(format!(
                                                    "{}\n{}",
                                                    name, usage_text
                                                ))
                                                .clicked()
                                            {
                                                select_style = Some(*id);
                                            }
                                        }
                                    }
                                });
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            ui.set_width(420.0_f32);
                            if let Some(id) = selected_id {
                                let staged_dirty = self.style_manager_name_buffer
                                    != self.style_manager_base_name
                                    || self.style_manager_style
                                        != self.style_manager_base_style
                                    || self.style_manager_based_on
                                        != self.style_manager_base_based_on
                                    || self.style_manager_next_style
                                        != self.style_manager_base_next_style;
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_label("Name:"));
                                    let name_response = ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.style_manager_name_buffer,
                                        )
                                        .hint_text("Paragraph style name")
                                        .desired_width(210.0_f32),
                                    );
                                    let enter_rename = name_response.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if enter_rename {
                                        action = Some(StyleManagerAction::Rename);
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::SAVE),
                                        "Rename",
                                    )
                                    .on_hover_text(format!(
                                        "Rename style {id}; it keeps its id and all linked frames"
                                    ))
                                    .clicked()
                                    {
                                        action = Some(StyleManagerAction::Rename);
                                    }
                                });
                                if staged_dirty {
                                    ui.label(ui_kit::text_accent(
                                        &pal,
                                        "Staged changes — click Rename for the name and Apply Changes for the style/based-on/next style.",
                                    ));
                                } else {
                                    ui.label(ui_kit::text_muted(&pal, "No staged changes."));
                                }
                                ui.add_space(SPACE_1);
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_label("Based on:"));
                                    let selected_parent = self
                                        .style_manager_based_on
                                        .map(|parent_id| {
                                            self.doc
                                                .text_style_by_id(parent_id)
                                                .map(|parent| parent.name.clone())
                                                .unwrap_or_else(|| {
                                                    "Missing parent (apply to detach)".to_string()
                                                })
                                        })
                                        .unwrap_or_else(|| "None (standalone)".to_string());
                                    let based_on_buffer = &mut self.style_manager_based_on;
                                    ui_kit::combo_box("style_manager_based_on_cb")
                                        .selected_text(selected_parent)
                                        .width(210.0_f32)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                based_on_buffer,
                                                None,
                                                "None (standalone)",
                                            );
                                            for (candidate_id, candidate_name) in &base_candidates
                                            {
                                                ui.selectable_value(
                                                    based_on_buffer,
                                                    Some(*candidate_id),
                                                    candidate_name,
                                                );
                                            }
                                        });
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        "Staged; click Apply Changes",
                                    ));
                                });
                                if let Some(parent_id) = self.style_manager_based_on {
                                    if let Some(parent) = self.doc.text_style_by_id(parent_id) {
                                        let overrides = TextStyleOverrides::overrides_from(
                                            &parent.style,
                                            &self.style_manager_style,
                                        );
                                        let summary = if overrides.any() {
                                            format!(
                                                "Inherits from \"{}\"; {} field override(s).",
                                                parent.name,
                                                overrides.count()
                                            )
                                        } else {
                                            format!(
                                                "Inherits every field from \"{}\" (no overrides).",
                                                parent.name
                                            )
                                        };
                                        ui.label(ui_kit::text_muted(&pal, &summary));
                                    } else {
                                        ui.label(ui_kit::text_muted(
                                            &pal,
                                            "Based-on parent is missing; Apply Changes will detach it.",
                                        ));
                                    }
                                } else {
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        "Standalone style (no based-on parent).",
                                    ));
                                }
                                ui.add_space(SPACE_1);
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_label("Next style:"));
                                    let selected_next = match self.style_manager_next_style {
                                        Some(next_id) => self
                                            .doc
                                            .text_style_by_id(next_id)
                                            .map(|style| style.name.clone())
                                            .unwrap_or_else(|| {
                                                "Missing next style (apply to clear)".to_string()
                                            }),
                                        None => "None (same style)".to_string(),
                                    };
                                    let next_buffer = &mut self.style_manager_next_style;
                                    ui_kit::combo_box("style_manager_next_style_cb")
                                        .selected_text(selected_next)
                                        .width(210.0_f32)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                next_buffer,
                                                None,
                                                "None (same style)",
                                            );
                                            for (candidate_id, candidate_name) in &next_candidates {
                                                ui.selectable_value(
                                                    next_buffer,
                                                    Some(*candidate_id),
                                                    candidate_name,
                                                );
                                            }
                                        });
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        "Staged; click Apply Changes",
                                    ));
                                });
                                ui.label(ui_kit::text_muted(
                                    &pal,
                                    "Next style is a style-definition property for Insert Next-Style Paragraph (new independent frame after the story), not a TextStyle override. None (or a missing style) reuses this style; a style may point to itself. It is not inherited through Based on.",
                                ));
                                ui.add_space(SPACE_1);
                                let style = &mut self.style_manager_style;
                                egui::ScrollArea::vertical()
                                    .id_source("style_manager_editor_scroll")
                                    .auto_shrink([false, false])
                                    .max_height(360.0_f32)
                                    .show(ui, |ui| {
                                        ui_kit::combo_box("style_manager_font_cb")
                                            .selected_text(&style.font_family)
                                            .width(200.0_f32)
                                            .show_ui(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        egui::RichText::new(icons::SEARCH)
                                                            .color(pal.text_muted),
                                                    );
                                                    ui.text_edit_singleline(
                                                        &mut self.font_search_query,
                                                    );
                                                });
                                                ui.separator();
                                                let q = self.font_search_query.to_lowercase();
                                                egui::ScrollArea::vertical()
                                                    .max_height(200.0_f32)
                                                    .show(ui, |ui| {
                                                        for family in &font_families {
                                                            if q.is_empty()
                                                                || family
                                                                    .to_lowercase()
                                                                    .contains(&q)
                                                            {
                                                                ui.selectable_value(
                                                                    &mut style.font_family,
                                                                    family.clone(),
                                                                    family,
                                                                );
                                                            }
                                                        }
                                                    });
                                            });
                                        ui.horizontal(|ui| {
                                            ui.label(ui_kit::text_label("Font size:"));
                                            ui.add(
                                                egui::DragValue::new(&mut style.font_size)
                                                    .speed(0.5_f32)
                                                    // Match the document's TextStyle bounds so simply
                                                    // viewing/keeping a valid size never clamps it.
                                                    .clamp_range(1.0_f32..=2000.0_f32)
                                                    .suffix(" pt"),
                                            );
                                            let mut color =
                                                egui::Color32::from_rgba_premultiplied(
                                                    style.color[0],
                                                    style.color[1],
                                                    style.color[2],
                                                    style.color[3],
                                                );
                                            if egui::color_picker::color_edit_button_srgba(
                                                ui,
                                                &mut color,
                                                egui::color_picker::Alpha::Opaque,
                                            )
                                            .on_hover_text("Text color")
                                            .changed()
                                            {
                                                style.color = [
                                                    color.r(),
                                                    color.g(),
                                                    color.b(),
                                                    color.a(),
                                                ];
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let bold = style.bold;
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_BOLD,
                                                "Bold",
                                                bold,
                                            ) {
                                                style.bold = !bold;
                                            }
                                            let italic = style.italic;
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_ITALIC,
                                                "Italic",
                                                italic,
                                            ) {
                                                style.italic = !italic;
                                            }
                                            let underline = style.underline;
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_UNDERLINE,
                                                "Underline",
                                                underline,
                                            ) {
                                                style.underline = !underline;
                                            }
                                            let strikethrough = style.strikethrough;
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_STRIKETHROUGH,
                                                "Strikethrough",
                                                strikethrough,
                                            ) {
                                                style.strikethrough = !strikethrough;
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(ui_kit::text_label("Line height:"));
                                            ui.add(
                                                egui::DragValue::new(
                                                    &mut style.line_height_factor,
                                                )
                                                .speed(0.05_f32)
                                                .clamp_range(0.5_f32..=5.0_f32),
                                            );
                                            ui.label(ui_kit::text_muted(
                                                &pal,
                                                "Multiple of font size",
                                            ));
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(ui_kit::text_label("Space before:"));
                                            ui.add(
                                                egui::DragValue::new(&mut style.space_before_pt)
                                                    .speed(0.5_f32)
                                                    .clamp_range(
                                                        0.0_f32
                                                            ..=crate::model::MAX_TEXT_PARAGRAPH_SPACE_PT,
                                                    )
                                                    .suffix(" pt"),
                                            )
                                            .on_hover_text(
                                                "Gap before each paragraph, added between paragraphs and suppressed at the top of a frame/column and before the first paragraph",
                                            );
                                            ui.label(ui_kit::text_label("Space after:"));
                                            ui.add(
                                                egui::DragValue::new(&mut style.space_after_pt)
                                                    .speed(0.5_f32)
                                                    .clamp_range(
                                                        0.0_f32
                                                            ..=crate::model::MAX_TEXT_PARAGRAPH_SPACE_PT,
                                                    )
                                                    .suffix(" pt"),
                                            )
                                            .on_hover_text(
                                                "Gap after each paragraph, added between paragraphs and suppressed after the last paragraph",
                                            );
                                        });
                                        ui.checkbox(
                                            &mut style.auto_shrink_to_fit,
                                            "Fit text to frame (shrink font)",
                                        )
                                        .on_hover_text(
                                            "Automatically reduce the font size when the text overflows the frame",
                                        );
                                        ui.separator();
                                        ui.horizontal(|ui| {
                                            ui.label(ui_kit::text_label("H-Align:"));
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_LEFT,
                                                "Left",
                                                style.align == HorizontalAlign::Left,
                                            ) {
                                                style.align = HorizontalAlign::Left;
                                            }
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_CENTER,
                                                "Center",
                                                style.align == HorizontalAlign::Center,
                                            ) {
                                                style.align = HorizontalAlign::Center;
                                            }
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_RIGHT,
                                                "Right",
                                                style.align == HorizontalAlign::Right,
                                            ) {
                                                style.align = HorizontalAlign::Right;
                                            }
                                            if ui_kit::icon_button(
                                                ui,
                                                &pal,
                                                icons::TEXT_JUSTIFY,
                                                "Justified",
                                                style.align == HorizontalAlign::Justified,
                                            ) {
                                                style.align = HorizontalAlign::Justified;
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(ui_kit::text_label("Outline:"));
                                            ui.add(
                                                egui::DragValue::new(
                                                    &mut style.outline_width,
                                                )
                                                .speed(0.25_f32)
                                                .clamp_range(0.0_f32..=100.0_f32)
                                                .suffix(" pt"),
                                            );
                                            let mut outline =
                                                egui::Color32::from_rgba_premultiplied(
                                                    style.outline_color[0],
                                                    style.outline_color[1],
                                                    style.outline_color[2],
                                                    style.outline_color[3],
                                                );
                                            if egui::color_picker::color_edit_button_srgba(
                                                ui,
                                                &mut outline,
                                                egui::color_picker::Alpha::Opaque,
                                            )
                                            .on_hover_text("Text outline color")
                                            .changed()
                                            {
                                                style.outline_color = [
                                                    outline.r(),
                                                    outline.g(),
                                                    outline.b(),
                                                    outline.a(),
                                                ];
                                                if style.outline_width == 0.0_f32 {
                                                    style.outline_width = 1.5_f32;
                                                }
                                            }
                                        });
                                        let _ = ui_kit::section(
                                            ui,
                                            &pal,
                                            icons::LAYERS,
                                            "Text Drop Shadow",
                                            false,
                                            |ui| {
                                                ui.checkbox(
                                                    &mut style.shadow.enabled,
                                                    "Enable shadow",
                                                );
                                                if style.shadow.enabled {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Offset:");
                                                        ui.add(
                                                            egui::DragValue::new(
                                                                &mut style.shadow.offset_x,
                                                            )
                                                            .speed(0.5_f32)
                                                            .clamp_range(
                                                                -500.0_f32..=500.0_f32,
                                                            )
                                                            .prefix("X: "),
                                                        );
                                                        ui.add(
                                                            egui::DragValue::new(
                                                                &mut style.shadow.offset_y,
                                                            )
                                                            .speed(0.5_f32)
                                                            .clamp_range(
                                                                -500.0_f32..=500.0_f32,
                                                            )
                                                            .prefix("Y: "),
                                                        );
                                                    });
                                                    ui.horizontal(|ui| {
                                                        ui.label("Shadow color:");
                                                        let mut shadow_color =
                                                            egui::Color32::from_rgba_unmultiplied(
                                                                style.shadow.color[0],
                                                                style.shadow.color[1],
                                                                style.shadow.color[2],
                                                                style.shadow.color[3],
                                                            );
                                                        if egui::color_picker::color_edit_button_srgba(
                                                            ui,
                                                            &mut shadow_color,
                                                            egui::color_picker::Alpha::BlendOrAdditive,
                                                        )
                                                        .changed()
                                                        {
                                                            style.shadow.color = [
                                                                shadow_color.r(),
                                                                shadow_color.g(),
                                                                shadow_color.b(),
                                                                shadow_color.a(),
                                                            ];
                                                        }
                                                    });
                                                    ui.label(ui_kit::text_muted(
                                                        &pal,
                                                        "Shadow blur is not edited here; the stored blur value is preserved.",
                                                    ));
                                                }
                                            },
                                        );
                                    });
                                ui.add_space(SPACE_1);
                                ui.horizontal_wrapped(|ui| {
                                    if ui_kit::primary_button(
                                        ui,
                                        &pal,
                                        Some(icons::CHECK),
                                        "Apply Changes",
                                    )
                                    .on_hover_text(
                                        "Update this style definition and refresh every linked frame (one undo step)",
                                    )
                                    .clicked()
                                    {
                                        action = Some(StyleManagerAction::ApplyChanges);
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::COPY),
                                        "Duplicate",
                                    )
                                    .on_hover_text(
                                        "Create a copy under a unique \"Copy of ...\" name; existing frame links stay put",
                                    )
                                    .clicked()
                                    {
                                        action = Some(StyleManagerAction::Duplicate);
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::CHECK),
                                        "Apply to Selection",
                                    )
                                    .on_hover_text(
                                        "Apply this paragraph style to the selected text frame(s) and link them",
                                    )
                                    .clicked()
                                    {
                                        action = Some(StyleManagerAction::ApplyToSelection);
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::SWATCHES),
                                        "Update from Selection",
                                    )
                                    .on_hover_text(
                                        "Capture the primary selected text frame's typography into this style and refresh its linked frames (links unchanged)",
                                    )
                                    .clicked()
                                    {
                                        action = Some(StyleManagerAction::UpdateFromSelection);
                                    }
                                    if ui_kit::danger_button(
                                        ui,
                                        &pal,
                                        Some(icons::TRASH),
                                        "Delete",
                                    )
                                    .on_hover_text(
                                        "Delete this paragraph style; linked frames keep their current look. Undo restores the style.",
                                    )
                                    .clicked()
                                    {
                                        action = Some(StyleManagerAction::Delete);
                                    }
                                });
                                if !self.style_manager_status.is_empty() {
                                    ui.add_space(SPACE_1);
                                    ui.label(ui_kit::text_accent(
                                        &pal,
                                        self.style_manager_status.clone(),
                                    ));
                                }
                            } else {
                                ui.label(ui_kit::text_muted(
                                    &pal,
                                    "Select a paragraph style to edit it, or create one with Save Current in the Paragraph Styles inspector.",
                                ));
                                if !self.style_manager_status.is_empty() {
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        self.style_manager_status.clone(),
                                    ));
                                }
                            }
                        });
                    });
                });
            if let Some(id) = select_style {
                if self.style_manager_selected_id != Some(id) {
                    self.style_manager_selected_id = Some(id);
                    self.style_manager_load_editor();
                    self.style_manager_status.clear();
                }
            }
            if !open {
                self.show_style_manager = false;
            }
            if let Some(action) = action {
                self.run_style_manager_action(action);
            }
        }

        // ====================================================================
        // CHARACTER STYLE MANAGER (NON-MODAL CHARACTER STYLE EDITOR)
        // ====================================================================
        if self.show_character_style_manager {
            self.character_style_manager_sync_editor();
            let mut open = true;
            let mut select_style: Option<u64> = None;
            let mut action: Option<CharacterStyleManagerAction> = None;
            let selected_id = self.character_style_manager_selected_id;
            let usages = self.doc.character_style_usages();
            let style_rows: Vec<(u64, String, String, CharacterStyleUsage)> = self
                .doc
                .character_styles
                .iter()
                .map(|style| {
                    (
                        style.id,
                        style.name.clone(),
                        character_style_summary(&style.overrides),
                        usages.get(&style.id).copied().unwrap_or_default(),
                    )
                })
                .collect();
            let font_families = self.system_font_list.clone();
            let has_text_selection = self.text_edit_selection_available();
            egui::Window::new(format!("{}  Character Style Manager", icons::FADERS))
                .id(egui::Id::new("Oxide Character Style Manager"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(660.0_f32)
                .default_height(520.0_f32)
                .min_width(560.0_f32)
                .max_width(760.0_f32)
                .max_height(640.0_f32)
                .show(ctx, |ui| {
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Named character styles are partial overrides. Each field is tri-state: Inherit keeps None (uses the run's base style), On/Off sets Some. Edits are staged here and applied only when you click Rename or Apply Changes, each in one undo step. Runs reference styles by ID, so an edited definition affects every use; deleting a style clears its runs back to the base style.",
                    ));
                    ui.separator();
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(210.0_f32);
                            ui.label(egui::RichText::new("Character styles").strong());
                            ui.add_space(SPACE_1);
                            egui::ScrollArea::vertical()
                                .id_source("character_style_manager_list_scroll")
                                .auto_shrink([false, false])
                                .max_width(210.0_f32)
                                .max_height(400.0_f32)
                                .show(ui, |ui| {
                                    if style_rows.is_empty() {
                                        ui.label(ui_kit::text_muted(
                                            &pal,
                                            "No character styles yet. Select text and Capture Selection in the Character Styles inspector, or add starter styles.",
                                        ));
                                    } else {
                                        for (id, name, summary, usage) in &style_rows {
                                            let selected = selected_id == Some(*id);
                                            let usage_text = character_style_usage_label(*usage);
                                            let label = format!(
                                                "{}  ·  {}",
                                                truncate_for_toolbar(name, 16),
                                                truncate_for_toolbar(&usage_text, 22)
                                            );
                                            if ui
                                                .selectable_label(selected, label)
                                                .on_hover_text(format!(
                                                    "{}\n{}\n{}",
                                                    name, summary, usage_text
                                                ))
                                                .clicked()
                                            {
                                                select_style = Some(*id);
                                            }
                                        }
                                    }
                                });
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            ui.set_width(370.0_f32);
                            if let Some(id) = selected_id {
                                let staged_dirty = self.character_style_manager_name_buffer
                                    != self.character_style_manager_base_name
                                    || self.character_style_manager_overrides
                                        != self.character_style_manager_base_overrides;
                                ui.horizontal(|ui| {
                                    ui.label(ui_kit::text_label("Name:"));
                                    let name_response = ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.character_style_manager_name_buffer,
                                        )
                                        .hint_text("Character style name")
                                        .desired_width(170.0_f32),
                                    );
                                    let enter_rename = name_response.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if enter_rename {
                                        action = Some(CharacterStyleManagerAction::Rename);
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::SAVE),
                                        "Rename",
                                    )
                                    .on_hover_text(format!(
                                        "Rename style {id}; it keeps its id and all inline runs"
                                    ))
                                    .clicked()
                                    {
                                        action = Some(CharacterStyleManagerAction::Rename);
                                    }
                                });
                                if staged_dirty {
                                    ui.label(ui_kit::text_accent(
                                        &pal,
                                        "Staged changes — click Rename for the name and Apply Changes for the overrides.",
                                    ));
                                } else {
                                    ui.label(ui_kit::text_muted(&pal, "No staged changes."));
                                }
                                ui.add_space(SPACE_1);
                                let usage = usages.get(&id).copied().unwrap_or_default();
                                let stored_summary = self
                                    .doc
                                    .character_style_by_id(id)
                                    .map(|style| character_style_summary(&style.overrides))
                                    .unwrap_or_default();
                                ui.label(ui_kit::text_muted(
                                    &pal,
                                    format!(
                                        "Stored: {} · {}",
                                        character_style_usage_label(usage),
                                        stored_summary
                                    ),
                                ));
                                ui.add_space(SPACE_1);
                                let overrides = &mut self.character_style_manager_overrides;
                                egui::ScrollArea::vertical()
                                    .id_source("character_style_manager_editor_scroll")
                                    .auto_shrink([false, false])
                                    .max_width(370.0_f32)
                                    .max_height(280.0_f32)
                                    .show(ui, |ui| {
                                        ui.label(egui::RichText::new("Override fields").strong());
                                        ui.horizontal(|ui| {
                                            let mut enabled = overrides.font_family.is_some();
                                            if ui
                                                .checkbox(&mut enabled, "Font family")
                                                .on_hover_text(
                                                    "Override the font family; unchecked inherits it from the base style",
                                                )
                                                .changed()
                                            {
                                                if enabled {
                                                    if overrides.font_family.is_none() {
                                                        overrides.font_family = Some(
                                                            font_families
                                                                .first()
                                                                .cloned()
                                                                .unwrap_or_else(|| {
                                                                    "Segoe UI".to_string()
                                                                }),
                                                        );
                                                    }
                                                } else {
                                                    overrides.font_family = None;
                                                }
                                            }
                                            if let Some(family) = &mut overrides.font_family {
                                                ui_kit::combo_box(
                                                    "character_style_manager_font_cb",
                                                )
                                                .selected_text(family.clone())
                                                .width(180.0_f32)
                                                .show_ui(ui, |ui| {
                                                    egui::ScrollArea::vertical()
                                                        .max_height(200.0_f32)
                                                        .show(ui, |ui| {
                                                            for installed in &font_families {
                                                                ui.selectable_value(
                                                                    family,
                                                                    installed.clone(),
                                                                    installed,
                                                                );
                                                            }
                                                        });
                                                });
                                            } else {
                                                ui.label(ui_kit::text_muted(&pal, "Inherit"));
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let mut enabled = overrides.font_size.is_some();
                                            if ui
                                                .checkbox(&mut enabled, "Font size")
                                                .on_hover_text(
                                                    "Override the font size; unchecked inherits it from the base style",
                                                )
                                                .changed()
                                            {
                                                if enabled {
                                                    if overrides.font_size.is_none() {
                                                        overrides.font_size = Some(12.0_f32);
                                                    }
                                                } else {
                                                    overrides.font_size = None;
                                                }
                                            }
                                            if let Some(size) = &mut overrides.font_size {
                                                ui.add(
                                                    egui::DragValue::new(size)
                                                        .speed(0.5_f32)
                                                        .clamp_range(1.0_f32..=2000.0_f32)
                                                        .suffix(" pt"),
                                                );
                                            } else {
                                                ui.label(ui_kit::text_muted(&pal, "Inherit"));
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let mut enabled = overrides.font_scale.is_some();
                                            if ui
                                                .checkbox(&mut enabled, "Font scale")
                                                .on_hover_text(
                                                    "Multiply the effective font size; useful for superscript/subscript and optical sizing",
                                                )
                                                .changed()
                                            {
                                                if enabled {
                                                    if overrides.font_scale.is_none() {
                                                        overrides.font_scale = Some(1.0_f32);
                                                    }
                                                } else {
                                                    overrides.font_scale = None;
                                                }
                                            }
                                            if let Some(scale) = &mut overrides.font_scale {
                                                ui.add(
                                                    egui::DragValue::new(scale)
                                                        .speed(0.05_f32)
                                                        .clamp_range(0.1_f32..=10.0_f32)
                                                        .suffix("x"),
                                                );
                                            } else {
                                                ui.label(ui_kit::text_muted(&pal, "Inherit"));
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let mut enabled = overrides.tracking_pt.is_some();
                                            if ui
                                                .checkbox(&mut enabled, "Tracking")
                                                .on_hover_text(
                                                    "Override character tracking; unchecked inherits from the base style",
                                                )
                                                .changed()
                                            {
                                                if enabled {
                                                    if overrides.tracking_pt.is_none() {
                                                        overrides.tracking_pt = Some(0.0_f32);
                                                    }
                                                } else {
                                                    overrides.tracking_pt = None;
                                                }
                                            }
                                            if let Some(tracking) = &mut overrides.tracking_pt {
                                                ui.add(
                                                    egui::DragValue::new(tracking)
                                                        .speed(0.1_f32)
                                                        .clamp_range(-20.0_f32..=100.0_f32)
                                                        .suffix(" pt"),
                                                );
                                            } else {
                                                ui.label(ui_kit::text_muted(&pal, "Inherit"));
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let mut enabled =
                                                overrides.word_spacing_pt.is_some();
                                            if ui
                                                .checkbox(&mut enabled, "Word spacing")
                                                .on_hover_text(
                                                    "Override word spacing; unchecked inherits from the base style",
                                                )
                                                .changed()
                                            {
                                                if enabled {
                                                    if overrides.word_spacing_pt.is_none() {
                                                        overrides.word_spacing_pt =
                                                            Some(0.0_f32);
                                                    }
                                                } else {
                                                    overrides.word_spacing_pt = None;
                                                }
                                            }
                                            if let Some(spacing) = &mut overrides.word_spacing_pt {
                                                ui.add(
                                                    egui::DragValue::new(spacing)
                                                        .speed(0.1_f32)
                                                        .clamp_range(-20.0_f32..=100.0_f32)
                                                        .suffix(" pt"),
                                                );
                                            } else {
                                                ui.label(ui_kit::text_muted(&pal, "Inherit"));
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let mut enabled =
                                                overrides.baseline_shift_pt.is_some();
                                            if ui
                                                .checkbox(&mut enabled, "Baseline shift")
                                                .on_hover_text(
                                                    "Override baseline shift; unchecked inherits from the base style",
                                                )
                                                .changed()
                                            {
                                                if enabled {
                                                    if overrides.baseline_shift_pt.is_none() {
                                                        overrides.baseline_shift_pt =
                                                            Some(0.0_f32);
                                                    }
                                                } else {
                                                    overrides.baseline_shift_pt = None;
                                                }
                                            }
                                            if let Some(shift) = &mut overrides.baseline_shift_pt {
                                                ui.add(
                                                    egui::DragValue::new(shift)
                                                        .speed(0.25_f32)
                                                        .clamp_range(-200.0_f32..=200.0_f32)
                                                        .suffix(" pt"),
                                                );
                                            } else {
                                                ui.label(ui_kit::text_muted(&pal, "Inherit"));
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            let mut enabled = overrides.color.is_some();
                                            if ui
                                                .checkbox(&mut enabled, "Text color")
                                                .on_hover_text(
                                                    "Override the text color; unchecked inherits it from the base style",
                                                )
                                                .changed()
                                            {
                                                if enabled {
                                                    if overrides.color.is_none() {
                                                        overrides.color = Some([0, 0, 0, 255]);
                                                    }
                                                } else {
                                                    overrides.color = None;
                                                }
                                            }
                                            if let Some(rgba) = &mut overrides.color {
                                                let mut color =
                                                    egui::Color32::from_rgba_premultiplied(
                                                        rgba[0], rgba[1], rgba[2], rgba[3],
                                                    );
                                                if egui::color_picker::color_edit_button_srgba(
                                                    ui,
                                                    &mut color,
                                                    egui::color_picker::Alpha::Opaque,
                                                )
                                                .on_hover_text("Override text color")
                                                .changed()
                                                {
                                                    *rgba = [
                                                        color.r(),
                                                        color.g(),
                                                        color.b(),
                                                        color.a(),
                                                    ];
                                                }
                                            } else {
                                                ui.label(ui_kit::text_muted(&pal, "Inherit"));
                                            }
                                        });
                                        for (label, value) in [
                                            ("Bold:", &mut overrides.bold),
                                            ("Italic:", &mut overrides.italic),
                                            ("Underline:", &mut overrides.underline),
                                            ("Strikethrough:", &mut overrides.strikethrough),
                                        ] {
                                            ui.horizontal(|ui| {
                                                ui.label(ui_kit::text_label(label));
                                                tri_state_bool_control(ui, value);
                                            });
                                        }
                                        ui.label(ui_kit::text_muted(
                                            &pal,
                                            "Inherit = no override; On/Off = explicit Some(true)/Some(false). Unchecking a field clears it back to Inherit.",
                                        ));
                                    });
                                ui.add_space(SPACE_1);
                                ui.horizontal_wrapped(|ui| {
                                    if ui_kit::primary_button(
                                        ui,
                                        &pal,
                                        Some(icons::CHECK),
                                        "Apply Changes",
                                    )
                                    .on_hover_text(
                                        "Update this character style's overrides; every run using it updates in one undo step",
                                    )
                                    .clicked()
                                    {
                                        action = Some(CharacterStyleManagerAction::ApplyChanges);
                                    }
                                    if ui_kit::secondary_button(
                                        ui,
                                        &pal,
                                        Some(icons::COPY),
                                        "Duplicate",
                                    )
                                    .on_hover_text(
                                        "Create a copy under a unique \"Copy of ...\" name; existing runs stay on the original style",
                                    )
                                    .clicked()
                                    {
                                        action = Some(CharacterStyleManagerAction::Duplicate);
                                    }
                                    ui.add_enabled_ui(has_text_selection, |ui| {
                                        if ui_kit::secondary_button(
                                            ui,
                                            &pal,
                                            Some(icons::CHECK),
                                            "Apply to Selection",
                                        )
                                        .on_hover_text(
                                            "Apply this character style to the text selected in the active text frame",
                                        )
                                        .clicked()
                                        {
                                            action =
                                                Some(CharacterStyleManagerAction::ApplyToSelection);
                                        }
                                    });
                                    if ui_kit::danger_button(
                                        ui,
                                        &pal,
                                        Some(icons::TRASH),
                                        "Delete",
                                    )
                                    .on_hover_text(
                                        "Delete this character style; its runs fall back to their base style. Undo restores the style.",
                                    )
                                    .clicked()
                                    {
                                        action = Some(CharacterStyleManagerAction::Delete);
                                    }
                                });
                                if !has_text_selection {
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        "Select text in a frame to enable Apply to Selection.",
                                    ));
                                }
                                if !self.character_style_manager_status.is_empty() {
                                    ui.add_space(SPACE_1);
                                    ui.label(ui_kit::text_accent(
                                        &pal,
                                        self.character_style_manager_status.clone(),
                                    ));
                                }
                            } else {
                                ui.label(ui_kit::text_muted(
                                    &pal,
                                    "Select a character style to edit it, or create one with Capture Selection in the Character Styles inspector.",
                                ));
                                if !self.character_style_manager_status.is_empty() {
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        self.character_style_manager_status.clone(),
                                    ));
                                }
                            }
                        });
                    });
                });
            if let Some(id) = select_style {
                if self.character_style_manager_selected_id != Some(id) {
                    self.character_style_manager_selected_id = Some(id);
                    self.character_style_manager_load_editor();
                    self.character_style_manager_status.clear();
                }
            }
            if !open {
                self.show_character_style_manager = false;
            }
            if let Some(action) = action {
                self.run_character_style_manager_action(action);
            }
        }

        // ====================================================================
        // ASSETS & FONTS (NON-MODAL DIAGNOSTICS + REPAIR)
        // ====================================================================
        if self.show_assets_fonts_window {
            let mut open = true;
            let mut close_requested = false;
            let mut auto_relink_requested = false;
            let mut locate_target: Option<(crate::asset_manager::AssetLocation, ElementId)> = None;
            let mut replace_request: Option<(String, String)> = None;

            let image_scan = crate::asset_manager::scan_images(&self.doc);
            let available_families = self.system_font_list.clone();
            let missing_fonts =
                crate::asset_manager::collect_missing_fonts(&self.doc, &available_families);

            // Keep the replacement combo valid as the document/font list changes. Missing
            // families that were replaced disappear from `missing_fonts`; their stale choices
            // are harmless and ignored.
            for missing in &missing_fonts {
                let current_valid = self
                    .font_replacement_choices
                    .get(&missing.family)
                    .map(|choice| available_families.iter().any(|family| family == choice))
                    .unwrap_or(false);
                if !current_valid {
                    let default = crate::asset_manager::default_replacement_family(
                        &available_families,
                        &missing.family,
                    );
                    self.font_replacement_choices
                        .insert(missing.family.clone(), default);
                }
            }

            let image_status = self.assets_fonts_image_status.clone();
            let font_status = self.assets_fonts_font_status.clone();
            let copy_images_before = self.studio_settings.copy_external_images_to_project;
            let mut copy_images = copy_images_before;

            egui::Window::new(format!("{}  Assets & Fonts", icons::IMAGE_FILE))
                .id(egui::Id::new("Oxide Assets and Fonts"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(620.0_f32)
                .default_height(540.0_f32)
                .show(ctx, |ui| {
                    ui.label(ui_kit::text_muted(
                        &pal,
                        "Project files compress and embed images by default; linked images stay external. Fonts are not embedded in exported PDFs.",
                    ));
                    ui.separator();

                    ui.label(egui::RichText::new("Images").font(semibold_font(12.5_f32)));
                    ui.checkbox(
                        &mut copy_images,
                        "Embed images in saved project files (uncheck to link originals)",
                    )
                    .on_hover_text(
                        "When on, images are stored inside the compressed .oxpub file by default; imports still keep safe working copies. When off, file-based imports link to their original paths and are not embedded; pasted raster data still needs a managed file.",
                    );
                    ui.label(format!(
                        "Image references: {}  •  Missing: {}",
                        image_scan.total_references,
                        image_scan.missing.len()
                    ));
                    if image_scan.missing.is_empty() {
                        ui.label(ui_kit::text_muted(&pal, "All image references resolve."));
                    } else {
                        egui::ScrollArea::vertical()
                            .id_source("assets_fonts_missing_images")
                            .max_height(170.0_f32)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for missing in &image_scan.missing {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new(missing.location_description())
                                                .strong(),
                                        );
                                        ui.label(format!(
                                            "{} — {}",
                                            missing.element_name, missing.path
                                        ));
                                        if ui_kit::secondary_button(
                                            ui,
                                            &pal,
                                            Some(icons::SEARCH),
                                            "Locate...",
                                        )
                                        .on_hover_text(
                                            "Choose the image file for this picture frame",
                                        )
                                        .clicked()
                                        {
                                            locate_target =
                                                Some((missing.location, missing.element_id));
                                        }
                                    });
                                }
                            });
                    }
                    ui.add_space(4.0_f32);
                    if ui
                        .add_enabled_ui(!image_scan.missing.is_empty(), |ui| {
                            ui_kit::secondary_button(
                                ui,
                                &pal,
                                Some(icons::LINK),
                                "Auto-Relink Missing Images",
                            )
                        })
                        .inner
                        .on_hover_text(
                            "Relink images whose file name matches exactly one file in the project folder, <project-stem>_assets, or known app-data asset folders. Ambiguous names are reported, not guessed.",
                        )
                        .clicked()
                    {
                        auto_relink_requested = true;
                    }
                    if !image_status.is_empty() {
                        ui.add_space(2.0_f32);
                        ui.label(ui_kit::text_muted_body(&pal, image_status));
                    }

                    ui.add_space(6.0_f32);
                    ui.separator();
                    ui.label(egui::RichText::new("Fonts").font(semibold_font(12.5_f32)));
                    ui.label(format!(
                        "Available font families: {}  •  Missing: {}",
                        available_families.len(),
                        missing_fonts.len()
                    ));
                    if missing_fonts.is_empty() {
                        ui.label(ui_kit::text_muted(
                            &pal,
                            "All font families used by text frames, paragraph styles and character styles are installed.",
                        ));
                    } else {
                        egui::ScrollArea::vertical()
                            .id_source("assets_fonts_missing_fonts")
                            .max_height(200.0_f32)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for missing in &missing_fonts {
                                    let count = missing.usage_count();
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} — {} use{}",
                                            missing.family,
                                            count,
                                            if count == 1 { "" } else { "s" }
                                        ))
                                        .strong(),
                                    );
                                    ui.label(ui_kit::text_muted(
                                        &pal,
                                        missing.usage_summary(),
                                    ));
                                    let current = self
                                        .font_replacement_choices
                                        .get(&missing.family)
                                        .cloned()
                                        .unwrap_or_default();
                                    let mut chosen: Option<String> = None;
                                    ui.horizontal(|ui| {
                                        ui_kit::combo_box(format!(
                                            "assets_fonts_replace_combo_{}",
                                            missing.family
                                        ))
                                        .selected_text(if current.is_empty() {
                                            "Choose installed family...".to_string()
                                        } else {
                                            current.clone()
                                        })
                                        .width(220.0_f32)
                                        .show_ui(ui, |ui| {
                                            egui::ScrollArea::vertical()
                                                .max_height(240.0_f32)
                                                .show(ui, |ui| {
                                                    for family in &available_families {
                                                        if ui
                                                            .selectable_label(
                                                                *family == current,
                                                                family,
                                                            )
                                                            .clicked()
                                                        {
                                                            chosen = Some(family.clone());
                                                        }
                                                    }
                                                });
                                        });
                                        let can_apply =
                                            !current.is_empty() && current != missing.family;
                                        if ui
                                            .add_enabled_ui(can_apply, |ui| {
                                                ui_kit::secondary_button(
                                                    ui,
                                                    &pal,
                                                    Some(icons::CHECK),
                                                    "Apply Replacement",
                                                )
                                            })
                                            .inner
                                            .clicked()
                                        {
                                            replace_request =
                                                Some((missing.family.clone(), current.clone()));
                                        }
                                    });
                                    if let Some(family) = chosen {
                                        self.font_replacement_choices
                                            .insert(missing.family.clone(), family);
                                    }
                                    ui.add_space(4.0_f32);
                                }
                            });
                    }
                    if !font_status.is_empty() {
                        ui.add_space(2.0_f32);
                        ui.label(ui_kit::text_muted_body(&pal, font_status));
                    }
                    ui.add_space(4.0_f32);
                    if ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
                        close_requested = true;
                    }
                });

            if copy_images != copy_images_before {
                self.studio_settings.copy_external_images_to_project = copy_images;
                self.studio_settings.save();
            }
            if close_requested || !open {
                self.show_assets_fonts_window = false;
            }
            if auto_relink_requested {
                self.auto_relink_missing_images();
                ctx.request_repaint();
            }
            if let Some((location, element_id)) = locate_target {
                self.locate_and_relink_image(location, element_id);
                ctx.request_repaint();
            }
            if let Some((from, to)) = replace_request {
                self.replace_missing_font_family(ctx, &from, &to);
                ctx.request_repaint();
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
            let about_height = (ctx.screen_rect().height() * 0.78_f32).clamp(380.0_f32, 620.0_f32);
            egui::Window::new(format!("{}  About Oxide Studio Publisher", icons::INFO))
                .id(egui::Id::new("About Oxide Studio Publisher"))
                .open(&mut open)
                .collapsible(false)
                .fixed_size([580.0_f32, about_height])
                .default_pos(ui_kit::centered_window_pos(
                    ctx,
                    egui::vec2(580.0_f32, about_height),
                ))
                .show(ctx, |ui| {
                    let scroll_height = (ui.available_height() - 48.0_f32).max(180.0_f32);
                    egui::ScrollArea::vertical()
                        .max_height(scroll_height)
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                        )
                        .show(ui, |ui| {
                        // Leave room for the scrollbar and keep the long capability
                        // descriptions inside the dialog instead of expanding the grid
                        // horizontally.
                        let content_width = (ui.available_width() - 18.0_f32).max(260.0_f32);
                        ui.set_max_width(content_width);
                        // Header Card
                        egui::Frame::none()
                            .fill(pal.deck_bg)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .rounding(egui::Rounding::same(6.0_f32))
                            .inner_margin(egui::Margin::same(12.0_f32))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(icons::INSPECTOR).size(36.0_f32).color(pal.accent));
                                    ui.add_space(SPACE_2);
                                    ui.vertical(|ui| {
                                        ui.label(ui_kit::text_display("Oxide Studio Publisher Pro").color(pal.accent));
                                        ui.label(ui_kit::text_body("Professional desktop publishing for print-ready documents"));
                        ui.label(ui_kit::text_muted(&pal, "Version 1.191.0  •  Local desktop application  •  No account required"));
                        ui.label(ui_kit::text_caption(
                            "Edit → Preferences (Ctrl+,) controls measurement, aspect-ratio, appearance, snapping, and autosave defaults. F1 opens the searchable Help Center. Oxide Studio Publisher combines linked-story inline editing, rich typography, tables, vector shapes and symbols, non-destructive image adjustments, ICC soft-proof preview, and print/PDF export in one local application. Recent releases added live editor text painting, grouped and filterable Image Adjustments, label-above sliders that fit narrow panels, and consistent dropdown chevrons across combo boxes and menus.",
                        ));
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

                                });
                            });

                        ui.add_space(10.0_f32);

                        // Release highlights
                        ui.label(egui::RichText::new("What's New").font(semibold_font(13.5_f32)).color(pal.accent));
                        ui.add_space(4.0_f32);
                        ui.label("• v1.191.0 — Layout Options adds a per-side Cutting bleed for multiple-copy, multiple-page, and mixed-size tiles, with a 1 mm quick-set; final trim sizes stay unchanged while printed tiles are enlarged.");
                        ui.label("• v1.190.0 — Windows printing now outputs at actual size (1:1) instead of scaling sheets to fit the printable area; PDF output was already exact.");
                        ui.label("• v1.189.1 — Choosing Landscape for PVC ID Sheet in Print & Multi-Up Layout Setup now stays on the named PVC ID Sheet Landscape (300 × 200 mm) preset instead of Custom Size.");
                        ui.label("• v1.189.0 — Added the PVC ID Sheet page size (200 × 300 mm) to Page Setup and Print & Multi-Up target sheets.");
                        ui.label("• v1.188.1 — Renamed the built-in Rush ID Combo C template to 4pcs Passport + 6pcs 1x1 so its label matches the saved tile mix.");
                        ui.label("• v1.188.0 — Six built-in Rush ID sheet templates are available under File → New → Rush ID Templates (1×1, 2×2, Passport, and Combos A–C). Each opens with its print setup and a replaceable embedded sample photo.");
                        ui.label("• v1.187.0 — Mixed-size tiles now use skyline bottom-left packing, so 1×1 and other short tiles tuck into gaps alongside larger tiles; the used block is centered per sheet.");
                        ui.label("• v1.186.0 — Passport tiles now auto-crop: the Passport quick-add enables Fill automatically so a 1×1 or 2×2 source is center-cropped to 35×45 mm; existing Passport tiles migrate once.");
                        ui.label("• v1.185.0 — Corrected the Passport tile preset to 35×45 mm (Philippine standard); 2×2 is now a separate square tile.");
                        ui.label("• v1.184.0 — Print & Multi-Up Layout Setup adds Mixed-size tiles (Rush ID / photo sheet): per-tile source pages, sizes, copies, Fit/Fill, automatic packing, and a shared preview/print/raster-PDF layout.");
                        ui.label("• v1.183.0 — The Save Changes Before Closing prompt now sizes to its content, removing the large blank area above its buttons.");
                        ui.label("• v1.182.0 — Print & Multi-Up measurements, custom sheet dimensions, duplex offsets, booklet creep, paper labels, Page Setup presets, and print summaries now follow the document's selected measurement unit.");
                        ui.label("• v1.181.0 — Print & Multi-Up Layout Setup now includes A5, A6, and photo paper sizes 3R, 4R, 5R, 8R, and 10R in portrait and landscape, plus a Custom Size option with width/height entry.");
                        ui.label("• v1.180.0 — The Aspect Ratio menu now includes Custom (width : height) fields. Enter a ratio such as 21:9 or 2.39:1 and click Apply to lock the crop handles without immediately cropping.");
                        ui.label("• v1.179.0 — Selecting a crop aspect ratio now locks the crop handles and enters crop mode without immediately cropping. Adjust the locked handles, then confirm with Done Cropping or a canvas click; Free (unlocked) restores free cropping.");
                        ui.label("• v1.178.0 — Crop is now one menu with Crop on Canvas, Aspect Ratio, crop margins, and Reset All Cropping. The separate Trim entry is gone, and Inspector has a matching Crop & Aspect Ratio section.");
                        ui.label("• v1.177.0 — The drag-and-drop hint is now a compact centered card with two short lines instead of a full-width banner.");
                        ui.label("• v1.175.0 — Dropdown buttons, combo boxes, Presets menus, and the dash-pattern picker share one Phosphor chevron; duplicate manual submenu arrows were removed.");
                        ui.label("• v1.174.0 — Image Adjustments is grouped into collapsible Light & Color, Detail & Effects, Geometry, Overlay & Color Grading, and Mask & Levels sections, with a Modified groups only filter and compact Presets menus.");
                        ui.label("• v1.173.0 — Inspector and dialog sliders use label-above cells with width-aware tracks, so labels, values, color swatches, and captions no longer overlap in narrow panels.");
                        ui.label("• v1.172.0 — Single-column linked-story editing paints visible text from the live layout, keeping text and caret aligned while typing reflows lines.");
                        ui.label("• v1.171.0 — Narrow lazy windows preserve unchanged cached prefix frames, keeping later-page editing incremental.");
                        ui.label("• v1.170.0 — Downstream frame composition is deferred until requested, so typing on early pages does not compose the whole chain.");
                        ui.add_space(10.0_f32);

                        // Introduction & Overview
                        ui.label(egui::RichText::new("About & Privacy").font(semibold_font(13.5_f32)).color(pal.accent));
                        ui.add_space(4.0_f32);
                        ui.label("A free, open-source desktop publishing workspace for print-ready flyers, brochures, newsletters, cards, labels, and multi-page publications.");
                        ui.label("Dragging files over the canvas shows a compact centered drop card; images place on the page, DOCX imports as pages, and .oxpub opens as a project.");
                        ui.label("Pictures can be clipped to any closed shape from the canvas context menu.");
                        ui.label("Pictures support non-destructive tone/color adjustments and presets from the Adjust menu and Image inspector.");
                        ui.label("Select two objects to attach a live routed Smart Connector; detach it from the top bar or context menu to move it freely.");
                        ui.label("Insert → Chart creates native grouped bar, stacked bar, and line charts with an editable data grid.");
                        ui.label("Text Effects provides one-click typography looks in the text inspector, with editable outline and shadow controls.");
                        ui.label("Convert shapes to editable paths and use Shape Operations (Unite, Intersect, Subtract, Divide) for vector geometry.");
                        ui.label("Export Studio provides Screen RGB, Office Print, Press Ready, Grayscale Proof, Flattened Archival, and Tagged Accessible profiles.");
                        ui.label("View → Style Gallery applies curated shape, text, and image looks to the selected objects.");
                        ui.label("Curved arc and circle text supports inline editing and the Text inspector.");
                        ui.label("The Print Setup window is height-bounded and can be moved across the full app screen, both vertically and horizontally.");
                        ui.label("The native Print dialog keeps the application's print-copy count when switching printers or applying printer presets.");
                        ui.label("The final printer dialog prefers the modern Windows Print property sheet; the legacy dialog is used only if both modern attempts fail.");
                        ui.label("Windows printing outputs sheets at actual size (1:1) and requests 100% driver scaling; content in the printer's unprintable margins can be clipped.");
                        ui.label("Layout Options adds a per-side Cutting bleed for multiple-copy, multiple-page, and mixed-size tile output; final trim sizes stay unchanged.");
                        ui.label("Print Setup includes back-side duplex registration offsets for duplex jobs.");
                        ui.label("Offline by default: no network request is made on first launch or during normal editing. Update checks are the only network feature, and startup checks are off until you enable them.");
                        ui.label("Released under the Apache License 2.0: free to use, modify, and redistribute, including commercial use; donations are optional.");
                        ui.label("Optional donations through Support Development help keep it independent.");

                        ui.add_space(8.0_f32);
                        ui.label(egui::RichText::new("Software Updates").font(semibold_font(13.5_f32)).color(pal.accent));
                        ui.add_space(4.0_f32);
                        if ui
                            .checkbox(
                                &mut self.studio_settings.check_updates_on_startup,
                                "Check for updates on startup",
                            )
                            .on_hover_text("Off by default. Checks at most once every 24 hours.")
                            .changed()
                        {
                            self.studio_settings.save();
                        }
                        if ui_kit::secondary_button(ui, &pal, Some(icons::ROTATE_180), "Check for Updates...").clicked() {
                            self.show_about_dialog = false;
                            self.check_for_updates();
                        }
                        ui.label(ui_kit::text_caption(
                            "Update checks contact GitHub Releases. Installers are currently unsigned; automatic installation verifies the published SHA-256 digest and requires explicit acknowledgment before running the installer.",
                        ));

                        });

                    ui.add_space(8.0_f32);
                    ui.separator();
                    ui.add_space(6.0_f32);
                    ui.horizontal(|ui| {
                        if ui_kit::secondary_button(ui, &pal, Some(icons::INFO), "Open Help Center").clicked() {
                            self.help_guide_tab = 0;
                            self.show_about_dialog = false;
                            self.show_help_guide_dialog = true;
                        }
                        if ui_kit::secondary_button(ui, &pal, Some(icons::HEART), "Support Development...").clicked() {
                            self.show_about_dialog = false;
                            self.show_support_dialog = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
                                self.show_about_dialog = false;
                            }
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
        // CHECK FOR UPDATES MODAL
        // ====================================================================
        if self.update_dialog_open {
            let mut open = true;
            let mut close_clicked = false;
            let mut check_again = false;
            let mut download_installer = false;
            let mut install_restart = false;
            let mut open_release_page = false;
            let latest = self.update_latest.clone();
            egui::Window::new(format!("{}  Check for Updates", icons::ROTATE_180))
                .id(egui::Id::new("Check for Updates"))
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(520.0_f32)
                .default_pos(ui_kit::centered_window_pos(ctx, egui::vec2(520.0_f32, 330.0_f32)))
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Current version: {}",
                        crate::updater::current_version()
                    ));
                    if self.update_checking {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking GitHub Releases...");
                        });
                    }
                    if let Some(err) = &self.update_error {
                        ui.colored_label(pal.danger, err);
                    }
                    if let Some(release) = &latest {
                        let newer = crate::updater::is_newer_version(
                            &release.version,
                            crate::updater::current_version(),
                        );
                        ui.label(format!("Latest release: {}", release.version));
                        if newer {
                            ui.label(format!(
                                "Installer: {} ({:.1} MiB)",
                                release.asset_name,
                                release.size as f32 / (1024.0 * 1024.0)
                            ));
                            if let Some(path) = &self.update_downloaded {
                                ui.label(format!("Downloaded and verified: {}", path));
                            }
                            if release.sha256.is_none() {
                                ui.colored_label(
                                    pal.warning,
                                    "This release has no SHA-256 digest; automatic installation is disabled.",
                                );
                            }
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        !self.update_downloading
                                            && self.update_downloaded.is_none()
                                            && release.sha256.is_some(),
                                        egui::Button::new("Download Installer"),
                                    )
                                    .clicked()
                                {
                                    download_installer = true;
                                }
                                if self.update_downloading {
                                    ui.spinner();
                                    ui.label("Downloading...");
                                }
                                if ui
                                    .add_enabled(
                                        self.update_downloaded.is_some()
                                            && !self.update_downloading
                                            && self.update_install_ack,
                                        egui::Button::new("Install and Restart"),
                                    )
                                    .clicked()
                                {
                                    install_restart = true;
                                }
                            });
                            if self.update_downloaded.is_some() {
                                ui.checkbox(
                                    &mut self.update_install_ack,
                                    "I understand this release is unsigned and want to install it",
                                );
                            }
                            ui.label(ui_kit::text_caption(
                                "Install and Restart closes the app, runs the verified installer silently, and reopens the new version. Save or close all unsaved documents first.",
                            ));
                        } else {
                            ui.label("You are using the latest version.");
                        }
                        if !release.notes.trim().is_empty() {
                            ui.add_space(4.0_f32);
                            ui.label(ui_kit::text_label("Release Notes:"));
                            egui::ScrollArea::vertical()
                                .max_height(180.0_f32)
                                .show(ui, |ui| {
                                    ui.label(release.notes.trim());
                                });
                        }
                    } else if !self.update_checking {
                        ui.label("No release information is available yet.");
                    }
                    ui.add_space(6.0_f32);
                    ui.label(ui_kit::text_caption(
                        "Update checks contact GitHub Releases. Downloaded installers are verified against the release SHA-256 digest before installation. Releases are currently unsigned.",
                    ));
                    ui.add_space(4.0_f32);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !self.update_checking && !self.update_downloading,
                                egui::Button::new("Check Again"),
                            )
                            .clicked()
                        {
                            check_again = true;
                        }
                        if latest.is_some() && ui.button("Open Release Page").clicked() {
                            open_release_page = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Close").clicked() {
                                close_clicked = true;
                            }
                        });
                    });
                });
            if !open || close_clicked {
                self.update_dialog_open = false;
            }
            if check_again {
                self.check_for_updates();
            }
            if download_installer {
                self.start_update_download();
            }
            if install_restart {
                self.install_update_and_restart();
            }
            if open_release_page {
                if let Some(release) = &latest {
                    if !open_path_in_default_app(&release.html_url) {
                        self.update_error = Some("Could not open the release page.".to_string());
                    }
                }
            }
        }

        // ====================================================================
        // DESKTOP PUBLISHING HELP CENTER (TWO-PANE TOC + DOCUMENTATION VIEW)
        // ====================================================================
        if self.show_help_guide_dialog {
            let mut open = true;
            const HELP_CHAPTERS: [(&str, &str); 11] = [
                (icons::INFO, "1. Start Here"),
                (icons::INSPECTOR, "2. Workspace & Tools"),
                (icons::PAGES, "3. Pages & Master Pages"),
                (icons::TEXT, "4. Text, Shapes, Tables & Images"),
                (icons::MARGINS, "5. Guides, Layers & Assets"),
                (icons::PALETTE, "6. Color & Eyedropper"),
                (icons::PAGE, "7. Serial Numbers & Decals"),
                (icons::PRINT, "8. Print, PDF & Preflight"),
                (icons::SETTINGS, "9. Keyboard Shortcuts"),
                (icons::SETTINGS, "10. Preferences & Customization"),
                (icons::INFO, "11. Limits & Troubleshooting"),
            ];
            const HELP_KEYWORDS: [&str; 11] = [
                "start first document new open save print export pages text images guides pages master preflight what's new recent updates changelog dropdown chevron slider layout grouped adjustments live editor drag drop overlay drop card templates template rush id built-in",
                "workspace tools inspector panels layers pages master guides snapping rulers zoom dropdown chevron slider layout",
                "pages master page insert duplicate rename move delete page numbers sections",
                "text heading paragraph style character style table cell image picture caption alt text shapes live editor linked story image adjustments grouped sliders presets crop aspect ratio trim lock locked handles free custom width height",
                "guides margins bleed baseline grid layers assets fonts styles gallery symbols",
                "color palette scheme eyedropper fill stroke gradient overlay images adjustments",
                "serial numbers decals csv data merge auto page numbers",
                "print pdf preflight booklet n-up imposition crop marks cutting bleed bleed per side 1mm enlarge trim tagged vector output intent paper sizes photo 3r 4r 5r 8r 10r a5 a6 pvc id sheet pvc id sheet landscape pvc sheet 200mm 300mm actual size 1:1 no scaling printable margins clip custom sheet measurement units inches mm cm pt mixed tiles rush id photo sheet 1x1 2x2 passport 35mm 45mm 35x45 auto crop skyline packing compact built-in templates rush id templates combo a combo b combo c",
                "shortcuts keyboard hotkeys ctrl f1",
                "preferences settings defaults measurement units aspect ratio theme appearance autosave recovery update",
                "limits limitations troubleshooting known issues missing fonts toc headings index footnotes endnotes open type color management mesh gradient shape builder diagnostics support",
            ];
            if self.help_guide_tab >= HELP_CHAPTERS.len() {
                self.help_guide_tab = 0;
            }

            let _ = ui_kit::dialog_window_sized(
                ctx,
                "Oxide Studio Publisher — Help Center v3",
                icons::INFO,
                "Oxide Studio Publisher — Help Center",
                900.0_f32,
                640.0_f32,
                true,
                &mut open,
                |ui| {
                    ui.horizontal(|ui| {
                        // LEFT PANE: Table of Contents (Standard DTP Help Sidebar)
                        ui.vertical(|ui| {
                            ui.set_width(240.0_f32);
                            ui.set_min_width(240.0_f32);
                            ui.label(egui::RichText::new("CONTENTS").font(semibold_font(10.5_f32)).color(pal.text_muted));
                            ui.add_space(4.0_f32);
                            ui.add(
                                egui::TextEdit::singleline(&mut self.help_search_query)
                                    .desired_width(232.0_f32)
                                    .hint_text("Search help topics..."),
                            );
                            if !self.help_search_query.trim().is_empty()
                                && ui_kit::ghost_button(ui, &pal, Some(icons::CLOSE), "Clear Search")
                                    .clicked()
                            {
                                self.help_search_query.clear();
                            }
                            ui.add_space(6.0_f32);
                            let query = self.help_search_query.trim().to_lowercase();
                            let matching: Vec<usize> = (0..HELP_CHAPTERS.len())
                                .filter(|&idx| {
                                    query.is_empty()
                                        || HELP_CHAPTERS[idx].1.to_lowercase().contains(&query)
                                        || HELP_KEYWORDS[idx].to_lowercase().contains(&query)
                                })
                                .collect();
                            if !query.is_empty()
                                && !matching.is_empty()
                                && !matching.contains(&self.help_guide_tab)
                            {
                                self.help_guide_tab = matching[0];
                            }
                            if matching.is_empty() {
                                ui.label(ui_kit::text_caption(
                                    "No chapters match that search. Try a feature name such as “footnote”, “TOC”, “PDF”, “LUT”, or “preferences”.",
                                ));
                            }
                            for idx in matching {
                                let (icon, title) = HELP_CHAPTERS[idx];
                                let is_sel = self.help_guide_tab == idx;
                                let btn_text = format!("{}  {}", icon, title);
                                let resp = ui.add(
                                    egui::Button::new(
                                        egui::RichText::new(btn_text).font(if is_sel {
                                            semibold_font(TYPE_LABEL)
                                        } else {
                                            egui::FontId::proportional(TYPE_LABEL)
                                        }),
                                    )
                                    .min_size(egui::vec2(232.0_f32, 28.0_f32))
                                    .selected(is_sel)
                                    .wrap(true),
                                );
                                if resp.clicked() {
                                    self.help_guide_tab = idx;
                                }
                            }
                            ui.add_space(12.0_f32);
                            ui.separator();
                            ui.add_space(4.0_f32);
                                        ui.label(ui_kit::text_muted(&pal, "Oxide Studio Publisher Pro\nVersion 1.191.0\nAuthor: Dan Borja"));
                            ui.add_space(4.0_f32);
                            if ui_kit::ghost_button(ui, &pal, Some(icons::INFO), "About Oxide Publisher...").clicked() {
                                self.author_name = self.doc.author.clone().unwrap_or_else(|| "Dan Borja".to_string());
                                self.show_help_guide_dialog = false;
                                self.show_about_dialog = true;
                            }
                            if ui_kit::ghost_button(ui, &pal, Some(icons::HEART), "Support Development...").clicked() {
                                self.show_help_guide_dialog = false;
                                self.show_support_dialog = true;
                            }
                            if ui_kit::ghost_button(ui, &pal, Some(icons::STAR), "Welcome Tour...").clicked() {
                                self.show_help_guide_dialog = false;
                                self.replay_onboarding();
                            }
                        });

                        ui.separator();

                        // RIGHT PANE: Scrollable Chapter Documentation
                        ui.vertical(|ui| {
                            let content_h = (ui.available_height() - 36.0_f32).max(200.0_f32);
                            egui::ScrollArea::vertical().max_height(content_h).show(ui, |ui| {
                                let content_width =
                                    (ui.available_width() - 18.0_f32).max(260.0_f32);
                                ui.set_width(content_width);
                                match self.help_guide_tab {
                                    0 => {
                                        ui.heading(egui::RichText::new("Start Here").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.label(egui::RichText::new("A practical guide to creating polished, print-ready documents").size(11.5_f32).color(pal.text_muted));
                                        ui.add_space(8.0_f32);

                                        ui.label("Oxide Studio Publisher is a desktop publishing workspace for creating flyers, brochures, newsletters, cards, labels, and multi-page publications. You control page size, typography, images, guides, layers, and print output in one local application.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("What's New").strong());
                                        ui.label("• v1.191.0 — Layout Options adds a per-side Cutting bleed for multiple-copy, multiple-page, and mixed-size tiles, with a 1 mm quick-set; final trim sizes stay unchanged while printed tiles are enlarged.");
                                        ui.label("• v1.190.0 — Windows printing now outputs at actual size (1:1) instead of scaling sheets to fit the printable area; PDF output was already exact.");
                                        ui.label("• v1.189.1 — Choosing Landscape for PVC ID Sheet in Print & Multi-Up Layout Setup now stays on the named PVC ID Sheet Landscape (300 × 200 mm) preset instead of Custom Size.");
                                        ui.label("• v1.189.0 — Added the PVC ID Sheet page size (200 × 300 mm) to Page Setup and Print & Multi-Up target sheets.");
                                        ui.label("• v1.188.1 — Renamed the built-in Rush ID Combo C template to 4pcs Passport + 6pcs 1x1 so its label matches the saved tile mix.");
                                        ui.label("• v1.188.0 — Six built-in Rush ID sheet templates are available under File → New → Rush ID Templates (1×1, 2×2, Passport, and Combos A–C). Each opens with its print setup and a replaceable embedded sample photo.");
                                        ui.label("• v1.187.0 — Mixed-size tiles now use skyline bottom-left packing, so 1×1 and other short tiles tuck into gaps alongside larger tiles; the used block is centered per sheet.");
                                        ui.label("• v1.186.0 — Passport tiles now auto-crop: the Passport quick-add enables Fill automatically so a 1×1 or 2×2 source is center-cropped to 35×45 mm; existing Passport tiles migrate once.");
                                        ui.label("• v1.185.0 — Corrected the Passport tile preset to 35×45 mm (Philippine standard); 2×2 is now a separate square tile.");
                                        ui.label("• v1.184.0 — Print & Multi-Up Layout Setup adds Mixed-size tiles (Rush ID / photo sheet): per-tile source pages, sizes, copies, Fit/Fill, automatic packing, and a shared preview/print/raster-PDF layout.");
                                        ui.label("• v1.183.0 — The Save Changes Before Closing prompt now sizes to its content, removing the large blank area above its buttons.");
                                        ui.label("• v1.182.0 — Print & Multi-Up measurements, custom sheet dimensions, duplex offsets, booklet creep, paper labels, Page Setup presets, and print summaries now follow the document's selected measurement unit.");
                                        ui.label("• v1.181.0 — Print & Multi-Up Layout Setup now includes A5, A6, and photo paper sizes 3R, 4R, 5R, 8R, and 10R in portrait and landscape, plus a Custom Size option with width/height entry.");
                                        ui.label("• v1.180.0 — The Aspect Ratio menu now includes Custom (width : height) fields. Enter a ratio such as 21:9 or 2.39:1 and click Apply to lock the crop handles without immediately cropping.");
                                        ui.label("• v1.179.0 — Selecting a crop aspect ratio now locks the crop handles and enters crop mode without immediately cropping. Adjust the locked handles, then confirm with Done Cropping or a canvas click; Free (unlocked) restores free cropping.");
                                        ui.label("• v1.178.0 — Crop is one menu with Crop on Canvas, Aspect Ratio, crop margins, and Reset All Cropping. The separate Trim entry is gone, and Inspector → Crop & Aspect Ratio exposes the same presets.");
                                        ui.label("• v1.177.0 — The drag-and-drop hint is now a compact centered card with two short lines instead of a full-width banner.");
                                        ui.label("• v1.175.0 — Dropdown buttons, combo boxes, Presets menus, and the dash-pattern picker share one Phosphor chevron; duplicate manual submenu arrows were removed.");
                                        ui.label("• v1.174.0 — Image Adjustments is grouped into collapsible Light & Color, Detail & Effects, Geometry, Overlay & Color Grading, and Mask & Levels sections, with a Modified groups only filter and compact Presets menus.");
                                        ui.label("• v1.173.0 — Inspector and dialog sliders use label-above cells with width-aware tracks, so labels, values, color swatches, and captions no longer overlap in narrow panels.");
                                        ui.label("• v1.172.0 — Single-column linked-story editing paints visible text from the live layout, keeping text and caret aligned while typing reflows lines.");
                                        ui.label("• v1.171.0 — Narrow lazy windows preserve unchanged cached prefix frames, keeping later-page editing incremental.");
                                        ui.label("• v1.170.0 — Downstream frame composition is deferred until requested, so typing on early pages does not compose the whole chain.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Your first document").strong());
                                        ui.label("1. Start with File -> New -> New Blank Document (Ctrl+N).");
                                        ui.label("2. Set page size, margins, bleed, and units in Page -> Setup & Output -> Page Setup & Margins.");
                                        ui.label("3. Add text frames, images, tables, and shapes from the left tool rail or the Text, Images, and Insert menus.");
                                        ui.label("4. Use the right inspector to fine-tune position, size, typography, colors, and image handling.");
                                        ui.label("5. Check the Print deck's preflight summary for overset text, low-resolution images, bleed issues, and missing assets.");
                                        ui.label("6. Save your project with Ctrl+S. Use File -> Print for Print (Ctrl+P) or Print & Multi-Up Layout Setup; Ctrl+E exports a PDF (or use File -> Export).");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("What makes the workspace different").strong());
                                        ui.label("• Precise page layout: physical rulers, guides, snapping, master pages, layers, and multi-page tools keep objects exactly where you place them.");
                                        ui.label("• Real publishing workflows: linked text frames, paragraph and character styles, tables, image crop/fill controls, and preflight checks.");
                                        ui.label("• Print-ready output: one-page, N-up, mixed-size tile, and saddle-stitch booklet layouts; PDF export with optional tagged structure for accessible single-page documents.");
                                        ui.label("• Local and private: documents, images, and fonts stay on your computer. No account or internet connection is required.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Built-in Rush ID templates").strong());
                                        ui.label("File -> New -> Rush ID Templates provides six embedded Rush ID sheet presets: 1x1 (3R, 8 copies), 2x2 (5R, 6 copies), Passport (5R landscape, 8 copies), and Combos A-C. Each opens with its sheet setup and a replaceable sample photo; no local template files are needed.");
                                        ui.label("Combo C uses four 35x45 mm Passport tiles plus six 1x1 tiles; its built-in label and tooltip reflect that mix.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Custom templates").strong());
                                        ui.label("Save any document as a reusable template in Templates & Snippets... (File -> New or Insert). Custom templates appear under File -> New -> Custom Templates.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Worth knowing").strong());
                                        ui.label("• New projects compress and embed images inside the .oxpub file by default, so one project file is easy to share. Uncheck Embed images in saved project files in Assets & Fonts to keep original files linked instead.");
                                        ui.label("• PDF export uses RGB colors and standard base fonts; fonts are not embedded.");
                                        ui.label("• Tagged PDF is intended for single-page vector exports.");
                                        ui.label("• Oxide Studio Publisher is free to use. Optional donations via BDO, GCash, or PayPal are available from Support Development in the About or Help window.");
                                        ui.label("• Network & Privacy: no account, cloud sync, or telemetry. Normal editing is offline; the only network feature is update checking, which contacts GitHub only when you use Check for Updates or enable the opt-in startup check.");
                                        ui.label("• Updates: use Help → Check for Updates... or the button in About. Startup checking is off by default; enable it in About to check at most once every 24 hours. The app downloads the GitHub installer, verifies its SHA-256 digest, then Install and Restart (after explicit unsigned-release acknowledgment) closes the app, runs the installer silently, and reopens the new version. Save or close unsaved documents before installing.");
                                        ui.label("• License: Apache License 2.0 — free and open source, including commercial use and redistribution; optional donations, no paid tier. The full text is in LICENSE beside the installed app.");
                                        ui.label("• First launch shows a four-step welcome tour. Replay it from Help → Welcome Tour; drag-and-drop works for images, DOCX files, and .oxpub projects, with a compact centered drop card while dragging.");
                                        ui.label("• For detailed step-by-step help, use the chapters on the left. F1 opens this guide at any time.");
                                    }
                                    1 => {
                                        ui.heading(egui::RichText::new("Workspace & Tools").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);
                                        ui.label("The workspace follows standard desktop publishing ergonomics so your canvas stays front and center:");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("• Top Menu Bar (Tier 1):").strong());
                                        ui.label("  File, Edit, Insert, View, Page, Arrange, and Help menus, plus Light/Dark theme and Inspector visibility toggles.");
                                        ui.label("  Dropdown buttons and combo boxes share one chevron; submenu rows use only the automatic right arrow.");
                                        ui.label(egui::RichText::new("• Contextual Property Strip (Tier 2):").strong());
                                        ui.label("  Adapts automatically to your selection — showing X/Y/W/H, aspect lock, alignment, rotation, typography, fill/border, table rows/cols, or the Crop menu and picture recolor.");
                                        ui.label(egui::RichText::new("• Left Tool Rail:").strong());
                                        ui.label("  Pointer (V), Hand (H), Eyedropper (I), Content Frames (Text, Picture, Table), Vector Shapes, and Lines/Connectors. Click once to draw on canvas, or double-click any tool icon to insert immediately at page center.");
                                        ui.label(egui::RichText::new("• Central Pasteboard & Drafting Rulers:").strong());
                                        ui.label("  Pan with Space + Drag, Middle-Click Drag, or Hand (H). Zoom with Ctrl + Scroll, Ctrl+0 (Fit Page / Fit Spread), or Ctrl+1 (100%). View > Facing Pages shows the facing page beside the active page at the same scale; click that page to make it active and editable.");
                                        ui.label(egui::RichText::new("• Right Studio Inspector (Ctrl+\\):").strong());
                        ui.label("  Four switchable decks: Props (detailed object/page settings), Pages (thumbnail sorter & Master Page), Layers (4-tier layout layers & object list), and Print (Preflight audit & PDF/Imposition summary).");
                                        ui.label(egui::RichText::new("• Bottom Color Palette & Status Bar:").strong());
                                        ui.label("  1-click Fill/Outline swatches, recent colors, active page indicator, cursor coordinates, unit switcher (in / mm / cm / pt), and zoom slider.");
                                    }
                                    2 => {
                                        ui.heading(egui::RichText::new("Pages & Master Pages").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Page Setup & Units").font(semibold_font(12.5_f32)));
                                        ui.label("• Open Page -> Setup & Output -> Page Setup & Margins to pick standard presets (Letter, A4, A3, Tabloid, PVC ID Sheet, PVC ID Sheet Landscape, US Calling Card, Vehicle Decal, 3.5×3.5, 4×6, 5×7) or enter custom Width/Height.");
                                        ui.label("• Click 'Swap W↔H' to flip orientation, or click the top-left ruler corner to cycle between Inches (in), Millimeters (mm), Centimeters (cm), and Points (pt). Page, paper, margin, and Print & Multi-Up measurements follow the selected unit.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Multi-Page Management").font(semibold_font(12.5_f32)));
                                        ui.label("• Use the Pages deck in the right inspector or the Page menu to add or duplicate pages, reorder pages up/down, select multiple pages, or delete pages.");
                                        ui.label("• Use Page -> Insert Pages... to batch-insert or batch-duplicate up to 100 pages before, after, or at the end of the publication.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Master Pages (Ctrl+M)").font(semibold_font(12.5_f32)));
                                        ui.label("• Toggle Master Page View via View -> Master Page Mode (Ctrl+M) or the 'Edit Master Page' button in the Pages deck.");
                                        ui.label("• Elements placed on the Master Page (headers, footers, watermarks, security borders, page number tokens) automatically appear behind every normal page.");
                                        ui.label("• Toggle 'Show Master Page Items' in View or the Pages deck to preview pages with or without master artwork.");
                                    }
                                    3 => {
                                        ui.heading(egui::RichText::new("Text, Shapes, Tables & Images").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Text Frames & Typography").font(semibold_font(12.5_f32)));
                                        ui.label("• Click inside a Text Frame to edit inline at the clicked position; click its border or Ctrl+click to select the frame for moving/resizing. The inspector has no Content text box; text entry is inline-only (click inside or press F2), and linked stories can be edited from any frame in the chain. For cross-page linked stories, clicking a continuation stays on that page; F2 opens on the last linked frame at the story end. A persistent story-layout cache is shared by caret-anchor resolution, frame painting, and the inline editor plan; when text changes, unchanged leading frames are reused and only the affected suffix is re-laid out. Multi-frame stories use the linear line-cursor wrap engine instead of re-wrapping the whole remaining story for every frame. The editor reuses cached glyph rows and styled-run prefixes, shapes only the anchor frame and its immediate neighbors, plans rows once per frame, remaps character runs for the live string, and follows the caret across frame and page boundaries with word-processor Up/Down and Backspace reflow. The visible text under the editor is painted from the live layout, so the text and caret stay aligned in the same frame when typing reflows lines. Chain composition is progressive through the requested frame, with far frames deferred as placeholder lines; unchanged cached prefix frames are preserved even across narrow window requests. Double-click selects a word; Esc finishes editing.");
                                        ui.label("• Supports multi-column flow (1–6 columns with custom gutter), inset margins, horizontal/vertical alignment, Bold/Italic/Underline/Strikethrough, and 'Fit text to frame (shrink font)'.");
                                        ui.label("• Text type: Text frames wrap and flow; Artistic Text is for headlines and display type, never wraps, and scales its font size proportionally when you drag its frame handles. Auto-size can be Fixed, Fit frame height to text, or Fit frame to text (W & H); Text -> Artistic Text creates one immediately.");
                                        ui.label("• Curved text: Text -> Curved Text (Arc) adds text on an arc/circle, or enable Arc / circular text in Inspector -> Curved Text for an existing frame. Use the Top arc, Bottom arc and Full circle presets (or edit Start, Sweep, Baseline offset, Tracking, Align and Fit text to path); the path center is the frame center and radius is half the smaller frame dimension. Negative sweep reverses orientation for bottom arcs. Curved text is single-line; click inside or press F2 to use inline editing, which temporarily shows a flat editing preview and returns to the curve when the edit finishes. The frame's base style, outline/shadow and token formatting still apply, while inline character runs and underline/strikethrough are not applied to curved glyphs.");
                                        ui.label("• First-line indent (Inspector -> Text & Typography): positive indents each paragraph's first line; negative is a hanging indent (first line extends left, later lines stay at the normal left). The Word importer maps w:firstLine/w:hanging to this field. While inline editing, Tab inserts a literal tab/indent at the caret; table cells keep Tab-to-next-cell and Ctrl+Tab switches document tabs.");
                                        ui.label("• Paragraph spacing (Inspector -> Text & Typography and the Style Manager): Space before and Space after add a vertical gap of after + before at every paragraph transition in a story. The gap counts toward line/frame/column flow, overflow and auto-size, but is suppressed before the story's first paragraph, after its last paragraph and at the top of a new frame/column; it is not extra lines and does not change caret source offsets.");
                                        ui.label("• Inspector -> Reveal Formatting summarizes the linked paragraph style, resolved typography, direct overrides, inline runs, first-line indent, paragraph spacing and wrap. View -> Display & Panels -> Formatting Marks (¶) overlays paragraph marks and space dots on the pasteboard only.");
                                        ui.label("• Style Manager (Paragraph Styles -> Manage Styles, or View -> Managers -> Style Manager): list named paragraph styles with frame/page/master usage; rename, edit typography (including Space before/Space after), choose a Based on parent (overrides are derived from the effective look and set back to a parent value clears the override) and a Next style, duplicate, apply, update from selection or delete. Only button clicks change the document, each with one undo step. Next style is stored on the paragraph style and used by Text -> Next-Style Paragraph (or the Text & Typography / Text Flow button), which creates a new independent frame after the story with that style; true per-paragraph styles and Enter-based next-style inside one frame are not implemented because the app has no paragraph model. Keep/widow/tab controls are not implemented yet.");
                                        ui.label("• Character Style Manager (Character Styles -> Manage Character Styles, or View -> Managers -> Character Style Manager): list named character styles with run/frame/page/master usage; rename, edit the tri-state override fields (font family, size, font scale, tracking, word spacing, baseline shift, color, bold, italic, underline, strikethrough; Inherit/unchecked stores None; On/Off or a value stores Some), duplicate, delete (runs fall back to their base style) and apply to the selected text. Edits are staged and each button click is one undo step. Update from Selection for character styles, keep/widow/tabs and table/object styles are not implemented yet.");
                                        ui.label("• Character Style Font Scale & Superscript/Subscript (v1.125.0): Character styles add a relative Font scale override (0.1x..10x) multiplying the effective font size. Add Starter Character Styles creates Superscript and Subscript presets (0.65x scale with fixed +4pt / -3pt baseline shifts); apply them from Character Style Manager. These are baseline-shift presets, not OpenType superscript/subscript features.");
                                        ui.label("• While inline editing, eligible standalone text frames (including multi-column) and threaded stories (including per-frame multi-column, mixed 1→3/2→3 chains; stored FitHeight/FitBoth modes are ignored as fixed on linked frames) now show the committed rich layout while typing: hyphenation, wrap obstacles, first-line/hanging indent, paragraph spacing, left/center/right/justified alignment, Top/Center/Bottom vertical alignment, character runs, shadow/outline, auto-shrink-to-fit, auto-size/artistic (with right/bottom overflow handled by the scroll viewport), and empty frames, with caret/selection/click geometry following the same line breaks; literal tabs remain raw characters and use the committed engine's tab advance. Multi-column standalone/threaded anchor columns get column-aware click/drag selection and visual Up/Down/Home/End navigation, with keyboard anchor switching across linked frames. Standalone single-column vertical or right-side horizontal overflow keeps the content-box clip and uses an internal two-axis scroll viewport that follows the caret (vertical wheel for y; horizontal wheel/trackpad or Shift+wheel for x) without changing frame geometry; left-side spill (such as centered/right-aligned over-wide lines), tokens, rotation, hanging indents, multi-column overflow, and threaded overflow still use the previous egui wrapping. Auto-size growth and underlay can lag one repaint.");
                                        ui.label("• Overlap selection: Alt+click cycles objects under the pointer (groups count as one unless Auto-select inside groups is on). Ctrl+click a grouped object selects that member for property editing; dragging it still moves the whole group. Configure selection/snapping in View -> Snapping -> Interaction & Snapping...");
                                        ui.label("• Text wrap: select a picture, shape, text frame or table and open Inspector -> Text Wrap. Modes Square/Tight/Contour/Jump plus side and distances make text on the same page flow around it; eligible standalone and threaded frames (including per-frame columns) preview the wrap while editing in the WYSIWYG rich underlay; fallback (tokens, rotation, left-spilling/multi-column/threaded overflow, or empty-with-obstacles) editor overlays do not — the committed page and exports always show it.");
                                        ui.label("• Two-Tone Typography: Add a Text Outline (rendered cleanly behind glyph fills with rounded joints) and Text Drop Shadow.");
                                        ui.label("• System fonts are indexed in oxide_font_cache.json and lazy-loaded on demand. Use Edit -> Preferences -> Advanced -> Rebuild Font Cache after installing new Windows fonts.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Vector Shapes, Lines & Tables").font(semibold_font(12.5_f32)));
                                        ui.label("• 20+ native vector shapes (Rectangles, Rounded Rects, Ellipses, Triangles, Stars 4/5/6, Callouts, Hearts, Clouds, Ribbon Banners, Cylinders, Arrows, Dimension Lines, Orthogonal Connectors).");
                                        ui.label("• Smart Connectors (v1.60.0): select exactly two unlocked objects and click the top-bar link icon or right-click → Connect with Smart Connector. The connector attaches to facing sides, re-routes orthogonally as targets move, resize, or rotate, and is selected with a Smart Connector - attached badge. Use Detach Smart Connector to keep the current route and move it freely. Copy/duplicate/page operations remap attachment IDs or detach orphaned connectors. Square bends only; arrowhead styles and hover glue-point picking are not included yet.");
                                        ui.label("• Style Gallery (v1.61.0): open View → Style Gallery... and choose the Shapes, Text, or Images tab. Cards are searchable and apply to every matching unlocked selected object in one undo step. Shape looks set fill/stroke/shadow, text looks set color/outline/shadow (not font family/size), and image looks apply non-destructive adjustments. The window stays open for comparing looks; built-in presets only for now.");
                                        ui.label("• Charts (v1.62.0): use Insert → Chart... for Bar, Stacked Bar, or Line charts. Enter a title and edit categories, series names, and numeric values in the data grid. Charts are grouped native shapes/text and therefore print and export as vectors. Select a chart and use Edit Chart... to rebuild it at its current group bounds. Pie charts are not included; chart definitions are not copied with duplicated chart groups.");
                                        ui.label("• Text Effects (v1.63.0): the text inspector includes Ink, Display, Editorial Blue, Gold Leaf, Neon, Chalk, and Soft Shadow presets. They set color, bold, outline, and shadow; Text Outline and Text Drop Shadow remain editable for fine tuning. Curved text uses the same style fields.");
                                        ui.label("• Drop Caps (v1.88.0): select a standalone non-artistic text frame and choose Text → Drop Cap (selected frame). The first character moves to a larger bold drop-cap frame with a square wrap obstacle and the body text flows around it. The first character is removed from the body; this is not a live drop-cap style property.");
                                        ui.label("• Change Case (v1.92.0): Text → Change Case offers UPPERCASE, lowercase, and Title Case for the selected unlocked text frame. Text is rewritten and character runs are shifted. Token-containing text, continuations, and multi-frame selections are refused; Title Case uses simple whitespace word starts.");
                                        ui.label("• Text Tracking (v1.104.0): the text inspector Tracking control (-20..100 pt) adds or removes advance after each character except the last. Tracking is stored in TextStyle and paragraph-style inheritance; tracked frames use rich per-character spans. Character styles can override tracking per run (Character Style Manager); curved text uses its path tracking separately. Tracked text may not preserve kerning/ligatures.");
                                        ui.label("• Text Word Spacing (v1.120.0): the text inspector Word Spacing control (-20..100 pt) adds extra advance after each space character; Character Style Manager can override it per run. Stored in TextStyle and paragraph-style inheritance, it participates in rich layout, wrapping, and justification. Curved text uses its path Tracking control instead, and DOCX import does not synthesize word-spacing overrides.");
                                        ui.label("• Kerning & Ligatures Toggle (v1.124.0): the text inspector has a Kerning & Ligatures checkbox, enabled by default. Disabling it measures and lays out text per character, turning off kerning and ligature shaping for technical/display text. It is stored in TextStyle and TextStyleOverrides and inherited through paragraph styles. This is not a full OpenType feature system: no stylistic sets, discretionary ligatures, or small caps.");
                                        ui.label("• Text Baseline Shift (v1.109.0): the text inspector Baseline Shift control (-200..200 pt) raises/lowers text; Character Style Manager can override it per run. Pair with a smaller font size for manual superscript/subscript. Glyphs are not auto-resized, line height is unchanged, and curved text uses its path baseline.");
                                        ui.label("• Vector Paths & Boolean Operations (v1.64.0): right-click a supported shape and choose Convert Shape to Path, then Edit Path Nodes... (or double-click the path). The node editor supports normalized X/Y edits, insert/remove nodes, reverse, and the closed flag. Warp Path... subdivides edges and bends a path/shape with Wave, Arc, Bulge, Pinch, or Twist modes (amplitude, frequency, subdivisions). Select two closed shapes/paths for Shape Operations → Unite, Intersect, Subtract, or Divide; Divide creates left-only, intersection, and right-only paths. Paths keep fill/stroke/shadow and render on canvas, print raster, and vector PDF. Polygon-only; no Bezier handles, text glyph conversion, direct canvas node dragging, or hole-preserving booleans yet.");
                                        ui.label("• Vector Warp (v1.83.0, bulge/pinch v1.119.0): right-click a vector path or supported shape and choose Warp Path.... Wave/Arc/Bulge/Pinch/Twist modes subdivide straight edges and bend normalized nodes with amplitude/frequency controls. Wave/Arc clamp to element bounds; Bulge/Pinch/Twist expand the element bounds when needed and renormalize the path. The operation is destructive (Undo reverts); no live warp envelope, mesh grid, or Bezier warp yet.");
                                        ui.label("• Export Studio (v1.65.0): File → Export Studio... offers Screen RGB, Office Print, Press Ready, Grayscale Proof, Flattened Archival, and Tagged Accessible profiles. Cards set DPI, vector/raster mode, JPEG quality, crop marks, grayscale, and tagging. Grayscale exports flatten to raster and equalize RGB channels. True CMYK, ICC embedding/selection, PDF/X, and certified PDF/A are not included; the dialog says so.");
                                        ui.label("• Table of Contents (v1.66.0, heading link v1.130.0): Insert → Table of Contents scans text frames linked to Heading 1..6 paragraph styles and inserts an editable two-column table. Page cells store live {#refpage:<heading-id>} tokens, so page numbers update when headings move; the entry list itself is static and can be rebuilt with Insert → Update Generated Tables after heading changes. Entries follow page/visual order, indent by heading level, and truncate to fit the page. Text → Heading (32 pt) creates or reuses a Heading 1 paragraph style and links the new frame, so it is immediately eligible for the contents table. PDF export and print refresh generated entry rows automatically before page-range/grid validation. Index, live cross-references, named anchors, endnotes, and PDF bookmarks are included; page-bottom footnotes and clickable hyperlinks are not.");
                                        ui.label("• Generated Index (v1.67.0, selected-text v1.139.0): Insert → Index... accepts comma/semicolon/newline-separated terms and builds an editable Term/Pages table. Matching is case-insensitive, whole-word, and covers text frames and table cells; each page appears once per term and terms are alphabetized. Pages cells contain live {#refpage:<element-id>} tokens that update when target pages move; the term list itself remains static; Update Generated Tables rebuilds rows from the existing term column. Append Selected Text adds the selected text frame’s first non-empty line as a term. PDF export and print refresh generated index rows automatically before page-range/grid validation. It is a generated index, not inline index markers; no subentries, page-bottom footnotes, or clickable hyperlinks yet.");
                                        ui.label("• Update Generated Tables (v1.94.0): Insert → Update Generated Tables rebuilds Table of Contents rows from current headings and Index rows from the existing term column, preserving table position, column widths, and row-height pattern. It is manual or automatically runs before PDF export/print, caps rows to the page height, and keeps live refpage tokens; there is no live background refresh.");
                                        ui.label("• PDF Bookmarks (v1.68.0, anchors v1.133.0): raster and vector PDF exports emit a PDF Outlines tree from Heading 1..6 text frames. Bookmarks target exported page or sheet objects; Print Setup can optionally include named anchors as top-level bookmarks. Internal anchors/hyperlinks are still pending.");
                                        ui.label("• Nested PDF Bookmarks (v1.69.0): PDF bookmarks form a parent/child outline from Heading 1..6 levels, with First/Last/Count and Prev/Next links. Internal anchors and hyperlinks remain pending.");
                                        ui.label("• Blur and Grain Adjustments (v1.70.0): Image Adjustments adds 0..100% Blur (separable box blur scaled to image size) and Grain (deterministic monochrome film noise). Both are non-destructive and run through canvas, print, PDF, and copied-image pipelines.");
                                        ui.label("• Image Color Overlay (v1.80.0): Image Adjustments adds a color swatch and 0..100% overlay opacity. RGB is blended toward the selected color while alpha is preserved; it is a picture-only overlay, not a general effects stack with blend modes, bevel, glow, or masks.");
                                        ui.label("• Color Overlay Blend Modes (v1.84.0): the picture Color Overlay effect now supports Normal, Multiply, Screen, and Overlay modes at the selected opacity. This is still picture-only; no general per-element effects stack, bevel, or masks.");
                                        ui.label("• Shape Color Overlay (v1.90.0, blend modes v1.100.0): Insert → Shape Color Overlay... applies a non-destructive fill/stroke color blend to the selected shape on canvas, raster/print, and vector PDF, with Normal, Multiply, Screen, or Overlay blending and an opacity slider. Alpha and shadow stay intact. Shape-only; no general effects list, vector bevel, masks, or layer compositing yet.");
                                        ui.label("• Image Levels and Gamma (v1.89.0): Image Adjustments adds black/white input Levels and midtone Gamma (0.1x–5.0x). These remap RGB channels in the shared pipeline; no tonal-curve editor or general element effects stack.");
                                        ui.label("• Image Hue and Lightness (v1.91.0): Image Adjustments adds Hue rotation (-180..180°) and Lightness (-100..100%) through a global HSL round-trip after saturation. No selective color ranges, curves, or masks.");
                                        ui.label("• 3D LUTs (v1.93.0): Images → Load LUT for Selected Picture... imports a .cube 3D LUT, embeds the profile in the document, and applies it through the image pipeline with a LUT Amount slider and Clear LUT control. 1D LUTs, non-0..1 input ranges, and multiple LUTs per picture are not supported.");
                                        ui.label("• Image Curves (v1.97.0): Images → Image Curves... opens a five-point RGB tone-curve editor for the selected picture. Drag evenly spaced control points on a monotone-cubic graph; Reset Curve returns to identity and Apply Curve stores it on the frame. The curve runs after Levels and before shadow/highlight recovery, with alpha preserved. No per-channel curves or arbitrary-point editor yet.");
                                        ui.label("• Per-Channel Image Curves (v1.108.0): Image Curves adds a Channel selector for master RGB, Red, Green, and Blue. The master curve runs first, then the channel curves, after Levels and before shadow/highlight recovery. Each channel has five evenly spaced monotone-cubic control points; no arbitrary-point editor or parametric shadow/highlight curves.");
                                        ui.label("• Image Bevel (v1.98.0, angle/width v1.110.0): Image Adjustments adds Bevel (0..100%), Bevel Light Angle (0..360°), and Bevel Width (0..100%). It applies a luminance-gradient emboss after Sharpen and before Grain, preserving alpha. It is a picture filter, not a general vector bevel, layer style, or effects-list entry.");
                                        ui.label("• Image Vibrance and Clarity (v1.103.0): Image Adjustments adds ±100% Vibrance (low-saturation-weighted color boost/reduction) and 0..100% Clarity (large-radius local-contrast unsharp before Sharpen). Both are non-destructive, picture-only, alpha-preserving, and included in image cache fingerprints. No masks or selective color ranges.");
                                        ui.label("• Picture Edge Masks (v1.107.0, rounded/invert v1.116.0): Image Adjustments adds Picture Mask (None/Rectangle/Ellipse/Rounded Rectangle), Feather 0..100%, and Invert. The mask attenuates picture alpha at the frame edges/corners and applies on canvas, print, and PDFs; Invert flips coverage. It is not a vector-shape, luminance, or layer mask; rectangle with zero feather and no invert is a no-op.");
                                        ui.label("• Image Glow (v1.82.0): Image Adjustments adds a 0..100% highlight-bloom Glow slider. Highlights are extracted, box-blurred, and screen-blended into RGB while alpha stays intact. It is picture-only; vector elements still have no general glow/bevel/blend/mask effects stack.");
                                        ui.label("• Auto Tone and White Balance (v1.75.0): Image Adjustments adds Auto Tone (histogram-percentile exposure/contrast) and Auto White Balance (gray-world temperature/tint). They analyze source pixels and preserve the other manual adjustments; they are not scene-aware or RAW development.");
                                        ui.label("• Image White Balance Presets (v1.128.0): Image Adjustments adds a White Balance Presets menu (Daylight, Cloudy, Shade, Tungsten, Fluorescent) that sets the Temperature/Tint sliders to fixed bounded suggestions. Not scene analysis, camera-profile matching, or RAW white-balance metadata handling.");
                                        ui.label("• Linked Symbols (v1.71.0, copy/paste v1.111.0, rename v1.112.0, duplication v1.113.0, delete v1.135.0, manager v1.136.0, symbol-duplicate v1.138.0, template editor v1.153.0, cross-document paste v1.160.0): Insert → Symbols lets you create a symbol template from a group/selection, insert instances, update other instances from the selected source group, rename the selected symbol, or detach. Complete-instance copy/paste, page duplication, and Duplicate Selected now preserve the symbol association. Copying a multi-element symbol instance also carries its definition within the app session, so pasting into another open document imports or reuses the definition and keeps the instance linked; partial copies, single-element symbol instances, and OS-clipboard JSON across app restarts do not carry the definition. Symbols are templates rendered as ordinary native elements; chart/connector semantics inside templates are not preserved. Delete Selected Symbol removes the definition and detaches instances into normal groups (Undo restores). Manage Symbols... lists definitions with instance counts and Insert/Rename/Duplicate/Template/Delete actions. Template... opens a template element editor to rename, duplicate, or remove template elements and rebuild all linked instances; geometry/content are still edited from an instance and applied with Update Symbol.");
                                        ui.label("• Live Cross-References (v1.73.0, titles v1.129.0): Insert → Cross-Reference... lists Heading 1..6 targets and named anchors, then inserts a live {#refpage:<id>} or {#refpage:anchor:<name>} page-number token. Check Insert target title instead of page number to insert {#reftitle:<id>} or {#reftitle:anchor:<name>}, resolving to the target's first non-empty text line (or element name). It appends to the selected text frame or creates a new text frame; page labels and titles update when the target changes. Single-page and N-up/booklet PDF exports add clickable whole-frame links for text frames with cross-reference tokens. No section-number fields yet.");
                                        ui.label("• Clickable Cross-Reference PDF Links (v1.79.0, rotated v1.114.0): single-page, N-up, copies, and booklet raster/vector PDFs attach /Link annotations to page /Annots for visible text frames and table cells with cross-reference tokens. The whole frame or individual cell links to the first resolvable target page or sheet. Rotated frames/tables use axis-aligned AABB hit rectangles; element and cell URLs are separate link types.");
                                        ui.label("• Clickable Table-Cell Cross-References (v1.85.0, rotated v1.114.0): table-cell tokens (including live TOC/Index page cells) now get their own /Link annotations using actual cell geometry and merged-cell spans. This works in single-page and N-up/booklet PDFs, including rotated tables via axis-aligned cell bounding boxes; per-cell URL hyperlinks are handled by Table Cell Hyperlink.");
                                        ui.label("• External Element Hyperlinks (v1.86.0, rotated v1.114.0): Insert → Hyperlink... attaches, replaces, or removes an external URL on the selected element. Single-page, N-up, copies, and booklet raster/vector PDFs make the whole element a clickable /URI link; rotated elements use an axis-aligned AABB. Per-cell URLs use Insert → Table Cell Hyperlink...");
                                        ui.label("• Table-Cell External Hyperlinks (v1.99.0): Insert → Table Cell Hyperlink... attaches or removes an external URL on exactly one selected table cell. Cell URLs override cross-reference tokens in that cell and emit /URI annotations in single-page, N-up, copies, and booklet PDFs. Rotated tables remain unlinked.");
                                        ui.label("• Named Anchors (v1.76.0, PDF destinations v1.96.0, bookmarks v1.133.0): Insert → Anchors... creates/retargets or removes user-named anchors on the selected object. Anchors are logical cross-reference targets and export as PDF named destinations in single-page, N-up, copies, and booklet PDFs; Print Setup can optionally include them as top-level PDF bookmarks. They add no visible marks.");
                                        ui.label("• PDF Named Destinations (v1.96.0): named anchors export as sorted /Names → /Dests entries in raster and vector single-page and N-up/booklet PDFs, targeting the containing page or sheet. Empty anchor names and anchors whose element is not on a document page are skipped; duplicate names map to the first matching page.");
                                        ui.label("• Endnotes (v1.77.0, refresh v1.117.0, renumber v1.118.0, auto-number v1.122.0, all-pages v1.131.0, auto-export v1.132.0): Insert → Endnotes... stores plain-text notes, inserts live {#endnote:N} markers that resolve to [N], and can insert a static editable Endnotes text frame on the active page. Page Footnotes scans the active page for markers and inserts a static page-bottom note frame; All Pages Footnotes creates missing page-footnote frames across the document; Print Setup can auto-create missing Page Footnotes on export/print (off by default). Refresh Note Frames and PDF export/print rebuild existing Endnotes/Page Footnotes frames in place. Markers and note frames display sequential 1..N numbers automatically by first reference order, or restart at 1 per page when Page-local numbering is enabled; stored keys remain internal, and Renumber by Reference Order canonicalizes them on command. Markers are plain [N] (not superscripted); Endnotes dialog has in-app Go to Reference, and numbered lines in generated Endnotes/Page Footnotes frames are clickable in PDFs. Inline {#endnote:N} markers in simple unthreaded text frames link back to the matching Page Footnotes line when available, otherwise to the Endnotes line, using an explicit PDF destination; rich/threaded/artistic frames and table-cell markers are skipped.");
                                        ui.label("• Page Footnotes (v1.87.0, refresh v1.117.0, all-pages v1.131.0, auto-export v1.132.0): Endnotes dialog → Page Footnotes scans the active page for {#endnote:N} markers in text frames/table cells and inserts a static page-bottom note frame listing referenced notes by their displayed note number. All Pages Footnotes creates missing frames on every page with markers; Print Setup can auto-create them on export/print (off by default); Refresh Note Frames or PDF export/print rebuilds existing frames in place. Page-local numbering is opt-in; frames remain static until Refresh/export/print. No automatic reflow or clickable navigation yet.");
                                        ui.label("• Live TOC Page Numbers (v1.78.0): generated TOC page cells use {#refpage:<heading-id>} tokens that resolve on canvas, raster/print, and vector PDF. Table cells generally expand page tokens; cell editing still shows raw text/tokens, and TOC entries remain a static editable table.");
                                        ui.label("• Live Index Page Numbers (v1.81.0): generated Index Pages cells store {#refpage:<element-id>} tokens for one matched element per page, so page numbers update when targets move. Terms and entry rows remain static; regenerate after term/content changes.");
                                        ui.label("• N-up PDF Bookmarks (v1.74.0): N-up and booklet PDF exports now emit Heading 1..6 bookmarks targeting their sheet page objects. Repeated copies map to the first matching sheet; sRGB OutputIntent also applies to N-up/booklet exports.");
                                        ui.label("• Clickable N-up/Booklet Links (v1.95.0): N-up, copies, and booklet PDFs now emit link annotations for cross-reference text frames/table cells and external element URLs, with sheet-tile and mirror-image rectangles. Rotated external-link elements and per-cell URLs remain unsupported.");
                                        ui.label("• sRGB OutputIntent (v1.72.0): Export Studio can embed the system sRGB ICC profile and declare an sRGB PDF OutputIntent for raster and vector PDFs, including N-up/booklet. It declares RGB content without converting pixels. Press Ready and Flattened Archival enable it; no CMYK export conversion or PDF/A certification is included, while Print Setup has a separate ICC soft-proof preview.");
                                        ui.label("• Custom RGB ICC OutputIntent (v1.105.0): Export Studio → Load Custom RGB ICC... embeds a validated RGB .icc/.icm profile as the PDF OutputIntent, overriding the sRGB checkbox in single-page and N-up/booklet raster/vector PDFs. Pixel data is not converted; CMYK/Gray profiles are rejected for OutputIntent embedding, while Print Setup has a separate RGB/CMYK ICC soft-proof preview.");
                                        ui.label("• Grayscale Soft Proof Preview (v1.102.0): Print Setup → Soft Proof Preview (grayscale) converts only the on-screen print-preview sheet using the same luminance formula as Grayscale Proof export. Print/PDF output is unchanged; no gamut warning.");
                                        ui.label("• ICC Soft Proof Preview (v1.155.0): Print Setup → Soft Proof Preview (ICC) with Load Proof ICC... and Clear Proof ICC converts only the on-screen preview sheet from sRGB through a valid RGB or CMYK ICC profile and back to sRGB using relative colorimetric intent. The loaded profile is session-only; print/PDF output bytes are unchanged. A Gamut warning checkbox overlays magenta on preview pixels whose sRGB → proof → sRGB round trip shifts by more than 16 levels in any channel; approximate, not a proof-profile gamut map.");
                                        ui.label("• Supports Solid fills, 2-color Linear Gradients with angle control, 8 dash/dot border styles, and shape-accurate drop shadows.");
                                        ui.label("• New shapes use neutral defaults: fill #F2F4F7, border #374151 at 1.25 pt; lines and arrows use no fill with the same stroke. Empty picture frames use fill #F7F8FA and border #9CA3AF.");
                                        ui.label("• Tables: Double-click any cell (or press F2) to edit, press Tab to advance cells, and add/remove rows or columns from the toolbar, inspector, or right-click menu.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Picture Frames & Non-Destructive Cropping").font(semibold_font(12.5_f32)));
                                        ui.label("• Drag & drop image files (PNG, JPG, WebP, SVG, HEIC/HEIF, TIFF, BMP, GIF, flattened PSD, PDF page 1, and camera RAW) directly onto the canvas, or double-click a Picture Frame to browse. For a multi-page PDF, use File → Import → Import PDF Pages to choose a page range and render it into a new document or the current page.");
                                        ui.label("• Flattened imports: PSD uses the merged composite (8-bit RGB/grayscale, optional alpha); the image picker renders PDF page 1 at 300 DPI; camera RAW uses the bundled FlashRaw decoder. PSD layers, PDF text/vectors, and RAW development controls are not editable.");
                                        ui.label("• Clip to shape: select a picture and one closed shape above it, then right-click → Clip Image to Shape. All closed shapes work; lines, arrows, dimension lines, and connectors are rejected. The shape is removed and Undo restores the original picture and shape; the clipped result is baked into a transparent PNG (crop, flips, and color mode are applied first).");
                                        ui.label("• File → Import PDF Pages supports ranges such as 1, 1-5, 2,4,7-9, or all at 150/300/600 DPI. New-document mode creates one page per selected PDF page; current-page mode places a single selected page as a picture (or fills a selected empty picture frame). Rendering is synchronous, so large ranges at 600 DPI may take time.");
                                        ui.label("• Dropping, pasting, or inserting an external image keeps a safe working copy while you edit. When you save, images are compressed into the .oxpub file by default, with repeated references to the same source stored once, so the project is one shareable file. Uncheck Embed images in saved project files in Assets & Fonts to keep original files linked instead; linked images stay external on save. A single drop targets the topmost picture frame under the pointer whether or not it is selected (an empty frame fills; a filled frame replaces its image with crop reset and alt/decorative cleared, keeping flip and color mode), then selects that frame. Without a target frame under the pointer it creates a new frame on the page or above another object; multiple dropped files always create new frames. Double-click or Choose Image on a selected filled Picture Frame applies the same strict replacement, while an empty placeholder fills in place and keeps pending alt/crop; the Picture Frame tool keeps its legacy insert/replace behavior. Picture context commands include Fit Frame to Image (clear crop, resize height to full image aspect), Fill Frame with Image (centered proportional crop, geometry unchanged; extreme aspects clamp at 95% and report it) and Reset Picture (clear crop and both flips, restore the full image extent). Copy publishes the displayed crop/flip/color pixels; right-click Copy Source publishes the original source file. Right-click a linked picture and choose Make Local to copy it into the current project (one undo).");
                                        ui.label("• Choose Crop → Crop on Canvas to adjust edges directly on the canvas with black Publisher-style crop brackets while keeping the image stationary underneath. Press Enter/Esc to apply. The same Crop menu holds Aspect Ratio presets, crop margins, and Reset All Cropping.");
                                        ui.label("• Recolor modes: Original, Grayscale, Black & White, and Washout (Watermark).");
                                        ui.label("• Image Adjustments: with a picture selected, open the top-bar Adjust menu or Inspector → Image Adjustments for Brightness, Contrast, Saturation, Vibrance, Clarity, Hue, Lightness, Exposure, Levels (black/white/gamma), Temperature, Tint, Highlights, Shadows, Sharpen, Denoise, Bevel, Straighten, Perspective V/H, Blur, Grain, Color Overlay, Duotone Gradient, Split Toning, Color Balance, Posterize, Threshold, Glow, Vignette, and Picture Mask (Rectangle, Ellipse, Rounded Rectangle, Triangle, Diamond, Star), plus Warm, Cool, Vivid, Fade, High Contrast, Portrait, and Reset presets. Auto Tone uses histogram percentiles for exposure/contrast; Auto White Balance uses a gray-world temperature/tint estimate; White Balance Presets menu sets suggested Temperature/Tint values; auto tools preserve the other manual sliders. Color Overlay blends RGB toward a chosen color with Normal/Multiply/Screen/Overlay blend modes and an opacity slider while preserving alpha; Duotone Gradient maps luma between chosen shadow/highlight colors with an Amount slider; Split Toning applies luma-weighted shadow/highlight tints; Color Balance adds luma-weighted shadow/midtone/highlight tints; Posterize quantizes RGB to 2..32 levels; Threshold produces pure black/white at a chosen luma cutoff; Denoise blends a 3x3 median filter with the original pixels; Glow extracts highlights, blurs them, and screen-blends them back; Levels remap black/white/gamma; Hue/Lightness use a global HSL transform. Adjustments are non-destructive, stored on the frame, and applied in the canvas, print, PDF, displayed-image copy, and Clip Image to Shape. This release does not include 90° rotate or four-corner perspective crop; straighten (-45°..45°) and keystone perspective are available in Image Adjustments and crop aspect-ratio presets are available from the Crop menu and Inspector → Crop & Aspect Ratio; auto tools are simple estimates, not scene analysis or RAW development. The inspector lays these controls out as label-above slider cells and separate mask, color, and crop rows so they stay readable in a narrow Properties panel. Image Adjustments is divided into collapsible Light & Color, Detail & Effects, Geometry, Overlay & Color Grading, and Mask & Levels subsections; Geometry, Overlay & Color Grading, and Mask & Levels start collapsed. A Modified groups only checkbox hides groups that still match the defaults, and Image/White Balance presets use compact menus.");
                                        ui.label("• Image Duotone Gradient (v1.121.0): Image Adjustments includes Duotone Gradient with shadow/highlight color pickers and Amount 0..100%. It maps pixel luma between the two colors, blends with the original RGB, and preserves alpha. Stored in ImageAdjustments and the adjustment fingerprint; applied on canvas, print, PDF, and displayed-image copy. It is a two-color luma map, not a multi-stop gradient editor.");
                                        ui.label("• Image Split Toning (v1.134.0): Image Adjustments includes Split Toning with shadow tint color, highlight tint color, and Amount 0..100%. It applies luma-weighted tints to shadows and highlights and preserves alpha. Stored in ImageAdjustments and the adjustment fingerprint.");
                                        ui.label("• Image Color Balance (v1.137.0): Image Adjustments includes Color Balance with shadow, midtone, and highlight tint colors and Amount 0..100%. It applies luma-weighted three-range tints and preserves alpha. Stored in ImageAdjustments and the adjustment fingerprint.");
                                        ui.label("• Image Posterize & Threshold (v1.126.0): Image Adjustments includes Posterize (0 off; 2..32 RGB levels) and Threshold (0 off; 1..100% luma cutoff). Posterize quantizes each RGB channel; Threshold produces black/white using Rec.709 luma. Both preserve alpha and are stored in ImageAdjustments and the adjustment fingerprint.");
                                        ui.label("• Image Median Denoise (v1.127.0): Image Adjustments includes Denoise (0..100%), a 3x3 per-channel median filter blended with the original pixels by strength. It runs after clarity and before sharpen, preserves alpha, and is stored in ImageAdjustments and the adjustment fingerprint. It is a simple median filter, not a detail-preserving or neural denoiser.");
                                        ui.label("• Picture Mask Shapes (v1.150.0): Image Adjustments → Picture Mask offers Rectangle, Ellipse, Rounded Rectangle, Triangle, Diamond, and Star masks with Feather and Invert. Masks are raster picture adjustments, not layer/luminance masks.");
                                        ui.label("• Image Straighten (v1.152.0): Image Adjustments includes Straighten from -45° to 45°. Positive angles rotate clockwise and the picture zooms to cover the frame without transparent corners. It is non-destructive and applied through the shared canvas/print/PDF/copied-image pipeline; it is not perspective correction or content-aware cropping.");
                                        ui.label("• Image Perspective (v1.156.0): Image Adjustments adds Perspective Vertical and Perspective Horizontal sliders from -100 to 100. Positive values enlarge the bottom/right edge; negative values enlarge the top/left edge. Keystone homography keeps every sample inside the source frame and covers the frame without transparent corners. Values are stored non-destructively in ImageAdjustments and run through the shared canvas/print/PDF/copied-image pipeline; this is not a four-corner perspective crop or lens-distortion correction.");
                                        ui.label("• Image Crop Aspect-Ratio Presets (v1.148.0, aspect-locked handles v1.179.0, custom ratio v1.180.0): The Crop menu → Aspect Ratio or Inspector → Crop & Aspect Ratio offers Original, Square 1:1, Landscape 4:3/3:2/16:9/5:4, Portrait 3:4/2:3/9:16, Free (unlocked), and Custom (width : height). Enter any positive custom ratio such as 21:9 or 2.39:1 and click Apply to lock the handles without immediately cropping. Selecting or applying a ratio enters crop mode with that ratio locked; it does not immediately crop the image. Drag the aspect-ratio-locked handles (corners preserve the opposite corner; edges centre the perpendicular axis), then confirm with Done Cropping or by clicking the canvas. While locked, crop margin sliders are disabled; choose Free (unlocked) to return to unrestricted cropping. The crop stays non-destructive; it is not subject-aware and not straighten/rotate.");
                                    }
                                    4 => {
                                        ui.heading(egui::RichText::new("Guides, Layers & Assets").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Drafting Rulers & Drag-Out Guidelines").font(semibold_font(12.5_f32)));
                                        ui.label("• Drag downward from the top ruler to create a horizontal guideline, or rightward from the left ruler for a vertical guideline.");
                                        ui.label("• Drag any existing guideline to reposition it; drag it back onto the ruler (or select it and press Delete) to remove it. Toggle visibility with Ctrl+;.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Layout Grid Guides & Magnetic Snapping").font(semibold_font(12.5_f32)));
                                        ui.label("• Open Page -> Setup & Output -> Layout Guides to configure column/row grids with gutters and center dividers, or convert them into draggable ruler guidelines.");
                                        ui.label("• Magnetic Snapping aligns dragged objects and new guides to page edges, margins, page/object centres, ruler/layout guides, grid ticks, and neighboring objects.");
                                        ui.label("• Open View -> Snapping -> Interaction & Snapping... to toggle the master switch and each candidate (page edges/centres, margins, column/row guides, ruler guides, alignment grid, object edges/centres) and adjust the screen-pixel threshold. Guide candidates require the guide layer to be visible; grid snapping can be enabled even when the grid is hidden.");
                                        ui.label("• View -> Managers -> Navigation... lists headings inferred from Heading 1-6/Title/Subtitle paragraph styles (or bold large text) and jumps to the page/frame on click. View -> Managers -> Document Statistics... reports pages, objects, words and characters for normal pages.");
                                        ui.label("• View -> Managers -> Assets & Fonts... lists missing image links and missing font families; Auto-Relink uses unique same-name matches, Locate changes one image, and Apply Replacement rewrites every use of a missing family (one undo). View -> Managers -> History... shows earlier/current/later undo states and jumps to one (up to 40 states, session-level, no action names).");
                                        ui.label("• Use the Arrange menu or top toolbar to align relative to Margin Guides or Other Objects, and to distribute 3+ objects evenly.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("4-Tier Layout Layer Architecture").font(semibold_font(12.5_f32)));
                                        ui.label("• Layer 0 (Master Layer): Persistent master template elements.");
                                        ui.label("• Layer 1 (Layout & Artwork): Primary publication content.");
                                        ui.label("• Layer 2 (Annotations & Specs): Dimension lines and job notes.");
                                        ui.label("• Layer 3 (Guides & Slugs): Fold/score lines and die-cut paths (non-printable by default).");
                                        ui.label("• Each layer has independent Visibility, Lock, and Printable icon toggles.");
                                    }
                                    5 => {
                                        ui.heading(egui::RichText::new("Color Management & Eyedropper").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Bottom Quick Color Palette").font(semibold_font(12.5_f32)));
                                        ui.label("• Left-click any swatch to set Fill / Text Color. Right-click or Shift + Left-click to set Border / Text Outline Color.");
                                        ui.label("• Click the leftmost X button to clear Fill (left-click) or clear Border / Text Outline (right-click).");
                                        ui.label("• Use the Fill and Outline color pickers for custom RGBA values, or switch document palettes via Page -> Color Scheme.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Precision Raster Eyedropper (I)").font(semibold_font(12.5_f32)));
                                        ui.label("• Press 'I' or click the Eyedropper icon on the left tool rail to activate it.");
                                        ui.label("• Hover over any element, photo, seal, gradient, or outlined text to inspect its exact #RRGGBB color in the floating magnifier badge.");
                                        ui.label("• Left-click samples into Active Fill (and applies to the current selection); Right-click or Shift-click samples into Active Outline.");
                                        ui.label("• You can also click the eyedropper button next to any color property in the right Properties Inspector for a targeted 1-click sample.");
                                    }
                                    6 => {
                                        ui.heading(egui::RichText::new("Serial Numbers & Decals").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);
                                        ui.label("Oxide Studio Publisher natively automates sequential numbering for municipal delivery vehicle stickers, tickets, permits, and receipts — no mail merge required.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Supported Dynamic Tokens").font(semibold_font(12.5_f32)));
                                        ui.label("• {#serial} — Consecutive serial number (increments per page or per imposed N-Up tile).");
                                        ui.label("• {#page} or {#p} — Formatted page number (respects 'Show on first page').");
                                        ui.label("• {#total} — Total page count in the publication.");
                                        ui.label("• Page -> Format Page Numbers & Sections adds section starts: each section has its own page-number format/start/show-on-first-page; section starts are stored by page id and follow page insert/delete/reorder. Sections are numbering-only in v1.20 (no per-section headers/feet, page setups or editable spreads).");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Step-by-Step Serialized Decal Production").font(semibold_font(12.5_f32)));
                                        ui.label("1. Open Page -> Setup & Output -> Page Setup and set your decal size (e.g., 3.5 × 3.5 in or 4.5 × 4.0 in) with 0.125 in (9 pt) bleed.");
                                        ui.label("2. Design your single decal artwork and insert a serial box via Insert -> Page Numbers & Serial Numbers -> Serial Number Decal ({#serial}).");
                                        ui.label("3. Open Insert -> Page Numbers & Serial Numbers -> Format Page Numbers..., pick 'Zero-Padded 5-Digit (00001)', and set your starting number (e.g., 841).");
                                        ui.label("4. Open File -> Print -> Print & Multi-Up Layout Setup, select A4 paper, choose 'Multiple copies per sheet', and enter the total tiles needed.");
                                        ui.label("5. Export PDF or Print — every tile across every sheet automatically increments (#00841, #00842, #00843...).");
                                    }
                                    7 => {
                                        ui.heading(egui::RichText::new("Print, PDF & Preflight").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Bleed, Trim & Safe Zones").font(semibold_font(12.5_f32)));
                                        ui.label("• Trim Line: Exact finished cut size of your piece.");
                                        ui.label("• Bleed Zone (9 pt / 0.125 in): Extend full-bleed backgrounds and photos past the trim edge to prevent white slivers after guillotine cutting.");
                                        ui.label("• Safe Zone (Margins): Keep text, logos, and serial numbers inside the cyan margin guide.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Preflight Quality Audit").font(semibold_font(12.5_f32)));
                                        ui.label("• Open the 'Print' deck in the right inspector to check for Overset Text, Low Image DPI (< 200 / 300 DPI), Hairline Strokes (< 0.35 pt), and Bleed Boundary Alerts. Click any issue to jump straight to the element.");
                                        ui.add_space(6.0_f32);

                                        ui.label(egui::RichText::new("Print & Multi-Up Layout Setup").font(semibold_font(12.5_f32)));
                                        ui.label("• Modes: One page per sheet (1:1), Multiple copies per sheet (Step & Repeat), Multiple pages per sheet (Sequential N-Up), or Mixed-size tiles (Rush ID / photo sheet).");
                                        ui.label("• Mixed-Size Tiles: Choose Mixed-size tiles (Rush ID / photo sheet) to place different tile sizes on one sheet. Add tile types with a source page, width/height in the selected unit, copy count, and Fit (whole page inside the tile) or Fill (scale and crop). Quick-add buttons create 1×1, 2×2, Passport (35×45 mm, Philippine standard), and Custom tiles. The Passport quick-add enables Fill automatically so a 1×1 or 2×2 source page is center-cropped to fill the 35×45 mm frame; existing 35×45 mm tiles are migrated to Fill once. Auto-crop is centered fill cropping, not face detection.");
                                        ui.label("• Mixed Tiles Output: Tiles are sorted tallest-first and packed with a skyline bottom-left packer so short tiles—including 1×1—tuck into gaps alongside larger tiles; the used block is centered on each sheet using the sheet margins and gaps; up to 64 tile types, 999 copies each, 10,000 tiles total, and 0.25–120 in per side. Preview, Windows printing, and raster PDF use the same placement. Mixed mode is raster-only on Windows in this release (no vector/tagged PDF or PDF bookmarks/links), and per-tile manual positioning/rotation is not included yet. Existing uniform N-up and booklet modes are unchanged.");
                                        ui.label("• Cutting Bleed: Layout Options adds a per-side Cutting bleed for Multiple Copies, Multiple Pages, and Mixed-size tiles (default 0; quick-set 1 mm). A final 86 × 54 mm tile prints as 88 × 56 mm at 1 mm per side; final trim size, cut borders, and crop marks remain final. Tiles are packed by the enlarged printed footprint, gaps apply between printed bleed edges, and artwork that fills the tile scales to cover the bleed. One-page and Booklet outputs are unchanged.");
                                        ui.label("• Built-in Rush ID Templates: File -> New -> Rush ID Templates opens the six embedded Rush ID presets with their sheet setup and replaceable sample photo.");
                                        ui.label("• Paper Sizes: A4, Letter, Folio/Long Bond, Legal, A3, Tabloid, A5, A6, PVC ID Sheet (200 × 300 mm), PVC ID Sheet Landscape (300 × 200 mm), and photo paper 3R (3.5 × 5 in), 4R (4 × 6 in), 5R (5 × 7 in), 8R (8 × 10 in), and 10R (10 × 12 in), with portrait and landscape variants. Choose Custom Size... to enter a custom sheet width and height in the document's selected unit (in/mm/cm/pt); the Orientation control swaps width and height.");
                                        ui.label("• Auto-Yield Optimizer: Automatically tests Portrait vs. Landscape sheet orientation to maximize tiles per sheet and reduce paper waste. Disabled for Booklet and Mixed-size tiles.");
                                        ui.label("• Layout Options: Configure First Sheet start row/column (for partially used sticker sheets), side/top margins, tile gaps, cutting bleed, cut borders, and crop marks. In Mixed-size tiles mode, margins and gaps apply to automatic packing; start row/column and grid controls are ignored.");
                                        ui.label("• Output Options: Choose 300 DPI (Fast Press) or 600 DPI (Ultra), and enable 'Mirror Output' for inside-glass decals or heat-transfer/sublimation printing.");
                                        ui.label("• Duplex Registration: enable back-side compensation and set X/Y in the document's selected unit. Positive X shifts the back right; positive Y shifts it down. Applies to odd output sheet indices (back sides) in Print and Print Preview; PDF exports are not shifted. Practical range ±1 in (25.4 mm); use only for duplex/manual-duplex jobs.");
                                        ui.label("• Use Export PDF or Close in the pinned footer below the scrolling settings; printer selection is handled by the standard Windows print dialog.");
                                        ui.label("• Print Setup keeps a bounded height and can move across the full app screen, including over the top menus and bottom status bar; it is draggable vertically and horizontally, the settings sidebar scrolls, and the preview fits the dialog.");
                                        ui.label("• The Windows print dialog preserves the application's Copies of print job value when you switch printers or apply a driver preset. The driver's own Printing Preferences window may still show the preset's saved copy count while open, but the native Print dialog and the job use the app value.");
                                        ui.label("• The final printer dialog prefers the modern Windows Print property sheet (PrintDlgEx). The legacy PrintDlg dialog is only the last-resort fallback if both modern attempts fail.");
                                        ui.label("• Actual-size printing: Windows output is 1:1 and centered on the physical page, with 100% driver scaling requested. The app no longer scales sheets to the printable area; sheet edges inside the printer's unprintable margins can be clipped and the job status notes it.");
                                    }
                                    9 => {
                                        ui.heading(egui::RichText::new("Preferences & Customization").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.label(egui::RichText::new("Defaults that affect new actions, not existing content").size(11.5_f32).color(pal.text_muted));
                                        ui.add_space(8.0_f32);
                                        ui.label("Open Preferences with Edit → Preferences... or Ctrl+,");
                                        ui.label("Changes apply immediately and are saved to the per-user app-data folder.");
                                        ui.label("Dialogs and multi-section windows use consistent sized frames; long content scrolls inside the window using the available body height with bottom padding, and compact tab-close, save, and exit prompts size to their content. Utility compact windows have title bars and can be dragged to any screen edge; blocking save/exit and recovery prompts stay centered and fixed.");
                                        ui.add_space(6.0_f32);
                                        ui.label(egui::RichText::new("General").strong());
                                        ui.label("• Prompt before closing with unsaved documents.");
                                        ui.label("• Check for updates on startup (manual Help → Check for Updates still works).");
                                        ui.label("• Refresh generated TOC/Index and note frames before saving (default on; no undo snapshot).");
                                        ui.label("• Optionally auto-refresh generated TOC/Index and note frames after editing settles (off by default; waits for inactive text/table editing; skips while a generated frame is selected; no undo snapshot).");
                                        ui.label("• Replay the Welcome Tour.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Units & Editing").strong());
                                        ui.label("• Default measurement unit for new blank documents. Existing documents keep their own units.");
                                        ui.label("• Click inside a group to select a member; dragging a member still moves the whole group.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Appearance").strong());
                                        ui.label("• Light or Dark theme.");
                                        ui.label("• Interface scale: 100%, 115%, 125%, or 150%. The theme and scale also have quick controls in the main toolbar.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Guides & Snapping").strong());
                                        ui.label("• Magnetic snapping master switch, page/margin/column/guide/grid/object candidates, and snap threshold in pixels.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Images & Assets").strong());
                                        ui.label("• Lock aspect ratio on newly inserted pictures. Per-picture locking still works in the inspector.");
                                        ui.label("• Copy external images into the project, or keep linked source paths.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Autosave & Recovery").strong());
                                        ui.label("• Enable/disable background autosave and set the interval (15–1800 seconds).");
                                        ui.label("• Recovery snapshots include all tabs with unsaved edits.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Advanced").strong());
                                        ui.label("• Print Diagnostics, Open Crash Log / App Data, and Rebuild Font Cache live here.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Document-specific settings").strong());
                                        ui.label("Page size, margins, bleed, guides, paragraph styles, Print Setup, and PDF export options stay with the document. Use Page Setup, Layout Guides, and Print Setup for those. Generated TOC/Index and note frames refresh before saving by default (Preferences → General).");
                                    }
                                    10 => {
                                        ui.heading(egui::RichText::new("Limits & Troubleshooting").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.label(egui::RichText::new("What is intentionally out of scope today, and where to look when something does not behave as expected").size(11.5_f32).color(pal.text_muted));
                                        ui.add_space(8.0_f32);
                                        ui.label(egui::RichText::new("Long-document publishing").strong());
                                        ui.label("• TOC entries come from Heading 1..6 paragraph styles. One heading per text frame; the first non-empty line is the title.");
                                        ui.label("• Use Insert → Update Generated Tables after editing headings or index terms. PDF export/print also refreshes generated tables before validation, and Save/Save As refreshes generated content by default.");
                                        ui.label("• Index terms are static; there are no inline index markers, subentries, or see/see-also references.");
                                        ui.label("• Clickable inline note markers/backlinks work in simple unthreaded text frames; rich/threaded/artistic frames and table-cell markers are skipped. Cross-references to section numbers are not implemented yet.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Typography and color").strong());
                                        ui.label("• Kerning/ligature toggles, tracking, word spacing, baseline shift, and character styles are available; full OpenType feature selection (stylistic sets, small caps, tabular figures) is not.");
                                        ui.label("• LUTs are 3D .cube files, size 2–64, one active LUT per picture. LUTs are not ICC/CMYK color management.");
                                        ui.label("• CMYK export conversion, true proof-profile gamut maps, and PDF/A output are not implemented. ICC soft-proof preview (RGB/CMYK profiles) and its approximate round-trip gamut warning are available in Print Setup and are preview-only.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Effects, gradients, and shapes").strong());
                                        ui.label("• Overlays, blend modes, masks, image adjustments, and shape shadows exist; a full reorderable effects stack, shape glow/bevel, mesh gradients, and an interactive Shape Builder are not.");
                                        ui.label("• Vector PDF support is improving, but some gradients/effects still fall back to simpler flat output.");
                                        ui.add_space(4.0_f32);
                                        ui.label(egui::RichText::new("Troubleshooting").strong());
                                        ui.label("• TOC empty or missing headings: apply a Heading 1..6 paragraph style to the frame, then refresh generated tables.");
                                        ui.label("• Missing fonts/images: open View → Managers → Assets & Fonts... and relink or replace them before export.");
                                        ui.label("• LUT rejected: verify it is a 3D .cube file and its size is 2–64.");
                                        ui.label("• Export blocked: check the Print deck's preflight summary for overset text, missing assets, or page-range/grid errors.");
                                        ui.label("• Printer issues: use Edit → Preferences → Advanced → Print Diagnostics...; startup/recovery issues: Edit → Preferences → Advanced → Open Crash Log / App Data.");
                                        ui.label("• Search this Help Center from the left pane. Try “what's new”, “TOC”, “footnote”, “LUT”, “PDF”, “preferences”, or “missing fonts”.");
                                        ui.add_space(6.0_f32);
                                        ui.label("Oxide Studio Publisher is developed openly; release notes are in the GitHub Releases page and the repository CHANGELOG.");
                                    }
                                    _ => {
                                        ui.heading(egui::RichText::new("Keyboard Shortcuts Reference").font(semibold_font(16.0_f32)).color(pal.accent));
                                        ui.add_space(6.0_f32);
                                        let shortcuts = [
                                            ("V", "Pointer / Selection Tool"),
                                            ("Esc", "Exit Eyedropper / Crop Mode, finish inline editing, cancel dialogs & prompts"),
                                            ("H / Space + Drag", "Hand / Pan Canvas Viewport"),
                                            ("I", "Eyedropper Color Picker Tool"),
                                            ("T / P / G", "Text Frame / Picture Frame / Table Grid"),
                                            ("R / O / L", "Rectangle / Ellipse / Line Tool"),
                                            ("F1", "Open Help Center"),
                                            ("Ctrl + ,", "Open Preferences"),
                                            ("F2", "Edit Selected Text Frame or Table Cell"),
                                            ("Ctrl + [ / Ctrl + ]", "Decrease / Increase Font Size by 1 pt"),
                                            ("Ctrl + M", "Toggle Master Page Editing View"),
                                            ("Ctrl + ;", "Toggle Ruler Guidelines Visibility"),
                                            ("Ctrl + \\", "Toggle Right Studio Inspector"),
                                            ("Ctrl + 0 / Ctrl + 1", "Fit Page or Fit Spread to Window / 100% Zoom"),
                                            ("Ctrl + N / O", "New Blank Document / Open Project"),
                                            ("Ctrl + S / Ctrl + Shift + S", "Save Project / Save Project As (.oxpub)"),
                                        ("Ctrl + E / Ctrl + P", "Export PDF / Print"),
                                            ("Ctrl + Z / Ctrl + Y", "Undo / Redo"),
                                            ("Ctrl + C / X / V / D", "Copy / Cut / Paste / Duplicate"),
                                            ("Arrow / Shift + Arrow", "Nudge Selected Object 1 pt / 10 pt"),
                                            ("Delete / Backspace", "Delete Selected Element or Guideline"),
                                            ("Home / Ctrl + Shift + ]", "Bring Selected Element to Front"),
                                            ("Alt + ]", "Bring Selected Element Forward One Step"),
                                            ("Alt + [", "Send Selected Element Backward One Step"),
                                            ("End / Ctrl + Shift + [", "Send Selected Element to Back"),
                                            ("Shift + H / Shift + V", "Flip Selected Element Horizontal / Vertical"),
                                        ];
                                        ui.horizontal_top(|ui| {
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(175.0_f32, 0.0_f32),
                                                egui::Layout::top_down(egui::Align::Min),
                                                |ui| {
                                                    ui.set_min_width(175.0_f32);
                                                    ui.label(
                                                        egui::RichText::new("Shortcut")
                                                            .font(semibold_font(11.5_f32)),
                                                    );
                                                },
                                            );
                                            let action_width = ui.available_width().max(80.0_f32);
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(action_width, 0.0_f32),
                                                egui::Layout::top_down(egui::Align::Min),
                                                |ui| {
                                                    ui.label(
                                                        egui::RichText::new("Action")
                                                            .font(semibold_font(11.5_f32)),
                                                    );
                                                },
                                            );
                                        });
                                        for (index, (shortcut, action)) in shortcuts.iter().enumerate() {
                                            let row_fill = if index % 2 == 0 {
                                                pal.deck_bg
                                            } else {
                                                egui::Color32::TRANSPARENT
                                            };
                                            egui::Frame::none()
                                                .fill(row_fill)
                                                .inner_margin(egui::Margin::symmetric(6.0_f32, 4.0_f32))
                                                .show(ui, |ui| {
                                                    ui.horizontal_top(|ui| {
                                                        ui.allocate_ui_with_layout(
                                                            egui::vec2(175.0_f32, 0.0_f32),
                                                            egui::Layout::top_down(egui::Align::Min),
                                                            |ui| {
                                                                ui.set_min_width(175.0_f32);
                                                                ui.label(
                                                                    egui::RichText::new(*shortcut)
                                                                        .font(semibold_font(11.5_f32))
                                                                        .color(pal.accent),
                                                                );
                                                            },
                                                        );
                                                        let action_width =
                                                            ui.available_width().max(80.0_f32);
                                                        ui.allocate_ui_with_layout(
                                                            egui::vec2(action_width, 0.0_f32),
                                                            egui::Layout::top_down(egui::Align::Min),
                                                            |ui| {
                                                                ui.add(
                                                                    egui::Label::new(*action)
                                                                        .wrap(true),
                                                                );
                                                            },
                                                        );
                                                    });
                                                });
                                        }
                                    }
                                }
                            });

                            ui.separator();
                            ui.horizontal(|ui| {
                                let can_prev = self.help_guide_tab > 0;
                                if ui.add_enabled(can_prev, egui::Button::new(format!("{}  Previous", icons::ARROW_LEFT))).clicked() {
                                    self.help_guide_tab -= 1;
                                }
                                let can_next = self.help_guide_tab + 1 < HELP_CHAPTERS.len();
                                if ui.add_enabled(can_next, egui::Button::new(format!("Next  {}", icons::ARROW_RIGHT))).clicked() {
                                    self.help_guide_tab += 1;
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui_kit::secondary_button(ui, &pal, Some(icons::CLOSE), "Close").clicked() {
                                        self.show_help_guide_dialog = false;
                                    }
                                });
                            });
                        });
                    });
                },
            );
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

/// Infer a Word-style outline level for a text frame. Prefers named paragraph styles ("Heading 1",
/// "Title", "Subtitle", ...); falls back to bold/large type so native Insert Heading and Artistic
/// Text frames appear even without a linked paragraph style. Returns `None` for body text.
fn heading_level_for_frame(doc: &PublisherDocument, elem: &LayoutElement) -> Option<u8> {
    let ElementPayload::TextFrame {
        text,
        style,
        paragraph_style_id,
        flow_prev,
        ..
    } = &elem.payload
    else {
        return None;
    };
    if flow_prev.is_some() || text.trim().is_empty() {
        return None;
    }
    if let Some(style_id) = paragraph_style_id {
        if let Some(named) = doc.text_style_by_id(*style_id) {
            let lower = named.name.trim().to_ascii_lowercase();
            if lower == "title" {
                return Some(0);
            }
            if lower == "subtitle" {
                return Some(1);
            }
            if lower.starts_with("heading") {
                let level = lower
                    .chars()
                    .filter(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u8>()
                    .unwrap_or(1);
                return Some(level.clamp(1, 6));
            }
            if let Some(rest) = lower.strip_prefix('h') {
                if let Ok(level) = rest.trim().parse::<u8>() {
                    if (1..=6).contains(&level) {
                        return Some(level);
                    }
                }
            }
        }
    }
    if style.bold && style.font_size >= 24.0 {
        Some(1)
    } else if style.bold && style.font_size >= 16.0 {
        Some(2)
    } else {
        None
    }
}

/// Collect headings for the Navigation window across all normal pages, sorted by page then
/// reading position. Each entry is `(page_index, element_id, level, label)`.
fn navigation_headings(doc: &PublisherDocument) -> Vec<(usize, ElementId, u8, String)> {
    let mut hits = Vec::new();
    for (page_idx, page) in doc.pages.iter().enumerate() {
        for (&id, elem) in &page.elements {
            if !elem.visible {
                continue;
            }
            let Some(level) = heading_level_for_frame(doc, elem) else {
                continue;
            };
            let label = match &elem.payload {
                ElementPayload::TextFrame { text, .. } => {
                    let line = text
                        .lines()
                        .find(|line| !line.trim().is_empty())
                        .unwrap_or("");
                    let mut label: String = line.chars().take(72).collect();
                    if line.chars().count() > 72 {
                        label.push('…');
                    }
                    label
                }
                _ => continue,
            };
            hits.push((page_idx, id, level, label, elem.y, elem.x));
        }
    }
    hits.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.4.partial_cmp(&b.4).unwrap_or(std::cmp::Ordering::Equal))
            .then(a.5.partial_cmp(&b.5).unwrap_or(std::cmp::Ordering::Equal))
            .then(a.1.cmp(&b.1))
    });
    hits.into_iter()
        .map(|(page, id, level, label, _, _)| (page, id, level, label))
        .collect()
}

/// Compact summary shown in the History window (pages and normal-page objects; master excluded).
fn history_state_summary(doc: &PublisherDocument) -> String {
    let objects: usize = doc.pages.iter().map(|page| page.elements.len()).sum();
    format!(
        "{} page{} · {} object{}",
        doc.pages.len(),
        if doc.pages.len() == 1 { "" } else { "s" },
        objects,
        if objects == 1 { "" } else { "s" }
    )
}

#[derive(Default)]
struct DocumentStatistics {
    pages: usize,
    words: usize,
    characters: usize,
    characters_no_spaces: usize,
    text_frames: usize,
    tables: usize,
    pictures: usize,
    shapes: usize,
}

fn document_statistics(doc: &PublisherDocument) -> DocumentStatistics {
    let mut stats = DocumentStatistics {
        pages: doc.pages.len(),
        ..DocumentStatistics::default()
    };
    for page in &doc.pages {
        for elem in page.elements.values() {
            match &elem.payload {
                ElementPayload::TextFrame { text, .. } => {
                    stats.text_frames += 1;
                    add_text_statistics(&mut stats, text);
                }
                ElementPayload::Table { cells, .. } => {
                    stats.tables += 1;
                    for row in cells {
                        for cell in row {
                            add_text_statistics(&mut stats, cell);
                        }
                    }
                }
                ElementPayload::PictureFrame { .. } => stats.pictures += 1,
                ElementPayload::Shape { .. } => stats.shapes += 1,
            }
        }
    }
    stats
}

fn add_text_statistics(stats: &mut DocumentStatistics, text: &str) {
    stats.words += text.split_whitespace().count();
    stats.characters += text.chars().count();
    stats.characters_no_spaces += text.chars().filter(|c| !c.is_whitespace()).count();
}

/// Compare the frame's current TextStyle against its linked paragraph style snapshot and describe
/// the direct overrides in human terms (for the Reveal Formatting section).
fn direct_format_overrides_summary(frame: &TextStyle, named: &TextStyle) -> String {
    let mut parts: Vec<&'static str> = Vec::new();
    if frame.font_family != named.font_family {
        parts.push("font");
    }
    if (frame.font_size - named.font_size).abs() > 0.01_f32 {
        parts.push("size");
    }
    if (frame.line_height_factor - named.line_height_factor).abs() > 0.001_f32 {
        parts.push("line height");
    }
    if (frame.space_before_pt - named.space_before_pt).abs() > 0.01_f32 {
        parts.push("space before");
    }
    if (frame.space_after_pt - named.space_after_pt).abs() > 0.01_f32 {
        parts.push("space after");
    }
    if frame.color != named.color {
        parts.push("colour");
    }
    if frame.align != named.align {
        parts.push("alignment");
    }
    if frame.bold != named.bold {
        parts.push("bold");
    }
    if frame.italic != named.italic {
        parts.push("italic");
    }
    if frame.underline != named.underline {
        parts.push("underline");
    }
    if frame.strikethrough != named.strikethrough {
        parts.push("strikethrough");
    }
    if (frame.outline_width - named.outline_width).abs() > 0.01_f32
        || frame.outline_color != named.outline_color
    {
        parts.push("outline");
    }
    if frame.shadow != named.shadow {
        parts.push("shadow");
    }
    if frame.auto_shrink_to_fit != named.auto_shrink_to_fit {
        parts.push("fit text to frame");
    }
    if parts.is_empty() {
        "No direct overrides — this frame matches its paragraph style.".to_string()
    } else {
        format!("Direct overrides: {}", parts.join(", "))
    }
}

/// Inspector section for object text wrap (stored on the obstacle element). Returns true when a
/// control changed so callers could invalidate cached layout/preflight state if desired.
fn draw_text_wrap_section(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    wrap: &mut crate::model::TextWrapSettings,
) -> bool {
    let mut changed = false;
    let _ = ui_kit::section(ui, pal, icons::TEXT, "Text Wrap", false, |ui| {
        ui.horizontal(|ui| {
            ui.label(ui_kit::text_label("Mode:"));
            let mut mode = wrap.mode;
            ui_kit::combo_box("sb_text_wrap_mode_cb")
                .selected_text(mode.label())
                .width(120.0_f32)
                .show_ui(ui, |ui| {
                    for choice in [
                        crate::model::TextWrapMode::None,
                        crate::model::TextWrapMode::Square,
                        crate::model::TextWrapMode::Tight,
                        crate::model::TextWrapMode::Contour,
                        crate::model::TextWrapMode::Jump,
                    ] {
                        changed |= ui
                            .selectable_value(&mut mode, choice, choice.label())
                            .changed();
                    }
                });
            if mode != wrap.mode {
                wrap.mode = mode;
                changed = true;
            }
        });
        if wrap.mode == crate::model::TextWrapMode::None {
            ui.label(ui_kit::text_muted(
                pal,
                "None: this object does not affect text flow. Pick a mode to make nearby text frames on the same page flow around it.",
            ));
            return;
        }
        ui.horizontal(|ui| {
            ui.label(ui_kit::text_label("Text on:"));
            let mut side = wrap.side;
            ui_kit::combo_box("sb_text_wrap_side_cb")
                .selected_text(side.label())
                .width(120.0_f32)
                .show_ui(ui, |ui| {
                    for choice in [
                        crate::model::TextWrapSide::BothSides,
                        crate::model::TextWrapSide::LeftSide,
                        crate::model::TextWrapSide::RightSide,
                        crate::model::TextWrapSide::LargestGap,
                    ] {
                        changed |= ui
                            .selectable_value(&mut side, choice, choice.label())
                            .changed();
                    }
                });
            if side != wrap.side {
                wrap.side = side;
                changed = true;
            }
        });
        ui.label(ui_kit::text_label("Distance from object:"));
        ui.horizontal(|ui| {
            ui.label("Top:");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut wrap.top_pt)
                        .speed(0.25_f32)
                        .clamp_range(0.0_f32..=1000.0_f32)
                        .suffix(" pt"),
                )
                .changed();
            ui.label("Bottom:");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut wrap.bottom_pt)
                        .speed(0.25_f32)
                        .clamp_range(0.0_f32..=1000.0_f32)
                        .suffix(" pt"),
                )
                .changed();
        });
        ui.horizontal(|ui| {
            ui.label("Left:");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut wrap.left_pt)
                        .speed(0.25_f32)
                        .clamp_range(0.0_f32..=1000.0_f32)
                        .suffix(" pt"),
                )
                .changed();
            ui.label("Right:");
            changed |= ui
                .add(
                    egui::DragValue::new(&mut wrap.right_pt)
                        .speed(0.25_f32)
                        .clamp_range(0.0_f32..=1000.0_f32)
                        .suffix(" pt"),
                )
                .changed();
        });
        if ui_kit::ghost_button(ui, pal, Some(icons::ROTATE_CCW), "Reset distances to 6 pt")
            .clicked()
        {
            wrap.top_pt = crate::model::DEFAULT_TEXT_WRAP_DISTANCE_PT;
            wrap.bottom_pt = crate::model::DEFAULT_TEXT_WRAP_DISTANCE_PT;
            wrap.left_pt = crate::model::DEFAULT_TEXT_WRAP_DISTANCE_PT;
            wrap.right_pt = crate::model::DEFAULT_TEXT_WRAP_DISTANCE_PT;
            changed = true;
        }
        let detail = match wrap.mode {
            crate::model::TextWrapMode::Square => {
                "Square: text wraps around the object's bounding box. Distances expand the exclusion."
            }
            crate::model::TextWrapMode::Tight => {
                "Tight: uses an Ellipse/Circle silhouette where applicable; other objects use their bounds."
            }
            crate::model::TextWrapMode::Contour => {
                "Contour: approximates Ellipse/Circle outlines; images, frames and other shapes fall back to bounds (image alpha is not sampled)."
            }
            crate::model::TextWrapMode::Jump => {
                "Jump: text skips the object's full vertical band and resumes at full width below it."
            }
            crate::model::TextWrapMode::None => "",
        };
        ui.label(ui_kit::text_muted(pal, detail));
        ui.label(ui_kit::text_muted(
            pal,
            "Applies to text frames on this page through the shared layout (canvas, preflight, PDF). The inline editor does not preview wrapping. Same-story frames never wrap around themselves.",
        ));
    });
    changed
}

#[cfg(test)]
mod ui_helper_tests {
    use super::*;

    #[test]
    fn top_level_menu_height_is_bounded_by_screen_height() {
        assert_eq!(menu_scroll_max_height(720.0_f32), 640.0_f32);
        assert_eq!(menu_scroll_max_height(300.0_f32), 240.0_f32);
        assert_eq!(menu_scroll_max_height(0.0_f32), 240.0_f32);
    }

    #[test]
    fn print_setup_dialog_leaves_vertical_screen_room() {
        assert_eq!(print_setup_dialog_height(835.0_f32), 560.0_f32);
        assert_eq!(print_setup_dialog_height(600.0_f32), 460.0_f32);
        assert!(print_setup_dialog_height(900.0_f32) < 900.0_f32);
    }

    #[test]
    fn drop_overlay_stays_a_compact_centered_card() {
        assert_eq!(drop_overlay_content_width(1400.0_f32), 340.0_f32);
        assert_eq!(drop_overlay_content_width(900.0_f32), 340.0_f32);
        assert_eq!(drop_overlay_content_width(400.0_f32), 280.0_f32);
        assert_eq!(drop_overlay_content_width(200.0_f32), 240.0_f32);
    }

    #[test]
    fn print_custom_paper_format_clamps_to_bounded_points() {
        match print_custom_paper_format(4.0_f32 * POINTS_PER_INCH, 6.0_f32 * POINTS_PER_INCH) {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => {
                assert!((width_pt - 4.0_f32 * POINTS_PER_INCH).abs() < 1e-3_f32);
                assert!((height_pt - 6.0_f32 * POINTS_PER_INCH).abs() < 1e-3_f32);
            }
            other => panic!("expected custom format, got {other:?}"),
        }
        match print_custom_paper_format(0.0_f32, f32::NAN) {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => {
                assert!((width_pt - 0.25_f32 * POINTS_PER_INCH).abs() < 1e-3_f32);
                assert!((height_pt - 11.0_f32 * POINTS_PER_INCH).abs() < 1e-3_f32);
            }
            other => panic!("expected custom format, got {other:?}"),
        }
        match print_custom_paper_format(9999.0_f32 * POINTS_PER_INCH, 0.1_f32 * POINTS_PER_INCH) {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => {
                assert!((width_pt - 120.0_f32 * POINTS_PER_INCH).abs() < 1e-3_f32);
                assert!((height_pt - 0.25_f32 * POINTS_PER_INCH).abs() < 1e-3_f32);
            }
            other => panic!("expected custom format, got {other:?}"),
        }
    }

    #[test]
    fn mixed_tile_passport_preset_auto_crops() {
        assert_eq!(
            MixedTilePreset::Passport.size_pt(),
            (MIXED_TILE_PASSPORT_W_PT, MIXED_TILE_PASSPORT_H_PT)
        );
        assert!(MixedTilePreset::Passport.fill());
        let spec = MixedTilePreset::Passport.to_spec(2);
        assert_eq!(spec.source_page_idx, 2);
        assert_eq!(spec.width_pt, MIXED_TILE_PASSPORT_W_PT);
        assert_eq!(spec.height_pt, MIXED_TILE_PASSPORT_H_PT);
        assert!(spec.fill);
        assert!(!MixedTilePreset::OneInch.fill());
        assert!(!MixedTilePreset::TwoInch.fill());
        assert!(!MixedTilePreset::Custom.fill());
    }

    #[test]
    fn custom_crop_aspect_accepts_only_positive_finite_dimensions() {
        assert_eq!(
            custom_crop_aspect(21.0_f32, 9.0_f32),
            Some(21.0_f32 / 9.0_f32)
        );
        assert_eq!(
            custom_crop_aspect(16.0_f32, 9.0_f32),
            Some(16.0_f32 / 9.0_f32)
        );
        assert!(custom_crop_aspect(0.0_f32, 9.0_f32).is_none());
        assert!(custom_crop_aspect(16.0_f32, 0.0_f32).is_none());
        assert!(custom_crop_aspect(-1.0_f32, 9.0_f32).is_none());
        assert!(custom_crop_aspect(f32::NAN, 9.0_f32).is_none());
        assert!(custom_crop_aspect(f32::INFINITY, 9.0_f32).is_none());
    }

    #[test]
    fn modal_flags_default_to_closed() {
        assert!(!any_dialog_flag(&DialogFlags::default()));
    }

    #[test]
    fn image_adjustment_group_flags_track_defaults_and_each_group() {
        let defaults = ImageAdjustments::default();
        assert_eq!(
            image_adjustment_group_flags(&defaults),
            ImageAdjustmentGroupFlags::default()
        );

        let mut light = defaults;
        light.brightness = 10.0_f32;
        let flags = image_adjustment_group_flags(&light);
        assert!(flags.light_color);
        assert!(!flags.detail_effects);
        assert!(!flags.geometry);
        assert!(!flags.color_grading);
        assert!(!flags.mask_levels);

        let mut detail = defaults;
        detail.sharpen = 10.0_f32;
        let flags = image_adjustment_group_flags(&detail);
        assert!(!flags.light_color);
        assert!(flags.detail_effects);
        assert!(!flags.geometry);
        assert!(!flags.color_grading);
        assert!(!flags.mask_levels);

        let mut geometry = defaults;
        geometry.straighten_deg = 8.0_f32;
        let flags = image_adjustment_group_flags(&geometry);
        assert!(!flags.light_color);
        assert!(!flags.detail_effects);
        assert!(flags.geometry);
        assert!(!flags.color_grading);
        assert!(!flags.mask_levels);

        let mut grading = defaults;
        grading.overlay_opacity = 25.0_f32;
        let flags = image_adjustment_group_flags(&grading);
        assert!(!flags.light_color);
        assert!(!flags.detail_effects);
        assert!(!flags.geometry);
        assert!(flags.color_grading);
        assert!(!flags.mask_levels);

        let mut mask = defaults;
        mask.levels_black = 5.0_f32;
        let flags = image_adjustment_group_flags(&mask);
        assert!(!flags.light_color);
        assert!(!flags.detail_effects);
        assert!(!flags.geometry);
        assert!(!flags.color_grading);
        assert!(flags.mask_levels);
    }

    #[test]
    fn auto_mode_table_edits_are_primary_only_in_multi_selections() {
        let table = |auto_row_heights: bool| -> LayoutElement {
            serde_json::from_value(serde_json::json!({
                "id": 1,
                "name": "Table 1",
                "x": 0.0,
                "y": 0.0,
                "width": 100.0,
                "height": 40.0,
                "payload": {
                    "Table": {
                        "rows": 1,
                        "cols": 1,
                        "cells": [["x"]],
                        "col_widths": [100.0],
                        "row_heights": [20.0],
                        "auto_row_heights": auto_row_heights
                    }
                }
            }))
            .unwrap()
        };
        let legacy = table(false);
        let auto = table(true);
        let mut moved_auto = auto.clone();
        moved_auto.x = 50.0;
        // Legacy table edits still propagate to the rest of the selection.
        assert!(!table_auto_rows_edit_is_primary_only(&legacy, &legacy));
        // Enabling, disabling and any edit of an auto-mode primary stay primary-only.
        assert!(table_auto_rows_edit_is_primary_only(&legacy, &auto));
        assert!(table_auto_rows_edit_is_primary_only(&auto, &legacy));
        assert!(table_auto_rows_edit_is_primary_only(&auto, &auto));
        assert!(table_auto_rows_edit_is_primary_only(&auto, &moved_auto));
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
        let variants: [fn(&mut DialogFlags); 18] = [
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
            |f| f.find_replace = true,
            |f| f.library = true,
            |f| f.spellcheck = true,
        ];
        for set in variants {
            let mut flags = DialogFlags::default();
            set(&mut flags);
            assert!(any_dialog_flag(&flags));
        }
    }

    #[test]
    fn character_style_summary_lists_character_overrides() {
        assert_eq!(
            character_style_summary(&CharacterStyleOverrides::default()),
            "No overrides"
        );
        let overrides = CharacterStyleOverrides {
            font_family: Some("Inter".to_string()),
            font_size: Some(14.5),
            font_scale: None,
            tracking_pt: None,
            word_spacing_pt: None,
            baseline_shift_pt: None,
            color: Some([10, 20, 30, 255]),
            bold: Some(true),
            italic: Some(true),
            underline: Some(true),
            strikethrough: Some(true),
        };
        assert_eq!(
            character_style_summary(&overrides),
            "Bold · Italic · Underline · Strike · 14.5 pt · Color · Font"
        );
        assert_eq!(
            character_style_summary(&CharacterStyleOverrides {
                tracking_pt: Some(1.5),
                ..Default::default()
            }),
            "1.5 pt tracking"
        );
    }

    #[test]
    fn style_manager_usage_label_reports_frames_pages_and_master() {
        assert_eq!(style_usage_label(TextStyleUsage::default()), "unused");
        assert_eq!(
            style_usage_label(TextStyleUsage {
                page_frames: 1,
                master_frames: 0,
                pages: 1,
            }),
            "1 frame · 1 page"
        );
        assert_eq!(
            style_usage_label(TextStyleUsage {
                page_frames: 3,
                master_frames: 1,
                pages: 2,
            }),
            "4 frames · 2 pages · 1 master"
        );
        assert_eq!(
            style_usage_label(TextStyleUsage {
                page_frames: 0,
                master_frames: 2,
                pages: 0,
            }),
            "2 frames · 2 master"
        );
    }

    #[test]
    fn character_style_usage_label_reports_runs_frames_pages_and_master() {
        assert_eq!(
            character_style_usage_label(CharacterStyleUsage::default()),
            "unused"
        );
        assert_eq!(
            character_style_usage_label(CharacterStyleUsage {
                runs: 1,
                page_frames: 1,
                master_frames: 0,
                pages: 1,
            }),
            "1 run · 1 frame · 1 page"
        );
        assert_eq!(
            character_style_usage_label(CharacterStyleUsage {
                runs: 4,
                page_frames: 2,
                master_frames: 1,
                pages: 2,
            }),
            "4 runs · 3 frames · 2 pages · 1 master"
        );
        assert_eq!(
            character_style_usage_label(CharacterStyleUsage {
                runs: 2,
                page_frames: 0,
                master_frames: 2,
                pages: 0,
            }),
            "2 runs · 2 frames · 2 master"
        );
    }

    #[test]
    fn character_style_delete_effect_label_reports_cleared_runs_and_frames() {
        assert_eq!(
            character_style_delete_effect_label(CharacterStyleUsage::default()),
            "no inline runs"
        );
        assert_eq!(
            character_style_delete_effect_label(CharacterStyleUsage {
                runs: 1,
                page_frames: 1,
                master_frames: 0,
                pages: 1,
            }),
            "1 inline run in 1 frame cleared"
        );
        assert_eq!(
            character_style_delete_effect_label(CharacterStyleUsage {
                runs: 3,
                page_frames: 2,
                master_frames: 1,
                pages: 2,
            }),
            "3 inline runs in 3 frames cleared"
        );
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
        assert_eq!(
            booklet_landscape_target(PageFormat::A5Portrait),
            PageFormat::A5Landscape
        );
        assert_eq!(
            booklet_landscape_target(PageFormat::A6Portrait),
            PageFormat::A6Landscape
        );
        assert_eq!(
            booklet_landscape_target(PageFormat::Photo3RPortrait),
            PageFormat::Photo3RLandscape
        );
        assert_eq!(
            booklet_landscape_target(PageFormat::Photo10RPortrait),
            PageFormat::Photo10RLandscape
        );
        match booklet_landscape_target(PageFormat::Tabloid) {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => assert!(width_pt > height_pt),
            other => panic!("expected landscape custom Tabloid, got {:?}", other),
        }
        assert_eq!(
            booklet_landscape_target(PageFormat::PvcIdSheet),
            PageFormat::PvcIdSheetLandscape
        );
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
    fn print_orientation_keeps_paired_pvc_id_sheet_presets() {
        assert_eq!(
            print_orientation_target(PageFormat::PvcIdSheet, false),
            PageFormat::PvcIdSheetLandscape
        );
        assert_eq!(
            print_orientation_target(PageFormat::PvcIdSheetLandscape, true),
            PageFormat::PvcIdSheet
        );
        assert_eq!(
            print_orientation_target(PageFormat::PvcIdSheet, true),
            PageFormat::PvcIdSheet
        );
        assert_eq!(
            print_orientation_target(PageFormat::PvcIdSheetLandscape, false),
            PageFormat::PvcIdSheetLandscape
        );
        assert_eq!(
            print_orientation_target(PageFormat::A4Portrait, false),
            PageFormat::A4Landscape
        );
        assert_eq!(
            print_orientation_target(
                PageFormat::Custom {
                    width_pt: 300.0_f32 * POINTS_PER_MM,
                    height_pt: 200.0_f32 * POINTS_PER_MM,
                },
                true
            ),
            PageFormat::PvcIdSheet
        );
    }

    #[test]
    fn cutting_bleed_preview_shows_final_and_enlarged_print_sizes() {
        let doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: 86.0_f32 * POINTS_PER_MM,
            height_pt: 54.0_f32 * POINTS_PER_MM,
        });
        let mut settings = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MultipleCopiesPerSheet,
            cutting_bleed_pt: POINTS_PER_MM,
            ..PrintSetupSettings::default()
        };
        let (final_dim, print_dim, mixed) = cutting_bleed_preview_sizes(&settings, &doc);
        assert!(!mixed);
        assert!((final_dim.x / POINTS_PER_MM - 86.0).abs() < 1e-3);
        assert!((final_dim.y / POINTS_PER_MM - 54.0).abs() < 1e-3);
        assert!((print_dim.x / POINTS_PER_MM - 88.0).abs() < 1e-3);
        assert!((print_dim.y / POINTS_PER_MM - 56.0).abs() < 1e-3);

        settings.layout_mode = PrintLayoutMode::MixedTiles;
        settings.mixed_tiles = vec![MixedTileSpec {
            source_page_idx: 0,
            width_pt: 86.0_f32 * POINTS_PER_MM,
            height_pt: 54.0_f32 * POINTS_PER_MM,
            copies: 1,
            fill: true,
        }];
        let (_, print_dim, mixed) = cutting_bleed_preview_sizes(&settings, &doc);
        assert!(mixed);
        assert!((print_dim.x / POINTS_PER_MM - 88.0).abs() < 1e-3);
        assert!((print_dim.y / POINTS_PER_MM - 56.0).abs() < 1e-3);

        for mode in [PrintLayoutMode::OnePagePerSheet, PrintLayoutMode::Booklet] {
            settings.layout_mode = mode;
            let (final_dim, print_dim, _) = cutting_bleed_preview_sizes(&settings, &doc);
            assert_eq!(
                print_dim, final_dim,
                "{mode:?} must not enlarge pages for cutting bleed"
            );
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

    fn word_style_frame(
        id: ElementId,
        text: &str,
        style: TextStyle,
        paragraph_style_id: Option<u64>,
        flow_prev: Option<ElementId>,
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Frame {id}"),
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 80.0,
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
                padding_pt: [2.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    #[test]
    fn navigation_headings_use_named_styles_and_bold_large_fallback() {
        let mut doc = PublisherDocument::default();
        doc.text_styles.push(DocumentTextStyle {
            id: 900,
            name: "Heading 2".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        });
        let named = word_style_frame(1, "Section title", TextStyle::default(), Some(900), None);
        assert_eq!(heading_level_for_frame(&doc, &named), Some(2));
        let title_style = |name: &str| DocumentTextStyle {
            id: 901,
            name: name.to_string(),
            style: TextStyle::default(),
            ..Default::default()
        };
        doc.text_styles.push(title_style("Title"));
        let title = word_style_frame(2, "Book Title", TextStyle::default(), Some(901), None);
        assert_eq!(heading_level_for_frame(&doc, &title), Some(0));
        let big = TextStyle {
            font_size: 30.0,
            bold: true,
            ..TextStyle::default()
        };
        let heuristic = word_style_frame(3, "Big bold heading", big, None, None);
        assert_eq!(heading_level_for_frame(&doc, &heuristic), Some(1));
        let body = word_style_frame(4, "Normal body text", TextStyle::default(), None, None);
        assert_eq!(heading_level_for_frame(&doc, &body), None);
        let continuation =
            word_style_frame(5, "Continues", TextStyle::default(), Some(900), Some(1));
        assert_eq!(heading_level_for_frame(&doc, &continuation), None);

        // Navigation list is sorted by page then y and skips empty/continuation frames.
        for frame in [named, title, heuristic, body, continuation] {
            doc.pages[0].elements.insert(frame.id, frame);
        }
        let hits = navigation_headings(&doc);
        assert_eq!(hits.len(), 3);
        assert!(hits.iter().all(|(page, _, _, _)| *page == 0));
        assert!(hits.iter().all(|(_, _, level, _)| *level <= 2));
    }

    #[test]
    fn document_statistics_counts_text_and_table_cells() {
        let mut doc = PublisherDocument::default();
        let frame = word_style_frame(1, "Hello world\nAgain", TextStyle::default(), None, None);
        doc.pages[0].elements.insert(1, frame);
        let table = LayoutElement {
            id: 2,
            name: "Table".to_string(),
            x: 0.0,
            y: 200.0,
            width: 240.0,
            height: 80.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: 1,
                cols: 2,
                cells: vec![vec!["One cell".to_string(), "Two words".to_string()]],
                col_widths: vec![120.0, 120.0],
                row_heights: vec![40.0],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 4.0,
                border_color: [0, 0, 0, 255],
                border_width: 0.5,
                header_fill: None,
                alt_row_fill: None,
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
            smart_connector: None,

            vector_path: None,
        };
        doc.pages[0].elements.insert(2, table);
        let stats = document_statistics(&doc);
        assert_eq!(stats.pages, 1);
        assert_eq!(stats.text_frames, 1);
        assert_eq!(stats.tables, 1);
        assert_eq!(stats.words, 7);
        assert_eq!(
            stats.characters,
            "Hello world\nAgain".chars().count() + "One cellTwo words".chars().count()
        );
    }

    #[test]
    fn direct_override_summary_lists_changes_and_matches() {
        let named = TextStyle::default();
        assert!(direct_format_overrides_summary(&named, &named).contains("matches"));
        let frame = TextStyle {
            font_size: 21.0,
            bold: true,
            space_before_pt: 3.0,
            space_after_pt: 7.0,
            ..TextStyle::default()
        };
        let summary = direct_format_overrides_summary(&frame, &named);
        assert!(summary.contains("size") && summary.contains("bold"));
        assert!(summary.contains("space before") && summary.contains("space after"));
    }
}
