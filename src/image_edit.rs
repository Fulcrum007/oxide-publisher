//! Non-destructive basic image adjustments shared by the canvas, printing, PDF, and clipboard
//! rendering paths.

use crate::model::ImageAdjustments;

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

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0_f32, 1.0_f32)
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
    let shadows = adjustments.shadows / 100.0_f32;
    let highlights = adjustments.highlights / 100.0_f32;
    let vignette = adjustments.vignette / 100.0_f32;
    let r_mult = exposure * (1.0_f32 + 0.18_f32 * temperature - 0.05_f32 * tint);
    let g_mult = exposure * (1.0_f32 + 0.18_f32 * tint - 0.02_f32 * temperature);
    let b_mult = exposure * (1.0_f32 - 0.18_f32 * temperature - 0.05_f32 * tint);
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

    if adjustments.blur > 0.0_f32 && width > 2 && height > 2 {
        let radius = ((adjustments.blur / 100.0_f32) * (width.min(height) as f32 * 0.02_f32))
            .round() as usize;
        box_blur_rgb(rgba, width, height, radius.clamp(1, 64));
    }
    if adjustments.sharpen > 0.0_f32 {
        sharpen_rgb(rgba, width, height, adjustments.sharpen / 100.0_f32);
    }
    if adjustments.grain > 0.0_f32 {
        apply_grain_rgba(rgba, width, height, adjustments.grain / 100.0_f32);
    }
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
}
