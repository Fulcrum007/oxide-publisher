use crate::*;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

// ============================================================================
// 0. DOCUMENT SCHEMA & DATA-INTEGRITY BOUNDS
// ============================================================================

/// Schema version written by this build. Unversioned `.oxpub` files are upgraded to this version
/// by [`PublisherDocument::repair_loaded_document`].
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Hard cap on pages accepted from a file (guards against allocation/DoS bombs).
pub const MAX_DOCUMENT_PAGES: usize = 10_000;
/// Hard caps on table dimensions (rows x cols).
pub const MAX_TABLE_ROWS: usize = 512;
pub const MAX_TABLE_COLS: usize = 512;
/// Hard cap on the first page/serial number.
pub const MAX_PAGE_START_NUMBER: u32 = 1_000_000;
/// Hard caps for print job copies, step-and-repeat tiles and total imposed sheets.
pub const MAX_PRINT_JOB_COPIES: usize = 999;
pub const MAX_COPIES_COUNT: usize = 9_999;
pub const MAX_TOTAL_SHEETS: usize = 10_000;
/// Auto-grid is capped so pathological page sizes can never build huge grids.
pub const MAX_AUTO_GRID_COLS: usize = 64;
pub const MAX_AUTO_GRID_ROWS: usize = 64;
/// Manual grid override bounds (matches the print setup UI).
pub const MAX_MANUAL_GRID: usize = 12;
/// User guides are capped to keep guide hit-testing/drawing bounded.
pub const MAX_USER_GUIDES: usize = 1_000;
/// Maximum characters kept in `PrintSetupSettings::page_range_text`.
pub const MAX_PAGE_RANGE_TEXT_CHARS: usize = 4_096;
/// Values above this fall back to decimal in `to_roman_upper` (avoids multi-megabyte strings).
pub const MAX_ROMAN_NUMERAL_VALUE: u32 = 3_999_999;

const MIN_PAGE_DIM_PT: f32 = 18.0; // 0.25 in
const MAX_PAGE_DIM_PT: f32 = 20_000.0; // ~278 in
const MAX_PAGE_MARGIN_PT: f32 = 1_000.0;
const MAX_BLEED_PT: f32 = 72.0;
const MAX_ELEMENT_COORD_PT: f32 = 1_000_000.0;
pub(crate) const MAX_ELEMENT_DIM_PT: f32 = 100_000.0;
const MAX_ROTATION_DEG: f32 = 3_600.0;
const MIN_FONT_SIZE_PT: f32 = 1.0;
const MAX_FONT_SIZE_PT: f32 = 2_000.0;
const MIN_LINE_HEIGHT_FACTOR: f32 = 0.5;
const MAX_LINE_HEIGHT_FACTOR: f32 = 5.0;
const MAX_OUTLINE_WIDTH_PT: f32 = 100.0;
const MAX_SHADOW_OFFSET_PT: f32 = 500.0;
const MAX_SHADOW_BLUR_PT: f32 = 500.0;
const MAX_STROKE_WIDTH_PT: f32 = 1_000.0;
const MAX_CORNER_RADIUS_PT: f32 = 1_000.0;
const MAX_GRADIENT_ANGLE_DEG: f32 = 3_600.0;
const MAX_TEXT_COLUMNS: usize = 6;
const MAX_TEXT_COLUMN_GUTTER_PT: f32 = 500.0;
const MAX_TEXT_PADDING_PT: f32 = 500.0;
/// Bounds for the signed first-line indent of a text frame (points). Positive values indent the
/// first wrapped line of each paragraph to the right of the frame's normal content-left; negative
/// values are hanging indents. Also used by the rich layout engine to sanitize its frame spec.
pub(crate) const MAX_TEXT_FIRST_LINE_INDENT_PT: f32 = 1_000.0;
/// Upper bound for the paragraph `space_before_pt` / `space_after_pt` style fields (points).
/// Values are non-negative; the paragraph transition gap is the sum of the two fields (see
/// `rich_text::paragraph_spacing_gap_pt`).
pub(crate) const MAX_TEXT_PARAGRAPH_SPACE_PT: f32 = 1_000.0;
const MAX_TABLE_PADDING_PT: f32 = 200.0;
const MAX_TABLE_BORDER_PT: f32 = 100.0;
const MAX_TABLE_TRACK_PT: f32 = 10_000.0;
const MAX_GUIDE_COUNT: usize = 12;
const MAX_GUIDE_GUTTER_PT: f32 = 500.0;
const MIN_BASELINE_SPACING_PT: f32 = 1.0;
const MAX_BASELINE_SPACING_PT: f32 = 500.0;
const MAX_SHEET_MARGIN_PT: f32 = 1_000.0;
const MAX_TILE_GAP_PT: f32 = 1_000.0;
/// Maximum per-side cutting bleed for tiled layouts (10 mm).
pub const MAX_CUTTING_BLEED_PT: f32 = 10.0_f32 * POINTS_PER_MM;
const MIN_PRINT_DPI: f32 = 150.0;
const MAX_PRINT_DPI: f32 = 600.0;
const MAX_START_ROW_COL: usize = 64;
/// Mixed-size tile layout limits (Rush ID / photo-sheet mode).
pub const MAX_MIXED_TILE_SPECS: usize = 64;
pub const MAX_MIXED_TILE_COPIES: usize = 999;
pub const MAX_MIXED_TILE_PLACEMENTS: usize = 10_000;
pub const MIN_MIXED_TILE_PT: f32 = 18.0;
pub const MAX_MIXED_TILE_PT: f32 = 120.0 * POINTS_PER_INCH;
/// Quick-add tile presets for the mixed-size layout.
pub const MIXED_TILE_ONE_INCH_PT: f32 = POINTS_PER_INCH;
pub const MIXED_TILE_TWO_INCH_PT: f32 = 2.0 * POINTS_PER_INCH;
/// Philippine passport photo size: 35 × 45 mm.
pub const MIXED_TILE_PASSPORT_W_PT: f32 = 35.0 * POINTS_PER_MM;
pub const MIXED_TILE_PASSPORT_H_PT: f32 = 45.0 * POINTS_PER_MM;

fn is_passport_tile_size(width_pt: f32, height_pt: f32) -> bool {
    let tolerance = 1.0_f32;
    ((width_pt - MIXED_TILE_PASSPORT_W_PT).abs() < tolerance
        && (height_pt - MIXED_TILE_PASSPORT_H_PT).abs() < tolerance)
        || ((width_pt - MIXED_TILE_PASSPORT_H_PT).abs() < tolerance
            && (height_pt - MIXED_TILE_PASSPORT_W_PT).abs() < tolerance)
}
/// Maximum booklet creep compensation accepted from a file/UI (1 inch).
const MAX_BOOKLET_CREEP_PT: f32 = 72.0;
/// Maximum back-side duplex registration offset accepted from a file/UI (1 inch).
const MAX_BACK_SIDE_OFFSET_PT: f32 = 72.0;
/// Maximum number of elements accepted from a single external clipboard payload.
pub const MAX_PASTED_ELEMENTS: usize = 1_000;
/// Maximum number of named text styles kept in a document (`PublisherDocument::text_styles`).
pub const MAX_TEXT_STYLES: usize = 128;
/// Maximum number of named character styles kept in a document (`PublisherDocument::character_styles`).
pub const MAX_CHARACTER_STYLES: usize = 64;
/// Maximum length (in characters) of a named text/character style's name.
pub const MAX_TEXT_STYLE_NAME_CHARS: usize = 128;
/// Preferred height (points) of the independent paragraph frame created by
/// `Insert Next-Style Paragraph`; clamped to the page's content height.
pub const NEXT_STYLE_PARAGRAPH_HEIGHT_PT: f32 = 96.0;
/// Vertical gap (points) between the story's last frame and the new next-style paragraph frame.
pub const NEXT_STYLE_PARAGRAPH_GAP_PT: f32 = 12.0;

// ---------------------------------------------------------------------------
// Small clamping / default helpers shared by repair, validation and layout.
// ---------------------------------------------------------------------------

fn clamp_num(value: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        min
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

fn default_true() -> bool {
    true
}
fn is_false(value: &bool) -> bool {
    !*value
}
fn default_bleed_pt() -> f32 {
    DEFAULT_BLEED_PT
}
fn default_page_width_pt() -> f32 {
    612.0
}
fn default_page_height_pt() -> f32 {
    792.0
}
fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}
fn default_element_opacity() -> f32 {
    1.0
}
fn default_element_layer_id() -> u8 {
    1
}
fn default_text_columns() -> usize {
    1
}
fn default_padding_pt() -> [f32; 4] {
    [0.0; 4]
}
fn default_table_dim() -> usize {
    1
}
fn default_table_padding_pt() -> f32 {
    4.0
}
fn default_table_border_width() -> f32 {
    1.0
}
fn default_table_border_color() -> [u8; 4] {
    [60, 60, 60, 255]
}
fn default_effective_dpi() -> u32 {
    300
}

fn sanitize_page_range_text(raw: &str) -> String {
    let trimmed = raw.trim_end_matches('\0');
    if trimmed.chars().count() <= MAX_PAGE_RANGE_TEXT_CHARS {
        return trimmed.to_string();
    }
    trimmed.chars().take(MAX_PAGE_RANGE_TEXT_CHARS).collect()
}

/// Clamp a document/sheet paper format. `Custom` dimensions are coerced to a printable range.
fn clamp_page_format(format: PageFormat) -> PageFormat {
    match format {
        PageFormat::Custom {
            width_pt,
            height_pt,
        } => PageFormat::Custom {
            width_pt: clamp_num(width_pt, MIN_PAGE_DIM_PT, MAX_PAGE_DIM_PT),
            height_pt: clamp_num(height_pt, MIN_PAGE_DIM_PT, MAX_PAGE_DIM_PT),
        },
        other => other,
    }
}

/// Safe dimensions for layout math: never NaN, never zero/negative, never absurd.
fn safe_format_dimensions(format: PageFormat) -> egui::Vec2 {
    let raw = format.dimensions_pt();
    egui::vec2(
        clamp_num(raw.x, 1.0, MAX_PAGE_DIM_PT),
        clamp_num(raw.y, 1.0, MAX_PAGE_DIM_PT),
    )
}

// 3. PAGE FORMATS, STYLES, SHAPE LIBRARY & ELEMENT MODEL
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PageFormat {
    LetterPortrait,
    LetterLandscape,
    FolioPortrait,  // 8.5 × 13 in (Long Bond / PH Legal)
    FolioLandscape, // 13 × 8.5 in
    LegalPortrait,  // 8.5 × 14 in (Standard US Legal)
    LegalLandscape, // 14 × 8.5 in
    A4Portrait,
    A4Landscape,
    A3Portrait,
    A3Landscape,
    Tabloid,
    BusinessCardUS,
    VehicleDecal, // 4.5 × 4.0 in (324 × 288 pt) Commercial Sticker / Decal
    A5Portrait,
    A5Landscape,
    A6Portrait,
    A6Landscape,
    Photo3RPortrait,
    Photo3RLandscape,
    Photo4RPortrait,
    Photo4RLandscape,
    Photo5RPortrait,
    Photo5RLandscape,
    Photo8RPortrait,
    Photo8RLandscape,
    Photo10RPortrait,
    Photo10RLandscape,
    PvcIdSheet,          // 200 × 300 mm (567 × 850 pt) PVC ID sheet
    PvcIdSheetLandscape, // 300 × 200 mm (850 × 567 pt)
    Custom {
        #[serde(default = "default_page_width_pt")]
        width_pt: f32,
        #[serde(default = "default_page_height_pt")]
        height_pt: f32,
    },
}

/// Descriptive name for a custom page size that matches a common physical paper format.
fn custom_page_format_name(width_pt: f32, height_pt: f32) -> &'static str {
    let w_in = width_pt / POINTS_PER_INCH;
    let h_in = height_pt / POINTS_PER_INCH;
    let eq = |a: f32, b: f32| (a - b).abs() < 0.05_f32;
    let w_mm = width_pt / POINTS_PER_MM;
    let h_mm = height_pt / POINTS_PER_MM;
    let eq_mm = |a: f32, b: f32| (a - b).abs() < 0.5_f32;
    if eq_mm(w_mm, 200.0) && eq_mm(h_mm, 300.0) {
        "PVC ID Sheet"
    } else if eq_mm(w_mm, 300.0) && eq_mm(h_mm, 200.0) {
        "PVC ID Sheet Landscape"
    } else if eq(w_in, 8.5) && eq(h_in, 13.0) {
        "Folio / Long Bond"
    } else if eq(w_in, 13.0) && eq(h_in, 8.5) {
        "Folio Landscape"
    } else if eq(w_in, 8.5) && eq(h_in, 14.0) {
        "Legal Portrait"
    } else if eq(w_in, 14.0) && eq(h_in, 8.5) {
        "Legal Landscape"
    } else if eq(w_in, 3.5) && eq(h_in, 3.5) {
        "Square Note / Decal"
    } else if eq(w_in, 4.0) && eq(h_in, 4.0) {
        "Square Format"
    } else if eq(w_in, 3.5) && eq(h_in, 5.0) {
        "3R Photo"
    } else if eq(w_in, 5.0) && eq(h_in, 3.5) {
        "3R Photo Landscape"
    } else if eq(w_in, 4.0) && eq(h_in, 6.0) {
        "4R Photo"
    } else if eq(w_in, 6.0) && eq(h_in, 4.0) {
        "4R Photo Landscape"
    } else if eq(w_in, 5.0) && eq(h_in, 7.0) {
        "5R Photo"
    } else if eq(w_in, 7.0) && eq(h_in, 5.0) {
        "5R Photo Landscape"
    } else if eq(w_in, 8.0) && eq(h_in, 10.0) {
        "8R Photo"
    } else if eq(w_in, 10.0) && eq(h_in, 8.0) {
        "8R Photo Landscape"
    } else if eq(w_in, 10.0) && eq(h_in, 12.0) {
        "10R Photo"
    } else if eq(w_in, 12.0) && eq(h_in, 10.0) {
        "10R Photo Landscape"
    } else {
        "Custom"
    }
}

impl PageFormat {
    pub fn dimensions_pt(self) -> egui::Vec2 {
        match self {
            Self::LetterPortrait => egui::vec2(612.0_f32, 792.0_f32),
            Self::LetterLandscape => egui::vec2(792.0_f32, 612.0_f32),
            Self::FolioPortrait => egui::vec2(612.0_f32, 936.0_f32),
            Self::FolioLandscape => egui::vec2(936.0_f32, 612.0_f32),
            Self::LegalPortrait => egui::vec2(612.0_f32, 1008.0_f32),
            Self::LegalLandscape => egui::vec2(1008.0_f32, 612.0_f32),
            Self::A4Portrait => egui::vec2(595.28_f32, 841.89_f32),
            Self::A4Landscape => egui::vec2(841.89_f32, 595.28_f32),
            Self::A3Portrait => egui::vec2(841.89_f32, 1190.55_f32),
            Self::A3Landscape => egui::vec2(1190.55_f32, 841.89_f32),
            Self::Tabloid => egui::vec2(792.0_f32, 1224.0_f32),
            Self::BusinessCardUS => egui::vec2(252.0_f32, 144.0_f32),
            Self::VehicleDecal => egui::vec2(324.0_f32, 288.0_f32), // 4.5 × 4.0 in
            Self::A5Portrait => egui::vec2(148.0_f32 * POINTS_PER_MM, 210.0_f32 * POINTS_PER_MM),
            Self::A5Landscape => egui::vec2(210.0_f32 * POINTS_PER_MM, 148.0_f32 * POINTS_PER_MM),
            Self::A6Portrait => egui::vec2(105.0_f32 * POINTS_PER_MM, 148.0_f32 * POINTS_PER_MM),
            Self::A6Landscape => egui::vec2(148.0_f32 * POINTS_PER_MM, 105.0_f32 * POINTS_PER_MM),
            Self::Photo3RPortrait => {
                egui::vec2(3.5_f32 * POINTS_PER_INCH, 5.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo3RLandscape => {
                egui::vec2(5.0_f32 * POINTS_PER_INCH, 3.5_f32 * POINTS_PER_INCH)
            }
            Self::Photo4RPortrait => {
                egui::vec2(4.0_f32 * POINTS_PER_INCH, 6.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo4RLandscape => {
                egui::vec2(6.0_f32 * POINTS_PER_INCH, 4.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo5RPortrait => {
                egui::vec2(5.0_f32 * POINTS_PER_INCH, 7.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo5RLandscape => {
                egui::vec2(7.0_f32 * POINTS_PER_INCH, 5.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo8RPortrait => {
                egui::vec2(8.0_f32 * POINTS_PER_INCH, 10.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo8RLandscape => {
                egui::vec2(10.0_f32 * POINTS_PER_INCH, 8.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo10RPortrait => {
                egui::vec2(10.0_f32 * POINTS_PER_INCH, 12.0_f32 * POINTS_PER_INCH)
            }
            Self::Photo10RLandscape => {
                egui::vec2(12.0_f32 * POINTS_PER_INCH, 10.0_f32 * POINTS_PER_INCH)
            }
            Self::PvcIdSheet => egui::vec2(200.0_f32 * POINTS_PER_MM, 300.0_f32 * POINTS_PER_MM),
            Self::PvcIdSheetLandscape => {
                egui::vec2(300.0_f32 * POINTS_PER_MM, 200.0_f32 * POINTS_PER_MM)
            }
            Self::Custom {
                width_pt,
                height_pt,
            } => egui::vec2(width_pt, height_pt),
        }
    }

    pub fn normalize_standard(self) -> Self {
        let Self::Custom {
            width_pt,
            height_pt,
        } = self
        else {
            return self;
        };
        let candidates = [
            Self::LetterPortrait,
            Self::LetterLandscape,
            Self::FolioPortrait,
            Self::FolioLandscape,
            Self::LegalPortrait,
            Self::LegalLandscape,
            Self::A4Portrait,
            Self::A4Landscape,
            Self::A3Portrait,
            Self::A3Landscape,
            Self::Tabloid,
            Self::A5Portrait,
            Self::A5Landscape,
            Self::A6Portrait,
            Self::A6Landscape,
            Self::Photo3RPortrait,
            Self::Photo3RLandscape,
            Self::Photo4RPortrait,
            Self::Photo4RLandscape,
            Self::Photo5RPortrait,
            Self::Photo5RLandscape,
            Self::Photo8RPortrait,
            Self::Photo8RLandscape,
            Self::Photo10RPortrait,
            Self::Photo10RLandscape,
            Self::PvcIdSheet,
            Self::PvcIdSheetLandscape,
        ];
        for cand in candidates {
            let d = cand.dimensions_pt();
            if (width_pt - d.x).abs() < 2.0_f32 && (height_pt - d.y).abs() < 2.0_f32 {
                return cand;
            }
        }
        self
    }

    pub fn label(self) -> String {
        match self {
            Self::LetterPortrait => "Letter Portrait (8.5 × 11 in)".to_string(),
            Self::LetterLandscape => "Letter Landscape (11 × 8.5 in)".to_string(),
            Self::FolioPortrait => "Folio / Long Bond (8.5 × 13 in)".to_string(),
            Self::FolioLandscape => "Folio Landscape (13 × 8.5 in)".to_string(),
            Self::LegalPortrait => "Legal Portrait (8.5 × 14 in)".to_string(),
            Self::LegalLandscape => "Legal Landscape (14 × 8.5 in)".to_string(),
            Self::A4Portrait => "A4 Portrait (210 × 297 mm)".to_string(),
            Self::A4Landscape => "A4 Landscape (297 × 210 mm)".to_string(),
            Self::A3Portrait => "A3 Commercial (297 × 420 mm)".to_string(),
            Self::A3Landscape => "A3 Landscape (420 × 297 mm)".to_string(),
            Self::Tabloid => "Tabloid (11 × 17 in)".to_string(),
            Self::BusinessCardUS => "US Calling Card (3.5 × 2.0 in)".to_string(),
            Self::VehicleDecal => "Delivery Vehicle Decal (4.5 × 4.0 in)".to_string(),
            Self::A5Portrait => "A5 Portrait (148 × 210 mm)".to_string(),
            Self::A5Landscape => "A5 Landscape (210 × 148 mm)".to_string(),
            Self::A6Portrait => "A6 Portrait (105 × 148 mm)".to_string(),
            Self::A6Landscape => "A6 Landscape (148 × 105 mm)".to_string(),
            Self::Photo3RPortrait => "3R Photo (3.5 × 5 in)".to_string(),
            Self::Photo3RLandscape => "3R Photo Landscape (5 × 3.5 in)".to_string(),
            Self::Photo4RPortrait => "4R Photo (4 × 6 in)".to_string(),
            Self::Photo4RLandscape => "4R Photo Landscape (6 × 4 in)".to_string(),
            Self::Photo5RPortrait => "5R Photo (5 × 7 in)".to_string(),
            Self::Photo5RLandscape => "5R Photo Landscape (7 × 5 in)".to_string(),
            Self::Photo8RPortrait => "8R Photo (8 × 10 in)".to_string(),
            Self::Photo8RLandscape => "8R Photo Landscape (10 × 8 in)".to_string(),
            Self::Photo10RPortrait => "10R Photo (10 × 12 in)".to_string(),
            Self::Photo10RLandscape => "10R Photo Landscape (12 × 10 in)".to_string(),
            Self::PvcIdSheet => "PVC ID Sheet (200 × 300 mm)".to_string(),
            Self::PvcIdSheetLandscape => "PVC ID Sheet Landscape (300 × 200 mm)".to_string(),
            Self::Custom {
                width_pt,
                height_pt,
            } => {
                let name = custom_page_format_name(width_pt, height_pt);
                format!(
                    "{} ({:.2} × {:.2} in)",
                    name,
                    width_pt / POINTS_PER_INCH,
                    height_pt / POINTS_PER_INCH
                )
            }
        }
    }

    /// Short format name without dimensions, used when dimensions are shown in a chosen unit.
    pub fn name(self) -> &'static str {
        match self {
            Self::LetterPortrait => "Letter Portrait",
            Self::LetterLandscape => "Letter Landscape",
            Self::FolioPortrait => "Folio / Long Bond",
            Self::FolioLandscape => "Folio Landscape",
            Self::LegalPortrait => "Legal Portrait",
            Self::LegalLandscape => "Legal Landscape",
            Self::A4Portrait => "A4 Portrait",
            Self::A4Landscape => "A4 Landscape",
            Self::A3Portrait => "A3 Commercial",
            Self::A3Landscape => "A3 Landscape",
            Self::Tabloid => "Tabloid",
            Self::BusinessCardUS => "US Calling Card",
            Self::VehicleDecal => "Delivery Vehicle Decal",
            Self::A5Portrait => "A5 Portrait",
            Self::A5Landscape => "A5 Landscape",
            Self::A6Portrait => "A6 Portrait",
            Self::A6Landscape => "A6 Landscape",
            Self::Photo3RPortrait => "3R Photo",
            Self::Photo3RLandscape => "3R Photo Landscape",
            Self::Photo4RPortrait => "4R Photo",
            Self::Photo4RLandscape => "4R Photo Landscape",
            Self::Photo5RPortrait => "5R Photo",
            Self::Photo5RLandscape => "5R Photo Landscape",
            Self::Photo8RPortrait => "8R Photo",
            Self::Photo8RLandscape => "8R Photo Landscape",
            Self::Photo10RPortrait => "10R Photo",
            Self::Photo10RLandscape => "10R Photo Landscape",
            Self::PvcIdSheet => "PVC ID Sheet",
            Self::PvcIdSheetLandscape => "PVC ID Sheet Landscape",
            Self::Custom {
                width_pt,
                height_pt,
            } => custom_page_format_name(width_pt, height_pt),
        }
    }

    /// Label with dimensions rendered in the document's selected measurement unit.
    pub fn label_in_unit(self, unit: UnitSystem) -> String {
        let dim = self.dimensions_pt();
        format!("{} ({})", self.name(), unit.format_pair(dim.x, dim.y))
    }

    pub fn is_same_preset(&self, other: &PageFormat) -> bool {
        let a = self.dimensions_pt();
        let b = other.dimensions_pt();
        (a.x - b.x).abs() < 0.5_f32 && (a.y - b.y).abs() < 0.5_f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageMargins {
    pub top: f32,
    pub bottom: f32,
    pub inside_left: f32,
    pub outside_right: f32,
    #[serde(default = "default_bleed_pt")]
    pub bleed: f32,
}

impl Default for PageMargins {
    fn default() -> Self {
        Self {
            top: 36.0_f32,
            bottom: 36.0_f32,
            inside_left: 36.0_f32,
            outside_right: 36.0_f32,
            bleed: DEFAULT_BLEED_PT,
        }
    }
}

pub type ElementId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HorizontalAlign {
    Left,
    Center,
    Right,
    Justified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VerticalAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// How a text frame's geometry follows its story.
///
/// Auto-size modes are honoured only for a standalone frame whose story is not threaded (a frame
/// with no `flow_prev`/`flow_next` links and a chain of length one). On threaded stories the
/// layout treats the mode as [`TextAutoSize::Fixed`]; the stored value is kept so that unlinking a
/// frame restores its preference. `artistic` is likewise ignored for threaded stories.
///
/// `artistic` (in [`ElementPayload::TextFrame`]) disables automatic wrapping: lines break only at
/// explicit newlines and may overflow the frame width. The modes combine with it predictably:
///
/// * [`TextAutoSize::Fixed`]: frame geometry is user-controlled; with `artistic` the text simply
///   does not wrap (long lines may spill past the frame edge).
/// * [`TextAutoSize::FitHeight`]: width stays fixed; the frame height is set so every laid-out line
///   fits (text still wraps unless `artistic` is set).
/// * [`TextAutoSize::FitBoth`]: both width and height are set to the text's natural unwrapped size
///   (explicit newlines still break lines); the frame grows/shrinks to the longest line's width
///   and the sum of the line heights. This is the "heading/caption" mode and is the same with or
///   without `artistic`; with `artistic` the fitted frame also keeps wrapping disabled.
///
/// Frame-text "fit text to frame" (font shrinking) is a separate option,
/// [`TextStyle::auto_shrink_to_fit`]; auto-size never changes font sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextAutoSize {
    /// Frame geometry is user-controlled (legacy/default behavior).
    #[default]
    Fixed,
    /// Width is fixed; height is fitted to all laid-out lines.
    FitHeight,
    /// Both width and height are fitted to the text's natural (unwrapped) size.
    FitBoth,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub font_family: String,
    pub font_size: f32,
    pub line_height_factor: f32,
    /// Extra advance in points added after each character except the last (negative tightens).
    #[serde(default)]
    pub tracking_pt: f32,
    /// Extra advance in points added after each space character (negative tightens).
    #[serde(default)]
    pub word_spacing_pt: f32,
    /// Preserve kerning/ligature shaping when measuring and painting text.
    #[serde(default = "default_true")]
    pub kerning_enabled: bool,
    /// Vertical baseline shift in points (positive raises the text).
    #[serde(default)]
    pub baseline_shift_pt: f32,
    /// Vertical gap added after this paragraph's last line when another paragraph follows in the
    /// same story (points, non-negative). Suppressed after the story's final paragraph.
    #[serde(default)]
    pub space_after_pt: f32,
    /// Vertical gap added before this paragraph's first line when a previous paragraph precedes it
    /// in the same story (points, non-negative). Suppressed before the story's first paragraph.
    #[serde(default)]
    pub space_before_pt: f32,
    pub color: [u8; 4],
    pub align: HorizontalAlign,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    #[serde(default)]
    pub strikethrough: bool,
    #[serde(default)]
    pub outline_width: f32,
    #[serde(default = "default_outline_color")]
    pub outline_color: [u8; 4],
    #[serde(default)]
    pub shadow: ShadowEffect,
    #[serde(default)]
    pub auto_shrink_to_fit: bool,
}

fn default_outline_color() -> [u8; 4] {
    [0, 0, 0, 255]
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: "Segoe UI".to_string(),
            font_size: 14.0_f32,
            line_height_factor: 1.25_f32,
            tracking_pt: 0.0_f32,
            word_spacing_pt: 0.0_f32,
            kerning_enabled: true,
            baseline_shift_pt: 0.0_f32,
            space_after_pt: 0.0_f32,
            space_before_pt: 0.0_f32,
            color: [30, 35, 45, 255],
            align: HorizontalAlign::Left,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            outline_width: 0.0_f32,
            outline_color: [0, 0, 0, 255],
            shadow: ShadowEffect {
                enabled: false,
                offset_x: 2.0_f32,
                offset_y: 2.0_f32,
                blur: 3.0_f32,
                color: [0, 0, 0, 100],
            },
            auto_shrink_to_fit: false,
        }
    }
}

/// Which [`TextStyle`] fields a paragraph style overrides relative to its `based_on` parent.
///
/// A `true` flag means "keep this style's own value"; a `false` flag means "inherit the parent's
/// effective value". The mask covers every `TextStyle` field, treating `shadow` as one unit. It is
/// meaningful only while [`DocumentTextStyle::based_on`] is `Some`; standalone styles clear it.
/// `serde(default)` keeps older files (which have no mask) loading with "inherit everything" bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyleOverrides {
    pub font_family: bool,
    pub font_size: bool,
    pub line_height_factor: bool,
    pub tracking_pt: bool,
    pub word_spacing_pt: bool,
    pub kerning_enabled: bool,
    pub baseline_shift_pt: bool,
    pub space_after_pt: bool,
    pub space_before_pt: bool,
    pub color: bool,
    pub align: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub outline_width: bool,
    pub outline_color: bool,
    pub shadow: bool,
    pub auto_shrink_to_fit: bool,
}

impl TextStyleOverrides {
    /// Mask of fields where `child` differs from `parent`.
    ///
    /// This is the single definition of "override" used by the Style Manager: a field that equals
    /// the parent's effective value is inherited, and any differing field is an override. Setting a
    /// child field back to the parent value therefore clears its override bit on the next apply.
    pub fn overrides_from(parent: &TextStyle, child: &TextStyle) -> Self {
        Self {
            font_family: parent.font_family != child.font_family,
            font_size: parent.font_size != child.font_size,
            line_height_factor: parent.line_height_factor != child.line_height_factor,
            tracking_pt: parent.tracking_pt != child.tracking_pt,
            word_spacing_pt: parent.word_spacing_pt != child.word_spacing_pt,
            kerning_enabled: parent.kerning_enabled != child.kerning_enabled,
            baseline_shift_pt: parent.baseline_shift_pt != child.baseline_shift_pt,
            space_after_pt: parent.space_after_pt != child.space_after_pt,
            space_before_pt: parent.space_before_pt != child.space_before_pt,
            color: parent.color != child.color,
            align: parent.align != child.align,
            bold: parent.bold != child.bold,
            italic: parent.italic != child.italic,
            underline: parent.underline != child.underline,
            strikethrough: parent.strikethrough != child.strikethrough,
            outline_width: parent.outline_width != child.outline_width,
            outline_color: parent.outline_color != child.outline_color,
            shadow: parent.shadow != child.shadow,
            auto_shrink_to_fit: parent.auto_shrink_to_fit != child.auto_shrink_to_fit,
        }
    }

    /// Number of fields this style overrides (0 means every field is inherited).
    pub fn count(&self) -> usize {
        [
            self.font_family,
            self.font_size,
            self.line_height_factor,
            self.tracking_pt,
            self.word_spacing_pt,
            self.kerning_enabled,
            self.baseline_shift_pt,
            self.space_after_pt,
            self.space_before_pt,
            self.color,
            self.align,
            self.bold,
            self.italic,
            self.underline,
            self.strikethrough,
            self.outline_width,
            self.outline_color,
            self.shadow,
            self.auto_shrink_to_fit,
        ]
        .into_iter()
        .filter(|flag| *flag)
        .count()
    }

    /// True when at least one field is overridden.
    pub fn any(&self) -> bool {
        self.count() > 0
    }
}

/// Blend a parent's effective style with a child's override mask/effective snapshot.
///
/// Inherited fields (`override == false`) copy the parent's effective value; overridden fields
/// (`override == true`) keep the child's stored effective value.
fn overlay_text_style(
    parent: &TextStyle,
    overrides: &TextStyleOverrides,
    child: &TextStyle,
) -> TextStyle {
    TextStyle {
        font_family: if overrides.font_family {
            child.font_family.clone()
        } else {
            parent.font_family.clone()
        },
        font_size: if overrides.font_size {
            child.font_size
        } else {
            parent.font_size
        },
        line_height_factor: if overrides.line_height_factor {
            child.line_height_factor
        } else {
            parent.line_height_factor
        },
        tracking_pt: if overrides.tracking_pt {
            child.tracking_pt
        } else {
            parent.tracking_pt
        },
        word_spacing_pt: if overrides.word_spacing_pt {
            child.word_spacing_pt
        } else {
            parent.word_spacing_pt
        },
        kerning_enabled: if overrides.kerning_enabled {
            child.kerning_enabled
        } else {
            parent.kerning_enabled
        },
        baseline_shift_pt: if overrides.baseline_shift_pt {
            child.baseline_shift_pt
        } else {
            parent.baseline_shift_pt
        },
        space_after_pt: if overrides.space_after_pt {
            child.space_after_pt
        } else {
            parent.space_after_pt
        },
        space_before_pt: if overrides.space_before_pt {
            child.space_before_pt
        } else {
            parent.space_before_pt
        },
        color: if overrides.color {
            child.color
        } else {
            parent.color
        },
        align: if overrides.align {
            child.align
        } else {
            parent.align
        },
        bold: if overrides.bold {
            child.bold
        } else {
            parent.bold
        },
        italic: if overrides.italic {
            child.italic
        } else {
            parent.italic
        },
        underline: if overrides.underline {
            child.underline
        } else {
            parent.underline
        },
        strikethrough: if overrides.strikethrough {
            child.strikethrough
        } else {
            parent.strikethrough
        },
        outline_width: if overrides.outline_width {
            child.outline_width
        } else {
            parent.outline_width
        },
        outline_color: if overrides.outline_color {
            child.outline_color
        } else {
            parent.outline_color
        },
        shadow: if overrides.shadow {
            child.shadow
        } else {
            parent.shadow
        },
        auto_shrink_to_fit: if overrides.auto_shrink_to_fit {
            child.auto_shrink_to_fit
        } else {
            parent.auto_shrink_to_fit
        },
    }
}

/// A named, reusable text style stored in a document (`PublisherDocument::text_styles`).
///
/// `style` holds the same [`TextStyle`] used by `ElementPayload::TextFrame` (font family/size,
/// colour, alignment, bold/italic/underline/strikethrough, outline, shadow, auto-shrink). Styles
/// are document content (included in `content_json` and saved with the project), not app settings.
///
/// Paragraph styles can be based on another style (`based_on`). In that case `style` is the
/// **effective resolved snapshot** (kept up to date by the model, so every layout/rendering
/// consumer can keep reading it unchanged) and `overrides` records which fields come from this
/// style rather than the parent. Standalone styles have `based_on == None` and clear `overrides`.
///
/// `next_style_id` is the optional **Next style** definition used by the
/// `Insert Next-Style Paragraph` command: after a frame linked to this style, the command creates a
/// new independent text frame (not an in-frame paragraph) with the next style. It is a
/// style-definition property and is deliberately not part of [`TextStyle`] or inherited through
/// `based_on`; `None` (and a dangling reference repaired to `None`) means "use the same style".
/// This app has no per-paragraph style model, so Enter/next-paragraph application inside a single
/// frame is not supported.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentTextStyle {
    /// Positive, unique identifier within the document (`0` is only used by `Default`/legacy data
    /// and is reassigned by `repair_loaded_document`).
    pub id: u64,
    pub name: String,
    pub style: TextStyle,
    /// Optional parent paragraph style. Missing/self/cyclic references are repaired to `None`.
    #[serde(default)]
    pub based_on: Option<u64>,
    /// Fields inherited from `based_on`'s effective style vs overridden by this style.
    #[serde(default)]
    pub overrides: TextStyleOverrides,
    /// Optional next paragraph style used by the Insert Next-Style Paragraph command. Must name an
    /// existing paragraph style (self is allowed, e.g. Body → Body); missing references are
    /// cleared by repair. It is not inherited through `based_on` and is not a `TextStyle` field.
    #[serde(default)]
    pub next_style_id: Option<u64>,
}

impl Default for DocumentTextStyle {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Text Style".to_string(),
            style: TextStyle::default(),
            based_on: None,
            overrides: TextStyleOverrides::default(),
            next_style_id: None,
        }
    }
}

/// Why a paragraph-style manager operation was refused.
///
/// The Style Manager reports these messages verbatim in its status line; the document is left
/// unchanged (and no undo snapshot is needed) whenever one of them is returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStyleManagerError {
    /// The style ID does not name a stored paragraph style.
    NotFound,
    /// A rename candidate was blank after trimming.
    EmptyName,
    /// Another paragraph style already uses the normalized name.
    NameTaken,
    /// The document already holds [`MAX_TEXT_STYLES`] paragraph styles.
    StyleLimitReached,
    /// No positive style ID below `u64::MAX` is available.
    IdSpaceExhausted,
    /// No primary text frame is selected (Style Manager "Update from Selection").
    NoSelection,
    /// The requested based-on parent paragraph style does not exist.
    BaseNotFound,
    /// The requested based-on parent would create a cycle (itself or a descendant).
    BaseCycle,
    /// The requested next paragraph style does not exist.
    NextStyleNotFound,
}

impl TextStyleManagerError {
    /// Short user-facing explanation (shown by the Style Manager status line).
    pub fn message(self) -> String {
        match self {
            Self::NotFound => "Paragraph style not found.".to_string(),
            Self::EmptyName => "Enter a paragraph style name.".to_string(),
            Self::NameTaken => "A paragraph style with that name already exists.".to_string(),
            Self::StyleLimitReached => {
                format!(
                    "Paragraph style limit reached ({} styles).",
                    MAX_TEXT_STYLES
                )
            }
            Self::IdSpaceExhausted => "No free paragraph style ID is available.".to_string(),
            Self::NoSelection => {
                "Select a text frame before updating a paragraph style from the selection."
                    .to_string()
            }
            Self::BaseNotFound => "Based-on paragraph style not found.".to_string(),
            Self::BaseCycle => {
                "A paragraph style cannot be based on itself or one of its descendants.".to_string()
            }
            Self::NextStyleNotFound => "Next paragraph style not found.".to_string(),
        }
    }
}

impl std::fmt::Display for TextStyleManagerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// Where a named paragraph style is currently linked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStyleUsage {
    /// Linked text frames on normal pages.
    pub page_frames: usize,
    /// Linked text frames on the master page.
    pub master_frames: usize,
    /// Number of distinct normal pages with at least one linked frame.
    pub pages: usize,
}

impl TextStyleUsage {
    /// Total linked text frames (normal pages + master page).
    pub fn frames(&self) -> usize {
        self.page_frames + self.master_frames
    }
}

/// Outcome of pushing a paragraph style definition to its linked frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStyleDefinitionUpdate {
    /// Linked frames refreshed with the new base `TextStyle`.
    pub linked_frames: usize,
    /// Linked frames whose stored base `TextStyle` actually changed.
    pub frames_changed: usize,
    /// True when the stored style definition itself changed.
    pub definition_changed: bool,
}

impl TextStyleDefinitionUpdate {
    /// True when neither the style definition nor any linked frame changed.
    pub fn is_noop(&self) -> bool {
        !self.definition_changed && self.frames_changed == 0
    }
}

/// Result of [`PublisherDocument::insert_next_style_paragraph_after_frame`].
///
/// The command appends an **independent** text frame (no flow links) after the selected frame's
/// story, using the story head's paragraph style's Next style (or the same style when Next style
/// is unset/unresolvable). The frame is not a paragraph inside the story.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextStyleParagraphInsertion {
    /// ID of the newly created independent text frame.
    pub new_frame_id: ElementId,
    /// ID of the story's last frame before the insertion (the geometry/placement anchor).
    pub previous_last_frame_id: ElementId,
    /// ID of the story head whose paragraph style selected the next style.
    pub head_frame_id: ElementId,
    /// Page index (after any new page insertion) where the new frame was placed.
    pub page_index: usize,
    /// True when the placement required inserting a new page after the story's page.
    pub created_page: bool,
    /// Paragraph style linked on the story head.
    pub selected_style_id: u64,
    /// Paragraph style linked on the new frame (the Next style, or the selected style fallback).
    pub paragraph_style_id: u64,
    /// Name of the paragraph style linked on the new frame.
    pub style_name: String,
    /// True when a valid `next_style_id` was used; false when the same style was reused.
    pub used_next_style: bool,
}

/// Partial character formatting overrides applied on top of a text frame's base [`TextStyle`].
///
/// Every field is optional: `None` inherits the base value, `Some` overrides it (see
/// [`resolve_character_style`]). Overrides deliberately cover only character-level attributes
/// (font family/size/colour, bold/italic/underline/strikethrough); paragraph-level attributes
/// (alignment, line height, paragraph space before/after, outline, shadow, auto-shrink, columns)
/// always come from the base style.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CharacterStyleOverrides {
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub font_scale: Option<f32>,
    pub tracking_pt: Option<f32>,
    pub word_spacing_pt: Option<f32>,
    pub baseline_shift_pt: Option<f32>,
    pub color: Option<[u8; 4]>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
}

/// A named character style stored in a document (`PublisherDocument::character_styles`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentCharacterStyle {
    /// Positive, unique identifier within the document (`0` is only used by `Default`/legacy data
    /// and is reassigned by `repair_loaded_document`).
    pub id: u64,
    pub name: String,
    pub overrides: CharacterStyleOverrides,
}

impl Default for DocumentCharacterStyle {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Character Style".to_string(),
            overrides: CharacterStyleOverrides::default(),
        }
    }
}

/// Why a character-style manager operation was refused.
///
/// The Character Style Manager reports these messages verbatim in its status line; the document
/// is left unchanged (and no undo snapshot is needed) whenever one of them is returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharacterStyleManagerError {
    /// The style ID does not name a stored character style.
    NotFound,
    /// A rename candidate was blank after trimming.
    EmptyName,
    /// Another character style already uses the normalized name.
    NameTaken,
    /// The document already holds [`MAX_CHARACTER_STYLES`] character styles.
    StyleLimitReached,
    /// No positive style ID below `u64::MAX` is available.
    IdSpaceExhausted,
}

impl CharacterStyleManagerError {
    /// Short user-facing explanation (shown by the Character Style Manager status line).
    pub fn message(self) -> String {
        match self {
            Self::NotFound => "Character style not found.".to_string(),
            Self::EmptyName => "Enter a character style name.".to_string(),
            Self::NameTaken => "A character style with that name already exists.".to_string(),
            Self::StyleLimitReached => {
                format!(
                    "Character style limit reached ({} styles).",
                    MAX_CHARACTER_STYLES
                )
            }
            Self::IdSpaceExhausted => "No free character style ID is available.".to_string(),
        }
    }
}

impl std::fmt::Display for CharacterStyleManagerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// Where a named character style is currently used by inline text runs.
///
/// Only valid current runs count: runs are normalized against their frame's current text (clipped
/// to its length, character-boundary snapped, sorted/non-overlapping, empty/id-0/unknown-style runs
/// dropped) before they are counted, so stale or malformed in-memory runs never inflate usage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CharacterStyleUsage {
    /// Valid inline runs carrying this style across all text frames.
    pub runs: usize,
    /// Text frames on normal pages with at least one valid run of this style.
    pub page_frames: usize,
    /// Text frames on the master page with at least one valid run of this style.
    pub master_frames: usize,
    /// Number of distinct normal pages with at least one frame using this style.
    pub pages: usize,
}

impl CharacterStyleUsage {
    /// Total text frames using this style (normal pages + master page).
    pub fn frames(&self) -> usize {
        self.page_frames + self.master_frames
    }

    /// True when at least one valid inline run uses this style.
    pub fn is_used(&self) -> bool {
        self.runs > 0
    }
}

/// A styled range of text inside an `ElementPayload::TextFrame`.
///
/// `start..end` are UTF-8 **byte offsets** into the frame's `text` (half-open, start < end) and
/// must fall on character boundaries. `style_id` references a positive
/// [`DocumentCharacterStyle::id`]; `0` means "no override / base style" and is never stored in a
/// frame's `runs` (use `apply_character_style_to_range(..., 0)` to clear a range).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct TextStyleRun {
    pub start: usize,
    pub end: usize,
    pub style_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
pub enum FillStyle {
    #[default]
    None,
    Solid([u8; 4]),
    LinearGradient {
        start_color: [u8; 4],
        end_color: [u8; 4],
        angle_deg: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShadowEffect {
    pub enabled: bool,
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub color: [u8; 4],
}

impl Default for ShadowEffect {
    fn default() -> Self {
        Self {
            enabled: false,
            offset_x: 3.0_f32,
            offset_y: 4.0_f32,
            blur: 4.0_f32,
            color: [0, 0, 0, 80],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DashPattern {
    #[default]
    Solid,
    RoundDot,
    SquareDot,
    Dash,
    DashDot,
    LongDash,
    LongDashDot,
    LongDashDotDot,
}

impl DashPattern {
    pub const ALL: [DashPattern; 8] = [
        DashPattern::Solid,
        DashPattern::RoundDot,
        DashPattern::SquareDot,
        DashPattern::Dash,
        DashPattern::DashDot,
        DashPattern::LongDash,
        DashPattern::LongDashDot,
        DashPattern::LongDashDotDot,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::RoundDot => "Round Dot",
            Self::SquareDot => "Square Dot",
            Self::Dash => "Dash",
            Self::DashDot => "Dash Dot",
            Self::LongDash => "Long Dash",
            Self::LongDashDot => "Long Dash Dot",
            Self::LongDashDotDot => "Long Dash Dot Dot",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::RoundDot => "Round Dot",
            Self::SquareDot => "Square Dot",
            Self::Dash => "Dash",
            Self::DashDot => "Dash Dot",
            Self::LongDash => "Long Dash",
            Self::LongDashDot => "Long Dash·Dot",
            Self::LongDashDotDot => "Long Dash··",
        }
    }

    /// Alternating [dash, gap, ...] lengths in multiples of stroke width.
    pub fn intervals(self) -> &'static [f32] {
        match self {
            Self::Solid => &[],
            Self::RoundDot => &[1.0, 2.0],
            Self::SquareDot => &[1.5, 1.5],
            Self::Dash => &[4.0, 3.0],
            Self::DashDot => &[4.0, 2.5, 1.2, 2.5],
            Self::LongDash => &[8.0, 3.0],
            Self::LongDashDot => &[8.0, 2.5, 1.2, 2.5],
            Self::LongDashDotDot => &[8.0, 2.0, 1.2, 2.0, 1.2, 2.0],
        }
    }

    pub fn pdf_dash_op(self, stroke_width_pt: f32) -> String {
        let pat = self.intervals();
        if pat.is_empty() {
            return String::new();
        }
        let unit = stroke_width_pt.max(0.75_f32);
        let nums: Vec<String> = pat.iter().map(|&m| format!("{:.2}", m * unit)).collect();
        format!("[{}] 0 d\n", nums.join(" "))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StrokeStyle {
    pub color: [u8; 4],
    pub width: f32,
    pub dashed: bool,
    pub dotted: bool,
    #[serde(default)]
    pub dash_pattern: DashPattern,
}

impl StrokeStyle {
    pub fn effective_dash_pattern(&self) -> DashPattern {
        if self.dash_pattern != DashPattern::Solid {
            self.dash_pattern
        } else if self.dashed {
            DashPattern::Dash
        } else if self.dotted {
            DashPattern::SquareDot
        } else {
            DashPattern::Solid
        }
    }

    pub fn set_dash_pattern(&mut self, pat: DashPattern) {
        self.dash_pattern = pat;
        self.dashed = matches!(
            pat,
            DashPattern::Dash
                | DashPattern::DashDot
                | DashPattern::LongDash
                | DashPattern::LongDashDot
                | DashPattern::LongDashDotDot
        );
        self.dotted = matches!(pat, DashPattern::RoundDot | DashPattern::SquareDot);
    }
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            color: [0, 102, 204, 255],
            width: 1.5_f32,
            dashed: false,
            dotted: false,
            dash_pattern: DashPattern::Solid,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorOverlay {
    pub color: [u8; 4],
    pub opacity: f32,
    pub blend: OverlayBlendMode,
}

impl Default for ColorOverlay {
    fn default() -> Self {
        Self {
            color: [0, 0, 0, 255],
            opacity: 0.0_f32,
            blend: OverlayBlendMode::Normal,
        }
    }
}

impl ColorOverlay {
    pub fn sanitized(&self) -> Self {
        Self {
            color: self.color,
            opacity: if self.opacity.is_finite() {
                self.opacity.clamp(0.0, 1.0)
            } else {
                0.0
            },
            blend: self.blend,
        }
    }

    fn blend_color(&self, base: [u8; 4]) -> [u8; 4] {
        let overlay = self.sanitized();
        let amount = overlay.opacity;
        if amount <= 0.0_f32 {
            return base;
        }
        let mut out = base;
        for channel in 0..3 {
            let base_norm = base[channel] as f32 / 255.0_f32;
            let top_norm = overlay.color[channel] as f32 / 255.0_f32;
            let blended = match overlay.blend {
                OverlayBlendMode::Normal => top_norm,
                OverlayBlendMode::Multiply => base_norm * top_norm,
                OverlayBlendMode::Screen => 1.0_f32 - (1.0_f32 - base_norm) * (1.0_f32 - top_norm),
                OverlayBlendMode::Overlay => {
                    if base_norm <= 0.5_f32 {
                        2.0_f32 * base_norm * top_norm
                    } else {
                        1.0_f32 - 2.0_f32 * (1.0_f32 - base_norm) * (1.0_f32 - top_norm)
                    }
                }
            };
            let value = base_norm * (1.0_f32 - amount) + blended * amount;
            out[channel] = (value.clamp(0.0_f32, 1.0_f32) * 255.0_f32).round() as u8;
        }
        out
    }

    pub fn apply_fill(&self, fill: FillStyle) -> FillStyle {
        match fill {
            FillStyle::None => FillStyle::None,
            FillStyle::Solid(color) => FillStyle::Solid(self.blend_color(color)),
            FillStyle::LinearGradient {
                start_color,
                end_color,
                angle_deg,
            } => FillStyle::LinearGradient {
                start_color: self.blend_color(start_color),
                end_color: self.blend_color(end_color),
                angle_deg,
            },
        }
    }

    pub fn apply_stroke(&self, stroke: StrokeStyle) -> StrokeStyle {
        StrokeStyle {
            color: self.blend_color(stroke.color),
            ..stroke
        }
    }
}

pub fn rounded_rect_points(
    r: egui::Rect,
    radius: f32,
    rot_pt: &impl Fn(egui::Pos2) -> egui::Pos2,
) -> Vec<egui::Pos2> {
    let mut pts = Vec::with_capacity(36);
    let corners = [
        (
            r.right() - radius,
            r.top() + radius,
            -std::f32::consts::FRAC_PI_2,
            0.0_f32,
        ),
        (
            r.right() - radius,
            r.bottom() - radius,
            0.0_f32,
            std::f32::consts::FRAC_PI_2,
        ),
        (
            r.left() + radius,
            r.bottom() - radius,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            r.left() + radius,
            r.top() + radius,
            std::f32::consts::PI,
            3.0_f32 * std::f32::consts::FRAC_PI_2,
        ),
    ];
    for (cx, cy, a_start, a_end) in corners {
        for s in 0..=8 {
            let t = s as f32 / 8.0_f32;
            let ang = a_start + (a_end - a_start) * t;
            let px = cx + ang.cos() * radius;
            let py = cy + ang.sin() * radius;
            pts.push(rot_pt(egui::pos2(px, py)));
        }
    }
    pts.dedup_by(|a, b| (a.x - b.x).abs() < 0.1 && (a.y - b.y).abs() < 0.1);
    pts
}

pub fn paint_styled_polyline(
    painter: &egui::Painter,
    pts: &[egui::Pos2],
    closed: bool,
    stroke: egui::Stroke,
    pattern: DashPattern,
) {
    if stroke.width <= 0.0_f32 || stroke.color == egui::Color32::TRANSPARENT || pts.len() < 2 {
        return;
    }
    let intervals = pattern.intervals();
    if intervals.is_empty() {
        if closed {
            painter.add(egui::Shape::closed_line(pts.to_vec(), stroke));
        } else {
            painter.add(egui::Shape::line(pts.to_vec(), stroke));
        }
        return;
    }

    let unit = stroke.width.max(1.25_f32);
    let seg_count = if closed { pts.len() } else { pts.len() - 1 };
    let mut pat_idx = 0usize;
    let mut rem_in_phase = intervals[0] * unit;
    let is_round_dot = pattern == DashPattern::RoundDot;

    for i in 0..seg_count {
        let p0 = pts[i];
        let p1 = pts[(i + 1) % pts.len()];
        let delta = p1 - p0;
        let seg_len = delta.length();
        if seg_len < 0.01_f32 {
            continue;
        }
        let dir = delta / seg_len;
        let mut dist = 0.0_f32;

        while dist < seg_len {
            let step = rem_in_phase.min(seg_len - dist);
            let is_draw = pat_idx.is_multiple_of(2);
            if is_draw && step > 0.01_f32 {
                let a = p0 + dir * dist;
                let b = p0 + dir * (dist + step);
                if is_round_dot {
                    painter.circle_filled(
                        (a.to_vec2() + b.to_vec2()).to_pos2() * 0.5_f32,
                        stroke.width * 0.55_f32,
                        stroke.color,
                    );
                } else {
                    painter.line_segment([a, b], stroke);
                }
            }
            dist += step;
            rem_in_phase -= step;
            if rem_in_phase <= 0.01_f32 {
                pat_idx = (pat_idx + 1) % intervals.len();
                rem_in_phase = intervals[pat_idx] * unit;
            }
        }
    }
}

pub fn paint_styled_polygon(
    painter: &egui::Painter,
    pts: Vec<egui::Pos2>,
    fill: egui::Color32,
    stroke: egui::Stroke,
    pattern: DashPattern,
) {
    if pattern == DashPattern::Solid {
        painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
    } else {
        if fill != egui::Color32::TRANSPARENT {
            painter.add(egui::Shape::convex_polygon(
                pts.clone(),
                fill,
                egui::Stroke::NONE,
            ));
        }
        paint_styled_polyline(painter, &pts, true, stroke, pattern);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint_gradient_polygon(
    painter: &egui::Painter,
    pts: &[egui::Pos2],
    center: egui::Pos2,
    r_screen: egui::Rect,
    start_color: [u8; 4],
    end_color: [u8; 4],
    angle_deg: f32,
    elem_rot_rad: f32,
    opacity: f32,
) {
    if pts.len() < 3 {
        return;
    }
    let ang = angle_deg.to_radians();
    let (dx, dy) = (ang.cos(), ang.sin());
    let (rc, rs) = ((-elem_rot_rad).cos(), (-elem_rot_rad).sin());
    let inv_w = 1.0_f32 / r_screen.width().max(1.0_f32);
    let inv_h = 1.0_f32 / r_screen.height().max(1.0_f32);
    let color_at = |p: egui::Pos2| -> egui::Color32 {
        let vx = p.x - center.x;
        let vy = p.y - center.y;
        let lx = vx * rc - vy * rs;
        let ly = vx * rs + vy * rc;
        let nx = lx * inv_w;
        let ny = ly * inv_h;
        let u = ((nx * dx + ny * dy) + 0.5_f32).clamp(0.0_f32, 1.0_f32);
        let r = (start_color[0] as f32 + (end_color[0] as f32 - start_color[0] as f32) * u).round()
            as u8;
        let g = (start_color[1] as f32 + (end_color[1] as f32 - start_color[1] as f32) * u).round()
            as u8;
        let b = (start_color[2] as f32 + (end_color[2] as f32 - start_color[2] as f32) * u).round()
            as u8;
        let a = ((start_color[3] as f32 + (end_color[3] as f32 - start_color[3] as f32) * u)
            * opacity)
            .round() as u8;
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    let mut mesh = egui::Mesh::default();
    mesh.vertices.push(egui::epaint::Vertex {
        pos: center,
        uv: egui::epaint::WHITE_UV,
        color: color_at(center),
    });
    for &p in pts {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: p,
            uv: egui::epaint::WHITE_UV,
            color: color_at(p),
        });
    }
    let n = pts.len() as u32;
    for i in 0..n {
        let next = (i + 1) % n;
        mesh.indices.extend_from_slice(&[0, 1 + i, 1 + next]);
    }
    painter.add(egui::Shape::mesh(mesh));
}

pub fn draw_dash_pattern_picker(ui: &mut egui::Ui, _id_salt: &str, stroke: &mut StrokeStyle) {
    let cur = stroke.effective_dash_pattern();
    ui.menu_button(
        crate::ui_kit::dropdown_label(&format!("┄ {}", cur.short_label())),
        |ui| {
            ui.set_min_width(215.0_f32);
            ui.label(egui::RichText::new("Border Dash Style").font(semibold_font(11.0_f32)));
            ui.separator();
            for pat in DashPattern::ALL {
                let is_sel = cur == pat;
                let (row_rect, resp) =
                    ui.allocate_exact_size(egui::vec2(205.0_f32, 22.0_f32), egui::Sense::click());
                if is_sel {
                    ui.painter()
                        .rect_filled(row_rect, 3.0_f32, ui.visuals().selection.bg_fill);
                    ui.painter()
                        .rect_stroke(row_rect, 3.0_f32, ui.visuals().selection.stroke);
                } else if resp.hovered() {
                    ui.painter().rect_filled(
                        row_rect,
                        3.0_f32,
                        ui.visuals().widgets.hovered.bg_fill,
                    );
                }
                let y_mid = row_rect.center().y;
                let line_col = ui.visuals().text_color();
                let preview_stroke = egui::Stroke::new(2.0_f32, line_col);
                paint_styled_polyline(
                    ui.painter(),
                    &[
                        egui::pos2(row_rect.left() + 8.0_f32, y_mid),
                        egui::pos2(row_rect.left() + 100.0_f32, y_mid),
                    ],
                    false,
                    preview_stroke,
                    pat,
                );
                ui.painter().text(
                    egui::pos2(row_rect.left() + 108.0_f32, y_mid),
                    egui::Align2::LEFT_CENTER,
                    pat.label(),
                    egui::FontId::proportional(11.0_f32),
                    line_col,
                );
                if resp.clicked() {
                    stroke.set_dash_pattern(pat);
                    if stroke.width <= 0.0_f32 && pat != DashPattern::Solid {
                        stroke.width = 1.5_f32;
                    }
                    ui.close_menu();
                }
            }
        },
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorSchemeKind {
    Office,
    Civic,
    Apex,
    Flow,
    Foundry,
    Trek,
    Verve,
    Aqua,
}

impl ColorSchemeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Office => "Office (Classic Blue & Gold)",
            Self::Civic => "Civic (Forest Green & Rust)",
            Self::Apex => "Apex (Crimson & Charcoal)",
            Self::Flow => "Flow (Teal & Amber)",
            Self::Foundry => "Foundry (Bronze & Steel)",
            Self::Trek => "Trek (Ruby & Forest)",
            Self::Verve => "Verve (Plum & Coral)",
            Self::Aqua => "Aqua (Cyan & Deep Marine)",
        }
    }

    pub fn colors(self) -> [[u8; 4]; 5] {
        match self {
            // [Primary / Headline, Secondary Accent, Card Fill / Tint, Highlight Accent, Dark Neutral]
            Self::Office => [
                [0, 102, 204, 255],   // Strong Blue
                [230, 160, 20, 255],  // Amber Gold
                [240, 245, 255, 255], // Soft Blue Tint
                [220, 40, 40, 255],   // Crimson Burst
                [35, 45, 60, 255],    // Midnight
            ],
            Self::Civic => [
                [24, 110, 60, 255],   // Deep Emerald
                [180, 80, 20, 255],   // Terracotta
                [242, 248, 244, 255], // Sage Tint
                [210, 60, 30, 255],   // Rust Burst
                [30, 45, 35, 255],    // Dark Forest
            ],
            Self::Apex => [
                [165, 30, 45, 255],   // Crimson
                [90, 105, 120, 255],  // Slate Grey
                [252, 244, 245, 255], // Blush Tint
                [235, 120, 20, 255],  // Tangerine Burst
                [35, 30, 35, 255],    // Charcoal
            ],
            Self::Flow => [
                [10, 135, 140, 255],  // Deep Teal
                [225, 140, 30, 255],  // Marigold
                [240, 250, 252, 255], // Aqua Tint
                [220, 50, 80, 255],   // Coral Burst
                [25, 40, 45, 255],    // Deep Petrol
            ],
            Self::Foundry => [
                [120, 75, 40, 255],   // Bronze
                [70, 85, 100, 255],   // Steel Blue
                [250, 246, 242, 255], // Warm Linen Tint
                [190, 50, 25, 255],   // Brick Burst
                [45, 40, 35, 255],    // Dark Espresso
            ],
            Self::Trek => [
                [180, 40, 60, 255],   // Ruby
                [45, 115, 65, 255],   // Olive Green
                [252, 246, 248, 255], // Rose Tint
                [240, 160, 20, 255],  // Sunburst
                [35, 35, 40, 255],    // Obsidian
            ],
            Self::Verve => [
                [120, 40, 130, 255],  // Royal Plum
                [230, 80, 100, 255],  // Coral Rose
                [248, 244, 252, 255], // Lilac Tint
                [240, 180, 20, 255],  // Gold Burst
                [40, 25, 45, 255],    // Deep Violet
            ],
            Self::Aqua => [
                [0, 140, 180, 255],   // Vivid Cyan
                [0, 85, 140, 255],    // Deep Marine
                [240, 248, 252, 255], // Ice Tint
                [245, 90, 35, 255],   // Vermillion Burst
                [20, 35, 50, 255],    // Navy Night
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShapeKind {
    // Basic Shapes
    Rectangle { corner_radius: f32 },
    RoundedRect { corner_radius: f32 },
    Ellipse,
    Circle,
    Triangle,
    RightTriangle,
    Diamond,
    Star5,
    Cross,
    Cylinder,
    Hexagon,
    // Rich Vector Shapes
    Star4,
    Star6,
    Octagon,
    Callout,
    Heart,
    Cloud,
    RibbonBanner,
    Parallelogram,
    Trapezoid,
    // Lines & Connectors
    Line,
    Arrow,
    ArrowLeft,
    DoubleArrow,
    DimensionLine,
    OrthogonalConnector,
}

impl Default for ShapeKind {
    fn default() -> Self {
        Self::Rectangle { corner_radius: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ImageColorMode {
    #[default]
    Original,
    Grayscale,
    BlackAndWhite,
    WashoutWatermark,
}

impl ImageColorMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Grayscale => "Grayscale",
            Self::BlackAndWhite => "Black & White",
            Self::WashoutWatermark => "Washout (Watermark)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
pub enum OverlayBlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
}

impl OverlayBlendMode {
    pub const ALL: [Self; 4] = [Self::Normal, Self::Multiply, Self::Screen, Self::Overlay];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PictureMaskShape {
    #[default]
    None,
    Rectangle,
    Ellipse,
    RoundedRectangle,
    Triangle,
    Diamond,
    Star,
}

impl PictureMaskShape {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Rectangle,
        Self::Ellipse,
        Self::RoundedRectangle,
        Self::Triangle,
        Self::Diamond,
        Self::Star,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::RoundedRectangle => "Rounded Rectangle",
            Self::Triangle => "Triangle",
            Self::Diamond => "Diamond",
            Self::Star => "Star",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageAdjustments {
    /// -100..=100; 0 leaves brightness unchanged.
    pub brightness: f32,
    /// -100..=100; 0 leaves contrast unchanged.
    pub contrast: f32,
    /// 0..=200; 100 is neutral.
    pub saturation: f32,
    /// -100..=100 vibrance; positive boosts low-saturation pixels more than saturated ones.
    pub vibrance: f32,
    /// -180..=180 hue rotation in degrees.
    pub hue_shift: f32,
    /// -100..=100 HSL lightness shift.
    pub lightness: f32,
    /// Content-addressed 3D LUT profile ID; 0 means no LUT.
    pub lut_id: u64,
    /// 0..=100 LUT blend amount.
    pub lut_amount: f32,
    /// -3..=3 EV.
    pub exposure: f32,
    /// 0..=100 input black point, as a percentage.
    pub levels_black: f32,
    /// 0..=100 input white point, as a percentage.
    pub levels_white: f32,
    /// 0.1..=5.0 midtone gamma; values above 1 lighten midtones.
    pub gamma: f32,
    /// -100..=100; positive warms the image.
    pub temperature: f32,
    /// -100..=100; positive adds magenta/green shift.
    pub tint: f32,
    /// -100..=100; positive lifts highlights.
    pub highlights: f32,
    /// -100..=100; positive lifts shadows.
    pub shadows: f32,
    /// 0..=100 unsharp-mask amount.
    pub sharpen: f32,
    /// 0..=100 local-contrast (clarity) amount.
    pub clarity: f32,
    /// 0..=100 box-blur strength.
    pub blur: f32,
    /// 0..=100 directional emboss/bevel strength for pictures.
    pub bevel: f32,
    /// 0..=360 light direction for the picture bevel.
    pub bevel_angle_deg: f32,
    /// 0..=100 sampling width for the picture bevel.
    pub bevel_width: f32,
    /// -45..=45 straighten angle in degrees; positive rotates the picture clockwise.
    pub straighten_deg: f32,
    /// -100..=100 vertical keystone perspective; positive enlarges the bottom edge.
    pub perspective_v: f32,
    /// -100..=100 horizontal keystone perspective; positive enlarges the right edge.
    pub perspective_h: f32,
    /// 0..=100 deterministic film-grain strength.
    pub grain: f32,
    /// RGB color for the non-destructive color-overlay effect.
    pub overlay_color: [u8; 4],
    /// 0..=100 color-overlay opacity.
    pub overlay_opacity: f32,
    /// Blend mode used when applying the color overlay.
    pub overlay_blend: OverlayBlendMode,
    /// Gradient-map shadow color.
    pub duotone_shadow: [u8; 4],
    /// Gradient-map highlight color.
    pub duotone_highlight: [u8; 4],
    /// 0..=100 gradient-map blend strength.
    pub duotone_amount: f32,
    /// Shadow tint color for split toning.
    pub split_shadow: [u8; 4],
    /// Highlight tint color for split toning.
    pub split_highlight: [u8; 4],
    /// 0..=100 split-toning strength.
    pub split_amount: f32,
    /// Color-balance shadow tint.
    pub color_balance_shadow: [u8; 4],
    /// Color-balance midtone tint.
    pub color_balance_mid: [u8; 4],
    /// Color-balance highlight tint.
    pub color_balance_highlight: [u8; 4],
    /// 0..=100 color-balance strength.
    pub color_balance_amount: f32,
    /// 0 disables; 2..=32 quantizes each RGB channel to this many levels.
    pub posterize_levels: u32,
    /// 0 disables; 1..=100 luma threshold percentage for black/white output.
    pub threshold: f32,
    /// 0..=100 median-filter noise reduction strength.
    pub denoise: f32,
    /// 0..=100 highlight bloom/glow strength.
    pub glow: f32,
    /// 0..=100 vignette strength.
    pub vignette: f32,
    /// Five RGB tone-curve control values at x = 0, 0.25, 0.5, 0.75, 1.
    pub curve: [f32; 5],
    /// Five red-channel tone-curve control values.
    pub curve_red: [f32; 5],
    /// Five green-channel tone-curve control values.
    pub curve_green: [f32; 5],
    /// Five blue-channel tone-curve control values.
    pub curve_blue: [f32; 5],
    /// Picture-edge mask shape applied after color effects.
    pub mask_shape: PictureMaskShape,
    /// 0..=100 feather width for the picture mask.
    pub mask_feather: f32,
    /// Invert the picture mask coverage.
    pub mask_invert: bool,
}

impl Default for ImageAdjustments {
    fn default() -> Self {
        Self {
            brightness: 0.0_f32,
            contrast: 0.0_f32,
            saturation: 100.0_f32,
            vibrance: 0.0_f32,
            hue_shift: 0.0_f32,
            lightness: 0.0_f32,
            lut_id: 0,
            lut_amount: 100.0_f32,
            exposure: 0.0_f32,
            levels_black: 0.0_f32,
            levels_white: 100.0_f32,
            gamma: 1.0_f32,
            temperature: 0.0_f32,
            tint: 0.0_f32,
            highlights: 0.0_f32,
            shadows: 0.0_f32,
            sharpen: 0.0_f32,
            clarity: 0.0_f32,
            blur: 0.0_f32,
            bevel: 0.0_f32,
            bevel_angle_deg: 45.0_f32,
            bevel_width: 0.0_f32,
            straighten_deg: 0.0_f32,
            perspective_v: 0.0_f32,
            perspective_h: 0.0_f32,
            grain: 0.0_f32,
            overlay_color: [0, 0, 0, 255],
            overlay_opacity: 0.0_f32,
            overlay_blend: OverlayBlendMode::Normal,
            duotone_shadow: [0, 0, 0, 255],
            duotone_highlight: [255, 255, 255, 255],
            duotone_amount: 0.0_f32,
            split_shadow: [0, 0, 0, 255],
            split_highlight: [255, 255, 255, 255],
            split_amount: 0.0_f32,
            color_balance_shadow: [128, 128, 128, 255],
            color_balance_mid: [128, 128, 128, 255],
            color_balance_highlight: [128, 128, 128, 255],
            color_balance_amount: 0.0_f32,
            posterize_levels: 0,
            threshold: 0.0_f32,
            denoise: 0.0_f32,
            glow: 0.0_f32,
            vignette: 0.0_f32,
            curve: [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
            curve_red: [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
            curve_green: [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
            curve_blue: [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
            mask_shape: PictureMaskShape::None,
            mask_feather: 0.0_f32,
            mask_invert: false,
        }
    }
}

impl ImageAdjustments {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn is_finite(&self) -> bool {
        self.brightness.is_finite()
            && self.contrast.is_finite()
            && self.saturation.is_finite()
            && self.vibrance.is_finite()
            && self.hue_shift.is_finite()
            && self.lightness.is_finite()
            && self.lut_amount.is_finite()
            && self.exposure.is_finite()
            && self.levels_black.is_finite()
            && self.levels_white.is_finite()
            && self.gamma.is_finite()
            && self.temperature.is_finite()
            && self.tint.is_finite()
            && self.highlights.is_finite()
            && self.shadows.is_finite()
            && self.sharpen.is_finite()
            && self.clarity.is_finite()
            && self.blur.is_finite()
            && self.bevel.is_finite()
            && self.bevel_angle_deg.is_finite()
            && self.bevel_width.is_finite()
            && self.straighten_deg.is_finite()
            && self.perspective_v.is_finite()
            && self.perspective_h.is_finite()
            && self.grain.is_finite()
            && self.overlay_opacity.is_finite()
            && self.duotone_amount.is_finite()
            && self.split_amount.is_finite()
            && self.color_balance_amount.is_finite()
            && self.threshold.is_finite()
            && self.denoise.is_finite()
            && self.glow.is_finite()
            && self.vignette.is_finite()
            && self.curve.iter().all(|value| value.is_finite())
            && self.curve_red.iter().all(|value| value.is_finite())
            && self.curve_green.iter().all(|value| value.is_finite())
            && self.curve_blue.iter().all(|value| value.is_finite())
            && self.mask_feather.is_finite()
    }

    pub fn is_in_range(&self) -> bool {
        self.is_finite()
            && (-100.0..=100.0).contains(&self.brightness)
            && (-100.0..=100.0).contains(&self.contrast)
            && (0.0..=200.0).contains(&self.saturation)
            && (-100.0..=100.0).contains(&self.vibrance)
            && (-180.0..=180.0).contains(&self.hue_shift)
            && (-100.0..=100.0).contains(&self.lightness)
            && (0.0..=100.0).contains(&self.lut_amount)
            && (-3.0..=3.0).contains(&self.exposure)
            && (0.0..=100.0).contains(&self.levels_black)
            && (0.0..=100.0).contains(&self.levels_white)
            && self.levels_white >= self.levels_black
            && (0.1..=5.0).contains(&self.gamma)
            && (-100.0..=100.0).contains(&self.temperature)
            && (-100.0..=100.0).contains(&self.tint)
            && (-100.0..=100.0).contains(&self.highlights)
            && (-100.0..=100.0).contains(&self.shadows)
            && (0.0..=100.0).contains(&self.sharpen)
            && (0.0..=100.0).contains(&self.clarity)
            && (0.0..=100.0).contains(&self.blur)
            && (0.0..=100.0).contains(&self.bevel)
            && (0.0..=360.0).contains(&self.bevel_angle_deg)
            && (0.0..=100.0).contains(&self.bevel_width)
            && (-45.0..=45.0).contains(&self.straighten_deg)
            && (-100.0..=100.0).contains(&self.perspective_v)
            && (-100.0..=100.0).contains(&self.perspective_h)
            && (0.0..=100.0).contains(&self.grain)
            && (0.0..=100.0).contains(&self.overlay_opacity)
            && (0.0..=100.0).contains(&self.duotone_amount)
            && (0.0..=100.0).contains(&self.split_amount)
            && (0.0..=100.0).contains(&self.color_balance_amount)
            && self.posterize_levels <= 32
            && (0.0..=100.0).contains(&self.threshold)
            && (0.0..=100.0).contains(&self.denoise)
            && (0.0..=100.0).contains(&self.glow)
            && (0.0..=100.0).contains(&self.vignette)
            && self.curve.iter().all(|value| (0.0..=1.0).contains(value))
            && self
                .curve_red
                .iter()
                .all(|value| (0.0..=1.0).contains(value))
            && self
                .curve_green
                .iter()
                .all(|value| (0.0..=1.0).contains(value))
            && self
                .curve_blue
                .iter()
                .all(|value| (0.0..=1.0).contains(value))
            && (0.0..=100.0).contains(&self.mask_feather)
    }

    pub fn clamp(&mut self) {
        let clamp_or = |value: f32, min: f32, max: f32, neutral: f32| {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                neutral
            }
        };
        self.brightness = clamp_or(self.brightness, -100.0, 100.0, 0.0);
        self.contrast = clamp_or(self.contrast, -100.0, 100.0, 0.0);
        self.saturation = clamp_or(self.saturation, 0.0, 200.0, 100.0);
        self.vibrance = clamp_or(self.vibrance, -100.0, 100.0, 0.0);
        self.hue_shift = clamp_or(self.hue_shift, -180.0, 180.0, 0.0);
        self.lightness = clamp_or(self.lightness, -100.0, 100.0, 0.0);
        self.lut_amount = clamp_or(self.lut_amount, 0.0, 100.0, 100.0);
        self.exposure = clamp_or(self.exposure, -3.0, 3.0, 0.0);
        self.levels_black = clamp_or(self.levels_black, 0.0, 100.0, 0.0);
        self.levels_white = clamp_or(self.levels_white, 0.0, 100.0, 100.0);
        if self.levels_white < self.levels_black {
            self.levels_white = self.levels_black;
        }
        self.gamma = clamp_or(self.gamma, 0.1, 5.0, 1.0);
        self.temperature = clamp_or(self.temperature, -100.0, 100.0, 0.0);
        self.tint = clamp_or(self.tint, -100.0, 100.0, 0.0);
        self.highlights = clamp_or(self.highlights, -100.0, 100.0, 0.0);
        self.shadows = clamp_or(self.shadows, -100.0, 100.0, 0.0);
        self.sharpen = clamp_or(self.sharpen, 0.0, 100.0, 0.0);
        self.clarity = clamp_or(self.clarity, 0.0, 100.0, 0.0);
        self.blur = clamp_or(self.blur, 0.0, 100.0, 0.0);
        self.bevel = clamp_or(self.bevel, 0.0, 100.0, 0.0);
        self.bevel_angle_deg = clamp_or(self.bevel_angle_deg, 0.0, 360.0, 45.0);
        self.bevel_width = clamp_or(self.bevel_width, 0.0, 100.0, 0.0);
        self.straighten_deg = clamp_or(self.straighten_deg, -45.0, 45.0, 0.0);
        self.perspective_v = clamp_or(self.perspective_v, -100.0, 100.0, 0.0);
        self.perspective_h = clamp_or(self.perspective_h, -100.0, 100.0, 0.0);
        self.grain = clamp_or(self.grain, 0.0, 100.0, 0.0);
        self.overlay_opacity = clamp_or(self.overlay_opacity, 0.0, 100.0, 0.0);
        self.duotone_amount = clamp_or(self.duotone_amount, 0.0, 100.0, 0.0);
        self.split_amount = clamp_or(self.split_amount, 0.0, 100.0, 0.0);
        self.color_balance_amount = clamp_or(self.color_balance_amount, 0.0, 100.0, 0.0);
        self.posterize_levels = self.posterize_levels.min(32);
        self.threshold = clamp_or(self.threshold, 0.0, 100.0, 0.0);
        self.denoise = clamp_or(self.denoise, 0.0, 100.0, 0.0);
        self.glow = clamp_or(self.glow, 0.0, 100.0, 0.0);
        self.vignette = clamp_or(self.vignette, 0.0, 100.0, 0.0);
        for value in &mut self.curve {
            *value = clamp_or(*value, 0.0, 1.0, 0.5);
        }
        for curve in [
            &mut self.curve_red,
            &mut self.curve_green,
            &mut self.curve_blue,
        ] {
            for value in curve {
                *value = clamp_or(*value, 0.0, 1.0, 0.5);
            }
        }
        self.mask_feather = clamp_or(self.mask_feather, 0.0, 100.0, 0.0);
    }

    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.brightness.to_bits().hash(&mut hasher);
        self.contrast.to_bits().hash(&mut hasher);
        self.saturation.to_bits().hash(&mut hasher);
        self.vibrance.to_bits().hash(&mut hasher);
        self.hue_shift.to_bits().hash(&mut hasher);
        self.lightness.to_bits().hash(&mut hasher);
        self.lut_id.hash(&mut hasher);
        self.lut_amount.to_bits().hash(&mut hasher);
        self.exposure.to_bits().hash(&mut hasher);
        self.levels_black.to_bits().hash(&mut hasher);
        self.levels_white.to_bits().hash(&mut hasher);
        self.gamma.to_bits().hash(&mut hasher);
        self.temperature.to_bits().hash(&mut hasher);
        self.tint.to_bits().hash(&mut hasher);
        self.highlights.to_bits().hash(&mut hasher);
        self.shadows.to_bits().hash(&mut hasher);
        self.sharpen.to_bits().hash(&mut hasher);
        self.clarity.to_bits().hash(&mut hasher);
        self.blur.to_bits().hash(&mut hasher);
        self.bevel.to_bits().hash(&mut hasher);
        self.bevel_angle_deg.to_bits().hash(&mut hasher);
        self.bevel_width.to_bits().hash(&mut hasher);
        self.straighten_deg.to_bits().hash(&mut hasher);
        self.perspective_v.to_bits().hash(&mut hasher);
        self.perspective_h.to_bits().hash(&mut hasher);
        self.grain.to_bits().hash(&mut hasher);
        self.overlay_color.hash(&mut hasher);
        self.overlay_opacity.to_bits().hash(&mut hasher);
        self.overlay_blend.hash(&mut hasher);
        self.duotone_shadow.hash(&mut hasher);
        self.duotone_highlight.hash(&mut hasher);
        self.duotone_amount.to_bits().hash(&mut hasher);
        self.split_shadow.hash(&mut hasher);
        self.split_highlight.hash(&mut hasher);
        self.split_amount.to_bits().hash(&mut hasher);
        self.color_balance_shadow.hash(&mut hasher);
        self.color_balance_mid.hash(&mut hasher);
        self.color_balance_highlight.hash(&mut hasher);
        self.color_balance_amount.to_bits().hash(&mut hasher);
        self.posterize_levels.hash(&mut hasher);
        self.threshold.to_bits().hash(&mut hasher);
        self.denoise.to_bits().hash(&mut hasher);
        self.glow.to_bits().hash(&mut hasher);
        self.vignette.to_bits().hash(&mut hasher);
        for value in self.curve {
            value.to_bits().hash(&mut hasher);
        }
        for curve in [self.curve_red, self.curve_green, self.curve_blue] {
            for value in curve {
                value.to_bits().hash(&mut hasher);
            }
        }
        self.mask_shape.hash(&mut hasher);
        self.mask_feather.to_bits().hash(&mut hasher);
        self.mask_invert.hash(&mut hasher);
        hasher.finish()
    }
}

/// Cache identity for a processed picture: source path, color mode, and adjustment fingerprint.
pub type ImageCacheKey = (String, ImageColorMode, u64);

pub fn image_cache_key(
    path: &str,
    color_mode: ImageColorMode,
    adjustments: &ImageAdjustments,
) -> ImageCacheKey {
    (path.to_string(), color_mode, adjustments.fingerprint())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ChartKind {
    #[default]
    Bar,
    StackedBar,
    Line,
}

impl ChartKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bar => "Bar",
            Self::StackedBar => "Stacked Bar",
            Self::Line => "Line",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChartSeries {
    pub name: String,
    pub values: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChartSpec {
    pub kind: ChartKind,
    pub title: String,
    pub categories: Vec<String>,
    pub series: Vec<ChartSeries>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DocumentSymbol {
    pub id: u64,
    pub name: String,
    /// Relative template elements. Element IDs are zero; instances receive fresh IDs.
    pub elements: Vec<LayoutElement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathNode {
    /// Normalized 0..=1 coordinates inside the element's bounding box.
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct VectorPath {
    pub nodes: Vec<PathNode>,
    pub closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SmartConnectorPort {
    #[default]
    Auto,
    Top,
    Right,
    Bottom,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SmartConnectorEndpoint {
    #[serde(default)]
    pub element_id: ElementId,
    #[serde(default)]
    pub port: SmartConnectorPort,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SmartConnectorBinding {
    #[serde(default)]
    pub start: SmartConnectorEndpoint,
    #[serde(default)]
    pub end: SmartConnectorEndpoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageCrop {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Default for ImageCrop {
    fn default() -> Self {
        Self {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TextPathMode {
    #[default]
    Arc,
    Circle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TextPathAlign {
    Start,
    #[default]
    Center,
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextPathSettings {
    /// Arc or full-circle preset. The actual geometry is controlled by start_angle_deg,
    /// sweep_angle_deg, and the selected shape's frame.
    pub mode: TextPathMode,
    /// Angle in degrees where the path starts: 0 = right, 90 = bottom, -90 = top.
    pub start_angle_deg: f32,
    /// Signed angular span. Positive runs clockwise on screen; negative reverses the path.
    pub sweep_angle_deg: f32,
    /// Positive moves the baseline outward from the circular path.
    pub baseline_offset_pt: f32,
    /// Extra spacing between glyphs in points.
    pub tracking_pt: f32,
    pub align: TextPathAlign,
    /// Shrink the font to fit the text within the requested angular span.
    pub fit_to_path: bool,
}

impl Default for TextPathSettings {
    fn default() -> Self {
        Self {
            mode: TextPathMode::Arc,
            start_angle_deg: -180.0_f32,
            sweep_angle_deg: 180.0_f32,
            baseline_offset_pt: 0.0_f32,
            tracking_pt: 0.0_f32,
            align: TextPathAlign::Center,
            fit_to_path: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ElementPayload {
    TextFrame {
        #[serde(default)]
        text: String,
        #[serde(default)]
        style: TextStyle,
        #[serde(default = "default_text_columns")]
        columns: usize,
        #[serde(default)]
        column_gutter_pt: f32,
        #[serde(default = "default_padding_pt")]
        padding_pt: [f32; 4], // top, right, bottom, left
        #[serde(default)]
        vertical_align: VerticalAlign,
        #[serde(default)]
        is_overset: bool,
        /// Optional link to a paragraph style in `PublisherDocument::text_styles`. The app sets
        /// this together with `style`; repair clears it when the referenced style is missing.
        #[serde(default)]
        paragraph_style_id: Option<u64>,
        /// Inline character-style ranges (UTF-8 byte offsets into `text`); see [`TextStyleRun`].
        #[serde(default)]
        runs: Vec<TextStyleRun>,
        /// Enable automatic hyphenation for this frame when the rich layout engine wraps lines.
        #[serde(default)]
        hyphenate: bool,
        /// Previous frame in a threaded-text chain. Normal-page frames may link across pages;
        /// master-page frames may link only to other master-page frames. A frame with `flow_prev`
        /// is a continuation: its `text`/`runs` must be empty.
        #[serde(default)]
        flow_prev: Option<ElementId>,
        /// Next frame in a threaded-text chain. Normal-page frames may link across pages;
        /// master-page frames may link only to other master-page frames.
        #[serde(default)]
        flow_next: Option<ElementId>,
        /// Artistic text: lines break only at explicit newlines and never wrap at the frame width.
        /// Honoured only for standalone (unlinked) frames; ignored for threaded stories. See
        /// [`TextAutoSize`].
        #[serde(default)]
        artistic: bool,
        /// Whether this frame's geometry follows its story. See [`TextAutoSize`]. Honoured only
        /// for standalone frames; threaded stories treat it as [`TextAutoSize::Fixed`].
        #[serde(default)]
        auto_size: TextAutoSize,
        /// Signed first-line indent in points, applied to the first wrapped line of every explicit
        /// paragraph. Positive values move the first line right of the frame's normal content-left
        /// (frame left + left padding + column offset) and reduce its available width; negative
        /// values are hanging indents that move the first line left (bounded by the frame/column)
        /// and widen it. `0.0` keeps the historical layout; see [`crate::rich_text`] for the exact
        /// clamp and alignment rules. Finite values are clamped to `±MAX_TEXT_FIRST_LINE_INDENT_PT`
        /// during repair; non-finite values are rejected by the document finite check (the
        /// low-level clamp defensively resets them to `0.0`). Legacy JSON without the field loads
        /// as `0.0`.
        #[serde(default)]
        first_line_indent_pt: f32,
        /// Optional single-line text-on-path layout for logo/badge text. When present, the
        /// frame's width/height describe the path circle and the text is rendered along an
        /// arc instead of normal wrapped paragraphs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_path: Option<TextPathSettings>,
    },
    Shape {
        #[serde(default)]
        kind: ShapeKind,
        #[serde(default)]
        fill: FillStyle,
        #[serde(default)]
        stroke: StrokeStyle,
        #[serde(default)]
        shadow: ShadowEffect,
    },
    Table {
        #[serde(default = "default_table_dim")]
        rows: usize,
        #[serde(default = "default_table_dim")]
        cols: usize,
        #[serde(default)]
        cells: Vec<Vec<String>>,
        #[serde(default)]
        col_widths: Vec<f32>,
        #[serde(default)]
        row_heights: Vec<f32>,
        /// When true, row heights and the frame height follow the wrapped cell text and are
        /// recomputed after content/column edits and before pagination. Legacy documents (and
        /// newly created tables) default to false, keeping their stored heights and layout.
        /// Omitted from serialized JSON while false so untouched legacy tables keep their exact
        /// content baseline; no schema bump.
        #[serde(default, skip_serializing_if = "is_false")]
        auto_row_heights: bool,
        /// Number of leading rows that are header rows. When the table is split across pages by
        /// the one-time table pagination commands, these rows are repeated at the top of every
        /// continuation fragment. Every produced fragment stores the effective repeated-header
        /// count it contains, so splitting a continuation later repeats its own leading header
        /// rows once (never a second copy of the source table's headers). Clamped to `rows` by
        /// repair; `0` means no repeated header.
        #[serde(default)]
        header_rows: usize,
        #[serde(default = "default_table_padding_pt")]
        cell_padding_pt: f32,
        #[serde(default = "default_table_border_color")]
        border_color: [u8; 4],
        #[serde(default = "default_table_border_width")]
        border_width: f32,
        #[serde(default)]
        header_fill: Option<[u8; 4]>,
        #[serde(default)]
        alt_row_fill: Option<[u8; 4]>,
        /// Merged-cell rectangles (normalized via `table_ops::normalize_merges`); covered cells
        /// (everything except each merge's top-left origin) must have empty text and no format.
        #[serde(default)]
        merged_cells: Vec<crate::table_ops::MergedCell>,
        /// Sparse per-cell formatting; only non-default entries for visible cells, unique and
        /// sorted by `(row, col)`.
        #[serde(default)]
        cell_formats: Vec<crate::table_ops::TableCellFormatEntry>,
    },
    PictureFrame {
        #[serde(default)]
        asset_name: String,
        #[serde(default)]
        image_path: Option<String>,
        #[serde(default = "default_effective_dpi")]
        effective_dpi: u32,
        #[serde(default)]
        caption: String,
        /// Accessible description announced by screen readers. Empty when the author has not
        /// supplied one; DOCX import maps `wp:docPr/@descr` here (never a filename fallback).
        /// Omitted from serialized JSON while empty so untouched legacy documents keep the
        /// exact same content baseline (and dirty-tracking state) they had before this field.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        alt_text: String,
        /// True when the image is purely decorative: assistive technology should skip it and
        /// preflight does not require alt text. Omitted while false for the same reason.
        #[serde(default, skip_serializing_if = "is_false")]
        decorative: bool,
        #[serde(default)]
        fill: FillStyle,
        #[serde(default)]
        stroke: StrokeStyle,
        #[serde(default)]
        corner_radius: f32,
        #[serde(default)]
        shadow: ShadowEffect,
        #[serde(default)]
        crop: ImageCrop,
        #[serde(default)]
        color_mode: ImageColorMode,
        #[serde(default, skip_serializing_if = "ImageAdjustments::is_default")]
        adjustments: ImageAdjustments,
        #[serde(default)]
        flip_h: bool,
        #[serde(default)]
        flip_v: bool,
        #[serde(default = "default_true")]
        lock_aspect_ratio: bool,
    },
}

// ============================================================================
// 3B. DYNAMIC AUTOMATIC PAGE & SERIAL NUMBERING ENGINE (Publisher # Page Tool)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageNumberFormat {
    Decimal,     // 1, 2, 3...
    ZeroPadded2, // 01, 02, 03...
    ZeroPadded3, // 001, 002, 003...
    ZeroPadded4, // 0001, 0002, 0003...
    ZeroPadded5, // 00001, 00002... (Matches dv-stickers 00720!)
    RomanLower,  // i, ii, iii...
    RomanUpper,  // I, II, III...
    AlphaUpper,  // A, B, C...
}

impl PageNumberFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Decimal => "1, 2, 3...",
            Self::ZeroPadded2 => "01, 02, 03...",
            Self::ZeroPadded3 => "001, 002, 003...",
            Self::ZeroPadded4 => "0001, 0002, 0003...",
            Self::ZeroPadded5 => "00001, 00002, ... (5-Digit Decal)",
            Self::RomanLower => "i, ii, iii...",
            Self::RomanUpper => "I, II, III...",
            Self::AlphaUpper => "A, B, C...",
        }
    }

    pub fn format(self, val: u32) -> String {
        match self {
            Self::Decimal => format!("{}", val),
            Self::ZeroPadded2 => format!("{:02}", val),
            Self::ZeroPadded3 => format!("{:03}", val),
            Self::ZeroPadded4 => format!("{:04}", val),
            Self::ZeroPadded5 => format!("{:05}", val),
            Self::RomanLower => to_roman_lower(val),
            Self::RomanUpper => to_roman_upper(val),
            Self::AlphaUpper => to_alpha_upper(val),
        }
    }
}

pub fn to_roman_upper(mut n: u32) -> String {
    if n == 0 {
        return "0".into();
    }
    // Guard against huge values: the greedy algorithm would otherwise emit roughly n/1000 'M'
    // characters (a u32::MAX value would try to build a ~4 GB string). Above the largest
    // "practical" Roman numeral we fall back to a plain decimal representation.
    if n > MAX_ROMAN_NUMERAL_VALUE {
        return n.to_string();
    }
    let val_sym = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    for &(v, sym) in &val_sym {
        while n >= v {
            s.push_str(sym);
            n -= v;
        }
    }
    s
}

pub fn to_roman_lower(n: u32) -> String {
    to_roman_upper(n).to_lowercase()
}

pub fn to_alpha_upper(n: u32) -> String {
    if n == 0 {
        return "A".into();
    }
    let mut num = n - 1;
    let mut s = String::new();
    loop {
        let rem = num % 26;
        s.insert(0, (b'A' + rem as u8) as char);
        if num < 26 {
            break;
        }
        num = (num / 26) - 1;
    }
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageNumberingSettings {
    pub format: PageNumberFormat,
    pub start_number: u32,
    pub show_on_first_page: bool,
}

impl Default for PageNumberingSettings {
    fn default() -> Self {
        Self {
            format: PageNumberFormat::ZeroPadded5,
            start_number: 1,
            show_on_first_page: true,
        }
    }
}

/// One page-numbering section: a run of pages that starts at the page with `start_page_id`
/// and ends immediately before the next section start (in current page order).
///
/// Sections are stored in page order and, whenever the list is non-empty, the first section
/// starts on the first page of the document. A section restarts numbering from its own
/// [`PageNumberingSettings::start_number`] and uses its own [`PageNumberingSettings::format`].
/// `show_on_first_page` suppresses `{#page}`/`{#p}` only on the first page of *that* section
/// (for a legacy document without sections it suppresses the first page of the document).
///
/// Legacy projects have no sections (`sections` is empty) and are numbered exactly as before
/// from the document-wide `PublisherDocument::page_numbering`; global settings are also used
/// to seed the first section when a legacy document converts to explicit sections.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageSection {
    /// Page ID of the first page of the section. Storing the page ID (rather than an index)
    /// keeps the section attached to its page when pages are inserted/reordered/duplicated.
    pub start_page_id: u64,
    /// Numbering settings for pages in this section.
    pub page_numbering: PageNumberingSettings,
}

/// How a text frame flows around an obstacle element on the same page.
///
/// The setting lives on the **obstacle** element (`LayoutElement::text_wrap`); text frames
/// themselves do not carry a wrap mode. Only elements whose mode is not [`TextWrapMode::None`]
/// act as obstacles, so the default keeps every existing document/layout unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextWrapMode {
    /// No text wrap: the element is not an obstacle.
    #[default]
    None,
    /// Rectangular exclusion around the element's (rotated) bounds plus the wrap distances.
    Square,
    /// Tighter silhouette where available (Ellipse/Circle chord extents); otherwise bounds.
    Tight,
    /// Silhouette approximation. Ellipse/Circle use their outline; images, frames and other
    /// shapes fall back to their bounds (image alpha is not sampled).
    Contour,
    /// Text skips the obstacle's whole vertical band and resumes at full width below it.
    Jump,
}

impl TextWrapMode {
    /// Human-readable label for Inspector/UI code.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Square => "Square",
            Self::Tight => "Tight",
            Self::Contour => "Contour",
            Self::Jump => "Jump",
        }
    }
}

/// Which side(s) of the obstacle may receive wrapped text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextWrapSide {
    /// Both sides of the obstacle are available to text.
    #[default]
    BothSides,
    /// Text only in the region to the left of the obstacle.
    LeftSide,
    /// Text only in the region to the right of the obstacle.
    RightSide,
    /// Text only in the widest available interval on each wrapped line.
    LargestGap,
}

impl TextWrapSide {
    /// Human-readable label for Inspector/UI code.
    pub fn label(self) -> &'static str {
        match self {
            Self::BothSides => "Both Sides",
            Self::LeftSide => "Left Side",
            Self::RightSide => "Right Side",
            Self::LargestGap => "Largest Gap",
        }
    }
}

/// Default wrap distance (pt) used when a new obstacle's distances are not specified. The
/// distance only applies to elements with a wrap mode other than `None`, so the previous layout
/// of existing documents is never affected.
pub const DEFAULT_TEXT_WRAP_DISTANCE_PT: f32 = 6.0;
/// Largest wrap distance accepted from a document / Inspector (pt).
pub const MAX_TEXT_WRAP_DISTANCE_PT: f32 = 1_000.0;

/// Text-wrap settings stored on an obstacle element.
///
/// `top_pt`/`bottom_pt` expand the obstacle's vertical band and `left_pt`/`right_pt` expand its
/// horizontal exclusion. Distances are sanitized to finite values in
/// `0..=MAX_TEXT_WRAP_DISTANCE_PT`; non-finite document values are rejected by
/// `check_finite_values`, and the layout layer additionally clamps them defensively.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextWrapSettings {
    pub mode: TextWrapMode,
    pub side: TextWrapSide,
    pub top_pt: f32,
    pub bottom_pt: f32,
    pub left_pt: f32,
    pub right_pt: f32,
}

impl Default for TextWrapSettings {
    fn default() -> Self {
        Self {
            mode: TextWrapMode::None,
            side: TextWrapSide::BothSides,
            top_pt: DEFAULT_TEXT_WRAP_DISTANCE_PT,
            bottom_pt: DEFAULT_TEXT_WRAP_DISTANCE_PT,
            left_pt: DEFAULT_TEXT_WRAP_DISTANCE_PT,
            right_pt: DEFAULT_TEXT_WRAP_DISTANCE_PT,
        }
    }
}

impl TextWrapSettings {
    /// True when this element should act as a text-wrap obstacle.
    pub fn is_obstacle(&self) -> bool {
        self.mode != TextWrapMode::None
    }

    /// Finite, non-negative, bounded copy of these settings (safe to use in layout).
    pub fn sanitized(&self) -> Self {
        let distance = |value: f32| -> f32 {
            if value.is_finite() {
                value.clamp(0.0, MAX_TEXT_WRAP_DISTANCE_PT)
            } else {
                0.0
            }
        };
        Self {
            mode: self.mode,
            side: self.side,
            top_pt: distance(self.top_pt),
            bottom_pt: distance(self.bottom_pt),
            left_pt: distance(self.left_pt),
            right_pt: distance(self.right_pt),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutElement {
    #[serde(default)]
    pub id: ElementId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub width: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(default)]
    pub rotation_deg: f32,
    #[serde(default = "default_element_opacity")]
    pub opacity: f32, // 0.0 to 1.0 (Canva Transparency)
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_element_layer_id")]
    pub layer_id: u8,
    /// Optional attachment metadata for a smart connector drawn with an
    /// [`ShapeKind::OrthogonalConnector`] shape. Geometry is derived from the two target
    /// elements; the stored shape rect is the routed bounding box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_connector: Option<SmartConnectorBinding>,
    /// Optional editable polygon path rendered in place of the host shape. Nodes use normalized
    /// 0..=1 coordinates inside the element's bounding box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector_path: Option<VectorPath>,
    /// Text-wrap behaviour when another text frame flows on the same page as this element.
    /// Settings live on the obstacle; `None` (the default) means this element is not an obstacle.
    #[serde(default)]
    pub text_wrap: TextWrapSettings,
    pub payload: ElementPayload,
}

impl ShapeKind {
    /// Line-like shapes are stored as a thin rotated rectangle: `width` is the line length and
    /// `height` is the stroke envelope. They must not use the 10 pt minimum that applies to
    /// area shapes, and aspect-ratio locking must never scale their length when the thickness is
    /// clamped (that used to turn a 2 pt line into a 5× longer line as soon as it was selected).
    /// Line-like for hit-testing/selection purposes. Includes the orthogonal connector, whose
    /// editing box is a real rectangle, so use [`Self::is_thin_line`] for the thin-rect kinds.
    pub fn is_line_like(&self) -> bool {
        matches!(
            self,
            ShapeKind::Line
                | ShapeKind::Arrow
                | ShapeKind::ArrowLeft
                | ShapeKind::DoubleArrow
                | ShapeKind::DimensionLine
                | ShapeKind::OrthogonalConnector
        )
    }

    /// Thin rotated-rect line kinds: width = length, height = stroke envelope (2 pt). These
    /// must not use the 10 pt area-shape editing floor or aspect-ratio locking.
    pub fn is_thin_line(&self) -> bool {
        matches!(
            self,
            ShapeKind::Line
                | ShapeKind::Arrow
                | ShapeKind::ArrowLeft
                | ShapeKind::DoubleArrow
                | ShapeKind::DimensionLine
        )
    }
}

impl LayoutElement {
    /// True for a thin rotated line/arrow/dimension element (width = length, height = 2 pt).
    pub fn is_thin_line(&self) -> bool {
        matches!(
            &self.payload,
            ElementPayload::Shape { kind, .. } if kind.is_thin_line()
        )
    }

    /// Minimum editable width/height for the topbar/inspector W/H fields. Thin lines keep their
    /// intentional 2 pt thickness envelope; everything else keeps the 10 pt editing floor.
    pub fn min_edit_dimension_pt(&self) -> f32 {
        if self.is_thin_line() {
            1.0_f32
        } else {
            10.0_f32
        }
    }

    pub fn rect(&self) -> egui::Rect {
        egui::Rect::from_min_size(
            egui::pos2(self.x, self.y),
            egui::vec2(self.width, self.height),
        )
    }

    pub fn rotated_aabb(&self) -> egui::Rect {
        let r = self.rect();
        if self.rotation_deg.abs() < 0.001_f32 {
            return r;
        }
        let c = r.center();
        let rad = self.rotation_deg.to_radians();
        let (cos, sin) = (rad.cos(), rad.sin());
        let rot = |p: egui::Pos2| {
            let dx = p.x - c.x;
            let dy = p.y - c.y;
            egui::pos2(c.x + dx * cos - dy * sin, c.y + dx * sin + dy * cos)
        };
        let corners = [
            rot(r.left_top()),
            rot(r.right_top()),
            rot(r.right_bottom()),
            rot(r.left_bottom()),
        ];
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for p in corners {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        egui::Rect::from_min_max(egui::pos2(min_x, min_y), egui::pos2(max_x, max_y))
    }

    /// Hit-tests whether a document coordinate point lies within this element,
    /// correctly accounting for rotated oriented bounding boxes (OBB)!
    pub fn contains_doc_pt(&self, doc_pt: egui::Pos2) -> bool {
        let r = self.rect();
        if self.rotation_deg == 0.0_f32 {
            r.contains(doc_pt)
        } else {
            let center = r.center();
            let rad = -self.rotation_deg.to_radians();
            let dx = doc_pt.x - center.x;
            let dy = doc_pt.y - center.y;
            let unrot_x = center.x + dx * rad.cos() - dy * rad.sin();
            let unrot_y = center.y + dx * rad.sin() + dy * rad.cos();
            r.contains(egui::pos2(unrot_x, unrot_y))
        }
    }
}

// ============================================================================
// 4. LAYERS, USER GUIDELINES, MASTER PAGES & DOCUMENT MODEL
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentLayer {
    pub id: u8,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    pub printable: bool,
    pub color_tag: [u8; 4],
}

impl Default for DocumentLayer {
    fn default() -> Self {
        Self {
            id: 1,
            name: "Layout Layer".to_string(),
            visible: true,
            locked: false,
            printable: true,
            color_tag: [0, 120, 215, 255],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
pub enum GuideOrientation {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserGuideLine {
    pub orientation: GuideOrientation,
    pub position_pt: f32,
}

impl Default for UserGuideLine {
    fn default() -> Self {
        Self {
            orientation: GuideOrientation::Horizontal,
            position_pt: 0.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocumentPage {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub elements: BTreeMap<ElementId, LayoutElement>,
}

impl DocumentPage {
    pub fn new(id: u64, label: String) -> Self {
        Self {
            id,
            label,
            elements: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreflightSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug)]
pub struct PreflightIssue {
    pub severity: PreflightSeverity,
    pub page_index: usize,
    pub element_id: Option<ElementId>,
    pub title: String,
    pub detail: String,
    /// True when the issue was found on `PublisherDocument::master_page` (reported against page 0).
    pub is_master: bool,
}

/// Effective print resolution of an image placed in a frame, mirroring `calculate_effective_dpi`
/// in win32_media.rs (cropped pixel dimensions divided by physical frame size in inches).
fn effective_image_dpi(
    orig_w: usize,
    orig_h: usize,
    frame_w: f32,
    frame_h: f32,
    crop: &ImageCrop,
) -> u32 {
    let crop_l = finite_or(crop.left, 0.0).clamp(0.0, 0.90);
    let crop_r = finite_or(crop.right, 0.0).clamp(0.0, 0.90);
    let crop_t = finite_or(crop.top, 0.0).clamp(0.0, 0.90);
    let crop_b = finite_or(crop.bottom, 0.0).clamp(0.0, 0.90);
    let cropped_w = ((orig_w.max(1) as f32) * (1.0 - crop_l - crop_r).max(0.05_f32)).max(1.0_f32);
    let cropped_h = ((orig_h.max(1) as f32) * (1.0 - crop_t - crop_b).max(0.05_f32)).max(1.0_f32);
    let in_w = (finite_or(frame_w, 0.0) / POINTS_PER_INCH).max(0.01_f32);
    let in_h = (finite_or(frame_h, 0.0) / POINTS_PER_INCH).max(0.01_f32);
    let dpi = (cropped_w / in_w).min(cropped_h / in_h);
    if !dpi.is_finite() {
        return 0;
    }
    (dpi.round() as u32).max(1)
}

pub struct PreflightEngine;

impl PreflightEngine {
    pub fn audit(doc: &PublisherDocument) -> Vec<PreflightIssue> {
        let mut issues = Vec::new();
        let page_dim = safe_format_dimensions(doc.format);
        let page_count = doc.pages.len();
        for (p_idx, page) in doc.pages.iter().enumerate() {
            // Page elements: all checks.
            Self::audit_elements(doc, page, p_idx, false, page_dim, &mut issues, true, true);
            // Master text is laid out for every page so {#page}/{#serial}/CSV tokens are measured
            // with the values that page will actually print (a master footer can be overset on
            // page 10 but fit on page 1). Reported with `is_master = true` and the real page index.
            Self::audit_elements(
                doc,
                &doc.master_page,
                p_idx,
                true,
                page_dim,
                &mut issues,
                true,
                false,
            );
        }
        if page_count == 0 {
            // No pages to expand tokens against: audit master text once so overset is still
            // reported for an un-repaired empty document.
            Self::audit_elements(
                doc,
                &doc.master_page,
                0,
                true,
                page_dim,
                &mut issues,
                true,
                false,
            );
        }
        // Non-text master issues (missing/low-DPI images, hairlines, bleed) do not depend on the
        // page, so report them once against page 0.
        Self::audit_elements(
            doc,
            &doc.master_page,
            0,
            true,
            page_dim,
            &mut issues,
            false,
            true,
        );
        issues
    }

    /// Audit one page (or the master page) with the requested check groups. `check_text` runs the
    /// shared-layout overset check on text frames; `check_non_text` runs image/hairline/bleed
    /// checks (bleed applies to text frames too, so it belongs to the non-text group).
    #[allow(clippy::too_many_arguments)]
    fn audit_elements(
        doc: &PublisherDocument,
        page: &DocumentPage,
        page_index: usize,
        is_master: bool,
        page_dim: egui::Vec2,
        issues: &mut Vec<PreflightIssue>,
        check_text: bool,
        check_non_text: bool,
    ) {
        for (&elem_id, elem) in &page.elements {
            if !elem.visible {
                continue;
            }
            let layer_ok = doc
                .layers
                .iter()
                .find(|l| l.id == elem.layer_id)
                .map(|l| l.visible && l.printable)
                .unwrap_or(true);
            if !layer_ok {
                continue;
            }

            let is_text_frame = matches!(elem.payload, ElementPayload::TextFrame { .. });
            let is_curved_text = matches!(
                elem.payload,
                ElementPayload::TextFrame {
                    text_path: Some(_),
                    ..
                }
            );
            if check_text && is_text_frame && !is_curved_text {
                if let ElementPayload::TextFrame {
                    text,
                    style,
                    columns,
                    column_gutter_pt,
                    padding_pt,
                    is_overset,
                    ..
                } = &elem.payload
                {
                    // Rich/threaded/hyphenated frames use the shared rich-story resolver so
                    // preflight, canvas and exporters agree on auto-flow and inline runs. Only the
                    // last frame of a threaded chain can report overflow.
                    let rich_overflow = if crate::text_story::renders_with_rich_path(elem)
                        || crate::text_story::page_has_text_wrap_obstacles(doc, &page.elements)
                    {
                        Some(
                            crate::text_story::frame_overflow_in_document(doc, page_index, elem_id)
                                .unwrap_or(false),
                        )
                    } else {
                        None
                    };
                    let overflow = match rich_overflow {
                        Some(rich) => rich,
                        None => {
                            // Legacy plain frame: measure the expanded text (page/serial/CSV tokens
                            // resolved) with the shared layout core.
                            let expanded_text = doc.format_text_for_page(text, page_index);
                            let layout_input = crate::text_layout::TextLayoutInput {
                                text: &expanded_text,
                                frame_width: elem.width,
                                frame_height: elem.height,
                                padding_pt: *padding_pt,
                                columns: *columns,
                                column_gutter_pt: *column_gutter_pt,
                                font_size: style.font_size,
                                line_height_factor: style.line_height_factor,
                                auto_shrink: style.auto_shrink_to_fit,
                            };
                            let layout = crate::text_layout::layout_text(
                                &layout_input,
                                &crate::text_layout::ApproxTextMeasurer::default(),
                            );
                            !expanded_text.trim().is_empty() && layout.overflow
                        }
                    };
                    // auto_shrink is handled by the layout core: overflow is only reported when the
                    // text cannot fit even at the minimum auto-fit size.
                    if *is_overset || overflow {
                        issues.push(PreflightIssue {
                            severity: PreflightSeverity::Error,
                            page_index,
                            element_id: Some(elem_id),
                            title: "Overset Text Frame".to_string(),
                            detail: format!("Text frame '{}' overflows bounding area.", elem.name),
                            is_master,
                        });
                    }
                }
            }

            if !check_non_text {
                continue;
            }

            if let ElementPayload::PictureFrame {
                asset_name,
                image_path,
                alt_text,
                decorative,
                crop,
                ..
            } = &elem.payload
            {
                let display_name = if asset_name.trim().is_empty() {
                    "Image"
                } else {
                    asset_name.as_str()
                };
                let path = image_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty());
                match path {
                    Some(path) => match crate::probe_image_dimensions(path) {
                        Some((orig_w, orig_h)) => {
                            let dpi =
                                effective_image_dpi(orig_w, orig_h, elem.width, elem.height, crop);
                            if dpi < 200 {
                                issues.push(PreflightIssue {
                                    severity: PreflightSeverity::Error,
                                    page_index,
                                    element_id: Some(elem_id),
                                    title: "Low Image DPI (< 200)".to_string(),
                                    detail: format!("Image '{}' is rendered at {} DPI (300 DPI recommended for press).", display_name, dpi),
                                    is_master,
                                });
                            } else if dpi < 300 {
                                issues.push(PreflightIssue {
                                    severity: PreflightSeverity::Warning,
                                    page_index,
                                    element_id: Some(elem_id),
                                    title: "Medium Image DPI (< 300)".to_string(),
                                    detail: format!(
                                        "Image '{}' is rendered at {} DPI.",
                                        display_name, dpi
                                    ),
                                    is_master,
                                });
                            }
                        }
                        None => {
                            issues.push(PreflightIssue {
                                severity: PreflightSeverity::Error,
                                page_index,
                                element_id: Some(elem_id),
                                title: "Missing or Unreadable Image".to_string(),
                                detail: format!("Image '{}' could not be read from '{}'. Re-link or replace the image before export.", display_name, path),
                                is_master,
                            });
                        }
                    },
                    None => {
                        issues.push(PreflightIssue {
                            severity: PreflightSeverity::Error,
                            page_index,
                            element_id: Some(elem_id),
                            title: "Missing or Unreadable Image".to_string(),
                            detail: format!("Image '{}' has no image file assigned. Choose an image for the frame before export.", display_name),
                            is_master,
                        });
                    }
                }
                // Accessibility is advisory, not a print blocker, and is listed after the print
                // checks for the same picture. Only a placed image (`image_path` present) that is
                // not marked decorative needs alt text; placeholder and decorative frames are
                // skipped.
                if path.is_some() && !*decorative && alt_text.trim().is_empty() {
                    let frame_name = if elem.name.trim().is_empty() {
                        "Image"
                    } else {
                        elem.name.as_str()
                    };
                    issues.push(PreflightIssue {
                        severity: PreflightSeverity::Info,
                        page_index,
                        element_id: Some(elem_id),
                        title: "Image Missing Alt Text".to_string(),
                        detail: format!(
                            "Image frame '{}' has no alt text. Add a description for screen readers in the Properties inspector's Accessibility section, or mark the image as decorative.",
                            frame_name
                        ),
                        is_master,
                    });
                }
            }

            if let ElementPayload::Shape { stroke, .. } = &elem.payload {
                if stroke.width > 0.0_f32 && stroke.width < 0.35_f32 {
                    issues.push(PreflightIssue {
                        severity: PreflightSeverity::Warning,
                        page_index,
                        element_id: Some(elem_id),
                        title: "Hairline Stroke (< 0.35 pt)".to_string(),
                        detail: format!("Shape '{}' stroke width is {:.2} pt. May not render on commercial plates.", elem.name, stroke.width),
                        is_master,
                    });
                }
            }

            // Bleed checks must use the rotated bounding box: a rotated element can cross the cut
            // line even when its unrotated rect sits fully inside the trim.
            let r = elem.rotated_aabb();
            let b = finite_or(doc.margins.bleed, 0.0_f32).max(0.0_f32);
            let bad_bleed = b > 0.0_f32
                && ((r.min.x < 0.0_f32 && r.min.x > -b)
                    || (r.max.x > page_dim.x && r.max.x < page_dim.x + b)
                    || (r.min.y < 0.0_f32 && r.min.y > -b)
                    || (r.max.y > page_dim.y && r.max.y < page_dim.y + b));
            if bad_bleed {
                issues.push(PreflightIssue {
                    severity: PreflightSeverity::Warning,
                    page_index,
                    element_id: Some(elem_id),
                    title: "Bleed Boundary Alert".to_string(),
                    detail: format!(
                        "Element '{}' crosses cut line but does not reach 0.125-inch bleed.",
                        elem.name
                    ),
                    is_master,
                });
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImpositionMode {
    SinglePage,
    SaddleStitchBooklet,
    NUpStepAndRepeat { cols: usize, rows: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrintLayoutMode {
    OnePagePerSheet,
    MultipleCopiesPerSheet, // Step-and-repeat single page (labels, decals, cards)
    MultiplePagesPerSheet,  // Sequential N-up (pages 1..N across sheets)
    /// Saddle-stitch booklet: two pages per output side (front/back alternate per physical sheet).
    /// Each output side is counted as one "sheet" in `CalculatedTiledGrid::total_sheets` and in
    /// page-range selection; duplex handling is left to the printer/user.
    Booklet,
    /// Mixed-size tiles (Rush ID / photo sheet): each tile has its own source page, target
    /// physical size, and copy count; tiles are packed into rows on each sheet.
    MixedTiles,
}

/// JPEG quality preset for PDF export (`PrintSetupSettings::pdf_jpeg_quality`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PdfJpegQuality {
    /// Existing DPI-based auto quality (96 at <= 300 DPI, 100 above).
    #[default]
    Auto,
    /// Smaller files (JPEG quality 80).
    Compact,
    /// Press-friendly default (JPEG quality 92).
    High,
    /// Maximum quality (JPEG quality 100).
    Maximum,
}

impl PdfJpegQuality {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (DPI-based)",
            Self::Compact => "Compact (quality 80)",
            Self::High => "High (quality 92)",
            Self::Maximum => "Maximum (quality 100)",
        }
    }

    /// JPEG quality to pass to the encoder, or `None` for the DPI-based automatic choice.
    pub fn jpeg_quality(self) -> Option<u8> {
        match self {
            Self::Auto => None,
            Self::Compact => Some(80),
            Self::High => Some(92),
            Self::Maximum => Some(100),
        }
    }
}

/// Serde support for [`PrintSetupSettings::page_range_text`].
///
/// Older `.oxpub` files stored this as a fixed `[u8; 32]` byte array; newer files store a plain
/// string (so ranges are no longer silently truncated at 31 characters). Deserialization accepts
/// both representations, and serialization always writes a string.
mod page_range_serde {
    use serde::de::{self, SeqAccess, Visitor};
    use serde::{Deserializer, Serializer};
    use std::fmt;

    /// Upper bound for legacy byte arrays (the old field was 32 bytes; allow a little slack for
    /// files written by hand/other tools, while still bounding allocations).
    const MAX_LEGACY_BYTES: usize = 4096;

    pub fn serialize<S: Serializer>(value: &str, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        struct PageRangeVisitor;

        impl<'de> Visitor<'de> for PageRangeVisitor {
            type Value = String;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a page-range string or a legacy byte array")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<String, E> {
                Ok(value.to_string())
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<String, E> {
                Ok(value)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<String, A::Error> {
                let mut bytes: Vec<u8> = Vec::new();
                while let Some(byte) = seq.next_element::<u8>()? {
                    if bytes.len() >= MAX_LEGACY_BYTES {
                        return Err(de::Error::custom(
                            "legacy page range byte array is too long",
                        ));
                    }
                    bytes.push(byte);
                }
                // The old field was a fixed-size NUL-padded buffer. Decode lossily like the old
                // `String::from_utf8_lossy` parser did, so a corrupt padding byte in an otherwise
                // healthy project cannot make the whole document unopenable; range validation
                // reports the bad text when the user prints/exports.
                while bytes.last() == Some(&0) {
                    bytes.pop();
                }
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            }

            fn visit_none<E: de::Error>(self) -> Result<String, E> {
                Ok(String::new())
            }

            fn visit_unit<E: de::Error>(self) -> Result<String, E> {
                Ok(String::new())
            }
        }

        deserializer.deserialize_any(PageRangeVisitor)
    }
}

/// One tile type in the mixed-size (Rush ID / photo sheet) layout. Each tile references a
/// document page and declares its own target physical size and copy count.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MixedTileSpec {
    pub source_page_idx: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    pub copies: usize,
    /// `false` = fit the whole source page inside the tile (letterbox if needed);
    /// `true` = scale to cover the tile and crop the overflow.
    pub fill: bool,
}

impl Default for MixedTileSpec {
    fn default() -> Self {
        Self {
            source_page_idx: 0,
            width_pt: 72.0_f32,
            height_pt: 72.0_f32,
            copies: 1,
            fill: false,
        }
    }
}

/// One placed tile on an output sheet, in sheet coordinates (points from the sheet's top-left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixedTilePlacement {
    pub spec_idx: usize,
    pub source_page_idx: usize,
    pub x_pt: f32,
    pub y_pt: f32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub fill: bool,
}

/// Placed tiles for one output sheet.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MixedSheetLayout {
    pub placements: Vec<MixedTilePlacement>,
}

/// Computed mixed-size layout for every output sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct MixedTileLayout {
    pub sheet_dim: egui::Vec2,
    pub page_dim: egui::Vec2,
    /// Per-side cutting bleed already applied to the printed footprints; placement x/y are
    /// the final trim positions.
    pub bleed_pt: f32,
    pub sheets: Vec<MixedSheetLayout>,
    pub total_tiles: usize,
    pub max_tiles_per_sheet: usize,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintSetupSettings {
    pub target_paper: PageFormat,
    pub layout_mode: PrintLayoutMode,
    pub auto_calculate_grid: bool,
    pub manual_cols: usize,
    pub manual_rows: usize,
    pub sheet_margin_top: f32,
    pub sheet_margin_bottom: f32,
    pub sheet_margin_left: f32,
    pub sheet_margin_right: f32,
    pub tile_gap_h: f32,
    pub tile_gap_v: f32,
    /// Per-side cutting bleed for tiled layouts. The printed tile footprint grows by this
    /// amount on every side; the listed page/tile dimensions remain the final trim size.
    #[serde(default)]
    pub cutting_bleed_pt: f32,
    pub print_job_copies: usize, // Copies of physical print job (default 1)
    pub copies_count: usize,     // Total decal/sticker tiles to populate across sheets
    pub source_page_idx: usize,
    /// Tile types for `PrintLayoutMode::MixedTiles`.
    #[serde(default)]
    pub mixed_tiles: Vec<MixedTileSpec>,
    /// One-time migration marker: older mixed tile lists had Fill off for the Passport preset.
    #[serde(default)]
    pub mixed_passport_autocrop_migrated: bool,
    pub draw_cut_guides: bool,
    pub draw_crop_marks: bool,
    pub center_on_sheet: bool,
    pub print_all_pages: bool,
    #[serde(
        default,
        deserialize_with = "page_range_serde::deserialize",
        serialize_with = "page_range_serde::serialize"
    )]
    pub page_range_text: String,
    pub start_row: usize, // 1-based (Publisher standard: First sheet start row)
    pub start_col: usize, // 1-based (Publisher standard: First sheet start column)
    #[serde(default = "default_print_dpi")]
    pub print_dpi: f32,
    #[serde(default)]
    pub mirror_image: bool,
    /// PDF JPEG quality preset (Auto = existing DPI-based behavior).
    #[serde(default)]
    pub pdf_jpeg_quality: PdfJpegQuality,
    /// Experimental: force the vector PDF builder even on Windows.
    #[serde(default)]
    pub pdf_vector: bool,
    /// Experimental basic tagged/accessible PDF (structure tree + marked content).
    /// Requires `pdf_vector`; the export path validates this. This is not a PDF/UA
    /// claim: fonts remain base-14/not embedded, tables carry semantic /Table/TR/TH/TD
    /// structure, linked paragraph styles produce heading roles, and shapes remain artifacts.
    #[serde(default)]
    pub pdf_tagged: bool,
    /// Auto-create missing Page Footnotes frames for pages with note markers before export/print.
    #[serde(default)]
    pub auto_create_page_footnotes: bool,
    /// Include named anchors as top-level PDF bookmarks.
    #[serde(default)]
    pub pdf_anchor_bookmarks: bool,
    /// Document language written to the PDF catalog `/Lang` entry (and used by
    /// tagged PDF exports). Blank values fall back to `en-US` at export time.
    #[serde(default = "default_pdf_language")]
    pub pdf_language: String,
    /// Saddle-stitch creep compensation in points (only used by `PrintLayoutMode::Booklet`);
    /// maximum shift at the innermost physical sheet, linear from 0 at the outermost sheet.
    #[serde(default)]
    pub booklet_creep_pt: f32,
    /// Print-only duplex registration compensation. Positive X moves back-side content right;
    /// positive Y moves it down. Applies to odd output sheet indices (back sides).
    #[serde(default)]
    pub back_side_offset_enabled: bool,
    #[serde(default)]
    pub back_side_offset_x_pt: f32,
    #[serde(default)]
    pub back_side_offset_y_pt: f32,
}

fn default_print_dpi() -> f32 {
    300.0_f32
}

fn default_pdf_language() -> String {
    "en-US".to_string()
}

impl Default for PrintSetupSettings {
    fn default() -> Self {
        Self {
            target_paper: PageFormat::A4Portrait,
            layout_mode: PrintLayoutMode::OnePagePerSheet,
            auto_calculate_grid: true,
            manual_cols: 2,
            manual_rows: 3,
            sheet_margin_top: 18.0_f32, // 0.25 in
            sheet_margin_bottom: 18.0_f32,
            sheet_margin_left: 21.6_f32, // 0.3 in (Publisher standard)
            sheet_margin_right: 21.6_f32,
            tile_gap_h: 0.0_f32,
            tile_gap_v: 0.0_f32,
            cutting_bleed_pt: 0.0_f32,
            print_job_copies: 1,
            copies_count: 1,
            source_page_idx: 0,
            mixed_tiles: Vec::new(),
            mixed_passport_autocrop_migrated: false,
            draw_cut_guides: true,
            draw_crop_marks: false,
            center_on_sheet: true,
            print_all_pages: true,
            page_range_text: String::new(),
            start_row: 1,
            start_col: 1,
            print_dpi: 300.0_f32,
            mirror_image: false,
            pdf_jpeg_quality: PdfJpegQuality::Auto,
            pdf_vector: false,
            pdf_tagged: false,
            auto_create_page_footnotes: false,
            pdf_anchor_bookmarks: false,
            pdf_language: default_pdf_language(),
            booklet_creep_pt: 0.0_f32,
            back_side_offset_enabled: false,
            back_side_offset_x_pt: 0.0_f32,
            back_side_offset_y_pt: 0.0_f32,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CalculatedTiledGrid {
    pub sheet_dim: egui::Vec2,
    /// Final document-page dimensions (trim size).
    pub page_dim: egui::Vec2,
    /// Printed tile dimensions after adding cutting bleed on both sides.
    pub print_page_dim: egui::Vec2,
    pub cutting_bleed_pt: f32,
    pub cols: usize,
    pub rows: usize,
    pub tiles_per_sheet: usize,
    pub start_x: f32,
    pub start_y: f32,
    pub step_x: f32,
    pub step_y: f32,
    pub total_sheets: usize,
}

impl PrintSetupSettings {
    /// Cutting bleed applies to tiled multi-up output. One-page and booklet layouts keep their
    /// existing geometry and treat it as zero.
    pub fn supports_cutting_bleed(&self) -> bool {
        matches!(
            self.layout_mode,
            PrintLayoutMode::MultipleCopiesPerSheet
                | PrintLayoutMode::MultiplePagesPerSheet
                | PrintLayoutMode::MixedTiles
        )
    }

    /// Effective per-side cutting bleed clamped to the supported range.
    pub fn effective_cutting_bleed_pt(&self) -> f32 {
        if self.supports_cutting_bleed() {
            clamp_num(self.cutting_bleed_pt, 0.0, MAX_CUTTING_BLEED_PT)
        } else {
            0.0_f32
        }
    }

    /// Ensure a mixed-size layout has at least one tile and clamp loaded values to bounds.
    pub fn ensure_mixed_tiles(&mut self, doc: &PublisherDocument) {
        let max_page_idx = doc.pages.len().saturating_sub(1);
        if self.mixed_tiles.is_empty() {
            let dim = safe_format_dimensions(doc.format);
            self.mixed_tiles.push(MixedTileSpec {
                source_page_idx: self.source_page_idx.min(max_page_idx),
                width_pt: clamp_num(dim.x, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT),
                height_pt: clamp_num(dim.y, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT),
                copies: 1,
                fill: false,
            });
        }
        self.mixed_tiles.truncate(MAX_MIXED_TILE_SPECS);
        for tile in &mut self.mixed_tiles {
            tile.source_page_idx = tile.source_page_idx.min(max_page_idx);
            tile.width_pt = clamp_num(tile.width_pt, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT);
            tile.height_pt = clamp_num(tile.height_pt, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT);
            tile.copies = tile.copies.clamp(1, MAX_MIXED_TILE_COPIES);
        }
    }

    /// Lay out mixed-size tiles on one or more sheets. Tiles are sorted by size and packed
    /// into shelves; every copy gets its own placement. Returns an error and no sheets when
    /// the configuration cannot be placed.
    pub fn calculate_mixed_layout(&self, doc: &PublisherDocument) -> MixedTileLayout {
        let sheet_dim = safe_format_dimensions(self.target_paper);
        let page_dim = safe_format_dimensions(doc.format);
        let bleed = self.effective_cutting_bleed_pt();
        let mut layout = MixedTileLayout {
            sheet_dim,
            page_dim,
            bleed_pt: bleed,
            sheets: Vec::new(),
            total_tiles: 0,
            max_tiles_per_sheet: 0,
            error: None,
        };
        if doc.pages.is_empty() {
            layout.error = Some("Mixed-size tiles: the document has no pages.".to_string());
            return layout;
        }
        if self.mixed_tiles.is_empty() {
            layout.error = Some("Mixed-size tiles: add at least one tile.".to_string());
            return layout;
        }

        let margin_left = clamp_num(self.sheet_margin_left, 0.0, MAX_SHEET_MARGIN_PT);
        let margin_right = clamp_num(self.sheet_margin_right, 0.0, MAX_SHEET_MARGIN_PT);
        let margin_top = clamp_num(self.sheet_margin_top, 0.0, MAX_SHEET_MARGIN_PT);
        let margin_bottom = clamp_num(self.sheet_margin_bottom, 0.0, MAX_SHEET_MARGIN_PT);
        let gap_h = clamp_num(self.tile_gap_h, 0.0, MAX_TILE_GAP_PT);
        let gap_v = clamp_num(self.tile_gap_v, 0.0, MAX_TILE_GAP_PT);
        let avail_w = (sheet_dim.x - margin_left - margin_right).max(0.0_f32);
        let avail_h = (sheet_dim.y - margin_top - margin_bottom).max(0.0_f32);
        if avail_w <= 0.0_f32 || avail_h <= 0.0_f32 {
            layout.error =
                Some("Mixed-size tiles: sheet margins leave no printable area.".to_string());
            return layout;
        }

        #[derive(Clone, Copy)]
        struct PackItem {
            spec_idx: usize,
            source_page_idx: usize,
            width: f32,
            height: f32,
            fill: bool,
        }
        #[derive(Clone, Copy)]
        struct SkylineSegment {
            x: f32,
            width: f32,
            y: f32,
        }

        let max_page_idx = doc.pages.len().saturating_sub(1);
        let unit = doc.unit_system;
        let mut items: Vec<PackItem> = Vec::new();
        for (spec_idx, spec) in self
            .mixed_tiles
            .iter()
            .take(MAX_MIXED_TILE_SPECS)
            .enumerate()
        {
            let width = clamp_num(spec.width_pt, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT);
            let height = clamp_num(spec.height_pt, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT);
            if width + bleed * 2.0_f32 > avail_w + 0.001_f32
                || height + bleed * 2.0_f32 > avail_h + 0.001_f32
            {
                layout.error = Some(format!(
                    "Mixed-size tiles: tile {} (including cutting bleed) is larger than the printable sheet area ({} available).",
                    spec_idx + 1,
                    unit.format_pair(avail_w, avail_h)
                ));
                return layout;
            }
            let copies = spec.copies.clamp(1, MAX_MIXED_TILE_COPIES);
            for _ in 0..copies {
                if items.len() >= MAX_MIXED_TILE_PLACEMENTS {
                    layout.error = Some(format!(
                        "Mixed-size tiles: more than {} tiles are selected. Reduce copies before printing or exporting.",
                        MAX_MIXED_TILE_PLACEMENTS
                    ));
                    return layout;
                }
                items.push(PackItem {
                    spec_idx,
                    source_page_idx: spec.source_page_idx.min(max_page_idx),
                    width,
                    height,
                    fill: spec.fill,
                });
            }
        }
        layout.total_tiles = items.len();

        // Pack tallest tiles first; equal sizes keep their tile-list order.
        items.sort_by(|a, b| {
            b.height
                .total_cmp(&a.height)
                .then_with(|| b.width.total_cmp(&a.width))
                .then_with(|| a.spec_idx.cmp(&b.spec_idx))
        });

        // Skyline bottom-left packing keeps short tiles tight against tall tiles and lets
        // later 1x1 copies fill leftover gaps instead of starting a centered lone row.
        // Footprints include one gap on the right/bottom; the container includes that same
        // trailing gap so actual tiles still fit exactly inside the printable margins.
        let container_w = avail_w + gap_h;
        let container_h = avail_h + gap_v;
        let mut remaining_start = 0usize;
        while remaining_start < items.len() {
            let mut skyline = vec![SkylineSegment {
                x: 0.0_f32,
                width: container_w,
                y: 0.0_f32,
            }];
            let mut placements: Vec<MixedTilePlacement> = Vec::new();
            let mut placed_any = false;

            while remaining_start < items.len() {
                let item = items[remaining_start];
                let footprint_w = item.width + bleed * 2.0_f32 + gap_h;
                let footprint_h = item.height + bleed * 2.0_f32 + gap_v;
                if footprint_w > container_w + 0.001_f32 || footprint_h > container_h + 0.001_f32 {
                    layout.error = Some(format!(
                        "Mixed-size tiles: tile {} is larger than the printable sheet area.",
                        item.spec_idx + 1
                    ));
                    return layout;
                }

                let mut best: Option<(f32, f32)> = None;
                for (i, seg) in skyline.iter().enumerate() {
                    let x = seg.x;
                    let x_end = x + footprint_w;
                    if x_end > container_w + 0.001_f32 {
                        continue;
                    }
                    let mut required_y = 0.0_f32;
                    let mut j = i;
                    while j < skyline.len() {
                        let s = skyline[j];
                        if s.x >= x_end - 0.001_f32 {
                            break;
                        }
                        required_y = required_y.max(s.y);
                        if s.x + s.width >= x_end - 0.001_f32 {
                            break;
                        }
                        j += 1;
                    }
                    if required_y + footprint_h > container_h + 0.001_f32 {
                        continue;
                    }
                    let better = match best {
                        None => true,
                        Some((best_x, best_y)) => {
                            required_y < best_y - 0.001_f32
                                || ((required_y - best_y).abs() <= 0.001_f32 && x < best_x)
                        }
                    };
                    if better {
                        best = Some((x, required_y));
                    }
                }
                let Some((px, py)) = best else {
                    if !placed_any {
                        layout.error = Some(format!(
                            "Mixed-size tiles: tile {} could not be placed on the sheet.",
                            item.spec_idx + 1
                        ));
                        return layout;
                    }
                    break;
                };

                placements.push(MixedTilePlacement {
                    spec_idx: item.spec_idx,
                    source_page_idx: item.source_page_idx,
                    x_pt: px + bleed,
                    y_pt: py + bleed,
                    width_pt: item.width,
                    height_pt: item.height,
                    fill: item.fill,
                });
                placed_any = true;

                // Raise the skyline over this tile's footprint, splitting any crossed segments.
                let x_end = px + footprint_w;
                let new_y = py + footprint_h;
                let mut split: Vec<SkylineSegment> = Vec::with_capacity(skyline.len() + 2);
                for s in skyline.drain(..) {
                    let s_end = s.x + s.width;
                    if s_end <= px + 0.001_f32 || s.x >= x_end - 0.001_f32 {
                        split.push(s);
                    } else {
                        if s.x < px - 0.001_f32 {
                            split.push(SkylineSegment {
                                x: s.x,
                                width: px - s.x,
                                y: s.y,
                            });
                        }
                        let overlap_start = s.x.max(px);
                        let overlap_end = s_end.min(x_end);
                        if overlap_end - overlap_start > 0.001_f32 {
                            split.push(SkylineSegment {
                                x: overlap_start,
                                width: overlap_end - overlap_start,
                                y: new_y,
                            });
                        }
                        if s_end > x_end + 0.001_f32 {
                            split.push(SkylineSegment {
                                x: x_end,
                                width: s_end - x_end,
                                y: s.y,
                            });
                        }
                    }
                }
                let mut merged: Vec<SkylineSegment> = Vec::with_capacity(split.len());
                for s in split {
                    if let Some(last) = merged.last_mut() {
                        if (last.x + last.width - s.x).abs() <= 0.001_f32
                            && (last.y - s.y).abs() <= 0.001_f32
                        {
                            last.width += s.width;
                            continue;
                        }
                    }
                    merged.push(s);
                }
                skyline = merged;
                remaining_start += 1;
            }

            if placements.is_empty() {
                layout.error = Some("Mixed-size tiles: no tiles could be placed.".to_string());
                return layout;
            }

            // Center the actual used block, not each individual row.
            let mut used_w = 0.0_f32;
            let mut used_h = 0.0_f32;
            for p in &placements {
                used_w = used_w.max(p.x_pt + p.width_pt + bleed);
                used_h = used_h.max(p.y_pt + p.height_pt + bleed);
            }
            let offset_x = margin_left
                + if self.center_on_sheet {
                    (avail_w - used_w).max(0.0_f32) * 0.5_f32
                } else {
                    0.0_f32
                };
            let offset_y = margin_top
                + if self.center_on_sheet {
                    (avail_h - used_h).max(0.0_f32) * 0.5_f32
                } else {
                    0.0_f32
                };
            for p in &mut placements {
                p.x_pt += offset_x;
                p.y_pt += offset_y;
            }
            layout.max_tiles_per_sheet = layout.max_tiles_per_sheet.max(placements.len());
            layout.sheets.push(MixedSheetLayout { placements });
        }

        if layout.sheets.is_empty() {
            layout.error = Some("Mixed-size tiles: no tiles could be placed.".to_string());
        }
        layout
    }

    pub fn calculate_grid(&self, doc: &PublisherDocument) -> CalculatedTiledGrid {
        // Inputs are sanitized here as well as in `repair_loaded_document`: print setup values can
        // also be edited live, and layout math must never overflow, divide by zero, or build a
        // pathologically large grid (e.g. negative margins/gaps or a 1pt custom page).
        let sheet_dim = safe_format_dimensions(self.target_paper);
        let page_dim = safe_format_dimensions(doc.format);
        let cutting_bleed_pt = self.effective_cutting_bleed_pt();
        let print_page_dim = egui::vec2(
            page_dim.x + cutting_bleed_pt * 2.0_f32,
            page_dim.y + cutting_bleed_pt * 2.0_f32,
        );

        if self.layout_mode == PrintLayoutMode::MixedTiles {
            let mixed = self.calculate_mixed_layout(doc);
            let max_per_sheet = mixed.max_tiles_per_sheet.max(1);
            return CalculatedTiledGrid {
                sheet_dim,
                page_dim,
                print_page_dim,
                cutting_bleed_pt,
                cols: max_per_sheet,
                rows: 1,
                tiles_per_sheet: max_per_sheet,
                start_x: 0.0_f32,
                start_y: 0.0_f32,
                step_x: page_dim.x,
                step_y: page_dim.y,
                total_sheets: mixed.sheets.len().max(1),
            };
        }

        // Saddle-stitch booklet: two pages side by side (left/right halves at the spine), centered
        // on the target sheet. `start_row`/`start_col`, margins, auto/manual grid and copy counts
        // are ignored; `total_sheets` is the number of output sides = padded_pages / 2.
        if self.layout_mode == PrintLayoutMode::Booklet {
            let total_sheets = imposition::booklet_side_count(doc.pages.len());
            let spread_w = page_dim.x * 2.0_f32;
            let start_x = finite_or(((sheet_dim.x - spread_w) * 0.5_f32).max(0.0_f32), 0.0);
            let start_y = finite_or(((sheet_dim.y - page_dim.y) * 0.5_f32).max(0.0_f32), 0.0);
            return CalculatedTiledGrid {
                sheet_dim,
                page_dim,
                print_page_dim,
                cutting_bleed_pt,
                cols: 2,
                rows: 1,
                tiles_per_sheet: 2,
                start_x,
                start_y,
                step_x: page_dim.x,
                step_y: page_dim.y,
                total_sheets,
            };
        }

        let margin_left = clamp_num(self.sheet_margin_left, 0.0, MAX_SHEET_MARGIN_PT);
        let margin_right = clamp_num(self.sheet_margin_right, 0.0, MAX_SHEET_MARGIN_PT);
        let margin_top = clamp_num(self.sheet_margin_top, 0.0, MAX_SHEET_MARGIN_PT);
        let margin_bottom = clamp_num(self.sheet_margin_bottom, 0.0, MAX_SHEET_MARGIN_PT);
        let gap_h = clamp_num(self.tile_gap_h, 0.0, MAX_TILE_GAP_PT);
        let gap_v = clamp_num(self.tile_gap_v, 0.0, MAX_TILE_GAP_PT);

        let avail_w = (sheet_dim.x - margin_left - margin_right).max(10.0_f32);
        let avail_h = (sheet_dim.y - margin_top - margin_bottom).max(10.0_f32);

        let (cols, rows) = if self.layout_mode == PrintLayoutMode::OnePagePerSheet {
            (1, 1)
        } else if self.auto_calculate_grid {
            let raw_cols = ((avail_w + gap_h) / (print_page_dim.x + gap_h)).floor();
            let raw_rows = ((avail_h + gap_v) / (print_page_dim.y + gap_v)).floor();
            (
                grid_count(raw_cols, MAX_AUTO_GRID_COLS),
                grid_count(raw_rows, MAX_AUTO_GRID_ROWS),
            )
        } else {
            (
                self.manual_cols.clamp(1, MAX_MANUAL_GRID),
                self.manual_rows.clamp(1, MAX_MANUAL_GRID),
            )
        };

        let tiles_per_sheet = cols.saturating_mul(rows).max(1);

        let total_grid_w = finite_or(
            (cols as f32) * print_page_dim.x + (cols.saturating_sub(1) as f32) * gap_h,
            sheet_dim.x,
        );
        let total_grid_h = finite_or(
            (rows as f32) * print_page_dim.y + (rows.saturating_sub(1) as f32) * gap_v,
            sheet_dim.y,
        );

        let (start_x, start_y) = if self.layout_mode == PrintLayoutMode::OnePagePerSheet {
            (
                ((sheet_dim.x - print_page_dim.x) * 0.5_f32).max(0.0_f32) + cutting_bleed_pt,
                ((sheet_dim.y - print_page_dim.y) * 0.5_f32).max(0.0_f32) + cutting_bleed_pt,
            )
        } else if self.center_on_sheet {
            let sx = if total_grid_w <= avail_w {
                margin_left + (avail_w - total_grid_w) * 0.5_f32
            } else {
                ((sheet_dim.x - total_grid_w) * 0.5_f32).max(0.0_f32)
            };
            let sy = if total_grid_h <= avail_h {
                margin_top + (avail_h - total_grid_h) * 0.5_f32
            } else {
                ((sheet_dim.y - total_grid_h) * 0.5_f32).max(0.0_f32)
            };
            (sx + cutting_bleed_pt, sy + cutting_bleed_pt)
        } else {
            (
                margin_left + cutting_bleed_pt,
                margin_top + cutting_bleed_pt,
            )
        };

        let step_x = print_page_dim.x + gap_h;
        let step_y = print_page_dim.y + gap_v;

        let start_slot = if self.layout_mode == PrintLayoutMode::OnePagePerSheet {
            0
        } else {
            (self.start_row.clamp(1, rows) - 1) * cols + (self.start_col.clamp(1, cols) - 1)
        };

        let total_sheets = match self.layout_mode {
            PrintLayoutMode::OnePagePerSheet => doc.pages.len().max(1),
            PrintLayoutMode::MultipleCopiesPerSheet => {
                let copies = self.copies_count.clamp(1, MAX_COPIES_COUNT);
                copies
                    .saturating_add(start_slot)
                    .saturating_add(tiles_per_sheet.saturating_sub(1))
                    / tiles_per_sheet
            }
            PrintLayoutMode::MultiplePagesPerSheet => {
                let total_pages = doc.pages.len().max(1);
                total_pages
                    .saturating_add(start_slot)
                    .saturating_add(tiles_per_sheet.saturating_sub(1))
                    / tiles_per_sheet
            }
            // Handled by the early Booklet return above.
            PrintLayoutMode::Booklet => imposition::booklet_side_count(doc.pages.len()),
            // Handled by the early MixedTiles return above.
            PrintLayoutMode::MixedTiles => 1,
        };

        CalculatedTiledGrid {
            sheet_dim,
            page_dim,
            print_page_dim,
            cutting_bleed_pt,
            cols,
            rows,
            tiles_per_sheet,
            start_x,
            start_y,
            step_x,
            step_y,
            total_sheets: total_sheets.clamp(1, MAX_TOTAL_SHEETS),
        }
    }

    /// Automated Imposition Yield Optimizer: tests sheet orientation permutations
    /// and finds the setup that maximizes tiles per sheet and minimizes paper waste.
    pub fn find_optimal_yield(
        &self,
        doc: &PublisherDocument,
        unit: UnitSystem,
    ) -> (PageFormat, usize, usize, f32, String) {
        if self.layout_mode == PrintLayoutMode::MixedTiles {
            let grid = self.calculate_grid(doc);
            return (
                self.target_paper,
                grid.tiles_per_sheet,
                grid.total_sheets,
                0.0_f32,
                "Auto-Yield is disabled for mixed-size tiles.".to_string(),
            );
        }
        let cur_format = self.target_paper;
        let alt_format = match cur_format {
            PageFormat::A4Portrait => PageFormat::A4Landscape,
            PageFormat::A4Landscape => PageFormat::A4Portrait,
            PageFormat::LetterPortrait => PageFormat::LetterLandscape,
            PageFormat::LetterLandscape => PageFormat::LetterPortrait,
            PageFormat::FolioPortrait => PageFormat::FolioLandscape,
            PageFormat::FolioLandscape => PageFormat::FolioPortrait,
            PageFormat::LegalPortrait => PageFormat::LegalLandscape,
            PageFormat::LegalLandscape => PageFormat::LegalPortrait,
            PageFormat::A3Portrait => PageFormat::A3Landscape,
            PageFormat::A3Landscape => PageFormat::A3Portrait,
            PageFormat::A5Portrait => PageFormat::A5Landscape,
            PageFormat::A5Landscape => PageFormat::A5Portrait,
            PageFormat::A6Portrait => PageFormat::A6Landscape,
            PageFormat::A6Landscape => PageFormat::A6Portrait,
            PageFormat::Photo3RPortrait => PageFormat::Photo3RLandscape,
            PageFormat::Photo3RLandscape => PageFormat::Photo3RPortrait,
            PageFormat::Photo4RPortrait => PageFormat::Photo4RLandscape,
            PageFormat::Photo4RLandscape => PageFormat::Photo4RPortrait,
            PageFormat::Photo5RPortrait => PageFormat::Photo5RLandscape,
            PageFormat::Photo5RLandscape => PageFormat::Photo5RPortrait,
            PageFormat::Photo8RPortrait => PageFormat::Photo8RLandscape,
            PageFormat::Photo8RLandscape => PageFormat::Photo8RPortrait,
            PageFormat::Photo10RPortrait => PageFormat::Photo10RLandscape,
            PageFormat::Photo10RLandscape => PageFormat::Photo10RPortrait,
            PageFormat::Tabloid => PageFormat::Tabloid,
            PageFormat::PvcIdSheet => PageFormat::PvcIdSheetLandscape,
            PageFormat::PvcIdSheetLandscape => PageFormat::PvcIdSheet,
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => PageFormat::Custom {
                width_pt: height_pt,
                height_pt: width_pt,
            },
            _ => cur_format,
        };

        let mut test_cur = self.clone();
        test_cur.target_paper = cur_format;
        test_cur.auto_calculate_grid = true;
        let grid_cur = test_cur.calculate_grid(doc);

        let mut test_alt = self.clone();
        test_alt.target_paper = alt_format;
        test_alt.auto_calculate_grid = true;
        let grid_alt = test_alt.calculate_grid(doc);

        let page_dim = safe_format_dimensions(doc.format);
        let page_area = (page_dim.x * page_dim.y).max(1.0_f32);

        let area_cur = (grid_cur.sheet_dim.x * grid_cur.sheet_dim.y).max(1.0_f32);
        let cov_cur = (grid_cur.tiles_per_sheet as f32 * page_area) / area_cur;

        let area_alt = (grid_alt.sheet_dim.x * grid_alt.sheet_dim.y).max(1.0_f32);
        let cov_alt = (grid_alt.tiles_per_sheet as f32 * page_area) / area_alt;

        if alt_format != cur_format
            && (grid_alt.tiles_per_sheet > grid_cur.tiles_per_sheet
                || (grid_alt.tiles_per_sheet == grid_cur.tiles_per_sheet
                    && cov_alt > cov_cur + 0.08_f32))
        {
            let sheets_saved = grid_cur.total_sheets.saturating_sub(grid_alt.total_sheets);
            let advice = if sheets_saved > 0 {
                format!(
                    "Switch to {} ({} tiles/sheet, saves {} sheet(s))",
                    alt_format.label_in_unit(unit),
                    grid_alt.tiles_per_sheet,
                    sheets_saved
                )
            } else {
                format!(
                    "Switch to {} ({} tiles/sheet, {:.0}% coverage)",
                    alt_format.label_in_unit(unit),
                    grid_alt.tiles_per_sheet,
                    cov_alt * 100.0
                )
            };
            (
                alt_format,
                grid_alt.tiles_per_sheet,
                grid_alt.total_sheets,
                cov_alt,
                advice,
            )
        } else {
            let advice = format!(
                "Current {} is optimal: {} tiles/sheet ({:.0}% coverage)",
                cur_format.label_in_unit(unit),
                grid_cur.tiles_per_sheet,
                cov_cur * 100.0
            );
            (
                cur_format,
                grid_cur.tiles_per_sheet,
                grid_cur.total_sheets,
                cov_cur,
                advice,
            )
        }
    }

    /// Validate and parse `page_range_text` against `total_count` available pages/sheets.
    ///
    /// - `print_all_pages == true` selects everything (`0..total_count`), including an empty
    ///   document (returns an empty vector).
    /// - With a custom range: an empty field, malformed tokens, reversed ranges (`5-2`) and
    ///   out-of-range values are reported as `Err`. Nothing is silently clamped, reordered or
    ///   expanded to "all pages" (the old fallback that turned a typo into a full print run).
    /// - Returns sorted, de-duplicated zero-based indices.
    pub fn validate_page_range(&self, total_count: usize) -> Result<Vec<usize>, String> {
        if self.print_all_pages {
            return Ok((0..total_count).collect());
        }
        let raw = self
            .page_range_text
            .trim_matches(|c: char| c.is_whitespace() || c == '\0');
        if raw.is_empty() {
            return Err(
                "Page range is empty. Enter pages/sheets such as 1-3, 5 or choose \"Print All\"."
                    .to_string(),
            );
        }

        let mut selected: BTreeSet<usize> = BTreeSet::new();
        for part in raw.replace(';', ",").split(',') {
            let part = part.trim();
            if part.is_empty() {
                // Tolerate trailing or repeated separators ("1, 2,") as the old parser did; an
                // all-empty range is still rejected below.
                continue;
            }
            let (start_s, end_s) = match part.split_once('-') {
                Some((start_s, end_s)) => (start_s.trim(), end_s.trim()),
                None => (part, part),
            };
            if start_s.is_empty() || end_s.is_empty() {
                return Err(format!(
                    "Malformed page range \"{}\": use numbers like 1-3 or 5.",
                    part
                ));
            }
            let start: usize = start_s.parse().map_err(|_| {
                format!(
                    "Malformed page range \"{}\": \"{}\" is not a whole number.",
                    part, start_s
                )
            })?;
            let end: usize = end_s.parse().map_err(|_| {
                format!(
                    "Malformed page range \"{}\": \"{}\" is not a whole number.",
                    part, end_s
                )
            })?;
            if start == 0 || end == 0 {
                return Err(format!(
                    "Page range \"{}\" is invalid: page numbers start at 1.",
                    part
                ));
            }
            if start > end {
                return Err(format!(
                    "Page range \"{}\" is reversed: start ({}) is greater than end ({}).",
                    part, start, end
                ));
            }
            if end > total_count {
                return Err(format!(
                    "Page range \"{}\" is out of range: only {} page(s)/sheet(s) are available.",
                    part, total_count
                ));
            }
            selected.extend((start - 1)..end);
        }

        if selected.is_empty() {
            return Err(
                "Page range is empty. Enter pages/sheets such as 1-3, 5 or choose \"Print All\"."
                    .to_string(),
            );
        }
        Ok(selected.into_iter().collect())
    }

    /// Convenience wrapper used by print/export paths: invalid ranges yield an empty selection
    /// (never "all pages"); callers that must report the error should call `validate_page_range`.
    pub fn parse_range_indices(&self, total_count: usize) -> Vec<usize> {
        self.validate_page_range(total_count).unwrap_or_default()
    }
}

/// Convert a raw auto-grid quotient to a bounded count in `1..=cap` (NaN/<=0 -> 1).
fn grid_count(raw: f32, cap: usize) -> usize {
    let cap = cap.max(1);
    if !raw.is_finite() || raw <= 0.0 {
        return 1;
    }
    let floored = raw.floor();
    if floored >= cap as f32 {
        cap
    } else {
        (floored as usize).clamp(1, cap)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutGuideSettings {
    pub show_margins: bool,
    pub show_columns: bool,
    pub columns_count: usize,
    pub column_gutter_pt: f32,
    pub show_center_guides: bool,
    pub show_baseline_guides: bool,
    pub baseline_spacing_pt: f32,
    pub show_bleed: bool,
    pub snap_to_guides: bool,
    pub show_user_guides: bool,
    pub row_guides_count: usize,
    pub row_gutter_pt: f32,
    pub show_row_center_guides: bool,
}

impl Default for LayoutGuideSettings {
    fn default() -> Self {
        Self {
            show_margins: true,
            show_columns: false,
            columns_count: 2,
            column_gutter_pt: 18.0_f32, // 0.25 in default gutter
            show_center_guides: false,
            show_baseline_guides: false,
            baseline_spacing_pt: 12.0_f32,
            show_bleed: false,
            snap_to_guides: true,
            show_user_guides: true,
            row_guides_count: 2,
            row_gutter_pt: 18.0_f32, // 0.25 in default gutter
            show_row_center_guides: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PublisherDocument {
    /// Version of the on-disk schema. Files written before versioning default to the current
    /// version; files from a newer build are preserved and rejected by `validate_for_save`.
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub title: String,
    pub format: PageFormat,
    pub margins: PageMargins,
    pub unit_system: UnitSystem,
    pub pages: Vec<DocumentPage>,
    pub master_page: DocumentPage,
    pub show_master_items: bool,
    pub active_page_idx: usize,
    pub editing_master_page: bool,
    pub next_element_id: ElementId,
    pub guides: LayoutGuideSettings,
    pub user_guides: Vec<UserGuideLine>,
    pub layers: Vec<DocumentLayer>,
    pub active_layer_id: u8,
    pub color_scheme: ColorSchemeKind,
    /// Document-wide page numbering. It governs every page while `sections` is empty (legacy
    /// documents) and seeds Page 1's section when a legacy document converts to sections. Once
    /// `sections` is non-empty, each page is numbered by its containing section instead.
    pub page_numbering: PageNumberingSettings,
    /// Optional page-numbering sections, stored in page order. Empty means the legacy
    /// document-wide `page_numbering` settings govern every page. See [`PageSection`].
    #[serde(default)]
    pub sections: Vec<PageSection>,
    #[serde(default)]
    pub print_setup: Option<PrintSetupSettings>,
    #[serde(default)]
    pub element_groups: BTreeMap<ElementId, u64>,
    #[serde(default)]
    pub csv_headers: Vec<String>,
    #[serde(default)]
    pub csv_rows: Vec<Vec<String>>,
    #[serde(default)]
    pub author: Option<String>,
    /// Named, reusable paragraph/text styles (v1.5). Legacy files without this field load with none.
    #[serde(default)]
    pub text_styles: Vec<DocumentTextStyle>,
    /// Named character styles (v1.6) referenced by `TextFrame.runs`. Legacy files load with none.
    #[serde(default)]
    pub character_styles: Vec<DocumentCharacterStyle>,
    /// Native grouped charts keyed by their element-group ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chart_groups: BTreeMap<u64, ChartSpec>,
    /// Linked symbol definitions.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub symbols: BTreeMap<u64, DocumentSymbol>,
    /// Element-group ID -> symbol definition ID for linked symbol instances.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub symbol_groups: BTreeMap<u64, u64>,
    /// User-named anchors mapped to the element they target.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub anchors: BTreeMap<String, ElementId>,
    /// Endnote text keyed by the numeric marker used in `{#endnote:N}` tokens.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub endnotes: BTreeMap<u64, String>,
    /// When enabled, endnote markers and Page Footnotes resolve by first reference on each page
    /// instead of one document-wide order. The Endnotes list remains document-wide.
    #[serde(default)]
    pub endnote_page_local_numbering: bool,
    /// External URL hyperlinks keyed by the clickable element they cover.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hyperlinks: BTreeMap<ElementId, String>,
    /// External URL hyperlinks for individual table cells, keyed by
    /// `cell_hyperlink_key(element_id, row, col)`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cell_hyperlinks: BTreeMap<String, String>,
    /// Non-destructive color overlays for shape elements.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shape_overlays: BTreeMap<ElementId, ColorOverlay>,
    /// Embedded 3D LUT profiles keyed by content address.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub luts: BTreeMap<u64, crate::lut::LutProfile>,
}

impl Default for PublisherDocument {
    fn default() -> Self {
        Self::create_blank_document(PageFormat::A4Portrait)
    }
}

impl PublisherDocument {
    pub fn create_blank_document(fmt: PageFormat) -> Self {
        let first_page = DocumentPage::new(1, "Page 1".to_string());
        let default_layers = vec![
            DocumentLayer {
                id: 0,
                name: "Master Layer".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [120, 120, 120, 255],
            },
            DocumentLayer {
                id: 1,
                name: "Layout & Artwork".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [0, 120, 215, 255],
            },
            DocumentLayer {
                id: 2,
                name: "Annotations & Specs".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [0, 160, 90, 255],
            },
            DocumentLayer {
                id: 3,
                name: "Guides & Slugs".into(),
                visible: true,
                locked: false,
                printable: false,
                color_tag: [220, 90, 40, 255],
            },
        ];
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            title: "Untitled Document.oxpub".to_string(),
            format: fmt,
            margins: PageMargins::default(),
            unit_system: UnitSystem::Inches,
            pages: vec![first_page],
            master_page: DocumentPage::new(0, "Master A".into()),
            show_master_items: false,
            active_page_idx: 0,
            editing_master_page: false,
            next_element_id: 1,
            guides: LayoutGuideSettings::default(),
            color_scheme: ColorSchemeKind::Office,
            user_guides: Vec::new(),
            layers: default_layers,
            active_layer_id: 1,
            page_numbering: PageNumberingSettings::default(),
            sections: Vec::new(),
            print_setup: None,
            element_groups: BTreeMap::new(),
            csv_headers: Vec::new(),
            csv_rows: Vec::new(),
            author: None,
            text_styles: Vec::new(),
            character_styles: Vec::new(),
            chart_groups: BTreeMap::new(),
            symbols: BTreeMap::new(),
            symbol_groups: BTreeMap::new(),
            anchors: BTreeMap::new(),
            endnotes: BTreeMap::new(),
            endnote_page_local_numbering: false,
            hyperlinks: BTreeMap::new(),
            cell_hyperlinks: BTreeMap::new(),
            shape_overlays: BTreeMap::new(),
            luts: BTreeMap::new(),
        }
    }
}

impl PublisherDocument {
    /// Stable key for a table cell's external hyperlink.
    pub fn cell_hyperlink_key(element_id: ElementId, row: usize, col: usize) -> String {
        format!("{}:{}:{}", element_id, row, col)
    }

    /// Next free ID for a named text style (`max(ids) + 1`, at least 1).
    ///
    /// Returns `u64::MAX` if all IDs are exhausted; `upsert_text_style` detects that and returns
    /// `0` instead of creating a duplicate ID.
    pub fn next_text_style_id(&self) -> u64 {
        let max_id = self
            .text_styles
            .iter()
            .map(|style| style.id)
            .max()
            .unwrap_or(0);
        max_id.saturating_add(1)
    }

    /// Save `style` as a named document text style and return its ID.
    ///
    /// * The name is trimmed and capped at [`MAX_TEXT_STYLE_NAME_CHARS`] characters. A blank name
    ///   falls back to `"Text Style {id}"` (using the next free ID) so styles always have a label.
    /// * If a style with the same (normalized) name already exists it is updated **in place**
    ///   (ID preserved) and its ID is returned.
    /// * Otherwise a new style with a unique ID is appended; the list is capped at
    ///   [`MAX_TEXT_STYLES`] styles.
    /// * The stored style is cloned and sanitized with the same bounds as repair (non-finite
    ///   numbers fall back to the clamp minimum, blank font family becomes `"Segoe UI"`).
    ///
    /// Returns `0` (and changes nothing) when the list is full, the ID space is exhausted, or a
    /// new style could not be named.
    pub fn upsert_text_style(&mut self, name: &str, style: &TextStyle) -> u64 {
        let mut clean_style = style.clone();
        clamp_text_style(&mut clean_style);

        let trimmed = normalize_text_style_name(name);
        let max_id = self
            .text_styles
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0);
        // Reserve room for one future ID: never allocate u64::MAX, because a style at u64::MAX
        // would leave no valid next ID and `repair_loaded_document` would reject the saved file.
        let candidate_id = max_id.checked_add(1).filter(|id| *id < u64::MAX);
        let lookup_name = if trimmed.is_empty() {
            match candidate_id {
                Some(id) => format!("Text Style {}", id),
                None => return 0,
            }
        } else {
            trimmed
        };

        // Same-name styles are updated in place (first match wins), even when at the style cap.
        if let Some(existing) = self
            .text_styles
            .iter()
            .find(|item| item.name == lookup_name)
        {
            let id = existing.id;
            // Keep a based-on child's inheritance metadata and descendants consistent with this
            // effective-style replacement. Like the old upsert, this does not touch linked frames
            // itself (callers such as Save Current refresh them); a damaged parent reference is
            // detached rather than failing the upsert.
            let based_on = existing.based_on.filter(|parent_id| {
                *parent_id != id
                    && self.text_style_by_id(*parent_id).is_some()
                    && !self.text_style_descends_from(*parent_id, id)
            });
            let _ = self.apply_text_style_update(id, &clean_style, based_on, false);
            return id;
        }

        if self.text_styles.len() >= MAX_TEXT_STYLES {
            return 0;
        }
        let Some(id) = candidate_id else {
            return 0;
        };
        self.text_styles.push(DocumentTextStyle {
            id,
            name: lookup_name,
            style: clean_style,
            based_on: None,
            overrides: TextStyleOverrides::default(),
            next_style_id: None,
        });
        id
    }

    /// True when `candidate_id` is `ancestor_id` or is reachable from it through `based_on`
    /// links. The visited set keeps corrupted/cyclic input from looping forever.
    fn text_style_descends_from(&self, candidate_id: u64, ancestor_id: u64) -> bool {
        let mut cursor = Some(candidate_id);
        let mut seen: HashSet<u64> = HashSet::new();
        while let Some(id) = cursor {
            if id == ancestor_id {
                return true;
            }
            if !seen.insert(id) {
                return false;
            }
            cursor = self.text_style_by_id(id).and_then(|style| style.based_on);
        }
        false
    }

    /// True when `parent_id` is an eligible based-on parent for style `id`: it exists, is not the
    /// style itself, and is not one of its descendants (so no cycle would be created).
    pub fn text_style_can_be_based_on(&self, id: u64, parent_id: u64) -> bool {
        id != parent_id
            && self.text_style_by_id(id).is_some()
            && self.text_style_by_id(parent_id).is_some()
            && !self.text_style_descends_from(parent_id, id)
    }

    /// Eligible based-on parents for style `id` (stored order): every other paragraph style
    /// except `id` itself and its descendants.
    pub fn text_style_base_candidates(&self, id: u64) -> Vec<(u64, String)> {
        if self.text_style_by_id(id).is_none() {
            return Vec::new();
        }
        self.text_styles
            .iter()
            .filter(|candidate| {
                candidate.id != id && self.text_style_can_be_based_on(id, candidate.id)
            })
            .map(|candidate| (candidate.id, candidate.name.clone()))
            .collect()
    }

    /// Every paragraph style in stored order as a `(id, name)` candidate for the **Next style**
    /// chooser. Unlike based-on parents, the style itself is listed (a self-reference such as
    /// Body → Body is allowed). Empty when `id` is not a stored style.
    pub fn text_style_next_style_candidates(&self, id: u64) -> Vec<(u64, String)> {
        if self.text_style_by_id(id).is_none() {
            return Vec::new();
        }
        self.text_styles
            .iter()
            .map(|style| (style.id, style.name.clone()))
            .collect()
    }

    /// IDs of every style that (transitively) has `id` as its `based_on` ancestor, in deterministic
    /// breadth-first order and excluding `id` itself. Cycles in corrupted data are guarded.
    pub fn text_style_descendant_ids(&self, id: u64) -> Vec<u64> {
        let mut descendants = Vec::new();
        let mut visited: HashSet<u64> = HashSet::from([id]);
        let mut queue: Vec<u64> = vec![id];
        let mut cursor = 0usize;
        while cursor < queue.len() {
            let parent_id = queue[cursor];
            cursor += 1;
            let child_ids: Vec<u64> = self
                .text_styles
                .iter()
                .filter(|style| style.based_on == Some(parent_id) && visited.insert(style.id))
                .map(|style| style.id)
                .collect();
            for child_id in child_ids {
                descendants.push(child_id);
                queue.push(child_id);
            }
        }
        descendants
    }

    /// Recompute the effective `style` of every descendant of `root_id` after the root's effective
    /// style changed. Inherited fields copy the parent's new effective value, overridden fields
    /// keep the child's stored effective value. Returns `(all_descendant_ids, changed_ids)` in
    /// deterministic breadth-first order. Cycles are guarded by the visited set.
    fn propagate_text_style_children(&mut self, root_id: u64) -> (Vec<u64>, Vec<u64>) {
        let mut descendants = Vec::new();
        let mut changed = Vec::new();
        let Some(root_style) = self
            .text_style_by_id(root_id)
            .map(|style| style.style.clone())
        else {
            return (descendants, changed);
        };
        let mut queue: Vec<(u64, TextStyle)> = vec![(root_id, root_style)];
        let mut visited: HashSet<u64> = HashSet::from([root_id]);
        let mut cursor = 0usize;
        while cursor < queue.len() {
            let (parent_id, parent_style) = queue[cursor].clone();
            cursor += 1;
            let child_ids: Vec<u64> = self
                .text_styles
                .iter()
                .filter(|style| style.based_on == Some(parent_id) && !visited.contains(&style.id))
                .map(|style| style.id)
                .collect();
            for child_id in child_ids {
                visited.insert(child_id);
                let Some(position) = self
                    .text_styles
                    .iter()
                    .position(|style| style.id == child_id)
                else {
                    continue;
                };
                let child = &self.text_styles[position];
                let new_style = overlay_text_style(&parent_style, &child.overrides, &child.style);
                if new_style != child.style {
                    self.text_styles[position].style = new_style.clone();
                    changed.push(child_id);
                }
                descendants.push(child_id);
                queue.push((child_id, self.text_styles[position].style.clone()));
            }
        }
        (descendants, changed)
    }

    /// Refresh every text frame linked to any id in `style_ids` with that style's effective
    /// definition. Returns `(linked_frames, frames_changed)`; frame-only fields, text, runs and
    /// links are preserved by [`apply_text_style_to_element`].
    fn refresh_text_style_linked_frames(&mut self, style_ids: &[u64]) -> (usize, usize) {
        let mut linked_frames = 0usize;
        let mut frames_changed = 0usize;
        for style_id in style_ids {
            let Some(effective) = self
                .text_style_by_id(*style_id)
                .map(|style| style.style.clone())
            else {
                continue;
            };
            for page in self
                .pages
                .iter_mut()
                .chain(std::iter::once(&mut self.master_page))
            {
                for elem in page.elements.values_mut() {
                    let before_style = match &elem.payload {
                        ElementPayload::TextFrame {
                            paragraph_style_id: Some(linked_id),
                            style,
                            ..
                        } if linked_id == style_id => Some(style.clone()),
                        _ => None,
                    };
                    let Some(before_style) = before_style else {
                        continue;
                    };
                    if apply_text_style_to_element(elem, &effective) {
                        linked_frames += 1;
                        if before_style != effective {
                            frames_changed += 1;
                        }
                    }
                }
            }
        }
        (linked_frames, frames_changed)
    }

    /// Return `base` if no other style uses it, otherwise the first free `"base (n)"` variant.
    ///
    /// Names are never longer than [`MAX_TEXT_STYLE_NAME_CHARS`]; the numeric suffix is kept when
    /// the stem has to be shortened. `exclude_id` lets a rename ignore the style being renamed.
    fn unique_text_style_name(&self, base: &str, exclude_id: Option<u64>) -> String {
        let taken = |name: &str| {
            self.text_styles
                .iter()
                .any(|style| Some(style.id) != exclude_id && style.name == name)
        };
        if !base.is_empty() && !taken(base) {
            return base.to_string();
        }
        let stem = if base.is_empty() { "Text Style" } else { base };
        let mut suffix_no = 2u64;
        loop {
            let suffix = format!(" ({})", suffix_no);
            let keep = MAX_TEXT_STYLE_NAME_CHARS.saturating_sub(suffix.chars().count());
            let mut candidate: String = stem.chars().take(keep).collect();
            let trimmed_len = candidate.trim_end().len();
            candidate.truncate(trimmed_len);
            candidate.push_str(&suffix);
            if !taken(&candidate) {
                return candidate;
            }
            suffix_no = suffix_no.saturating_add(1);
        }
    }

    /// Rename the named paragraph style `id` without changing its ID, definition or frame links.
    ///
    /// The name follows the same rules as [`Self::upsert_text_style`]: surrounding whitespace is
    /// trimmed and names are capped at [`MAX_TEXT_STYLE_NAME_CHARS`]. Unlike upsert, a blank name
    /// is rejected ([`TextStyleManagerError::EmptyName`]) and a name already used by another
    /// style is rejected ([`TextStyleManagerError::NameTaken`]) instead of updating/creating a
    /// style. Renaming to the same normalized name is allowed and changes nothing.
    pub fn rename_text_style(
        &mut self,
        id: u64,
        raw_name: &str,
    ) -> Result<String, TextStyleManagerError> {
        let Some(position) = self.text_styles.iter().position(|style| style.id == id) else {
            return Err(TextStyleManagerError::NotFound);
        };
        let name = normalize_text_style_name(raw_name);
        if name.is_empty() {
            return Err(TextStyleManagerError::EmptyName);
        }
        if self
            .text_styles
            .iter()
            .any(|style| style.id != id && style.name == name)
        {
            return Err(TextStyleManagerError::NameTaken);
        }
        self.text_styles[position].name = name.clone();
        Ok(name)
    }

    /// Replace the definition of the paragraph style `id` with a sanitized copy of `style` and
    /// push the result to every text frame linked to that style and its descendants.
    ///
    /// `style` is the desired **effective** style. For a based-on child, each field is compared
    /// with the parent's effective value: equal fields become inherited (override cleared) and
    /// differing fields become overrides, so setting a field back to the parent value clears the
    /// override. The `based_on` parent itself is not changed. Descendants are re-resolved from
    /// their override masks, and every linked frame of the edited style and its descendants is
    /// refreshed (a changed ancestor therefore updates child and grandchild frames too).
    ///
    /// Only the frame's base `TextStyle` is replaced (via [`apply_text_style_to_element`]); its
    /// text, geometry, columns, padding, inline character runs and paragraph-style link are kept.
    /// `report.linked_frames` counts the linked frames considered for the edited style and its
    /// descendants; `report.frames_changed` counts those whose stored base style actually changed;
    /// `report.definition_changed` is true when any affected style definition changed. A missing ID
    /// returns [`TextStyleManagerError::NotFound`] and changes nothing.
    pub fn update_text_style_definition(
        &mut self,
        id: u64,
        style: &TextStyle,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let current_based_on = self
            .text_style_by_id(id)
            .ok_or(TextStyleManagerError::NotFound)?
            .based_on;
        self.update_text_style_definition_with_based_on(id, style, current_based_on)
    }

    /// Replace the effective definition and based-on parent of style `id` in one operation.
    ///
    /// `style` is the desired effective style and `based_on` the final parent (`None` detaches).
    /// The override mask is derived from the final parent's effective style, so the result always
    /// satisfies `style == overlay(parent_effective, overrides, style)`. Setting a new parent keeps
    /// the current effective look by marking every field that differs from the new parent as an
    /// override; detaching keeps the current effective look and clears the override mask.
    /// Self/descendant (cycle) and missing parents are rejected without changing the document.
    /// Descendants and linked frames are then propagated/refreshed exactly as in
    /// [`Self::update_text_style_definition`], so callers can commit the change as one transaction.
    pub fn update_text_style_definition_with_based_on(
        &mut self,
        id: u64,
        style: &TextStyle,
        based_on: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        self.apply_text_style_update(id, style, based_on, true)
    }

    /// Replace the effective definition, based-on parent and **Next style** reference of style
    /// `id` in one transaction. `next_style_id` must be `None` or name an existing paragraph style
    /// (the style itself is allowed); an unknown target returns
    /// [`TextStyleManagerError::NextStyleNotFound`] without changing the document. A changed next
    /// reference sets `definition_changed` but does not refresh any frame, because Next style is a
    /// style-definition property that is not stored on frames and not inherited through `based_on`.
    /// Everything else follows [`Self::update_text_style_definition_with_based_on`].
    pub fn update_text_style_definition_with_based_on_and_next_style(
        &mut self,
        id: u64,
        style: &TextStyle,
        based_on: Option<u64>,
        next_style_id: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        if let Some(next_id) = next_style_id {
            if self.text_style_by_id(next_id).is_none() {
                return Err(TextStyleManagerError::NextStyleNotFound);
            }
        }
        let previous_next_style_id = self
            .text_style_by_id(id)
            .ok_or(TextStyleManagerError::NotFound)?
            .next_style_id;
        let mut report = self.apply_text_style_update(id, style, based_on, true)?;
        if previous_next_style_id != next_style_id {
            if let Some(stored) = self.text_styles.iter_mut().find(|item| item.id == id) {
                stored.next_style_id = next_style_id;
            }
            report.definition_changed = true;
        }
        Ok(report)
    }

    /// Change only the **Next style** reference of paragraph style `id` (`None` clears it). The
    /// target must be `None` or an existing paragraph style (self is allowed). The style's own
    /// effective `TextStyle`, based-on parent, override mask, descendants and linked frames are
    /// untouched. Returns `definition_changed == false` (a no-op) when the reference is unchanged.
    pub fn set_text_style_next_style(
        &mut self,
        id: u64,
        next_style_id: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some(position) = self.text_styles.iter().position(|item| item.id == id) else {
            return Err(TextStyleManagerError::NotFound);
        };
        if let Some(next_id) = next_style_id {
            if self.text_style_by_id(next_id).is_none() {
                return Err(TextStyleManagerError::NextStyleNotFound);
            }
        }
        if self.text_styles[position].next_style_id == next_style_id {
            return Ok(TextStyleDefinitionUpdate::default());
        }
        self.text_styles[position].next_style_id = next_style_id;
        Ok(TextStyleDefinitionUpdate {
            linked_frames: 0,
            frames_changed: 0,
            definition_changed: true,
        })
    }

    /// Shared implementation for style definition updates. `refresh_linked_frames` is false only
    /// for `upsert_text_style`, which preserves its historical "definition only" side effects while
    /// still re-resolving descendants so inheritance stays consistent.
    fn apply_text_style_update(
        &mut self,
        id: u64,
        style: &TextStyle,
        based_on: Option<u64>,
        refresh_linked_frames: bool,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some(position) = self.text_styles.iter().position(|item| item.id == id) else {
            return Err(TextStyleManagerError::NotFound);
        };
        if let Some(parent_id) = based_on {
            if parent_id == id {
                return Err(TextStyleManagerError::BaseCycle);
            }
            if self.text_style_by_id(parent_id).is_none() {
                return Err(TextStyleManagerError::BaseNotFound);
            }
            if self.text_style_descends_from(parent_id, id) {
                return Err(TextStyleManagerError::BaseCycle);
            }
        }

        let mut clean_style = style.clone();
        clamp_text_style(&mut clean_style);
        let parent_style = based_on
            .and_then(|parent_id| self.text_style_by_id(parent_id))
            .map(|parent| parent.style.clone());
        let overrides = parent_style
            .as_ref()
            .map(|parent| TextStyleOverrides::overrides_from(parent, &clean_style))
            .unwrap_or_default();
        // Inherited fields already equal the parent (the mask says so), so the overlay equals the
        // requested effective style; using the overlay keeps the canonical resolved shape.
        let effective_style = match &parent_style {
            Some(parent) => overlay_text_style(parent, &overrides, &clean_style),
            None => clean_style,
        };
        let before = &self.text_styles[position];
        // Keep the next-style invariant on every definition update as well: a dangling next
        // reference (only possible in corrupted in-memory data) is cleared instead of carried
        // forward. Next style is not inherited, so descendants are not affected.
        let next_style_valid = before
            .next_style_id
            .is_none_or(|next_id| self.text_style_by_id(next_id).is_some());
        let mut definition_changed = before.based_on != based_on
            || before.overrides != overrides
            || before.style != effective_style
            || !next_style_valid;
        let next_style_id = before.next_style_id.filter(|_| next_style_valid);
        self.text_styles[position].style = effective_style;
        self.text_styles[position].based_on = based_on;
        self.text_styles[position].overrides = overrides;
        self.text_styles[position].next_style_id = next_style_id;

        let (descendants, changed_descendants) = self.propagate_text_style_children(id);
        if !changed_descendants.is_empty() {
            definition_changed = true;
        }
        let mut touched = Vec::with_capacity(descendants.len() + 1);
        touched.push(id);
        touched.extend(descendants);
        let (linked_frames, frames_changed) = if refresh_linked_frames {
            self.refresh_text_style_linked_frames(&touched)
        } else {
            (0, 0)
        };
        Ok(TextStyleDefinitionUpdate {
            linked_frames,
            frames_changed,
            definition_changed,
        })
    }

    /// Point paragraph style `id` at a new based-on parent (`None` detaches) while preserving its
    /// current effective look. Fields that match the new parent inherit; differing fields become
    /// overrides. Detaching clears the override mask and leaves a standalone style. Missing parents
    /// and self/descendant cycles are rejected without changing the document.
    pub fn set_text_style_based_on(
        &mut self,
        id: u64,
        based_on: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let current_style = self
            .text_style_by_id(id)
            .ok_or(TextStyleManagerError::NotFound)?
            .style
            .clone();
        self.update_text_style_definition_with_based_on(id, &current_style, based_on)
    }

    /// Duplicate the paragraph style `id` under a unique `"Copy of ..."` name with a new ID.
    ///
    /// Existing frame links are not changed and the duplicate starts with no linked frames. The
    /// 128-style cap and the reserved top ID are respected; failures leave the document unchanged.
    pub fn duplicate_text_style(&mut self, id: u64) -> Result<u64, TextStyleManagerError> {
        let Some(source) = self.text_style_by_id(id) else {
            return Err(TextStyleManagerError::NotFound);
        };
        let source_name = source.name.clone();
        let mut style = source.style.clone();
        // Next style is a style-definition property, not part of the TextStyle snapshot. The copy
        // keeps the source's reference as-is (including a self-reference, which then points at the
        // source style because the duplicate gets a fresh ID). It is not remapped.
        let next_style_id = source.next_style_id;
        if self.text_styles.len() >= MAX_TEXT_STYLES {
            return Err(TextStyleManagerError::StyleLimitReached);
        }
        let max_id = self
            .text_styles
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0);
        let new_id = max_id
            .checked_add(1)
            .filter(|candidate| *candidate < u64::MAX)
            .ok_or(TextStyleManagerError::IdSpaceExhausted)?;
        clamp_text_style(&mut style);
        let base = normalize_text_style_name(&format!("Copy of {}", source_name));
        let new_name = self.unique_text_style_name(&base, None);
        // A duplicate is a standalone style: inherited fields are already resolved in `style`,
        // and clearing based_on/overrides avoids sharing (or cycling with) the source's parent.
        self.text_styles.push(DocumentTextStyle {
            id: new_id,
            name: new_name,
            style,
            based_on: None,
            overrides: TextStyleOverrides::default(),
            next_style_id,
        });
        Ok(new_id)
    }

    /// Report where the paragraph style `id` is linked: frames on normal pages, frames on the
    /// master page, and the number of distinct normal pages carrying at least one linked frame.
    pub fn text_style_usage(&self, id: u64) -> TextStyleUsage {
        let mut usage = TextStyleUsage::default();
        for page in &self.pages {
            let mut page_linked = false;
            for elem in page.elements.values() {
                if matches!(
                    &elem.payload,
                    ElementPayload::TextFrame {
                        paragraph_style_id: Some(linked_id),
                        ..
                    } if *linked_id == id
                ) {
                    usage.page_frames += 1;
                    page_linked = true;
                }
            }
            if page_linked {
                usage.pages += 1;
            }
        }
        for elem in self.master_page.elements.values() {
            if matches!(
                &elem.payload,
                ElementPayload::TextFrame {
                    paragraph_style_id: Some(linked_id),
                    ..
                } if *linked_id == id
            ) {
                usage.master_frames += 1;
            }
        }
        usage
    }

    /// Usage for every named paragraph style in one pass over the document (same counts as
    /// [`Self::text_style_usage`]). The Style Manager uses this to fill its list without scanning
    /// every page once per style.
    pub fn text_style_usages(&self) -> BTreeMap<u64, TextStyleUsage> {
        let mut usages: BTreeMap<u64, TextStyleUsage> = self
            .text_styles
            .iter()
            .map(|style| (style.id, TextStyleUsage::default()))
            .collect();
        for page in &self.pages {
            let mut linked_on_page: BTreeSet<u64> = BTreeSet::new();
            for elem in page.elements.values() {
                if let ElementPayload::TextFrame {
                    paragraph_style_id: Some(id),
                    ..
                } = &elem.payload
                {
                    if let Some(usage) = usages.get_mut(id) {
                        usage.page_frames += 1;
                        linked_on_page.insert(*id);
                    }
                }
            }
            for id in &linked_on_page {
                if let Some(usage) = usages.get_mut(id) {
                    usage.pages += 1;
                }
            }
        }
        for elem in self.master_page.elements.values() {
            if let ElementPayload::TextFrame {
                paragraph_style_id: Some(id),
                ..
            } = &elem.payload
            {
                if let Some(usage) = usages.get_mut(id) {
                    usage.master_frames += 1;
                }
            }
        }
        usages
    }

    /// Delete the named paragraph/text style with `id`. Returns `true` when a style was removed.
    /// Style IDs are never reused (`next_text_style_id` is `max + 1`). Any text frame whose
    /// `paragraph_style_id` pointed at the removed style is unlinked (`None`); its explicit
    /// `TextStyle` is left intact so the frame keeps its formatting.
    ///
    /// Styles based on the removed style are detached: their `based_on` and override mask are
    /// cleared while their effective `style` (already a resolved snapshot) is kept, so children
    /// become standalone styles with the same look. Their own descendants stay attached to them.
    pub fn delete_text_style(&mut self, id: u64) -> bool {
        let Some(pos) = self.text_styles.iter().position(|item| item.id == id) else {
            return false;
        };
        self.text_styles.remove(pos);
        for style in &mut self.text_styles {
            if style.next_style_id == Some(id) {
                style.next_style_id = None;
            }
            if style.based_on == Some(id) {
                style.based_on = None;
                style.overrides = TextStyleOverrides::default();
            }
        }
        for page in self
            .pages
            .iter_mut()
            .chain(std::iter::once(&mut self.master_page))
        {
            for elem in page.elements.values_mut() {
                if let ElementPayload::TextFrame {
                    paragraph_style_id, ..
                } = &mut elem.payload
                {
                    if *paragraph_style_id == Some(id) {
                        *paragraph_style_id = None;
                    }
                }
            }
        }
        true
    }

    /// Insert a new independent paragraph text frame after the story containing `frame_id`, using
    /// the story head's paragraph style's **Next style**.
    ///
    /// * `frame_id` must be a text frame on a normal page. Master-page frames, and stories that
    ///   include a master-page frame, are refused. The story head must be linked to an existing
    ///   paragraph style.
    /// * The new frame is placed below the story's last frame (below its rotated bounding box)
    ///   with [`NEXT_STYLE_PARAGRAPH_GAP_PT`]. Geometry (x/width), columns, gutter, padding,
    ///   vertical alignment, hyphenation, first-line indent, opacity and layer are copied from the
    ///   story's last frame. Rotation is reset to 0, `auto_size` to [`TextAutoSize::Fixed`],
    ///   `artistic` to false and `text_wrap` to the default (None), so the new frame never becomes a
    ///   wrap obstacle that changes the layout of existing text. The frame has empty text, no runs
    ///   and no `flow_prev`/`flow_next` links.
    /// * The new frame's height is [`NEXT_STYLE_PARAGRAPH_HEIGHT_PT`] clamped to the page content
    ///   height. If it does not fit above the bottom margin, one new page is inserted immediately
    ///   after the story's page (the normal page-mutation path: fresh page ID, section list
    ///   normalized) and the frame is placed at the top of that page. At most one page is created.
    /// * A valid `next_style_id` selects the target style; `None` or a dangling reference reuses
    ///   the selected style. The new frame's style snapshot is the target style's stored effective
    ///   [`TextStyle`] and its `paragraph_style_id` is the target style's ID.
    pub fn insert_next_style_paragraph_after_frame(
        &mut self,
        frame_id: ElementId,
    ) -> Result<NextStyleParagraphInsertion, String> {
        // Resolve everything on immutable data first so a refused command never mutates the
        // document (callers can wrap this in one undo snapshot / transaction).
        let (
            head_id,
            last_id,
            last_page_index,
            template,
            selected_style_id,
            target_style_id,
            style_name,
            target_style,
            used_next_style,
        ) = {
            let location = |id: ElementId| -> Option<(Option<usize>, &LayoutElement)> {
                for (idx, page) in self.pages.iter().enumerate() {
                    if let Some(elem) = page.elements.get(&id) {
                        return Some((Some(idx), elem));
                    }
                }
                self.master_page.elements.get(&id).map(|elem| (None, elem))
            };
            let Some((selected_page, selected)) = location(frame_id) else {
                return Err("The selected text frame no longer exists.".to_string());
            };
            if selected_page.is_none() {
                return Err(
                    "Insert Next-Style Paragraph is not available for master-page text frames."
                        .to_string(),
                );
            }
            if !matches!(selected.payload, ElementPayload::TextFrame { .. }) {
                return Err("Insert Next-Style Paragraph requires a text frame.".to_string());
            }

            // Walk backwards to the story head through both normal pages and the master page so a
            // story that crosses the page/master boundary is detected and refused.
            let mut head_id = frame_id;
            let mut seen: HashSet<ElementId> = HashSet::from([head_id]);
            while let Some(ElementPayload::TextFrame {
                flow_prev: Some(prev),
                ..
            }) = location(head_id).map(|(_, elem)| &elem.payload)
            {
                let prev = *prev;
                if !seen.insert(prev) {
                    break;
                }
                let Some((prev_page, prev_elem)) = location(prev) else {
                    break;
                };
                if prev_page.is_none() {
                    return Err(
                        "Insert Next-Style Paragraph is not available for stories that include a master-page text frame."
                            .to_string(),
                    );
                }
                if !matches!(prev_elem.payload, ElementPayload::TextFrame { .. }) {
                    break;
                }
                head_id = prev;
            }

            // Walk forward to the story tail. A master-page frame, a cycle or a non-text frame is
            // refused; a missing continuation target is treated as the end of the story.
            let mut chain: Vec<ElementId> = vec![head_id];
            let mut seen_forward: HashSet<ElementId> = HashSet::from([head_id]);
            let mut cursor = head_id;
            loop {
                let next = match location(cursor).map(|(_, elem)| &elem.payload) {
                    Some(ElementPayload::TextFrame { flow_next, .. }) => *flow_next,
                    _ => None,
                };
                let Some(next) = next else {
                    break;
                };
                if !seen_forward.insert(next) {
                    return Err(
                        "The story's flow links form a cycle; repair or unlink the story first."
                            .to_string(),
                    );
                }
                match location(next) {
                    Some((Some(_), elem))
                        if matches!(elem.payload, ElementPayload::TextFrame { .. }) =>
                    {
                        chain.push(next);
                        cursor = next;
                    }
                    Some((None, _)) => {
                        return Err(
                            "Insert Next-Style Paragraph is not available for stories that include a master-page text frame."
                                .to_string(),
                        );
                    }
                    _ => break,
                }
            }
            let Some(&last_id) = chain.last() else {
                return Err("The story's last text frame could not be resolved.".to_string());
            };
            let Some((Some(last_page_index), last_frame)) = location(last_id) else {
                return Err("The story's last text frame is not on a normal page.".to_string());
            };
            let Some((_, head_frame)) = location(head_id) else {
                return Err("The story head could not be resolved.".to_string());
            };
            let ElementPayload::TextFrame {
                paragraph_style_id, ..
            } = &head_frame.payload
            else {
                return Err("The story head is not a text frame.".to_string());
            };
            let Some(selected_style_id) = *paragraph_style_id else {
                return Err(
                    "The selected frame's story is not linked to a paragraph style; apply a paragraph style first."
                        .to_string(),
                );
            };
            let Some(selected_style) = self.text_style_by_id(selected_style_id) else {
                return Err(
                    "The story's paragraph style no longer exists; apply a paragraph style first."
                        .to_string(),
                );
            };
            let (target_style_id, used_next_style) = match selected_style.next_style_id {
                Some(next_id) if self.text_style_by_id(next_id).is_some() => (next_id, true),
                _ => (selected_style_id, false),
            };
            let Some(target_style) = self.text_style_by_id(target_style_id) else {
                return Err("The target paragraph style no longer exists.".to_string());
            };
            (
                head_id,
                last_id,
                last_page_index,
                last_frame.clone(),
                selected_style_id,
                target_style.id,
                target_style.name.clone(),
                target_style.style.clone(),
                used_next_style,
            )
        };

        let page_dim = self.format.dimensions_pt();
        let content_top = self.margins.top.max(0.0);
        let content_bottom = (page_dim.y - self.margins.bottom).max(content_top);
        let content_height = (content_bottom - content_top).max(1.0);
        let new_height = NEXT_STYLE_PARAGRAPH_HEIGHT_PT.min(content_height);
        let candidate_y = template.rotated_aabb().bottom() + NEXT_STYLE_PARAGRAPH_GAP_PT;
        let created_page = candidate_y + new_height > content_bottom + 0.001_f32;

        let new_page_id = if created_page {
            if self.pages.len() >= MAX_DOCUMENT_PAGES {
                return Err(
                    "Cannot add another page: the document page limit was reached.".to_string(),
                );
            }
            let max_page_id = self.pages.iter().map(|page| page.id).max().unwrap_or(0);
            Some(
                max_page_id
                    .checked_add(1)
                    .filter(|id| *id < u64::MAX)
                    .ok_or_else(|| "Cannot add a page: page ID space is exhausted.".to_string())?,
            )
        } else {
            None
        };

        let max_element_id = self
            .pages
            .iter()
            .chain(std::iter::once(&self.master_page))
            .flat_map(|page| page.elements.keys().copied())
            .max()
            .unwrap_or(0);
        let new_frame_id = self.next_element_id.max(max_element_id.saturating_add(1));
        if new_frame_id == 0 {
            return Err("Cannot add a paragraph frame: element ID space is exhausted.".to_string());
        }
        let Some(next_element_id) = new_frame_id.checked_add(1).filter(|id| *id < u64::MAX) else {
            return Err("Cannot add a paragraph frame: element ID space is exhausted.".to_string());
        };

        // All fallible checks are done; mutate the document now.
        let (target_page_index, y) = if created_page {
            let insert_index = last_page_index + 1;
            let page_id = new_page_id.expect("page ID allocated above");
            self.pages.insert(
                insert_index,
                DocumentPage::new(page_id, format!("Page {}", insert_index + 1)),
            );
            // Keep the stored active page pointing at the same page content.
            if self.active_page_idx >= insert_index {
                self.active_page_idx += 1;
            }
            self.normalize_sections();
            (insert_index, content_top)
        } else {
            (last_page_index, candidate_y)
        };

        let mut new_frame = template;
        new_frame.id = new_frame_id;
        new_frame.name = format!("{} #{}", style_name, new_frame_id);
        new_frame.y = y;
        new_frame.height = new_height;
        new_frame.rotation_deg = 0.0_f32;
        new_frame.locked = false;
        new_frame.visible = true;
        // Reset wrap so the invisible-at-first empty frame cannot change wrapping/layout of other
        // text on the page (Requirement: existing text layout is not changed unless the command is
        // used, and even then only new content is added).
        new_frame.text_wrap = TextWrapSettings::default();
        if let ElementPayload::TextFrame {
            text,
            runs,
            style,
            paragraph_style_id,
            flow_prev,
            flow_next,
            is_overset,
            artistic,
            auto_size,
            ..
        } = &mut new_frame.payload
        {
            text.clear();
            runs.clear();
            *style = target_style;
            *paragraph_style_id = Some(target_style_id);
            *flow_prev = None;
            *flow_next = None;
            *is_overset = false;
            *artistic = false;
            *auto_size = TextAutoSize::Fixed;
        } else {
            unreachable!("the story's last frame was verified as a text frame above");
        }
        self.next_element_id = next_element_id;
        self.pages[target_page_index]
            .elements
            .insert(new_frame_id, new_frame);
        Ok(NextStyleParagraphInsertion {
            new_frame_id,
            previous_last_frame_id: last_id,
            head_frame_id: head_id,
            page_index: target_page_index,
            created_page,
            selected_style_id,
            paragraph_style_id: target_style_id,
            style_name,
            used_next_style,
        })
    }

    /// Look up a named text style by ID (returns the full `DocumentTextStyle`: id, name, style).
    pub fn text_style_by_id(&self, id: u64) -> Option<&DocumentTextStyle> {
        self.text_styles.iter().find(|item| item.id == id)
    }

    /// Next free ID for a character style (`max(ids) + 1`, saturating at `u64::MAX`).
    ///
    /// Returns `u64::MAX` if all IDs are exhausted; `upsert_character_style` detects that and
    /// returns `0` instead of creating a duplicate ID.
    pub fn next_character_style_id(&self) -> u64 {
        let max_id = self
            .character_styles
            .iter()
            .map(|style| style.id)
            .max()
            .unwrap_or(0);
        max_id.saturating_add(1)
    }

    /// Save `overrides` as a named character style and return its ID.
    ///
    /// * The name is trimmed and capped at [`MAX_TEXT_STYLE_NAME_CHARS`] characters. A blank name
    ///   falls back to `"Character Style {id}"` (using the next free ID).
    /// * Same-name styles are updated **in place** (ID preserved) and their ID is returned; this is
    ///   allowed even at the style cap.
    /// * Otherwise a new style with a unique ID is appended; the list is capped at
    ///   [`MAX_CHARACTER_STYLES`] styles and IDs never allocate `u64::MAX`.
    /// * Overrides are cloned and sanitized (finite font size clamped to the supported range,
    ///   non-finite size / blank font family dropped to inherit from the base style).
    ///
    /// Returns `0` (and changes nothing) when the list is full, the ID space is exhausted, or a
    /// new style could not be named.
    pub fn upsert_character_style(
        &mut self,
        name: &str,
        overrides: &CharacterStyleOverrides,
    ) -> u64 {
        let clean_overrides = sanitize_character_overrides(overrides);
        let trimmed = normalize_text_style_name(name);
        let max_id = self
            .character_styles
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0);
        let candidate_id = max_id.checked_add(1).filter(|id| *id < u64::MAX);
        let lookup_name = if trimmed.is_empty() {
            match candidate_id {
                Some(id) => format!("Character Style {}", id),
                None => return 0,
            }
        } else {
            trimmed
        };
        if let Some(existing) = self
            .character_styles
            .iter_mut()
            .find(|item| item.name == lookup_name)
        {
            existing.overrides = clean_overrides;
            return existing.id;
        }
        if self.character_styles.len() >= MAX_CHARACTER_STYLES {
            return 0;
        }
        let Some(id) = candidate_id else {
            return 0;
        };
        self.character_styles.push(DocumentCharacterStyle {
            id,
            name: lookup_name,
            overrides: clean_overrides,
        });
        id
    }

    /// Delete the character style with `id` and strip its ranges from every text frame (those
    /// ranges fall back to the frame's base style). Returns `true` when a style was removed.
    /// Style IDs are never reused (`next_character_style_id` is `max + 1`).
    pub fn delete_character_style(&mut self, id: u64) -> bool {
        let Some(pos) = self.character_styles.iter().position(|item| item.id == id) else {
            return false;
        };
        self.character_styles.remove(pos);
        for page in self
            .pages
            .iter_mut()
            .chain(std::iter::once(&mut self.master_page))
        {
            for elem in page.elements.values_mut() {
                if let ElementPayload::TextFrame { text, runs, .. } = &mut elem.payload {
                    runs.retain(|run| run.style_id != id);
                    *runs = runs_sanitized_for_text(text, runs, &|style_id| {
                        style_id != 0 && style_id != id
                    });
                }
            }
        }
        true
    }

    /// Return `base` if no character style uses it, otherwise the first free `"base (n)"` variant.
    ///
    /// Names are never longer than [`MAX_TEXT_STYLE_NAME_CHARS`]; the numeric suffix is kept when
    /// the stem has to be shortened.
    fn unique_character_style_name(&self, base: &str) -> String {
        let taken = |name: &str| self.character_styles.iter().any(|style| style.name == name);
        if !base.is_empty() && !taken(base) {
            return base.to_string();
        }
        let stem = if base.is_empty() {
            "Character Style"
        } else {
            base
        };
        let mut suffix_no = 2u64;
        loop {
            let suffix = format!(" ({})", suffix_no);
            let keep = MAX_TEXT_STYLE_NAME_CHARS.saturating_sub(suffix.chars().count());
            let mut candidate: String = stem.chars().take(keep).collect();
            let trimmed_len = candidate.trim_end().len();
            candidate.truncate(trimmed_len);
            candidate.push_str(&suffix);
            if !taken(&candidate) {
                return candidate;
            }
            suffix_no = suffix_no.saturating_add(1);
        }
    }

    /// Rename the named character style `id` without changing its ID, overrides or inline runs.
    ///
    /// The name follows the same rules as paragraph style names: surrounding whitespace is trimmed
    /// and names are capped at [`MAX_TEXT_STYLE_NAME_CHARS`]. A blank name is rejected
    /// ([`CharacterStyleManagerError::EmptyName`]) and a name already used by another character
    /// style is rejected ([`CharacterStyleManagerError::NameTaken`]). Renaming to the same
    /// normalized name is allowed and changes nothing. Paragraph style names do not conflict.
    pub fn rename_character_style(
        &mut self,
        id: u64,
        raw_name: &str,
    ) -> Result<String, CharacterStyleManagerError> {
        let Some(position) = self
            .character_styles
            .iter()
            .position(|style| style.id == id)
        else {
            return Err(CharacterStyleManagerError::NotFound);
        };
        let name = normalize_text_style_name(raw_name);
        if name.is_empty() {
            return Err(CharacterStyleManagerError::EmptyName);
        }
        if self
            .character_styles
            .iter()
            .any(|style| style.id != id && style.name == name)
        {
            return Err(CharacterStyleManagerError::NameTaken);
        }
        self.character_styles[position].name = name.clone();
        Ok(name)
    }

    /// Replace the character-style override set of `id` with a sanitized copy of `overrides`.
    ///
    /// Every field is tri-state: `Some` overrides the base style, `None` inherits it, so passing
    /// `None` for a field explicitly clears that override. Unedited fields keep their staged value;
    /// callers that only change some fields should clone the stored set and edit it. Runs reference
    /// the style by ID, so every existing use picks up the new definition without touching frames
    /// or runs. Returns `Ok(true)` when the stored definition changed, `Ok(false)` when it already
    /// matched (a no-op that leaves the document untouched), or [`NotFound`].
    ///
    /// [`NotFound`]: CharacterStyleManagerError::NotFound
    pub fn update_character_style_overrides(
        &mut self,
        id: u64,
        overrides: &CharacterStyleOverrides,
    ) -> Result<bool, CharacterStyleManagerError> {
        let Some(style) = self
            .character_styles
            .iter_mut()
            .find(|style| style.id == id)
        else {
            return Err(CharacterStyleManagerError::NotFound);
        };
        let clean = sanitize_character_overrides(overrides);
        if style.overrides == clean {
            return Ok(false);
        }
        style.overrides = clean;
        Ok(true)
    }

    /// Duplicate the character style `id` under a unique `"Copy of ..."` name with a new ID.
    ///
    /// Overrides are copied (sanitized); existing runs are not relinked and the duplicate starts
    /// unused. The [`MAX_CHARACTER_STYLES`] cap and the reserved top ID are respected; failures
    /// leave the document unchanged.
    pub fn duplicate_character_style(
        &mut self,
        id: u64,
    ) -> Result<u64, CharacterStyleManagerError> {
        let Some(source) = self.character_style_by_id(id) else {
            return Err(CharacterStyleManagerError::NotFound);
        };
        let source_name = source.name.clone();
        let source_overrides = source.overrides.clone();
        if self.character_styles.len() >= MAX_CHARACTER_STYLES {
            return Err(CharacterStyleManagerError::StyleLimitReached);
        }
        let max_id = self
            .character_styles
            .iter()
            .map(|item| item.id)
            .max()
            .unwrap_or(0);
        let new_id = max_id
            .checked_add(1)
            .filter(|candidate| *candidate < u64::MAX)
            .ok_or(CharacterStyleManagerError::IdSpaceExhausted)?;
        let base = normalize_text_style_name(&format!("Copy of {}", source_name));
        let new_name = self.unique_character_style_name(&base);
        self.character_styles.push(DocumentCharacterStyle {
            id: new_id,
            name: new_name,
            overrides: sanitize_character_overrides(&source_overrides),
        });
        Ok(new_id)
    }

    /// Report where the character style `id` is used: valid inline runs, text frames on normal
    /// pages, text frames on the master page, and distinct normal pages. Unknown IDs report no
    /// usage.
    pub fn character_style_usage(&self, id: u64) -> CharacterStyleUsage {
        self.character_style_usages()
            .get(&id)
            .copied()
            .unwrap_or_default()
    }

    /// Usage for every named character style in one pass over the document (same counts as
    /// [`Self::character_style_usage`]). The Character Style Manager uses this to fill its list
    /// without scanning every page once per style.
    pub fn character_style_usages(&self) -> BTreeMap<u64, CharacterStyleUsage> {
        let style_ids: HashSet<u64> = self.character_styles.iter().map(|style| style.id).collect();
        let mut usages: BTreeMap<u64, CharacterStyleUsage> = self
            .character_styles
            .iter()
            .map(|style| (style.id, CharacterStyleUsage::default()))
            .collect();
        for page in &self.pages {
            let mut pages_used: BTreeSet<u64> = BTreeSet::new();
            for elem in page.elements.values() {
                let ElementPayload::TextFrame { text, runs, .. } = &elem.payload else {
                    continue;
                };
                let valid =
                    runs_sanitized_for_text(text, runs, &|style_id| style_ids.contains(&style_id));
                let mut frame_ids: BTreeSet<u64> = BTreeSet::new();
                for run in &valid {
                    if let Some(usage) = usages.get_mut(&run.style_id) {
                        usage.runs += 1;
                        frame_ids.insert(run.style_id);
                    }
                }
                for id in frame_ids {
                    if let Some(usage) = usages.get_mut(&id) {
                        usage.page_frames += 1;
                        pages_used.insert(id);
                    }
                }
            }
            for id in pages_used {
                if let Some(usage) = usages.get_mut(&id) {
                    usage.pages += 1;
                }
            }
        }
        for elem in self.master_page.elements.values() {
            let ElementPayload::TextFrame { text, runs, .. } = &elem.payload else {
                continue;
            };
            let valid =
                runs_sanitized_for_text(text, runs, &|style_id| style_ids.contains(&style_id));
            let mut frame_ids: BTreeSet<u64> = BTreeSet::new();
            for run in &valid {
                if let Some(usage) = usages.get_mut(&run.style_id) {
                    usage.runs += 1;
                    frame_ids.insert(run.style_id);
                }
            }
            for id in frame_ids {
                if let Some(usage) = usages.get_mut(&id) {
                    usage.master_frames += 1;
                }
            }
        }
        usages
    }

    /// Look up a named character style by ID (returns the full `DocumentCharacterStyle`: id, name
    /// and partial overrides).
    pub fn character_style_by_id(&self, id: u64) -> Option<&DocumentCharacterStyle> {
        self.character_styles.iter().find(|item| item.id == id)
    }

    /// Reconcile inline/paragraph style references in `elem` with this document's style lists:
    /// a `paragraph_style_id` that does not name a document text style is dropped, and run ranges
    /// whose character style is missing are removed (falling back to the base style). Run offsets
    /// are snapped to character boundaries and normalized. Call after inserting an element copied
    /// from another document (paste, snippet, custom template fragment) before saving/validating.
    pub fn sanitize_text_style_references_in_element(&self, elem: &mut LayoutElement) {
        let text_style_ids: BTreeSet<u64> = self.text_styles.iter().map(|style| style.id).collect();
        let character_style_ids: BTreeSet<u64> =
            self.character_styles.iter().map(|style| style.id).collect();
        if let ElementPayload::TextFrame {
            text,
            runs,
            paragraph_style_id,
            ..
        } = &mut elem.payload
        {
            if let Some(id) = *paragraph_style_id {
                if !text_style_ids.contains(&id) {
                    *paragraph_style_id = None;
                }
            }
            *runs = runs_sanitized_for_text(text, runs, &|style_id| {
                character_style_ids.contains(&style_id)
            });
        }
    }
}

// ============================================================================
// 4B. CONTENT SERIALIZATION, INTEGRITY REPAIR & SAVE VALIDATION
// ============================================================================

/// Borrowed, content-only view of a document used by [`PublisherDocument::content_json`].
///
/// View/session state (`show_master_items`, `active_page_idx`, `editing_master_page`, `guides`,
/// `unit_system`, `active_layer_id`) is intentionally omitted so panning, layer selection or the
/// master-view toggle never mark a project as modified.
#[derive(Serialize)]
struct DocumentContentJson<'a> {
    schema_version: u32,
    title: &'a str,
    format: &'a PageFormat,
    margins: &'a PageMargins,
    pages: &'a [DocumentPage],
    master_page: &'a DocumentPage,
    next_element_id: ElementId,
    user_guides: &'a [UserGuideLine],
    layers: &'a [DocumentLayer],
    color_scheme: &'a ColorSchemeKind,
    page_numbering: &'a PageNumberingSettings,
    /// Page-numbering sections are content: adding/editing/removing one dirties the document.
    sections: &'a [PageSection],
    print_setup: Option<PrintSetupSettings>,
    element_groups: &'a BTreeMap<ElementId, u64>,
    csv_headers: &'a [String],
    csv_rows: &'a [Vec<String>],
    author: &'a Option<String>,
    /// Named text styles are document content: adding/editing/removing one marks the document dirty.
    text_styles: &'a [DocumentTextStyle],
    /// Named character styles are document content too (see `TextFrame.runs`).
    character_styles: &'a [DocumentCharacterStyle],
}

impl PublisherDocument {
    /// Canonical JSON of the document's persistent content, used as the dirty-tracking baseline.
    ///
    /// `print_setup` is supplied by the caller because the live print settings are held outside
    /// the document; the content view always embeds `Some(*print_setup)` so print-setting edits
    /// count as unsaved changes. No clone of the document is made.
    pub fn content_json(&self, print_setup: &PrintSetupSettings) -> String {
        let content = DocumentContentJson {
            schema_version: self.schema_version,
            title: self.title.as_str(),
            format: &self.format,
            margins: &self.margins,
            pages: &self.pages,
            master_page: &self.master_page,
            next_element_id: self.next_element_id,
            user_guides: &self.user_guides,
            layers: &self.layers,
            color_scheme: &self.color_scheme,
            page_numbering: &self.page_numbering,
            sections: &self.sections,
            print_setup: Some(print_setup.clone()),
            element_groups: &self.element_groups,
            csv_headers: &self.csv_headers,
            csv_rows: &self.csv_rows,
            author: &self.author,
            text_styles: &self.text_styles,
            character_styles: &self.character_styles,
        };
        serde_json::to_string(&content).unwrap_or_default()
    }

    /// Validate every floating-point field and report the first non-finite value with its exact
    /// location. This is called before repair and before saving: `serde_json` would otherwise
    /// serialize NaN/Infinity as `null`, producing a project file that can never be opened again.
    fn check_finite_values(&self, check_text_wrap: bool) -> Result<(), String> {
        if let PageFormat::Custom {
            width_pt,
            height_pt,
        } = self.format
        {
            require_finite(width_pt, "Document page format", "Custom.width_pt")?;
            require_finite(height_pt, "Document page format", "Custom.height_pt")?;
        }
        require_finite(self.margins.top, "Page margins", "top")?;
        require_finite(self.margins.bottom, "Page margins", "bottom")?;
        require_finite(self.margins.inside_left, "Page margins", "inside_left")?;
        require_finite(self.margins.outside_right, "Page margins", "outside_right")?;
        require_finite(self.margins.bleed, "Page margins", "bleed")?;
        require_finite(
            self.guides.column_gutter_pt,
            "Layout guides",
            "column_gutter_pt",
        )?;
        require_finite(
            self.guides.baseline_spacing_pt,
            "Layout guides",
            "baseline_spacing_pt",
        )?;
        require_finite(self.guides.row_gutter_pt, "Layout guides", "row_gutter_pt")?;
        for (idx, guide) in self.user_guides.iter().enumerate() {
            require_finite(
                guide.position_pt,
                &format!("User guide #{}", idx + 1),
                "position_pt",
            )?;
        }
        if let Some(setup) = &self.print_setup {
            if let PageFormat::Custom {
                width_pt,
                height_pt,
            } = setup.target_paper
            {
                require_finite(width_pt, "Print setup target paper", "Custom.width_pt")?;
                require_finite(height_pt, "Print setup target paper", "Custom.height_pt")?;
            }
            require_finite(setup.sheet_margin_top, "Print setup", "sheet_margin_top")?;
            require_finite(
                setup.sheet_margin_bottom,
                "Print setup",
                "sheet_margin_bottom",
            )?;
            require_finite(setup.sheet_margin_left, "Print setup", "sheet_margin_left")?;
            require_finite(
                setup.sheet_margin_right,
                "Print setup",
                "sheet_margin_right",
            )?;
            require_finite(setup.tile_gap_h, "Print setup", "tile_gap_h")?;
            require_finite(setup.tile_gap_v, "Print setup", "tile_gap_v")?;
            require_finite(setup.print_dpi, "Print setup", "print_dpi")?;
            require_finite(setup.booklet_creep_pt, "Print setup", "booklet_creep_pt")?;
            require_finite(
                setup.back_side_offset_x_pt,
                "Print setup",
                "back_side_offset_x_pt",
            )?;
            require_finite(
                setup.back_side_offset_y_pt,
                "Print setup",
                "back_side_offset_y_pt",
            )?;
            for (idx, tile) in setup.mixed_tiles.iter().enumerate() {
                let context = format!("Print setup mixed tile #{}", idx + 1);
                require_finite(tile.width_pt, &context, "width_pt")?;
                require_finite(tile.height_pt, &context, "height_pt")?;
            }
        }
        for (idx, page) in self.pages.iter().enumerate() {
            for (id, elem) in &page.elements {
                let context = format!("Page {} element #{} ('{}')", idx + 1, id, elem.name);
                check_element_finite(elem, &context, check_text_wrap)?;
            }
        }
        for (id, elem) in &self.master_page.elements {
            let context = format!("Master page element #{} ('{}')", id, elem.name);
            check_element_finite(elem, &context, check_text_wrap)?;
        }
        for (idx, text_style) in self.text_styles.iter().enumerate() {
            let context = format!("Text style #{} ('{}')", idx + 1, text_style.name);
            check_text_style_finite(&text_style.style, &context)?;
        }
        for (idx, character_style) in self.character_styles.iter().enumerate() {
            let context = format!("Character style #{} ('{}')", idx + 1, character_style.name);
            if let Some(size) = character_style.overrides.font_size {
                require_finite(size, &context, "overrides.font_size")?;
            }
        }
        Ok(())
    }

    /// `(max existing element ID across pages+master, duplicate element ID count)` over the pages
    /// that survive the page-count cap plus the master. The stored `next_element_id` is not
    /// included: duplicate IDs are reassigned from `max existing + 1` (see repair); `next` is then
    /// recomputed as `max(existing after reassignment, stored next) + 1`.
    fn element_id_stats(&self) -> (u64, usize) {
        let mut seen: HashSet<ElementId> = HashSet::new();
        let mut max_existing = 0u64;
        let mut duplicates = 0usize;
        let pages = self.pages.iter().take(MAX_DOCUMENT_PAGES);
        for page in pages.chain(std::iter::once(&self.master_page)) {
            for &id in page.elements.keys() {
                max_existing = max_existing.max(id);
                if !seen.insert(id) {
                    duplicates += 1;
                }
            }
        }
        (max_existing, duplicates)
    }

    /// `(max page id, duplicate page id count)` over the pages that survive the page-count cap.
    fn page_id_stats(&self) -> (u64, usize) {
        let mut seen: HashSet<u64> = HashSet::new();
        let mut high_water = 0u64;
        let mut duplicates = 0usize;
        for page in self.pages.iter().take(MAX_DOCUMENT_PAGES) {
            high_water = high_water.max(page.id);
            if !seen.insert(page.id) {
                duplicates += 1;
            }
        }
        (high_water, duplicates)
    }

    fn has_unknown_layer_refs(&self) -> bool {
        let valid: BTreeSet<u8> = self.layers.iter().map(|l| l.id).collect();
        if valid.is_empty() {
            return !self.master_page.elements.is_empty()
                || self
                    .pages
                    .iter()
                    .take(MAX_DOCUMENT_PAGES)
                    .any(|page| !page.elements.is_empty());
        }
        self.pages
            .iter()
            .take(MAX_DOCUMENT_PAGES)
            .chain(std::iter::once(&self.master_page))
            .any(|page| {
                page.elements
                    .values()
                    .any(|elem| !valid.contains(&elem.layer_id))
            })
    }

    /// Make sure the layer list is non-empty, has unique IDs and that unknown element layer
    /// references can be mapped to a visible + printable layer.
    fn repair_layers(&mut self) {
        let mut seen_ids: BTreeSet<u8> = BTreeSet::new();
        let mut cleaned: Vec<DocumentLayer> = Vec::with_capacity(self.layers.len());
        for mut layer in std::mem::take(&mut self.layers) {
            if seen_ids.insert(layer.id) {
                if layer.name.trim().is_empty() {
                    layer.name = format!("Layer {}", layer.id);
                }
                cleaned.push(layer);
            }
        }
        self.layers = cleaned;
        if self.layers.is_empty() {
            self.layers.push(DocumentLayer::default());
        }

        // If any element references an unknown layer and there is no visible+printable layer to
        // receive it, add a recovery layer (so the element keeps printing instead of vanishing).
        let has_printable_visible = self.layers.iter().any(|l| l.visible && l.printable);
        if !has_printable_visible && self.has_unknown_layer_refs() {
            if let Some(max_id) = self.layers.iter().map(|l| l.id).max() {
                if max_id < u8::MAX {
                    let id = max_id + 1;
                    self.layers.push(DocumentLayer {
                        id,
                        name: format!("Recovered Layer {}", id),
                        visible: true,
                        locked: false,
                        printable: true,
                        color_tag: [0, 120, 215, 255],
                    });
                } else if let Some(first) = self.layers.first_mut() {
                    // All 256 layer IDs are taken: make the first layer usable instead.
                    first.visible = true;
                    first.printable = true;
                }
            }
        }

        // active_layer_id must point at an existing layer; prefer a printable, visible one.
        if !self.layers.iter().any(|l| l.id == self.active_layer_id) {
            let fallback = self
                .preferred_printable_visible_layer_id()
                .or_else(|| self.layers.first().map(|l| l.id))
                .unwrap_or(1);
            self.active_layer_id = fallback;
        }
    }

    /// First visible + printable layer to receive orphaned elements. Layer 0 is the dedicated
    /// Master Layer, so normal content prefers any other usable layer and only falls back to 0
    /// when it is the only printable/visible layer available.
    fn preferred_printable_visible_layer_id(&self) -> Option<u8> {
        let is_usable = |layer: &DocumentLayer| layer.visible && layer.printable;
        self.layers
            .iter()
            .find(|layer| is_usable(layer) && layer.id != 0)
            .or_else(|| self.layers.iter().find(|layer| is_usable(layer)))
            .map(|layer| layer.id)
    }

    fn repair_elements_in_page(
        page: &mut DocumentPage,
        valid_layers: &BTreeSet<u8>,
        fallback_layer: u8,
        seen_ids: &mut HashSet<ElementId>,
        next_free_id: &mut ElementId,
        reassigned: &mut Vec<(ElementId, ElementId)>,
    ) {
        let old_elements = std::mem::take(&mut page.elements);
        let mut new_elements: BTreeMap<ElementId, LayoutElement> = BTreeMap::new();
        for (key, mut elem) in old_elements {
            // The BTreeMap key is the canonical ID used by selection/editing; make the element
            // agree with it before checking for cross-page duplicates.
            elem.id = key;
            if !valid_layers.contains(&elem.layer_id) {
                elem.layer_id = fallback_layer;
            }
            clamp_element(&mut elem);
            let mut final_key = key;
            if seen_ids.contains(&key) {
                final_key = *next_free_id;
                *next_free_id = (*next_free_id).saturating_add(1);
                elem.id = final_key;
                reassigned.push((key, final_key));
            }
            seen_ids.insert(final_key);
            new_elements.insert(final_key, elem);
        }
        page.elements = new_elements;
    }

    /// Repair page IDs, element IDs, element values, layer references and group membership.
    /// `first_new_element_id` is the first ID available for reassigning duplicate elements.
    /// Returns the next unused element ID (which equals the pre-validated `next_element_id`).
    fn repair_pages_and_elements(
        &mut self,
        first_new_element_id: ElementId,
        page_high_water: u64,
    ) -> ElementId {
        // Pages: never empty, bounded count.
        if self.pages.len() > MAX_DOCUMENT_PAGES {
            self.pages.truncate(MAX_DOCUMENT_PAGES);
        }
        if self.pages.is_empty() {
            let page_id = page_high_water.saturating_add(1);
            self.pages
                .push(DocumentPage::new(page_id, "Page 1".to_string()));
        }

        // Page IDs must be unique; reassign later duplicates from max+1.
        let mut next_page_id = page_high_water.saturating_add(1);
        let mut seen_page_ids: HashSet<u64> = HashSet::new();
        for page in &mut self.pages {
            if !seen_page_ids.insert(page.id) {
                page.id = next_page_id;
                next_page_id = next_page_id.saturating_add(1);
                seen_page_ids.insert(page.id);
            }
        }

        // Element IDs must be unique across every page *and* the master page. A group key is only
        // stale if it did not refer to any element *before* reassignment: a stale key that happens
        // to equal a freshly assigned duplicate ID must not transfer the deleted element's group
        // membership to the duplicate.
        let original_element_ids: HashSet<ElementId> = self
            .pages
            .iter()
            .chain(std::iter::once(&self.master_page))
            .flat_map(|page| page.elements.keys().copied())
            .collect();
        let valid_layers: BTreeSet<u8> = self.layers.iter().map(|l| l.id).collect();
        let fallback_layer = self
            .preferred_printable_visible_layer_id()
            .or_else(|| self.layers.first().map(|l| l.id))
            .unwrap_or(1);
        let mut seen_element_ids: HashSet<ElementId> = HashSet::new();
        let mut reassigned: Vec<(ElementId, ElementId)> = Vec::new();
        let mut next_free_id = first_new_element_id;
        for page in &mut self.pages {
            Self::repair_elements_in_page(
                page,
                &valid_layers,
                fallback_layer,
                &mut seen_element_ids,
                &mut next_free_id,
                &mut reassigned,
            );
        }
        Self::repair_elements_in_page(
            &mut self.master_page,
            &valid_layers,
            fallback_layer,
            &mut seen_element_ids,
            &mut next_free_id,
            &mut reassigned,
        );

        // Rebuild group membership: keep entries for original surviving IDs, carry reassigned
        // duplicates over to their new IDs, drop stale entries, then renumber group IDs
        // deterministically to 1..=n (small and overflow-safe for app-side `max + 1` allocation).
        let old_groups = std::mem::take(&mut self.element_groups);
        let mut new_groups: BTreeMap<ElementId, u64> = BTreeMap::new();
        for (&id, &gid) in &old_groups {
            if original_element_ids.contains(&id) && seen_element_ids.contains(&id) {
                new_groups.insert(id, gid);
            }
        }
        for &(old_id, new_id) in &reassigned {
            if original_element_ids.contains(&old_id) {
                if let Some(&gid) = old_groups.get(&old_id) {
                    if seen_element_ids.contains(&new_id) {
                        new_groups.insert(new_id, gid);
                    }
                }
            }
        }
        let mut gid_remap: BTreeMap<u64, u64> = BTreeMap::new();
        let mut next_gid: u64 = 1;
        for gid in new_groups.values() {
            if !gid_remap.contains_key(gid) {
                gid_remap.insert(*gid, next_gid);
                next_gid += 1;
            }
        }
        for gid in new_groups.values_mut() {
            if let Some(mapped) = gid_remap.get(gid) {
                *gid = *mapped;
            }
        }
        self.element_groups = new_groups;
        next_free_id
    }

    /// Normalize named text styles: cap the list at [`MAX_TEXT_STYLES`], keep the first valid
    /// positive ID of each style and reassign duplicate/zero IDs from `max_valid_id + 1`, trim and
    /// cap names (with a `"Text Style {id}"` fallback for blank names), and clamp style values.
    ///
    /// Based-on inheritance is then sanitized: a `based_on` that is missing, points at itself, or
    /// participates in a cycle is cleared (a cycle is broken by detaching its highest-ID member,
    /// deterministically) together with the override mask, while the style's current effective
    /// `style` snapshot is kept. Standalone styles always clear stray override bits. Finally each
    /// attached style's effective `style` is re-resolved from its parent and override mask, so
    /// grandchildren follow changes through the chain. ID-space overflow is validated by
    /// `repair_loaded_document` before this runs.
    fn repair_text_styles(&mut self, max_valid_id: u64) {
        if self.text_styles.len() > MAX_TEXT_STYLES {
            self.text_styles.truncate(MAX_TEXT_STYLES);
        }
        let mut seen: HashSet<u64> = HashSet::new();
        let mut next_id = max_valid_id.saturating_add(1);
        for text_style in &mut self.text_styles {
            if text_style.id == 0 || !seen.insert(text_style.id) {
                text_style.id = next_id;
                next_id = next_id.saturating_add(1);
                seen.insert(text_style.id);
            }
        }
        for text_style in &mut self.text_styles {
            text_style.name = normalize_text_style_name(&text_style.name);
            if text_style.name.is_empty() {
                text_style.name = format!("Text Style {}", text_style.id);
            }
            clamp_text_style(&mut text_style.style);
        }
        let valid_ids: HashSet<u64> = self.text_styles.iter().map(|style| style.id).collect();
        for style in &mut self.text_styles {
            if style
                .next_style_id
                .is_some_and(|next_id| !valid_ids.contains(&next_id))
            {
                style.next_style_id = None;
            }
            match style.based_on {
                Some(parent_id) if parent_id != style.id && valid_ids.contains(&parent_id) => {}
                _ => {
                    style.based_on = None;
                    style.overrides = TextStyleOverrides::default();
                }
            }
            if style.based_on.is_none() {
                style.overrides = TextStyleOverrides::default();
            }
        }
        // Break one cycle per iteration (highest-ID member detached); bounded by the style count.
        while let Some(cycle) = find_text_style_cycle(&self.text_styles) {
            let Some(break_id) = cycle.into_iter().max() else {
                break;
            };
            if let Some(style) = self
                .text_styles
                .iter_mut()
                .find(|style| style.id == break_id)
            {
                style.based_on = None;
                style.overrides = TextStyleOverrides::default();
            } else {
                break;
            }
        }
        resolve_text_style_effective_values(&mut self.text_styles);
    }

    /// Normalize named character styles: cap the list at [`MAX_CHARACTER_STYLES`], keep the first
    /// valid positive ID of each style and reassign duplicate/zero IDs from `max_valid_id + 1`,
    /// trim/cap names (with a `"Character Style {id}"` fallback for blank names), and sanitize
    /// overrides. ID-space overflow is validated by `repair_loaded_document` before this runs.
    fn repair_character_styles(&mut self, max_valid_id: u64) {
        if self.character_styles.len() > MAX_CHARACTER_STYLES {
            self.character_styles.truncate(MAX_CHARACTER_STYLES);
        }
        let mut seen: HashSet<u64> = HashSet::new();
        let mut next_id = max_valid_id.saturating_add(1);
        for style in &mut self.character_styles {
            if style.id == 0 || !seen.insert(style.id) {
                style.id = next_id;
                next_id = next_id.saturating_add(1);
                seen.insert(style.id);
            }
        }
        for style in &mut self.character_styles {
            style.name = normalize_text_style_name(&style.name);
            if style.name.is_empty() {
                style.name = format!("Character Style {}", style.id);
            }
            style.overrides = sanitize_character_overrides(&style.overrides);
        }
    }

    /// Sanitize paragraph-style links and inline runs against the repaired style lists *before*
    /// element clamping normalizes runs. Clamping does not know which character-style ids exist, so
    /// resolving overlaps there first could let a missing style hide valid ranges (e.g. a bad run
    /// covering a good one would win and then be dropped).
    fn repair_text_story_references(&mut self) {
        let text_style_ids: HashSet<u64> = self.text_styles.iter().map(|style| style.id).collect();
        let character_style_ids: HashSet<u64> =
            self.character_styles.iter().map(|style| style.id).collect();
        for page in self
            .pages
            .iter_mut()
            .chain(std::iter::once(&mut self.master_page))
        {
            for elem in page.elements.values_mut() {
                if let ElementPayload::TextFrame {
                    text,
                    runs,
                    paragraph_style_id,
                    ..
                } = &mut elem.payload
                {
                    if let Some(style_id) = *paragraph_style_id {
                        if !text_style_ids.contains(&style_id) {
                            *paragraph_style_id = None;
                        }
                    }
                    *runs = runs_sanitized_for_text(text, runs, &|style_id| {
                        character_style_ids.contains(&style_id)
                    });
                }
            }
        }
    }

    /// Repair paragraph-style links, inline character runs and threaded flow chains on every page
    /// and on the master page.
    ///
    /// * a `paragraph_style_id` that does not name a document text style is cleared;
    /// * run ranges are snapped to character boundaries and normalized; ranges whose character
    ///   style is missing are dropped;
    /// * flow links are allowed between text frames on normal pages (including different pages)
    ///   and between master-page text frames, but never between a master-page frame and a normal
    ///   page frame. Links that are dangling, cross the master/normal boundary, target a non-text
    ///   element, are self-links or are not mutually consistent are cleared; cycles are broken by
    ///   clearing the outgoing link of the highest-ID frame in the cycle;
    /// * continuation frames (any frame that still has `flow_prev`) have their text and runs
    ///   cleared: the story head owns the text.
    fn repair_text_story(&mut self) {
        let text_style_ids: HashSet<u64> = self.text_styles.iter().map(|style| style.id).collect();
        let character_style_ids: HashSet<u64> =
            self.character_styles.iter().map(|style| style.id).collect();
        // Flow chains are global: links may span normal pages, so links, cycles and continuation
        // text are repaired in one pass over all pages plus the master page.
        repair_flow_links(&mut self.pages, &mut self.master_page);
        for page in &mut self.pages {
            repair_text_story_text_in_page(page, &text_style_ids, &character_style_ids);
        }
        repair_text_story_text_in_page(
            &mut self.master_page,
            &text_style_ids,
            &character_style_ids,
        );
    }

    /// Repair a freshly deserialized document so the rest of the app can trust it.
    ///
    /// Non-finite floats are rejected (never silently written back as `null`); everything else is
    /// clamped, de-duplicated or regenerated. Text-wrap distances are the one exception: negative
    /// or non-finite values are sanitized to finite, non-negative points instead of rejecting the
    /// project. Returns `Err` only for other non-finite values or `u64` ID exhaustion, and
    /// performs all such checks before mutating anything.
    pub fn repair_loaded_document(&mut self) -> Result<(), String> {
        // 1. Reject non-finite numbers up front.
        self.check_finite_values(false)?;

        // 2. Validate every u64 increment up front so a repair can never fail halfway through.
        //    Duplicate element IDs are reassigned from `max existing + 1`; the new next_element_id
        //    is `max(existing IDs after reassignment, stored next) + 1`.
        let (max_existing_element_id, duplicate_elements) = self.element_id_stats();
        let first_new_element_id = max_existing_element_id.checked_add(1).ok_or_else(|| {
            "Cannot repair document: element ID space is exhausted (u64 overflow).".to_string()
        })?;
        let max_element_id_after = max_existing_element_id
            .checked_add(duplicate_elements as u64)
            .ok_or_else(|| {
                "Cannot repair document: element ID space is exhausted (u64 overflow).".to_string()
            })?;
        let next_element_id_after = max_element_id_after
            .max(self.next_element_id)
            .checked_add(1)
            .ok_or_else(|| {
                "Cannot repair document: element ID space is exhausted (u64 overflow).".to_string()
            })?;

        let (page_high_water, duplicate_pages) = self.page_id_stats();
        // Reserve room for reassigned duplicate page IDs plus at least one future page ID (the app
        // allocates new pages with `max(page ids) + 1`; a page ID at/near u64::MAX would make that
        // overflow, so treat it as ID-space exhaustion here).
        let page_ids_to_reserve = if self.pages.is_empty() {
            1
        } else {
            duplicate_pages.saturating_add(1)
        };
        page_high_water
            .checked_add(page_ids_to_reserve as u64)
            .ok_or_else(|| {
                "Cannot repair document: page ID space is exhausted (u64 overflow).".to_string()
            })?;

        // 2b. Named text styles: keep the first valid positive ID of each style, reassign duplicate
        //     and zero IDs from max_valid + 1, and reserve room for one future ID (upsert allocates
        //     max + 1). The list is capped at MAX_TEXT_STYLES; repair drops excess entries.
        let kept_style_count = self.text_styles.len().min(MAX_TEXT_STYLES);
        let mut seen_text_style_ids: HashSet<u64> = HashSet::new();
        let mut max_text_style_id = 0u64;
        let mut text_style_ids_to_reassign = 0usize;
        for text_style in self.text_styles.iter().take(kept_style_count) {
            if text_style.id != 0 && seen_text_style_ids.insert(text_style.id) {
                max_text_style_id = max_text_style_id.max(text_style.id);
            } else {
                text_style_ids_to_reassign += 1;
            }
        }
        let text_style_ids_to_reserve = if kept_style_count == 0 {
            0
        } else {
            text_style_ids_to_reassign.saturating_add(1)
        };
        max_text_style_id
            .checked_add(text_style_ids_to_reserve as u64)
            .ok_or_else(|| {
                "Cannot repair document: text style ID space is exhausted (u64 overflow)."
                    .to_string()
            })?;

        // 2c. Named character styles: same policy as text styles (unique positive IDs, reserve one
        //     future ID, list capped at MAX_CHARACTER_STYLES).
        let kept_character_style_count = self.character_styles.len().min(MAX_CHARACTER_STYLES);
        let mut seen_character_style_ids: HashSet<u64> = HashSet::new();
        let mut max_character_style_id = 0u64;
        let mut character_style_ids_to_reassign = 0usize;
        for character_style in self
            .character_styles
            .iter()
            .take(kept_character_style_count)
        {
            if character_style.id != 0 && seen_character_style_ids.insert(character_style.id) {
                max_character_style_id = max_character_style_id.max(character_style.id);
            } else {
                character_style_ids_to_reassign += 1;
            }
        }
        let character_style_ids_to_reserve = if kept_character_style_count == 0 {
            0
        } else {
            character_style_ids_to_reassign.saturating_add(1)
        };
        max_character_style_id
            .checked_add(character_style_ids_to_reserve as u64)
            .ok_or_else(|| {
                "Cannot repair document: character style ID space is exhausted (u64 overflow)."
                    .to_string()
            })?;

        // 3. Document-level settings.
        if self.schema_version < CURRENT_SCHEMA_VERSION {
            self.schema_version = CURRENT_SCHEMA_VERSION;
        }
        self.format = clamp_page_format(self.format);
        self.margins.top = clamp_num(self.margins.top, 0.0, MAX_PAGE_MARGIN_PT);
        self.margins.bottom = clamp_num(self.margins.bottom, 0.0, MAX_PAGE_MARGIN_PT);
        self.margins.inside_left = clamp_num(self.margins.inside_left, 0.0, MAX_PAGE_MARGIN_PT);
        self.margins.outside_right = clamp_num(self.margins.outside_right, 0.0, MAX_PAGE_MARGIN_PT);
        self.margins.bleed = clamp_num(self.margins.bleed, 0.0, MAX_BLEED_PT);
        self.page_numbering.start_number = self
            .page_numbering
            .start_number
            .clamp(1, MAX_PAGE_START_NUMBER);
        self.guides.columns_count = self.guides.columns_count.clamp(1, MAX_GUIDE_COUNT);
        self.guides.row_guides_count = self.guides.row_guides_count.clamp(1, MAX_GUIDE_COUNT);
        self.guides.column_gutter_pt =
            clamp_num(self.guides.column_gutter_pt, 0.0, MAX_GUIDE_GUTTER_PT);
        self.guides.row_gutter_pt = clamp_num(self.guides.row_gutter_pt, 0.0, MAX_GUIDE_GUTTER_PT);
        self.guides.baseline_spacing_pt = clamp_num(
            self.guides.baseline_spacing_pt,
            MIN_BASELINE_SPACING_PT,
            MAX_BASELINE_SPACING_PT,
        );
        if self.user_guides.len() > MAX_USER_GUIDES {
            self.user_guides.truncate(MAX_USER_GUIDES);
        }
        for guide in &mut self.user_guides {
            guide.position_pt = clamp_num(
                guide.position_pt,
                -MAX_ELEMENT_COORD_PT,
                MAX_ELEMENT_COORD_PT,
            );
        }

        // 4. Layers, styles, pages, elements, groups, text stories and ID spaces.
        self.repair_layers();
        self.repair_text_styles(max_text_style_id);
        self.repair_character_styles(max_character_style_id);
        self.repair_text_story_references();
        let repaired_next_element_id =
            self.repair_pages_and_elements(first_new_element_id, page_high_water);
        debug_assert_eq!(repaired_next_element_id, max_element_id_after + 1);
        self.next_element_id = next_element_id_after;
        // Sections may only reference pages that still exist after page truncation/ID repair.
        // Structural repair (drop stale starts, de-duplicate, sort, anchor the first section on
        // page 1, clamp start numbers) runs after pages are final.
        self.normalize_sections();
        let max_page_idx = self.pages.len().saturating_sub(1);
        self.active_page_idx = self.active_page_idx.min(max_page_idx);
        self.repair_text_story();

        // 5. Embedded print setup (a snapshot of the live settings when the file was saved).
        let doc_dim = self.format.dimensions_pt();
        if let Some(setup) = self.print_setup.as_mut() {
            setup.target_paper = clamp_page_format(setup.target_paper);
            setup.manual_cols = setup.manual_cols.clamp(1, MAX_MANUAL_GRID);
            setup.manual_rows = setup.manual_rows.clamp(1, MAX_MANUAL_GRID);
            setup.sheet_margin_top = clamp_num(setup.sheet_margin_top, 0.0, MAX_SHEET_MARGIN_PT);
            setup.sheet_margin_bottom =
                clamp_num(setup.sheet_margin_bottom, 0.0, MAX_SHEET_MARGIN_PT);
            setup.sheet_margin_left = clamp_num(setup.sheet_margin_left, 0.0, MAX_SHEET_MARGIN_PT);
            setup.sheet_margin_right =
                clamp_num(setup.sheet_margin_right, 0.0, MAX_SHEET_MARGIN_PT);
            setup.tile_gap_h = clamp_num(setup.tile_gap_h, 0.0, MAX_TILE_GAP_PT);
            setup.tile_gap_v = clamp_num(setup.tile_gap_v, 0.0, MAX_TILE_GAP_PT);
            setup.cutting_bleed_pt = clamp_num(setup.cutting_bleed_pt, 0.0, MAX_CUTTING_BLEED_PT);
            setup.print_job_copies = setup.print_job_copies.clamp(1, MAX_PRINT_JOB_COPIES);
            setup.copies_count = setup.copies_count.clamp(1, MAX_COPIES_COUNT);
            setup.source_page_idx = setup.source_page_idx.min(max_page_idx);
            setup.mixed_tiles.truncate(MAX_MIXED_TILE_SPECS);
            for tile in &mut setup.mixed_tiles {
                tile.source_page_idx = tile.source_page_idx.min(max_page_idx);
                tile.width_pt = clamp_num(tile.width_pt, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT);
                tile.height_pt = clamp_num(tile.height_pt, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT);
                tile.copies = tile.copies.clamp(1, MAX_MIXED_TILE_COPIES);
            }
            if setup.layout_mode == PrintLayoutMode::MixedTiles {
                if setup.mixed_tiles.is_empty() {
                    setup.mixed_tiles.push(MixedTileSpec {
                        source_page_idx: 0,
                        width_pt: clamp_num(doc_dim.x, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT),
                        height_pt: clamp_num(doc_dim.y, MIN_MIXED_TILE_PT, MAX_MIXED_TILE_PT),
                        copies: 1,
                        fill: false,
                    });
                }
                // Mixed-size layout uses Windows raster output in this release.
                setup.pdf_vector = false;
                setup.pdf_tagged = false;
                setup.pdf_anchor_bookmarks = false;
            }
            if !setup.mixed_passport_autocrop_migrated {
                for tile in &mut setup.mixed_tiles {
                    if is_passport_tile_size(tile.width_pt, tile.height_pt) {
                        tile.fill = true;
                    }
                }
                setup.mixed_passport_autocrop_migrated = true;
            }
            setup.start_row = setup.start_row.clamp(1, MAX_START_ROW_COL);
            setup.start_col = setup.start_col.clamp(1, MAX_START_ROW_COL);
            setup.print_dpi = clamp_num(setup.print_dpi, MIN_PRINT_DPI, MAX_PRINT_DPI);
            setup.booklet_creep_pt = clamp_num(setup.booklet_creep_pt, 0.0, MAX_BOOKLET_CREEP_PT);
            setup.back_side_offset_x_pt = clamp_num(
                setup.back_side_offset_x_pt,
                -MAX_BACK_SIDE_OFFSET_PT,
                MAX_BACK_SIDE_OFFSET_PT,
            );
            setup.back_side_offset_y_pt = clamp_num(
                setup.back_side_offset_y_pt,
                -MAX_BACK_SIDE_OFFSET_PT,
                MAX_BACK_SIDE_OFFSET_PT,
            );
            setup.page_range_text = sanitize_page_range_text(&setup.page_range_text);
        }

        crate::lut::register_luts(&self.luts);
        Ok(())
    }

    /// Non-mutating sanity check to run immediately before writing a project file.
    ///
    /// Rejects non-finite values plus the structural invariants that `repair_loaded_document`
    /// guarantees, so a save can never write a file that repair would have to alter or that would
    /// come back with lost content (duplicate IDs, mismatched table cells, stale groups, ...).
    pub fn validate_for_save(&self) -> Result<(), String> {
        self.check_finite_values(true)?;

        if self.schema_version > CURRENT_SCHEMA_VERSION {
            return Err(format!(
                "Document schema version {} is newer than this build supports ({}); refusing to overwrite it.",
                self.schema_version, CURRENT_SCHEMA_VERSION
            ));
        }
        if self.pages.is_empty() {
            return Err("Document has no pages; refusing to save an empty document.".to_string());
        }
        if self.pages.len() > MAX_DOCUMENT_PAGES {
            return Err(format!(
                "Document has {} pages; the maximum supported is {}.",
                self.pages.len(),
                MAX_DOCUMENT_PAGES
            ));
        }
        if self.active_page_idx >= self.pages.len() {
            return Err(format!(
                "active_page_idx {} is out of range for {} page(s).",
                self.active_page_idx,
                self.pages.len()
            ));
        }
        if self.page_numbering.start_number == 0
            || self.page_numbering.start_number > MAX_PAGE_START_NUMBER
        {
            return Err(format!(
                "Page numbering start_number {} is outside the supported range 1..={}.",
                self.page_numbering.start_number, MAX_PAGE_START_NUMBER
            ));
        }

        let mut page_ids: HashSet<u64> = HashSet::new();
        for (idx, page) in self.pages.iter().enumerate() {
            if !page_ids.insert(page.id) {
                return Err(format!("Duplicate page ID {} (page {}).", page.id, idx + 1));
            }
        }

        // Page-numbering sections: starts must be existing, unique page IDs stored in strictly
        // increasing page order, with the first section anchored on page 1 (the invariant
        // `repair_loaded_document`/`normalize_sections` produce). Start numbers use the same
        // bounds as the document-wide page numbering.
        if !self.sections.is_empty() {
            let page_index: BTreeMap<u64, usize> = self
                .pages
                .iter()
                .enumerate()
                .map(|(idx, page)| (page.id, idx))
                .collect();
            let mut seen_section_starts: HashSet<u64> = HashSet::new();
            let mut previous_start: Option<usize> = None;
            let mut first_start: Option<usize> = None;
            for (idx, section) in self.sections.iter().enumerate() {
                let Some(&start_idx) = page_index.get(&section.start_page_id) else {
                    return Err(format!(
                        "Section {} starts on page ID {}, which does not exist.",
                        idx + 1,
                        section.start_page_id
                    ));
                };
                if !seen_section_starts.insert(section.start_page_id) {
                    return Err(format!(
                        "Duplicate section start on Page {} (page ID {}).",
                        start_idx + 1,
                        section.start_page_id
                    ));
                }
                if let Some(previous) = previous_start {
                    if start_idx <= previous {
                        return Err("Page sections are not sorted in page order.".to_string());
                    }
                }
                if first_start.is_none() {
                    first_start = Some(start_idx);
                }
                previous_start = Some(start_idx);
                if section.page_numbering.start_number == 0
                    || section.page_numbering.start_number > MAX_PAGE_START_NUMBER
                {
                    return Err(format!(
                        "Section {} page numbering start_number {} is outside the supported range 1..={}.",
                        idx + 1,
                        section.page_numbering.start_number,
                        MAX_PAGE_START_NUMBER
                    ));
                }
            }
            if first_start != Some(0) {
                return Err("The first page-numbering section must start on Page 1.".to_string());
            }
        }

        if self.layers.is_empty() {
            return Err("Document has no layers.".to_string());
        }
        let mut layer_ids: HashSet<u8> = HashSet::new();
        for layer in &self.layers {
            if !layer_ids.insert(layer.id) {
                return Err(format!("Duplicate layer ID {}.", layer.id));
            }
        }
        if !layer_ids.contains(&self.active_layer_id) {
            return Err(format!(
                "active_layer_id {} does not exist in the layer list.",
                self.active_layer_id
            ));
        }

        let mut element_ids: HashSet<ElementId> = HashSet::new();
        let mut max_element_id: ElementId = 0;
        for (idx, page) in self.pages.iter().enumerate() {
            let label = format!("Page {}", idx + 1);
            Self::validate_page_elements(page, &label, &mut element_ids, &mut max_element_id)?;
        }
        Self::validate_page_elements(
            &self.master_page,
            "Master page",
            &mut element_ids,
            &mut max_element_id,
        )?;
        if self.next_element_id <= max_element_id {
            return Err(format!(
                "next_element_id {} must be greater than the largest element ID ({}).",
                self.next_element_id, max_element_id
            ));
        }

        for (&eid, &gid) in &self.element_groups {
            if !element_ids.contains(&eid) {
                return Err(format!(
                    "element_groups references missing element ID {}.",
                    eid
                ));
            }
            if gid == u64::MAX {
                return Err(format!(
                    "element_groups has reserved group ID u64::MAX for element {}.",
                    eid
                ));
            }
        }

        // Named text styles: bounded list, positive unique IDs, trimmed non-empty names within the
        // length cap. Style float fields are covered by check_finite_values above.
        if self.text_styles.len() > MAX_TEXT_STYLES {
            return Err(format!(
                "Document has {} named text styles; the maximum is {}.",
                self.text_styles.len(),
                MAX_TEXT_STYLES
            ));
        }
        let mut text_style_ids: HashSet<u64> = HashSet::new();
        let mut max_text_style_id = 0u64;
        for (idx, text_style) in self.text_styles.iter().enumerate() {
            let context = format!("Text style #{} ('{}')", idx + 1, text_style.name);
            if text_style.id == 0 {
                return Err(format!(
                    "{}: id 0 is reserved; text styles need a positive id.",
                    context
                ));
            }
            if !text_style_ids.insert(text_style.id) {
                return Err(format!(
                    "{}: duplicate text style ID {}.",
                    context, text_style.id
                ));
            }
            max_text_style_id = max_text_style_id.max(text_style.id);
            if text_style.name.is_empty() || text_style.name.trim() != text_style.name {
                return Err(format!("{}: name must be non-empty and trimmed.", context));
            }
            if text_style.name.chars().count() > MAX_TEXT_STYLE_NAME_CHARS {
                return Err(format!(
                    "{}: name is longer than {} characters.",
                    context, MAX_TEXT_STYLE_NAME_CHARS
                ));
            }
        }
        if max_text_style_id == u64::MAX {
            // `repair_loaded_document` reserves one future style ID; a style at u64::MAX could not
            // be reopened, so refuse to save it.
            return Err(
                "Text style ID space is exhausted (u64 overflow); cannot allocate another style ID."
                    .to_string(),
            );
        }
        // Based-on inheritance must already be in the canonical shape repair produces: valid
        // acyclic references, no override bits on standalone styles, and an effective snapshot
        // equal to the parent/override overlay (so reopening/saving never silently changes it).
        for (idx, text_style) in self.text_styles.iter().enumerate() {
            let context = format!("Text style #{} ('{}')", idx + 1, text_style.name);
            if let Some(next_id) = text_style.next_style_id {
                if !text_style_ids.contains(&next_id) {
                    return Err(format!(
                        "{}: next_style_id references missing text style ID {}.",
                        context, next_id
                    ));
                }
            }
            match text_style.based_on {
                Some(parent_id) => {
                    if parent_id == text_style.id {
                        return Err(format!(
                            "{}: based_on must not reference the style itself.",
                            context
                        ));
                    }
                    if !text_style_ids.contains(&parent_id) {
                        return Err(format!(
                            "{}: based_on references missing text style ID {}.",
                            context, parent_id
                        ));
                    }
                    let mut cursor = Some(parent_id);
                    let mut seen: HashSet<u64> = HashSet::new();
                    while let Some(ancestor_id) = cursor {
                        if ancestor_id == text_style.id {
                            return Err(format!(
                                "{}: based_on creates a paragraph style inheritance cycle.",
                                context
                            ));
                        }
                        if !seen.insert(ancestor_id) {
                            return Err(format!(
                                "{}: based_on chain contains a paragraph style inheritance cycle.",
                                context
                            ));
                        }
                        cursor = self
                            .text_style_by_id(ancestor_id)
                            .and_then(|ancestor| ancestor.based_on);
                    }
                    let Some(parent) = self.text_style_by_id(parent_id) else {
                        continue;
                    };
                    let expected =
                        overlay_text_style(&parent.style, &text_style.overrides, &text_style.style);
                    if expected != text_style.style {
                        return Err(format!(
                            "{}: effective style does not match its based_on parent and overrides.",
                            context
                        ));
                    }
                }
                None => {
                    if text_style.overrides != TextStyleOverrides::default() {
                        return Err(format!(
                            "{}: standalone styles must not store override flags.",
                            context
                        ));
                    }
                }
            }
        }

        // Named character styles: bounded list, positive unique IDs, trimmed names, sanitized
        // overrides (font size finite/in range; font family trimmed and non-empty when present).
        if self.character_styles.len() > MAX_CHARACTER_STYLES {
            return Err(format!(
                "Document has {} named character styles; the maximum is {}.",
                self.character_styles.len(),
                MAX_CHARACTER_STYLES
            ));
        }
        let mut character_style_ids: HashSet<u64> = HashSet::new();
        let mut max_character_style_id = 0u64;
        for (idx, character_style) in self.character_styles.iter().enumerate() {
            let context = format!("Character style #{} ('{}')", idx + 1, character_style.name);
            if character_style.id == 0 {
                return Err(format!(
                    "{}: id 0 is reserved; character styles need a positive id.",
                    context
                ));
            }
            if !character_style_ids.insert(character_style.id) {
                return Err(format!(
                    "{}: duplicate character style ID {}.",
                    context, character_style.id
                ));
            }
            max_character_style_id = max_character_style_id.max(character_style.id);
            if character_style.name.is_empty()
                || character_style.name.trim() != character_style.name
            {
                return Err(format!("{}: name must be non-empty and trimmed.", context));
            }
            if character_style.name.chars().count() > MAX_TEXT_STYLE_NAME_CHARS {
                return Err(format!(
                    "{}: name is longer than {} characters.",
                    context, MAX_TEXT_STYLE_NAME_CHARS
                ));
            }
            validate_character_overrides(&character_style.overrides, &context)?;
        }
        if max_character_style_id == u64::MAX {
            return Err(
                "Character style ID space is exhausted (u64 overflow); cannot allocate another style ID."
                    .to_string(),
            );
        }

        // Text stories: paragraph-style links, run style references, and threaded flow chains
        // (normal pages may link across pages, master frames only to master frames, mutually
        // consistent, acyclic, continuation frames empty). Run range structure was already
        // validated per element by `validate_element_payload`.
        validate_text_story_in_document(self, &text_style_ids, &character_style_ids)?;

        Ok(())
    }

    fn validate_page_elements(
        page: &DocumentPage,
        label: &str,
        element_ids: &mut HashSet<ElementId>,
        max_element_id: &mut ElementId,
    ) -> Result<(), String> {
        for (&key, elem) in &page.elements {
            let context = format!("{} element #{} ('{}')", label, key, elem.name);
            if key != elem.id {
                return Err(format!(
                    "{}: map key does not match element.id ({}).",
                    context, elem.id
                ));
            }
            if !element_ids.insert(key) {
                return Err(format!(
                    "{}: duplicate element ID {} across pages/master.",
                    context, key
                ));
            }
            *max_element_id = (*max_element_id).max(key);
            validate_element_payload(elem, &context)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Free helpers for finite checks and value clamping (used by repair/validation).
// ---------------------------------------------------------------------------

fn require_finite(value: f32, context: &str, field: &str) -> Result<(), String> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(format!(
            "{}: {} is not a finite number (NaN or Infinity).",
            context, field
        ))
    }
}

fn check_shadow_finite(shadow: &ShadowEffect, context: &str, prefix: &str) -> Result<(), String> {
    require_finite(shadow.offset_x, context, &format!("{}offset_x", prefix))?;
    require_finite(shadow.offset_y, context, &format!("{}offset_y", prefix))?;
    require_finite(shadow.blur, context, &format!("{}blur", prefix))?;
    Ok(())
}

fn check_fill_finite(fill: &FillStyle, context: &str) -> Result<(), String> {
    if let FillStyle::LinearGradient { angle_deg, .. } = fill {
        require_finite(*angle_deg, context, "gradient angle_deg")?;
    }
    Ok(())
}

/// Finite checks for a reusable [`TextStyle`] (shared by text frames and named styles).
fn check_text_style_finite(style: &TextStyle, context: &str) -> Result<(), String> {
    require_finite(style.font_size, context, "text font_size")?;
    require_finite(style.line_height_factor, context, "text line_height_factor")?;
    require_finite(style.tracking_pt, context, "text tracking_pt")?;
    require_finite(style.word_spacing_pt, context, "text word_spacing_pt")?;
    require_finite(style.baseline_shift_pt, context, "text baseline_shift_pt")?;
    require_finite(style.space_after_pt, context, "text space_after_pt")?;
    require_finite(style.space_before_pt, context, "text space_before_pt")?;
    require_finite(style.outline_width, context, "text outline_width")?;
    check_shadow_finite(&style.shadow, context, "text shadow ")?;
    Ok(())
}

/// Validate that a character-style override set is already sanitized (what repair produces).
fn validate_character_overrides(
    overrides: &CharacterStyleOverrides,
    context: &str,
) -> Result<(), String> {
    if let Some(family) = &overrides.font_family {
        if family.is_empty() || family.trim() != family {
            return Err(format!(
                "{}: font_family override must be non-empty and trimmed.",
                context
            ));
        }
    }
    if let Some(size) = overrides.font_size {
        if !size.is_finite() || !(MIN_FONT_SIZE_PT..=MAX_FONT_SIZE_PT).contains(&size) {
            return Err(format!(
                "{}: font_size override {} is outside {}..={} pt.",
                context, size, MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT
            ));
        }
    }
    if let Some(scale) = overrides.font_scale {
        if !scale.is_finite() || !(0.1_f32..=10.0_f32).contains(&scale) {
            return Err(format!(
                "{}: font_scale override {} is outside 0.1..=10.0.",
                context, scale
            ));
        }
    }
    if let Some(tracking) = overrides.tracking_pt {
        if !tracking.is_finite() || !(-20.0_f32..=100.0_f32).contains(&tracking) {
            return Err(format!(
                "{}: tracking_pt override {} is outside -20..=100 pt.",
                context, tracking
            ));
        }
    }
    if let Some(spacing) = overrides.word_spacing_pt {
        if !spacing.is_finite() || !(-20.0_f32..=100.0_f32).contains(&spacing) {
            return Err(format!(
                "{}: word_spacing_pt override {} is outside -20..=100 pt.",
                context, spacing
            ));
        }
    }
    if let Some(shift) = overrides.baseline_shift_pt {
        if !shift.is_finite() || !(-200.0_f32..=200.0_f32).contains(&shift) {
            return Err(format!(
                "{}: baseline_shift_pt override {} is outside -200..=200 pt.",
                context, shift
            ));
        }
    }
    Ok(())
}

/// Containers considered when repairing flow links across the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RepairContainer {
    Page(usize),
    Master,
}

impl RepairContainer {
    fn compatible(self, other: Self) -> bool {
        matches!(
            (self, other),
            (RepairContainer::Master, RepairContainer::Master)
                | (RepairContainer::Page(_), RepairContainer::Page(_))
        )
    }
}

/// Repair flow links across all pages and the master page.
///
/// * links may join text frames on normal pages across pages, or master-page text frames with
///   other master-page text frames; master/normal pairs are rejected;
/// * links must reference an existing text frame, not self-link and be mutually consistent;
/// * cycles are broken by clearing the outgoing link of the highest-ID frame in each cycle;
/// * frames that still have `flow_prev` are continuations: their text, runs and overset flags are
///   cleared (the head owns the story content).
fn repair_flow_links(pages: &mut [DocumentPage], master: &mut DocumentPage) {
    // Snapshot flow links of every text frame (BTreeMap order is deterministic).
    let mut links: BTreeMap<ElementId, (RepairContainer, Option<ElementId>, Option<ElementId>)> =
        BTreeMap::new();
    for (idx, page) in pages.iter().enumerate() {
        for (&id, elem) in &page.elements {
            if let ElementPayload::TextFrame {
                flow_prev,
                flow_next,
                ..
            } = &elem.payload
            {
                links.insert(id, (RepairContainer::Page(idx), *flow_prev, *flow_next));
            }
        }
    }
    for (&id, elem) in &master.elements {
        if let ElementPayload::TextFrame {
            flow_prev,
            flow_next,
            ..
        } = &elem.payload
        {
            links.insert(id, (RepairContainer::Master, *flow_prev, *flow_next));
        }
    }
    // Keep only mutually consistent links between two existing text frames in compatible
    // containers.
    let mut kept_prev: BTreeMap<ElementId, ElementId> = BTreeMap::new();
    let mut kept_next: BTreeMap<ElementId, ElementId> = BTreeMap::new();
    for (&id, &(container, prev, next)) in &links {
        if let Some(prev_id) = prev {
            if prev_id != id {
                if let Some(&(prev_container, _, prev_next)) = links.get(&prev_id) {
                    if container.compatible(prev_container) && prev_next == Some(id) {
                        kept_prev.insert(id, prev_id);
                    }
                }
            }
        }
        if let Some(next_id) = next {
            if next_id != id {
                if let Some(&(next_container, next_prev, _)) = links.get(&next_id) {
                    if container.compatible(next_container) && next_prev == Some(id) {
                        kept_next.insert(id, next_id);
                    }
                }
            }
        }
    }
    // Break cycles: walk each chain; when a node repeats within the current walk, remove the
    // outgoing link of the highest-ID frame in the cycle (and the matching incoming link).
    let mut visited: HashSet<ElementId> = HashSet::new();
    for &start in links.keys() {
        if visited.contains(&start) {
            continue;
        }
        let mut path: Vec<ElementId> = Vec::new();
        let mut positions: std::collections::HashMap<ElementId, usize> =
            std::collections::HashMap::new();
        let mut cursor = Some(start);
        let mut cycle: Option<Vec<ElementId>> = None;
        while let Some(id) = cursor {
            if let Some(&pos) = positions.get(&id) {
                cycle = Some(path[pos..].to_vec());
                break;
            }
            if visited.contains(&id) {
                break;
            }
            positions.insert(id, path.len());
            path.push(id);
            cursor = kept_next.get(&id).copied();
        }
        for id in &path {
            visited.insert(*id);
        }
        if let Some(cycle) = cycle {
            if let Some(&break_from) = cycle.iter().max() {
                if let Some(target) = kept_next.remove(&break_from) {
                    kept_prev.remove(&target);
                }
            }
        }
    }
    // Apply links; clear text/runs of continuation frames (any frame that still has flow_prev).
    let apply = |page: &mut DocumentPage| {
        for (&id, elem) in page.elements.iter_mut() {
            if let ElementPayload::TextFrame {
                text,
                runs,
                is_overset,
                flow_prev,
                flow_next,
                ..
            } = &mut elem.payload
            {
                *flow_prev = kept_prev.get(&id).copied();
                *flow_next = kept_next.get(&id).copied();
                if flow_prev.is_some() {
                    text.clear();
                    runs.clear();
                    *is_overset = false;
                }
            }
        }
    };
    for page in pages.iter_mut() {
        apply(page);
    }
    apply(master);
}

/// Repair paragraph-style links and inline runs within one page (or the master page). Flow links
/// and continuation text are handled document-wide by `repair_flow_links` first.
///
/// * `paragraph_style_id` is cleared if it does not name a document text style;
/// * runs are snapped to character boundaries and normalized; ranges whose character style is
///   missing (or id 0 / empty / out of range) are dropped.
fn repair_text_story_text_in_page(
    page: &mut DocumentPage,
    text_style_ids: &HashSet<u64>,
    character_style_ids: &HashSet<u64>,
) {
    for elem in page.elements.values_mut() {
        if let ElementPayload::TextFrame {
            text,
            runs,
            paragraph_style_id,
            ..
        } = &mut elem.payload
        {
            if let Some(style_id) = *paragraph_style_id {
                if !text_style_ids.contains(&style_id) {
                    *paragraph_style_id = None;
                }
            }
            *runs = runs_sanitized_for_text(text, runs, &|style_id| {
                character_style_ids.contains(&style_id)
            });
        }
    }
}

/// Validate paragraph-style links, run style references, flow link consistency and cycles across
/// all pages and the master page. Run range structure is validated per element beforehand.
fn validate_text_story_in_document(
    doc: &PublisherDocument,
    text_style_ids: &HashSet<u64>,
    character_style_ids: &HashSet<u64>,
) -> Result<(), String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum StoryPlace {
        Page(usize),
        Master,
    }
    struct FrameCheck<'a> {
        place: StoryPlace,
        context: String,
        flow_prev: Option<ElementId>,
        flow_next: Option<ElementId>,
        text: &'a str,
        runs: &'a [TextStyleRun],
        paragraph_style_id: Option<u64>,
    }
    let mut frames: BTreeMap<ElementId, FrameCheck<'_>> = BTreeMap::new();
    for (idx, page) in doc.pages.iter().enumerate() {
        for (&id, elem) in &page.elements {
            if let ElementPayload::TextFrame {
                text,
                runs,
                paragraph_style_id,
                flow_prev,
                flow_next,
                ..
            } = &elem.payload
            {
                frames.insert(
                    id,
                    FrameCheck {
                        place: StoryPlace::Page(idx),
                        context: format!("Page {} text frame #{} ('{}')", idx + 1, id, elem.name),
                        flow_prev: *flow_prev,
                        flow_next: *flow_next,
                        text,
                        runs,
                        paragraph_style_id: *paragraph_style_id,
                    },
                );
            }
        }
    }
    for (&id, elem) in &doc.master_page.elements {
        if let ElementPayload::TextFrame {
            text,
            runs,
            paragraph_style_id,
            flow_prev,
            flow_next,
            ..
        } = &elem.payload
        {
            frames.insert(
                id,
                FrameCheck {
                    place: StoryPlace::Master,
                    context: format!("Master page text frame #{} ('{}')", id, elem.name),
                    flow_prev: *flow_prev,
                    flow_next: *flow_next,
                    text,
                    runs,
                    paragraph_style_id: *paragraph_style_id,
                },
            );
        }
    }
    let place_label = |place: StoryPlace| match place {
        StoryPlace::Page(idx) => format!("Page {}", idx + 1),
        StoryPlace::Master => "Master page".to_string(),
    };
    let compatible = |a: StoryPlace, b: StoryPlace| {
        matches!(
            (a, b),
            (StoryPlace::Master, StoryPlace::Master) | (StoryPlace::Page(_), StoryPlace::Page(_))
        )
    };
    for (&id, frame) in &frames {
        let context = &frame.context;
        if let Some(style_id) = frame.paragraph_style_id {
            if !text_style_ids.contains(&style_id) {
                return Err(format!(
                    "{}: paragraph_style_id {} does not reference a document text style.",
                    context, style_id
                ));
            }
        }
        for (idx, run) in frame.runs.iter().enumerate() {
            if !character_style_ids.contains(&run.style_id) {
                return Err(format!(
                    "{}: run {} references missing character style {}.",
                    context,
                    idx + 1,
                    run.style_id
                ));
            }
        }
        if let Some(prev_id) = frame.flow_prev {
            if prev_id == id {
                return Err(format!("{}: flow_prev links to itself.", context));
            }
            let Some(prev) = frames.get(&prev_id) else {
                return Err(format!(
                    "{}: flow_prev {} does not reference a text frame (flow links may join text frames on normal pages, or master-page text frames with other master-page text frames).",
                    context, prev_id
                ));
            };
            if !compatible(frame.place, prev.place) {
                return Err(format!(
                    "{}: flow_prev {} is on the {}; flow links cannot cross between the master page and a normal page.",
                    context,
                    prev_id,
                    place_label(prev.place)
                ));
            }
            if prev.flow_next != Some(id) {
                return Err(format!(
                    "{}: flow_prev {} is not mutually consistent (its flow_next is {:?}).",
                    context, prev_id, prev.flow_next
                ));
            }
        }
        if let Some(next_id) = frame.flow_next {
            if next_id == id {
                return Err(format!("{}: flow_next links to itself.", context));
            }
            let Some(next) = frames.get(&next_id) else {
                return Err(format!(
                    "{}: flow_next {} does not reference a text frame (flow links may join text frames on normal pages, or master-page text frames with other master-page text frames).",
                    context, next_id
                ));
            };
            if !compatible(frame.place, next.place) {
                return Err(format!(
                    "{}: flow_next {} is on the {}; flow links cannot cross between the master page and a normal page.",
                    context,
                    next_id,
                    place_label(next.place)
                ));
            }
            if next.flow_prev != Some(id) {
                return Err(format!(
                    "{}: flow_next {} is not mutually consistent (its flow_prev is {:?}).",
                    context, next_id, next.flow_prev
                ));
            }
        }
    }
    // Cycle detection: validated mutually-consistent links form disjoint paths or cycles.
    let mut visited: HashSet<ElementId> = HashSet::new();
    for &start in frames.keys() {
        if visited.contains(&start) {
            continue;
        }
        let mut path: Vec<ElementId> = Vec::new();
        let mut on_path: HashSet<ElementId> = HashSet::new();
        let mut cursor = Some(start);
        while let Some(id) = cursor {
            if on_path.contains(&id) {
                let label = frames
                    .get(&start)
                    .map(|frame| place_label(frame.place))
                    .unwrap_or_default();
                return Err(format!(
                    "{}: text flow chain starting at text frame #{} forms a cycle.",
                    label, start
                ));
            }
            if visited.contains(&id) {
                break;
            }
            on_path.insert(id);
            path.push(id);
            cursor = frames.get(&id).and_then(|frame| frame.flow_next);
        }
        for id in path {
            visited.insert(id);
        }
    }
    // Continuation frames never own text: the story head holds the content. Checked after link
    // consistency and cycle detection so a cyclic continuation chain reports the cycle first.
    for frame in frames.values() {
        if frame.flow_prev.is_some() && (!frame.text.is_empty() || !frame.runs.is_empty()) {
            return Err(format!(
                "{}: continuation frame (flow_prev {:?}) must have empty text and runs.",
                frame.context, frame.flow_prev
            ));
        }
    }
    Ok(())
}

fn check_element_finite(
    elem: &LayoutElement,
    context: &str,
    check_text_wrap: bool,
) -> Result<(), String> {
    require_finite(elem.x, context, "x")?;
    require_finite(elem.y, context, "y")?;
    require_finite(elem.width, context, "width")?;
    require_finite(elem.height, context, "height")?;
    require_finite(elem.rotation_deg, context, "rotation_deg")?;
    require_finite(elem.opacity, context, "opacity")?;
    if let Some(path) = &elem.vector_path {
        for (index, node) in path.nodes.iter().enumerate() {
            require_finite(node.x, context, &format!("vector_path.nodes[{}].x", index))?;
            require_finite(node.y, context, &format!("vector_path.nodes[{}].y", index))?;
        }
    }
    if check_text_wrap {
        require_finite(elem.text_wrap.top_pt, context, "text_wrap.top_pt")?;
        require_finite(elem.text_wrap.bottom_pt, context, "text_wrap.bottom_pt")?;
        require_finite(elem.text_wrap.left_pt, context, "text_wrap.left_pt")?;
        require_finite(elem.text_wrap.right_pt, context, "text_wrap.right_pt")?;
    }
    match &elem.payload {
        ElementPayload::TextFrame {
            style,
            column_gutter_pt,
            padding_pt,
            first_line_indent_pt,
            text_path,
            ..
        } => {
            check_text_style_finite(style, context)?;
            require_finite(*column_gutter_pt, context, "column_gutter_pt")?;
            require_finite(*first_line_indent_pt, context, "first_line_indent_pt")?;
            if let Some(path) = text_path {
                require_finite(path.start_angle_deg, context, "text_path.start_angle_deg")?;
                require_finite(path.sweep_angle_deg, context, "text_path.sweep_angle_deg")?;
                require_finite(
                    path.baseline_offset_pt,
                    context,
                    "text_path.baseline_offset_pt",
                )?;
                require_finite(path.tracking_pt, context, "text_path.tracking_pt")?;
            }
            for (idx, pad) in padding_pt.iter().enumerate() {
                require_finite(*pad, context, &format!("padding_pt[{}]", idx))?;
            }
        }
        ElementPayload::Shape {
            kind,
            fill,
            stroke,
            shadow,
        } => {
            if let ShapeKind::Rectangle { corner_radius }
            | ShapeKind::RoundedRect { corner_radius } = kind
            {
                require_finite(*corner_radius, context, "corner_radius")?;
            }
            check_fill_finite(fill, context)?;
            require_finite(stroke.width, context, "stroke width")?;
            check_shadow_finite(shadow, context, "shadow ")?;
        }
        ElementPayload::Table {
            col_widths,
            row_heights,
            cell_padding_pt,
            border_width,
            ..
        } => {
            for (idx, width) in col_widths.iter().enumerate() {
                require_finite(*width, context, &format!("col_widths[{}]", idx))?;
            }
            for (idx, height) in row_heights.iter().enumerate() {
                require_finite(*height, context, &format!("row_heights[{}]", idx))?;
            }
            require_finite(*cell_padding_pt, context, "cell_padding_pt")?;
            require_finite(*border_width, context, "border_width")?;
        }
        ElementPayload::PictureFrame {
            fill,
            stroke,
            corner_radius,
            shadow,
            crop,
            adjustments,
            ..
        } => {
            check_fill_finite(fill, context)?;
            require_finite(stroke.width, context, "stroke width")?;
            require_finite(*corner_radius, context, "corner_radius")?;
            check_shadow_finite(shadow, context, "shadow ")?;
            require_finite(crop.left, context, "crop.left")?;
            require_finite(crop.right, context, "crop.right")?;
            require_finite(crop.top, context, "crop.top")?;
            require_finite(crop.bottom, context, "crop.bottom")?;
            if !adjustments.is_finite() {
                return Err(format!(
                    "{}: image adjustments contain non-finite values.",
                    context
                ));
            }
        }
    }
    Ok(())
}

fn clamp_shadow(shadow: &mut ShadowEffect) {
    shadow.offset_x = clamp_num(shadow.offset_x, -MAX_SHADOW_OFFSET_PT, MAX_SHADOW_OFFSET_PT);
    shadow.offset_y = clamp_num(shadow.offset_y, -MAX_SHADOW_OFFSET_PT, MAX_SHADOW_OFFSET_PT);
    shadow.blur = clamp_num(shadow.blur, 0.0, MAX_SHADOW_BLUR_PT);
}

fn clamp_fill(fill: &mut FillStyle) {
    if let FillStyle::LinearGradient { angle_deg, .. } = fill {
        *angle_deg = clamp_num(*angle_deg, -MAX_GRADIENT_ANGLE_DEG, MAX_GRADIENT_ANGLE_DEG);
    }
}

fn clamp_stroke(stroke: &mut StrokeStyle) {
    stroke.width = clamp_num(stroke.width, 0.0, MAX_STROKE_WIDTH_PT);
}

fn clamp_text_style(style: &mut TextStyle) {
    style.font_size = clamp_num(style.font_size, MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT);
    style.line_height_factor = clamp_num(
        style.line_height_factor,
        MIN_LINE_HEIGHT_FACTOR,
        MAX_LINE_HEIGHT_FACTOR,
    );
    style.tracking_pt = clamp_num(style.tracking_pt, -20.0_f32, 100.0_f32);
    style.word_spacing_pt = clamp_num(style.word_spacing_pt, -20.0_f32, 100.0_f32);
    style.baseline_shift_pt = clamp_num(style.baseline_shift_pt, -200.0_f32, 200.0_f32);
    style.space_after_pt = clamp_num(style.space_after_pt, 0.0, MAX_TEXT_PARAGRAPH_SPACE_PT);
    style.space_before_pt = clamp_num(style.space_before_pt, 0.0, MAX_TEXT_PARAGRAPH_SPACE_PT);
    style.outline_width = clamp_num(style.outline_width, 0.0, MAX_OUTLINE_WIDTH_PT);
    clamp_shadow(&mut style.shadow);
    if style.font_family.trim().is_empty() {
        style.font_family = "Segoe UI".to_string();
    }
}

/// Return the IDs of the first `based_on` cycle found in stored order, or `None` when the graph is
/// acyclic. Missing references and self-links are ignored here (the caller clears them first).
fn find_text_style_cycle(styles: &[DocumentTextStyle]) -> Option<Vec<u64>> {
    for start in styles {
        let mut path: Vec<u64> = Vec::new();
        let mut positions: BTreeMap<u64, usize> = BTreeMap::new();
        let mut cursor = Some(start.id);
        while let Some(id) = cursor {
            if let Some(&position) = positions.get(&id) {
                return Some(path[position..].to_vec());
            }
            positions.insert(id, path.len());
            path.push(id);
            cursor = styles
                .iter()
                .find(|style| style.id == id)
                .and_then(|style| style.based_on);
        }
    }
    None
}

/// Re-resolve every attached style's effective `style` snapshot from its parent's effective value
/// and its override mask. The caller guarantees references exist and the graph is acyclic; the
/// chain walk still guards against malformed input, and standalone styles keep their own snapshot.
fn resolve_text_style_effective_values(styles: &mut [DocumentTextStyle]) {
    let mut resolved: BTreeMap<u64, TextStyle> = BTreeMap::new();
    for index in 0..styles.len() {
        let start_id = styles[index].id;
        if resolved.contains_key(&start_id) {
            continue;
        }
        let mut chain: Vec<usize> = vec![index];
        while let Some(parent_id) = styles[*chain.last().unwrap()].based_on {
            if resolved.contains_key(&parent_id) {
                break;
            }
            let Some(parent_index) = styles.iter().position(|style| style.id == parent_id) else {
                break;
            };
            // Defensive: repair already broke cycles, and this stops a corrupted input from looping.
            if chain.contains(&parent_index) {
                break;
            }
            chain.push(parent_index);
        }
        for &chain_index in chain.iter().rev() {
            let style = &styles[chain_index];
            let effective = match style
                .based_on
                .and_then(|parent_id| resolved.get(&parent_id).cloned())
            {
                Some(parent_effective) => {
                    overlay_text_style(&parent_effective, &style.overrides, &style.style)
                }
                None => style.style.clone(),
            };
            resolved.insert(style.id, effective);
        }
    }
    for style in styles {
        if let Some(effective) = resolved.get(&style.id) {
            style.style = effective.clone();
        }
    }
}

/// Trim and cap a text-style name. Returns `""` for blank names so callers apply their fallback.
fn normalize_text_style_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut capped: String = trimmed.chars().take(MAX_TEXT_STYLE_NAME_CHARS).collect();
    let end = capped.trim_end().len();
    capped.truncate(end);
    capped
}

/// Sanitize a character-style override set: trim and drop an empty font family, clamp a finite
/// font size into `MIN_FONT_SIZE_PT..=MAX_FONT_SIZE_PT`, and drop a non-finite font size (so it
/// inherits from the base style instead of poisoning it). Colours and boolean flags are valid as-is.
fn sanitize_character_overrides(overrides: &CharacterStyleOverrides) -> CharacterStyleOverrides {
    let font_family = overrides
        .font_family
        .as_deref()
        .map(str::trim)
        .filter(|family| !family.is_empty())
        .map(str::to_string);
    let font_size = overrides.font_size.and_then(|size| {
        if size.is_finite() {
            Some(size.clamp(MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT))
        } else {
            None
        }
    });
    let font_scale = overrides.font_scale.and_then(|scale| {
        if scale.is_finite() {
            Some(scale.clamp(0.1_f32, 10.0_f32))
        } else {
            None
        }
    });
    let tracking_pt = overrides.tracking_pt.and_then(|tracking| {
        if tracking.is_finite() {
            Some(tracking.clamp(-20.0_f32, 100.0_f32))
        } else {
            None
        }
    });
    let word_spacing_pt = overrides.word_spacing_pt.and_then(|spacing| {
        if spacing.is_finite() {
            Some(spacing.clamp(-20.0_f32, 100.0_f32))
        } else {
            None
        }
    });
    let baseline_shift_pt = overrides.baseline_shift_pt.and_then(|shift| {
        if shift.is_finite() {
            Some(shift.clamp(-200.0_f32, 200.0_f32))
        } else {
            None
        }
    });
    CharacterStyleOverrides {
        font_family,
        font_size,
        font_scale,
        tracking_pt,
        word_spacing_pt,
        baseline_shift_pt,
        color: overrides.color,
        bold: overrides.bold,
        italic: overrides.italic,
        underline: overrides.underline,
        strikethrough: overrides.strikethrough,
    }
}

/// Resolve a character style on top of a base text style.
///
/// Every `Some` override replaces the matching field of `base`; `None` fields inherit from `base`.
/// Paragraph-level fields not present in [`CharacterStyleOverrides`] (alignment, line height,
/// outline, shadow, auto-shrink, and everything else) always come from `base`. Both the overrides
/// and the result are sanitized: a non-finite override size is ignored, sizes are clamped to the
/// supported range, a blank font family falls back to `"Segoe UI"`, and non-finite base floats are
/// clamped like everywhere else in the model.
pub fn resolve_character_style(base: &TextStyle, overrides: &CharacterStyleOverrides) -> TextStyle {
    let mut resolved = base.clone();
    clamp_text_style(&mut resolved);
    let clean = sanitize_character_overrides(overrides);
    if let Some(family) = clean.font_family {
        resolved.font_family = family;
    }
    if let Some(size) = clean.font_size {
        resolved.font_size = size;
    }
    if let Some(scale) = clean.font_scale {
        resolved.font_size = (resolved.font_size * scale).clamp(MIN_FONT_SIZE_PT, MAX_FONT_SIZE_PT);
    }
    if let Some(tracking) = clean.tracking_pt {
        resolved.tracking_pt = tracking;
    }
    if let Some(spacing) = clean.word_spacing_pt {
        resolved.word_spacing_pt = spacing;
    }
    if let Some(shift) = clean.baseline_shift_pt {
        resolved.baseline_shift_pt = shift;
    }
    if let Some(color) = clean.color {
        resolved.color = color;
    }
    if let Some(bold) = clean.bold {
        resolved.bold = bold;
    }
    if let Some(italic) = clean.italic {
        resolved.italic = italic;
    }
    if let Some(underline) = clean.underline {
        resolved.underline = underline;
    }
    if let Some(strikethrough) = clean.strikethrough {
        resolved.strikethrough = strikethrough;
    }
    clamp_text_style(&mut resolved);
    resolved
}

/// Largest character boundary in `text` at or before `index` (clamped to `text.len()`).
fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut idx = index.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Merge touching (or overlapping) runs that carry the same style id. Input must be sorted by
/// start. Empty runs and style id `0` are dropped.
fn merge_adjacent_runs(sorted: Vec<TextStyleRun>) -> Vec<TextStyleRun> {
    let mut merged: Vec<TextStyleRun> = Vec::with_capacity(sorted.len());
    for run in sorted {
        if run.start >= run.end || run.style_id == 0 {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if last.style_id == run.style_id && last.end >= run.start {
                last.end = last.end.max(run.end);
                continue;
            }
        }
        merged.push(run);
    }
    merged
}

/// Normalize character runs against a field of `text_len` bytes.
///
/// * style id `0` and ids for which `style_exists(id)` is `false` are dropped;
/// * offsets are clipped to `0..=text_len` and empty/reversed runs are dropped (callers that have
///   the text should snap to character boundaries first; [`runs_sanitized_for_text`] does that);
/// * runs are processed in input order and overlapping runs are resolved **last-wins**: the
///   overlapping part of earlier runs is trimmed or split;
/// * the result is sorted, non-overlapping, and touching runs with the same style id are merged.
///
/// This function only knows `text_len`, so it cannot detect mid-character offsets; the model's
/// repair/validation passes use [`runs_sanitized_for_text`] with the real text.
pub fn character_runs_sanitized(
    runs: &[TextStyleRun],
    text_len: usize,
    style_exists: &impl Fn(u64) -> bool,
) -> Vec<TextStyleRun> {
    let mut accepted: Vec<TextStyleRun> = Vec::new();
    for run in runs {
        if run.style_id == 0 || !style_exists(run.style_id) {
            continue;
        }
        let start = run.start.min(text_len);
        let end = run.end.min(text_len);
        if start >= end {
            continue;
        }
        let mut next: Vec<TextStyleRun> = Vec::with_capacity(accepted.len() + 2);
        for existing in accepted.drain(..) {
            if existing.end <= start || existing.start >= end {
                next.push(existing);
            } else {
                if existing.start < start {
                    next.push(TextStyleRun {
                        start: existing.start,
                        end: start,
                        style_id: existing.style_id,
                    });
                }
                if existing.end > end {
                    next.push(TextStyleRun {
                        start: end,
                        end: existing.end,
                        style_id: existing.style_id,
                    });
                }
            }
        }
        next.push(TextStyleRun {
            start,
            end,
            style_id: run.style_id,
        });
        next.sort_by_key(|item| (item.start, item.end));
        accepted = merge_adjacent_runs(next);
    }
    accepted
}

/// Snap runs to character boundaries of `text`, then normalize them with
/// [`character_runs_sanitized`], keeping only style ids accepted by `style_exists`.
fn runs_sanitized_for_text(
    text: &str,
    runs: &[TextStyleRun],
    style_exists: &impl Fn(u64) -> bool,
) -> Vec<TextStyleRun> {
    let mut snapped: Vec<TextStyleRun> = Vec::with_capacity(runs.len());
    for run in runs {
        let start = floor_char_boundary(text, run.start);
        let end = floor_char_boundary(text, run.end);
        if start < end {
            snapped.push(TextStyleRun {
                start,
                end,
                style_id: run.style_id,
            });
        }
    }
    character_runs_sanitized(&snapped, text.len(), style_exists)
}

/// Apply a character style to `start..end` (UTF-8 byte offsets, half-open) inside a field of
/// `text_len` bytes.
///
/// `style_id == 0` clears the range (those characters fall back to the base style); any other id
/// sets the range. Existing runs are split at the range boundaries and overwritten inside it;
/// touching runs with the same style are merged. Offsets are clipped to `0..=text_len`.
///
/// This function only knows `text_len`, so callers must pass character-boundary offsets (rich
/// layout/editing code derives them from the field text). An empty range only normalizes `runs`.
pub fn apply_character_style_to_range(
    runs: &mut Vec<TextStyleRun>,
    text_len: usize,
    start: usize,
    end: usize,
    style_id: u64,
) {
    let start = start.min(text_len);
    let end = end.min(text_len);
    let current = character_runs_sanitized(runs, text_len, &|id| id != 0);
    if start >= end {
        *runs = current;
        return;
    }
    let mut next: Vec<TextStyleRun> = Vec::with_capacity(current.len() + 2);
    for run in current {
        if run.end <= start || run.start >= end {
            next.push(run);
        } else {
            if run.start < start {
                next.push(TextStyleRun {
                    start: run.start,
                    end: start,
                    style_id: run.style_id,
                });
            }
            if run.end > end {
                next.push(TextStyleRun {
                    start: end,
                    end: run.end,
                    style_id: run.style_id,
                });
            }
        }
    }
    if style_id != 0 {
        next.push(TextStyleRun {
            start,
            end,
            style_id,
        });
    }
    next.sort_by_key(|run| (run.start, run.end));
    *runs = merge_adjacent_runs(next);
}

/// Common prefix/suffix diff of `old_text` -> `new_text` at character boundaries. Returns
/// `(prefix_len, old_edit_end, new_edit_end)` where `old_text[..prefix_len] ==
/// new_text[..prefix_len]`, `old_text[old_edit_end..] == new_text[new_edit_end..]`, and all three
/// offsets are character boundaries.
fn common_edit_span(old_text: &str, new_text: &str) -> (usize, usize, usize) {
    let old_bytes = old_text.as_bytes();
    let new_bytes = new_text.as_bytes();
    let mut prefix = old_bytes
        .iter()
        .zip(new_bytes.iter())
        .take_while(|(a, b)| a == b)
        .count();
    while prefix > 0 && !(old_text.is_char_boundary(prefix) && new_text.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let max_suffix = old_bytes.len().min(new_bytes.len()).saturating_sub(prefix);
    let mut suffix = 0usize;
    while suffix < max_suffix
        && old_bytes[old_bytes.len() - 1 - suffix] == new_bytes[new_bytes.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && !(old_text.is_char_boundary(old_bytes.len() - suffix)
            && new_text.is_char_boundary(new_bytes.len() - suffix))
    {
        suffix -= 1;
    }
    (prefix, old_bytes.len() - suffix, new_bytes.len() - suffix)
}

/// Adjust character runs after `old_text` was edited into `new_text` (insertion, deletion or
/// replacement), using a common prefix/suffix diff at character boundaries.
///
/// * runs before the edit keep their offsets; runs after it shift by the length delta;
/// * an insertion strictly inside a run, or exactly at its start (`start <= insert_at < end`),
///   extends the run so typed text keeps the style of the character to its right; an insertion at
///   the end of a run does not extend it (the next run or the base style takes over);
/// * a run spanning the whole edited region keeps its style over the replacement;
/// * runs only partially overlapping the edited region are clipped to their untouched part, and
///   runs entirely inside the edited region are dropped;
/// * the result is snapped to character boundaries of `new_text` and normalized (sorted,
///   non-overlapping, touching same-style runs merged, style id 0 dropped).
pub fn adjust_text_runs_for_edit(runs: &mut Vec<TextStyleRun>, old_text: &str, new_text: &str) {
    let old_len = old_text.len();
    let new_len = new_text.len();
    let (prefix, old_edit_end, new_edit_end) = common_edit_span(old_text, new_text);
    let insertion = prefix == old_edit_end;
    let shift = |pos: usize| new_edit_end + (pos - old_edit_end);
    let mut mapped: Vec<TextStyleRun> = Vec::with_capacity(runs.len());
    for run in runs.iter() {
        let start = run.start.min(old_len);
        let end = run.end.min(old_len);
        if start >= end {
            continue;
        }
        let (new_start, new_end) = if insertion {
            if end <= prefix {
                (start, end)
            } else if start > prefix {
                (shift(start), shift(end))
            } else {
                (start, shift(end))
            }
        } else if end <= prefix {
            (start, end)
        } else if start >= old_edit_end {
            (shift(start), shift(end))
        } else if start <= prefix && end >= old_edit_end {
            (start, shift(end))
        } else if start <= prefix {
            (start, prefix)
        } else {
            (new_edit_end, shift(end))
        };
        let new_start = new_start.min(new_len);
        let new_end = new_end.min(new_len);
        if new_start < new_end {
            mapped.push(TextStyleRun {
                start: new_start,
                end: new_end,
                style_id: run.style_id,
            });
        }
    }
    *runs = runs_sanitized_for_text(new_text, &mapped, &|id| id != 0);
}

/// Resolve inline character runs into contiguous, non-overlapping `(start, end, TextStyle)` ranges
/// covering the whole of `text` (UTF-8 byte offsets, half-open).
///
/// Runs are first snapped to character boundaries and normalized (sorted, last-wins on overlap,
/// style id `0` and offsets outside the text dropped). Ranges whose `style_id` is not present in
/// `styles` are dropped (the text falls back to `base`). Uncovered text uses `base`; covered ranges
/// use [`resolve_character_style`] with the matching style's overrides (the first style with that
/// id wins if `styles` contains duplicate ids). The returned ranges are contiguous and cover
/// `0..text.len()`; an empty `text` yields an empty vector. The caller's rich layout merges these
/// resolved ranges with its own paragraph/base handling.
pub fn resolve_text_runs(
    text: &str,
    base: &TextStyle,
    runs: &[TextStyleRun],
    styles: &[DocumentCharacterStyle],
) -> Vec<(usize, usize, TextStyle)> {
    let len = text.len();
    if len == 0 {
        return Vec::new();
    }
    let mut base_style = base.clone();
    clamp_text_style(&mut base_style);
    let lookup = |id: u64| styles.iter().find(|style| style.id == id);
    let clean_runs = runs_sanitized_for_text(text, runs, &|id| id != 0 && lookup(id).is_some());
    let mut resolved: Vec<(usize, usize, TextStyle)> = Vec::new();
    let mut cursor = 0usize;
    for run in clean_runs {
        if run.start > cursor {
            resolved.push((cursor, run.start, base_style.clone()));
        }
        let style = match lookup(run.style_id) {
            Some(character_style) => {
                resolve_character_style(&base_style, &character_style.overrides)
            }
            None => base_style.clone(),
        };
        resolved.push((run.start, run.end, style));
        cursor = run.end;
    }
    if cursor < len {
        resolved.push((cursor, len, base_style));
    }
    resolved
}

/// Apply a reusable [`TextStyle`] to a text frame element. Returns `true` when `elem` is a
/// `TextFrame` (its whole `TextStyle` — font, colour, alignment, decoration, outline, shadow and
/// auto-shrink, paragraph spacing — is replaced with a sanitized copy); returns `false` and leaves
/// `elem` untouched for shapes, tables and picture frames. Text content, columns, padding and
/// geometry are kept.
pub fn apply_text_style_to_element(elem: &mut LayoutElement, style: &TextStyle) -> bool {
    if let ElementPayload::TextFrame {
        style: target_style,
        ..
    } = &mut elem.payload
    {
        let mut clean_style = style.clone();
        clamp_text_style(&mut clean_style);
        *target_style = clean_style;
        true
    } else {
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn clamp_table_payload(
    rows: &mut usize,
    cols: &mut usize,
    cells: &mut Vec<Vec<String>>,
    col_widths: &mut Vec<f32>,
    row_heights: &mut Vec<f32>,
    header_rows: &mut usize,
    cell_padding_pt: &mut f32,
    border_width: &mut f32,
    merged_cells: &mut Vec<crate::table_ops::MergedCell>,
    cell_formats: &mut Vec<crate::table_ops::TableCellFormatEntry>,
    elem_width: f32,
    elem_height: f32,
) {
    // Reconcile declared rows/cols with the actual cell grid. Growing to cover existing cells
    // preserves data; everything is capped so a hostile file cannot allocate an enormous grid.
    let declared_rows = (*rows).clamp(1, MAX_TABLE_ROWS);
    let declared_cols = (*cols).clamp(1, MAX_TABLE_COLS);
    let cells_row_count = cells.len().min(MAX_TABLE_ROWS);
    let max_row_len = cells
        .iter()
        .map(|row| row.len())
        .max()
        .unwrap_or(0)
        .min(MAX_TABLE_COLS);
    let rows_n = declared_rows.max(cells_row_count);
    let cols_n = declared_cols.max(max_row_len);
    *rows = rows_n;
    *cols = cols_n;

    cells.truncate(rows_n);
    cells.resize_with(rows_n, Vec::new);
    for row in cells.iter_mut() {
        row.truncate(cols_n);
        row.resize(cols_n, String::new());
    }

    let default_col_w = clamp_num(
        finite_or(elem_width, 0.0) / cols_n as f32,
        0.0,
        MAX_TABLE_TRACK_PT,
    );
    if col_widths.len() == cols_n {
        for width in col_widths.iter_mut() {
            *width = clamp_num(*width, 0.0, MAX_TABLE_TRACK_PT);
        }
        if col_widths.iter().all(|width| *width <= 0.0) {
            col_widths.fill(default_col_w);
        }
    } else {
        *col_widths = vec![default_col_w; cols_n];
    }

    let default_row_h = clamp_num(
        finite_or(elem_height, 0.0) / rows_n as f32,
        0.0,
        MAX_TABLE_TRACK_PT,
    );
    if row_heights.len() == rows_n {
        for height in row_heights.iter_mut() {
            *height = clamp_num(*height, 0.0, MAX_TABLE_TRACK_PT);
        }
        if row_heights.iter().all(|height| *height <= 0.0) {
            row_heights.fill(default_row_h);
        }
    } else {
        *row_heights = vec![default_row_h; rows_n];
    }

    // The header count is a row count into the final grid; a file that shrinks the grid (or
    // declares an oversized header count) keeps a valid count instead of failing validation.
    *header_rows = (*header_rows).min(rows_n);

    *cell_padding_pt = clamp_num(*cell_padding_pt, 0.0, MAX_TABLE_PADDING_PT);
    *border_width = clamp_num(*border_width, 0.0, MAX_TABLE_BORDER_PT);

    // Merged cells and per-cell formats depend on the final grid dimensions, so they are
    // normalized after rows/cols/cells have been reconciled.
    normalize_table_merges_and_formats(rows_n, cols_n, cells, merged_cells, cell_formats);
}

/// Cells hidden by merged-cell rectangles: every cell inside a merge except its top-left origin.
fn table_merge_covered_cells(
    rows: usize,
    cols: usize,
    merges: &[crate::table_ops::MergedCell],
) -> HashSet<(usize, usize)> {
    let mut covered: HashSet<(usize, usize)> = HashSet::new();
    for merge in merges {
        let row_end = merge.row.saturating_add(merge.row_span).min(rows);
        let col_end = merge.col.saturating_add(merge.col_span).min(cols);
        for row in merge.row..row_end {
            for col in merge.col..col_end {
                if row != merge.row || col != merge.col {
                    covered.insert((row, col));
                }
            }
        }
    }
    covered
}

/// Normalize table merges and sparse cell formats after rows/cols/cells have been clamped:
///
/// * merges are normalized with `table_ops::normalize_merges` (out-of-bounds dropped, spans
///   clamped, 1x1 dropped, overlaps resolved largest-area-wins, sorted);
/// * text in covered cells is cleared (each merge's top-left origin keeps its text);
/// * formats for covered or out-of-bounds cells are dropped; non-default entries are deduplicated
///   by `(row, col)` (last wins) and sorted by `(row, col)`; default entries are never stored.
fn normalize_table_merges_and_formats(
    rows: usize,
    cols: usize,
    cells: &mut [Vec<String>],
    merged_cells: &mut Vec<crate::table_ops::MergedCell>,
    cell_formats: &mut Vec<crate::table_ops::TableCellFormatEntry>,
) {
    *merged_cells = crate::table_ops::normalize_merges(rows, cols, merged_cells);
    let covered = table_merge_covered_cells(rows, cols, merged_cells);
    for &(row, col) in &covered {
        if let Some(cell) = cells
            .get_mut(row)
            .and_then(|row_cells| row_cells.get_mut(col))
        {
            cell.clear();
        }
    }
    let mut by_cell: BTreeMap<(usize, usize), crate::table_ops::TableCellFormat> = BTreeMap::new();
    for entry in cell_formats.iter() {
        if entry.row < rows && entry.col < cols && !covered.contains(&(entry.row, entry.col)) {
            by_cell.insert((entry.row, entry.col), entry.format.clone());
        }
    }
    cell_formats.clear();
    for ((row, col), format) in by_cell {
        if !crate::table_ops::format_is_default(&format) {
            cell_formats.push(crate::table_ops::TableCellFormatEntry { row, col, format });
        }
    }
}

/// Validate normalized table merges and sparse cell formats (what `repair_loaded_document`
/// guarantees): merges are in bounds, non-1x1, non-overlapping, sorted and equal to
/// `normalize_merges` output; covered cells are empty; formats are in bounds, non-default, on
/// visible cells only, unique and sorted by `(row, col)`.
fn validate_table_merges_and_formats(
    rows: usize,
    cols: usize,
    cells: &[Vec<String>],
    merged_cells: &[crate::table_ops::MergedCell],
    cell_formats: &[crate::table_ops::TableCellFormatEntry],
    context: &str,
) -> Result<(), String> {
    let mut previous_merge: Option<(usize, usize, usize, usize)> = None;
    for (idx, merge) in merged_cells.iter().enumerate() {
        let number = idx + 1;
        if merge.row >= rows || merge.col >= cols {
            return Err(format!(
                "{}: merged cell #{} origin ({}, {}) is outside the {}x{} table.",
                context, number, merge.row, merge.col, rows, cols
            ));
        }
        if merge.row_span == 0 || merge.col_span == 0 {
            return Err(format!(
                "{}: merged cell #{} has a zero span ({}x{}).",
                context, number, merge.row_span, merge.col_span
            ));
        }
        if merge.row_span == 1 && merge.col_span == 1 {
            return Err(format!(
                "{}: merged cell #{} is 1x1; 1x1 merges must not be stored.",
                context, number
            ));
        }
        if merge.row.saturating_add(merge.row_span) > rows
            || merge.col.saturating_add(merge.col_span) > cols
        {
            return Err(format!(
                "{}: merged cell #{} ({}x{} at ({}, {})) extends outside the {}x{} table.",
                context, number, merge.row_span, merge.col_span, merge.row, merge.col, rows, cols
            ));
        }
        let key = (merge.row, merge.col, merge.row_span, merge.col_span);
        if previous_merge.is_some_and(|previous| previous >= key) {
            return Err(format!(
                "{}: merged cells are not strictly sorted by (row, col, row_span, col_span) at #{}.",
                context, number
            ));
        }
        previous_merge = Some(key);
    }
    for (idx, first) in merged_cells.iter().enumerate() {
        for second in merged_cells.iter().skip(idx + 1) {
            let overlaps = first.row < second.row.saturating_add(second.row_span)
                && second.row < first.row.saturating_add(first.row_span)
                && first.col < second.col.saturating_add(second.col_span)
                && second.col < first.col.saturating_add(first.col_span);
            if overlaps {
                return Err(format!(
                    "{}: merged cells overlap at ({}, {}) and ({}, {}).",
                    context, first.row, first.col, second.row, second.col
                ));
            }
        }
    }
    if crate::table_ops::normalize_merges(rows, cols, merged_cells).as_slice() != merged_cells {
        return Err(format!(
            "{}: merged cells are not normalized (expected normalize_merges output).",
            context
        ));
    }
    let covered = table_merge_covered_cells(rows, cols, merged_cells);
    for &(row, col) in &covered {
        if cells
            .get(row)
            .and_then(|row_cells| row_cells.get(col))
            .is_some_and(|text| !text.is_empty())
        {
            return Err(format!(
                "{}: merged-away cell ({}, {}) must be empty; the merge top-left keeps the text.",
                context, row, col
            ));
        }
    }
    let mut previous_cell: Option<(usize, usize)> = None;
    for (idx, entry) in cell_formats.iter().enumerate() {
        let number = idx + 1;
        if entry.row >= rows || entry.col >= cols {
            return Err(format!(
                "{}: cell format #{} targets ({}, {}) outside the {}x{} table.",
                context, number, entry.row, entry.col, rows, cols
            ));
        }
        if crate::table_ops::format_is_default(&entry.format) {
            return Err(format!(
                "{}: cell format #{} at ({}, {}) is the default format and must not be stored.",
                context, number, entry.row, entry.col
            ));
        }
        if covered.contains(&(entry.row, entry.col)) {
            return Err(format!(
                "{}: cell format #{} targets ({}, {}), which is covered by a merged cell.",
                context, number, entry.row, entry.col
            ));
        }
        let key = (entry.row, entry.col);
        if let Some(previous) = previous_cell {
            if previous == key {
                return Err(format!(
                    "{}: duplicate cell format entry for ({}, {}).",
                    context, entry.row, entry.col
                ));
            }
            if previous > key {
                return Err(format!(
                    "{}: cell formats are not sorted by (row, col) at #{}.",
                    context, number
                ));
            }
        }
        previous_cell = Some(key);
    }
    Ok(())
}

fn clamp_element(elem: &mut LayoutElement) {
    elem.x = clamp_num(elem.x, -MAX_ELEMENT_COORD_PT, MAX_ELEMENT_COORD_PT);
    elem.y = clamp_num(elem.y, -MAX_ELEMENT_COORD_PT, MAX_ELEMENT_COORD_PT);
    elem.width = clamp_num(elem.width, 0.0, MAX_ELEMENT_DIM_PT);
    elem.height = clamp_num(elem.height, 0.0, MAX_ELEMENT_DIM_PT);
    elem.rotation_deg = clamp_num(elem.rotation_deg, -MAX_ROTATION_DEG, MAX_ROTATION_DEG);
    elem.opacity = clamp_num(elem.opacity, 0.0, 1.0);
    if let Some(path) = &mut elem.vector_path {
        path.nodes.truncate(10_000);
        for node in &mut path.nodes {
            node.x = clamp_num(node.x, 0.0, 1.0);
            node.y = clamp_num(node.y, 0.0, 1.0);
        }
        if path.nodes.len() < 2 {
            elem.vector_path = None;
        }
    }
    elem.text_wrap = elem.text_wrap.sanitized();
    let elem_width = elem.width;
    let elem_height = elem.height;
    match &mut elem.payload {
        ElementPayload::TextFrame {
            style,
            columns,
            column_gutter_pt,
            padding_pt,
            first_line_indent_pt,
            text_path,
            text,
            runs,
            ..
        } => {
            *columns = (*columns).clamp(1, MAX_TEXT_COLUMNS);
            *column_gutter_pt = clamp_num(*column_gutter_pt, 0.0, MAX_TEXT_COLUMN_GUTTER_PT);
            // Signed value: non-finite input is reset to 0 (not clamped to either bound).
            *first_line_indent_pt = if first_line_indent_pt.is_finite() {
                first_line_indent_pt.clamp(
                    -MAX_TEXT_FIRST_LINE_INDENT_PT,
                    MAX_TEXT_FIRST_LINE_INDENT_PT,
                )
            } else {
                0.0
            };
            for pad in padding_pt.iter_mut() {
                *pad = clamp_num(*pad, 0.0, MAX_TEXT_PADDING_PT);
            }
            if let Some(path) = text_path {
                path.start_angle_deg = clamp_num(path.start_angle_deg, -720.0, 720.0);
                path.sweep_angle_deg = clamp_num(path.sweep_angle_deg, -720.0, 720.0);
                path.baseline_offset_pt = clamp_num(path.baseline_offset_pt, -100.0, 100.0);
                path.tracking_pt = clamp_num(path.tracking_pt, -20.0, 100.0);
            }
            clamp_text_style(style);
            // Structural run cleanup: snap to character boundaries, clip, resolve overlaps
            // (last-wins), merge touching same-style runs. Doc-level repair/validation additionally
            // checks that style ids exist and enforces flow-chain invariants.
            *runs = runs_sanitized_for_text(text, runs, &|id| id != 0);
        }
        ElementPayload::Shape {
            kind,
            fill,
            stroke,
            shadow,
        } => {
            if let ShapeKind::Rectangle { corner_radius }
            | ShapeKind::RoundedRect { corner_radius } = kind
            {
                *corner_radius = clamp_num(*corner_radius, 0.0, MAX_CORNER_RADIUS_PT);
            }
            clamp_fill(fill);
            clamp_stroke(stroke);
            clamp_shadow(shadow);
        }
        ElementPayload::Table {
            rows,
            cols,
            cells,
            col_widths,
            row_heights,
            header_rows,
            cell_padding_pt,
            border_width,
            merged_cells,
            cell_formats,
            ..
        } => {
            clamp_table_payload(
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                header_rows,
                cell_padding_pt,
                border_width,
                merged_cells,
                cell_formats,
                elem_width,
                elem_height,
            );
        }
        ElementPayload::PictureFrame {
            effective_dpi,
            fill,
            stroke,
            corner_radius,
            shadow,
            crop,
            adjustments,
            ..
        } => {
            if *effective_dpi == 0 {
                *effective_dpi = 1;
            }
            clamp_fill(fill);
            clamp_stroke(stroke);
            *corner_radius = clamp_num(*corner_radius, 0.0, MAX_CORNER_RADIUS_PT);
            clamp_shadow(shadow);
            crop.left = clamp_num(crop.left, 0.0, 0.90);
            crop.right = clamp_num(crop.right, 0.0, 0.90);
            crop.top = clamp_num(crop.top, 0.0, 0.90);
            crop.bottom = clamp_num(crop.bottom, 0.0, 0.90);
            // Keep at least 5% of the image visible on each axis (matches the crop UI limits).
            if crop.left + crop.right > 0.95_f32 {
                crop.right = clamp_num(0.95_f32 - crop.left, 0.0, crop.right);
            }
            if crop.top + crop.bottom > 0.95_f32 {
                crop.bottom = clamp_num(0.95_f32 - crop.top, 0.0, crop.bottom);
            }
            adjustments.clamp();
        }
    }
    // Content-driven row sizing is derived state: an auto-mode table always stores the heights
    // implied by its current cells/column widths. Repairing loaded or pasted elements therefore
    // refreshes them here (legacy tables are a no-op). This keeps display, split planning and
    // save-time validation consistent after hand-edited files or stale heights.
    crate::table_ops::refresh_auto_fit_row_heights(elem);
}

/// Structural payload invariants shared by `validate_for_save` and paste sanitization.
fn validate_element_payload(elem: &LayoutElement, context: &str) -> Result<(), String> {
    match &elem.payload {
        ElementPayload::TextFrame {
            columns,
            text,
            runs,
            ..
        } => {
            if *columns == 0 || *columns > MAX_TEXT_COLUMNS {
                return Err(format!(
                    "{}: text columns {} outside 1..={}.",
                    context, columns, MAX_TEXT_COLUMNS
                ));
            }
            let mut last_end = 0usize;
            for (idx, run) in runs.iter().enumerate() {
                let run_number = idx + 1;
                if run.style_id == 0 {
                    return Err(format!(
                        "{}: text run {} uses reserved style id 0.",
                        context, run_number
                    ));
                }
                if run.start >= run.end {
                    return Err(format!(
                        "{}: text run {} has an empty or reversed range {}..{}.",
                        context, run_number, run.start, run.end
                    ));
                }
                if run.end > text.len()
                    || !text.is_char_boundary(run.start)
                    || !text.is_char_boundary(run.end)
                {
                    return Err(format!(
                        "{}: text run {} range {}..{} is outside the text or splits a character.",
                        context, run_number, run.start, run.end
                    ));
                }
                if run.start < last_end {
                    return Err(format!(
                        "{}: text runs are unsorted or overlapping at run {} ({}..{}).",
                        context, run_number, run.start, run.end
                    ));
                }
                last_end = run.end;
            }
        }
        ElementPayload::Table {
            rows,
            cols,
            cells,
            col_widths,
            row_heights,
            header_rows,
            merged_cells,
            cell_formats,
            ..
        } => {
            if *rows == 0 || *rows > MAX_TABLE_ROWS {
                return Err(format!(
                    "{}: table has {} rows; supported range is 1..={}.",
                    context, rows, MAX_TABLE_ROWS
                ));
            }
            if *cols == 0 || *cols > MAX_TABLE_COLS {
                return Err(format!(
                    "{}: table has {} columns; supported range is 1..={}.",
                    context, cols, MAX_TABLE_COLS
                ));
            }
            if cells.len() != *rows {
                return Err(format!(
                    "{}: table has {} cell rows but declares {} rows.",
                    context,
                    cells.len(),
                    rows
                ));
            }
            for (ri, row) in cells.iter().enumerate() {
                if row.len() != *cols {
                    return Err(format!(
                        "{}: table row {} has {} cells but declares {} columns.",
                        context,
                        ri + 1,
                        row.len(),
                        cols
                    ));
                }
            }
            if col_widths.len() != *cols {
                return Err(format!(
                    "{}: table has {} column widths for {} columns.",
                    context,
                    col_widths.len(),
                    cols
                ));
            }
            if row_heights.len() != *rows {
                return Err(format!(
                    "{}: table has {} row heights for {} rows.",
                    context,
                    row_heights.len(),
                    rows
                ));
            }
            if col_widths.iter().any(|w| !w.is_finite() || *w < 0.0) {
                return Err(format!(
                    "{}: table has a negative or invalid column width.",
                    context
                ));
            }
            if row_heights.iter().any(|h| !h.is_finite() || *h < 0.0) {
                return Err(format!(
                    "{}: table has a negative or invalid row height.",
                    context
                ));
            }
            if *header_rows > *rows {
                return Err(format!(
                    "{}: table has {} header rows for {} rows.",
                    context, header_rows, rows
                ));
            }
            validate_table_merges_and_formats(
                *rows,
                *cols,
                cells,
                merged_cells,
                cell_formats,
                context,
            )?;
        }
        ElementPayload::PictureFrame {
            crop, adjustments, ..
        } => {
            let valid_crop = |v: f32| v.is_finite() && (0.0..=0.9001_f32).contains(&v);
            if !valid_crop(crop.left)
                || !valid_crop(crop.right)
                || !valid_crop(crop.top)
                || !valid_crop(crop.bottom)
            {
                return Err(format!(
                    "{}: image crop values must be within 0.0..=0.9.",
                    context
                ));
            }
            if crop.left + crop.right > 0.9501_f32 || crop.top + crop.bottom > 0.9501_f32 {
                return Err(format!(
                    "{}: image crop removes more than 95% of the image.",
                    context
                ));
            }
            if !adjustments.is_in_range() {
                return Err(format!(
                    "{}: image adjustments are outside their supported ranges.",
                    context
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// External clipboard / paste sanitization
// ---------------------------------------------------------------------------

fn pasted_name_preview(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.chars().count() <= 40 {
        return trimmed.to_string();
    }
    let mut preview: String = trimmed.chars().take(40).collect();
    preview.push('…');
    preview
}

fn paste_context(elem: &LayoutElement) -> String {
    format!(
        "Pasted element #{} ('{}')",
        elem.id,
        pasted_name_preview(&elem.name)
    )
}

/// Reject tables whose declared/cell grid exceeds the supported 512x512 cap instead of silently
/// truncating rows/columns during paste.
fn check_pasted_table_limits(elem: &LayoutElement, context: &str) -> Result<(), String> {
    if let ElementPayload::Table {
        rows, cols, cells, ..
    } = &elem.payload
    {
        let max_cells_row = cells.iter().map(|row| row.len()).max().unwrap_or(0);
        let actual_rows = (*rows).max(cells.len());
        let actual_cols = (*cols).max(max_cells_row);
        if actual_rows > MAX_TABLE_ROWS || actual_cols > MAX_TABLE_COLS {
            return Err(format!(
                "{}: table is {} row(s) x {} column(s); the supported maximum is {} x {}.",
                context, actual_rows, actual_cols, MAX_TABLE_ROWS, MAX_TABLE_COLS
            ));
        }
    }
    Ok(())
}

fn sanitize_pasted_element_with_context(
    mut elem: LayoutElement,
    context: &str,
) -> Result<LayoutElement, String> {
    check_element_finite(&elem, context, true)?;
    check_pasted_table_limits(&elem, context)?;
    clamp_element(&mut elem);
    // `is_overset` is derived state; preflight recomputes it from the current document, so never
    // trust the clipboard value. Threaded flow links refer to element IDs of the source document,
    // and pasted elements receive fresh IDs, so links are cleared rather than left dangling.
    if let ElementPayload::TextFrame {
        is_overset,
        flow_prev,
        flow_next,
        ..
    } = &mut elem.payload
    {
        *is_overset = false;
        *flow_prev = None;
        *flow_next = None;
    }
    validate_element_payload(&elem, context)?;
    Ok(elem)
}

/// Sanitize one externally supplied (clipboard) element before it is inserted into a document.
///
/// Values are clamped/normalized with the same bounds `repair_loaded_document` uses (geometry,
/// opacity, rotation, font/shadow/stroke/outline, text columns 1..=6, padding/gutter, crop range
/// and axis sums, table rows/cols/cells/tracks up to 512x512, effective DPI >= 1, ...). Returns
/// `Err` for values that cannot be repaired safely: non-finite floats, or table grids exceeding
/// the 512x512 cap (rather than silently truncating data). IDs/names/positions are left to the
/// caller; `is_overset` is reset and threaded flow links are cleared (elements receive fresh IDs);
/// inline run ranges are normalized structurally and paragraph-style links are left for
/// [`PublisherDocument::sanitize_text_style_references_in_element`] (callers that have the target
/// document should reconcile style references before inserting/saving).
pub fn sanitize_pasted_element(elem: LayoutElement) -> Result<LayoutElement, String> {
    let context = paste_context(&elem);
    sanitize_pasted_element_with_context(elem, &context)
}

/// Sanitize a list of externally supplied elements (e.g. a multi-select clipboard payload).
pub fn sanitize_pasted_elements(elems: Vec<LayoutElement>) -> Result<Vec<LayoutElement>, String> {
    if elems.len() > MAX_PASTED_ELEMENTS {
        return Err(format!(
            "Clipboard contains {} elements; the maximum is {}.",
            elems.len(),
            MAX_PASTED_ELEMENTS
        ));
    }
    let total = elems.len();
    let mut out: Vec<LayoutElement> = Vec::with_capacity(total);
    for (idx, elem) in elems.into_iter().enumerate() {
        let context = format!(
            "Pasted element {} of {} (#{} '{}')",
            idx + 1,
            total,
            elem.id,
            pasted_name_preview(&elem.name)
        );
        out.push(sanitize_pasted_element_with_context(elem, &context)?);
    }
    Ok(out)
}

impl PublisherDocument {
    /// Try to interpret raw clipboard text as Oxide element JSON: either one `LayoutElement` or
    /// an array `Vec<LayoutElement>`.
    ///
    /// Returns `Ok(None)` when the text is not pasteable element JSON (empty, empty array, or not
    /// element JSON) so the caller can fall back to TSV/plain-text paste. Returns `Ok(Some(elems))`
    /// with sanitized, non-empty elements in source order; unknown layer IDs are mapped into a
    /// visible+printable layer of this document. Returns `Err` when the text is recognized element
    /// JSON but rejected (non-finite values, table over 512x512, more than `MAX_PASTED_ELEMENTS`
    /// elements). Element IDs are left untouched: the caller assigns fresh IDs before insertion.
    pub fn parse_pasted_elements_json(
        &self,
        raw: &str,
    ) -> Result<Option<Vec<LayoutElement>>, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let parsed: Vec<LayoutElement> =
            if let Ok(list) = serde_json::from_str::<Vec<LayoutElement>>(trimmed) {
                list
            } else if let Ok(elem) = serde_json::from_str::<LayoutElement>(trimmed) {
                vec![elem]
            } else {
                return Ok(None);
            };
        if parsed.is_empty() {
            return Ok(None);
        }
        if parsed.len() > MAX_PASTED_ELEMENTS {
            return Err(format!(
                "Clipboard contains {} elements; the maximum is {}.",
                parsed.len(),
                MAX_PASTED_ELEMENTS
            ));
        }
        let total = parsed.len();
        let mut out: Vec<LayoutElement> = Vec::with_capacity(total);
        for (idx, elem) in parsed.into_iter().enumerate() {
            let context = format!(
                "Pasted element {} of {} (#{} '{}')",
                idx + 1,
                total,
                elem.id,
                pasted_name_preview(&elem.name)
            );
            // Drop paragraph/character-style references this document does not define *before*
            // structural clamping resolves run overlaps: a missing style must not win an overlap
            // and hide a valid range that should be kept.
            let mut elem = elem;
            self.sanitize_text_style_references_in_element(&mut elem);
            let mut elem = sanitize_pasted_element_with_context(elem, &context)?;
            if !self.layers.iter().any(|layer| layer.id == elem.layer_id) {
                let fallback = self
                    .preferred_printable_visible_layer_id()
                    .or_else(|| self.layers.first().map(|layer| layer.id))
                    .unwrap_or(1);
                elem.layer_id = fallback;
            }
            out.push(elem);
        }
        Ok(Some(out))
    }
}

impl PublisherDocument {
    /// Index into `sections` of the section that contains `page_idx`, or `None` when the
    /// document has no explicit sections (legacy document-wide numbering).
    ///
    /// Pages before the first explicit section fall back to `None`; the repaired invariant is
    /// that the first section starts on page 1, so only transiently inconsistent documents hit
    /// that fallback.
    pub fn section_index_containing_page(&self, page_idx: usize) -> Option<usize> {
        if self.sections.is_empty() {
            return None;
        }
        let mut best: Option<(usize, usize)> = None;
        for (section_idx, section) in self.sections.iter().enumerate() {
            let Some(start_idx) = self
                .pages
                .iter()
                .position(|page| page.id == section.start_page_id)
            else {
                continue;
            };
            if start_idx <= page_idx && best.is_none_or(|(best_idx, _)| start_idx >= best_idx) {
                best = Some((start_idx, section_idx));
            }
        }
        best.map(|(_, section_idx)| section_idx)
    }

    /// Page index where the section at `section_idx` starts, or `None` if that section does not
    /// exist or its start page is missing.
    pub fn section_start_page_idx(&self, section_idx: usize) -> Option<usize> {
        let section = self.sections.get(section_idx)?;
        self.pages
            .iter()
            .position(|page| page.id == section.start_page_id)
    }

    /// Index into `sections` of the section that starts exactly at `page_idx`, if any.
    pub fn section_index_starting_at_page(&self, page_idx: usize) -> Option<usize> {
        let page_id = self.pages.get(page_idx)?.id;
        self.sections
            .iter()
            .position(|section| section.start_page_id == page_id)
    }

    /// Numbering settings that govern `page_idx`: the containing section's settings when sections
    /// exist, otherwise the document-wide `page_numbering`.
    pub fn page_numbering_for_page(&self, page_idx: usize) -> PageNumberingSettings {
        match self.section_index_containing_page(page_idx) {
            Some(section_idx) => self.sections[section_idx].page_numbering,
            None => self.page_numbering,
        }
    }

    /// Numbering settings and the page index where the containing section starts. Legacy
    /// documents behave like one implicit section starting on page 1.
    fn page_number_context(&self, page_idx: usize) -> (PageNumberingSettings, usize) {
        match self.section_index_containing_page(page_idx) {
            Some(section_idx) => (
                self.sections[section_idx].page_numbering,
                self.section_start_page_idx(section_idx).unwrap_or(0),
            ),
            None => (self.page_numbering, 0),
        }
    }

    /// Numeric value (before formatting) of `page_idx`: the containing section's `start_number`
    /// plus the page's offset from the section's first page. Legacy documents use the global
    /// `start_number` plus the page index.
    pub fn page_number_value(&self, page_idx: usize) -> u32 {
        let (settings, start_idx) = self.page_number_context(page_idx);
        let offset = page_idx.saturating_sub(start_idx) as u32;
        settings.start_number.saturating_add(offset)
    }

    pub fn resolve_page_number(&self, page_idx: usize) -> String {
        let (settings, _) = self.page_number_context(page_idx);
        settings.format.format(self.page_number_value(page_idx))
    }

    /// Page label for an element on any normal page, used by `{#refpage:<id>}`.
    pub fn element_page_reference(&self, element_id: ElementId) -> Option<String> {
        self.pages
            .iter()
            .enumerate()
            .find_map(|(page_index, page)| {
                page.elements
                    .contains_key(&element_id)
                    .then(|| self.resolve_page_number(page_index))
            })
    }

    /// Zero-based page index containing an element on a normal page.
    pub fn element_page_index(&self, element_id: ElementId) -> Option<usize> {
        self.pages
            .iter()
            .position(|page| page.elements.contains_key(&element_id))
    }

    /// Resolve a user-named anchor to its target element.
    pub fn element_id_for_anchor(&self, name: &str) -> Option<ElementId> {
        self.anchors.get(name).copied()
    }

    /// Resolve a user-named anchor directly to its current page label.
    pub fn anchor_page_reference(&self, name: &str) -> Option<String> {
        self.element_id_for_anchor(name)
            .and_then(|id| self.element_page_reference(id))
    }

    /// First non-empty text line (or element name) for an element, used by title references.
    pub fn element_title_reference(&self, element_id: ElementId) -> Option<String> {
        for page in &self.pages {
            let Some(elem) = page.elements.get(&element_id) else {
                continue;
            };
            if let ElementPayload::TextFrame { text, .. } = &elem.payload {
                if let Some(title) = text.lines().map(str::trim).find(|line| !line.is_empty()) {
                    return Some(title.to_string());
                }
            }
            return Some(elem.name.clone());
        }
        None
    }

    /// Resolve a named anchor to its element title, falling back to the anchor name.
    pub fn anchor_title_reference(&self, name: &str) -> Option<String> {
        let id = self.element_id_for_anchor(name)?;
        Some(
            self.element_title_reference(id)
                .unwrap_or_else(|| name.trim().to_string()),
        )
    }

    /// Zero-based page index for a user-named anchor target.
    pub fn anchor_page_index(&self, name: &str) -> Option<usize> {
        self.element_id_for_anchor(name)
            .and_then(|id| self.element_page_index(id))
    }

    /// Expand `{#page}`, `{#p}`, `{#serial}`, `{#total}` and CSV column tokens in a single pass
    /// over the *original* text.
    ///
    /// - CSV headers take precedence over the built-in tokens, so a CSV file with a `page`,
    ///   `serial` or `total` column can override those values per row.
    /// - Inserted values are appended verbatim and never re-scanned (a CSV cell containing
    ///   `{#page}` stays literal, and a header can no longer chain into another token).
    /// - Unknown tokens are preserved verbatim instead of being dropped.
    /// - `{#page}`/`{#p}` are the containing section's formatted page number (legacy documents
    ///   have one implicit section starting on page 1) and are suppressed on the first page of
    ///   that section when its `show_on_first_page` is false.
    /// - `{#serial}` is the same formatted number as `{#page}` but is never suppressed;
    ///   `{#total}` is always the total number of pages in the document (sections do not change
    ///   it); CSV rows wrap around by `page_idx % csv_rows.len()`.
    pub fn endnote_display_order(&self) -> std::collections::BTreeMap<u64, u64> {
        let mut order: Vec<u64> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for page in &self.pages {
            for elem in page.elements.values() {
                if elem.name == "Page Footnotes" || elem.name == "Endnotes" {
                    continue;
                }
                match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        for id in crate::publication::endnote_ids_in_text(text) {
                            if self.endnotes.contains_key(&id) && seen.insert(id) {
                                order.push(id);
                            }
                        }
                    }
                    ElementPayload::Table { cells, .. } => {
                        for row in cells {
                            for cell in row {
                                for id in crate::publication::endnote_ids_in_text(cell) {
                                    if self.endnotes.contains_key(&id) && seen.insert(id) {
                                        order.push(id);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        for id in self.endnotes.keys().copied() {
            if seen.insert(id) {
                order.push(id);
            }
        }
        order
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index as u64 + 1))
            .collect()
    }

    /// Endnote numbers as displayed on one page. In page-local mode, numbering restarts at 1
    /// for the notes first referenced on that page; the marker on each page and its Page
    /// Footnotes frame therefore agree. The Endnotes list continues to use document-wide order.
    pub fn endnote_display_order_for_page(
        &self,
        page_idx: usize,
    ) -> std::collections::BTreeMap<u64, u64> {
        if !self.endnote_page_local_numbering {
            return self.endnote_display_order();
        }
        let mut order: Vec<u64> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        if let Some(page) = self.pages.get(page_idx) {
            for elem in page.elements.values() {
                if elem.name == "Page Footnotes" || elem.name == "Endnotes" {
                    continue;
                }
                match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        for id in crate::publication::endnote_ids_in_text(text) {
                            if self.endnotes.contains_key(&id) && seen.insert(id) {
                                order.push(id);
                            }
                        }
                    }
                    ElementPayload::Table { cells, .. } => {
                        for row in cells {
                            for cell in row {
                                for id in crate::publication::endnote_ids_in_text(cell) {
                                    if self.endnotes.contains_key(&id) && seen.insert(id) {
                                        order.push(id);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        order
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index as u64 + 1))
            .collect()
    }

    /// First document page containing a marker for `note_id`, ignoring generated note frames.
    pub fn endnote_reference_page(&self, note_id: u64) -> Option<usize> {
        for (page_index, page) in self.pages.iter().enumerate() {
            for elem in page.elements.values() {
                if elem.name == "Page Footnotes" || elem.name == "Endnotes" {
                    continue;
                }
                let contains = match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        crate::publication::endnote_ids_in_text(text).contains(&note_id)
                    }
                    ElementPayload::Table { cells, .. } => cells.iter().flatten().any(|cell| {
                        crate::publication::endnote_ids_in_text(cell).contains(&note_id)
                    }),
                    _ => false,
                };
                if contains {
                    return Some(page_index);
                }
            }
        }
        None
    }

    pub fn format_text_for_page(&self, text: &str, page_idx: usize) -> String {
        if !text.contains("{#") {
            return text.to_string();
        }
        let (settings, section_start_idx) = self.page_number_context(page_idx);
        let num_str = settings.format.format(self.page_number_value(page_idx));
        let page_str = if page_idx == section_start_idx && !settings.show_on_first_page {
            ""
        } else {
            num_str.as_str()
        };
        let total_str = self.pages.len().to_string();
        let endnote_order = if text.contains("{#endnote:") {
            Some(if self.endnote_page_local_numbering {
                self.endnote_display_order_for_page(page_idx)
            } else {
                self.endnote_display_order()
            })
        } else {
            None
        };
        let csv_row: Option<&Vec<String>> =
            if !self.csv_headers.is_empty() && !self.csv_rows.is_empty() {
                Some(&self.csv_rows[page_idx % self.csv_rows.len()])
            } else {
                None
            };

        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find("{#") {
            out.push_str(&rest[..start]);
            let after_open = &rest[start + 2..];
            let Some(close) = after_open.find('}') else {
                // No closing brace: the remainder is literal text.
                out.push_str("{#");
                out.push_str(after_open);
                return out;
            };
            let token = &after_open[..close];
            // 1) CSV headers win over built-ins.
            let mut replacement: Option<&str> = None;
            if let Some(row) = csv_row {
                for (col_idx, header) in self.csv_headers.iter().enumerate() {
                    if !header.is_empty() && header == token {
                        replacement = Some(row.get(col_idx).map(|s| s.as_str()).unwrap_or(""));
                        break;
                    }
                }
            }
            // 2) Built-in tokens.
            if replacement.is_none() {
                replacement = match token {
                    "page" | "p" => Some(page_str),
                    "serial" => Some(num_str.as_str()),
                    "total" => Some(total_str.as_str()),
                    _ => None,
                };
            }
            // 3) Cross-reference page token: `{#refpage:<element-id>}`.
            let reference_label = token.strip_prefix("refpage:").and_then(|raw| {
                let raw = raw.trim();
                if let Some(name) = raw.strip_prefix("anchor:") {
                    self.anchor_page_reference(name.trim())
                } else {
                    raw.parse::<ElementId>()
                        .ok()
                        .and_then(|id| self.element_page_reference(id))
                }
            });
            if replacement.is_none() {
                replacement = reference_label.as_deref();
            }
            let title_label = token.strip_prefix("reftitle:").and_then(|raw| {
                let raw = raw.trim();
                if let Some(name) = raw.strip_prefix("anchor:") {
                    self.anchor_title_reference(name.trim())
                } else {
                    raw.parse::<ElementId>()
                        .ok()
                        .and_then(|id| self.element_title_reference(id))
                }
            });
            if replacement.is_none() {
                replacement = title_label.as_deref();
            }
            let endnote_label = token
                .strip_prefix("endnote:")
                .and_then(|raw| raw.trim().parse::<u64>().ok())
                .filter(|id| self.endnotes.contains_key(id))
                .map(|id| {
                    let number = endnote_order
                        .as_ref()
                        .and_then(|order| order.get(&id).copied())
                        .unwrap_or(id);
                    format!("[{}]", number)
                });
            if replacement.is_none() {
                replacement = endnote_label.as_deref();
            }
            match replacement {
                Some(value) => {
                    out.push_str(value);
                    rest = &after_open[close + 1..];
                }
                None => {
                    // Unknown token: keep it literally and continue scanning after "{#". This also
                    // handles nested-looking input like "{#foo{#page}}" predictably.
                    out.push_str("{#");
                    rest = after_open;
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// Re-establish the structural invariants of the explicit section list:
    ///
    /// * a section start must reference an existing page ID (stale starts are dropped);
    /// * starts are unique (the first stored section for a page wins);
    /// * sections are sorted by page order;
    /// * the first section starts on Page 1: when page 1 has no section start, the earliest
    ///   section start is re-anchored to page 1 (its settings are kept);
    /// * `start_number` is clamped to the same `1..=MAX_PAGE_START_NUMBER` range as the
    ///   document-wide page numbering.
    ///
    /// Called after page mutations and while repairing a loaded document. An empty list stays
    /// empty (legacy document-wide numbering).
    pub fn normalize_sections(&mut self) {
        if self.sections.is_empty() {
            return;
        }
        // Map page IDs to their first occurrence. Duplicate page IDs only exist transiently
        // before load repair; the first page with that ID is the canonical owner.
        let mut page_index: BTreeMap<u64, usize> = BTreeMap::new();
        for (idx, page) in self.pages.iter().enumerate() {
            page_index.entry(page.id).or_insert(idx);
        }
        let mut kept: Vec<PageSection> = Vec::with_capacity(self.sections.len());
        let mut seen_starts: HashSet<u64> = HashSet::new();
        for mut section in std::mem::take(&mut self.sections) {
            if !page_index.contains_key(&section.start_page_id) {
                continue;
            }
            if !seen_starts.insert(section.start_page_id) {
                continue;
            }
            section.page_numbering.start_number = section
                .page_numbering
                .start_number
                .clamp(1, MAX_PAGE_START_NUMBER);
            kept.push(section);
        }
        kept.sort_by_key(|section| {
            page_index
                .get(&section.start_page_id)
                .copied()
                .unwrap_or(usize::MAX)
        });
        if let Some(first) = kept.first_mut() {
            let first_idx = page_index
                .get(&first.start_page_id)
                .copied()
                .unwrap_or(usize::MAX);
            if first_idx != 0 {
                if let Some(first_page) = self.pages.first() {
                    first.start_page_id = first_page.id;
                }
            }
        }
        self.sections = kept;
    }

    /// Update section starts *before* the pages in `removed_page_ids` are removed from `pages`.
    ///
    /// Deleting a section's start page transfers that start to the first surviving page of the
    /// same section (the section keeps its numbering settings). If the section has no surviving
    /// page before the next section start, the section entry is removed and the previous section
    /// continues. This must be called while the old page order is still present; afterwards
    /// remove the pages and call [`Self::normalize_sections`].
    pub fn prepare_sections_for_page_removal(&mut self, removed_page_ids: &[u64]) {
        if self.sections.is_empty() || removed_page_ids.is_empty() {
            return;
        }
        let removed: HashSet<u64> = removed_page_ids.iter().copied().collect();
        let page_ids: Vec<u64> = self.pages.iter().map(|page| page.id).collect();
        // Section starts in page order: (index in `sections`, page index).
        let mut starts: Vec<(usize, usize)> = Vec::new();
        for (section_idx, section) in self.sections.iter().enumerate() {
            if let Some(page_idx) = page_ids
                .iter()
                .position(|page_id| *page_id == section.start_page_id)
            {
                starts.push((section_idx, page_idx));
            }
        }
        starts.sort_by_key(|&(_, page_idx)| page_idx);

        // Per-section replacement: None = keep, Some(Some(id)) = new start, Some(None) = remove.
        let mut replacements: BTreeMap<usize, Option<u64>> = BTreeMap::new();
        for (position, &(section_idx, start_idx)) in starts.iter().enumerate() {
            if !removed.contains(&page_ids[start_idx]) {
                continue;
            }
            let end_idx = starts
                .get(position + 1)
                .map(|&(_, next_start_idx)| next_start_idx)
                .unwrap_or(page_ids.len());
            let replacement = ((start_idx + 1)..end_idx)
                .find(|&idx| !removed.contains(&page_ids[idx]))
                .map(|idx| page_ids[idx]);
            replacements.insert(section_idx, replacement);
        }
        if replacements.is_empty() {
            return;
        }
        let mut updated: Vec<PageSection> = Vec::with_capacity(self.sections.len());
        for (section_idx, mut section) in std::mem::take(&mut self.sections).into_iter().enumerate()
        {
            match replacements.get(&section_idx) {
                Some(Some(new_start_page_id)) => {
                    section.start_page_id = *new_start_page_id;
                    updated.push(section);
                }
                Some(None) => {}
                None => updated.push(section),
            }
        }
        self.sections = updated;
    }

    /// Start a page-numbering section at `page_idx` (Page `page_idx + 1`).
    ///
    /// * For a legacy document (no sections) the first section is seeded on Page 1 from the
    ///   current document-wide `page_numbering`, so pages before the new start keep their exact
    ///   numbers. Starting a section on Page 1 simply makes those settings explicit.
    /// * The new section inherits the format of the section containing the page, gets
    ///   `show_on_first_page = true` (the page was already showing its number), and sets
    ///   `start_number` to the page's current numeric value so no page number changes until the
    ///   user edits the section.
    ///
    /// Fails when the page does not exist, already starts a section, or its current number is
    /// above `MAX_PAGE_START_NUMBER` (which the section start bound cannot represent).
    pub fn start_section_at_page(&mut self, page_idx: usize) -> Result<(), String> {
        if page_idx >= self.pages.len() {
            return Err(format!("Page {} does not exist.", page_idx + 1));
        }
        if self.sections.is_empty() {
            // Check the current value before seeding so a rejected command never mutates the
            // document (the legacy global settings govern this page until the seed exists).
            let current_value = self.page_number_value(page_idx);
            if current_value > MAX_PAGE_START_NUMBER {
                return Err(format!(
                    "Cannot start a section at Page {}: its current page number {} exceeds the maximum section start number {}.",
                    page_idx + 1,
                    current_value,
                    MAX_PAGE_START_NUMBER
                ));
            }
            let first_page_id = self.pages[0].id;
            self.sections.push(PageSection {
                start_page_id: first_page_id,
                page_numbering: self.page_numbering,
            });
            if page_idx == 0 {
                self.normalize_sections();
                return Ok(());
            }
        }
        if self.section_index_starting_at_page(page_idx).is_some() {
            return Err(format!("Page {} already starts a section.", page_idx + 1));
        }
        let inherited = self.page_numbering_for_page(page_idx);
        let current_value = self.page_number_value(page_idx);
        if current_value > MAX_PAGE_START_NUMBER {
            return Err(format!(
                "Cannot start a section at Page {}: its current page number {} exceeds the maximum section start number {}.",
                page_idx + 1,
                current_value,
                MAX_PAGE_START_NUMBER
            ));
        }
        let start_page_id = self.pages[page_idx].id;
        self.sections.push(PageSection {
            start_page_id,
            page_numbering: PageNumberingSettings {
                format: inherited.format,
                start_number: current_value,
                // Preserve the visible number: the page already displayed one before the split.
                show_on_first_page: true,
            },
        });
        self.normalize_sections();
        Ok(())
    }

    /// Remove the section start at `page_idx`.
    ///
    /// * Removing the only section restores legacy document-wide numbering, copying that
    ///   section's settings into `page_numbering` so no number changes.
    /// * Removing a later section start makes its pages join the preceding section.
    /// * Removing the Page 1 section start while other sections exist makes the next section
    ///   extend back to Page 1 (its settings then govern the merged range).
    pub fn remove_section_start_at_page(&mut self, page_idx: usize) -> Result<(), String> {
        if self.sections.is_empty() {
            return Err(
                "This document uses document-wide page numbering; there is no section start to remove."
                    .to_string(),
            );
        }
        let Some(section_idx) = self.section_index_starting_at_page(page_idx) else {
            let containing = self
                .section_index_containing_page(page_idx)
                .and_then(|idx| self.section_start_page_idx(idx));
            return Err(match containing {
                Some(start_idx) => format!(
                    "Page {} does not start a section (its section starts on Page {}).",
                    page_idx + 1,
                    start_idx + 1
                ),
                None => format!("Page {} does not start a section.", page_idx + 1),
            });
        };
        if self.sections.len() == 1 {
            self.page_numbering = self.sections[section_idx].page_numbering;
            self.sections.clear();
            return Ok(());
        }
        self.sections.remove(section_idx);
        self.normalize_sections();
        Ok(())
    }

    pub fn apply_color_scheme(&mut self, scheme: ColorSchemeKind) {
        self.color_scheme = scheme;
        let c = scheme.colors();
        for page in &mut self.pages {
            for elem in page.elements.values_mut() {
                match &mut elem.payload {
                    ElementPayload::TextFrame { style, .. } => {
                        if style.bold && style.font_size >= 18.0 {
                            style.color = c[0]; // Primary Headline
                        } else {
                            style.color = c[4]; // Body text
                        }
                    }
                    ElementPayload::Shape {
                        kind, fill, stroke, ..
                    } => {
                        match kind {
                            ShapeKind::Diamond | ShapeKind::Star5 => {
                                *fill = FillStyle::Solid(c[3]);
                                stroke.color = [255, 255, 255, 255];
                            }
                            ShapeKind::Line
                            | ShapeKind::Arrow
                            | ShapeKind::DoubleArrow
                            | ShapeKind::DimensionLine => {
                                stroke.color = c[0];
                            }
                            _ => {
                                if let FillStyle::Solid(_) = fill {
                                    *fill = FillStyle::Solid(c[2]); // Tint background
                                }
                                stroke.color = c[0];
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn create_brochure_template() -> Self {
        let mut first_page = DocumentPage::new(1, "Page 1".to_string());

        let title_elem = LayoutElement {
            id: 101,
            name: "Headline Banner".to_string(),
            x: 36.0_f32,
            y: 44.0_f32,
            width: 540.0_f32,
            height: 60.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "OXIDE STUDIO PUBLISHER".to_string(),
                style: TextStyle {
                    font_size: 26.0_f32,
                    bold: true,
                    color: [0, 110, 220, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 12.0_f32,
                padding_pt: [4.0_f32; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };

        let card_shape = LayoutElement {
            id: 102,
            name: "Editorial Accent Card".to_string(),
            x: 36.0_f32,
            y: 116.0_f32,
            width: 540.0_f32,
            height: 190.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::RoundedRect {
                    corner_radius: 16.0_f32,
                },
                fill: FillStyle::LinearGradient {
                    start_color: [242, 246, 254, 255],
                    end_color: [230, 238, 252, 255],
                    angle_deg: 45.0_f32,
                },
                stroke: StrokeStyle {
                    color: [190, 208, 235, 255],
                    width: 1.5_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                shadow: ShadowEffect {
                    enabled: true,
                    offset_x: 2.0_f32,
                    offset_y: 3.0_f32,
                    blur: 6.0_f32,
                    color: [0, 0, 0, 45],
                },
            },
            smart_connector: None,

            vector_path: None,
        };

        let body_text = LayoutElement {
            id: 103,
            name: "Main Article Flow".to_string(),
            x: 52.0_f32,
            y: 130.0_f32,
            width: 508.0_f32,
            height: 160.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Designed for commercial printing and page production, Oxide Studio Publisher provides high-precision multi-column layout guides, dual drafting rulers, N-up imposition, automated serial numbering, preflight inspection, and native PDF 1.7 export.".to_string(),
                style: TextStyle {
                    font_size: 13.0_f32,
                    line_height_factor: 1.35_f32,
                    color: [35, 40, 50, 255],
                    ..Default::default()
                },
                columns: 2,
                column_gutter_pt: 18.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };

        let spec_table = LayoutElement {
            id: 104,
            name: "Pricing & Specs Table".to_string(),
            x: 36.0_f32,
            y: 324.0_f32,
            width: 540.0_f32,
            height: 90.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: 3,
                cols: 3,
                cells: vec![
                    vec![
                        "Production Tier".into(),
                        "Paper Weight".into(),
                        "Turnaround".into(),
                    ],
                    vec![
                        "Standard Press".into(),
                        "100 lb Gloss".into(),
                        "48 Hours".into(),
                    ],
                    vec![
                        "Deluxe Foil Emboss".into(),
                        "130 lb Silk Linen".into(),
                        "24 Hours Express".into(),
                    ],
                ],
                col_widths: vec![180.0, 180.0, 180.0],
                row_heights: vec![30.0, 30.0, 30.0],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 5.0_f32,
                border_color: [180, 200, 225, 255],
                border_width: 1.0_f32,
                header_fill: Some([220, 235, 252, 255]),
                alt_row_fill: Some([248, 250, 254, 255]),
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
            smart_connector: None,

            vector_path: None,
        };

        let dim_line = LayoutElement {
            id: 105,
            name: "Width Dimension Spec".to_string(),
            x: 36.0_f32,
            y: 430.0_f32,
            width: 540.0_f32,
            height: 24.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 2,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::DimensionLine,
                fill: FillStyle::None,
                stroke: StrokeStyle {
                    color: [0, 102, 204, 255],
                    width: 1.25_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                shadow: ShadowEffect::default(),
            },
            smart_connector: None,

            vector_path: None,
        };

        first_page.elements.insert(title_elem.id, title_elem);
        first_page.elements.insert(card_shape.id, card_shape);
        first_page.elements.insert(body_text.id, body_text);
        first_page.elements.insert(spec_table.id, spec_table);
        first_page.elements.insert(dim_line.id, dim_line);

        // Master Page Setup
        let mut master = DocumentPage::new(0, "Master A".to_string());
        let master_footer = LayoutElement {
            id: 999,
            name: "Master Footer / Running Header".to_string(),
            x: 36.0_f32,
            y: 750.0_f32,
            width: 540.0_f32,
            height: 20.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: true,
            visible: true,
            layer_id: 0,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "OXIDE STUDIO PUBLISHING • CONFIDENTIAL PROOF • PAGE 1".to_string(),
                style: TextStyle {
                    font_size: 9.0_f32,
                    color: [140, 150, 165, 255],
                    align: HorizontalAlign::Center,
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: VerticalAlign::Center,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };
        master.elements.insert(master_footer.id, master_footer);

        let default_layers = vec![
            DocumentLayer {
                id: 0,
                name: "Master Layer".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [120, 120, 120, 255],
            },
            DocumentLayer {
                id: 1,
                name: "Layout & Artwork".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [0, 120, 215, 255],
            },
            DocumentLayer {
                id: 2,
                name: "Annotations & Specs".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [0, 160, 90, 255],
            },
            DocumentLayer {
                id: 3,
                name: "Guides & Slugs".into(),
                visible: true,
                locked: false,
                printable: false,
                color_tag: [220, 90, 40, 255],
            },
        ];

        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            title: "Trifold Marketing Brochure.oxpub".to_string(),
            format: PageFormat::LetterPortrait,
            margins: PageMargins::default(),
            unit_system: UnitSystem::Inches,
            pages: vec![first_page],
            master_page: master,
            show_master_items: true,
            active_page_idx: 0,
            editing_master_page: false,
            // Master footer element uses ID 999, so the next free ID must be above it.
            next_element_id: 1000,
            guides: LayoutGuideSettings::default(),
            color_scheme: ColorSchemeKind::Office,
            user_guides: vec![
                UserGuideLine {
                    orientation: GuideOrientation::Horizontal,
                    position_pt: 116.0_f32,
                },
                UserGuideLine {
                    orientation: GuideOrientation::Vertical,
                    position_pt: 306.0_f32,
                },
            ],
            layers: default_layers,
            active_layer_id: 1,
            page_numbering: PageNumberingSettings::default(),
            sections: Vec::new(),
            print_setup: None,
            element_groups: BTreeMap::new(),
            csv_headers: Vec::new(),
            csv_rows: Vec::new(),
            author: Some("Dan Borja".to_string()),
            text_styles: Vec::new(),
            character_styles: Vec::new(),
            chart_groups: BTreeMap::new(),
            symbols: BTreeMap::new(),
            symbol_groups: BTreeMap::new(),
            anchors: BTreeMap::new(),
            endnotes: BTreeMap::new(),
            endnote_page_local_numbering: false,
            hyperlinks: BTreeMap::new(),
            cell_hyperlinks: BTreeMap::new(),
            shape_overlays: BTreeMap::new(),
            luts: BTreeMap::new(),
        }
    }

    pub fn create_tent_card_flyer() -> Self {
        let mut first_page = DocumentPage::new(1, "Tent-Card Flyer".to_string());

        // TOP HALF: Inverted 180° for folded table / tent-card display
        let top_banner = LayoutElement {
            id: 301,
            name: "Top Face Headline (180° Inverted)".to_string(),
            x: 36.0_f32,
            y: 40.0_f32,
            width: 540.0_f32,
            height: 80.0_f32,
            rotation_deg: 180.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "EXCLUSIVE SALON PROMOTION\nBook Online & Save Today".to_string(),
                style: TextStyle {
                    font_size: 22.0_f32,
                    bold: true,
                    color: [0, 102, 204, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 12.0_f32,
                padding_pt: [4.0_f32; 4],
                vertical_align: VerticalAlign::Center,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };

        let promo_badge = LayoutElement {
            id: 302,
            name: "Special Promo Badge".to_string(),
            x: 430.0_f32,
            y: 120.0_f32,
            width: 130.0_f32,
            height: 60.0_f32,
            rotation_deg: 180.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::RoundedRect {
                    corner_radius: 8.0_f32,
                },
                fill: FillStyle::Solid([220, 35, 45, 255]),
                stroke: StrokeStyle {
                    color: [255, 255, 255, 255],
                    width: 2.0_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                shadow: ShadowEffect {
                    enabled: true,
                    offset_x: 3.0_f32,
                    offset_y: 3.0_f32,
                    blur: 6.0_f32,
                    color: [0, 0, 0, 60],
                },
            },
            smart_connector: None,

            vector_path: None,
        };

        // Center Fold Score Line
        let fold_line = LayoutElement {
            id: 303,
            name: "Center Score / Fold Line".to_string(),
            x: 36.0_f32,
            y: 396.0_f32, // Exactly halfway on 792 pt letter
            width: 540.0_f32,
            height: 1.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: true,
            visible: true,
            layer_id: 3,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Line,
                fill: FillStyle::None,
                stroke: StrokeStyle {
                    color: [160, 170, 185, 255],
                    width: 1.0_f32,
                    dashed: true,
                    dotted: false,
                    dash_pattern: DashPattern::Dash,
                },
                shadow: ShadowEffect {
                    enabled: false,
                    offset_x: 0.0_f32,
                    offset_y: 0.0_f32,
                    blur: 0.0_f32,
                    color: [0, 0, 0, 0],
                },
            },
            smart_connector: None,

            vector_path: None,
        };

        // BOTTOM HALF: Standard 0° orientation
        let bottom_banner = LayoutElement {
            id: 304,
            name: "Bottom Face Headline".to_string(),
            x: 36.0_f32,
            y: 430.0_f32,
            width: 540.0_f32,
            height: 70.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "PREMIUM STYLING & TREATMENTS\nValid for all new & returning clients"
                    .to_string(),
                style: TextStyle {
                    font_size: 20.0_f32,
                    bold: true,
                    color: [0, 102, 204, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 12.0_f32,
                padding_pt: [4.0_f32; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };

        let bottom_table = LayoutElement {
            id: 305,
            name: "Service Price Matrix".to_string(),
            x: 36.0_f32,
            y: 520.0_f32,
            width: 540.0_f32,
            height: 180.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: 4,
                cols: 3,
                cells: vec![
                    vec![
                        "Service Package".to_string(),
                        "Duration".to_string(),
                        "Price".to_string(),
                    ],
                    vec![
                        "Express Cut & Blowdry".to_string(),
                        "30 mins".to_string(),
                        "$45.00".to_string(),
                    ],
                    vec![
                        "Full Balayage & Gloss".to_string(),
                        "90 mins".to_string(),
                        "$140.00".to_string(),
                    ],
                    vec![
                        "Keratin Smoothing Treatment".to_string(),
                        "120 mins".to_string(),
                        "$185.00".to_string(),
                    ],
                ],
                col_widths: vec![180.0, 240.0, 120.0],
                row_heights: vec![22.0, 20.0, 20.0, 20.0],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 6.0_f32,
                border_color: [200, 215, 235, 255],
                border_width: 1.0_f32,
                header_fill: Some([0, 102, 204, 255]),
                alt_row_fill: Some([245, 248, 255, 255]),
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
            smart_connector: None,

            vector_path: None,
        };

        first_page.elements.insert(top_banner.id, top_banner);
        first_page.elements.insert(promo_badge.id, promo_badge);
        first_page.elements.insert(fold_line.id, fold_line);
        first_page.elements.insert(bottom_banner.id, bottom_banner);
        first_page.elements.insert(bottom_table.id, bottom_table);

        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            title: "A5 Tent-Card Promotional Flyer.oxpub".to_string(),
            format: PageFormat::LetterPortrait,
            margins: PageMargins::default(),
            unit_system: UnitSystem::Inches,
            pages: vec![first_page],
            master_page: DocumentPage::new(999, "Master A".to_string()),
            show_master_items: true,
            active_page_idx: 0,
            editing_master_page: false,
            next_element_id: 306,
            guides: LayoutGuideSettings::default(),
            user_guides: vec![UserGuideLine {
                orientation: GuideOrientation::Horizontal,
                position_pt: 396.0_f32,
            }],
            layers: vec![
                DocumentLayer {
                    id: 0,
                    name: "Master Layer".to_string(),
                    visible: true,
                    locked: false,
                    printable: true,
                    color_tag: [120, 120, 120, 255],
                },
                DocumentLayer {
                    id: 1,
                    name: "Layout & Artwork".to_string(),
                    visible: true,
                    locked: false,
                    printable: true,
                    color_tag: [0, 120, 215, 255],
                },
                DocumentLayer {
                    id: 2,
                    name: "Annotations & Specs".to_string(),
                    visible: true,
                    locked: false,
                    printable: true,
                    color_tag: [0, 160, 90, 255],
                },
                DocumentLayer {
                    id: 3,
                    name: "Guides & Score Lines".to_string(),
                    visible: true,
                    locked: true,
                    printable: false,
                    color_tag: [220, 90, 40, 255],
                },
            ],
            active_layer_id: 1,
            color_scheme: ColorSchemeKind::Office,
            page_numbering: PageNumberingSettings::default(),
            sections: Vec::new(),
            print_setup: None,
            element_groups: BTreeMap::new(),
            csv_headers: Vec::new(),
            csv_rows: Vec::new(),
            author: Some("Dan Borja".to_string()),
            text_styles: Vec::new(),
            character_styles: Vec::new(),
            chart_groups: BTreeMap::new(),
            symbols: BTreeMap::new(),
            symbol_groups: BTreeMap::new(),
            anchors: BTreeMap::new(),
            endnotes: BTreeMap::new(),
            endnote_page_local_numbering: false,
            hyperlinks: BTreeMap::new(),
            cell_hyperlinks: BTreeMap::new(),
            shape_overlays: BTreeMap::new(),
            luts: BTreeMap::new(),
        }
    }

    pub fn create_business_card_matrix() -> Self {
        let mut first_page = DocumentPage::new(1, "Card 1".to_string());

        let bg_card = LayoutElement {
            id: 201,
            name: "Card Background".to_string(),
            x: 0.0_f32,
            y: 0.0_f32,
            width: 252.0_f32,
            height: 144.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle {
                    corner_radius: 0.0_f32,
                },
                fill: FillStyle::LinearGradient {
                    start_color: [20, 25, 35, 255],
                    end_color: [35, 45, 65, 255],
                    angle_deg: 135.0_f32,
                },
                stroke: StrokeStyle {
                    color: [0, 110, 220, 255],
                    width: 2.0_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                shadow: ShadowEffect::default(),
            },
            smart_connector: None,

            vector_path: None,
        };

        let card_name = LayoutElement {
            id: 202,
            name: "Executive Name".to_string(),
            x: 18.0_f32,
            y: 22.0_f32,
            width: 216.0_f32,
            height: 32.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "ALEXANDER VANE".to_string(),
                style: TextStyle {
                    font_size: 15.0_f32,
                    bold: true,
                    color: [255, 255, 255, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };

        let card_title = LayoutElement {
            id: 203,
            name: "Job Title".to_string(),
            x: 18.0_f32,
            y: 48.0_f32,
            width: 216.0_f32,
            height: 20.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Director of Production".to_string(),
                style: TextStyle {
                    font_size: 9.5_f32,
                    color: [0, 180, 240, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };

        first_page.elements.insert(bg_card.id, bg_card);
        first_page.elements.insert(card_name.id, card_name);
        first_page.elements.insert(card_title.id, card_title);

        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            title: "Calling Card Matrix (N-Up).oxpub".to_string(),
            format: PageFormat::BusinessCardUS,
            margins: PageMargins {
                top: 12.0_f32,
                bottom: 12.0_f32,
                inside_left: 12.0_f32,
                outside_right: 12.0_f32,
                bleed: 9.0_f32,
            },
            unit_system: UnitSystem::Inches,
            pages: vec![first_page],
            master_page: DocumentPage::new(0, "Master".into()),
            show_master_items: false,
            active_page_idx: 0,
            editing_master_page: false,
            next_element_id: 204,
            guides: LayoutGuideSettings {
                show_margins: true,
                show_columns: false,
                columns_count: 1,
                column_gutter_pt: 0.0_f32,
                show_center_guides: true,
                show_baseline_guides: false,
                baseline_spacing_pt: 10.0_f32,
                show_bleed: true,
                snap_to_guides: true,
                show_user_guides: true,
                row_guides_count: 1,
                row_gutter_pt: 0.0_f32,
                show_row_center_guides: false,
            },
            user_guides: Vec::new(),
            layers: vec![DocumentLayer {
                id: 1,
                name: "Default".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [0, 120, 215, 255],
            }],
            active_layer_id: 1,
            color_scheme: ColorSchemeKind::Office,
            page_numbering: PageNumberingSettings::default(),
            sections: Vec::new(),
            print_setup: None,
            element_groups: BTreeMap::new(),
            csv_headers: Vec::new(),
            csv_rows: Vec::new(),
            author: Some("Dan Borja".to_string()),
            text_styles: Vec::new(),
            character_styles: Vec::new(),
            chart_groups: BTreeMap::new(),
            symbols: BTreeMap::new(),
            symbol_groups: BTreeMap::new(),
            anchors: BTreeMap::new(),
            endnotes: BTreeMap::new(),
            endnote_page_local_numbering: false,
            hyperlinks: BTreeMap::new(),
            cell_hyperlinks: BTreeMap::new(),
            shape_overlays: BTreeMap::new(),
            luts: BTreeMap::new(),
        }
    }

    pub fn create_decal_template() -> Self {
        let mut pages = Vec::new();
        for p in 0..5 {
            let mut page = DocumentPage::new((p + 1) as u64, format!("Decal {}", p + 1));

            let border_decal = LayoutElement {
                id: (p * 10 + 1) as u64,
                name: "Decal Cut Boundary".to_string(),
                x: 12.0_f32,
                y: 12.0_f32,
                width: 300.0_f32,
                height: 264.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::Shape {
                    kind: ShapeKind::RoundedRect {
                        corner_radius: 14.0_f32,
                    },
                    fill: FillStyle::Solid([255, 255, 255, 255]),
                    stroke: StrokeStyle {
                        color: [195, 20, 110, 255],
                        width: 3.5_f32,
                        dashed: false,
                        dotted: false,
                        dash_pattern: DashPattern::Solid,
                    },
                    shadow: ShadowEffect {
                        enabled: true,
                        offset_x: 2.0_f32,
                        offset_y: 3.0_f32,
                        blur: 5.0_f32,
                        color: [0, 0, 0, 50],
                    },
                },
                smart_connector: None,

                vector_path: None,
            };

            let header_bg = LayoutElement {
                id: (p * 10 + 2) as u64,
                name: "Header Banner".to_string(),
                x: 18.0_f32,
                y: 18.0_f32,
                width: 288.0_f32,
                height: 40.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::Shape {
                    kind: ShapeKind::Rectangle {
                        corner_radius: 4.0_f32,
                    },
                    fill: FillStyle::Solid([160, 20, 30, 255]),
                    stroke: StrokeStyle {
                        color: [220, 160, 20, 255],
                        width: 1.5_f32,
                        dashed: false,
                        dotted: false,
                        dash_pattern: DashPattern::Solid,
                    },
                    shadow: ShadowEffect::default(),
                },
                smart_connector: None,

                vector_path: None,
            };

            let header_text = LayoutElement {
                id: (p * 10 + 3) as u64,
                name: "Header Text".to_string(),
                x: 20.0_f32,
                y: 22.0_f32,
                width: 284.0_f32,
                height: 32.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::TextFrame {
                    text: "DELIVERY VEHICLES".to_string(),
                    style: TextStyle {
                        font_size: 21.0_f32,
                        bold: true,
                        color: [255, 255, 255, 255],
                        align: HorizontalAlign::Center,
                        ..Default::default()
                    },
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
                    auto_size: TextAutoSize::Fixed,
                    first_line_indent_pt: 0.0,
                    text_path: None,
                },
                smart_connector: None,

                vector_path: None,
            };

            let year_text = LayoutElement {
                id: (p * 10 + 4) as u64,
                name: "Year 2027".to_string(),
                x: 24.0_f32,
                y: 56.0_f32,
                width: 276.0_f32,
                height: 70.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::TextFrame {
                    text: "2027".to_string(),
                    style: TextStyle {
                        font_size: 58.0_f32,
                        bold: true,
                        color: [210, 25, 120, 255],
                        align: HorizontalAlign::Center,
                        ..Default::default()
                    },
                    columns: 1,
                    column_gutter_pt: 0.0_f32,
                    padding_pt: [0.0_f32; 4],
                    vertical_align: VerticalAlign::Center,
                    is_overset: false,
                    paragraph_style_id: None,
                    runs: Vec::new(),
                    hyphenate: false,
                    flow_prev: None,
                    flow_next: None,
                    artistic: false,
                    auto_size: TextAutoSize::Fixed,
                    first_line_indent_pt: 0.0,
                    text_path: None,
                },
                smart_connector: None,

                vector_path: None,
            };

            let serial_tag = LayoutElement {
                id: (p * 10 + 5) as u64,
                name: "Serial Tag".to_string(),
                x: 28.0_f32,
                y: 132.0_f32,
                width: 105.0_f32,
                height: 24.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::Shape {
                    kind: ShapeKind::Rectangle {
                        corner_radius: 2.0_f32,
                    },
                    fill: FillStyle::Solid([10, 75, 155, 255]),
                    stroke: StrokeStyle {
                        color: [255, 255, 255, 255],
                        width: 1.0_f32,
                        dashed: false,
                        dotted: false,
                        dash_pattern: DashPattern::Solid,
                    },
                    shadow: ShadowEffect::default(),
                },
                smart_connector: None,

                vector_path: None,
            };

            let serial_tag_text = LayoutElement {
                id: (p * 10 + 6) as u64,
                name: "Serial Tag Text".to_string(),
                x: 28.0_f32,
                y: 134.0_f32,
                width: 105.0_f32,
                height: 20.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::TextFrame {
                    text: "SERIAL NO.".to_string(),
                    style: TextStyle {
                        font_size: 13.0_f32,
                        bold: true,
                        color: [255, 255, 255, 255],
                        align: HorizontalAlign::Center,
                        ..Default::default()
                    },
                    columns: 1,
                    column_gutter_pt: 0.0_f32,
                    padding_pt: [1.0_f32; 4],
                    vertical_align: VerticalAlign::Center,
                    is_overset: false,
                    paragraph_style_id: None,
                    runs: Vec::new(),
                    hyphenate: false,
                    flow_prev: None,
                    flow_next: None,
                    artistic: false,
                    auto_size: TextAutoSize::Fixed,
                    first_line_indent_pt: 0.0,
                    text_path: None,
                },
                smart_connector: None,

                vector_path: None,
            };

            let serial_num_box = LayoutElement {
                id: (p * 10 + 7) as u64,
                name: "Auto Serial Number Box".to_string(),
                x: 138.0_f32,
                y: 126.0_f32,
                width: 154.0_f32,
                height: 36.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::TextFrame {
                    text: "{#serial}".to_string(),
                    style: TextStyle {
                        font_size: 32.0_f32,
                        bold: true,
                        color: [180, 20, 20, 255],
                        align: HorizontalAlign::Center,
                        ..Default::default()
                    },
                    columns: 1,
                    column_gutter_pt: 0.0_f32,
                    padding_pt: [1.0_f32; 4],
                    vertical_align: VerticalAlign::Center,
                    is_overset: false,
                    paragraph_style_id: None,
                    runs: Vec::new(),
                    hyphenate: false,
                    flow_prev: None,
                    flow_next: None,
                    artistic: false,
                    auto_size: TextAutoSize::Fixed,
                    first_line_indent_pt: 0.0,
                    text_path: None,
                },
                smart_connector: None,

                vector_path: None,
            };

            let van_text = LayoutElement {
                id: (p * 10 + 8) as u64,
                name: "Vehicle Class VAN".to_string(),
                x: 20.0_f32,
                y: 160.0_f32,
                width: 284.0_f32,
                height: 22.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::TextFrame {
                    text: "VAN".to_string(),
                    style: TextStyle {
                        font_size: 16.0_f32,
                        bold: true,
                        color: [0, 135, 60, 255],
                        align: HorizontalAlign::Center,
                        ..Default::default()
                    },
                    columns: 1,
                    column_gutter_pt: 0.0_f32,
                    padding_pt: [0.0_f32; 4],
                    vertical_align: VerticalAlign::Center,
                    is_overset: false,
                    paragraph_style_id: None,
                    runs: Vec::new(),
                    hyphenate: false,
                    flow_prev: None,
                    flow_next: None,
                    artistic: false,
                    auto_size: TextAutoSize::Fixed,
                    first_line_indent_pt: 0.0,
                    text_path: None,
                },
                smart_connector: None,

                vector_path: None,
            };

            let logo_pic = LayoutElement {
                id: (p * 10 + 9) as u64,
                name: "City Seal & Official Insignia".to_string(),
                x: 28.0_f32,
                y: 184.0_f32,
                width: 268.0_f32,
                height: 48.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::PictureFrame {
                    asset_name: "bulacan_seals_and_badges.png".to_string(),
                    image_path: None,
                    effective_dpi: 300,
                    caption: "Official City Seals".into(),
                    alt_text: String::new(),
                    decorative: false,
                    stroke: StrokeStyle {
                        color: [200, 205, 215, 255],
                        width: 1.0_f32,
                        dashed: false,
                        dotted: false,
                        dash_pattern: DashPattern::Solid,
                    },
                    fill: FillStyle::Solid([248, 250, 254, 255]),
                    corner_radius: 4.0_f32,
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

            let footer_text = LayoutElement {
                id: (p * 10 + 10) as u64,
                name: "Ordinance Footer".to_string(),
                x: 20.0_f32,
                y: 238.0_f32,
                width: 284.0_f32,
                height: 22.0_f32,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::TextFrame {
                    text: "City Ordinance No. C-011 - Series of 2012".to_string(),
                    style: TextStyle {
                        font_size: 9.5_f32,
                        bold: true,
                        color: [30, 35, 45, 255],
                        align: HorizontalAlign::Center,
                        ..Default::default()
                    },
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
                    auto_size: TextAutoSize::Fixed,
                    first_line_indent_pt: 0.0,
                    text_path: None,
                },
                smart_connector: None,

                vector_path: None,
            };

            page.elements.insert(border_decal.id, border_decal);
            page.elements.insert(header_bg.id, header_bg);
            page.elements.insert(header_text.id, header_text);
            page.elements.insert(year_text.id, year_text);
            page.elements.insert(serial_tag.id, serial_tag);
            page.elements.insert(serial_tag_text.id, serial_tag_text);
            page.elements.insert(serial_num_box.id, serial_num_box);
            page.elements.insert(van_text.id, van_text);
            page.elements.insert(logo_pic.id, logo_pic);
            page.elements.insert(footer_text.id, footer_text);

            pages.push(page);
        }

        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            title: "dv-stickers-2027-VAN.oxpub".to_string(),
            format: PageFormat::VehicleDecal,
            margins: PageMargins {
                top: 12.0_f32,
                bottom: 12.0_f32,
                inside_left: 12.0_f32,
                outside_right: 12.0_f32,
                bleed: 9.0_f32,
            },
            unit_system: UnitSystem::Inches,
            pages,
            master_page: DocumentPage::new(0, "Master".into()),
            show_master_items: false,
            active_page_idx: 0,
            editing_master_page: false,
            next_element_id: 100,
            guides: LayoutGuideSettings {
                show_margins: true,
                show_columns: false,
                columns_count: 1,
                column_gutter_pt: 0.0_f32,
                show_center_guides: true,
                show_baseline_guides: false,
                baseline_spacing_pt: 12.0_f32,
                show_bleed: true,
                snap_to_guides: true,
                show_user_guides: true,
                row_guides_count: 1,
                row_gutter_pt: 0.0_f32,
                show_row_center_guides: false,
            },
            user_guides: Vec::new(),
            layers: vec![DocumentLayer {
                id: 1,
                name: "Decal Artwork".into(),
                visible: true,
                locked: false,
                printable: true,
                color_tag: [195, 20, 110, 255],
            }],
            active_layer_id: 1,
            color_scheme: ColorSchemeKind::Office,
            page_numbering: PageNumberingSettings {
                format: PageNumberFormat::ZeroPadded5,
                start_number: 601,
                show_on_first_page: true,
            },
            sections: Vec::new(),
            print_setup: None,
            element_groups: BTreeMap::new(),
            csv_headers: Vec::new(),
            csv_rows: Vec::new(),
            author: Some("Dan Borja".to_string()),
            text_styles: Vec::new(),
            character_styles: Vec::new(),
            chart_groups: BTreeMap::new(),
            symbols: BTreeMap::new(),
            symbol_groups: BTreeMap::new(),
            anchors: BTreeMap::new(),
            endnotes: BTreeMap::new(),
            endnote_page_local_numbering: false,
            hyperlinks: BTreeMap::new(),
            cell_hyperlinks: BTreeMap::new(),
            shape_overlays: BTreeMap::new(),
            luts: BTreeMap::new(),
        }
    }
}

// ============================================================================
// 5. UNIT TESTS — MODEL / DATA INTEGRITY
// ============================================================================

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    fn blank_doc() -> PublisherDocument {
        PublisherDocument::create_blank_document(PageFormat::LetterPortrait)
    }

    fn doc_with_pages(count: usize) -> PublisherDocument {
        let mut doc = blank_doc();
        doc.pages.clear();
        for i in 0..count {
            doc.pages
                .push(DocumentPage::new((i + 1) as u64, format!("Page {}", i + 1)));
        }
        doc
    }

    #[test]
    fn photo_and_small_paper_formats_have_expected_dimensions_and_labels() {
        let inch = POINTS_PER_INCH;
        let mm = POINTS_PER_MM;
        let cases = [
            (
                PageFormat::Photo3RPortrait,
                3.5_f32 * inch,
                5.0_f32 * inch,
                "3R Photo",
            ),
            (
                PageFormat::Photo3RLandscape,
                5.0_f32 * inch,
                3.5_f32 * inch,
                "3R Photo Landscape",
            ),
            (
                PageFormat::Photo4RPortrait,
                4.0_f32 * inch,
                6.0_f32 * inch,
                "4R Photo",
            ),
            (
                PageFormat::Photo4RLandscape,
                6.0_f32 * inch,
                4.0_f32 * inch,
                "4R Photo Landscape",
            ),
            (
                PageFormat::Photo5RPortrait,
                5.0_f32 * inch,
                7.0_f32 * inch,
                "5R Photo",
            ),
            (
                PageFormat::Photo5RLandscape,
                7.0_f32 * inch,
                5.0_f32 * inch,
                "5R Photo Landscape",
            ),
            (
                PageFormat::Photo8RPortrait,
                8.0_f32 * inch,
                10.0_f32 * inch,
                "8R Photo",
            ),
            (
                PageFormat::Photo8RLandscape,
                10.0_f32 * inch,
                8.0_f32 * inch,
                "8R Photo Landscape",
            ),
            (
                PageFormat::Photo10RPortrait,
                10.0_f32 * inch,
                12.0_f32 * inch,
                "10R Photo",
            ),
            (
                PageFormat::Photo10RLandscape,
                12.0_f32 * inch,
                10.0_f32 * inch,
                "10R Photo Landscape",
            ),
            (
                PageFormat::A5Portrait,
                148.0_f32 * mm,
                210.0_f32 * mm,
                "A5 Portrait",
            ),
            (
                PageFormat::A5Landscape,
                210.0_f32 * mm,
                148.0_f32 * mm,
                "A5 Landscape",
            ),
            (
                PageFormat::A6Portrait,
                105.0_f32 * mm,
                148.0_f32 * mm,
                "A6 Portrait",
            ),
            (
                PageFormat::A6Landscape,
                148.0_f32 * mm,
                105.0_f32 * mm,
                "A6 Landscape",
            ),
            (
                PageFormat::PvcIdSheet,
                200.0_f32 * mm,
                300.0_f32 * mm,
                "PVC ID Sheet",
            ),
            (
                PageFormat::PvcIdSheetLandscape,
                300.0_f32 * mm,
                200.0_f32 * mm,
                "PVC ID Sheet Landscape",
            ),
        ];
        for (format, width, height, label) in cases {
            let dim = format.dimensions_pt();
            assert!((dim.x - width).abs() < 1e-3_f32, "{format:?} width");
            assert!((dim.y - height).abs() < 1e-3_f32, "{format:?} height");
            assert!(
                format.label().contains(label),
                "{format:?} label {}",
                format.label()
            );
        }
        assert_eq!(
            PageFormat::Custom {
                width_pt: 4.0_f32 * inch,
                height_pt: 6.0_f32 * inch,
            }
            .normalize_standard(),
            PageFormat::Photo4RPortrait
        );
        assert_eq!(
            PageFormat::Custom {
                width_pt: 148.0_f32 * mm,
                height_pt: 210.0_f32 * mm,
            }
            .normalize_standard(),
            PageFormat::A5Portrait
        );
        assert_eq!(
            PageFormat::Custom {
                width_pt: 105.0_f32 * mm,
                height_pt: 148.0_f32 * mm,
            }
            .normalize_standard(),
            PageFormat::A6Portrait
        );
        assert_eq!(
            PageFormat::Custom {
                width_pt: 200.0_f32 * mm,
                height_pt: 300.0_f32 * mm,
            }
            .normalize_standard(),
            PageFormat::PvcIdSheet
        );
        assert_eq!(
            PageFormat::Custom {
                width_pt: 300.0_f32 * mm,
                height_pt: 200.0_f32 * mm,
            }
            .normalize_standard(),
            PageFormat::PvcIdSheetLandscape
        );
        assert_eq!(
            PageFormat::PvcIdSheet.label_in_unit(UnitSystem::Millimeters),
            "PVC ID Sheet (200.0 × 300.0 mm)"
        );
        assert_eq!(
            PageFormat::Custom {
                width_pt: 300.0_f32 * mm,
                height_pt: 200.0_f32 * mm,
            }
            .name(),
            "PVC ID Sheet Landscape"
        );
        assert_eq!(
            PageFormat::A4Portrait.label_in_unit(UnitSystem::Millimeters),
            "A4 Portrait (210.0 × 297.0 mm)"
        );
        assert_eq!(
            PageFormat::Photo3RPortrait.label_in_unit(UnitSystem::Inches),
            "3R Photo (3.50 × 5.00 in)"
        );
        assert_eq!(
            PageFormat::Custom {
                width_pt: 4.0_f32 * inch,
                height_pt: 6.0_f32 * inch,
            }
            .name(),
            "4R Photo"
        );
        assert_eq!(
            PageFormat::Custom {
                width_pt: 4.0_f32 * inch,
                height_pt: 6.0_f32 * inch,
            }
            .label_in_unit(UnitSystem::Centimeters),
            "4R Photo (10.16 × 15.24 cm)"
        );
    }

    fn numbering(
        format: PageNumberFormat,
        start_number: u32,
        show_on_first_page: bool,
    ) -> PageNumberingSettings {
        PageNumberingSettings {
            format,
            start_number,
            show_on_first_page,
        }
    }

    /// Append a section starting at `page_idx` without running normalization.
    fn add_section(doc: &mut PublisherDocument, page_idx: usize, settings: PageNumberingSettings) {
        let start_page_id = doc.pages[page_idx].id;
        doc.sections.push(PageSection {
            start_page_id,
            page_numbering: settings,
        });
    }

    fn text_element(id: ElementId, text: &str, width: f32, height: f32) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Text {}", id),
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
                style: TextStyle {
                    font_size: 14.0,
                    line_height_factor: 1.25,
                    ..Default::default()
                },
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
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn rectangle_element(
        id: ElementId,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rotation_deg: f32,
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Shape {}", id),
            x,
            y,
            width: w,
            height: h,
            rotation_deg,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle { corner_radius: 0.0 },
                fill: FillStyle::Solid([200, 200, 200, 255]),
                stroke: StrokeStyle {
                    width: 1.0,
                    ..Default::default()
                },
                shadow: ShadowEffect::default(),
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn table_element(
        id: ElementId,
        rows: usize,
        cols: usize,
        cells: Vec<Vec<String>>,
        col_widths: Vec<f32>,
        row_heights: Vec<f32>,
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Table {}", id),
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 100.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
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
            smart_connector: None,

            vector_path: None,
        }
    }

    fn picture_element(
        id: ElementId,
        path: Option<&str>,
        width: f32,
        height: f32,
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Picture {}", id),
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
            payload: ElementPayload::PictureFrame {
                asset_name: "asset.png".to_string(),
                image_path: path.map(|p| p.to_string()),
                effective_dpi: 300,
                caption: String::new(),
                // Preflight tests that are not about accessibility start with alt text so the
                // advisory "Image Missing Alt Text" issue does not add noise to their fixtures.
                alt_text: "Test image".to_string(),
                decorative: false,
                fill: FillStyle::None,
                stroke: StrokeStyle::default(),
                corner_radius: 0.0,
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
        }
    }

    fn set_picture_accessibility(elem: &mut LayoutElement, alt: &str, decorative: bool) {
        if let ElementPayload::PictureFrame {
            alt_text,
            decorative: is_decorative,
            ..
        } = &mut elem.payload
        {
            *alt_text = alt.to_string();
            *is_decorative = decorative;
        }
    }

    fn settings_with_range(range: &str) -> PrintSetupSettings {
        let mut settings = PrintSetupSettings::default();
        settings.print_all_pages = false;
        settings.page_range_text = range.to_string();
        settings
    }

    fn max_element_id(doc: &PublisherDocument) -> ElementId {
        let pages = doc
            .pages
            .iter()
            .flat_map(|page| page.elements.keys().copied());
        let master = doc.master_page.elements.keys().copied();
        pages.chain(master).max().unwrap_or(0)
    }

    // ------------------------------------------------------------------
    // Page range parsing
    // ------------------------------------------------------------------

    #[test]
    fn page_range_validation_accepts_valid_ranges() {
        assert_eq!(
            settings_with_range("1-3, 5")
                .validate_page_range(6)
                .unwrap(),
            vec![0, 1, 2, 4]
        );
        assert_eq!(
            settings_with_range("2").validate_page_range(2).unwrap(),
            vec![1]
        );
        assert_eq!(
            settings_with_range(" 2 ; 4-5 ")
                .validate_page_range(5)
                .unwrap(),
            vec![1, 3, 4]
        );
        assert_eq!(
            settings_with_range("3-3").validate_page_range(3).unwrap(),
            vec![2]
        );
        // Duplicates collapse and the result is sorted; trailing separators are tolerated.
        assert_eq!(
            settings_with_range("4, 2, 2-3,")
                .validate_page_range(4)
                .unwrap(),
            vec![1, 2, 3]
        );
        assert_eq!(
            settings_with_range("1, 2,").validate_page_range(4).unwrap(),
            vec![0, 1]
        );
    }

    #[test]
    fn page_range_validation_rejects_bad_ranges() {
        assert!(settings_with_range("").validate_page_range(5).is_err());
        assert!(settings_with_range("   ,, ; ")
            .validate_page_range(5)
            .is_err());
        assert!(settings_with_range("abc").validate_page_range(5).is_err());
        assert!(settings_with_range("1-").validate_page_range(5).is_err());
        assert!(settings_with_range("-3").validate_page_range(5).is_err());
        assert!(settings_with_range("0-2").validate_page_range(5).is_err());
        assert!(settings_with_range("4-2").validate_page_range(5).is_err());
        assert!(settings_with_range("1-6").validate_page_range(5).is_err());
        assert!(settings_with_range("7").validate_page_range(5).is_err());
        assert!(settings_with_range("1-2-3").validate_page_range(5).is_err());
        assert!(settings_with_range("1").validate_page_range(0).is_err());

        // Invalid ranges must never silently fall back to "all pages".
        assert!(settings_with_range("nonsense")
            .parse_range_indices(5)
            .is_empty());
        assert!(settings_with_range("9-12")
            .parse_range_indices(5)
            .is_empty());
        assert!(settings_with_range("5-2").parse_range_indices(5).is_empty());

        // ... while print_all_pages still selects everything (including an empty document).
        let mut all = settings_with_range("");
        all.print_all_pages = true;
        assert_eq!(all.validate_page_range(3).unwrap(), vec![0, 1, 2]);
        assert_eq!(all.parse_range_indices(3), vec![0, 1, 2]);
        assert!(all.validate_page_range(0).unwrap().is_empty());
    }

    // ------------------------------------------------------------------
    // Serialization compatibility / schema defaults
    // ------------------------------------------------------------------

    #[test]
    fn print_setup_page_range_roundtrips_as_string() {
        let mut settings = PrintSetupSettings::default();
        settings.print_all_pages = false;
        settings.page_range_text = "1-3, 5".to_string();
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(
            json["page_range_text"],
            serde_json::Value::String("1-3, 5".to_string())
        );
        let decoded: PrintSetupSettings = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.page_range_text, "1-3, 5");
        assert_eq!(decoded, settings);
    }

    #[test]
    fn print_setup_deserializes_legacy_byte_array_and_missing_fields() {
        // Legacy [u8; 32] NUL-padded "1-3"; old files had no print_dpi / mirror_image.
        let mut bytes = vec![b'1', b'-', b'3'];
        bytes.resize(32, 0);
        let json = serde_json::json!({
            "target_paper": "LetterPortrait",
            "print_all_pages": false,
            "page_range_text": bytes,
        });
        let decoded: PrintSetupSettings = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.page_range_text, "1-3");
        assert_eq!(decoded.print_dpi, 300.0);
        assert!(!decoded.mirror_image);
        assert_eq!(decoded.target_paper, PageFormat::LetterPortrait);

        // Empty legacy buffer -> empty string.
        let json = serde_json::json!({ "page_range_text": vec![0u8; 32] });
        let decoded: PrintSetupSettings = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.page_range_text, "");

        // Corrupt trailing bytes are decoded lossily: the document still opens and the malformed
        // range is reported later by validate_page_range instead of failing deserialization.
        let mut corrupt = vec![b'1', b'-', b'3', 0xFF];
        corrupt.resize(32, 0);
        let decoded: PrintSetupSettings = serde_json::from_value(serde_json::json!({
            "print_all_pages": false,
            "page_range_text": corrupt,
        }))
        .unwrap();
        assert!(decoded.page_range_text.starts_with("1-3"));
        assert!(decoded.validate_page_range(5).is_err());

        // Completely empty object -> defaults.
        let decoded: PrintSetupSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(decoded, PrintSetupSettings::default());
    }

    #[test]
    fn legacy_document_fields_default_gracefully() {
        // Minimal old-format document: no schema_version, no guides fields, no margins.bleed,
        // no layer.printable, no new picture-frame fields.
        let legacy = serde_json::json!({
            "title": "Legacy Doc",
            "format": "LetterPortrait",
            "margins": { "top": 36.0, "bottom": 36.0, "inside_left": 36.0, "outside_right": 36.0 },
            "pages": [{
                "id": 1,
                "label": "Page 1",
                "elements": {
                    "5": {
                        "id": 5,
                        "name": "Old Pic",
                        "x": 10.0,
                        "y": 20.0,
                        "width": 100.0,
                        "height": 80.0,
                        "payload": {
                            "PictureFrame": {
                                "asset_name": "old.png",
                                "image_path": null,
                                "effective_dpi": 300,
                                "stroke": { "color": [0, 0, 0, 255], "width": 1.0, "dashed": false, "dotted": false },
                                "fill": "None"
                            }
                        }
                    }
                }
            }],
            "master_page": { "id": 0, "label": "Master A", "elements": {} },
            "next_element_id": 6,
            "layers": [{ "id": 1, "name": "Layout", "visible": true, "locked": false, "color_tag": [0, 120, 215, 255] }],
            "active_layer_id": 1,
        });
        let mut doc: PublisherDocument = serde_json::from_value(legacy).unwrap();
        assert_eq!(doc.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(doc.margins.bleed, DEFAULT_BLEED_PT);
        assert!(doc.guides.show_margins);
        assert_eq!(doc.guides.columns_count, 2);
        assert_eq!(doc.layers.len(), 1);
        assert!(doc.layers[0].printable);
        assert_eq!(doc.unit_system, UnitSystem::Inches);
        let elem = doc.pages[0].elements.get(&5).unwrap();
        assert_eq!(elem.opacity, 1.0);
        assert!(elem.visible);
        assert_eq!(elem.rotation_deg, 0.0);
        assert_eq!(elem.layer_id, 1);
        match &elem.payload {
            ElementPayload::PictureFrame {
                crop,
                color_mode,
                lock_aspect_ratio,
                corner_radius,
                alt_text,
                decorative,
                ..
            } => {
                assert_eq!(*crop, ImageCrop::default());
                assert_eq!(*color_mode, ImageColorMode::Original);
                assert!(*lock_aspect_ratio);
                assert_eq!(*corner_radius, 0.0);
                // Old PictureFrame JSON without the accessibility fields loads as "not described,
                // not decorative"; existing documents keep their meaning.
                assert!(alt_text.is_empty());
                assert!(!*decorative);
            }
            _ => panic!("expected picture frame"),
        }
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn picture_accessibility_fields_omit_defaults_and_roundtrip_values() {
        // A picture with no accessibility metadata serializes exactly like a pre-feature file,
        // so legacy documents keep their content baseline until alt text/decorative is edited.
        let legacy: ElementPayload = serde_json::from_value(
            serde_json::json!({ "PictureFrame": { "image_path": "legacy.png" } }),
        )
        .unwrap();
        let legacy_value = serde_json::to_value(&legacy).unwrap();
        assert!(legacy_value["PictureFrame"].get("alt_text").is_none());
        assert!(legacy_value["PictureFrame"].get("decorative").is_none());

        // Non-default values are serialized and survive a round trip.
        let described: ElementPayload = serde_json::from_value(serde_json::json!({
            "PictureFrame": { "alt_text": "A sunset over the harbor", "decorative": true }
        }))
        .unwrap();
        let described_value = serde_json::to_value(&described).unwrap();
        assert_eq!(
            described_value["PictureFrame"]["alt_text"],
            "A sunset over the harbor"
        );
        assert_eq!(described_value["PictureFrame"]["decorative"], true);
        let roundtrip: ElementPayload = serde_json::from_value(described_value).unwrap();
        match roundtrip {
            ElementPayload::PictureFrame {
                alt_text,
                decorative,
                ..
            } => {
                assert_eq!(alt_text, "A sunset over the harbor");
                assert!(decorative);
            }
            _ => panic!("expected picture frame"),
        }
    }

    #[test]
    fn legacy_payload_variants_default_missing_fields() {
        let payload: ElementPayload =
            serde_json::from_value(serde_json::json!({ "TextFrame": { "text": "legacy" } }))
                .unwrap();
        match payload {
            ElementPayload::TextFrame {
                text,
                style,
                columns,
                column_gutter_pt,
                padding_pt,
                vertical_align,
                is_overset,
                paragraph_style_id,
                runs,
                hyphenate,
                flow_prev,
                flow_next,
                artistic,
                auto_size,
                first_line_indent_pt,
                text_path,
            } => {
                assert_eq!(text, "legacy");
                assert_eq!(columns, 1);
                assert_eq!(column_gutter_pt, 0.0);
                assert_eq!(padding_pt, [0.0; 4]);
                assert_eq!(vertical_align, VerticalAlign::Top);
                assert!(!is_overset);
                assert_eq!(style.font_size, 14.0);
                assert_eq!(style.font_family, "Segoe UI");
                assert_eq!(paragraph_style_id, None);
                assert!(runs.is_empty());
                assert!(!hyphenate);
                assert_eq!(flow_prev, None);
                assert_eq!(flow_next, None);
                assert!(!artistic);
                assert_eq!(auto_size, TextAutoSize::Fixed);
                assert_eq!(first_line_indent_pt, 0.0);
                assert_eq!(text_path, None);
            }
            _ => panic!("expected TextFrame"),
        }

        let payload: ElementPayload =
            serde_json::from_value(serde_json::json!({ "Shape": {} })).unwrap();
        match payload {
            ElementPayload::Shape {
                kind,
                fill,
                stroke,
                shadow,
            } => {
                assert!(matches!(kind, ShapeKind::Rectangle { .. }));
                assert_eq!(fill, FillStyle::None);
                assert_eq!(stroke.width, 1.5);
                assert!(!shadow.enabled);
            }
            _ => panic!("expected Shape"),
        }

        let payload: ElementPayload =
            serde_json::from_value(serde_json::json!({ "Table": {} })).unwrap();
        match payload {
            ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                cell_padding_pt,
                border_width,
                header_fill,
                alt_row_fill,
                ..
            } => {
                assert_eq!((rows, cols), (1, 1));
                assert!(cells.is_empty());
                assert!(col_widths.is_empty());
                assert!(row_heights.is_empty());
                assert_eq!(cell_padding_pt, 4.0);
                assert_eq!(border_width, 1.0);
                assert_eq!(header_fill, None);
                assert_eq!(alt_row_fill, None);
            }
            _ => panic!("expected Table"),
        }

        let payload: ElementPayload =
            serde_json::from_value(serde_json::json!({ "PictureFrame": {} })).unwrap();
        match payload {
            ElementPayload::PictureFrame {
                effective_dpi,
                crop,
                color_mode,
                flip_h,
                flip_v,
                lock_aspect_ratio,
                ..
            } => {
                assert_eq!(effective_dpi, 300);
                assert_eq!(crop, ImageCrop::default());
                assert_eq!(color_mode, ImageColorMode::Original);
                assert!(!flip_h && !flip_v);
                assert!(lock_aspect_ratio);
            }
            _ => panic!("expected PictureFrame"),
        }

        // Custom page format fields also have defaults.
        let format: PageFormat =
            serde_json::from_value(serde_json::json!({ "Custom": {} })).unwrap();
        match format {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => {
                assert_eq!(width_pt, 612.0);
                assert_eq!(height_pt, 792.0);
            }
            _ => panic!("expected Custom"),
        }
    }

    #[test]
    fn text_auto_size_fields_default_for_legacy_json_and_roundtrip() {
        // Legacy JSON without the new fields loads as Fixed frame text, not artistic.
        let mut payload: ElementPayload =
            serde_json::from_value(serde_json::json!({ "TextFrame": { "text": "legacy" } }))
                .unwrap();
        let ElementPayload::TextFrame {
            artistic,
            auto_size,
            ..
        } = &mut payload
        else {
            panic!("expected TextFrame");
        };
        assert!(!*artistic);
        assert_eq!(*auto_size, TextAutoSize::Fixed);

        // The new fields round-trip and are serialized with the variant names the UI will use.
        *artistic = true;
        *auto_size = TextAutoSize::FitBoth;
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["TextFrame"]["artistic"], serde_json::json!(true));
        assert_eq!(json["TextFrame"]["auto_size"], serde_json::json!("FitBoth"));
        let back: ElementPayload = serde_json::from_value(json).unwrap();
        match back {
            ElementPayload::TextFrame {
                artistic,
                auto_size,
                ..
            } => {
                assert!(artistic);
                assert_eq!(auto_size, TextAutoSize::FitBoth);
            }
            _ => panic!("expected TextFrame"),
        }
        // Unknown values are rejected rather than silently becoming another mode.
        assert!(serde_json::from_value::<ElementPayload>(serde_json::json!({
            "TextFrame": { "text": "x", "auto_size": "FitWidth" }
        }))
        .is_err());
        assert_eq!(TextAutoSize::default(), TextAutoSize::Fixed);
    }

    #[test]
    fn first_line_indent_defaults_clamps_validates_and_roundtrips() {
        // Legacy JSON without the field loads as 0.0 (historical layout).
        let mut payload: ElementPayload =
            serde_json::from_value(serde_json::json!({ "TextFrame": { "text": "legacy" } }))
                .unwrap();
        let ElementPayload::TextFrame {
            first_line_indent_pt,
            ..
        } = &mut payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(*first_line_indent_pt, 0.0);

        // Signed value round-trips through JSON under the expected field name.
        *first_line_indent_pt = -12.5;
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(
            json["TextFrame"]["first_line_indent_pt"],
            serde_json::json!(-12.5)
        );
        let back: ElementPayload = serde_json::from_value(json).unwrap();
        match back {
            ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } => assert_eq!(first_line_indent_pt, -12.5),
            _ => panic!("expected TextFrame"),
        }

        // Repair sanitizes finite values into the model bounds and resets non-finite values to 0.
        let mut doc = doc_with_pages(1);
        let mut text = text_element(1, "indent", 120.0, 60.0);
        if let ElementPayload::TextFrame {
            first_line_indent_pt,
            ..
        } = &mut text.payload
        {
            *first_line_indent_pt = 1.0e9;
        }
        doc.pages[0].elements.insert(1, text);
        doc.next_element_id = 2;
        doc.repair_loaded_document().unwrap();
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } => assert_eq!(*first_line_indent_pt, MAX_TEXT_FIRST_LINE_INDENT_PT),
            _ => panic!("expected TextFrame"),
        }
        for (raw, expected) in [
            (-1.0e9, -MAX_TEXT_FIRST_LINE_INDENT_PT),
            (7.25, 7.25),
            (1.0e9, MAX_TEXT_FIRST_LINE_INDENT_PT),
        ] {
            let mut doc = doc_with_pages(1);
            let mut text = text_element(1, "indent", 120.0, 60.0);
            if let ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } = &mut text.payload
            {
                *first_line_indent_pt = raw;
            }
            doc.pages[0].elements.insert(1, text);
            doc.next_element_id = 2;
            doc.repair_loaded_document().unwrap();
            match &doc.pages[0].elements[&1].payload {
                ElementPayload::TextFrame {
                    first_line_indent_pt,
                    ..
                } => assert_eq!(
                    *first_line_indent_pt, expected,
                    "raw first-line indent {raw} should sanitize to {expected}"
                ),
                _ => panic!("expected TextFrame"),
            }
            doc.validate_for_save()
                .expect("repaired document must validate");
        }

        // Non-finite values are rejected by the up-front finite check (like every other model
        // float), while the low-level clamp defensively resets them to 0 if it is ever called on
        // such a value.
        for raw in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut text = text_element(1, "indent", 120.0, 60.0);
            if let ElementPayload::TextFrame {
                first_line_indent_pt,
                ..
            } = &mut text.payload
            {
                *first_line_indent_pt = raw;
            }
            let mut doc = doc_with_pages(1);
            doc.pages[0].elements.insert(1, text.clone());
            doc.next_element_id = 2;
            assert!(
                doc.repair_loaded_document().is_err(),
                "non-finite first-line indent {raw} must be rejected"
            );
            clamp_element(&mut text);
            match &text.payload {
                ElementPayload::TextFrame {
                    first_line_indent_pt,
                    ..
                } => assert_eq!(*first_line_indent_pt, 0.0),
                _ => panic!("expected TextFrame"),
            }
        }

        // Save validation rejects a non-finite indent instead of serializing NaN/infinity.
        let mut bad_payload = payload;
        if let ElementPayload::TextFrame {
            first_line_indent_pt,
            ..
        } = &mut bad_payload
        {
            *first_line_indent_pt = f32::NAN;
        }
        let mut doc = doc_with_pages(1);
        let mut text = text_element(1, "bad", 120.0, 60.0);
        text.payload = bad_payload;
        doc.pages[0].elements.insert(1, text);
        doc.next_element_id = 2;
        assert!(doc.validate_for_save().is_err());
    }

    // ------------------------------------------------------------------
    // Token substitution
    // ------------------------------------------------------------------

    #[test]
    fn format_text_handles_builtin_tokens_and_first_page_suppression() {
        let mut doc = doc_with_pages(3);
        doc.page_numbering.start_number = 1;
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.page_numbering.show_on_first_page = false;
        // {#page}/{#p} are suppressed on page 0, but {#serial} is never suppressed.
        assert_eq!(
            doc.format_text_for_page("{#page}/{#serial}/{#total}", 0),
            "/1/3"
        );
        assert_eq!(
            doc.format_text_for_page("{#p}/{#serial}/{#total}", 1),
            "2/2/3"
        );
        doc.page_numbering.show_on_first_page = true;
        assert_eq!(
            doc.format_text_for_page("{#page}-{#p}-{#serial}-{#total}", 0),
            "1-1-1-3"
        );
        // No tokens -> exact original text.
        assert_eq!(
            doc.format_text_for_page("plain text {not a token}", 0),
            "plain text {not a token}"
        );
        // Unknown tokens are preserved; unmatched braces stay literal.
        assert_eq!(
            doc.format_text_for_page("{#unknown} {#page}", 0),
            "{#unknown} 1"
        );
        assert_eq!(doc.format_text_for_page("tail {#pag", 0), "tail {#pag");
    }

    #[test]
    fn format_text_resolves_cross_reference_page_tokens() {
        let mut doc = doc_with_pages(3);
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.pages[1]
            .elements
            .insert(42, text_element(42, "Target heading", 120.0_f32, 60.0_f32));
        doc.anchors.insert("Intro".to_string(), 42);
        assert_eq!(
            doc.format_text_for_page("See heading on page {#refpage:42}", 0),
            "See heading on page 2"
        );
        assert_eq!(
            doc.format_text_for_page("{#refpage:999}", 0),
            "{#refpage:999}"
        );
        assert_eq!(
            doc.format_text_for_page("{#refpage:not-a-number}", 0),
            "{#refpage:not-a-number}"
        );
        assert_eq!(
            doc.format_text_for_page("Anchor: {#refpage:anchor:Intro}", 0),
            "Anchor: 2"
        );
        assert_eq!(
            doc.format_text_for_page("{#refpage:anchor:Missing}", 0),
            "{#refpage:anchor:Missing}"
        );
        assert_eq!(
            doc.format_text_for_page("Title: {#reftitle:42}", 0),
            "Title: Target heading"
        );
        assert_eq!(
            doc.format_text_for_page("Anchor title: {#reftitle:anchor:Intro}", 0),
            "Anchor title: Target heading"
        );
        doc.endnotes.insert(1, "First note".to_string());
        assert_eq!(doc.format_text_for_page("Body{#endnote:1}", 0), "Body[1]");
        assert_eq!(doc.format_text_for_page("{#endnote:2}", 0), "{#endnote:2}");
    }

    #[test]
    fn endnote_markers_display_in_first_reference_order() {
        let mut doc = doc_with_pages(2);
        doc.endnotes.insert(2, "Second note".to_string());
        doc.endnotes.insert(5, "Fifth note".to_string());
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "A{#endnote:5}", 120.0_f32, 60.0_f32));
        doc.pages[1]
            .elements
            .insert(2, text_element(2, "B{#endnote:2}", 120.0_f32, 60.0_f32));
        let order = doc.endnote_display_order();
        assert_eq!(order.get(&5), Some(&1));
        assert_eq!(order.get(&2), Some(&2));
        assert_eq!(doc.format_text_for_page("A{#endnote:5}", 0), "A[1]");
        assert_eq!(doc.format_text_for_page("B{#endnote:2}", 1), "B[2]");
    }

    #[test]
    fn page_local_endnote_markers_restart_on_each_page() {
        let mut doc = doc_with_pages(2);
        doc.endnote_page_local_numbering = true;
        doc.endnotes.insert(2, "Second note".to_string());
        doc.endnotes.insert(5, "Fifth note".to_string());
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "A{#endnote:5}", 120.0_f32, 60.0_f32));
        doc.pages[1]
            .elements
            .insert(2, text_element(2, "B{#endnote:2}", 120.0_f32, 60.0_f32));
        assert_eq!(doc.endnote_display_order_for_page(0).get(&5), Some(&1));
        assert_eq!(doc.endnote_display_order_for_page(1).get(&2), Some(&1));
        assert_eq!(doc.format_text_for_page("A{#endnote:5}", 0), "A[1]");
        assert_eq!(doc.format_text_for_page("B{#endnote:2}", 1), "B[1]");
        assert_eq!(doc.endnote_display_order().get(&5), Some(&1));
        assert_eq!(doc.endnote_display_order().get(&2), Some(&2));
    }

    #[test]
    fn format_text_csv_headers_override_builtins_and_values_are_not_rescanned() {
        let mut doc = doc_with_pages(3);
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.csv_headers = vec![
            "page".into(),
            "serial".into(),
            "total".into(),
            "name".into(),
        ];
        doc.csv_rows = vec![
            vec!["P-A".into(), "S-A".into(), "T-A".into(), "{#page}".into()],
            vec!["P-B".into(), "S-B".into(), "T-B".into(), "Name B".into()],
        ];
        // CSV columns named like built-ins override them; CSV values are inserted verbatim and
        // never rescanned; {#p} stays a built-in because there is no "p" column.
        let out = doc.format_text_for_page("{#page}|{#serial}|{#total}|{#p}|{#name}", 0);
        assert_eq!(out, "P-A|S-A|T-A|1|{#page}");
        // Row modulo: page index 2 wraps to row 0.
        assert_eq!(doc.format_text_for_page("{#name}", 2), "{#page}");
        assert_eq!(doc.format_text_for_page("{#name}", 1), "Name B");
        // Without CSV rows, headers are ignored and built-ins apply.
        doc.csv_rows.clear();
        assert_eq!(doc.format_text_for_page("{#page}", 0), "1");
    }

    // ------------------------------------------------------------------
    // Roman numerals / page numbering
    // ------------------------------------------------------------------

    #[test]
    fn roman_numerals_and_start_number_are_bounded() {
        assert_eq!(to_roman_upper(0), "0");
        assert_eq!(to_roman_upper(4), "IV");
        assert_eq!(to_roman_upper(2024), "MMXXIV");
        assert_eq!(to_roman_lower(2024), "mmxxiv");
        // Above the guard the function falls back to decimal instead of building ~n/1000 chars.
        assert_eq!(to_roman_upper(4_000_000), "4000000");
        assert_eq!(to_roman_upper(u32::MAX), u32::MAX.to_string());
        assert_eq!(to_roman_lower(4_000_000), "4000000");
        let bound = to_roman_upper(MAX_ROMAN_NUMERAL_VALUE);
        assert!(
            bound.len() < 5_000,
            "guarded Roman numeral should stay small, got {}",
            bound.len()
        );
        assert_eq!(to_alpha_upper(1), "A");
        assert_eq!(to_alpha_upper(26), "Z");
        assert_eq!(to_alpha_upper(27), "AA");

        // start_number is clamped on load and validated before save.
        let mut doc = blank_doc();
        doc.page_numbering.start_number = 0;
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.page_numbering.start_number, 1);
        doc.page_numbering.start_number = MAX_PAGE_START_NUMBER + 5;
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("start_number"), "unexpected error: {}", err);
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.page_numbering.start_number, MAX_PAGE_START_NUMBER);
        assert!(doc.validate_for_save().is_ok());
        assert!(!doc.resolve_page_number(0).is_empty());
    }

    // ------------------------------------------------------------------
    // Page-numbering sections
    // ------------------------------------------------------------------

    #[test]
    fn legacy_document_without_sections_keeps_existing_page_numbering() {
        let mut doc = doc_with_pages(4);
        doc.page_numbering = numbering(PageNumberFormat::RomanLower, 3, false);
        assert!(doc.sections.is_empty());
        assert_eq!(doc.resolve_page_number(0), "iii");
        assert_eq!(doc.resolve_page_number(1), "iv");
        assert_eq!(doc.resolve_page_number(3), "vi");
        // Legacy `show_on_first_page=false` still suppresses only the document's first page.
        assert_eq!(
            doc.format_text_for_page("{#page}/{#serial}/{#total}", 0),
            "/iii/4"
        );
        assert_eq!(
            doc.format_text_for_page("{#page}/{#serial}/{#total}", 3),
            "vi/vi/4"
        );
    }

    #[test]
    fn page_numbering_sections_restart_format_and_tokens() {
        let mut doc = doc_with_pages(6);
        // Global settings are ignored once explicit sections cover the document.
        doc.page_numbering = numbering(PageNumberFormat::Decimal, 99, false);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 4, false),
        );
        add_section(
            &mut doc,
            5,
            numbering(PageNumberFormat::AlphaUpper, 1, true),
        );
        doc.normalize_sections();
        assert_eq!(doc.sections.len(), 3);
        assert_eq!(doc.resolve_page_number(0), "1");
        assert_eq!(doc.resolve_page_number(1), "2");
        assert_eq!(doc.resolve_page_number(2), "iv");
        assert_eq!(doc.resolve_page_number(3), "v");
        assert_eq!(doc.resolve_page_number(4), "vi");
        assert_eq!(doc.resolve_page_number(5), "A");

        // Each section's own show_on_first_page controls suppression at its first page.
        assert_eq!(
            doc.format_text_for_page("{#page}|{#p}|{#serial}|{#total}", 2),
            "||iv|6"
        );
        assert_eq!(
            doc.format_text_for_page("{#page}|{#p}|{#serial}|{#total}", 3),
            "v|v|v|6"
        );
        // The first section's show_on_first_page=true overrides the legacy global false.
        assert_eq!(doc.format_text_for_page("{#page}|{#serial}", 0), "1|1");
    }

    #[test]
    fn starting_first_section_preserves_existing_numbers_and_removing_restores_legacy() {
        let mut doc = doc_with_pages(4);
        doc.page_numbering = numbering(PageNumberFormat::Decimal, 5, false);
        let before: Vec<String> = (0..4)
            .map(|idx| doc.format_text_for_page("{#page}/{#serial}", idx))
            .collect();
        assert_eq!(before, vec!["/5", "6/6", "7/7", "8/8"]);
        assert!(doc.sections.is_empty());

        doc.start_section_at_page(2).unwrap();
        assert_eq!(doc.sections.len(), 2);
        // Page 1 is seeded from the document-wide settings (unchanged numbers).
        assert_eq!(doc.sections[0].start_page_id, doc.pages[0].id);
        assert_eq!(
            doc.sections[0].page_numbering,
            numbering(PageNumberFormat::Decimal, 5, false)
        );
        assert_eq!(doc.sections[1].start_page_id, doc.pages[2].id);
        // The new section continues from 7 and shows its first page's number.
        assert_eq!(
            doc.sections[1].page_numbering,
            numbering(PageNumberFormat::Decimal, 7, true)
        );
        let after: Vec<String> = (0..4)
            .map(|idx| doc.format_text_for_page("{#page}/{#serial}", idx))
            .collect();
        assert_eq!(after, before);

        // Duplicate/invalid starts are rejected without mutating the section list.
        let sections_before = doc.sections.clone();
        let err = doc.start_section_at_page(2).unwrap_err();
        assert!(err.contains("already starts"), "unexpected: {err}");
        let err = doc.start_section_at_page(9).unwrap_err();
        assert!(err.contains("does not exist"), "unexpected: {err}");
        assert_eq!(doc.sections, sections_before);
        let err = doc.remove_section_start_at_page(1).unwrap_err();
        assert!(err.contains("does not start"), "unexpected: {err}");
        assert_eq!(doc.sections, sections_before);

        // Removing the later start merges its pages into the preceding section.
        doc.remove_section_start_at_page(2).unwrap();
        assert_eq!(doc.sections.len(), 1);
        let before_remove: Vec<String> = (0..4)
            .map(|idx| doc.format_text_for_page("{#page}/{#serial}", idx))
            .collect();
        // Removing the only section restores legacy numbering with the same settings/numbers.
        let section_settings = doc.sections[0].page_numbering;
        doc.remove_section_start_at_page(0).unwrap();
        assert!(doc.sections.is_empty());
        assert_eq!(doc.page_numbering, section_settings);
        let after_remove: Vec<String> = (0..4)
            .map(|idx| doc.format_text_for_page("{#page}/{#serial}", idx))
            .collect();
        assert_eq!(after_remove, before_remove);
        assert_eq!(after_remove, before);
    }

    #[test]
    fn starting_a_section_on_page_one_makes_settings_explicit_and_rejects_unrepresentable_values() {
        let mut doc = doc_with_pages(3);
        doc.page_numbering = numbering(PageNumberFormat::ZeroPadded2, 3, true);
        doc.start_section_at_page(0).unwrap();
        assert_eq!(doc.sections.len(), 1);
        assert_eq!(doc.sections[0].start_page_id, doc.pages[0].id);
        assert_eq!(doc.resolve_page_number(2), "05");
        // Page 1 already starts the first section.
        let err = doc.start_section_at_page(0).unwrap_err();
        assert!(err.contains("already starts"), "unexpected: {err}");

        // A page whose current value cannot be a section start number is rejected before the
        // legacy seed is added, so the document stays untouched.
        let mut high = doc_with_pages(2);
        high.page_numbering = numbering(PageNumberFormat::Decimal, MAX_PAGE_START_NUMBER, true);
        let err = high.start_section_at_page(1).unwrap_err();
        assert!(err.contains("exceeds the maximum"), "unexpected: {err}");
        assert!(high.sections.is_empty());
        assert!(
            high.page_numbering
                == numbering(PageNumberFormat::Decimal, MAX_PAGE_START_NUMBER, true)
        );
    }

    #[test]
    fn page_insertions_keep_sections_anchored_to_page_ids() {
        let mut doc = doc_with_pages(4);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        let numbers = |doc: &PublisherDocument| {
            (0..doc.pages.len())
                .map(|idx| doc.resolve_page_number(idx))
                .collect::<Vec<_>>()
        };
        let starts = |doc: &PublisherDocument| {
            doc.sections
                .iter()
                .map(|section| section.start_page_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(numbers(&doc), vec!["1", "2", "i", "ii"]);

        // Inserting inside section 1: the new page joins section 1.
        doc.pages
            .insert(1, DocumentPage::new(10, "Inserted inside".into()));
        doc.normalize_sections();
        assert_eq!(starts(&doc), vec![1, 3]);
        assert_eq!(numbers(&doc), vec!["1", "2", "3", "i", "ii"]);

        // Inserting immediately before section 2's start: still belongs to the previous section.
        doc.pages
            .insert(3, DocumentPage::new(11, "Before section 2".into()));
        doc.normalize_sections();
        assert_eq!(starts(&doc), vec![1, 3]);
        assert_eq!(numbers(&doc), vec!["1", "2", "3", "4", "i", "ii"]);

        // Inserting at the very front re-anchors the first section on the new first page.
        doc.pages
            .insert(0, DocumentPage::new(12, "Inserted at front".into()));
        doc.normalize_sections();
        assert_eq!(starts(&doc), vec![12, 3]);
        assert_eq!(numbers(&doc), vec!["1", "2", "3", "4", "5", "i", "ii"]);

        // A page appended after the last section joins the last section.
        doc.pages.push(DocumentPage::new(13, "Appended".into()));
        doc.normalize_sections();
        assert_eq!(starts(&doc), vec![12, 3]);
        assert_eq!(
            numbers(&doc),
            vec!["1", "2", "3", "4", "5", "i", "ii", "iii"]
        );
    }

    #[test]
    fn page_reorder_and_duplicate_keep_sections_coherent() {
        let numbers = |doc: &PublisherDocument| {
            (0..doc.pages.len())
                .map(|idx| doc.resolve_page_number(idx))
                .collect::<Vec<_>>()
        };
        let starts = |doc: &PublisherDocument| {
            doc.sections
                .iter()
                .map(|section| section.start_page_id)
                .collect::<Vec<_>>()
        };

        // Moving the Page 1 section start to the end re-anchors the earliest remaining section
        // (in page order) on the new first page.
        let mut doc = doc_with_pages(4);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        let moved = doc.pages.remove(0);
        doc.pages.insert(3, moved);
        doc.normalize_sections();
        assert_eq!(
            doc.pages.iter().map(|page| page.id).collect::<Vec<_>>(),
            vec![2, 3, 4, 1]
        );
        assert_eq!(starts(&doc), vec![2, 1]);
        assert_eq!(numbers(&doc), vec!["i", "ii", "iii", "1"]);

        // Moving a later section start to the front keeps both starts attached to their pages.
        let mut doc = doc_with_pages(4);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        let moved = doc.pages.remove(2);
        doc.pages.insert(0, moved);
        doc.normalize_sections();
        assert_eq!(
            doc.pages.iter().map(|page| page.id).collect::<Vec<_>>(),
            vec![3, 1, 2, 4]
        );
        assert_eq!(starts(&doc), vec![3, 1]);
        // Section 2's range is now just its moved start page; the pages after section 1's start
        // belong to section 1.
        assert_eq!(numbers(&doc), vec!["i", "1", "2", "3"]);

        // Duplicating a page inside a section inserts a new page ID that joins that section and
        // never creates a section start.
        let mut doc = doc_with_pages(4);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        let sections_before = doc.sections.clone();
        doc.pages
            .insert(1, DocumentPage::new(10, "Copy of Page 1".into()));
        doc.normalize_sections();
        assert_eq!(doc.sections, sections_before);
        assert_eq!(numbers(&doc), vec!["1", "2", "3", "i", "ii"]);

        // Duplicating the section-start page itself also leaves the start on the original page.
        let mut doc = doc_with_pages(4);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        let sections_before = doc.sections.clone();
        doc.pages
            .insert(3, DocumentPage::new(11, "Copy of section start".into()));
        doc.normalize_sections();
        assert_eq!(doc.sections, sections_before);
        assert_eq!(numbers(&doc), vec!["1", "2", "i", "ii", "iii"]);
    }

    #[test]
    fn deleting_pages_transfers_or_removes_section_starts() {
        let numbers = |doc: &PublisherDocument| {
            (0..doc.pages.len())
                .map(|idx| doc.resolve_page_number(idx))
                .collect::<Vec<_>>()
        };
        let starts = |doc: &PublisherDocument| {
            doc.sections
                .iter()
                .map(|section| section.start_page_id)
                .collect::<Vec<_>>()
        };

        // Deleting a section's start page transfers the start (and its settings) to the next
        // surviving page of its range.
        let mut doc = doc_with_pages(5);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        doc.prepare_sections_for_page_removal(&[doc.pages[2].id]);
        doc.pages.remove(2);
        doc.normalize_sections();
        assert_eq!(
            doc.pages.iter().map(|page| page.id).collect::<Vec<_>>(),
            vec![1, 2, 4, 5]
        );
        assert_eq!(starts(&doc), vec![1, 4]);
        assert_eq!(numbers(&doc), vec!["1", "2", "i", "ii"]);

        // Deleting a non-start page leaves section starts untouched.
        doc.prepare_sections_for_page_removal(&[doc.pages[1].id]);
        doc.pages.remove(1);
        doc.normalize_sections();
        assert_eq!(
            doc.pages.iter().map(|page| page.id).collect::<Vec<_>>(),
            vec![1, 4, 5]
        );
        assert_eq!(starts(&doc), vec![1, 4]);
        assert_eq!(numbers(&doc), vec!["1", "i", "ii"]);

        // Deleting the last page when it starts a section removes that now-empty section.
        let mut doc = doc_with_pages(3);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        doc.prepare_sections_for_page_removal(&[doc.pages[2].id]);
        doc.pages.remove(2);
        doc.normalize_sections();
        assert_eq!(
            doc.pages.iter().map(|page| page.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(starts(&doc), vec![1]);
        assert_eq!(numbers(&doc), vec!["1", "2"]);

        // Deleting the first section start when its range has no survivor drops that section;
        // the next section's page becomes Page 1 and keeps its own settings.
        let mut doc = doc_with_pages(3);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            1,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        doc.prepare_sections_for_page_removal(&[doc.pages[0].id]);
        doc.pages.remove(0);
        doc.normalize_sections();
        assert_eq!(
            doc.pages.iter().map(|page| page.id).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(starts(&doc), vec![2]);
        assert_eq!(numbers(&doc), vec!["i", "ii"]);
    }

    #[test]
    fn section_repair_and_validation_keep_starts_valid_unique_sorted_and_bounded() {
        // Repair drops stale starts, de-duplicates (first stored wins), sorts by page order and
        // clamps start numbers.
        let mut doc = doc_with_pages(3);
        doc.sections = vec![
            PageSection {
                start_page_id: 3,
                page_numbering: numbering(PageNumberFormat::Decimal, 0, true),
            },
            PageSection {
                start_page_id: 1,
                page_numbering: numbering(PageNumberFormat::RomanLower, 2, true),
            },
            PageSection {
                start_page_id: 1,
                page_numbering: numbering(PageNumberFormat::Decimal, 9, true),
            },
            PageSection {
                start_page_id: 999,
                page_numbering: numbering(PageNumberFormat::Decimal, 1, true),
            },
        ];
        assert!(doc.validate_for_save().is_err());
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.sections.len(), 2);
        assert_eq!(doc.sections[0].start_page_id, 1);
        assert_eq!(
            doc.sections[0].page_numbering,
            numbering(PageNumberFormat::RomanLower, 2, true)
        );
        assert_eq!(doc.sections[1].start_page_id, 3);
        assert_eq!(
            doc.sections[1].page_numbering,
            numbering(PageNumberFormat::Decimal, 1, true)
        );
        assert!(doc.validate_for_save().is_ok());

        // A stale start is rejected before repair and dropped by it.
        let mut stale = doc_with_pages(3);
        stale.sections = vec![PageSection {
            start_page_id: 999,
            page_numbering: numbering(PageNumberFormat::Decimal, 1, true),
        }];
        let err = stale.validate_for_save().unwrap_err();
        assert!(err.contains("does not exist"), "unexpected: {err}");
        stale.repair_loaded_document().unwrap();
        assert!(stale.sections.is_empty());
        assert!(stale.validate_for_save().is_ok());

        // Duplicate starts are rejected before repair; repair keeps the first stored section.
        let mut duplicate = doc_with_pages(3);
        duplicate.sections = vec![
            PageSection {
                start_page_id: 1,
                page_numbering: numbering(PageNumberFormat::Decimal, 1, true),
            },
            PageSection {
                start_page_id: 1,
                page_numbering: numbering(PageNumberFormat::Decimal, 2, true),
            },
        ];
        let err = duplicate.validate_for_save().unwrap_err();
        assert!(err.contains("Duplicate section start"), "unexpected: {err}");
        duplicate.repair_loaded_document().unwrap();
        assert_eq!(duplicate.sections.len(), 1);
        assert_eq!(duplicate.sections[0].page_numbering.start_number, 1);
        assert!(duplicate.validate_for_save().is_ok());

        // Unsorted starts are rejected before repair; repair sorts them by page order.
        let mut unsorted = doc_with_pages(3);
        unsorted.sections = vec![
            PageSection {
                start_page_id: 3,
                page_numbering: numbering(PageNumberFormat::Decimal, 1, true),
            },
            PageSection {
                start_page_id: 1,
                page_numbering: numbering(PageNumberFormat::Decimal, 1, true),
            },
        ];
        let err = unsorted.validate_for_save().unwrap_err();
        assert!(err.contains("not sorted"), "unexpected: {err}");
        unsorted.repair_loaded_document().unwrap();
        assert_eq!(
            unsorted
                .sections
                .iter()
                .map(|section| section.start_page_id)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert!(unsorted.validate_for_save().is_ok());

        // A section list whose first start is not Page 1 is rejected; repair re-anchors the
        // earliest section on Page 1 while keeping its numbering settings.
        let mut off_first = doc_with_pages(3);
        off_first.sections = vec![PageSection {
            start_page_id: 2,
            page_numbering: numbering(PageNumberFormat::RomanUpper, 4, true),
        }];
        let err = off_first.validate_for_save().unwrap_err();
        assert!(err.contains("must start on Page 1"), "unexpected: {err}");
        off_first.repair_loaded_document().unwrap();
        assert_eq!(off_first.sections.len(), 1);
        assert_eq!(off_first.sections[0].start_page_id, off_first.pages[0].id);
        assert_eq!(
            off_first.sections[0].page_numbering,
            numbering(PageNumberFormat::RomanUpper, 4, true)
        );
        assert_eq!(off_first.resolve_page_number(0), "IV");
        assert!(off_first.validate_for_save().is_ok());

        // Start numbers use the same bounds as document-wide page numbering.
        let mut out_of_range = doc_with_pages(3);
        out_of_range.sections = vec![PageSection {
            start_page_id: 1,
            page_numbering: numbering(PageNumberFormat::Decimal, MAX_PAGE_START_NUMBER + 5, true),
        }];
        let err = out_of_range.validate_for_save().unwrap_err();
        assert!(err.contains("start_number"), "unexpected: {err}");
        out_of_range.repair_loaded_document().unwrap();
        assert_eq!(
            out_of_range.sections[0].page_numbering.start_number,
            MAX_PAGE_START_NUMBER
        );
        assert!(out_of_range.validate_for_save().is_ok());
    }

    #[test]
    fn page_sections_survive_roundtrip_and_affect_content_json() {
        let mut doc = doc_with_pages(3);
        let ps = PrintSetupSettings::default();
        let legacy_baseline = doc.content_json(&ps);
        doc.start_section_at_page(1).unwrap();
        let with_sections = doc.content_json(&ps);
        assert_ne!(with_sections, legacy_baseline);
        let value: serde_json::Value = serde_json::from_str(&with_sections).unwrap();
        assert_eq!(value["sections"].as_array().map(|list| list.len()), Some(2));

        // Full .oxpub serialization keeps the section list.
        let json = serde_json::to_string(&doc).unwrap();
        let mut restored: PublisherDocument = serde_json::from_str(&json).unwrap();
        restored.repair_loaded_document().unwrap();
        assert_eq!(restored.sections, doc.sections);
        assert_eq!(restored.resolve_page_number(1), doc.resolve_page_number(1));

        // Legacy files without a "sections" field load with no sections (legacy numbering).
        let mut legacy_value: serde_json::Value = serde_json::from_str(&json).unwrap();
        legacy_value.as_object_mut().unwrap().remove("sections");
        let legacy: PublisherDocument = serde_json::from_value(legacy_value).unwrap();
        assert!(legacy.sections.is_empty());

        // Editing/removing a section changes the dirty-tracking baseline.
        let baseline = doc.content_json(&ps);
        doc.sections[1].page_numbering.format = PageNumberFormat::RomanUpper;
        let edited = doc.content_json(&ps);
        assert_ne!(edited, baseline);
        doc.remove_section_start_at_page(1).unwrap();
        assert_ne!(doc.content_json(&ps), edited);
    }

    #[test]
    fn master_page_tokens_expand_per_page_with_section_numbers() {
        let mut doc = doc_with_pages(4);
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(
            &mut doc,
            2,
            numbering(PageNumberFormat::RomanLower, 1, true),
        );
        doc.normalize_sections();
        let mut master_elem = text_element(1, "Master {#page}/{#serial}/{#total}", 200.0, 30.0);
        master_elem.id = 1;
        doc.master_page.elements.insert(1, master_elem);
        doc.next_element_id = 2;
        let expanded: Vec<String> = (0..4)
            .map(|idx| doc.format_text_for_page("Master {#page}/{#serial}/{#total}", idx))
            .collect();
        assert_eq!(
            expanded,
            vec![
                "Master 1/1/4",
                "Master 2/2/4",
                "Master i/i/4",
                "Master ii/ii/4"
            ]
        );
    }

    // ------------------------------------------------------------------
    // repair_loaded_document
    // ------------------------------------------------------------------

    #[test]
    fn repair_reassigns_duplicate_element_ids_and_remaps_groups() {
        let mut doc = blank_doc();
        doc.pages.clear();
        let mut p1 = DocumentPage::new(1, "Page 1".into());
        p1.elements.insert(5, text_element(5, "a", 100.0, 50.0));
        p1.elements.insert(6, text_element(6, "b", 100.0, 50.0));
        let mut p2 = DocumentPage::new(2, "Page 2".into());
        p2.elements
            .insert(5, text_element(5, "duplicate of 5", 100.0, 50.0));
        doc.pages = vec![p1, p2];
        doc.master_page
            .elements
            .insert(5, text_element(5, "master duplicate", 100.0, 50.0));
        doc.next_element_id = 6;
        doc.element_groups.insert(5, 7);
        doc.element_groups.insert(999, 8); // stale group entry
        doc.element_groups.insert(6, 42); // second group, to check renumbering

        doc.repair_loaded_document().unwrap();

        // Page 1 keeps ID 5 and 6; page 2 and master duplicates are reassigned from max existing
        // (6) + 1 -> 7 and 8.
        assert!(doc.pages[0].elements.contains_key(&5));
        assert!(doc.pages[1].elements.contains_key(&7));
        assert!(doc.master_page.elements.contains_key(&8));
        assert_eq!(doc.pages[1].elements[&7].id, 7);
        assert_eq!(doc.master_page.elements[&8].id, 8);
        // next = max(existing after reassignment = 8, stored next = 6) + 1 = 9
        assert_eq!(doc.next_element_id, 9);
        // Groups: duplicates carry the old membership over; stale entries are dropped; IDs are
        // renumbered deterministically in element-ID order (5/7/8 -> group 1, 6 -> group 2).
        assert_eq!(doc.element_groups.get(&5), Some(&1));
        assert_eq!(doc.element_groups.get(&7), Some(&1));
        assert_eq!(doc.element_groups.get(&8), Some(&1));
        assert_eq!(doc.element_groups.get(&6), Some(&2));
        assert!(!doc.element_groups.contains_key(&999));
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn repair_normalizes_map_keys_and_resolves_duplicates_after_key_canonicalization() {
        let mut doc = blank_doc();
        doc.pages.clear();
        let mut p1 = DocumentPage::new(1, "P1".into());
        let mut e = text_element(111, "mismatch", 100.0, 50.0);
        e.id = 111;
        p1.elements.insert(10, e);
        let mut p2 = DocumentPage::new(2, "P2".into());
        p2.elements.insert(10, text_element(10, "dup", 100.0, 50.0));
        doc.pages = vec![p1, p2];
        doc.next_element_id = 1;
        doc.repair_loaded_document().unwrap();
        // The map key is canonical: the first element's id becomes 10.
        assert_eq!(doc.pages[0].elements[&10].id, 10);
        // The duplicate on page 2 is reassigned above max(10, stored next 1) -> 11.
        assert!(doc.pages[1].elements.contains_key(&11));
        assert_eq!(doc.pages[1].elements[&11].id, 11);
        assert_eq!(doc.next_element_id, 12);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn repair_reassigns_duplicates_from_max_existing_plus_one() {
        let mut doc = blank_doc();
        doc.pages.clear();
        let mut p1 = DocumentPage::new(1, "P1".into());
        p1.elements.insert(5, text_element(5, "a", 100.0, 50.0));
        let mut p2 = DocumentPage::new(2, "P2".into());
        p2.elements.insert(5, text_element(5, "b", 100.0, 50.0));
        doc.pages = vec![p1, p2];
        doc.next_element_id = 6;
        doc.element_groups.insert(5, 3);
        // A stale group key that happens to equal the freshly assigned duplicate ID (6) must be
        // dropped, not inherited by the duplicate.
        doc.element_groups.insert(6, 9);

        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.pages[0].elements[&5].name, "Text 5");
        assert!(
            doc.pages[1].elements.contains_key(&6),
            "duplicate should be reassigned from max existing + 1"
        );
        assert_eq!(doc.pages[1].elements[&6].id, 6);
        // next = max(existing after = 6, stored next = 6) + 1
        assert_eq!(doc.next_element_id, 7);
        // Old group 3 is renumbered to 1 and inherited by the duplicate; stale group 9 is gone.
        assert_eq!(doc.element_groups.get(&5), Some(&1));
        assert_eq!(doc.element_groups.get(&6), Some(&1));
        assert_eq!(doc.element_groups.len(), 2);
        assert!(doc.validate_for_save().is_ok());

        // A stored next_element_id above the existing IDs is still respected by the final next
        // computation (while duplicate IDs start from max existing + 1).
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(5, text_element(5, "x", 100.0, 50.0));
        doc.next_element_id = 100;
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.next_element_id, 101);
    }

    #[test]
    fn repair_rejects_non_finite_values_without_mutating() {
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "bad", 100.0, 50.0));
        doc.pages[0].elements.get_mut(&1).unwrap().x = f32::NAN;
        doc.schema_version = 0;
        doc.next_element_id = 1;
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(
            err.contains("Page 1 element #1"),
            "unexpected error: {}",
            err
        );
        assert!(err.contains("x"), "unexpected error: {}", err);
        assert!(err.contains("finite"), "unexpected error: {}", err);
        // Nothing was mutated before the rejection.
        assert_eq!(doc.schema_version, 0);
        assert!(doc.pages[0].elements[&1].x.is_nan());

        // Non-finite payload fields are caught too.
        let mut doc = blank_doc();
        let mut elem = text_element(1, "bad text", 100.0, 50.0);
        if let ElementPayload::TextFrame { style, .. } = &mut elem.payload {
            style.font_size = f32::INFINITY;
        }
        doc.pages[0].elements.insert(1, elem);
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(err.contains("font_size"), "unexpected error: {}", err);

        // Print setup and margins are checked as well.
        let mut doc = blank_doc();
        doc.print_setup = Some(PrintSetupSettings::default());
        doc.print_setup.as_mut().unwrap().print_dpi = f32::NAN;
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(err.contains("print_dpi"), "unexpected error: {}", err);

        let mut doc = blank_doc();
        doc.margins.bleed = f32::NEG_INFINITY;
        assert!(doc.repair_loaded_document().unwrap_err().contains("bleed"));

        // validate_for_save performs the same non-finite rejection.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "bad", 100.0, 50.0));
        doc.pages[0].elements.get_mut(&1).unwrap().opacity = f32::NAN;
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("opacity"), "unexpected error: {}", err);
    }

    #[test]
    fn repair_maps_unknown_and_missing_layers_to_printable_layer() {
        // Unknown layer id -> the visible+printable layer; unknown active layer fixed too.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "unknown layer", 100.0, 50.0));
        doc.pages[0].elements.get_mut(&1).unwrap().layer_id = 200;
        doc.active_layer_id = 200;
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.pages[0].elements[&1].layer_id, 1);
        assert_eq!(doc.active_layer_id, 1);

        // No visible+printable layer at all, and an element references an unknown layer: a recovery
        // layer is added so the element stays printable instead of vanishing.
        let mut doc = blank_doc();
        for layer in &mut doc.layers {
            layer.printable = false;
            layer.visible = false;
        }
        doc.master_page
            .elements
            .insert(50, text_element(50, "master orphan", 100.0, 50.0));
        doc.master_page.elements.get_mut(&50).unwrap().layer_id = 250;
        doc.active_layer_id = 3;
        doc.repair_loaded_document().unwrap();
        let recovered = doc
            .layers
            .iter()
            .find(|l| l.id == 4)
            .expect("recovery layer should be added");
        assert!(recovered.visible && recovered.printable);
        assert_eq!(doc.master_page.elements[&50].layer_id, 4);
        // The existing active layer still exists, so it is left alone.
        assert_eq!(doc.active_layer_id, 3);

        // Empty layer list is restored; all elements are mapped onto the restored layer.
        let mut doc = blank_doc();
        doc.layers.clear();
        doc.active_layer_id = 9;
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "orphan", 100.0, 50.0));
        doc.pages[0].elements.get_mut(&1).unwrap().layer_id = 9;
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.layers.len(), 1);
        assert_eq!(doc.pages[0].elements[&1].layer_id, 1);
        assert_eq!(doc.active_layer_id, 1);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn repair_normalizes_table_dimensions_and_tracks() {
        // Oversized rows are capped; cells and row heights are padded/capped to match.
        let mut doc = blank_doc();
        doc.pages[0].elements.insert(
            1,
            table_element(
                1,
                600,
                2,
                vec![vec!["x".into(), "y".into()]],
                vec![10.0, 20.0],
                vec![5.0],
            ),
        );
        doc.next_element_id = 2;
        doc.repair_loaded_document().unwrap();
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                ..
            } => {
                assert_eq!(*rows, MAX_TABLE_ROWS);
                assert_eq!(*cols, 2);
                assert_eq!(cells.len(), MAX_TABLE_ROWS);
                assert!(cells.iter().all(|row| row.len() == 2));
                assert_eq!(cells[0], vec!["x".to_string(), "y".to_string()]);
                assert_eq!(cells[1], vec![String::new(), String::new()]);
                assert_eq!(col_widths, &vec![10.0, 20.0]);
                assert_eq!(row_heights.len(), MAX_TABLE_ROWS);
            }
            _ => panic!("expected table"),
        }

        // Oversized columns are capped; empty track lists fall back to equal division.
        let mut doc = blank_doc();
        let mut elem = table_element(
            1,
            1,
            700,
            vec![vec!["a".into(), "b".into(), "c".into()]],
            vec![],
            vec![],
        );
        elem.width = 300.0;
        elem.height = 90.0;
        doc.pages[0].elements.insert(1, elem);
        doc.repair_loaded_document().unwrap();
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                ..
            } => {
                assert_eq!((*rows, *cols), (1, MAX_TABLE_COLS));
                assert_eq!(cells.len(), 1);
                assert_eq!(cells[0].len(), MAX_TABLE_COLS);
                assert_eq!(cells[0][2], "c");
                assert_eq!(col_widths.len(), MAX_TABLE_COLS);
                assert_eq!(row_heights.len(), 1);
                assert!((row_heights[0] - 90.0).abs() < 0.01);
                let expected_col_w = 300.0 / MAX_TABLE_COLS as f32;
                assert!((col_widths[0] - expected_col_w).abs() < 0.01);
            }
            _ => panic!("expected table"),
        }

        // Negative tracks clamp to zero; all-zero tracks fall back to an equal split.
        let mut doc = blank_doc();
        doc.pages[0].elements.insert(
            1,
            table_element(
                1,
                2,
                3,
                vec![vec!["a".into(); 3]; 2],
                vec![-5.0, 10.0, 10.0],
                vec![-1.0, 20.0],
            ),
        );
        doc.repair_loaded_document().unwrap();
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table {
                col_widths,
                row_heights,
                ..
            } => {
                assert_eq!(col_widths[0], 0.0);
                assert_eq!(col_widths[1], 10.0);
                assert_eq!(row_heights[0], 0.0);
                assert_eq!(row_heights[1], 20.0);
            }
            _ => panic!("expected table"),
        }
        let mut doc = blank_doc();
        let mut elem = table_element(
            1,
            1,
            2,
            vec![vec!["a".into(), "b".into()]],
            vec![0.0, 0.0],
            vec![0.0],
        );
        elem.width = 200.0;
        elem.height = 60.0;
        doc.pages[0].elements.insert(1, elem);
        doc.repair_loaded_document().unwrap();
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table {
                col_widths,
                row_heights,
                ..
            } => {
                assert_eq!(col_widths, &vec![100.0, 100.0]);
                assert_eq!(row_heights, &vec![60.0]);
            }
            _ => panic!("expected table"),
        }
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn repair_clamps_geometry_payloads_and_print_setup() {
        let mut doc = blank_doc();
        doc.format = PageFormat::Custom {
            width_pt: 0.0,
            height_pt: 1.0e9,
        };
        doc.margins = PageMargins {
            top: -20.0,
            bottom: 5000.0,
            inside_left: 9.0e9,
            outside_right: -1.0,
            bleed: 500.0,
        };
        doc.guides.columns_count = 0;
        doc.guides.row_guides_count = 999;
        doc.guides.column_gutter_pt = -5.0;
        doc.guides.baseline_spacing_pt = 0.0;
        doc.active_page_idx = 77;
        doc.print_setup = Some(PrintSetupSettings {
            print_dpi: 5000.0,
            print_job_copies: 0,
            copies_count: 0,
            source_page_idx: 99,
            sheet_margin_left: -10.0,
            tile_gap_h: 1.0e9,
            cutting_bleed_pt: 1.0e9,
            start_row: 0,
            start_col: 1000,
            ..PrintSetupSettings::default()
        });

        let mut text = text_element(1, "clamp me", 200.0, 60.0);
        text.x = -9.0e9;
        text.y = 9.0e9;
        text.width = -5.0;
        text.height = 2.0e9;
        text.opacity = 2.5;
        text.rotation_deg = 1.0e9;
        if let ElementPayload::TextFrame {
            style,
            columns,
            column_gutter_pt,
            padding_pt,
            ..
        } = &mut text.payload
        {
            style.font_size = 0.0;
            style.line_height_factor = 100.0;
            style.outline_width = -3.0;
            style.shadow.blur = -5.0;
            *columns = 99;
            *column_gutter_pt = -1.0;
            *padding_pt = [-1.0, 9999.0, 0.0, 1.0];
        }
        let mut shape = rectangle_element(2, 10.0, 10.0, 50.0, 50.0, 0.0);
        shape.opacity = -1.0;
        if let ElementPayload::Shape {
            kind,
            stroke,
            shadow,
            fill,
        } = &mut shape.payload
        {
            *kind = ShapeKind::RoundedRect {
                corner_radius: -10.0,
            };
            *fill = FillStyle::LinearGradient {
                start_color: [0; 4],
                end_color: [0; 4],
                angle_deg: 1.0e9,
            };
            stroke.width = -2.0;
            shadow.offset_x = 1.0e9;
            shadow.blur = -1.0;
        }
        let mut pic = picture_element(3, None, 100.0, 80.0);
        if let ElementPayload::PictureFrame {
            crop,
            effective_dpi,
            corner_radius,
            ..
        } = &mut pic.payload
        {
            crop.left = 0.8;
            crop.right = 0.8;
            crop.top = 0.9;
            crop.bottom = 0.9;
            *effective_dpi = 0;
            *corner_radius = 5000.0;
        }
        doc.pages[0].elements.insert(1, text);
        doc.pages[0].elements.insert(2, shape);
        doc.pages[0].elements.insert(3, pic);
        doc.next_element_id = 4;
        doc.repair_loaded_document().unwrap();

        match doc.format {
            PageFormat::Custom {
                width_pt,
                height_pt,
            } => {
                assert_eq!(width_pt, MIN_PAGE_DIM_PT);
                assert_eq!(height_pt, MAX_PAGE_DIM_PT);
            }
            _ => panic!("expected custom format"),
        }
        assert_eq!(doc.margins.top, 0.0);
        assert_eq!(doc.margins.bottom, MAX_PAGE_MARGIN_PT);
        assert_eq!(doc.margins.inside_left, MAX_PAGE_MARGIN_PT);
        assert_eq!(doc.margins.outside_right, 0.0);
        assert_eq!(doc.margins.bleed, MAX_BLEED_PT);
        assert_eq!(doc.guides.columns_count, 1);
        assert_eq!(doc.guides.row_guides_count, MAX_GUIDE_COUNT);
        assert_eq!(doc.guides.column_gutter_pt, 0.0);
        assert_eq!(doc.guides.baseline_spacing_pt, MIN_BASELINE_SPACING_PT);
        assert_eq!(doc.active_page_idx, 0);

        let t = &doc.pages[0].elements[&1];
        assert_eq!(t.x, -MAX_ELEMENT_COORD_PT);
        assert_eq!(t.y, MAX_ELEMENT_COORD_PT);
        assert_eq!(t.width, 0.0);
        assert_eq!(t.height, MAX_ELEMENT_DIM_PT);
        assert_eq!(t.opacity, 1.0);
        assert_eq!(t.rotation_deg, MAX_ROTATION_DEG);
        match &t.payload {
            ElementPayload::TextFrame {
                style,
                columns,
                column_gutter_pt,
                padding_pt,
                ..
            } => {
                assert_eq!(*columns, MAX_TEXT_COLUMNS);
                assert_eq!(style.font_size, MIN_FONT_SIZE_PT);
                assert_eq!(style.line_height_factor, MAX_LINE_HEIGHT_FACTOR);
                assert_eq!(style.outline_width, 0.0);
                assert_eq!(style.shadow.blur, 0.0);
                assert_eq!(*column_gutter_pt, 0.0);
                assert_eq!(padding_pt[0], 0.0);
                assert_eq!(padding_pt[1], MAX_TEXT_PADDING_PT);
                assert_eq!(padding_pt[2], 0.0);
                assert_eq!(padding_pt[3], 1.0);
            }
            _ => panic!("expected text"),
        }
        let s = &doc.pages[0].elements[&2];
        assert_eq!(s.opacity, 0.0);
        match &s.payload {
            ElementPayload::Shape {
                kind,
                fill,
                stroke,
                shadow,
            } => {
                assert!(
                    matches!(kind, ShapeKind::RoundedRect { corner_radius } if *corner_radius == 0.0)
                );
                assert!(
                    matches!(fill, FillStyle::LinearGradient { angle_deg, .. } if *angle_deg == MAX_GRADIENT_ANGLE_DEG)
                );
                assert_eq!(stroke.width, 0.0);
                assert_eq!(shadow.offset_x, MAX_SHADOW_OFFSET_PT);
                assert_eq!(shadow.blur, 0.0);
            }
            _ => panic!("expected shape"),
        }
        let p = &doc.pages[0].elements[&3];
        match &p.payload {
            ElementPayload::PictureFrame {
                crop,
                effective_dpi,
                corner_radius,
                ..
            } => {
                assert_eq!(*effective_dpi, 1);
                assert_eq!(*corner_radius, MAX_CORNER_RADIUS_PT);
                assert!(crop.left <= 0.9 && crop.right <= 0.9 && crop.left + crop.right <= 0.9501);
                assert!(crop.top <= 0.9 && crop.bottom <= 0.9 && crop.top + crop.bottom <= 0.9501);
            }
            _ => panic!("expected picture"),
        }

        let setup = doc.print_setup.as_ref().unwrap();
        assert_eq!(setup.print_dpi, MAX_PRINT_DPI);
        assert_eq!(setup.print_job_copies, 1);
        assert_eq!(setup.copies_count, 1);
        assert_eq!(setup.source_page_idx, 0);
        assert_eq!(setup.sheet_margin_left, 0.0);
        assert_eq!(setup.tile_gap_h, MAX_TILE_GAP_PT);
        assert_eq!(setup.cutting_bleed_pt, MAX_CUTTING_BLEED_PT);
        assert_eq!(setup.start_row, 1);
        assert_eq!(setup.start_col, MAX_START_ROW_COL);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn repair_reports_id_space_overflow_and_handles_empty_documents() {
        // Stored next_element_id at u64::MAX cannot be incremented.
        let mut doc = blank_doc();
        doc.next_element_id = u64::MAX;
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(err.contains("overflow"), "unexpected error: {}", err);

        // An element at u64::MAX also overflows.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(u64::MAX, text_element(u64::MAX, "max", 100.0, 50.0));
        doc.next_element_id = 1;
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(err.contains("overflow"), "unexpected error: {}", err);

        // A page ID at u64::MAX leaves no room for the next page ID -> overflow error.
        let mut doc = blank_doc();
        doc.pages[0].id = u64::MAX;
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(err.contains("overflow"), "unexpected error: {}", err);

        // A document with no pages gets a page, a valid active index and a unique page ID.
        let mut doc = blank_doc();
        doc.pages.clear();
        doc.active_page_idx = 5;
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].id, 1);
        assert_eq!(doc.active_page_idx, 0);
        assert!(doc.validate_for_save().is_ok());

        // Duplicate page IDs are reassigned above the current maximum.
        let mut doc = blank_doc();
        doc.pages = vec![
            DocumentPage::new(5, "A".into()),
            DocumentPage::new(5, "B".into()),
            DocumentPage::new(7, "C".into()),
        ];
        doc.active_page_idx = 99;
        doc.repair_loaded_document().unwrap();
        let ids: Vec<u64> = doc.pages.iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![5, 8, 7]);
        assert_eq!(doc.active_page_idx, 2);
        assert!(doc.validate_for_save().is_ok());
    }

    // ------------------------------------------------------------------
    // validate_for_save
    // ------------------------------------------------------------------

    #[test]
    fn validate_for_save_rejects_broken_invariants() {
        // A blank document is valid.
        let doc = blank_doc();
        assert!(doc.validate_for_save().is_ok());

        // Duplicate element IDs across pages.
        let mut doc = blank_doc();
        let mut p2 = DocumentPage::new(2, "Page 2".into());
        p2.elements.insert(1, text_element(1, "dup", 100.0, 50.0));
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "orig", 100.0, 50.0));
        doc.pages.push(p2);
        doc.next_element_id = 2;
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("duplicate element ID"));

        // Duplicate element ID between a page and the master page.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "orig", 100.0, 50.0));
        doc.master_page
            .elements
            .insert(1, text_element(1, "master dup", 100.0, 50.0));
        doc.next_element_id = 2;
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("duplicate element ID"));

        // Map key does not match element.id.
        let mut doc = blank_doc();
        let elem = text_element(99, "mismatch", 100.0, 50.0);
        doc.pages[0].elements.insert(1, elem);
        doc.next_element_id = 100;
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("map key"), "unexpected error: {}", err);

        // next_element_id must be greater than the largest element ID.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(5, text_element(5, "x", 100.0, 50.0));
        doc.next_element_id = 5;
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("next_element_id"));
        doc.next_element_id = 6;
        assert!(doc.validate_for_save().is_ok());
        doc.next_element_id = 0;
        assert!(doc.validate_for_save().is_err());

        // Stale element group reference.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "x", 100.0, 50.0));
        doc.next_element_id = 2;
        doc.element_groups.insert(123, 1);
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("missing element ID"));

        // Duplicate page IDs.
        let mut doc = blank_doc();
        doc.pages
            .push(DocumentPage::new(1, "Page 1 duplicate".into()));
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("Duplicate page ID"));

        // Invalid active_page_idx.
        let mut doc = blank_doc();
        doc.active_page_idx = 9;
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("active_page_idx"));

        // Invalid active layer.
        let mut doc = blank_doc();
        doc.active_layer_id = 250;
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("active_layer_id"));

        // Table dimensions beyond the cap.
        let mut doc = blank_doc();
        doc.pages[0].elements.insert(
            1,
            table_element(1, MAX_TABLE_ROWS + 1, 1, vec![], vec![], vec![]),
        );
        doc.next_element_id = 2;
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("rows"), "unexpected error: {}", err);

        // Table cells that do not match declared rows/cols.
        let mut doc = blank_doc();
        doc.pages[0].elements.insert(
            1,
            table_element(
                1,
                2,
                2,
                vec![vec!["a".into(), "b".into()]],
                vec![10.0, 10.0],
                vec![10.0, 10.0],
            ),
        );
        doc.next_element_id = 2;
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("cell rows"), "unexpected error: {}", err);
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());

        // Newer schema versions are not overwritten.
        let mut doc = blank_doc();
        doc.schema_version = CURRENT_SCHEMA_VERSION + 1;
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("schema version"));
    }

    // ------------------------------------------------------------------
    // content_json (dirty-tracking baseline)
    // ------------------------------------------------------------------

    #[test]
    fn content_json_excludes_view_state_and_includes_print_setup() {
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "hello", 100.0, 50.0));
        doc.next_element_id = 2;
        let settings = PrintSetupSettings::default();
        let baseline = doc.content_json(&settings);

        // View/session state must not affect the content baseline.
        doc.show_master_items = true;
        doc.active_page_idx = 0;
        doc.editing_master_page = true;
        doc.guides.show_margins = false;
        doc.guides.columns_count = 5;
        doc.unit_system = UnitSystem::Millimeters;
        doc.active_layer_id = 3;
        assert_eq!(doc.content_json(&settings), baseline);

        // Content changes must affect it.
        doc.title = "Renamed".to_string();
        assert_ne!(doc.content_json(&settings), baseline);
        doc.title = "Untitled Document.oxpub".to_string();
        doc.pages[0].elements.get_mut(&1).unwrap().payload = ElementPayload::Shape {
            kind: ShapeKind::Rectangle { corner_radius: 0.0 },
            fill: FillStyle::Solid([1, 2, 3, 255]),
            stroke: StrokeStyle::default(),
            shadow: ShadowEffect::default(),
        };
        assert_ne!(doc.content_json(&settings), baseline);

        // Print setup is embedded even though the document's own copy is None, and changes to the
        // supplied settings change the baseline.
        let mut other = settings.clone();
        other.print_dpi = 600.0;
        assert_ne!(doc.content_json(&settings), doc.content_json(&other));

        let value: serde_json::Value = serde_json::from_str(&baseline).unwrap();
        let obj = value.as_object().expect("content view should be an object");
        for key in [
            "schema_version",
            "title",
            "format",
            "margins",
            "pages",
            "master_page",
            "next_element_id",
            "user_guides",
            "layers",
            "color_scheme",
            "page_numbering",
            "print_setup",
            "element_groups",
            "csv_headers",
            "csv_rows",
            "author",
        ] {
            assert!(obj.contains_key(key), "content_json missing '{}'", key);
        }
        for key in [
            "show_master_items",
            "active_page_idx",
            "editing_master_page",
            "guides",
            "unit_system",
            "active_layer_id",
        ] {
            assert!(
                !obj.contains_key(key),
                "content_json must exclude view field '{}'",
                key
            );
        }
        assert_eq!(obj["print_setup"]["print_dpi"], serde_json::json!(300.0));
        assert!(obj["print_setup"]["page_range_text"].is_string());
    }

    // ------------------------------------------------------------------
    // Templates
    // ------------------------------------------------------------------

    #[test]
    fn templates_have_valid_unique_ids_and_pass_validation() {
        let templates: Vec<(&str, PublisherDocument)> = vec![
            (
                "blank",
                PublisherDocument::create_blank_document(PageFormat::A4Portrait),
            ),
            ("brochure", PublisherDocument::create_brochure_template()),
            ("tent", PublisherDocument::create_tent_card_flyer()),
            ("business", PublisherDocument::create_business_card_matrix()),
            ("decal", PublisherDocument::create_decal_template()),
        ];
        for (name, mut doc) in templates {
            assert_eq!(
                doc.schema_version, CURRENT_SCHEMA_VERSION,
                "{}: schema version",
                name
            );
            let max_id = max_element_id(&doc);
            assert!(
                doc.next_element_id > max_id,
                "{}: next_element_id {} must exceed max element id {}",
                name,
                doc.next_element_id,
                max_id
            );
            let mut ids = HashSet::new();
            for page in doc.pages.iter().chain(std::iter::once(&doc.master_page)) {
                for (&id, elem) in &page.elements {
                    assert!(ids.insert(id), "{}: duplicate element id {}", name, id);
                    assert_eq!(id, elem.id, "{}: map key mismatch for element {}", name, id);
                }
            }
            doc.validate_for_save()
                .unwrap_or_else(|e| panic!("{}: template failed validate_for_save: {}", name, e));
            doc.repair_loaded_document()
                .unwrap_or_else(|e| panic!("{}: template failed repair: {}", name, e));
            assert!(
                doc.next_element_id > max_element_id(&doc),
                "{}: next id after repair",
                name
            );
            doc.validate_for_save().unwrap_or_else(|e| {
                panic!("{}: template failed validate after repair: {}", name, e)
            });
        }
    }

    // ------------------------------------------------------------------
    // calculate_grid / imposition
    // ------------------------------------------------------------------

    #[test]
    fn calculate_grid_preserves_normal_layout_semantics() {
        // Business card page on A4 portrait, auto grid + step-and-repeat copies.
        let mut doc = blank_doc();
        doc.format = PageFormat::BusinessCardUS; // 252 x 144
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
        setup.auto_calculate_grid = true;
        setup.copies_count = 10;
        let grid = setup.calculate_grid(&doc);
        assert_eq!(grid.sheet_dim, egui::vec2(595.28, 841.89));
        assert_eq!(grid.page_dim, egui::vec2(252.0, 144.0));
        assert_eq!((grid.cols, grid.rows), (2, 5));
        assert_eq!(grid.tiles_per_sheet, 10);
        assert_eq!(grid.total_sheets, 1);
        assert!((grid.step_x - 252.0).abs() < 0.001);
        assert!((grid.step_y - 144.0).abs() < 0.001);

        // 11 tiles need a second sheet.
        setup.copies_count = 11;
        assert_eq!(setup.calculate_grid(&doc).total_sheets, 2);

        // OnePagePerSheet: 1x1 centered, one sheet per page.
        let mut one = PrintSetupSettings::default();
        one.layout_mode = PrintLayoutMode::OnePagePerSheet;
        let grid = one.calculate_grid(&doc);
        assert_eq!((grid.cols, grid.rows, grid.tiles_per_sheet), (1, 1, 1));
        assert_eq!(grid.total_sheets, 1);
        assert!((grid.start_x - (595.28 - 252.0) * 0.5).abs() < 0.01);

        // Manual grid is clamped to 1..=12.
        let mut manual = PrintSetupSettings::default();
        manual.layout_mode = PrintLayoutMode::MultiplePagesPerSheet;
        manual.auto_calculate_grid = false;
        manual.manual_cols = 0;
        manual.manual_rows = 100;
        let grid = manual.calculate_grid(&doc);
        assert_eq!((grid.cols, grid.rows), (1, 12));
        assert_eq!(grid.tiles_per_sheet, 12);
    }

    #[test]
    fn calculate_grid_uses_pvc_id_sheet_physical_dimensions() {
        let mut setup = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MultipleCopiesPerSheet,
            target_paper: PageFormat::PvcIdSheet,
            auto_calculate_grid: true,
            ..PrintSetupSettings::default()
        };

        let mut one_inch = blank_doc();
        one_inch.format = PageFormat::Custom {
            width_pt: 72.0,
            height_pt: 72.0,
        };
        let portrait = setup.calculate_grid(&one_inch);
        assert!(
            (portrait.sheet_dim.x - 200.0_f32 * POINTS_PER_MM).abs() < 1e-3_f32,
            "PVC ID Sheet width must be 200 mm"
        );
        assert!(
            (portrait.sheet_dim.y - 300.0_f32 * POINTS_PER_MM).abs() < 1e-3_f32,
            "PVC ID Sheet height must be 300 mm"
        );
        assert_eq!((portrait.cols, portrait.rows), (7, 11));
        assert_eq!(portrait.tiles_per_sheet, 77);

        setup.target_paper = PageFormat::PvcIdSheetLandscape;
        let landscape = setup.calculate_grid(&one_inch);
        assert_eq!((landscape.cols, landscape.rows), (11, 7));
        assert_eq!(landscape.tiles_per_sheet, 77);
        assert!(
            (landscape.sheet_dim.x - 300.0_f32 * POINTS_PER_MM).abs() < 1e-3_f32
                && (landscape.sheet_dim.y - 200.0_f32 * POINTS_PER_MM).abs() < 1e-3_f32
        );

        let mut passport = blank_doc();
        passport.format = PageFormat::Custom {
            width_pt: MIXED_TILE_PASSPORT_W_PT,
            height_pt: MIXED_TILE_PASSPORT_H_PT,
        };
        setup.target_paper = PageFormat::PvcIdSheet;
        let passport_grid = setup.calculate_grid(&passport);
        assert_eq!((passport_grid.cols, passport_grid.rows), (5, 6));
        assert_eq!(passport_grid.tiles_per_sheet, 30);
    }

    #[test]
    fn cutting_bleed_expands_printed_grid_but_keeps_final_trim_size() {
        let mut setup = PrintSetupSettings {
            layout_mode: PrintLayoutMode::MultipleCopiesPerSheet,
            target_paper: PageFormat::PvcIdSheet,
            auto_calculate_grid: true,
            center_on_sheet: false,
            ..PrintSetupSettings::default()
        };
        let mut doc = blank_doc();
        doc.format = PageFormat::Custom {
            width_pt: 86.0_f32 * POINTS_PER_MM,
            height_pt: 54.0_f32 * POINTS_PER_MM,
        };
        setup.cutting_bleed_pt = POINTS_PER_MM;
        let grid = setup.calculate_grid(&doc);
        assert_eq!(
            (
                (grid.page_dim.x / POINTS_PER_MM).round() as i32,
                (grid.page_dim.y / POINTS_PER_MM).round() as i32,
            ),
            (86, 54)
        );
        assert!((grid.print_page_dim.x / POINTS_PER_MM - 88.0).abs() < 1e-3);
        assert!((grid.print_page_dim.y / POINTS_PER_MM - 56.0).abs() < 1e-3);
        assert!((grid.step_x / POINTS_PER_MM - 88.0).abs() < 1e-3);
        assert!((grid.step_y / POINTS_PER_MM - 56.0).abs() < 1e-3);
        assert!((grid.cutting_bleed_pt - POINTS_PER_MM).abs() < 1e-4);
        assert_eq!((grid.cols, grid.rows), (2, 5));

        // The final trim origin is inset by the bleed inside the printed footprint.
        let first_printed_x = grid.start_x - grid.cutting_bleed_pt;
        assert!(
            (first_printed_x - setup.sheet_margin_left).abs() < 1e-3,
            "printed grid should start at the sheet margin"
        );

        // The same 1 mm per-side bleed drops a 1x1 grid from 77 to 60 tiles on PVC ID Sheet.
        let mut one_inch = blank_doc();
        one_inch.format = PageFormat::Custom {
            width_pt: 72.0,
            height_pt: 72.0,
        };
        let b = setup.calculate_grid(&one_inch);
        assert_eq!((b.cols, b.rows), (6, 10));
        assert_eq!(b.tiles_per_sheet, 60);

        setup.layout_mode = PrintLayoutMode::OnePagePerSheet;
        let one_page = setup.calculate_grid(&doc);
        assert_eq!(one_page.cutting_bleed_pt, 0.0);
        assert_eq!(one_page.print_page_dim, one_page.page_dim);
        setup.layout_mode = PrintLayoutMode::Booklet;
        let booklet = setup.calculate_grid(&doc);
        assert_eq!(booklet.cutting_bleed_pt, 0.0);
        assert_eq!(booklet.print_page_dim, booklet.page_dim);
    }

    #[test]
    fn mixed_tile_cutting_bleed_packs_enlarged_footprints_with_trim_inset() {
        let doc = blank_doc();
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MixedTiles;
        setup.target_paper = PageFormat::Photo5RPortrait;
        setup.center_on_sheet = false;
        setup.cutting_bleed_pt = POINTS_PER_MM;
        setup.mixed_tiles = vec![MixedTileSpec {
            source_page_idx: 0,
            width_pt: 72.0,
            height_pt: 72.0,
            copies: 2,
            fill: false,
        }];
        let layout = setup.calculate_mixed_layout(&doc);
        assert!(layout.error.is_none());
        assert_eq!(layout.sheets.len(), 1);
        assert_eq!(layout.sheets[0].placements.len(), 2);
        let a = layout.sheets[0].placements[0];
        let b = layout.sheets[0].placements[1];
        assert!((a.width_pt - 72.0).abs() < 1e-3);
        assert!((a.height_pt - 72.0).abs() < 1e-3);
        assert!(
            (a.x_pt / POINTS_PER_MM - (setup.sheet_margin_left / POINTS_PER_MM + 1.0)).abs() < 1e-3
        );
        assert!(
            (a.y_pt / POINTS_PER_MM - (setup.sheet_margin_top / POINTS_PER_MM + 1.0)).abs() < 1e-3
        );
        let trim_gap = b.x_pt - (a.x_pt + a.width_pt);
        assert!(
            trim_gap + 0.001_f32 >= POINTS_PER_MM * 2.0_f32,
            "bleed areas from neighbouring tiles must not intrude into final trim"
        );
        let print_left = a.x_pt - layout.bleed_pt;
        let print_top = a.y_pt - layout.bleed_pt;
        assert!((print_left - setup.sheet_margin_left).abs() < 1e-3);
        assert!((print_top - setup.sheet_margin_top).abs() < 1e-3);
        let print_right = b.x_pt - layout.bleed_pt + b.width_pt + layout.bleed_pt * 2.0_f32;
        let sheet_w = setup.target_paper.dimensions_pt().x;
        assert!(print_right <= sheet_w - setup.sheet_margin_right + 0.001_f32);
    }

    #[test]
    fn calculate_grid_clamps_pathological_inputs() {
        // Tiny custom page with no margins: auto grid would be thousands of tiles; it is capped.
        let mut doc = blank_doc();
        doc.format = PageFormat::Custom {
            width_pt: 2.0,
            height_pt: 2.0,
        };
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
        setup.auto_calculate_grid = true;
        setup.sheet_margin_left = 0.0;
        setup.sheet_margin_right = 0.0;
        setup.sheet_margin_top = 0.0;
        setup.sheet_margin_bottom = 0.0;
        let grid = setup.calculate_grid(&doc);
        assert_eq!(grid.cols, MAX_AUTO_GRID_COLS);
        assert_eq!(grid.rows, MAX_AUTO_GRID_ROWS);
        assert_eq!(
            grid.tiles_per_sheet,
            MAX_AUTO_GRID_COLS * MAX_AUTO_GRID_ROWS
        );

        // Negative margins/gaps must not inflate the grid or produce negative steps.
        let mut doc = blank_doc();
        doc.format = PageFormat::VehicleDecal; // 324 x 288
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
        setup.auto_calculate_grid = true;
        setup.sheet_margin_left = -100.0;
        setup.sheet_margin_right = 0.0;
        setup.sheet_margin_top = 0.0;
        setup.sheet_margin_bottom = 0.0;
        setup.tile_gap_h = -50.0;
        setup.tile_gap_v = -50.0;
        let grid = setup.calculate_grid(&doc);
        // avail_w = 595.28 (not 695.28) -> floor(595.28 / 324) = 1; avail_h = 841.89 -> 2 rows.
        assert_eq!((grid.cols, grid.rows), (1, 2));
        assert!((grid.step_x - 324.0).abs() < 0.001);
        assert!((grid.step_y - 288.0).abs() < 0.001);
        assert!(grid.step_x > 0.0 && grid.step_y > 0.0);

        // Huge copy counts cannot overflow or build unbounded sheet counts.
        let mut doc = blank_doc();
        doc.format = PageFormat::BusinessCardUS;
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
        setup.copies_count = usize::MAX;
        let grid = setup.calculate_grid(&doc);
        assert_eq!(grid.total_sheets, 1_000); // 9999 capped tiles / 10 per sheet

        // Huge page counts are capped to MAX_TOTAL_SHEETS.
        let mut big = blank_doc(); // Letter portrait 612 x 792 -> one tile on A4 portrait
        big.pages = (0..MAX_DOCUMENT_PAGES + 1)
            .map(|i| DocumentPage::new(i as u64 + 1, format!("Page {}", i + 1)))
            .collect();
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MultiplePagesPerSheet;
        let grid = setup.calculate_grid(&big);
        assert_eq!((grid.cols, grid.rows), (1, 1));
        assert_eq!(grid.total_sheets, MAX_TOTAL_SHEETS);

        // start_row/start_col clamp into the grid's rows/cols.
        let mut doc = blank_doc();
        doc.format = PageFormat::BusinessCardUS;
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
        setup.copies_count = 10;
        setup.start_row = usize::MAX;
        setup.start_col = usize::MAX;
        let grid = setup.calculate_grid(&doc);
        // start_slot = (rows-1)*cols + (cols-1) = 4*2 + 1 = 9 -> second sheet is needed.
        assert_eq!(grid.total_sheets, 2);
    }

    #[test]
    fn mixed_tile_layout_packs_different_sizes_and_centers_rows() {
        let mut doc = blank_doc();
        doc.pages.push(DocumentPage::new(2, "Page 2".into()));
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MixedTiles;
        setup.target_paper = PageFormat::Photo3RPortrait;
        setup.mixed_tiles = vec![
            MixedTileSpec {
                source_page_idx: 0,
                width_pt: 72.0,
                height_pt: 72.0,
                copies: 4,
                fill: false,
            },
            MixedTileSpec {
                source_page_idx: 1,
                width_pt: 144.0,
                height_pt: 144.0,
                copies: 1,
                fill: false,
            },
        ];
        let layout = setup.calculate_mixed_layout(&doc);
        assert!(
            layout.error.is_none(),
            "unexpected error: {:?}",
            layout.error
        );
        assert_eq!(layout.total_tiles, 5);
        assert_eq!(layout.sheets.len(), 1);
        let placements = &layout.sheets[0].placements;
        assert_eq!(placements.len(), 5);
        // Tallest tile first, then 1x1 copies in rows of two. All rows are centered.
        assert_eq!(placements[0].spec_idx, 1);
        assert_eq!(placements[0].source_page_idx, 1);
        assert_eq!(
            (placements[0].width_pt, placements[0].height_pt),
            (144.0, 144.0)
        );
        assert!((placements[0].x_pt - 54.0).abs() < 0.01);
        assert!((placements[0].y_pt - 36.0).abs() < 0.01);
        assert!((placements[1].x_pt - 54.0).abs() < 0.01);
        assert!((placements[1].y_pt - 180.0).abs() < 0.01);
        assert!((placements[2].x_pt - 126.0).abs() < 0.01);
        assert!((placements[2].y_pt - 180.0).abs() < 0.01);
        assert!((placements[3].y_pt - 252.0).abs() < 0.01);
        assert!((placements[4].y_pt - 252.0).abs() < 0.01);
        for p in placements {
            assert!(p.x_pt >= 21.6 - 0.01 && p.x_pt + p.width_pt <= 252.0 - 21.6 + 0.01);
            assert!(p.y_pt >= 18.0 - 0.01 && p.y_pt + p.height_pt <= 360.0 - 18.0 + 0.01);
        }
        let grid = setup.calculate_grid(&doc);
        assert_eq!(grid.total_sheets, 1);
        assert_eq!(grid.tiles_per_sheet, 5);
    }

    #[test]
    fn mixed_tile_layout_wraps_to_additional_sheets_and_reports_errors() {
        let doc = blank_doc();
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MixedTiles;
        setup.target_paper = PageFormat::Photo3RPortrait;
        setup.mixed_tiles = vec![MixedTileSpec {
            source_page_idx: 0,
            width_pt: 72.0,
            height_pt: 72.0,
            copies: 10,
            fill: false,
        }];
        let layout = setup.calculate_mixed_layout(&doc);
        assert!(layout.error.is_none());
        assert_eq!(layout.total_tiles, 10);
        // 2 across x 4 down = 8 tiles/sheet on 3R after default margins.
        assert_eq!(layout.sheets.len(), 2);
        assert_eq!(layout.sheets[0].placements.len(), 8);
        assert_eq!(layout.sheets[1].placements.len(), 2);
        assert_eq!(setup.calculate_grid(&doc).total_sheets, 2);

        // A tile larger than the printable area is rejected instead of clipped.
        setup.mixed_tiles = vec![MixedTileSpec {
            source_page_idx: 0,
            width_pt: 300.0,
            height_pt: 100.0,
            copies: 1,
            fill: false,
        }];
        let too_large = setup.calculate_mixed_layout(&doc);
        assert!(too_large.error.is_some());
        assert!(too_large.sheets.is_empty());

        // Empty tile lists get a clear error rather than a blank sheet.
        setup.mixed_tiles.clear();
        let empty = setup.calculate_mixed_layout(&doc);
        assert!(empty.error.is_some());
    }

    #[test]
    fn mixed_tile_layout_tucks_short_tiles_into_gaps() {
        let doc = blank_doc();
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MixedTiles;
        setup.target_paper = PageFormat::Photo5RLandscape;
        setup.mixed_tiles = vec![
            MixedTileSpec {
                source_page_idx: 0,
                width_pt: MIXED_TILE_PASSPORT_W_PT,
                height_pt: MIXED_TILE_PASSPORT_H_PT,
                copies: 4,
                fill: true,
            },
            MixedTileSpec {
                source_page_idx: 0,
                width_pt: MIXED_TILE_ONE_INCH_PT,
                height_pt: MIXED_TILE_ONE_INCH_PT,
                copies: 7,
                fill: false,
            },
        ];
        let layout = setup.calculate_mixed_layout(&doc);
        assert!(
            layout.error.is_none(),
            "unexpected error: {:?}",
            layout.error
        );
        assert_eq!(layout.total_tiles, 11);
        assert_eq!(layout.sheets.len(), 1);
        let placements = &layout.sheets[0].placements;
        assert_eq!(placements.len(), 11);
        for (i, a) in placements.iter().enumerate() {
            assert!(a.x_pt >= setup.sheet_margin_left - 0.01_f32);
            assert!(a.y_pt >= setup.sheet_margin_top - 0.01_f32);
            assert!(
                a.x_pt + a.width_pt <= layout.sheet_dim.x - setup.sheet_margin_right + 0.01_f32
            );
            assert!(
                a.y_pt + a.height_pt <= layout.sheet_dim.y - setup.sheet_margin_bottom + 0.01_f32
            );
            for b in &placements[i + 1..] {
                let overlap_x = (a.x_pt + a.width_pt).min(b.x_pt + b.width_pt) - a.x_pt.max(b.x_pt);
                let overlap_y =
                    (a.y_pt + a.height_pt).min(b.y_pt + b.height_pt) - a.y_pt.max(b.y_pt);
                assert!(
                    overlap_x <= 0.01_f32 || overlap_y <= 0.01_f32,
                    "tiles overlap: {a:?} and {b:?}"
                );
            }
        }

        // The final 1x1 copy tucks under the first 1x1 row instead of becoming a centered
        // lone row at the bottom of the sheet.
        let one_inch: Vec<_> = placements
            .iter()
            .filter(|p| (p.width_pt - MIXED_TILE_ONE_INCH_PT).abs() < 0.01_f32)
            .collect();
        assert_eq!(one_inch.len(), 7);
        let max_y = one_inch.iter().map(|p| p.y_pt).fold(f32::MIN, f32::max);
        let bottom: Vec<_> = one_inch
            .iter()
            .filter(|p| (p.y_pt - max_y).abs() < 0.01_f32)
            .collect();
        assert_eq!(bottom.len(), 1);
        let block_left = placements
            .iter()
            .map(|p| p.x_pt)
            .fold(f32::INFINITY, f32::min);
        assert!(
            (bottom[0].x_pt - block_left).abs() < 0.01_f32,
            "bottom 1x1 tile should tuck against the block edge, not center alone"
        );
    }

    #[test]
    fn mixed_tile_settings_roundtrip_and_repair_defaults() {
        let mut settings = PrintSetupSettings::default();
        settings.layout_mode = PrintLayoutMode::MixedTiles;
        settings.pdf_vector = true;
        settings.pdf_tagged = true;
        settings.pdf_anchor_bookmarks = true;
        settings.mixed_tiles = vec![MixedTileSpec {
            source_page_idx: 9,
            width_pt: 1.0,
            height_pt: 1.0e9,
            copies: 0,
            fill: true,
        }];
        let mut doc = blank_doc();
        doc.print_setup = Some(settings);
        doc.repair_loaded_document().unwrap();
        let repaired = doc.print_setup.as_ref().unwrap();
        assert_eq!(repaired.mixed_tiles.len(), 1);
        let tile = &repaired.mixed_tiles[0];
        assert_eq!(tile.source_page_idx, 0);
        assert_eq!(tile.width_pt, MIN_MIXED_TILE_PT);
        assert_eq!(tile.height_pt, MAX_MIXED_TILE_PT);
        assert_eq!(tile.copies, 1);
        assert!(tile.fill);
        assert!(!repaired.pdf_vector);
        assert!(!repaired.pdf_tagged);
        assert!(!repaired.pdf_anchor_bookmarks);

        let mut empty = blank_doc();
        let mut setup = PrintSetupSettings::default();
        setup.layout_mode = PrintLayoutMode::MixedTiles;
        empty.print_setup = Some(setup);
        empty.repair_loaded_document().unwrap();
        let repaired = empty.print_setup.as_ref().unwrap();
        assert_eq!(repaired.mixed_tiles.len(), 1);
        assert_eq!(repaired.mixed_tiles[0].source_page_idx, 0);
        assert_eq!(
            repaired.mixed_tiles[0].width_pt,
            empty.format.dimensions_pt().x
        );

        // Legacy JSON without the field still loads.
        let loaded: PrintSetupSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(loaded.mixed_tiles.is_empty());
        assert_eq!(loaded.cutting_bleed_pt, 0.0);
    }

    #[test]
    fn mixed_tile_quick_add_presets_match_physical_sizes() {
        assert!((MIXED_TILE_ONE_INCH_PT - POINTS_PER_INCH).abs() < 1e-4_f32);
        assert!((MIXED_TILE_TWO_INCH_PT - 2.0_f32 * POINTS_PER_INCH).abs() < 1e-4_f32);
        assert!((MIXED_TILE_PASSPORT_W_PT - 35.0_f32 * POINTS_PER_MM).abs() < 1e-4_f32);
        assert!((MIXED_TILE_PASSPORT_H_PT - 45.0_f32 * POINTS_PER_MM).abs() < 1e-4_f32);
    }

    #[test]
    fn passport_tile_auto_crop_migration_runs_once() {
        let passport = MixedTileSpec {
            width_pt: MIXED_TILE_PASSPORT_W_PT,
            height_pt: MIXED_TILE_PASSPORT_H_PT,
            fill: false,
            ..Default::default()
        };
        let mut doc = blank_doc();
        let mut setup = PrintSetupSettings::default();
        setup.mixed_tiles = vec![passport];
        doc.print_setup = Some(setup);
        doc.repair_loaded_document().unwrap();
        let repaired = doc.print_setup.as_ref().unwrap();
        assert!(repaired.mixed_tiles[0].fill);
        assert!(repaired.mixed_passport_autocrop_migrated);

        // After the migration marker is set, an explicit Fill-off choice stays off.
        let mut second = blank_doc();
        let mut setup = PrintSetupSettings::default();
        setup.mixed_passport_autocrop_migrated = true;
        setup.mixed_tiles = vec![MixedTileSpec {
            fill: false,
            ..passport
        }];
        second.print_setup = Some(setup);
        second.repair_loaded_document().unwrap();
        assert!(!second.print_setup.as_ref().unwrap().mixed_tiles[0].fill);
    }

    // ------------------------------------------------------------------
    // Preflight
    // ------------------------------------------------------------------

    #[test]
    fn preflight_audits_master_page_and_flags_overset() {
        let mut doc = blank_doc();
        let mut master_elem = text_element(
            50,
            "This master text is far too long to fit in a tiny frame",
            10.0,
            10.0,
        );
        master_elem.x = 20.0;
        master_elem.y = 20.0;
        doc.master_page.elements.insert(50, master_elem);
        // Page 2 has its own overset frame.
        doc.pages.push(DocumentPage::new(2, "Page 2".into()));
        let mut page_elem = text_element(
            7,
            "This page text is also far too long for its tiny frame",
            10.0,
            10.0,
        );
        page_elem.x = 20.0;
        page_elem.y = 20.0;
        doc.pages[1].elements.insert(7, page_elem);
        doc.next_element_id = 51;

        let issues = PreflightEngine::audit(&doc);
        // Master text is laid out for every page, so the (always overset) master frame is reported
        // once per page with the actual page index and `is_master = true`.
        let master_issues: Vec<&PreflightIssue> = issues.iter().filter(|i| i.is_master).collect();
        assert_eq!(
            master_issues.len(),
            2,
            "master text should be audited per page, got {:?}",
            issues
                .iter()
                .map(|i| (i.is_master, i.page_index, i.title.as_str()))
                .collect::<Vec<_>>()
        );
        for (expected_page, issue) in master_issues.iter().enumerate() {
            assert_eq!(issue.title, "Overset Text Frame");
            assert_eq!(issue.page_index, expected_page);
            assert_eq!(issue.element_id, Some(50));
        }
        let page_issue = issues
            .iter()
            .find(|i| !i.is_master)
            .expect("page issue expected");
        assert_eq!(page_issue.title, "Overset Text Frame");
        assert_eq!(page_issue.page_index, 1);
        assert_eq!(page_issue.element_id, Some(7));
    }

    #[test]
    fn preflight_uses_expanded_tokens_for_overset_estimates() {
        // 12 pages -> {#total} expands to "12" (2 chars). The 16x20pt frame fits 2 chars on one
        // line, so the literal "{#total}" (7 chars) would have been a false positive.
        let mut doc = doc_with_pages(12);
        doc.next_element_id = 10;
        let mut elem = text_element(1, "{#total}", 16.0, 20.0);
        elem.x = 20.0;
        elem.y = 20.0;
        doc.pages[0].elements.insert(1, elem);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues.iter().all(|i| i.title != "Overset Text Frame"),
            "expanded '12' should fit, got {:?}",
            issues
                .iter()
                .map(|i| (&i.title, &i.detail))
                .collect::<Vec<_>>()
        );

        // First-page suppression: {#page} expands to "" on page 0 -> empty text is not overset.
        let mut doc = doc_with_pages(3);
        doc.page_numbering.show_on_first_page = false;
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.next_element_id = 2;
        let mut elem = text_element(1, "{#page}", 10.0, 20.0);
        elem.x = 20.0;
        elem.y = 20.0;
        doc.pages[0].elements.insert(1, elem);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues.iter().all(|i| i.title != "Overset Text Frame"),
            "suppressed first-page token should not overset, got {:?}",
            issues
                .iter()
                .map(|i| (&i.title, &i.detail))
                .collect::<Vec<_>>()
        );

        // A token whose expansion really is too long is still reported.
        let mut doc = doc_with_pages(3);
        doc.page_numbering.start_number = 123_456_789;
        doc.page_numbering.format = PageNumberFormat::Decimal;
        doc.next_element_id = 2;
        let mut elem = text_element(1, "{#serial}", 16.0, 20.0);
        elem.x = 20.0;
        elem.y = 20.0;
        doc.pages[0].elements.insert(1, elem);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues
                .iter()
                .any(|i| i.title == "Overset Text Frame" && !i.is_master),
            "expanded long serial should overset, got {:?}",
            issues
                .iter()
                .map(|i| (&i.title, &i.detail))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn preflight_recomputes_image_dpi_and_reports_missing_images() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "oxide_model_preflight_{}_low.png",
            std::process::id()
        ));
        // 100 x 100 px image shown in a 100 x 100 pt (1.389 in) frame -> 72 DPI.
        image::RgbImage::from_pixel(100, 100, image::Rgb([200, 30, 30]))
            .save(&path)
            .expect("write temp png");
        let path_str = path.to_string_lossy().to_string();

        // Stored effective_dpi is deliberately wrong (300): preflight must trust the actual file.
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut pic = picture_element(1, Some(&path_str), 100.0, 100.0);
        pic.x = 20.0;
        pic.y = 20.0;
        if let ElementPayload::PictureFrame { effective_dpi, .. } = &mut pic.payload {
            *effective_dpi = 300;
        }
        doc.pages[0].elements.insert(1, pic);
        let issues = PreflightEngine::audit(&doc);
        let low = issues
            .iter()
            .find(|i| i.title == "Low Image DPI (< 200)")
            .expect("low DPI error expected");
        assert!(!low.is_master);
        assert!(
            low.detail.contains("72 DPI"),
            "unexpected detail: {}",
            low.detail
        );

        // 300 x 300 px in a 72 x 72 pt frame (1 in) -> 300 DPI -> no DPI issue.
        let path_hi = dir.join(format!(
            "oxide_model_preflight_{}_hi.png",
            std::process::id()
        ));
        image::RgbImage::from_pixel(300, 300, image::Rgb([30, 30, 200]))
            .save(&path_hi)
            .expect("write temp png");
        let hi_path = path_hi.to_string_lossy().to_string();
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut pic = picture_element(1, Some(&hi_path), 72.0, 72.0);
        pic.x = 20.0;
        pic.y = 20.0;
        doc.pages[0].elements.insert(1, pic);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues.iter().all(|i| !i.title.contains("Image DPI")),
            "300 DPI image should not be flagged, got {:?}",
            issues.iter().map(|i| &i.title).collect::<Vec<_>>()
        );

        // Missing file -> error on the master page (is_master = true).
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut master_pic =
            picture_element(50, Some("C:/definitely/not/here/missing.png"), 100.0, 100.0);
        master_pic.x = 20.0;
        master_pic.y = 20.0;
        doc.master_page.elements.insert(50, master_pic);
        let issues = PreflightEngine::audit(&doc);
        let missing = issues
            .iter()
            .find(|i| i.title == "Missing or Unreadable Image")
            .expect("missing image issue expected");
        assert!(missing.is_master);
        assert_eq!(missing.page_index, 0);
        assert_eq!(missing.element_id, Some(50));

        // No image assigned (template placeholder) -> also reported.
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut placeholder = picture_element(1, None, 100.0, 100.0);
        placeholder.x = 20.0;
        placeholder.y = 20.0;
        doc.pages[0].elements.insert(1, placeholder);
        let issues = PreflightEngine::audit(&doc);
        assert!(issues
            .iter()
            .any(|i| i.title == "Missing or Unreadable Image" && !i.is_master));

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&path_hi);
    }

    #[test]
    fn preflight_reports_empty_and_whitespace_alt_text_with_frame_name_and_guidance() {
        for alt in ["", "   ", "\t\n"] {
            let mut doc = blank_doc();
            doc.next_element_id = 2;
            let mut pic = picture_element(
                1,
                Some("C:/definitely/not/here/accessibility.png"),
                100.0,
                100.0,
            );
            pic.x = 20.0;
            pic.y = 20.0;
            set_picture_accessibility(&mut pic, alt, false);
            doc.pages[0].elements.insert(1, pic);

            let issues = PreflightEngine::audit(&doc);
            let alt_issues: Vec<&PreflightIssue> = issues
                .iter()
                .filter(|i| i.title == "Image Missing Alt Text")
                .collect();
            assert_eq!(
                alt_issues.len(),
                1,
                "alt {alt:?} should produce exactly one accessibility issue, got {:?}",
                issues
                    .iter()
                    .map(|i| (&i.title, &i.detail))
                    .collect::<Vec<_>>()
            );
            let issue = alt_issues[0];
            // Advisory, not a print blocker: missing alt must never be an Error.
            assert_eq!(issue.severity, PreflightSeverity::Info);
            assert_eq!(issue.page_index, 0);
            assert_eq!(issue.element_id, Some(1));
            assert!(!issue.is_master);
            assert!(
                issue.detail.contains("Picture 1"),
                "detail must name the frame: {}",
                issue.detail
            );
            assert!(
                issue.detail.contains("Accessibility"),
                "detail must tell the author where to fix it: {}",
                issue.detail
            );
        }

        // A real description satisfies the check (the missing file is reported separately).
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut pic = picture_element(
            1,
            Some("C:/definitely/not/here/accessibility.png"),
            100.0,
            100.0,
        );
        set_picture_accessibility(&mut pic, "Red city seal", false);
        doc.pages[0].elements.insert(1, pic);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues.iter().all(|i| i.title != "Image Missing Alt Text"),
            "described image must not be flagged, got {:?}",
            issues.iter().map(|i| &i.title).collect::<Vec<_>>()
        );
    }

    #[test]
    fn preflight_skips_decorative_and_placeholder_images_for_alt_text() {
        // Decorative image with a real path and no alt text: intentionally not flagged.
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut decorative = picture_element(
            1,
            Some("C:/definitely/not/here/decorative.png"),
            100.0,
            100.0,
        );
        set_picture_accessibility(&mut decorative, "", true);
        doc.pages[0].elements.insert(1, decorative);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues.iter().all(|i| i.title != "Image Missing Alt Text"),
            "decorative images do not require alt text, got {:?}",
            issues.iter().map(|i| &i.title).collect::<Vec<_>>()
        );

        // Empty placeholder frame (no image path): not a real image, so not an alt-text issue.
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut placeholder = picture_element(1, None, 100.0, 100.0);
        set_picture_accessibility(&mut placeholder, "", false);
        doc.pages[0].elements.insert(1, placeholder);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues.iter().all(|i| i.title != "Image Missing Alt Text"),
            "placeholder frames have no image to describe, got {:?}",
            issues.iter().map(|i| &i.title).collect::<Vec<_>>()
        );
        // The placeholder itself is still reported by the existing missing-image check.
        assert!(issues
            .iter()
            .any(|i| i.title == "Missing or Unreadable Image"));
    }

    #[test]
    fn preflight_reports_missing_alt_on_pages_and_master_once() {
        let mut doc = blank_doc();
        doc.pages.push(DocumentPage::new(2, "Page 2".into()));
        doc.next_element_id = 60;

        let mut master_pic =
            picture_element(50, Some("C:/definitely/not/here/master.png"), 100.0, 100.0);
        set_picture_accessibility(&mut master_pic, "", false);
        doc.master_page.elements.insert(50, master_pic);

        let mut page_pic =
            picture_element(1, Some("C:/definitely/not/here/page.png"), 100.0, 100.0);
        set_picture_accessibility(&mut page_pic, "", false);
        doc.pages[1].elements.insert(1, page_pic);

        let issues = PreflightEngine::audit(&doc);
        let master: Vec<&PreflightIssue> = issues
            .iter()
            .filter(|i| i.is_master && i.title == "Image Missing Alt Text")
            .collect();
        assert_eq!(
            master.len(),
            1,
            "master alt issue should be reported once against page 0"
        );
        assert_eq!(master[0].page_index, 0);
        assert_eq!(master[0].element_id, Some(50));
        assert_eq!(master[0].severity, PreflightSeverity::Info);

        let page: Vec<&PreflightIssue> = issues
            .iter()
            .filter(|i| !i.is_master && i.title == "Image Missing Alt Text")
            .collect();
        assert_eq!(
            page.len(),
            1,
            "the page image should be reported on its page"
        );
        assert_eq!(page[0].page_index, 1);
        assert_eq!(page[0].element_id, Some(1));
    }

    #[test]
    fn picture_accessibility_fields_survive_roundtrip_and_affect_content_json() {
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut pic = picture_element(1, Some("C:/images/photo.png"), 100.0, 100.0);
        set_picture_accessibility(&mut pic, "A red bicycle", true);
        doc.pages[0].elements.insert(1, pic);
        let settings = PrintSetupSettings::default();
        let baseline = doc.content_json(&settings);

        let roundtrip: PublisherDocument = serde_json::from_str(&baseline).unwrap();
        match &roundtrip.pages[0].elements[&1].payload {
            ElementPayload::PictureFrame {
                alt_text,
                decorative,
                ..
            } => {
                assert_eq!(alt_text, "A red bicycle");
                assert!(*decorative);
            }
            _ => panic!("expected picture frame"),
        }

        let mut alt_changed = doc.clone();
        set_picture_accessibility(
            alt_changed.pages[0].elements.get_mut(&1).unwrap(),
            "A blue bicycle",
            true,
        );
        assert_ne!(alt_changed.content_json(&settings), baseline);

        let mut decorative_changed = doc.clone();
        set_picture_accessibility(
            decorative_changed.pages[0].elements.get_mut(&1).unwrap(),
            "A red bicycle",
            false,
        );
        assert_ne!(decorative_changed.content_json(&settings), baseline);
    }

    #[test]
    fn preflight_bleed_check_uses_rotated_bounds() {
        let mut doc = blank_doc(); // Letter portrait 612 x 792, bleed 9
        doc.next_element_id = 2;
        // Element sits inside the trim (x 580..610) but its 45-degree rotated AABB reaches
        // x ~616.2, crossing the cut line without reaching the 9pt bleed area.
        let mut elem = rectangle_element(1, 580.0, 100.0, 30.0, 30.0, 45.0);
        elem.x = 580.0;
        doc.pages[0].elements.insert(1, elem);
        let issues = PreflightEngine::audit(&doc);
        let bleed = issues
            .iter()
            .find(|i| i.title == "Bleed Boundary Alert")
            .expect("bleed alert expected for rotated element");
        assert!(!bleed.is_master);
        assert_eq!(bleed.element_id, Some(1));

        // Without rotation the same rectangle stays inside the trim -> no bleed alert.
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let elem = rectangle_element(1, 580.0, 100.0, 30.0, 30.0, 0.0);
        doc.pages[0].elements.insert(1, elem);
        let issues = PreflightEngine::audit(&doc);
        assert!(issues.iter().all(|i| i.title != "Bleed Boundary Alert"));
    }

    #[test]
    fn preflight_master_text_is_evaluated_per_page() {
        // Master footer uses {#serial}: serials "1".."9" fit a one-character-wide frame, while
        // "10" and "11" wrap to two lines and overflow. The master frame must therefore be
        // reported against pages 10 and 11 (indices 9 and 10), not only page 1.
        let mut doc = doc_with_pages(11);
        doc.page_numbering.start_number = 1;
        doc.page_numbering.format = PageNumberFormat::Decimal;
        let mut master_text = text_element(50, "{#serial}", 8.0, 20.0);
        master_text.x = 20.0;
        master_text.y = 20.0;
        doc.master_page.elements.insert(50, master_text);

        // Page-independent master issues (missing image, hairline) are reported once at page 0.
        let mut master_pic =
            picture_element(51, Some("C:/definitely/not/here/master.png"), 100.0, 100.0);
        master_pic.x = 20.0;
        master_pic.y = 100.0;
        doc.master_page.elements.insert(51, master_pic);
        let mut master_line = rectangle_element(52, 20.0, 200.0, 50.0, 50.0, 0.0);
        if let ElementPayload::Shape { stroke, .. } = &mut master_line.payload {
            stroke.width = 0.2;
        }
        doc.master_page.elements.insert(52, master_line);
        doc.next_element_id = 53;

        let issues = PreflightEngine::audit(&doc);
        let overset_pages: Vec<usize> = issues
            .iter()
            .filter(|i| i.is_master && i.title == "Overset Text Frame")
            .map(|i| i.page_index)
            .collect();
        assert_eq!(
            overset_pages,
            vec![9, 10],
            "only serials 10 and 11 overflow"
        );
        assert!(issues
            .iter()
            .filter(|i| i.is_master && i.title == "Overset Text Frame")
            .all(|i| i.element_id == Some(50)));

        let missing: Vec<&PreflightIssue> = issues
            .iter()
            .filter(|i| i.is_master && i.title == "Missing or Unreadable Image")
            .collect();
        assert_eq!(
            missing.len(),
            1,
            "master image issue should be reported once"
        );
        assert_eq!(missing[0].page_index, 0);
        assert_eq!(missing[0].element_id, Some(51));

        let hairlines: Vec<&PreflightIssue> = issues
            .iter()
            .filter(|i| i.is_master && i.title == "Hairline Stroke (< 0.35 pt)")
            .collect();
        assert_eq!(
            hairlines.len(),
            1,
            "master hairline issue should be reported once"
        );
        assert_eq!(hairlines[0].page_index, 0);
        assert_eq!(hairlines[0].element_id, Some(52));
    }

    #[test]
    fn preflight_auto_shrink_reports_only_when_minimum_size_still_overflows() {
        // "hello world" fits a 100x20pt frame once auto-shrunk to ~18pt -> no overset issue.
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let mut shrinkable = text_element(1, "hello world", 100.0, 20.0);
        shrinkable.x = 20.0;
        shrinkable.y = 20.0;
        if let ElementPayload::TextFrame { style, .. } = &mut shrinkable.payload {
            style.font_size = 20.0;
            style.auto_shrink_to_fit = true;
        }
        doc.pages[0].elements.insert(1, shrinkable);
        let issues = PreflightEngine::audit(&doc);
        assert!(
            issues.iter().all(|i| i.title != "Overset Text Frame"),
            "auto-shrink should fit, got {:?}",
            issues
                .iter()
                .map(|i| (&i.title, &i.detail))
                .collect::<Vec<_>>()
        );

        // Even 5pt cannot fit 500 characters into a 10x5pt frame -> reported.
        let mut doc = blank_doc();
        doc.next_element_id = 2;
        let long_text = "x".repeat(500);
        let mut hopeless = text_element(1, &long_text, 10.0, 5.0);
        hopeless.x = 20.0;
        hopeless.y = 20.0;
        if let ElementPayload::TextFrame { style, .. } = &mut hopeless.payload {
            style.font_size = 20.0;
            style.auto_shrink_to_fit = true;
        }
        doc.pages[0].elements.insert(1, hopeless);
        let issues = PreflightEngine::audit(&doc);
        assert!(issues
            .iter()
            .any(|i| i.title == "Overset Text Frame" && !i.is_master));
    }

    #[test]
    fn calculate_grid_booklet_uses_two_centered_sides_and_ignores_grid_flags() {
        let mut doc = blank_doc();
        doc.format = PageFormat::Custom {
            width_pt: 300.0,
            height_pt: 500.0,
        };
        doc.pages = (0..8)
            .map(|i| DocumentPage::new(i as u64 + 1, format!("Page {}", i + 1)))
            .collect();
        let mut setup = PrintSetupSettings::default();
        setup.target_paper = PageFormat::LetterLandscape; // 792 x 612
        setup.layout_mode = PrintLayoutMode::Booklet;
        setup.auto_calculate_grid = true;
        setup.manual_cols = 5;
        setup.manual_rows = 7;
        setup.start_row = 9;
        setup.start_col = 9;
        setup.tile_gap_h = 30.0;
        setup.tile_gap_v = 30.0;
        setup.copies_count = 42;
        setup.sheet_margin_left = 100.0;
        let grid = setup.calculate_grid(&doc);
        assert_eq!((grid.cols, grid.rows, grid.tiles_per_sheet), (2, 1, 2));
        assert_eq!(grid.page_dim, egui::vec2(300.0, 500.0));
        assert_eq!(grid.sheet_dim, egui::vec2(792.0, 612.0));
        assert_eq!(
            grid.total_sheets, 4,
            "8 pages -> padded 8 -> 4 output sides"
        );
        assert_eq!(
            grid.total_sheets,
            crate::imposition::booklet_side_count(doc.pages.len())
        );
        assert_eq!(
            grid.total_sheets,
            crate::imposition::booklet_sides(doc.pages.len()).len()
        );
        // The two-page spread is centered on the target sheet; margins, gaps, copies, start
        // row/col and auto/manual grid flags are ignored.
        assert!(
            (grid.start_x - 96.0).abs() < 0.001,
            "start_x = {}",
            grid.start_x
        );
        assert!(
            (grid.start_y - 56.0).abs() < 0.001,
            "start_y = {}",
            grid.start_y
        );
        assert!((grid.step_x - 300.0).abs() < 0.001);
        assert!((grid.step_y - 500.0).abs() < 0.001);

        // Side count follows padded pages: 1 page -> 2 sides, 5 pages -> 4 sides, 9 -> 6.
        for (pages, expected) in [(1usize, 2usize), (5, 4), (8, 4), (9, 6), (12, 6)] {
            let mut d = blank_doc();
            d.format = PageFormat::Custom {
                width_pt: 300.0,
                height_pt: 500.0,
            };
            d.pages = (0..pages)
                .map(|i| DocumentPage::new(i as u64 + 1, format!("Page {}", i + 1)))
                .collect();
            let g = setup.calculate_grid(&d);
            assert_eq!(g.total_sheets, expected, "sides for {} pages", pages);
            assert_eq!(
                g.total_sheets,
                crate::imposition::booklet_sides(pages).len()
            );
        }

        // A too-large page spread is clamped to the sheet origin (app/PDF validates fit).
        let mut big = blank_doc();
        big.format = PageFormat::A4Portrait; // 2 * 595.28 > 841.89 on A4 landscape
        let mut wide = setup.clone();
        wide.target_paper = PageFormat::A4Landscape;
        let g = wide.calculate_grid(&big);
        assert_eq!(g.start_x, 0.0);
        assert_eq!(g.start_y, 0.0);
    }

    #[test]
    fn print_setup_v13_fields_default_serialize_and_repair() {
        let defaults = PrintSetupSettings::default();
        assert_eq!(defaults.pdf_jpeg_quality, PdfJpegQuality::Auto);
        assert!(!defaults.pdf_vector);
        assert_eq!(defaults.booklet_creep_pt, 0.0);
        assert!(!defaults.back_side_offset_enabled);
        assert_eq!(defaults.back_side_offset_x_pt, 0.0);
        assert_eq!(defaults.back_side_offset_y_pt, 0.0);

        // Old files without the v1.3 fields default cleanly.
        let old: PrintSetupSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, defaults);

        // New fields and Booklet round-trip through serde.
        let mut setup = defaults.clone();
        setup.layout_mode = PrintLayoutMode::Booklet;
        setup.pdf_jpeg_quality = PdfJpegQuality::Maximum;
        setup.pdf_vector = true;
        setup.booklet_creep_pt = 1.5;
        setup.back_side_offset_enabled = true;
        setup.back_side_offset_x_pt = -3.0;
        setup.back_side_offset_y_pt = 2.0;
        let json = serde_json::to_string(&setup).unwrap();
        assert!(
            json.contains("\"layout_mode\":\"Booklet\""),
            "json: {}",
            json
        );
        assert!(
            json.contains("\"pdf_jpeg_quality\":\"Maximum\""),
            "json: {}",
            json
        );
        let back: PrintSetupSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, setup);

        assert_eq!(PdfJpegQuality::Auto.jpeg_quality(), None);
        assert_eq!(PdfJpegQuality::Compact.jpeg_quality(), Some(80));
        assert_eq!(PdfJpegQuality::High.jpeg_quality(), Some(92));
        assert_eq!(PdfJpegQuality::Maximum.jpeg_quality(), Some(100));
        assert!(!PdfJpegQuality::Auto.label().is_empty());

        // Repair clamps creep into 0..=72, rejects non-finite creep, and preserves valid fields.
        let mut doc = blank_doc();
        doc.print_setup = Some(PrintSetupSettings {
            booklet_creep_pt: 500.0,
            ..defaults.clone()
        });
        doc.repair_loaded_document().unwrap();
        let repaired = doc.print_setup.as_ref().unwrap();
        assert_eq!(repaired.booklet_creep_pt, MAX_BOOKLET_CREEP_PT);
        assert_eq!(repaired.layout_mode, PrintLayoutMode::OnePagePerSheet);

        let mut doc = blank_doc();
        doc.print_setup = Some(PrintSetupSettings {
            back_side_offset_enabled: true,
            back_side_offset_x_pt: -500.0,
            back_side_offset_y_pt: 500.0,
            ..defaults.clone()
        });
        doc.repair_loaded_document().unwrap();
        let repaired = doc.print_setup.as_ref().unwrap();
        assert_eq!(repaired.back_side_offset_x_pt, -MAX_BACK_SIDE_OFFSET_PT);
        assert_eq!(repaired.back_side_offset_y_pt, MAX_BACK_SIDE_OFFSET_PT);

        let mut doc = blank_doc();
        doc.print_setup = Some(PrintSetupSettings {
            booklet_creep_pt: f32::NAN,
            pdf_jpeg_quality: PdfJpegQuality::High,
            pdf_vector: true,
            ..defaults.clone()
        });
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(
            err.contains("booklet_creep_pt"),
            "unexpected error: {}",
            err
        );

        let mut doc = blank_doc();
        doc.print_setup = Some(PrintSetupSettings {
            booklet_creep_pt: f32::INFINITY,
            ..defaults
        });
        assert!(doc
            .validate_for_save()
            .unwrap_err()
            .contains("booklet_creep_pt"));

        // A negative creep is repaired to 0.
        let mut doc = blank_doc();
        doc.print_setup = Some(PrintSetupSettings {
            booklet_creep_pt: -4.0,
            ..PrintSetupSettings::default()
        });
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.print_setup.as_ref().unwrap().booklet_creep_pt, 0.0);
    }

    #[test]
    fn print_setup_tagged_pdf_fields_default_serialize_and_dirty() {
        let defaults = PrintSetupSettings::default();
        assert!(!defaults.pdf_tagged);
        assert_eq!(defaults.pdf_language, "en-US");

        // Older files without the tagged/language fields get the documented
        // defaults (false / en-US), while unrelated fields still load.
        let legacy: PrintSetupSettings = serde_json::from_str(r#"{"pdf_vector":true}"#).unwrap();
        assert!(legacy.pdf_vector);
        assert!(!legacy.pdf_tagged);
        assert_eq!(legacy.pdf_language, "en-US");

        let mut setup = defaults.clone();
        setup.pdf_tagged = true;
        setup.pdf_language = "de-DE".to_string();
        let json = serde_json::to_string(&setup).unwrap();
        assert!(json.contains("\"pdf_tagged\":true"), "json: {json}");
        assert!(json.contains("\"pdf_language\":\"de-DE\""), "json: {json}");
        let back: PrintSetupSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, setup);

        // Both settings are document content, so either change the content
        // baseline used for dirty tracking (content_json embeds the print setup).
        let doc = blank_doc();
        let base = doc.content_json(&defaults);
        let mut tagged = defaults.clone();
        tagged.pdf_tagged = true;
        assert_ne!(doc.content_json(&tagged), base, "pdf_tagged must dirty");
        let mut language = defaults.clone();
        language.pdf_language = "de-DE".to_string();
        assert_ne!(doc.content_json(&language), base, "pdf_language must dirty");
    }

    // ------------------------------------------------------------------
    // Paste sanitization
    // ------------------------------------------------------------------

    #[test]
    fn paste_sanitization_sanitizes_repairable_values() {
        // Text frame: geometry, opacity, columns, font, padding and derived is_overset are fixed.
        let mut elem = text_element(7, "paste me", 100.0, 50.0);
        if let ElementPayload::TextFrame {
            style,
            columns,
            padding_pt,
            is_overset,
            ..
        } = &mut elem.payload
        {
            style.font_size = 0.0;
            style.line_height_factor = 99.0;
            style.shadow.blur = -3.0;
            *columns = 99;
            padding_pt[0] = -5.0;
            *is_overset = true;
        }
        elem.opacity = 5.0;
        elem.width = -10.0;
        elem.x = 1.0e9;
        elem.layer_id = 42;
        let sanitized = sanitize_pasted_element(elem).unwrap();
        assert_eq!(sanitized.width, 0.0);
        assert_eq!(sanitized.opacity, 1.0);
        assert_eq!(sanitized.x, MAX_ELEMENT_COORD_PT);
        assert_eq!(
            sanitized.layer_id, 42,
            "standalone sanitize keeps the layer id"
        );
        match &sanitized.payload {
            ElementPayload::TextFrame {
                style,
                columns,
                padding_pt,
                is_overset,
                ..
            } => {
                assert_eq!(*columns, MAX_TEXT_COLUMNS);
                assert_eq!(style.font_size, MIN_FONT_SIZE_PT);
                assert_eq!(style.line_height_factor, MAX_LINE_HEIGHT_FACTOR);
                assert_eq!(style.shadow.blur, 0.0);
                assert_eq!(padding_pt[0], 0.0);
                assert!(!*is_overset, "derived overset flag must be reset");
            }
            _ => panic!("expected text frame"),
        }

        // Table: dims grow to cover cells, cells are padded and tracks are reset.
        let mut table = table_element(
            9,
            2,
            2,
            vec![vec!["a".into(), "b".into(), "c".into()]],
            vec![],
            vec![-1.0],
        );
        table.width = 300.0;
        table.height = 80.0;
        let sanitized = sanitize_pasted_element(table).unwrap();
        match &sanitized.payload {
            ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                ..
            } => {
                assert_eq!((*rows, *cols), (2, 3));
                assert_eq!(cells.len(), 2);
                assert!(cells.iter().all(|row| row.len() == 3));
                assert_eq!(
                    cells[0],
                    vec!["a".to_string(), "b".to_string(), "c".to_string()]
                );
                assert_eq!(cells[1], vec![String::new(); 3]);
                assert_eq!(col_widths.len(), 3);
                assert_eq!(row_heights, &vec![40.0, 40.0]);
            }
            _ => panic!("expected table"),
        }

        // Picture: crop clamped per axis and summed, DPI/corner radius repaired.
        let mut pic = picture_element(11, None, 100.0, 80.0);
        if let ElementPayload::PictureFrame {
            crop,
            effective_dpi,
            corner_radius,
            ..
        } = &mut pic.payload
        {
            crop.left = 0.8;
            crop.right = 0.8;
            crop.top = 0.9;
            crop.bottom = 0.9;
            *effective_dpi = 0;
            *corner_radius = 5000.0;
        }
        let sanitized = sanitize_pasted_element(pic).unwrap();
        match &sanitized.payload {
            ElementPayload::PictureFrame {
                crop,
                effective_dpi,
                corner_radius,
                ..
            } => {
                assert_eq!(*effective_dpi, 1);
                assert_eq!(*corner_radius, MAX_CORNER_RADIUS_PT);
                assert!(crop.left <= 0.9 && crop.right <= 0.9 && crop.left + crop.right <= 0.9501);
                assert!(crop.top <= 0.9 && crop.bottom <= 0.9 && crop.top + crop.bottom <= 0.9501);
            }
            _ => panic!("expected picture"),
        }

        // Unrepairable values are rejected with a field-specific message.
        let mut bad = text_element(13, "bad", 100.0, 50.0);
        bad.x = f32::NAN;
        let err = sanitize_pasted_element(bad).unwrap_err();
        assert!(err.contains("Pasted element"), "unexpected error: {}", err);
        assert!(err.contains("x"), "unexpected error: {}", err);
        assert!(err.contains("finite"), "unexpected error: {}", err);

        let mut bad = rectangle_element(14, 0.0, 0.0, 10.0, 10.0, 0.0);
        if let ElementPayload::Shape { shadow, .. } = &mut bad.payload {
            shadow.blur = f32::INFINITY;
        }
        assert!(sanitize_pasted_element(bad).unwrap_err().contains("blur"));

        // Oversized tables are rejected rather than silently truncated.
        let oversized_rows = table_element(15, MAX_TABLE_ROWS + 1, 1, vec![], vec![], vec![]);
        let err = sanitize_pasted_element(oversized_rows).unwrap_err();
        assert!(err.contains("table is"), "unexpected error: {}", err);
        assert!(err.contains("512"), "unexpected error: {}", err);
        let oversized_cells = table_element(
            16,
            1,
            1,
            vec![(0..=MAX_TABLE_COLS).map(|i| i.to_string()).collect()],
            vec![],
            vec![],
        );
        assert!(sanitize_pasted_element(oversized_cells)
            .unwrap_err()
            .contains("512"));

        // List sanitizer checks count and indexes error messages.
        let ok = sanitize_pasted_elements(vec![
            text_element(1, "a", 50.0, 30.0),
            text_element(2, "b", 50.0, 30.0),
        ])
        .unwrap();
        assert_eq!(ok.len(), 2);
        assert!(sanitize_pasted_elements(Vec::new()).unwrap().is_empty());
        let mut second_bad = text_element(2, "b", 50.0, 30.0);
        second_bad.y = f32::NAN;
        let err = sanitize_pasted_elements(vec![text_element(1, "a", 50.0, 30.0), second_bad])
            .unwrap_err();
        assert!(err.contains("element 2 of 2"), "unexpected error: {}", err);
    }

    #[test]
    fn paste_json_parser_handles_single_array_and_rejections() {
        let doc = blank_doc();

        // Not element JSON -> Ok(None) so the caller can fall back to text/TSV paste.
        for raw in [
            "",
            "   ",
            "plain text",
            "1-2, 4",
            "{}",
            "[]",
            "[1,2,3]",
            "{\"a\":1}",
            "{\"payload\":\"Bogus\"}",
        ] {
            assert!(
                doc.parse_pasted_elements_json(raw).unwrap().is_none(),
                "raw = {:?}",
                raw
            );
        }

        // Single element JSON: sanitized, order/ids preserved, unknown layer mapped into the doc.
        let mut elem = text_element(5, "single", 100.0, 50.0);
        elem.name = "single".to_string();
        elem.layer_id = 42;
        elem.opacity = 9.0;
        let single_json = serde_json::to_string(&elem).unwrap();
        let parsed = doc
            .parse_pasted_elements_json(&single_json)
            .unwrap()
            .expect("single element parsed");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 5);
        assert_eq!(parsed[0].name, "single");
        assert_eq!(parsed[0].opacity, 1.0);
        assert_eq!(
            parsed[0].layer_id, 1,
            "unknown layer 42 maps to the printable layout layer"
        );
        // A valid existing layer id is preserved (including layer 0).
        let mut zero_layer = text_element(6, "layer zero", 100.0, 50.0);
        zero_layer.layer_id = 0;
        let parsed = doc
            .parse_pasted_elements_json(&serde_json::to_string(&zero_layer).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(parsed[0].layer_id, 0);

        // Array JSON (multi-select clipboard): order and sanitization preserved.
        let mut first = text_element(7, "first", 100.0, 50.0);
        first.x = 1.0e9;
        let second = rectangle_element(8, 1.0, 2.0, 3.0, 4.0, 0.0);
        let array_json = serde_json::to_string(&vec![first, second]).unwrap();
        let parsed = doc
            .parse_pasted_elements_json(&array_json)
            .unwrap()
            .expect("array parsed");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, 7);
        assert_eq!(parsed[0].x, MAX_ELEMENT_COORD_PT);
        assert_eq!(parsed[1].id, 8);

        // A document whose only layer is 1 maps layer 0 into it as well.
        let mut minimal = blank_doc();
        minimal.layers = vec![DocumentLayer {
            id: 1,
            name: "Only".into(),
            visible: true,
            locked: false,
            printable: true,
            color_tag: [0; 4],
        }];
        let mut orphan = text_element(6, "orphan", 100.0, 50.0);
        orphan.layer_id = 0;
        let parsed = minimal
            .parse_pasted_elements_json(&serde_json::to_string(&orphan).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(parsed[0].layer_id, 1);

        // Recognized element JSON with repairable problems is sanitized.
        let mut columns = text_element(9, "cols", 100.0, 50.0);
        if let ElementPayload::TextFrame { columns: cols, .. } = &mut columns.payload {
            *cols = 0;
        }
        let parsed = doc
            .parse_pasted_elements_json(&serde_json::to_string(&columns).unwrap())
            .unwrap()
            .unwrap();
        match &parsed[0].payload {
            ElementPayload::TextFrame { columns, .. } => assert_eq!(*columns, 1),
            _ => panic!("expected text"),
        }

        // Recognized element JSON with unrepairable problems is rejected.
        let huge_table = table_element(10, MAX_TABLE_ROWS + 5, 2, vec![], vec![], vec![]);
        let err = doc
            .parse_pasted_elements_json(&serde_json::to_string(&huge_table).unwrap())
            .unwrap_err();
        assert!(err.contains("table is"), "unexpected error: {}", err);

        // Non-finite / out-of-range float encodings: either the parser rejects the number or the
        // sanitizer clamps/rejects it; never insert an unclamped/infinite value.
        let mut bad = text_element(11, "bad", 100.0, 50.0);
        bad.x = 1.0;
        let bad_json = serde_json::to_string(&bad)
            .unwrap()
            .replace("\"x\":1.0", "\"x\":1e39");
        if let Ok(Some(elems)) = doc.parse_pasted_elements_json(&bad_json) {
            assert_eq!(elems[0].x, MAX_ELEMENT_COORD_PT);
        }

        // Too many elements are rejected up-front.
        let many: Vec<LayoutElement> = (0..=MAX_PASTED_ELEMENTS)
            .map(|i| text_element(i as u64, "e", 10.0, 10.0))
            .collect();
        let many_json = serde_json::to_string(&many).unwrap();
        let err = doc.parse_pasted_elements_json(&many_json).unwrap_err();
        assert!(err.contains("maximum"), "unexpected error: {}", err);
    }

    // ------------------------------------------------------------------
    // Deterministic fuzz-ish robustness test
    // ------------------------------------------------------------------

    fn fuzz_next(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn json_pointer_mut<'a>(
        root: &'a mut serde_json::Value,
        pointer: &str,
    ) -> Option<&'a mut serde_json::Value> {
        let mut current = root;
        for token in pointer.trim_start_matches('/').split('/') {
            let token = token.replace("~1", "/").replace("~0", "~");
            current = match current {
                serde_json::Value::Object(map) => map.get_mut(&token)?,
                serde_json::Value::Array(items) => items.get_mut(token.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        Some(current)
    }

    fn fuzz_seed_document() -> PublisherDocument {
        let mut doc = blank_doc();
        doc.title = "Fuzz Seed.oxpub".into();
        doc.pages[0].elements.insert(
            1,
            text_element(1, "Hello {#page} / {#serial} / {#total}", 200.0, 80.0),
        );
        doc.pages[0]
            .elements
            .insert(2, rectangle_element(2, 10.0, 10.0, 80.0, 40.0, 15.0));
        doc.pages[0].elements.insert(
            3,
            table_element(
                3,
                2,
                2,
                vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]],
                vec![40.0, 40.0],
                vec![20.0, 20.0],
            ),
        );
        doc.pages[0].elements.insert(
            4,
            picture_element(4, Some("C:/missing/fuzz.png"), 90.0, 60.0),
        );
        doc.pages.push(DocumentPage::new(2, "Page 2".into()));
        doc.pages[1]
            .elements
            .insert(5, text_element(5, "second page {#page}", 120.0, 40.0));
        let mut master = text_element(50, "master {#serial}", 120.0, 20.0);
        master.x = 20.0;
        doc.master_page.elements.insert(50, master);
        doc.next_element_id = 51;
        doc.element_groups.insert(1, 1);
        doc.element_groups.insert(2, 1);
        doc.csv_headers = vec!["name".into()];
        doc.csv_rows = vec![vec!["Alice".into()]];
        doc.print_setup = Some(PrintSetupSettings {
            layout_mode: PrintLayoutMode::Booklet,
            print_all_pages: false,
            page_range_text: "1-2".into(),
            pdf_jpeg_quality: PdfJpegQuality::High,
            booklet_creep_pt: 0.5,
            ..PrintSetupSettings::default()
        });
        doc
    }

    /// Run the fuzz pipeline on one candidate: returns
    /// `(parsed_ok, repaired_ok, post_repair_checks_ok)`. Must never panic.
    fn fuzz_check_candidate(candidate: &str, base: &PublisherDocument) -> (bool, bool, bool) {
        // Also exercise the paste JSON parser on every candidate.
        let _ = base.parse_pasted_elements_json(candidate);
        let Ok(mut doc) = serde_json::from_str::<PublisherDocument>(candidate) else {
            return (false, false, true);
        };
        // validate_for_save must be safe to call on unrepaired data too.
        let _ = doc.validate_for_save();
        if doc.repair_loaded_document().is_err() {
            return (true, false, true);
        }
        // Post-repair invariants: validate_for_save passes (except for a future schema version,
        // which repair preserves and validate intentionally refuses to overwrite), content_json is
        // valid JSON, serialization round-trips, preflight and grid math do not panic.
        let validated =
            doc.validate_for_save().is_ok() || doc.schema_version > CURRENT_SCHEMA_VERSION;
        let content = doc.content_json(&PrintSetupSettings::default());
        let content_ok = serde_json::from_str::<serde_json::Value>(&content).is_ok();
        let roundtrip_ok = serde_json::to_string(&doc)
            .ok()
            .and_then(|text| serde_json::from_str::<PublisherDocument>(&text).ok())
            .is_some();
        let _ = PreflightEngine::audit(&doc);
        for mode in [
            PrintLayoutMode::OnePagePerSheet,
            PrintLayoutMode::MultipleCopiesPerSheet,
            PrintLayoutMode::MultiplePagesPerSheet,
            PrintLayoutMode::Booklet,
        ] {
            let mut setup = PrintSetupSettings::default();
            setup.layout_mode = mode;
            let grid = setup.calculate_grid(&doc);
            assert!(
                grid.total_sheets <= MAX_TOTAL_SHEETS,
                "grid total_sheets out of range for {:?}",
                mode
            );
            let _ = setup.find_optimal_yield(&doc, UnitSystem::Inches);
        }
        (true, true, validated && content_ok && roundtrip_ok)
    }

    #[test]
    fn malformed_and_mutated_document_json_never_panics() {
        let seed_doc = fuzz_seed_document();
        // The seed itself must be fully valid.
        seed_doc
            .validate_for_save()
            .expect("fuzz seed doc must validate");
        let seed = serde_json::to_string(&seed_doc).unwrap();
        let seed_value: serde_json::Value = serde_json::from_str(&seed).unwrap();
        let base = blank_doc();

        let mut candidates: Vec<String> = Vec::new();

        // (a) Truncations at byte offsets, plus degenerate strings.
        let step = (seed.len() / 48).max(1);
        let mut cut = 0usize;
        while cut < seed.len() {
            if let Some(prefix) = seed.get(..cut) {
                candidates.push(prefix.to_string());
            }
            cut += step;
        }
        candidates.push(seed[..seed.len() - 1].to_string());
        candidates.push(String::new());
        candidates.push("not json at all".to_string());
        candidates.push("{".to_string());
        candidates.push("[".to_string());

        // (b) Deterministic random byte mutations.
        let seed_bytes = seed.as_bytes();
        let interesting: &[u8] = b"{}[]\",:019-.eE+-nulltruefalse\\\n\t\x00\xff";
        let mut state: u64 = 0x0DDB_1A5E_5BAD_5EED;
        let mut mutated: Vec<u8> = Vec::new();
        for _ in 0..160 {
            mutated.clear();
            mutated.extend_from_slice(seed_bytes);
            let mutation_count = 1 + (fuzz_next(&mut state) % 4) as usize;
            for _ in 0..mutation_count {
                if mutated.is_empty() {
                    break;
                }
                let idx = (fuzz_next(&mut state) as usize) % mutated.len();
                let byte = interesting[(fuzz_next(&mut state) as usize) % interesting.len()];
                mutated[idx] = byte;
            }
            candidates.push(String::from_utf8_lossy(&mutated).into_owned());
        }

        // (c) Deterministic insertions/deletions of JSON-ish noise.
        for _ in 0..64 {
            mutated.clear();
            mutated.extend_from_slice(seed_bytes);
            let idx = (fuzz_next(&mut state) as usize) % (mutated.len() + 1);
            match fuzz_next(&mut state) % 3 {
                0 => {
                    let snippets: &[&[u8]] = &[
                        b"{", b"}", b"[", b"]", b"null", b"1e39", b"\"x\"", b",", b":",
                    ];
                    let snippet = snippets[(fuzz_next(&mut state) as usize) % snippets.len()];
                    mutated.splice(idx..idx, snippet.iter().copied());
                }
                1 => {
                    if !mutated.is_empty() {
                        let max_len = mutated.len().min(24);
                        let len = 1 + (fuzz_next(&mut state) as usize) % max_len;
                        let start = idx.min(mutated.len() - len);
                        mutated.drain(start..start + len);
                    }
                }
                _ => {
                    let snippet = b"{\"x\":[null,1e39,-1]}";
                    mutated.splice(idx..idx, snippet.iter().copied());
                }
            }
            candidates.push(String::from_utf8_lossy(&mutated).into_owned());
        }

        // (d) Targeted JSON-value mutations that still parse as JSON: extreme numbers, wrong
        // types, nulls, missing sections and legacy encodings, exercising repair/validate paths.
        let legacy_range: serde_json::Value = serde_json::json!([
            49, 45, 51, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0
        ]);
        let targeted: Vec<(&str, serde_json::Value)> = vec![
            ("/schema_version", serde_json::json!(999)),
            ("/schema_version", serde_json::json!(0)),
            ("/title", serde_json::json!(null)),
            (
                "/format",
                serde_json::json!({"Custom": {"width_pt": 1e39, "height_pt": -5.0}}),
            ),
            ("/format", serde_json::json!({"Custom": {}})),
            ("/margins/bleed", serde_json::json!(-100.0)),
            ("/margins/top", serde_json::json!(1e39)),
            ("/next_element_id", serde_json::json!(0)),
            (
                "/next_element_id",
                serde_json::json!(18446744073709551615u64),
            ),
            (
                "/next_element_id",
                serde_json::json!(18446744073709551614u64),
            ),
            ("/active_page_idx", serde_json::json!(9999)),
            ("/active_layer_id", serde_json::json!(250)),
            ("/layers", serde_json::json!([])),
            ("/layers/0/id", serde_json::json!(999)),
            ("/pages", serde_json::json!([])),
            ("/master_page/elements", serde_json::json!({})),
            ("/pages/0/elements/1/x", serde_json::json!(1e39)),
            ("/pages/0/elements/1/width", serde_json::json!(-5.0)),
            ("/pages/0/elements/1/opacity", serde_json::json!(2.5)),
            ("/pages/0/elements/1/layer_id", serde_json::json!(200)),
            (
                "/pages/0/elements/1/payload/TextFrame/columns",
                serde_json::json!(99),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/columns",
                serde_json::json!(0),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/style/font_size",
                serde_json::json!(0.0),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/style/font_size",
                serde_json::json!(-1e39),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/style/shadow/blur",
                serde_json::json!(-50.0),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/padding_pt/0",
                serde_json::json!(1e39),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/first_line_indent_pt",
                serde_json::json!(1e39),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/first_line_indent_pt",
                serde_json::json!(-1e39),
            ),
            (
                "/pages/0/elements/1/payload/TextFrame/first_line_indent_pt",
                serde_json::json!("wide"),
            ),
            (
                "/pages/0/elements/3/payload/Table/rows",
                serde_json::json!(0),
            ),
            (
                "/pages/0/elements/3/payload/Table/rows",
                serde_json::json!(100000),
            ),
            (
                "/pages/0/elements/3/payload/Table/cells/0",
                serde_json::json!([]),
            ),
            (
                "/pages/0/elements/3/payload/Table/cells/0",
                serde_json::json!(null),
            ),
            (
                "/pages/0/elements/3/payload/Table/col_widths/0",
                serde_json::json!(-10.0),
            ),
            (
                "/pages/0/elements/4/payload/PictureFrame/crop/left",
                serde_json::json!(5.0),
            ),
            (
                "/pages/0/elements/4/payload/PictureFrame/effective_dpi",
                serde_json::json!(0),
            ),
            (
                "/pages/0/elements/4/payload/PictureFrame/corner_radius",
                serde_json::json!(-9.0),
            ),
            (
                "/pages/0/elements/1/payload",
                serde_json::json!({"TextFrame": {}}),
            ),
            (
                "/master_page/elements/50/payload/TextFrame/style/line_height_factor",
                serde_json::json!(0.0),
            ),
            (
                "/element_groups/1",
                serde_json::json!(18446744073709551615u64),
            ),
            ("/element_groups/999", serde_json::json!(1)),
            ("/element_groups", serde_json::json!([])),
            ("/csv_headers", serde_json::json!([null, 5])),
            ("/csv_rows/0/0", serde_json::json!(null)),
            ("/print_setup", serde_json::json!(null)),
            ("/print_setup/layout_mode", serde_json::json!("Booklet")),
            ("/print_setup/layout_mode", serde_json::json!("Bogus")),
            ("/print_setup/page_range_text", legacy_range.clone()),
            ("/print_setup/page_range_text", serde_json::json!("1-3, 9")),
            ("/print_setup/page_range_text", serde_json::json!(null)),
            ("/print_setup/booklet_creep_pt", serde_json::json!(1e39)),
            ("/print_setup/booklet_creep_pt", serde_json::json!(-5.0)),
            (
                "/print_setup/pdf_jpeg_quality",
                serde_json::json!("Maximum"),
            ),
            ("/print_setup/pdf_jpeg_quality", serde_json::json!("Bogus")),
            ("/print_setup/pdf_vector", serde_json::json!(true)),
            ("/print_setup/print_dpi", serde_json::json!(1e39)),
            ("/print_setup/layout_mode", serde_json::json!("Booklet")),
            (
                "/print_setup/target_paper",
                serde_json::json!({"Custom": {"width_pt": 0.0, "height_pt": 1e39}}),
            ),
        ];
        for (pointer, value) in targeted {
            let mut value_doc = seed_value.clone();
            if let Some(slot) = json_pointer_mut(&mut value_doc, pointer) {
                *slot = value;
                if let Ok(text) = serde_json::to_string(&value_doc) {
                    candidates.push(text);
                }
            }
        }

        let mut parsed_ok = 0usize;
        let mut repaired_ok = 0usize;
        let mut rejected_by_repair = 0usize;
        for (index, candidate) in candidates.iter().enumerate() {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                fuzz_check_candidate(candidate, &base)
            }));
            let (did_parse, did_repair, post_ok) = match outcome {
                Ok(result) => result,
                Err(_) => panic!(
                    "fuzz candidate #{} panicked (len {}): {:?}",
                    index,
                    candidate.len(),
                    candidate.chars().take(200).collect::<String>()
                ),
            };
            if did_parse {
                parsed_ok += 1;
            }
            if did_repair {
                repaired_ok += 1;
            } else if did_parse {
                rejected_by_repair += 1;
            }
            assert!(
                !did_repair || post_ok,
                "fuzz candidate #{} repaired but post-repair checks failed (len {}): {:?}",
                index,
                candidate.len(),
                candidate.chars().take(200).collect::<String>()
            );
        }
        assert!(
            parsed_ok > 20,
            "fuzz corpus should contain many parseable mutations, got {}",
            parsed_ok
        );
        assert!(
            repaired_ok > 20,
            "fuzz corpus should contain many repairable mutations, got {}",
            repaired_ok
        );
        assert!(
            rejected_by_repair > 0,
            "fuzz corpus should include repair rejections"
        );
    }

    #[test]
    fn line_like_elements_keep_their_thin_envelope_in_dimension_editors() {
        // Lines/arrows/dimension lines are rotated thin rects: width = length, height = 2 pt.
        // The topbar/inspector must not clamp that envelope to the 10 pt area-shape floor, nor
        // apply aspect-ratio scaling to it (which used to turn 158.3 x 2 into 791.5 x 10).
        let mut arrow = rectangle_element(1, 207.5, 447.4, 158.3, 2.0, 14.04);
        if let ElementPayload::Shape { kind, .. } = &mut arrow.payload {
            *kind = ShapeKind::Arrow;
        }
        assert!(arrow.is_thin_line());
        assert_eq!(arrow.min_edit_dimension_pt(), 1.0_f32);
        assert!(arrow.height < 10.0_f32);
        // With a 1 pt floor, reading the 2 pt height back into the editor does not clamp or scale.
        let min_pt = arrow.min_edit_dimension_pt();
        assert!(arrow.height.max(min_pt) == arrow.height);
        assert!(arrow.width.max(min_pt) == arrow.width);

        let rect = rectangle_element(2, 0.0, 0.0, 100.0, 50.0, 0.0);
        assert!(!rect.is_thin_line());
        assert_eq!(rect.min_edit_dimension_pt(), 10.0_f32);
        for kind in [
            ShapeKind::Line,
            ShapeKind::Arrow,
            ShapeKind::ArrowLeft,
            ShapeKind::DoubleArrow,
            ShapeKind::DimensionLine,
        ] {
            assert!(kind.is_thin_line(), "{kind:?} should be a thin line");
            assert!(kind.is_line_like(), "{kind:?} should be line-like");
        }
        // The orthogonal connector is line-like for hit-testing but keeps a real bounding box
        // for its bends, so it uses the normal 10 pt/area editing rules.
        assert!(ShapeKind::OrthogonalConnector.is_line_like());
        assert!(!ShapeKind::OrthogonalConnector.is_thin_line());
        for kind in [
            ShapeKind::Rectangle { corner_radius: 0.0 },
            ShapeKind::Ellipse,
            ShapeKind::Triangle,
            ShapeKind::Star5,
        ] {
            assert!(!kind.is_line_like(), "{kind:?} should not be line-like");
            assert!(!kind.is_thin_line(), "{kind:?} should not be a thin line");
        }
    }

    // ------------------------------------------------------------------
    // v1.5 named text styles
    // ------------------------------------------------------------------

    fn heading_style() -> TextStyle {
        TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 24.0,
            line_height_factor: 1.15,
            tracking_pt: 0.0,
            word_spacing_pt: 0.0,
            kerning_enabled: true,
            baseline_shift_pt: 0.0,
            space_after_pt: 0.0,
            space_before_pt: 0.0,
            color: [9, 8, 7, 255],
            align: HorizontalAlign::Center,
            bold: true,
            italic: true,
            underline: true,
            strikethrough: true,
            outline_width: 2.0,
            outline_color: [1, 2, 3, 255],
            shadow: ShadowEffect {
                enabled: true,
                offset_x: 2.0,
                offset_y: 3.0,
                blur: 4.0,
                color: [0, 0, 0, 80],
            },
            auto_shrink_to_fit: true,
        }
    }

    #[test]
    fn text_style_legacy_json_defaults_and_roundtrip() {
        // Sensible Default and serde defaults.
        let default_style = DocumentTextStyle::default();
        assert_eq!(default_style.id, 0);
        assert_eq!(default_style.name, "Text Style");
        assert_eq!(
            serde_json::to_value(&default_style.style).unwrap(),
            serde_json::to_value(TextStyle::default()).unwrap()
        );
        let from_empty: DocumentTextStyle = serde_json::from_str("{}").unwrap();
        assert_eq!(from_empty.id, 0);
        assert_eq!(from_empty.name, "Text Style");
        let from_id: DocumentTextStyle = serde_json::from_str(r#"{"id": 7}"#).unwrap();
        assert_eq!(from_id.id, 7);
        assert_eq!(from_id.name, "Text Style");
        let from_style: DocumentTextStyle =
            serde_json::from_str(r#"{"style": {"font_size": 20.0, "bold": true}}"#).unwrap();
        assert_eq!(from_style.style.font_size, 20.0);
        assert!(from_style.style.bold);
        assert_eq!(from_style.style.font_family, "Segoe UI");
        assert_eq!(from_style.style.line_height_factor, 1.25);

        // A legacy document without `text_styles` loads with an empty list.
        let mut legacy_value = serde_json::to_value(blank_doc()).unwrap();
        legacy_value.as_object_mut().unwrap().remove("text_styles");
        let mut loaded: PublisherDocument = serde_json::from_value(legacy_value).unwrap();
        assert!(loaded.text_styles.is_empty());
        assert!(loaded.next_text_style_id() == 1);
        loaded.repair_loaded_document().unwrap();
        assert!(loaded.validate_for_save().is_ok());

        // A minimal legacy document JSON also loads (container defaults + styles).
        let minimal: PublisherDocument =
            serde_json::from_str(r#"{"text_styles": [{"name": "Legacy"}]}"#).unwrap();
        let mut minimal = minimal;
        assert_eq!(minimal.text_styles.len(), 1);
        assert_eq!(minimal.text_styles[0].id, 0);
        assert_eq!(minimal.text_styles[0].name, "Legacy");
        minimal.repair_loaded_document().unwrap();
        assert_eq!(minimal.text_styles[0].id, 1);
        assert_eq!(minimal.text_styles[0].name, "Legacy");
        assert!(minimal.validate_for_save().is_ok());

        // Round-trip through serde preserves ids, names and styles.
        let mut doc = blank_doc();
        let body = TextStyle::default();
        let heading = heading_style();
        let body_id = doc.upsert_text_style("Body", &body);
        let heading_id = doc.upsert_text_style("Heading", &heading);
        assert_eq!((body_id, heading_id), (1, 2));
        let before = serde_json::to_value(&doc.text_styles).unwrap();
        let json = serde_json::to_string(&doc).unwrap();
        let loaded: PublisherDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_value(&loaded.text_styles).unwrap(), before);
        assert_eq!(loaded.text_styles[0].name, "Body");
        assert_eq!(loaded.text_styles[1].name, "Heading");
        assert_eq!(loaded.text_styles[1].style.font_family, "Georgia");
        assert_eq!(loaded.text_styles[1].style.font_size, 24.0);
        assert_eq!(loaded.next_text_style_id(), 3);
        let mut loaded = loaded;
        loaded.repair_loaded_document().unwrap();
        assert_eq!(
            serde_json::to_value(&loaded.text_styles).unwrap(),
            before,
            "repair must keep valid styles unchanged"
        );

        // `text_styles` is document content: included in content_json and dirties the baseline.
        let settings = PrintSetupSettings::default();
        let baseline = doc.content_json(&settings);
        let value: serde_json::Value = serde_json::from_str(&baseline).unwrap();
        assert_eq!(
            value["text_styles"].as_array().map(|items| items.len()),
            Some(2)
        );
        assert_eq!(value["text_styles"][1]["name"], "Heading");
        // Changing a style in place changes the content baseline.
        assert_eq!(doc.upsert_text_style("Body", &heading), 1);
        assert_ne!(doc.content_json(&settings), baseline);
        // Adding and deleting styles changes the baseline too.
        let after_update = doc.content_json(&settings);
        let added = doc.upsert_text_style("Caption", &TextStyle::default());
        assert_eq!(added, 3);
        assert_ne!(doc.content_json(&settings), after_update);
        let after_add = doc.content_json(&settings);
        assert!(doc.delete_text_style(added));
        assert_ne!(doc.content_json(&settings), after_add);
        let deleted_value: serde_json::Value =
            serde_json::from_str(&doc.content_json(&settings)).unwrap();
        assert_eq!(
            deleted_value["text_styles"]
                .as_array()
                .map(|items| items.len()),
            Some(2)
        );
    }

    #[test]
    fn text_style_helpers_upsert_update_delete_and_next_id() {
        let mut doc = blank_doc();
        assert!(doc.text_styles.is_empty());
        assert_eq!(doc.next_text_style_id(), 1);
        assert!(doc.text_style_by_id(1).is_none());
        assert!(!doc.delete_text_style(1));

        let body = TextStyle::default();
        let id = doc.upsert_text_style("  Body  ", &body);
        assert_eq!(id, 1);
        assert_eq!(doc.text_styles.len(), 1);
        assert_eq!(doc.text_styles[0].id, 1);
        assert_eq!(doc.text_styles[0].name, "Body", "names are trimmed");
        let stored = doc.text_style_by_id(1).expect("style by id");
        assert_eq!(stored.id, 1);
        assert_eq!(stored.name, "Body");
        assert_eq!(
            serde_json::to_value(&stored.style).unwrap(),
            serde_json::to_value(&body).unwrap()
        );
        assert_eq!(doc.next_text_style_id(), 2);

        // Same name (after trimming) updates in place and keeps its ID.
        let heading = heading_style();
        let updated = doc.upsert_text_style("Body", &heading);
        assert_eq!(
            updated, 1,
            "upsert must update an existing same-name style in place"
        );
        assert_eq!(doc.text_styles.len(), 1);
        assert_eq!(
            serde_json::to_value(&doc.text_style_by_id(1).unwrap().style).unwrap(),
            serde_json::to_value(&heading).unwrap()
        );
        assert_eq!(doc.next_text_style_id(), 2);

        // A new name gets the next unique ID.
        let second = doc.upsert_text_style("Heading", &heading);
        assert_eq!(second, 2);
        assert_eq!(doc.text_styles.len(), 2);
        assert_eq!(doc.next_text_style_id(), 3);

        // Blank names fall back to "Text Style {id}" using the next free ID.
        let blank_named = doc.upsert_text_style("   \t ", &heading);
        assert_eq!(blank_named, 3);
        assert_eq!(doc.text_styles[2].name, "Text Style 3");
        assert_eq!(doc.next_text_style_id(), 4);

        // Long names are capped at MAX_TEXT_STYLE_NAME_CHARS characters; re-saving the same long
        // name updates the same style instead of adding another.
        let long_name = "H".repeat(MAX_TEXT_STYLE_NAME_CHARS + 50);
        let long_id = doc.upsert_text_style(&long_name, &body);
        assert_eq!(long_id, 4);
        assert_eq!(
            doc.text_style_by_id(long_id).unwrap().name.chars().count(),
            MAX_TEXT_STYLE_NAME_CHARS
        );
        let long_id_again = doc.upsert_text_style(&long_name, &heading);
        assert_eq!(long_id_again, 4);
        assert_eq!(doc.text_styles.len(), 4);
        assert_eq!(
            serde_json::to_value(&doc.text_style_by_id(4).unwrap().style).unwrap(),
            serde_json::to_value(&heading).unwrap()
        );

        // Stored styles are sanitized (non-finite values degrade to clamp bounds; blank family
        // falls back) so an upsert can never make validate_for_save fail.
        let dirty_style = TextStyle {
            font_family: "   ".to_string(),
            font_size: f32::NAN,
            line_height_factor: 99.0,
            outline_width: -5.0,
            shadow: ShadowEffect {
                enabled: true,
                offset_x: f32::INFINITY,
                offset_y: 1.0e9,
                blur: -3.0,
                color: [0, 0, 0, 255],
            },
            ..Default::default()
        };
        let dirty_id = doc.upsert_text_style("Dirty", &dirty_style);
        assert_eq!(dirty_id, 5);
        let stored = &doc.text_style_by_id(dirty_id).unwrap().style;
        assert_eq!(stored.font_family, "Segoe UI");
        assert_eq!(stored.font_size, MIN_FONT_SIZE_PT);
        assert_eq!(stored.line_height_factor, MAX_LINE_HEIGHT_FACTOR);
        assert_eq!(stored.outline_width, 0.0);
        // Non-finite values fall back to the clamp minimum (-MAX_SHADOW_OFFSET_PT for offsets).
        assert_eq!(stored.shadow.offset_x, -MAX_SHADOW_OFFSET_PT);
        assert_eq!(stored.shadow.offset_y, MAX_SHADOW_OFFSET_PT);
        assert_eq!(stored.shadow.blur, 0.0);
        assert!(doc.validate_for_save().is_ok());

        // Delete removes exactly the requested style; IDs are not reused.
        assert!(doc.delete_text_style(2));
        assert!(!doc.delete_text_style(2), "deleting twice reports false");
        assert!(doc.text_style_by_id(2).is_none());
        assert_eq!(doc.text_styles.len(), 4);
        assert_eq!(
            doc.next_text_style_id(),
            6,
            "max remaining id is 5, so next is 6"
        );
        let new_id = doc.upsert_text_style("New", &body);
        assert_eq!(new_id, 6);
        assert!(
            !doc.delete_text_style(999),
            "deleting a missing id reports false"
        );
        assert_eq!(
            doc.text_styles.len(),
            5,
            "deleting a missing id changes nothing"
        );
        assert!(doc.delete_text_style(1));
        assert!(doc.text_style_by_id(1).is_none());
    }

    #[test]
    fn text_style_cap_and_name_fallback_collision() {
        // Cap: at most MAX_TEXT_STYLES styles; existing names can still be updated at the cap,
        // new names are rejected with 0 and nothing changes.
        let mut doc = blank_doc();
        let base = TextStyle::default();
        for index in 0..MAX_TEXT_STYLES {
            let id = doc.upsert_text_style(&format!("Style {index}"), &base);
            assert_eq!(id, index as u64 + 1, "style {index} id");
        }
        assert_eq!(doc.text_styles.len(), MAX_TEXT_STYLES);
        assert_eq!(doc.next_text_style_id(), MAX_TEXT_STYLES as u64 + 1);
        assert_eq!(doc.upsert_text_style("One Too Many", &base), 0);
        assert_eq!(doc.text_styles.len(), MAX_TEXT_STYLES);
        assert!(doc.text_style_by_id(1).is_some());

        let replacement = heading_style();
        let updated = doc.upsert_text_style("Style 0", &replacement);
        assert_eq!(
            updated, 1,
            "updating an existing name is allowed at the cap"
        );
        assert_eq!(doc.text_styles.len(), MAX_TEXT_STYLES);
        assert_eq!(
            serde_json::to_value(&doc.text_style_by_id(1).unwrap().style).unwrap(),
            serde_json::to_value(&replacement).unwrap()
        );
        assert!(doc.validate_for_save().is_ok());

        // Blank-name fallback collides with an existing "Text Style {next}" name: the fallback
        // follows the same update-in-place rule and returns the existing style's ID.
        let mut doc = blank_doc();
        let first = doc.upsert_text_style("Text Style 3", &base);
        assert_eq!(first, 1);
        let second = doc.upsert_text_style("Body", &base);
        assert_eq!(second, 2);
        // Next free ID is 3, so the fallback name is "Text Style 3", which already exists.
        let fallback = doc.upsert_text_style("   ", &replacement);
        assert_eq!(
            fallback, 1,
            "fallback name updates the existing style in place"
        );
        assert_eq!(doc.text_styles.len(), 2);
        assert_eq!(doc.text_styles[0].name, "Text Style 3");
        assert_eq!(
            serde_json::to_value(&doc.text_styles[0].style).unwrap(),
            serde_json::to_value(&replacement).unwrap()
        );

        // Exhausted ID space: next_text_style_id saturates at u64::MAX and upsert refuses to
        // allocate (returns 0) instead of creating a duplicate ID.
        let mut doc = blank_doc();
        doc.text_styles.push(DocumentTextStyle {
            id: u64::MAX - 1,
            name: "Last".to_string(),
            style: base.clone(),
            ..Default::default()
        });
        assert_eq!(doc.next_text_style_id(), u64::MAX);
        assert_eq!(doc.upsert_text_style("Overflow", &base), 0);
        assert_eq!(doc.text_styles.len(), 1);
        // Updating the existing name still works even when no new ID can be allocated.
        let updated = doc.upsert_text_style("Last", &replacement);
        assert_eq!(updated, u64::MAX - 1);
    }

    #[test]
    fn text_style_apply_to_text_frames_only() {
        let style = heading_style();
        let mut frame = text_element(10, "Hello {#page}", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            columns,
            padding_pt,
            is_overset,
            ..
        } = &mut frame.payload
        {
            *columns = 2;
            *padding_pt = [1.0, 2.0, 3.0, 4.0];
            *is_overset = true;
        }
        let before = serde_json::to_value(&frame).unwrap();
        assert!(apply_text_style_to_element(&mut frame, &style));
        match &frame.payload {
            ElementPayload::TextFrame {
                text,
                style: applied,
                columns,
                padding_pt,
                is_overset,
                ..
            } => {
                assert_eq!(text, "Hello {#page}", "text content is preserved");
                assert_eq!(*columns, 2, "columns are not part of a TextStyle");
                assert_eq!(*padding_pt, [1.0, 2.0, 3.0, 4.0], "padding is preserved");
                assert!(*is_overset, "apply does not touch derived overset state");
                assert_eq!(
                    serde_json::to_value(applied).unwrap(),
                    serde_json::to_value(&style).unwrap(),
                    "the whole TextStyle (font, colour, align, decorations, outline, shadow, auto-shrink) is applied"
                );
            }
            _ => panic!("expected text frame"),
        }
        // Only the TextStyle field changed.
        let after = serde_json::to_value(&frame).unwrap();
        assert_eq!(before["id"], after["id"]);
        assert_eq!(before["name"], after["name"]);
        assert_eq!(before["x"], after["x"]);
        assert_eq!(before["width"], after["width"]);
        assert_ne!(before["payload"], after["payload"]);

        // Non-text payloads are left untouched and report false.
        let mut shape = rectangle_element(11, 1.0, 2.0, 30.0, 40.0, 0.0);
        let shape_before = serde_json::to_value(&shape).unwrap();
        assert!(!apply_text_style_to_element(&mut shape, &style));
        assert_eq!(serde_json::to_value(&shape).unwrap(), shape_before);

        let mut table = table_element(
            12,
            1,
            1,
            vec![vec!["cell".to_string()]],
            vec![100.0],
            vec![20.0],
        );
        let table_before = serde_json::to_value(&table).unwrap();
        assert!(!apply_text_style_to_element(&mut table, &style));
        assert_eq!(serde_json::to_value(&table).unwrap(), table_before);

        let mut picture = picture_element(13, None, 100.0, 80.0);
        let picture_before = serde_json::to_value(&picture).unwrap();
        assert!(!apply_text_style_to_element(&mut picture, &style));
        assert_eq!(serde_json::to_value(&picture).unwrap(), picture_before);

        // Applying a dirty style sanitizes the copy stored on the frame.
        let dirty = TextStyle {
            font_size: f32::NAN,
            font_family: "  ".to_string(),
            line_height_factor: 0.0,
            ..Default::default()
        };
        let mut frame = text_element(14, "x", 100.0, 40.0);
        assert!(apply_text_style_to_element(&mut frame, &dirty));
        match &frame.payload {
            ElementPayload::TextFrame { style, .. } => {
                assert_eq!(style.font_size, MIN_FONT_SIZE_PT);
                assert_eq!(style.font_family, "Segoe UI");
                assert_eq!(style.line_height_factor, MIN_LINE_HEIGHT_FACTOR);
                assert!(style.font_size.is_finite());
            }
            _ => panic!("expected text frame"),
        }
    }

    #[test]
    fn text_style_repair_normalizes_ids_names_and_caps() {
        let mut doc = blank_doc();
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 5,
                name: "  Body  ".to_string(),
                style: TextStyle {
                    font_size: 0.0,
                    ..Default::default()
                },
                ..Default::default()
            },
            DocumentTextStyle {
                id: 5,
                name: "Dup".to_string(),
                style: TextStyle::default(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 0,
                name: " \t ".to_string(),
                style: TextStyle::default(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 7,
                name: String::new(),
                style: TextStyle {
                    font_family: "   ".to_string(),
                    ..Default::default()
                },
                ..Default::default()
            },
            DocumentTextStyle {
                id: 7,
                name: "  Heading  ".to_string(),
                style: TextStyle::default(),
                ..Default::default()
            },
        ];
        doc.repair_loaded_document().unwrap();
        // First occurrence of a valid positive ID keeps it; duplicates and zero IDs are reassigned
        // from max valid + 1 (8, 9, 10 in list order).
        let ids: Vec<u64> = doc.text_styles.iter().map(|style| style.id).collect();
        assert_eq!(ids, vec![5, 8, 9, 7, 10]);
        let names: Vec<&str> = doc
            .text_styles
            .iter()
            .map(|style| style.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["Body", "Dup", "Text Style 9", "Text Style 7", "Heading"]
        );
        assert_eq!(doc.text_styles[0].style.font_size, MIN_FONT_SIZE_PT);
        assert_eq!(doc.text_styles[3].style.font_family, "Segoe UI");
        assert_eq!(doc.next_text_style_id(), 11);
        assert!(doc.validate_for_save().is_ok());

        // Repair is idempotent on the normalized list.
        let normalized = serde_json::to_value(&doc.text_styles).unwrap();
        doc.repair_loaded_document().unwrap();
        assert_eq!(serde_json::to_value(&doc.text_styles).unwrap(), normalized);
        assert_eq!(doc.upsert_text_style("Fresh", &TextStyle::default()), 11);

        // The list is capped at MAX_TEXT_STYLES; excess entries are dropped and retained ones keep
        // unique IDs and valid names.
        let mut doc = blank_doc();
        doc.text_styles = (0..MAX_TEXT_STYLES + 72)
            .map(|index| DocumentTextStyle {
                id: index as u64 + 1,
                name: if index % 3 == 0 {
                    format!("  Style {index}  ")
                } else {
                    String::new()
                },
                style: TextStyle::default(),
                ..Default::default()
            })
            .collect();
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.text_styles.len(), MAX_TEXT_STYLES);
        let ids: std::collections::HashSet<u64> =
            doc.text_styles.iter().map(|style| style.id).collect();
        assert_eq!(ids.len(), MAX_TEXT_STYLES);
        assert!(ids.contains(&1) && ids.contains(&(MAX_TEXT_STYLES as u64)));
        assert_eq!(doc.text_styles[0].name, "Style 0");
        assert_eq!(doc.text_styles[1].name, "Text Style 2");
        assert!(doc.validate_for_save().is_ok());
        assert_eq!(doc.upsert_text_style("Full", &TextStyle::default()), 0);

        // Style ID exhaustion is reported as a u64 overflow (before any mutation).
        for bad_ids in [vec![u64::MAX], vec![u64::MAX - 1, u64::MAX - 1]] {
            let mut doc = blank_doc();
            doc.text_styles = bad_ids
                .into_iter()
                .enumerate()
                .map(|(index, id)| DocumentTextStyle {
                    id,
                    name: format!("S{index}"),
                    style: TextStyle::default(),
                    ..Default::default()
                })
                .collect();
            let err = doc.repair_loaded_document().unwrap_err();
            assert!(err.contains("overflow"), "unexpected error: {err}");
        }
        // A single style at u64::MAX - 1 is kept (next id saturates at u64::MAX, upsert returns 0).
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: u64::MAX - 1,
            name: "Last".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        }];
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.text_styles[0].id, u64::MAX - 1);
        assert_eq!(doc.next_text_style_id(), u64::MAX);
        assert!(doc.validate_for_save().is_ok());

        // Non-finite style floats are rejected on load and before save.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Bad".to_string(),
            style: TextStyle {
                font_size: f32::NAN,
                ..Default::default()
            },
            ..Default::default()
        }];
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(err.contains("Text style #1"), "unexpected error: {err}");
        assert!(err.contains("font_size"), "unexpected error: {err}");
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("font_size"), "unexpected error: {err}");

        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Bad shadow".to_string(),
            style: TextStyle {
                shadow: ShadowEffect {
                    blur: f32::INFINITY,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        }];
        assert!(doc.validate_for_save().unwrap_err().contains("blur"));
        assert!(doc.repair_loaded_document().unwrap_err().contains("blur"));
    }

    #[test]
    fn text_style_validation_rejects_broken_invariants() {
        // Helper: a document with one valid style passes.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Body".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        }];
        assert!(doc.validate_for_save().is_ok());

        // id 0 is reserved.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 0,
            name: "Body".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("id 0"), "unexpected error: {err}");

        // Duplicate IDs.
        let mut doc = blank_doc();
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 4,
                name: "A".to_string(),
                style: TextStyle::default(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 4,
                name: "B".to_string(),
                style: TextStyle::default(),
                ..Default::default()
            },
        ];
        let err = doc.validate_for_save().unwrap_err();
        assert!(
            err.contains("duplicate text style ID 4"),
            "unexpected error: {err}"
        );

        // Empty name.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: String::new(),
            style: TextStyle::default(),
            ..Default::default()
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("non-empty"), "unexpected error: {err}");

        // Untrimmed name.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: " Body ".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("trimmed"), "unexpected error: {err}");

        // Name too long.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "x".repeat(MAX_TEXT_STYLE_NAME_CHARS + 1),
            style: TextStyle::default(),
            ..Default::default()
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("longer than"), "unexpected error: {err}");

        // Too many styles.
        let mut doc = blank_doc();
        doc.text_styles = (0..MAX_TEXT_STYLES + 1)
            .map(|index| DocumentTextStyle {
                id: index as u64 + 1,
                name: format!("S{index}"),
                style: TextStyle::default(),
                ..Default::default()
            })
            .collect();
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("named text styles"), "unexpected error: {err}");

        // A style at u64::MAX could not be reopened (repair reserves a future ID), so save
        // validation rejects it; a style at u64::MAX - 1 is still valid.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: u64::MAX,
            name: "Last".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("exhausted"), "unexpected error: {err}");
        assert!(err.contains("Text style"), "unexpected error: {err}");
        doc.text_styles[0].id = u64::MAX - 1;
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_manager_rename_enforces_uniqueness_and_limits() {
        let mut doc = blank_doc();
        let body = TextStyle::default();
        let body_id = doc.upsert_text_style("Body", &body);
        let heading_id = doc.upsert_text_style("Heading", &heading_style());
        assert_eq!((body_id, heading_id), (1, 2));
        // A frame linked to the style must stay linked after a rename.
        let mut linked = text_element(10, "Linked text", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut linked.payload
        {
            *paragraph_style_id = Some(body_id);
        }
        doc.pages[0].elements.insert(10, linked);

        // Rename by id: trim, keep id/definition/count, and do not create a second style.
        assert_eq!(
            doc.rename_text_style(body_id, "  Display  "),
            Ok("Display".to_string())
        );
        assert_eq!(doc.text_styles.len(), 2);
        assert_eq!(doc.text_style_by_id(body_id).unwrap().name, "Display");
        assert_eq!(doc.text_style_by_id(body_id).unwrap().style, body);
        assert_eq!(doc.text_style_by_id(heading_id).unwrap().name, "Heading");
        assert_eq!(doc.text_style_usage(body_id).frames(), 1);
        let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &doc.pages[0].elements[&10].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(*paragraph_style_id, Some(body_id));

        // Same-name rename is allowed and changes nothing.
        assert_eq!(
            doc.rename_text_style(body_id, "Display"),
            Ok("Display".to_string())
        );
        // A name used by another style is refused after trimming.
        assert_eq!(
            doc.rename_text_style(body_id, "  Heading  "),
            Err(TextStyleManagerError::NameTaken)
        );
        assert_eq!(doc.text_style_by_id(body_id).unwrap().name, "Display");
        assert_eq!(doc.text_style_by_id(heading_id).unwrap().name, "Heading");
        assert_eq!(doc.text_styles.len(), 2);
        // Blank names are refused (no automatic "Text Style N" fallback for a rename).
        assert_eq!(
            doc.rename_text_style(body_id, "   "),
            Err(TextStyleManagerError::EmptyName)
        );
        // Unknown ids are refused.
        assert_eq!(
            doc.rename_text_style(999, "X"),
            Err(TextStyleManagerError::NotFound)
        );

        // Names are capped at the existing maximum.
        let long = "H".repeat(MAX_TEXT_STYLE_NAME_CHARS + 25);
        let applied = doc.rename_text_style(body_id, &long).unwrap();
        assert_eq!(applied.chars().count(), MAX_TEXT_STYLE_NAME_CHARS);
        assert_eq!(
            doc.text_style_by_id(body_id).unwrap().name.chars().count(),
            MAX_TEXT_STYLE_NAME_CHARS
        );
        // A different long name that truncates/normalizes to the same string collides.
        let colliding = format!("{}different", "H".repeat(MAX_TEXT_STYLE_NAME_CHARS));
        assert_eq!(
            doc.rename_text_style(heading_id, &colliding),
            Err(TextStyleManagerError::NameTaken)
        );
        assert_eq!(doc.text_styles.len(), 2);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_manager_definition_update_propagates_and_preserves() {
        let mut doc = blank_doc();
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let id = doc.upsert_text_style("Body", &TextStyle::default());
        assert_eq!(id, 1);
        doc.character_styles.push(DocumentCharacterStyle {
            id: 5,
            name: "Strong".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        });

        let runs = vec![TextStyleRun {
            start: 0,
            end: 4,
            style_id: 5,
        }];
        let mut page_frame = text_element(10, "Hello world", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id,
            runs: target_runs,
            columns,
            first_line_indent_pt,
            hyphenate,
            ..
        } = &mut page_frame.payload
        {
            *paragraph_style_id = Some(id);
            *target_runs = runs.clone();
            *columns = 2;
            *first_line_indent_pt = 12.5;
            *hyphenate = true;
        }
        doc.pages[0].elements.insert(10, page_frame);

        let mut page2_frame = text_element(11, "Second page", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut page2_frame.payload
        {
            *paragraph_style_id = Some(id);
        }
        doc.pages[1].elements.insert(11, page2_frame);

        let mut master_frame = text_element(12, "Master footer", 200.0, 40.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut master_frame.payload
        {
            *paragraph_style_id = Some(id);
        }
        doc.master_page.elements.insert(12, master_frame);

        // An unlinked frame with direct formatting must not be touched.
        let mut unlinked = text_element(13, "Unlinked", 200.0, 80.0);
        if let ElementPayload::TextFrame { style, .. } = &mut unlinked.payload {
            style.font_family = "Courier New".to_string();
            style.bold = true;
        }
        doc.pages[0].elements.insert(13, unlinked);
        let unlinked_before = serde_json::to_value(&doc.pages[0].elements[&13].payload).unwrap();

        let new_style = heading_style();
        let report = doc.update_text_style_definition(id, &new_style).unwrap();
        assert!(report.definition_changed);
        assert_eq!(report.linked_frames, 3);
        assert_eq!(report.frames_changed, 3);
        assert!(!report.is_noop());
        assert_eq!(doc.text_style_by_id(id).unwrap().style, new_style);

        // Linked frames get the new base TextStyle; link, text, runs and frame-only fields stay.
        let ElementPayload::TextFrame {
            text,
            style,
            paragraph_style_id,
            runs: after_runs,
            columns,
            first_line_indent_pt,
            hyphenate,
            ..
        } = &doc.pages[0].elements[&10].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(text, "Hello world");
        assert_eq!(style, &new_style);
        assert_eq!(*paragraph_style_id, Some(id));
        assert_eq!(after_runs, &runs);
        assert_eq!(*columns, 2);
        assert_eq!(*first_line_indent_pt, 12.5);
        assert!(*hyphenate);
        for elem in [&doc.pages[1].elements[&11], &doc.master_page.elements[&12]] {
            let ElementPayload::TextFrame {
                style,
                paragraph_style_id,
                ..
            } = &elem.payload
            else {
                panic!("expected TextFrame");
            };
            assert_eq!(style, &new_style);
            assert_eq!(*paragraph_style_id, Some(id));
        }
        assert_eq!(
            serde_json::to_value(&doc.pages[0].elements[&13].payload).unwrap(),
            unlinked_before
        );

        // Applying the same definition again reports a no-op (linked frames still count).
        let report_again = doc.update_text_style_definition(id, &new_style).unwrap();
        assert!(!report_again.definition_changed);
        assert_eq!(report_again.linked_frames, 3);
        assert_eq!(report_again.frames_changed, 0);
        assert!(report_again.is_noop());

        // Missing ids are refused without changing the document.
        let baseline = doc.content_json(&PrintSetupSettings::default());
        assert_eq!(
            doc.update_text_style_definition(999, &new_style),
            Err(TextStyleManagerError::NotFound)
        );
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        // Dirty values are sanitized in the definition and in every linked frame copy.
        let dirty = TextStyle {
            font_family: "   ".to_string(),
            font_size: f32::NAN,
            ..new_style.clone()
        };
        let report = doc.update_text_style_definition(id, &dirty).unwrap();
        assert!(report.definition_changed);
        assert_eq!(report.frames_changed, 3);
        let stored = &doc.text_style_by_id(id).unwrap().style;
        assert_eq!(stored.font_family, "Segoe UI");
        assert_eq!(stored.font_size, MIN_FONT_SIZE_PT);
        assert_eq!(stored.line_height_factor, new_style.line_height_factor);
        let ElementPayload::TextFrame { style, .. } = &doc.pages[0].elements[&10].payload else {
            panic!("expected TextFrame");
        };
        assert_eq!(style.font_family, "Segoe UI");
        assert_eq!(style.font_size, MIN_FONT_SIZE_PT);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_manager_duplicate_names_cap_and_links() {
        let mut doc = blank_doc();
        let body = TextStyle::default();
        let id = doc.upsert_text_style("Body", &body);
        let mut frame = text_element(1, "Linked", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut frame.payload
        {
            *paragraph_style_id = Some(id);
        }
        doc.pages[0].elements.insert(1, frame);
        let usage_before = doc.text_style_usage(id);
        assert_eq!(usage_before.frames(), 1);

        let copy_id = doc.duplicate_text_style(id).unwrap();
        assert_eq!(copy_id, 2);
        assert_eq!(doc.text_style_by_id(copy_id).unwrap().name, "Copy of Body");
        assert_eq!(doc.text_style_by_id(copy_id).unwrap().style, body);
        assert_eq!(doc.text_styles.len(), 2);
        // The duplicate starts unlinked; the original keeps its link.
        assert_eq!(doc.text_style_usage(copy_id).frames(), 0);
        assert_eq!(doc.text_style_usage(id), usage_before);
        let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &doc.pages[0].elements[&1].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(*paragraph_style_id, Some(id));

        // Repeated copies get unique " (n)" suffixes.
        let copy2 = doc.duplicate_text_style(id).unwrap();
        assert_eq!(
            doc.text_style_by_id(copy2).unwrap().name,
            "Copy of Body (2)"
        );
        let copy3 = doc.duplicate_text_style(id).unwrap();
        assert_eq!(
            doc.text_style_by_id(copy3).unwrap().name,
            "Copy of Body (3)"
        );
        assert_eq!(
            doc.duplicate_text_style(999),
            Err(TextStyleManagerError::NotFound)
        );

        // Long source names stay within the cap and still produce distinct duplicates.
        let long_name = "L".repeat(MAX_TEXT_STYLE_NAME_CHARS);
        let long_id = doc.upsert_text_style(&long_name, &body);
        let long_copy = doc.duplicate_text_style(long_id).unwrap();
        let long_copy_name = doc.text_style_by_id(long_copy).unwrap().name.clone();
        assert!(long_copy_name.chars().count() <= MAX_TEXT_STYLE_NAME_CHARS);
        assert!(long_copy_name.starts_with("Copy of "));
        let long_copy2 = doc.duplicate_text_style(long_id).unwrap();
        assert_ne!(
            doc.text_style_by_id(long_copy).unwrap().name,
            doc.text_style_by_id(long_copy2).unwrap().name
        );
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());

        // 128-style cap: duplication is refused and the list is unchanged.
        let mut full = blank_doc();
        for index in 0..MAX_TEXT_STYLES {
            assert!(full.upsert_text_style(&format!("Style {index}"), &body) > 0);
        }
        let names_before: Vec<String> = full
            .text_styles
            .iter()
            .map(|style| style.name.clone())
            .collect();
        let ids_before: Vec<u64> = full.text_styles.iter().map(|style| style.id).collect();
        assert_eq!(
            full.duplicate_text_style(1),
            Err(TextStyleManagerError::StyleLimitReached)
        );
        assert_eq!(full.text_styles.len(), MAX_TEXT_STYLES);
        assert_eq!(
            full.text_styles
                .iter()
                .map(|style| style.name.clone())
                .collect::<Vec<_>>(),
            names_before
        );
        assert_eq!(
            full.text_styles
                .iter()
                .map(|style| style.id)
                .collect::<Vec<_>>(),
            ids_before
        );

        // Exhausted id space: the reserved top id is never allocated.
        let mut exhausted = blank_doc();
        exhausted.text_styles.push(DocumentTextStyle {
            id: u64::MAX - 1,
            name: "Last".to_string(),
            style: body,
            ..Default::default()
        });
        assert_eq!(
            exhausted.duplicate_text_style(u64::MAX - 1),
            Err(TextStyleManagerError::IdSpaceExhausted)
        );
        assert_eq!(exhausted.text_styles.len(), 1);
    }

    #[test]
    fn text_style_manager_usage_counts_pages_master_and_delete() {
        let mut doc = blank_doc();
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let id = doc.upsert_text_style("Body", &heading_style());

        let mut add_frame = |page_idx: Option<usize>, elem_id: u64, link: Option<u64>| {
            let mut elem = text_element(elem_id, "Text", 200.0, 80.0);
            if let ElementPayload::TextFrame {
                paragraph_style_id,
                style,
                ..
            } = &mut elem.payload
            {
                *paragraph_style_id = link;
                style.bold = link.is_some();
            }
            match page_idx {
                Some(idx) => {
                    doc.pages[idx].elements.insert(elem_id, elem);
                }
                None => {
                    doc.master_page.elements.insert(elem_id, elem);
                }
            }
        };
        add_frame(Some(0), 1, Some(id));
        add_frame(Some(0), 2, Some(id));
        add_frame(Some(0), 3, None);
        add_frame(Some(1), 4, Some(id));
        add_frame(None, 5, Some(id));
        add_frame(None, 6, None);

        let usage = doc.text_style_usage(id);
        assert_eq!(usage.page_frames, 3);
        assert_eq!(usage.master_frames, 1);
        assert_eq!(usage.pages, 2);
        assert_eq!(usage.frames(), 4);
        assert_eq!(
            doc.text_style_usage(999),
            TextStyleUsage::default(),
            "unknown ids report no usage"
        );
        // The one-pass variant agrees with the per-style query and only lists stored styles.
        let usages = doc.text_style_usages();
        assert_eq!(usages.get(&id).copied(), Some(usage));
        assert_eq!(usages.len(), 1);

        // Delete removes the style, unlinks only its frames, and keeps their explicit look.
        assert!(doc.delete_text_style(id));
        assert!(!doc.delete_text_style(id));
        assert!(doc.text_style_by_id(id).is_none());
        assert_eq!(doc.text_style_usage(id), TextStyleUsage::default());
        assert!(doc.text_style_usages().is_empty());
        for elem in [
            &doc.pages[0].elements[&1],
            &doc.pages[0].elements[&2],
            &doc.pages[1].elements[&4],
            &doc.master_page.elements[&5],
        ] {
            let ElementPayload::TextFrame {
                paragraph_style_id,
                style,
                text,
                ..
            } = &elem.payload
            else {
                panic!("expected TextFrame");
            };
            assert_eq!(*paragraph_style_id, None);
            assert!(style.bold);
            assert_eq!(text, "Text");
        }
        // Frames that were never linked keep their look too.
        let ElementPayload::TextFrame {
            paragraph_style_id,
            style,
            ..
        } = &doc.pages[0].elements[&3].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(*paragraph_style_id, None);
        assert!(!style.bold);
    }

    #[test]
    fn text_style_manager_failures_leave_document_unchanged() {
        let mut doc = blank_doc();
        let id = doc.upsert_text_style("Body", &TextStyle::default());
        let _ = doc.upsert_text_style("Heading", &heading_style());
        let baseline = doc.content_json(&PrintSetupSettings::default());
        assert_eq!(
            doc.rename_text_style(id, "Heading"),
            Err(TextStyleManagerError::NameTaken)
        );
        assert_eq!(
            doc.rename_text_style(id, "   "),
            Err(TextStyleManagerError::EmptyName)
        );
        assert_eq!(
            doc.rename_text_style(999, "X"),
            Err(TextStyleManagerError::NotFound)
        );
        assert_eq!(
            doc.duplicate_text_style(999),
            Err(TextStyleManagerError::NotFound)
        );
        assert_eq!(
            doc.update_text_style_definition(999, &heading_style()),
            Err(TextStyleManagerError::NotFound)
        );
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        // Same-name rename and an identical definition update are no-ops.
        assert_eq!(doc.rename_text_style(id, "Body"), Ok("Body".to_string()));
        let report = doc
            .update_text_style_definition(id, &TextStyle::default())
            .unwrap();
        assert!(report.is_noop());
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);
    }

    // ------------------------------------------------------------------
    // based-on paragraph style inheritance
    // ------------------------------------------------------------------

    #[test]
    fn text_style_inheritance_serde_defaults_and_legacy_load() {
        // Legacy style objects without based_on/overrides load as standalone styles.
        let legacy: DocumentTextStyle = serde_json::from_str(
            r#"{"id": 7, "name": "Legacy", "style": {"font_size": 20.0, "bold": true}}"#,
        )
        .unwrap();
        assert_eq!(legacy.id, 7);
        assert_eq!(legacy.style.font_size, 20.0);
        assert!(legacy.style.bold);
        assert_eq!(legacy.based_on, None);
        assert_eq!(legacy.overrides, TextStyleOverrides::default());

        // A legacy document whose child style has based_on but no override mask inherits every
        // field from its parent during repair and remains saveable.
        let parent_style = heading_style();
        let mut doc = blank_doc();
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 1,
                name: "Parent".to_string(),
                style: parent_style.clone(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 2,
                name: "Child".to_string(),
                style: TextStyle {
                    font_family: "Courier New".to_string(),
                    font_size: 8.0,
                    ..Default::default()
                },
                based_on: Some(1),
                ..Default::default()
            },
        ];
        doc.repair_loaded_document().unwrap();
        let child = doc.text_style_by_id(2).unwrap();
        assert_eq!(child.based_on, Some(1));
        assert_eq!(child.overrides, TextStyleOverrides::default());
        assert_eq!(child.style, parent_style);
        assert!(doc.validate_for_save().is_ok());

        // Inheritance metadata round-trips through serde and is included in the document's
        // content baseline (dirty/fingerprint tracking).
        let mut doc = blank_doc();
        let parent = doc.upsert_text_style("Parent", &heading_style());
        let child_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 30.0,
            bold: true,
            ..Default::default()
        };
        let child = doc.upsert_text_style("Child", &child_style);
        doc.set_text_style_based_on(child, Some(parent)).unwrap();
        let before = serde_json::to_value(&doc.text_styles).unwrap();
        let loaded: PublisherDocument =
            serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&loaded.text_styles).unwrap(), before);
        let loaded_child = loaded.text_style_by_id(child).unwrap();
        assert_eq!(loaded_child.based_on, Some(parent));
        assert!(loaded_child.overrides.any());
        let content: serde_json::Value =
            serde_json::from_str(&doc.content_json(&PrintSetupSettings::default())).unwrap();
        assert_eq!(content["text_styles"][1]["based_on"], parent);
        assert!(content["text_styles"][1]["overrides"].is_object());
        assert_eq!(
            TextStyleOverrides::overrides_from(&child_style, &child_style),
            TextStyleOverrides::default(),
            "identical styles have no override bits"
        );
    }

    #[test]
    fn text_style_inheritance_resolves_children_and_grandchildren() {
        let mut doc = blank_doc();
        let base_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 18.0,
            line_height_factor: 1.4,
            color: [1, 2, 3, 255],
            align: HorizontalAlign::Center,
            bold: true,
            ..Default::default()
        };
        let parent = doc.upsert_text_style("Parent", &base_style);
        let child = doc.upsert_text_style("Child", &base_style);
        let grandchild = doc.upsert_text_style("Grandchild", &base_style);

        // Attaching a style equal to its new parent produces no overrides.
        let report = doc.set_text_style_based_on(child, Some(parent)).unwrap();
        assert!(report.definition_changed);
        assert_eq!(doc.text_style_by_id(child).unwrap().based_on, Some(parent));
        assert_eq!(
            doc.text_style_by_id(child).unwrap().overrides,
            TextStyleOverrides::default()
        );
        assert_eq!(doc.text_style_by_id(child).unwrap().style, base_style);
        doc.set_text_style_based_on(grandchild, Some(child))
            .unwrap();
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().overrides,
            TextStyleOverrides::default()
        );

        // Changing the parent propagates through the whole chain without creating overrides.
        let new_parent_style = TextStyle {
            font_family: "Inter".to_string(),
            font_size: 22.0,
            line_height_factor: 1.6,
            color: [9, 9, 9, 255],
            align: HorizontalAlign::Right,
            italic: true,
            ..Default::default()
        };
        let report = doc
            .update_text_style_definition(parent, &new_parent_style)
            .unwrap();
        assert!(report.definition_changed);
        assert_eq!(doc.text_style_by_id(child).unwrap().style, new_parent_style);
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().style,
            new_parent_style
        );
        assert_eq!(
            doc.text_style_by_id(child).unwrap().overrides,
            TextStyleOverrides::default()
        );

        // Editing the child marks only the fields that differ from its parent as overrides.
        let mut child_override = new_parent_style.clone();
        child_override.bold = true;
        child_override.color = [200, 0, 0, 255];
        let report = doc
            .update_text_style_definition(child, &child_override)
            .unwrap();
        assert!(report.definition_changed);
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert_eq!(stored_child.style, child_override);
        assert!(stored_child.overrides.bold);
        assert!(stored_child.overrides.color);
        assert!(!stored_child.overrides.font_family);
        assert!(!stored_child.overrides.font_size);
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().style,
            child_override,
            "grandchild follows the child's resolved effective style"
        );
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().overrides,
            TextStyleOverrides::default()
        );

        // A later parent edit still reaches inherited fields and preserves the child's overrides;
        // the grandchild takes the child's new resolved style.
        let mut next_parent_style = new_parent_style.clone();
        next_parent_style.font_family = "Arial".to_string();
        next_parent_style.underline = true;
        next_parent_style.outline_width = 1.5;
        doc.update_text_style_definition(parent, &next_parent_style)
            .unwrap();
        let mut expected_child = next_parent_style.clone();
        expected_child.bold = true;
        expected_child.color = [200, 0, 0, 255];
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert_eq!(stored_child.style, expected_child);
        assert!(stored_child.overrides.bold);
        assert!(stored_child.overrides.color);
        assert!(!stored_child.overrides.font_family);
        assert!(!stored_child.overrides.underline);
        assert!(!stored_child.overrides.outline_width);
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().style,
            expected_child
        );

        // Setting the overridden field back to the parent's effective value clears just that
        // override; the other override and the rest of the style stay intact.
        let mut cleared_child = expected_child.clone();
        cleared_child.bold = next_parent_style.bold;
        let report = doc
            .update_text_style_definition(child, &cleared_child)
            .unwrap();
        assert!(report.definition_changed);
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert!(!stored_child.overrides.bold);
        assert!(stored_child.overrides.color);
        assert_eq!(stored_child.style.bold, next_parent_style.bold);
        assert_eq!(stored_child.style, cleared_child);
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().style,
            cleared_child
        );
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_inheritance_refreshes_linked_frames_and_preserves_fields() {
        let mut doc = blank_doc();
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.character_styles.push(DocumentCharacterStyle {
            id: 5,
            name: "Strong".to_string(),
            overrides: CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        });
        let base_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 18.0,
            ..Default::default()
        };
        let parent = doc.upsert_text_style("Parent", &base_style);
        let child = doc.upsert_text_style("Child", &base_style);
        let grandchild = doc.upsert_text_style("Grandchild", &base_style);
        doc.set_text_style_based_on(child, Some(parent)).unwrap();
        doc.set_text_style_based_on(grandchild, Some(child))
            .unwrap();

        let runs = vec![TextStyleRun {
            start: 0,
            end: 4,
            style_id: 5,
        }];
        let mut parent_frame = text_element(10, "Parent frame", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut parent_frame.payload
        {
            *paragraph_style_id = Some(parent);
        }
        doc.pages[0].elements.insert(10, parent_frame);

        let mut child_frame = text_element(11, "Hello world", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id,
            runs: target_runs,
            columns,
            first_line_indent_pt,
            hyphenate,
            padding_pt,
            ..
        } = &mut child_frame.payload
        {
            *paragraph_style_id = Some(child);
            *target_runs = runs.clone();
            *columns = 2;
            *first_line_indent_pt = 12.5;
            *hyphenate = true;
            *padding_pt = [1.0, 2.0, 3.0, 4.0];
        }
        doc.pages[0].elements.insert(11, child_frame);

        let mut grandchild_frame = text_element(12, "Master footer", 200.0, 40.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut grandchild_frame.payload
        {
            *paragraph_style_id = Some(grandchild);
        }
        doc.master_page.elements.insert(12, grandchild_frame);

        let mut unlinked = text_element(13, "Unlinked", 200.0, 80.0);
        if let ElementPayload::TextFrame { style, .. } = &mut unlinked.payload {
            style.font_family = "Courier New".to_string();
            style.bold = true;
        }
        doc.pages[0].elements.insert(13, unlinked);
        let unlinked_before = serde_json::to_value(&doc.pages[0].elements[&13].payload).unwrap();

        // A parent definition change refreshes parent, child and grandchild linked frames.
        let new_parent_style = TextStyle {
            font_family: "Inter".to_string(),
            font_size: 21.0,
            ..Default::default()
        };
        let report = doc
            .update_text_style_definition(parent, &new_parent_style)
            .unwrap();
        assert!(report.definition_changed);
        assert_eq!(report.linked_frames, 3);
        assert_eq!(report.frames_changed, 3);
        for (page_idx, elem_id) in [(Some(0), 10u64), (Some(0), 11), (None, 12)] {
            let elem = match page_idx {
                Some(idx) => &doc.pages[idx].elements[&elem_id],
                None => &doc.master_page.elements[&elem_id],
            };
            let ElementPayload::TextFrame { style, .. } = &elem.payload else {
                panic!("expected TextFrame");
            };
            assert_eq!(style, &new_parent_style);
        }
        let ElementPayload::TextFrame {
            text,
            paragraph_style_id,
            runs: after_runs,
            columns,
            first_line_indent_pt,
            hyphenate,
            padding_pt,
            style: child_frame_style,
            ..
        } = &doc.pages[0].elements[&11].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(text, "Hello world");
        assert_eq!(*paragraph_style_id, Some(child));
        assert_eq!(after_runs, &runs);
        assert_eq!(*columns, 2);
        assert_eq!(*first_line_indent_pt, 12.5);
        assert!(*hyphenate);
        assert_eq!(*padding_pt, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(child_frame_style, &new_parent_style);
        assert_eq!(
            serde_json::to_value(&doc.pages[0].elements[&13].payload).unwrap(),
            unlinked_before,
            "unlinked frames are not touched"
        );

        // A child override survives the next parent edit while inherited fields still update.
        let mut child_override = new_parent_style.clone();
        child_override.bold = true;
        doc.update_text_style_definition(child, &child_override)
            .unwrap();
        let mut next_parent_style = new_parent_style.clone();
        next_parent_style.font_size = 24.0;
        next_parent_style.color = [5, 6, 7, 255];
        let report = doc
            .update_text_style_definition(parent, &next_parent_style)
            .unwrap();
        assert_eq!(report.linked_frames, 3);
        assert_eq!(report.frames_changed, 3);
        let mut expected_child = next_parent_style.clone();
        expected_child.bold = true;
        let ElementPayload::TextFrame {
            style: child_frame_style,
            ..
        } = &doc.pages[0].elements[&11].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(child_frame_style, &expected_child);
        let ElementPayload::TextFrame {
            style: grandchild_frame_style,
            paragraph_style_id,
            ..
        } = &doc.master_page.elements[&12].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(grandchild_frame_style, &expected_child);
        assert_eq!(*paragraph_style_id, Some(grandchild));
        let ElementPayload::TextFrame {
            style: parent_frame_style,
            ..
        } = &doc.pages[0].elements[&10].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(parent_frame_style, &next_parent_style);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_inheritance_rejects_cycles_and_switches_or_detaches_bases() {
        let mut doc = blank_doc();
        let parent1_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 20.0,
            bold: true,
            ..Default::default()
        };
        let parent2_style = TextStyle {
            font_family: "Arial".to_string(),
            font_size: 14.0,
            italic: true,
            ..Default::default()
        };
        let child_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 16.0,
            color: [1, 2, 3, 255],
            ..Default::default()
        };
        let parent1 = doc.upsert_text_style("Parent 1", &parent1_style);
        let parent2 = doc.upsert_text_style("Parent 2", &parent2_style);
        let child = doc.upsert_text_style("Child", &child_style);
        let grandchild = doc.upsert_text_style("Grandchild", &child_style);
        doc.set_text_style_based_on(child, Some(parent1)).unwrap();
        doc.set_text_style_based_on(grandchild, Some(child))
            .unwrap();
        assert_eq!(doc.text_style_by_id(child).unwrap().style, child_style);

        // Eligible parents exclude the style itself and its descendants.
        let candidates = doc.text_style_base_candidates(child);
        let candidate_ids: Vec<u64> = candidates.iter().map(|(id, _)| *id).collect();
        assert!(candidate_ids.contains(&parent1));
        assert!(candidate_ids.contains(&parent2));
        assert!(!candidate_ids.contains(&child));
        assert!(!candidate_ids.contains(&grandchild));
        assert!(doc.text_style_can_be_based_on(child, parent2));
        assert!(!doc.text_style_can_be_based_on(child, child));
        assert!(!doc.text_style_can_be_based_on(parent1, child));
        assert!(!doc.text_style_can_be_based_on(parent1, grandchild));

        let baseline = doc.content_json(&PrintSetupSettings::default());
        assert_eq!(
            doc.set_text_style_based_on(child, Some(999)),
            Err(TextStyleManagerError::BaseNotFound)
        );
        assert_eq!(
            doc.set_text_style_based_on(child, Some(child)),
            Err(TextStyleManagerError::BaseCycle)
        );
        assert_eq!(
            doc.set_text_style_based_on(child, Some(grandchild)),
            Err(TextStyleManagerError::BaseCycle)
        );
        assert_eq!(
            doc.set_text_style_based_on(parent1, Some(child)),
            Err(TextStyleManagerError::BaseCycle)
        );
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        // Switching the base preserves the effective look and derives overrides vs the new parent.
        let report = doc.set_text_style_based_on(child, Some(parent2)).unwrap();
        assert!(report.definition_changed);
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert_eq!(stored_child.based_on, Some(parent2));
        assert_eq!(stored_child.style, child_style);
        assert_eq!(
            stored_child.overrides,
            TextStyleOverrides::overrides_from(&parent2_style, &child_style)
        );
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().style,
            child_style,
            "grandchild keeps its look when the child's base changes"
        );
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().based_on,
            Some(child)
        );

        // Detaching preserves the effective look, clears override bits and leaves descendants
        // attached to this (now standalone) style.
        let report = doc.set_text_style_based_on(child, None).unwrap();
        assert!(report.definition_changed);
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert_eq!(stored_child.based_on, None);
        assert_eq!(stored_child.overrides, TextStyleOverrides::default());
        assert_eq!(stored_child.style, child_style);
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().based_on,
            Some(child)
        );
        assert_eq!(doc.text_style_by_id(grandchild).unwrap().style, child_style);
        // Re-attaching and applying the same base again is a no-op.
        doc.set_text_style_based_on(child, Some(parent1)).unwrap();
        let baseline = doc.content_json(&PrintSetupSettings::default());
        let report = doc.set_text_style_based_on(child, Some(parent1)).unwrap();
        assert!(report.is_noop());
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_inheritance_delete_and_duplicate_are_safe() {
        let mut doc = blank_doc();
        let parent_style = heading_style();
        let child_style = TextStyle {
            bold: true,
            color: [5, 6, 7, 255],
            ..parent_style.clone()
        };
        let grandchild_style = TextStyle {
            italic: true,
            ..child_style.clone()
        };
        let parent = doc.upsert_text_style("Parent", &parent_style);
        let child = doc.upsert_text_style("Child", &child_style);
        let grandchild = doc.upsert_text_style("Grandchild", &grandchild_style);
        doc.set_text_style_based_on(child, Some(parent)).unwrap();
        doc.set_text_style_based_on(grandchild, Some(child))
            .unwrap();
        assert_eq!(doc.text_style_by_id(child).unwrap().style, child_style);
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().style,
            grandchild_style
        );

        let mut parent_frame = text_element(20, "Parent", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id,
            style,
            ..
        } = &mut parent_frame.payload
        {
            *paragraph_style_id = Some(parent);
            *style = parent_style.clone();
        }
        doc.pages[0].elements.insert(20, parent_frame);
        let mut child_frame = text_element(21, "Child", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id,
            style,
            ..
        } = &mut child_frame.payload
        {
            *paragraph_style_id = Some(child);
            *style = child_style.clone();
        }
        doc.pages[0].elements.insert(21, child_frame);
        let mut grandchild_frame = text_element(22, "Grandchild", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id,
            style,
            ..
        } = &mut grandchild_frame.payload
        {
            *paragraph_style_id = Some(grandchild);
            *style = grandchild_style.clone();
        }
        doc.pages[0].elements.insert(22, grandchild_frame);

        // Deleting a parent detaches its direct children, keeps their effective style, and leaves
        // grandchildren attached to those children. Linked frames keep their look and links except
        // for frames of the deleted style, which are unlinked (existing behavior).
        assert!(doc.delete_text_style(parent));
        assert!(doc.text_style_by_id(parent).is_none());
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert_eq!(stored_child.based_on, None);
        assert_eq!(stored_child.overrides, TextStyleOverrides::default());
        assert_eq!(stored_child.style, child_style);
        let stored_grandchild = doc.text_style_by_id(grandchild).unwrap();
        assert_eq!(stored_grandchild.based_on, Some(child));
        assert_eq!(stored_grandchild.style, grandchild_style);
        let ElementPayload::TextFrame {
            paragraph_style_id,
            style,
            ..
        } = &doc.pages[0].elements[&20].payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(*paragraph_style_id, None);
        assert_eq!(style, &parent_style);
        for (elem_id, expected_link, expected_style) in [
            (21u64, Some(child), &child_style),
            (22, Some(grandchild), &grandchild_style),
        ] {
            let ElementPayload::TextFrame {
                paragraph_style_id,
                style,
                ..
            } = &doc.pages[0].elements[&elem_id].payload
            else {
                panic!("expected TextFrame");
            };
            assert_eq!(*paragraph_style_id, expected_link);
            assert_eq!(style, expected_style);
        }
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());

        // Deleting a middle style detaches its children too, without corrupting their effective
        // style or the surviving parent chain.
        let mut chain = blank_doc();
        let top = chain.upsert_text_style("Top", &parent_style);
        let middle = chain.upsert_text_style("Middle", &child_style);
        let leaf = chain.upsert_text_style("Leaf", &grandchild_style);
        chain.set_text_style_based_on(middle, Some(top)).unwrap();
        chain.set_text_style_based_on(leaf, Some(middle)).unwrap();
        assert!(chain.delete_text_style(middle));
        let stored_leaf = chain.text_style_by_id(leaf).unwrap();
        assert_eq!(stored_leaf.based_on, None);
        assert_eq!(stored_leaf.overrides, TextStyleOverrides::default());
        assert_eq!(stored_leaf.style, grandchild_style);
        assert_eq!(chain.text_style_by_id(top).unwrap().based_on, None);
        assert!(chain.validate_for_save().is_ok());

        // Duplicates are standalone copies of the resolved effective style: no based_on, no
        // overrides, no linked frames, and no cycle back to the source's chain.
        let copy_parent = doc.duplicate_text_style(child).unwrap();
        let copied = doc.text_style_by_id(copy_parent).unwrap().clone();
        assert_eq!(copied.based_on, None);
        assert_eq!(copied.overrides, TextStyleOverrides::default());
        assert_eq!(copied.style, child_style);
        assert_eq!(doc.text_style_usage(copy_parent).frames(), 0);
        // Duplicating a style that still has a based_on parent resolves only its effective style.
        let mut inherited = blank_doc();
        let base = inherited.upsert_text_style("Base", &parent_style);
        let derived = inherited.upsert_text_style("Derived", &child_style);
        inherited
            .set_text_style_based_on(derived, Some(base))
            .unwrap();
        let copy = inherited.duplicate_text_style(derived).unwrap();
        let copied = inherited.text_style_by_id(copy).unwrap();
        assert_eq!(copied.based_on, None);
        assert_eq!(copied.overrides, TextStyleOverrides::default());
        assert_eq!(copied.style, child_style);
        assert_eq!(
            inherited.text_style_by_id(derived).unwrap().based_on,
            Some(base),
            "the source keeps its inheritance"
        );
        assert!(inherited.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_inheritance_repair_clears_bad_bases_and_cycles() {
        // Missing parent: detach, clear overrides, keep the current effective snapshot.
        let mut doc = blank_doc();
        let child_style = TextStyle {
            font_size: 19.0,
            bold: true,
            ..Default::default()
        };
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Orphan".to_string(),
            style: child_style.clone(),
            based_on: Some(99),
            overrides: TextStyleOverrides {
                font_size: true,
                ..Default::default()
            },
            next_style_id: None,
        }];
        doc.repair_loaded_document().unwrap();
        let orphan = doc.text_style_by_id(1).unwrap();
        assert_eq!(orphan.based_on, None);
        assert_eq!(orphan.overrides, TextStyleOverrides::default());
        assert_eq!(orphan.style, child_style);
        assert!(doc.validate_for_save().is_ok());

        // Self reference: same treatment.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Self".to_string(),
            style: heading_style(),
            based_on: Some(1),
            overrides: TextStyleOverrides {
                bold: true,
                ..Default::default()
            },
            next_style_id: None,
        }];
        doc.repair_loaded_document().unwrap();
        let stored = doc.text_style_by_id(1).unwrap();
        assert_eq!(stored.based_on, None);
        assert_eq!(stored.overrides, TextStyleOverrides::default());
        assert_eq!(stored.style, heading_style());
        assert!(doc.validate_for_save().is_ok());

        // Two-style cycle: the highest-ID member is detached, its effective style is kept, and the
        // remaining member's effective style is re-resolved from it. Repair is idempotent.
        let style_a = TextStyle {
            font_size: 20.0,
            ..Default::default()
        };
        let style_b = TextStyle {
            font_size: 30.0,
            ..Default::default()
        };
        let mut doc = blank_doc();
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 1,
                name: "A".to_string(),
                style: style_a.clone(),
                based_on: Some(2),
                overrides: TextStyleOverrides::overrides_from(&style_b, &style_a),
                next_style_id: None,
            },
            DocumentTextStyle {
                id: 2,
                name: "B".to_string(),
                style: style_b.clone(),
                based_on: Some(1),
                overrides: TextStyleOverrides::overrides_from(&style_a, &style_b),
                next_style_id: None,
            },
        ];
        doc.repair_loaded_document().unwrap();
        let a = doc.text_style_by_id(1).unwrap().clone();
        let b = doc.text_style_by_id(2).unwrap().clone();
        assert_eq!(b.based_on, None);
        assert_eq!(b.overrides, TextStyleOverrides::default());
        assert_eq!(b.style, style_b);
        assert_eq!(a.based_on, Some(2));
        assert_eq!(a.style, style_a);
        assert!(doc.validate_for_save().is_ok());
        let normalized = serde_json::to_value(&doc.text_styles).unwrap();
        doc.repair_loaded_document().unwrap();
        assert_eq!(serde_json::to_value(&doc.text_styles).unwrap(), normalized);

        // A valid based_on with override bits and a stale effective snapshot is re-resolved.
        let parent_style = TextStyle {
            font_size: 20.0,
            bold: true,
            ..Default::default()
        };
        let mut doc = blank_doc();
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 1,
                name: "Parent".to_string(),
                style: parent_style.clone(),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 2,
                name: "Child".to_string(),
                style: TextStyle {
                    font_size: 12.0,
                    ..Default::default()
                },
                based_on: Some(1),
                overrides: TextStyleOverrides {
                    font_size: true,
                    ..Default::default()
                },
                next_style_id: None,
            },
        ];
        doc.repair_loaded_document().unwrap();
        let child = doc.text_style_by_id(2).unwrap();
        assert_eq!(
            child.style,
            TextStyle {
                font_size: 12.0,
                bold: true,
                ..Default::default()
            }
        );
        assert_eq!(child.based_on, Some(1));
        assert!(child.overrides.font_size);
        assert!(!child.overrides.bold);
        assert!(doc.validate_for_save().is_ok());

        // Standalone styles always drop stray override flags on repair.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Standalone".to_string(),
            style: parent_style.clone(),
            based_on: None,
            overrides: TextStyleOverrides {
                bold: true,
                ..Default::default()
            },
            next_style_id: None,
        }];
        doc.repair_loaded_document().unwrap();
        assert_eq!(
            doc.text_style_by_id(1).unwrap().overrides,
            TextStyleOverrides::default()
        );
        assert_eq!(doc.text_style_by_id(1).unwrap().style, parent_style);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_inheritance_validation_rejects_broken_shape() {
        let style = TextStyle::default();

        // Missing parent reference.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Child".to_string(),
            style: style.clone(),
            based_on: Some(99),
            ..Default::default()
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("based_on references missing"), "{err}");

        // Self reference.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Self".to_string(),
            style: style.clone(),
            based_on: Some(1),
            ..Default::default()
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("the style itself"), "{err}");

        // Inheritance cycle.
        let mut doc = blank_doc();
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 1,
                name: "A".to_string(),
                style: style.clone(),
                based_on: Some(2),
                ..Default::default()
            },
            DocumentTextStyle {
                id: 2,
                name: "B".to_string(),
                style: style.clone(),
                based_on: Some(1),
                ..Default::default()
            },
        ];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("cycle"), "{err}");

        // Standalone styles must not carry override flags.
        let mut doc = blank_doc();
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Standalone".to_string(),
            style: style.clone(),
            based_on: None,
            overrides: TextStyleOverrides {
                bold: true,
                ..Default::default()
            },
            next_style_id: None,
        }];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("standalone styles"), "{err}");

        // A stale effective snapshot must be repaired before saving rather than silently written.
        let mut doc = blank_doc();
        doc.text_styles = vec![
            DocumentTextStyle {
                id: 1,
                name: "Parent".to_string(),
                style: TextStyle {
                    bold: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            DocumentTextStyle {
                id: 2,
                name: "Child".to_string(),
                style: TextStyle::default(),
                based_on: Some(1),
                overrides: TextStyleOverrides::default(),
                next_style_id: None,
            },
        ];
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("does not match"), "{err}");
        doc.repair_loaded_document().unwrap();
        assert!(doc.text_style_by_id(2).unwrap().style.bold);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_inheritance_combined_base_and_style_update_refreshes_frames() {
        let mut doc = blank_doc();
        let parent1_style = TextStyle {
            font_family: "Arial".to_string(),
            font_size: 20.0,
            ..Default::default()
        };
        let parent2_style = TextStyle {
            font_family: "Verdana".to_string(),
            font_size: 22.0,
            ..Default::default()
        };
        let child_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 18.0,
            ..Default::default()
        };
        let parent1 = doc.upsert_text_style("Parent 1", &parent1_style);
        let parent2 = doc.upsert_text_style("Parent 2", &parent2_style);
        let child = doc.upsert_text_style("Child", &child_style);
        let grandchild = doc.upsert_text_style("Grandchild", &child_style);
        doc.set_text_style_based_on(child, Some(parent1)).unwrap();
        doc.set_text_style_based_on(grandchild, Some(child))
            .unwrap();

        let mut child_frame = text_element(30, "Child frame", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id,
            style,
            ..
        } = &mut child_frame.payload
        {
            *paragraph_style_id = Some(child);
            *style = child_style.clone();
        }
        doc.pages[0].elements.insert(30, child_frame);
        let mut grandchild_frame = text_element(31, "Grandchild frame", 200.0, 80.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id,
            style,
            ..
        } = &mut grandchild_frame.payload
        {
            *paragraph_style_id = Some(grandchild);
            *style = child_style.clone();
        }
        doc.pages[0].elements.insert(31, grandchild_frame);

        // The Style Manager "Apply Changes" path may change the effective style and the based-on
        // parent together; overrides are derived from the new parent and linked frames refresh in
        // the same operation.
        let desired_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 19.0,
            bold: true,
            ..Default::default()
        };
        let report = doc
            .update_text_style_definition_with_based_on(child, &desired_style, Some(parent2))
            .unwrap();
        assert!(report.definition_changed);
        assert_eq!(report.linked_frames, 2);
        assert_eq!(report.frames_changed, 2);
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert_eq!(stored_child.based_on, Some(parent2));
        assert_eq!(stored_child.style, desired_style);
        assert_eq!(
            stored_child.overrides,
            TextStyleOverrides::overrides_from(&parent2_style, &desired_style)
        );
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().style,
            desired_style
        );
        assert_eq!(
            doc.text_style_by_id(grandchild).unwrap().based_on,
            Some(child)
        );
        for elem in [&doc.pages[0].elements[&30], &doc.pages[0].elements[&31]] {
            let ElementPayload::TextFrame { style, .. } = &elem.payload else {
                panic!("expected TextFrame");
            };
            assert_eq!(style, &desired_style);
        }
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_inheritance_content_json_noops_and_upsert() {
        let settings = PrintSetupSettings::default();
        let mut doc = blank_doc();
        let parent_style = TextStyle {
            font_size: 18.0,
            ..Default::default()
        };
        let child_style = TextStyle {
            font_size: 14.0,
            ..Default::default()
        };
        let parent = doc.upsert_text_style("Parent", &parent_style);
        let child = doc.upsert_text_style("Child", &child_style);
        doc.set_text_style_based_on(child, Some(parent)).unwrap();
        assert_eq!(doc.text_style_by_id(child).unwrap().style, child_style);
        assert!(doc.text_style_by_id(child).unwrap().overrides.font_size);
        let baseline = doc.content_json(&settings);

        // Re-applying the same based_on or the same effective style is a true no-op and does not
        // change the dirty/fingerprint baseline.
        let report = doc.set_text_style_based_on(child, Some(parent)).unwrap();
        assert!(report.is_noop());
        assert_eq!(doc.content_json(&settings), baseline);
        let report = doc
            .update_text_style_definition(child, &child_style)
            .unwrap();
        assert!(report.is_noop());
        let report = doc
            .update_text_style_definition(parent, &parent_style)
            .unwrap();
        assert!(report.is_noop());
        assert_eq!(doc.content_json(&settings), baseline);

        // A parent change updates the child's effective style and its content fingerprint, even
        // though the child's override mask (font size) stays in place.
        let mut moved_parent = parent_style.clone();
        moved_parent.font_family = "Georgia".to_string();
        moved_parent.bold = true;
        let report = doc
            .update_text_style_definition(parent, &moved_parent)
            .unwrap();
        assert!(report.definition_changed);
        assert_ne!(doc.content_json(&settings), baseline);
        let stored_child = doc.text_style_by_id(child).unwrap();
        assert_eq!(stored_child.style.font_family, "Georgia");
        assert!(stored_child.style.bold);
        assert_eq!(stored_child.style.font_size, 14.0);
        assert!(stored_child.overrides.font_size);
        assert!(!stored_child.overrides.font_family);
        assert!(!stored_child.overrides.bold);
        let stored_child_style = stored_child.style.clone();

        // Changing just the inheritance metadata (same effective look) changes the baseline too.
        let other = doc.upsert_text_style("Other", &heading_style());
        let before_switch = doc.content_json(&settings);
        let report = doc.set_text_style_based_on(child, Some(other)).unwrap();
        assert!(report.definition_changed);
        assert_ne!(doc.content_json(&settings), before_switch);
        assert_eq!(
            doc.text_style_by_id(child).unwrap().style,
            stored_child_style
        );

        // upsert keeps a based-on style's metadata, re-derives overrides vs the current parent,
        // propagates to descendants, and does not fail on the parent reference.
        let mut tree = blank_doc();
        let base = tree.upsert_text_style("Base", &parent_style);
        let derived = tree.upsert_text_style("Derived", &child_style);
        let leaf = tree.upsert_text_style("Leaf", &child_style);
        tree.set_text_style_based_on(derived, Some(base)).unwrap();
        tree.set_text_style_based_on(leaf, Some(derived)).unwrap();
        let mut replacement = child_style.clone();
        replacement.italic = true;
        assert_eq!(tree.upsert_text_style("Derived", &replacement), derived);
        let stored_derived = tree.text_style_by_id(derived).unwrap();
        assert_eq!(stored_derived.based_on, Some(base));
        assert_eq!(stored_derived.style, replacement);
        assert!(stored_derived.overrides.italic);
        assert!(stored_derived.overrides.font_size);
        assert!(!stored_derived.overrides.font_family);
        assert_eq!(tree.text_style_by_id(leaf).unwrap().style, replacement);
        assert_eq!(tree.text_style_by_id(leaf).unwrap().based_on, Some(derived));
        assert!(tree.validate_for_save().is_ok());
    }

    // ------------------------------------------------------------------
    // v1.6 rich text model: character styles, inline runs, threaded flow
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn set_frame_extras(
        elem: &mut LayoutElement,
        paragraph_style_id: Option<u64>,
        runs: Vec<TextStyleRun>,
        hyphenate: bool,
        flow_prev: Option<ElementId>,
        flow_next: Option<ElementId>,
    ) {
        if let ElementPayload::TextFrame {
            paragraph_style_id: link,
            runs: target_runs,
            hyphenate: target_hyphenate,
            flow_prev: target_prev,
            flow_next: target_next,
            ..
        } = &mut elem.payload
        {
            *link = paragraph_style_id;
            *target_runs = runs;
            *target_hyphenate = hyphenate;
            *target_prev = flow_prev;
            *target_next = flow_next;
        }
    }

    fn set_frame_flow(
        elem: &mut LayoutElement,
        flow_prev: Option<ElementId>,
        flow_next: Option<ElementId>,
    ) {
        if let ElementPayload::TextFrame {
            flow_prev: target_prev,
            flow_next: target_next,
            ..
        } = &mut elem.payload
        {
            *target_prev = flow_prev;
            *target_next = flow_next;
        }
    }

    fn runs_shape(runs: &[TextStyleRun]) -> Vec<(usize, usize, u64)> {
        runs.iter()
            .map(|run| (run.start, run.end, run.style_id))
            .collect()
    }

    fn frame_runs(elem: &LayoutElement) -> &[TextStyleRun] {
        match &elem.payload {
            ElementPayload::TextFrame { runs, .. } => runs,
            _ => panic!("expected text frame"),
        }
    }

    fn flow_of(doc: &PublisherDocument, id: ElementId) -> (Option<ElementId>, Option<ElementId>) {
        match &doc.pages[0].elements[&id].payload {
            ElementPayload::TextFrame {
                flow_prev,
                flow_next,
                ..
            } => (*flow_prev, *flow_next),
            _ => panic!("expected text frame"),
        }
    }

    fn text_of(doc: &PublisherDocument, id: ElementId) -> String {
        match &doc.pages[0].elements[&id].payload {
            ElementPayload::TextFrame { text, .. } => text.clone(),
            _ => panic!("expected text frame"),
        }
    }

    fn paragraph_of(doc: &PublisherDocument, id: ElementId) -> Option<u64> {
        match &doc.pages[0].elements[&id].payload {
            ElementPayload::TextFrame {
                paragraph_style_id, ..
            } => *paragraph_style_id,
            _ => panic!("expected text frame"),
        }
    }

    fn paragraph_of_master(doc: &PublisherDocument, id: ElementId) -> Option<u64> {
        match &doc.master_page.elements[&id].payload {
            ElementPayload::TextFrame {
                paragraph_style_id, ..
            } => *paragraph_style_id,
            _ => panic!("expected text frame"),
        }
    }

    fn char_style(
        id: u64,
        name: &str,
        overrides: CharacterStyleOverrides,
    ) -> DocumentCharacterStyle {
        DocumentCharacterStyle {
            id,
            name: name.to_string(),
            overrides,
        }
    }

    /// Keep `next_element_id` ahead of manually inserted test elements so save validation passes.
    fn sync_next_element_id(doc: &mut PublisherDocument) {
        let max = doc
            .pages
            .iter()
            .chain(std::iter::once(&doc.master_page))
            .flat_map(|page| page.elements.keys().copied())
            .max()
            .unwrap_or(0);
        doc.next_element_id = doc.next_element_id.max(max.saturating_add(1));
    }

    #[test]
    fn v16_legacy_documents_load_without_new_text_fields() {
        // Strip every v1.6 field from a serialized v1.5-style document.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "legacy text", 200.0, 80.0));
        doc.text_styles = vec![DocumentTextStyle {
            id: 1,
            name: "Body".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        }];
        let mut value = serde_json::to_value(&doc).unwrap();
        value.as_object_mut().unwrap().remove("character_styles");
        let elements = value["pages"][0]["elements"].as_object_mut().unwrap();
        for (_, elem) in elements.iter_mut() {
            if let Some(payload) = elem.get_mut("payload").and_then(|p| p.get_mut("TextFrame")) {
                let obj = payload.as_object_mut().unwrap();
                for key in [
                    "paragraph_style_id",
                    "runs",
                    "hyphenate",
                    "flow_prev",
                    "flow_next",
                ] {
                    obj.remove(key);
                }
            }
        }
        let mut loaded: PublisherDocument = serde_json::from_value(value).unwrap();
        assert!(loaded.character_styles.is_empty());
        match &loaded.pages[0].elements[&1].payload {
            ElementPayload::TextFrame {
                text,
                paragraph_style_id,
                runs,
                hyphenate,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(text, "legacy text");
                assert!(paragraph_style_id.is_none());
                assert!(runs.is_empty());
                assert!(!*hyphenate);
                assert!(flow_prev.is_none());
                assert!(flow_next.is_none());
            }
            _ => panic!("expected text frame"),
        }
        loaded.repair_loaded_document().unwrap();
        assert!(loaded.validate_for_save().is_ok());
        // The v1.5 paragraph style is intact and a document that adds the link stays valid.
        assert_eq!(loaded.text_styles.len(), 1);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut loaded.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *paragraph_style_id = Some(1);
        }
        assert!(loaded.validate_for_save().is_ok());

        // Older v1.5 files with `text_styles` but no character styles keep loading unchanged.
        let legacy_v15 = serde_json::json!({
            "text_styles": [{"id": 3, "name": "Heading", "style": {"font_size": 20.0}}],
            "pages": [{"id": 1, "name": "Page 1", "elements": {"1": {
                "id": 1, "name": "Text 1", "x": 0.0, "y": 0.0, "width": 100.0, "height": 50.0,
                "payload": {"TextFrame": {"text": "Hello", "style": {"font_size": 20.0}}}
            }}}],
            "master_page": {"id": 0, "name": "Master", "elements": {}}
        });
        let mut loaded: PublisherDocument = serde_json::from_value(legacy_v15).unwrap();
        assert_eq!(loaded.text_styles.len(), 1);
        assert!(loaded.character_styles.is_empty());
        loaded.repair_loaded_document().unwrap();
        assert!(loaded.validate_for_save().is_ok());
        assert_eq!(loaded.next_character_style_id(), 1);
        assert_eq!(loaded.next_text_style_id(), 4);
    }

    #[test]
    fn v16_roundtrip_and_content_json_include_text_story_fields() {
        let mut doc = blank_doc();
        let paragraph_id = doc.upsert_text_style("Body", &heading_style());
        let strong_id = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                font_family: Some("Georgia".to_string()),
                font_size: Some(18.0),
                color: Some([200, 10, 10, 255]),
                bold: Some(true),
                underline: Some(true),
                ..Default::default()
            },
        );
        assert_eq!((paragraph_id, strong_id), (1, 1));
        let mut head = text_element(1, "Hello world", 200.0, 80.0);
        set_frame_extras(
            &mut head,
            Some(paragraph_id),
            vec![TextStyleRun {
                start: 0,
                end: 5,
                style_id: strong_id,
            }],
            true,
            None,
            Some(2),
        );
        doc.pages[0].elements.insert(1, head);
        let mut cont = text_element(2, "", 150.0, 60.0);
        set_frame_extras(
            &mut cont,
            Some(paragraph_id),
            Vec::new(),
            true,
            Some(1),
            Some(3),
        );
        doc.pages[0].elements.insert(2, cont);
        let mut tail = text_element(3, "", 180.0, 50.0);
        set_frame_extras(&mut tail, None, Vec::new(), true, Some(2), None);
        doc.pages[0].elements.insert(3, tail);
        // Master-page chain (same rules, separate container).
        let mut master_head = text_element(10, "Master story", 200.0, 60.0);
        set_frame_extras(
            &mut master_head,
            None,
            vec![TextStyleRun {
                start: 0,
                end: 6,
                style_id: strong_id,
            }],
            false,
            None,
            Some(11),
        );
        doc.master_page.elements.insert(10, master_head);
        let mut master_cont = text_element(11, "", 200.0, 60.0);
        set_frame_extras(&mut master_cont, None, Vec::new(), false, Some(10), None);
        doc.master_page.elements.insert(11, master_cont);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());

        // Round-trip through serde preserves every new field.
        let json = serde_json::to_string(&doc).unwrap();
        let mut loaded: PublisherDocument = serde_json::from_str(&json).unwrap();
        loaded.repair_loaded_document().unwrap();
        assert!(loaded.validate_for_save().is_ok());
        let original = serde_json::to_value(&doc).unwrap();
        let roundtripped = serde_json::to_value(&loaded).unwrap();
        for key in ["text_styles", "character_styles", "pages", "master_page"] {
            assert_eq!(
                roundtripped[key], original[key],
                "round-trip mismatch for {key}"
            );
        }
        assert_eq!(loaded.character_styles[0].name, "Strong");
        assert_eq!(
            loaded.character_styles[0].overrides.font_family.as_deref(),
            Some("Georgia")
        );

        // content_json includes character_styles and every new TextFrame field.
        let settings = PrintSetupSettings::default();
        let baseline = doc.content_json(&settings);
        let value: serde_json::Value = serde_json::from_str(&baseline).unwrap();
        assert_eq!(value["character_styles"][0]["name"], "Strong");
        assert_eq!(value["character_styles"][0]["overrides"]["bold"], true);
        let head_payload = &value["pages"][0]["elements"]["1"]["payload"]["TextFrame"];
        assert_eq!(
            head_payload["paragraph_style_id"],
            serde_json::json!(paragraph_id)
        );
        assert_eq!(
            head_payload["runs"],
            serde_json::json!([{ "start": 0, "end": 5, "style_id": strong_id }])
        );
        assert_eq!(head_payload["hyphenate"], true);
        assert_eq!(head_payload["flow_next"], 2);
        assert!(head_payload["flow_prev"].is_null());
        let master_payload = &value["master_page"]["elements"]["10"]["payload"]["TextFrame"];
        assert_eq!(master_payload["flow_next"], 11);
        assert_eq!(
            master_payload["runs"],
            serde_json::json!([{ "start": 0, "end": 6, "style_id": strong_id }])
        );

        // Each new content field dirties the baseline.
        let mut variants: Vec<(String, PublisherDocument)> = Vec::new();
        let mut changed = doc.clone();
        if let ElementPayload::TextFrame { runs, .. } =
            &mut changed.pages[0].elements.get_mut(&1).unwrap().payload
        {
            runs[0].end = 4;
        }
        variants.push(("runs".to_string(), changed));
        let mut changed = doc.clone();
        if let ElementPayload::TextFrame { hyphenate, .. } =
            &mut changed.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *hyphenate = false;
        }
        variants.push(("hyphenate".to_string(), changed));
        let mut changed = doc.clone();
        if let ElementPayload::TextFrame { flow_next, .. } =
            &mut changed.pages[0].elements.get_mut(&2).unwrap().payload
        {
            *flow_next = None;
        }
        variants.push(("flow".to_string(), changed));
        let mut changed = doc.clone();
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut changed.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *paragraph_style_id = None;
        }
        variants.push(("paragraph link".to_string(), changed));
        let mut changed = doc.clone();
        changed.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                bold: Some(false),
                ..Default::default()
            },
        );
        variants.push(("character style update".to_string(), changed));
        let mut changed = doc.clone();
        changed.upsert_character_style("New", &CharacterStyleOverrides::default());
        variants.push(("character style add".to_string(), changed));
        for (label, variant) in variants {
            assert_ne!(
                variant.content_json(&settings),
                baseline,
                "{label} must dirty the content baseline"
            );
        }
    }

    #[test]
    fn v16_character_style_helpers_upsert_update_delete_and_limits() {
        let mut doc = blank_doc();
        assert!(doc.character_styles.is_empty());
        assert_eq!(doc.next_character_style_id(), 1);
        assert!(doc.character_style_by_id(1).is_none());
        assert!(!doc.delete_character_style(1));
        assert_eq!(DocumentCharacterStyle::default().name, "Character Style");
        assert_eq!(DocumentCharacterStyle::default().id, 0);
        assert_eq!(
            CharacterStyleOverrides::default(),
            CharacterStyleOverrides::default()
        );

        let first = doc.upsert_character_style(
            "  Strong  ",
            &CharacterStyleOverrides {
                font_family: Some("  Georgia  ".to_string()),
                font_size: Some(99_999.0),
                color: Some([200, 10, 10, 255]),
                bold: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(first, 1);
        let stored = doc.character_style_by_id(1).unwrap();
        assert_eq!(stored.name, "Strong");
        assert_eq!(stored.overrides.font_family.as_deref(), Some("Georgia"));
        assert_eq!(stored.overrides.font_size, Some(MAX_FONT_SIZE_PT));
        assert_eq!(stored.overrides.color, Some([200, 10, 10, 255]));
        assert_eq!(stored.overrides.bold, Some(true));
        assert_eq!(stored.overrides.italic, None);
        assert_eq!(doc.next_character_style_id(), 2);

        // Same name (after trimming) updates in place; out-of-range/blank values are sanitized.
        let updated = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                font_family: Some("   ".to_string()),
                font_size: Some(0.0),
                italic: Some(true),
                bold: Some(false),
                ..Default::default()
            },
        );
        assert_eq!(updated, 1);
        assert_eq!(doc.character_styles.len(), 1);
        let stored = doc.character_style_by_id(1).unwrap();
        assert_eq!(stored.name, "Strong");
        assert_eq!(stored.overrides.font_family, None);
        assert_eq!(stored.overrides.font_size, Some(MIN_FONT_SIZE_PT));
        assert_eq!(stored.overrides.bold, Some(false));
        assert_eq!(stored.overrides.italic, Some(true));
        assert_eq!(stored.overrides.color, None);
        assert_eq!(doc.next_character_style_id(), 2);

        // Non-finite override size is dropped (inherit base) and stored docs stay valid.
        let second = doc.upsert_character_style(
            "Emphasis",
            &CharacterStyleOverrides {
                font_size: Some(f32::NAN),
                underline: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(second, 2);
        assert_eq!(
            doc.character_style_by_id(2).unwrap().overrides.font_size,
            None
        );
        assert_eq!(
            doc.character_style_by_id(2).unwrap().overrides.underline,
            Some(true)
        );

        // Blank names fall back to "Character Style {id}"; long names are capped and update in place.
        let blank_named = doc.upsert_character_style("  \t ", &CharacterStyleOverrides::default());
        assert_eq!(blank_named, 3);
        assert_eq!(
            doc.character_style_by_id(3).unwrap().name,
            "Character Style 3"
        );
        let long_name = "C".repeat(MAX_TEXT_STYLE_NAME_CHARS + 40);
        let long_id = doc.upsert_character_style(&long_name, &CharacterStyleOverrides::default());
        assert_eq!(long_id, 4);
        assert_eq!(
            doc.character_style_by_id(4).unwrap().name.chars().count(),
            MAX_TEXT_STYLE_NAME_CHARS
        );
        assert_eq!(
            doc.upsert_character_style(
                &long_name,
                &CharacterStyleOverrides {
                    italic: Some(true),
                    ..Default::default()
                }
            ),
            4
        );
        assert_eq!(doc.character_styles.len(), 4);
        assert!(doc.validate_for_save().is_ok());

        // Deleting a character style strips its ranges from frames and leaves other runs intact.
        let mut frame = text_element(1, "Hello strong world", 300.0, 80.0);
        set_frame_extras(
            &mut frame,
            None,
            vec![
                TextStyleRun {
                    start: 0,
                    end: 5,
                    style_id: 2,
                },
                TextStyleRun {
                    start: 6,
                    end: 12,
                    style_id: 3,
                },
                TextStyleRun {
                    start: 13,
                    end: 18,
                    style_id: 2,
                },
            ],
            false,
            None,
            None,
        );
        doc.pages[0].elements.insert(1, frame);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
        assert!(doc.delete_character_style(2));
        assert!(!doc.delete_character_style(2));
        assert!(doc.character_style_by_id(2).is_none());
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&1])),
            vec![(6, 12, 3)]
        );
        assert_eq!(text_of(&doc, 1), "Hello strong world");
        assert!(doc.validate_for_save().is_ok());
        assert_eq!(doc.next_character_style_id(), 5, "IDs are not reused");
        let recreated = doc.upsert_character_style("Emphasis", &CharacterStyleOverrides::default());
        assert_eq!(recreated, 5);

        // Cap at MAX_CHARACTER_STYLES; existing names can still be updated at the cap.
        let mut doc = blank_doc();
        for index in 0..MAX_CHARACTER_STYLES {
            let id = doc.upsert_character_style(
                &format!("Style {index}"),
                &CharacterStyleOverrides::default(),
            );
            assert_eq!(id, index as u64 + 1);
        }
        assert_eq!(doc.character_styles.len(), MAX_CHARACTER_STYLES);
        assert_eq!(
            doc.upsert_character_style("One Too Many", &CharacterStyleOverrides::default()),
            0
        );
        assert_eq!(doc.character_styles.len(), MAX_CHARACTER_STYLES);
        let updated = doc.upsert_character_style(
            "Style 0",
            &CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(updated, 1);
        assert_eq!(
            doc.character_style_by_id(1).unwrap().overrides.bold,
            Some(true)
        );
        assert_eq!(
            doc.next_character_style_id(),
            MAX_CHARACTER_STYLES as u64 + 1
        );
        assert!(doc.validate_for_save().is_ok());

        // Exhausted ID space: next_character_style_id saturates, new allocations are refused, but
        // updating an existing same-name style still works.
        let mut doc = blank_doc();
        doc.character_styles.push(DocumentCharacterStyle {
            id: u64::MAX - 1,
            name: "Last".to_string(),
            overrides: CharacterStyleOverrides::default(),
        });
        assert_eq!(doc.next_character_style_id(), u64::MAX);
        assert_eq!(
            doc.upsert_character_style("Overflow", &CharacterStyleOverrides::default()),
            0
        );
        assert_eq!(doc.character_styles.len(), 1);
        assert_eq!(
            doc.upsert_character_style(
                "Last",
                &CharacterStyleOverrides {
                    italic: Some(true),
                    ..Default::default()
                }
            ),
            u64::MAX - 1
        );
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn character_style_manager_rename_rules_preserve_id_and_runs() {
        let mut doc = blank_doc();
        let strong = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        );
        let emphasis = doc.upsert_character_style("Emphasis", &CharacterStyleOverrides::default());
        assert_eq!((strong, emphasis), (1, 2));
        let mut frame = text_element(1, "Hello world", 200.0, 80.0);
        set_frame_extras(
            &mut frame,
            None,
            vec![TextStyleRun {
                start: 0,
                end: 5,
                style_id: strong,
            }],
            false,
            None,
            None,
        );
        doc.pages[0].elements.insert(1, frame);
        sync_next_element_id(&mut doc);
        let runs_before = runs_shape(frame_runs(&doc.pages[0].elements[&1]));

        // Trimmed name, id/overrides/runs preserved, other styles untouched.
        assert_eq!(
            doc.rename_character_style(strong, "  Strongest  "),
            Ok("Strongest".to_string())
        );
        let stored = doc.character_style_by_id(strong).unwrap();
        assert_eq!(stored.name, "Strongest");
        assert_eq!(stored.overrides.bold, Some(true));
        assert_eq!(
            doc.character_style_by_id(emphasis).unwrap().name,
            "Emphasis"
        );
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&1])),
            runs_before
        );
        assert!(doc.validate_for_save().is_ok());

        // Renaming to the same normalized name is a no-op that changes nothing.
        let snapshot = serde_json::to_string(&doc).unwrap();
        assert_eq!(
            doc.rename_character_style(strong, " Strongest "),
            Ok("Strongest".to_string())
        );
        assert_eq!(serde_json::to_string(&doc).unwrap(), snapshot);

        // Blank, taken (after trimming), and missing ids are refused without touching the document.
        assert_eq!(
            doc.rename_character_style(strong, " \t "),
            Err(CharacterStyleManagerError::EmptyName)
        );
        assert_eq!(
            doc.rename_character_style(strong, " Emphasis "),
            Err(CharacterStyleManagerError::NameTaken)
        );
        assert_eq!(
            doc.rename_character_style(999, "Other"),
            Err(CharacterStyleManagerError::NotFound)
        );
        assert_eq!(serde_json::to_string(&doc).unwrap(), snapshot);

        // Names share the paragraph-style cap/trim rules, but uniqueness is per character style:
        // a paragraph style with the same name does not block the rename.
        assert!(doc.upsert_text_style("Body", &TextStyle::default()) > 0);
        assert_eq!(
            doc.rename_character_style(emphasis, "Body"),
            Ok("Body".to_string())
        );
        assert_eq!(
            doc.rename_character_style(emphasis, "  Body  "),
            Ok("Body".to_string())
        );
        let long_name = "C".repeat(MAX_TEXT_STYLE_NAME_CHARS + 40);
        let applied = doc.rename_character_style(emphasis, &long_name).unwrap();
        assert_eq!(applied.chars().count(), MAX_TEXT_STYLE_NAME_CHARS);
        assert_eq!(doc.character_style_by_id(emphasis).unwrap().name, applied);
        // A second style cannot reuse the capped name.
        assert_eq!(
            doc.rename_character_style(strong, &long_name),
            Err(CharacterStyleManagerError::NameTaken)
        );
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn character_style_manager_override_update_keeps_other_fields_and_clears_to_inherit() {
        let mut doc = blank_doc();
        let id = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                font_family: Some("Georgia".to_string()),
                font_size: Some(14.0),
                font_scale: None,
                tracking_pt: None,
                word_spacing_pt: None,
                baseline_shift_pt: None,
                color: Some([10, 20, 30, 255]),
                bold: Some(true),
                italic: Some(true),
                underline: Some(true),
                strikethrough: Some(true),
            },
        );
        let mut frame = text_element(1, "Hello", 200.0, 80.0);
        set_frame_extras(
            &mut frame,
            None,
            vec![TextStyleRun {
                start: 0,
                end: 5,
                style_id: id,
            }],
            false,
            None,
            None,
        );
        doc.pages[0].elements.insert(1, frame);
        sync_next_element_id(&mut doc);

        // Edit one field on a copy of the stored set: unedited fields keep their stored values.
        let mut edited = doc.character_style_by_id(id).unwrap().overrides.clone();
        edited.bold = Some(false);
        assert_eq!(doc.update_character_style_overrides(id, &edited), Ok(true));
        let stored = doc.character_style_by_id(id).unwrap().overrides.clone();
        assert_eq!(stored.bold, Some(false));
        assert_eq!(stored.font_family.as_deref(), Some("Georgia"));
        assert_eq!(stored.font_size, Some(14.0));
        assert_eq!(stored.color, Some([10, 20, 30, 255]));
        assert_eq!(stored.italic, Some(true));
        assert_eq!(stored.underline, Some(true));
        assert_eq!(stored.strikethrough, Some(true));
        // Runs still reference the same id; resolving them reflects the edited definition.
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&1])),
            vec![(0, 5, id)]
        );
        let resolved = resolve_text_runs(
            "Hello",
            &TextStyle::default(),
            frame_runs(&doc.pages[0].elements[&1]),
            &doc.character_styles,
        );
        assert_eq!(resolved.len(), 1);
        assert!(!resolved[0].2.bold);
        assert!(resolved[0].2.italic);
        assert_eq!(resolved[0].2.font_family, "Georgia");
        assert!(doc.validate_for_save().is_ok());

        // Identical overrides are a no-op.
        let snapshot = serde_json::to_string(&doc).unwrap();
        assert_eq!(doc.update_character_style_overrides(id, &stored), Ok(false));
        assert_eq!(serde_json::to_string(&doc).unwrap(), snapshot);

        // Each override can be cleared back to Inherit (None) while the other fields stay intact.
        let mut current = stored;
        current.font_family = None;
        assert_eq!(doc.update_character_style_overrides(id, &current), Ok(true));
        assert_eq!(
            doc.character_style_by_id(id).unwrap().overrides.font_family,
            None
        );
        assert_eq!(
            doc.character_style_by_id(id)
                .unwrap()
                .overrides
                .strikethrough,
            Some(true)
        );
        current.italic = None;
        assert_eq!(doc.update_character_style_overrides(id, &current), Ok(true));
        let stored = doc.character_style_by_id(id).unwrap().overrides.clone();
        assert_eq!(stored.italic, None);
        assert_eq!(stored.strikethrough, Some(true));
        // Clearing everything stores the default (all-inherit) set; repeating it is a no-op.
        assert_eq!(
            doc.update_character_style_overrides(id, &CharacterStyleOverrides::default()),
            Ok(true)
        );
        assert_eq!(
            doc.character_style_by_id(id).unwrap().overrides,
            CharacterStyleOverrides::default()
        );
        assert_eq!(
            doc.update_character_style_overrides(id, &CharacterStyleOverrides::default()),
            Ok(false)
        );

        // Values are sanitized like every other character-style entry point.
        let sanitized = CharacterStyleOverrides {
            font_family: Some("   ".to_string()),
            font_size: Some(f32::NAN),
            font_scale: None,
            tracking_pt: None,
            word_spacing_pt: None,
            baseline_shift_pt: None,
            color: Some([1, 2, 3, 255]),
            bold: Some(true),
            italic: None,
            underline: None,
            strikethrough: None,
        };
        assert_eq!(
            doc.update_character_style_overrides(id, &sanitized),
            Ok(true)
        );
        let stored = doc.character_style_by_id(id).unwrap().overrides.clone();
        assert_eq!(stored.font_family, None);
        assert_eq!(stored.font_size, None);
        assert_eq!(stored.color, Some([1, 2, 3, 255]));
        assert_eq!(stored.bold, Some(true));
        assert!(doc.validate_for_save().is_ok());

        // The updated definition and its runs round-trip without any .oxpub shape change.
        let json = serde_json::to_string(&doc).unwrap();
        let mut reloaded: PublisherDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(
            reloaded.character_style_by_id(id).unwrap().overrides,
            stored
        );
        assert_eq!(
            runs_shape(frame_runs(&reloaded.pages[0].elements[&1])),
            vec![(0, 5, id)]
        );
        reloaded.repair_loaded_document().unwrap();
        assert!(reloaded.validate_for_save().is_ok());

        // Unknown ids are refused and leave the document untouched.
        let snapshot = serde_json::to_string(&doc).unwrap();
        assert_eq!(
            doc.update_character_style_overrides(999, &CharacterStyleOverrides::default()),
            Err(CharacterStyleManagerError::NotFound)
        );
        assert_eq!(serde_json::to_string(&doc).unwrap(), snapshot);
    }

    #[test]
    fn character_style_manager_duplicate_names_cap_and_id_exhaustion() {
        let mut doc = blank_doc();
        let strong = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                bold: Some(true),
                color: Some([1, 2, 3, 255]),
                ..Default::default()
            },
        );
        let mut frame = text_element(1, "Hello", 200.0, 80.0);
        set_frame_extras(
            &mut frame,
            None,
            vec![TextStyleRun {
                start: 0,
                end: 5,
                style_id: strong,
            }],
            false,
            None,
            None,
        );
        doc.pages[0].elements.insert(1, frame);
        sync_next_element_id(&mut doc);

        let copy = doc
            .duplicate_character_style(strong)
            .expect("copy succeeds");
        assert_eq!(copy, 2);
        let copy_style = doc.character_style_by_id(copy).unwrap();
        assert_eq!(copy_style.name, "Copy of Strong");
        assert_eq!(
            copy_style.overrides,
            doc.character_style_by_id(strong).unwrap().overrides
        );
        // The duplicate starts unused and existing runs stay on the source style (no relink).
        assert_eq!(
            doc.character_style_usage(copy),
            CharacterStyleUsage::default()
        );
        assert_eq!(doc.character_style_usage(strong).runs, 1);
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&1])),
            vec![(0, 5, strong)]
        );

        // Repeating a duplicate picks unique "(n)" names; copying a copy keeps its own name.
        let copy_of_copy = doc.duplicate_character_style(copy).expect("copy of copy");
        assert_eq!(copy_of_copy, 3);
        assert_eq!(
            doc.character_style_by_id(copy_of_copy).unwrap().name,
            "Copy of Copy of Strong"
        );
        let second_copy = doc.duplicate_character_style(strong).expect("second copy");
        assert_eq!(second_copy, 4);
        assert_eq!(
            doc.character_style_by_id(second_copy).unwrap().name,
            "Copy of Strong (2)"
        );
        assert!(doc.validate_for_save().is_ok());

        // Long source names stay within the shared char cap and remain unique.
        let long_name = "L".repeat(MAX_TEXT_STYLE_NAME_CHARS);
        let long_id = doc.upsert_character_style(&long_name, &CharacterStyleOverrides::default());
        let long_copy = doc.duplicate_character_style(long_id).unwrap();
        let long_copy_name = doc.character_style_by_id(long_copy).unwrap().name.clone();
        assert!(long_copy_name.chars().count() <= MAX_TEXT_STYLE_NAME_CHARS);
        let second_long_copy = doc.duplicate_character_style(long_id).unwrap();
        let second_long_name = doc
            .character_style_by_id(second_long_copy)
            .unwrap()
            .name
            .clone();
        assert_ne!(long_copy_name, second_long_name);
        assert!(second_long_name.chars().count() <= MAX_TEXT_STYLE_NAME_CHARS);
        assert!(doc.validate_for_save().is_ok());

        // Missing source and the 64-style cap are refused without changing the document.
        let snapshot = serde_json::to_string(&doc).unwrap();
        assert_eq!(
            doc.duplicate_character_style(999),
            Err(CharacterStyleManagerError::NotFound)
        );
        assert_eq!(serde_json::to_string(&doc).unwrap(), snapshot);

        let mut full = blank_doc();
        for index in 0..MAX_CHARACTER_STYLES {
            full.upsert_character_style(
                &format!("Style {index}"),
                &CharacterStyleOverrides::default(),
            );
        }
        let before_full = serde_json::to_string(&full).unwrap();
        assert_eq!(full.character_styles.len(), MAX_CHARACTER_STYLES);
        assert_eq!(
            full.duplicate_character_style(1),
            Err(CharacterStyleManagerError::StyleLimitReached)
        );
        assert_eq!(serde_json::to_string(&full).unwrap(), before_full);
        // Renaming still works at the cap because it does not add a style.
        assert_eq!(
            full.rename_character_style(1, "Renamed"),
            Ok("Renamed".to_string())
        );
        assert!(full.validate_for_save().is_ok());

        // Exhausted ID space refuses the duplicate without changing anything.
        let mut exhausted = blank_doc();
        exhausted.character_styles.push(char_style(
            u64::MAX - 1,
            "Last",
            CharacterStyleOverrides::default(),
        ));
        let before_exhausted = serde_json::to_string(&exhausted).unwrap();
        assert_eq!(
            exhausted.duplicate_character_style(u64::MAX - 1),
            Err(CharacterStyleManagerError::IdSpaceExhausted)
        );
        assert_eq!(serde_json::to_string(&exhausted).unwrap(), before_exhausted);
        assert_eq!(exhausted.character_styles.len(), 1);
    }

    #[test]
    fn character_style_manager_usage_counts_valid_runs_frames_pages_master_and_delete() {
        let mut doc = blank_doc();
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let strong = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        );
        let emphasis = doc.upsert_character_style(
            "Emphasis",
            &CharacterStyleOverrides {
                italic: Some(true),
                ..Default::default()
            },
        );
        assert_eq!((strong, emphasis), (1, 2));
        let mut add_frame =
            |page_idx: Option<usize>, elem_id: u64, text: &str, runs: Vec<TextStyleRun>| {
                let mut elem = text_element(elem_id, text, 200.0, 80.0);
                set_frame_extras(&mut elem, None, runs, false, None, None);
                match page_idx {
                    Some(idx) => {
                        doc.pages[idx].elements.insert(elem_id, elem);
                    }
                    None => {
                        doc.master_page.elements.insert(elem_id, elem);
                    }
                }
            };
        // Page 1: page 2 and master each use the styles in valid runs.
        add_frame(
            Some(0),
            1,
            "Hello world",
            vec![
                TextStyleRun {
                    start: 0,
                    end: 5,
                    style_id: strong,
                },
                TextStyleRun {
                    start: 6,
                    end: 11,
                    style_id: emphasis,
                },
            ],
        );
        add_frame(
            Some(0),
            2,
            "abc",
            vec![TextStyleRun {
                start: 0,
                end: 3,
                style_id: strong,
            }],
        );
        add_frame(
            Some(0),
            3,
            "one two three",
            vec![
                TextStyleRun {
                    start: 0,
                    end: 3,
                    style_id: emphasis,
                },
                TextStyleRun {
                    start: 4,
                    end: 7,
                    style_id: emphasis,
                },
            ],
        );
        // Invalid runs (id 0, unknown style, empty range, fully out-of-range range) are dropped; a
        // partially out-of-range run is clipped to the text and counts at that valid range.
        add_frame(
            Some(0),
            4,
            "xyz",
            vec![
                TextStyleRun {
                    start: 0,
                    end: 3,
                    style_id: 0,
                },
                TextStyleRun {
                    start: 0,
                    end: 3,
                    style_id: 999,
                },
                TextStyleRun {
                    start: 1,
                    end: 1,
                    style_id: strong,
                },
                TextStyleRun {
                    start: 50,
                    end: 60,
                    style_id: strong,
                },
                TextStyleRun {
                    start: 2,
                    end: 99,
                    style_id: emphasis,
                },
            ],
        );
        add_frame(
            Some(1),
            5,
            "Page two",
            vec![
                TextStyleRun {
                    start: 0,
                    end: 4,
                    style_id: strong,
                },
                TextStyleRun {
                    start: 5,
                    end: 8,
                    style_id: emphasis,
                },
            ],
        );
        add_frame(
            None,
            6,
            "Master",
            vec![TextStyleRun {
                start: 0,
                end: 6,
                style_id: strong,
            }],
        );
        add_frame(
            None,
            7,
            "Master",
            vec![TextStyleRun {
                start: 0,
                end: 6,
                style_id: 999,
            }],
        );
        sync_next_element_id(&mut doc);

        let strong_usage = doc.character_style_usage(strong);
        // Page1 frame1, page1 frame2, page2 frame5, master frame6.
        assert_eq!(strong_usage.runs, 4);
        assert_eq!(strong_usage.page_frames, 3);
        assert_eq!(strong_usage.master_frames, 1);
        assert_eq!(strong_usage.pages, 2);
        assert_eq!(strong_usage.frames(), 4);
        assert!(strong_usage.is_used());
        let emphasis_usage = doc.character_style_usage(emphasis);
        // Page1 frame1, two on frame3, clipped one on frame4, page2 frame5.
        assert_eq!(emphasis_usage.runs, 5);
        assert_eq!(emphasis_usage.page_frames, 4);
        assert_eq!(emphasis_usage.master_frames, 0);
        assert_eq!(emphasis_usage.pages, 2);
        assert_eq!(
            doc.character_style_usage(999),
            CharacterStyleUsage::default()
        );
        let usages = doc.character_style_usages();
        assert_eq!(usages.len(), 2);
        assert_eq!(usages.get(&strong).copied(), Some(strong_usage));
        assert_eq!(usages.get(&emphasis).copied(), Some(emphasis_usage));

        // Delete strips only Strong runs; Emphasis runs and usage stay intact.
        assert!(doc.delete_character_style(strong));
        assert!(doc.character_style_by_id(strong).is_none());
        assert_eq!(
            doc.character_style_usage(strong),
            CharacterStyleUsage::default()
        );
        let usages_after = doc.character_style_usages();
        assert_eq!(usages_after.len(), 1);
        assert_eq!(usages_after.get(&emphasis).copied(), Some(emphasis_usage));
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&1])),
            vec![(6, 11, emphasis)]
        );
        assert!(frame_runs(&doc.pages[0].elements[&2]).is_empty());
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&3])),
            vec![(0, 3, emphasis), (4, 7, emphasis)]
        );
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&4])),
            vec![(0, 2, 999), (2, 3, emphasis)]
        );
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[1].elements[&5])),
            vec![(5, 8, emphasis)]
        );
        assert!(frame_runs(&doc.master_page.elements[&6]).is_empty());
        assert_eq!(
            runs_shape(frame_runs(&doc.master_page.elements[&7])),
            vec![(0, 6, 999)]
        );
        // Deleting Strong does not validate other style ids; a document repair drops the malformed
        // unknown-style runs before saving while keeping the valid Emphasis run.
        doc.repair_loaded_document().unwrap();
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&4])),
            vec![(2, 3, emphasis)]
        );
        assert!(frame_runs(&doc.master_page.elements[&7]).is_empty());
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn character_style_manager_error_messages_are_specific() {
        assert_eq!(
            CharacterStyleManagerError::NotFound.message(),
            "Character style not found."
        );
        assert_eq!(
            CharacterStyleManagerError::EmptyName.message(),
            "Enter a character style name."
        );
        assert_eq!(
            CharacterStyleManagerError::NameTaken.message(),
            "A character style with that name already exists."
        );
        assert_eq!(
            CharacterStyleManagerError::StyleLimitReached.message(),
            format!(
                "Character style limit reached ({} styles).",
                MAX_CHARACTER_STYLES
            )
        );
        assert_eq!(
            CharacterStyleManagerError::IdSpaceExhausted.to_string(),
            "No free character style ID is available."
        );
    }

    #[test]
    fn v16_character_style_repair_and_validation() {
        let mut doc = blank_doc();
        doc.character_styles = vec![
            char_style(
                5,
                "  Strong  ",
                CharacterStyleOverrides {
                    font_family: Some("  ".to_string()),
                    font_size: Some(0.0),
                    bold: Some(true),
                    ..Default::default()
                },
            ),
            char_style(5, "Dup", CharacterStyleOverrides::default()),
            char_style(0, " \t ", CharacterStyleOverrides::default()),
            char_style(
                7,
                "",
                CharacterStyleOverrides {
                    font_size: Some(99_999.0),
                    italic: Some(true),
                    ..Default::default()
                },
            ),
            char_style(7, "  Em  ", CharacterStyleOverrides::default()),
        ];
        doc.repair_loaded_document().unwrap();
        let ids: Vec<u64> = doc.character_styles.iter().map(|style| style.id).collect();
        assert_eq!(ids, vec![5, 8, 9, 7, 10]);
        let names: Vec<&str> = doc
            .character_styles
            .iter()
            .map(|style| style.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "Strong",
                "Dup",
                "Character Style 9",
                "Character Style 7",
                "Em"
            ]
        );
        let first = &doc.character_styles[0].overrides;
        assert_eq!(first.font_family, None);
        assert_eq!(first.font_size, Some(MIN_FONT_SIZE_PT));
        assert_eq!(first.bold, Some(true));
        let fourth = &doc.character_styles[3].overrides;
        assert_eq!(fourth.font_size, Some(MAX_FONT_SIZE_PT));
        assert_eq!(fourth.italic, Some(true));
        assert_eq!(doc.next_character_style_id(), 11);
        assert!(doc.validate_for_save().is_ok());

        // Repair is idempotent.
        let normalized = serde_json::to_value(&doc.character_styles).unwrap();
        doc.repair_loaded_document().unwrap();
        assert_eq!(
            serde_json::to_value(&doc.character_styles).unwrap(),
            normalized
        );

        // List cap.
        let mut doc = blank_doc();
        doc.character_styles = (0..MAX_CHARACTER_STYLES + 16)
            .map(|index| {
                let name = if index % 2 == 0 {
                    format!("  S{index}  ")
                } else {
                    String::new()
                };
                char_style(index as u64 + 1, &name, CharacterStyleOverrides::default())
            })
            .collect();
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.character_styles.len(), MAX_CHARACTER_STYLES);
        assert_eq!(doc.character_styles[0].name, "S0");
        assert_eq!(doc.character_styles[1].name, "Character Style 2");
        let unique: HashSet<u64> = doc.character_styles.iter().map(|style| style.id).collect();
        assert_eq!(unique.len(), MAX_CHARACTER_STYLES);
        assert!(doc.validate_for_save().is_ok());
        assert_eq!(
            doc.upsert_character_style("Full", &CharacterStyleOverrides::default()),
            0
        );

        // Style ID exhaustion is reported as a u64 overflow before mutating.
        for bad_ids in [vec![u64::MAX], vec![u64::MAX - 1, u64::MAX - 1]] {
            let mut doc = blank_doc();
            doc.character_styles = bad_ids
                .into_iter()
                .enumerate()
                .map(|(index, id)| char_style(id, &format!("S{index}"), Default::default()))
                .collect();
            let err = doc.repair_loaded_document().unwrap_err();
            assert!(err.contains("overflow"), "unexpected error: {err}");
            assert!(err.contains("character style"), "unexpected error: {err}");
        }
        let mut doc = blank_doc();
        doc.character_styles = vec![char_style(u64::MAX - 1, "Last", Default::default())];
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.next_character_style_id(), u64::MAX);
        assert!(doc.validate_for_save().is_ok());

        // Non-finite override floats are rejected on load and before save.
        let mut doc = blank_doc();
        doc.character_styles = vec![char_style(
            1,
            "Bad",
            CharacterStyleOverrides {
                font_size: Some(f32::INFINITY),
                ..Default::default()
            },
        )];
        let err = doc.repair_loaded_document().unwrap_err();
        assert!(
            err.contains("Character style #1"),
            "unexpected error: {err}"
        );
        assert!(
            err.contains("overrides.font_size"),
            "unexpected error: {err}"
        );
        let err = doc.validate_for_save().unwrap_err();
        assert!(
            err.contains("overrides.font_size"),
            "unexpected error: {err}"
        );

        // Validation rejects broken invariants.
        let with_styles = |styles: Vec<DocumentCharacterStyle>| {
            let mut doc = blank_doc();
            doc.character_styles = styles;
            doc
        };
        let err = with_styles(vec![char_style(0, "A", Default::default())])
            .validate_for_save()
            .unwrap_err();
        assert!(err.contains("id 0"), "unexpected error: {err}");
        let err = with_styles(vec![
            char_style(1, "A", Default::default()),
            char_style(1, "B", Default::default()),
        ])
        .validate_for_save()
        .unwrap_err();
        assert!(
            err.contains("duplicate character style ID 1"),
            "unexpected error: {err}"
        );
        let err = with_styles(vec![char_style(1, "", Default::default())])
            .validate_for_save()
            .unwrap_err();
        assert!(err.contains("non-empty"), "unexpected error: {err}");
        let err = with_styles(vec![char_style(1, " A ", Default::default())])
            .validate_for_save()
            .unwrap_err();
        assert!(err.contains("trimmed"), "unexpected error: {err}");
        let long_name = "C".repeat(MAX_TEXT_STYLE_NAME_CHARS + 1);
        let err = with_styles(vec![char_style(1, &long_name, Default::default())])
            .validate_for_save()
            .unwrap_err();
        assert!(err.contains("longer than"), "unexpected error: {err}");
        let err = with_styles(vec![char_style(
            1,
            "A",
            CharacterStyleOverrides {
                font_size: Some(0.5),
                ..Default::default()
            },
        )])
        .validate_for_save()
        .unwrap_err();
        assert!(
            err.contains("font_size override"),
            "unexpected error: {err}"
        );
        for family in ["", " Georgia "] {
            let err = with_styles(vec![char_style(
                1,
                "A",
                CharacterStyleOverrides {
                    font_family: Some(family.to_string()),
                    ..Default::default()
                },
            )])
            .validate_for_save()
            .unwrap_err();
            assert!(err.contains("font_family"), "unexpected error: {err}");
        }
        let many: Vec<DocumentCharacterStyle> = (0..MAX_CHARACTER_STYLES + 1)
            .map(|index| char_style(index as u64 + 1, &format!("S{index}"), Default::default()))
            .collect();
        let err = with_styles(many).validate_for_save().unwrap_err();
        assert!(err.contains("character styles"), "unexpected error: {err}");
        let err = with_styles(vec![char_style(u64::MAX, "Last", Default::default())])
            .validate_for_save()
            .unwrap_err();
        assert!(err.contains("exhausted"), "unexpected error: {err}");
        assert!(err.contains("Character style"), "unexpected error: {err}");
    }

    #[test]
    fn v16_resolve_character_style_applies_partial_overrides() {
        let base = TextStyle {
            font_family: "Segoe UI".to_string(),
            font_size: 14.0,
            line_height_factor: 1.5,
            tracking_pt: 0.0,
            word_spacing_pt: 0.0,
            kerning_enabled: true,
            baseline_shift_pt: 0.0,
            space_after_pt: 5.0,
            space_before_pt: 7.0,
            color: [10, 20, 30, 255],
            align: HorizontalAlign::Center,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            outline_width: 2.0,
            outline_color: [1, 2, 3, 255],
            shadow: ShadowEffect {
                enabled: true,
                offset_x: 2.0,
                offset_y: 3.0,
                blur: 4.0,
                color: [0, 0, 0, 80],
            },
            auto_shrink_to_fit: true,
        };
        let overrides = CharacterStyleOverrides {
            font_family: Some("Georgia".to_string()),
            font_size: Some(20.0),
            font_scale: None,
            tracking_pt: Some(3.0),
            word_spacing_pt: Some(5.0),
            baseline_shift_pt: Some(-4.0),
            color: Some([200, 10, 10, 255]),
            bold: Some(true),
            italic: Some(true),
            underline: Some(true),
            strikethrough: Some(true),
        };
        let resolved = resolve_character_style(&base, &overrides);
        assert_eq!(resolved.font_family, "Georgia");
        assert_eq!(resolved.font_size, 20.0);
        assert_eq!(resolved.tracking_pt, 3.0);
        assert_eq!(resolved.word_spacing_pt, 5.0);
        assert_eq!(resolved.baseline_shift_pt, -4.0);
        assert_eq!(resolved.color, [200, 10, 10, 255]);
        assert!(resolved.bold && resolved.italic && resolved.underline && resolved.strikethrough);
        // Paragraph-level fields not present in CharacterStyleOverrides inherit the base style.
        assert_eq!(resolved.align, HorizontalAlign::Center);
        assert_eq!(resolved.line_height_factor, 1.5);
        assert_eq!(resolved.space_after_pt, 5.0);
        assert_eq!(resolved.space_before_pt, 7.0);
        assert_eq!(resolved.outline_width, 2.0);
        assert_eq!(resolved.outline_color, [1, 2, 3, 255]);
        assert!(resolved.shadow.enabled);
        assert_eq!(resolved.shadow.offset_x, 2.0);
        assert!(resolved.auto_shrink_to_fit);

        // None overrides inherit; Some(false) switches a base flag off.
        let base_bold = TextStyle {
            bold: true,
            italic: true,
            ..base.clone()
        };
        let resolved = resolve_character_style(
            &base_bold,
            &CharacterStyleOverrides {
                bold: Some(false),
                ..Default::default()
            },
        );
        assert!(!resolved.bold);
        assert!(resolved.italic);
        let inherited = resolve_character_style(&base, &CharacterStyleOverrides::default());
        assert_eq!(
            serde_json::to_value(&inherited).unwrap(),
            serde_json::to_value(&base).unwrap()
        );
        let scaled = resolve_character_style(
            &base,
            &CharacterStyleOverrides {
                font_scale: Some(0.5),
                ..Default::default()
            },
        );
        assert_eq!(scaled.font_size, base.font_size * 0.5);

        // Sanitization: blank family ignored, out-of-range clamped, non-finite override ignored,
        // dirty base values clamped.
        let resolved = resolve_character_style(
            &base,
            &CharacterStyleOverrides {
                font_family: Some("   ".to_string()),
                font_size: Some(0.0),
                ..Default::default()
            },
        );
        assert_eq!(resolved.font_family, "Segoe UI");
        assert_eq!(resolved.font_size, MIN_FONT_SIZE_PT);
        let resolved = resolve_character_style(
            &base,
            &CharacterStyleOverrides {
                font_size: Some(f32::NAN),
                ..Default::default()
            },
        );
        assert_eq!(resolved.font_size, 14.0);
        let resolved = resolve_character_style(
            &base,
            &CharacterStyleOverrides {
                font_size: Some(1.0e9),
                ..Default::default()
            },
        );
        assert_eq!(resolved.font_size, MAX_FONT_SIZE_PT);
        let dirty_base = TextStyle {
            font_family: "   ".to_string(),
            font_size: f32::NAN,
            line_height_factor: 99.0,
            ..base.clone()
        };
        let resolved = resolve_character_style(&dirty_base, &CharacterStyleOverrides::default());
        assert_eq!(resolved.font_family, "Segoe UI");
        assert_eq!(resolved.font_size, MIN_FONT_SIZE_PT);
        assert_eq!(resolved.line_height_factor, MAX_LINE_HEIGHT_FACTOR);
    }

    #[test]
    fn v16_character_runs_sanitized_normalizes_overlaps_and_bounds() {
        let exists = |id: u64| id == 1 || id == 2 || id == 3;
        assert!(character_runs_sanitized(&[], 10, &exists).is_empty());
        let runs = vec![
            TextStyleRun {
                start: 10,
                end: 20,
                style_id: 1,
            },
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 2,
            },
            TextStyleRun {
                start: 5,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 8,
                end: 3,
                style_id: 1,
            },
            TextStyleRun {
                start: 0,
                end: 4,
                style_id: 0,
            },
            TextStyleRun {
                start: 0,
                end: 4,
                style_id: 9,
            },
        ];
        assert_eq!(
            runs_shape(&character_runs_sanitized(&runs, 12, &exists)),
            vec![(0, 5, 2), (10, 12, 1)]
        );

        // Last-wins overlap: the later run trims the earlier one.
        let runs = vec![
            TextStyleRun {
                start: 0,
                end: 10,
                style_id: 1,
            },
            TextStyleRun {
                start: 5,
                end: 15,
                style_id: 2,
            },
        ];
        assert_eq!(
            runs_shape(&character_runs_sanitized(&runs, 20, &exists)),
            vec![(0, 5, 1), (5, 15, 2)]
        );

        // A nested run splits the middle run and leaves the base style on both sides.
        let runs = vec![
            TextStyleRun {
                start: 0,
                end: 20,
                style_id: 1,
            },
            TextStyleRun {
                start: 5,
                end: 10,
                style_id: 2,
            },
            TextStyleRun {
                start: 12,
                end: 15,
                style_id: 3,
            },
        ];
        assert_eq!(
            runs_shape(&character_runs_sanitized(&runs, 20, &exists)),
            vec![(0, 5, 1), (5, 10, 2), (10, 12, 1), (12, 15, 3), (15, 20, 1)]
        );

        // Later identical range replaces the earlier one.
        let runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 2,
            },
        ];
        assert_eq!(
            runs_shape(&character_runs_sanitized(&runs, 5, &exists)),
            vec![(0, 5, 2)]
        );

        // Touching same-style runs merge.
        let runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 5,
                end: 10,
                style_id: 1,
            },
            TextStyleRun {
                start: 10,
                end: 12,
                style_id: 1,
            },
        ];
        assert_eq!(
            runs_shape(&character_runs_sanitized(&runs, 12, &exists)),
            vec![(0, 12, 1)]
        );
    }

    #[test]
    fn v16_apply_character_style_to_range_splits_overwrites_and_clears() {
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 20,
            style_id: 1,
        }];
        apply_character_style_to_range(&mut runs, 20, 5, 12, 2);
        assert_eq!(runs_shape(&runs), vec![(0, 5, 1), (5, 12, 2), (12, 20, 1)]);
        // Overwriting inside an existing run splits both sides.
        apply_character_style_to_range(&mut runs, 20, 8, 16, 3);
        assert_eq!(
            runs_shape(&runs),
            vec![(0, 5, 1), (5, 8, 2), (8, 16, 3), (16, 20, 1)]
        );
        // Setting the surrounding style merges all touching runs.
        apply_character_style_to_range(&mut runs, 20, 5, 16, 1);
        assert_eq!(runs_shape(&runs), vec![(0, 20, 1)]);
        // Clearing a range removes only the middle; style id 0 is never stored.
        apply_character_style_to_range(&mut runs, 20, 8, 16, 0);
        assert_eq!(runs_shape(&runs), vec![(0, 8, 1), (16, 20, 1)]);
        apply_character_style_to_range(&mut runs, 20, 0, 20, 0);
        assert!(runs.is_empty());

        // Ranges are clipped to text_len; empty/reversed ranges only normalize.
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 20,
            style_id: 1,
        }];
        apply_character_style_to_range(&mut runs, 20, 15, 999, 2);
        assert_eq!(runs_shape(&runs), vec![(0, 15, 1), (15, 20, 2)]);
        apply_character_style_to_range(&mut runs, 20, 10, 5, 3);
        assert_eq!(runs_shape(&runs), vec![(0, 15, 1), (15, 20, 2)]);

        // Existing unsorted/overlapping runs are normalized before the edit.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 10,
                style_id: 1,
            },
            TextStyleRun {
                start: 5,
                end: 15,
                style_id: 2,
            },
        ];
        apply_character_style_to_range(&mut runs, 15, 12, 15, 1);
        assert_eq!(runs_shape(&runs), vec![(0, 5, 1), (5, 12, 2), (12, 15, 1)]);
    }

    #[test]
    fn v16_adjust_text_runs_for_edit_handles_insertions_deletions_and_replacements() {
        let shape = |runs: &[TextStyleRun]| runs_shape(runs);

        // --- Insertions ---
        let old = "Hello world";
        let new = "Hello big world"; // insert "big " at byte 6
                                     // Insertion after the first run shifts the second run right; the inserted text before it
                                     // is not covered.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, old, new);
        assert_eq!(shape(&runs), vec![(0, 5, 1), (6, 15, 2)]);
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, old, "HelloX world"); // insert "X" at byte 5
        assert_eq!(shape(&runs), vec![(0, 5, 1), (7, 12, 2)]);

        // Insertion inside a run extends it.
        let new_inside = "HeXXllo world"; // insert "XX" at byte 2
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 5,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, old, new_inside);
        assert_eq!(shape(&runs), vec![(0, 7, 1)]);

        // Insertion at the run start extends it (typed text takes the style to its right).
        let new_at_start = "Hello big world"; // insert "big " at byte 6
        let mut runs = vec![TextStyleRun {
            start: 6,
            end: 11,
            style_id: 2,
        }];
        adjust_text_runs_for_edit(&mut runs, old, new_at_start);
        assert_eq!(shape(&runs), vec![(6, 15, 2)]);

        // Insertion at the run end does not extend it.
        let new_at_end = "HelloX world"; // insert "X" at byte 5
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 5,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, old, new_at_end);
        assert_eq!(shape(&runs), vec![(0, 5, 1)]);

        // Insertion at the very start shifts a run that starts after the insertion point right.
        let mut runs = vec![TextStyleRun {
            start: 1,
            end: 3,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, "abc", "xabc");
        assert_eq!(shape(&runs), vec![(2, 4, 1)]);
        // A run starting exactly at the insertion point (byte 0) expands to include the new text.
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 3,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, "abc", "xabc");
        assert_eq!(shape(&runs), vec![(0, 4, 1)]);

        // Insertion inside a run covering the whole text expands it.
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 11,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, old, new);
        assert_eq!(shape(&runs), vec![(0, 15, 1)]);

        // --- Deletions ---
        // Delete a whole run at the end.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Hello ");
        assert_eq!(shape(&runs), vec![(0, 5, 1)]);

        // Delete a prefix: remaining run shifts left.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "world");
        assert_eq!(shape(&runs), vec![(0, 5, 2)]);

        // Delete inside a run: run shrinks.
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 5,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Helo world");
        assert_eq!(shape(&runs), vec![(0, 4, 1)]);

        // Delete a middle run between two same-style runs: they merge.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 3,
                style_id: 1,
            },
            TextStyleRun {
                start: 3,
                end: 6,
                style_id: 2,
            },
            TextStyleRun {
                start: 6,
                end: 9,
                style_id: 1,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "AAABBBCCC", "AAACCC");
        assert_eq!(shape(&runs), vec![(0, 6, 1)]);

        // Delete spanning partial runs: earlier run clips to its prefix, later run clips to its suffix.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 4,
                style_id: 1,
            },
            TextStyleRun {
                start: 5,
                end: 9,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "AAABBBCCC", "AACC");
        assert_eq!(shape(&runs), vec![(0, 2, 1), (2, 4, 2)]);

        // Runs entirely inside the deleted region are dropped; a spanning run keeps the style over
        // the surviving text.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 2,
                style_id: 1,
            },
            TextStyleRun {
                start: 3,
                end: 5,
                style_id: 2,
            },
            TextStyleRun {
                start: 6,
                end: 9,
                style_id: 3,
            },
            TextStyleRun {
                start: 0,
                end: 9,
                style_id: 3,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "AAABBBCCC", "AAACCC");
        assert_eq!(shape(&runs), vec![(0, 6, 3)]);
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 9,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, "AAABBBCCC", "AAACCC");
        assert_eq!(shape(&runs), vec![(0, 6, 1)]);

        // --- Replacements ---
        // Same-length replacement: a run covering the whole replaced range keeps its style.
        let mut runs = vec![TextStyleRun {
            start: 6,
            end: 11,
            style_id: 2,
        }];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Hello there");
        assert_eq!(shape(&runs), vec![(6, 11, 2)]);

        // Longer replacement: the run expands to cover the inserted text.
        let mut runs = vec![TextStyleRun {
            start: 6,
            end: 11,
            style_id: 2,
        }];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Hello big world");
        assert_eq!(shape(&runs), vec![(6, 15, 2)]);

        // Shorter replacement: "Hello world" -> "Hi" shares the prefix "H", so the first run is
        // clipped to that unchanged prefix, the second run (inside the replaced range) is dropped,
        // and a run spanning the whole original text keeps its style over the replacement.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Hi");
        assert_eq!(shape(&runs), vec![(0, 1, 1)]);
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 11,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Hi");
        assert_eq!(shape(&runs), vec![(0, 2, 1)]);
        // With no common prefix/suffix the runs covering only the replaced text are fully dropped.
        let mut runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Bye");
        assert!(runs.is_empty());

        // Partial overlaps are clipped to the untouched parts.
        let mut runs = vec![TextStyleRun {
            start: 0,
            end: 8,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Hello there");
        assert_eq!(shape(&runs), vec![(0, 6, 1)]);
        let mut runs = vec![TextStyleRun {
            start: 9,
            end: 14,
            style_id: 3,
        }];
        adjust_text_runs_for_edit(&mut runs, "Hello world!!!", "Hello there!!!");
        assert_eq!(shape(&runs), vec![(11, 14, 3)]);

        // Replacement inside a run with a length change ("aa bb cc" -> "aa BBBB cc").
        let mut runs = vec![TextStyleRun {
            start: 3,
            end: 5,
            style_id: 2,
        }];
        adjust_text_runs_for_edit(&mut runs, "aa bb cc", "aa BBBB cc");
        assert_eq!(shape(&runs), vec![(3, 7, 2)]);
        // The common prefix/suffix diff treats "aa bb cc" -> "aa bbbb cc" as inserting "bb" at
        // the end of the run; insertion at a run's end does not extend it.
        let mut runs = vec![TextStyleRun {
            start: 3,
            end: 5,
            style_id: 2,
        }];
        adjust_text_runs_for_edit(&mut runs, "aa bb cc", "aa bbbb cc");
        assert_eq!(shape(&runs), vec![(3, 5, 2)]);

        // Unicode: insert at a character boundary inside a run.
        let old = "αβγδε";
        let new = "αXβγδε"; // α 0..2, X 2..3, β 3..5, γ 5..7, δ 7..9, ε 9..11
        let mut runs = vec![TextStyleRun {
            start: 2,
            end: 6,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, old, new);
        assert_eq!(shape(&runs), vec![(2, 7, 1)]);
        assert_eq!(&new[2..7], "Xβγ");

        // Unicode: replace an emoji with another multi-byte character.
        let old = "aé😀b";
        let new = "aé★b";
        let mut runs = vec![TextStyleRun {
            start: 1,
            end: 7,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, old, new);
        assert_eq!(shape(&runs), vec![(1, 6, 1)]);
        assert_eq!(&new[1..6], "é★");

        // Mid-character run boundaries are snapped to character boundaries.
        let mut runs = vec![TextStyleRun {
            start: 1,
            end: 3,
            style_id: 1,
        }];
        adjust_text_runs_for_edit(&mut runs, "αβ", "xαβ");
        assert_eq!(shape(&runs), vec![(1, 3, 1)]);

        // No text change still normalizes (last-wins overlaps, adjacent same-style merge).
        let mut runs = vec![
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 3,
                end: 8,
                style_id: 2,
            },
        ];
        adjust_text_runs_for_edit(&mut runs, "Hello world", "Hello world");
        assert_eq!(shape(&runs), vec![(0, 3, 1), (3, 11, 2)]);
    }

    #[test]
    fn v16_resolve_text_runs_covers_text_with_base_and_styles() {
        let base = TextStyle {
            font_size: 14.0,
            color: [10, 20, 30, 255],
            align: HorizontalAlign::Center,
            line_height_factor: 1.4,
            ..Default::default()
        };
        let styles = vec![
            char_style(
                1,
                "Strong",
                CharacterStyleOverrides {
                    bold: Some(true),
                    color: Some([200, 10, 10, 255]),
                    font_family: Some("Georgia".to_string()),
                    ..Default::default()
                },
            ),
            char_style(
                2,
                "Italic",
                CharacterStyleOverrides {
                    italic: Some(true),
                    font_size: Some(20.0),
                    ..Default::default()
                },
            ),
        ];
        let text = "Hello world";
        let runs = vec![
            TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            },
            TextStyleRun {
                start: 6,
                end: 11,
                style_id: 2,
            },
        ];
        let resolved = resolve_text_runs(text, &base, &runs, &styles);
        assert_eq!(resolved.len(), 3);
        assert_eq!((resolved[0].0, resolved[0].1), (0, 5));
        assert!(resolved[0].2.bold);
        assert_eq!(resolved[0].2.color, [200, 10, 10, 255]);
        assert_eq!(resolved[0].2.font_family, "Georgia");
        assert_eq!(resolved[0].2.align, HorizontalAlign::Center);
        assert_eq!((resolved[1].0, resolved[1].1), (5, 6));
        assert!(!resolved[1].2.bold);
        assert_eq!(resolved[1].2.color, [10, 20, 30, 255]);
        assert_eq!(resolved[1].2.font_size, 14.0);
        assert_eq!(resolved[1].2.font_family, "Segoe UI");
        assert_eq!((resolved[2].0, resolved[2].1), (6, 11));
        assert!(resolved[2].2.italic);
        assert_eq!(resolved[2].2.font_size, 20.0);
        assert_eq!(resolved[2].2.line_height_factor, 1.4);
        let mut cursor = 0usize;
        for (start, end, _) in &resolved {
            assert_eq!(*start, cursor);
            cursor = *end;
        }
        assert_eq!(cursor, text.len());

        // Overlaps are last-wins; missing styles fall back to base; out-of-bounds is clipped.
        let runs = vec![
            TextStyleRun {
                start: 0,
                end: 8,
                style_id: 1,
            },
            TextStyleRun {
                start: 4,
                end: 11,
                style_id: 2,
            },
            TextStyleRun {
                start: 0,
                end: 3,
                style_id: 42,
            },
            TextStyleRun {
                start: 0,
                end: 99,
                style_id: 1,
            },
        ];
        let resolved = resolve_text_runs(text, &base, &runs, &styles);
        assert_eq!(resolved.len(), 1);
        assert_eq!((resolved[0].0, resolved[0].1), (0, 11));
        assert!(resolved[0].2.bold);
        assert!(!resolved[0].2.italic);

        // Missing and duplicate style ids: first definition wins; missing ranges use the base style.
        let duplicate_styles = vec![
            char_style(
                1,
                "First",
                CharacterStyleOverrides {
                    bold: Some(true),
                    ..Default::default()
                },
            ),
            char_style(
                1,
                "Second",
                CharacterStyleOverrides {
                    italic: Some(true),
                    ..Default::default()
                },
            ),
        ];
        let resolved = resolve_text_runs(
            "abc",
            &base,
            &[
                TextStyleRun {
                    start: 0,
                    end: 2,
                    style_id: 1,
                },
                TextStyleRun {
                    start: 2,
                    end: 3,
                    style_id: 7,
                },
            ],
            &duplicate_styles,
        );
        assert_eq!(resolved.len(), 2);
        assert!(resolved[0].2.bold);
        assert!(!resolved[0].2.italic);
        assert!(!resolved[1].2.bold);
        assert_eq!(resolved[1].2.font_size, base.font_size);

        // Mid-character run offsets snap to character boundaries.
        let greek = "αβγ";
        let resolved = resolve_text_runs(
            greek,
            &base,
            &[TextStyleRun {
                start: 1,
                end: 5,
                style_id: 2,
            }],
            &styles,
        );
        assert_eq!(
            resolved
                .iter()
                .map(|(start, end, _)| (*start, *end))
                .collect::<Vec<_>>(),
            vec![(0, 4), (4, 6)]
        );
        assert!(resolved[0].2.italic);

        // Empty text yields no ranges; no runs yields one base range.
        assert!(resolve_text_runs("", &base, &runs, &styles).is_empty());
        let resolved = resolve_text_runs("abc", &base, &[], &styles);
        assert_eq!(resolved.len(), 1);
        assert_eq!((resolved[0].0, resolved[0].1), (0, 3));
        assert_eq!(resolved[0].2.font_size, 14.0);
    }

    #[test]
    fn v16_repair_normalizes_runs_and_clears_missing_refs() {
        let mut doc = blank_doc();
        let text_style_id = doc.upsert_text_style("Body", &TextStyle::default());
        let emph_id = doc.upsert_character_style(
            "Emphasis",
            &CharacterStyleOverrides {
                italic: Some(true),
                ..Default::default()
            },
        );
        let strong_id = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        );
        assert_eq!((text_style_id, emph_id, strong_id), (1, 1, 2));

        // Frame A: overlapping / unsorted / out-of-bounds / missing-style / empty runs + valid link.
        let mut frame_a = text_element(1, "Hello world", 200.0, 80.0);
        set_frame_extras(
            &mut frame_a,
            Some(text_style_id),
            vec![
                TextStyleRun {
                    start: 6,
                    end: 11,
                    style_id: strong_id,
                },
                TextStyleRun {
                    start: 0,
                    end: 5,
                    style_id: emph_id,
                },
                TextStyleRun {
                    start: 3,
                    end: 8,
                    style_id: strong_id,
                },
                TextStyleRun {
                    start: 0,
                    end: 100,
                    style_id: 999,
                },
                TextStyleRun {
                    start: 0,
                    end: 2,
                    style_id: emph_id,
                },
                TextStyleRun {
                    start: 4,
                    end: 4,
                    style_id: emph_id,
                },
            ],
            false,
            None,
            None,
        );
        doc.pages[0].elements.insert(1, frame_a);
        // Frame B: mid-character run offsets on a multi-byte text.
        let mut frame_b = text_element(2, "αβγ", 200.0, 80.0);
        set_frame_extras(
            &mut frame_b,
            Some(999),
            vec![TextStyleRun {
                start: 1,
                end: 5,
                style_id: strong_id,
            }],
            false,
            None,
            None,
        );
        doc.pages[0].elements.insert(2, frame_b);
        // Frame C: only missing-style runs.
        let mut frame_c = text_element(3, "Hello", 200.0, 80.0);
        set_frame_extras(
            &mut frame_c,
            Some(0),
            vec![TextStyleRun {
                start: 0,
                end: 4,
                style_id: 999,
            }],
            false,
            None,
            None,
        );
        doc.pages[0].elements.insert(3, frame_c);
        // Master frame with a missing paragraph link.
        let mut master_frame = text_element(10, "Master text", 200.0, 60.0);
        set_frame_extras(
            &mut master_frame,
            Some(999),
            vec![TextStyleRun {
                start: 0,
                end: 6,
                style_id: emph_id,
            }],
            false,
            None,
            None,
        );
        doc.master_page.elements.insert(10, master_frame);

        // Broken runs are rejected before repair.
        assert!(doc.validate_for_save().is_err());
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&1])),
            vec![(0, 3, emph_id), (3, 11, strong_id)]
        );
        assert_eq!(
            runs_shape(frame_runs(&doc.pages[0].elements[&2])),
            vec![(0, 4, strong_id)]
        );
        assert!(frame_runs(&doc.pages[0].elements[&3]).is_empty());
        assert_eq!(paragraph_of(&doc, 1), Some(text_style_id));
        assert_eq!(paragraph_of(&doc, 2), None);
        assert_eq!(paragraph_of(&doc, 3), None);
        assert_eq!(paragraph_of_master(&doc, 10), None);
        assert_eq!(
            runs_shape(frame_runs(&doc.master_page.elements[&10])),
            vec![(0, 6, emph_id)]
        );

        // Repair is idempotent.
        let snapshot = serde_json::to_value(&doc.pages).unwrap();
        let master_snapshot = serde_json::to_value(&doc.master_page).unwrap();
        doc.repair_loaded_document().unwrap();
        assert_eq!(serde_json::to_value(&doc.pages).unwrap(), snapshot);
        assert_eq!(
            serde_json::to_value(&doc.master_page).unwrap(),
            master_snapshot
        );
    }

    #[test]
    fn v16_flow_chains_validate_repair_and_break_cycles() {
        // Valid chain on a page: head (text) -> continuation -> continuation, different sizes.
        let mut doc = blank_doc();
        let mut head = text_element(1, "Hello flow", 200.0, 80.0);
        set_frame_flow(&mut head, None, Some(2));
        let mut cont = text_element(2, "", 150.0, 40.0);
        set_frame_flow(&mut cont, Some(1), Some(3));
        let mut tail = text_element(3, "", 180.0, 60.0);
        set_frame_flow(&mut tail, Some(2), None);
        doc.pages[0].elements.insert(1, head);
        doc.pages[0].elements.insert(2, cont);
        doc.pages[0].elements.insert(3, tail);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());
        assert_eq!(flow_of(&doc, 1), (None, Some(2)));
        assert_eq!(flow_of(&doc, 2), (Some(1), Some(3)));
        assert_eq!(flow_of(&doc, 3), (Some(2), None));

        // Master page chain uses the same rules in its own container.
        let mut master_head = text_element(10, "Master head", 200.0, 80.0);
        set_frame_flow(&mut master_head, None, Some(11));
        doc.master_page.elements.insert(10, master_head);
        let mut master_cont = text_element(11, "", 200.0, 40.0);
        set_frame_flow(&mut master_cont, Some(10), None);
        doc.master_page.elements.insert(11, master_cont);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());
        match &doc.master_page.elements[&10].payload {
            ElementPayload::TextFrame {
                flow_prev,
                flow_next,
                ..
            } => assert_eq!((*flow_prev, *flow_next), (None, Some(11))),
            _ => panic!("expected text frame"),
        }
        match &doc.master_page.elements[&11].payload {
            ElementPayload::TextFrame {
                flow_prev,
                flow_next,
                ..
            } => assert_eq!((*flow_prev, *flow_next), (Some(10), None)),
            _ => panic!("expected text frame"),
        }

        // Repair clears invalid links and continuation text/runs; unlinked frames keep their text.
        let mut doc = doc_with_pages(2);
        doc.character_styles = vec![char_style(
            1,
            "Em",
            CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        )];
        let mut head = text_element(1, "Hello flow", 200.0, 80.0);
        set_frame_extras(&mut head, None, Vec::new(), false, None, Some(2));
        doc.pages[0].elements.insert(1, head);
        let mut cont = text_element(2, "stray text", 150.0, 40.0);
        set_frame_extras(
            &mut cont,
            None,
            vec![TextStyleRun {
                start: 0,
                end: 5,
                style_id: 1,
            }],
            false,
            Some(1),
            None,
        );
        doc.pages[0].elements.insert(2, cont);
        // Dangling prev.
        let mut dangling = text_element(3, "keep me", 150.0, 40.0);
        set_frame_flow(&mut dangling, Some(99), None);
        doc.pages[0].elements.insert(3, dangling);
        // Target is a non-text element.
        doc.pages[0]
            .elements
            .insert(4, rectangle_element(4, 0.0, 0.0, 10.0, 10.0, 0.0));
        let mut to_shape = text_element(5, "point at shape", 150.0, 40.0);
        set_frame_flow(&mut to_shape, Some(4), None);
        doc.pages[0].elements.insert(5, to_shape);
        // Self link.
        let mut selfish = text_element(6, "self", 150.0, 40.0);
        set_frame_flow(&mut selfish, Some(6), Some(6));
        doc.pages[0].elements.insert(6, selfish);
        // One-sided link (7.next = 8 but 8.prev = None).
        let mut one_sided = text_element(7, "one sided", 150.0, 40.0);
        set_frame_flow(&mut one_sided, None, Some(8));
        doc.pages[0].elements.insert(7, one_sided);
        let mut one_sided_target = text_element(8, "target text", 150.0, 40.0);
        set_frame_flow(&mut one_sided_target, None, None);
        doc.pages[0].elements.insert(8, one_sided_target);
        // Cross-page link: page-0 frame 9 <-> page-1 frame 20 is now valid.
        let mut cross = text_element(9, "cross", 150.0, 40.0);
        set_frame_flow(&mut cross, None, Some(20));
        doc.pages[0].elements.insert(9, cross);
        let mut other_page = text_element(20, "other page text", 150.0, 40.0);
        set_frame_flow(&mut other_page, Some(9), None);
        doc.pages[1].elements.insert(20, other_page);
        // Master <-> normal links remain invalid.
        let mut master_cross = text_element(30, "master cross", 150.0, 40.0);
        set_frame_flow(&mut master_cross, None, Some(31));
        doc.master_page.elements.insert(30, master_cross);
        let mut normal_cross = text_element(31, "normal cross", 150.0, 40.0);
        set_frame_flow(&mut normal_cross, Some(30), None);
        doc.pages[0].elements.insert(31, normal_cross);
        assert!(doc.validate_for_save().is_err());

        doc.repair_loaded_document().unwrap();
        assert_eq!(flow_of(&doc, 1), (None, Some(2)));
        assert_eq!(flow_of(&doc, 2), (Some(1), None));
        assert_eq!(text_of(&doc, 2), "", "continuation text is cleared");
        assert!(
            frame_runs(&doc.pages[0].elements[&2]).is_empty(),
            "continuation runs are cleared"
        );
        assert_eq!(text_of(&doc, 1), "Hello flow");
        assert_eq!(flow_of(&doc, 3), (None, None));
        assert_eq!(text_of(&doc, 3), "keep me");
        assert_eq!(flow_of(&doc, 5), (None, None));
        assert_eq!(text_of(&doc, 5), "point at shape");
        assert_eq!(flow_of(&doc, 6), (None, None));
        assert_eq!(text_of(&doc, 6), "self");
        assert_eq!(flow_of(&doc, 7), (None, None));
        assert_eq!(flow_of(&doc, 8), (None, None));
        assert_eq!(text_of(&doc, 8), "target text");
        assert_eq!(flow_of(&doc, 9), (None, Some(20)));
        assert_eq!(text_of(&doc, 9), "cross");
        assert_eq!(flow_of(&doc, 31), (None, None));
        assert_eq!(text_of(&doc, 31), "normal cross");
        match &doc.pages[1].elements[&20].payload {
            ElementPayload::TextFrame {
                text,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*flow_prev, Some(9));
                assert_eq!(*flow_next, None);
                assert_eq!(text, "", "cross-page continuation text is cleared");
            }
            _ => panic!("expected text frame"),
        }
        match &doc.master_page.elements[&30].payload {
            ElementPayload::TextFrame {
                text,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*flow_prev, None);
                assert_eq!(*flow_next, None);
                assert_eq!(text, "master cross");
            }
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());

        // Cycle: 1 -> 2 -> 3 -> 1. Repair breaks the outgoing edge of the highest-ID frame (3),
        // leaving 1 as the head and 2/3 as continuations whose stray text is cleared.
        let mut doc = blank_doc();
        for id in [1u64, 2, 3] {
            let text = if id == 1 { "cycle head" } else { "cycle stray" };
            doc.pages[0]
                .elements
                .insert(id, text_element(id, text, 150.0, 40.0));
        }
        set_frame_flow(doc.pages[0].elements.get_mut(&1).unwrap(), Some(3), Some(2));
        set_frame_flow(doc.pages[0].elements.get_mut(&2).unwrap(), Some(1), Some(3));
        set_frame_flow(doc.pages[0].elements.get_mut(&3).unwrap(), Some(2), Some(1));
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("cycle"), "unexpected error: {err}");
        doc.repair_loaded_document().unwrap();
        assert_eq!(flow_of(&doc, 1), (None, Some(2)));
        assert_eq!(flow_of(&doc, 2), (Some(1), Some(3)));
        assert_eq!(flow_of(&doc, 3), (Some(2), None));
        assert_eq!(text_of(&doc, 1), "cycle head");
        assert_eq!(text_of(&doc, 2), "");
        assert_eq!(text_of(&doc, 3), "");
        assert!(doc.validate_for_save().is_ok());

        // Validation errors before repair: non-empty continuation, inconsistent link, self link,
        // dangling / non-text / cross-page links.
        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "head", 100.0, 40.0));
        let mut cont = text_element(2, "should be empty", 100.0, 40.0);
        set_frame_flow(&mut cont, Some(1), None);
        set_frame_flow(doc.pages[0].elements.get_mut(&1).unwrap(), None, Some(2));
        doc.pages[0].elements.insert(2, cont);
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("empty text"), "unexpected error: {err}");

        let mut doc = blank_doc();
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "head", 100.0, 40.0));
        doc.pages[0]
            .elements
            .insert(2, text_element(2, "", 100.0, 40.0));
        set_frame_flow(doc.pages[0].elements.get_mut(&1).unwrap(), None, Some(2));
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(
            err.contains("mutually consistent"),
            "unexpected error: {err}"
        );

        let mut doc = blank_doc();
        let mut selfish = text_element(1, "self", 100.0, 40.0);
        set_frame_flow(&mut selfish, Some(1), Some(1));
        doc.pages[0].elements.insert(1, selfish);
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("itself"), "unexpected error: {err}");

        let mut doc = doc_with_pages(2);
        let mut dangling = text_element(1, "dangling", 100.0, 40.0);
        set_frame_flow(&mut dangling, Some(99), None);
        doc.pages[0].elements.insert(1, dangling);
        doc.pages[0]
            .elements
            .insert(2, rectangle_element(2, 0.0, 0.0, 10.0, 10.0, 0.0));
        let mut to_shape = text_element(3, "shape target", 100.0, 40.0);
        set_frame_flow(&mut to_shape, Some(2), None);
        doc.pages[0].elements.insert(3, to_shape);
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(
            err.contains("does not reference a text frame"),
            "unexpected error: {err}"
        );

        // A cross-page link is valid; a one-sided cross-page link is inconsistent.
        let mut doc = doc_with_pages(2);
        let mut cross = text_element(1, "cross", 100.0, 40.0);
        set_frame_flow(&mut cross, None, Some(20));
        doc.pages[0].elements.insert(1, cross);
        doc.pages[1]
            .elements
            .insert(20, text_element(20, "", 100.0, 40.0));
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(
            err.contains("mutually consistent"),
            "unexpected error: {err}"
        );
        set_frame_flow(doc.pages[1].elements.get_mut(&20).unwrap(), Some(1), None);
        assert!(doc.validate_for_save().is_ok(), "cross-page chain is valid");

        // Mutually linked master <-> normal frames are still invalid.
        let mut doc = doc_with_pages(2);
        let mut master_frame = text_element(1, "master", 100.0, 40.0);
        set_frame_flow(&mut master_frame, None, Some(20));
        doc.master_page.elements.insert(1, master_frame);
        let mut page_frame = text_element(20, "page", 100.0, 40.0);
        set_frame_flow(&mut page_frame, Some(1), None);
        doc.pages[1].elements.insert(20, page_frame);
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(
            err.contains("cannot cross between the master page and a normal page"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn v16_cross_page_flow_chains_repair_validate_and_break_cycles() {
        // A valid chain spans three normal pages (different frame sizes and per-page containers).
        let mut doc = doc_with_pages(3);
        let mut head = text_element(1, "Cross story", 200.0, 80.0);
        set_frame_flow(&mut head, None, Some(2));
        doc.pages[0].elements.insert(1, head);
        let mut cont1 = text_element(2, "", 200.0, 40.0);
        set_frame_flow(&mut cont1, Some(1), Some(3));
        doc.pages[1].elements.insert(2, cont1);
        let mut cont2 = text_element(3, "", 200.0, 40.0);
        set_frame_flow(&mut cont2, Some(2), None);
        doc.pages[2].elements.insert(3, cont2);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());

        // Continuation emptiness is enforced across pages; repair clears the stray text.
        if let ElementPayload::TextFrame { text, .. } =
            &mut doc.pages[2].elements.get_mut(&3).unwrap().payload
        {
            *text = "stray on page 3".to_string();
        }
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("empty text"), "unexpected error: {err}");
        doc.repair_loaded_document().unwrap();
        match &doc.pages[2].elements[&3].payload {
            ElementPayload::TextFrame {
                text,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*flow_prev, Some(2));
                assert_eq!(*flow_next, None);
                assert_eq!(text, "");
            }
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());

        // Dangling, wrong-type and master/normal links are all cleared; unlinked frames keep text.
        let mut doc = doc_with_pages(2);
        let mut dangling = text_element(10, "dangling", 100.0, 40.0);
        set_frame_flow(&mut dangling, None, Some(999));
        doc.pages[0].elements.insert(10, dangling);
        doc.pages[1]
            .elements
            .insert(4, rectangle_element(4, 0.0, 0.0, 10.0, 10.0, 0.0));
        let mut wrong_type = text_element(11, "wrong type", 100.0, 40.0);
        set_frame_flow(&mut wrong_type, Some(4), None);
        doc.pages[0].elements.insert(11, wrong_type);
        let mut master_cross = text_element(20, "master text", 100.0, 40.0);
        set_frame_flow(&mut master_cross, None, Some(21));
        doc.master_page.elements.insert(20, master_cross);
        let mut normal_cross = text_element(21, "normal text", 100.0, 40.0);
        set_frame_flow(&mut normal_cross, Some(20), None);
        doc.pages[1].elements.insert(21, normal_cross);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_err());
        doc.repair_loaded_document().unwrap();
        assert_eq!(flow_of(&doc, 10), (None, None));
        assert_eq!(text_of(&doc, 10), "dangling");
        assert_eq!(flow_of(&doc, 11), (None, None));
        assert_eq!(text_of(&doc, 11), "wrong type");
        match &doc.pages[1].elements[&21].payload {
            ElementPayload::TextFrame {
                text,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*flow_prev, None);
                assert_eq!(*flow_next, None);
                assert_eq!(text, "normal text");
            }
            _ => panic!("expected text frame"),
        }
        match &doc.master_page.elements[&20].payload {
            ElementPayload::TextFrame {
                text,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*flow_prev, None);
                assert_eq!(*flow_next, None);
                assert_eq!(text, "master text");
            }
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());

        // Cross-page cycle: 30 (page 1) -> 31 (page 2) -> 32 (page 3) -> 30. Repair breaks the
        // outgoing edge of the highest-ID frame (32), leaving 30 as head and clearing stray text
        // on the continuations on both other pages.
        let mut doc = doc_with_pages(3);
        let mut f30 = text_element(30, "cycle head", 150.0, 40.0);
        set_frame_flow(&mut f30, Some(32), Some(31));
        doc.pages[0].elements.insert(30, f30);
        let mut f31 = text_element(31, "cycle stray", 150.0, 40.0);
        set_frame_flow(&mut f31, Some(30), Some(32));
        doc.pages[1].elements.insert(31, f31);
        let mut f32 = text_element(32, "cycle stray", 150.0, 40.0);
        set_frame_flow(&mut f32, Some(31), Some(30));
        doc.pages[2].elements.insert(32, f32);
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("cycle"), "unexpected error: {err}");
        doc.repair_loaded_document().unwrap();
        assert_eq!(flow_of(&doc, 30), (None, Some(31)));
        assert_eq!(text_of(&doc, 30), "cycle head");
        match &doc.pages[1].elements[&31].payload {
            ElementPayload::TextFrame {
                text,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*flow_prev, Some(30));
                assert_eq!(*flow_next, Some(32));
                assert_eq!(text, "");
            }
            _ => panic!("expected text frame"),
        }
        match &doc.pages[2].elements[&32].payload {
            ElementPayload::TextFrame {
                text,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*flow_prev, Some(31));
                assert_eq!(*flow_next, None);
                assert_eq!(text, "");
            }
            _ => panic!("expected text frame"),
        }
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn v16_paragraph_style_links_repair_validate_and_delete() {
        let mut doc = blank_doc();
        let body_id = doc.upsert_text_style("Body", &heading_style());
        let mut frame = text_element(1, "Body text", 200.0, 60.0);
        set_frame_extras(&mut frame, Some(body_id), Vec::new(), false, None, None);
        doc.pages[0].elements.insert(1, frame);
        let mut master_frame = text_element(10, "Master text", 200.0, 60.0);
        set_frame_extras(
            &mut master_frame,
            Some(body_id),
            Vec::new(),
            false,
            None,
            None,
        );
        doc.master_page.elements.insert(10, master_frame);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_ok());
        doc.repair_loaded_document().unwrap();
        assert_eq!(paragraph_of(&doc, 1), Some(body_id));
        assert_eq!(paragraph_of_master(&doc, 10), Some(body_id));

        // Missing/zero links: validation rejects, repair clears (page and master).
        let mut doc = blank_doc();
        let mut bad = text_element(1, "Bad link", 200.0, 60.0);
        set_frame_extras(&mut bad, Some(42), Vec::new(), false, None, None);
        doc.pages[0].elements.insert(1, bad);
        let mut zero = text_element(2, "Zero link", 200.0, 60.0);
        set_frame_extras(&mut zero, Some(0), Vec::new(), false, None, None);
        doc.pages[0].elements.insert(2, zero);
        let mut master_bad = text_element(10, "Master bad", 200.0, 60.0);
        set_frame_extras(&mut master_bad, Some(42), Vec::new(), false, None, None);
        doc.master_page.elements.insert(10, master_bad);
        sync_next_element_id(&mut doc);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("paragraph_style_id"), "unexpected: {err}");
        doc.repair_loaded_document().unwrap();
        assert_eq!(paragraph_of(&doc, 1), None);
        assert_eq!(paragraph_of(&doc, 2), None);
        assert_eq!(paragraph_of_master(&doc, 10), None);
        assert!(doc.validate_for_save().is_ok());

        // Deleting a paragraph style unlinks frames on pages and master; explicit TextStyle stays.
        let mut doc = blank_doc();
        let style_id = doc.upsert_text_style("Body", &heading_style());
        let mut frame = text_element(1, "Body text", 200.0, 60.0);
        if let ElementPayload::TextFrame { style, .. } = &mut frame.payload {
            *style = heading_style(); // the app applies the paragraph style and sets the link
        }
        set_frame_extras(&mut frame, Some(style_id), Vec::new(), false, None, None);
        doc.pages[0].elements.insert(1, frame);
        let mut master_frame = text_element(10, "Master text", 200.0, 60.0);
        set_frame_extras(
            &mut master_frame,
            Some(style_id),
            Vec::new(),
            false,
            None,
            None,
        );
        doc.master_page.elements.insert(10, master_frame);
        sync_next_element_id(&mut doc);
        assert!(doc.delete_text_style(style_id));
        assert!(!doc.delete_text_style(style_id));
        assert_eq!(paragraph_of(&doc, 1), None);
        assert_eq!(paragraph_of_master(&doc, 10), None);
        assert!(doc.validate_for_save().is_ok());
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::TextFrame { style, .. } => assert_eq!(style.font_size, 24.0),
            _ => panic!("expected text frame"),
        }
    }

    #[test]
    fn v16_paste_sanitizers_normalize_runs_and_reconcile_style_refs() {
        let mut target = blank_doc();
        let body_id = target.upsert_text_style("Body", &TextStyle::default());
        let emph_id = target.upsert_character_style(
            "Emphasis",
            &CharacterStyleOverrides {
                italic: Some(true),
                ..Default::default()
            },
        );
        assert_eq!((body_id, emph_id), (1, 1));

        // Pasted JSON: valid style refs + stale flow links. Flow links are cleared; refs kept.
        let mut pasted = text_element(77, "Hello world", 200.0, 80.0);
        set_frame_extras(
            &mut pasted,
            Some(body_id),
            vec![TextStyleRun {
                start: 0,
                end: 5,
                style_id: emph_id,
            }],
            true,
            Some(1),
            Some(2),
        );
        let raw = serde_json::to_string(&pasted).unwrap();
        let parsed = target.parse_pasted_elements_json(&raw).unwrap().unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(
            parsed[0].id, 77,
            "IDs are left untouched for the caller to reassign"
        );
        match &parsed[0].payload {
            ElementPayload::TextFrame {
                paragraph_style_id,
                runs,
                hyphenate,
                flow_prev,
                flow_next,
                ..
            } => {
                assert_eq!(*paragraph_style_id, Some(body_id));
                assert_eq!(runs_shape(runs), vec![(0, 5, emph_id)]);
                assert!(*hyphenate);
                assert_eq!(*flow_prev, None);
                assert_eq!(*flow_next, None);
            }
            _ => panic!("expected text frame"),
        }

        // Foreign style references are dropped; known ranges remain.
        let mut foreign = text_element(78, "Hello world", 200.0, 80.0);
        set_frame_extras(
            &mut foreign,
            Some(999),
            vec![
                TextStyleRun {
                    start: 0,
                    end: 5,
                    style_id: 999,
                },
                TextStyleRun {
                    start: 6,
                    end: 11,
                    style_id: emph_id,
                },
            ],
            false,
            None,
            None,
        );
        let parsed = target
            .parse_pasted_elements_json(&serde_json::to_string(&foreign).unwrap())
            .unwrap()
            .unwrap();
        match &parsed[0].payload {
            ElementPayload::TextFrame {
                paragraph_style_id,
                runs,
                ..
            } => {
                assert_eq!(*paragraph_style_id, None);
                assert_eq!(runs_shape(runs), vec![(6, 11, emph_id)]);
            }
            _ => panic!("expected text frame"),
        }

        // A missing style must not win an overlap over a valid style: references are reconciled
        // before structural clamping resolves overlapping ranges.
        let mut overlap = text_element(79, "Hello world", 200.0, 80.0);
        set_frame_extras(
            &mut overlap,
            None,
            vec![
                TextStyleRun {
                    start: 0,
                    end: 5,
                    style_id: emph_id,
                },
                TextStyleRun {
                    start: 0,
                    end: 5,
                    style_id: 999,
                },
            ],
            false,
            None,
            None,
        );
        let parsed = target
            .parse_pasted_elements_json(&serde_json::to_string(&overlap).unwrap())
            .unwrap()
            .unwrap();
        match &parsed[0].payload {
            ElementPayload::TextFrame { runs, .. } => {
                assert_eq!(runs_shape(runs), vec![(0, 5, emph_id)]);
            }
            _ => panic!("expected text frame"),
        }

        // Standalone sanitizer normalizes unsorted/overlapping/mid-character runs and clears flow
        // links, but cannot know target-document styles.
        let mut raw_frame = text_element(0, "αβ", 100.0, 40.0);
        set_frame_extras(
            &mut raw_frame,
            Some(5),
            vec![
                TextStyleRun {
                    start: 3,
                    end: 4,
                    style_id: 2,
                },
                TextStyleRun {
                    start: 1,
                    end: 3,
                    style_id: 1,
                },
                TextStyleRun {
                    start: 0,
                    end: 2,
                    style_id: 2,
                },
            ],
            false,
            Some(7),
            Some(8),
        );
        let mut clean = sanitize_pasted_element(raw_frame).unwrap();
        match &clean.payload {
            ElementPayload::TextFrame {
                runs,
                flow_prev,
                flow_next,
                paragraph_style_id,
                ..
            } => {
                // "αβ" is 4 bytes (boundaries 0, 2, 4): 3..4 -> 2..4, 1..3 -> 0..2; last-wins
                // leaves both halves with style 2, which then merge.
                assert_eq!(runs_shape(runs), vec![(0, 4, 2)]);
                assert_eq!(*flow_prev, None);
                assert_eq!(*flow_next, None);
                assert_eq!(*paragraph_style_id, Some(5));
            }
            _ => panic!("expected text frame"),
        }

        // Reconcile against the target document before inserting: unknown paragraph/character
        // references are dropped so the saved document stays valid.
        clean.id = 50;
        target.sanitize_text_style_references_in_element(&mut clean);
        match &clean.payload {
            ElementPayload::TextFrame {
                runs,
                paragraph_style_id,
                ..
            } => {
                assert_eq!(*paragraph_style_id, None);
                assert!(runs.is_empty());
            }
            _ => panic!("expected text frame"),
        }
        target.next_element_id = 51;
        target.pages[0].elements.insert(50, clean);
        assert!(target.validate_for_save().is_ok());
    }

    #[test]
    fn v16_templates_initialize_character_styles_and_validate() {
        for (label, mut doc) in [
            ("blank", blank_doc()),
            ("brochure", PublisherDocument::create_brochure_template()),
            ("tent card", PublisherDocument::create_tent_card_flyer()),
            (
                "business card",
                PublisherDocument::create_business_card_matrix(),
            ),
            ("decal", PublisherDocument::create_decal_template()),
        ] {
            assert!(
                doc.character_styles.is_empty(),
                "{label}: character styles must start empty"
            );
            assert_eq!(doc.next_character_style_id(), 1, "{label}");
            doc.repair_loaded_document().unwrap();
            assert!(
                doc.validate_for_save().is_ok(),
                "{label}: template must validate after repair"
            );
            let value: serde_json::Value =
                serde_json::from_str(&doc.content_json(&PrintSetupSettings::default())).unwrap();
            assert_eq!(
                value["character_styles"],
                serde_json::json!([]),
                "{label}: content_json must include character_styles"
            );
        }
    }

    // ------------------------------------------------------------------
    // v1.6 table model additions: merged cells + per-cell formats
    // ------------------------------------------------------------------

    fn merge(
        row: usize,
        col: usize,
        row_span: usize,
        col_span: usize,
    ) -> crate::table_ops::MergedCell {
        crate::table_ops::MergedCell {
            row,
            col,
            row_span,
            col_span,
        }
    }

    fn cell_format(
        row: usize,
        col: usize,
        format: crate::table_ops::TableCellFormat,
    ) -> crate::table_ops::TableCellFormatEntry {
        crate::table_ops::TableCellFormatEntry { row, col, format }
    }

    fn bold_format() -> crate::table_ops::TableCellFormat {
        crate::table_ops::TableCellFormat {
            bold: true,
            ..Default::default()
        }
    }

    fn italic_format() -> crate::table_ops::TableCellFormat {
        crate::table_ops::TableCellFormat {
            italic: true,
            ..Default::default()
        }
    }

    fn underline_format() -> crate::table_ops::TableCellFormat {
        crate::table_ops::TableCellFormat {
            underline: true,
            ..Default::default()
        }
    }

    /// Build a one-table document whose cells are `r{row}c{col}`; cells covered by the normalized
    /// merges are cleared (so the document is valid apart from the supplied raw merges/formats).
    fn table_doc(
        rows: usize,
        cols: usize,
        merges: Vec<crate::table_ops::MergedCell>,
        formats: Vec<crate::table_ops::TableCellFormatEntry>,
    ) -> PublisherDocument {
        let mut cells: Vec<Vec<String>> = (0..rows)
            .map(|row| (0..cols).map(|col| format!("r{row}c{col}")).collect())
            .collect();
        let normalized = crate::table_ops::normalize_merges(rows, cols, &merges);
        for (row, col) in table_merge_covered_cells(rows, cols, &normalized) {
            cells[row][col].clear();
        }
        let mut elem = table_element(1, rows, cols, cells, vec![50.0; cols], vec![20.0; rows]);
        if let ElementPayload::Table {
            merged_cells,
            cell_formats,
            ..
        } = &mut elem.payload
        {
            *merged_cells = merges;
            *cell_formats = formats;
        }
        let mut doc = blank_doc();
        doc.pages[0].elements.insert(1, elem);
        sync_next_element_id(&mut doc);
        doc
    }

    #[test]
    fn v16_legacy_table_payload_without_merge_or_format_fields_loads() {
        let legacy = serde_json::json!({
            "Table": {
                "rows": 2,
                "cols": 2,
                "cells": [["a", "b"], ["c", "d"]],
                "col_widths": [50.0, 50.0],
                "row_heights": [20.0, 20.0]
            }
        });
        let payload: ElementPayload = serde_json::from_value(legacy).unwrap();
        match payload {
            ElementPayload::Table {
                merged_cells,
                cell_formats,
                rows,
                cols,
                ..
            } => {
                assert_eq!((rows, cols), (2, 2));
                assert!(merged_cells.is_empty());
                assert!(cell_formats.is_empty());
            }
            _ => panic!("expected table"),
        }

        // A whole legacy document (table without the new fields) loads, repairs and validates.
        let legacy_doc = serde_json::json!({
            "pages": [{"id": 1, "name": "Page 1", "elements": {"1": {
                "id": 1, "name": "Table 1", "x": 0.0, "y": 0.0, "width": 100.0, "height": 40.0,
                "payload": {"Table": {
                    "rows": 2, "cols": 2,
                    "cells": [["a", "b"], ["c", "d"]],
                    "col_widths": [50.0, 50.0],
                    "row_heights": [20.0, 20.0]
                }}
            }}}],
            "master_page": {"id": 0, "name": "Master", "elements": {}}
        });
        let mut doc: PublisherDocument = serde_json::from_value(legacy_doc).unwrap();
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table {
                merged_cells,
                cell_formats,
                cells,
                ..
            } => {
                assert!(merged_cells.is_empty());
                assert!(cell_formats.is_empty());
                assert_eq!(cells[0][0], "a");
            }
            _ => panic!("expected table"),
        }
    }

    #[test]
    fn table_header_rows_serde_default_roundtrip_validation_and_clamp() {
        // Legacy payloads without header_rows load as zero.
        let legacy = serde_json::json!({
            "Table": {
                "rows": 2,
                "cols": 2,
                "cells": [["a", "b"], ["c", "d"]],
                "col_widths": [50.0, 50.0],
                "row_heights": [20.0, 20.0]
            }
        });
        let payload: ElementPayload = serde_json::from_value(legacy).unwrap();
        match payload {
            ElementPayload::Table { header_rows, .. } => {
                assert_eq!(header_rows, 0, "missing header_rows must default to 0");
            }
            _ => panic!("expected table"),
        }

        // The persisted value round-trips through document JSON.
        let mut doc = table_doc(3, 2, vec![], vec![]);
        if let ElementPayload::Table { header_rows, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *header_rows = 2;
        }
        let json = serde_json::to_string(&doc).unwrap();
        assert!(json.contains("\"header_rows\":2"), "{json}");
        let loaded: PublisherDocument = serde_json::from_str(&json).unwrap();
        match &loaded.pages[0].elements[&1].payload {
            ElementPayload::Table { header_rows, .. } => assert_eq!(*header_rows, 2),
            _ => panic!("expected table"),
        }

        // Validation rejects an oversized count; repair clamps it to the row count.
        let mut doc = table_doc(2, 2, vec![], vec![]);
        if let ElementPayload::Table { header_rows, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *header_rows = 5;
        }
        let error = doc.validate_for_save().unwrap_err();
        assert!(error.contains("header rows"), "{error}");
        doc.repair_loaded_document().unwrap();
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table { header_rows, .. } => assert_eq!(*header_rows, 2),
            _ => panic!("expected table"),
        }
        assert!(doc.validate_for_save().is_ok());

        // A legacy whole document without the field loads, repairs and validates unchanged with
        // zero repeated header rows.
        let legacy_doc = serde_json::json!({
            "pages": [{"id": 1, "name": "Page 1", "elements": {"1": {
                "id": 1, "name": "Table 1", "x": 0.0, "y": 0.0, "width": 100.0, "height": 40.0,
                "payload": {"Table": {
                    "rows": 2, "cols": 2,
                    "cells": [["a", "b"], ["c", "d"]],
                    "col_widths": [50.0, 50.0],
                    "row_heights": [20.0, 20.0]
                }}
            }}}],
            "master_page": {"id": 0, "name": "Master", "elements": {}}
        });
        let mut legacy_doc: PublisherDocument = serde_json::from_value(legacy_doc).unwrap();
        legacy_doc.repair_loaded_document().unwrap();
        match &legacy_doc.pages[0].elements[&1].payload {
            ElementPayload::Table { header_rows, .. } => assert_eq!(*header_rows, 0),
            _ => panic!("expected table"),
        }
        assert!(legacy_doc.validate_for_save().is_ok());
    }

    #[test]
    fn table_auto_row_heights_serde_default_roundtrip_and_repair_refreshes() {
        // Legacy payloads without the field load as off and serialize it away again.
        let legacy = serde_json::json!({
            "Table": {
                "rows": 1,
                "cols": 1,
                "cells": [["x"]],
                "col_widths": [50.0],
                "row_heights": [20.0]
            }
        });
        let payload: ElementPayload = serde_json::from_value(legacy).unwrap();
        match &payload {
            ElementPayload::Table {
                auto_row_heights, ..
            } => assert!(!*auto_row_heights, "missing field must default off"),
            _ => panic!("expected table"),
        }
        let serialized = serde_json::to_value(&payload).unwrap();
        assert!(
            serialized["Table"].get("auto_row_heights").is_none(),
            "off mode stays out of legacy JSON: {serialized}"
        );

        // Explicit true round-trips and is serialized.
        let enabled: ElementPayload = serde_json::from_value(serde_json::json!({
            "Table": {
                "rows": 1,
                "cols": 1,
                "cells": [["x"]],
                "col_widths": [50.0],
                "row_heights": [20.0],
                "auto_row_heights": true
            }
        }))
        .unwrap();
        match &enabled {
            ElementPayload::Table {
                auto_row_heights, ..
            } => assert!(*auto_row_heights),
            _ => panic!("expected table"),
        }
        let serialized = serde_json::to_string(&enabled).unwrap();
        assert!(
            serialized.contains("\"auto_row_heights\":true"),
            "{serialized}"
        );

        // A non-boolean value is rejected by serde rather than silently coerced.
        let bad = serde_json::json!({
            "Table": {
                "rows": 1,
                "cols": 1,
                "cells": [["x"]],
                "col_widths": [50.0],
                "row_heights": [20.0],
                "auto_row_heights": "yes"
            }
        });
        assert!(serde_json::from_value::<ElementPayload>(bad).is_err());

        // Repair refreshes stale auto-mode heights and frame height; a legacy table keeps its
        // stored heights exactly.
        let mut doc = table_doc(1, 1, vec![], vec![]);
        {
            let elem = doc.pages[0].elements.get_mut(&1).unwrap();
            elem.height = 5.0;
            if let ElementPayload::Table {
                cells,
                row_heights,
                auto_row_heights,
                ..
            } = &mut elem.payload
            {
                cells[0][0] = "word ".repeat(60);
                *row_heights = vec![5.0];
                *auto_row_heights = true;
            }
        }
        doc.repair_loaded_document().unwrap();
        let repaired = &doc.pages[0].elements[&1];
        let (heights, auto) = match &repaired.payload {
            ElementPayload::Table {
                row_heights,
                auto_row_heights,
                ..
            } => (row_heights.clone(), *auto_row_heights),
            _ => panic!("expected table"),
        };
        assert!(auto, "repair must preserve the mode flag");
        assert!(heights[0] > 5.0, "{heights:?}");
        assert!(
            (repaired.height - heights.iter().sum::<f32>()).abs() < 0.01,
            "frame height {} must equal the row sum {:?}",
            repaired.height,
            heights
        );
        assert!(doc.validate_for_save().is_ok());

        // A legacy table with valid but generous stored heights is not resized by repair.
        let mut legacy_doc = table_doc(1, 1, vec![], vec![]);
        let legacy_elem = legacy_doc.pages[0].elements.get_mut(&1).unwrap();
        if let ElementPayload::Table { row_heights, .. } = &mut legacy_elem.payload {
            *row_heights = vec![99.0];
        }
        legacy_doc.repair_loaded_document().unwrap();
        assert_eq!(
            match &legacy_doc.pages[0].elements[&1].payload {
                ElementPayload::Table { row_heights, .. } => row_heights.clone(),
                _ => panic!("expected table"),
            },
            vec![99.0]
        );
    }

    #[test]
    fn v16_table_merges_and_formats_roundtrip_and_content_json() {
        let doc = table_doc(
            3,
            3,
            vec![merge(0, 0, 2, 3), merge(2, 0, 1, 2)],
            vec![
                cell_format(0, 0, bold_format()),
                cell_format(2, 2, italic_format()),
            ],
        );
        assert!(doc.validate_for_save().is_ok());

        let json = serde_json::to_string(&doc).unwrap();
        let mut loaded: PublisherDocument = serde_json::from_str(&json).unwrap();
        loaded.repair_loaded_document().unwrap();
        assert!(loaded.validate_for_save().is_ok());
        let original = serde_json::to_value(&doc).unwrap();
        let roundtripped = serde_json::to_value(&loaded).unwrap();
        assert_eq!(roundtripped["pages"], original["pages"]);
        match &loaded.pages[0].elements[&1].payload {
            ElementPayload::Table {
                merged_cells,
                cell_formats,
                ..
            } => {
                assert_eq!(merged_cells, &vec![merge(0, 0, 2, 3), merge(2, 0, 1, 2)]);
                assert_eq!(
                    cell_formats,
                    &vec![
                        cell_format(0, 0, bold_format()),
                        cell_format(2, 2, italic_format())
                    ]
                );
            }
            _ => panic!("expected table"),
        }

        // content_json includes merged_cells and cell_formats; changing either dirties it.
        let settings = PrintSetupSettings::default();
        let baseline = doc.content_json(&settings);
        let value: serde_json::Value = serde_json::from_str(&baseline).unwrap();
        let payload = &value["pages"][0]["elements"]["1"]["payload"]["Table"];
        assert_eq!(
            payload["merged_cells"],
            serde_json::json!([
                {"row": 0, "col": 0, "row_span": 2, "col_span": 3},
                {"row": 2, "col": 0, "row_span": 1, "col_span": 2}
            ])
        );
        assert_eq!(payload["cell_formats"][0]["row"], 0);
        assert_eq!(payload["cell_formats"][0]["col"], 0);
        assert_eq!(payload["cell_formats"][0]["format"]["bold"], true);
        assert_eq!(payload["cell_formats"][1]["row"], 2);
        assert_eq!(payload["cell_formats"][1]["col"], 2);
        assert_eq!(payload["cell_formats"][1]["format"]["italic"], true);

        let mut changed = doc.clone();
        if let ElementPayload::Table { merged_cells, .. } =
            &mut changed.pages[0].elements.get_mut(&1).unwrap().payload
        {
            merged_cells.clear();
        }
        assert_ne!(changed.content_json(&settings), baseline);
        let mut changed = doc.clone();
        if let ElementPayload::Table { cell_formats, .. } =
            &mut changed.pages[0].elements.get_mut(&1).unwrap().payload
        {
            cell_formats.clear();
        }
        assert_ne!(changed.content_json(&settings), baseline);
    }

    #[test]
    fn v16_repair_normalizes_table_merges_formats_and_clears_covered_cells() {
        let mut doc = blank_doc();
        let cells: Vec<Vec<String>> = (0..3)
            .map(|row| (0..3).map(|col| format!("r{row}c{col}")).collect())
            .collect();
        let mut elem = table_element(1, 3, 3, cells, vec![50.0; 3], vec![20.0; 3]);
        if let ElementPayload::Table {
            merged_cells,
            cell_formats,
            ..
        } = &mut elem.payload
        {
            *merged_cells = vec![
                merge(0, 0, 2, 2),
                merge(0, 0, 2, 3), // larger area wins over the 2x2 above
                merge(2, 2, 5, 5), // clamps to 1x1 -> dropped
                merge(1, 1, 1, 1), // 1x1 -> dropped
                merge(2, 0, 1, 2),
            ];
            *cell_formats = vec![
                cell_format(2, 2, bold_format()),
                cell_format(0, 0, bold_format()),
                cell_format(0, 1, italic_format()), // covered -> dropped
                cell_format(1, 1, underline_format()), // covered -> dropped
                cell_format(1, 2, italic_format()), // covered -> dropped
                cell_format(2, 0, crate::table_ops::TableCellFormat::default()), // default -> dropped
                cell_format(2, 2, italic_format()), // duplicate last-wins
                cell_format(9, 9, bold_format()),   // out of bounds -> dropped
            ];
        }
        doc.pages[0].elements.insert(1, elem);
        sync_next_element_id(&mut doc);
        assert!(doc.validate_for_save().is_err());
        doc.repair_loaded_document().unwrap();
        assert!(doc.validate_for_save().is_ok());
        match &doc.pages[0].elements[&1].payload {
            ElementPayload::Table {
                merged_cells,
                cell_formats,
                cells,
                ..
            } => {
                assert_eq!(merged_cells, &vec![merge(0, 0, 2, 3), merge(2, 0, 1, 2)]);
                assert_eq!(
                    cell_formats,
                    &vec![
                        cell_format(0, 0, bold_format()),
                        cell_format(2, 2, italic_format())
                    ]
                );
                let expected = [["r0c0", "", ""], ["", "", ""], ["r2c0", "", "r2c2"]];
                for (row, expected_row) in expected.iter().enumerate() {
                    for (col, expected_text) in expected_row.iter().enumerate() {
                        assert_eq!(
                            cells[row][col], *expected_text,
                            "cell ({row}, {col}) after merge repair"
                        );
                    }
                }
            }
            _ => panic!("expected table"),
        }

        // Repair is idempotent.
        let snapshot = serde_json::to_value(&doc.pages).unwrap();
        doc.repair_loaded_document().unwrap();
        assert_eq!(serde_json::to_value(&doc.pages).unwrap(), snapshot);
    }

    #[test]
    fn v16_table_merge_and_format_validation_rejects_broken_data() {
        // Baseline: a valid merge/format table passes.
        let valid = table_doc(
            3,
            3,
            vec![merge(0, 0, 2, 2)],
            vec![
                cell_format(0, 0, bold_format()),
                cell_format(2, 2, italic_format()),
            ],
        );
        assert!(valid.validate_for_save().is_ok());

        // Overlapping merges.
        let doc = table_doc(3, 3, vec![merge(0, 0, 2, 2), merge(1, 1, 2, 2)], vec![]);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("overlap"), "unexpected error: {err}");

        // Origin outside the table.
        let doc = table_doc(3, 3, vec![merge(3, 0, 2, 2)], vec![]);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("outside"), "unexpected error: {err}");

        // Merge extending past the table edge.
        let doc = table_doc(3, 3, vec![merge(1, 1, 3, 2)], vec![]);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("extends outside"), "unexpected error: {err}");

        // Stored 1x1 merge.
        let doc = table_doc(3, 3, vec![merge(1, 1, 1, 1)], vec![]);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("1x1"), "unexpected error: {err}");

        // Non-overlapping merges stored unsorted.
        let doc = table_doc(3, 3, vec![merge(2, 0, 1, 2), merge(0, 0, 2, 2)], vec![]);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("sorted"), "unexpected error: {err}");

        // Covered cell still contains text.
        let mut doc = table_doc(3, 3, vec![merge(0, 0, 2, 2)], vec![]);
        if let ElementPayload::Table { cells, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            cells[0][1] = "stray".to_string();
        }
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("must be empty"), "unexpected error: {err}");

        // Format entry outside the table.
        let doc = table_doc(3, 3, vec![], vec![cell_format(5, 0, bold_format())]);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("outside"), "unexpected error: {err}");

        // Stored default format entry.
        let doc = table_doc(
            3,
            3,
            vec![],
            vec![cell_format(
                1,
                1,
                crate::table_ops::TableCellFormat::default(),
            )],
        );
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("default format"), "unexpected error: {err}");

        // Duplicate format entries.
        let doc = table_doc(
            3,
            3,
            vec![],
            vec![
                cell_format(1, 1, bold_format()),
                cell_format(1, 1, italic_format()),
            ],
        );
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("duplicate"), "unexpected error: {err}");

        // Unsorted format entries.
        let doc = table_doc(
            3,
            3,
            vec![],
            vec![
                cell_format(2, 2, italic_format()),
                cell_format(0, 0, bold_format()),
            ],
        );
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("not sorted"), "unexpected error: {err}");

        // Format targeting a merged-away (covered) cell.
        let doc = table_doc(
            3,
            3,
            vec![merge(0, 0, 2, 2)],
            vec![cell_format(0, 1, bold_format())],
        );
        let err = doc.validate_for_save().unwrap_err();
        assert!(
            err.contains("covered by a merged cell"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn v16_sanitize_pasted_table_normalizes_merges_and_formats() {
        let make_table = |rows: usize, cols: usize| {
            let cells: Vec<Vec<String>> = (0..rows)
                .map(|row| {
                    (0..cols)
                        .map(|col| format!("r{row}c{col}"))
                        .collect::<Vec<_>>()
                })
                .collect();
            let mut elem = table_element(1, rows, cols, cells, vec![50.0; cols], vec![20.0; rows]);
            if let ElementPayload::Table {
                merged_cells,
                cell_formats,
                ..
            } = &mut elem.payload
            {
                *merged_cells = vec![merge(0, 0, 2, 2), merge(1, 1, 1, 1)];
                *cell_formats = vec![
                    cell_format(1, 1, bold_format()), // covered -> dropped
                    cell_format(5, 5, bold_format()), // out of range -> dropped
                    cell_format(0, 0, crate::table_ops::TableCellFormat::default()), // overwritten below
                    cell_format(0, 0, italic_format()), // origin -> kept
                ];
            }
            elem
        };
        let raw = make_table(2, 2);
        let clean = sanitize_pasted_element(raw.clone()).unwrap();
        let check = |payload: &ElementPayload| match payload {
            ElementPayload::Table {
                merged_cells,
                cell_formats,
                cells,
                ..
            } => {
                assert_eq!(merged_cells, &vec![merge(0, 0, 2, 2)]);
                assert_eq!(cell_formats, &vec![cell_format(0, 0, italic_format())]);
                let expected = [["r0c0", ""], ["", ""]];
                for (row, expected_row) in expected.iter().enumerate() {
                    for (col, expected_text) in expected_row.iter().enumerate() {
                        assert_eq!(cells[row][col], *expected_text);
                    }
                }
            }
            _ => panic!("expected table"),
        };
        check(&clean.payload);

        // The document-aware paste parser normalizes too (and reconciles text-style refs).
        let target = blank_doc();
        let parsed = target
            .parse_pasted_elements_json(&serde_json::to_string(&raw).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(parsed.len(), 1);
        check(&parsed[0].payload);
    }

    #[test]
    fn text_wrap_settings_defaults_serialize_and_sanitize() {
        // Old documents without the field parse with defaults (mode None, 6pt distances).
        let mut elem = text_element(1, "hello", 100.0, 50.0);
        let mut value = serde_json::to_value(&elem).unwrap();
        value.as_object_mut().unwrap().remove("text_wrap");
        let parsed: LayoutElement = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.text_wrap, TextWrapSettings::default());
        assert_eq!(parsed.text_wrap.mode, TextWrapMode::None);
        assert_eq!(parsed.text_wrap.side, TextWrapSide::BothSides);
        assert_eq!(parsed.text_wrap.top_pt, DEFAULT_TEXT_WRAP_DISTANCE_PT);
        assert!(!parsed.text_wrap.is_obstacle());

        // Settings round-trip through JSON.
        elem.text_wrap = TextWrapSettings {
            mode: TextWrapMode::Tight,
            side: TextWrapSide::LargestGap,
            top_pt: 1.0,
            bottom_pt: 2.0,
            left_pt: 3.0,
            right_pt: 4.0,
        };
        let json = serde_json::to_string(&elem).unwrap();
        let back: LayoutElement = serde_json::from_str(&json).unwrap();
        assert_eq!(back.text_wrap, elem.text_wrap);
        assert!(back.text_wrap.is_obstacle());

        // Negative/non-finite distances are sanitized by repair instead of rejecting the project.
        let mut doc = blank_doc();
        let mut elem2 = text_element(2, "x", 50.0, 30.0);
        elem2.text_wrap = TextWrapSettings {
            mode: TextWrapMode::Square,
            side: TextWrapSide::BothSides,
            top_pt: -5.0,
            bottom_pt: f32::NAN,
            left_pt: f32::INFINITY,
            right_pt: 50_000.0,
        };
        doc.pages[0].elements.insert(2, elem2);
        doc.repair_loaded_document().unwrap();
        let repaired = &doc.pages[0].elements[&2].text_wrap;
        assert_eq!(repaired.mode, TextWrapMode::Square);
        assert_eq!(repaired.top_pt, 0.0);
        assert_eq!(repaired.bottom_pt, 0.0);
        assert_eq!(repaired.left_pt, 0.0);
        assert_eq!(repaired.right_pt, MAX_TEXT_WRAP_DISTANCE_PT);

        // Saving still refuses non-finite distances (never writes non-finite values).
        let mut invalid = text_element(3, "x", 20.0, 20.0);
        invalid.text_wrap.top_pt = f32::NAN;
        doc.pages[0].elements.insert(3, invalid);
        assert!(doc.validate_for_save().is_err());
    }

    // ------------------------------------------------------------------
    // Paragraph spacing style fields
    // ------------------------------------------------------------------

    #[test]
    fn paragraph_spacing_style_serde_defaults_roundtrip_and_overrides() {
        // Older files omit both fields: they load as zero and keep the legacy layout.
        let legacy: TextStyle = serde_json::from_str(r#"{"font_size": 14.0}"#).unwrap();
        assert_eq!(legacy.space_before_pt, 0.0);
        assert_eq!(legacy.space_after_pt, 0.0);
        let default = TextStyle::default();
        assert_eq!(default.space_before_pt, 0.0);
        assert_eq!(default.space_after_pt, 0.0);

        let parsed: TextStyle =
            serde_json::from_str(r#"{"space_before_pt": 8.5, "space_after_pt": 3.25}"#).unwrap();
        assert_eq!(parsed.space_before_pt, 8.5);
        assert_eq!(parsed.space_after_pt, 3.25);
        let value = serde_json::to_value(&parsed).unwrap();
        let roundtrip: TextStyle = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, parsed);
        assert_eq!(
            serde_json::to_value(&roundtrip).unwrap()["space_after_pt"],
            serde_json::json!(3.25)
        );

        // Older override masks have no spacing bits, which default to inherited (false).
        let legacy_mask: TextStyleOverrides = serde_json::from_str("{}").unwrap();
        assert!(!legacy_mask.space_before_pt);
        assert!(!legacy_mask.space_after_pt);

        // The mask is derived from effective values: differing spacing fields become overrides.
        let mut parent = TextStyle::default();
        parent.space_before_pt = 6.0;
        parent.space_after_pt = 12.0;
        let mut child = parent.clone();
        child.space_after_pt = 24.0;
        let mask = TextStyleOverrides::overrides_from(&parent, &child);
        assert!(!mask.space_before_pt);
        assert!(mask.space_after_pt);
        assert_eq!(mask.count(), 1);
        let mut rounded = serde_json::to_value(mask).unwrap();
        rounded["space_before_pt"] = serde_json::json!(true);
        let mask_back: TextStyleOverrides = serde_json::from_value(rounded).unwrap();
        assert!(mask_back.space_before_pt && mask_back.space_after_pt);
    }

    #[test]
    fn paragraph_spacing_inherits_propagates_and_refreshes_linked_frames() {
        let mut doc = blank_doc();
        let mut parent_style = TextStyle::default();
        parent_style.space_before_pt = 6.0;
        parent_style.space_after_pt = 12.0;
        let parent_id = doc.upsert_text_style("Body", &parent_style);
        let mut child_style = parent_style.clone();
        child_style.space_after_pt = 24.0;
        child_style.italic = true;
        let child_id = doc.upsert_text_style("Quote", &child_style);

        // Linking the child to the parent derives override bits from the effective look: equal
        // space-before inherits, differing space-after stays an override.
        let report = doc
            .set_text_style_based_on(child_id, Some(parent_id))
            .unwrap();
        assert!(report.definition_changed);
        let child = doc.text_style_by_id(child_id).unwrap();
        assert!(!child.overrides.space_before_pt);
        assert!(child.overrides.space_after_pt);
        assert_eq!(child.style.space_before_pt, 6.0);
        assert_eq!(child.style.space_after_pt, 24.0);

        // A frame linked to the child style follows both its own override and inherited changes.
        let mut frame = text_element(10, "Hello", 100.0, 50.0);
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut frame.payload
        {
            *paragraph_style_id = Some(child_id);
        }
        doc.pages[0].elements.insert(10, frame);

        let mut updated_parent = parent_style.clone();
        updated_parent.space_before_pt = 18.0;
        let report = doc
            .update_text_style_definition(parent_id, &updated_parent)
            .unwrap();
        assert!(report.definition_changed);
        assert!(report.frames_changed >= 1);

        let parent = doc.text_style_by_id(parent_id).unwrap();
        assert_eq!(parent.style.space_before_pt, 18.0);
        let parent_space_after = parent.style.space_after_pt;
        let child = doc.text_style_by_id(child_id).unwrap();
        assert_eq!(child.style.space_before_pt, 18.0, "inherited field updates");
        assert_eq!(child.style.space_after_pt, 24.0, "override field is kept");
        assert!(!child.overrides.space_before_pt);
        assert!(child.overrides.space_after_pt);
        let ElementPayload::TextFrame { style, .. } = &doc.pages[0].elements[&10].payload else {
            panic!("expected TextFrame");
        };
        assert_eq!(style.space_before_pt, 18.0);
        assert_eq!(style.space_after_pt, 24.0);

        // Setting the child's space-after back to the parent value clears that override bit.
        let mut back_to_parent = child.style.clone();
        back_to_parent.space_after_pt = parent_space_after;
        let report = doc
            .update_text_style_definition(child_id, &back_to_parent)
            .unwrap();
        assert!(report.definition_changed);
        let child = doc.text_style_by_id(child_id).unwrap();
        assert!(!child.overrides.space_after_pt);
        assert_eq!(child.style.space_after_pt, parent_space_after);
    }

    #[test]
    fn paragraph_spacing_style_repair_clamps_and_validation_rejects_nonfinite() {
        let mut wild = TextStyle::default();
        wild.space_before_pt = 1.0e9;
        wild.space_after_pt = -5.0;
        let mut doc = blank_doc();
        let id = doc.upsert_text_style("Wild", &wild);
        let stored = doc.text_style_by_id(id).unwrap();
        assert_eq!(stored.style.space_before_pt, MAX_TEXT_PARAGRAPH_SPACE_PT);
        assert_eq!(stored.style.space_after_pt, 0.0);

        // Non-finite spacing is rejected up front, exactly like the other TextStyle numeric
        // fields (font size, line height, outline width); it is not silently repaired.
        let mut frame = text_element(1, "Hello", 20.0, 20.0);
        if let ElementPayload::TextFrame { style, .. } = &mut frame.payload {
            style.space_before_pt = f32::NAN;
            style.space_after_pt = f32::INFINITY;
        }
        doc.pages[0].elements.insert(1, frame);
        assert!(doc.validate_for_save().is_err());
        assert!(doc.repair_loaded_document().is_err());

        // Finite out-of-range values are clamped by the repair pass.
        let mut frame = text_element(1, "Hello", 20.0, 20.0);
        if let ElementPayload::TextFrame { style, .. } = &mut frame.payload {
            style.space_before_pt = -5.0;
            style.space_after_pt = 1.0e9;
        }
        doc.pages[0].elements.insert(1, frame);
        doc.repair_loaded_document().unwrap();
        let ElementPayload::TextFrame { style, .. } = &doc.pages[0].elements[&1].payload else {
            panic!("expected TextFrame");
        };
        assert_eq!(style.space_before_pt, 0.0);
        assert_eq!(style.space_after_pt, MAX_TEXT_PARAGRAPH_SPACE_PT);
        assert!(doc.validate_for_save().is_ok());

        // apply_text_style_to_element sanitizes the spacing fields too.
        let mut clean = TextStyle::default();
        clean.space_before_pt = -1.0;
        clean.space_after_pt = 2_000.0;
        let mut target = text_element(2, "Target", 20.0, 20.0);
        assert!(apply_text_style_to_element(&mut target, &clean));
        let ElementPayload::TextFrame { style, .. } = &target.payload else {
            panic!("expected TextFrame");
        };
        assert_eq!(style.space_before_pt, 0.0);
        assert_eq!(style.space_after_pt, MAX_TEXT_PARAGRAPH_SPACE_PT);
    }

    #[test]
    fn text_style_next_style_serde_validation_and_repair() {
        let mut doc = blank_doc();
        let body = doc.upsert_text_style("Body", &TextStyle::default());
        let heading = doc.upsert_text_style(
            "Heading",
            &TextStyle {
                font_size: 24.0,
                ..Default::default()
            },
        );
        let report = doc.set_text_style_next_style(heading, Some(body)).unwrap();
        assert!(report.definition_changed);
        assert_eq!(report.linked_frames, 0);
        assert!(!report.is_noop());
        assert_eq!(
            doc.text_style_by_id(heading).unwrap().next_style_id,
            Some(body)
        );
        // Repeating the same next style is a no-op.
        let report = doc.set_text_style_next_style(heading, Some(body)).unwrap();
        assert!(!report.definition_changed);
        assert!(report.is_noop());
        // Unknown targets and missing styles are refused without changing the style list.
        let baseline = serde_json::to_value(&doc.text_styles).unwrap();
        assert_eq!(
            doc.set_text_style_next_style(heading, Some(9_999))
                .unwrap_err(),
            TextStyleManagerError::NextStyleNotFound
        );
        assert_eq!(
            doc.set_text_style_next_style(9_999, None).unwrap_err(),
            TextStyleManagerError::NotFound
        );
        assert_eq!(serde_json::to_value(&doc.text_styles).unwrap(), baseline);
        // A self-reference is allowed (e.g. Body -> Body).
        assert!(
            doc.set_text_style_next_style(body, Some(body))
                .unwrap()
                .definition_changed
        );

        // The field is serialized and old files without it load None.
        let value = serde_json::to_value(doc.text_style_by_id(heading).unwrap()).unwrap();
        assert_eq!(value["next_style_id"], serde_json::json!(body));
        let legacy: DocumentTextStyle =
            serde_json::from_str(r#"{"id": 1, "name": "Legacy"}"#).unwrap();
        assert_eq!(legacy.next_style_id, None);
        assert_eq!(legacy.based_on, None);

        // Full JSON roundtrip + repair keeps valid/self references.
        let doc_json = serde_json::to_string(&doc).unwrap();
        let mut loaded: PublisherDocument = serde_json::from_str(&doc_json).unwrap();
        loaded.repair_loaded_document().unwrap();
        assert_eq!(
            loaded.text_style_by_id(heading).unwrap().next_style_id,
            Some(body)
        );
        assert_eq!(
            loaded.text_style_by_id(body).unwrap().next_style_id,
            Some(body)
        );
        assert!(loaded.validate_for_save().is_ok());

        // A dangling reference fails save validation and is cleared by repair; valid and self
        // references survive, and repair is idempotent.
        let mut doc = blank_doc();
        let body = doc.upsert_text_style("Body", &TextStyle::default());
        let heading = doc.upsert_text_style("Heading", &TextStyle::default());
        doc.text_styles
            .iter_mut()
            .find(|style| style.id == heading)
            .unwrap()
            .next_style_id = Some(4_242);
        doc.text_styles
            .iter_mut()
            .find(|style| style.id == body)
            .unwrap()
            .next_style_id = Some(body);
        let err = doc.validate_for_save().unwrap_err();
        assert!(err.contains("next_style_id"), "{err}");
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.text_style_by_id(heading).unwrap().next_style_id, None);
        assert_eq!(
            doc.text_style_by_id(body).unwrap().next_style_id,
            Some(body)
        );
        assert!(doc.validate_for_save().is_ok());
        let normalized = serde_json::to_value(&doc.text_styles).unwrap();
        doc.repair_loaded_document().unwrap();
        assert_eq!(serde_json::to_value(&doc.text_styles).unwrap(), normalized);

        // The shared definition-update ("apply") path also clears a dangling next reference
        // instead of carrying it forward, and reports the change.
        let mut doc = blank_doc();
        doc.upsert_text_style("Body", &TextStyle::default());
        let heading = doc.upsert_text_style("Heading", &TextStyle::default());
        doc.text_styles
            .iter_mut()
            .find(|style| style.id == heading)
            .unwrap()
            .next_style_id = Some(12_345);
        let look = doc.text_style_by_id(heading).unwrap().style.clone();
        let report = doc.update_text_style_definition(heading, &look).unwrap();
        assert!(report.definition_changed);
        assert_eq!(doc.text_style_by_id(heading).unwrap().next_style_id, None);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn text_style_next_style_not_inherited_preserved_deleted_and_duplicated() {
        let mut doc = blank_doc();
        let base = doc.upsert_text_style(
            "Base",
            &TextStyle {
                font_size: 12.0,
                ..Default::default()
            },
        );
        let child = doc.upsert_text_style(
            "Child",
            &TextStyle {
                font_size: 20.0,
                bold: true,
                ..Default::default()
            },
        );
        // Make Child a based-on child of Base and give Base a next style.
        doc.set_text_style_based_on(child, Some(base)).unwrap();
        doc.set_text_style_next_style(base, Some(child)).unwrap();
        // Next style is a style-definition property, not a TextStyle field: a based-on child never
        // inherits it, even when the parent changes later.
        assert_eq!(doc.text_style_by_id(child).unwrap().next_style_id, None);
        doc.update_text_style_definition(
            base,
            &TextStyle {
                font_size: 14.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(doc.text_style_by_id(child).unwrap().next_style_id, None);
        // The combined definition/based-on/next update changes the next reference in one report
        // and rejects a missing target without mutating.
        let child_look = doc.text_style_by_id(child).unwrap().style.clone();
        let baseline = serde_json::to_value(&doc.text_styles).unwrap();
        assert_eq!(
            doc.update_text_style_definition_with_based_on_and_next_style(
                child,
                &child_look,
                Some(base),
                Some(9_999),
            )
            .unwrap_err(),
            TextStyleManagerError::NextStyleNotFound
        );
        assert_eq!(serde_json::to_value(&doc.text_styles).unwrap(), baseline);
        let report = doc
            .update_text_style_definition_with_based_on_and_next_style(
                child,
                &child_look,
                Some(base),
                Some(child),
            )
            .unwrap();
        assert!(report.definition_changed);
        assert_eq!(
            doc.text_style_by_id(child).unwrap().next_style_id,
            Some(child)
        );
        assert_eq!(doc.text_style_by_id(child).unwrap().based_on, Some(base));

        // Changing the based-on parent and editing the effective style both preserve the child's
        // own next reference; a same-name upsert updates in place and also preserves it.
        doc.set_text_style_based_on(child, None).unwrap();
        assert_eq!(
            doc.text_style_by_id(child).unwrap().next_style_id,
            Some(child)
        );
        doc.update_text_style_definition(
            child,
            &TextStyle {
                font_size: 18.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            doc.text_style_by_id(child).unwrap().next_style_id,
            Some(child)
        );
        doc.upsert_text_style("Child", &TextStyle::default());
        assert_eq!(
            doc.text_style_by_id(child).unwrap().next_style_id,
            Some(child)
        );

        // Duplicate copies the next reference as-is (not remapped) and remains standalone.
        let copy = doc.duplicate_text_style(child).unwrap();
        assert_eq!(
            doc.text_style_by_id(copy).unwrap().next_style_id,
            Some(child),
            "a child self-reference in the duplicate still points at the original style"
        );
        assert_eq!(doc.text_style_by_id(copy).unwrap().based_on, None);
        let base_copy = doc.duplicate_text_style(base).unwrap();
        assert_eq!(
            doc.text_style_by_id(base_copy).unwrap().next_style_id,
            Some(child)
        );

        // Delete removes every reference to the deleted style (other styles keep their look).
        assert!(doc.delete_text_style(child));
        assert_eq!(doc.text_style_by_id(base).unwrap().next_style_id, None);
        assert_eq!(doc.text_style_by_id(copy).unwrap().next_style_id, None);
        assert_eq!(doc.text_style_by_id(base_copy).unwrap().next_style_id, None);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn next_style_paragraph_command_creates_independent_next_style_frame() {
        let mut doc = blank_doc();
        let heading_style = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 24.0,
            bold: true,
            ..Default::default()
        };
        let body_style = TextStyle {
            font_family: "Arial".to_string(),
            font_size: 12.0,
            ..Default::default()
        };
        let heading = doc.upsert_text_style("Heading", &heading_style);
        let body = doc.upsert_text_style("Body", &body_style);
        doc.set_text_style_next_style(heading, Some(body)).unwrap();
        let mut frame = text_element(1, "Title", 300.0, 60.0);
        frame.x = 50.0;
        frame.y = 100.0;
        frame.opacity = 0.8;
        if let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            columns,
            column_gutter_pt,
            padding_pt,
            vertical_align,
            hyphenate,
            first_line_indent_pt,
            ..
        } = &mut frame.payload
        {
            *style = heading_style.clone();
            *paragraph_style_id = Some(heading);
            *columns = 2;
            *column_gutter_pt = 12.0;
            *padding_pt = [1.0, 2.0, 3.0, 4.0];
            *vertical_align = VerticalAlign::Center;
            *hyphenate = true;
            *first_line_indent_pt = 6.0;
        }
        frame.text_wrap = TextWrapSettings {
            mode: TextWrapMode::Square,
            ..Default::default()
        };
        doc.pages[0].elements.insert(1, frame);
        let source_before = serde_json::to_value(&doc.pages[0].elements[&1]).unwrap();
        doc.next_element_id = 2;

        let outcome = doc.insert_next_style_paragraph_after_frame(1).unwrap();
        assert_eq!(outcome.selected_style_id, heading);
        assert_eq!(outcome.paragraph_style_id, body);
        assert_eq!(outcome.head_frame_id, 1);
        assert_eq!(outcome.previous_last_frame_id, 1);
        assert_eq!(outcome.page_index, 0);
        assert!(!outcome.created_page);
        assert!(outcome.used_next_style);
        assert_eq!(doc.pages.len(), 1);
        let new_elem = &doc.pages[0].elements[&outcome.new_frame_id];
        let ElementPayload::TextFrame {
            text,
            runs,
            style,
            columns,
            column_gutter_pt,
            padding_pt,
            vertical_align,
            paragraph_style_id,
            hyphenate,
            flow_prev,
            flow_next,
            artistic,
            auto_size,
            first_line_indent_pt,
            is_overset,
            text_path,
        } = &new_elem.payload
        else {
            panic!("expected TextFrame");
        };
        assert!(text.is_empty());
        assert!(runs.is_empty());
        assert_eq!(*style, body_style);
        assert_eq!(*paragraph_style_id, Some(body));
        assert_eq!(*columns, 2);
        assert_eq!(*column_gutter_pt, 12.0);
        assert_eq!(*padding_pt, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(*vertical_align, VerticalAlign::Center);
        assert!(*hyphenate);
        assert_eq!(*first_line_indent_pt, 6.0);
        assert_eq!(*flow_prev, None);
        assert_eq!(*flow_next, None);
        assert!(!*artistic);
        assert_eq!(*auto_size, TextAutoSize::Fixed);
        assert!(!*is_overset);
        assert_eq!(*text_path, None);
        assert_eq!(new_elem.x, 50.0);
        assert_eq!(new_elem.width, 300.0);
        assert_eq!(new_elem.y, 100.0 + 60.0 + NEXT_STYLE_PARAGRAPH_GAP_PT);
        assert_eq!(new_elem.height, NEXT_STYLE_PARAGRAPH_HEIGHT_PT);
        assert_eq!(new_elem.rotation_deg, 0.0);
        assert_eq!(new_elem.opacity, 0.8);
        assert!(!new_elem.locked);
        assert!(new_elem.visible);
        assert_eq!(new_elem.layer_id, 1);
        assert_eq!(new_elem.text_wrap, TextWrapSettings::default());
        assert!(
            new_elem.y >= 100.0 + 60.0,
            "new frame must not overlap source"
        );

        // The source frame keeps its text, style, geometry and (no) links untouched.
        assert_eq!(
            serde_json::to_value(&doc.pages[0].elements[&1]).unwrap(),
            source_before
        );
        assert_eq!(doc.next_element_id, outcome.new_frame_id + 1);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn next_style_paragraph_command_falls_back_and_refuses_bad_targets() {
        let mut doc = blank_doc();
        let body_style = TextStyle {
            font_size: 14.0,
            ..Default::default()
        };
        let body = doc.upsert_text_style("Body", &body_style);
        let mut frame = text_element(1, "Text", 200.0, 50.0);
        if let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            ..
        } = &mut frame.payload
        {
            *style = body_style.clone();
            *paragraph_style_id = Some(body);
        }
        doc.pages[0].elements.insert(1, frame);
        doc.next_element_id = 2;

        // No next style: the same style is reused (Word-like default).
        let first = doc.insert_next_style_paragraph_after_frame(1).unwrap();
        assert!(!first.used_next_style);
        assert_eq!(first.paragraph_style_id, body);
        let first_elem = &doc.pages[0].elements[&first.new_frame_id];
        let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            ..
        } = &first_elem.payload
        else {
            panic!("expected TextFrame");
        };
        assert_eq!(*style, body_style);
        assert_eq!(*paragraph_style_id, Some(body));

        // A dangling next reference is treated as invalid and also falls back to the same style.
        doc.text_styles
            .iter_mut()
            .find(|style| style.id == body)
            .unwrap()
            .next_style_id = Some(9_876);
        let second = doc
            .insert_next_style_paragraph_after_frame(first.new_frame_id)
            .unwrap();
        assert!(!second.used_next_style);
        assert_eq!(second.paragraph_style_id, body);
        doc.repair_loaded_document().unwrap();
        assert_eq!(doc.text_style_by_id(body).unwrap().next_style_id, None);

        // An unlinked frame is refused without changing the document.
        doc.pages[0]
            .elements
            .insert(50, text_element(50, "No style", 100.0, 30.0));
        let pages_before = serde_json::to_value(&doc.pages).unwrap();
        let err = doc.insert_next_style_paragraph_after_frame(50).unwrap_err();
        assert!(err.contains("not linked"), "{err}");
        assert_eq!(serde_json::to_value(&doc.pages).unwrap(), pages_before);

        // A master-page frame is refused without changing pages or the master page.
        let mut master_frame = text_element(60, "Master", 100.0, 30.0);
        if let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            ..
        } = &mut master_frame.payload
        {
            *style = body_style.clone();
            *paragraph_style_id = Some(body);
        }
        doc.master_page.elements.insert(60, master_frame);
        let pages_before = serde_json::to_value(&doc.pages).unwrap();
        let master_before = serde_json::to_value(&doc.master_page).unwrap();
        let err = doc.insert_next_style_paragraph_after_frame(60).unwrap_err();
        assert!(err.contains("master"), "{err}");
        assert_eq!(serde_json::to_value(&doc.pages).unwrap(), pages_before);
        assert_eq!(
            serde_json::to_value(&doc.master_page).unwrap(),
            master_before
        );

        // Selecting a story whose tail link crosses onto the master page is also refused.
        let mut normal = text_element(70, "Head", 100.0, 30.0);
        if let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            flow_next,
            ..
        } = &mut normal.payload
        {
            *style = body_style;
            *paragraph_style_id = Some(body);
            *flow_next = Some(60);
        }
        doc.pages[0].elements.insert(70, normal);
        let pages_before = serde_json::to_value(&doc.pages).unwrap();
        let err = doc.insert_next_style_paragraph_after_frame(70).unwrap_err();
        assert!(err.contains("master"), "{err}");
        assert_eq!(serde_json::to_value(&doc.pages).unwrap(), pages_before);
    }

    #[test]
    fn next_style_paragraph_command_places_after_story_tail_with_page_sections() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages.push(DocumentPage::new(3, "Page 3".to_string()));
        add_section(&mut doc, 0, numbering(PageNumberFormat::Decimal, 1, true));
        add_section(&mut doc, 2, numbering(PageNumberFormat::Decimal, 5, true));
        let heading = doc.upsert_text_style(
            "Heading",
            &TextStyle {
                font_size: 24.0,
                ..Default::default()
            },
        );
        let body_style = TextStyle {
            font_size: 12.0,
            ..Default::default()
        };
        let body = doc.upsert_text_style("Body", &body_style);
        doc.set_text_style_next_style(heading, Some(body)).unwrap();

        // Head on page 1, continuation tail on page 2 near the bottom margin.
        let mut head = text_element(1, "Title", 250.0, 40.0);
        head.x = 40.0;
        head.y = 50.0;
        if let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            flow_next,
            ..
        } = &mut head.payload
        {
            *style = doc.text_style_by_id(heading).unwrap().style.clone();
            *paragraph_style_id = Some(heading);
            *flow_next = Some(2);
        }
        let mut tail = text_element(2, "", 320.0, 60.0);
        tail.x = 70.0;
        tail.y = 700.0;
        if let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            flow_prev,
            ..
        } = &mut tail.payload
        {
            *style = doc.text_style_by_id(heading).unwrap().style.clone();
            *paragraph_style_id = Some(heading);
            *flow_prev = Some(1);
        }
        doc.pages[0].elements.insert(1, head);
        doc.pages[1].elements.insert(2, tail);
        doc.next_element_id = 3;

        // Selecting the head resolves the head's paragraph style (Heading -> Body) and places the
        // new frame after the story's tail, not after the selected head frame.
        let outcome = doc.insert_next_style_paragraph_after_frame(1).unwrap();
        assert!(outcome.used_next_style);
        assert!(outcome.created_page);
        assert_eq!(outcome.head_frame_id, 1);
        assert_eq!(outcome.previous_last_frame_id, 2);
        assert_eq!(outcome.selected_style_id, heading);
        assert_eq!(outcome.paragraph_style_id, body);
        assert_eq!(outcome.page_index, 2);
        assert_eq!(doc.pages.len(), 4);
        // A new page (new ID) was inserted immediately after the story's page; the old page 3
        // moved down and kept its ID, so the section start still resolves to it.
        assert_eq!(doc.pages[1].id, 2);
        assert_eq!(doc.pages[2].id, 4);
        assert_eq!(doc.pages[3].id, 3);
        assert_eq!(doc.pages[2].label, "Page 3");
        assert_eq!(doc.sections.len(), 2);
        assert_eq!(doc.sections[0].start_page_id, 1);
        assert_eq!(doc.sections[1].start_page_id, 3);
        assert_eq!(doc.sections[1].page_numbering.start_number, 5);
        assert_eq!(doc.section_start_page_idx(1), Some(3));
        // The stored active page still points at the same page (page 1).
        assert_eq!(doc.active_page_idx, 0);

        let new_elem = &doc.pages[2].elements[&outcome.new_frame_id];
        assert_eq!(new_elem.x, 70.0);
        assert_eq!(new_elem.width, 320.0);
        assert_eq!(new_elem.y, doc.margins.top);
        assert_eq!(new_elem.height, NEXT_STYLE_PARAGRAPH_HEIGHT_PT);
        let ElementPayload::TextFrame {
            style,
            paragraph_style_id,
            flow_prev,
            flow_next,
            text,
            ..
        } = &new_elem.payload
        else {
            panic!("expected TextFrame");
        };
        assert!(text.is_empty());
        assert_eq!(*style, body_style);
        assert_eq!(*paragraph_style_id, Some(body));
        assert_eq!(*flow_prev, None);
        assert_eq!(*flow_next, None);
        // Existing frames/pages keep their geometry and links.
        assert_eq!(doc.pages[0].elements[&1].y, 50.0);
        assert_eq!(doc.pages[1].elements[&2].y, 700.0);
        let ElementPayload::TextFrame { flow_next, .. } = &doc.pages[1].elements[&2].payload else {
            panic!("expected TextFrame");
        };
        assert_eq!(
            *flow_next, None,
            "new frame must not be threaded onto the story"
        );
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn color_overlay_blends_shape_fill_and_stroke() {
        let overlay = ColorOverlay {
            color: [0, 255, 0, 255],
            opacity: 0.5_f32,
            blend: OverlayBlendMode::Normal,
        };
        assert_eq!(
            overlay.apply_fill(FillStyle::Solid([255, 0, 0, 255])),
            FillStyle::Solid([128, 128, 0, 255])
        );
        assert_eq!(
            overlay
                .apply_stroke(StrokeStyle {
                    color: [0, 0, 255, 255],
                    ..StrokeStyle::default()
                })
                .color,
            [0, 128, 128, 255]
        );
        assert_eq!(
            overlay.apply_fill(FillStyle::LinearGradient {
                start_color: [255, 0, 0, 255],
                end_color: [255, 255, 255, 255],
                angle_deg: 45.0_f32,
            }),
            FillStyle::LinearGradient {
                start_color: [128, 128, 0, 255],
                end_color: [128, 255, 128, 255],
                angle_deg: 45.0_f32,
            }
        );
        let screen = ColorOverlay {
            color: [0, 255, 0, 255],
            opacity: 1.0_f32,
            blend: OverlayBlendMode::Screen,
        };
        assert_eq!(
            screen.apply_fill(FillStyle::Solid([255, 0, 0, 255])),
            FillStyle::Solid([255, 255, 0, 255])
        );
        let multiply = ColorOverlay {
            color: [0, 255, 0, 255],
            opacity: 1.0_f32,
            blend: OverlayBlendMode::Multiply,
        };
        assert_eq!(
            multiply.apply_fill(FillStyle::Solid([255, 0, 0, 255])),
            FillStyle::Solid([0, 0, 0, 255])
        );
    }
}

// ============================================================================
