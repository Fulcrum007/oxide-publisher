use serde::{Deserialize, Serialize};

// 1. PHYSICAL TYPOGRAPHIC UNITS & CONSTANTS (72.0 POINTS PER INCH)
// ============================================================================

pub const POINTS_PER_INCH: f32 = 72.0_f32;
pub const MM_PER_INCH: f32 = 25.4_f32;
pub const POINTS_PER_MM: f32 = POINTS_PER_INCH / MM_PER_INCH; // ~2.83465 pt/mm
pub const DEFAULT_BLEED_PT: f32 = 9.0_f32; // 0.125 inch (1/8") commercial print bleed

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitSystem {
    Inches,
    Millimeters,
    Points,
}

impl UnitSystem {
    pub fn label(self) -> &'static str {
        match self {
            Self::Inches => "in",
            Self::Millimeters => "mm",
            Self::Points => "pt",
        }
    }

    pub fn from_points(self, pt: f32) -> f32 {
        match self {
            Self::Inches => pt / POINTS_PER_INCH,
            Self::Millimeters => pt / POINTS_PER_MM,
            Self::Points => pt,
        }
    }

    pub fn to_points(self, val: f32) -> f32 {
        match self {
            Self::Inches => val * POINTS_PER_INCH,
            Self::Millimeters => val * POINTS_PER_MM,
            Self::Points => val,
        }
    }

    pub fn format(self, pt: f32) -> String {
        match self {
            Self::Inches => format!("{:.2} in", self.from_points(pt)),
            Self::Millimeters => format!("{:.1} mm", self.from_points(pt)),
            Self::Points => format!("{:.1} pt", pt),
        }
    }
}

// ============================================================================
