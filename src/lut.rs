//! 3D `.cube` LUT parsing, registration, and application.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lut3d {
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    /// RGB samples in `.cube` order: red varies fastest, then green, then blue.
    pub data: Vec<[f32; 3]>,
}

impl Default for Lut3d {
    fn default() -> Self {
        Self {
            size: 0,
            domain_min: [0.0; 3],
            domain_max: [1.0; 3],
            data: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LutProfile {
    pub id: u64,
    pub name: String,
    pub lut: Lut3d,
}

impl Lut3d {
    pub fn parse_cube(text: &str) -> Result<Self, String> {
        let mut size: Option<usize> = None;
        let mut domain_min = [0.0_f32; 3];
        let mut domain_max = [1.0_f32; 3];
        let mut data: Vec<[f32; 3]> = Vec::new();
        for (line_number, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            let Some(first) = parts.first().copied() else {
                continue;
            };
            match first {
                "TITLE" => {}
                "LUT_3D_SIZE" => {
                    let parsed = parts
                        .get(1)
                        .and_then(|value| value.parse::<usize>().ok())
                        .ok_or_else(|| {
                            format!("Invalid LUT_3D_SIZE on line {}", line_number + 1)
                        })?;
                    size = Some(parsed);
                }
                "LUT_1D_SIZE" => {
                    return Err("1D LUTs are not supported; use a 3D .cube LUT".to_string());
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    if parts.len() < 4 {
                        return Err(format!(
                            "{} needs three values on line {}",
                            first,
                            line_number + 1
                        ));
                    }
                    let mut values = [0.0_f32; 3];
                    for (index, value) in values.iter_mut().enumerate() {
                        *value = parts[index + 1].parse::<f32>().map_err(|_| {
                            format!("Invalid {} on line {}", first, line_number + 1)
                        })?;
                        if !value.is_finite() {
                            return Err(format!(
                                "Non-finite {} value on line {}",
                                first,
                                line_number + 1
                            ));
                        }
                    }
                    if first == "DOMAIN_MIN" {
                        domain_min = values;
                    } else {
                        domain_max = values;
                    }
                }
                "LUT_3D_INPUT_RANGE" | "LUT_1D_INPUT_RANGE" => {
                    // Legacy/optional syntax. The standard 0..1 domain is assumed.
                }
                _ => {
                    if parts.len() < 3 {
                        return Err(format!(
                            "Expected an RGB data row on line {}",
                            line_number + 1
                        ));
                    }
                    let mut rgb = [0.0_f32; 3];
                    for (index, value) in rgb.iter_mut().enumerate() {
                        *value = parts[index].parse::<f32>().map_err(|_| {
                            format!("Invalid RGB value on line {}", line_number + 1)
                        })?;
                        if !value.is_finite() {
                            return Err(format!(
                                "Non-finite RGB value on line {}",
                                line_number + 1
                            ));
                        }
                        *value = value.clamp(0.0_f32, 1.0_f32);
                    }
                    data.push(rgb);
                }
            }
        }
        let size = size.ok_or_else(|| "Missing LUT_3D_SIZE".to_string())?;
        if !(2..=64).contains(&size) {
            return Err(format!(
                "LUT_3D_SIZE must be between 2 and 64 (got {})",
                size
            ));
        }
        for channel in 0..3 {
            if domain_max[channel] <= domain_min[channel] {
                return Err("LUT DOMAIN_MAX must be greater than DOMAIN_MIN".to_string());
            }
        }
        let expected = size.saturating_mul(size).saturating_mul(size);
        if data.len() != expected {
            return Err(format!(
                "LUT expects {} RGB rows for size {} but found {}",
                expected,
                size,
                data.len()
            ));
        }
        Ok(Self {
            size,
            domain_min,
            domain_max,
            data,
        })
    }

    pub fn content_id(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.size.hash(&mut hasher);
        self.domain_min
            .iter()
            .for_each(|value| value.to_bits().hash(&mut hasher));
        self.domain_max
            .iter()
            .for_each(|value| value.to_bits().hash(&mut hasher));
        for color in &self.data {
            color
                .iter()
                .for_each(|value| value.to_bits().hash(&mut hasher));
        }
        hasher.finish()
    }

    pub fn sample(&self, r: f32, g: f32, b: f32) -> [f32; 3] {
        if self.size < 2 || self.data.len() < self.size * self.size * self.size {
            return [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)];
        }
        let normalize = |value: f32, min: f32, max: f32| -> f32 {
            if (max - min).abs() <= f32::EPSILON {
                0.0_f32
            } else {
                ((value - min) / (max - min)).clamp(0.0_f32, 1.0_f32)
            }
        };
        let nr = normalize(r, self.domain_min[0], self.domain_max[0]);
        let ng = normalize(g, self.domain_min[1], self.domain_max[1]);
        let nb = normalize(b, self.domain_min[2], self.domain_max[2]);
        let max = (self.size - 1) as f32;
        let x = nr * max;
        let y = ng * max;
        let z = nb * max;
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let z0 = z.floor() as usize;
        let x1 = (x0 + 1).min(self.size - 1);
        let y1 = (y0 + 1).min(self.size - 1);
        let z1 = (z0 + 1).min(self.size - 1);
        let fx = x - x0 as f32;
        let fy = y - y0 as f32;
        let fz = z - z0 as f32;
        let at = |ix: usize, iy: usize, iz: usize| -> [f32; 3] {
            self.data[ix + iy * self.size + iz * self.size * self.size]
        };
        let lerp = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            ]
        };
        let c00 = lerp(at(x0, y0, z0), at(x1, y0, z0), fx);
        let c10 = lerp(at(x0, y1, z0), at(x1, y1, z0), fx);
        let c01 = lerp(at(x0, y0, z1), at(x1, y0, z1), fx);
        let c11 = lerp(at(x0, y1, z1), at(x1, y1, z1), fx);
        let c0 = lerp(c00, c10, fy);
        let c1 = lerp(c01, c11, fy);
        lerp(c0, c1, fz)
    }
}

fn registry() -> &'static Mutex<HashMap<u64, Arc<Lut3d>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<u64, Arc<Lut3d>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_lut(id: u64, lut: &Lut3d) {
    if let Ok(mut registry) = registry().lock() {
        registry.entry(id).or_insert_with(|| Arc::new(lut.clone()));
    }
}

pub fn register_luts(luts: &BTreeMap<u64, LutProfile>) {
    for (id, profile) in luts {
        register_lut(*id, &profile.lut);
    }
}

pub fn lookup_lut(id: u64) -> Option<Arc<Lut3d>> {
    registry()
        .lock()
        .ok()
        .and_then(|registry| registry.get(&id).cloned())
}

pub fn apply_lut_to_rgba(rgba: &mut [u8], width: usize, height: usize, lut: &Lut3d, amount: f32) {
    let Some(pixel_count) = width.checked_mul(height) else {
        return;
    };
    if pixel_count == 0 || rgba.len() < pixel_count.saturating_mul(4) {
        return;
    }
    let amount = if amount.is_finite() {
        amount.clamp(0.0_f32, 1.0_f32)
    } else {
        0.0_f32
    };
    if amount <= 0.0_f32 {
        return;
    }
    for index in 0..pixel_count {
        let offset = index * 4;
        let r = rgba[offset] as f32 / 255.0_f32;
        let g = rgba[offset + 1] as f32 / 255.0_f32;
        let b = rgba[offset + 2] as f32 / 255.0_f32;
        let mapped = lut.sample(r, g, b);
        for channel in 0..3 {
            let base = rgba[offset + channel] as f32 / 255.0_f32;
            let out = base + (mapped[channel] - base) * amount;
            rgba[offset + channel] = (out.clamp(0.0_f32, 1.0_f32) * 255.0_f32).round() as u8;
        }
    }
}

pub fn parse_cube_file(path: &str) -> Result<LutProfile, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("Could not read LUT file: {}", error))?;
    let lut = Lut3d::parse_cube(&text)?;
    let id = lut.content_id();
    let name = std::path::Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.trim().is_empty())
        .unwrap_or("LUT")
        .to_string();
    Ok(LutProfile { id, name, lut })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity_cube() -> &'static str {
        "TITLE \"Identity\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n\
         0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n"
    }

    #[test]
    fn parse_identity_cube_and_sample_trilinearly() {
        let lut = Lut3d::parse_cube(identity_cube()).expect("identity LUT");
        assert_eq!(lut.size, 2);
        assert_eq!(lut.content_id(), lut.content_id());
        assert!((lut.sample(0.25, 0.5, 0.75)[0] - 0.25).abs() < 0.001);
        assert!((lut.sample(0.25, 0.5, 0.75)[1] - 0.5).abs() < 0.001);
        assert!((lut.sample(0.25, 0.5, 0.75)[2] - 0.75).abs() < 0.001);
    }

    #[test]
    fn reject_bad_lut_shapes() {
        assert!(Lut3d::parse_cube("LUT_1D_SIZE 16\n").is_err());
        assert!(Lut3d::parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_err());
    }
}
