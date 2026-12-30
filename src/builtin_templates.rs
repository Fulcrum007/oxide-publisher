//! Built-in Rush ID sheet templates embedded in the executable.
//!
//! Each resource is a self-contained `.oxpub` container with the placeholder portrait
//! embedded under `assets/`, so the templates work without the original custom-template
//! folder or any absolute image path.

use crate::model::PublisherDocument;
use crate::project_file;
use std::path::Path;

pub struct BuiltinTemplate {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub bytes: &'static [u8],
}

pub const RUSH_ID_TEMPLATES: &[BuiltinTemplate] = &[
    BuiltinTemplate {
        id: "rush-id-1x1-3r-8pcs",
        name: "Rush ID 1x1 - 3R - 8pcs",
        description: "3R portrait; eight 1×1 photos",
        bytes: include_bytes!("../assets/rush_id/rush_id_1x1_3r_8pcs.oxpub"),
    },
    BuiltinTemplate {
        id: "rush-id-2x2-5r-6pcs",
        name: "Rush ID 2x2 - 5R - 6pcs",
        description: "5R portrait; six 2×2 photos",
        bytes: include_bytes!("../assets/rush_id/rush_id_2x2_5r_6pcs.oxpub"),
    },
    BuiltinTemplate {
        id: "rush-id-passport-5r-8pcs",
        name: "Rush ID Passport - 5R - 8pcs",
        description: "5R landscape; eight 35×45 mm passport photos",
        bytes: include_bytes!("../assets/rush_id/rush_id_passport_5r_8pcs.oxpub"),
    },
    BuiltinTemplate {
        id: "rush-id-combo-a-3r-2x2-4x1x1",
        name: "Rush ID Combo A - 3R - 2pcs 2x2 - 4pcs 1x1",
        description: "3R landscape; 2 × 2×2 + 4 × 1×1",
        bytes: include_bytes!("../assets/rush_id/rush_id_combo_a_3r_2x2_4x1x1.oxpub"),
    },
    BuiltinTemplate {
        id: "rush-id-combo-b-5r-4x2x2-8x1x1",
        name: "Rush ID Combo B - 5R - 4pcs 2x2 - 8pcs 1x1",
        description: "5R portrait; 4 × 2×2 + 8 × 1×1",
        bytes: include_bytes!("../assets/rush_id/rush_id_combo_b_5r_4x2x2_8x1x1.oxpub"),
    },
    BuiltinTemplate {
        id: "rush-id-combo-c-4r-4passport-6x1x1",
        name: "Rush ID Combo C - 4R - 4pcs 2x2 - 6pcs 1x1",
        description:
            "4R portrait; 4 × 35×45 mm passport + 6 × 1×1 (saved content; filename says 2×2)",
        bytes: include_bytes!("../assets/rush_id/rush_id_combo_c_4r_4passport_6x1x1.oxpub"),
    },
];

/// Decode and repair one embedded Rush ID template. Embedded assets are extracted under
/// `cache_root`, keyed by the template id so different templates do not overwrite each other.
pub fn load_rush_id_template(
    template: &BuiltinTemplate,
    cache_root: &Path,
) -> Result<PublisherDocument, String> {
    let mut doc =
        project_file::decode_project_bytes(template.bytes, Path::new(template.id), cache_root)?;
    doc.title = template.name.to_string();
    doc.repair_loaded_document()?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ElementPayload, PrintLayoutMode};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "oxide_builtin_templates_{}_{}_{}",
            tag,
            std::process::id(),
            nonce
        ));
        std::fs::create_dir_all(&dir).expect("create test dir");
        dir
    }

    #[test]
    fn rush_id_templates_are_embedded_containers_with_images() {
        assert_eq!(RUSH_ID_TEMPLATES.len(), 6);
        let root = temp_dir("rush_id");
        let mut names = std::collections::HashSet::new();
        for template in RUSH_ID_TEMPLATES {
            assert!(
                names.insert(template.name),
                "duplicate name {}",
                template.name
            );
            assert!(
                template.bytes.starts_with(b"PK"),
                "{} is not a container",
                template.name
            );
            let doc = load_rush_id_template(template, &root)
                .unwrap_or_else(|err| panic!("{}: {err}", template.name));
            assert_eq!(doc.title, template.name);
            assert_eq!(doc.pages.len(), 1);
            let setup = doc.print_setup.as_ref().expect("print setup");
            let mixed_sum: usize = setup.mixed_tiles.iter().map(|t| t.copies).sum();
            match template.name {
                "Rush ID 1x1 - 3R - 8pcs" => {
                    assert_eq!(setup.layout_mode, PrintLayoutMode::MultipleCopiesPerSheet);
                    assert_eq!(setup.copies_count, 8);
                }
                "Rush ID 2x2 - 5R - 6pcs" => {
                    assert_eq!(setup.layout_mode, PrintLayoutMode::MultipleCopiesPerSheet);
                    assert_eq!(setup.copies_count, 6);
                }
                "Rush ID Passport - 5R - 8pcs" => {
                    assert_eq!(setup.layout_mode, PrintLayoutMode::MultipleCopiesPerSheet);
                    assert_eq!(setup.copies_count, 8);
                }
                "Rush ID Combo A - 3R - 2pcs 2x2 - 4pcs 1x1" => {
                    assert_eq!(setup.layout_mode, PrintLayoutMode::MixedTiles);
                    assert_eq!(mixed_sum, 6);
                }
                "Rush ID Combo B - 5R - 4pcs 2x2 - 8pcs 1x1" => {
                    assert_eq!(setup.layout_mode, PrintLayoutMode::MixedTiles);
                    assert_eq!(mixed_sum, 12);
                }
                "Rush ID Combo C - 4R - 4pcs 2x2 - 6pcs 1x1" => {
                    assert_eq!(setup.layout_mode, PrintLayoutMode::MixedTiles);
                    assert_eq!(mixed_sum, 10);
                }
                other => panic!("unexpected Rush ID template {other}"),
            }
            if setup.layout_mode == PrintLayoutMode::MixedTiles {
                let layout = setup.calculate_mixed_layout(&doc);
                assert!(
                    layout.error.is_none(),
                    "{} layout error: {:?}",
                    template.name,
                    layout.error
                );
                assert_eq!(layout.total_tiles, mixed_sum);
            }

            let image_path = doc.pages[0]
                .elements
                .values()
                .find_map(|elem| match &elem.payload {
                    ElementPayload::PictureFrame {
                        image_path: Some(path),
                        ..
                    } => Some(path.clone()),
                    _ => None,
                })
                .expect("embedded picture");
            let image_path = Path::new(&image_path);
            assert!(
                image_path.starts_with(&root),
                "{} extracted outside the test cache: {}",
                template.name,
                image_path.display()
            );
            assert!(
                image_path.is_file(),
                "missing extracted image {}",
                image_path.display()
            );
            let image_bytes = std::fs::read(image_path).expect("read extracted image");
            assert!(
                image_bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "embedded photo is not PNG"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
