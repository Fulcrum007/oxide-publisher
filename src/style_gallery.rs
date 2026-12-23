//! Curated, reusable visual styles for the in-app Style Gallery.

use crate::image_edit::ImagePreset;
use crate::model::{
    ElementPayload, FillStyle, ImageAdjustments, LayoutElement, ShadowEffect, StrokeStyle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GalleryCategory {
    #[default]
    Shapes,
    Text,
    Images,
}

impl GalleryCategory {
    pub const ALL: &'static [Self] = &[Self::Shapes, Self::Text, Self::Images];

    pub fn label(self) -> &'static str {
        match self {
            Self::Shapes => "Shapes",
            Self::Text => "Text",
            Self::Images => "Images",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GalleryPreset {
    Ink,
    Paper,
    Blueprint,
    Ember,
    Forest,
    Glass,
    Midnight,
    Gold,
    Monochrome,
    TextInk,
    TextDisplay,
    TextEditorialBlue,
    TextGoldLeaf,
    TextNeon,
    TextChalk,
    TextSoftShadow,
    ImageWarm,
    ImageCool,
    ImageVivid,
    ImageFade,
    ImageHighContrast,
    ImagePortrait,
}

impl GalleryPreset {
    pub const ALL: &'static [Self] = &[
        Self::Ink,
        Self::Paper,
        Self::Blueprint,
        Self::Ember,
        Self::Forest,
        Self::Glass,
        Self::Midnight,
        Self::Gold,
        Self::Monochrome,
        Self::TextInk,
        Self::TextDisplay,
        Self::TextEditorialBlue,
        Self::TextGoldLeaf,
        Self::TextNeon,
        Self::TextChalk,
        Self::TextSoftShadow,
        Self::ImageWarm,
        Self::ImageCool,
        Self::ImageVivid,
        Self::ImageFade,
        Self::ImageHighContrast,
        Self::ImagePortrait,
    ];

    pub fn category(self) -> GalleryCategory {
        match self {
            Self::Ink
            | Self::Paper
            | Self::Blueprint
            | Self::Ember
            | Self::Forest
            | Self::Glass
            | Self::Midnight
            | Self::Gold
            | Self::Monochrome => GalleryCategory::Shapes,
            Self::TextInk
            | Self::TextDisplay
            | Self::TextEditorialBlue
            | Self::TextGoldLeaf
            | Self::TextNeon
            | Self::TextChalk
            | Self::TextSoftShadow => GalleryCategory::Text,
            Self::ImageWarm
            | Self::ImageCool
            | Self::ImageVivid
            | Self::ImageFade
            | Self::ImageHighContrast
            | Self::ImagePortrait => GalleryCategory::Images,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ink => "Ink",
            Self::Paper => "Paper",
            Self::Blueprint => "Blueprint",
            Self::Ember => "Ember",
            Self::Forest => "Forest",
            Self::Glass => "Glass",
            Self::Midnight => "Midnight",
            Self::Gold => "Gold",
            Self::Monochrome => "Monochrome",
            Self::TextInk => "Ink",
            Self::TextDisplay => "Display",
            Self::TextEditorialBlue => "Editorial Blue",
            Self::TextGoldLeaf => "Gold Leaf",
            Self::TextNeon => "Neon",
            Self::TextChalk => "Chalk",
            Self::TextSoftShadow => "Soft Shadow",
            Self::ImageWarm => "Warm",
            Self::ImageCool => "Cool",
            Self::ImageVivid => "Vivid",
            Self::ImageFade => "Fade",
            Self::ImageHighContrast => "High Contrast",
            Self::ImagePortrait => "Portrait",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Ink => "Deep modern fill",
            Self::Paper => "Warm paper card",
            Self::Blueprint => "Crisp blue outline",
            Self::Ember => "Warm orange accent",
            Self::Forest => "Deep green accent",
            Self::Glass => "Soft gradient panel",
            Self::Midnight => "Dark card with cool edge",
            Self::Gold => "Cream card with gold edge",
            Self::Monochrome => "Neutral editorial",
            Self::TextInk => "Clean dark type",
            Self::TextDisplay => "Bold editorial heading",
            Self::TextEditorialBlue => "Confident blue headline",
            Self::TextGoldLeaf => "Outlined gold display",
            Self::TextNeon => "Bright outlined accent",
            Self::TextChalk => "Light type on dark surfaces",
            Self::TextSoftShadow => "Subtle lifted text",
            Self::ImageWarm => "Golden photo tone",
            Self::ImageCool => "Cool clean photo tone",
            Self::ImageVivid => "Punchy color and detail",
            Self::ImageFade => "Muted soft look",
            Self::ImageHighContrast => "Dramatic tonal separation",
            Self::ImagePortrait => "Gentle portrait polish",
        }
    }

    pub fn swatch(self) -> [u8; 4] {
        match self {
            Self::Ink | Self::TextInk => [28, 33, 43, 255],
            Self::Paper => [250, 247, 240, 255],
            Self::Blueprint | Self::TextEditorialBlue => [48, 98, 175, 255],
            Self::Ember => [196, 86, 34, 255],
            Self::Forest => [38, 112, 71, 255],
            Self::Glass => [225, 236, 249, 255],
            Self::Midnight => [28, 34, 52, 255],
            Self::Gold | Self::TextGoldLeaf => [167, 128, 38, 255],
            Self::Monochrome => [120, 120, 120, 255],
            Self::TextDisplay => [22, 28, 42, 255],
            Self::TextNeon => [238, 92, 212, 255],
            Self::TextChalk => [248, 248, 242, 255],
            Self::TextSoftShadow => [40, 46, 60, 255],
            Self::ImageWarm => [219, 166, 98, 255],
            Self::ImageCool => [103, 155, 205, 255],
            Self::ImageVivid => [214, 84, 96, 255],
            Self::ImageFade => [176, 170, 160, 255],
            Self::ImageHighContrast => [35, 35, 35, 255],
            Self::ImagePortrait => [198, 154, 134, 255],
        }
    }

    pub fn matches_search(self, search: &str) -> bool {
        let query = search.trim().to_lowercase();
        query.is_empty()
            || self.name().to_lowercase().contains(&query)
            || self.description().to_lowercase().contains(&query)
    }

    pub fn apply_to_element(self, elem: &mut LayoutElement) -> bool {
        match self.category() {
            GalleryCategory::Shapes => {
                let (fill, stroke, shadow) = self.shape_style().expect("shape preset");
                match &mut elem.payload {
                    ElementPayload::Shape {
                        fill: target_fill,
                        stroke: target_stroke,
                        shadow: target_shadow,
                        ..
                    } => {
                        *target_fill = fill;
                        *target_stroke = stroke;
                        *target_shadow = shadow;
                        true
                    }
                    ElementPayload::PictureFrame {
                        fill: target_fill,
                        stroke: target_stroke,
                        shadow: target_shadow,
                        ..
                    } => {
                        *target_fill = fill;
                        *target_stroke = stroke;
                        *target_shadow = shadow;
                        true
                    }
                    _ => false,
                }
            }
            GalleryCategory::Text => {
                let ElementPayload::TextFrame { style, .. } = &mut elem.payload else {
                    return false;
                };
                match self {
                    Self::TextInk => {
                        style.color = [24, 32, 48, 255];
                        style.bold = false;
                        style.italic = false;
                        style.outline_width = 0.0_f32;
                        style.shadow.enabled = false;
                    }
                    Self::TextDisplay => {
                        style.color = [22, 28, 42, 255];
                        style.bold = true;
                        style.outline_width = 0.0_f32;
                        style.shadow = soft_shadow([0, 0, 0, 55], 1.5_f32, 2.5_f32, 4.0_f32);
                    }
                    Self::TextEditorialBlue => {
                        style.color = [30, 82, 160, 255];
                        style.bold = true;
                        style.outline_width = 0.0_f32;
                        style.shadow.enabled = false;
                    }
                    Self::TextGoldLeaf => {
                        style.color = [140, 98, 22, 255];
                        style.bold = true;
                        style.outline_width = 0.8_f32;
                        style.outline_color = [255, 244, 205, 255];
                        style.shadow = soft_shadow([0, 0, 0, 50], 1.5_f32, 2.0_f32, 3.0_f32);
                    }
                    Self::TextNeon => {
                        style.color = [238, 92, 212, 255];
                        style.bold = true;
                        style.outline_width = 1.5_f32;
                        style.outline_color = [255, 255, 255, 255];
                        style.shadow = soft_shadow([255, 60, 220, 90], 0.0_f32, 0.0_f32, 8.0_f32);
                    }
                    Self::TextChalk => {
                        style.color = [248, 248, 242, 255];
                        style.bold = false;
                        style.outline_width = 0.5_f32;
                        style.outline_color = [30, 30, 30, 255];
                        style.shadow.enabled = false;
                    }
                    Self::TextSoftShadow => {
                        style.color = [30, 36, 48, 255];
                        style.bold = false;
                        style.outline_width = 0.0_f32;
                        style.shadow = soft_shadow([0, 0, 0, 70], 2.0_f32, 3.0_f32, 5.0_f32);
                    }
                    _ => return false,
                }
                true
            }
            GalleryCategory::Images => {
                let ElementPayload::PictureFrame { adjustments, .. } = &mut elem.payload else {
                    return false;
                };
                let preset = match self {
                    Self::ImageWarm => ImagePreset::Warm,
                    Self::ImageCool => ImagePreset::Cool,
                    Self::ImageVivid => ImagePreset::Vivid,
                    Self::ImageFade => ImagePreset::Fade,
                    Self::ImageHighContrast => ImagePreset::HighContrast,
                    Self::ImagePortrait => ImagePreset::Portrait,
                    _ => return false,
                };
                *adjustments = preset.adjustments();
                true
            }
        }
    }

    fn shape_style(self) -> Option<(FillStyle, StrokeStyle, ShadowEffect)> {
        let (fill, stroke, shadow) = match self {
            Self::Ink => (
                FillStyle::Solid([28, 33, 43, 255]),
                stroke([28, 33, 43, 255], 1.25_f32),
                ShadowEffect::default(),
            ),
            Self::Paper => (
                FillStyle::Solid([250, 247, 240, 255]),
                stroke([176, 166, 150, 255], 1.0_f32),
                soft_shadow([0, 0, 0, 40], 1.5_f32, 2.5_f32, 4.0_f32),
            ),
            Self::Blueprint => (
                FillStyle::Solid([232, 242, 255, 255]),
                stroke([48, 98, 175, 255], 1.25_f32),
                soft_shadow([0, 0, 0, 40], 1.5_f32, 2.5_f32, 4.0_f32),
            ),
            Self::Ember => (
                FillStyle::Solid([255, 236, 222, 255]),
                stroke([196, 86, 34, 255], 1.25_f32),
                ShadowEffect::default(),
            ),
            Self::Forest => (
                FillStyle::Solid([228, 241, 229, 255]),
                stroke([38, 112, 71, 255], 1.25_f32),
                ShadowEffect::default(),
            ),
            Self::Glass => (
                FillStyle::LinearGradient {
                    start_color: [249, 252, 255, 255],
                    end_color: [223, 234, 247, 255],
                    angle_deg: 90.0_f32,
                },
                stroke([255, 255, 255, 255], 1.0_f32),
                soft_shadow([0, 0, 0, 35], 2.0_f32, 3.0_f32, 6.0_f32),
            ),
            Self::Midnight => (
                FillStyle::Solid([28, 34, 52, 255]),
                stroke([105, 124, 177, 255], 1.0_f32),
                soft_shadow([0, 0, 0, 65], 2.0_f32, 3.0_f32, 5.0_f32),
            ),
            Self::Gold => (
                FillStyle::Solid([250, 239, 209, 255]),
                stroke([167, 128, 38, 255], 1.25_f32),
                soft_shadow([0, 0, 0, 38], 1.5_f32, 2.0_f32, 3.0_f32),
            ),
            Self::Monochrome => (
                FillStyle::Solid([245, 245, 245, 255]),
                stroke([100, 100, 100, 255], 1.25_f32),
                ShadowEffect::default(),
            ),
            _ => return None,
        };
        Some((fill, stroke, shadow))
    }
}

fn stroke(color: [u8; 4], width: f32) -> StrokeStyle {
    StrokeStyle {
        color,
        width,
        ..StrokeStyle::default()
    }
}

fn soft_shadow(color: [u8; 4], offset_x: f32, offset_y: f32, blur: f32) -> ShadowEffect {
    ShadowEffect {
        enabled: true,
        offset_x,
        offset_y,
        blur,
        color,
    }
}

/// Apply one preset to the selected elements, returning how many elements changed.
pub fn apply_preset_to_elements(
    elements: &mut [&mut LayoutElement],
    preset: GalleryPreset,
) -> usize {
    let mut changed = 0usize;
    for elem in elements {
        if elem.locked {
            continue;
        }
        if preset.apply_to_element(elem) {
            changed += 1;
        }
    }
    changed
}

/// Convenience for callers that only need the adjustment preset associated with an image card.
pub fn image_adjustments_for(preset: GalleryPreset) -> Option<ImageAdjustments> {
    if preset.category() != GalleryCategory::Images {
        return None;
    }
    let image_preset = match preset {
        GalleryPreset::ImageWarm => ImagePreset::Warm,
        GalleryPreset::ImageCool => ImagePreset::Cool,
        GalleryPreset::ImageVivid => ImagePreset::Vivid,
        GalleryPreset::ImageFade => ImagePreset::Fade,
        GalleryPreset::ImageHighContrast => ImagePreset::HighContrast,
        GalleryPreset::ImagePortrait => ImagePreset::Portrait,
        _ => return None,
    };
    Some(image_preset.adjustments())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ElementPayload, FillStyle, LayoutElement, ShadowEffect, ShapeKind, StrokeStyle,
        TextAutoSize, TextStyle,
    };

    fn shape_elem() -> LayoutElement {
        LayoutElement {
            id: 1,
            name: "Shape".to_string(),
            x: 0.0_f32,
            y: 0.0_f32,
            width: 100.0_f32,
            height: 80.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle { corner_radius: 0.0 },
                fill: FillStyle::None,
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },
        }
    }

    fn text_elem() -> LayoutElement {
        LayoutElement {
            id: 2,
            name: "Text".to_string(),
            x: 0.0_f32,
            y: 0.0_f32,
            width: 100.0_f32,
            height: 40.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: 1,
            smart_connector: None,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Hello".to_string(),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: Default::default(),
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: TextAutoSize::Fixed,
                first_line_indent_pt: 0.0_f32,
                text_path: None,
            },
        }
    }

    #[test]
    fn shape_presets_apply_only_to_shapes() {
        let mut shape = shape_elem();
        let mut text = text_elem();
        assert!(GalleryPreset::Blueprint.apply_to_element(&mut shape));
        assert!(!GalleryPreset::Blueprint.apply_to_element(&mut text));
        if let ElementPayload::Shape { fill, stroke, .. } = &shape.payload {
            assert!(matches!(fill, FillStyle::Solid([232, 242, 255, 255])));
            assert_eq!(stroke.color, [48, 98, 175, 255]);
        } else {
            panic!("shape payload expected");
        }
    }

    #[test]
    fn text_presets_set_outline_and_shadow() {
        let mut text = text_elem();
        assert!(GalleryPreset::TextGoldLeaf.apply_to_element(&mut text));
        if let ElementPayload::TextFrame { style, .. } = &text.payload {
            assert_eq!(style.color, [140, 98, 22, 255]);
            assert!(style.bold);
            assert!(style.outline_width > 0.0_f32);
            assert!(style.shadow.enabled);
        } else {
            panic!("text payload expected");
        }
    }

    #[test]
    fn image_presets_fill_adjustments_and_are_filtered_by_search() {
        let adjustments = image_adjustments_for(GalleryPreset::ImageVivid).expect("image preset");
        assert_eq!(adjustments.contrast, 18.0_f32);
        assert!(GalleryPreset::TextDisplay.matches_search("heading"));
        assert!(!GalleryPreset::TextDisplay.matches_search("nothing-here"));
    }
}
