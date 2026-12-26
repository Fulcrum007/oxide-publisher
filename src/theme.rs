use crate::units::UnitSystem;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::fs;

// 2. WINDOWS CLEARTYPE FONTS & HIGH-CONTRAST STUDIO PALETTES
// ============================================================================

#[derive(Clone, Copy, Debug)]
pub struct StudioPalette {
    pub panel_bg: egui::Color32,
    pub deck_bg: egui::Color32,
    pub ribbon_bg: egui::Color32,
    pub ribbon_border: egui::Color32,
    pub canvas_bg: egui::Color32,
    pub paper_fill: egui::Color32,
    pub paper_border: egui::Color32,
    pub margin_guide: egui::Color32,
    pub column_guide: egui::Color32,
    pub center_guide: egui::Color32,
    pub baseline_guide: egui::Color32,
    pub bleed_guide: egui::Color32,
    pub user_guide: egui::Color32,
    pub ruler_bg: egui::Color32,
    pub ruler_tick: egui::Color32,
    pub snap_line: egui::Color32,
    pub selection_box: egui::Color32,
    pub handle_border: egui::Color32,
    pub accent: egui::Color32,
    pub accent_hover: egui::Color32,
    pub text_main: egui::Color32,
    pub text_muted: egui::Color32,
    pub badge_bg: egui::Color32,
    pub border: egui::Color32,
    // v1.4 design tokens: semantic surfaces and states used by the shared UI kit. Keeping these
    // on the palette (rather than scattering RGB literals) makes light/dark parity auditable.
    pub surface: egui::Color32,
    pub surface_hover: egui::Color32,
    pub surface_active: egui::Color32,
    pub input_bg: egui::Color32,
    pub accent_soft: egui::Color32,
    pub on_accent: egui::Color32,
    pub success: egui::Color32,
    pub warning: egui::Color32,
    pub danger: egui::Color32,
    pub focus_ring: egui::Color32,
    pub text_disabled: egui::Color32,
}

pub const PALETTE_LIGHT: StudioPalette = StudioPalette {
    panel_bg: egui::Color32::from_rgb(246, 248, 251), // Quiet slate-50 workspace
    deck_bg: egui::Color32::from_rgb(255, 255, 255),  // Pure white cards & panes
    ribbon_bg: egui::Color32::from_rgb(255, 255, 255), // Clean control surfaces
    ribbon_border: egui::Color32::from_rgb(226, 232, 240), // Refined slate-200 border
    canvas_bg: egui::Color32::from_rgb(229, 233, 240), // Slate pasteboard (high contrast against white page)
    paper_fill: egui::Color32::WHITE,                  // Pure white paper
    paper_border: egui::Color32::from_rgb(203, 213, 225), // Crisp slate-300 outline
    margin_guide: egui::Color32::from_rgb(8, 145, 178), // Process Cyan
    column_guide: egui::Color32::from_rgb(2, 132, 199), // Soft Blue
    center_guide: egui::Color32::from_rgb(219, 39, 119), // Precision Pink
    baseline_guide: egui::Color32::from_rgb(194, 214, 242), // Light blue baseline
    bleed_guide: egui::Color32::from_rgb(220, 38, 38), // Red Bleed
    user_guide: egui::Color32::from_rgb(37, 99, 235),  // Royal Blue User Guide
    ruler_bg: egui::Color32::from_rgb(241, 245, 249),  // Slate-100 ruler
    ruler_tick: egui::Color32::from_rgb(148, 163, 184), // Slate-400 tick marks
    snap_line: egui::Color32::from_rgb(225, 29, 72),   // Rose snap line
    selection_box: egui::Color32::from_rgb(37, 99, 235), // Blue
    handle_border: egui::Color32::from_rgb(29, 78, 216),
    accent: egui::Color32::from_rgb(37, 99, 235), // Royal blue: 5.2:1 against white
    accent_hover: egui::Color32::from_rgb(29, 78, 216),
    text_main: egui::Color32::from_rgb(15, 23, 42), // Slate-900 (ultra-crisp legibility)
    text_muted: egui::Color32::from_rgb(95, 107, 124), // 4.6:1 on white, 4.3:1 on panel
    badge_bg: egui::Color32::from_rgb(241, 245, 249),
    border: egui::Color32::from_rgb(222, 228, 236), // Hairline border
    surface: egui::Color32::from_rgb(255, 255, 255),
    surface_hover: egui::Color32::from_rgb(240, 244, 249),
    surface_active: egui::Color32::from_rgb(231, 240, 254),
    input_bg: egui::Color32::WHITE,
    accent_soft: egui::Color32::from_rgb(234, 242, 255),
    on_accent: egui::Color32::WHITE,
    success: egui::Color32::from_rgb(21, 128, 61),
    warning: egui::Color32::from_rgb(180, 83, 9),
    danger: egui::Color32::from_rgb(220, 38, 38),
    focus_ring: egui::Color32::from_rgb(37, 99, 235),
    text_disabled: egui::Color32::from_rgb(148, 163, 184),
};

pub const PALETTE_DARK: StudioPalette = StudioPalette {
    panel_bg: egui::Color32::from_rgb(25, 28, 35), // Neutral charcoal workspace
    deck_bg: egui::Color32::from_rgb(18, 20, 25),  // Deep contrasted canvas surround
    ribbon_bg: egui::Color32::from_rgb(31, 35, 43), // Elevated control surfaces
    ribbon_border: egui::Color32::from_rgb(48, 54, 66), // Hairline border
    canvas_bg: egui::Color32::from_rgb(13, 15, 19), // Immersive dark pasteboard
    paper_fill: egui::Color32::WHITE,              // Pure white paper
    paper_border: egui::Color32::from_rgb(72, 80, 95), // Subtle shadow outline
    margin_guide: egui::Color32::from_rgb(6, 182, 212), // Clean Cyan
    column_guide: egui::Color32::from_rgb(14, 165, 233), // Soft Sky Blue
    center_guide: egui::Color32::from_rgb(236, 72, 153), // Precision Pink
    baseline_guide: egui::Color32::from_rgb(51, 65, 85), // Deep Slate
    bleed_guide: egui::Color32::from_rgb(239, 68, 68), // Red Bleed
    user_guide: egui::Color32::from_rgb(96, 155, 255), // Precision Royal Blue
    ruler_bg: egui::Color32::from_rgb(21, 24, 30), // Dark ruler
    ruler_tick: egui::Color32::from_rgb(110, 124, 145), // Slate ticks
    snap_line: egui::Color32::from_rgb(251, 113, 133), // Vivid Rose snap line
    selection_box: egui::Color32::from_rgb(110, 162, 255), // Bright selection outline
    handle_border: egui::Color32::from_rgb(37, 99, 235),
    accent: egui::Color32::from_rgb(110, 162, 255), // Accent text/icons on dark: 6.6:1
    accent_hover: egui::Color32::from_rgb(138, 181, 255),
    text_main: egui::Color32::from_rgb(241, 245, 249), // Crisp anti-aliased legibility
    text_muted: egui::Color32::from_rgb(160, 172, 188), // 6.2:1 on panel
    badge_bg: egui::Color32::from_rgb(37, 42, 52),
    border: egui::Color32::from_rgb(45, 51, 63), // Hairline border
    surface: egui::Color32::from_rgb(34, 39, 48),
    surface_hover: egui::Color32::from_rgb(43, 49, 60),
    surface_active: egui::Color32::from_rgb(31, 51, 81),
    input_bg: egui::Color32::from_rgb(20, 23, 29),
    accent_soft: egui::Color32::from_rgb(31, 51, 81),
    on_accent: egui::Color32::from_rgb(11, 18, 32), // Dark ink on the bright dark-mode accent
    success: egui::Color32::from_rgb(74, 222, 128),
    warning: egui::Color32::from_rgb(251, 191, 36),
    danger: egui::Color32::from_rgb(248, 113, 113),
    focus_ring: egui::Color32::from_rgb(138, 181, 255),
    text_disabled: egui::Color32::from_rgb(105, 117, 136),
};

// ============================================================================
// DESIGN TOKENS
// ============================================================================
// A small, fixed scale shared by panels, kits and dialogs. Using a consistent 4pt rhythm and
// three control heights is what makes dense pro tools feel calm instead of merely cramped.

pub mod tokens {
    /// 4pt spacing steps.
    pub const SPACE_1: f32 = 4.0;
    pub const SPACE_2: f32 = 8.0;
    pub const SPACE_3: f32 = 12.0;
    pub const SPACE_4: f32 = 16.0;
    pub const SPACE_5: f32 = 24.0;

    /// Corner radii.
    pub const RADIUS_SM: f32 = 5.0;
    pub const RADIUS_MD: f32 = 7.0;
    pub const RADIUS_LG: f32 = 10.0;
    pub const RADIUS_PILL: f32 = 999.0;

    /// Control heights (logical points).
    pub const ROW_COMPACT: f32 = 24.0;
    pub const ROW_DEFAULT: f32 = 28.0;
    pub const ROW_TOOLBAR: f32 = 26.0;
    pub const ROW_LARGE: f32 = 34.0;
    pub const ICON_BUTTON: f32 = 28.0;
    pub const ICON_SM: f32 = 14.0;
    pub const ICON_MD: f32 = 16.0;
    pub const ICON_LG: f32 = 18.0;

    /// Type scale. 1x UI stays legible on low-DPI displays without relying on ClearType:
    /// captions stay at 11.5pt, body copy at 13pt, labels/buttons at 12.5pt.
    pub const TYPE_CAPTION: f32 = 11.5;
    pub const TYPE_SMALL: f32 = 12.0;
    pub const TYPE_BODY: f32 = 13.0;
    pub const TYPE_LABEL: f32 = 12.5;
    pub const TYPE_SECTION: f32 = 14.0;
    pub const TYPE_TITLE: f32 = 16.0;
    pub const TYPE_DISPLAY: f32 = 19.5;

    /// Standard panel/metric sizes.
    pub const SIDEBAR_WIDTH: f32 = 316.0;
    pub const TOOL_RAIL_WIDTH: f32 = 48.0;
    pub const TOPBAR_HEIGHT: f32 = 34.0;
    pub const STATUS_HEIGHT: f32 = 24.0;
    pub const DIALOG_PADDING: f32 = 20.0;
}

#[inline]
pub(crate) fn semibold_family() -> egui::FontFamily {
    egui::FontFamily::Name("SegoeSemibold".into())
}

#[inline]
pub(crate) fn semibold_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, semibold_family())
}

// ============================================================================
// GIMP / SCRIBUS-STYLE PERSISTENT FONT CACHE ARCHITECTURE
// ============================================================================

pub const SETTINGS_FILE: &str = "oxide_settings.json";
pub const AUTOSAVE_FILE: &str = "oxide_autosave.oxpub";

/// Resolves a path inside the per-user application data directory.
///
/// On Windows this prefers `%APPDATA%\OxideStudioPublisher`, then `%LOCALAPPDATA%\OxideStudioPublisher`.
/// Only if neither environment directory can be created does it fall back to the current working
/// directory (documented last resort); configuration and font-cache *reads* never read from the
/// CWD, so an untrusted working directory cannot inject settings or font paths.
pub fn app_data_path(filename: &str) -> std::path::PathBuf {
    #[cfg(target_os = "windows")]
    {
        for var in ["APPDATA", "LOCALAPPDATA"] {
            if let Ok(base) = std::env::var(var) {
                if base.trim().is_empty() {
                    continue;
                }
                let dir = std::path::PathBuf::from(base).join("OxideStudioPublisher");
                if std::fs::create_dir_all(&dir).is_ok() {
                    return dir.join(filename);
                }
            }
        }
        std::env::current_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("."))
            .join(filename)
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::path::PathBuf::from(filename)
    }
}

/// Writes a file atomically (temp file in the same directory, fsync, rename over destination).
/// Falls back to a direct write only when the target is not a normal file path.
fn atomic_write_settings_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        let _ = std::fs::create_dir_all(dir);
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("oxide_file");
    let tmp_name = format!(".{}.tmp.{}", file_name, std::process::id());
    let tmp_path = match parent {
        Some(dir) => dir.join(tmp_name),
        None => std::path::PathBuf::from(tmp_name),
    };
    let write_result = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp_path, path)
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_result
}

pub(crate) fn sanitize_ui_scale(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.85_f32, 1.5_f32)
    } else {
        1.0_f32
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StudioSettings {
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Default measurement unit applied to newly created blank documents.
    #[serde(default = "default_unit_system")]
    pub default_unit_system: UnitSystem,
    /// New picture frames start with aspect-ratio locking enabled unless disabled here.
    #[serde(default = "default_setting_true")]
    pub lock_picture_aspect_ratio_on_insert: bool,
    /// Background recovery snapshots for tabs with unsaved edits.
    #[serde(default = "default_setting_true")]
    pub autosave_enabled: bool,
    #[serde(default = "default_autosave_interval")]
    pub autosave_interval_seconds: u32,
    /// Prompt before closing a window with unsaved documents.
    #[serde(default = "default_setting_true")]
    pub confirm_unsaved_on_exit: bool,
    /// Refresh generated TOC/Index tables and note frames before writing a project.
    #[serde(default = "default_setting_true")]
    pub refresh_generated_before_save: bool,
    /// Refresh generated content after an editing session settles.
    #[serde(default)]
    pub auto_refresh_generated_content: bool,
    #[serde(default)]
    pub recent_files: Vec<String>,
    #[serde(default)]
    pub dark_mode: bool,
    /// Master switch for magnetic snapping. Per-candidate toggles below refine what it snaps to.
    #[serde(default = "default_setting_true")]
    pub magnetic_snapping: bool,
    #[serde(default = "default_setting_true")]
    pub snap_to_page_edges: bool,
    #[serde(default = "default_setting_true")]
    pub snap_to_page_centers: bool,
    #[serde(default = "default_setting_true")]
    pub snap_to_margins: bool,
    #[serde(default = "default_setting_true")]
    pub snap_to_column_guides: bool,
    #[serde(default = "default_setting_true")]
    pub snap_to_guides: bool,
    #[serde(default)]
    pub snap_to_grid: bool,
    #[serde(default = "default_setting_true")]
    pub snap_to_object_edges: bool,
    #[serde(default = "default_setting_true")]
    pub snap_to_object_centers: bool,
    #[serde(default = "default_snap_threshold")]
    pub snap_threshold_px: f32,
    /// When enabled, a plain click on an object inside a group selects that member for property
    /// editing; when disabled the group is selected (Ctrl+click always picks the member). Dragging
    /// a member still moves the whole group so groups cannot be torn apart by accident.
    #[serde(default)]
    pub auto_select_inside_groups: bool,
    /// When true (default), external image files are copied into the project asset folder on
    /// import. When false, file-based imports keep linking to their source path; raster clipboard
    /// data still needs a managed file.
    #[serde(default = "default_setting_true")]
    pub copy_external_images_to_project: bool,
    /// First-run welcome tour is shown once; users can replay it from Help.
    #[serde(default)]
    pub onboarding_complete: bool,
    /// Opt-in startup check for new GitHub Releases. Off by default to preserve the offline
    /// default; the manual Help menu check works regardless.
    #[serde(default)]
    pub check_updates_on_startup: bool,
    /// Unix timestamp of the last completed update check, used to avoid GitHub API rate limits.
    #[serde(default)]
    pub last_update_check_unix: u64,
    /// Last normal (non-maximized) window geometry in egui points. Positions are outer-window
    /// top-left coordinates; sizes are inner content sizes.
    #[serde(default = "default_window_width")]
    pub window_width: f32,
    #[serde(default = "default_window_height")]
    pub window_height: f32,
    #[serde(default)]
    pub window_x: Option<f32>,
    #[serde(default)]
    pub window_y: Option<f32>,
    #[serde(default)]
    pub window_maximized: bool,
}

fn default_ui_scale() -> f32 {
    1.0_f32
}

fn default_autosave_interval() -> u32 {
    120
}

fn default_unit_system() -> UnitSystem {
    UnitSystem::Inches
}

fn default_setting_true() -> bool {
    true
}

fn default_snap_threshold() -> f32 {
    8.5_f32
}

fn default_window_width() -> f32 {
    1380.0_f32
}

fn default_window_height() -> f32 {
    880.0_f32
}

impl Default for StudioSettings {
    fn default() -> Self {
        Self {
            ui_scale: 1.0_f32,
            default_unit_system: UnitSystem::Inches,
            lock_picture_aspect_ratio_on_insert: true,
            autosave_enabled: true,
            autosave_interval_seconds: default_autosave_interval(),
            confirm_unsaved_on_exit: true,
            refresh_generated_before_save: true,
            auto_refresh_generated_content: false,
            recent_files: Vec::new(),
            dark_mode: false,
            magnetic_snapping: true,
            snap_to_page_edges: true,
            snap_to_page_centers: true,
            snap_to_margins: true,
            snap_to_column_guides: true,
            snap_to_guides: true,
            snap_to_grid: false,
            snap_to_object_edges: true,
            snap_to_object_centers: true,
            snap_threshold_px: 8.5_f32,
            auto_select_inside_groups: false,
            copy_external_images_to_project: true,
            onboarding_complete: false,
            check_updates_on_startup: false,
            last_update_check_unix: 0,
            window_width: default_window_width(),
            window_height: default_window_height(),
            window_x: None,
            window_y: None,
            window_maximized: false,
        }
    }
}

/// Decodes settings file bytes, tolerating the BOMs commonly produced by Windows PowerShell
/// (`Set-Content -Encoding UTF8` writes a UTF-8 BOM; `Out-File` writes UTF-16 LE). Without BOM
/// stripping, serde_json fails and the app silently falls back to defaults (including ui_scale=1).
fn decode_settings_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(rest.to_vec()).ok();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16(&units).ok();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16(&units).ok();
    }
    String::from_utf8(bytes.to_vec()).ok()
}

impl StudioSettings {
    /// Loads settings from an explicit path, stripping UTF-8/UTF-16 BOMs. Corrupt or missing
    /// files fall back to defaults; out-of-range values are corrected.
    pub fn load_from_path(path: &std::path::Path) -> Self {
        let mut settings: StudioSettings = std::fs::read(path)
            .ok()
            .as_deref()
            .and_then(decode_settings_bytes)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        settings.ui_scale = sanitize_ui_scale(settings.ui_scale);
        settings.snap_threshold_px = if settings.snap_threshold_px.is_finite() {
            settings.snap_threshold_px.clamp(2.0_f32, 24.0_f32)
        } else {
            8.5_f32
        };
        settings.autosave_interval_seconds =
            sanitize_autosave_interval(settings.autosave_interval_seconds);
        settings.recent_files.retain(|p| !p.trim().is_empty());
        settings.recent_files.truncate(10);
        settings
    }

    /// Loads settings from the per-user app-data directory only (never from the CWD).
    /// Invalid or out-of-range values are corrected instead of failing the whole load.
    pub fn load() -> Self {
        Self::load_from_path(&app_data_path(SETTINGS_FILE))
    }

    pub fn save(&self) {
        let mut clean = self.clone();
        clean.ui_scale = sanitize_ui_scale(clean.ui_scale);
        clean.autosave_interval_seconds =
            sanitize_autosave_interval(clean.autosave_interval_seconds);
        clean.recent_files.truncate(10);
        if let Ok(json) = serde_json::to_string_pretty(&clean) {
            let _ = atomic_write_settings_file(&app_data_path(SETTINGS_FILE), json.as_bytes());
        }
    }

    pub fn push_recent(&mut self, path: &str) {
        if path.trim().is_empty() {
            return;
        }
        self.recent_files.retain(|p| !p.eq_ignore_ascii_case(path));
        self.recent_files.insert(0, path.to_string());
        self.recent_files.truncate(10);
        self.save();
    }

    pub fn effective_autosave_interval_secs(&self) -> u64 {
        sanitize_autosave_interval(self.autosave_interval_seconds) as u64
    }
}

fn sanitize_autosave_interval(value: u32) -> u32 {
    value.clamp(15, 1800)
}

fn csv_finish_field(field: &mut String, was_quoted: bool) -> String {
    if was_quoted {
        std::mem::take(field)
    } else {
        let trimmed = field.trim().to_string();
        field.clear();
        trimmed
    }
}

fn csv_finish_row(
    rows: &mut Vec<Vec<String>>,
    row: &mut Vec<String>,
    field: &mut String,
    was_quoted: &mut bool,
    row_started: &mut bool,
    row_quoted: &mut bool,
) {
    // Skip truly blank lines (but keep an explicit quoted empty row such as `""`).
    if !*row_started && row.is_empty() && field.is_empty() && !*was_quoted && !*row_quoted {
        return;
    }
    row.push(csv_finish_field(field, *was_quoted));
    let is_blank = row.len() == 1 && row[0].is_empty() && !*row_quoted;
    if !is_blank {
        rows.push(std::mem::take(row));
    } else {
        row.clear();
    }
    *was_quoted = false;
    *row_started = false;
    *row_quoted = false;
}

/// RFC-4180-style CSV parser: supports quoted fields with embedded commas/newlines, doubled quotes
/// (`""`), CRLF/LF, and a leading UTF-8 BOM. Whitespace inside quotes is preserved; unquoted fields
/// are trimmed. Blank lines are skipped.
pub fn parse_csv_content(content: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let clean_content = content.trim_start_matches('\u{FEFF}');
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut was_quoted = false;
    let mut row_started = false;
    let mut row_quoted = false;
    let mut chars = clean_content.chars().peekable();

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
        if ch == '"' && !was_quoted && field.trim().is_empty() {
            field.clear();
            in_quotes = true;
            was_quoted = true;
            row_started = true;
            row_quoted = true;
            continue;
        }
        // Ignore whitespace between a closing quote and the next delimiter.
        if was_quoted && (ch == ' ' || ch == '\t') {
            continue;
        }
        match ch {
            ',' => {
                row.push(csv_finish_field(&mut field, was_quoted));
                was_quoted = false;
                row_started = true;
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                csv_finish_row(
                    &mut rows,
                    &mut row,
                    &mut field,
                    &mut was_quoted,
                    &mut row_started,
                    &mut row_quoted,
                );
            }
            '\n' => {
                csv_finish_row(
                    &mut rows,
                    &mut row,
                    &mut field,
                    &mut was_quoted,
                    &mut row_started,
                    &mut row_quoted,
                );
            }
            other => {
                field.push(other);
                row_started = true;
            }
        }
    }
    if in_quotes || was_quoted || row_started || !row.is_empty() || !field.is_empty() {
        csv_finish_row(
            &mut rows,
            &mut row,
            &mut field,
            &mut was_quoted,
            &mut row_started,
            &mut row_quoted,
        );
    }
    if rows.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let headers = rows.remove(0);
        (headers, rows)
    }
}

pub const FONT_CACHE_FILE: &str = "oxide_font_cache.json";

/// Current font cache schema version. Bumped to 3 after TTC/OTF/face-index and style-slot fixes;
/// old caches are rebuilt instead of reused.
pub const FONT_CACHE_VERSION: u32 = 3;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FontCacheEntry {
    pub family: String,
    #[serde(default)]
    pub regular_file: String,
    #[serde(default)]
    pub regular_index: u32,
    #[serde(default)]
    pub bold_file: Option<String>,
    #[serde(default)]
    pub bold_index: u32,
    #[serde(default)]
    pub italic_file: Option<String>,
    #[serde(default)]
    pub italic_index: u32,
    #[serde(default)]
    pub bold_italic_file: Option<String>,
    #[serde(default)]
    pub bold_italic_index: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FontCache {
    pub version: u32,
    pub fonts: Vec<FontCacheEntry>,
}

/// Builds an `egui::FontData` that loads a specific face from a font/collection, e.g. face `index`
/// of a `.ttc` collection.
pub fn make_font_data(font: Vec<u8>, index: u32) -> egui::FontData {
    egui::FontData {
        font: std::borrow::Cow::Owned(font),
        index,
        tweak: Default::default(),
    }
}

/// Validates a single font face using the same parser stack egui/epaint uses (ab_glyph /
/// ttf-parser). Accepts TrueType, OpenType/CFF, and TTC collections (with the face index), and
/// rejects malformed data or units-per-em values that would make epaint panic later.
pub fn is_valid_font(data: &[u8], index: u32) -> bool {
    if data.len() < 12 {
        return false;
    }
    use ab_glyph::Font as _;
    match ab_glyph::FontRef::try_from_slice_and_index(data, index) {
        Ok(font) => match font.units_per_em() {
            Some(upm) => (16.0..=16384.0).contains(&upm),
            None => false,
        },
        Err(_) => false,
    }
}

/// Backwards-compatible alias validating face 0.
pub fn is_valid_ttf(data: &[u8]) -> bool {
    is_valid_font(data, 0)
}

/// Directories that hold installed fonts. `resolve_font_path` refuses files outside these roots
/// so a tampered cache/cache-entry cannot point at arbitrary files.
fn font_roots() -> Vec<std::path::PathBuf> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        roots.push(std::path::PathBuf::from(r"C:\Windows\Fonts"));
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            if !local_app.trim().is_empty() {
                roots.push(
                    std::path::PathBuf::from(local_app)
                        .join("Microsoft")
                        .join("Windows")
                        .join("Fonts"),
                );
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        for dir in [
            "/usr/share/fonts/truetype",
            "/usr/share/fonts",
            "/usr/local/share/fonts",
            "/System/Library/Fonts",
            "/Library/Fonts",
        ] {
            roots.push(std::path::PathBuf::from(dir));
        }
    }
    roots
}

fn is_under_font_root(candidate: &std::path::Path) -> bool {
    let Ok(canon) = std::fs::canonicalize(candidate) else {
        return false;
    };
    font_roots().iter().any(|root| {
        std::fs::canonicalize(root)
            .map(|canon_root| canon.starts_with(&canon_root))
            .unwrap_or(false)
    })
}

/// Resolves a font file name from the cache. Absolute paths are accepted only when they resolve
/// (after canonicalization) inside a known font directory; relative names may not traverse with
/// `..` and are looked up in the system/user font directories.
pub(crate) fn resolve_font_path(filename: &str) -> Option<std::path::PathBuf> {
    if filename.trim().is_empty() {
        return None;
    }
    let p = std::path::Path::new(filename);
    if p.is_absolute() {
        if p.is_file() && is_under_font_root(p) {
            return std::fs::canonicalize(p).ok();
        }
        return None;
    }
    if p.components().any(|c| {
        matches!(
            c,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        return None;
    }
    for root in font_roots() {
        let candidate = root.join(p);
        if candidate.is_file() && is_under_font_root(&candidate) {
            if let Ok(canon) = std::fs::canonicalize(&candidate) {
                return Some(canon);
            }
        }
    }
    None
}

const MAX_FONT_FACES_PER_COLLECTION: usize = 512;

/// One named face inside a font file/collection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedFontFace {
    pub family: String,
    pub style: String,
    /// Face index for `FontData.index` / `try_from_slice_and_index` (0 for single-face fonts).
    pub index: u32,
}

fn name_platform_rank(platform_id: u16, encoding_id: u16, language_id: u16) -> u16 {
    match platform_id {
        // Windows platform: English language ids (0x0409, 0x0809, ...) are preferred.
        3 => {
            if (language_id & 0x00FF) == 0x0009 {
                5
            } else {
                4
            }
        }
        // Unicode platform.
        0 => 3,
        // Macintosh platform: English (language 0) / Roman encoding preferred.
        1 => {
            if language_id == 0 {
                3
            } else if encoding_id == 0 {
                2
            } else {
                1
            }
        }
        _ => 0,
    }
}

fn decode_name_value(platform_id: u16, raw: &[u8]) -> Option<String> {
    match platform_id {
        0 | 3 => {
            if raw.len() < 2 {
                return None;
            }
            let u16s: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16(&u16s).ok()
        }
        1 => Some(raw.iter().map(|&b| b as char).collect()),
        _ => None,
    }
}

/// Parses an OpenType `name` table, choosing the highest-ranked (English/Unicode) records.
/// Name IDs 16/17 (typographic family/subfamily) are preferred over 1/2 on equal rank.
fn parse_name_table(nt: &[u8]) -> Option<(String, String)> {
    if nt.len() < 6 {
        return None;
    }
    let count = u16::from_be_bytes([nt[2], nt[3]]) as usize;
    let str_offset = u16::from_be_bytes([nt[4], nt[5]]) as usize;

    let mut family: Option<(u16, String)> = None;
    let mut style: Option<(u16, String)> = None;

    for r in 0..count {
        let rec_off = match 6usize.checked_add(r.checked_mul(12)?) {
            Some(v) => v,
            None => break,
        };
        if rec_off + 12 > nt.len() {
            break;
        }
        let platform_id = u16::from_be_bytes([nt[rec_off], nt[rec_off + 1]]);
        let encoding_id = u16::from_be_bytes([nt[rec_off + 2], nt[rec_off + 3]]);
        let language_id = u16::from_be_bytes([nt[rec_off + 4], nt[rec_off + 5]]);
        let name_id = u16::from_be_bytes([nt[rec_off + 6], nt[rec_off + 7]]);
        let length = u16::from_be_bytes([nt[rec_off + 8], nt[rec_off + 9]]) as usize;
        let s_off = u16::from_be_bytes([nt[rec_off + 10], nt[rec_off + 11]]) as usize;

        if !matches!(name_id, 1 | 2 | 16 | 17) {
            continue;
        }
        let start = match str_offset.checked_add(s_off) {
            Some(v) => v,
            None => continue,
        };
        let end = match start.checked_add(length) {
            Some(v) => v,
            None => continue,
        };
        if start >= nt.len() || end > nt.len() || start >= end {
            continue;
        }
        let raw = &nt[start..end];
        let Some(decoded) = decode_name_value(platform_id, raw) else {
            continue;
        };
        let clean = decoded.trim();
        if clean.is_empty() || clean.starts_with('@') {
            continue;
        }
        let base_rank = name_platform_rank(platform_id, encoding_id, language_id);
        let is_typographic = matches!(name_id, 16 | 17);
        let rank = base_rank.saturating_mul(2) + if is_typographic { 1 } else { 0 };
        let slot = if matches!(name_id, 16 | 1) {
            &mut family
        } else {
            &mut style
        };
        let replace = match slot {
            Some((best_rank, _)) => rank > *best_rank,
            None => true,
        };
        if replace {
            *slot = Some((rank, clean.to_string()));
        }
    }

    let family = family?.1;
    let sub = style
        .map(|(_, s)| s)
        .unwrap_or_else(|| "Regular".to_string());
    if family == "Arial" && sub.to_lowercase().contains("black") {
        Some(("Arial Black".to_string(), "Regular".to_string()))
    } else {
        Some((family, sub))
    }
}

fn parse_face_at(
    file: &mut std::fs::File,
    face_off: u64,
    file_len: u64,
    index: u32,
) -> Option<ParsedFontFace> {
    use std::io::{Read, Seek, SeekFrom};

    if face_off >= file_len {
        return None;
    }
    file.seek(SeekFrom::Start(face_off)).ok()?;
    let mut hdr = [0u8; 12];
    file.read_exact(&mut hdr).ok()?;

    let tag = &hdr[0..4];
    if tag != [0, 1, 0, 0] && tag != b"true" && tag != b"OTTO" && tag != b"typ1" {
        return None;
    }

    let num_tables = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;
    if num_tables == 0 || num_tables > 512 {
        return None;
    }
    let dir_len = num_tables.checked_mul(16)?;
    let dir_end = face_off.checked_add(12)?.checked_add(dir_len as u64)?;
    if dir_end > file_len {
        return None;
    }

    let mut dir_bytes = vec![0u8; dir_len];
    file.read_exact(&mut dir_bytes).ok()?;

    let mut name_off: Option<u64> = None;
    let mut name_len: Option<usize> = None;
    for i in 0..num_tables {
        let off = i * 16;
        if &dir_bytes[off..off + 4] == b"name" {
            name_off = Some(u32::from_be_bytes([
                dir_bytes[off + 8],
                dir_bytes[off + 9],
                dir_bytes[off + 10],
                dir_bytes[off + 11],
            ]) as u64);
            name_len = Some(u32::from_be_bytes([
                dir_bytes[off + 12],
                dir_bytes[off + 13],
                dir_bytes[off + 14],
                dir_bytes[off + 15],
            ]) as usize);
            break;
        }
    }
    let name_off = name_off?;
    let name_len = name_len?;
    if name_len == 0 || name_len > 1_000_000 {
        return None;
    }
    // In a TTC, table offsets are relative to the beginning of the TTC file (tables are shared
    // between faces), not to the individual face's offset table. For standalone fonts face_off is
    // 0, so the same formula applies.
    let nt_start = name_off;
    if nt_start.checked_add(name_len as u64)? > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(nt_start)).ok()?;
    let mut nt = vec![0u8; name_len];
    file.read_exact(&mut nt).ok()?;
    let (family, style) = parse_name_table(&nt)?;
    Some(ParsedFontFace {
        family,
        style,
        index,
    })
}

/// Parses all faces (name + style + face index) from a TTF/OTF/TTC file.
/// TTC header layout: tag(4), major(2), minor(2), numFonts(4 at bytes 8..12), offsetTable[] from 12.
pub fn parse_font_file_seeking(path: &std::path::Path) -> Vec<ParsedFontFace> {
    use std::io::{Read, Seek, SeekFrom};
    let mut out = Vec::new();
    let Ok(mut file) = std::fs::File::open(path) else {
        return out;
    };
    let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if file_len < 12 {
        return out;
    }
    let mut hdr = [0u8; 12];
    if file.read_exact(&mut hdr).is_err() {
        return out;
    }

    let face_offsets: Vec<u64> = if &hdr[0..4] == b"ttcf" {
        let num_fonts = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
        if num_fonts == 0 || num_fonts > MAX_FONT_FACES_PER_COLLECTION {
            return out;
        }
        if file.seek(SeekFrom::Start(12)).is_err() {
            return out;
        }
        let mut offsets = Vec::with_capacity(num_fonts.min(64));
        let mut b = [0u8; 4];
        for _ in 0..num_fonts {
            if file.read_exact(&mut b).is_err() {
                break;
            }
            offsets.push(u32::from_be_bytes(b) as u64);
        }
        offsets
    } else {
        vec![0u64]
    };

    for (face_idx, off) in face_offsets.iter().enumerate() {
        if let Some(face) = parse_face_at(&mut file, *off, file_len, face_idx as u32) {
            out.push(face);
        }
    }
    out
}

fn scan_dir_for_fonts(
    dir: &std::path::Path,
    map: &mut std::collections::HashMap<String, FontCacheEntry>,
    regular_rank: &mut std::collections::HashMap<String, u8>,
) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            process_font_file_candidate(&path, map, regular_rank);
        } else if path.is_dir() {
            if let Ok(sub) = std::fs::read_dir(&path) {
                for sub_e in sub.flatten() {
                    let sp = sub_e.path();
                    if sp.is_file() {
                        process_font_file_candidate(&sp, map, regular_rank);
                    }
                }
            }
        }
    }
}

/// Classifies a subfamily name into bold/italic. "Bold", "Demi", "Black", "Heavy" count as bold;
/// "Italic"/"Oblique" count as italic. "Arial Black" is handled specially in the name parser.
fn classify_style(style: &str) -> (bool, bool) {
    let s = style.to_ascii_lowercase();
    let bold =
        s.contains("bold") || s.contains("demi") || s.contains("black") || s.contains("heavy");
    let italic = s.contains("italic") || s.contains("oblique");
    (bold, italic)
}

/// Preference for filling the regular slot (lower is better): true Regular/Book/Normal/Plain first,
/// then other neutral styles, then lighter/condensed variants.
fn regular_style_rank(style: &str) -> u8 {
    let s = style.trim().to_ascii_lowercase();
    if s.is_empty()
        || matches!(
            s.as_str(),
            "regular" | "normal" | "book" | "roman" | "plain"
        )
    {
        0
    } else if s.contains("medium")
        || s.contains("light")
        || s.contains("thin")
        || s.contains("condensed")
        || s.contains("narrow")
        || s.contains("extended")
        || s.contains("semi")
    {
        2
    } else {
        1
    }
}

fn process_font_file_candidate(
    path: &std::path::Path,
    map: &mut std::collections::HashMap<String, FontCacheEntry>,
    regular_rank: &mut std::collections::HashMap<String, u8>,
) {
    let ext = match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
    {
        Some(e) => e,
        None => return,
    };
    if ext != "ttf" && ext != "otf" && ext != "ttc" {
        return;
    }
    let metadata = match path.metadata() {
        Ok(m) => m,
        Err(_) => return,
    };
    let sz = metadata.len();
    // Raised from 15 MB to 64 MB so CJK collections and large OTFs can be indexed.
    if !(1024..=64 * 1024 * 1024).contains(&sz) {
        return;
    }

    let filename = path.to_string_lossy().to_string();
    for face in parse_font_file_seeking(path) {
        let family = face.family;
        let style = face.style;
        let index = face.index;
        let (is_bold, is_italic) = classify_style(&style);

        let entry = map.entry(family.clone()).or_insert_with(|| FontCacheEntry {
            family: family.clone(),
            regular_file: String::new(),
            regular_index: 0,
            bold_file: None,
            bold_index: 0,
            italic_file: None,
            italic_index: 0,
            bold_italic_file: None,
            bold_italic_index: 0,
        });

        if is_bold && is_italic {
            if entry.bold_italic_file.is_none() {
                entry.bold_italic_file = Some(filename.clone());
                entry.bold_italic_index = index;
            }
        } else if is_bold {
            if entry.bold_file.is_none() {
                entry.bold_file = Some(filename.clone());
                entry.bold_index = index;
            }
        } else if is_italic {
            if entry.italic_file.is_none() {
                entry.italic_file = Some(filename.clone());
                entry.italic_index = index;
            }
        } else {
            let new_rank = regular_style_rank(&style);
            let should_replace = if entry.regular_file.is_empty() {
                true
            } else {
                // Only replace when this family's regular slot came from the scan (not a seed)
                // and the new face is a better regular candidate.
                regular_rank
                    .get(&family)
                    .map(|&current| new_rank < current)
                    .unwrap_or(false)
            };
            if should_replace {
                entry.regular_file = filename.clone();
                entry.regular_index = index;
                regular_rank.insert(family.clone(), new_rank);
            }
        }
    }
}

impl FontCache {
    pub fn build_catalog() -> Vec<FontCacheEntry> {
        let mut map: std::collections::HashMap<String, FontCacheEntry> =
            std::collections::HashMap::new();
        let mut regular_rank: std::collections::HashMap<String, u8> =
            std::collections::HashMap::new();

        // 1. Seed with known core Windows fonts. Cambria's regular face lives in cambria.ttc
        //    (face 0); its bold/italic faces are standalone TTFs.
        for &(fam, files) in &[
            (
                "Segoe UI",
                (
                    "segoeui.ttf",
                    Some("segoeuib.ttf"),
                    Some("segoeuii.ttf"),
                    Some("segoeuiz.ttf"),
                ),
            ),
            (
                "Arial",
                (
                    "arial.ttf",
                    Some("arialbd.ttf"),
                    Some("ariali.ttf"),
                    Some("arialbi.ttf"),
                ),
            ),
            ("Arial Black", ("ariblk.ttf", None, None, None)),
            (
                "Calibri",
                (
                    "calibri.ttf",
                    Some("calibrib.ttf"),
                    Some("calibrii.ttf"),
                    Some("calibriz.ttf"),
                ),
            ),
            (
                "Cambria",
                (
                    "cambria.ttc",
                    Some("cambriab.ttf"),
                    Some("cambriai.ttf"),
                    Some("cambriaz.ttf"),
                ),
            ),
            (
                "Century Gothic",
                (
                    "gothic.ttf",
                    Some("gothicb.ttf"),
                    Some("gothici.ttf"),
                    Some("gothicbi.ttf"),
                ),
            ),
            (
                "Comic Sans MS",
                (
                    "comic.ttf",
                    Some("comicbd.ttf"),
                    Some("comici.ttf"),
                    Some("comicz.ttf"),
                ),
            ),
            (
                "Consolas",
                (
                    "consola.ttf",
                    Some("consolab.ttf"),
                    Some("consolai.ttf"),
                    Some("consolaz.ttf"),
                ),
            ),
            (
                "Constantia",
                (
                    "constan.ttf",
                    Some("constanb.ttf"),
                    Some("constani.ttf"),
                    Some("constanz.ttf"),
                ),
            ),
            (
                "Corbel",
                (
                    "corbel.ttf",
                    Some("corbelb.ttf"),
                    Some("corbeli.ttf"),
                    Some("corbelz.ttf"),
                ),
            ),
            (
                "Courier New",
                (
                    "cour.ttf",
                    Some("courbd.ttf"),
                    Some("couri.ttf"),
                    Some("courbi.ttf"),
                ),
            ),
            (
                "Franklin Gothic Medium",
                ("framd.ttf", None, Some("framdit.ttf"), None),
            ),
            ("Gabriola", ("gabriola.ttf", None, None, None)),
            (
                "Georgia",
                (
                    "georgia.ttf",
                    Some("georgiab.ttf"),
                    Some("georgiai.ttf"),
                    Some("georgiaz.ttf"),
                ),
            ),
            ("Impact", ("impact.ttf", None, None, None)),
            ("Lucida Console", ("lucon.ttf", None, None, None)),
            (
                "Palatino Linotype",
                (
                    "pala.ttf",
                    Some("palab.ttf"),
                    Some("palai.ttf"),
                    Some("palabi.ttf"),
                ),
            ),
            (
                "Segoe Print",
                ("segoepr.ttf", Some("segoeprb.ttf"), None, None),
            ),
            (
                "Segoe Script",
                ("segoesc.ttf", Some("segoescb.ttf"), None, None),
            ),
            ("Tahoma", ("tahoma.ttf", Some("tahomabd.ttf"), None, None)),
            (
                "Times New Roman",
                (
                    "times.ttf",
                    Some("timesbd.ttf"),
                    Some("timesi.ttf"),
                    Some("timesbi.ttf"),
                ),
            ),
            (
                "Trebuchet MS",
                (
                    "trebuc.ttf",
                    Some("trebucbd.ttf"),
                    Some("trebucit.ttf"),
                    Some("trebucbi.ttf"),
                ),
            ),
            (
                "Verdana",
                (
                    "verdana.ttf",
                    Some("verdanab.ttf"),
                    Some("verdanai.ttf"),
                    Some("verdanaz.ttf"),
                ),
            ),
        ] {
            map.insert(
                fam.to_string(),
                FontCacheEntry {
                    family: fam.to_string(),
                    regular_file: files.0.to_string(),
                    regular_index: 0,
                    bold_file: files.1.map(|s| s.to_string()),
                    bold_index: 0,
                    italic_file: files.2.map(|s| s.to_string()),
                    italic_index: 0,
                    bold_italic_file: files.3.map(|s| s.to_string()),
                    bold_italic_index: 0,
                },
            );
        }

        // 2. Scan system directories
        let mut dirs: Vec<std::path::PathBuf> = Vec::new();
        #[cfg(target_os = "windows")]
        {
            dirs.push(std::path::PathBuf::from(r"C:\Windows\Fonts"));
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                let user_fonts = std::path::PathBuf::from(local_app)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts");
                if user_fonts.exists() {
                    dirs.push(user_fonts);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            for d in &[
                "/usr/share/fonts/truetype",
                "/usr/share/fonts",
                "/usr/local/share/fonts",
                "/System/Library/Fonts",
                "/Library/Fonts",
            ] {
                dirs.push(std::path::PathBuf::from(d));
            }
        }

        for d in dirs {
            if !d.exists() {
                continue;
            }
            scan_dir_for_fonts(&d, &mut map, &mut regular_rank);
        }

        // 3. Promote a bold/italic-only family's first available face into the regular slot so
        //    families with a single weight still render. Then drop entries without any face.
        let mut list: Vec<FontCacheEntry> = map
            .into_values()
            .filter_map(|mut entry| {
                if entry.regular_file.is_empty() {
                    if let Some(f) = entry.bold_file.clone() {
                        entry.regular_file = f;
                        entry.regular_index = entry.bold_index;
                    } else if let Some(f) = entry.italic_file.clone() {
                        entry.regular_file = f;
                        entry.regular_index = entry.italic_index;
                    } else if let Some(f) = entry.bold_italic_file.clone() {
                        entry.regular_file = f;
                        entry.regular_index = entry.bold_italic_index;
                    }
                }
                if entry.regular_file.is_empty() {
                    None
                } else {
                    Some(entry)
                }
            })
            .collect();
        list.sort_by_key(|a| a.family.to_lowercase());
        list
    }

    /// Reads the cache from app-data only (never the CWD) and rebuilds when the schema version
    /// is not current or the file is missing/corrupt.
    pub fn load_or_create() -> Self {
        if let Ok(content) = std::fs::read_to_string(app_data_path(FONT_CACHE_FILE)) {
            if let Ok(cache) = serde_json::from_str::<FontCache>(&content) {
                if cache.version == FONT_CACHE_VERSION && !cache.fonts.is_empty() {
                    return cache;
                }
            }
        }
        Self::build_and_save()
    }

    pub fn build_and_save() -> Self {
        let fonts = Self::build_catalog();
        let cache = Self {
            version: FONT_CACHE_VERSION,
            fonts,
        };
        if let Ok(json_str) = serde_json::to_string_pretty(&cache) {
            let _ =
                atomic_write_settings_file(&app_data_path(FONT_CACHE_FILE), json_str.as_bytes());
        }
        cache
    }
}

/// Reads and validates a font face from a known font directory.
fn read_valid_font_file(filename: &str, index: u32) -> Option<Vec<u8>> {
    let path = resolve_font_path(filename)?;
    let bytes = fs::read(path).ok()?;
    if is_valid_font(&bytes, index) {
        Some(bytes)
    } else {
        None
    }
}

/// Returns emoji fallbacks present in the current font definitions (egui ships these by default).
fn emoji_fallback_keys(fonts: &egui::FontDefinitions) -> Vec<String> {
    ["NotoEmoji-Regular", "emoji-icon-font"]
        .iter()
        .filter(|k| fonts.font_data.contains_key(**k))
        .map(|k| (*k).to_string())
        .collect()
}

/// Fallback chain appended to custom family chains: only keys that actually exist are included.
/// Never produces a chain containing a missing font key (which would make epaint panic).
fn available_fallback_chain(fonts: &egui::FontDefinitions) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in ["segoe_ui", "segoe_sym"] {
        if fonts.font_data.contains_key(key) {
            out.push(key.to_string());
        }
    }
    for key in emoji_fallback_keys(fonts) {
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

fn chain_with_fallbacks(primary: &[String], fallbacks: &[String]) -> Vec<String> {
    let mut chain: Vec<String> = primary.to_vec();
    for key in fallbacks {
        if !chain.contains(key) {
            chain.push(key.clone());
        }
    }
    chain
}

/// Inserts a validated cached face into `fonts.font_data` under `key`. Returns Some(key) on success.
fn insert_cached_font(
    fonts: &mut egui::FontDefinitions,
    filename: &str,
    index: u32,
    key: &str,
) -> Option<String> {
    let path = resolve_font_path(filename)?;
    let bytes = fs::read(path).ok()?;
    if !is_valid_font(&bytes, index) {
        return None;
    }
    fonts
        .font_data
        .insert(key.to_string(), make_font_data(bytes, index));
    Some(key.to_string())
}

fn preferred_ui_font_fallback(font_cache: &FontCache) -> Option<&FontCacheEntry> {
    const PREFERRED: &[&str] = &[
        "Segoe UI",
        "Inter",
        "Cantarell",
        "Roboto",
        "Noto Sans",
        "DejaVu Sans",
        "Liberation Sans",
        "Ubuntu",
    ];
    PREFERRED.iter().find_map(|family| {
        font_cache
            .fonts
            .iter()
            .find(|entry| entry.family.eq_ignore_ascii_case(family))
    })
}

/// Builds the UI font families. epaint renders their glyphs with its grayscale coverage atlas;
/// this selects better system outlines (Segoe UI on Windows, a Linux-friendly UI sans when
/// Segoe is unavailable) but does not enable subpixel ClearType for UI chrome.
pub fn setup_cleartype_fonts(
    ctx: &egui::Context,
    font_cache: &FontCache,
) -> (
    egui::FontDefinitions,
    std::collections::HashSet<String>,
    Vec<String>,
) {
    let mut fonts = egui::FontDefinitions::default();
    let mut valid_families = std::collections::HashSet::new();
    let mut system_font_list = Vec::new();

    // Families are inserted into valid_families only after being registered in `fonts.families`.

    // Symbol fallback (validated like every other font).
    let has_symbol = if let Some(sym) = read_valid_font_file("seguisym.ttf", 0) {
        fonts
            .font_data
            .insert("segoe_sym".into(), make_font_data(sym, 0));
        true
    } else {
        false
    };

    // Primary UI font. If Segoe UI is missing/corrupt we leave the egui default proportional chain
    // intact and alias one of its fonts as `segoe_ui` below so hard-coded fallback chains still resolve.
    if let Some(segoe) = read_valid_font_file("segoeui.ttf", 0) {
        fonts
            .font_data
            .insert("segoe_ui".into(), make_font_data(segoe, 0));
        if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            prop.insert(0, "segoe_ui".into());
            if has_symbol {
                prop.insert(1, "segoe_sym".into());
            }
        }
    }
    if !fonts.font_data.contains_key("segoe_ui") {
        // Non-Windows (and Windows N editions without Segoe UI): use a proper system UI sans
        // instead of epaint's bundled thin fallback. This does not change epaint's grayscale
        // antialiasing engine; it only gives it better outlines to rasterize.
        if let Some(item) = preferred_ui_font_fallback(font_cache) {
            if insert_cached_font(
                &mut fonts,
                &item.regular_file,
                item.regular_index,
                "segoe_ui",
            )
            .is_some()
            {
                if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                    prop.insert(0, "segoe_ui".into());
                    if has_symbol {
                        prop.insert(1, "segoe_sym".into());
                    }
                }
                if let Some(f) = item.bold_file.as_deref() {
                    let _ =
                        insert_cached_font(&mut fonts, f, item.bold_index, "segoe_ui_sb_fallback");
                }
            }
        }
        if !fonts.font_data.contains_key("segoe_ui") {
            let alias_key = fonts
                .families
                .get(&egui::FontFamily::Proportional)
                .and_then(|chain| chain.first())
                .cloned();
            if let Some(alias_key) = alias_key {
                if let Some(data) = fonts.font_data.get(&alias_key).cloned() {
                    fonts.font_data.insert("segoe_ui".into(), data);
                }
            }
        }
    }

    // Semibold (used for headings/UI chrome).
    let semibold_key = ["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf"]
        .iter()
        .find_map(|name| read_valid_font_file(name, 0))
        .map(|sb| {
            fonts
                .font_data
                .insert("segoe_ui_sb".into(), make_font_data(sb, 0));
            "segoe_ui_sb".to_string()
        })
        .or_else(|| {
            fonts
                .font_data
                .contains_key("segoe_ui_sb_fallback")
                .then(|| "segoe_ui_sb_fallback".to_string())
        })
        .or_else(|| {
            fonts
                .font_data
                .contains_key("segoe_ui")
                .then(|| "segoe_ui".to_string())
        });
    if let Some(sb_key) = semibold_key {
        let fallbacks = available_fallback_chain(&fonts);
        let sb_chain = chain_with_fallbacks(&[sb_key], &fallbacks);
        fonts.families.insert(semibold_family(), sb_chain);
        valid_families.insert("SegoeSemibold".to_string());
    } else if let Some(prop) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
        fonts.families.insert(semibold_family(), prop);
        valid_families.insert("SegoeSemibold".to_string());
    }

    if let Some(consola) = read_valid_font_file("consola.ttf", 0) {
        fonts
            .font_data
            .insert("consola".into(), make_font_data(consola, 0));
        if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            mono.insert(0, "consola".into());
        }
    }

    const CORE_PRELOAD: &[&str] = &["Segoe UI", "Arial", "Consolas", "Times New Roman"];
    for item in &font_cache.fonts {
        if !system_font_list.contains(&item.family) {
            system_font_list.push(item.family.clone());
        }
        if !CORE_PRELOAD
            .iter()
            .any(|&c| c.eq_ignore_ascii_case(&item.family))
        {
            continue;
        }

        let base_key = item.family.replace(' ', "_");
        let reg_key = insert_cached_font(
            &mut fonts,
            &item.regular_file,
            item.regular_index,
            &format!("cache_{}_reg", base_key),
        );
        let bold_key = item.bold_file.as_deref().and_then(|f| {
            insert_cached_font(
                &mut fonts,
                f,
                item.bold_index,
                &format!("cache_{}_bold", base_key),
            )
        });
        let italic_key = item.italic_file.as_deref().and_then(|f| {
            insert_cached_font(
                &mut fonts,
                f,
                item.italic_index,
                &format!("cache_{}_italic", base_key),
            )
        });
        let bi_key = item.bold_italic_file.as_deref().and_then(|f| {
            insert_cached_font(
                &mut fonts,
                f,
                item.bold_italic_index,
                &format!("cache_{}_bi", base_key),
            )
        });

        let fallbacks = available_fallback_chain(&fonts);
        if let Some(rk) = reg_key {
            let family_chain = chain_with_fallbacks(std::slice::from_ref(&rk), &fallbacks);
            fonts.families.insert(
                egui::FontFamily::Name(item.family.clone().into()),
                family_chain,
            );
            valid_families.insert(item.family.clone());

            let mut bold_primary = vec![bold_key.clone().unwrap_or_else(|| rk.clone())];
            if bold_key.is_some() {
                bold_primary.push(rk.clone());
            }
            let b_name = format!("{}-Bold", item.family);
            fonts.families.insert(
                egui::FontFamily::Name(b_name.clone().into()),
                chain_with_fallbacks(&bold_primary, &fallbacks),
            );
            valid_families.insert(b_name);

            let mut italic_primary = vec![italic_key.clone().unwrap_or_else(|| rk.clone())];
            if italic_key.is_some() {
                italic_primary.push(rk.clone());
            }
            let i_name = format!("{}-Italic", item.family);
            fonts.families.insert(
                egui::FontFamily::Name(i_name.clone().into()),
                chain_with_fallbacks(&italic_primary, &fallbacks),
            );
            valid_families.insert(i_name);

            let bi_primary_key = bi_key
                .clone()
                .or_else(|| bold_key.clone())
                .or_else(|| italic_key.clone())
                .unwrap_or_else(|| rk.clone());
            let mut bi_primary = vec![bi_primary_key];
            if bi_primary.last().map(|k| k != &rk).unwrap_or(false) {
                bi_primary.push(rk.clone());
            }
            let bi_name = format!("{}-BoldItalic", item.family);
            fonts.families.insert(
                egui::FontFamily::Name(bi_name.clone().into()),
                chain_with_fallbacks(&bi_primary, &fallbacks),
            );
            valid_families.insert(bi_name);
        } else if !fallbacks.is_empty() {
            // Fallback chain only; registered so the family name remains usable in documents while
            // the canvas renders with the system fallback.
            fonts.families.insert(
                egui::FontFamily::Name(item.family.clone().into()),
                fallbacks,
            );
            valid_families.insert(item.family.clone());
        }
    }

    // Bundle the Phosphor icon font as a fallback in the proportional family. Some UI strings mix
    // icons and text in one label; without this fallback the icon codepoints would render as tofu.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    // Sections/titles/buttons use the custom semibold family and document families, so append the
    // icon fallback to every family too; otherwise icons inside semibold labels would be dropped.
    for keys in fonts.families.values_mut() {
        if !keys.iter().any(|k| k == "phosphor") {
            keys.push("phosphor".into());
        }
    }

    ctx.set_fonts(fonts.clone());
    system_font_list.sort_by_key(|a| a.to_lowercase());
    (fonts, valid_families, system_font_list)
}
pub fn apply_studio_theme(ctx: &egui::Context, dark_mode: bool) {
    use tokens::*;
    let pal = if dark_mode {
        PALETTE_DARK
    } else {
        PALETTE_LIGHT
    };
    let mut visuals = if dark_mode {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let shadow_alpha: u8 = if dark_mode { 150 } else { 42 };
    visuals.panel_fill = pal.panel_bg;
    visuals.window_fill = pal.deck_bg;
    visuals.faint_bg_color = pal.surface;
    visuals.extreme_bg_color = pal.input_bg;
    visuals.code_bg_color = pal.surface;
    visuals.hyperlink_color = pal.accent;
    visuals.warn_fg_color = pal.warning;
    visuals.error_fg_color = pal.danger;
    visuals.window_rounding = egui::Rounding::same(RADIUS_LG);
    visuals.menu_rounding = egui::Rounding::same(RADIUS_MD);
    visuals.window_stroke = egui::Stroke::new(1.0_f32, pal.border);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0_f32, 6.0_f32),
        blur: 24.0_f32,
        spread: 0.0_f32,
        color: egui::Color32::from_black_alpha(shadow_alpha),
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0_f32, 4.0_f32),
        blur: 16.0_f32,
        spread: 0.0_f32,
        color: egui::Color32::from_black_alpha(shadow_alpha.saturating_sub(24)),
    };
    visuals.indent_has_left_vline = false;
    visuals.collapsing_header_frame = false;
    visuals.striped = false;
    visuals.slider_trailing_fill = true;

    let rounding = egui::Rounding::same(RADIUS_MD);
    visuals.widgets.inactive.bg_fill = pal.surface;
    visuals.widgets.inactive.weak_bg_fill = pal.surface;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, pal.border);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, pal.text_main);
    visuals.widgets.inactive.rounding = rounding;
    visuals.widgets.inactive.expansion = 0.0_f32;

    visuals.widgets.hovered.bg_fill = pal.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = pal.surface_hover;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, pal.text_main);
    visuals.widgets.hovered.rounding = rounding;
    visuals.widgets.hovered.expansion = 0.0_f32;

    visuals.widgets.active.bg_fill = pal.surface_active;
    visuals.widgets.active.weak_bg_fill = pal.surface_active;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5_f32, pal.accent);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.active.rounding = rounding;
    visuals.widgets.active.expansion = 0.0_f32;

    visuals.widgets.open.bg_fill = pal.surface;
    visuals.widgets.open.weak_bg_fill = pal.surface;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, pal.text_main);
    visuals.widgets.open.rounding = rounding;
    visuals.widgets.open.expansion = 0.0_f32;

    visuals.widgets.noninteractive.bg_fill = pal.panel_bg;
    visuals.widgets.noninteractive.weak_bg_fill = pal.panel_bg;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, pal.border);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, pal.text_muted);
    visuals.widgets.noninteractive.rounding = rounding;
    visuals.widgets.noninteractive.expansion = 0.0_f32;

    visuals.selection.bg_fill = pal.accent_soft;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, pal.accent);

    ctx.set_visuals(visuals);

    ctx.style_mut(|s| {
        // 8pt rhythm, 28pt controls, three radii. Dense but never cramped.
        s.spacing.item_spacing = egui::vec2(SPACE_2, SPACE_1 + 2.0_f32);
        s.spacing.button_padding = egui::vec2(10.0_f32, 5.0_f32);
        s.spacing.interact_size = egui::vec2(30.0_f32, ROW_DEFAULT);
        s.spacing.menu_margin = egui::Margin::symmetric(8.0, 6.0);
        s.spacing.window_margin = egui::Margin::symmetric(16.0, 14.0);
        s.spacing.indent = 16.0_f32;
        s.spacing.combo_width = 156.0_f32;
        s.spacing.icon_width = 16.0_f32;
        s.spacing.icon_width_inner = 10.0_f32;
        s.spacing.scroll.floating = true;
        s.spacing.scroll.bar_width = 8.0_f32;
        s.spacing.scroll.floating_width = 5.0_f32;
        s.spacing.scroll.bar_inner_margin = 3.0_f32;
        s.spacing.scroll.bar_outer_margin = 3.0_f32;
        s.spacing.scroll.handle_min_length = 32.0_f32;

        s.text_styles.insert(
            egui::TextStyle::Heading,
            egui::FontId::proportional(TYPE_DISPLAY),
        );
        s.text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(TYPE_BODY));
        s.text_styles.insert(
            egui::TextStyle::Button,
            egui::FontId::proportional(TYPE_LABEL),
        );
        s.text_styles.insert(
            egui::TextStyle::Small,
            egui::FontId::proportional(TYPE_CAPTION),
        );
        s.text_styles.insert(
            egui::TextStyle::Monospace,
            egui::FontId::monospace(11.5_f32),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache_entry(family: &str) -> FontCacheEntry {
        FontCacheEntry {
            family: family.to_string(),
            regular_file: format!("{}.ttf", family.replace(' ', "")),
            regular_index: 0,
            bold_file: None,
            bold_index: 0,
            italic_file: None,
            italic_index: 0,
            bold_italic_file: None,
            bold_italic_index: 0,
        }
    }

    #[test]
    fn studio_settings_defaults_include_safe_preferences() {
        let settings = StudioSettings::default();
        assert_eq!(settings.default_unit_system, UnitSystem::Inches);
        assert!(settings.lock_picture_aspect_ratio_on_insert);
        assert!(settings.autosave_enabled);
        assert_eq!(settings.effective_autosave_interval_secs(), 120);
        assert!(settings.confirm_unsaved_on_exit);
        assert!(settings.refresh_generated_before_save);
        assert!(!settings.auto_refresh_generated_content);
        let parsed: StudioSettings =
            serde_json::from_str("{}").expect("missing preferences default");
        assert!(parsed.autosave_enabled);
        assert_eq!(parsed.autosave_interval_seconds, 120);
        assert!(parsed.refresh_generated_before_save);
        assert!(!parsed.auto_refresh_generated_content);
    }

    #[test]
    fn autosave_interval_is_clamped() {
        let mut settings = StudioSettings {
            autosave_interval_seconds: 1,
            ..StudioSettings::default()
        };
        assert_eq!(settings.effective_autosave_interval_secs(), 15);
        settings.autosave_interval_seconds = 99_999;
        assert_eq!(settings.effective_autosave_interval_secs(), 1800);
    }

    #[test]
    fn ui_font_fallback_prefers_clean_modern_sans_faces() {
        let cache = FontCache {
            version: 1,
            fonts: vec![
                cache_entry("DejaVu Sans"),
                cache_entry("Roboto"),
                cache_entry("Inter"),
            ],
        };
        assert_eq!(preferred_ui_font_fallback(&cache).unwrap().family, "Inter");
        let cache = FontCache {
            version: 1,
            fonts: vec![cache_entry("DejaVu Sans")],
        };
        assert_eq!(
            preferred_ui_font_fallback(&cache).unwrap().family,
            "DejaVu Sans"
        );
        assert!(preferred_ui_font_fallback(&FontCache {
            version: 1,
            fonts: Vec::new()
        })
        .is_none());
    }

    fn utf16be(s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_be_bytes());
        }
        out
    }

    /// Builds a minimal OpenType `name` table with English Windows records plus optional extra
    /// (language, family) record used to test language preference.
    fn build_name_table(family: &str, subfamily: &str, localized: Option<(u16, &str)>) -> Vec<u8> {
        // (platform, encoding, language, name_id, bytes)
        let mut records: Vec<(u16, u16, u16, u16, Vec<u8>)> = Vec::new();
        records.push((3, 1, 0x0409, 1, utf16be(family)));
        records.push((3, 1, 0x0409, 2, utf16be(subfamily)));
        if let Some((lang, loc_family)) = localized {
            // Appear AFTER the English record to prove ranking (not last-wins) is used.
            records.push((3, 1, lang, 1, utf16be(loc_family)));
        }
        let count = records.len() as u16;
        let str_offset = 6u16 + count * 12;
        let mut strings: Vec<u8> = Vec::new();
        let mut rec_bytes: Vec<u8> = Vec::new();
        for (platform, encoding, language, name_id, data) in &records {
            let off = strings.len() as u16;
            strings.extend_from_slice(data);
            rec_bytes.extend_from_slice(&platform.to_be_bytes());
            rec_bytes.extend_from_slice(&encoding.to_be_bytes());
            rec_bytes.extend_from_slice(&language.to_be_bytes());
            rec_bytes.extend_from_slice(&name_id.to_be_bytes());
            rec_bytes.extend_from_slice(&(data.len() as u16).to_be_bytes());
            rec_bytes.extend_from_slice(&off.to_be_bytes());
        }
        let mut out = Vec::new();
        out.extend_from_slice(&0u16.to_be_bytes()); // format
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(&str_offset.to_be_bytes());
        out.extend_from_slice(&rec_bytes);
        out.extend_from_slice(&strings);
        out
    }

    /// Builds a fake single-table sfnt face containing only a `name` table (enough for the
    /// name/TTC parsers; ab_glyph validation is expected to reject it).
    fn build_fake_face(family: &str, subfamily: &str, localized: Option<(u16, &str)>) -> Vec<u8> {
        let name = build_name_table(family, subfamily, localized);
        let mut face = Vec::new();
        face.extend_from_slice(&[0, 1, 0, 0]); // sfnt version
        face.extend_from_slice(&1u16.to_be_bytes()); // numTables
        face.extend_from_slice(&0u16.to_be_bytes()); // searchRange
        face.extend_from_slice(&0u16.to_be_bytes()); // entrySelector
        face.extend_from_slice(&0u16.to_be_bytes()); // rangeShift
        face.extend_from_slice(b"name");
        face.extend_from_slice(&0u32.to_be_bytes()); // checksum
        face.extend_from_slice(&28u32.to_be_bytes()); // offset
        face.extend_from_slice(&(name.len() as u32).to_be_bytes());
        face.extend_from_slice(&name);
        face
    }

    #[allow(clippy::type_complexity)]
    fn build_fake_ttc(faces: &[(String, String, Option<(u16, String)>)]) -> Vec<u8> {
        let face_bytes: Vec<Vec<u8>> = faces
            .iter()
            .map(|(family, style, loc)| {
                build_fake_face(
                    family,
                    style,
                    loc.as_ref().map(|(lang, s)| (*lang, s.as_str())),
                )
            })
            .collect();
        let num = face_bytes.len();
        let header_len = 12 + 4 * num;
        let mut offsets = Vec::new();
        let mut pos = header_len;
        for f in &face_bytes {
            offsets.push(pos as u32);
            pos += f.len();
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"ttcf");
        out.extend_from_slice(&2u16.to_be_bytes()); // major
        out.extend_from_slice(&0u16.to_be_bytes()); // minor
        out.extend_from_slice(&(num as u32).to_be_bytes());
        for off in &offsets {
            out.extend_from_slice(&off.to_be_bytes());
        }
        for (i, f) in face_bytes.iter().enumerate() {
            let mut fb = f.clone();
            // TTC table offsets are absolute from the start of the collection file.
            let name_abs = offsets[i] + 28;
            fb[20..24].copy_from_slice(&name_abs.to_be_bytes());
            out.extend_from_slice(&fb);
        }
        out
    }

    #[test]
    fn csv_supports_quotes_newlines_and_bom() {
        let input = "\u{FEFF}Name,Note\r\n\"Smith, John\",\"Line1\nLine2\"\r\n\"A \"\"quoted\"\" value\",  padded  \r\n\r\n\"\",end\r\n";
        let (headers, rows) = parse_csv_content(input);
        assert_eq!(headers, vec!["Name", "Note"]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], vec!["Smith, John", "Line1\nLine2"]);
        // Whitespace inside quotes is preserved; unquoted whitespace is trimmed.
        assert_eq!(rows[1], vec!["A \"quoted\" value", "padded"]);
        // Explicit quoted empty field row is preserved; blank lines are skipped.
        assert_eq!(rows[2], vec!["", "end"]);
    }

    #[test]
    fn csv_handles_trailing_comma_and_no_final_newline() {
        let (headers, rows) = parse_csv_content("a,b,c\n1,2,");
        assert_eq!(headers, vec!["a", "b", "c"]);
        assert_eq!(rows, vec![vec!["1", "2", ""]]);
        assert_eq!(parse_csv_content(""), (Vec::new(), Vec::new()));
    }

    #[test]
    fn csv_keeps_quoted_multiline_with_unclosed_quote() {
        let (headers, rows) = parse_csv_content("h1,h2\n\"unterminated,still going");
        assert_eq!(headers, vec!["h1", "h2"]);
        // The unclosed quote consumes the rest of the input as a single field.
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "unterminated,still going");
        assert_eq!(rows[0].len(), 1);
    }

    #[test]
    fn ttc_parses_both_faces_and_ignores_localized_names() {
        let ttc = build_fake_ttc(&[
            (
                "Test Family".to_string(),
                "Regular".to_string(),
                Some((0x0411, "テストファミリー".to_string())),
            ),
            ("Test Family".to_string(), "Bold".to_string(), None),
            ("Other Family".to_string(), "Italic".to_string(), None),
        ]);
        let path = std::env::temp_dir().join(format!(
            "oxide_test_ttc_{}_{}.ttc",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&path, &ttc).unwrap();
        let faces = parse_font_file_seeking(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(faces.len(), 3, "faces: {:?}", faces);
        assert_eq!(faces[0].family, "Test Family");
        assert_eq!(faces[0].style, "Regular");
        assert_eq!(faces[0].index, 0);
        assert_eq!(faces[1].family, "Test Family");
        assert_eq!(faces[1].style, "Bold");
        assert_eq!(faces[1].index, 1);
        assert_eq!(faces[2].family, "Other Family");
        assert_eq!(faces[2].style, "Italic");
        assert_eq!(faces[2].index, 2);
    }

    #[test]
    fn standalone_font_parses_with_index_zero() {
        let face = build_fake_face("Solo Family", "Regular", None);
        let path = std::env::temp_dir().join(format!(
            "oxide_test_ttf_{}_{}.ttf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::write(&path, &face).unwrap();
        let faces = parse_font_file_seeking(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].family, "Solo Family");
        assert_eq!(faces[0].style, "Regular");
        assert_eq!(faces[0].index, 0);
    }

    #[test]
    fn font_style_helpers() {
        assert_eq!(classify_style("Bold"), (true, false));
        assert_eq!(classify_style("Bold Italic"), (true, true));
        assert_eq!(classify_style("Italic"), (false, true));
        assert_eq!(classify_style("Regular"), (false, false));
        assert_eq!(classify_style("Demi"), (true, false));
        assert!(regular_style_rank("Regular") < regular_style_rank("Light"));
        assert!(regular_style_rank("Book") < regular_style_rank("Medium"));
    }

    #[test]
    fn ab_glyph_validation_rejects_fake_and_bad_input() {
        let fake = build_fake_face("No Glyphs", "Regular", None);
        assert!(!is_valid_font(&fake, 0));
        assert!(!is_valid_ttf(b"not a font at all"));
        assert!(!is_valid_font(&[], 0));
    }

    #[test]
    fn resolve_font_path_rejects_traversal_and_untrusted_absolute() {
        assert!(resolve_font_path("..\\..\\evil.ttf").is_none());
        assert!(resolve_font_path("../evil.ttf").is_none());
        assert!(resolve_font_path("C:\\Windows\\System32\\drivers\\etc\\hosts").is_none());
        assert!(resolve_font_path("").is_none());
    }

    #[test]
    fn settings_defaults_and_ui_scale_validation() {
        let s: StudioSettings = serde_json::from_str(r#"{"ui_scale":1.0}"#).unwrap();
        assert!(!s.dark_mode);
        assert!(s.recent_files.is_empty());
        let s: StudioSettings =
            serde_json::from_str(r#"{"ui_scale":1.15,"dark_mode":true,"recent_files":["a"]}"#)
                .unwrap();
        assert!(s.dark_mode);
        assert_eq!(sanitize_ui_scale(9.0), 1.5);
        assert_eq!(sanitize_ui_scale(0.1), 0.85);
        assert_eq!(sanitize_ui_scale(f32::NAN), 1.0);
        assert_eq!(StudioSettings::default().ui_scale, 1.0);
    }

    #[test]
    fn font_cache_version_is_current() {
        assert_eq!(FONT_CACHE_VERSION, 3);
    }

    fn temp_settings_path(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "oxide_settings_{}_{}_{}_{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            SEQ.fetch_add(1, Ordering::Relaxed),
            tag
        ))
    }

    fn utf16_bom_bytes(text: &str, little_endian: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if little_endian {
            out.extend_from_slice(&[0xFF, 0xFE]);
        } else {
            out.extend_from_slice(&[0xFE, 0xFF]);
        }
        for unit in text.encode_utf16() {
            out.extend_from_slice(&if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        out
    }

    #[test]
    fn settings_load_strips_utf8_and_utf16_boms() {
        let json = r#"{"ui_scale":1.25,"recent_files":["C:\\docs\\a.oxpub"],"dark_mode":true}"#;
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("plain-utf8", json.as_bytes().to_vec()),
            ("utf8-bom", {
                let mut b = vec![0xEF, 0xBB, 0xBF];
                b.extend_from_slice(json.as_bytes());
                b
            }),
            ("utf16le-bom", utf16_bom_bytes(json, true)),
            ("utf16be-bom", utf16_bom_bytes(json, false)),
        ];
        for (tag, bytes) in cases {
            let path = temp_settings_path(tag);
            std::fs::write(&path, &bytes).expect("write settings fixture");
            let loaded = StudioSettings::load_from_path(&path);
            let _ = std::fs::remove_file(&path);
            assert_eq!(loaded.ui_scale, 1.25, "case {tag}");
            assert!(loaded.dark_mode, "case {tag}");
            assert_eq!(loaded.recent_files, vec!["C:\\docs\\a.oxpub"], "case {tag}");
        }
    }

    #[test]
    fn settings_load_clamps_invalid_values_and_ignores_garbage() {
        let path = temp_settings_path("clamp");
        std::fs::write(&path, br#"{"ui_scale":9.0,"dark_mode":true}"#).unwrap();
        let loaded = StudioSettings::load_from_path(&path);
        assert_eq!(loaded.ui_scale, 1.5);
        assert!(loaded.dark_mode);
        std::fs::write(&path, br#"{"ui_scale":0.01}"#).unwrap();
        assert_eq!(StudioSettings::load_from_path(&path).ui_scale, 0.85);

        // Invalid JSON (with a BOM) and a BOM-only file both fall back to defaults.
        std::fs::write(&path, b"\xEF\xBB\xBF{not json").unwrap();
        let fallback = StudioSettings::load_from_path(&path);
        assert_eq!(fallback.ui_scale, 1.0);
        assert!(!fallback.dark_mode);
        std::fs::write(&path, b"\xEF\xBB\xBF").unwrap();
        assert_eq!(StudioSettings::load_from_path(&path).ui_scale, 1.0);
        let _ = std::fs::remove_file(&path);
        assert_eq!(StudioSettings::load_from_path(&path).ui_scale, 1.0);
    }

    /// Verifies that a settings file written by `save()` into a temp `%APPDATA%` is picked up by
    /// `StudioSettings::load()` (simulating an app restart) and that the saved scale is accepted
    /// by egui's `set_pixels_per_point` (the call app.rs makes at startup).
    #[test]
    fn saved_ui_scale_is_loaded_from_temp_appdata_and_applies_to_egui_context() {
        use std::ffi::OsString;
        use std::sync::Mutex;

        static ENV_LOCK: Mutex<()> = Mutex::new(());
        struct EnvRestore(Option<OsString>);
        impl Drop for EnvRestore {
            fn drop(&mut self) {
                unsafe {
                    match &self.0 {
                        Some(v) => std::env::set_var("APPDATA", v),
                        None => std::env::remove_var("APPDATA"),
                    }
                }
            }
        }

        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!(
            "oxide_appdata_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&base).expect("create temp APPDATA");

        let old = std::env::var_os("APPDATA");
        let _restore = EnvRestore(old);
        // SAFETY: test-only environment mutation; serialized by ENV_LOCK and restored on drop.
        unsafe {
            std::env::set_var("APPDATA", &base);
        }

        // Simulate a saved non-BOM settings file produced by the app itself.
        let saved = StudioSettings {
            ui_scale: 1.25,
            recent_files: vec!["C:\\docs\\saved.oxpub".to_string()],
            dark_mode: true,
            ..StudioSettings::default()
        };
        saved.save();
        let settings_path = app_data_path(SETTINGS_FILE);
        let raw = std::fs::read(&settings_path).expect("settings file should be written");
        assert!(
            !raw.starts_with(&[0xEF, 0xBB, 0xBF]),
            "saved settings must be plain UTF-8 (no BOM)"
        );

        // Simulated restart: load from %APPDATA% as new() does.
        let loaded = StudioSettings::load();
        assert_eq!(loaded.ui_scale, 1.25);
        assert!(loaded.dark_mode);
        assert_eq!(loaded.recent_files, vec!["C:\\docs\\saved.oxpub"]);

        // Mirror app.rs startup: theme is applied, then pixels_per_point is set from ui_scale.
        // egui applies a new pixels_per_point at the start of the next frame, so run one frame.
        let ctx = eframe::egui::Context::default();
        apply_studio_theme(&ctx, loaded.dark_mode);
        ctx.set_pixels_per_point(loaded.ui_scale.clamp(0.85_f32, 1.5_f32));
        let _ = ctx.run(eframe::egui::RawInput::default(), |_| {});
        assert!(
            (ctx.pixels_per_point() - 1.25).abs() < 1e-3,
            "egui pixels_per_point={} (expected 1.25)",
            ctx.pixels_per_point()
        );

        // Leave the tiny temp APPDATA directory in place: another test (ONNX end-to-end) may be
        // writing under %APPDATA% concurrently when this test restores the original environment.
        let _ = &base;
    }

    /// Optional real-font smoke test (skips gracefully on machines without these Windows fonts).
    #[cfg(target_os = "windows")]
    #[test]
    fn real_windows_font_resolution_and_ttc_face_validation() {
        let fonts_dir = std::path::Path::new(r"C:\Windows\Fonts");
        if fonts_dir.join("ariblk.ttf").is_file() {
            assert!(
                resolve_font_path("ariblk.ttf").is_some(),
                "seeded relative name should resolve"
            );
            assert!(
                resolve_font_path(r"C:\Windows\Fonts\ariblk.ttf").is_some(),
                "absolute system font path should resolve"
            );
        }
        // Cambria's regular face is seeded as a relative collection name; it must resolve and
        // validate face 0 via the fallback directory lookup.
        if fonts_dir.join("cambria.ttc").is_file() {
            let p = resolve_font_path("cambria.ttc").expect("seeded cambria.ttc should resolve");
            let bytes = std::fs::read(&p).expect("read cambria.ttc");
            assert!(is_valid_font(&bytes, 0), "Cambria face 0 should validate");
            let faces = parse_font_file_seeking(&p);
            assert!(faces.iter().any(|f| f.family == "Cambria" && f.index == 0));
        }
        let yahei = fonts_dir.join("msyh.ttc");
        if yahei.is_file() {
            let faces = parse_font_file_seeking(&yahei);
            let face = faces.iter().find(|f| f.family == "Microsoft YaHei");
            if let Some(face) = face {
                assert_eq!(face.index, 0);
                assert_eq!(face.style, "Regular");
                let bytes = std::fs::read(&yahei).expect("read msyh.ttc");
                assert!(
                    is_valid_font(&bytes, face.index),
                    "ab_glyph should validate TTC face 0"
                );
                // Index past the collection end must be rejected, not panic.
                assert!(!is_valid_font(&bytes, 99));
            }
        }
    }

    fn srgb_channel_to_linear(value: u8) -> f32 {
        let c = value as f32 / 255.0_f32;
        if c <= 0.04045_f32 {
            c / 12.92_f32
        } else {
            ((c + 0.055_f32) / 1.055_f32).powf(2.4_f32)
        }
    }

    fn relative_luminance(color: egui::Color32) -> f32 {
        0.2126_f32 * srgb_channel_to_linear(color.r())
            + 0.7152_f32 * srgb_channel_to_linear(color.g())
            + 0.0722_f32 * srgb_channel_to_linear(color.b())
    }

    fn contrast_ratio(a: egui::Color32, b: egui::Color32) -> f32 {
        let (la, lb) = (relative_luminance(a), relative_luminance(b));
        (la.max(lb) + 0.05_f32) / (la.min(lb) + 0.05_f32)
    }

    #[test]
    fn apply_studio_theme_installs_the_design_tokens() {
        let ctx = egui::Context::default();
        apply_studio_theme(&ctx, false);
        let style = ctx.style();
        assert!((style.spacing.item_spacing.x - tokens::SPACE_2).abs() < 0.01_f32);
        assert!((style.spacing.button_padding.x - 10.0_f32).abs() < 0.01_f32);
        assert_eq!(
            style
                .text_styles
                .get(&egui::TextStyle::Body)
                .map(|f| f.size),
            Some(tokens::TYPE_BODY)
        );
        assert_eq!(
            style
                .text_styles
                .get(&egui::TextStyle::Heading)
                .map(|f| f.size),
            Some(tokens::TYPE_DISPLAY)
        );
        assert!(style.visuals.window_rounding.nw >= tokens::RADIUS_LG);
        assert!((style.spacing.interact_size.y - tokens::ROW_DEFAULT).abs() < 0.01_f32);
    }

    #[test]
    fn light_and_dark_palettes_meet_text_contrast_targets() {
        for (name, pal) in [("light", PALETTE_LIGHT), ("dark", PALETTE_DARK)] {
            let text_on_panel = contrast_ratio(pal.text_main, pal.panel_bg);
            assert!(
                text_on_panel >= 7.0_f32,
                "{name}: primary text contrast {text_on_panel:.2} < 7.0"
            );
            let muted_on_panel = contrast_ratio(pal.text_muted, pal.panel_bg);
            assert!(
                muted_on_panel >= 4.5_f32,
                "{name}: muted text contrast {muted_on_panel:.2} < 4.5"
            );
            let muted_on_surface = contrast_ratio(pal.text_muted, pal.surface);
            assert!(
                muted_on_surface >= 4.5_f32,
                "{name}: muted text on card contrast {muted_on_surface:.2} < 4.5"
            );
            let accent_on_panel = contrast_ratio(pal.accent, pal.panel_bg);
            assert!(
                accent_on_panel >= 4.5_f32,
                "{name}: accent text contrast {accent_on_panel:.2} < 4.5"
            );
            let on_accent = contrast_ratio(pal.on_accent, pal.accent);
            assert!(
                on_accent >= 4.5_f32,
                "{name}: primary button label contrast {on_accent:.2} < 4.5"
            );
            for (tone, color) in [
                ("success", pal.success),
                ("warning", pal.warning),
                ("danger", pal.danger),
            ] {
                let ratio = contrast_ratio(color, pal.surface);
                assert!(
                    ratio >= 4.5_f32,
                    "{name}: {tone} text contrast {ratio:.2} < 4.5"
                );
            }
        }
    }
}

// ============================================================================
