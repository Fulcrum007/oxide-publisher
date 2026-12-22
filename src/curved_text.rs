//! Arc and circular text layout for logo/badge typography.
//!
//! Glyph metrics come from the same font face used by the canvas, so spacing is computed
//! independently of zoom, print DPI, or PDF device scale.

use crate::model::{TextPathAlign, TextPathSettings, TextStyle};
use crate::theme::{resolve_font_path, FontCache};
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Debug)]
pub struct CurvedGlyph {
    pub ch: char,
    /// Baseline origin relative to the text frame center, in document points.
    pub baseline: (f32, f32),
    /// Rotation of the glyph baseline, in radians.
    pub angle_rad: f32,
}

#[derive(Clone, Debug)]
pub struct CurvedTextLayout {
    pub glyphs: Vec<CurvedGlyph>,
    pub font_size: f32,
    pub ascent: f32,
    pub radius: f32,
}

fn font_cache() -> &'static FontCache {
    static CACHE: OnceLock<FontCache> = OnceLock::new();
    CACHE.get_or_init(FontCache::load_or_create)
}

fn font_for_style(style: &TextStyle) -> Option<Arc<FontVec>> {
    type FontKey = (String, bool, bool);
    static LOADED: OnceLock<Mutex<HashMap<FontKey, Arc<FontVec>>>> = OnceLock::new();
    let cache = LOADED.get_or_init(|| Mutex::new(HashMap::new()));
    let family = if style.font_family.trim().is_empty() {
        "Segoe UI"
    } else {
        style.font_family.trim()
    };
    let key = (family.to_ascii_lowercase(), style.bold, style.italic);
    if let Ok(guard) = cache.lock() {
        if let Some(font) = guard.get(&key) {
            return Some(font.clone());
        }
    }
    let entry = font_cache()
        .fonts
        .iter()
        .find(|entry| entry.family.eq_ignore_ascii_case(family))
        .or_else(|| {
            font_cache()
                .fonts
                .iter()
                .find(|entry| entry.family.eq_ignore_ascii_case("Segoe UI"))
        })?;
    let variant = match (style.bold, style.italic) {
        (true, true) => entry
            .bold_italic_file
            .as_deref()
            .map(|file| (file, entry.bold_italic_index))
            .or_else(|| {
                entry
                    .bold_file
                    .as_deref()
                    .map(|file| (file, entry.bold_index))
            })
            .or_else(|| {
                entry
                    .italic_file
                    .as_deref()
                    .map(|file| (file, entry.italic_index))
            })
            .unwrap_or((entry.regular_file.as_str(), entry.regular_index)),
        (true, false) => entry
            .bold_file
            .as_deref()
            .map(|file| (file, entry.bold_index))
            .unwrap_or((entry.regular_file.as_str(), entry.regular_index)),
        (false, true) => entry
            .italic_file
            .as_deref()
            .map(|file| (file, entry.italic_index))
            .unwrap_or((entry.regular_file.as_str(), entry.regular_index)),
        (false, false) => (entry.regular_file.as_str(), entry.regular_index),
    };
    let path = resolve_font_path(variant.0)?;
    let bytes = std::fs::read(path).ok()?;
    let font = Arc::new(FontVec::try_from_vec_and_index(bytes, variant.1).ok()?);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, font.clone());
    }
    Some(font)
}

fn clean_path_text(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' | '\r' | '\t' => ' ',
            _ => ch,
        })
        .collect()
}

fn measure(
    font: &FontVec,
    text: &str,
    font_size: f32,
    tracking_pt: f32,
) -> (Vec<(char, f32, f32)>, f32, f32) {
    // ab_glyph's PxScale is the font's ascent-to-descent height, not its em size. Convert the
    // requested point/em size so the path advances match the canvas and GDI+ font sizes.
    let units_per_em = font.units_per_em().unwrap_or(1_000.0_f32).max(1.0_f32);
    let height = font.height_unscaled().max(1.0_f32);
    let px_scale = font_size.max(0.1_f32) * height / units_per_em;
    let scaled = font.as_scaled(PxScale::from(px_scale));
    let mut metrics = Vec::new();
    let mut total = 0.0_f32;
    let mut previous = None;
    for ch in text.chars() {
        let glyph_id = scaled.glyph_id(ch);
        let advance = scaled.h_advance(glyph_id);
        let kern_before = previous
            .map(|prev| scaled.kern(prev, glyph_id))
            .unwrap_or(0.0_f32);
        if !metrics.is_empty() {
            total += kern_before + tracking_pt;
        }
        metrics.push((ch, advance, kern_before));
        total += advance;
        previous = Some(glyph_id);
    }
    (metrics, total, scaled.ascent())
}

/// Lay out a single line of text along an arc/circle. Coordinates are relative to the text
/// frame center, in document points, with +Y down. Returns `None` for empty text, a zero sweep,
/// or when the requested font cannot be resolved.
pub fn layout_text_path(
    text: &str,
    style: &TextStyle,
    path: &TextPathSettings,
    frame_width: f32,
    frame_height: f32,
) -> Option<CurvedTextLayout> {
    let clean = clean_path_text(text);
    if clean.trim().is_empty() || !path.sweep_angle_deg.is_finite() {
        return None;
    }
    let sweep_deg = path.sweep_angle_deg;
    if sweep_deg.abs() < 0.1_f32 {
        return None;
    }
    let font = font_for_style(style)?;
    let radius = (frame_width.min(frame_height) * 0.5_f32 + path.baseline_offset_pt).max(1.0_f32);
    let arc_len = radius * sweep_deg.abs().to_radians();
    let tracking = if path.tracking_pt.is_finite() {
        path.tracking_pt
    } else {
        0.0_f32
    };
    let mut font_size = style.font_size.clamp(1.0_f32, 1_000.0_f32);
    let (mut metrics, mut total, mut ascent) = measure(&font, &clean, font_size, tracking);
    if path.fit_to_path && total > arc_len && arc_len > 0.0_f32 {
        font_size = (font_size * (arc_len / total) * 0.98_f32).max(2.0_f32);
        let measured = measure(&font, &clean, font_size, tracking);
        metrics = measured.0;
        total = measured.1;
        ascent = measured.2;
    }
    let start_offset = match path.align {
        TextPathAlign::Start => 0.0_f32,
        TextPathAlign::Center => ((arc_len - total) * 0.5_f32).max(0.0_f32),
        TextPathAlign::End => (arc_len - total).max(0.0_f32),
    };
    let sign = if sweep_deg >= 0.0_f32 {
        1.0_f32
    } else {
        -1.0_f32
    };
    let sweep_rad = sweep_deg.to_radians();
    let start_rad = path.start_angle_deg.to_radians();
    let mut pen = start_offset;
    let mut glyphs = Vec::with_capacity(metrics.len());
    for (index, (ch, advance, kern_before)) in metrics.iter().enumerate() {
        if index > 0 {
            pen += *kern_before + tracking;
        }
        let theta = start_rad + sign * (pen / radius);
        // Keep glyph placement inside the requested sweep when the text is centered or
        // right-aligned. Overlong text is still allowed to overrun when fit_to_path is off.
        let theta = if sweep_rad.abs() > 0.0_f32 {
            let rel = (theta - start_rad) * sign;
            let clamped = rel.clamp(0.0_f32, sweep_rad.abs());
            start_rad + sign * clamped
        } else {
            theta
        };
        let angle_rad = theta + sign * std::f32::consts::FRAC_PI_2;
        glyphs.push(CurvedGlyph {
            ch: *ch,
            baseline: (theta.cos() * radius, theta.sin() * radius),
            angle_rad,
        });
        pen += *advance;
    }
    Some(CurvedTextLayout {
        glyphs,
        font_size,
        ascent,
        radius,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_style() -> TextStyle {
        TextStyle {
            font_family: "Segoe UI".to_string(),
            font_size: 24.0_f32,
            ..TextStyle::default()
        }
    }

    #[test]
    fn arc_layout_places_glyphs_on_the_circle() {
        let style = test_style();
        if font_for_style(&style).is_none() {
            return;
        }
        let path = TextPathSettings::default();
        let layout = layout_text_path("LOGO", &style, &path, 200.0, 200.0).expect("layout");
        assert_eq!(layout.glyphs.len(), 4);
        for glyph in &layout.glyphs {
            let radius = (glyph.baseline.0.powi(2) + glyph.baseline.1.powi(2)).sqrt();
            assert!((radius - layout.radius).abs() < 0.05_f32);
        }
        let first_angle = layout.glyphs[0].angle_rad;
        let last_angle = layout.glyphs.last().unwrap().angle_rad;
        assert!((last_angle - first_angle).abs() > 0.1_f32);
    }

    #[test]
    fn fit_to_path_shrinks_long_text() {
        let style = test_style();
        if font_for_style(&style).is_none() {
            return;
        }
        let path = TextPathSettings {
            sweep_angle_deg: 90.0,
            fit_to_path: true,
            ..TextPathSettings::default()
        };
        let layout = layout_text_path("A VERY LONG CIRCULAR TEXT", &style, &path, 160.0, 160.0)
            .expect("layout");
        assert!(layout.font_size < style.font_size);
    }

    #[test]
    fn negative_sweep_reverses_glyph_rotation() {
        let style = test_style();
        if font_for_style(&style).is_none() {
            return;
        }
        let path = TextPathSettings {
            start_angle_deg: 180.0_f32,
            sweep_angle_deg: -180.0_f32,
            ..TextPathSettings::default()
        };
        let layout = layout_text_path("BOTTOM", &style, &path, 200.0, 200.0).expect("layout");
        assert_eq!(layout.glyphs.len(), 6);
        let first = layout.glyphs.first().unwrap().angle_rad;
        let last = layout.glyphs.last().unwrap().angle_rad;
        assert!(last < first, "negative sweep must reverse glyph rotation");
    }

    #[test]
    fn full_circle_short_text_is_centered_at_the_top() {
        let style = test_style();
        if font_for_style(&style).is_none() {
            return;
        }
        let path = TextPathSettings {
            mode: crate::model::TextPathMode::Circle,
            start_angle_deg: 90.0_f32,
            sweep_angle_deg: 360.0_f32,
            ..TextPathSettings::default()
        };
        let layout = layout_text_path("LOGO", &style, &path, 200.0, 200.0).expect("layout");
        let average_y = layout
            .glyphs
            .iter()
            .map(|glyph| glyph.baseline.1)
            .sum::<f32>()
            / layout.glyphs.len() as f32;
        assert!(
            average_y < -layout.radius * 0.7_f32,
            "centered short full-circle text should sit at the top, not the bottom: {average_y}"
        );
    }
}
