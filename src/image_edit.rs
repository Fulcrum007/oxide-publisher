//! Non-destructive basic image adjustments shared by the canvas, printing, PDF, and clipboard
//! rendering paths.

use crate::model::{ImageAdjustments, OverlayBlendMode, PictureMaskShape};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImagePreset {
    Warm,
    Cool,
    Vivid,
    Fade,
    HighContrast,
    Portrait,
}

impl ImagePreset {
    pub const ALL: &'static [Self] = &[
        Self::Warm,
        Self::Cool,
        Self::Vivid,
        Self::Fade,
        Self::HighContrast,
        Self::Portrait,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Warm => "Warm",
            Self::Cool => "Cool",
            Self::Vivid => "Vivid",
            Self::Fade => "Fade",
            Self::HighContrast => "High Contrast",
            Self::Portrait => "Portrait",
        }
    }

    pub fn adjustments(self) -> ImageAdjustments {
        match self {
            Self::Warm => ImageAdjustments {
                temperature: 25.0_f32,
                saturation: 108.0_f32,
                brightness: 2.0_f32,
                ..ImageAdjustments::default()
            },
            Self::Cool => ImageAdjustments {
                temperature: -25.0_f32,
                saturation: 108.0_f32,
                ..ImageAdjustments::default()
            },
            Self::Vivid => ImageAdjustments {
                contrast: 18.0_f32,
                saturation: 138.0_f32,
                sharpen: 25.0_f32,
                ..ImageAdjustments::default()
            },
            Self::Fade => ImageAdjustments {
                contrast: -12.0_f32,
                saturation: 82.0_f32,
                shadows: 18.0_f32,
                vignette: 12.0_f32,
                ..ImageAdjustments::default()
            },
            Self::HighContrast => ImageAdjustments {
                contrast: 32.0_f32,
                brightness: -2.0_f32,
                shadows: -8.0_f32,
                highlights: 8.0_f32,
                ..ImageAdjustments::default()
            },
            Self::Portrait => ImageAdjustments {
                contrast: -5.0_f32,
                saturation: 96.0_f32,
                temperature: 6.0_f32,
                shadows: 14.0_f32,
                highlights: 5.0_f32,
                sharpen: 12.0_f32,
                ..ImageAdjustments::default()
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhiteBalancePreset {
    Daylight,
    Cloudy,
    Shade,
    Tungsten,
    Fluorescent,
}

impl WhiteBalancePreset {
    pub const ALL: [Self; 5] = [
        Self::Daylight,
        Self::Cloudy,
        Self::Shade,
        Self::Tungsten,
        Self::Fluorescent,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Daylight => "Daylight",
            Self::Cloudy => "Cloudy",
            Self::Shade => "Shade",
            Self::Tungsten => "Tungsten",
            Self::Fluorescent => "Fluorescent",
        }
    }

    /// Suggested `(temperature, tint)` slider values in -100..=100 space.
    pub fn temperature_tint(self) -> (f32, f32) {
        match self {
            Self::Daylight => (0.0_f32, 0.0_f32),
            Self::Cloudy => (20.0_f32, 2.0_f32),
            Self::Shade => (28.0_f32, 4.0_f32),
            Self::Tungsten => (-30.0_f32, 0.0_f32),
            Self::Fluorescent => (5.0_f32, -15.0_f32),
        }
    }
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0_f32, 1.0_f32)
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5_f32;
    if (max - min).abs() <= f32::EPSILON {
        return (0.0_f32, 0.0_f32, l);
    }
    let d = max - min;
    let s = if l > 0.5_f32 {
        d / (2.0_f32 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if max == r {
        (g - b) / d + if g < b { 6.0_f32 } else { 0.0_f32 }
    } else if max == g {
        (b - r) / d + 2.0_f32
    } else {
        (r - g) / d + 4.0_f32
    };
    h *= 60.0_f32;
    (h.rem_euclid(360.0_f32), s.clamp(0.0_f32, 1.0_f32), l)
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0_f32 {
        t += 1.0_f32;
    }
    if t > 1.0_f32 {
        t -= 1.0_f32;
    }
    if t < 1.0_f32 / 6.0_f32 {
        p + (q - p) * 6.0_f32 * t
    } else if t < 0.5_f32 {
        q
    } else if t < 2.0_f32 / 3.0_f32 {
        p + (q - p) * (2.0_f32 / 3.0_f32 - t) * 6.0_f32
    } else {
        p
    }
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let h = h.rem_euclid(360.0_f32) / 360.0_f32;
    let s = s.clamp(0.0_f32, 1.0_f32);
    let l = l.clamp(0.0_f32, 1.0_f32);
    if s <= f32::EPSILON {
        return (l, l, l);
    }
    let q = if l < 0.5_f32 {
        l * (1.0_f32 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0_f32 * l - q;
    (
        hue_to_rgb(p, q, h + 1.0_f32 / 3.0_f32),
        hue_to_rgb(p, q, h),
        hue_to_rgb(p, q, h - 1.0_f32 / 3.0_f32),
    )
}

/// Evaluate a five-point monotone cubic tone curve at `x` in 0..=1.
pub fn curve_value(points: [f32; 5], x: f32) -> f32 {
    const H: f32 = 0.25_f32;
    let mut p = [0.0_f32; 5];
    for (index, value) in points.iter().enumerate() {
        p[index] = if value.is_finite() {
            value.clamp(0.0_f32, 1.0_f32)
        } else {
            index as f32 * H
        };
    }
    let mut delta = [0.0_f32; 4];
    for index in 0..4 {
        delta[index] = (p[index + 1] - p[index]) / H;
    }
    let mut slopes = [0.0_f32; 5];
    slopes[0] = delta[0];
    slopes[4] = delta[3];
    for index in 1..4 {
        slopes[index] = if delta[index - 1] * delta[index] <= 0.0_f32 {
            0.0_f32
        } else {
            (delta[index - 1] + delta[index]) * 0.5_f32
        };
    }
    for index in 0..4 {
        if delta[index].abs() <= f32::EPSILON {
            slopes[index] = 0.0_f32;
            slopes[index + 1] = 0.0_f32;
            continue;
        }
        let a = slopes[index] / delta[index];
        let b = slopes[index + 1] / delta[index];
        let scale = a * a + b * b;
        if scale > 9.0_f32 {
            let t = 3.0_f32 / scale.sqrt();
            slopes[index] = t * a * delta[index];
            slopes[index + 1] = t * b * delta[index];
        }
    }
    let x = x.clamp(0.0_f32, 1.0_f32);
    let segment = ((x / H).floor() as usize).min(3);
    let t = (x - segment as f32 * H) / H;
    let t2 = t * t;
    let t3 = t2 * t;
    let y = (2.0_f32 * t3 - 3.0_f32 * t2 + 1.0_f32) * p[segment]
        + (t3 - 2.0_f32 * t2 + t) * H * slopes[segment]
        + (-2.0_f32 * t3 + 3.0_f32 * t2) * p[segment + 1]
        + (t3 - t2) * H * slopes[segment + 1];
    y.clamp(0.0_f32, 1.0_f32)
}

fn build_curve_lut(points: [f32; 5]) -> [f32; 256] {
    let mut lut = [0.0_f32; 256];
    for (index, value) in lut.iter_mut().enumerate() {
        *value = curve_value(points, index as f32 / 255.0_f32);
    }
    lut
}

/// Apply tone and colour adjustments to straight-alpha RGBA pixels. Alpha is preserved.
pub fn apply_image_adjustments_to_pixels(
    rgba: &mut [u8],
    width: usize,
    height: usize,
    adjustments: &ImageAdjustments,
) {
    if adjustments.is_default() || width == 0 || height == 0 {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let exposure = 2.0_f32.powf(adjustments.exposure);
    let temperature = adjustments.temperature / 100.0_f32;
    let tint = adjustments.tint / 100.0_f32;
    let brightness = adjustments.brightness / 100.0_f32;
    let contrast = 1.0_f32 + adjustments.contrast / 100.0_f32;
    let saturation = adjustments.saturation / 100.0_f32;
    let vibrance = adjustments.vibrance / 100.0_f32;
    let hue_shift = adjustments.hue_shift;
    let lightness_shift = (adjustments.lightness / 100.0_f32).clamp(-1.0_f32, 1.0_f32);
    let shadows = adjustments.shadows / 100.0_f32;
    let highlights = adjustments.highlights / 100.0_f32;
    let vignette = adjustments.vignette / 100.0_f32;
    let r_mult = exposure * (1.0_f32 + 0.18_f32 * temperature - 0.05_f32 * tint);
    let g_mult = exposure * (1.0_f32 + 0.18_f32 * tint - 0.02_f32 * temperature);
    let b_mult = exposure * (1.0_f32 - 0.18_f32 * temperature - 0.05_f32 * tint);
    let levels_black = (adjustments.levels_black / 100.0_f32).clamp(0.0_f32, 1.0_f32);
    let levels_white = (adjustments.levels_white / 100.0_f32).clamp(0.0_f32, 1.0_f32);
    let levels_range = (levels_white - levels_black).max(0.001_f32);
    let gamma = adjustments.gamma.clamp(0.1_f32, 5.0_f32);
    let apply_levels =
        levels_black > 0.0_f32 || levels_white < 1.0_f32 || (gamma - 1.0_f32).abs() > 0.001_f32;
    let default_curve = ImageAdjustments::default().curve;
    let curve_lut = if adjustments.curve == default_curve {
        None
    } else {
        Some(build_curve_lut(adjustments.curve))
    };
    let red_curve_lut = if adjustments.curve_red == default_curve {
        None
    } else {
        Some(build_curve_lut(adjustments.curve_red))
    };
    let green_curve_lut = if adjustments.curve_green == default_curve {
        None
    } else {
        Some(build_curve_lut(adjustments.curve_green))
    };
    let blue_curve_lut = if adjustments.curve_blue == default_curve {
        None
    } else {
        Some(build_curve_lut(adjustments.curve_blue))
    };
    let inv_w = 1.0_f32 / width as f32;
    let inv_h = 1.0_f32 / height as f32;

    for y in 0..height {
        for x in 0..width {
            let idx = (y * width + x) * 4;
            let mut r = rgba[idx] as f32 / 255.0_f32;
            let mut g = rgba[idx + 1] as f32 / 255.0_f32;
            let mut b = rgba[idx + 2] as f32 / 255.0_f32;

            // Exposure and a simple white-balance model. These are intentionally bounded
            // so extreme settings cannot produce non-finite output.
            r = clamp01(r * r_mult);
            g = clamp01(g * g_mult);
            b = clamp01(b * b_mult);

            if apply_levels {
                r = clamp01((r - levels_black) / levels_range).powf(1.0_f32 / gamma);
                g = clamp01((g - levels_black) / levels_range).powf(1.0_f32 / gamma);
                b = clamp01((b - levels_black) / levels_range).powf(1.0_f32 / gamma);
            }
            if let Some(lut) = &curve_lut {
                r = lut[(r * 255.0_f32).round().clamp(0.0_f32, 255.0_f32) as usize];
                g = lut[(g * 255.0_f32).round().clamp(0.0_f32, 255.0_f32) as usize];
                b = lut[(b * 255.0_f32).round().clamp(0.0_f32, 255.0_f32) as usize];
            }
            if let Some(lut) = &red_curve_lut {
                r = lut[(r * 255.0_f32).round().clamp(0.0_f32, 255.0_f32) as usize];
            }
            if let Some(lut) = &green_curve_lut {
                g = lut[(g * 255.0_f32).round().clamp(0.0_f32, 255.0_f32) as usize];
            }
            if let Some(lut) = &blue_curve_lut {
                b = lut[(b * 255.0_f32).round().clamp(0.0_f32, 255.0_f32) as usize];
            }

            // Luminance-masked shadow/highlight recovery.
            if shadows != 0.0_f32 || highlights != 0.0_f32 {
                let luma = 0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b;
                let tone = shadows * 0.45_f32 * (1.0_f32 - luma).powi(2)
                    + highlights * 0.45_f32 * luma.powi(2);
                r = clamp01(r + tone * (1.0_f32 - r));
                g = clamp01(g + tone * (1.0_f32 - g));
                b = clamp01(b + tone * (1.0_f32 - b));
            }

            if brightness != 0.0_f32 {
                let offset = brightness * 0.5_f32;
                r = clamp01(r + offset);
                g = clamp01(g + offset);
                b = clamp01(b + offset);
            }
            if contrast != 1.0_f32 {
                r = clamp01((r - 0.5_f32) * contrast + 0.5_f32);
                g = clamp01((g - 0.5_f32) * contrast + 0.5_f32);
                b = clamp01((b - 0.5_f32) * contrast + 0.5_f32);
            }
            if saturation != 1.0_f32 {
                let luma = 0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b;
                r = clamp01(luma + (r - luma) * saturation);
                g = clamp01(luma + (g - luma) * saturation);
                b = clamp01(luma + (b - luma) * saturation);
            }
            if vibrance != 0.0_f32 {
                let luma = 0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b;
                let current_saturation =
                    (r.max(g).max(b) - r.min(g).min(b)).clamp(0.0_f32, 1.0_f32);
                let factor = (1.0_f32 + vibrance * 0.9_f32 * (1.0_f32 - current_saturation))
                    .clamp(0.0_f32, 2.0_f32);
                r = clamp01(luma + (r - luma) * factor);
                g = clamp01(luma + (g - luma) * factor);
                b = clamp01(luma + (b - luma) * factor);
            }
            if hue_shift.abs() > 0.001_f32 || lightness_shift.abs() > 0.001_f32 {
                let (h, s, l) = rgb_to_hsl(r, g, b);
                let (r2, g2, b2) = hsl_to_rgb(
                    (h + hue_shift).rem_euclid(360.0_f32),
                    s,
                    if lightness_shift >= 0.0_f32 {
                        l + (1.0_f32 - l) * lightness_shift
                    } else {
                        l * (1.0_f32 + lightness_shift)
                    },
                );
                r = r2;
                g = g2;
                b = b2;
            }
            if vignette > 0.0_f32 {
                let dx = ((x as f32 + 0.5_f32) * inv_w - 0.5_f32) * 2.0_f32;
                let dy = ((y as f32 + 0.5_f32) * inv_h - 0.5_f32) * 2.0_f32;
                let d = (dx * dx + dy * dy).sqrt().min(1.0_f32);
                let t = ((d - 0.25_f32) / 0.75_f32).clamp(0.0_f32, 1.0_f32);
                let v = 1.0_f32 - vignette * 0.55_f32 * t * t;
                r = clamp01(r * v);
                g = clamp01(g * v);
                b = clamp01(b * v);
            }

            rgba[idx] = (r * 255.0_f32).round() as u8;
            rgba[idx + 1] = (g * 255.0_f32).round() as u8;
            rgba[idx + 2] = (b * 255.0_f32).round() as u8;
        }
    }

    if adjustments.lut_id != 0 && adjustments.lut_amount > 0.0_f32 {
        if let Some(lut) = crate::lut::lookup_lut(adjustments.lut_id) {
            crate::lut::apply_lut_to_rgba(
                rgba,
                width,
                height,
                &lut,
                adjustments.lut_amount / 100.0_f32,
            );
        }
    }

    if adjustments.overlay_opacity > 0.0_f32 {
        let amount = (adjustments.overlay_opacity / 100.0_f32).clamp(0.0_f32, 1.0_f32);
        let overlay = adjustments.overlay_color;
        for index in (0..pixel_count.saturating_mul(4)).step_by(4) {
            for channel in 0..3 {
                let base = rgba[index + channel] as f32 / 255.0_f32;
                let top = overlay[channel] as f32 / 255.0_f32;
                let blended = match adjustments.overlay_blend {
                    OverlayBlendMode::Normal => top,
                    OverlayBlendMode::Multiply => base * top,
                    OverlayBlendMode::Screen => 1.0_f32 - (1.0_f32 - base) * (1.0_f32 - top),
                    OverlayBlendMode::Overlay => {
                        if base <= 0.5_f32 {
                            2.0_f32 * base * top
                        } else {
                            1.0_f32 - 2.0_f32 * (1.0_f32 - base) * (1.0_f32 - top)
                        }
                    }
                };
                let out = base * (1.0_f32 - amount) + blended * amount;
                rgba[index + channel] = (out.clamp(0.0_f32, 1.0_f32) * 255.0_f32).round() as u8;
            }
        }
    }

    if adjustments.duotone_amount > 0.0_f32 {
        let amount = (adjustments.duotone_amount / 100.0_f32).clamp(0.0_f32, 1.0_f32);
        let shadow = adjustments.duotone_shadow;
        let highlight = adjustments.duotone_highlight;
        for index in (0..pixel_count.saturating_mul(4)).step_by(4) {
            let r = rgba[index] as f32 / 255.0_f32;
            let g = rgba[index + 1] as f32 / 255.0_f32;
            let b = rgba[index + 2] as f32 / 255.0_f32;
            let luma = (0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b).clamp(0.0_f32, 1.0_f32);
            for channel in 0..3 {
                let base = rgba[index + channel] as f32 / 255.0_f32;
                let mapped = shadow[channel] as f32
                    + (highlight[channel] as f32 - shadow[channel] as f32) * luma;
                let mapped = mapped / 255.0_f32;
                let out = base * (1.0_f32 - amount) + mapped * amount;
                rgba[index + channel] = (out.clamp(0.0_f32, 1.0_f32) * 255.0_f32).round() as u8;
            }
        }
    }

    if adjustments.split_amount > 0.0_f32 {
        let amount = (adjustments.split_amount / 100.0_f32).clamp(0.0_f32, 1.0_f32) * 0.75_f32;
        for index in (0..pixel_count.saturating_mul(4)).step_by(4) {
            let r = rgba[index] as f32 / 255.0_f32;
            let g = rgba[index + 1] as f32 / 255.0_f32;
            let b = rgba[index + 2] as f32 / 255.0_f32;
            let luma = (0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b).clamp(0.0_f32, 1.0_f32);
            let shadow_weight = (1.0_f32 - luma).powi(2);
            let highlight_weight = luma.powi(2);
            for channel in 0..3 {
                let shadow_offset = (adjustments.split_shadow[channel] as f32 / 255.0_f32
                    - 0.5_f32)
                    * shadow_weight;
                let highlight_offset = (adjustments.split_highlight[channel] as f32 / 255.0_f32
                    - 0.5_f32)
                    * highlight_weight;
                let base = rgba[index + channel] as f32 / 255.0_f32;
                let out =
                    (base + (shadow_offset + highlight_offset) * amount).clamp(0.0_f32, 1.0_f32);
                rgba[index + channel] = (out * 255.0_f32).round() as u8;
            }
        }
    }

    if adjustments.color_balance_amount > 0.0_f32 {
        let amount =
            (adjustments.color_balance_amount / 100.0_f32).clamp(0.0_f32, 1.0_f32) * 0.75_f32;
        for index in (0..pixel_count.saturating_mul(4)).step_by(4) {
            let r = rgba[index] as f32 / 255.0_f32;
            let g = rgba[index + 1] as f32 / 255.0_f32;
            let b = rgba[index + 2] as f32 / 255.0_f32;
            let luma = (0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b).clamp(0.0_f32, 1.0_f32);
            let shadow_weight = (1.0_f32 - luma).powi(2);
            let highlight_weight = luma.powi(2);
            let mid_weight = 4.0_f32 * luma * (1.0_f32 - luma);
            for channel in 0..3 {
                let shadow_offset = (adjustments.color_balance_shadow[channel] as f32 / 255.0_f32
                    - 0.5_f32)
                    * shadow_weight;
                let mid_offset = (adjustments.color_balance_mid[channel] as f32 / 255.0_f32
                    - 0.5_f32)
                    * mid_weight;
                let highlight_offset =
                    (adjustments.color_balance_highlight[channel] as f32 / 255.0_f32 - 0.5_f32)
                        * highlight_weight;
                let base = rgba[index + channel] as f32 / 255.0_f32;
                let out = (base + (shadow_offset + mid_offset + highlight_offset) * amount)
                    .clamp(0.0_f32, 1.0_f32);
                rgba[index + channel] = (out * 255.0_f32).round() as u8;
            }
        }
    }

    if adjustments.glow > 0.0_f32 && width > 2 && height > 2 {
        apply_glow_rgba(rgba, width, height, adjustments.glow / 100.0_f32);
    }

    if adjustments.blur > 0.0_f32 && width > 2 && height > 2 {
        let radius = ((adjustments.blur / 100.0_f32) * (width.min(height) as f32 * 0.02_f32))
            .round() as usize;
        box_blur_rgb(rgba, width, height, radius.clamp(1, 64));
    }
    if adjustments.clarity > 0.0_f32 && width > 2 && height > 2 {
        apply_clarity_rgb(rgba, width, height, adjustments.clarity / 100.0_f32);
    }
    if adjustments.denoise > 0.0_f32 {
        apply_denoise_rgba(rgba, width, height, adjustments.denoise / 100.0_f32);
    }
    if adjustments.sharpen > 0.0_f32 {
        sharpen_rgb(rgba, width, height, adjustments.sharpen / 100.0_f32);
    }
    if adjustments.bevel > 0.0_f32 && width > 2 && height > 2 {
        apply_bevel_rgba(
            rgba,
            width,
            height,
            adjustments.bevel / 100.0_f32,
            adjustments.bevel_angle_deg,
            adjustments.bevel_width,
        );
    }
    if adjustments.posterize_levels >= 2 {
        let steps = adjustments.posterize_levels.min(32) as f32 - 1.0_f32;
        for index in (0..pixel_count.saturating_mul(4)).step_by(4) {
            for channel in 0..3 {
                let value = rgba[index + channel] as f32 / 255.0_f32;
                let quantized = (value * steps).round() / steps;
                rgba[index + channel] =
                    (quantized.clamp(0.0_f32, 1.0_f32) * 255.0_f32).round() as u8;
            }
        }
    }
    if adjustments.threshold > 0.0_f32 {
        let cutoff = (adjustments.threshold / 100.0_f32).clamp(0.0_f32, 1.0_f32);
        for index in (0..pixel_count.saturating_mul(4)).step_by(4) {
            let luma = 0.2126_f32 * rgba[index] as f32 / 255.0_f32
                + 0.7152_f32 * rgba[index + 1] as f32 / 255.0_f32
                + 0.0722_f32 * rgba[index + 2] as f32 / 255.0_f32;
            let value = if luma >= cutoff { 255u8 } else { 0u8 };
            rgba[index] = value;
            rgba[index + 1] = value;
            rgba[index + 2] = value;
        }
    }
    if adjustments.grain > 0.0_f32 {
        apply_grain_rgba(rgba, width, height, adjustments.grain / 100.0_f32);
    }
    if adjustments.straighten_deg.abs() > 0.01_f32 {
        apply_straighten_rgba(rgba, width, height, adjustments.straighten_deg);
    }
    if adjustments.perspective_h.abs() > 0.01_f32 || adjustments.perspective_v.abs() > 0.01_f32 {
        apply_perspective_rgba(
            rgba,
            width,
            height,
            adjustments.perspective_h,
            adjustments.perspective_v,
        );
    }
    if adjustments.mask_shape != PictureMaskShape::None {
        apply_picture_mask_rgba(
            rgba,
            width,
            height,
            adjustments.mask_shape,
            adjustments.mask_feather / 100.0_f32,
            adjustments.mask_invert,
        );
    }
}

/// Rotate the picture around its center and zoom to cover the original frame without
/// transparent corners. Positive angles rotate clockwise on screen.
fn apply_straighten_rgba(rgba: &mut [u8], width: usize, height: usize, angle_deg: f32) {
    if width == 0 || height == 0 || !angle_deg.is_finite() || angle_deg.abs() < 0.01_f32 {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let angle = angle_deg.to_radians();
    let (sin, cos) = (angle.sin(), angle.cos());
    let w = width as f32;
    let h = height as f32;
    let cover_w = w * cos.abs() + h * sin.abs();
    let cover_h = w * sin.abs() + h * cos.abs();
    let scale = (cover_w / w).max(cover_h / h).max(1.0_f32);
    let cx = (w - 1.0_f32) * 0.5_f32;
    let cy = (h - 1.0_f32) * 0.5_f32;
    let mut out = vec![0u8; pixel_count.saturating_mul(4)];
    for y in 0..height {
        let dy = y as f32 - cy;
        for x in 0..width {
            let dx = x as f32 - cx;
            let sx = cx + (dx * cos + dy * sin) / scale;
            let sy = cy + (-dx * sin + dy * cos) / scale;
            let x0 = sx.floor() as i32;
            let y0 = sy.floor() as i32;
            let fx = (sx - sx.floor()).clamp(0.0_f32, 1.0_f32);
            let fy = (sy - sy.floor()).clamp(0.0_f32, 1.0_f32);
            let clamp_x = |x: i32| x.clamp(0, width as i32 - 1) as usize;
            let clamp_y = |y: i32| y.clamp(0, height as i32 - 1) as usize;
            let x0i = clamp_x(x0);
            let x1i = clamp_x(x0 + 1);
            let y0i = clamp_y(y0);
            let y1i = clamp_y(y0 + 1);
            let sample =
                |x: usize, y: usize, channel: usize| rgba[(y * width + x) * 4 + channel] as f32;
            let offset = (y * width + x) * 4;
            for channel in 0..4 {
                let top =
                    sample(x0i, y0i, channel) * (1.0_f32 - fx) + sample(x1i, y0i, channel) * fx;
                let bottom =
                    sample(x0i, y1i, channel) * (1.0_f32 - fx) + sample(x1i, y1i, channel) * fx;
                out[offset + channel] = (top * (1.0_f32 - fy) + bottom * fy)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
    rgba.copy_from_slice(&out);
}

fn perspective_homography(h_start: f32, h_end: f32) -> (f32, f32) {
    let sum = (h_start + h_end).max(1.0e-6_f32);
    let a = (h_start - h_end) / sum;
    let c = 2.0_f32 * h_start * h_end / sum;
    (a, c)
}

/// Keystone perspective mapping that keeps every sample inside the source frame.
fn apply_perspective_rgba(
    rgba: &mut [u8],
    width: usize,
    height: usize,
    horizontal: f32,
    vertical: f32,
) {
    if width == 0
        || height == 0
        || !horizontal.is_finite()
        || !vertical.is_finite()
        || (horizontal.abs() < 0.01_f32 && vertical.abs() < 0.01_f32)
    {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let strength = 0.35_f32;
    let (av, cv) = if vertical.abs() >= 0.01_f32 {
        let k = (vertical.clamp(-100.0_f32, 100.0_f32) / 100.0_f32) * strength;
        let (h_top, h_bottom) = if k >= 0.0_f32 {
            (1.0_f32, 1.0_f32 / (1.0_f32 + k))
        } else {
            (1.0_f32 / (1.0_f32 - k), 1.0_f32)
        };
        perspective_homography(h_top, h_bottom)
    } else {
        (0.0_f32, 1.0_f32)
    };
    let (ah, ch) = if horizontal.abs() >= 0.01_f32 {
        let k = (horizontal.clamp(-100.0_f32, 100.0_f32) / 100.0_f32) * strength;
        let (h_left, h_right) = if k >= 0.0_f32 {
            (1.0_f32, 1.0_f32 / (1.0_f32 + k))
        } else {
            (1.0_f32 / (1.0_f32 - k), 1.0_f32)
        };
        perspective_homography(h_left, h_right)
    } else {
        (0.0_f32, 1.0_f32)
    };
    let w_den = (width.saturating_sub(1)).max(1) as f32;
    let h_den = (height.saturating_sub(1)).max(1) as f32;
    let mut out = vec![0u8; pixel_count.saturating_mul(4)];
    for y in 0..height {
        let v = if height > 1 {
            (y as f32 / h_den) * 2.0_f32 - 1.0_f32
        } else {
            0.0_f32
        };
        for x in 0..width {
            let u = if width > 1 {
                (x as f32 / w_den) * 2.0_f32 - 1.0_f32
            } else {
                0.0_f32
            };
            let u1 = u * cv / (1.0_f32 + av * v);
            let v1 = v;
            let v2 = v1 * ch / (1.0_f32 + ah * u1);
            let sx = (u1 * 0.5_f32 + 0.5_f32) * w_den;
            let sy = (v2 * 0.5_f32 + 0.5_f32) * h_den;
            let x0 = sx.floor() as i32;
            let y0 = sy.floor() as i32;
            let fx = (sx - sx.floor()).clamp(0.0_f32, 1.0_f32);
            let fy = (sy - sy.floor()).clamp(0.0_f32, 1.0_f32);
            let clamp_x = |x: i32| x.clamp(0, width as i32 - 1) as usize;
            let clamp_y = |y: i32| y.clamp(0, height as i32 - 1) as usize;
            let x0i = clamp_x(x0);
            let x1i = clamp_x(x0 + 1);
            let y0i = clamp_y(y0);
            let y1i = clamp_y(y0 + 1);
            let sample =
                |x: usize, y: usize, channel: usize| rgba[(y * width + x) * 4 + channel] as f32;
            let offset = (y * width + x) * 4;
            for channel in 0..4 {
                let top =
                    sample(x0i, y0i, channel) * (1.0_f32 - fx) + sample(x1i, y0i, channel) * fx;
                let bottom =
                    sample(x0i, y1i, channel) * (1.0_f32 - fx) + sample(x1i, y1i, channel) * fx;
                out[offset + channel] = (top * (1.0_f32 - fy) + bottom * fy)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
    rgba.copy_from_slice(&out);
}

fn apply_glow_rgba(rgba: &mut [u8], width: usize, height: usize, strength: f32) {
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if pixel_count == 0 || rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let strength = strength.clamp(0.0_f32, 1.0_f32);
    let mut glow = vec![0u8; pixel_count.saturating_mul(4)];
    for index in 0..pixel_count {
        let offset = index * 4;
        let r = rgba[offset] as f32 / 255.0_f32;
        let g = rgba[offset + 1] as f32 / 255.0_f32;
        let b = rgba[offset + 2] as f32 / 255.0_f32;
        let luma = 0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b;
        let weight = ((luma - 0.62_f32) / 0.38_f32).clamp(0.0_f32, 1.0_f32);
        glow[offset] = (rgba[offset] as f32 * weight).round() as u8;
        glow[offset + 1] = (rgba[offset + 1] as f32 * weight).round() as u8;
        glow[offset + 2] = (rgba[offset + 2] as f32 * weight).round() as u8;
        glow[offset + 3] = 255;
    }
    let radius = ((strength * width.min(height) as f32 * 0.02_f32).round() as usize).clamp(1, 48);
    box_blur_rgb(&mut glow, width, height, radius);
    let gain = strength * 0.9_f32;
    for index in 0..pixel_count {
        let offset = index * 4;
        for channel in 0..3 {
            let base = rgba[offset + channel] as f32 / 255.0_f32;
            let bloom = glow[offset + channel] as f32 / 255.0_f32 * gain;
            let out = 1.0_f32 - (1.0_f32 - base) * (1.0_f32 - bloom);
            rgba[offset + channel] = (out.clamp(0.0_f32, 1.0_f32) * 255.0_f32).round() as u8;
        }
    }
}

/// Histogram-based exposure/contrast suggestion for the Auto Tone button.
/// Returns `(exposure_ev, contrast_percent)`.
pub fn auto_tone_parameters(rgba: &[u8], width: usize, height: usize) -> (f32, f32) {
    let Some(pixel_count) = width.checked_mul(height) else {
        return (0.0, 0.0);
    };
    if pixel_count == 0 || rgba.len() < pixel_count.saturating_mul(4) {
        return (0.0, 0.0);
    }
    let mut histogram = [0u32; 256];
    let mut total = 0u32;
    let mut luma_sum = 0.0_f32;
    for index in 0..pixel_count {
        let offset = index * 4;
        if rgba[offset + 3] <= 8 {
            continue;
        }
        let r = rgba[offset] as f32;
        let g = rgba[offset + 1] as f32;
        let b = rgba[offset + 2] as f32;
        let luma = (0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b).clamp(0.0_f32, 255.0_f32);
        histogram[luma.round() as usize] = histogram[luma.round() as usize].wrapping_add(1);
        luma_sum += luma;
        total += 1;
    }
    if total == 0 {
        return (0.0, 0.0);
    }
    let low_target = ((total as f32 * 0.005_f32).round() as u32).max(1);
    let high_target = total.saturating_sub(low_target).max(1);
    let mut cumulative = 0u32;
    let mut low = 0usize;
    for (index, count) in histogram.iter().enumerate() {
        cumulative += *count;
        if cumulative >= low_target {
            low = index;
            break;
        }
    }
    cumulative = 0;
    let mut high = 255usize;
    for (index, count) in histogram.iter().enumerate().rev() {
        cumulative += *count;
        if cumulative >= high_target {
            high = index;
            break;
        }
    }
    let mean = luma_sum / total as f32;
    let exposure = if mean > 1.0_f32 {
        (127.0_f32 / mean).log2()
    } else {
        2.0_f32
    }
    .clamp(-2.0_f32, 2.0_f32);
    let contrast = if high > low + 8 {
        (((255.0_f32 / (high - low) as f32) - 1.0_f32) * 100.0_f32).clamp(-40.0_f32, 80.0_f32)
    } else {
        0.0_f32
    };
    (exposure, contrast)
}

/// Gray-world white-balance suggestion for the Auto White Balance button.
/// Returns `(temperature, tint)` in the slider's -100..100 space.
pub fn auto_white_balance_parameters(rgba: &[u8], width: usize, height: usize) -> (f32, f32) {
    let Some(pixel_count) = width.checked_mul(height) else {
        return (0.0, 0.0);
    };
    if pixel_count == 0 || rgba.len() < pixel_count.saturating_mul(4) {
        return (0.0, 0.0);
    }
    let mut sum_r = 0.0_f32;
    let mut sum_g = 0.0_f32;
    let mut sum_b = 0.0_f32;
    let mut samples = 0u32;
    for index in 0..pixel_count {
        let offset = index * 4;
        if rgba[offset + 3] <= 8 {
            continue;
        }
        let r = rgba[offset] as f32 / 255.0_f32;
        let g = rgba[offset + 1] as f32 / 255.0_f32;
        let b = rgba[offset + 2] as f32 / 255.0_f32;
        let luma = 0.2126_f32 * r + 0.7152_f32 * g + 0.0722_f32 * b;
        if luma < 0.05_f32 || luma > 0.95_f32 {
            continue;
        }
        sum_r += r;
        sum_g += g;
        sum_b += b;
        samples += 1;
    }
    if samples == 0 {
        return (0.0, 0.0);
    }
    let mean_r = sum_r / samples as f32;
    let mean_g = sum_g / samples as f32;
    let mean_b = sum_b / samples as f32;
    let rb_sum = (mean_r + mean_b).max(1.0e-5_f32);
    let temperature = (((mean_b - mean_r) / rb_sum) * 150.0_f32).clamp(-80.0_f32, 80.0_f32);
    let average_rb = (mean_r + mean_b) * 0.5_f32;
    let tint = (((average_rb - mean_g) / (average_rb + mean_g).max(1.0e-5_f32)) * 150.0_f32)
        .clamp(-80.0_f32, 80.0_f32);
    (temperature, tint)
}

fn box_blur_rgb(rgba: &mut [u8], width: usize, height: usize, radius: usize) {
    if radius == 0 || width < 3 || height < 3 {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let mut source = vec![0u8; pixel_count.saturating_mul(3)];
    let mut temp = vec![0u8; pixel_count.saturating_mul(3)];
    for index in 0..pixel_count {
        source[index * 3] = rgba[index * 4];
        source[index * 3 + 1] = rgba[index * 4 + 1];
        source[index * 3 + 2] = rgba[index * 4 + 2];
    }
    // Horizontal sliding-window box blur.
    for y in 0..height {
        for channel in 0..3 {
            let mut sum = 0u32;
            let mut count = 0u32;
            let initial_end = radius.min(width - 1);
            for x in 0..=initial_end {
                sum += source[(y * width + x) * 3 + channel] as u32;
                count += 1;
            }
            for x in 0..width {
                temp[(y * width + x) * 3 + channel] = (sum / count.max(1)) as u8;
                if x >= radius {
                    sum -= source[(y * width + x - radius) * 3 + channel] as u32;
                    count -= 1;
                }
                let add_x = x + radius + 1;
                if add_x < width {
                    sum += source[(y * width + add_x) * 3 + channel] as u32;
                    count += 1;
                }
            }
        }
    }
    // Vertical sliding-window box blur from the horizontal result.
    for x in 0..width {
        for channel in 0..3 {
            let mut sum = 0u32;
            let mut count = 0u32;
            let initial_end = radius.min(height - 1);
            for y in 0..=initial_end {
                sum += temp[(y * width + x) * 3 + channel] as u32;
                count += 1;
            }
            for y in 0..height {
                source[(y * width + x) * 3 + channel] = (sum / count.max(1)) as u8;
                if y >= radius {
                    sum -= temp[(y - radius) * width * 3 + x * 3 + channel] as u32;
                    count -= 1;
                }
                let add_y = y + radius + 1;
                if add_y < height {
                    sum += temp[add_y * width * 3 + x * 3 + channel] as u32;
                    count += 1;
                }
            }
        }
    }
    for index in 0..pixel_count {
        rgba[index * 4] = source[index * 3];
        rgba[index * 4 + 1] = source[index * 3 + 1];
        rgba[index * 4 + 2] = source[index * 3 + 2];
    }
}

fn apply_grain_rgba(rgba: &mut [u8], width: usize, height: usize, strength: f32) {
    let amount = strength.clamp(0.0_f32, 1.0_f32) * 32.0_f32;
    for y in 0..height {
        for x in 0..width {
            let index = (y * width + x) * 4;
            let mut hash = (x as u32).wrapping_mul(73_856_093)
                ^ (y as u32).wrapping_mul(19_349_663)
                ^ strength.to_bits();
            hash ^= hash >> 13;
            hash = hash.wrapping_mul(1_274_126_177);
            hash ^= hash >> 16;
            let noise = ((hash & 0xFF) as f32 / 255.0_f32 * 2.0_f32 - 1.0_f32) * amount;
            for channel in 0..3 {
                let value = (rgba[index + channel] as f32 + noise).clamp(0.0_f32, 255.0_f32);
                rgba[index + channel] = value.round() as u8;
            }
        }
    }
}

fn apply_clarity_rgb(rgba: &mut [u8], width: usize, height: usize, amount: f32) {
    if width < 3 || height < 3 || amount <= 0.0_f32 {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let mut soft = rgba.to_vec();
    let radius = ((width.min(height) as f32 * 0.06_f32).round() as usize).clamp(2, 64);
    box_blur_rgb(&mut soft, width, height, radius);
    let amount = amount.clamp(0.0_f32, 1.0_f32) * 0.8_f32;
    for index in 0..pixel_count {
        let offset = index * 4;
        for channel in 0..3 {
            let original = rgba[offset + channel] as f32 / 255.0_f32;
            let blurred = soft[offset + channel] as f32 / 255.0_f32;
            let value = clamp01(original + (original - blurred) * amount);
            rgba[offset + channel] = (value * 255.0_f32).round() as u8;
        }
    }
}

fn sharpen_rgb(rgba: &mut [u8], width: usize, height: usize, amount: f32) {
    if width < 2 || height < 2 || amount <= 0.0_f32 {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    // Keep a copy of the RGB input so the 3x3 unsharp mask reads untouched neighbours.
    let mut source = vec![0.0_f32; pixel_count.saturating_mul(3)];
    for i in 0..pixel_count {
        source[i * 3] = rgba[i * 4] as f32 / 255.0_f32;
        source[i * 3 + 1] = rgba[i * 4 + 1] as f32 / 255.0_f32;
        source[i * 3 + 2] = rgba[i * 4 + 2] as f32 / 255.0_f32;
    }
    let amount = amount.clamp(0.0_f32, 1.0_f32) * 1.25_f32;
    for y in 0..height {
        for x in 0..width {
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(height - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let mut sum = [0.0_f32; 3];
            let mut count = 0.0_f32;
            for sy in y0..=y1 {
                for sx in x0..=x1 {
                    let base = (sy * width + sx) * 3;
                    sum[0] += source[base];
                    sum[1] += source[base + 1];
                    sum[2] += source[base + 2];
                    count += 1.0_f32;
                }
            }
            let idx = (y * width + x) * 4;
            for (channel, sum) in sum.iter().enumerate() {
                let original = source[(y * width + x) * 3 + channel];
                let blurred = *sum / count;
                let value = clamp01(original + (original - blurred) * amount);
                rgba[idx + channel] = (value * 255.0_f32).round() as u8;
            }
        }
    }
}

fn apply_denoise_rgba(rgba: &mut [u8], width: usize, height: usize, strength: f32) {
    if width == 0 || height == 0 {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let strength = if strength.is_finite() {
        strength.clamp(0.0_f32, 1.0_f32)
    } else {
        0.0_f32
    };
    if strength <= 0.0_f32 {
        return;
    }
    let source = rgba.to_vec();
    for y in 0..height {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(height - 1);
        for x in 0..width {
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let target = (y * width + x) * 4;
            for channel in 0..3 {
                let mut values = [0u8; 9];
                let mut count = 0usize;
                for ny in y0..=y1 {
                    for nx in x0..=x1 {
                        values[count] = source[(ny * width + nx) * 4 + channel];
                        count += 1;
                    }
                }
                values[..count].sort_unstable();
                let median = values[count / 2] as f32;
                let original = source[target + channel] as f32;
                let blended = original + (median - original) * strength;
                rgba[target + channel] = blended.round().clamp(0.0_f32, 255.0_f32) as u8;
            }
        }
    }
}

fn apply_bevel_rgba(
    rgba: &mut [u8],
    width: usize,
    height: usize,
    strength: f32,
    angle_deg: f32,
    width_percent: f32,
) {
    if width < 3 || height < 3 || strength <= 0.0_f32 {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let mut luma = vec![0.0_f32; pixel_count];
    for (index, value) in luma.iter_mut().enumerate() {
        let offset = index * 4;
        *value = (0.2126_f32 * rgba[offset] as f32
            + 0.7152_f32 * rgba[offset + 1] as f32
            + 0.0722_f32 * rgba[offset + 2] as f32)
            / 255.0_f32;
    }
    let strength = strength.clamp(0.0_f32, 1.0_f32) * 0.6_f32;
    let step = ((width.min(height) as f32
        * (width_percent.clamp(0.0_f32, 100.0_f32) / 100.0_f32)
        * 0.02_f32)
        .round() as usize)
        .clamp(1, 64);
    let angle = if angle_deg.is_finite() {
        angle_deg.to_radians()
    } else {
        45.0_f32.to_radians()
    };
    let light_x = angle.cos();
    let light_y = angle.sin();
    for y in 0..height {
        let y0 = y.saturating_sub(step);
        let y1 = (y + step).min(height - 1);
        for x in 0..width {
            let x0 = x.saturating_sub(step);
            let x1 = (x + step).min(width - 1);
            let gx = luma[y * width + x1] - luma[y * width + x0];
            let gy = luma[y1 * width + x] - luma[y0 * width + x];
            let relief = (-gx * light_x - gy * light_y) * strength;
            if relief.abs() <= f32::EPSILON {
                continue;
            }
            let offset = (y * width + x) * 4;
            for channel in 0..3 {
                let value = clamp01(rgba[offset + channel] as f32 / 255.0_f32 + relief);
                rgba[offset + channel] = (value * 255.0_f32).round() as u8;
            }
        }
    }
}

fn apply_picture_mask_rgba(
    rgba: &mut [u8],
    width: usize,
    height: usize,
    shape: PictureMaskShape,
    feather: f32,
    invert: bool,
) {
    if width == 0 || height == 0 || shape == PictureMaskShape::None {
        return;
    }
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let feather = (if feather.is_finite() {
        feather.clamp(0.0_f32, 1.0_f32)
    } else {
        0.0_f32
    }) * 0.5_f32;
    let smooth = |value: f32| {
        let t = value.clamp(0.0_f32, 1.0_f32);
        t * t * (3.0_f32 - 2.0_f32 * t)
    };
    for y in 0..height {
        let ny = ((y as f32 + 0.5_f32) / height as f32) * 2.0_f32 - 1.0_f32;
        for x in 0..width {
            let nx = ((x as f32 + 0.5_f32) / width as f32) * 2.0_f32 - 1.0_f32;
            let coverage = match shape {
                PictureMaskShape::None => 1.0_f32,
                PictureMaskShape::Rectangle => {
                    if feather <= f32::EPSILON {
                        1.0_f32
                    } else {
                        let edge = (1.0_f32 - nx.abs()).min(1.0_f32 - ny.abs());
                        smooth(edge / feather)
                    }
                }
                PictureMaskShape::Ellipse => {
                    let radius = (nx * nx + ny * ny).sqrt();
                    if feather <= f32::EPSILON {
                        if radius <= 1.0_f32 {
                            1.0_f32
                        } else {
                            0.0_f32
                        }
                    } else {
                        smooth((1.0_f32 - radius) / feather)
                    }
                }
                PictureMaskShape::RoundedRectangle => {
                    let radius = 0.25_f32;
                    let corner = 1.0_f32 - radius;
                    let qx = nx.abs() - corner;
                    let qy = ny.abs() - corner;
                    let outside = (qx.max(0.0_f32).powi(2) + qy.max(0.0_f32).powi(2)).sqrt();
                    let distance = qx.max(qy).min(0.0_f32) + outside - radius;
                    if feather <= f32::EPSILON {
                        if distance <= 0.0_f32 {
                            1.0_f32
                        } else {
                            0.0_f32
                        }
                    } else {
                        smooth(-distance / feather)
                    }
                }
                PictureMaskShape::Triangle => {
                    let bottom = 1.0_f32 - ny;
                    let left = (ny + 2.0_f32 * nx + 1.0_f32) / 5.0_f32.sqrt();
                    let right = (ny - 2.0_f32 * nx + 1.0_f32) / 5.0_f32.sqrt();
                    let distance = bottom.min(left).min(right);
                    if feather <= f32::EPSILON {
                        if distance >= 0.0_f32 {
                            1.0_f32
                        } else {
                            0.0_f32
                        }
                    } else {
                        smooth(distance / feather)
                    }
                }
                PictureMaskShape::Diamond => {
                    let distance = (1.0_f32 - (nx.abs() + ny.abs())) / 2.0_f32.sqrt();
                    if feather <= f32::EPSILON {
                        if distance >= 0.0_f32 {
                            1.0_f32
                        } else {
                            0.0_f32
                        }
                    } else {
                        smooth(distance / feather)
                    }
                }
                PictureMaskShape::Star => {
                    let radius = (nx * nx + ny * ny).sqrt();
                    let angle = nx.atan2(-ny);
                    let limit = 0.45_f32 + 0.55_f32 * (2.5_f32 * angle).cos().abs();
                    let distance = limit - radius;
                    if feather <= f32::EPSILON {
                        if distance >= 0.0_f32 {
                            1.0_f32
                        } else {
                            0.0_f32
                        }
                    } else {
                        smooth(distance / feather)
                    }
                }
            };
            let coverage = if invert { 1.0_f32 - coverage } else { coverage };
            let offset = (y * width + x) * 4;
            let alpha = rgba[offset + 3] as f32 * coverage;
            rgba[offset + 3] = alpha.round().clamp(0.0_f32, 255.0_f32) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_adjustments_leave_pixels_unchanged() {
        let mut pixels = vec![10, 20, 30, 255, 40, 50, 60, 128];
        apply_image_adjustments_to_pixels(&mut pixels, 2, 1, &ImageAdjustments::default());
        assert_eq!(pixels, vec![10, 20, 30, 255, 40, 50, 60, 128]);
    }

    #[test]
    fn brightness_and_contrast_change_rgb_but_preserve_alpha() {
        let mut pixels = vec![80, 90, 100, 77];
        let adjustments = ImageAdjustments {
            brightness: 25.0_f32,
            contrast: 25.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert!(pixels[0] > 80);
        assert!(pixels[1] > 90);
        assert!(pixels[2] > 100);
        assert_eq!(pixels[3], 77);
    }

    #[test]
    fn adjustment_fingerprint_changes_with_a_non_default_value() {
        let neutral = ImageAdjustments::default();
        let mut adjusted = neutral;
        adjusted.saturation = 125.0_f32;
        assert_ne!(neutral.fingerprint(), adjusted.fingerprint());
        assert!(!adjusted.is_default());
    }

    #[test]
    fn presets_stay_inside_supported_ranges() {
        for preset in ImagePreset::ALL {
            let adjustments = preset.adjustments();
            assert!(
                adjustments.is_in_range(),
                "preset {} produced out-of-range values",
                preset.label()
            );
            assert!(!adjustments.is_default());
        }
    }

    #[test]
    fn adjustment_serde_defaults_missing_fields_and_clamps() {
        let parsed: ImageAdjustments =
            serde_json::from_value(serde_json::json!({ "brightness": 20.0 })).expect("parse");
        assert_eq!(parsed.brightness, 20.0_f32);
        assert_eq!(parsed.saturation, 100.0_f32);
        assert_eq!(parsed.contrast, 0.0_f32);

        let mut clamped = ImageAdjustments {
            brightness: 999.0_f32,
            contrast: -999.0_f32,
            saturation: -5.0_f32,
            exposure: 99.0_f32,
            sharpen: 999.0_f32,
            ..ImageAdjustments::default()
        };
        clamped.clamp();
        assert_eq!(clamped.brightness, 100.0_f32);
        assert_eq!(clamped.contrast, -100.0_f32);
        assert_eq!(clamped.saturation, 0.0_f32);
        assert_eq!(clamped.exposure, 3.0_f32);
        assert_eq!(clamped.sharpen, 100.0_f32);
        assert!(clamped.is_in_range());
    }

    #[test]
    fn blur_spreads_a_high_contrast_pixel() {
        let mut pixels = vec![0u8; 5 * 5 * 4];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        let center = (2 * 5 + 2) * 4;
        pixels[center] = 255;
        pixels[center + 1] = 255;
        pixels[center + 2] = 255;
        let adjustments = ImageAdjustments {
            blur: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 5, 5, &adjustments);
        assert!(pixels[center] < 255, "center should lose intensity");
        let neighbor = (2 * 5 + 1) * 4;
        assert!(pixels[neighbor] > 0, "neighbor should gain intensity");
        assert_eq!(pixels[center + 3], 255, "alpha stays untouched");
    }

    #[test]
    fn grain_changes_pixels_deterministically() {
        let mut pixels = vec![128u8; 8 * 8 * 4];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        let original = pixels.clone();
        let adjustments = ImageAdjustments {
            grain: 70.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 8, 8, &adjustments);
        assert_ne!(pixels, original);
        for pixel in pixels.as_chunks::<4>().0 {
            assert_eq!(pixel[3], 255);
        }
    }

    #[test]
    fn auto_tone_suggests_lift_for_dark_image() {
        let pixels = vec![12u8; 16 * 16 * 4];
        let (exposure, contrast) = auto_tone_parameters(&pixels, 16, 16);
        assert!(exposure > 0.0_f32, "dark image should be brightened");
        assert!(exposure <= 2.0_f32);
        assert_eq!(contrast, 0.0_f32, "uniform image has no usable range");
    }

    #[test]
    fn auto_white_balance_cools_warm_image() {
        let mut pixels = vec![0u8; 8 * 8 * 4];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[0] = 200;
            pixel[1] = 120;
            pixel[2] = 60;
            pixel[3] = 255;
        }
        let (temperature, tint) = auto_white_balance_parameters(&pixels, 8, 8);
        assert!(temperature < 0.0_f32, "warm image should be cooled");
        assert!(tint.is_finite());
        assert!(temperature.abs() <= 80.0_f32);
        assert!(tint.abs() <= 80.0_f32);
    }

    #[test]
    fn color_overlay_blends_rgb_and_preserves_alpha() {
        let mut pixels = vec![100u8, 100, 100, 255, 0, 0, 0, 255];
        let adjustments = ImageAdjustments {
            overlay_color: [255, 0, 0, 255],
            overlay_opacity: 50.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 2, 1, &adjustments);
        assert_eq!(&pixels[0..3], &[178, 50, 50]);
        assert_eq!(pixels[3], 255);
        assert_eq!(&pixels[4..7], &[128, 0, 0]);
        assert_eq!(pixels[7], 255);
    }

    #[test]
    fn color_overlay_supports_multiply_and_screen_modes() {
        let mut multiply = vec![128u8, 128, 128, 255];
        let multiply_adjustments = ImageAdjustments {
            overlay_color: [255, 0, 0, 255],
            overlay_opacity: 100.0_f32,
            overlay_blend: OverlayBlendMode::Multiply,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut multiply, 1, 1, &multiply_adjustments);
        assert_eq!(&multiply[0..3], &[128, 0, 0]);

        let mut screen = vec![128u8, 128, 128, 255];
        let screen_adjustments = ImageAdjustments {
            overlay_color: [255, 0, 0, 255],
            overlay_opacity: 100.0_f32,
            overlay_blend: OverlayBlendMode::Screen,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut screen, 1, 1, &screen_adjustments);
        assert_eq!(&screen[0..3], &[255, 128, 128]);
    }

    #[test]
    fn levels_remap_black_white_and_gamma() {
        let mut pixels = vec![153u8, 153, 153, 255];
        let adjustments = ImageAdjustments {
            levels_black: 20.0_f32,
            levels_white: 80.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert_eq!(&pixels[0..3], &[170, 170, 170]);

        let mut gamma_pixels = vec![64u8, 64, 64, 255];
        let gamma_adjustments = ImageAdjustments {
            gamma: 2.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut gamma_pixels, 1, 1, &gamma_adjustments);
        assert_eq!(&gamma_pixels[0..3], &[128, 128, 128]);
    }

    #[test]
    fn hue_and_lightness_use_hsl_rotation() {
        let mut red = vec![255u8, 0, 0, 255];
        let hue_adjustments = ImageAdjustments {
            hue_shift: 120.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut red, 1, 1, &hue_adjustments);
        assert_eq!(&red[0..3], &[0, 255, 0]);

        let mut gray = vec![128u8, 128, 128, 255];
        let light_adjustments = ImageAdjustments {
            lightness: 50.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut gray, 1, 1, &light_adjustments);
        assert_eq!(&gray[0..3], &[192, 192, 192]);
    }

    #[test]
    fn glow_blooms_highlights_into_neighbors() {
        let mut pixels = vec![0u8; 5 * 5 * 4];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        let center = (2 * 5 + 2) * 4;
        pixels[center..center + 3].copy_from_slice(&[255, 255, 255]);
        let adjustments = ImageAdjustments {
            glow: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 5, 5, &adjustments);
        let neighbor = (2 * 5 + 1) * 4;
        assert!(pixels[neighbor] > 0, "glow should spread into a neighbor");
        assert_eq!(pixels[center + 3], 255, "alpha stays untouched");
    }

    #[test]
    fn registered_lut_applies_to_rgb_pixels() {
        let text = "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n".to_string()
            + "1 1 0\n0 1 0\n1 0 0\n0 0 0\n";
        let lut = crate::lut::Lut3d::parse_cube(&text).expect("invert LUT");
        let id = lut.content_id();
        crate::lut::register_lut(id, &lut);
        let mut pixels = vec![255u8, 0, 0, 255];
        let adjustments = ImageAdjustments {
            lut_id: id,
            lut_amount: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert_eq!(&pixels[0..3], &[0, 255, 255]);
        assert_eq!(pixels[3], 255);
    }

    #[test]
    fn five_point_curve_darkens_midtones() {
        let curve = [0.0_f32, 0.0_f32, 0.25_f32, 0.75_f32, 1.0_f32];
        assert!((curve_value(curve, 0.5_f32) - 0.25_f32).abs() < 0.001_f32);
        let mut pixels = vec![128u8, 128, 128, 255];
        let adjustments = ImageAdjustments {
            curve,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert!(pixels[0] < 100, "curve should darken midtones");
        assert_eq!(pixels[3], 255);
    }

    #[test]
    fn bevel_embosses_a_luminance_edge_and_preserves_alpha() {
        let mut pixels = vec![0u8; 3 * 3 * 4];
        for y in 0..3 {
            for x in 0..3 {
                let value = match x {
                    0 => 0,
                    1 => 128,
                    _ => 255,
                };
                let offset = (y * 3 + x) * 4;
                pixels[offset] = value;
                pixels[offset + 1] = value;
                pixels[offset + 2] = value;
                pixels[offset + 3] = 255;
            }
        }
        let adjustments = ImageAdjustments {
            bevel: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 3, 3, &adjustments);
        let middle = 4 * 4;
        assert!(
            pixels[middle] < 128,
            "bevel should shade the bright-side edge"
        );
        assert_eq!(pixels[middle + 3], 255);
    }

    #[test]
    fn vibrance_boosts_muted_color_more_than_saturated_color() {
        let mut pixels = vec![128u8, 128, 160, 255, 255, 0, 0, 255];
        let adjustments = ImageAdjustments {
            vibrance: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 2, 1, &adjustments);
        let muted_max = *pixels[0..3].iter().max().unwrap();
        let muted_min = *pixels[0..3].iter().min().unwrap();
        let muted_spread = muted_max - muted_min;
        assert!(muted_spread > 32, "muted color should gain saturation");
        assert_eq!(&pixels[4..7], &[255, 0, 0]);
        assert_eq!(pixels[3], 255);
    }

    #[test]
    fn clarity_adds_local_contrast_around_a_bright_center() {
        let mut pixels = vec![64u8; 5 * 5 * 4];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        let center = (2 * 5 + 2) * 4;
        pixels[center..center + 3].copy_from_slice(&[128, 128, 128]);
        let adjustments = ImageAdjustments {
            clarity: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 5, 5, &adjustments);
        assert!(
            pixels[center] > 128,
            "clarity should boost the local bright center"
        );
        assert_eq!(pixels[center + 3], 255);
    }

    #[test]
    fn picture_mask_feathers_corners_for_ellipse_and_edges_for_rectangle() {
        let mut ellipse = vec![255u8; 9 * 9 * 4];
        for pixel in ellipse.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        let ellipse_adjustments = ImageAdjustments {
            mask_shape: PictureMaskShape::Ellipse,
            mask_feather: 50.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut ellipse, 9, 9, &ellipse_adjustments);
        assert_eq!(ellipse[3], 0, "ellipse mask should hide corners");
        let ellipse_center = (4 * 9 + 4) * 4;
        assert_eq!(ellipse[ellipse_center + 3], 255);

        let mut rectangle = vec![255u8; 5 * 5 * 4];
        for pixel in rectangle.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        let rectangle_adjustments = ImageAdjustments {
            mask_shape: PictureMaskShape::Rectangle,
            mask_feather: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut rectangle, 5, 5, &rectangle_adjustments);
        assert!(rectangle[3] < 128, "rectangle mask should fade edges");
        let rectangle_center = (2 * 5 + 2) * 4;
        assert_eq!(rectangle[rectangle_center + 3], 255);
    }

    #[test]
    fn per_channel_curve_only_changes_its_own_channel() {
        let mut pixels = vec![128u8, 128, 128, 255];
        let adjustments = ImageAdjustments {
            curve_red: [0.0_f32, 0.0_f32, 0.25_f32, 0.75_f32, 1.0_f32],
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert!(pixels[0] < 100, "red curve should darken red");
        assert_eq!(&pixels[1..3], &[128, 128]);
        assert_eq!(pixels[3], 255);
    }

    #[test]
    fn bevel_angle_reverses_highlight_direction() {
        let mut pixels = vec![0u8; 3 * 3 * 4];
        for y in 0..3 {
            for x in 0..3 {
                let value = match x {
                    0 => 0,
                    1 => 128,
                    _ => 255,
                };
                let offset = (y * 3 + x) * 4;
                pixels[offset] = value;
                pixels[offset + 1] = value;
                pixels[offset + 2] = value;
                pixels[offset + 3] = 255;
            }
        }
        let adjustments = ImageAdjustments {
            bevel: 100.0_f32,
            bevel_angle_deg: 225.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 3, 3, &adjustments);
        let middle = 4 * 4;
        assert!(
            pixels[middle] > 128,
            "reversed light should brighten the edge"
        );
    }

    #[test]
    fn rounded_rectangle_mask_and_invert_control_coverage() {
        let mut pixels = vec![255u8; 21 * 21 * 4];
        let adjustments = ImageAdjustments {
            mask_shape: PictureMaskShape::RoundedRectangle,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 21, 21, &adjustments);
        let corner = 3;
        let center = ((10 * 21 + 10) * 4) + 3;
        assert_eq!(pixels[corner], 0, "rounded corner should be masked out");
        assert_eq!(
            pixels[center], 255,
            "rounded rectangle center stays visible"
        );

        let mut inverted = vec![255u8; 21 * 21 * 4];
        let adjustments = ImageAdjustments {
            mask_shape: PictureMaskShape::RoundedRectangle,
            mask_invert: true,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut inverted, 21, 21, &adjustments);
        assert_eq!(inverted[corner], 255, "inverted corner becomes visible");
        assert_eq!(inverted[center], 0, "inverted center becomes transparent");
    }

    #[test]
    fn triangle_diamond_and_star_masks_cover_center_and_hide_corners() {
        for shape in [
            PictureMaskShape::Triangle,
            PictureMaskShape::Diamond,
            PictureMaskShape::Star,
        ] {
            let mut pixels = vec![255u8; 21 * 21 * 4];
            let adjustments = ImageAdjustments {
                mask_shape: shape,
                ..ImageAdjustments::default()
            };
            apply_image_adjustments_to_pixels(&mut pixels, 21, 21, &adjustments);
            let corner = 3;
            let center = ((10 * 21 + 10) * 4) + 3;
            assert_eq!(pixels[center], 255, "{shape:?} center");
            assert_eq!(pixels[corner], 0, "{shape:?} corner");
        }
    }

    #[test]
    fn straighten_rotates_clockwise_and_covers_frame() {
        let mut pixels = vec![
            255, 0, 0, 255, // red
            0, 255, 0, 255, // green
            0, 0, 255, 255, // blue
            255, 255, 255, 255, // white
        ];
        apply_straighten_rgba(&mut pixels, 2, 2, 90.0_f32);
        assert_eq!(&pixels[0..4], &[0, 0, 255, 255]);
        assert_eq!(&pixels[4..8], &[255, 0, 0, 255]);
        assert_eq!(&pixels[8..12], &[255, 255, 255, 255]);
        assert_eq!(&pixels[12..16], &[0, 255, 0, 255]);
    }

    #[test]
    fn vertical_perspective_keeps_top_and_narrows_bottom_source_region() {
        let mut pixels = vec![0u8; 4 * 4 * 4];
        for y in 0..4 {
            for x in 0..4 {
                let index = (y * 4 + x) * 4;
                pixels[index] = (x * 60) as u8;
                pixels[index + 1] = (y * 60) as u8;
                pixels[index + 2] = 0;
                pixels[index + 3] = 255;
            }
        }
        let original = pixels.clone();
        apply_perspective_rgba(&mut pixels, 4, 4, 0.0_f32, 100.0_f32);
        assert_eq!(&pixels[0..16], &original[0..16]);
        assert_ne!(&pixels[48..64], &original[48..64]);
        for alpha_index in (3..pixels.len()).step_by(4) {
            assert_eq!(pixels[alpha_index], 255);
        }
    }

    #[test]
    fn duotone_gradient_maps_luma_between_shadow_and_highlight() {
        let mut pixels = vec![128u8, 128, 128, 255];
        let adjustments = ImageAdjustments {
            duotone_shadow: [0, 0, 0, 255],
            duotone_highlight: [255, 0, 0, 255],
            duotone_amount: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert_eq!(pixels[1], 0);
        assert_eq!(pixels[2], 0);
        assert!(
            pixels[0].abs_diff(128) <= 1,
            "mid gray should map near half red"
        );
        assert_eq!(pixels[3], 255);
    }

    #[test]
    fn posterize_and_threshold_quantize_rgb_and_preserve_alpha() {
        let mut pixels = vec![128u8, 64, 255, 200];
        let adjustments = ImageAdjustments {
            posterize_levels: 2,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert_eq!(pixels[0], 255);
        assert_eq!(pixels[1], 0);
        assert_eq!(pixels[2], 255);
        assert_eq!(pixels[3], 200);

        let mut threshold_pixels = vec![128u8, 128, 128, 200];
        let adjustments = ImageAdjustments {
            threshold: 50.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut threshold_pixels, 1, 1, &adjustments);
        assert_eq!(&threshold_pixels[0..3], &[255, 255, 255]);
        assert_eq!(threshold_pixels[3], 200);
        let mut dark_threshold = vec![128u8, 128, 128, 200];
        let adjustments = ImageAdjustments {
            threshold: 60.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut dark_threshold, 1, 1, &adjustments);
        assert_eq!(&dark_threshold[0..3], &[0, 0, 0]);
    }

    #[test]
    fn median_denoise_removes_isolated_noise_and_preserves_alpha() {
        let mut pixels = vec![255u8; 3 * 3 * 4];
        for pixel in pixels.chunks_mut(4) {
            pixel[3] = 200;
        }
        let center = (3 + 1) * 4;
        pixels[center] = 0;
        pixels[center + 1] = 0;
        pixels[center + 2] = 0;
        let adjustments = ImageAdjustments {
            denoise: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 3, 3, &adjustments);
        assert_eq!(&pixels[center..center + 3], &[255, 255, 255]);
        assert_eq!(pixels[center + 3], 200);
    }

    #[test]
    fn white_balance_presets_are_bounded_and_daylight_is_neutral() {
        assert_eq!(
            WhiteBalancePreset::Daylight.temperature_tint(),
            (0.0_f32, 0.0_f32)
        );
        for preset in WhiteBalancePreset::ALL {
            let (temperature, tint) = preset.temperature_tint();
            assert!((-100.0_f32..=100.0_f32).contains(&temperature));
            assert!((-100.0_f32..=100.0_f32).contains(&tint));
        }
    }

    #[test]
    fn split_toning_tints_shadows_and_preserves_alpha() {
        let mut pixels = vec![0u8, 0, 0, 200];
        let adjustments = ImageAdjustments {
            split_shadow: [255, 0, 0, 255],
            split_amount: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert!(pixels[0] > 0, "shadow should gain red tint");
        assert_eq!(pixels[1], 0);
        assert_eq!(pixels[2], 0);
        assert_eq!(pixels[3], 200);
    }

    #[test]
    fn color_balance_tints_midtones_and_preserves_alpha() {
        let mut pixels = vec![128u8, 128, 128, 200];
        let adjustments = ImageAdjustments {
            color_balance_mid: [255, 0, 0, 255],
            color_balance_amount: 100.0_f32,
            ..ImageAdjustments::default()
        };
        apply_image_adjustments_to_pixels(&mut pixels, 1, 1, &adjustments);
        assert!(pixels[0] > 128, "midtones should gain red tint");
        assert!(pixels[1] < 128);
        assert!(pixels[2] < 128);
        assert_eq!(pixels[3], 200);
    }
}
