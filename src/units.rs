use serde::{Deserialize, Serialize};

// 1. PHYSICAL TYPOGRAPHIC UNITS & CONSTANTS (72.0 POINTS PER INCH)
// ============================================================================

pub const POINTS_PER_INCH: f32 = 72.0_f32;
pub const MM_PER_INCH: f32 = 25.4_f32;
pub const CM_PER_INCH: f32 = 2.54_f32;
pub const POINTS_PER_MM: f32 = POINTS_PER_INCH / MM_PER_INCH; // ~2.83465 pt/mm
pub const POINTS_PER_CM: f32 = POINTS_PER_INCH / CM_PER_INCH; // ~28.3465 pt/cm
pub const DEFAULT_BLEED_PT: f32 = 9.0_f32; // 0.125 inch (1/8") commercial print bleed

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitSystem {
    Inches,
    Millimeters,
    Centimeters,
    Points,
}

impl UnitSystem {
    pub fn label(self) -> &'static str {
        match self {
            Self::Inches => "in",
            Self::Millimeters => "mm",
            Self::Centimeters => "cm",
            Self::Points => "pt",
        }
    }

    pub fn from_points(self, pt: f32) -> f32 {
        match self {
            Self::Inches => pt / POINTS_PER_INCH,
            Self::Millimeters => pt / POINTS_PER_MM,
            Self::Centimeters => pt / POINTS_PER_CM,
            Self::Points => pt,
        }
    }

    pub fn to_points(self, val: f32) -> f32 {
        match self {
            Self::Inches => val * POINTS_PER_INCH,
            Self::Millimeters => val * POINTS_PER_MM,
            Self::Centimeters => val * POINTS_PER_CM,
            Self::Points => val,
        }
    }

    pub fn format(self, pt: f32) -> String {
        match self {
            Self::Inches => format!("{:.2} in", self.from_points(pt)),
            Self::Millimeters => format!("{:.1} mm", self.from_points(pt)),
            Self::Centimeters => format!("{:.2} cm", self.from_points(pt)),
            Self::Points => format!("{:.1} pt", pt),
        }
    }

    pub fn format_pair(self, x_pt: f32, y_pt: f32) -> String {
        match self {
            Self::Inches => format!(
                "{:.2} × {:.2} in",
                self.from_points(x_pt),
                self.from_points(y_pt)
            ),
            Self::Millimeters => format!(
                "{:.1} × {:.1} mm",
                self.from_points(x_pt),
                self.from_points(y_pt)
            ),
            Self::Centimeters => format!(
                "{:.2} × {:.2} cm",
                self.from_points(x_pt),
                self.from_points(y_pt)
            ),
            Self::Points => format!("{:.1} × {:.1} pt", x_pt, y_pt),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centimeter_conversion_matches_inch_and_millimeter_definitions() {
        assert!((UnitSystem::Centimeters.to_points(2.54) - POINTS_PER_INCH).abs() < 0.001);
        assert!((UnitSystem::Centimeters.from_points(POINTS_PER_CM) - 1.0).abs() < 0.0001);
        assert!(
            (UnitSystem::Centimeters.to_points(1.0) - UnitSystem::Millimeters.to_points(10.0))
                .abs()
                < 0.001
        );
        assert_eq!(UnitSystem::Centimeters.label(), "cm");
        assert_eq!(UnitSystem::Centimeters.format(POINTS_PER_CM), "1.00 cm");
    }

    #[test]
    fn centimeter_unit_round_trips_through_document_serialization() {
        let json = serde_json::to_string(&UnitSystem::Centimeters).unwrap();
        assert_eq!(json, "\"Centimeters\"");
        assert_eq!(
            serde_json::from_str::<UnitSystem>(&json).unwrap(),
            UnitSystem::Centimeters
        );
    }

    #[test]
    fn format_pair_uses_the_selected_unit_once() {
        assert_eq!(
            UnitSystem::Inches.format_pair(POINTS_PER_INCH, 2.0_f32 * POINTS_PER_INCH),
            "1.00 × 2.00 in"
        );
        assert_eq!(
            UnitSystem::Millimeters.format_pair(10.0_f32 * POINTS_PER_MM, 20.0_f32 * POINTS_PER_MM),
            "10.0 × 20.0 mm"
        );
        assert_eq!(
            UnitSystem::Centimeters.format_pair(POINTS_PER_CM, 2.0_f32 * POINTS_PER_CM),
            "1.00 × 2.00 cm"
        );
        assert_eq!(
            UnitSystem::Points.format_pair(12.0_f32, 24.0_f32),
            "12.0 × 24.0 pt"
        );
    }
}

// ============================================================================
