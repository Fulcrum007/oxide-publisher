//! Asset reliability helpers: missing image references, safe automatic relinking, and
//! missing-font diagnosis/replacement.
//!
//! Everything here works on the existing document model and local files. Nothing changes the
//! `.oxpub` schema: images still store `image_path` strings and text styles still store
//! `font_family` names. Mutating helpers only touch the exact fields described by their names;
//! callers remain responsible for undo snapshots, dirty tracking and cache invalidation.

use crate::model::{ElementId, ElementPayload, LayoutElement, PublisherDocument};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where an asset-owning element lives. Master-page elements are not repeated per page, so the
/// master has its own location rather than being reported against a particular page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetLocation {
    Master,
    Page(usize),
}

impl AssetLocation {
    /// Generic fallback label used when a document has no page/master label.
    pub fn label(self) -> String {
        match self {
            AssetLocation::Master => "Master page".to_string(),
            AssetLocation::Page(index) => format!("Page {}", index + 1),
        }
    }

    pub fn is_master(self) -> bool {
        matches!(self, AssetLocation::Master)
    }

    pub fn page_index(self) -> Option<usize> {
        match self {
            AssetLocation::Page(index) => Some(index),
            AssetLocation::Master => None,
        }
    }
}

fn location_label(location: AssetLocation, page_label: &str) -> String {
    let page_label = page_label.trim();
    match location {
        AssetLocation::Master => {
            if page_label.is_empty() {
                "Master page".to_string()
            } else {
                format!("Master page ({})", page_label)
            }
        }
        AssetLocation::Page(index) => {
            if page_label.is_empty() {
                format!("Page {}", index + 1)
            } else {
                page_label.to_string()
            }
        }
    }
}

/// A `PictureFrame` with a non-empty `image_path` whose file does not exist on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingImage {
    pub location: AssetLocation,
    /// Stored page label (or master label), useful for display even if the page index shifts.
    pub page_label: String,
    pub element_id: ElementId,
    pub element_name: String,
    pub path: String,
}

impl MissingImage {
    /// Human-readable location such as `Page 2` or `Master page (Master A)`.
    pub fn location_description(&self) -> String {
        location_label(self.location, &self.page_label)
    }
}

/// Result of scanning every page and the master page for picture references.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageScan {
    /// Number of picture frames with a non-empty `image_path` (valid or missing).
    pub total_references: usize,
    pub missing: Vec<MissingImage>,
}

fn pages_and_master(
    doc: &PublisherDocument,
) -> Vec<(AssetLocation, &crate::model::DocumentPage, String)> {
    let mut pages: Vec<_> = doc
        .pages
        .iter()
        .enumerate()
        .map(|(index, page)| (AssetLocation::Page(index), page, page.label.clone()))
        .collect();
    pages.push((
        AssetLocation::Master,
        &doc.master_page,
        doc.master_page.label.clone(),
    ));
    pages
}

/// Collect the summary of picture references and every missing image across normal pages and
/// the master page. Placeholder frames (`image_path: None` or a blank string) are not references
/// and are never reported. Invisible/locked frames are still references to real assets, so they
/// are included.
pub fn scan_images(doc: &PublisherDocument) -> ImageScan {
    let mut scan = ImageScan::default();
    for (location, page, page_label) in pages_and_master(doc) {
        for element in page.elements.values() {
            let ElementPayload::PictureFrame {
                image_path: Some(path),
                ..
            } = &element.payload
            else {
                continue;
            };
            if path.trim().is_empty() {
                continue;
            }
            scan.total_references += 1;
            if !Path::new(path.trim()).is_file() {
                scan.missing.push(MissingImage {
                    location,
                    page_label: page_label.clone(),
                    element_id: element.id,
                    element_name: element.name.clone(),
                    path: path.clone(),
                });
            }
        }
    }
    scan
}

/// Convenience wrapper around [`scan_images`] for callers that only need the missing list.
pub fn collect_missing_images(doc: &PublisherDocument) -> Vec<MissingImage> {
    scan_images(doc).missing
}

/// True when `expected` and `candidate` name the same file. Callers pass `true` on Windows so
/// matching mirrors the case-insensitive filesystem there; tests can exercise both modes.
pub fn filename_matches(expected: &str, candidate: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        expected.to_lowercase() == candidate.to_lowercase()
    } else {
        expected == candidate
    }
}

/// Find files in the immediate children of each search directory whose file name matches
/// `file_name`. Directories are not walked recursively; the caller supplies any nested asset
/// directories explicitly (see [`image_candidate_directories`]). Results are deduplicated and
/// sorted by lower-cased path for deterministic ambiguity reporting.
pub fn find_image_candidates(
    file_name: &str,
    search_dirs: &[PathBuf],
    case_insensitive: bool,
) -> Vec<PathBuf> {
    if file_name.trim().is_empty() {
        return Vec::new();
    }
    let mut results: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for dir in search_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !filename_matches(file_name, name, case_insensitive) {
                continue;
            }
            if seen.insert(path.to_string_lossy().to_string()) {
                results.push(path);
            }
        }
    }
    results.sort_by(|a, b| {
        a.to_string_lossy()
            .to_lowercase()
            .cmp(&b.to_string_lossy().to_lowercase())
            .then_with(|| a.cmp(b))
    });
    results
}

fn dedup_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for path in paths {
        let mut key = path.to_string_lossy().to_string();
        if cfg!(windows) {
            key = key.to_lowercase();
        }
        if seen.insert(key) {
            out.push(path);
        }
    }
    out
}

/// Candidate directories searched by automatic image relinking, in priority-free order:
/// the project folder, `<project-stem>_assets` beside it, and the known app-data asset folders
/// (`clipboard_assets`, `imported_docx_assets` with its one-level import subfolders, and
/// `processed_assets`). Missing directories are harmless — scanning simply skips them.
pub fn image_candidate_directories(project_path: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(project) = project_path {
        let parent = project
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        dirs.push(parent.to_path_buf());
        if let Some(stem) = project
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
        {
            dirs.push(parent.join(format!("{}_assets", stem)));
        }
    }

    dirs.push(crate::theme::app_data_path("clipboard_assets"));
    dirs.push(crate::theme::app_data_path("processed_assets"));

    let imported_root = crate::theme::app_data_path("imported_docx_assets");
    dirs.push(imported_root.clone());
    if let Ok(entries) = std::fs::read_dir(&imported_root) {
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        subdirs.sort();
        dirs.extend(subdirs);
    }

    dedup_paths(dirs)
}

/// The directory that receives externally imported image files for the current project.
/// Saved projects use `<stem>_assets` beside the `.oxpub`; unsaved projects use the app-data
/// `clipboard_assets` folder. Existing stored image paths are never relocated unless a caller
/// explicitly chooses this helper for a new import.
pub fn managed_image_directory(project_path: Option<&Path>) -> PathBuf {
    if let Some(project) = project_path {
        let parent = project
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if let Some(stem) = project
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
        {
            return parent.join(format!("{}_assets", stem));
        }
    }
    crate::theme::app_data_path("clipboard_assets")
}

/// A source image copied (or already resident) in the current project's managed image folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedImageCopy {
    pub stored_path: PathBuf,
    /// True when this call created the stored file; false when the existing managed file was
    /// reused. Callers use this to remove only files they created if a later import step fails.
    pub copied: bool,
}

fn same_existing_file(a: &Path, b: &Path) -> bool {
    if !a.is_file() || !b.is_file() {
        return false;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn same_existing_directory(a: &Path, b: &Path) -> bool {
    if !a.is_dir() || !b.is_dir() {
        return false;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn files_have_same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(meta_a), Ok(meta_b)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    if meta_a.len() != meta_b.len() {
        return false;
    }
    let (Ok(mut file_a), Ok(mut file_b)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let mut buf_a = [0u8; 64 * 1024];
    let mut buf_b = [0u8; 64 * 1024];
    loop {
        let read_a = match file_a.read(&mut buf_a) {
            Ok(0) => return true,
            Ok(n) => n,
            Err(_) => return false,
        };
        let read_b = match file_b.read(&mut buf_b) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if read_a != read_b || buf_a[..read_a] != buf_b[..read_b] {
            return false;
        }
    }
}

fn copy_new_file(source: &Path, dest: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut input = std::fs::File::open(source)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)?;
    if let Err(err) = std::io::copy(&mut input, &mut output) {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = output.flush() {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    Ok(())
}

/// Copy one external image file into the current project's managed image folder. The original
/// basename is preserved; if that name is already used by a different file, a `_2`, `_3`, ...
/// suffix is added before the extension. A source that is already the managed file (or already
/// lives in the managed folder) is reused without copying. On any I/O failure the partially written
/// destination is removed and no path is returned.
pub fn copy_image_into_managed(
    project_path: Option<&Path>,
    source: &Path,
) -> Result<ManagedImageCopy, String> {
    if !source.is_file() {
        return Err(format!("Image source does not exist: {}", source.display()));
    }
    let dir = managed_image_directory(project_path);
    if let Some(parent) = source.parent() {
        if same_existing_directory(parent, &dir) {
            return Ok(ManagedImageCopy {
                stored_path: source.to_path_buf(),
                copied: false,
            });
        }
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Could not create image folder '{}': {}", dir.display(), e))?;

    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("Image file has no usable name: {}", source.display()))?;
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("image");
    let extension = source
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| !extension.is_empty());

    let mut suffix = 1usize;
    loop {
        let candidate_name = if suffix == 1 {
            file_name.to_string()
        } else {
            match extension {
                Some(ext) => format!("{}_{}.{}", stem, suffix, ext),
                None => format!("{}_{}", stem, suffix),
            }
        };
        let candidate = dir.join(candidate_name);
        if candidate.exists() {
            if same_existing_file(source, &candidate) || files_have_same_bytes(source, &candidate) {
                return Ok(ManagedImageCopy {
                    stored_path: candidate,
                    copied: false,
                });
            }
            suffix += 1;
            continue;
        }
        match copy_new_file(source, &candidate) {
            Ok(()) => {
                return Ok(ManagedImageCopy {
                    stored_path: candidate,
                    copied: true,
                });
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                suffix += 1;
            }
            Err(err) => {
                return Err(format!(
                    "Could not copy image '{}' to '{}': {}",
                    source.display(),
                    candidate.display(),
                    err
                ));
            }
        }
    }
}

/// Write a generated RGBA image (for example an image clipped to a shape) into the current
/// project's managed image folder. The filename is unique and sanitized; an existing file is
/// never overwritten.
pub fn save_generated_png(
    project_path: Option<&Path>,
    base_stem: &str,
    width: usize,
    height: usize,
    rgba: &[u8],
) -> Result<PathBuf, String> {
    if width == 0
        || height == 0
        || rgba.len()
            != width
                .checked_mul(height)
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| "Generated image dimensions are too large.".to_string())?
    {
        return Err("Generated image has invalid dimensions or pixel data.".to_string());
    }
    let dir = managed_image_directory(project_path);
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("Could not create image folder '{}': {}", dir.display(), err))?;
    let stem = crate::jobs::sanitize_file_stem(base_stem);
    let mut suffix = 1usize;
    loop {
        let candidate_name = if suffix == 1 {
            format!("{}.png", stem)
        } else {
            format!("{}_{}.png", stem, suffix)
        };
        let candidate = dir.join(candidate_name);
        if candidate.exists() {
            suffix += 1;
            continue;
        }
        if crate::import_formats::save_png_rgba(&candidate, width, height, rgba) {
            return Ok(candidate);
        }
        let _ = std::fs::remove_file(&candidate);
        return Err(format!(
            "Could not save generated image '{}'.",
            candidate.display()
        ));
    }
}

/// App-data image folders whose contents belong to the user's active documents rather than a
/// specific project. They are collected into `<stem>_assets` when a project is saved.
pub fn managed_appdata_image_roots() -> Vec<PathBuf> {
    vec![
        crate::theme::app_data_path("clipboard_assets"),
        crate::theme::app_data_path("processed_assets"),
        crate::theme::app_data_path("imported_docx_assets"),
    ]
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

/// True when `path` is already an image inside the managed project/app-data asset folder.
pub fn image_is_managed_local(project_path: Option<&Path>, path: &Path) -> bool {
    canonical_path_is_within_root(path, &managed_image_directory(project_path))
        || crate::project_file::is_embedded_image_path(path)
}

fn update_picture_paths(
    elements: &mut BTreeMap<ElementId, LayoutElement>,
    mapping: &HashMap<String, String>,
) {
    for elem in elements.values_mut() {
        if let ElementPayload::PictureFrame {
            image_path: Some(path),
            ..
        } = &mut elem.payload
        {
            if let Some(new_path) = mapping.get(path) {
                *path = new_path.clone();
            }
        }
    }
}

/// Copy picture paths that currently live in app-data asset roots into the project's managed
/// `<stem>_assets` folder, updating the document in place. Existing project assets are reused,
/// missing files are left alone for preflight, and on failure no document path is changed and
/// files created by this call are removed. Returns the created file paths so a later save failure
/// can clean them up too.
pub fn collect_managed_appdata_images_into_project(
    doc: &mut PublisherDocument,
    project_path: &Path,
    roots: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let mut sources: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for elem in doc
        .master_page
        .elements
        .values()
        .chain(doc.pages.iter().flat_map(|page| page.elements.values()))
    {
        let ElementPayload::PictureFrame {
            image_path: Some(path),
            ..
        } = &elem.payload
        else {
            continue;
        };
        let source = Path::new(path.trim());
        if source.is_file()
            && roots
                .iter()
                .any(|root| canonical_path_is_within_root(source, root))
            && seen.insert(path.clone())
        {
            sources.push(path.clone());
        }
    }
    if sources.is_empty() {
        return Ok(Vec::new());
    }

    let mut mapping: HashMap<String, String> = HashMap::new();
    let mut created: Vec<PathBuf> = Vec::new();
    for source in &sources {
        let copied = match copy_image_into_managed(Some(project_path), Path::new(source)) {
            Ok(copied) => copied,
            Err(err) => {
                for path in &created {
                    let _ = std::fs::remove_file(path);
                }
                return Err(err);
            }
        };
        if copied.copied {
            created.push(copied.stored_path.clone());
        }
        mapping.insert(
            source.clone(),
            copied.stored_path.to_string_lossy().to_string(),
        );
    }
    update_picture_paths(&mut doc.master_page.elements, &mapping);
    for page in &mut doc.pages {
        update_picture_paths(&mut page.elements, &mapping);
    }
    Ok(created)
}

/// A missing picture whose file name uniquely matched one candidate file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRelink {
    pub location: AssetLocation,
    pub element_id: ElementId,
    pub element_name: String,
    pub old_path: String,
    pub new_path: String,
}

/// A missing picture whose file name matched more than one candidate. These are reported for
/// manual resolution and never guessed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmbiguousImageRelink {
    pub location: AssetLocation,
    pub element_id: ElementId,
    pub element_name: String,
    pub path: String,
    pub candidates: Vec<String>,
}

/// Result of matching missing images against local candidate directories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageRelinkPlan {
    /// Safe matches: exactly one candidate was found.
    pub relinked: Vec<ImageRelink>,
    /// More than one candidate was found; nothing is changed automatically.
    pub ambiguous: Vec<AmbiguousImageRelink>,
    /// No candidate was found (or the stored path had no usable file name).
    pub not_found: Vec<MissingImage>,
}

impl ImageRelinkPlan {
    pub fn is_empty(&self) -> bool {
        self.relinked.is_empty() && self.ambiguous.is_empty() && self.not_found.is_empty()
    }

    /// One-line result for status/notification text, including the full candidate paths of
    /// ambiguous file names.
    pub fn status_text(&self) -> String {
        if self.is_empty() {
            return "All image references resolve.".to_string();
        }
        let mut parts: Vec<String> = Vec::new();
        if !self.relinked.is_empty() {
            parts.push(format!("Relinked {} image(s).", self.relinked.len()));
        }
        if !self.ambiguous.is_empty() {
            let details = self
                .ambiguous
                .iter()
                .map(|ambiguous| {
                    format!(
                        "{} — candidates: {}",
                        ambiguous.path,
                        ambiguous.candidates.join(", ")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            parts.push(format!(
                "{} ambiguous file name(s): {}.",
                self.ambiguous.len(),
                details
            ));
        }
        if !self.not_found.is_empty() {
            parts.push(format!(
                "{} not found — use Locate... to choose the image.",
                self.not_found.len()
            ));
        }
        parts.join(" ")
    }
}

/// Plan automatic relinks for the supplied missing images. A match is accepted only when the
/// file name maps to exactly one candidate across all search directories.
pub fn plan_image_relinks(
    missing: &[MissingImage],
    search_dirs: &[PathBuf],
    case_insensitive: bool,
) -> ImageRelinkPlan {
    let mut plan = ImageRelinkPlan::default();
    for item in missing {
        let file_name = Path::new(&item.path)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.trim().is_empty());
        let Some(file_name) = file_name else {
            plan.not_found.push(item.clone());
            continue;
        };
        let candidates = find_image_candidates(file_name, search_dirs, case_insensitive);
        match candidates.len() {
            0 => plan.not_found.push(item.clone()),
            1 => plan.relinked.push(ImageRelink {
                location: item.location,
                element_id: item.element_id,
                element_name: item.element_name.clone(),
                old_path: item.path.clone(),
                new_path: candidates[0].to_string_lossy().to_string(),
            }),
            _ => plan.ambiguous.push(AmbiguousImageRelink {
                location: item.location,
                element_id: item.element_id,
                element_name: item.element_name.clone(),
                path: item.path.clone(),
                candidates: candidates
                    .iter()
                    .map(|candidate| candidate.to_string_lossy().to_string())
                    .collect(),
            }),
        }
    }
    plan
}

fn element_mut_at(
    doc: &mut PublisherDocument,
    location: AssetLocation,
    element_id: ElementId,
) -> Option<&mut LayoutElement> {
    let page = match location {
        AssetLocation::Master => &mut doc.master_page,
        AssetLocation::Page(index) => doc.pages.get_mut(index)?,
    };
    page.elements.get_mut(&element_id)
}

/// Apply the safe matches from a plan. Each element is updated only while its current path still
/// equals the missing path the plan was built from, so a path that was fixed in the meantime (or
/// is already valid) is never overwritten. Returns the number of elements updated.
pub fn apply_image_relinks(doc: &mut PublisherDocument, plan: &ImageRelinkPlan) -> usize {
    let mut applied = 0usize;
    for relink in &plan.relinked {
        let Some(element) = element_mut_at(doc, relink.location, relink.element_id) else {
            continue;
        };
        if let ElementPayload::PictureFrame { image_path, .. } = &mut element.payload {
            if image_path.as_deref() == Some(relink.old_path.as_str()) {
                *image_path = Some(relink.new_path.clone());
                applied += 1;
            }
        }
    }
    applied
}

/// Point one picture frame at a new image file, leaving every other field and element untouched.
/// Returns `false` when the target is not a picture frame or `new_path` is not an existing file.
pub fn relink_image_element(
    doc: &mut PublisherDocument,
    location: AssetLocation,
    element_id: ElementId,
    new_path: &str,
) -> bool {
    if new_path.trim().is_empty() || !Path::new(new_path).is_file() {
        return false;
    }
    let Some(element) = element_mut_at(doc, location, element_id) else {
        return false;
    };
    let ElementPayload::PictureFrame { image_path, .. } = &mut element.payload else {
        return false;
    };
    *image_path = Some(new_path.to_string());
    true
}

// ============================================================================
// Fonts
// ============================================================================

/// Where a font family is referenced in the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontUsageKind {
    /// Base `TextStyle` of a `TextFrame`.
    FrameBase,
    /// `PublisherDocument::text_styles` (paragraph styles).
    ParagraphStyle,
    /// `PublisherDocument::character_styles` overrides.
    CharacterStyle,
}

impl FontUsageKind {
    pub fn label(self) -> &'static str {
        match self {
            FontUsageKind::FrameBase => "text frame base style",
            FontUsageKind::ParagraphStyle => "paragraph style",
            FontUsageKind::CharacterStyle => "character style",
        }
    }
}

/// One place that references a font family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontUsage {
    pub kind: FontUsageKind,
    /// Frame name or style name.
    pub source_name: String,
    /// For frames: page label (e.g. `Page 2` or `Master page (Master A)`). `None` for styles.
    pub location: Option<String>,
    pub element_id: Option<ElementId>,
    pub style_id: Option<u64>,
}

impl FontUsage {
    pub fn describe(&self) -> String {
        let name = if self.source_name.trim().is_empty() {
            "(unnamed)"
        } else {
            self.source_name.as_str()
        };
        match self.kind {
            FontUsageKind::FrameBase => format!(
                "frame \"{}\" ({})",
                name,
                self.location.as_deref().unwrap_or("page")
            ),
            FontUsageKind::ParagraphStyle => format!("paragraph style \"{}\"", name),
            FontUsageKind::CharacterStyle => format!("character style \"{}\"", name),
        }
    }
}

/// A font family used by the document that is not in the app's available family list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingFontFamily {
    pub family: String,
    pub usages: Vec<FontUsage>,
}

impl MissingFontFamily {
    pub fn usage_count(&self) -> usize {
        self.usages.len()
    }

    /// Compact grouped usage summary for the Assets & Fonts window.
    pub fn usage_summary(&self) -> String {
        let mut frames: Vec<String> = Vec::new();
        let mut paragraphs: Vec<String> = Vec::new();
        let mut characters: Vec<String> = Vec::new();
        for usage in &self.usages {
            match usage.kind {
                FontUsageKind::FrameBase => {
                    let location = usage.location.as_deref().unwrap_or("");
                    frames.push(if location.is_empty() {
                        usage.source_name.clone()
                    } else {
                        format!("{} ({})", usage.source_name, location)
                    });
                }
                FontUsageKind::ParagraphStyle => paragraphs.push(usage.source_name.clone()),
                FontUsageKind::CharacterStyle => characters.push(usage.source_name.clone()),
            }
        }
        let mut parts: Vec<String> = Vec::new();
        if !frames.is_empty() {
            parts.push(format!(
                "{} text frame(s): {}",
                frames.len(),
                summarize_names(&frames)
            ));
        }
        if !paragraphs.is_empty() {
            parts.push(format!(
                "{} paragraph style(s): {}",
                paragraphs.len(),
                summarize_names(&paragraphs)
            ));
        }
        if !characters.is_empty() {
            parts.push(format!(
                "{} character style(s): {}",
                characters.len(),
                summarize_names(&characters)
            ));
        }
        parts.join(" · ")
    }
}

fn summarize_names(names: &[String]) -> String {
    const SHOWN: usize = 4;
    let shown = names
        .iter()
        .take(SHOWN)
        .map(|name| {
            if name.trim().is_empty() {
                "(unnamed)".to_string()
            } else {
                name.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > SHOWN {
        format!("{} +{} more", shown, names.len() - SHOWN)
    } else {
        shown
    }
}

/// Collect every font family reference grouped by family: TextFrame base styles, paragraph
/// style definitions, and character-style font overrides. Empty/blank family names inherit the
/// base style and are ignored. Tables are intentionally excluded (their text uses a fixed font).
pub fn collect_font_usages(doc: &PublisherDocument) -> BTreeMap<String, Vec<FontUsage>> {
    let mut usages: BTreeMap<String, Vec<FontUsage>> = BTreeMap::new();

    for (location, page, page_label) in pages_and_master(doc) {
        let location = location_label(location, &page_label);
        for element in page.elements.values() {
            let ElementPayload::TextFrame { style, .. } = &element.payload else {
                continue;
            };
            let family = style.font_family.trim();
            if family.is_empty() {
                continue;
            }
            usages
                .entry(family.to_string())
                .or_default()
                .push(FontUsage {
                    kind: FontUsageKind::FrameBase,
                    source_name: element.name.clone(),
                    location: Some(location.clone()),
                    element_id: Some(element.id),
                    style_id: None,
                });
        }
    }

    for style in &doc.text_styles {
        let family = style.style.font_family.trim();
        if family.is_empty() {
            continue;
        }
        usages
            .entry(family.to_string())
            .or_default()
            .push(FontUsage {
                kind: FontUsageKind::ParagraphStyle,
                source_name: style.name.clone(),
                location: None,
                element_id: None,
                style_id: Some(style.id),
            });
    }

    for style in &doc.character_styles {
        let Some(family) = style.overrides.font_family.as_deref().map(str::trim) else {
            continue;
        };
        if family.is_empty() {
            continue;
        }
        usages
            .entry(family.to_string())
            .or_default()
            .push(FontUsage {
                kind: FontUsageKind::CharacterStyle,
                source_name: style.name.clone(),
                location: None,
                element_id: None,
                style_id: Some(style.id),
            });
    }

    usages
}

/// Report only the families used by the document that are absent from `available_families`.
/// Availability matches the app's existing font registry (exact family names; surrounding
/// whitespace is ignored). The default/empty family is never reported as missing unless it is
/// actually referenced, and the usual default (`Segoe UI`) is treated like any other family.
pub fn collect_missing_fonts(
    doc: &PublisherDocument,
    available_families: &[String],
) -> Vec<MissingFontFamily> {
    let available: HashSet<&str> = available_families
        .iter()
        .map(|family| family.trim())
        .filter(|family| !family.is_empty())
        .collect();
    let mut missing: Vec<MissingFontFamily> = collect_font_usages(doc)
        .into_iter()
        .filter(|(family, _)| !available.contains(family.as_str()))
        .map(|(family, usages)| MissingFontFamily { family, usages })
        .collect();
    missing.sort_by(|a, b| {
        a.family
            .to_lowercase()
            .cmp(&b.family.to_lowercase())
            .then_with(|| a.family.cmp(&b.family))
    });
    missing
}

/// Pick a sensible default installed family for replacing a missing family. The available list
/// comes from the app's font cache; common UI/text families are preferred when present, otherwise
/// the first listed family (the cache list is sorted by the app) is used.
pub fn default_replacement_family(available_families: &[String], missing_family: &str) -> String {
    for preferred in ["Segoe UI", "Arial", "Calibri", "Times New Roman"] {
        if let Some(found) = available_families
            .iter()
            .find(|family| family.as_str() == preferred)
        {
            return found.clone();
        }
    }
    available_families
        .iter()
        .find(|family| family.trim() != missing_family.trim())
        .cloned()
        .unwrap_or_default()
}

/// Counts returned by [`replace_font_family`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FontReplacementCounts {
    pub frames: usize,
    pub paragraph_styles: usize,
    pub character_styles: usize,
}

impl FontReplacementCounts {
    pub fn total(&self) -> usize {
        self.frames + self.paragraph_styles + self.character_styles
    }
}

/// Replace every use of `from` with `to` in text frame base styles, paragraph style definitions
/// and character-style font overrides. Only `font_family` fields are changed; all other style
/// properties, names, IDs, runs, table payloads and image data are preserved. A blank/equal
/// replacement or an unused `from` is a no-op and returns all-zero counts.
pub fn replace_font_family(
    doc: &mut PublisherDocument,
    from: &str,
    to: &str,
) -> FontReplacementCounts {
    let from = from.trim();
    let to = to.trim();
    if from.is_empty() || to.is_empty() || from == to {
        return FontReplacementCounts::default();
    }

    let mut counts = FontReplacementCounts::default();
    for page in doc
        .pages
        .iter_mut()
        .chain(std::iter::once(&mut doc.master_page))
    {
        for element in page.elements.values_mut() {
            if let ElementPayload::TextFrame { style, .. } = &mut element.payload {
                if style.font_family.trim() == from {
                    style.font_family = to.to_string();
                    counts.frames += 1;
                }
            }
        }
    }

    for style in &mut doc.text_styles {
        if style.style.font_family.trim() == from {
            style.style.font_family = to.to_string();
            counts.paragraph_styles += 1;
        }
    }

    for style in &mut doc.character_styles {
        if style.overrides.font_family.as_deref().map(str::trim) == Some(from) {
            style.overrides.font_family = Some(to.to_string());
            counts.character_styles += 1;
        }
    }

    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        CharacterStyleOverrides, DocumentCharacterStyle, DocumentPage, DocumentTextStyle,
        ElementPayload, FillStyle, HorizontalAlign, ImageColorMode, ImageCrop, LayoutElement,
        PageFormat, PublisherDocument, StrokeStyle, TextAutoSize, TextStyle, VerticalAlign,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "oxide_asset_manager_test_{}_{}_{}",
            tag,
            std::process::id(),
            nonce
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn doc_with_pages(count: usize) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.clear();
        for index in 0..count {
            doc.pages.push(DocumentPage::new(
                index as u64 + 1,
                format!("Page {}", index + 1),
            ));
        }
        doc
    }

    fn picture_element(id: ElementId, name: &str, path: Option<&str>) -> LayoutElement {
        LayoutElement {
            id,
            name: name.to_string(),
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
                asset_name: format!("asset_{}.png", id),
                image_path: path.map(str::to_string),
                effective_dpi: 300,
                caption: "Caption".to_string(),
                alt_text: "Test image".to_string(),
                decorative: false,
                fill: FillStyle::None,
                stroke: StrokeStyle::default(),
                corner_radius: 0.0,
                shadow: Default::default(),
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

    fn text_element(id: ElementId, name: &str, family: &str) -> LayoutElement {
        LayoutElement {
            id,
            name: name.to_string(),
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 60.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Hello".to_string(),
                style: TextStyle {
                    font_family: family.to_string(),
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

    fn table_element(id: ElementId) -> LayoutElement {
        LayoutElement {
            id,
            name: "Table".to_string(),
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 80.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows: 1,
                cols: 1,
                cells: vec![vec!["Cell".to_string()]],
                col_widths: vec![100.0],
                row_heights: vec![40.0],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 2.0,
                border_color: [0, 0, 0, 255],
                border_width: 1.0,
                header_fill: None,
                alt_row_fill: None,
                merged_cells: Vec::new(),
                cell_formats: vec![crate::table_ops::TableCellFormatEntry {
                    row: 0,
                    col: 0,
                    format: crate::table_ops::TableCellFormat {
                        bold: true,
                        ..Default::default()
                    },
                }],
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn missing_item(element_id: ElementId, name: &str, path: &str) -> MissingImage {
        MissingImage {
            location: AssetLocation::Page(0),
            page_label: "Page 1".to_string(),
            element_id,
            element_name: name.to_string(),
            path: path.to_string(),
        }
    }

    #[test]
    fn scan_images_reports_missing_pages_and_master_but_skips_placeholders_and_valid_files() {
        let dir = temp_test_dir("scan");
        let valid_path = dir.join("valid.png");
        std::fs::write(&valid_path, b"placeholder bytes").unwrap();
        let valid = valid_path.to_string_lossy().to_string();
        let missing_page = dir.join("page-missing.png").to_string_lossy().to_string();
        let missing_second = dir.join("second-missing.png").to_string_lossy().to_string();
        let missing_master = dir.join("master-missing.png").to_string_lossy().to_string();
        let missing_hidden = dir.join("hidden-missing.png").to_string_lossy().to_string();

        let mut doc = doc_with_pages(2);
        doc.pages[0]
            .elements
            .insert(1, picture_element(1, "Valid", Some(&valid)));
        doc.pages[0]
            .elements
            .insert(2, picture_element(2, "Page missing", Some(&missing_page)));
        doc.pages[0]
            .elements
            .insert(3, picture_element(3, "Placeholder", None));
        doc.pages[0]
            .elements
            .insert(4, picture_element(4, "Empty path", Some("   ")));
        let mut hidden = picture_element(5, "Hidden missing", Some(&missing_hidden));
        hidden.visible = false;
        doc.pages[0].elements.insert(5, hidden);
        doc.pages[1].elements.insert(
            6,
            picture_element(6, "Second page missing", Some(&missing_second)),
        );
        doc.master_page.elements.insert(
            7,
            picture_element(7, "Master missing", Some(&missing_master)),
        );
        doc.master_page
            .elements
            .insert(8, picture_element(8, "Master valid", Some(&valid)));

        let scan = scan_images(&doc);
        assert_eq!(scan.total_references, 6, "valid + 4 missing + master valid");
        assert_eq!(scan.missing.len(), 4);

        let by_id = |id: ElementId| {
            scan.missing
                .iter()
                .find(|missing| missing.element_id == id)
                .unwrap_or_else(|| panic!("missing image {id} not reported"))
        };
        let page_missing = by_id(2);
        assert_eq!(page_missing.location, AssetLocation::Page(0));
        assert_eq!(page_missing.element_name, "Page missing");
        assert_eq!(page_missing.path, missing_page);
        assert_eq!(page_missing.location_description(), "Page 1");

        let second_missing = by_id(6);
        assert_eq!(second_missing.location, AssetLocation::Page(1));
        assert_eq!(second_missing.location_description(), "Page 2");

        let master_missing = by_id(7);
        assert_eq!(master_missing.location, AssetLocation::Master);
        assert_eq!(master_missing.path, missing_master);
        assert_eq!(
            master_missing.location_description(),
            "Master page (Master A)"
        );

        assert_eq!(by_id(5).element_name, "Hidden missing");
        assert!(scan.missing.iter().all(|missing| missing.element_id != 1));
        assert!(scan.missing.iter().all(|missing| missing.element_id != 3));
        assert!(scan.missing.iter().all(|missing| missing.element_id != 4));
        assert!(scan.missing.iter().all(|missing| missing.element_id != 8));
        assert_eq!(collect_missing_images(&doc), scan.missing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_relinks_unique_filename_candidate_only() {
        let dir = temp_test_dir("unique");
        let search = dir.join("project_assets");
        let unrelated = dir.join("unrelated");
        std::fs::create_dir_all(&search).unwrap();
        std::fs::create_dir_all(&unrelated).unwrap();
        let unique = search.join("Logo.PNG");
        std::fs::write(&unique, b"image").unwrap();
        std::fs::write(unrelated.join("logo.png"), b"decoy").unwrap();

        let missing = vec![missing_item(10, "Cover", "C:\\gone\\logo.png")];
        let plan = plan_image_relinks(&missing, std::slice::from_ref(&search), true);
        assert_eq!(plan.relinked.len(), 1);
        assert!(plan.ambiguous.is_empty());
        assert!(plan.not_found.is_empty());
        let relink = &plan.relinked[0];
        assert_eq!(relink.location, AssetLocation::Page(0));
        assert_eq!(relink.element_id, 10);
        assert_eq!(relink.element_name, "Cover");
        assert_eq!(relink.old_path, "C:\\gone\\logo.png");
        assert_eq!(relink.new_path, unique.to_string_lossy());
        assert_eq!(plan.status_text(), "Relinked 1 image(s).");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filename_matching_is_case_insensitive_only_when_requested() {
        let dir = temp_test_dir("case");
        let search = dir.join("assets");
        std::fs::create_dir_all(&search).unwrap();
        let candidate = search.join("Logo.PNG");
        std::fs::write(&candidate, b"image").unwrap();
        let missing = vec![missing_item(1, "Cover", "C:\\gone\\logo.png")];

        let insensitive = plan_image_relinks(&missing, std::slice::from_ref(&search), true);
        assert_eq!(insensitive.relinked.len(), 1);
        assert_eq!(
            insensitive.relinked[0].new_path,
            candidate.to_string_lossy()
        );

        let sensitive = plan_image_relinks(&missing, &[search], false);
        assert!(sensitive.relinked.is_empty());
        assert_eq!(sensitive.not_found.len(), 1);
        assert!(sensitive.status_text().contains("not found"));

        assert!(filename_matches("Logo.PNG", "logo.png", true));
        assert!(!filename_matches("Logo.PNG", "logo.png", false));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_reports_ambiguous_candidates_without_relinking() {
        let dir = temp_test_dir("ambiguous");
        let first = dir.join("first");
        let second = dir.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let candidate_a = first.join("logo.png");
        let candidate_b = second.join("logo.png");
        std::fs::write(&candidate_a, b"a").unwrap();
        std::fs::write(&candidate_b, b"b").unwrap();

        let missing = vec![missing_item(3, "Header", "C:\\gone\\logo.png")];
        let plan = plan_image_relinks(&missing, &[first, second], true);
        assert!(plan.relinked.is_empty());
        assert!(plan.not_found.is_empty());
        assert_eq!(plan.ambiguous.len(), 1);
        let ambiguous = &plan.ambiguous[0];
        assert_eq!(ambiguous.element_id, 3);
        assert_eq!(ambiguous.candidates.len(), 2);
        assert!(ambiguous
            .candidates
            .contains(&candidate_a.to_string_lossy().to_string()));
        assert!(ambiguous
            .candidates
            .contains(&candidate_b.to_string_lossy().to_string()));

        let status = plan.status_text();
        assert!(status.contains("ambiguous"));
        assert!(status.contains(&candidate_a.to_string_lossy().to_string()));
        assert!(status.contains(&candidate_b.to_string_lossy().to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_reports_not_found_when_no_candidate_exists() {
        let dir = temp_test_dir("none");
        let search = dir.join("assets");
        std::fs::create_dir_all(&search).unwrap();
        std::fs::write(search.join("other.png"), b"x").unwrap();
        let missing = vec![missing_item(4, "Logo", "C:\\gone\\logo.png")];
        let plan = plan_image_relinks(&missing, &[search], true);
        assert!(plan.relinked.is_empty());
        assert!(plan.ambiguous.is_empty());
        assert_eq!(plan.not_found.len(), 1);
        assert!(plan.status_text().contains("not found"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_image_relinks_only_updates_matching_missing_paths() {
        let dir = temp_test_dir("apply");
        let valid_path = dir.join("valid.png");
        std::fs::write(&valid_path, b"valid").unwrap();
        let valid = valid_path.to_string_lossy().to_string();
        let missing = dir.join("missing.png").to_string_lossy().to_string();

        let mut doc = doc_with_pages(1);
        doc.pages[0]
            .elements
            .insert(1, picture_element(1, "Valid", Some(&valid)));
        doc.pages[0]
            .elements
            .insert(2, picture_element(2, "Missing", Some(&missing)));

        let plan = ImageRelinkPlan {
            relinked: vec![
                ImageRelink {
                    location: AssetLocation::Page(0),
                    element_id: 2,
                    element_name: "Missing".to_string(),
                    old_path: missing.clone(),
                    new_path: "C:\\assets\\missing.png".to_string(),
                },
                // Stale plan entry for the valid element: old_path no longer matches, so it must
                // be skipped rather than overwriting a valid reference.
                ImageRelink {
                    location: AssetLocation::Page(0),
                    element_id: 1,
                    element_name: "Valid".to_string(),
                    old_path: "C:\\gone\\old.png".to_string(),
                    new_path: "C:\\assets\\hijack.png".to_string(),
                },
            ],
            ..Default::default()
        };

        let applied = apply_image_relinks(&mut doc, &plan);
        assert_eq!(applied, 1);
        match &doc.pages[0].elements.get(&2).unwrap().payload {
            ElementPayload::PictureFrame {
                image_path,
                asset_name,
                crop,
                ..
            } => {
                assert_eq!(image_path.as_deref(), Some("C:\\assets\\missing.png"));
                assert_eq!(asset_name, "asset_2.png");
                assert_eq!(crop, &ImageCrop::default());
            }
            other => panic!("unexpected payload: {other:?}"),
        }
        assert_eq!(doc.pages[0].elements.get(&1).unwrap().name, "Valid");
        assert_eq!(
            picture_path(doc.pages[0].elements.get(&1).unwrap()).as_deref(),
            Some(valid.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn picture_path(element: &LayoutElement) -> Option<String> {
        match &element.payload {
            ElementPayload::PictureFrame { image_path, .. } => image_path.clone(),
            _ => None,
        }
    }

    #[test]
    fn relink_image_element_updates_only_the_target_picture() {
        let dir = temp_test_dir("single");
        let new_path = dir.join("picked.png");
        std::fs::write(&new_path, b"picked").unwrap();
        let new_path = new_path.to_string_lossy().to_string();

        let mut doc = doc_with_pages(1);
        doc.pages[0]
            .elements
            .insert(1, picture_element(1, "First", Some("C:\\gone\\first.png")));
        doc.pages[0].elements.insert(
            2,
            picture_element(2, "Second", Some("C:\\gone\\second.png")),
        );
        doc.master_page
            .elements
            .insert(3, text_element(3, "Text", "Arial"));

        assert!(relink_image_element(
            &mut doc,
            AssetLocation::Page(0),
            1,
            &new_path
        ));
        assert_eq!(
            picture_path(doc.pages[0].elements.get(&1).unwrap()).as_deref(),
            Some(new_path.as_str())
        );
        assert_eq!(
            picture_path(doc.pages[0].elements.get(&2).unwrap()).as_deref(),
            Some("C:\\gone\\second.png")
        );
        assert!(!relink_image_element(
            &mut doc,
            AssetLocation::Page(0),
            2,
            &dir.join("does-not-exist.png").to_string_lossy()
        ));
        assert!(!relink_image_element(
            &mut doc,
            AssetLocation::Master,
            3,
            &new_path
        ));
        assert!(!relink_image_element(
            &mut doc,
            AssetLocation::Page(99),
            1,
            &new_path
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn candidate_directories_include_project_folder_assets_and_app_data_folders() {
        let dir = temp_test_dir("dirs");
        let project = dir.join("Newsletter.oxpub");
        let dirs = image_candidate_directories(Some(&project));
        assert_eq!(dirs[0], dir);
        assert_eq!(dirs[1], dir.join("Newsletter_assets"));
        let joined = dirs
            .iter()
            .map(|path| path.to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
            .join("|");
        for expected in [
            "clipboard_assets",
            "imported_docx_assets",
            "processed_assets",
        ] {
            assert!(
                joined.contains(expected),
                "candidate directories missing {expected}: {joined}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn font_document() -> PublisherDocument {
        let mut doc = doc_with_pages(2);
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "Title", "Georgia"));
        doc.pages[1]
            .elements
            .insert(2, text_element(2, "Body frame", "Arial"));
        doc.master_page
            .elements
            .insert(3, text_element(3, "Footer", "Verdana"));
        doc.pages[0]
            .elements
            .insert(4, text_element(4, "Empty family", "   "));
        doc.text_styles.push(DocumentTextStyle {
            id: 1,
            name: "Body".to_string(),
            style: TextStyle {
                font_family: "Georgia".to_string(),
                font_size: 12.0,
                ..Default::default()
            },
            ..Default::default()
        });
        doc.text_styles.push(DocumentTextStyle {
            id: 2,
            name: "Default".to_string(),
            style: TextStyle::default(),
            ..Default::default()
        });
        doc.character_styles.push(DocumentCharacterStyle {
            id: 1,
            name: "Emphasis".to_string(),
            overrides: CharacterStyleOverrides {
                font_family: Some("Georgia".to_string()),
                bold: Some(true),
                ..Default::default()
            },
        });
        doc.character_styles.push(DocumentCharacterStyle {
            id: 2,
            name: "No font override".to_string(),
            overrides: CharacterStyleOverrides {
                font_family: None,
                italic: Some(true),
                ..Default::default()
            },
        });
        doc
    }

    #[test]
    fn missing_fonts_are_collected_from_frames_paragraph_styles_and_character_styles() {
        let doc = font_document();
        let available = vec!["Segoe UI".to_string(), "Arial".to_string()];
        let missing = collect_missing_fonts(&doc, &available);
        let families: Vec<&str> = missing.iter().map(|item| item.family.as_str()).collect();
        assert_eq!(families, vec!["Georgia", "Verdana"]);

        let georgia = missing
            .iter()
            .find(|item| item.family == "Georgia")
            .unwrap();
        assert_eq!(georgia.usage_count(), 3);
        assert!(georgia.usages.iter().any(|usage| {
            usage.kind == FontUsageKind::FrameBase
                && usage.element_id == Some(1)
                && usage.location.as_deref() == Some("Page 1")
                && usage.source_name == "Title"
        }));
        assert!(georgia.usages.iter().any(|usage| {
            usage.kind == FontUsageKind::ParagraphStyle
                && usage.style_id == Some(1)
                && usage.source_name == "Body"
        }));
        assert!(georgia.usages.iter().any(|usage| {
            usage.kind == FontUsageKind::CharacterStyle
                && usage.style_id == Some(1)
                && usage.source_name == "Emphasis"
        }));

        let verdana = missing
            .iter()
            .find(|item| item.family == "Verdana")
            .unwrap();
        assert_eq!(verdana.usage_count(), 1);
        assert_eq!(verdana.usages[0].kind, FontUsageKind::FrameBase);
        assert_eq!(verdana.usages[0].element_id, Some(3));
        assert_eq!(
            verdana.usages[0].location.as_deref(),
            Some("Master page (Master A)")
        );

        // Installed families (including the default Segoe UI) and blank families are not
        // reported, and character styles without a family override are ignored.
        assert!(missing.iter().all(|item| item.family != "Arial"));
        assert!(missing.iter().all(|item| item.family != "Segoe UI"));
        assert!(missing.iter().all(|item| item.family != "No font override"));

        let usages = collect_font_usages(&doc);
        assert!(usages.contains_key("Georgia"));
        assert!(usages.contains_key("Arial"));
        assert!(usages.contains_key("Segoe UI"));
        assert!(!usages.contains_key(""));
    }

    #[test]
    fn default_family_is_checked_against_available_families() {
        let mut doc = doc_with_pages(1);
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "Blank", "  "));
        doc.pages[0]
            .elements
            .insert(2, text_element(2, "Default", "Segoe UI"));
        let missing = collect_missing_fonts(&doc, &["Arial".to_string()]);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].family, "Segoe UI");
    }

    #[test]
    fn replace_font_family_preserves_every_other_style_property() {
        let mut doc = doc_with_pages(1);
        let mut frame = text_element(1, "Title", "Georgia");
        if let ElementPayload::TextFrame { style, .. } = &mut frame.payload {
            style.font_size = 27.0;
            style.line_height_factor = 1.35;
            style.color = [1, 2, 3, 255];
            style.align = HorizontalAlign::Center;
            style.bold = true;
            style.italic = true;
            style.underline = true;
            style.strikethrough = true;
        }
        doc.pages[0].elements.insert(1, frame);
        doc.pages[0]
            .elements
            .insert(2, text_element(2, "Keep", "Arial"));
        doc.pages[0].elements.insert(3, table_element(3));
        doc.text_styles.push(DocumentTextStyle {
            id: 7,
            name: "Body".to_string(),
            style: TextStyle {
                font_family: "Georgia".to_string(),
                font_size: 11.5,
                line_height_factor: 1.4,
                color: [9, 8, 7, 255],
                align: HorizontalAlign::Right,
                bold: true,
                italic: false,
                underline: true,
                strikethrough: false,
                ..Default::default()
            },
            ..Default::default()
        });
        doc.text_styles.push(DocumentTextStyle {
            id: 8,
            name: "Other".to_string(),
            style: TextStyle {
                font_family: "Arial".to_string(),
                ..Default::default()
            },
            ..Default::default()
        });
        doc.character_styles.push(DocumentCharacterStyle {
            id: 3,
            name: "Emphasis".to_string(),
            overrides: CharacterStyleOverrides {
                font_family: Some("Georgia".to_string()),
                font_size: Some(19.0),
                font_scale: None,
                tracking_pt: None,
                word_spacing_pt: None,
                baseline_shift_pt: None,
                color: Some([4, 5, 6, 255]),
                bold: Some(true),
                italic: Some(false),
                underline: Some(true),
                strikethrough: Some(true),
            },
        });
        doc.character_styles.push(DocumentCharacterStyle {
            id: 4,
            name: "No font".to_string(),
            overrides: CharacterStyleOverrides {
                font_family: None,
                italic: Some(true),
                ..Default::default()
            },
        });
        let table_before = serde_json::to_string(doc.pages[0].elements.get(&3).unwrap()).unwrap();
        let keep_before = serde_json::to_string(doc.pages[0].elements.get(&2).unwrap()).unwrap();
        let no_font_before = serde_json::to_string(&doc.character_styles[1]).unwrap();
        let other_style_before = serde_json::to_string(&doc.text_styles[1]).unwrap();

        let counts = replace_font_family(&mut doc, "Georgia", "Inter");
        assert_eq!(
            counts,
            FontReplacementCounts {
                frames: 1,
                paragraph_styles: 1,
                character_styles: 1,
            }
        );
        assert_eq!(counts.total(), 3);

        let ElementPayload::TextFrame { style, .. } =
            &doc.pages[0].elements.get(&1).unwrap().payload
        else {
            panic!("expected text frame");
        };
        assert_eq!(style.font_family, "Inter");
        assert_eq!(style.font_size, 27.0);
        assert_eq!(style.line_height_factor, 1.35);
        assert_eq!(style.color, [1, 2, 3, 255]);
        assert_eq!(style.align, HorizontalAlign::Center);
        assert!(style.bold && style.italic && style.underline && style.strikethrough);

        let paragraph = &doc.text_styles[0];
        assert_eq!(paragraph.id, 7);
        assert_eq!(paragraph.name, "Body");
        assert_eq!(paragraph.style.font_family, "Inter");
        assert_eq!(paragraph.style.font_size, 11.5);
        assert_eq!(paragraph.style.line_height_factor, 1.4);
        assert_eq!(paragraph.style.color, [9, 8, 7, 255]);
        assert_eq!(paragraph.style.align, HorizontalAlign::Right);
        assert!(paragraph.style.bold && paragraph.style.underline && !paragraph.style.italic);

        let character = &doc.character_styles[0];
        assert_eq!(character.id, 3);
        assert_eq!(character.name, "Emphasis");
        let overrides = &character.overrides;
        assert_eq!(overrides.font_family.as_deref(), Some("Inter"));
        assert_eq!(overrides.font_size, Some(19.0));
        assert_eq!(overrides.color, Some([4, 5, 6, 255]));
        assert_eq!(overrides.bold, Some(true));
        assert_eq!(overrides.italic, Some(false));
        assert_eq!(overrides.underline, Some(true));
        assert_eq!(overrides.strikethrough, Some(true));

        // Other families, table cell formatting, and styles without the target family are intact.
        assert_eq!(
            serde_json::to_string(doc.pages[0].elements.get(&2).unwrap()).unwrap(),
            keep_before
        );
        assert_eq!(
            serde_json::to_string(doc.pages[0].elements.get(&3).unwrap()).unwrap(),
            table_before
        );
        assert_eq!(
            serde_json::to_string(&doc.text_styles[1]).unwrap(),
            other_style_before
        );
        assert_eq!(
            serde_json::to_string(&doc.character_styles[1]).unwrap(),
            no_font_before
        );
    }

    #[test]
    fn replace_font_family_noops_leave_the_document_unchanged() {
        let mut doc = font_document();
        let before = serde_json::to_string(&doc).unwrap();

        assert_eq!(
            replace_font_family(&mut doc, "Georgia", "Georgia").total(),
            0
        );
        assert_eq!(replace_font_family(&mut doc, "", "Inter").total(), 0);
        assert_eq!(replace_font_family(&mut doc, "Georgia", "  ").total(), 0);
        assert_eq!(
            replace_font_family(&mut doc, "Not Used", "Inter").total(),
            0
        );
        assert_eq!(serde_json::to_string(&doc).unwrap(), before);
    }

    #[test]
    fn replacement_matches_family_names_with_surrounding_whitespace() {
        let mut doc = doc_with_pages(1);
        doc.pages[0]
            .elements
            .insert(1, text_element(1, "Spaced", " Georgia "));
        doc.character_styles.push(DocumentCharacterStyle {
            id: 1,
            name: "Spaced character".to_string(),
            overrides: CharacterStyleOverrides {
                font_family: Some("  Georgia  ".to_string()),
                ..Default::default()
            },
        });
        let counts = replace_font_family(&mut doc, "Georgia", "Inter");
        assert_eq!(counts.frames, 1);
        assert_eq!(counts.character_styles, 1);
        let ElementPayload::TextFrame { style, .. } =
            &doc.pages[0].elements.get(&1).unwrap().payload
        else {
            panic!("expected text frame");
        };
        assert_eq!(style.font_family, "Inter");
        assert_eq!(
            doc.character_styles[0].overrides.font_family.as_deref(),
            Some("Inter")
        );
    }

    #[test]
    fn default_replacement_prefers_common_installed_families() {
        let installed = vec![
            "Arial".to_string(),
            "Georgia".to_string(),
            "Segoe UI".to_string(),
        ];
        assert_eq!(
            default_replacement_family(&installed, "Georgia"),
            "Segoe UI"
        );

        let installed = vec!["Arial".to_string(), "Georgia".to_string()];
        assert_eq!(default_replacement_family(&installed, "Georgia"), "Arial");

        let installed = vec!["Georgia".to_string(), "Meiryo".to_string()];
        assert_eq!(default_replacement_family(&installed, "Georgia"), "Meiryo");
        assert_eq!(default_replacement_family(&[], "Georgia"), "");
    }

    #[test]
    fn managed_image_directory_prefers_project_assets_then_clipboard_assets() {
        let dir = temp_test_dir("managed_dir");
        let project = dir.join("Newsletter.oxpub");
        assert_eq!(
            managed_image_directory(Some(&project)),
            dir.join("Newsletter_assets")
        );
        assert_eq!(
            managed_image_directory(None),
            crate::theme::app_data_path("clipboard_assets")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn managed_image_copy_preserves_basename_reuses_and_avoids_overwrite() {
        let dir = temp_test_dir("managed_copy");
        let project = dir.join("Newsletter.oxpub");
        let src_a_dir = dir.join("src_a");
        let src_b_dir = dir.join("src_b");
        std::fs::create_dir_all(&src_a_dir).unwrap();
        std::fs::create_dir_all(&src_b_dir).unwrap();
        let src_a = src_a_dir.join("photo.png");
        let src_b = src_b_dir.join("photo.png");
        std::fs::write(&src_a, b"first-image").unwrap();
        std::fs::write(&src_b, b"second-image").unwrap();

        let assets = dir.join("Newsletter_assets");
        let first = copy_image_into_managed(Some(&project), &src_a).unwrap();
        assert!(first.copied);
        assert_eq!(first.stored_path, assets.join("photo.png"));
        assert_eq!(std::fs::read(&first.stored_path).unwrap(), b"first-image");
        assert!(src_a.is_file(), "copying must never move the source file");

        let reused = copy_image_into_managed(Some(&project), &src_a).unwrap();
        assert!(
            !reused.copied,
            "an identical already-managed copy must be reused"
        );
        assert_eq!(reused.stored_path, first.stored_path);

        let second = copy_image_into_managed(Some(&project), &src_b).unwrap();
        assert!(second.copied);
        assert_eq!(second.stored_path, assets.join("photo_2.png"));
        assert_eq!(std::fs::read(&second.stored_path).unwrap(), b"second-image");
        assert_eq!(std::fs::read(&first.stored_path).unwrap(), b"first-image");

        let managed_reuse = copy_image_into_managed(Some(&project), &first.stored_path).unwrap();
        assert!(!managed_reuse.copied);
        assert_eq!(managed_reuse.stored_path, first.stored_path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn managed_image_copy_failure_leaves_no_destination() {
        let dir = temp_test_dir("managed_fail");
        let project = dir.join("Newsletter.oxpub");
        let source = dir.join("photo.png");
        std::fs::write(&source, b"image").unwrap();
        // Occupy the target directory path with a file so directory creation fails.
        std::fs::write(dir.join("Newsletter_assets"), b"not-a-directory").unwrap();
        let result = copy_image_into_managed(Some(&project), &source);
        assert!(result.is_err());
        assert!(!dir.join("Newsletter_assets").join("photo.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collect_appdata_images_updates_page_and_master_paths() {
        let dir = temp_test_dir("collect_appdata");
        let app_root = dir.join("appdata");
        std::fs::create_dir_all(&app_root).unwrap();
        let appdata_image = app_root.join("clip_1.png");
        std::fs::write(&appdata_image, b"appdata-bytes").unwrap();
        let linked_image = dir.join("linked.png");
        std::fs::write(&linked_image, b"linked-bytes").unwrap();
        let project = dir.join("Newsletter.oxpub");
        let mut doc = doc_with_pages(1);
        doc.master_page.elements.insert(
            1,
            picture_element(1, "Master Picture", Some(&appdata_image.to_string_lossy())),
        );
        doc.pages[0].elements.insert(
            2,
            picture_element(2, "Page Picture", Some(&appdata_image.to_string_lossy())),
        );
        doc.pages[0].elements.insert(
            3,
            picture_element(3, "Linked Picture", Some(&linked_image.to_string_lossy())),
        );

        let created = collect_managed_appdata_images_into_project(
            &mut doc,
            &project,
            std::slice::from_ref(&app_root),
        )
        .expect("collect images");
        assert_eq!(created.len(), 1);
        let expected = dir.join("Newsletter_assets").join("clip_1.png");
        assert_eq!(created[0], expected);
        assert!(expected.is_file());
        for id in [1, 2] {
            let elem = if id == 1 {
                doc.master_page.elements.get(&1).unwrap()
            } else {
                doc.pages[0].elements.get(&2).unwrap()
            };
            let ElementPayload::PictureFrame {
                image_path: Some(path),
                ..
            } = &elem.payload
            else {
                panic!("picture path missing");
            };
            assert_eq!(Path::new(path), expected.as_path());
        }
        let linked = doc.pages[0].elements.get(&3).unwrap();
        let ElementPayload::PictureFrame {
            image_path: Some(path),
            ..
        } = &linked.payload
        else {
            panic!("linked picture path missing");
        };
        assert_eq!(Path::new(path), linked_image.as_path());

        // Running again is a no-op once the app-data paths have been replaced.
        let again = collect_managed_appdata_images_into_project(
            &mut doc,
            &project,
            std::slice::from_ref(&app_root),
        )
        .expect("second collect");
        assert!(again.is_empty());
        assert!(image_is_managed_local(Some(&project), &expected));
        assert!(!image_is_managed_local(Some(&project), &linked_image));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
