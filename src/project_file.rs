//! Project container support.
//!
//! New `.oxpub` files are compressed ZIP containers with a `document.json` and embedded image
//! assets under `assets/`. Legacy JSON `.oxpub` files remain readable. Embedded assets are
//! extracted to an app-data cache for the lifetime of the in-memory document and re-embedded on
//! save; images that the user chose to link remain external paths.

use crate::model::{ElementId, ElementPayload, LayoutElement, PublisherDocument};
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const DOCUMENT_ENTRY: &str = "document.json";
const ASSET_PREFIX: &str = "assets/";
const EMBEDDED_PREFIX: &str = "embedded://";
const MAX_PROJECT_JSON_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PROJECT_ASSET_BYTES: u64 = 512 * 1024 * 1024;

pub fn embedded_assets_root() -> PathBuf {
    crate::theme::app_data_path("embedded_assets")
}

/// True when a path is an extracted image from a compressed project (and should be treated like
/// a local project asset, not an external link).
pub fn is_embedded_image_path(path: &Path) -> bool {
    canonical_path_is_within_root(path, &embedded_assets_root())
}

fn is_zip_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn project_cache_dir(cache_root: &Path, project_path: &Path) -> PathBuf {
    let key = fnv1a64(project_path.to_string_lossy().to_lowercase().as_bytes());
    cache_root.join(format!("{:016x}", key))
}

fn canonical_path_is_within_root(path: &Path, root: &Path) -> bool {
    let (Ok(path), Ok(root)) = (path.canonicalize(), root.canonicalize()) else {
        return false;
    };
    let path = path.to_string_lossy().to_ascii_lowercase();
    let mut root = root.to_string_lossy().to_ascii_lowercase();
    if !root.ends_with(std::path::MAIN_SEPARATOR) {
        root.push(std::path::MAIN_SEPARATOR);
    }
    path.starts_with(&root)
}

fn rewrite_elements(
    elements: &mut BTreeMap<ElementId, LayoutElement>,
    map: &mut dyn FnMut(&mut String),
) {
    for elem in elements.values_mut() {
        if let ElementPayload::PictureFrame {
            image_path: Some(path),
            ..
        } = &mut elem.payload
        {
            map(path);
        }
    }
}

fn rewrite_document_paths(doc: &mut PublisherDocument, map: &mut dyn FnMut(&mut String)) {
    rewrite_elements(&mut doc.master_page.elements, map);
    for page in &mut doc.pages {
        rewrite_elements(&mut page.elements, map);
    }
}

fn collect_image_paths(doc: &PublisherDocument) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    let mut seen: HashMap<String, ()> = HashMap::new();
    for elem in doc
        .master_page
        .elements
        .values()
        .chain(doc.pages.iter().flat_map(|page| page.elements.values()))
    {
        if let ElementPayload::PictureFrame {
            image_path: Some(path),
            ..
        } = &elem.payload
        {
            if !path.trim().is_empty() && seen.insert(path.clone(), ()).is_none() {
                paths.push(path.clone());
            }
        }
    }
    paths
}

fn sanitize_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            ext.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|ext| !ext.is_empty())
}

fn embedded_asset_name(index: usize, source: &Path) -> String {
    match sanitize_extension(source) {
        Some(ext) => format!("asset_{:04}.{}", index, ext),
        None => format!("asset_{:04}", index),
    }
}

/// Encode a project as a compressed `.oxpub` container. With `embed_images` true, every readable
/// picture image is stored once inside the archive (unique source paths are deduplicated) and
/// frames reference `embedded://...`. With it false, ordinary external paths stay linked; images
/// that were extracted from an earlier embedded project are always re-embedded so opening and
/// re-saving does not silently turn embedded images into transient cache links.
pub fn encode_project_bytes(
    doc: &PublisherDocument,
    embed_images: bool,
    cache_root: &Path,
) -> Result<Vec<u8>, String> {
    let mut out_doc = doc.clone();
    let paths = collect_image_paths(&out_doc);
    let mut mapping: HashMap<String, String> = HashMap::new();
    let mut assets: Vec<(String, Vec<u8>)> = Vec::new();

    for source in &paths {
        if source.starts_with(EMBEDDED_PREFIX) {
            continue;
        }
        let source_path = Path::new(source);
        let from_cache = canonical_path_is_within_root(source_path, cache_root);
        if !embed_images && !from_cache {
            continue;
        }
        let bytes = match std::fs::read(source_path) {
            Ok(bytes) => bytes,
            Err(err) => {
                if from_cache {
                    return Err(format!(
                        "Could not read embedded image '{}': {}",
                        source, err
                    ));
                }
                // A missing linked image must not prevent saving; preflight continues to report it.
                continue;
            }
        };
        let asset_name = embedded_asset_name(assets.len() + 1, source_path);
        mapping.insert(source.clone(), format!("{}{}", EMBEDDED_PREFIX, asset_name));
        assets.push((asset_name, bytes));
    }

    rewrite_document_paths(&mut out_doc, &mut |path| {
        if let Some(embedded) = mapping.get(path) {
            *path = embedded.clone();
        }
    });

    let json = serde_json::to_vec(&out_doc)
        .map_err(|err| format!("Could not serialize project: {}", err))?;
    if json.len() as u64 > MAX_PROJECT_JSON_BYTES {
        return Err("Project document is too large to save.".to_string());
    }
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .start_file(DOCUMENT_ENTRY, options)
        .map_err(|err| format!("Could not start project archive: {}", err))?;
    writer
        .write_all(&json)
        .map_err(|err| format!("Could not write project document: {}", err))?;
    for (name, bytes) in &assets {
        writer
            .start_file(format!("{}{}", ASSET_PREFIX, name), options)
            .map_err(|err| format!("Could not start image archive entry: {}", err))?;
        writer
            .write_all(bytes)
            .map_err(|err| format!("Could not write image archive entry: {}", err))?;
    }
    let cursor = writer
        .finish()
        .map_err(|err| format!("Could not finish project archive: {}", err))?;
    Ok(cursor.into_inner())
}

fn valid_asset_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\'])
        && name != "."
        && name != ".."
        && !name.contains("..")
}

/// Decode either a compressed container or a legacy JSON project. For a container, embedded
/// assets are extracted into `cache_root` and picture paths are rewritten to those extracted files.
pub fn decode_project_bytes(
    bytes: &[u8],
    project_path: &Path,
    cache_root: &Path,
) -> Result<PublisherDocument, String> {
    if !is_zip_bytes(bytes) {
        return serde_json::from_slice::<PublisherDocument>(bytes)
            .map_err(|err| format!("Project Parse Error: {}", err));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| format!("Could not open project container: {}", err))?;
    let document_json = {
        let mut entry = archive
            .by_name(DOCUMENT_ENTRY)
            .map_err(|_| "Project container has no document.json.".to_string())?;
        if entry.size() > MAX_PROJECT_JSON_BYTES {
            return Err("Project document is too large to open.".to_string());
        }
        let mut text = Vec::new();
        entry
            .read_to_end(&mut text)
            .map_err(|err| format!("Could not read project document: {}", err))?;
        text
    };
    let mut doc: PublisherDocument = serde_json::from_slice(&document_json)
        .map_err(|err| format!("Project Parse Error: {}", err))?;

    let cache_dir = project_cache_dir(cache_root, project_path);
    if cache_dir.exists() {
        std::fs::remove_dir_all(&cache_dir)
            .map_err(|err| format!("Could not clear embedded image cache: {}", err))?;
    }
    std::fs::create_dir_all(&cache_dir)
        .map_err(|err| format!("Could not create embedded image cache: {}", err))?;
    let result: Result<HashMap<String, PathBuf>, String> = (|| {
        let mut asset_paths: HashMap<String, PathBuf> = HashMap::new();
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|err| format!("Could not read project archive entry: {}", err))?;
            let entry_name = entry
                .name()
                .map_err(|err| format!("Could not read project archive entry name: {}", err))?;
            let Some(name) = entry_name.strip_prefix(ASSET_PREFIX).map(str::to_string) else {
                continue;
            };
            if !valid_asset_name(&name) {
                return Err(format!("Invalid embedded image name '{}'.", name));
            }
            if entry.size() > MAX_PROJECT_ASSET_BYTES {
                return Err(format!("Embedded image '{}' is too large.", name));
            }
            let mut asset = Vec::new();
            entry
                .read_to_end(&mut asset)
                .map_err(|err| format!("Could not read embedded image '{}': {}", name, err))?;
            let out_path = cache_dir.join(&name);
            std::fs::write(&out_path, &asset)
                .map_err(|err| format!("Could not extract image '{}': {}", name, err))?;
            asset_paths.insert(name, out_path);
        }
        Ok(asset_paths)
    })();
    let asset_paths = match result {
        Ok(paths) => paths,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&cache_dir);
            return Err(err);
        }
    };
    rewrite_document_paths(&mut doc, &mut |path| {
        if let Some(name) = path.strip_prefix(EMBEDDED_PREFIX) {
            if let Some(extracted) = asset_paths.get(name) {
                *path = extracted.to_string_lossy().to_string();
            }
        }
    });
    Ok(doc)
}

/// Read a project path as JSON text for the existing open/repair/relink pipeline. Compressed
/// containers are decoded and their embedded images extracted; legacy files pass through.
pub fn read_project_json(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    if !is_zip_bytes(&bytes) {
        return String::from_utf8(bytes)
            .map_err(|err| format!("Project is not valid UTF-8: {}", err));
    }
    let cache_root = embedded_assets_root();
    let doc = decode_project_bytes(&bytes, Path::new(path), &cache_root)?;
    serde_json::to_string(&doc).map_err(|err| format!("Project Serialization Error: {}", err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        DocumentPage, FillStyle, ImageColorMode, ImageCrop, PageFormat, ShadowEffect, StrokeStyle,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "oxide_project_file_{}_{}_{}",
            tag,
            std::process::id(),
            nonce
        ));
        std::fs::create_dir_all(&dir).expect("create test dir");
        dir
    }

    fn picture(id: ElementId, path: &str, caption: &str) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Picture {id}"),
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::PictureFrame {
                asset_name: "asset.png".to_string(),
                image_path: Some(path.to_string()),
                effective_dpi: 96,
                caption: caption.to_string(),
                alt_text: String::new(),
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

    fn doc_with(frames: Vec<LayoutElement>) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages = vec![DocumentPage::new(1, "Page 1".to_string())];
        for frame in frames {
            doc.pages[0].elements.insert(frame.id, frame);
        }
        doc
    }

    fn image_paths(doc: &PublisherDocument) -> Vec<String> {
        doc.pages[0]
            .elements
            .values()
            .filter_map(|elem| match &elem.payload {
                ElementPayload::PictureFrame { image_path, .. } => image_path.clone(),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn container_embeds_images_once_and_reembeds_extracted_assets() {
        let dir = temp_dir("embed");
        let one = dir.join("one.png");
        let two = dir.join("two.jpg");
        std::fs::write(&one, b"first-image-bytes").unwrap();
        std::fs::write(&two, b"second-image-bytes").unwrap();
        let doc = doc_with(vec![
            picture(1, &one.to_string_lossy(), ""),
            picture(2, &one.to_string_lossy(), ""),
            picture(3, &two.to_string_lossy(), ""),
        ]);
        let cache_root = dir.join("cache");
        let encoded = encode_project_bytes(&doc, true, &cache_root).unwrap();
        assert!(is_zip_bytes(&encoded));

        let project_path = dir.join("Album.oxpub");
        let decoded = decode_project_bytes(&encoded, &project_path, &cache_root).unwrap();
        let paths = image_paths(&decoded);
        assert_eq!(paths.len(), 3);
        assert_eq!(
            paths[0], paths[1],
            "repeated references share one extracted asset"
        );
        assert_ne!(paths[0], paths[2]);
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"first-image-bytes");
        assert_eq!(std::fs::read(&paths[2]).unwrap(), b"second-image-bytes");
        assert!(one.is_file() && two.is_file());

        // Opening and saving in link mode must still re-embed already-embedded images.
        let reencoded = encode_project_bytes(&decoded, false, &cache_root).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(&reencoded)).unwrap();
        let asset_entries = (0..archive.len())
            .filter_map(|index| {
                archive.by_index(index).ok().map(|entry| {
                    entry
                        .name()
                        .map(|name| name.to_string())
                        .unwrap_or_default()
                })
            })
            .filter(|name| name.starts_with(ASSET_PREFIX))
            .count();
        assert_eq!(asset_entries, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_mode_keeps_external_paths_and_compresses_document() {
        let dir = temp_dir("link");
        let image = dir.join("external.png");
        std::fs::write(&image, b"external-image").unwrap();
        let mut doc = doc_with(vec![picture(1, &image.to_string_lossy(), "")]);
        if let ElementPayload::PictureFrame { caption, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *caption = "A".repeat(20_000);
        }
        let cache_root = dir.join("cache");
        let json_len = serde_json::to_vec(&doc).unwrap().len();
        let encoded = encode_project_bytes(&doc, false, &cache_root).unwrap();
        assert!(
            encoded.len() < json_len,
            "container should compress repetitive JSON"
        );
        let decoded =
            decode_project_bytes(&encoded, &dir.join("Linked.oxpub"), &cache_root).unwrap();
        assert_eq!(
            image_paths(&decoded),
            vec![image.to_string_lossy().to_string()]
        );
        assert_eq!(decoded.pages[0].elements[&1].name, "Picture 1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_json_remains_readable_and_missing_links_do_not_block_save() {
        let dir = temp_dir("legacy");
        let missing = dir.join("missing.png");
        let doc = doc_with(vec![picture(1, &missing.to_string_lossy(), "")]);
        let legacy = serde_json::to_vec(&doc).unwrap();
        let decoded =
            decode_project_bytes(&legacy, &dir.join("Legacy.oxpub"), &dir.join("cache")).unwrap();
        assert_eq!(
            image_paths(&decoded),
            vec![missing.to_string_lossy().to_string()]
        );
        let encoded = encode_project_bytes(&doc, true, &dir.join("cache")).unwrap();
        assert!(is_zip_bytes(&encoded));
        let decoded =
            decode_project_bytes(&encoded, &dir.join("Missing.oxpub"), &dir.join("cache")).unwrap();
        assert_eq!(
            image_paths(&decoded),
            vec![missing.to_string_lossy().to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
