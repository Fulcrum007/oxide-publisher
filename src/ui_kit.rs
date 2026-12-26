//! Shared UI kit for the v1.4 "calm pro tool" design pass.
//!
//! The kit is intentionally small: a typographic scale, consistent icon/command buttons,
//! collapsing inspector sections, cards, badges and dialog framing. Panels should prefer these
//! helpers over one-off RGB values and ad-hoc sizes so light/dark parity and hit targets stay
//! consistent. Colours come from [`crate::theme::StudioPalette`] semantic tokens.

use crate::theme::tokens::*;
use crate::theme::{semibold_font, StudioPalette};
use eframe::egui;

// ============================================================================
// Typography
// ============================================================================

pub fn text_body(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).size(TYPE_BODY)
}

pub fn text_label(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).size(TYPE_LABEL)
}

pub fn text_caption(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).size(TYPE_CAPTION)
}

/// Label-above slider cell for narrow panels and dialogs. egui's default Slider puts its text
/// after the value box, so long labels run into the next column or off the panel. Keep the
/// label on its own line and size the track to the available cell width.
pub fn labeled_slider(ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>) -> egui::Response {
    let label_response = ui.label(text_caption(label));
    let old_slider_width = ui.spacing().slider_width;
    ui.spacing_mut().slider_width = (ui.available_width() - 78.0_f32).clamp(64.0_f32, 220.0_f32);
    // The caller's label is already painted above; clear any inline text so a stale Slider label
    // can never reintroduce the overflow this helper exists to prevent.
    let response = ui.add(slider.text("")).labelled_by(label_response.id);
    ui.spacing_mut().slider_width = old_slider_width;
    response
}

/// Compact collapsible subsection for long inspector groups. The id salt keeps each group's
/// open/closed state independent and lets egui remember it for the session.
pub fn subsection<R>(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    default_open: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let heading = egui::RichText::new(title)
        .size(TYPE_LABEL)
        .font(semibold_font(TYPE_LABEL));
    egui::CollapsingHeader::new(heading)
        .id_source(("inspect_subsection", id_salt))
        .default_open(default_open)
        .show(ui, |ui| {
            ui.add_space(SPACE_1);
            add_contents(ui)
        })
        .body_returned
}

/// Label for a standalone dropdown/menu button. UI code should use this instead of manually
/// appending different triangle glyphs, so every dropdown uses the same Phosphor chevron.
pub fn dropdown_label(text: &str) -> String {
    format!("{text} {}", crate::icons::CHEVRON_DOWN)
}

pub fn dropdown_label_with_icon(icon: &str, text: &str) -> String {
    format!("{icon}  {text} {}", crate::icons::CHEVRON_DOWN)
}

fn dropdown_chevron_icon(
    ui: &egui::Ui,
    rect: egui::Rect,
    visuals: &egui::style::WidgetVisuals,
    _is_open: bool,
    _above_or_below: egui::AboveOrBelow,
) {
    let size = (rect.height() * 0.8_f32).clamp(10.0_f32, 14.0_f32);
    let _ = ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        crate::icons::CHEVRON_DOWN,
        egui::FontId::proportional(size),
        visuals.fg_stroke.color,
    );
}

/// Dropdown selection widget with the same chevron glyph as toolbar menu buttons.
pub fn combo_box(id_source: impl std::hash::Hash) -> egui::ComboBox {
    egui::ComboBox::from_id_source(id_source).icon(dropdown_chevron_icon)
}

pub fn text_section(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .size(TYPE_SECTION)
        .font(semibold_font(TYPE_SECTION))
}

pub fn text_title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .size(TYPE_TITLE)
        .font(semibold_font(TYPE_TITLE))
}

pub fn text_display(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .size(TYPE_DISPLAY)
        .font(semibold_font(TYPE_DISPLAY))
}

/// Muted caption/label text. Use for helper copy, units and secondary metadata.
pub fn text_muted(pal: &StudioPalette, text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .size(TYPE_CAPTION)
        .color(pal.text_muted)
}

pub fn text_muted_body(pal: &StudioPalette, text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .size(TYPE_SMALL)
        .color(pal.text_muted)
}

pub fn text_accent(pal: &StudioPalette, text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .size(TYPE_LABEL)
        .font(semibold_font(TYPE_LABEL))
        .color(pal.accent)
}

/// A compact icon label used inside headings and menu rows.
pub fn icon_text(icon: &str, text: impl AsRef<str>) -> egui::RichText {
    egui::RichText::new(format!("{icon}  {}", text.as_ref())).size(TYPE_LABEL)
}

// ============================================================================
// Buttons
// ============================================================================

/// Borderless icon button with explicit hover/active/focus states and keyboard activation
/// (Enter/Space when focused). Returns `true` when clicked.
pub fn icon_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: &str,
    tooltip: &str,
    active: bool,
) -> bool {
    icon_button_enabled(ui, pal, icon, tooltip, active, true)
}

pub fn icon_button_enabled(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: &str,
    tooltip: &str,
    active: bool,
    enabled: bool,
) -> bool {
    let interactive = enabled && ui.is_enabled();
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
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, tooltip));
    let response = response.on_hover_text(tooltip);
    let key_activate =
        focused && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
    interactive && (response.clicked() || key_activate)
}

#[allow(clippy::too_many_arguments)]
fn styled_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon_label: Option<(&str, &str)>,
    text: &str,
    fill: egui::Color32,
    hover_fill: egui::Color32,
    active_fill: egui::Color32,
    stroke: egui::Stroke,
    text_color: egui::Color32,
    min_height: f32,
) -> egui::Response {
    let label = match icon_label {
        Some((icon, label)) => format!("{icon}  {label}"),
        None => text.to_string(),
    };
    let enabled = ui.is_enabled();
    let (fill, hover_fill, active_fill, stroke, text_color) = if enabled {
        (fill, hover_fill, active_fill, stroke, text_color)
    } else {
        (
            pal.surface,
            pal.surface,
            pal.surface,
            egui::Stroke::new(1.0_f32, pal.border),
            pal.text_disabled,
        )
    };
    ui.scope(|ui| {
        let visuals = &mut ui.style_mut().visuals.widgets;
        visuals.inactive.weak_bg_fill = fill;
        visuals.inactive.bg_fill = fill;
        visuals.inactive.bg_stroke = stroke;
        visuals.inactive.fg_stroke = egui::Stroke::new(1.0_f32, text_color);
        visuals.hovered.weak_bg_fill = hover_fill;
        visuals.hovered.bg_fill = hover_fill;
        visuals.hovered.bg_stroke = egui::Stroke::new(1.0_f32, pal.focus_ring);
        visuals.hovered.fg_stroke = egui::Stroke::new(1.0_f32, text_color);
        visuals.active.weak_bg_fill = active_fill;
        visuals.active.bg_fill = active_fill;
        visuals.active.bg_stroke = egui::Stroke::new(1.0_f32, pal.focus_ring);
        visuals.active.fg_stroke = egui::Stroke::new(1.0_f32, text_color);
        let button = egui::Button::new(
            egui::RichText::new(label)
                .size(TYPE_LABEL)
                .font(semibold_font(TYPE_LABEL))
                .color(text_color),
        )
        .min_size(egui::vec2(0.0_f32, min_height))
        .rounding(egui::Rounding::same(RADIUS_MD))
        // Buttons in wrapping rows must move as a unit rather than squeezing their label into a
        // one-character column (the classic "Delete" rendered vertically at the panel edge).
        .wrap(false);
        ui.add(button)
    })
    .inner
}

/// Primary action: one per surface. Uses the accent fill with an accessible on-accent ink.
pub fn primary_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: Option<&str>,
    label: &str,
) -> egui::Response {
    styled_button(
        ui,
        pal,
        icon.map(|i| (i, label)),
        label,
        pal.accent,
        pal.accent_hover,
        pal.accent_hover,
        egui::Stroke::new(1.0_f32, pal.accent),
        pal.on_accent,
        ROW_DEFAULT,
    )
}

pub fn secondary_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: Option<&str>,
    label: &str,
) -> egui::Response {
    styled_button(
        ui,
        pal,
        icon.map(|i| (i, label)),
        label,
        pal.surface,
        pal.surface_hover,
        pal.surface_active,
        egui::Stroke::new(1.0_f32, pal.border),
        pal.text_main,
        ROW_DEFAULT,
    )
}

pub fn ghost_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: Option<&str>,
    label: &str,
) -> egui::Response {
    styled_button(
        ui,
        pal,
        icon.map(|i| (i, label)),
        label,
        egui::Color32::TRANSPARENT,
        pal.surface_hover,
        pal.surface_active,
        egui::Stroke::NONE,
        pal.text_main,
        ROW_DEFAULT,
    )
}

pub fn danger_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: Option<&str>,
    label: &str,
) -> egui::Response {
    styled_button(
        ui,
        pal,
        icon.map(|i| (i, label)),
        label,
        pal.surface,
        pal.danger.gamma_multiply(0.14_f32),
        pal.danger.gamma_multiply(0.20_f32),
        egui::Stroke::new(1.0_f32, pal.danger.gamma_multiply(0.55_f32)),
        pal.danger,
        ROW_DEFAULT,
    )
}

/// Toolbar button that carries an icon and a short label. Active state is a soft accent chip,
/// never a saturated block that competes with the canvas.
pub fn toolbar_button(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: &str,
    label: &str,
    tooltip: &str,
    active: bool,
) -> egui::Response {
    let text = if active {
        egui::RichText::new(format!("{icon}  {label}"))
            .size(TYPE_LABEL)
            .font(semibold_font(TYPE_LABEL))
            .color(pal.accent)
    } else {
        egui::RichText::new(format!("{icon}  {label}")).size(TYPE_LABEL)
    };
    let button = egui::Button::new(text)
        .min_size(egui::vec2(0.0_f32, ROW_TOOLBAR))
        .rounding(egui::Rounding::same(RADIUS_SM))
        .wrap(false);
    let button = if active {
        button
            .fill(pal.accent_soft)
            .stroke(egui::Stroke::new(1.0_f32, pal.accent))
    } else {
        button
    };
    ui.add(button).on_hover_text(tooltip)
}

/// Menu row with a leading icon and optional right-aligned shortcut.
pub fn menu_item(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    shortcut: Option<&str>,
) -> egui::Response {
    // Menus must size to their longest row rather than wrapping long labels into two lines.
    let mut button = egui::Button::new(format!("{icon}  {label}")).wrap(false);
    if let Some(shortcut) = shortcut {
        button = button.shortcut_text(shortcut);
    }
    ui.add(button)
}

/// Icon-only menu row for compact overflow menus.
pub fn menu_icon_item(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    shortcut: Option<&str>,
) -> egui::Response {
    menu_item(ui, icon, label, shortcut)
}

/// Full-width, left-aligned sidebar navigation row (used for tool/page lists).
pub fn nav_row(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: &str,
    label: &str,
    active: bool,
) -> egui::Response {
    let text = egui::RichText::new(format!("{icon}  {label}"))
        .size(TYPE_LABEL)
        .color(if active { pal.accent } else { pal.text_main });
    let mut button = egui::Button::new(text)
        .min_size(egui::vec2(ui.available_width(), ROW_DEFAULT))
        .rounding(egui::Rounding::same(RADIUS_MD))
        .wrap(false);
    if active {
        button = button
            .fill(pal.accent_soft)
            .stroke(egui::Stroke::new(1.0_f32, pal.accent));
    } else {
        button = button
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::NONE);
    }
    ui.add(button)
}

// ============================================================================
// Cards, sections, badges and empty states
// ============================================================================

/// A quiet card surface: used for inspector groups, previews and callouts.
pub fn card<R>(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::none()
        .fill(pal.surface)
        .stroke(egui::Stroke::new(1.0_f32, pal.border))
        .rounding(egui::Rounding::same(RADIUS_MD))
        .inner_margin(egui::Margin::same(SPACE_3))
        .show(ui, add_contents)
}

/// Inspector section with an icon heading and consistent spacing.
pub fn section<R>(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    icon: &str,
    title: &str,
    default_open: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let heading = egui::RichText::new(format!("{icon}  {title}"))
        .size(TYPE_SECTION)
        .font(semibold_font(TYPE_SECTION))
        .color(pal.text_main);
    ui.spacing_mut().item_spacing.y = SPACE_1;
    let response = egui::CollapsingHeader::new(heading)
        .default_open(default_open)
        .show(ui, |ui| {
            ui.add_space(SPACE_1);
            let value = add_contents(ui);
            ui.add_space(SPACE_1);
            value
        });
    ui.spacing_mut().item_spacing.y = SPACE_1 + 2.0_f32;
    response.body_returned
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

pub fn badge(
    ui: &mut egui::Ui,
    pal: &StudioPalette,
    label: &str,
    tone: BadgeTone,
) -> egui::Response {
    let (fill, ink) = match tone {
        BadgeTone::Neutral => (pal.badge_bg, pal.text_muted),
        BadgeTone::Accent => (pal.accent_soft, pal.accent),
        BadgeTone::Success => (pal.success.gamma_multiply(0.14_f32), pal.success),
        BadgeTone::Warning => (pal.warning.gamma_multiply(0.16_f32), pal.warning),
        BadgeTone::Danger => (pal.danger.gamma_multiply(0.14_f32), pal.danger),
    };
    egui::Frame::none()
        .fill(fill)
        .rounding(egui::Rounding::same(RADIUS_SM))
        .inner_margin(egui::Margin::symmetric(SPACE_2, 2.0))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(TYPE_CAPTION)
                    .font(semibold_font(TYPE_CAPTION))
                    .color(ink),
            )
        })
        .inner
}

/// Friendly empty state for inspectors and previews (icon, short headline, one-line hint).
pub fn empty_state(ui: &mut egui::Ui, pal: &StudioPalette, icon: &str, title: &str, hint: &str) {
    ui.add_space(SPACE_4);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(icon)
                .size(28.0_f32)
                .color(pal.text_muted),
        );
        ui.add_space(SPACE_2);
        ui.label(
            egui::RichText::new(title)
                .size(TYPE_LABEL)
                .font(semibold_font(TYPE_LABEL))
                .color(pal.text_main),
        );
        ui.add_space(SPACE_1);
        ui.label(
            egui::RichText::new(hint)
                .size(TYPE_CAPTION)
                .color(pal.text_muted),
        );
    });
    ui.add_space(SPACE_4);
}

/// Thin vertical rule for toolbar groups.
pub fn toolbar_separator(ui: &mut egui::Ui) {
    ui.add_space(SPACE_1);
    ui.separator();
    ui.add_space(SPACE_1);
}

/// Horizontal rule with breathing room inside inspector/panel content.
pub fn section_rule(ui: &mut egui::Ui) {
    ui.add_space(SPACE_2);
    ui.separator();
    ui.add_space(SPACE_2);
}

// ============================================================================
// Dialogs
// ============================================================================

/// Default top-left position that centers a compact window in the current viewport.
/// Using a default position (instead of an anchor) keeps the window draggable.
pub fn centered_window_pos(ctx: &egui::Context, size: egui::Vec2) -> egui::Pos2 {
    let screen = ctx.input(|input| input.screen_rect());
    let pos = screen.center() - size * 0.5_f32;
    egui::pos2(pos.x.max(screen.left()), pos.y.max(screen.top()))
}

/// Consistent modal-style window: icon + title, fixed width, comfortable padding, standard
/// close button and centered placement. The caller owns the `open` flag (for X/Esc handling
/// outside this helper) and the action buttons in the footer.
#[allow(clippy::too_many_arguments)]
pub fn dialog_window<R>(
    ctx: &egui::Context,
    id: &str,
    icon: &str,
    title: &str,
    width: f32,
    resizable: bool,
    open: &mut bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    dialog_window_impl(
        ctx,
        id,
        icon,
        title,
        width,
        resizable,
        Some(open),
        None,
        false,
        add_contents,
    )
}

/// Dialog with a consistent preferred height as well as width. Use this for multi-section
/// dialogs (Preferences, Help Center) so they do not stretch to fill the screen or jump height
/// when switching tabs. Dimensions are clamped to the current viewport.
#[allow(clippy::too_many_arguments)]
pub fn dialog_window_sized<R>(
    ctx: &egui::Context,
    id: &str,
    icon: &str,
    title: &str,
    width: f32,
    height: f32,
    resizable: bool,
    open: &mut bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    dialog_window_impl(
        ctx,
        id,
        icon,
        title,
        width,
        resizable,
        Some(open),
        Some(height),
        false,
        add_contents,
    )
}

/// Same framing as [`dialog_window`], but with **no title-bar close button**. Use this for
/// mandatory decisions (e.g. the startup recovery prompt) where the user must pick an explicit
/// action; an inert X would be a dead control and is exactly the kind of fake affordance the
/// design pass is trying to remove. The caller keeps showing the window until its own state says
/// otherwise.
pub fn dialog_window_modal<R>(
    ctx: &egui::Context,
    id: &str,
    icon: &str,
    title: &str,
    width: f32,
    resizable: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    dialog_window_impl(
        ctx,
        id,
        icon,
        title,
        width,
        resizable,
        None,
        None,
        true,
        add_contents,
    )
}

#[allow(clippy::too_many_arguments)]
fn dialog_window_impl<R>(
    ctx: &egui::Context,
    id: &str,
    icon: &str,
    title: &str,
    width: f32,
    resizable: bool,
    open: Option<&mut bool>,
    height: Option<f32>,
    center_locked: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let screen = ctx.input(|input| input.screen_rect());
    let width = width.clamp(320.0_f32, (screen.width() - 32.0_f32).max(320.0_f32));
    let height =
        height.map(|height| height.clamp(200.0_f32, (screen.height() - 80.0_f32).max(200.0_f32)));
    let default_pos = centered_window_pos(ctx, egui::vec2(width, height.unwrap_or(420.0_f32)));
    let title = egui::RichText::new(format!("{icon}  {title}"))
        .size(TYPE_TITLE)
        .font(semibold_font(TYPE_TITLE));
    let frame = egui::Frame::window(&ctx.style())
        .inner_margin(egui::Margin::same(SPACE_4))
        .rounding(egui::Rounding::same(RADIUS_LG));
    let mut window = egui::Window::new(title)
        .id(egui::Id::new(id))
        .collapsible(false)
        .resizable(resizable)
        .default_width(width)
        .min_width(width);
    if let Some(height) = height {
        window = window
            .default_height(height)
            .min_height((height * 0.8_f32).max(200.0_f32))
            .max_height(height);
    }
    window = if center_locked {
        window
            .anchor(egui::Align2::CENTER_CENTER, [0.0_f32, 0.0_f32])
            .frame(frame)
    } else {
        window.default_pos(default_pos).movable(true).frame(frame)
    };
    if let Some(open) = open {
        window = window.open(open);
    }
    window
        .show(ctx, |ui| {
            ui.set_width((width - SPACE_4 * 2.0_f32).max(200.0_f32));
            add_contents(ui)
        })
        .and_then(|response| response.inner)
}

/// Standard dialog footer: right-aligned action row with a separator above.
/// Because egui lays out right-to-left, add the primary button first and Cancel/Close second.
pub fn dialog_footer(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(SPACE_3);
    ui.separator();
    ui.add_space(SPACE_2);
    ui.with_layout(
        egui::Layout::right_to_left(egui::Align::Center),
        add_contents,
    );
}

/// Small keyboard hint rendered as a muted label, e.g. `Ctrl+Shift+S`.
pub fn shortcut_hint(ui: &mut egui::Ui, pal: &StudioPalette, keys: &str) {
    ui.label(
        egui::RichText::new(keys)
            .size(TYPE_CAPTION)
            .monospace()
            .color(pal.text_muted),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons;

    #[test]
    fn dropdown_labels_share_one_chevron_suffix() {
        let plain = dropdown_label("Presets");
        assert!(plain.starts_with("Presets "));
        assert!(plain.ends_with(icons::CHEVRON_DOWN));

        let with_icon = dropdown_label_with_icon(icons::FADERS, "Adjust");
        assert!(with_icon.starts_with(icons::FADERS));
        assert!(with_icon.contains("Adjust"));
        assert!(with_icon.ends_with(icons::CHEVRON_DOWN));
    }

    #[test]
    fn combo_box_uses_the_shared_chevron_icon() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0_f32, 200.0_f32),
            )),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                combo_box("dropdown_icon_test")
                    .selected_text("Original")
                    .show_ui(ui, |_ui| {});
            });
        });
        fn has_chevron(shape: &egui::Shape) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.job.text.contains(icons::CHEVRON_DOWN),
                egui::Shape::Vec(shapes) => shapes.iter().any(has_chevron),
                _ => false,
            }
        }
        assert!(output
            .shapes
            .iter()
            .any(|clipped| has_chevron(&clipped.shape)));
    }

    #[test]
    fn labeled_slider_keeps_inline_labels_out_of_narrow_cells() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0_f32, 400.0_f32),
            )),
            ..Default::default()
        };
        let mut value = 0.0_f32;
        let mut slider_rect = egui::Rect::NOTHING;
        for _ in 0..2 {
            let _ = ctx.run(input.clone(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.scope(|ui| {
                        ui.set_width(180.0_f32);
                        let cell_right = ui.max_rect().right();
                        let start_y = ui.cursor().top();
                        let old_slider_width = ui.spacing().slider_width;
                        let response = labeled_slider(
                            ui,
                            "Temperature",
                            egui::Slider::new(&mut value, -100.0_f32..=100.0_f32)
                                .text("Temperature"),
                        );
                        assert_eq!(ui.spacing().slider_width, old_slider_width);
                        assert!(
                            response.rect.top() > start_y + 4.0_f32,
                            "the control label must be on its own line above the slider"
                        );
                        assert!(
                            response.rect.right() <= cell_right + 0.5_f32,
                            "the slider and its value box must stay inside the narrow cell"
                        );
                        slider_rect = response.rect;
                    });
                });
            });
        }
        assert!(slider_rect.width() > 0.0_f32);
    }

    #[test]
    fn card_shrinks_to_its_explicit_inner_width() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        if let Some(proportional) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("SegoeSemibold".into()), proportional);
        }
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        for keys in fonts.families.values_mut() {
            if !keys.iter().any(|k| k == "phosphor") {
                keys.push("phosphor".into());
            }
        }
        ctx.set_fonts(fonts);
        let pal = crate::theme::PALETTE_LIGHT;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0_f32, 900.0_f32),
            )),
            ..Default::default()
        };
        let mut width = 0.0_f32;
        for _ in 0..2 {
            let _ = ctx.run(input.clone(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let response = card(ui, &pal, |ui| {
                        ui.set_width(440.0_f32);
                        ui.label("card content");
                    });
                    width = response.response.rect.width();
                });
            });
        }
        assert!(
            width <= 470.0_f32,
            "card should size to 440 + 24 padding, got {width}"
        );

        // A right-aligned header row inside a fixed-width card must not make the card claim the
        // full parent width. This is the spread-preview two-card layout in miniature.
        let mut header_width = 0.0_f32;
        for _ in 0..2 {
            let _ = ctx.run(input.clone(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let response = card(ui, &pal, |ui| {
                        ui.set_width(440.0_f32);
                        ui.horizontal(|ui| {
                            ui.label("Left page");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    badge(ui, &pal, "Page 1", BadgeTone::Accent);
                                },
                            );
                        });
                        ui.allocate_exact_size(
                            egui::vec2(440.0_f32, 391.0_f32),
                            egui::Sense::hover(),
                        );
                    });
                    header_width = response.response.rect.width();
                });
            });
        }
        assert!(
            header_width <= 470.0_f32,
            "header row made the 440px card {header_width}px wide"
        );
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn type_scale_keeps_captions_legible_and_ordered() {
        assert!(TYPE_CAPTION >= 10.5_f32);
        assert!(TYPE_CAPTION < TYPE_SMALL);
        assert!(TYPE_SMALL < TYPE_LABEL);
        assert!(TYPE_LABEL < TYPE_BODY);
        assert!(TYPE_BODY < TYPE_SECTION);
        assert!(TYPE_SECTION < TYPE_TITLE);
        assert!(TYPE_TITLE < TYPE_DISPLAY);
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn spacing_and_control_scale_use_a_4pt_rhythm() {
        for value in [SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_5] {
            assert!((value % 4.0_f32).abs() < f32::EPSILON);
        }
        assert!(ROW_TOOLBAR >= 24.0_f32);
        assert!(ROW_DEFAULT >= ROW_TOOLBAR);
        assert!(ICON_BUTTON >= ROW_DEFAULT);
    }

    #[test]
    fn dialog_footer_and_buttons_render_in_a_headless_context() {
        let ctx = egui::Context::default();
        // Register the custom semibold family and icon fallback exactly as startup does, so this
        // headless layout test exercises the real rich-text fonts instead of an unbound family.
        let mut fonts = egui::FontDefinitions::default();
        if let Some(proportional) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("SegoeSemibold".into()), proportional);
        }
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        for keys in fonts.families.values_mut() {
            if !keys.iter().any(|k| k == "phosphor") {
                keys.push("phosphor".into());
            }
        }
        ctx.set_fonts(fonts);
        let pal = crate::theme::PALETTE_LIGHT;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1024.0_f32, 768.0_f32),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                crate::theme::apply_studio_theme(ctx, false);
                let clicked = icon_button(ui, &pal, icons::MORE, "More actions", false);
                assert!(!clicked, "no pointer input in this frame");
                let _ = primary_button(ui, &pal, Some(icons::CHECK), "Apply");
                let _ = secondary_button(ui, &pal, None, "Cancel");
                let _ = danger_button(ui, &pal, Some(icons::TRASH), "Delete");
                let _ = toolbar_button(ui, &pal, icons::IMAGE, "Image", "Image tools", false);
                let _ = menu_item(ui, icons::EXPORT, "Export PDF", Some("Ctrl+E"));
                let _ = badge(ui, &pal, "3 selected", BadgeTone::Accent);
                let count = section(ui, &pal, icons::PROPS, "Layout", true, |ui| {
                    ui.label("X: 10");
                    7usize
                });
                assert_eq!(count, Some(7));
                let card_value = card(ui, &pal, |ui| {
                    ui.label("Card body");
                    3usize
                });
                assert_eq!(card_value.inner, 3);
                empty_state(
                    ui,
                    &pal,
                    icons::SELECT,
                    "Nothing selected",
                    "Marquee to select",
                );
                dialog_footer(ui, |ui| {
                    let _ = primary_button(ui, &pal, None, "OK");
                    let _ = secondary_button(ui, &pal, None, "Cancel");
                });
            });
        });
    }
}
