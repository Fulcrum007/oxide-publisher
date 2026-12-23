//! Local productivity library: reusable snippets and full custom templates (v1.5).
//!
//! Storage lives under the application data directory (see [`crate::theme::app_data_path`]):
//!
//! * Snippets: `<app data>/snippets/<safe name>.snippet.json`
//! * Templates: `<app data>/templates/<safe name>.oxpub`
//!
//! The public operations sanitize every user-supplied name before touching the filesystem, so a
//! snippet or template name can never traverse out of its library directory. Files are written
//! atomically (via [`crate::jobs::atomic_write_file`]) and every load validates its file: corrupt
//! entries are reported by `load_*` and skipped by `list_*`.
//!
//! Every operation has an injectable `*_in_dir` variant for tests and for callers that manage
//! their own library root. The top-level functions simply use [`snippets_dir`] /
//! [`templates_dir`].

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::jobs::atomic_write_file;
use crate::model::{sanitize_pasted_elements, ElementId, LayoutElement, PublisherDocument};
use crate::theme::app_data_path;

/// Maximum number of elements that can be stored in one snippet.
pub const MAX_SNIPPET_ELEMENTS: usize = 500;

/// Maximum length (in Unicode scalar values) of a sanitized library name.
pub const MAX_LIBRARY_NAME_CHARS: usize = 64;

/// Hard cap for a `.snippet.json` file (serialized JSON bytes).
pub const MAX_SNIPPET_FILE_BYTES: usize = 32 * 1024 * 1024;

/// Hard cap for a `.oxpub` template file (serialized JSON bytes).
pub const MAX_TEMPLATE_FILE_BYTES: usize = 64 * 1024 * 1024;

/// On-disk snippet format version written by [`save_snippet`].
pub const SNIPPET_FORMAT_VERSION: u32 = 1;

/// File suffix for snippet files.
pub const SNIPPET_SUFFIX: &str = ".snippet.json";

/// File suffix for custom template files.
pub const TEMPLATE_SUFFIX: &str = ".oxpub";

const SNIPPETS_DIR_NAME: &str = "snippets";
const TEMPLATES_DIR_NAME: &str = "templates";

/// A named reusable selection. Coordinates are normalized so the minimum `x` and `y` among the
/// elements are `0.0`; relative positions are preserved.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snippet {
    pub name: String,
    pub elements: Vec<LayoutElement>,
    #[serde(default)]
    pub groups: Vec<(ElementId, u64)>,
}

// `LayoutElement` does not implement `PartialEq`; compare the debug representation so
// `assert_eq!` on loaded snippets works without adding a model dependency. Elements are plain
// data (no pointers/handles), so this is an exact structural comparison.
impl PartialEq for Snippet {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.groups == other.groups
            && format!("{:?}", self.elements) == format!("{:?}", other.elements)
    }
}

/// Lightweight listing entry for a saved snippet (`list_snippets`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetEntry {
    pub name: String,
    pub element_count: usize,
}

/// Lightweight listing entry for a saved custom template (`list_templates`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateEntry {
    pub name: String,
    pub page_count: usize,
}

#[derive(Serialize, Deserialize)]
struct SnippetFile {
    #[serde(default = "default_snippet_version")]
    version: u32,
    name: String,
    elements: Vec<LayoutElement>,
    #[serde(default)]
    groups: Vec<(ElementId, u64)>,
}

fn default_snippet_version() -> u32 {
    SNIPPET_FORMAT_VERSION
}

// ============================================================================
// Library directories
// ============================================================================

/// Directory holding snippet files (`<app data>/snippets`). The directory is created lazily by
/// save operations; listing a missing directory returns an empty list.
pub fn snippets_dir() -> PathBuf {
    app_data_path(SNIPPETS_DIR_NAME)
}

/// Directory holding custom template files (`<app data>/templates`).
pub fn templates_dir() -> PathBuf {
    app_data_path(TEMPLATES_DIR_NAME)
}

fn snippet_path(dir: &Path, safe_name: &str) -> PathBuf {
    dir.join(format!("{}{}", safe_name, SNIPPET_SUFFIX))
}

fn template_path(dir: &Path, safe_name: &str) -> PathBuf {
    dir.join(format!("{}{}", safe_name, TEMPLATE_SUFFIX))
}

// ============================================================================
// Name sanitization
// ============================================================================

fn is_reserved_windows_name(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '.']);
    let upper = base.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CLOCK$"
            | "CONIN$"
            | "CONOUT$"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Turn a user-entered library name into a safe file-name stem.
///
/// * Leading/trailing whitespace is trimmed.
/// * Path separators (`/`, `\`) and control characters are **forbidden** (returns `None`), as are
///   characters Windows does not allow in file names (`: * ? " < > |`).
/// * The result is limited to [`MAX_LIBRARY_NAME_CHARS`] characters and trailing spaces/dots are
///   removed, so the `<name>.snippet.json` / `<name>.oxpub` file name is always safe.
/// * Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`..`COM9`, `LPT1`..`LPT9`, …)
///   are made safe by prefixing `_` (`"CON"` -> `"_CON"`), because the file suffix does not stop
///   Windows from treating `CON.snippet.json` as a device.
/// * Empty names, `.` and `..` return `None`.
pub fn sanitize_library_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    for ch in trimmed.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            return None;
        }
    }
    let mut chars: Vec<char> = trimmed.chars().take(MAX_LIBRARY_NAME_CHARS).collect();
    while matches!(chars.last(), Some(' ') | Some('.')) {
        chars.pop();
    }
    if chars.is_empty() {
        return None;
    }
    let mut name: String = chars.into_iter().collect();
    if is_reserved_windows_name(&name) {
        if name.chars().count() >= MAX_LIBRARY_NAME_CHARS {
            let mut shortened: String = name.chars().take(MAX_LIBRARY_NAME_CHARS - 1).collect();
            while shortened.ends_with(' ') || shortened.ends_with('.') {
                shortened.pop();
            }
            name = shortened;
        }
        name.insert(0, '_');
    }
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn invalid_name_error(kind: &str) -> String {
    format!(
        "Invalid {} name: use a non-empty name of at most {} characters without path separators, control characters, or the characters : * ? \" < > |.",
        kind, MAX_LIBRARY_NAME_CHARS
    )
}

// ============================================================================
// Low-level file helpers (bounded reads, atomic writes, regular-file checks)
// ============================================================================

/// Validate that `dir`/`safe_name` stays a direct child of `dir`. `safe_name` has already passed
/// `sanitize_library_name`, so this is a defensive assertion against future changes.
fn is_direct_child(dir: &Path, path: &Path) -> bool {
    path.parent() == Some(dir) && path.file_name().is_some()
}

fn ensure_library_dir(dir: &Path, kind: &str) -> Result<(), String> {
    if dir.as_os_str().is_empty() {
        return Err(format!("{} library directory is not configured.", kind));
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Could not create the {} library directory: {}", kind, e))
}

fn write_library_file(dir: &Path, target: &Path, bytes: &[u8], kind: &str) -> Result<(), String> {
    ensure_library_dir(dir, kind)?;
    if !is_direct_child(dir, target) {
        return Err(format!(
            "Refusing to write {} outside its library directory.",
            kind
        ));
    }
    atomic_write_file(target, bytes).map_err(|e| format!("Could not save {}: {}", kind, e))
}

/// Read a library file as UTF-8 with a hard byte cap. Rejects missing files, non-regular files
/// (directories/symlinks) and oversized files before allocating the whole file.
fn read_library_file(
    path: &Path,
    max_bytes: usize,
    kind: &str,
    name: &str,
) -> Result<String, String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("{} '{}' was not found.", kind, name));
        }
        Err(e) => {
            return Err(format!("Could not inspect {} '{}': {}", kind, name, e));
        }
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("{} '{}' is not a regular file.", kind, name));
    }
    if meta.len() > max_bytes as u64 {
        return Err(format!(
            "{} '{}' is too large ({} bytes; maximum is {} bytes).",
            kind,
            name,
            meta.len(),
            max_bytes
        ));
    }
    let file = std::fs::File::open(path)
        .map_err(|e| format!("Could not open {} '{}': {}", kind, name, e))?;
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Could not read {} '{}': {}", kind, name, e))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "{} '{}' is too large (more than {} bytes).",
            kind, name, max_bytes
        ));
    }
    String::from_utf8(bytes).map_err(|_| {
        format!(
            "{} '{}' is corrupt: the file is not valid UTF-8.",
            kind, name
        )
    })
}

fn delete_library_file(path: &Path, kind: &str, name: &str) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!("{} '{}' is not a regular file.", kind, name));
            }
            std::fs::remove_file(path)
                .map_err(|e| format!("Could not delete {} '{}': {}", kind, name, e))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("{} '{}' was not found.", kind, name))
        }
        Err(e) => Err(format!("Could not inspect {} '{}': {}", kind, name, e)),
    }
}

fn canonical_library_stem(raw: &str) -> Option<String> {
    let safe = sanitize_library_name(raw)?;
    if safe == raw {
        Some(safe)
    } else {
        None
    }
}

/// Strip an exact lowercase suffix from a file name, returning the stem.
fn strip_suffix(file_name: &str, suffix: &str) -> Option<String> {
    if file_name.len() <= suffix.len() || !file_name.ends_with(suffix) {
        return None;
    }
    Some(file_name[..file_name.len() - suffix.len()].to_string())
}

// ============================================================================
// Snippets
// ============================================================================

/// Keep only group entries whose element is part of `elements`; order and duplicates are
/// preserved exactly as supplied.
fn filter_groups(elements: &[LayoutElement], groups: &[(ElementId, u64)]) -> Vec<(ElementId, u64)> {
    let included: HashSet<ElementId> = elements.iter().map(|e| e.id).collect();
    groups
        .iter()
        .copied()
        .filter(|(id, _)| included.contains(id))
        .collect()
}

/// Shift all elements so the minimum `x`/`y` is `0.0`, preserving relative positions.
fn normalize_snippet_coordinates(elements: &mut [LayoutElement]) -> Result<(), String> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    for elem in elements.iter() {
        min_x = min_x.min(elem.x);
        min_y = min_y.min(elem.y);
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return Err("Snippet geometry is not finite.".to_string());
    }
    for elem in elements.iter_mut() {
        elem.x -= min_x;
        elem.y -= min_y;
        if !elem.x.is_finite() || !elem.y.is_finite() {
            return Err("Snippet geometry overflowed while normalizing coordinates.".to_string());
        }
    }
    Ok(())
}

/// Save a named snippet into the default snippets directory. See [`save_snippet_in_dir`].
pub fn save_snippet(
    name: &str,
    elements: &[LayoutElement],
    groups: &[(ElementId, u64)],
) -> Result<String, String> {
    save_snippet_in_dir(&snippets_dir(), name, elements, groups)
}

/// Save a named snippet into `dir`:
///
/// * sanitizes the name (returns the actual safe name used for the file),
/// * rejects empty selections and selections over [`MAX_SNIPPET_ELEMENTS`],
/// * sanitizes every element with [`crate::model::sanitize_pasted_elements`],
/// * normalizes coordinates so min `x`/`y` is `0.0`,
/// * keeps only group entries whose element is included,
/// * writes `<dir>/<safe name>.snippet.json` atomically.
pub fn save_snippet_in_dir(
    dir: &Path,
    name: &str,
    elements: &[LayoutElement],
    groups: &[(ElementId, u64)],
) -> Result<String, String> {
    let safe_name = sanitize_library_name(name).ok_or_else(|| invalid_name_error("snippet"))?;
    if elements.is_empty() {
        return Err("Snippet contains no elements.".to_string());
    }
    if elements.len() > MAX_SNIPPET_ELEMENTS {
        return Err(format!(
            "Snippet has {} elements; the maximum is {}.",
            elements.len(),
            MAX_SNIPPET_ELEMENTS
        ));
    }
    let mut sanitized = sanitize_pasted_elements(elements.to_vec())
        .map_err(|e| format!("Snippet is invalid: {}", e))?;
    normalize_snippet_coordinates(&mut sanitized)?;
    let filtered_groups = filter_groups(&sanitized, groups);
    let file = SnippetFile {
        version: SNIPPET_FORMAT_VERSION,
        name: safe_name.clone(),
        elements: sanitized,
        groups: filtered_groups,
    };
    let json = serde_json::to_string_pretty(&file)
        .map_err(|e| format!("Could not serialize snippet: {}", e))?;
    if json.len() > MAX_SNIPPET_FILE_BYTES {
        return Err(format!(
            "Snippet is too large ({} bytes; maximum is {} bytes).",
            json.len(),
            MAX_SNIPPET_FILE_BYTES
        ));
    }
    let target = snippet_path(dir, &safe_name);
    write_library_file(dir, &target, json.as_bytes(), "Snippet")?;
    Ok(safe_name)
}

fn read_snippet_file(dir: &Path, safe_name: &str) -> Result<Snippet, String> {
    let path = snippet_path(dir, safe_name);
    let text = read_library_file(&path, MAX_SNIPPET_FILE_BYTES, "Snippet", safe_name)?;
    let file: SnippetFile = serde_json::from_str(&text)
        .map_err(|e| format!("Snippet '{}' is corrupt: {}", safe_name, e))?;
    let SnippetFile {
        version,
        name: _declared_name,
        elements,
        groups,
    } = file;
    if version != SNIPPET_FORMAT_VERSION {
        return Err(format!(
            "Snippet '{}' has unsupported format version {} (expected {}).",
            safe_name, version, SNIPPET_FORMAT_VERSION
        ));
    }
    if elements.is_empty() {
        return Err(format!(
            "Snippet '{}' is corrupt: it contains no elements.",
            safe_name
        ));
    }
    if elements.len() > MAX_SNIPPET_ELEMENTS {
        return Err(format!(
            "Snippet '{}' is corrupt: it has {} elements; the maximum is {}.",
            safe_name,
            elements.len(),
            MAX_SNIPPET_ELEMENTS
        ));
    }
    let sanitized = sanitize_pasted_elements(elements)
        .map_err(|e| format!("Snippet '{}' is corrupt: {}", safe_name, e))?;
    let filtered_groups = filter_groups(&sanitized, &groups);
    Ok(Snippet {
        name: safe_name.to_string(),
        elements: sanitized,
        groups: filtered_groups,
    })
}

/// Load a snippet from the default snippets directory. See [`load_snippet_in_dir`].
pub fn load_snippet(name: &str) -> Result<Snippet, String> {
    load_snippet_in_dir(&snippets_dir(), name)
}

/// Load and validate `<dir>/<safe name>.snippet.json`.
///
/// The name is sanitized first (so `load_snippet("../x")` fails without touching the filesystem).
/// Missing/unreadable/corrupt/oversized files and unsupported versions return `Err`; elements are
/// sanitized again with the model's paste sanitizer and groups are filtered to existing elements.
/// The returned `Snippet.name` is always the resolved safe on-disk name.
pub fn load_snippet_in_dir(dir: &Path, name: &str) -> Result<Snippet, String> {
    let safe_name = sanitize_library_name(name).ok_or_else(|| invalid_name_error("snippet"))?;
    read_snippet_file(dir, &safe_name)
}

/// List valid snippets in the default snippets directory. See [`list_snippets_in_dir`].
pub fn list_snippets() -> Vec<SnippetEntry> {
    list_snippets_in_dir(&snippets_dir())
}

/// List valid snippets in `dir`, sorted case-insensitively by name. Corrupt files, wrong-format
/// files, directories, symlinks and non-canonical file names are skipped; a missing directory
/// yields an empty list.
pub fn list_snippets_in_dir(dir: &Path) -> Vec<SnippetEntry> {
    let mut entries = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return entries;
    };
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Some(file_name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some(stem) = strip_suffix(&file_name, SNIPPET_SUFFIX) else {
            continue;
        };
        if canonical_library_stem(&stem).is_none() {
            continue;
        }
        if let Ok(snippet) = read_snippet_file(dir, &stem) {
            entries.push(SnippetEntry {
                name: stem,
                element_count: snippet.elements.len(),
            });
        }
    }
    entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone()));
    entries
}

/// Delete a snippet from the default snippets directory. See [`delete_snippet_in_dir`].
pub fn delete_snippet(name: &str) -> Result<(), String> {
    delete_snippet_in_dir(&snippets_dir(), name)
}

/// Delete `<dir>/<safe name>.snippet.json`. Missing files and non-regular files return `Err`.
pub fn delete_snippet_in_dir(dir: &Path, name: &str) -> Result<(), String> {
    let safe_name = sanitize_library_name(name).ok_or_else(|| invalid_name_error("snippet"))?;
    let target = snippet_path(dir, &safe_name);
    if !is_direct_child(dir, &target) {
        return Err("Refusing to delete a snippet outside its library directory.".to_string());
    }
    delete_library_file(&target, "Snippet", &safe_name)
}

// ============================================================================
// Custom templates
// ============================================================================

/// Save a full document snapshot as a named custom template into the default templates directory.
/// See [`save_template_in_dir`].
pub fn save_template(name: &str, doc: &PublisherDocument) -> Result<String, String> {
    save_template_in_dir(&templates_dir(), name, doc)
}

/// Save a custom template into `dir`:
///
/// * sanitizes the name (returns the actual safe name used for the file),
/// * serializes the complete [`PublisherDocument`] as pretty JSON (`.oxpub`),
/// * rejects serialized files over [`MAX_TEMPLATE_FILE_BYTES`],
/// * writes `<dir>/<safe name>.oxpub` atomically.
///
/// The document is stored as given; `load_template` repairs it on read (the same contract as
/// project open). Callers that need save-time validation should run `doc.validate_for_save()`
/// before calling this (the app's save pipeline already does).
pub fn save_template_in_dir(
    dir: &Path,
    name: &str,
    doc: &PublisherDocument,
) -> Result<String, String> {
    let safe_name = sanitize_library_name(name).ok_or_else(|| invalid_name_error("template"))?;
    let json = serde_json::to_string_pretty(doc)
        .map_err(|e| format!("Could not serialize template: {}", e))?;
    if json.len() > MAX_TEMPLATE_FILE_BYTES {
        return Err(format!(
            "Template is too large ({} bytes; maximum is {} bytes).",
            json.len(),
            MAX_TEMPLATE_FILE_BYTES
        ));
    }
    let target = template_path(dir, &safe_name);
    write_library_file(dir, &target, json.as_bytes(), "Template")?;
    Ok(safe_name)
}

fn read_template_file(dir: &Path, safe_name: &str) -> Result<PublisherDocument, String> {
    let path = template_path(dir, safe_name);
    let text = read_library_file(&path, MAX_TEMPLATE_FILE_BYTES, "Template", safe_name)?;
    let mut doc: PublisherDocument = serde_json::from_str(&text)
        .map_err(|e| format!("Template '{}' is corrupt: {}", safe_name, e))?;
    doc.repair_loaded_document()
        .map_err(|e| format!("Template '{}' could not be repaired: {}", safe_name, e))?;
    Ok(doc)
}

/// Load a custom template from the default templates directory. See [`load_template_in_dir`].
pub fn load_template(name: &str) -> Result<PublisherDocument, String> {
    load_template_in_dir(&templates_dir(), name)
}

/// Load and repair `<dir>/<safe name>.oxpub`.
///
/// Parses the full document snapshot and runs [`PublisherDocument::repair_loaded_document`] so
/// older/legacy snapshots and repairable anomalies are normalized exactly like project open.
/// Missing/unreadable/corrupt/oversized files and unrecoverable repair failures return `Err`.
pub fn load_template_in_dir(dir: &Path, name: &str) -> Result<PublisherDocument, String> {
    let safe_name = sanitize_library_name(name).ok_or_else(|| invalid_name_error("template"))?;
    read_template_file(dir, &safe_name)
}

/// List valid custom templates in the default templates directory. See [`list_templates_in_dir`].
pub fn list_templates() -> Vec<TemplateEntry> {
    list_templates_in_dir(&templates_dir())
}

/// List valid templates in `dir`, sorted case-insensitively by name. Corrupt/unparseable files,
/// files that cannot be repaired, directories, symlinks and non-canonical names are skipped; a
/// missing directory yields an empty list. `page_count` is measured after repair.
pub fn list_templates_in_dir(dir: &Path) -> Vec<TemplateEntry> {
    let mut entries = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return entries;
    };
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Some(file_name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some(stem) = strip_suffix(&file_name, TEMPLATE_SUFFIX) else {
            continue;
        };
        if canonical_library_stem(&stem).is_none() {
            continue;
        }
        if let Ok(doc) = read_template_file(dir, &stem) {
            entries.push(TemplateEntry {
                name: stem,
                page_count: doc.pages.len(),
            });
        }
    }
    entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone()));
    entries
}

/// Delete a custom template from the default templates directory. See [`delete_template_in_dir`].
pub fn delete_template(name: &str) -> Result<(), String> {
    delete_template_in_dir(&templates_dir(), name)
}

/// Delete `<dir>/<safe name>.oxpub`. Missing files and non-regular files return `Err`.
pub fn delete_template_in_dir(dir: &Path, name: &str) -> Result<(), String> {
    let safe_name = sanitize_library_name(name).ok_or_else(|| invalid_name_error("template"))?;
    let target = template_path(dir, &safe_name);
    if !is_direct_child(dir, &target) {
        return Err("Refusing to delete a template outside its library directory.".to_string());
    }
    delete_library_file(&target, "Template", &safe_name)
}

// ============================================================================
// Tests (injectable temp directories only; no APPDATA/env mutation)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocumentPage, ElementPayload, PageFormat, TextStyle, VerticalAlign};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "oxide_library_test_{}_{}_{}",
            tag,
            std::process::id(),
            nonce
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn text_elem(id: ElementId, name: &str, x: f32, y: f32) -> LayoutElement {
        LayoutElement {
            id,
            name: name.to_string(),
            x,
            y,
            width: 120.0,
            height: 40.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: format!("Text for {}", id),
                style: TextStyle::default(),
                columns: 1,
                column_gutter_pt: 12.0,
                padding_pt: [4.0; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn two_page_doc(title: &str) -> PublisherDocument {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.title = title.to_string();
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc
    }

    #[test]
    fn sanitize_library_name_trims_and_rejects_unsafe_input() {
        assert_eq!(
            sanitize_library_name("  Report Header  "),
            Some("Report Header".to_string())
        );
        assert_eq!(
            sanitize_library_name("Café 菜单"),
            Some("Café 菜单".to_string())
        );
        assert_eq!(sanitize_library_name("Name..."), Some("Name".to_string()));
        assert_eq!(sanitize_library_name("Name . "), Some("Name".to_string()));
        for bad in [
            "",
            "   ",
            ".",
            "..",
            "...",
            "a/b",
            "a\\b",
            "../evil",
            "..\\evil",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "a\nb",
            "a\tb",
            "a\0b",
            "bad\u{7f}name",
        ] {
            assert!(
                sanitize_library_name(bad).is_none(),
                "expected {:?} to be rejected",
                bad
            );
        }
        let long = "x".repeat(200);
        let safe = sanitize_library_name(&long).expect("long name truncates");
        assert_eq!(safe.chars().count(), MAX_LIBRARY_NAME_CHARS);
        assert_eq!(safe, "x".repeat(MAX_LIBRARY_NAME_CHARS));
    }

    #[test]
    fn sanitize_library_name_makes_windows_reserved_names_safe() {
        assert_eq!(sanitize_library_name("CON"), Some("_CON".to_string()));
        assert_eq!(
            sanitize_library_name("con.txt"),
            Some("_con.txt".to_string())
        );
        assert_eq!(sanitize_library_name("COM1"), Some("_COM1".to_string()));
        assert_eq!(sanitize_library_name("LPT9"), Some("_LPT9".to_string()));
        assert_eq!(
            sanitize_library_name("CONSOLE"),
            Some("CONSOLE".to_string())
        );
        // A 64-char reserved-looking name is shortened before the prefix so the result stays <= 64.
        let long_reserved = format!("CON.{}", "x".repeat(80));
        let safe = sanitize_library_name(&long_reserved).unwrap();
        assert!(safe.starts_with("_CON"));
        assert!(safe.chars().count() <= MAX_LIBRARY_NAME_CHARS);
    }

    #[test]
    fn snippet_roundtrip_normalizes_coordinates_filters_groups_and_lists() {
        let dir = temp_test_dir("snippet_roundtrip");
        let elements = vec![
            text_elem(2, "Second", -20.0, -10.0),
            text_elem(1, "First", 10.0, 5.0),
        ];
        let groups = vec![(1, 7), (2, 7), (99, 3)];
        let actual = save_snippet_in_dir(&dir, "  Header  ", &elements, &groups).unwrap();
        assert_eq!(actual, "Header");
        let path = dir.join("Header.snippet.json");
        assert!(path.is_file(), "expected {}", path.display());
        // No temporary files are left behind by the atomic write.
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["Header.snippet.json".to_string()]);

        // On-disk envelope carries version/name/elements/groups; coordinates are min-normalized.
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], serde_json::json!(SNIPPET_FORMAT_VERSION));
        assert_eq!(value["name"], serde_json::json!("Header"));
        assert_eq!(value["elements"].as_array().unwrap().len(), 2);
        assert_eq!(value["groups"], serde_json::json!([[1, 7], [2, 7]]));

        let list = list_snippets_in_dir(&dir);
        assert_eq!(
            list,
            vec![SnippetEntry {
                name: "Header".to_string(),
                element_count: 2,
            }]
        );

        let loaded = load_snippet_in_dir(&dir, " Header ").unwrap();
        assert_eq!(loaded.name, "Header");
        assert_eq!(loaded.elements.len(), 2);
        // Input order is preserved; min x/y is zero and relative offsets are unchanged.
        assert_eq!(loaded.elements[0].id, 2);
        assert_eq!(loaded.elements[1].id, 1);
        assert_eq!(loaded.elements[0].x, 0.0);
        assert_eq!(loaded.elements[0].y, 0.0);
        assert_eq!(loaded.elements[1].x, 30.0);
        assert_eq!(loaded.elements[1].y, 15.0);
        assert_eq!(loaded.elements[1].name, "First");
        assert_eq!(loaded.groups, vec![(1, 7), (2, 7)]);

        delete_snippet_in_dir(&dir, "Header").unwrap();
        assert!(list_snippets_in_dir(&dir).is_empty());
        assert!(load_snippet_in_dir(&dir, "Header").is_err());
        assert!(delete_snippet_in_dir(&dir, "Header").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snippet_save_rejects_empty_oversized_and_nonfinite_selections() {
        let dir = temp_test_dir("snippet_limits");
        let one = vec![text_elem(1, "One", 0.0, 0.0)];

        assert!(save_snippet_in_dir(&dir, "Empty", &[], &[]).is_err());
        assert!(!dir.join("Empty.snippet.json").exists());

        let mut nan = one.clone();
        nan[0].x = f32::NAN;
        assert!(save_snippet_in_dir(&dir, "NaN", &nan, &[]).is_err());
        assert!(!dir.join("NaN.snippet.json").exists());

        let too_many: Vec<LayoutElement> = (1..=501)
            .map(|id| text_elem(id, &format!("E{}", id), 0.0, 0.0))
            .collect();
        let err = save_snippet_in_dir(&dir, "TooMany", &too_many, &[]).unwrap_err();
        assert!(err.contains("501") && err.contains("500"), "{}", err);
        assert!(!dir.join("TooMany.snippet.json").exists());

        // Exactly the cap is accepted.
        let at_cap: Vec<LayoutElement> = (1..=500)
            .map(|id| text_elem(id, &format!("E{}", id), 0.0, 0.0))
            .collect();
        assert!(save_snippet_in_dir(&dir, "AtCap", &at_cap, &[]).is_ok());
        assert_eq!(list_snippets_in_dir(&dir)[0].element_count, 500);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snippet_load_accepts_bare_and_enveloped_json_and_filters_groups() {
        let dir = temp_test_dir("snippet_compat");
        // A bare Snippet (no version) must load as version 1.
        let bare = Snippet {
            name: "Bare".to_string(),
            elements: vec![text_elem(9, "Bare element", 5.0, 6.0)],
            groups: vec![(9, 3), (123, 4)],
        };
        std::fs::write(
            dir.join("Bare.snippet.json"),
            serde_json::to_string(&bare).unwrap(),
        )
        .unwrap();
        let loaded = load_snippet_in_dir(&dir, "Bare").unwrap();
        assert_eq!(loaded.name, "Bare");
        assert_eq!(loaded.elements[0].id, 9);
        assert_eq!(loaded.groups, vec![(9, 3)]);

        // An explicit envelope with a future version is rejected.
        let v2 = serde_json::json!({
            "version": 2,
            "name": "Future",
            "elements": [text_elem(1, "Future", 0.0, 0.0)],
            "groups": []
        });
        std::fs::write(
            dir.join("Future.snippet.json"),
            serde_json::to_string(&v2).unwrap(),
        )
        .unwrap();
        let err = load_snippet_in_dir(&dir, "Future").unwrap_err();
        assert!(err.contains("version"), "{}", err);

        // An empty selection in the file is corrupt.
        let empty =
            serde_json::json!({"version": 1, "name": "EmptyFile", "elements": [], "groups": []});
        std::fs::write(
            dir.join("EmptyFile.snippet.json"),
            serde_json::to_string(&empty).unwrap(),
        )
        .unwrap();
        assert!(load_snippet_in_dir(&dir, "EmptyFile").is_err());

        // Corrupt JSON and a non-file entry are rejected, not panicked on.
        std::fs::write(dir.join("Broken.snippet.json"), "{not json").unwrap();
        assert!(load_snippet_in_dir(&dir, "Broken").is_err());
        std::fs::create_dir(dir.join("Folder.snippet.json")).unwrap();
        assert!(load_snippet_in_dir(&dir, "Folder").is_err());

        let names: Vec<String> = list_snippets_in_dir(&dir)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, vec!["Bare".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snippet_list_skips_corrupt_entries_and_sorts_case_insensitively() {
        let dir = temp_test_dir("snippet_list");
        let doc_elem = |id: ElementId, x: f32| {
            let mut e = text_elem(id, "Listed", x, 0.0);
            e.id = id;
            e
        };
        for name in ["Zeta", "alpha", "Beta"] {
            save_snippet_in_dir(&dir, name, &[doc_elem(1, 0.0)], &[]).unwrap();
        }
        std::fs::write(dir.join("Broken.snippet.json"), "garbage").unwrap();
        std::fs::write(
            dir.join("Empty.snippet.json"),
            r#"{"version":1,"name":"Empty","elements":[],"groups":[]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("Notes.txt"), "not a snippet").unwrap();
        std::fs::write(dir.join("Other.tmp"), "not a snippet").unwrap();
        // A directory whose name ends with the suffix is not a regular file.
        std::fs::create_dir(dir.join("Folder.snippet.json")).unwrap();

        let names: Vec<String> = list_snippets_in_dir(&dir)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(
            names,
            vec!["alpha".to_string(), "Beta".to_string(), "Zeta".to_string()]
        );
        assert!(list_snippets_in_dir(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snippet_names_cannot_escape_the_library_directory() {
        let dir = temp_test_dir("snippet_traversal");
        let parent = dir.parent().unwrap().to_path_buf();
        let outside = parent.join("escapee.snippet.json");
        let _ = std::fs::remove_file(&outside);
        let elements = vec![text_elem(1, "Safe", 0.0, 0.0)];
        for bad in [
            "../escapee",
            "..\\escapee",
            "sub/escapee",
            "sub\\escapee",
            "/tmp/escapee",
            "C:\\escapee",
        ] {
            assert!(
                save_snippet_in_dir(&dir, bad, &elements, &[]).is_err(),
                "{:?}",
                bad
            );
            assert!(load_snippet_in_dir(&dir, bad).is_err(), "{:?}", bad);
            assert!(delete_snippet_in_dir(&dir, bad).is_err(), "{:?}", bad);
            assert!(
                save_template_in_dir(&dir, bad, &two_page_doc("Escape")).is_err(),
                "{:?}",
                bad
            );
            assert!(load_template_in_dir(&dir, bad).is_err(), "{:?}", bad);
            assert!(delete_template_in_dir(&dir, bad).is_err(), "{:?}", bad);
        }
        assert!(!outside.exists());
        assert!(!parent.join("escapee.oxpub").exists());

        // Reserved names are sanitized and stay inside the library directory.
        let actual = save_snippet_in_dir(&dir, "CON", &elements, &[]).unwrap();
        assert_eq!(actual, "_CON");
        assert!(dir.join("_CON.snippet.json").is_file());
        assert!(load_snippet_in_dir(&dir, "CON").is_ok());
        delete_snippet_in_dir(&dir, "CON").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn template_roundtrip_repairs_lists_and_deletes() {
        let dir = temp_test_dir("template_roundtrip");
        let mut doc = two_page_doc("Custom Base");
        doc.pages[0].label = "Cover".to_string();

        let actual = save_template_in_dir(&dir, "  Brochure Base  ", &doc).unwrap();
        assert_eq!(actual, "Brochure Base");
        let path = dir.join("Brochure Base.oxpub");
        assert!(path.is_file());
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["Brochure Base.oxpub".to_string()]);

        assert_eq!(
            list_templates_in_dir(&dir),
            vec![TemplateEntry {
                name: "Brochure Base".to_string(),
                page_count: 2,
            }]
        );

        let loaded = load_template_in_dir(&dir, " Brochure Base ").unwrap();
        assert_eq!(loaded.title, "Custom Base");
        assert_eq!(loaded.pages.len(), 2);
        assert_eq!(loaded.pages[0].label, "Cover");
        assert_eq!(loaded.pages[1].label, "Page 2");

        // Overwrite in place: one file remains and the new document content wins.
        let mut replacement = two_page_doc("Replacement");
        replacement
            .pages
            .push(DocumentPage::new(3, "Page 3".to_string()));
        assert_eq!(
            save_template_in_dir(&dir, "Brochure Base", &replacement).unwrap(),
            "Brochure Base"
        );
        let loaded = load_template_in_dir(&dir, "Brochure Base").unwrap();
        assert_eq!(loaded.title, "Replacement");
        assert_eq!(loaded.pages.len(), 3);
        assert_eq!(list_templates_in_dir(&dir)[0].page_count, 3);

        delete_template_in_dir(&dir, "Brochure Base").unwrap();
        assert!(list_templates_in_dir(&dir).is_empty());
        assert!(load_template_in_dir(&dir, "Brochure Base").is_err());
        assert!(delete_template_in_dir(&dir, "Brochure Base").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn template_load_repairs_map_key_mismatch_and_lists_valid_entries_only() {
        let dir = temp_test_dir("template_repair");
        // Write a repairable snapshot directly: the element map key (99) disagrees with elem.id (5).
        let mut messy = two_page_doc("Messy");
        let mut elem = text_elem(5, "Mismatch", 20.0, 30.0);
        elem.id = 5;
        messy.pages[0].elements.insert(99, elem);
        messy.next_element_id = 1;
        std::fs::write(
            dir.join("Repairable.oxpub"),
            serde_json::to_string_pretty(&messy).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.join("Broken.oxpub"), "{not json").unwrap();
        std::fs::write(dir.join("Wrong.txt"), "not a template").unwrap();

        let loaded = load_template_in_dir(&dir, "Repairable").unwrap();
        assert_eq!(loaded.pages[0].elements.len(), 1);
        // repair_loaded_document treats the map key as the canonical ID: the element's id becomes
        // the key (99), and next_element_id is fixed to stay above the real maximum.
        assert_eq!(loaded.pages[0].elements[&99].id, 99);
        assert!(loaded.next_element_id > 99);

        let entries = list_templates_in_dir(&dir);
        assert_eq!(
            entries,
            vec![TemplateEntry {
                name: "Repairable".to_string(),
                page_count: 2,
            }]
        );
        assert!(load_template_in_dir(&dir, "Broken").is_err());
        assert!(list_templates_in_dir(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn template_list_sorts_case_insensitively_and_skips_invalid_files() {
        let dir = temp_test_dir("template_list");
        for name in ["Zeta", "alpha", "Beta"] {
            save_template_in_dir(&dir, name, &two_page_doc(name)).unwrap();
        }
        std::fs::write(dir.join("Broken.oxpub"), "garbage").unwrap();
        std::fs::create_dir(dir.join("Folder.oxpub")).unwrap();
        let names: Vec<String> = list_templates_in_dir(&dir)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(
            names,
            vec!["alpha".to_string(), "Beta".to_string(), "Zeta".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snippet_and_template_writes_fail_cleanly_when_the_library_root_is_a_file() {
        let dir = temp_test_dir("root_file");
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "I am a file, not a directory").unwrap();
        let elements = vec![text_elem(1, "One", 0.0, 0.0)];
        assert!(save_snippet_in_dir(&blocker, "Test", &elements, &[]).is_err());
        assert!(save_template_in_dir(&blocker, "Test", &two_page_doc("Test")).is_err());
        // A failed save leaves no stray file beside the blocker.
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["blocked".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
