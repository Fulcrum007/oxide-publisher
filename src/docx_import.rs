//! DOCX → editable [`PublisherDocument`] importer.
//!
//! The importer reads the OOXML WordprocessingML parts of a `.docx` ZIP container
//! (`word/document.xml`, styles, numbering, relationships, media, headers/footers,
//! footnotes/endnotes and the optional theme) with `quick-xml` + `zip` and maps them onto the
//! Publisher model:
//!
//! * paragraphs become standalone text frames (one frame per paragraph, wrapped by the shared
//!   [`crate::text_layout`] engine; a paragraph interrupted by an inline image or a page/column
//!   break is split into consecutive frames),
//! * tables become [`ElementPayload::Table`] elements with `merged_cells` (gridSpan/vMerge),
//!   column/row tracks, per-cell fills and cell-level character formatting,
//! * inline and anchored pictures become [`ElementPayload::PictureFrame`] elements, with the
//!   embedded media extracted to disk,
//! * Word paragraph/character styles are registered as [`DocumentTextStyle`] /
//!   [`DocumentCharacterStyle`] entries where the model can represent them,
//! * simple headers/footers become master-page text frames.
//!
//! ## Fidelity
//!
//! This is a practical, not pixel-perfect, importer. Preserved: reading order, page size,
//! margins/orientation, page/section/column breaks, paragraph alignment, spacing before/after,
//! left/right and first-line/hanging indents, line spacing (approximated as a line-height
//! factor), paragraph style chains and docDefaults, explicit/inherited run bold/italic/
//! underline/strikethrough/font/size/colour, hyperlink text, tabs (expanded to spaces), soft
//! line breaks, tables with gridSpan/vMerge, shading, cell margins/borders (approximated), row
//! heights, row-level table pagination with repeated leading `tblHeader` rows, inline and anchored
//! images, list markers, simple header/footer text, readable text
//! from text boxes, equations, SmartArt, footnotes/endnotes, anchored-image text wrap (mode, side
//! and distances, with tight/through contours approximated by the picture bounds), and top-level
//! PAGE/NUMPAGES fields in body paragraphs and headers/footers.
//!
//! Approximated or unsupported (each reported through [`DocxImportResult::warnings`]): tab stops,
//! superscript/subscript/caps (text kept as-is), exact tight/through wrap contours and wrap
//! polygons, draw-order/z-order of anchored pictures (and behind-text stacking), column/section-
//! specific page setups (one page size/margin/column layout is used for the whole document),
//! first-page/even-page headers and footers, tables inside headers/footers, images inside table
//! cells or headers/footers, nested tables (flattened), rich inline formatting inside table cells
//! (collapsed to a cell style), charts (skipped), shapes without text (skipped), OLE objects,
//! external/linked media, and uncommon image formats (EMF/WMF/SVG).
//! SECTIONPAGES and other non-PAGE/NUMPAGES fields keep their cached result.
//!
//! Style "artistic/auto-size" text is intentionally left at [`TextAutoSize::Fixed`]; paragraph
//! heights are computed by [`paragraph_frame_height`] so the lead can switch paragraph frames to
//! `TextAutoSize::FitHeight` later without touching the rest of this module.
//!
//! Word paragraph spacing is preserved as vertical gaps between the imported one-paragraph text
//! frames (placement `y` offsets in the flow), exactly as before native paragraph spacing existed.
//! The importer deliberately leaves [`TextStyle::space_before_pt`] and
//! [`TextStyle::space_after_pt`] at `0` for every captured paragraph style and frame style, so
//! the spacing is never applied a second time inside a frame (no double spacing). Word `spacing`
//! values captured into named styles therefore stay at 0; mapping them into the new style fields
//! would duplicate the frame offsets. This mirrors the existing first-line-indent geometry mapping
//! rather than setting a second spacing mechanism.

use crate::model::*;
use crate::table_ops::{
    normalize_cell_formats, normalize_merges, MergedCell, TableCellAlign, TableCellFormat,
    TableCellFormatEntry, TableFragmentData, TableSplitWarning,
};
use crate::text_layout::{layout_text, ApproxTextMeasurer, TextLayoutInput};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

// ============================================================================
// Public API
// ============================================================================

/// Options controlling a DOCX import.
#[derive(Clone, Debug)]
pub struct DocxImportOptions {
    /// Base name used for the document title (`<base>.oxpub`) and the default asset folder.
    /// When `None`, [`import_docx`] uses the source file stem and [`import_docx_bytes`] uses
    /// `"Imported Word Document"`.
    pub base_name: Option<String>,
    /// Folder into which embedded media is extracted. When `None`, a fresh folder under the
    /// application data directory (`imported_docx_assets/<stem>_<timestamp>`) is used.
    pub extract_assets_dir: Option<PathBuf>,
    /// Upper bound on pages created by the import. Content that would need another page is
    /// skipped with a warning. Default: 500.
    pub max_pages: usize,
}

impl Default for DocxImportOptions {
    fn default() -> Self {
        Self {
            base_name: None,
            extract_assets_dir: None,
            max_pages: DEFAULT_MAX_PAGES,
        }
    }
}

/// Result of a successful DOCX import.
#[derive(Clone, Debug)]
pub struct DocxImportResult {
    pub document: PublisherDocument,
    /// Human-readable notes about content that was approximated, flattened or skipped.
    pub warnings: Vec<String>,
    /// On-disk paths of the media files written during the import (one per unique asset).
    pub asset_paths: Vec<PathBuf>,
}

/// Import a `.docx` file from disk.
///
/// The file is read into memory and handed to [`import_docx_bytes`]; when `options.base_name`
/// is not set the file stem is used as the base name.
pub fn import_docx(path: &Path, options: &DocxImportOptions) -> Result<DocxImportResult, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Could not open Word document '{}': {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("'{}' is not a regular DOCX file.", path.display()));
    }
    if meta.len() > MAX_DOCX_BYTES {
        return Err(format!(
            "'{}' is larger than the {:.0} MB DOCX import limit.",
            path.display(),
            MAX_DOCX_BYTES as f64 / (1024.0 * 1024.0)
        ));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Could not read Word document '{}': {e}", path.display()))?;
    let mut opts = options.clone();
    if opts
        .base_name
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        opts.base_name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
            .map(str::to_string);
    }
    import_docx_bytes(&bytes, &opts)
}

/// Import a `.docx` archive already loaded into memory.
///
/// Returns `Err` for unreadable/truncated ZIP containers, a missing/malformed
/// `word/document.xml`, or an internal consistency failure. Missing optional parts (styles,
/// numbering, theme, relationships, notes, headers/footers) and unsupported content degrade to
/// warnings rather than errors.
pub fn import_docx_bytes(
    bytes: &[u8],
    options: &DocxImportOptions,
) -> Result<DocxImportResult, String> {
    if bytes.is_empty() {
        return Err("The DOCX data is empty.".to_string());
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Not a valid DOCX (ZIP) container: {e}"))?;
    if archive.is_empty() {
        return Err("The DOCX archive contains no parts.".to_string());
    }

    let document_bytes = read_zip_part(&mut archive, "word/document.xml", MAX_XML_PART_BYTES)
        .map_err(|e| format!("Could not read word/document.xml: {e}"))?
        .ok_or_else(|| "The DOCX archive does not contain word/document.xml.".to_string())?;
    let document_dom = build_xml_dom(&document_bytes, MAX_XML_NODES)
        .map_err(|e| format!("word/document.xml is malformed: {e}"))?;
    let body = document_dom
        .child("body")
        .ok_or_else(|| "word/document.xml has no <w:body> element.".to_string())?;

    let mut warnings = Warnings::default();

    // --- Optional parts -----------------------------------------------------
    let theme = read_optional_xml(
        &mut archive,
        "word/theme/theme1.xml",
        &mut warnings,
        "theme",
    )
    .map(|dom| parse_theme_fonts(&dom))
    .unwrap_or_default();
    let styles = match read_optional_xml(&mut archive, "word/styles.xml", &mut warnings, "styles") {
        Some(dom) => parse_stylesheet(&dom, &theme),
        None => {
            warnings.add(
                "word/styles.xml is missing; Word's built-in default formatting was used where available.",
            );
            Stylesheet::with_theme(&theme)
        }
    };
    let numbering = match read_optional_xml(
        &mut archive,
        "word/numbering.xml",
        &mut warnings,
        "numbering",
    ) {
        Some(dom) => parse_numbering(&dom, &theme),
        None => Numbering::default(),
    };
    let rels = match read_optional_xml(
        &mut archive,
        "word/_rels/document.xml.rels",
        &mut warnings,
        "document relationships",
    ) {
        Some(dom) => parse_rels(&dom),
        None => Rels::default(),
    };
    let footnotes = read_optional_xml(
        &mut archive,
        "word/footnotes.xml",
        &mut warnings,
        "footnotes",
    )
    .map(|dom| parse_notes(&dom, "footnote"))
    .unwrap_or_default();
    let endnotes = read_optional_xml(&mut archive, "word/endnotes.xml", &mut warnings, "endnotes")
        .map(|dom| parse_notes(&dom, "endnote"))
        .unwrap_or_default();
    let author = read_optional_xml(
        &mut archive,
        "docProps/core.xml",
        &mut warnings,
        "document properties",
    )
    .and_then(|dom| find_descendant(&dom, "creator").map(|node| node.text.trim().to_string()))
    .filter(|name| !name.is_empty());

    // --- Body blocks and section setup -------------------------------------
    let mut blocks: Vec<&XmlNode> = Vec::new();
    flatten_body_blocks(body, &mut blocks, &mut warnings);
    let body_section = body.child("sectPr");
    let mut paragraph_sections: Vec<&XmlNode> = Vec::new();
    for block in &blocks {
        if block.name == "p" {
            if let Some(sect) = block.child("pPr").and_then(|ppr| ppr.child("sectPr")) {
                paragraph_sections.push(sect);
            }
        }
    }
    let canonical_section = body_section.or_else(|| paragraph_sections.last().copied());
    let setup = canonical_section
        .map(parse_page_setup)
        .unwrap_or_else(PageSetup::default);
    let mut all_sections: Vec<&XmlNode> = paragraph_sections.clone();
    if let Some(sect) = body_section {
        all_sections.push(sect);
    }
    if all_sections.len() > 1
        && all_sections
            .iter()
            .any(|sect| !parse_page_setup(sect).same_layout(&setup))
    {
        warnings.add(
            "This document has multiple sections with different page setup or headers; the final section's page size, margins, columns and default header/footer were applied to the whole document.",
        );
    }
    if let Some(raw_format) = setup
        .page_number_format_raw
        .as_deref()
        .filter(|raw| !raw.eq_ignore_ascii_case("decimal"))
    {
        if setup.page_number_format.is_none()
            || setup.page_number_format == Some(PageNumberFormat::Decimal)
        {
            warnings.add(format!(
                "Word page-number format '{raw_format}' is not representable; decimal page numbering was used."
            ));
        }
    }

    // --- Base name, assets folder, document ---------------------------------
    let base_source = options
        .base_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("Imported Word Document");
    let base_stem = base_stem(base_source);
    let title = format!("{base_stem}.oxpub");
    let format = setup.page_format();
    let mut doc = PublisherDocument::create_blank_document(format);
    doc.title = title;
    doc.margins = setup.margins;
    doc.author = author;
    doc.page_numbering = PageNumberingSettings {
        format: setup
            .page_number_format
            .unwrap_or(PageNumberFormat::Decimal),
        start_number: setup
            .page_start
            .unwrap_or(1)
            .clamp(1, MAX_PAGE_START_NUMBER),
        show_on_first_page: true,
    };
    let assets_dir = options
        .extract_assets_dir
        .clone()
        .unwrap_or_else(|| default_assets_dir(&base_stem));
    let flow = FlowState::from_setup(&setup, format);
    // Keep the stored margins consistent with the effective content box used for flow (huge
    // Word margins can exceed the page; those were scaled when the flow was created).
    let mut effective_margins = setup.margins;
    effective_margins.inside_left = flow.content_left;
    effective_margins.outside_right =
        (flow.page_w - flow.content_left - flow.content_width).max(0.0);
    effective_margins.top = flow.top;
    effective_margins.bottom = (flow.page_h - flow.bottom).max(0.0);
    doc.margins = effective_margins;
    let max_pages = options.max_pages.clamp(1, MAX_DOCUMENT_PAGES);
    let mut importer = Importer::new(
        archive, styles, numbering, rels, doc, flow, assets_dir, max_pages, warnings, footnotes,
        endnotes,
    );

    importer.import_master_content(&setup);
    importer.import_blocks(&blocks);
    importer.append_note_sections();
    importer.finish()
}

// ============================================================================
// Constants
// ============================================================================

const DEFAULT_MAX_PAGES: usize = 500;
const MAX_WARNINGS: usize = 200;
const MAX_XML_NODES: usize = 2_000_000;
const MAX_XML_DEPTH: usize = 256;
const MAX_XML_PART_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MEDIA_PART_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DOCX_BYTES: u64 = 1024 * 1024 * 1024;
/// Hard cap on layout elements created from body content (pages x paragraphs/tables/images).
const MAX_IMPORT_ELEMENTS: usize = 25_000;
const EMU_PER_POINT: f32 = 12700.0;
const TWIPS_PER_POINT: f32 = 20.0;
const DEFAULT_LINE_HEIGHT_FACTOR: f32 = 1.2;
const DEFAULT_PAGE_WIDTH_PT: f32 = 612.0;
const DEFAULT_PAGE_HEIGHT_PT: f32 = 792.0;
const DEFAULT_MARGIN_PT: f32 = 72.0;
const MIN_CONTENT_PT: f32 = 36.0;
const INLINE_IMAGE_GAP_PT: f32 = 4.0;
const MAX_TEXT_BOX_DEPTH: usize = 12;
const DEFAULT_TABLE_FONT_SIZE_PT: f32 = 11.0;
/// Word first-line/hanging values below this (in points) are treated as "no indent".
const FIRST_LINE_INDENT_EPSILON_PT: f32 = 0.01;

// ============================================================================
// Warning collection
// ============================================================================

#[derive(Default)]
struct Warnings {
    items: Vec<String>,
    seen: HashSet<String>,
    overflow: bool,
}

impl Warnings {
    fn add(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.seen.insert(message.clone()) {
            return;
        }
        if self.items.len() < MAX_WARNINGS {
            self.items.push(message);
        } else {
            self.overflow = true;
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.overflow {
            self.items.push(format!(
                "Additional warnings were suppressed (only the first {MAX_WARNINGS} unique warnings are shown)."
            ));
        }
        self.items
    }
}

// ============================================================================
// Minimal XML DOM built on quick-xml
// ============================================================================

#[derive(Clone, Debug, Default)]
struct XmlNode {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<XmlNode>,
    text: String,
}

impl XmlNode {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn child(&self, name: &str) -> Option<&XmlNode> {
        expand_children(self)
            .into_iter()
            .find(|child| child.name == name)
    }
}

/// Children of `node`, transparently choosing the active branch of `mc:AlternateContent`.
fn expand_children(node: &XmlNode) -> Vec<&XmlNode> {
    let mut out = Vec::with_capacity(node.children.len());
    for child in &node.children {
        if child.name == "AlternateContent" {
            let branch = child
                .children
                .iter()
                .find(|c| c.name == "Choice")
                .or_else(|| child.children.iter().find(|c| c.name == "Fallback"));
            if let Some(branch) = branch {
                out.extend(branch.children.iter());
            }
            continue;
        }
        out.push(child);
    }
    out
}

fn find_descendant<'a>(node: &'a XmlNode, name: &str) -> Option<&'a XmlNode> {
    for child in expand_children(node) {
        if child.name == name {
            return Some(child);
        }
        if let Some(found) = find_descendant(child, name) {
            return Some(found);
        }
    }
    None
}

fn collect_descendants<'a>(node: &'a XmlNode, name: &str, out: &mut Vec<&'a XmlNode>) {
    for child in expand_children(node) {
        if child.name == name {
            out.push(child);
        }
        collect_descendants(child, name, out);
    }
}

/// Collect top-level text-box contents under `node` without descending into a text box that was
/// already collected (nested text boxes are handled when their parent box's content is processed,
/// which avoids importing the same inner text twice).
fn collect_textbox_roots<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    for child in expand_children(node) {
        if child.name == "txbxContent" {
            out.push(child);
        } else {
            collect_textbox_roots(child, out);
        }
    }
}

fn decode_xml_bytes(bytes: &[u8]) -> Result<String, String> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest)
            .map(str::to_string)
            .map_err(|e| format!("invalid UTF-8: {e}"));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, false);
    }
    std::str::from_utf8(bytes)
        .map(str::to_string)
        .map_err(|e| format!("XML is not valid UTF-8: {e}"))
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, String> {
    if !bytes.len().is_multiple_of(2) {
        return Err("truncated UTF-16 XML data".to_string());
    }
    let units = bytes.as_chunks::<2>().0.iter().map(|pair| {
        if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        }
    });
    let mut out = String::new();
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok(ch) => out.push(ch),
            Err(_) => return Err("invalid UTF-16 surrogate in XML data".to_string()),
        }
    }
    Ok(out)
}

fn resolve_xml_entity(name: &str) -> String {
    match name {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        _ => {
            if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                if let Ok(value) = u32::from_str_radix(hex, 16) {
                    if let Some(ch) = char::from_u32(value) {
                        return ch.to_string();
                    }
                }
            } else if let Some(dec) = name.strip_prefix('#') {
                if let Ok(value) = dec.parse::<u32>() {
                    if let Some(ch) = char::from_u32(value) {
                        return ch.to_string();
                    }
                }
            }
            format!("&{name};")
        }
    }
}

fn xml_node_from_start(start: &BytesStart<'_>) -> XmlNode {
    let name = String::from_utf8_lossy(start.local_name().as_ref()).into_owned();
    let mut attrs = Vec::new();
    let mut attributes = start.attributes();
    attributes.with_checks(false);
    for attr in attributes {
        let Ok(attr) = attr else { continue };
        let key = String::from_utf8_lossy(attr.key.local_name().as_ref()).into_owned();
        let value = match attr.normalized_value(XmlVersion::Implicit1_0) {
            Ok(value) => value.into_owned(),
            Err(_) => String::from_utf8_lossy(&attr.value).into_owned(),
        };
        attrs.push((key, value));
    }
    XmlNode {
        name,
        attrs,
        children: Vec::new(),
        text: String::new(),
    }
}

fn attach_xml_node(
    stack: &mut [XmlNode],
    root: &mut Option<XmlNode>,
    node: XmlNode,
) -> Result<(), String> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
        Ok(())
    } else if root.is_none() {
        *root = Some(node);
        Ok(())
    } else {
        Err("multiple root elements".to_string())
    }
}

/// Parse an XML text part into a small owned DOM (local element names, unescaped attribute
/// values and leaf text). Enforces a node-count and nesting-depth cap so a hostile part cannot
/// exhaust memory or stack.
fn build_xml_dom(bytes: &[u8], max_nodes: usize) -> Result<XmlNode, String> {
    let text = decode_xml_bytes(bytes)?;
    let mut reader = Reader::from_str(&text);
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let mut nodes = 0usize;
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("XML parse error: {e}"))?;
        match event {
            Event::Start(start) => {
                if stack.len() >= MAX_XML_DEPTH {
                    return Err("XML nesting is too deep".to_string());
                }
                nodes += 1;
                if nodes > max_nodes {
                    return Err("XML part contains too many elements".to_string());
                }
                stack.push(xml_node_from_start(&start));
            }
            Event::Empty(start) => {
                nodes += 1;
                if nodes > max_nodes {
                    return Err("XML part contains too many elements".to_string());
                }
                let node = xml_node_from_start(&start);
                attach_xml_node(&mut stack, &mut root, node)?;
            }
            Event::End(_) => {
                let node = stack
                    .pop()
                    .ok_or_else(|| "unexpected closing tag".to_string())?;
                attach_xml_node(&mut stack, &mut root, node)?;
            }
            Event::Text(text_event) => {
                let decoded = text_event
                    .xml10_content()
                    .map_err(|e| format!("XML text decode error: {e}"))?;
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&decoded);
                }
            }
            Event::CData(cdata) => {
                let decoded = cdata
                    .xml10_content()
                    .map_err(|e| format!("XML CDATA decode error: {e}"))?;
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&decoded);
                }
            }
            Event::GeneralRef(reference) => {
                let name = reference
                    .decode()
                    .map_err(|e| format!("XML entity decode error: {e}"))?;
                let resolved = resolve_xml_entity(&name);
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&resolved);
                }
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
            Event::Eof => break,
        }
    }
    if !stack.is_empty() {
        return Err("unexpected end of XML data".to_string());
    }
    root.ok_or_else(|| "XML document has no root element".to_string())
}

// ============================================================================
// ZIP part access
// ============================================================================

fn read_zip_part(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, String> {
    let index = match archive.index_for_name(name) {
        Some(index) => Some(index),
        None => {
            let names: Vec<String> = archive
                .file_names()
                .filter_map(|name| name.ok().map(|name| name.into_owned()))
                .collect();
            names
                .iter()
                .position(|candidate| candidate == name)
                .or_else(|| {
                    names.iter().position(|candidate| {
                        candidate.eq_ignore_ascii_case(name) || candidate.replace('\\', "/") == name
                    })
                })
        }
    };
    let Some(index) = index else {
        return Ok(None);
    };
    let file = archive
        .by_index(index)
        .map_err(|e| format!("could not open archive entry '{name}': {e}"))?;
    if file.size() > max_bytes {
        return Err(format!(
            "archive entry '{name}' is larger than the {max_bytes}-byte limit"
        ));
    }
    let mut data = Vec::new();
    let mut limited = file.take(max_bytes.saturating_add(1));
    limited
        .read_to_end(&mut data)
        .map_err(|e| format!("could not decompress archive entry '{name}': {e}"))?;
    if data.len() as u64 > max_bytes {
        return Err(format!(
            "archive entry '{name}' exceeds the {max_bytes}-byte limit"
        ));
    }
    Ok(Some(data))
}

fn read_optional_xml(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    warnings: &mut Warnings,
    label: &str,
) -> Option<XmlNode> {
    match read_zip_part(archive, name, MAX_XML_PART_BYTES) {
        Ok(Some(bytes)) => match build_xml_dom(&bytes, MAX_XML_NODES) {
            Ok(dom) => Some(dom),
            Err(error) => {
                warnings.add(format!(
                    "The {label} part ({name}) is malformed and was ignored: {error}"
                ));
                None
            }
        },
        Ok(None) => None,
        Err(error) => {
            warnings.add(format!(
                "The {label} part ({name}) could not be read and was ignored: {error}"
            ));
            None
        }
    }
}

fn base_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stripped = if lower.ends_with(".oxpub") {
        &trimmed[..trimmed.len() - 6]
    } else if lower.ends_with(".docx") {
        &trimmed[..trimmed.len() - 5]
    } else if lower.ends_with(".doc") {
        &trimmed[..trimmed.len() - 4]
    } else {
        trimmed
    };
    let stripped = stripped.trim();
    if stripped.is_empty() {
        "Imported Word Document".to_string()
    } else {
        stripped.to_string()
    }
}

fn default_assets_dir(base_stem: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    crate::theme::app_data_path("imported_docx_assets").join(format!(
        "{}_{}",
        crate::jobs::sanitize_file_stem(base_stem),
        stamp
    ))
}

// ============================================================================
// WordprocessingML style properties
// ============================================================================

#[derive(Clone, Debug, Default)]
struct ThemeFonts {
    major: Option<String>,
    minor: Option<String>,
}

impl ThemeFonts {
    fn resolve(&self, theme_name: &str) -> Option<String> {
        let lower = theme_name.to_ascii_lowercase();
        if lower.starts_with("major") {
            self.major.clone()
        } else if lower.starts_with("minor") {
            self.minor.clone()
        } else {
            None
        }
    }
}

fn parse_theme_fonts(root: &XmlNode) -> ThemeFonts {
    let mut fonts = ThemeFonts::default();
    let Some(scheme) = find_descendant(root, "fontScheme") else {
        return fonts;
    };
    for child in expand_children(scheme) {
        let slot = match child.name.as_str() {
            "majorFont" => &mut fonts.major,
            "minorFont" => &mut fonts.minor,
            _ => continue,
        };
        if let Some(latin) = child.child("latin") {
            if let Some(typeface) = latin.attr("typeface") {
                let typeface = typeface.trim();
                if !typeface.is_empty() {
                    *slot = Some(typeface.to_string());
                }
            }
        }
    }
    fonts
}

fn parse_f32(raw: &str) -> Option<f32> {
    raw.trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
}

fn parse_twips(raw: &str) -> Option<f32> {
    parse_f32(raw).map(|value| value / TWIPS_PER_POINT)
}

/// Parse a DrawingML wrap distance (EMU) into points, clamped to the model's wrap range.
/// `None` means the attribute was absent or not a finite number; an explicit `0` is kept.
fn parse_emu_attr_pt(node: Option<&XmlNode>, attr: &str) -> Option<f32> {
    let emu = parse_f32(node?.attr(attr)?)?;
    Some((emu / EMU_PER_POINT).clamp(0.0, MAX_TEXT_WRAP_DISTANCE_PT))
}

/// OOXML on/off property: absent `w:val` means true; `0/false/off/none` mean false.
fn parse_toggle(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        None => true,
        Some(value) => !matches!(value.as_str(), "0" | "false" | "off" | "none"),
    }
}

fn parse_hex_color(raw: &str) -> Option<[u8; 4]> {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() != 6 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some([r, g, b, 255])
}

/// A partial set of run properties from `w:rPr` (docDefaults, a style, or direct formatting).
#[derive(Clone, Debug, Default)]
struct RunProps {
    font_family: Option<String>,
    font_size: Option<f32>,
    color: Option<[u8; 4]>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strikethrough: Option<bool>,
    hidden: Option<bool>,
    superscript: Option<bool>,
    caps: Option<bool>,
}

fn merge_run_props(base: &mut RunProps, over: &RunProps) {
    if over.font_family.is_some() {
        base.font_family = over.font_family.clone();
    }
    if over.font_size.is_some() {
        base.font_size = over.font_size;
    }
    if over.color.is_some() {
        base.color = over.color;
    }
    if over.bold.is_some() {
        base.bold = over.bold;
    }
    if over.italic.is_some() {
        base.italic = over.italic;
    }
    if over.underline.is_some() {
        base.underline = over.underline;
    }
    if over.strikethrough.is_some() {
        base.strikethrough = over.strikethrough;
    }
    if over.hidden.is_some() {
        base.hidden = over.hidden;
    }
    if over.superscript.is_some() {
        base.superscript = over.superscript;
    }
    if over.caps.is_some() {
        base.caps = over.caps;
    }
}

fn parse_run_props(node: &XmlNode, theme: &ThemeFonts) -> RunProps {
    let mut props = RunProps::default();
    for child in expand_children(node) {
        match child.name.as_str() {
            "rFonts" => {
                let mut family = None;
                for attr in ["ascii", "hAnsi", "eastAsia", "cs"] {
                    if let Some(value) = child.attr(attr) {
                        let value = value.trim();
                        if !value.is_empty() {
                            family = Some(value.to_string());
                            break;
                        }
                    }
                }
                if family.is_none() {
                    for attr in [
                        "asciiTheme",
                        "hAnsiTheme",
                        "eastAsiaTheme",
                        "cstheme",
                        "csTheme",
                    ] {
                        if let Some(value) = child.attr(attr) {
                            if let Some(resolved) = theme.resolve(value) {
                                family = Some(resolved);
                                break;
                            }
                        }
                    }
                }
                if let Some(family) = family {
                    props.font_family = Some(family);
                }
            }
            "sz" => {
                if let Some(value) = child.attr("val").and_then(parse_f32) {
                    if value > 0.0 {
                        props.font_size = Some((value * 0.5).clamp(1.0, 2_000.0));
                    }
                }
            }
            "szCs" => {
                if props.font_size.is_none() {
                    if let Some(value) = child.attr("val").and_then(parse_f32) {
                        if value > 0.0 {
                            props.font_size = Some((value * 0.5).clamp(1.0, 2_000.0));
                        }
                    }
                }
            }
            "color" => {
                if let Some(value) = child.attr("val") {
                    if !value.trim().eq_ignore_ascii_case("auto") {
                        if let Some(color) = parse_hex_color(value) {
                            props.color = Some(color);
                        }
                    }
                }
            }
            "b" => props.bold = Some(parse_toggle(child.attr("val"))),
            "bCs" => {
                if props.bold.is_none() {
                    props.bold = Some(parse_toggle(child.attr("val")));
                }
            }
            "i" => props.italic = Some(parse_toggle(child.attr("val"))),
            "iCs" => {
                if props.italic.is_none() {
                    props.italic = Some(parse_toggle(child.attr("val")));
                }
            }
            "u" => {
                let underline = !child
                    .attr("val")
                    .is_some_and(|value| value.trim().eq_ignore_ascii_case("none"));
                props.underline = Some(underline);
            }
            "strike" | "dstrike" => {
                props.strikethrough = Some(parse_toggle(child.attr("val")));
            }
            "vanish" => props.hidden = Some(parse_toggle(child.attr("val"))),
            "vertAlign" => {
                let value = child.attr("val").unwrap_or("").trim().to_ascii_lowercase();
                props.superscript = Some(value == "superscript" || value == "subscript");
            }
            "caps" | "smallCaps" if parse_toggle(child.attr("val")) => {
                props.caps = Some(true);
            }
            _ => {}
        }
    }
    props
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LineSpacing {
    /// `w:line` in 240ths of a line (240 = single).
    Multiple(f32),
    /// Fixed line height in points.
    Exact(f32),
    /// Minimum line height in points.
    AtLeast(f32),
}

/// A partial set of paragraph properties from `w:pPr`.
#[derive(Clone, Debug, Default)]
struct ParaProps {
    align: Option<HorizontalAlign>,
    before_pt: Option<f32>,
    after_pt: Option<f32>,
    line: Option<LineSpacing>,
    indent_left_pt: Option<f32>,
    indent_right_pt: Option<f32>,
    /// Positive = first-line indent, negative = hanging indent.
    first_line_pt: Option<f32>,
    page_break_before: Option<bool>,
    num_id: Option<String>,
    num_ilvl: Option<usize>,
    outline_lvl: Option<u8>,
    bidi: Option<bool>,
    tabs: bool,
}

fn merge_para_props(base: &mut ParaProps, over: &ParaProps) {
    if over.align.is_some() {
        base.align = over.align;
    }
    if over.before_pt.is_some() {
        base.before_pt = over.before_pt;
    }
    if over.after_pt.is_some() {
        base.after_pt = over.after_pt;
    }
    if over.line.is_some() {
        base.line = over.line;
    }
    if over.indent_left_pt.is_some() {
        base.indent_left_pt = over.indent_left_pt;
    }
    if over.indent_right_pt.is_some() {
        base.indent_right_pt = over.indent_right_pt;
    }
    if over.first_line_pt.is_some() {
        base.first_line_pt = over.first_line_pt;
    }
    if over.page_break_before.is_some() {
        base.page_break_before = over.page_break_before;
    }
    if over.num_id.is_some() {
        base.num_id = over.num_id.clone();
    }
    if over.num_ilvl.is_some() {
        base.num_ilvl = over.num_ilvl;
    }
    if over.outline_lvl.is_some() {
        base.outline_lvl = over.outline_lvl;
    }
    if over.bidi.is_some() {
        base.bidi = over.bidi;
    }
    base.tabs |= over.tabs;
}

fn parse_para_props(node: &XmlNode) -> ParaProps {
    let mut props = ParaProps::default();
    for child in expand_children(node) {
        match child.name.as_str() {
            "jc" => {
                let value = child
                    .attr("val")
                    .unwrap_or("left")
                    .trim()
                    .to_ascii_lowercase();
                props.align = Some(match value.as_str() {
                    "center" => HorizontalAlign::Center,
                    "right" | "end" => HorizontalAlign::Right,
                    "both" | "distribute" | "thaidistribute" | "lowkashida" | "highkashida" => {
                        HorizontalAlign::Justified
                    }
                    _ => HorizontalAlign::Left,
                });
            }
            "spacing" => {
                if let Some(value) = child.attr("before").and_then(parse_twips) {
                    props.before_pt = Some(value.max(0.0));
                }
                if let Some(value) = child.attr("after").and_then(parse_twips) {
                    props.after_pt = Some(value.max(0.0));
                }
                if let Some(raw_line) = child.attr("line").and_then(parse_f32) {
                    let rule = child
                        .attr("lineRule")
                        .unwrap_or("auto")
                        .trim()
                        .to_ascii_lowercase();
                    if raw_line > 0.0 {
                        props.line = Some(match rule.as_str() {
                            "exact" => LineSpacing::Exact(raw_line / TWIPS_PER_POINT),
                            "atleast" => LineSpacing::AtLeast(raw_line / TWIPS_PER_POINT),
                            _ => LineSpacing::Multiple(raw_line),
                        });
                    }
                }
            }
            "ind" => {
                let left = child.attr("left").or_else(|| child.attr("start"));
                if let Some(value) = left.and_then(parse_twips) {
                    props.indent_left_pt = Some(value.max(0.0));
                }
                let right = child.attr("right").or_else(|| child.attr("end"));
                if let Some(value) = right.and_then(parse_twips) {
                    props.indent_right_pt = Some(value.max(0.0));
                }
                if let Some(value) = child.attr("hanging").and_then(parse_twips) {
                    props.first_line_pt = Some(-value.abs());
                } else if let Some(value) = child.attr("firstLine").and_then(parse_twips) {
                    props.first_line_pt = Some(value);
                }
            }
            "pageBreakBefore" => {
                props.page_break_before = Some(parse_toggle(child.attr("val")));
            }
            "numPr" => {
                if let Some(value) = child.child("numId").and_then(|n| n.attr("val")) {
                    props.num_id = Some(value.trim().to_string());
                }
                if let Some(value) = child
                    .child("ilvl")
                    .and_then(|n| n.attr("val"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                {
                    props.num_ilvl = Some(value.min(8));
                }
            }
            "outlineLvl" => {
                if let Some(value) = child.attr("val").and_then(|v| v.trim().parse::<u8>().ok()) {
                    if value <= 9 {
                        props.outline_lvl = Some(value);
                    }
                }
            }
            "bidi" => props.bidi = Some(parse_toggle(child.attr("val"))),
            "tabs" => props.tabs = true,
            _ => {}
        }
    }
    props
}

/// Fully resolved run properties (all inheritances applied, concrete fallbacks filled in).
#[derive(Clone, Debug, PartialEq)]
struct ResolvedRun {
    font_family: String,
    font_size: f32,
    color: [u8; 4],
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
}

impl ResolvedRun {
    fn from_props(props: &RunProps, default_font: &str, default_size: f32) -> Self {
        let fallback_font = if default_font.trim().is_empty() {
            "Calibri"
        } else {
            default_font.trim()
        };
        let fallback_size = if default_size.is_finite() && default_size > 0.0 {
            default_size.clamp(1.0, 2_000.0)
        } else {
            11.0
        };
        let font_family = props
            .font_family
            .as_deref()
            .map(str::trim)
            .filter(|family| !family.is_empty())
            .unwrap_or(fallback_font)
            .to_string();
        ResolvedRun {
            font_family,
            font_size: props.font_size.unwrap_or(fallback_size).clamp(1.0, 2_000.0),
            color: props.color.unwrap_or([0, 0, 0, 255]),
            bold: props.bold.unwrap_or(false),
            italic: props.italic.unwrap_or(false),
            underline: props.underline.unwrap_or(false),
            strikethrough: props.strikethrough.unwrap_or(false),
        }
    }
}

fn line_height_factor(para: &ParaProps, font_size: f32) -> f32 {
    let font_size = if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        11.0
    };
    let factor = match para.line {
        Some(LineSpacing::Multiple(lines)) => DEFAULT_LINE_HEIGHT_FACTOR * (lines / 240.0),
        Some(LineSpacing::Exact(points)) => points / font_size,
        Some(LineSpacing::AtLeast(points)) => (points / font_size).max(DEFAULT_LINE_HEIGHT_FACTOR),
        None => DEFAULT_LINE_HEIGHT_FACTOR,
    };
    factor.clamp(0.5, 5.0)
}

fn text_style_from_resolved(run: &ResolvedRun, para: &ParaProps) -> TextStyle {
    // `space_before_pt` / `space_after_pt` intentionally keep their default 0: Word paragraph
    // spacing is already represented by the importer's frame placement offsets. Setting these
    // fields too would apply spacing twice (see the module docs).
    TextStyle {
        font_family: run.font_family.clone(),
        font_size: run.font_size,
        line_height_factor: line_height_factor(para, run.font_size),
        color: run.color,
        align: para.align.unwrap_or(HorizontalAlign::Left),
        bold: run.bold,
        italic: run.italic,
        underline: run.underline,
        strikethrough: run.strikethrough,
        ..TextStyle::default()
    }
}

// ============================================================================
// Styles part
// ============================================================================

#[derive(Clone, Debug, Default)]
struct NamedStyle {
    name: String,
    based_on: Option<String>,
    run: RunProps,
    para: ParaProps,
}

#[derive(Clone, Debug)]
struct Stylesheet {
    default_font: String,
    default_size: f32,
    theme: ThemeFonts,
    default_run: RunProps,
    default_para: ParaProps,
    styles: HashMap<String, NamedStyle>,
    default_paragraph_style: Option<String>,
    default_character_style: Option<String>,
    default_table_style: Option<String>,
}

impl Stylesheet {
    fn with_theme(theme: &ThemeFonts) -> Self {
        Stylesheet {
            default_font: theme
                .minor
                .clone()
                .filter(|font| !font.trim().is_empty())
                .unwrap_or_else(|| "Calibri".to_string()),
            default_size: 11.0,
            theme: theme.clone(),
            default_run: RunProps::default(),
            default_para: ParaProps::default(),
            styles: HashMap::new(),
            default_paragraph_style: None,
            default_character_style: None,
            default_table_style: None,
        }
    }

    /// Base-first chain of styles referenced by `basedOn` (`id` itself last), cycle-safe.
    fn style_chain<'a>(&'a self, id: &str) -> Vec<&'a NamedStyle> {
        let mut chain: Vec<&'a NamedStyle> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut cursor = Some(id.to_string());
        while let Some(current) = cursor {
            if chain.len() >= 32 || !seen.insert(current.clone()) {
                break;
            }
            let Some(style) = self.styles.get(&current) else {
                break;
            };
            chain.push(style);
            cursor = style.based_on.clone();
        }
        chain.reverse();
        chain
    }
}

fn parse_stylesheet(root: &XmlNode, theme: &ThemeFonts) -> Stylesheet {
    let mut sheet = Stylesheet::with_theme(theme);
    if let Some(defaults) = root.child("docDefaults") {
        if let Some(rpr) = defaults
            .child("rPrDefault")
            .and_then(|node| node.child("rPr"))
        {
            sheet.default_run = parse_run_props(rpr, theme);
        }
        if let Some(ppr) = defaults
            .child("pPrDefault")
            .and_then(|node| node.child("pPr"))
        {
            sheet.default_para = parse_para_props(ppr);
        }
    }
    if let Some(font) = sheet.default_run.font_family.clone() {
        if !font.trim().is_empty() {
            sheet.default_font = font;
        }
    }
    if let Some(size) = sheet.default_run.font_size {
        sheet.default_size = size;
    }
    for style_node in expand_children(root) {
        if style_node.name != "style" {
            continue;
        }
        let Some(id) = style_node.attr("styleId") else {
            continue;
        };
        let style_type = style_node
            .attr("type")
            .unwrap_or("paragraph")
            .to_ascii_lowercase();
        let is_default = style_node
            .attr("default")
            .map(|value| parse_toggle(Some(value)))
            .unwrap_or(false);
        let mut style = NamedStyle::default();
        if let Some(name) = style_node.child("name").and_then(|n| n.attr("val")) {
            style.name = name.trim().to_string();
        }
        style.based_on = style_node
            .child("basedOn")
            .and_then(|node| node.attr("val"))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        if let Some(ppr) = style_node.child("pPr") {
            style.para = parse_para_props(ppr);
        }
        if let Some(rpr) = style_node.child("rPr") {
            style.run = parse_run_props(rpr, theme);
        }
        if is_default {
            match style_type.as_str() {
                "paragraph" => {
                    if sheet.default_paragraph_style.is_none() {
                        sheet.default_paragraph_style = Some(id.to_string());
                    }
                }
                "character" => {
                    if sheet.default_character_style.is_none() {
                        sheet.default_character_style = Some(id.to_string());
                    }
                }
                "table" if sheet.default_table_style.is_none() => {
                    sheet.default_table_style = Some(id.to_string());
                }
                _ => {}
            }
        }
        sheet.styles.insert(id.to_string(), style);
    }
    sheet
}

fn heading_fallback_style(id: &str) -> Option<NamedStyle> {
    let lower = id.to_ascii_lowercase().replace([' ', '-', '_'], "");
    let (name, size, bold) = match lower.as_str() {
        "title" => ("Title", 28.0, true),
        "subtitle" => ("Subtitle", 24.0, false),
        "heading1" => ("Heading 1", 16.0, true),
        "heading2" => ("Heading 2", 13.0, true),
        "heading3" => ("Heading 3", 12.0, true),
        "heading4" => ("Heading 4", 11.0, true),
        "heading5" | "heading6" | "heading7" | "heading8" | "heading9" => ("Heading", 11.0, true),
        _ => return None,
    };
    Some(NamedStyle {
        name: name.to_string(),
        run: RunProps {
            bold: Some(bold),
            font_size: Some(size),
            ..RunProps::default()
        },
        ..NamedStyle::default()
    })
}

/// Paragraph formatting resolved from docDefaults, the paragraph style chain (or the default
/// paragraph style) and the paragraph's direct `w:pPr`.
#[derive(Clone, Debug)]
struct ParagraphFormat {
    style_key: Option<String>,
    style_name: Option<String>,
    style_run: RunProps,
    style_para: ParaProps,
    para: ParaProps,
    base_run: RunProps,
}

fn resolve_paragraph_format(paragraph: &XmlNode, styles: &Stylesheet) -> ParagraphFormat {
    let ppr = paragraph.child("pPr");
    let direct_style = ppr
        .and_then(|ppr| ppr.child("pStyle"))
        .and_then(|node| node.attr("val"))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let direct_para = ppr.map(parse_para_props).unwrap_or_default();
    let style_key = direct_style.or_else(|| styles.default_paragraph_style.clone());
    let mut style_run = styles.default_run.clone();
    let mut style_para = styles.default_para.clone();
    let mut style_name: Option<String> = None;
    if let Some(key) = style_key.as_deref() {
        if styles.styles.contains_key(key) {
            for style in styles.style_chain(key) {
                merge_run_props(&mut style_run, &style.run);
                merge_para_props(&mut style_para, &style.para);
                if !style.name.trim().is_empty() {
                    style_name = Some(style.name.clone());
                }
            }
        } else if let Some(fallback) = heading_fallback_style(key) {
            merge_run_props(&mut style_run, &fallback.run);
            merge_para_props(&mut style_para, &fallback.para);
            style_name = Some(fallback.name);
        }
    }
    let mut para = style_para.clone();
    merge_para_props(&mut para, &direct_para);
    ParagraphFormat {
        style_key,
        style_name,
        style_run: style_run.clone(),
        style_para,
        para,
        base_run: style_run,
    }
}

// ============================================================================
// Numbering part
// ============================================================================

#[derive(Clone, Debug, Default)]
struct LevelDef {
    start: u32,
    num_fmt: String,
    lvl_text: String,
    suffix: String,
    para: ParaProps,
    run: RunProps,
}

#[derive(Clone, Debug, Default)]
struct Numbering {
    levels: HashMap<String, HashMap<usize, LevelDef>>,
}

impl Numbering {
    fn level(&self, num_id: &str, ilvl: usize) -> Option<&LevelDef> {
        self.levels
            .get(num_id)
            .and_then(|levels| levels.get(&ilvl.min(8)))
    }
}

#[derive(Default)]
struct NumberingState {
    /// Counters are kept per numbering instance (`w:numId`); interleaving different lists does
    /// not reset or disturb another list's counter.
    counters: HashMap<String, [u32; 9]>,
}

fn parse_level_def(node: &XmlNode, theme: &ThemeFonts) -> LevelDef {
    let mut level = LevelDef {
        start: node
            .child("start")
            .and_then(|n| n.attr("val"))
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(1)
            .max(1),
        num_fmt: node
            .child("numFmt")
            .and_then(|n| n.attr("val"))
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "decimal".to_string()),
        lvl_text: node
            .child("lvlText")
            .and_then(|n| n.attr("val"))
            .unwrap_or("")
            .to_string(),
        suffix: node
            .child("suff")
            .and_then(|n| n.attr("val"))
            .unwrap_or("tab")
            .trim()
            .to_ascii_lowercase(),
        ..LevelDef::default()
    };
    if let Some(ppr) = node.child("pPr") {
        level.para = parse_para_props(ppr);
    }
    if let Some(rpr) = node.child("rPr") {
        level.run = parse_run_props(rpr, theme);
    }
    level
}

fn parse_numbering(root: &XmlNode, theme: &ThemeFonts) -> Numbering {
    let mut numbering = Numbering::default();
    let mut abstracts: HashMap<String, HashMap<usize, LevelDef>> = HashMap::new();
    // Schema order is abstractNum* then num*, but accept any order by collecting all abstract
    // definitions first and resolving the numbering instances afterwards.
    for child in expand_children(root) {
        if child.name != "abstractNum" {
            continue;
        }
        let Some(id) = child.attr("abstractNumId") else {
            continue;
        };
        let mut levels = HashMap::new();
        for lvl in expand_children(child) {
            if lvl.name != "lvl" {
                continue;
            }
            let ilvl = lvl
                .attr("ilvl")
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0)
                .min(8);
            levels.insert(ilvl, parse_level_def(lvl, theme));
        }
        abstracts.insert(id.to_string(), levels);
    }
    for child in expand_children(root) {
        if child.name != "num" {
            continue;
        }
        let Some(num_id) = child.attr("numId") else {
            continue;
        };
        let Some(abstract_id) = child.child("abstractNumId").and_then(|n| n.attr("val")) else {
            continue;
        };
        let Some(mut levels) = abstracts.get(abstract_id).cloned() else {
            continue;
        };
        for lvl_override in expand_children(child) {
            if lvl_override.name != "lvlOverride" {
                continue;
            }
            let ilvl = lvl_override
                .attr("ilvl")
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0)
                .min(8);
            if let Some(start) = lvl_override
                .child("startOverride")
                .and_then(|n| n.attr("val"))
                .and_then(|v| v.trim().parse::<u32>().ok())
            {
                if let Some(level) = levels.get_mut(&ilvl) {
                    level.start = start.max(1);
                }
            }
            if let Some(lvl) = lvl_override.child("lvl") {
                levels.insert(ilvl, parse_level_def(lvl, theme));
            }
        }
        numbering.levels.insert(num_id.to_string(), levels);
    }
    numbering
}

fn bullet_glyph(lvl_text: &str) -> String {
    let mut out = String::new();
    for ch in lvl_text.chars() {
        let code = ch as u32;
        let mapped = match code {
            0x00B7 | 0xF0B7 => '•',
            0xF0A7 => '▪',
            0xF0D8 => '➢',
            0xF0FC => '✔',
            0xF076 => '❖',
            0xF06E => '■',
            0xF071 => '❑',
            0xF075 => '◆',
            0xF0A8 => '□',
            0xE000..=0xF8FF => '•',
            _ => ch,
        };
        out.push(mapped);
    }
    if out.trim().is_empty() {
        out.push('•');
    }
    out
}

fn is_known_number_format(format: &str) -> bool {
    matches!(
        format,
        "bullet"
            | "decimal"
            | "decimalzero"
            | "lowerletter"
            | "upperletter"
            | "lowerroman"
            | "upperroman"
            | "none"
    )
}

fn format_list_number(value: u32, format: &str) -> String {
    match format {
        "decimal" => value.to_string(),
        "decimalzero" => format!("{value:02}"),
        "lowerletter" => to_alpha_upper(value).to_lowercase(),
        "upperletter" => to_alpha_upper(value),
        "lowerroman" => to_roman_lower(value),
        "upperroman" => to_roman_upper(value),
        "none" => String::new(),
        "bullet" => "•".to_string(),
        _ => value.to_string(),
    }
}

impl NumberingState {
    /// Advance the list counters for a numbered paragraph and return its rendered marker
    /// (including the suffix); `None` when the definition is missing.
    fn next_marker(&mut self, numbering: &Numbering, num_id: &str, ilvl: usize) -> Option<String> {
        let ilvl = ilvl.min(8);
        let levels = numbering.levels.get(num_id)?.clone();
        let level = levels.get(&ilvl)?;
        let counters = self.counters.entry(num_id.to_string()).or_insert([0u32; 9]);
        if counters[ilvl] == 0 {
            counters[ilvl] = level.start.max(1);
        } else {
            counters[ilvl] = counters[ilvl].saturating_add(1);
        }
        for counter in counters.iter_mut().skip(ilvl + 1) {
            *counter = 0;
        }
        let marker = if level.num_fmt == "bullet" {
            bullet_glyph(&level.lvl_text)
        } else {
            let mut out = String::new();
            let chars: Vec<char> = level.lvl_text.chars().collect();
            let mut index = 0usize;
            while index < chars.len() {
                let ch = chars[index];
                if ch == '%' && index + 1 < chars.len() {
                    if let Some(digit) = chars[index + 1].to_digit(10) {
                        let target_level = (digit as usize).saturating_sub(1).min(8);
                        if let Some(def) = levels.get(&target_level) {
                            let value = if counters[target_level] == 0 {
                                def.start.max(1)
                            } else {
                                counters[target_level]
                            };
                            out.push_str(&format_list_number(value, &def.num_fmt));
                        }
                        index += 2;
                        continue;
                    }
                }
                out.push(ch);
                index += 1;
            }
            if out.is_empty() {
                format_list_number(counters[ilvl], &level.num_fmt)
            } else {
                out
            }
        };
        let suffix = match level.suffix.as_str() {
            "nothing" => "",
            "space" => " ",
            _ => "  ",
        };
        Some(format!("{marker}{suffix}"))
    }
}

// ============================================================================
// Relationships, paths and notes
// ============================================================================

#[derive(Clone, Debug)]
struct Rel {
    target: String,
    external: bool,
}

type Rels = HashMap<String, Rel>;

fn parse_rels(root: &XmlNode) -> Rels {
    let mut rels = Rels::new();
    let mut nodes = Vec::new();
    collect_descendants(root, "Relationship", &mut nodes);
    for node in nodes {
        let (Some(id), Some(target)) = (node.attr("Id"), node.attr("Target")) else {
            continue;
        };
        let external = node
            .attr("TargetMode")
            .map(|mode| mode.eq_ignore_ascii_case("External"))
            .unwrap_or(false);
        rels.insert(
            id.to_string(),
            Rel {
                target: target.to_string(),
                external,
            },
        );
    }
    rels
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolve a relationship target relative to the directory of the source part, normalizing
/// `./` and `../` segments. Never produces a filesystem path; the result is a ZIP entry name.
fn resolve_part_target(base_dir: &str, target: &str) -> String {
    let decoded = percent_decode(target.trim()).replace('\\', "/");
    let (prefix, path) = match decoded.strip_prefix('/') {
        Some(rest) => ("", rest),
        None => (base_dir, decoded.as_str()),
    };
    let mut parts: Vec<&str> = Vec::new();
    for segment in prefix.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn parse_notes(root: &XmlNode, element_name: &str) -> HashMap<String, String> {
    let mut notes = HashMap::new();
    for note in expand_children(root) {
        if note.name != element_name {
            continue;
        }
        let kind = note
            .attr("type")
            .unwrap_or("normal")
            .trim()
            .to_ascii_lowercase();
        if kind != "normal" && !kind.is_empty() {
            continue;
        }
        let Some(id) = note.attr("id") else {
            continue;
        };
        let mut parts: Vec<String> = Vec::new();
        for block in expand_children(note) {
            if block.name == "p" {
                let mut text = String::new();
                extract_plain_text(block, &mut text);
                parts.push(text);
            }
        }
        let text = parts.join("\n");
        notes.insert(id.to_string(), text.trim().to_string());
    }
    notes
}

/// Plain visible text from a node: `w:t` content, tabs (as spaces), breaks, and generated
/// characters. Skips deleted text and field instructions. Used for notes, nested table cells
/// and other places where only readable text can be preserved.
fn extract_plain_text(node: &XmlNode, out: &mut String) {
    for child in expand_children(node) {
        match child.name.as_str() {
            "t" => out.push_str(&child.text),
            "tab" => out.push_str("    "),
            "br" | "cr" => out.push('\n'),
            "noBreakHyphen" => out.push('\u{2011}'),
            "softHyphen" | "del" | "moveFrom" | "instrText" | "delText" | "rPr" | "pPr" => {}
            "txbxContent" => {}
            _ => extract_plain_text(child, out),
        }
    }
}

// ============================================================================
// Page setup and flow geometry
// ============================================================================

#[derive(Clone, Debug, PartialEq)]
struct PageSetup {
    width_pt: f32,
    height_pt: f32,
    margins: PageMargins,
    columns: usize,
    column_gutter_pt: f32,
    page_number_format: Option<PageNumberFormat>,
    page_number_format_raw: Option<String>,
    page_start: Option<u32>,
    header_distance_pt: Option<f32>,
    footer_distance_pt: Option<f32>,
    header_refs: Vec<(String, String)>,
    footer_refs: Vec<(String, String)>,
    title_page: bool,
}

impl Default for PageSetup {
    fn default() -> Self {
        PageSetup {
            width_pt: DEFAULT_PAGE_WIDTH_PT,
            height_pt: DEFAULT_PAGE_HEIGHT_PT,
            margins: PageMargins {
                top: DEFAULT_MARGIN_PT,
                bottom: DEFAULT_MARGIN_PT,
                inside_left: DEFAULT_MARGIN_PT,
                outside_right: DEFAULT_MARGIN_PT,
                ..PageMargins::default()
            },
            columns: 1,
            column_gutter_pt: 36.0,
            page_number_format: Some(PageNumberFormat::Decimal),
            page_number_format_raw: None,
            page_start: None,
            header_distance_pt: None,
            footer_distance_pt: None,
            header_refs: Vec::new(),
            footer_refs: Vec::new(),
            title_page: false,
        }
    }
}

impl PageSetup {
    fn page_format(&self) -> PageFormat {
        PageFormat::Custom {
            width_pt: self.width_pt.clamp(18.0, 20_000.0),
            height_pt: self.height_pt.clamp(18.0, 20_000.0),
        }
        .normalize_standard()
    }

    /// Compare the layout-relevant parts of two section setups (page size, margins, columns,
    /// header/footer references and title-page setting). Page numbering format/start are
    /// intentionally ignored so a section that merely omits `pgNumType` does not trigger a
    /// false "different page setup" warning.
    fn same_layout(&self, other: &PageSetup) -> bool {
        (self.width_pt - other.width_pt).abs() < 0.01
            && (self.height_pt - other.height_pt).abs() < 0.01
            && (self.margins.top - other.margins.top).abs() < 0.01
            && (self.margins.bottom - other.margins.bottom).abs() < 0.01
            && (self.margins.inside_left - other.margins.inside_left).abs() < 0.01
            && (self.margins.outside_right - other.margins.outside_right).abs() < 0.01
            && self.columns == other.columns
            && (self.column_gutter_pt - other.column_gutter_pt).abs() < 0.01
            && self.header_refs == other.header_refs
            && self.footer_refs == other.footer_refs
            && self.title_page == other.title_page
    }
}

fn parse_page_setup(section: &XmlNode) -> PageSetup {
    let mut setup = PageSetup::default();
    if let Some(size) = section.child("pgSz") {
        if let Some(width) = size.attr("w").and_then(parse_twips) {
            if width > 0.0 {
                setup.width_pt = width.clamp(18.0, 20_000.0);
            }
        }
        if let Some(height) = size.attr("h").and_then(parse_twips) {
            if height > 0.0 {
                setup.height_pt = height.clamp(18.0, 20_000.0);
            }
        }
        if size
            .attr("orient")
            .map(|value| value.eq_ignore_ascii_case("landscape"))
            .unwrap_or(false)
            && setup.width_pt < setup.height_pt
        {
            std::mem::swap(&mut setup.width_pt, &mut setup.height_pt);
        }
    }
    if let Some(margins) = section.child("pgMar") {
        let set = |slot: &mut f32, key: &str| {
            if let Some(value) = margins.attr(key).and_then(parse_twips) {
                *slot = value.clamp(0.0, 1_000.0);
            }
        };
        set(&mut setup.margins.top, "top");
        set(&mut setup.margins.bottom, "bottom");
        set(&mut setup.margins.inside_left, "left");
        set(&mut setup.margins.outside_right, "right");
        if let Some(gutter) = margins.attr("gutter").and_then(parse_twips) {
            setup.margins.inside_left = (setup.margins.inside_left + gutter.max(0.0)).min(1_000.0);
        }
        setup.header_distance_pt = margins
            .attr("header")
            .and_then(parse_twips)
            .map(|value| value.clamp(0.0, 1_000.0));
        setup.footer_distance_pt = margins
            .attr("footer")
            .and_then(parse_twips)
            .map(|value| value.clamp(0.0, 1_000.0));
    }
    if let Some(columns) = section.child("cols") {
        if let Some(count) = columns
            .attr("num")
            .and_then(|value| value.trim().parse::<usize>().ok())
        {
            setup.columns = count.clamp(1, 6);
        }
        if let Some(space) = columns.attr("space").and_then(parse_twips) {
            setup.column_gutter_pt = space.clamp(0.0, 500.0);
        }
    }
    if let Some(numbering) = section.child("pgNumType") {
        if let Some(raw) = numbering.attr("fmt") {
            let raw_lower = raw.trim().to_ascii_lowercase();
            setup.page_number_format_raw = Some(raw_lower.clone());
            setup.page_number_format = match raw_lower.as_str() {
                "decimal" => Some(PageNumberFormat::Decimal),
                "decimalzero" => Some(PageNumberFormat::ZeroPadded2),
                "upperroman" => Some(PageNumberFormat::RomanUpper),
                "lowerroman" => Some(PageNumberFormat::RomanLower),
                "upperletter" => Some(PageNumberFormat::AlphaUpper),
                // The model has no lower-case alphabetic page format; fall back to decimal and
                // let the caller warn via `page_number_format_raw`.
                "lowerletter" => Some(PageNumberFormat::Decimal),
                _ => None,
            };
        }
        if let Some(start) = numbering
            .attr("start")
            .and_then(|value| value.trim().parse::<u32>().ok())
        {
            if start > 0 {
                setup.page_start = Some(start.clamp(1, MAX_PAGE_START_NUMBER));
            }
        }
    }
    if let Some(title_pg) = section.child("titlePg") {
        setup.title_page = parse_toggle(title_pg.attr("val"));
    }
    for child in expand_children(section) {
        match child.name.as_str() {
            "headerReference" | "footerReference" => {
                let kind = child
                    .attr("type")
                    .unwrap_or("default")
                    .trim()
                    .to_ascii_lowercase();
                if let Some(rid) = child.attr("id") {
                    if child.name == "headerReference" {
                        setup.header_refs.push((kind, rid.to_string()));
                    } else {
                        setup.footer_refs.push((kind, rid.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    setup
}

#[derive(Clone, Copy, Debug)]
struct FlowPlacement {
    page_idx: usize,
    x: f32,
    y: f32,
}

/// Cursor for top-to-bottom (and left-to-right across columns) flow of body content.
#[derive(Clone, Debug)]
struct FlowState {
    page_idx: usize,
    y: f32,
    column: usize,
    columns: usize,
    gutter: f32,
    content_left: f32,
    content_width: f32,
    top: f32,
    bottom: f32,
    page_w: f32,
    page_h: f32,
}

impl FlowState {
    fn from_setup(setup: &PageSetup, format: PageFormat) -> Self {
        let dims = format.dimensions_pt();
        let page_w = if dims.x.is_finite() && dims.x > 0.0 {
            dims.x
        } else {
            DEFAULT_PAGE_WIDTH_PT
        };
        let page_h = if dims.y.is_finite() && dims.y > 0.0 {
            dims.y
        } else {
            DEFAULT_PAGE_HEIGHT_PT
        };
        let mut left = setup.margins.inside_left.max(0.0);
        let mut right = setup.margins.outside_right.max(0.0);
        if left + right + MIN_CONTENT_PT > page_w {
            let total = (left + right).max(1.0);
            let usable = (page_w - MIN_CONTENT_PT).max(0.0);
            let scale = usable / total;
            left *= scale;
            right *= scale;
        }
        let content_width = (page_w - left - right).max(1.0);
        let mut top = setup.margins.top.max(0.0);
        let mut bottom_margin = setup.margins.bottom.max(0.0);
        if top + bottom_margin + MIN_CONTENT_PT > page_h {
            let total = (top + bottom_margin).max(1.0);
            let usable = (page_h - MIN_CONTENT_PT).max(0.0);
            let scale = usable / total;
            top *= scale;
            bottom_margin *= scale;
        }
        let bottom = (page_h - bottom_margin).max(top + 1.0);
        FlowState {
            page_idx: 0,
            y: top,
            column: 0,
            columns: setup.columns.clamp(1, 6),
            gutter: setup.column_gutter_pt.max(0.0),
            content_left: left,
            content_width,
            top,
            bottom,
            page_w,
            page_h,
        }
    }

    fn column_width(&self) -> f32 {
        let columns = self.columns.max(1) as f32;
        let gutter = self.gutter.max(0.0);
        let usable = (self.content_width - gutter * (columns - 1.0)).max(24.0 * columns);
        usable / columns
    }

    fn column_x(&self) -> f32 {
        self.content_left + self.column as f32 * (self.column_width() + self.gutter)
    }
}

/// Wrap `text` with the shared text-layout engine and return the height of a paragraph text
/// frame. This is the single place height handling lives: the lead can switch paragraph frames
/// to `TextAutoSize::FitHeight` (computed by `text_story::text_frame_natural_size`) later and
/// keep using this helper's width/indent/spacing math. An empty string reserves one line.
pub(crate) fn paragraph_frame_height(
    text: &str,
    style: &TextStyle,
    width: f32,
    padding: [f32; 4],
) -> f32 {
    let font_size = if style.font_size.is_finite() && style.font_size > 0.0 {
        style.font_size.clamp(1.0, 2_000.0)
    } else {
        11.0
    };
    let factor = if style.line_height_factor.is_finite() {
        style.line_height_factor.clamp(0.5, 5.0)
    } else {
        DEFAULT_LINE_HEIGHT_FACTOR
    };
    let line_height = (font_size * factor).max(1.0);
    let lines = if text.is_empty() {
        1.0
    } else {
        let input = TextLayoutInput {
            text,
            frame_width: width.max(1.0),
            frame_height: 1_000_000.0,
            padding_pt: padding,
            columns: 1,
            column_gutter_pt: 0.0,
            font_size,
            line_height_factor: factor,
            auto_shrink: false,
        };
        layout_text(&input, &ApproxTextMeasurer::default())
            .total_lines
            .max(1) as f32
    };
    lines * line_height + padding[0].max(0.0) + padding[2].max(0.0)
}

fn effective_indents(para: &ParaProps, column_width: f32) -> (f32, f32) {
    let column_width = column_width.max(24.0);
    let mut left = para.indent_left_pt.unwrap_or(0.0).clamp(0.0, 20_000.0);
    let mut right = para.indent_right_pt.unwrap_or(0.0).clamp(0.0, 20_000.0);
    let max_total = (column_width - 24.0).max(0.0);
    if left + right > max_total {
        let total = left + right;
        if total > 0.0 {
            let scale = max_total / total;
            left *= scale;
            right *= scale;
        }
    }
    (left, right)
}

/// Convert a Word paragraph's left/right indents plus its signed first-line/hanging indent into
/// frame geometry. Returns `(x_offset_from_column, frame_width, padding, first_line_indent_pt)`.
///
/// A positive `w:firstLine` needs no frame change: the layout engine moves only the first line
/// right, so the existing frame x/width/padding are kept. A hanging indent (`w:hanging`, mapped
/// to a negative value) must start left of the frame's normal content-left. When there is a left
/// indent, its space is therefore moved from the frame x offset into the frame's left padding:
/// the frame starts at the column origin, normal lines still start at the old content-left, and
/// the negative first-line indent extends the first line back out (the engine clamps it to the
/// frame's left edge). Without a left indent the current geometry already permits that.
fn paragraph_frame_indent_geometry(
    para: &ParaProps,
    left_indent: f32,
    right_indent: f32,
    column_width: f32,
) -> (f32, f32, [f32; 4], f32) {
    let raw = para.first_line_pt.unwrap_or(0.0);
    let first_line = if raw.is_finite() && raw.abs() > FIRST_LINE_INDENT_EPSILON_PT {
        raw.clamp(
            -MAX_TEXT_FIRST_LINE_INDENT_PT,
            MAX_TEXT_FIRST_LINE_INDENT_PT,
        )
    } else {
        0.0
    };
    if first_line < 0.0 && left_indent > 0.0 {
        (
            0.0,
            (column_width - right_indent).max(24.0),
            [0.0, 0.0, 0.0, left_indent],
            first_line,
        )
    } else {
        (
            left_indent,
            (column_width - left_indent - right_indent).max(24.0),
            [0.0; 4],
            first_line,
        )
    }
}

// ============================================================================
// Paragraph content extraction
// ============================================================================

#[derive(Clone, Debug, Default)]
struct AnchorSpec {
    h_relative: String,
    h_offset_pt: Option<f32>,
    h_align: Option<String>,
    v_relative: String,
    v_offset_pt: Option<f32>,
    v_align: Option<String>,
    behind_text: bool,
    wrap: Option<AnchorWrap>,
    /// A `wrap*` child that is not one of Word's five standard wrap modes.
    unsupported_wrap: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorWrapMode {
    None,
    Square,
    Tight,
    Through,
    TopAndBottom,
}

#[derive(Clone, Debug)]
struct AnchorWrap {
    mode: AnchorWrapMode,
    /// Raw `wrapText` flag, lower-cased (`bothSides`/`left`/`right`/`largest`).
    wrap_text: Option<String>,
    top_pt: Option<f32>,
    bottom_pt: Option<f32>,
    left_pt: Option<f32>,
    right_pt: Option<f32>,
}

#[derive(Clone, Debug)]
struct ImageSpec {
    rid: String,
    width_pt: Option<f32>,
    height_pt: Option<f32>,
    name: String,
    descr: String,
    /// `wp:docPr/@title` (Word's Alt Text "Title" field), when present.
    title: String,
    /// Anchored images only; boxed to keep `Piece` small (the wrap metadata made `AnchorSpec`
    /// large enough to trip `clippy::large_enum_variant`).
    anchor: Option<Box<AnchorSpec>>,
    flip_h: bool,
    flip_v: bool,
    linked: bool,
}

#[derive(Clone, Debug)]
enum Piece {
    Text(String, RunProps),
    Image(ImageSpec),
    PageBreak,
    ColumnBreak,
    Footnote { id: String, endnote: bool },
    SmartArt { rid: String },
}

#[derive(Default)]
struct FieldState {
    instr: String,
    in_result: bool,
    result: Vec<Piece>,
}

struct ParagraphExtraction<'a> {
    pieces: Vec<Piece>,
    textboxes: Vec<&'a XmlNode>,
}

fn page_field_token(instr: &str) -> Option<&'static str> {
    // Only the field code itself counts. Switches (`\* ROMAN`), arguments and other field codes
    // that merely mention PAGE (for example `IF PAGE > 1` or `PAGEREF`) must keep their cached
    // result; SECTIONPAGES is not the publication page count either.
    match instr
        .split_whitespace()
        .next()
        .map(str::to_ascii_uppercase)
        .as_deref()
    {
        Some("PAGE") => Some("{#page}"),
        Some("NUMPAGES") => Some("{#total}"),
        _ => None,
    }
}

/// True when a field's cached result is safe to replace with a dynamic token: it consists only
/// of text and is either empty (no cached value) or a plain page number. Text such as a formula
/// result, a list of numbers or a mixed label is left untouched.
fn field_result_is_replaceable(result: &[Piece]) -> bool {
    let mut text = String::new();
    for piece in result {
        match piece {
            Piece::Text(chunk, _) => text.push_str(chunk),
            _ => return false,
        }
    }
    let trimmed = text.trim();
    trimmed.is_empty() || trimmed.chars().all(|ch| ch.is_ascii_digit())
}

fn extract_math_text(node: &XmlNode, out: &mut String) {
    for child in expand_children(node) {
        if child.name == "t" {
            out.push_str(&child.text);
        } else {
            extract_math_text(child, out);
        }
    }
}

fn parse_css_length(raw: &str) -> Option<f32> {
    let value = raw.trim().to_ascii_lowercase();
    for (suffix, factor) in [
        ("pt", 1.0_f32),
        ("in", 72.0_f32),
        ("px", 0.75_f32),
        ("cm", 28.346_456_f32),
        ("mm", 2.834_645_6_f32),
        ("emu", 1.0_f32 / EMU_PER_POINT),
    ] {
        if let Some(number) = value.strip_suffix(suffix) {
            return parse_f32(number)
                .map(|number| number * factor)
                .filter(|length| length.is_finite() && *length > 0.0);
        }
    }
    parse_f32(&value)
        .map(|number| number * 0.75)
        .filter(|length| length.is_finite() && *length > 0.0)
}

fn parse_vml_style_size(style: &str) -> (Option<f32>, Option<f32>) {
    let mut width = None;
    let mut height = None;
    for declaration in style.split(';') {
        let Some((key, value)) = declaration.split_once(':') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "width" => width = parse_css_length(value),
            "height" => height = parse_css_length(value),
            _ => {}
        }
    }
    (width, height)
}

fn parse_anchor_spec(anchor: &XmlNode) -> AnchorSpec {
    let mut spec = AnchorSpec {
        h_relative: "column".to_string(),
        v_relative: "paragraph".to_string(),
        behind_text: anchor
            .attr("behindDoc")
            .map(|value| parse_toggle(Some(value)))
            .unwrap_or(false),
        ..AnchorSpec::default()
    };
    // In WordprocessingML the wrap distances can live either on the wrap element or (more
    // commonly) on the enclosing `wp:anchor` element. Parse the anchor values as the fallback
    // for every wrap mode so real Word files keep their explicit (including zero) distances.
    let anchor_top = parse_emu_attr_pt(Some(anchor), "distT");
    let anchor_bottom = parse_emu_attr_pt(Some(anchor), "distB");
    let anchor_left = parse_emu_attr_pt(Some(anchor), "distL");
    let anchor_right = parse_emu_attr_pt(Some(anchor), "distR");
    for child in expand_children(anchor) {
        match child.name.as_str() {
            "positionH" => {
                spec.h_relative = child
                    .attr("relativeFrom")
                    .unwrap_or("column")
                    .trim()
                    .to_ascii_lowercase();
                if let Some(offset) = child
                    .child("posOffset")
                    .and_then(|node| parse_f32(&node.text))
                {
                    spec.h_offset_pt = Some(offset / EMU_PER_POINT);
                }
                if let Some(align) = child.child("align") {
                    let align = align.text.trim().to_ascii_lowercase();
                    if !align.is_empty() {
                        spec.h_align = Some(align);
                    }
                }
            }
            "positionV" => {
                spec.v_relative = child
                    .attr("relativeFrom")
                    .unwrap_or("paragraph")
                    .trim()
                    .to_ascii_lowercase();
                if let Some(offset) = child
                    .child("posOffset")
                    .and_then(|node| parse_f32(&node.text))
                {
                    spec.v_offset_pt = Some(offset / EMU_PER_POINT);
                }
                if let Some(align) = child.child("align") {
                    let align = align.text.trim().to_ascii_lowercase();
                    if !align.is_empty() {
                        spec.v_align = Some(align);
                    }
                }
            }
            "wrapNone" | "wrapSquare" | "wrapTight" | "wrapThrough" | "wrapTopAndBottom" => {
                let mode = match child.name.as_str() {
                    "wrapNone" => AnchorWrapMode::None,
                    "wrapSquare" => AnchorWrapMode::Square,
                    "wrapTight" => AnchorWrapMode::Tight,
                    "wrapThrough" => AnchorWrapMode::Through,
                    _ => AnchorWrapMode::TopAndBottom,
                };
                let wrap_text = child
                    .attr("wrapText")
                    .map(|value| value.trim().to_ascii_lowercase())
                    .filter(|value| !value.is_empty());
                spec.wrap = Some(AnchorWrap {
                    mode,
                    wrap_text,
                    top_pt: parse_emu_attr_pt(Some(child), "distT").or(anchor_top),
                    bottom_pt: parse_emu_attr_pt(Some(child), "distB").or(anchor_bottom),
                    left_pt: parse_emu_attr_pt(Some(child), "distL").or(anchor_left),
                    right_pt: parse_emu_attr_pt(Some(child), "distR").or(anchor_right),
                });
            }
            name if name.starts_with("wrap") => {
                spec.unsupported_wrap = Some(name.to_string());
            }
            _ => {}
        }
    }
    spec
}

/// Translate Word's anchored-image wrap metadata into the native obstacle settings.
///
/// Word's `wrapSquare`/`wrapTight`/`wrapThrough`/`wrapTopAndBottom` become
/// `Square`/`Tight`/`Contour`/`Jump`; `wrapNone` and pictures behind text stay `None` (and are
/// still imported as foreground pictures, as before). Missing wrap distances use the model
/// default (`DEFAULT_TEXT_WRAP_DISTANCE_PT`), while distances Word explicitly wrote — including
/// `0` — are preserved, converted from EMU to points and clamped to the model's valid range.
fn anchor_text_wrap(anchor: &AnchorSpec) -> TextWrapSettings {
    let Some(wrap) = anchor.wrap.as_ref() else {
        return TextWrapSettings::default();
    };
    if anchor.behind_text {
        return TextWrapSettings::default();
    }
    let mode = match wrap.mode {
        AnchorWrapMode::None => return TextWrapSettings::default(),
        AnchorWrapMode::Square => TextWrapMode::Square,
        AnchorWrapMode::Tight => TextWrapMode::Tight,
        AnchorWrapMode::Through => TextWrapMode::Contour,
        AnchorWrapMode::TopAndBottom => TextWrapMode::Jump,
    };
    let side = match wrap.wrap_text.as_deref() {
        None | Some("bothsides") => TextWrapSide::BothSides,
        Some("left") => TextWrapSide::LeftSide,
        Some("right") => TextWrapSide::RightSide,
        Some("largest") => TextWrapSide::LargestGap,
        // Unknown flags fall back to both sides; warnings are emitted while parsing the drawing.
        Some(_) => TextWrapSide::BothSides,
    };
    TextWrapSettings {
        mode,
        side,
        top_pt: wrap.top_pt.unwrap_or(DEFAULT_TEXT_WRAP_DISTANCE_PT),
        bottom_pt: wrap.bottom_pt.unwrap_or(DEFAULT_TEXT_WRAP_DISTANCE_PT),
        left_pt: wrap.left_pt.unwrap_or(DEFAULT_TEXT_WRAP_DISTANCE_PT),
        right_pt: wrap.right_pt.unwrap_or(DEFAULT_TEXT_WRAP_DISTANCE_PT),
    }
    .sanitized()
}

/// Warnings that remain valid after wrapping is mapped: the mode is now represented, but exact
/// contour geometry, unknown wrap flags/elements and behind-text stacking still are not.
fn add_anchor_wrap_warnings(anchor: &AnchorSpec, warnings: &mut Warnings) {
    if let Some(name) = &anchor.unsupported_wrap {
        warnings.add(format!(
            "DOCX text wrap element '{name}' is not supported; the picture was imported without text wrapping."
        ));
    }
    let Some(wrap) = anchor.wrap.as_ref() else {
        return;
    };
    if anchor.behind_text || wrap.mode == AnchorWrapMode::None {
        return;
    }
    match wrap.mode {
        AnchorWrapMode::Tight | AnchorWrapMode::Through => {
            let label = if wrap.mode == AnchorWrapMode::Tight {
                "wrapTight"
            } else {
                "wrapThrough"
            };
            warnings.add(format!(
                "DOCX text wrap ('{label}') around a picture is approximated by the picture's bounds/ellipse; the exact wrap contour/through geometry is not preserved."
            ));
        }
        _ => {}
    }
    if let Some(flag) = wrap.wrap_text.as_deref() {
        if !matches!(flag, "bothsides" | "left" | "right" | "largest") {
            warnings.add(format!(
                "DOCX text wrap side flag '{flag}' is not supported; the picture was wrapped on both sides."
            ));
        }
    }
}

fn parse_image_container(container: &XmlNode, anchored: bool) -> Option<ImageSpec> {
    let blip = find_descendant(container, "blip")?;
    let (rid, linked) = if let Some(embed) = blip.attr("embed") {
        (embed.trim().to_string(), false)
    } else {
        let link = blip.attr("link")?;
        (link.trim().to_string(), true)
    };
    if rid.is_empty() {
        return None;
    }
    let (mut width_pt, mut height_pt) = (None, None);
    if let Some(extent) = container.child("extent") {
        let width = extent.attr("cx").and_then(parse_f32);
        let height = extent.attr("cy").and_then(parse_f32);
        if let Some(width) = width {
            let width = width / EMU_PER_POINT;
            if width > 0.01 {
                width_pt = Some(width);
            }
        }
        if let Some(height) = height {
            let height = height / EMU_PER_POINT;
            if height > 0.01 {
                height_pt = Some(height);
            }
        }
    }
    let doc_pr = container.child("docPr");
    let name = doc_pr
        .and_then(|node| node.attr("name"))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("Picture")
        .to_string();
    let descr = doc_pr
        .and_then(|node| node.attr("descr"))
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let title = doc_pr
        .and_then(|node| node.attr("title"))
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let xfrm = find_descendant(container, "xfrm");
    let flip_h = xfrm
        .and_then(|node| node.attr("flipH"))
        .map(|value| parse_toggle(Some(value)))
        .unwrap_or(false);
    let flip_v = xfrm
        .and_then(|node| node.attr("flipV"))
        .map(|value| parse_toggle(Some(value)))
        .unwrap_or(false);
    let anchor = if anchored {
        Some(Box::new(parse_anchor_spec(container)))
    } else {
        None
    };
    Some(ImageSpec {
        rid,
        width_pt,
        height_pt,
        name,
        descr,
        title,
        anchor,
        flip_h,
        flip_v,
        linked,
    })
}

struct PieceExtractor<'a, 's, 'w> {
    styles: &'s Stylesheet,
    base_run: &'s RunProps,
    allow_page_tokens: bool,
    warnings: &'w mut Warnings,
    out: Vec<Piece>,
    fields: Vec<FieldState>,
    textboxes: Vec<&'a XmlNode>,
}

impl<'a, 's, 'w> PieceExtractor<'a, 's, 'w> {
    fn emit(&mut self, piece: Piece) {
        if let Some(field) = self.fields.last_mut() {
            if field.in_result {
                field.result.push(piece);
            }
        } else {
            self.out.push(piece);
        }
    }

    fn finish_field(&self, field: FieldState, is_top_level: bool) -> Vec<Piece> {
        // Only a top-level field is rewritten. A nested field's result is part of its parent's
        // cached value/instruction, and rewriting it there could change what the parent field
        // means; leave nested fields as their cached text instead.
        if self.allow_page_tokens && is_top_level && field_result_is_replaceable(&field.result) {
            if let Some(token) = page_field_token(&field.instr) {
                let props = field
                    .result
                    .iter()
                    .find_map(|piece| match piece {
                        Piece::Text(_, props) => Some(props.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| self.base_run.clone());
                return vec![Piece::Text(token.to_string(), props)];
            }
        }
        field.result
    }

    fn close_field(&mut self) {
        let Some(field) = self.fields.pop() else {
            return;
        };
        let is_top_level = self.fields.is_empty();
        let pieces = self.finish_field(field, is_top_level);
        if let Some(parent) = self.fields.last_mut() {
            if parent.in_result {
                parent.result.extend(pieces);
            }
        } else {
            self.out.extend(pieces);
        }
    }

    fn flush_open_fields(&mut self) {
        while !self.fields.is_empty() {
            self.close_field();
        }
    }

    fn walk_paragraph_children(&mut self, node: &'a XmlNode) {
        for child in expand_children(node) {
            match child.name.as_str() {
                "r" => self.walk_run(child),
                "hyperlink" => {
                    self.warnings.add(
                        "Hyperlinks were imported as plain text; link targets are not preserved.",
                    );
                    self.walk_paragraph_children(child);
                }
                "smartTag" | "ins" | "moveTo" | "customXml" | "dir" | "bdo" | "sdtContent" => {
                    self.walk_paragraph_children(child);
                }
                "sdt" => {
                    if let Some(content) = child.child("sdtContent") {
                        self.walk_paragraph_children(content);
                    }
                }
                "fldSimple" => self.walk_simple_field(child),
                "oMath" | "oMathPara" => {
                    let mut text = String::new();
                    extract_math_text(child, &mut text);
                    self.warnings.add(
                        "Equations (Word math) were imported as plain text; equation layout is not represented.",
                    );
                    if !text.is_empty() {
                        self.emit(Piece::Text(text, self.base_run.clone()));
                    }
                }
                "del" | "moveFrom" => {
                    self.warnings
                        .add("Tracked deletions were omitted; tracked insertions were kept.");
                }
                "pPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr" | "commentRangeStart"
                | "commentRangeEnd" | "permStart" | "permEnd" | "sectPr" | "commentReference"
                | "drawing" | "pict" | "object" => {}
                _ => {
                    // Unknown wrapper (for example a newer run container): descend to keep its
                    // text rather than silently dropping it.
                    self.walk_paragraph_children(child);
                }
            }
        }
    }

    fn walk_simple_field(&mut self, node: &'a XmlNode) {
        // Treat a simple field like a complex field whose result is its element content. That
        // keeps nested fields/simple fields on the same stack-based path and lets the cached
        // result be validated before it is replaced by a token.
        self.fields.push(FieldState {
            instr: node.attr("instr").unwrap_or("").to_string(),
            in_result: true,
            result: Vec::new(),
        });
        self.walk_paragraph_children(node);
        self.close_field();
    }

    fn walk_run(&mut self, run: &'a XmlNode) {
        let mut props = self.base_run.clone();
        if let Some(rpr) = run.child("rPr") {
            if let Some(rstyle) = rpr.child("rStyle").and_then(|node| node.attr("val")) {
                for style in self.styles.style_chain(rstyle.trim()) {
                    merge_run_props(&mut props, &style.run);
                }
            }
            let direct = parse_run_props(rpr, &self.styles.theme);
            merge_run_props(&mut props, &direct);
        }
        if props.hidden == Some(true) {
            return;
        }
        if props.superscript == Some(true) {
            self.warnings.add(
                "Superscript/subscript formatting is not represented; those runs were imported as normal text.",
            );
        }
        if props.caps == Some(true) {
            self.warnings.add(
                "All-caps/small-caps formatting is not represented; the original letter case was kept.",
            );
        }
        for child in expand_children(run) {
            match child.name.as_str() {
                "rPr" => {}
                "t" => {
                    if !child.text.is_empty() {
                        self.emit(Piece::Text(child.text.clone(), props.clone()));
                    }
                }
                "tab" => {
                    self.warnings.add(
                        "Tab characters were expanded to four spaces; custom tab stops are not preserved.",
                    );
                    self.emit(Piece::Text("    ".to_string(), props.clone()));
                }
                "br" => {
                    let kind = child
                        .attr("type")
                        .unwrap_or("textWrapping")
                        .trim()
                        .to_ascii_lowercase();
                    match kind.as_str() {
                        "page" => self.emit(Piece::PageBreak),
                        "column" => self.emit(Piece::ColumnBreak),
                        _ => self.emit(Piece::Text("\n".to_string(), props.clone())),
                    }
                }
                "cr" => self.emit(Piece::Text("\n".to_string(), props.clone())),
                "noBreakHyphen" => {
                    self.emit(Piece::Text("\u{2011}".to_string(), props.clone()));
                }
                "softHyphen" => {}
                "sym" => {
                    if let Some(character) = child
                        .attr("char")
                        .and_then(|value| u32::from_str_radix(value.trim(), 16).ok())
                        .and_then(char::from_u32)
                    {
                        self.emit(Piece::Text(character.to_string(), props.clone()));
                    }
                }
                "drawing" => self.process_drawing(child),
                "pict" => self.process_vml(child),
                "object" => {
                    self.warnings
                        .add("Embedded OLE objects are not supported and were skipped.");
                }
                "fldChar" => match child.attr("fldCharType").unwrap_or("") {
                    "begin" => self.fields.push(FieldState::default()),
                    "separate" => {
                        if let Some(field) = self.fields.last_mut() {
                            field.in_result = true;
                        }
                    }
                    "end" => self.close_field(),
                    _ => {}
                },
                "instrText" => {
                    if let Some(field) = self.fields.last_mut() {
                        if !field.in_result {
                            field.instr.push_str(&child.text);
                        }
                    }
                }
                "delText" => {}
                "footnoteReference" => {
                    if let Some(id) = child.attr("id") {
                        self.emit(Piece::Footnote {
                            id: id.trim().to_string(),
                            endnote: false,
                        });
                    }
                }
                "endnoteReference" => {
                    if let Some(id) = child.attr("id") {
                        self.emit(Piece::Footnote {
                            id: id.trim().to_string(),
                            endnote: true,
                        });
                    }
                }
                "commentReference"
                | "lastRenderedPageBreak"
                | "annotationRef"
                | "pgNum"
                | "separator"
                | "continuationSeparator" => {}
                _ => {}
            }
        }
    }

    fn process_drawing(&mut self, node: &'a XmlNode) {
        let mut textboxes = Vec::new();
        collect_textbox_roots(node, &mut textboxes);
        let mut recognized = !textboxes.is_empty();
        self.textboxes.extend(textboxes);
        if find_descendant(node, "chart").is_some() {
            self.warnings
                .add("Charts are not supported; the chart graphic was skipped.");
            recognized = true;
        }
        if let Some(rel_ids) = find_descendant(node, "relIds") {
            if let Some(rid) = rel_ids
                .attr("dm")
                .or_else(|| rel_ids.attr("lo"))
                .or_else(|| rel_ids.attr("qs"))
                .or_else(|| rel_ids.attr("cs"))
            {
                self.emit(Piece::SmartArt {
                    rid: rid.trim().to_string(),
                });
            }
            recognized = true;
        }
        for container in expand_children(node) {
            if container.name != "inline" && container.name != "anchor" {
                continue;
            }
            let anchored = container.name == "anchor";
            if let Some(spec) = parse_image_container(container, anchored) {
                if let Some(anchor) = &spec.anchor {
                    add_anchor_wrap_warnings(anchor, self.warnings);
                    if anchor.behind_text {
                        self.warnings.add(
                            "Images placed behind text are not supported; those images were placed as normal foreground images.",
                        );
                    }
                }
                self.emit(Piece::Image(spec));
                recognized = true;
            }
        }
        if !recognized {
            self.warnings.add(
                "Word shapes/drawings without supported content (pictures, text or charts) were skipped.",
            );
        }
    }

    fn process_vml(&mut self, node: &'a XmlNode) {
        let mut textboxes = Vec::new();
        collect_textbox_roots(node, &mut textboxes);
        let mut recognized = !textboxes.is_empty();
        self.textboxes.extend(textboxes);
        if let Some(image_data) = find_descendant(node, "imagedata") {
            if let Some(rid) = image_data.attr("id") {
                let style = find_descendant(node, "shape")
                    .and_then(|shape| shape.attr("style"))
                    .unwrap_or("");
                let (width_pt, height_pt) = parse_vml_style_size(style);
                self.emit(Piece::Image(ImageSpec {
                    rid: rid.trim().to_string(),
                    width_pt,
                    height_pt,
                    name: "VML Picture".to_string(),
                    descr: String::new(),
                    title: String::new(),
                    anchor: None,
                    flip_h: false,
                    flip_v: false,
                    linked: false,
                }));
                if style
                    .to_ascii_lowercase()
                    .replace(' ', "")
                    .contains("position:absolute")
                {
                    self.warnings.add(
                        "VML images with absolute positioning were imported as inline images; their original position is approximated.",
                    );
                }
                recognized = true;
            }
        }
        if !recognized {
            self.warnings
                .add("Word/VML shapes without an embedded picture or text box were skipped.");
        }
    }
}

fn extract_paragraph_pieces<'a>(
    paragraph: &'a XmlNode,
    base_run: &RunProps,
    styles: &Stylesheet,
    allow_page_tokens: bool,
    warnings: &mut Warnings,
) -> ParagraphExtraction<'a> {
    let mut extractor = PieceExtractor {
        styles,
        base_run,
        allow_page_tokens,
        warnings,
        out: Vec::new(),
        fields: Vec::new(),
        textboxes: Vec::new(),
    };
    extractor.walk_paragraph_children(paragraph);
    extractor.flush_open_fields();
    ParagraphExtraction {
        pieces: extractor.out,
        textboxes: extractor.textboxes,
    }
}

// ============================================================================
// Model construction helpers
// ============================================================================

fn overrides_between(base: &ResolvedRun, target: &ResolvedRun) -> CharacterStyleOverrides {
    CharacterStyleOverrides {
        font_family: (target.font_family != base.font_family).then(|| target.font_family.clone()),
        font_size: ((target.font_size - base.font_size).abs() > 0.001).then_some(target.font_size),
        font_scale: None,
        tracking_pt: None,
        word_spacing_pt: None,
        baseline_shift_pt: None,
        color: (target.color != base.color).then_some(target.color),
        bold: (target.bold != base.bold).then_some(target.bold),
        italic: (target.italic != base.italic).then_some(target.italic),
        underline: (target.underline != base.underline).then_some(target.underline),
        strikethrough: (target.strikethrough != base.strikethrough).then_some(target.strikethrough),
    }
}

fn describe_overrides(overrides: &CharacterStyleOverrides) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(bold) = overrides.bold {
        parts.push(if bold { "Bold" } else { "Not Bold" }.to_string());
    }
    if let Some(italic) = overrides.italic {
        parts.push(if italic { "Italic" } else { "Not Italic" }.to_string());
    }
    if let Some(underline) = overrides.underline {
        parts.push(
            if underline {
                "Underline"
            } else {
                "No Underline"
            }
            .to_string(),
        );
    }
    if let Some(strike) = overrides.strikethrough {
        parts.push(
            if strike {
                "Strikethrough"
            } else {
                "No Strikethrough"
            }
            .to_string(),
        );
    }
    if let Some(family) = &overrides.font_family {
        let family: String = family.chars().take(32).collect();
        parts.push(family);
    }
    if let Some(size) = overrides.font_size {
        parts.push(format!("{size:.1}pt"));
    }
    if let Some(color) = overrides.color {
        parts.push(format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2]));
    }
    if parts.is_empty() {
        "DOCX Character Style".to_string()
    } else {
        format!("DOCX {}", parts.join(" "))
    }
}

/// Single construction point for imported text frames. Height/auto-size policy (`artistic`,
/// `auto_size`) lives here so the lead can switch imported paragraphs to `FitHeight` later.
#[allow(clippy::too_many_arguments)]
fn make_text_frame_payload(
    text: String,
    style: TextStyle,
    runs: Vec<TextStyleRun>,
    paragraph_style_id: Option<u64>,
    columns: usize,
    padding_pt: [f32; 4],
    vertical_align: VerticalAlign,
    first_line_indent_pt: f32,
) -> ElementPayload {
    ElementPayload::TextFrame {
        text,
        style,
        columns,
        column_gutter_pt: 0.0,
        padding_pt,
        vertical_align,
        is_overset: false,
        paragraph_style_id,
        runs,
        hyphenate: false,
        flow_prev: None,
        flow_next: None,
        artistic: false,
        auto_size: TextAutoSize::Fixed,
        first_line_indent_pt,
        text_path: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn make_picture_element(
    id: ElementId,
    name: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    spec: &ImageSpec,
    asset: &AssetInfo,
) -> LayoutElement {
    let dpi = match asset.px_size {
        Some((pixel_width, pixel_height)) => {
            let in_w = (width / 72.0).max(0.01);
            let in_h = (height / 72.0).max(0.01);
            let dpi = (pixel_width as f32 / in_w)
                .min(pixel_height as f32 / in_h)
                .round();
            if dpi.is_finite() && dpi >= 1.0 {
                dpi as u32
            } else {
                1
            }
        }
        None => 300,
    };
    let caption = if !spec.descr.trim().is_empty() {
        spec.descr.clone()
    } else if !spec.name.trim().is_empty() && spec.name != "Picture" {
        spec.name.clone()
    } else {
        asset.display_name.clone()
    };
    // Only Word's real Alt Text fields become alt text: the Description (`wp:docPr/@descr`)
    // first, else the Title (`wp:docPr/@title`). The picture name, asset filename and caption
    // fallbacks above are NOT accessibility descriptions, so an image with neither imports with
    // empty alt text (and preflight can prompt the author).
    let alt_text = if !spec.descr.trim().is_empty() {
        spec.descr.trim().to_string()
    } else {
        spec.title.trim().to_string()
    };
    LayoutElement {
        id,
        name,
        x,
        y,
        width,
        height,
        rotation_deg: 0.0,
        opacity: 1.0,
        locked: false,
        visible: true,
        layer_id: 1,
        text_wrap: TextWrapSettings::default(),
        payload: ElementPayload::PictureFrame {
            asset_name: asset.file_name.clone(),
            image_path: Some(asset.path_string.clone()),
            effective_dpi: dpi,
            caption,
            alt_text,
            decorative: false,
            fill: FillStyle::None,
            stroke: StrokeStyle {
                color: [175, 185, 200, 255],
                width: 0.0,
                ..StrokeStyle::default()
            },
            corner_radius: 0.0,
            shadow: ShadowEffect::default(),
            crop: ImageCrop::default(),
            color_mode: ImageColorMode::Original,
            flip_h: spec.flip_h,
            flip_v: spec.flip_v,
            lock_aspect_ratio: true,
            adjustments: Default::default(),
        },
        smart_connector: None,

        vector_path: None,
    }
}

fn image_size_for(
    spec: &ImageSpec,
    asset: &AssetInfo,
    available_width: f32,
    available_height: f32,
) -> (f32, f32) {
    let pixel_aspect = asset
        .px_size
        .map(|(width, height)| width as f32 / height.max(1) as f32);
    let (mut width, mut height) = match (spec.width_pt, spec.height_pt) {
        (Some(width), Some(height)) if width > 0.05 && height > 0.05 => (width, height),
        (Some(width), _) if width > 0.05 => (width, width / pixel_aspect.unwrap_or(1.5)),
        (_, Some(height)) if height > 0.05 => (height * pixel_aspect.unwrap_or(1.5), height),
        _ => match asset.px_size {
            Some((pixel_width, pixel_height)) => {
                (pixel_width as f32 * 0.75, pixel_height as f32 * 0.75)
            }
            None => (240.0, 160.0),
        },
    };
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        width = 240.0;
        height = 160.0;
    }
    let available_width = available_width.max(4.0);
    let available_height = available_height.max(4.0);
    let scale = (available_width / width)
        .min(available_height / height)
        .clamp(0.001_f32, 1.0_f32);
    (width * scale, height * scale)
}

fn anchor_position(
    base: f32,
    range: f32,
    size: f32,
    offset: Option<f32>,
    align: Option<&str>,
) -> f32 {
    if let Some(offset) = offset {
        return base + offset;
    }
    match align.unwrap_or("left") {
        "center" | "middle" => base + (range - size).max(0.0) * 0.5,
        "right" | "end" | "bottom" => base + (range - size).max(0.0),
        _ => base,
    }
}

fn clamp_anchor_position(value: f32, page_extent: f32, size: f32) -> f32 {
    let max = (page_extent - size.min(page_extent)).max(0.0);
    value.clamp(0.0, max)
}

fn sanitize_asset_stem(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= 60 {
            break;
        }
    }
    let trimmed = out.trim_matches(|ch| ch == '.' || ch == '_');
    if trimmed.is_empty() {
        "image".to_string()
    } else {
        trimmed.to_string()
    }
}

// ============================================================================
// Importer state
// ============================================================================

#[derive(Clone, Debug)]
struct AssetInfo {
    path_string: String,
    px_size: Option<(u32, u32)>,
    file_name: String,
    display_name: String,
}

struct Importer<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    styles: Stylesheet,
    numbering: Numbering,
    numbering_state: NumberingState,
    rels: Rels,
    doc: PublisherDocument,
    flow: FlowState,
    assets_dir: PathBuf,
    assets_ready: bool,
    assets_failed: bool,
    asset_cache: HashMap<String, Option<AssetInfo>>,
    asset_paths: Vec<PathBuf>,
    asset_counter: usize,
    warnings: Warnings,
    max_pages: usize,
    page_limit_hit: bool,
    element_limit_hit: bool,
    page_limit_warned: bool,
    elements_created: usize,
    paragraph_counter: u64,
    table_counter: u64,
    image_counter: u64,
    master_counter: u64,
    char_style_cache: HashMap<String, u64>,
    footnote_texts: HashMap<String, String>,
    endnote_texts: HashMap<String, String>,
    footnote_order: Vec<String>,
    endnote_order: Vec<String>,
    footnote_index: HashMap<String, usize>,
    endnote_index: HashMap<String, usize>,
}

impl<'a> Importer<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        archive: ZipArchive<Cursor<&'a [u8]>>,
        styles: Stylesheet,
        numbering: Numbering,
        rels: Rels,
        doc: PublisherDocument,
        flow: FlowState,
        assets_dir: PathBuf,
        max_pages: usize,
        warnings: Warnings,
        footnote_texts: HashMap<String, String>,
        endnote_texts: HashMap<String, String>,
    ) -> Self {
        Importer {
            archive,
            styles,
            numbering,
            numbering_state: NumberingState::default(),
            rels,
            doc,
            flow,
            assets_dir,
            assets_ready: false,
            assets_failed: false,
            asset_cache: HashMap::new(),
            asset_paths: Vec::new(),
            asset_counter: 0,
            warnings,
            max_pages,
            page_limit_hit: false,
            element_limit_hit: false,
            page_limit_warned: false,
            elements_created: 0,
            paragraph_counter: 0,
            table_counter: 0,
            image_counter: 0,
            master_counter: 0,
            char_style_cache: HashMap::new(),
            footnote_texts,
            endnote_texts,
            footnote_order: Vec::new(),
            endnote_order: Vec::new(),
            footnote_index: HashMap::new(),
            endnote_index: HashMap::new(),
        }
    }

    fn stop_import(&self) -> bool {
        self.page_limit_hit || self.element_limit_hit
    }

    fn page_has_content(&self) -> bool {
        self.doc
            .pages
            .get(self.flow.page_idx)
            .map(|page| !page.elements.is_empty())
            .unwrap_or(false)
    }

    fn new_page(&mut self) -> bool {
        if self.doc.pages.len() >= self.max_pages {
            self.page_limit_hit = true;
            if !self.page_limit_warned {
                self.warnings.add(format!(
                    "The document exceeds the import limit of {} page(s); remaining content was skipped.",
                    self.max_pages
                ));
                self.page_limit_warned = true;
            }
            return false;
        }
        let next_id = self
            .doc
            .pages
            .iter()
            .map(|page| page.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        let number = self.doc.pages.len() + 1;
        self.doc
            .pages
            .push(DocumentPage::new(next_id, format!("Page {number}")));
        self.flow.page_idx = self.doc.pages.len() - 1;
        self.flow.column = 0;
        self.flow.y = self.flow.top;
        true
    }

    fn advance_column(&mut self) {
        if self.stop_import() {
            return;
        }
        if self.flow.column + 1 < self.flow.columns.max(1) {
            self.flow.column += 1;
            self.flow.y = self.flow.top;
        } else if self.page_has_content() {
            self.new_page();
        } else {
            self.flow.column = 0;
            self.flow.y = self.flow.top;
        }
    }

    fn hard_page_break(&mut self) {
        if self.stop_import() {
            return;
        }
        if self.page_has_content() {
            self.new_page();
        } else {
            self.flow.column = 0;
            self.flow.y = self.flow.top;
        }
    }

    fn ensure_page_parity(&mut self, odd: bool) {
        self.hard_page_break();
        if self.stop_import() {
            return;
        }
        let page_number = self.doc.pages.len();
        if (page_number % 2 == 1) != odd {
            self.new_page();
        }
    }

    fn place_flow(&mut self, height: f32, before: f32, after: f32) -> Option<FlowPlacement> {
        if self.stop_import() {
            return None;
        }
        let height = if height.is_finite() {
            height.max(0.0)
        } else {
            0.0
        };
        let before = if before.is_finite() {
            before.max(0.0)
        } else {
            0.0
        };
        let after = if after.is_finite() {
            after.max(0.0)
        } else {
            0.0
        };
        let top = self.flow.top;
        let mut y = self.flow.y;
        if y > top + 0.01 {
            y += before;
        }
        if y > top + 0.01 && y + height > self.flow.bottom + 0.01 {
            self.advance_column();
            if self.page_limit_hit {
                return None;
            }
            y = self.flow.y;
        }
        let placement = FlowPlacement {
            page_idx: self.flow.page_idx,
            x: self.flow.column_x(),
            y,
        };
        self.flow.y = y + height + after;
        Some(placement)
    }

    fn allocate_element_id(&mut self) -> Option<u64> {
        if self.elements_created >= MAX_IMPORT_ELEMENTS {
            if !self.element_limit_hit {
                self.element_limit_hit = true;
                self.warnings.add(format!(
                    "The document exceeds the import limit of {MAX_IMPORT_ELEMENTS} layout elements; remaining content was skipped."
                ));
            }
            return None;
        }
        let id = self.doc.next_element_id.max(1);
        self.doc.next_element_id = id.saturating_add(1);
        self.elements_created += 1;
        Some(id)
    }

    fn add_element(&mut self, page_idx: usize, element: LayoutElement) {
        if let Some(page) = self.doc.pages.get_mut(page_idx) {
            page.elements.insert(element.id, element);
        }
    }

    fn plain_text_style(&self, size: f32, bold: bool) -> TextStyle {
        TextStyle {
            font_family: self.styles.default_font.clone(),
            font_size: size,
            line_height_factor: DEFAULT_LINE_HEIGHT_FACTOR,
            color: [0, 0, 0, 255],
            align: HorizontalAlign::Left,
            bold,
            ..TextStyle::default()
        }
    }

    fn paragraph_style_id_for(&mut self, format: &ParagraphFormat) -> Option<u64> {
        let key = format.style_key.as_ref()?;
        let name = format
            .style_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| key.clone());
        let resolved = ResolvedRun::from_props(
            &format.style_run,
            &self.styles.default_font,
            self.styles.default_size,
        );
        let style = text_style_from_resolved(&resolved, &format.style_para);
        let id = self.doc.upsert_text_style(&name, &style);
        if id == 0 {
            self.warnings.add(
                "The named paragraph-style limit was reached; additional Word paragraph styles were imported as direct formatting only.",
            );
            None
        } else {
            Some(id)
        }
    }

    fn character_style_id(&mut self, overrides: &CharacterStyleOverrides) -> Option<u64> {
        if *overrides == CharacterStyleOverrides::default() {
            return None;
        }
        let key = serde_json::to_string(overrides).unwrap_or_default();
        if let Some(id) = self.char_style_cache.get(&key) {
            return if *id == 0 { None } else { Some(*id) };
        }
        let description = describe_overrides(overrides);
        let mut name = description.clone();
        let mut suffix = 2usize;
        while self
            .doc
            .character_styles
            .iter()
            .any(|style| style.name == name)
        {
            name = format!("{description} {suffix}");
            suffix += 1;
            if suffix > 1_000 {
                break;
            }
        }
        let id = self.doc.upsert_character_style(&name, overrides);
        if id == 0 {
            self.warnings.add(
                "The named character-style limit was reached; additional Word inline formatting was approximated.",
            );
            self.char_style_cache.insert(key, 0);
            None
        } else {
            self.char_style_cache.insert(key, id);
            Some(id)
        }
    }

    fn build_text_runs(
        &mut self,
        pieces: &[(String, RunProps)],
        base_resolved: &ResolvedRun,
    ) -> Vec<TextStyleRun> {
        let default_font = self.styles.default_font.clone();
        let default_size = self.styles.default_size;
        let mut runs: Vec<TextStyleRun> = Vec::new();
        let mut offset = 0usize;
        for (piece_text, props) in pieces {
            let start = offset;
            offset += piece_text.len();
            if piece_text.is_empty() {
                continue;
            }
            let target = ResolvedRun::from_props(props, &default_font, default_size);
            let overrides = overrides_between(base_resolved, &target);
            if let Some(style_id) = self.character_style_id(&overrides) {
                if let Some(last) = runs.last_mut() {
                    if last.style_id == style_id && last.end == start {
                        last.end = offset;
                        continue;
                    }
                }
                runs.push(TextStyleRun {
                    start,
                    end: offset,
                    style_id,
                });
            }
        }
        runs
    }

    fn note_marker(&mut self, id: &str, endnote: bool) -> String {
        let existing = if endnote {
            self.endnote_index.get(id).copied()
        } else {
            self.footnote_index.get(id).copied()
        };
        if let Some(index) = existing {
            return format!("[{index}]");
        }
        let index = if endnote {
            let index = self.endnote_order.len() + 1;
            self.endnote_order.push(id.to_string());
            self.endnote_index.insert(id.to_string(), index);
            index
        } else {
            let index = self.footnote_order.len() + 1;
            self.footnote_order.push(id.to_string());
            self.footnote_index.insert(id.to_string(), index);
            index
        };
        format!("[{index}]")
    }

    fn ensure_asset(&mut self, spec: &ImageSpec) -> Option<AssetInfo> {
        if spec.linked {
            self.warnings.add(
                "Images linked to external files are not embedded in the DOCX and were skipped.",
            );
            return None;
        }
        let Some(rel) = self.rels.get(&spec.rid).cloned() else {
            self.warnings.add(
                "An image reference could not be resolved (missing relationship); the image was skipped.",
            );
            return None;
        };
        if rel.external {
            self.warnings.add(
                "Images linked to external files are not embedded in the DOCX and were skipped.",
            );
            return None;
        }
        let target = resolve_part_target("word", &rel.target);
        if let Some(cached) = self.asset_cache.get(&target) {
            return cached.clone();
        }
        let extracted = self.extract_asset(&target);
        self.asset_cache.insert(target, extracted.clone());
        extracted
    }

    fn extract_asset(&mut self, target: &str) -> Option<AssetInfo> {
        if !self.assets_ready && !self.assets_failed {
            match std::fs::create_dir_all(&self.assets_dir) {
                Ok(()) => self.assets_ready = true,
                Err(_) => {
                    self.assets_failed = true;
                    self.warnings.add(
                        "The image asset folder could not be created; embedded images were not extracted.",
                    );
                }
            }
        }
        if self.assets_failed {
            return None;
        }
        let bytes = match read_zip_part(&mut self.archive, target, MAX_MEDIA_PART_BYTES) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                self.warnings.add(
                    "An image referenced by the document is missing from the DOCX archive and was skipped.",
                );
                return None;
            }
            Err(_) => {
                self.warnings.add(
                    "An embedded image could not be read from the DOCX archive and was skipped.",
                );
                return None;
            }
        };
        let extension = Path::new(target)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let by_extension = match extension.as_str() {
            "png" => Some(image::ImageFormat::Png),
            "jpg" | "jpeg" => Some(image::ImageFormat::Jpeg),
            "gif" => Some(image::ImageFormat::Gif),
            "bmp" => Some(image::ImageFormat::Bmp),
            "tif" | "tiff" => Some(image::ImageFormat::Tiff),
            "webp" => Some(image::ImageFormat::WebP),
            _ => None,
        };
        // Prefer the sniffed format when it is one we support (corrects a wrong file extension);
        // fall back to the extension so a damaged but extension-supported image is still placed
        // with a best-effort DPI rather than being dropped.
        let sniffed = match image::guess_format(&bytes) {
            Ok(image::ImageFormat::Png) => Some(image::ImageFormat::Png),
            Ok(image::ImageFormat::Jpeg) => Some(image::ImageFormat::Jpeg),
            Ok(image::ImageFormat::Gif) => Some(image::ImageFormat::Gif),
            Ok(image::ImageFormat::Bmp) => Some(image::ImageFormat::Bmp),
            Ok(image::ImageFormat::Tiff) => Some(image::ImageFormat::Tiff),
            Ok(image::ImageFormat::WebP) => Some(image::ImageFormat::WebP),
            _ => None,
        };
        let format = sniffed.or(by_extension);
        let Some(format) = format else {
            let label = if extension.is_empty() {
                "unknown".to_string()
            } else {
                extension
            };
            self.warnings.add(format!(
                "Unsupported image format '{label}'; the image was skipped."
            ));
            return None;
        };
        let px_size = image::ImageReader::with_format(Cursor::new(bytes.as_slice()), format)
            .into_dimensions()
            .ok()
            .filter(|(width, height)| *width > 0 && *height > 0);

        self.asset_counter += 1;
        let source_stem = Path::new(target)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("image");
        let extension = format.extensions_str().first().copied().unwrap_or("png");
        let file_name = format!(
            "img_{:04}_{}.{}",
            self.asset_counter,
            sanitize_asset_stem(source_stem),
            extension
        );
        let path = self.assets_dir.join(&file_name);
        if std::fs::write(&path, &bytes).is_err() {
            self.warnings.add(
                "An extracted image could not be written to the asset folder; the image was skipped.",
            );
            return None;
        }
        let display_name = Path::new(target)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image")
            .to_string();
        let path_string = path.to_string_lossy().into_owned();
        self.asset_paths.push(path.clone());
        Some(AssetInfo {
            path_string,
            px_size,
            file_name,
            display_name,
        })
    }

    fn emit_plain_flow_paragraph(
        &mut self,
        text: &str,
        size: f32,
        bold: bool,
        before: f32,
        after: f32,
    ) -> bool {
        if self.stop_import() {
            return false;
        }
        let style = self.plain_text_style(size, bold);
        let width = self.flow.column_width().max(24.0);
        let height = paragraph_frame_height(text, &style, width, [0.0; 4]);
        let Some(placement) = self.place_flow(height, before, 0.0) else {
            return false;
        };
        let Some(id) = self.allocate_element_id() else {
            return false;
        };
        self.paragraph_counter += 1;
        let element = LayoutElement {
            id,
            name: format!("Word Text {}", self.paragraph_counter),
            x: placement.x,
            y: placement.y,
            width,
            height,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: TextWrapSettings::default(),
            payload: make_text_frame_payload(
                text.to_string(),
                style,
                Vec::new(),
                None,
                1,
                [0.0; 4],
                VerticalAlign::Top,
                0.0,
            ),
            smart_connector: None,

            vector_path: None,
        };
        self.add_element(placement.page_idx, element);
        self.flow.y += after.max(0.0);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn flush_text_segment(
        &mut self,
        segment: &mut Vec<(String, RunProps)>,
        base_resolved: &ResolvedRun,
        base_style: &TextStyle,
        para: &ParaProps,
        first_item: &mut bool,
        before: f32,
        paragraph_style: Option<u64>,
    ) -> bool {
        if segment.is_empty() {
            return false;
        }
        let pieces = std::mem::take(segment);
        let mut text = String::new();
        for (piece_text, _) in &pieces {
            text.push_str(piece_text);
        }
        if text.is_empty() {
            return false;
        }
        let runs = self.build_text_runs(&pieces, base_resolved);
        let column_width = self.flow.column_width();
        let (left_indent, right_indent) = effective_indents(para, column_width);
        let (x_offset, width, padding, first_line_indent_pt) =
            paragraph_frame_indent_geometry(para, left_indent, right_indent, column_width);
        let height = paragraph_frame_height(&text, base_style, width, padding);
        let spacing_before = if *first_item { before } else { 0.0 };
        let Some(placement) = self.place_flow(height, spacing_before, 0.0) else {
            return false;
        };
        let Some(id) = self.allocate_element_id() else {
            return false;
        };
        self.paragraph_counter += 1;
        let x = placement.x + x_offset;
        let element = LayoutElement {
            id,
            name: format!("Word Paragraph {}", self.paragraph_counter),
            x,
            y: placement.y,
            width,
            height,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: TextWrapSettings::default(),
            payload: make_text_frame_payload(
                text,
                base_style.clone(),
                runs,
                paragraph_style,
                1,
                padding,
                VerticalAlign::Top,
                first_line_indent_pt,
            ),
            smart_connector: None,

            vector_path: None,
        };
        self.add_element(placement.page_idx, element);
        *first_item = false;
        true
    }

    fn place_inline_image(&mut self, spec: &ImageSpec, para: &ParaProps, before: f32) -> bool {
        let Some(asset) = self.ensure_asset(spec) else {
            return false;
        };
        if self.stop_import() {
            return false;
        }
        let column_width = self.flow.column_width();
        let (left_indent, right_indent) = effective_indents(para, column_width);
        let available_width = (column_width - left_indent - right_indent).max(24.0);
        let available_height = (self.flow.bottom - self.flow.top).max(24.0);
        let (width, height) = image_size_for(spec, &asset, available_width, available_height);
        let Some(placement) = self.place_flow(height, before, INLINE_IMAGE_GAP_PT) else {
            return false;
        };
        let Some(id) = self.allocate_element_id() else {
            return false;
        };
        self.image_counter += 1;
        let align_offset = match para.align.unwrap_or(HorizontalAlign::Left) {
            HorizontalAlign::Center => (available_width - width).max(0.0) * 0.5,
            HorizontalAlign::Right => (available_width - width).max(0.0),
            _ => 0.0,
        };
        let element = make_picture_element(
            id,
            format!("Word Image {} ({})", self.image_counter, asset.display_name),
            placement.x + left_indent + align_offset,
            placement.y,
            width,
            height,
            spec,
            &asset,
        );
        self.add_element(placement.page_idx, element);
        true
    }

    fn place_anchored_image(
        &mut self,
        spec: &ImageSpec,
        anchor: &AnchorSpec,
        paragraph_start_y: f32,
    ) {
        if self.stop_import() {
            return;
        }
        let Some(asset) = self.ensure_asset(spec) else {
            return;
        };
        let available_width = (self.flow.page_w - 4.0).max(24.0);
        let available_height = (self.flow.page_h - 4.0).max(24.0);
        let (width, height) = image_size_for(spec, &asset, available_width, available_height);
        let column_width = self.flow.column_width();
        let column_x = self.flow.column_x();
        let (h_base, h_range) = match anchor.h_relative.as_str() {
            "page" => (0.0, self.flow.page_w),
            "margin" | "leftmargin" | "rightmargin" | "insidemargin" | "outsidemargin" => {
                (self.flow.content_left, self.flow.content_width)
            }
            _ => (column_x, column_width),
        };
        let x = clamp_anchor_position(
            anchor_position(
                h_base,
                h_range,
                width,
                anchor.h_offset_pt,
                anchor.h_align.as_deref(),
            ),
            self.flow.page_w,
            width,
        );
        let (v_base, v_range) = match anchor.v_relative.as_str() {
            "page" => (0.0, self.flow.page_h),
            "margin" | "topmargin" | "bottommargin" | "insidemargin" | "outsidemargin" => {
                (self.flow.top, (self.flow.bottom - self.flow.top).max(0.0))
            }
            _ => (
                paragraph_start_y,
                (self.flow.bottom - paragraph_start_y).max(0.0),
            ),
        };
        let y = clamp_anchor_position(
            anchor_position(
                v_base,
                v_range,
                height,
                anchor.v_offset_pt,
                anchor.v_align.as_deref(),
            ),
            self.flow.page_h,
            height,
        );
        let Some(id) = self.allocate_element_id() else {
            return;
        };
        self.image_counter += 1;
        let mut element = make_picture_element(
            id,
            format!("Word Image {} ({})", self.image_counter, asset.display_name),
            x,
            y,
            width,
            height,
            spec,
            &asset,
        );
        element.text_wrap = anchor_text_wrap(anchor);
        self.add_element(self.flow.page_idx, element);
    }

    fn smartart_texts(&mut self, rid: &str) -> Vec<String> {
        let Some(rel) = self.rels.get(rid).cloned() else {
            self.warnings
                .add("A SmartArt graphic reference could not be resolved and was skipped.");
            return Vec::new();
        };
        if rel.external {
            self.warnings
                .add("SmartArt graphics linked to external files were skipped.");
            return Vec::new();
        }
        let target = resolve_part_target("word", &rel.target);
        let bytes = match read_zip_part(&mut self.archive, &target, MAX_XML_PART_BYTES) {
            Ok(Some(bytes)) => bytes,
            _ => {
                self.warnings
                    .add("SmartArt diagram data could not be read; the graphic was skipped.");
                return Vec::new();
            }
        };
        let Ok(dom) = build_xml_dom(&bytes, MAX_XML_NODES) else {
            self.warnings
                .add("SmartArt diagram data is malformed; the graphic was skipped.");
            return Vec::new();
        };
        let mut texts = Vec::new();
        collect_text_values(&dom, "t", &mut texts);
        texts
            .into_iter()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .take(200)
            .collect()
    }

    fn smartart_plain_text(&mut self, rid: &str) -> String {
        self.smartart_texts(rid).join("\n")
    }

    fn emit_smartart_text(&mut self, rid: &str) {
        let texts = self.smartart_texts(rid);
        if texts.is_empty() {
            self.warnings
                .add("A SmartArt graphic had no readable text and was skipped.");
            return;
        }
        self.warnings.add(
            "SmartArt graphics were imported as plain text; layout, shapes and colours are not preserved.",
        );
        for text in texts {
            if self.stop_import() {
                break;
            }
            self.emit_plain_flow_paragraph(&text, 11.0, false, 0.0, 2.0);
        }
    }

    fn process_block_container(&mut self, container: &XmlNode, depth: usize) {
        for block in expand_children(container) {
            if self.stop_import() {
                break;
            }
            match block.name.as_str() {
                "p" => self.process_paragraph(block, depth),
                "tbl" => self.process_table(block, depth),
                "sdt" => {
                    if let Some(content) = block.child("sdtContent") {
                        self.process_block_container(content, depth);
                    }
                }
                "customXml" | "ins" | "moveTo" | "smartTag" => {
                    self.process_block_container(block, depth);
                }
                "del" | "moveFrom" => {}
                _ => {}
            }
        }
    }

    fn process_paragraph(&mut self, paragraph: &XmlNode, depth: usize) {
        if self.stop_import() {
            return;
        }
        if depth > MAX_TEXT_BOX_DEPTH {
            self.warnings
                .add("Text boxes nested deeper than the supported limit were skipped.");
            return;
        }
        let format = resolve_paragraph_format(paragraph, &self.styles);
        let mut para = format.para.clone();
        let mut marker: Option<(String, RunProps)> = None;
        if let Some(num_id) = para.num_id.clone() {
            if !num_id.is_empty() && num_id != "0" {
                let ilvl = para.num_ilvl.unwrap_or(0).min(8);
                if let Some(level) = self.numbering.level(&num_id, ilvl).cloned() {
                    if para.indent_left_pt.is_none() {
                        para.indent_left_pt = level.para.indent_left_pt;
                    }
                    if para.indent_right_pt.is_none() {
                        para.indent_right_pt = level.para.indent_right_pt;
                    }
                    if para.first_line_pt.is_none() {
                        para.first_line_pt = level.para.first_line_pt;
                    }
                    if !is_known_number_format(&level.num_fmt) {
                        self.warnings.add(format!(
                            "List number format '{}' is not supported and was approximated as decimal.",
                            level.num_fmt
                        ));
                    }
                    if let Some(text) =
                        self.numbering_state
                            .next_marker(&self.numbering, &num_id, ilvl)
                    {
                        let mut props = format.base_run.clone();
                        let mut level_run = level.run.clone();
                        if level.num_fmt == "bullet" {
                            // Bullet levels usually carry a Symbol/Wingdings font for a
                            // private-use glyph. We map the glyph to a normal Unicode bullet and
                            // keep the paragraph font so the mapped character actually renders.
                            level_run.font_family = None;
                        }
                        merge_run_props(&mut props, &level_run);
                        marker = Some((text, props));
                    }
                } else {
                    self.warnings.add(
                        "A list item references a missing numbering definition; its list marker was omitted.",
                    );
                }
            }
        }
        if para.page_break_before.unwrap_or(false) {
            self.hard_page_break();
            if self.stop_import() {
                return;
            }
        }
        if para.bidi == Some(true) {
            self.warnings.add(
                "Right-to-left paragraph layout is not represented; the paragraph was imported left-to-right.",
            );
        }
        if para.tabs {
            self.warnings
                .add("Custom tab stops are not preserved; tab characters were expanded to spaces.");
        }
        let extraction = extract_paragraph_pieces(
            paragraph,
            &format.base_run,
            &self.styles,
            true,
            &mut self.warnings,
        );
        let ParagraphExtraction {
            mut pieces,
            textboxes,
        } = extraction;
        if let Some((marker_text, marker_props)) = marker {
            pieces.insert(0, Piece::Text(marker_text, marker_props));
        }
        let paragraph_style = self.paragraph_style_id_for(&format);
        let paragraph_start_y = self.flow.y;
        self.emit_paragraph_pieces(&pieces, &format, &para, paragraph_style, paragraph_start_y);
        if !self.stop_import() {
            for textbox in textboxes {
                self.warnings.add(
                    "Word text box content was imported as flow text near its anchor; floating position and overlap are not preserved.",
                );
                self.process_block_container(textbox, depth + 1);
                if self.stop_import() {
                    break;
                }
            }
        }
    }

    fn emit_paragraph_pieces(
        &mut self,
        pieces: &[Piece],
        format: &ParagraphFormat,
        para: &ParaProps,
        paragraph_style: Option<u64>,
        paragraph_start_y: f32,
    ) {
        let default_font = self.styles.default_font.clone();
        let default_size = self.styles.default_size;
        let mut counts: Vec<(ResolvedRun, usize)> = Vec::new();
        for piece in pieces {
            if let Piece::Text(text, props) = piece {
                let count = text.chars().count();
                if count == 0 {
                    continue;
                }
                let resolved = ResolvedRun::from_props(props, &default_font, default_size);
                if let Some(entry) = counts
                    .iter_mut()
                    .find(|(existing, _)| *existing == resolved)
                {
                    entry.1 += count;
                } else {
                    counts.push((resolved, count));
                }
            }
        }
        let base_resolved = counts
            .iter()
            .max_by_key(|(_, count)| *count)
            .map(|(run, _)| run.clone())
            .unwrap_or_else(|| {
                ResolvedRun::from_props(&format.base_run, &default_font, default_size)
            });
        let base_style = text_style_from_resolved(&base_resolved, para);
        let before = para.before_pt.unwrap_or(0.0).clamp(0.0, 400.0);
        let after = para.after_pt.unwrap_or(0.0).clamp(0.0, 400.0);
        let empty_paragraph = pieces.iter().all(|piece| match piece {
            Piece::Text(text, _) => text.is_empty(),
            _ => false,
        });
        let mut first_item = true;
        let mut placed_any = false;
        let mut segment: Vec<(String, RunProps)> = Vec::new();
        let mut smartart_rids: Vec<String> = Vec::new();
        for piece in pieces {
            if self.stop_import() {
                break;
            }
            match piece {
                Piece::Text(text, props) => {
                    if !text.is_empty() {
                        segment.push((text.clone(), props.clone()));
                    }
                }
                Piece::Footnote { id, endnote } => {
                    let marker = self.note_marker(id, *endnote);
                    segment.push((marker, format.base_run.clone()));
                }
                Piece::PageBreak => {
                    if self.flush_text_segment(
                        &mut segment,
                        &base_resolved,
                        &base_style,
                        para,
                        &mut first_item,
                        before,
                        paragraph_style,
                    ) {
                        placed_any = true;
                    }
                    if self.stop_import() {
                        break;
                    }
                    self.hard_page_break();
                }
                Piece::ColumnBreak => {
                    if self.flush_text_segment(
                        &mut segment,
                        &base_resolved,
                        &base_style,
                        para,
                        &mut first_item,
                        before,
                        paragraph_style,
                    ) {
                        placed_any = true;
                    }
                    if self.stop_import() {
                        break;
                    }
                    self.advance_column();
                }
                Piece::SmartArt { rid } => smartart_rids.push(rid.clone()),
                Piece::Image(spec) => {
                    if self.flush_text_segment(
                        &mut segment,
                        &base_resolved,
                        &base_style,
                        para,
                        &mut first_item,
                        before,
                        paragraph_style,
                    ) {
                        placed_any = true;
                    }
                    if self.stop_import() {
                        break;
                    }
                    match &spec.anchor {
                        Some(anchor) => {
                            self.place_anchored_image(spec, anchor, paragraph_start_y);
                        }
                        None => {
                            let spacing_before = if first_item { before } else { 0.0 };
                            if self.place_inline_image(spec, para, spacing_before) {
                                first_item = false;
                                placed_any = true;
                            }
                        }
                    }
                }
            }
        }
        if !self.stop_import()
            && self.flush_text_segment(
                &mut segment,
                &base_resolved,
                &base_style,
                para,
                &mut first_item,
                before,
                paragraph_style,
            )
        {
            placed_any = true;
        }
        if placed_any {
            self.flow.y += after;
        } else if empty_paragraph && !self.stop_import() {
            let line_height = (base_style.font_size * base_style.line_height_factor).max(1.0);
            let _ = self.place_flow(line_height, before, after);
        }
        for rid in smartart_rids {
            if self.stop_import() {
                break;
            }
            self.emit_smartart_text(&rid);
        }
    }

    fn extract_cell_content(&mut self, cell: &XmlNode) -> CellContent {
        let mut blocks: Vec<&XmlNode> = Vec::new();
        collect_cell_blocks(cell, &mut blocks);
        let mut paragraphs: Vec<String> = Vec::new();
        let mut run_counts: Vec<(ResolvedRun, usize)> = Vec::new();
        let mut alignment: Option<HorizontalAlign> = None;
        let mut fallback_run: Option<ResolvedRun> = None;
        let mut mixed_inline = false;
        for block in blocks {
            if block.name == "tbl" {
                let mut flat = String::new();
                flatten_table_text(block, &mut flat);
                let flat = flat.trim_end_matches('\n').to_string();
                if !flat.is_empty() {
                    paragraphs.push(flat);
                }
                self.warnings
                    .add("Nested tables were flattened into plain text inside the parent cell.");
                continue;
            }
            let format = resolve_paragraph_format(block, &self.styles);
            if format.para.align.is_some()
                && (alignment.is_none() || alignment == Some(HorizontalAlign::Left))
            {
                alignment = format.para.align;
            }
            if fallback_run.is_none() {
                fallback_run = Some(ResolvedRun::from_props(
                    &format.base_run,
                    &self.styles.default_font,
                    self.styles.default_size,
                ));
            }
            if format
                .para
                .num_id
                .as_deref()
                .map(|id| !id.is_empty() && id != "0")
                .unwrap_or(false)
            {
                self.warnings
                    .add("List numbering inside table cells was not preserved.");
            }
            let extraction = extract_paragraph_pieces(
                block,
                &format.base_run,
                &self.styles,
                false,
                &mut self.warnings,
            );
            let ParagraphExtraction { pieces, textboxes } = extraction;
            let mut text = String::new();
            let mut text_piece_count = 0usize;
            for piece in pieces {
                match piece {
                    Piece::Text(piece_text, props) => {
                        if piece_text.is_empty() {
                            continue;
                        }
                        text.push_str(&piece_text);
                        text_piece_count += 1;
                        let resolved = ResolvedRun::from_props(
                            &props,
                            &self.styles.default_font,
                            self.styles.default_size,
                        );
                        let count = piece_text.chars().count();
                        if let Some(entry) = run_counts.iter_mut().find(|(run, _)| *run == resolved)
                        {
                            entry.1 += count;
                        } else {
                            run_counts.push((resolved, count));
                        }
                    }
                    Piece::PageBreak | Piece::ColumnBreak => text.push('\n'),
                    Piece::Footnote { id, endnote } => {
                        let marker = self.note_marker(&id, endnote);
                        text.push_str(&marker);
                    }
                    Piece::Image(_) => {
                        self.warnings.add(
                            "Images inside table cells are not supported; those images were skipped.",
                        );
                    }
                    Piece::SmartArt { rid } => {
                        let extra = self.smartart_plain_text(&rid);
                        if !extra.is_empty() {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(&extra);
                        }
                        self.warnings
                            .add("SmartArt inside table cells was flattened into plain text.");
                    }
                }
            }
            if text_piece_count > 1 {
                mixed_inline = true;
            }
            for textbox in textboxes {
                let mut flat = String::new();
                flatten_cell_container(textbox, &mut flat);
                let flat = flat.trim_end_matches('\n');
                if !flat.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(flat);
                    self.warnings.add(
                        "Text inside text boxes in table cells was flattened into the cell text.",
                    );
                }
            }
            paragraphs.push(text);
        }
        while paragraphs
            .last()
            .map(|paragraph| paragraph.is_empty())
            .unwrap_or(false)
        {
            paragraphs.pop();
        }
        let text = paragraphs.join("\n");
        let dominant = run_counts
            .iter()
            .max_by_key(|(_, count)| *count)
            .map(|(run, _)| run.clone())
            .or(fallback_run)
            .unwrap_or_else(|| {
                ResolvedRun::from_props(
                    &RunProps::default(),
                    &self.styles.default_font,
                    self.styles.default_size,
                )
            });
        let align = match alignment.unwrap_or(HorizontalAlign::Left) {
            HorizontalAlign::Center => Some(TableCellAlign::Center),
            HorizontalAlign::Right => Some(TableCellAlign::Right),
            _ => None,
        };
        let color = if dominant.color == [30, 35, 45, 255] {
            None
        } else {
            Some(dominant.color)
        };
        let format = TableCellFormat {
            bold: dominant.bold,
            italic: dominant.italic,
            underline: dominant.underline,
            color,
            fill: None,
            align,
        };
        if mixed_inline {
            self.warnings
                .add("Inline formatting inside table cells was collapsed to one cell-level style.");
        }
        CellContent { text, format }
    }

    fn process_table(&mut self, table: &XmlNode, depth: usize) {
        if self.stop_import() {
            return;
        }
        if depth > MAX_TEXT_BOX_DEPTH {
            self.warnings
                .add("Nested tables deeper than the supported limit were skipped.");
            return;
        }
        let table_props = table.child("tblPr");
        let has_table_style = table_props
            .and_then(|props| props.child("tblStyle"))
            .is_some();
        if has_table_style {
            self.warnings.add(
                "Word table styles are not interpreted; only explicit table and cell formatting was imported.",
            );
        }
        if table_props
            .and_then(|props| props.child("tblpPr"))
            .is_some()
        {
            self.warnings
                .add("Floating tables (tblpPr) were placed in the normal text flow.");
        }
        let mut grid_widths: Vec<f32> = Vec::new();
        if let Some(grid) = table.child("tblGrid") {
            for grid_col in expand_children(grid) {
                if grid_col.name != "gridCol" {
                    continue;
                }
                if let Some(width) = grid_col.attr("w").and_then(parse_twips) {
                    grid_widths.push(width.max(1.0));
                }
            }
        }
        if grid_widths.len() > MAX_TABLE_COLS {
            grid_widths.truncate(MAX_TABLE_COLS);
            self.warnings
                .add("A table grid had more than 512 columns; the extra columns were dropped.");
        }
        let mut row_nodes: Vec<&XmlNode> = Vec::new();
        collect_table_rows(table, &mut row_nodes);
        if row_nodes.is_empty() {
            self.warnings.add("A table without rows was skipped.");
            return;
        }
        if row_nodes.len() > MAX_TABLE_ROWS {
            row_nodes.truncate(MAX_TABLE_ROWS);
            self.warnings
                .add("A table had more than 512 rows; the extra rows were dropped.");
        }
        let mut parsed_rows: Vec<ParsedRow> = Vec::with_capacity(row_nodes.len());
        let mut max_columns = grid_widths.len();
        for row_node in &row_nodes {
            let mut row = ParsedRow {
                cells: Vec::new(),
                explicit_height_pt: None,
                header_repeat: false,
                grid_before: 0,
                grid_after: 0,
            };
            if let Some(tr_pr) = row_node.child("trPr") {
                if let Some(header) = tr_pr.child("tblHeader") {
                    row.header_repeat = parse_toggle(header.attr("val"));
                }
                if let Some(height) = tr_pr.child("trHeight") {
                    if let Some(value) = height.attr("val").and_then(parse_twips) {
                        if value > 0.0 {
                            row.explicit_height_pt = Some(value);
                        }
                    }
                }
                if let Some(before) = tr_pr
                    .child("gridBefore")
                    .and_then(|node| node.attr("val"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                {
                    row.grid_before = before.min(MAX_TABLE_COLS);
                }
                if let Some(after) = tr_pr
                    .child("gridAfter")
                    .and_then(|node| node.attr("val"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                {
                    row.grid_after = after.min(MAX_TABLE_COLS);
                }
            }
            let mut col_cursor = row.grid_before;
            for cell_node in expand_children(row_node) {
                if cell_node.name != "tc" {
                    continue;
                }
                if col_cursor >= MAX_TABLE_COLS {
                    self.warnings
                        .add("A table row had more than 512 cells; the extra cells were dropped.");
                    break;
                }
                let tc_pr = cell_node.child("tcPr");
                let mut span = 1usize;
                let mut v_merge = VMerge::None;
                let mut width_pt = None;
                if let Some(tc_pr) = tc_pr {
                    if let Some(value) = tc_pr
                        .child("gridSpan")
                        .and_then(|node| node.attr("val"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                    {
                        span = value.clamp(1, MAX_TABLE_COLS);
                    }
                    if let Some(merge) = tc_pr.child("vMerge") {
                        v_merge = match merge
                            .attr("val")
                            .map(|value| value.trim().to_ascii_lowercase())
                            .as_deref()
                        {
                            Some("restart") => VMerge::Restart,
                            _ => VMerge::Continue,
                        };
                    }
                    if let Some(tc_w) = tc_pr.child("tcW") {
                        if let Some(width) = tc_w.attr("w").and_then(parse_twips) {
                            width_pt = Some(width.max(1.0));
                        }
                    }
                    if tc_pr.child("tcMar").is_some() {
                        self.warnings.add(
                            "Per-cell margins were approximated with the table's default cell padding.",
                        );
                    }
                    if tc_pr.child("tcBorders").is_some() {
                        self.warnings
                            .add("Per-cell borders were approximated with the table borders.");
                    }
                    if tc_pr.child("hMerge").is_some() {
                        self.warnings.add(
                            "Legacy horizontal merges (hMerge) are not supported; those cells were imported separately.",
                        );
                    }
                }
                span = span.min(MAX_TABLE_COLS.saturating_sub(col_cursor)).max(1);
                let content = self.extract_cell_content(cell_node);
                let mut format = content.format;
                if let Some(shd) = tc_pr.and_then(|pr| pr.child("shd")) {
                    if let Some(fill) = shd.attr("fill") {
                        if !fill.trim().eq_ignore_ascii_case("auto") {
                            if let Some(color) = parse_hex_color(fill) {
                                format.fill = Some(color);
                            }
                        }
                    }
                }
                row.cells.push(ParsedCell {
                    col: col_cursor,
                    span,
                    text: content.text,
                    format,
                    v_merge,
                    width_pt,
                });
                col_cursor += span;
            }
            let row_columns = (col_cursor + row.grid_after).min(MAX_TABLE_COLS);
            max_columns = max_columns.max(row_columns);
            parsed_rows.push(row);
        }
        let rows = parsed_rows.len();
        let cols = max_columns.clamp(1, MAX_TABLE_COLS);
        if rows == 0 || cols == 0 {
            self.warnings.add("An empty table was skipped.");
            return;
        }
        let leading_header_rows = parsed_rows
            .iter()
            .take_while(|row| row.header_repeat)
            .count();
        let non_leading_header_rows = parsed_rows
            .iter()
            .skip(leading_header_rows)
            .filter(|row| row.header_repeat)
            .count();
        if non_leading_header_rows > 0 {
            self.warnings.add(format!(
                "{non_leading_header_rows} header-row mark(s) after the leading header rows were ignored; those rows were imported as ordinary rows."
            ));
        }
        let column_width_guess = self.flow.column_width().max(24.0);
        let mut col_widths: Vec<f32> = Vec::with_capacity(cols);
        if grid_widths.len() >= cols {
            col_widths.extend_from_slice(&grid_widths[..cols]);
        } else {
            col_widths.extend_from_slice(&grid_widths);
            col_widths.resize(cols, 0.0);
        }
        if grid_widths.len() < cols {
            for row in &parsed_rows {
                for cell in &row.cells {
                    let Some(width) = cell.width_pt else {
                        continue;
                    };
                    let per_column = width / cell.span.max(1) as f32;
                    for offset in 0..cell.span {
                        if let Some(slot) = col_widths.get_mut(cell.col + offset) {
                            if *slot <= 0.0 {
                                *slot = per_column;
                            }
                        }
                    }
                }
            }
            let known_sum: f32 = col_widths.iter().filter(|width| **width > 0.0).sum();
            let known_count = col_widths.iter().filter(|width| **width > 0.0).count();
            let fallback = if known_count > 0 {
                known_sum / known_count as f32
            } else {
                let table_width = table_props
                    .and_then(|props| props.child("tblW"))
                    .and_then(|width| {
                        let value = width.attr("w").and_then(parse_f32)?;
                        let kind = width.attr("type").unwrap_or("dxa");
                        match kind {
                            "dxa" => Some(value / TWIPS_PER_POINT),
                            "pct" => Some(column_width_guess * value / 5_000.0),
                            _ => None,
                        }
                    })
                    .unwrap_or(column_width_guess);
                (table_width / cols as f32).max(8.0)
            };
            for width in col_widths.iter_mut() {
                if *width <= 0.0 || !width.is_finite() {
                    *width = fallback;
                }
            }
        }
        for width in col_widths.iter_mut() {
            if !width.is_finite() || *width <= 0.0 {
                *width = 8.0;
            }
        }
        let total_width: f32 = col_widths.iter().sum();
        if total_width > column_width_guess && total_width > 0.0 {
            let scale = column_width_guess / total_width;
            for width in col_widths.iter_mut() {
                *width = (*width * scale).max(4.0);
            }
        }

        let mut cells: Vec<Vec<String>> = vec![vec![String::new(); cols]; rows];
        let mut raw_merges: Vec<MergedCell> = Vec::new();
        let mut formats: Vec<TableCellFormatEntry> = Vec::new();
        let mut active: Vec<Option<usize>> = vec![None; cols];
        for (row_index, row) in parsed_rows.iter().enumerate() {
            let mut covered = vec![false; cols];
            for cell in &row.cells {
                if cell.col >= cols {
                    continue;
                }
                let col = cell.col;
                let span = cell.span.min(cols - col).max(1);
                for covered_slot in &mut covered[col..(col + span)] {
                    *covered_slot = true;
                }
                match cell.v_merge {
                    VMerge::Continue => {
                        if let Some(origin_index) = active[col] {
                            if let Some(origin) = raw_merges.get_mut(origin_index) {
                                origin.row_span = origin
                                    .row_span
                                    .max(row_index.saturating_sub(origin.row) + 1);
                                let origin_row = origin.row;
                                let origin_col = origin.col;
                                if !cell.text.is_empty() {
                                    if let Some(origin_text) = cells
                                        .get_mut(origin_row)
                                        .and_then(|row| row.get_mut(origin_col))
                                    {
                                        if !origin_text.is_empty() {
                                            origin_text.push('\n');
                                        }
                                        origin_text.push_str(&cell.text);
                                    }
                                    self.warnings.add(
                                        "Text inside vertically merged continuation cells was appended to the merge's origin cell.",
                                    );
                                }
                                active[col..(col + span)].fill(Some(origin_index));
                            }
                        } else {
                            cells[row_index][col] = cell.text.clone();
                            if cell.format != TableCellFormat::default() {
                                formats.push(TableCellFormatEntry {
                                    row: row_index,
                                    col,
                                    format: cell.format.clone(),
                                });
                            }
                            self.warnings.add(
                                "A vertical-merge continuation cell had no starting cell; it was imported as a normal cell.",
                            );
                        }
                    }
                    VMerge::Restart | VMerge::None => {
                        cells[row_index][col] = cell.text.clone();
                        if cell.format != TableCellFormat::default() {
                            formats.push(TableCellFormatEntry {
                                row: row_index,
                                col,
                                format: cell.format.clone(),
                            });
                        }
                        if span > 1 || matches!(cell.v_merge, VMerge::Restart) {
                            let index = raw_merges.len();
                            raw_merges.push(MergedCell {
                                row: row_index,
                                col,
                                row_span: 1,
                                col_span: span,
                            });
                            let restart = matches!(cell.v_merge, VMerge::Restart);
                            active[col..(col + span)].fill(if restart {
                                Some(index)
                            } else {
                                None
                            });
                        } else {
                            active[col..(col + span)].fill(None);
                        }
                    }
                }
            }
            for slot in 0..cols {
                if !covered[slot] {
                    active[slot] = None;
                }
            }
        }
        let merges = normalize_merges(rows, cols, &raw_merges);
        let mut covered_cells: HashSet<(usize, usize)> = HashSet::new();
        for merge in &merges {
            let row_end = merge.row.saturating_add(merge.row_span).min(rows);
            let col_end = merge.col.saturating_add(merge.col_span).min(cols);
            for row in merge.row..row_end {
                for col in merge.col..col_end {
                    if row != merge.row || col != merge.col {
                        covered_cells.insert((row, col));
                    }
                }
            }
        }
        let mut stray_texts: Vec<(usize, usize, String)> = Vec::new();
        for (row, col) in &covered_cells {
            if let Some(text) = cells
                .get_mut(*row)
                .and_then(|cells_row| cells_row.get_mut(*col))
            {
                if !text.is_empty() {
                    stray_texts.push((*row, *col, std::mem::take(text)));
                }
            }
        }
        for (row, col, text) in stray_texts {
            if let Some(merge) = merges.iter().find(|merge| {
                row >= merge.row
                    && row < merge.row + merge.row_span
                    && col >= merge.col
                    && col < merge.col + merge.col_span
            }) {
                let origin_row = merge.row;
                let origin_col = merge.col;
                if let Some(origin_text) = cells
                    .get_mut(origin_row)
                    .and_then(|cells_row| cells_row.get_mut(origin_col))
                {
                    if !origin_text.is_empty() {
                        origin_text.push('\n');
                    }
                    origin_text.push_str(&text);
                }
                self.warnings.add(
                    "Text in cells covered by a merged range was moved to the merge's origin cell.",
                );
            }
        }
        formats.retain(|entry| !covered_cells.contains(&(entry.row, entry.col)));
        let formats = normalize_cell_formats(rows, cols, &formats);

        let mut cell_padding_pt = 5.4_f32;
        if let Some(cell_margins) = table_props.and_then(|props| props.child("tblCellMar")) {
            let read = |name: &str| -> Option<f32> {
                cell_margins
                    .child(name)
                    .and_then(|node| node.attr("w"))
                    .and_then(parse_twips)
            };
            let left = read("left");
            let right = read("right");
            let top = read("top");
            let bottom = read("bottom");
            let horizontal = match (left, right) {
                (Some(left), Some(right)) => (left + right) * 0.5,
                (Some(left), None) | (None, Some(left)) => left,
                _ => cell_padding_pt,
            };
            let vertical = match (top, bottom) {
                (Some(top), Some(bottom)) => (top + bottom) * 0.5,
                (Some(top), None) | (None, Some(top)) => top,
                _ => 0.0,
            };
            cell_padding_pt = horizontal.max(vertical).clamp(0.0, 200.0);
        }

        let mut border_width = 0.0_f32;
        let mut border_color = [60, 60, 60, 255];
        let mut border_found = false;
        if let Some(borders) = table_props.and_then(|props| props.child("tblBorders")) {
            for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                let Some(edge) = borders.child(side) else {
                    continue;
                };
                let style = edge
                    .attr("val")
                    .unwrap_or("single")
                    .trim()
                    .to_ascii_lowercase();
                if style == "nil" || style == "none" {
                    continue;
                }
                let size_eighths = edge.attr("sz").and_then(parse_f32).unwrap_or(4.0).max(0.0);
                let width = (size_eighths / 8.0).clamp(0.1, 100.0);
                if width > border_width {
                    border_width = width;
                }
                if !border_found {
                    if let Some(color) = edge.attr("color").and_then(parse_hex_color) {
                        border_color = color;
                    }
                }
                border_found = true;
            }
        }
        if !border_found && has_table_style {
            border_width = 0.75;
        }

        let visible = crate::table_ops::visible_cells(rows, cols, &merges);
        let mut row_heights = vec![0.0_f32; rows];
        for cell in &visible {
            let col_end = (cell.col + cell.col_span).min(cols);
            let width: f32 = col_widths[cell.col.min(cols)..col_end].iter().sum();
            let text = cells
                .get(cell.row)
                .and_then(|row| row.get(cell.col))
                .map(String::as_str)
                .unwrap_or("");
            let height = estimate_cell_height(text, width, cell_padding_pt);
            if let Some(slot) = row_heights.get_mut(cell.row) {
                *slot = slot.max(height);
            }
        }
        for (row_index, row) in parsed_rows.iter().enumerate() {
            if let Some(explicit) = row.explicit_height_pt {
                row_heights[row_index] = row_heights[row_index].max(explicit);
            }
            row_heights[row_index] = row_heights[row_index].max(12.0);
        }
        let table_width: f32 = col_widths.iter().sum();
        let table_height: f32 = row_heights.iter().sum();
        let align_offset = match table_props
            .and_then(|props| props.child("jc"))
            .and_then(|jc| jc.attr("val"))
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("center") => ((column_width_guess - table_width) * 0.5).max(0.0),
            Some("right") | Some("end") => (column_width_guess - table_width).max(0.0),
            _ => 0.0,
        };
        let page_body_height = (self.flow.bottom - self.flow.top).max(1.0);
        // Persisted header rule: an unsplit imported table stores its leading `tblHeader` count;
        // split fragments store the effective repeated-header count (`fragment.header_rows`).
        // Each continuation fragment already contains its own copy of those leading rows, so a
        // later native split repeats exactly that fragment's leading header rows and never adds
        // the original source table's headers a second time.
        let header_rows = leading_header_rows;
        // If the table does not fit the remaining flow space and even the header rows plus the
        // first body row cannot fit there, move to the next flow area before splitting so the
        // first fragment does not start with an overflowing best-effort row. This mirrors
        // `place_flow`'s own "does not fit -> advance" rule for a whole table.
        let mut remaining = (self.flow.bottom - self.flow.y).max(0.0);
        if crate::table_ops::table_split_needed(table_height, remaining) {
            let minimum_first =
                crate::table_ops::table_split_minimum_first_height(&row_heights, rows, header_rows);
            if remaining + crate::table_ops::SPLIT_CAPACITY_EPSILON_PT < minimum_first
                && self.flow.y > self.flow.top + 0.01
            {
                self.advance_column();
                if self.stop_import() {
                    return;
                }
                remaining = (self.flow.bottom - self.flow.y).max(0.0);
            }
        }
        let plan = crate::table_ops::plan_table_split(
            rows,
            &row_heights,
            &merges,
            header_rows,
            remaining,
            page_body_height,
        );
        if plan.fragments.is_empty() {
            return;
        }
        self.report_table_split_warnings(&plan.warnings);
        if plan.fragments.len() == 1 {
            // The table fits (or cannot be split further: a single row/header+row taller than the
            // page). Keep the historical single-element placement and payload.
            let Some(placement) = self.place_flow(table_height, 0.0, 0.0) else {
                return;
            };
            let Some(id) = self.allocate_element_id() else {
                return;
            };
            self.table_counter += 1;
            let element = LayoutElement {
                id,
                name: format!("Word Table {}", self.table_counter),
                x: placement.x + align_offset,
                y: placement.y,
                width: table_width,
                height: table_height,
                rotation_deg: 0.0,
                opacity: 1.0,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: TextWrapSettings::default(),
                payload: ElementPayload::Table {
                    rows,
                    cols,
                    cells,
                    col_widths,
                    row_heights,
                    auto_row_heights: false,
                    header_rows,
                    cell_padding_pt,
                    border_color,
                    border_width,
                    header_fill: None,
                    alt_row_fill: None,
                    merged_cells: merges,
                    cell_formats: formats,
                },
                smart_connector: None,

                vector_path: None,
            };
            self.add_element(placement.page_idx, element);
            return;
        }

        let source_data = TableFragmentData {
            rows,
            cols,
            cells,
            col_widths,
            row_heights,
            merged_cells: merges,
            cell_formats: formats,
        };
        let mut fragments_placed = 0usize;
        let mut table_number = 0u64;
        for (index, fragment) in plan.fragments.iter().enumerate() {
            if index > 0 {
                // Continuations always start in the next flow area (next column, or a new page in
                // the usual single-column case). `advance_column` creates pages like the rest of
                // the importer and never places a continuation back on the previous page.
                self.advance_column();
                if self.stop_import() {
                    break;
                }
            }
            let data = crate::table_ops::fragment_table_data(&source_data, &fragment.source_rows);
            let fragment_height: f32 = data.row_heights.iter().sum();
            let Some(placement) = self.place_flow(fragment_height, 0.0, 0.0) else {
                break;
            };
            let Some(id) = self.allocate_element_id() else {
                break;
            };
            if fragments_placed == 0 {
                self.table_counter += 1;
                table_number = self.table_counter;
            }
            let name = if index == 0 {
                format!("Word Table {}", table_number)
            } else {
                format!("Word Table {} (continued {})", table_number, index)
            };
            let element = LayoutElement {
                id,
                name,
                x: placement.x + align_offset,
                y: placement.y,
                width: table_width,
                height: fragment_height,
                rotation_deg: 0.0,
                opacity: 1.0,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: TextWrapSettings::default(),
                payload: ElementPayload::Table {
                    rows: data.rows,
                    cols: data.cols,
                    cells: data.cells,
                    col_widths: data.col_widths,
                    row_heights: data.row_heights,
                    auto_row_heights: false,
                    header_rows: fragment.header_rows,
                    cell_padding_pt,
                    border_color,
                    border_width,
                    header_fill: None,
                    alt_row_fill: None,
                    merged_cells: data.merged_cells,
                    cell_formats: data.cell_formats,
                },
                smart_connector: None,

                vector_path: None,
            };
            self.add_element(placement.page_idx, element);
            fragments_placed += 1;
        }
        if fragments_placed < plan.fragments.len() {
            self.warnings.add(
                "A table split across pages was cut short by the import page or element limit; the remaining fragments were skipped.",
            );
        }
    }

    fn report_table_split_warnings(&mut self, warnings: &[TableSplitWarning]) {
        for warning in warnings {
            let message = match warning {
                TableSplitWarning::HeaderCountClamped {
                    requested,
                    effective,
                } => format!(
                    "All {requested} rows of a table were marked as repeating header rows; the table was split with {effective} repeated header row(s) so it could paginate."
                ),
                TableSplitWarning::HeaderBodyMergeSplit { source_row } => format!(
                    "A vertically merged cell crosses the header/body boundary of a split table (origin row {}); the merge was clipped in each page fragment.",
                    source_row + 1
                ),
                TableSplitWarning::VerticalMergeCut { before_source_row } => format!(
                    "A vertically merged cell group in a split table was taller than the available page space and was cut before row {}.",
                    before_source_row + 1
                ),
                TableSplitWarning::RowExceedsCapacity { source_row } => format!(
                    "Row {} of a table, together with any repeated header rows, is taller than the available page space; it was placed on its own fragment and may overflow.",
                    source_row + 1
                ),
            };
            self.warnings.add(message);
        }
    }

    fn import_blocks(&mut self, blocks: &[&XmlNode]) {
        for (index, block) in blocks.iter().enumerate() {
            if self.stop_import() {
                break;
            }
            match block.name.as_str() {
                "p" => {
                    self.process_paragraph(block, 0);
                    if self.stop_import() {
                        break;
                    }
                    if let Some(section) = block.child("pPr").and_then(|ppr| ppr.child("sectPr")) {
                        if index + 1 < blocks.len() {
                            self.apply_section_break(section);
                        }
                    }
                }
                "tbl" => self.process_table(block, 0),
                _ => {}
            }
        }
    }

    fn apply_section_break(&mut self, section: &XmlNode) {
        let kind = section
            .child("type")
            .and_then(|node| node.attr("val"))
            .unwrap_or("nextPage")
            .trim()
            .to_ascii_lowercase();
        match kind.as_str() {
            "continuous" => {}
            "nextcolumn" => self.advance_column(),
            "oddpage" => self.ensure_page_parity(true),
            "evenpage" => self.ensure_page_parity(false),
            _ => self.hard_page_break(),
        }
    }

    fn import_master_content(&mut self, setup: &PageSetup) {
        if setup.title_page {
            self.warnings.add(
                "Different first-page headers/footers are enabled in Word; the default header/footer was applied to every page.",
            );
        }
        for (kind, _) in setup.header_refs.iter().chain(setup.footer_refs.iter()) {
            if kind != "default" {
                self.warnings.add(
                    "First-page and even-page headers/footers are not supported; only the default header and footer were imported.",
                );
            }
        }
        let default_header = setup
            .header_refs
            .iter()
            .find(|(kind, _)| kind == "default")
            .map(|(_, rid)| rid.clone());
        let default_footer = setup
            .footer_refs
            .iter()
            .find(|(kind, _)| kind == "default")
            .map(|(_, rid)| rid.clone());
        if let Some(rid) = default_header {
            self.import_master_part(&rid, true, setup);
        }
        if let Some(rid) = default_footer {
            self.import_master_part(&rid, false, setup);
        }
    }

    fn import_master_part(&mut self, rid: &str, is_header: bool, setup: &PageSetup) {
        let Some(rel) = self.rels.get(rid).cloned() else {
            self.warnings
                .add("A header/footer reference could not be resolved and was skipped.");
            return;
        };
        if rel.external {
            self.warnings
                .add("Headers/footers linked to external files were skipped.");
            return;
        }
        let target = resolve_part_target("word", &rel.target);
        let bytes = match read_zip_part(&mut self.archive, &target, MAX_XML_PART_BYTES) {
            Ok(Some(bytes)) => bytes,
            _ => {
                self.warnings.add(
                    "A header/footer part could not be read from the DOCX archive and was skipped.",
                );
                return;
            }
        };
        let dom = match build_xml_dom(&bytes, MAX_XML_NODES) {
            Ok(dom) => dom,
            Err(error) => {
                self.warnings.add(format!(
                    "A header/footer part is malformed and was skipped: {error}"
                ));
                return;
            }
        };
        let frames = self.collect_master_frames(&dom);
        if frames.is_empty() {
            return;
        }
        let distance = if is_header {
            setup.header_distance_pt.unwrap_or(36.0).max(0.0)
        } else {
            setup.footer_distance_pt.unwrap_or(36.0).max(0.0)
        };
        let total: f32 = frames
            .iter()
            .map(|frame| frame.before.max(0.0) + frame.height + frame.after.max(0.0))
            .sum();
        let mut y = if is_header {
            distance.min(self.flow.page_h)
        } else {
            (self.flow.page_h - distance - total).max(0.0)
        };
        let margin_left = self.flow.content_left;
        for frame in frames {
            y += frame.before.max(0.0);
            if !frame.text.is_empty() {
                let Some(id) = self.allocate_element_id() else {
                    return;
                };
                self.master_counter += 1;
                let element = LayoutElement {
                    id,
                    name: format!(
                        "Word {} {}",
                        if is_header { "Header" } else { "Footer" },
                        self.master_counter
                    ),
                    x: margin_left + frame.x_offset,
                    y,
                    width: frame.width,
                    height: frame.height,
                    rotation_deg: 0.0,
                    opacity: 1.0,
                    locked: false,
                    visible: true,
                    layer_id: 0,
                    text_wrap: TextWrapSettings::default(),
                    payload: make_text_frame_payload(
                        frame.text,
                        frame.style,
                        frame.runs,
                        frame.paragraph_style_id,
                        1,
                        frame.padding_pt,
                        VerticalAlign::Top,
                        frame.first_line_indent_pt,
                    ),
                    smart_connector: None,

                    vector_path: None,
                };
                self.doc.master_page.elements.insert(id, element);
                self.doc.show_master_items = true;
            }
            y += frame.height + frame.after.max(0.0);
        }
    }

    fn collect_master_frames(&mut self, root: &XmlNode) -> Vec<MasterFrame> {
        let mut blocks: Vec<&XmlNode> = Vec::new();
        collect_block_containers(root, &mut blocks);
        let mut frames: Vec<MasterFrame> = Vec::new();
        for block in blocks {
            if block.name == "tbl" {
                self.warnings
                    .add("Tables inside headers/footers are not supported and were skipped.");
                continue;
            }
            if block.name != "p" {
                continue;
            }
            let format = resolve_paragraph_format(block, &self.styles);
            let extraction = extract_paragraph_pieces(
                block,
                &format.base_run,
                &self.styles,
                true,
                &mut self.warnings,
            );
            let ParagraphExtraction { pieces, textboxes } = extraction;
            let mut text_pieces: Vec<(String, RunProps)> = Vec::new();
            for piece in pieces {
                match piece {
                    Piece::Text(text, props) => {
                        if !text.is_empty() {
                            text_pieces.push((text, props));
                        }
                    }
                    Piece::Footnote { id, endnote } => {
                        let marker = self.note_marker(&id, endnote);
                        text_pieces.push((marker, format.base_run.clone()));
                    }
                    Piece::PageBreak | Piece::ColumnBreak => {}
                    Piece::Image(_) => {
                        self.warnings.add(
                            "Images inside headers/footers are not supported; those images were skipped.",
                        );
                    }
                    Piece::SmartArt { .. } => {
                        self.warnings.add(
                            "SmartArt inside headers/footers is not supported and was skipped.",
                        );
                    }
                }
            }
            if !textboxes.is_empty() {
                self.warnings
                    .add("Text boxes inside headers/footers are not supported and were skipped.");
            }
            let mut text = String::new();
            for (piece_text, _) in &text_pieces {
                text.push_str(piece_text);
            }
            let default_font = self.styles.default_font.clone();
            let default_size = self.styles.default_size;
            let mut counts: Vec<(ResolvedRun, usize)> = Vec::new();
            for (piece_text, props) in &text_pieces {
                let count = piece_text.chars().count();
                if count == 0 {
                    continue;
                }
                let resolved = ResolvedRun::from_props(props, &default_font, default_size);
                if let Some(entry) = counts
                    .iter_mut()
                    .find(|(existing, _)| *existing == resolved)
                {
                    entry.1 += count;
                } else {
                    counts.push((resolved, count));
                }
            }
            let base_resolved = counts
                .iter()
                .max_by_key(|(_, count)| *count)
                .map(|(run, _)| run.clone())
                .unwrap_or_else(|| {
                    ResolvedRun::from_props(&format.base_run, &default_font, default_size)
                });
            let style = text_style_from_resolved(&base_resolved, &format.para);
            let runs = self.build_text_runs(&text_pieces, &base_resolved);
            let paragraph_style_id = self.paragraph_style_id_for(&format);
            let (left_indent, right_indent) =
                effective_indents(&format.para, self.flow.content_width);
            let (x_offset, width, padding_pt, first_line_indent_pt) =
                paragraph_frame_indent_geometry(
                    &format.para,
                    left_indent,
                    right_indent,
                    self.flow.content_width,
                );
            let height = paragraph_frame_height(&text, &style, width, padding_pt);
            frames.push(MasterFrame {
                text,
                runs,
                style,
                paragraph_style_id,
                x_offset,
                width,
                padding_pt,
                first_line_indent_pt,
                before: format.para.before_pt.unwrap_or(0.0).clamp(0.0, 400.0),
                after: format.para.after_pt.unwrap_or(0.0).clamp(0.0, 400.0),
                height,
            });
        }
        frames
    }

    fn append_note_sections(&mut self) {
        self.append_note_section(false);
        self.append_note_section(true);
    }

    fn append_note_section(&mut self, endnote: bool) {
        let order = if endnote {
            self.endnote_order.clone()
        } else {
            self.footnote_order.clone()
        };
        if order.is_empty() {
            return;
        }
        let texts = if endnote {
            self.endnote_texts.clone()
        } else {
            self.footnote_texts.clone()
        };
        let title = if endnote { "Endnotes" } else { "Footnotes" };
        let source = if endnote { "endnote" } else { "footnote" };
        self.warnings.add(format!(
            "{title} were moved to the end of the document as plain text; their original placement and formatting are approximated."
        ));
        let mut resolved: Vec<(usize, String)> = Vec::new();
        let mut missing = false;
        for (index, id) in order.iter().enumerate() {
            match texts.get(id) {
                Some(text) => resolved.push((index + 1, text.clone())),
                None => missing = true,
            }
        }
        if missing {
            self.warnings.add(format!(
                "One or more {source} references had no matching {source} text; only the marker was kept."
            ));
        }
        if self.page_has_content() {
            self.hard_page_break();
        }
        if self.stop_import() {
            return;
        }
        self.emit_plain_flow_paragraph(title, 12.0, true, 0.0, 6.0);
        for (index, text) in resolved {
            let mut lines = text.split('\n');
            let first = lines.next().unwrap_or("");
            let first_line = if first.trim().is_empty() {
                format!("[{index}]")
            } else {
                format!("[{index}] {first}")
            };
            self.emit_plain_flow_paragraph(&first_line, 10.0, false, 0.0, 2.0);
            for line in lines {
                self.emit_plain_flow_paragraph(line, 10.0, false, 0.0, 2.0);
            }
        }
    }

    fn finish(mut self) -> Result<DocxImportResult, String> {
        while self.doc.pages.len() > 1 {
            let last_empty = self
                .doc
                .pages
                .last()
                .map(|page| page.elements.is_empty())
                .unwrap_or(false);
            if !last_empty {
                break;
            }
            self.doc.pages.pop();
        }
        if self.doc.pages.is_empty() {
            self.doc
                .pages
                .push(DocumentPage::new(1, "Page 1".to_string()));
        }
        self.doc.active_page_idx = 0;
        self.doc.editing_master_page = false;
        self.doc.repair_loaded_document().map_err(|error| {
            format!("Internal error while repairing the imported document: {error}")
        })?;
        self.doc.show_master_items = !self.doc.master_page.elements.is_empty();
        self.doc.active_page_idx = self
            .doc
            .active_page_idx
            .min(self.doc.pages.len().saturating_sub(1));
        self.doc.validate_for_save().map_err(|error| {
            format!("Internal error: the imported document failed validation: {error}")
        })?;
        let warnings = self.warnings.finish();
        Ok(DocxImportResult {
            document: self.doc,
            warnings,
            asset_paths: self.asset_paths,
        })
    }
}

// ============================================================================
// Table parsing helpers
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum VMerge {
    None,
    Restart,
    Continue,
}

struct ParsedCell {
    col: usize,
    span: usize,
    text: String,
    format: TableCellFormat,
    v_merge: VMerge,
    width_pt: Option<f32>,
}

struct ParsedRow {
    cells: Vec<ParsedCell>,
    explicit_height_pt: Option<f32>,
    header_repeat: bool,
    grid_before: usize,
    grid_after: usize,
}

struct CellContent {
    text: String,
    format: TableCellFormat,
}

struct MasterFrame {
    text: String,
    runs: Vec<TextStyleRun>,
    style: TextStyle,
    paragraph_style_id: Option<u64>,
    x_offset: f32,
    width: f32,
    padding_pt: [f32; 4],
    first_line_indent_pt: f32,
    before: f32,
    after: f32,
    height: f32,
}

fn estimate_cell_height(text: &str, width: f32, padding: f32) -> f32 {
    let style = TextStyle {
        font_family: "Calibri".to_string(),
        font_size: DEFAULT_TABLE_FONT_SIZE_PT,
        // The canvas renders table cell text with egui's 11pt font; its line height is a little
        // taller than the paragraph default, so estimate generously to avoid clipped rows.
        line_height_factor: 1.35,
        ..TextStyle::default()
    };
    paragraph_frame_height(text, &style, width.max(8.0), [padding.max(0.0); 4])
}

fn collect_table_rows<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    for child in expand_children(node) {
        match child.name.as_str() {
            "tr" => out.push(child),
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    collect_table_rows(content, out);
                }
            }
            "customXml" | "ins" | "moveTo" | "smartTag" => collect_table_rows(child, out),
            _ => {}
        }
    }
}

fn collect_cell_blocks<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    for child in expand_children(node) {
        match child.name.as_str() {
            "p" | "tbl" => out.push(child),
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    collect_cell_blocks(content, out);
                }
            }
            "customXml" | "ins" | "moveTo" | "smartTag" => collect_cell_blocks(child, out),
            "del" | "moveFrom" => {}
            _ => {}
        }
    }
}

fn collect_block_containers<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>) {
    for child in expand_children(node) {
        match child.name.as_str() {
            "p" | "tbl" => out.push(child),
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    collect_block_containers(content, out);
                }
            }
            "customXml" | "ins" | "moveTo" | "smartTag" => {
                collect_block_containers(child, out);
            }
            "del" | "moveFrom" => {}
            _ => {}
        }
    }
}

fn flatten_table_text(table: &XmlNode, out: &mut String) {
    for row in expand_children(table) {
        if row.name != "tr" {
            continue;
        }
        let mut first_cell = true;
        for cell in expand_children(row) {
            if cell.name != "tc" {
                continue;
            }
            if !first_cell {
                out.push('\t');
            }
            first_cell = false;
            let mut blocks: Vec<&XmlNode> = Vec::new();
            collect_cell_blocks(cell, &mut blocks);
            for block in blocks {
                match block.name.as_str() {
                    "p" => {
                        extract_plain_text(block, out);
                        out.push('\n');
                    }
                    "tbl" => flatten_table_text(block, out),
                    _ => {}
                }
            }
        }
        out.push('\n');
    }
}

fn flatten_cell_container(node: &XmlNode, out: &mut String) {
    let mut blocks: Vec<&XmlNode> = Vec::new();
    collect_cell_blocks(node, &mut blocks);
    for block in blocks {
        match block.name.as_str() {
            "p" => {
                extract_plain_text(block, out);
                out.push('\n');
            }
            "tbl" => flatten_table_text(block, out),
            _ => {}
        }
    }
}

fn collect_text_values(node: &XmlNode, name: &str, out: &mut Vec<String>) {
    for child in expand_children(node) {
        if child.name == name {
            let trimmed = child.text.trim();
            if !trimmed.is_empty() {
                out.push(child.text.clone());
            }
        }
        collect_text_values(child, name, out);
    }
}

fn flatten_body_blocks<'a>(node: &'a XmlNode, out: &mut Vec<&'a XmlNode>, warnings: &mut Warnings) {
    for child in expand_children(node) {
        match child.name.as_str() {
            "p" | "tbl" => out.push(child),
            "sectPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr" | "commentRangeStart"
            | "commentRangeEnd" | "permStart" | "permEnd" => {}
            "sdt" => {
                if let Some(content) = child.child("sdtContent") {
                    flatten_body_blocks(content, out, warnings);
                }
            }
            "customXml" | "ins" | "moveTo" | "smartTag" => {
                flatten_body_blocks(child, out, warnings);
            }
            "del" | "moveFrom" => {
                warnings.add("Tracked deletions were omitted; tracked insertions were kept.");
            }
            "altChunk" => {
                warnings.add(
                    "Alternate-format content chunks (altChunk) are not supported and were skipped.",
                );
            }
            _ => {
                flatten_body_blocks(child, out, warnings);
            }
        }
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_text::{layout_rich_frames, FlowFrameSpec, RichFrameLayout, RichTextMeasurer};
    use crate::table_ops::{format_at, MergedCell, TableCellAlign};
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

    const LETTER_SECT: &str = r#"<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>"#;

    const BASE_STYLES: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;

    fn styles_xml(inner: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{inner}</w:styles>"#
        )
    }

    fn base_styles(extra: &str) -> String {
        styles_xml(&format!("{BASE_STYLES}{extra}"))
    }

    fn document_xml(body: &str, section: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NS}><w:body>{body}<w:sectPr>{section}</w:sectPr></w:body></w:document>"#
        )
    }

    fn zip_bytes(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in parts {
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            writer.start_file(*name, options).expect("start zip file");
            writer.write_all(data).expect("write zip entry");
        }
        writer.finish().expect("finish zip").into_inner()
    }

    fn import_owned_parts(
        items: &[(String, Vec<u8>)],
        options: &DocxImportOptions,
    ) -> Result<DocxImportResult, String> {
        let refs: Vec<(&str, &[u8])> = items
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_slice()))
            .collect();
        import_docx_bytes(&zip_bytes(&refs), options)
    }

    fn import_parts(
        items: &[(&str, String)],
        options: &DocxImportOptions,
    ) -> Result<DocxImportResult, String> {
        let owned: Vec<(String, Vec<u8>)> = items
            .iter()
            .map(|(name, data)| (name.to_string(), data.as_bytes().to_vec()))
            .collect();
        import_owned_parts(&owned, options)
    }

    fn import_text(parts: &[(&str, String)]) -> DocxImportResult {
        import_parts(parts, &DocxImportOptions::default()).expect("import should succeed")
    }

    fn simple_parts_with_body(body: &str) -> Vec<(&'static str, String)> {
        vec![
            ("word/document.xml", document_xml(body, LETTER_SECT)),
            ("word/styles.xml", base_styles("")),
        ]
    }

    fn all_elements(result: &DocxImportResult) -> Vec<&LayoutElement> {
        result
            .document
            .pages
            .iter()
            .flat_map(|page| page.elements.values())
            .collect()
    }

    fn table_cell_with(text: &str, tc_pr: &str, bold: bool) -> String {
        let run_props = if bold { "<w:rPr><w:b/></w:rPr>" } else { "" };
        format!(
            r#"<w:tc><w:tcPr>{tc_pr}</w:tcPr><w:p><w:r>{run_props}<w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    }

    fn table_cell(text: &str, tc_pr: &str) -> String {
        table_cell_with(text, tc_pr, false)
    }

    fn table_wrapper(rows_xml: &str) -> String {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="8" w:color="4472C4"/><w:left w:val="single" w:sz="8" w:color="4472C4"/><w:bottom w:val="single" w:sz="8" w:color="4472C4"/><w:right w:val="single" w:sz="8" w:color="4472C4"/><w:insideH w:val="single" w:sz="8" w:color="4472C4"/><w:insideV w:val="single" w:sz="8" w:color="4472C4"/></w:tblBorders><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>{rows_xml}</w:tbl>"#
        )
    }

    /// Two-column table with one text cell per column, an explicit row height and the listed
    /// `tblHeader` marks. Row 0's first cell is bold and shaded so header formatting is visible.
    fn simple_table_xml(header_marks: &[bool], row_height_twips: u32) -> String {
        let mut rows = String::new();
        for (row, header) in header_marks.iter().enumerate() {
            rows.push_str("<w:tr><w:trPr>");
            if *header {
                rows.push_str("<w:tblHeader/>");
            }
            rows.push_str(&format!(
                r#"<w:trHeight w:val="{row_height_twips}"/></w:trPr>"#
            ));
            let first_props = if row == 0 {
                r#"<w:tcW w:w="4500" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="D9E2F3"/>"#
            } else {
                r#"<w:tcW w:w="4500" w:type="dxa"/>"#
            };
            rows.push_str(&table_cell_with(&format!("R{row}"), first_props, row == 0));
            rows.push_str(&table_cell(
                &format!("C{row}"),
                r#"<w:tcW w:w="4500" w:type="dxa"/>"#,
            ));
            rows.push_str("</w:tr>");
        }
        table_wrapper(&rows)
    }

    /// Two-column table whose first column has a vertical merge over `merge_start..=merge_end`
    /// (0-based rows). Optionally marks row 0 as a header and shades the second cell of one row.
    fn vertical_merge_table_xml(
        row_count: usize,
        row_height_twips: u32,
        header: bool,
        merge_start: usize,
        merge_end: usize,
        shaded_second_cell_row: Option<usize>,
    ) -> String {
        let mut rows = String::new();
        for row in 0..row_count {
            rows.push_str("<w:tr><w:trPr>");
            if header && row == 0 {
                rows.push_str("<w:tblHeader/>");
            }
            rows.push_str(&format!(
                r#"<w:trHeight w:val="{row_height_twips}"/></w:trPr>"#
            ));
            let (first_props, first_text, bold) = if header && row == 0 {
                (
                    r#"<w:tcW w:w="9000" w:type="dxa"/><w:gridSpan w:val="2"/><w:shd w:val="clear" w:color="auto" w:fill="D9E2F3"/>"#,
                    "Header".to_string(),
                    true,
                )
            } else if row == merge_start {
                (
                    r#"<w:tcW w:w="4500" w:type="dxa"/><w:vMerge w:val="restart"/>"#,
                    "Merged".to_string(),
                    false,
                )
            } else if row > merge_start && row <= merge_end {
                (
                    r#"<w:tcW w:w="4500" w:type="dxa"/><w:vMerge/>"#,
                    String::new(),
                    false,
                )
            } else {
                (
                    r#"<w:tcW w:w="4500" w:type="dxa"/>"#,
                    format!("R{row}"),
                    false,
                )
            };
            rows.push_str(&table_cell_with(&first_text, first_props, bold));
            if header && row == 0 {
                // The header is one cell spanning both columns (a horizontal merge that also has to
                // survive header repetition).
                rows.push_str("</w:tr>");
                continue;
            }
            let second_props = if shaded_second_cell_row == Some(row) {
                r#"<w:tcW w:w="4500" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="FCE4D6"/>"#
            } else {
                r#"<w:tcW w:w="4500" w:type="dxa"/>"#
            };
            rows.push_str(&table_cell(&format!("C{row}"), second_props));
            rows.push_str("</w:tr>");
        }
        table_wrapper(&rows)
    }

    fn text_frames(result: &DocxImportResult) -> Vec<(&LayoutElement, &str, &TextStyle)> {
        result
            .document
            .pages
            .iter()
            .flat_map(|page| page.elements.values())
            .filter_map(|element| match &element.payload {
                ElementPayload::TextFrame { text, style, .. } => {
                    Some((element, text.as_str(), style))
                }
                _ => None,
            })
            .collect()
    }

    fn find_frame<'a>(result: &'a DocxImportResult, needle: &str) -> &'a LayoutElement {
        result
            .document
            .pages
            .iter()
            .flat_map(|page| page.elements.values())
            .find(|element| match &element.payload {
                ElementPayload::TextFrame { text, .. } => text.contains(needle),
                _ => false,
            })
            .unwrap_or_else(|| panic!("no text frame containing {needle:?}"))
    }

    fn has_text(result: &DocxImportResult, needle: &str) -> bool {
        result
            .document
            .pages
            .iter()
            .flat_map(|page| page.elements.values())
            .any(|element| matches!(&element.payload, ElementPayload::TextFrame { text, .. } if text.contains(needle)))
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "oxide_docx_test_{}_{}_{}",
            label,
            std::process::id(),
            stamp
        ))
    }

    fn tiny_png() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(4, 2, image::Rgba([220, 40, 40, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .expect("encode png");
        bytes.into_inner()
    }

    fn drawing_rels(target: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="{target}"/></Relationships>"#
        )
    }

    fn inline_drawing(rid: &str, cx: i64, cy: i64) -> String {
        format!(
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="1" name="InlinePic" descr="Inline image"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn anchored_drawing_with(
        rid: &str,
        cx: i64,
        cy: i64,
        pos_h: i64,
        pos_v: i64,
        behind_doc: bool,
        wrap: &str,
        wrap_attrs: &str,
        anchor_dist: Option<[i64; 4]>,
    ) -> String {
        let distances = match anchor_dist {
            Some([top, bottom, left, right]) => {
                format!(r#"distT="{top}" distB="{bottom}" distL="{left}" distR="{right}" "#)
            }
            None => String::new(),
        };
        let wrap_attrs = if wrap_attrs.is_empty() {
            String::new()
        } else {
            format!(" {wrap_attrs}")
        };
        let behind_doc = if behind_doc { 1 } else { 0 };
        format!(
            r#"<w:p><w:r><w:drawing><wp:anchor {distances}simplePos="0" relativeHeight="1" behindDoc="{behind_doc}" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{pos_h}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>{pos_v}</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/><wp:{wrap}{wrap_attrs}/><wp:docPr id="2" name="AnchorPic" descr="Anchored image"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn anchored_drawing(rid: &str, cx: i64, cy: i64, pos_h: i64, pos_v: i64, wrap: &str) -> String {
        anchored_drawing_with(
            rid,
            cx,
            cy,
            pos_h,
            pos_v,
            false,
            wrap,
            "",
            Some([0, 0, 0, 0]),
        )
    }

    fn import_anchored_body(body: &str) -> (DocxImportResult, PathBuf) {
        let dir = unique_temp_dir("anchor_wrap");
        let options = DocxImportOptions {
            base_name: Some("Wrap Test".to_string()),
            extract_assets_dir: Some(dir.clone()),
            ..DocxImportOptions::default()
        };
        let parts = vec![
            (
                "word/document.xml".to_string(),
                document_xml(body, LETTER_SECT).into_bytes(),
            ),
            (
                "word/_rels/document.xml.rels".to_string(),
                drawing_rels("media/image1.png").into_bytes(),
            ),
            ("word/styles.xml".to_string(), base_styles("").into_bytes()),
            ("word/media/image1.png".to_string(), tiny_png()),
        ];
        let result = import_owned_parts(&parts, &options).expect("anchored picture import");
        (result, dir)
    }

    fn anchored_picture(result: &DocxImportResult) -> &LayoutElement {
        let pictures: Vec<&LayoutElement> = all_elements(result)
            .into_iter()
            .filter(|element| matches!(element.payload, ElementPayload::PictureFrame { .. }))
            .collect();
        assert_eq!(pictures.len(), 1, "expected exactly one anchored picture");
        pictures[0]
    }

    struct FixedWidthMeasurer;

    impl RichTextMeasurer for FixedWidthMeasurer {
        fn measure(&self, text: &str, style: &TextStyle) -> f32 {
            text.chars().count() as f32 * style.font_size * 0.5
        }
    }

    fn layout_text_frame(frame: &LayoutElement) -> RichFrameLayout {
        let ElementPayload::TextFrame {
            text,
            style,
            padding_pt,
            columns,
            column_gutter_pt,
            vertical_align,
            hyphenate,
            artistic,
            first_line_indent_pt,
            ..
        } = &frame.payload
        else {
            panic!("text frame");
        };
        let spec = FlowFrameSpec {
            width: frame.width,
            height: frame.height,
            padding_pt: *padding_pt,
            columns: *columns,
            column_gutter_pt: *column_gutter_pt,
            vertical_align: *vertical_align,
            auto_shrink: false,
            hyphenate: *hyphenate,
            no_wrap: *artistic,
            wrap_obstacles: Vec::new(),
            first_line_indent_pt: *first_line_indent_pt,
        };
        layout_rich_frames(text, style, &[], &[spec], &FixedWidthMeasurer)
            .into_iter()
            .next()
            .expect("layout for one frame")
    }

    #[allow(clippy::too_many_arguments)]
    fn assert_indented_frame(
        result: &DocxImportResult,
        needle: &str,
        expected_x: f32,
        expected_width: f32,
        expected_padding: [f32; 4],
        expected_first_line_indent: f32,
        expected_first_line_x: f32,
        expected_continuation_x: f32,
    ) {
        let frame = find_frame(result, needle);
        assert!(
            (frame.x - expected_x).abs() < 0.01,
            "{needle}: x {} != {expected_x}",
            frame.x
        );
        assert!(
            (frame.width - expected_width).abs() < 0.01,
            "{needle}: width {} != {expected_width}",
            frame.width
        );
        let ElementPayload::TextFrame {
            padding_pt,
            first_line_indent_pt,
            ..
        } = &frame.payload
        else {
            panic!("{needle}: text frame");
        };
        assert_eq!(*padding_pt, expected_padding, "{needle}: padding");
        assert!(
            (*first_line_indent_pt - expected_first_line_indent).abs() < 0.01,
            "{needle}: first_line_indent_pt {first_line_indent_pt} != {expected_first_line_indent}"
        );
        let layout = layout_text_frame(frame);
        assert!(
            layout.lines.len() >= 2,
            "{needle}: expected wrapped lines, got {:?}",
            layout.lines
        );
        assert!(
            (layout.lines[0].x - expected_first_line_x).abs() < 0.01,
            "{needle}: first line x {} != {expected_first_line_x}",
            layout.lines[0].x
        );
        assert!(
            (layout.lines[1].x - expected_continuation_x).abs() < 0.01,
            "{needle}: continuation line x {} != {expected_continuation_x}",
            layout.lines[1].x
        );
    }

    fn text_run(text: &str) -> String {
        format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    }

    fn complex_field_xml(instr: &str, result: &str) -> String {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    }

    #[test]
    fn imports_paragraphs_styles_runs_and_page_breaks() {
        let styles = base_styles(
            r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="240" w:after="0"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:color w:val="2F5496"/><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="character" w:styleId="Emphasis"><w:name w:val="Emphasis"/><w:rPr><w:i/></w:rPr></w:style>"#,
        );
        let body = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="center"/></w:pPr><w:r><w:t>Title Here</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="both"/><w:ind w:left="720"/></w:pPr><w:r><w:t xml:space="preserve">Plain </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r><w:r><w:rPr><w:i/><w:u w:val="single"/><w:strike/><w:color w:val="FF0000"/><w:sz w:val="28"/></w:rPr><w:t>Styled</w:t></w:r><w:hyperlink r:id="rIdLink"><w:r><w:t>Link</w:t></w:r></w:hyperlink></w:p><w:p><w:r><w:rPr><w:rStyle w:val="Emphasis"/></w:rPr><w:t>Emphatic</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>Second Page</w:t></w:r></w:p>"#;
        let result = import_text(&[
            ("word/document.xml", document_xml(body, LETTER_SECT)),
            ("word/styles.xml", styles),
        ]);
        let doc = &result.document;
        assert_eq!(doc.title, "Imported Word Document.oxpub");
        assert_eq!(doc.pages.len(), 2);

        let heading = find_frame(&result, "Title Here");
        match &heading.payload {
            ElementPayload::TextFrame {
                style,
                paragraph_style_id,
                ..
            } => {
                assert_eq!(style.font_family, "Calibri");
                assert!((style.font_size - 16.0).abs() < 0.01);
                assert!(style.bold);
                assert_eq!(style.color, [47, 84, 150, 255]);
                assert_eq!(style.align, HorizontalAlign::Center);
                let style_id = paragraph_style_id.expect("heading paragraph style link");
                let named = doc.text_style_by_id(style_id).expect("registered style");
                assert_eq!(named.name, "heading 1");
                assert_eq!(named.style.font_size, 16.0);
            }
            _ => panic!("heading must be a text frame"),
        }

        let body_frame = find_frame(&result, "Plain BoldStyledLink");
        let ElementPayload::TextFrame {
            text, style, runs, ..
        } = &body_frame.payload
        else {
            panic!("body paragraph must be a text frame");
        };
        assert_eq!(text, "Plain BoldStyledLink");
        assert_eq!(style.align, HorizontalAlign::Justified);
        assert!((style.font_size - 11.0).abs() < 0.01);
        assert!(!style.bold);
        // content left = 72pt, plus the 720-twip (36pt) left indent; width = 468 - 36 = 432pt.
        assert!((body_frame.x - 108.0).abs() < 0.01);
        assert!((body_frame.width - 432.0).abs() < 0.01);
        let resolved = crate::model::resolve_text_runs(text, style, runs, &doc.character_styles);
        let bold = resolved
            .iter()
            .find(|(_, _, run_style)| run_style.bold)
            .expect("bold run");
        assert_eq!(&text[bold.0..bold.1], "Bold");
        let styled = resolved
            .iter()
            .find(|(_, _, run_style)| run_style.italic)
            .expect("styled run");
        assert_eq!(&text[styled.0..styled.1], "Styled");
        assert!(styled.2.underline);
        assert!(styled.2.strikethrough);
        assert_eq!(styled.2.color, [255, 0, 0, 255]);
        assert!((styled.2.font_size - 14.0).abs() < 0.01);
        assert!(doc.character_styles.len() >= 2);

        let emphasis = find_frame(&result, "Emphatic");
        match &emphasis.payload {
            ElementPayload::TextFrame { style, .. } => assert!(style.italic),
            _ => panic!("emphatic paragraph must be a text frame"),
        }

        let page_two = find_frame(&result, "Second Page");
        assert!(doc.pages[1].elements.contains_key(&page_two.id));
        assert!(!doc.pages[0].elements.contains_key(&page_two.id));
        assert!(doc.pages[0].elements.contains_key(&heading.id));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("Hyperlinks")));
    }

    #[test]
    fn imports_short_tables_with_merges_fills_and_header_rows_unchanged() {
        let table = r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="9000" w:type="dxa"/><w:jc w:val="center"/><w:tblBorders><w:top w:val="single" w:sz="8" w:color="4472C4"/><w:left w:val="single" w:sz="8" w:color="4472C4"/><w:bottom w:val="single" w:sz="8" w:color="4472C4"/><w:right w:val="single" w:sz="8" w:color="4472C4"/><w:insideH w:val="single" w:sz="8" w:color="4472C4"/><w:insideV w:val="single" w:sz="8" w:color="4472C4"/></w:tblBorders><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:shd w:val="clear" w:color="auto" w:fill="D9E2F3"/></w:tcPr><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Merged Header</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>Right</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Tall</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>D</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>E</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
        let result = import_text(&simple_parts_with_body(table));
        assert_eq!(
            result.document.pages.len(),
            1,
            "a table that fits its page must not create continuation pages"
        );
        assert_eq!(
            all_elements(&result)
                .iter()
                .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
                .count(),
            1,
            "a table that fits its page must not be split"
        );
        let table_element = all_elements(&result)
            .into_iter()
            .find(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .expect("table element");
        let ElementPayload::Table {
            rows,
            cols,
            cells,
            col_widths,
            row_heights,
            header_rows,
            merged_cells,
            cell_formats,
            cell_padding_pt,
            border_color,
            border_width,
            ..
        } = &table_element.payload
        else {
            unreachable!();
        };
        assert_eq!((*rows, *cols), (3, 3));
        assert_eq!(
            *header_rows, 1,
            "the single leading tblHeader row is stored on the imported table"
        );
        assert_eq!(cells[0][0], "Merged Header");
        assert_eq!(cells[0][1], "");
        assert_eq!(cells[0][2], "Right");
        assert_eq!(cells[1][0], "Tall");
        assert_eq!(cells[2][0], "");
        assert_eq!(cells[1][1], "B");
        assert_eq!(cells[2][2], "E");
        assert_eq!(
            merged_cells,
            &vec![
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 1,
                    col_span: 2
                },
                MergedCell {
                    row: 1,
                    col: 0,
                    row_span: 2,
                    col_span: 1
                }
            ]
        );
        assert!((table_element.width - 450.0).abs() < 0.01);
        assert!((table_element.x - 81.0).abs() < 0.01);
        let width_sum: f32 = col_widths.iter().sum();
        assert!((width_sum - 450.0).abs() < 0.01);
        assert!(row_heights.len() == 3 && row_heights.iter().all(|height| *height > 0.0));
        assert_eq!(*border_color, [68, 114, 196, 255]);
        assert!((*border_width - 1.0).abs() < 0.01);
        assert!((*cell_padding_pt - 5.4).abs() < 0.01);
        let header_format = format_at(cell_formats, 0, 0);
        assert!(header_format.bold);
        assert_eq!(header_format.fill, Some([217, 226, 243, 255]));
        let right_format = format_at(cell_formats, 0, 2);
        assert_eq!(right_format.align, Some(TableCellAlign::Right));
        assert!(
            !result
                .warnings
                .iter()
                .any(|warning| warning.contains("header-row repetition")),
            "leading header rows are now supported: {:?}",
            result.warnings
        );
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("table styles")));
    }

    #[test]
    fn splits_long_imported_table_across_pages_and_repeats_the_header_row() {
        let table = simple_table_xml(
            &[true, false, false, false, false, false, false, false],
            2400,
        );
        let body = format!(r#"{table}<w:p><w:r><w:t>After table</w:t></w:r></w:p>"#);
        let result = import_text(&simple_parts_with_body(&body));
        assert!(result.document.pages.len() >= 2);
        let first_page_tables: Vec<&LayoutElement> = result.document.pages[0]
            .elements
            .values()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        let second_page_tables: Vec<&LayoutElement> = result.document.pages[1]
            .elements
            .values()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        assert_eq!(first_page_tables.len(), 1);
        assert_eq!(second_page_tables.len(), 1);
        let first = first_page_tables[0];
        let second = second_page_tables[0];

        let ElementPayload::Table {
            rows: first_rows,
            cells: first_cells,
            row_heights: first_heights,
            header_rows: first_header_rows,
            cell_formats: first_formats,
            ..
        } = &first.payload
        else {
            unreachable!();
        };
        let ElementPayload::Table {
            rows: second_rows,
            cells: second_cells,
            row_heights: second_heights,
            header_rows: second_header_rows,
            cell_formats: second_formats,
            col_widths: second_widths,
            ..
        } = &second.payload
        else {
            unreachable!();
        };
        // 120 pt rows on a 648 pt body: header + four body rows, then header + three body rows.
        assert_eq!(*first_rows, 5);
        assert_eq!(*second_rows, 4);
        assert_eq!(*first_header_rows, 1);
        assert_eq!(*second_header_rows, 1);
        assert_eq!(first_cells[0], vec!["R0".to_string(), "C0".to_string()]);
        assert_eq!(first_cells[4], vec!["R4".to_string(), "C4".to_string()]);
        assert_eq!(second_cells[0], vec!["R0".to_string(), "C0".to_string()]);
        assert_eq!(second_cells[1], vec!["R5".to_string(), "C5".to_string()]);
        assert_eq!(second_cells[3], vec!["R7".to_string(), "C7".to_string()]);
        assert_eq!(first_heights, &vec![120.0; 5]);
        assert_eq!(second_heights, &vec![120.0; 4]);
        // First fragment starts at the top of page 1; the continuation starts at the top content
        // margin of page 2 and keeps the table's x/width.
        assert!((first.y - 72.0).abs() < 0.01);
        assert!((second.y - 72.0).abs() < 0.01);
        assert!((first.x - second.x).abs() < 0.01);
        assert!((first.width - second.width).abs() < 0.01);
        assert!((second_widths.iter().sum::<f32>() - 450.0).abs() < 0.01);
        // Header formatting is copied into the continuation.
        let first_header = format_at(first_formats, 0, 0);
        let second_header = format_at(second_formats, 0, 0);
        assert!(first_header.bold && second_header.bold);
        assert_eq!(first_header.fill, Some([217, 226, 243, 255]));
        assert_eq!(second_header.fill, Some([217, 226, 243, 255]));
        assert!(!format_at(second_formats, 1, 0).bold);
        // The old "repetition is not supported" warning is gone and a clean split warns nothing.
        assert!(
            !result
                .warnings
                .iter()
                .any(|warning| warning.contains("header-row repetition")),
            "{:?}",
            result.warnings
        );
        assert!(
            !result
                .warnings
                .iter()
                .any(|warning| warning.contains("split")),
            "a clean split should not warn: {:?}",
            result.warnings
        );
        // Flow after the table resumes below the last fragment on the continuation page, not back
        // on the previous page.
        let after = find_frame(&result, "After table");
        assert!(
            result.document.pages[1].elements.contains_key(&after.id),
            "content after a split table should continue on the continuation page"
        );
        assert!(
            after.y >= second.y + second.height - 0.01,
            "content after the table should start below the last fragment: {} vs {}",
            after.y,
            second.y + second.height
        );
    }

    #[test]
    fn split_imported_tables_store_header_rows_and_continuations_do_not_double_headers() {
        // Two leading tblHeader rows, 120 pt rows: page 1 gets header + body rows 2..4, page 2
        // gets header + body rows 5..7, page 3 gets header + body rows 8..9.
        let table = simple_table_xml(
            &[
                true, true, false, false, false, false, false, false, false, false,
            ],
            2400,
        );
        let result = import_text(&simple_parts_with_body(&table));
        let tables: Vec<&LayoutElement> = all_elements(&result)
            .into_iter()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        assert_eq!(
            tables.len(),
            3,
            "the long table should import as three page fragments"
        );
        for table in &tables {
            let ElementPayload::Table {
                header_rows, cells, ..
            } = &table.payload
            else {
                unreachable!();
            };
            assert_eq!(*header_rows, 2, "each fragment stores its two header rows");
            assert_eq!(cells[0][0], "R0");
            assert_eq!(cells[1][0], "R1");
        }
        let ElementPayload::Table {
            rows: second_rows,
            cols: second_cols,
            cells: second_cells,
            col_widths: second_col_widths,
            row_heights: second_row_heights,
            header_rows: second_header_rows,
            merged_cells: second_merges,
            cell_formats: second_formats,
            ..
        } = &tables[1].payload
        else {
            unreachable!();
        };
        assert_eq!(*second_rows, 5);
        assert_eq!(second_cells[2][0], "R5");
        assert_eq!(second_cells[4][0], "R7");

        // Splitting the continuation again repeats exactly its own leading header rows once per
        // resulting fragment; the original source table's headers are not added a second time.
        let source = TableFragmentData {
            rows: *second_rows,
            cols: *second_cols,
            cells: second_cells.clone(),
            col_widths: second_col_widths.clone(),
            row_heights: second_row_heights.clone(),
            merged_cells: second_merges.clone(),
            cell_formats: second_formats.clone(),
        };
        let plan = crate::table_ops::plan_table_split(
            *second_rows,
            second_row_heights,
            second_merges,
            *second_header_rows,
            360.0,
            360.0,
        );
        assert_eq!(plan.fragments.len(), 3);
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        for fragment in &plan.fragments {
            assert_eq!(fragment.header_rows, 2);
            let header_cells: Vec<usize> = fragment
                .source_rows
                .iter()
                .copied()
                .filter(|row| *row < 2)
                .collect();
            assert_eq!(
                header_cells,
                vec![0, 1],
                "each fragment contains the header rows exactly once: {:?}",
                fragment.source_rows
            );
            let data = crate::table_ops::fragment_table_data(&source, &fragment.source_rows);
            assert_eq!(data.cells[0][0], "R0");
            assert_eq!(data.cells[1][0], "R1");
        }
    }

    #[test]
    fn split_import_keeps_vertical_merge_groups_together_and_remaps_them() {
        // Body rows 4 and 5 are vertically merged; the naive 5-row boundary would cut the group, so
        // the importer ends the first fragment before the group instead.
        let table = vertical_merge_table_xml(8, 2400, true, 4, 5, Some(6));
        let result = import_text(&simple_parts_with_body(&table));
        let first_page_tables: Vec<&LayoutElement> = result.document.pages[0]
            .elements
            .values()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        let second_page_tables: Vec<&LayoutElement> = result.document.pages[1]
            .elements
            .values()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        assert_eq!(first_page_tables.len(), 1);
        assert_eq!(second_page_tables.len(), 1);

        let ElementPayload::Table {
            rows: first_rows,
            merged_cells: first_merges,
            cell_formats: first_formats,
            ..
        } = &first_page_tables[0].payload
        else {
            unreachable!();
        };
        let ElementPayload::Table {
            rows: second_rows,
            cells: second_cells,
            merged_cells: second_merges,
            cell_formats: second_formats,
            ..
        } = &second_page_tables[0].payload
        else {
            unreachable!();
        };
        // Page 1: header + body rows 1..3 (4 rows, 480 pt). The merge (rows 4..5) is kept whole
        // on page 2: header + rows 4..7 (5 rows, 600 pt).
        assert_eq!(*first_rows, 4);
        assert_eq!(*second_rows, 5);
        assert_eq!(
            first_merges,
            &vec![MergedCell {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 2
            }]
        );
        assert_eq!(
            second_merges,
            &vec![
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 1,
                    col_span: 2
                },
                MergedCell {
                    row: 1,
                    col: 0,
                    row_span: 2,
                    col_span: 1
                }
            ]
        );
        assert_eq!(second_cells[0], vec!["Header".to_string(), String::new()]);
        assert_eq!(second_cells[1][0], "Merged");
        assert_eq!(second_cells[2][0], "");
        assert_eq!(second_cells[4], vec!["R7".to_string(), "C7".to_string()]);
        // Header styling repeats; the shaded second cell of source row 6 maps to continuation row 3.
        assert!(format_at(second_formats, 0, 0).bold);
        assert_eq!(
            format_at(second_formats, 0, 0).fill,
            Some([217, 226, 243, 255])
        );
        assert_eq!(
            format_at(second_formats, 3, 1).fill,
            Some([252, 228, 214, 255])
        );
        assert!(format_at(first_formats, 0, 0).bold);
        // Avoiding the merge-group cut is not a fallback, so no split warnings are emitted.
        assert!(
            !result
                .warnings
                .iter()
                .any(|warning| warning.contains("split")),
            "{:?}",
            result.warnings
        );
    }

    #[test]
    fn split_import_surfaces_a_warning_for_a_merge_group_taller_than_a_page() {
        // The vertical merge spans body rows 1..7 (840 pt), taller than the 648 pt page body, so it
        // must be cut. The fallback copies the merge origin into the continuation fragment.
        let table = vertical_merge_table_xml(8, 2400, true, 1, 7, None);
        let result = import_text(&simple_parts_with_body(&table));
        let first_page_tables: Vec<&LayoutElement> = result.document.pages[0]
            .elements
            .values()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        let second_page_tables: Vec<&LayoutElement> = result.document.pages[1]
            .elements
            .values()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        assert_eq!(first_page_tables.len(), 1);
        assert_eq!(second_page_tables.len(), 1);
        let ElementPayload::Table {
            rows: first_rows,
            merged_cells: first_merges,
            ..
        } = &first_page_tables[0].payload
        else {
            unreachable!();
        };
        let ElementPayload::Table {
            rows: second_rows,
            cells: second_cells,
            merged_cells: second_merges,
            ..
        } = &second_page_tables[0].payload
        else {
            unreachable!();
        };
        // Page 1: header + body rows 1..4 (merge clipped to local row 1, span 4).
        assert_eq!(*first_rows, 5);
        assert_eq!(
            first_merges,
            &vec![
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 1,
                    col_span: 2
                },
                MergedCell {
                    row: 1,
                    col: 0,
                    row_span: 4,
                    col_span: 1
                }
            ]
        );
        // Page 2: repeated header + body rows 5..7; the clipped merge carries the origin text.
        assert_eq!(*second_rows, 4);
        assert_eq!(
            second_merges,
            &vec![
                MergedCell {
                    row: 0,
                    col: 0,
                    row_span: 1,
                    col_span: 2
                },
                MergedCell {
                    row: 1,
                    col: 0,
                    row_span: 3,
                    col_span: 1
                }
            ]
        );
        assert_eq!(second_cells[1][0], "Merged");
        assert!(
            result
                .warnings
                .iter()
                .any(|warning| warning.contains("vertically merged cell group")
                    && warning.contains("cut before row 6")),
            "{:?}",
            result.warnings
        );
    }

    #[test]
    fn warns_about_non_leading_header_row_marks() {
        let table = simple_table_xml(&[true, false, true], 2400);
        let result = import_text(&simple_parts_with_body(&table));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("header-row mark(s) after the leading header rows")));
        let tables: Vec<&LayoutElement> = all_elements(&result)
            .into_iter()
            .filter(|element| matches!(element.payload, ElementPayload::Table { .. }))
            .collect();
        assert_eq!(tables.len(), 1);
        let ElementPayload::Table { rows, .. } = &tables[0].payload else {
            unreachable!();
        };
        assert_eq!(
            *rows, 3,
            "all rows, including marked non-leading ones, are imported"
        );
    }

    #[test]
    fn extracts_inline_and_anchored_images() {
        let body = format!(
            "{}{}",
            inline_drawing("rIdImg1", 914_400, 457_200),
            anchored_drawing(
                "rIdImg1",
                457_200,
                457_200,
                914_400,
                1_828_800,
                "wrapSquare"
            )
        );
        let dir = unique_temp_dir("images");
        let options = DocxImportOptions {
            base_name: Some("Image Test".to_string()),
            extract_assets_dir: Some(dir.clone()),
            ..DocxImportOptions::default()
        };
        let parts = vec![
            (
                "word/document.xml".to_string(),
                document_xml(&body, LETTER_SECT).into_bytes(),
            ),
            (
                "word/_rels/document.xml.rels".to_string(),
                drawing_rels("media/image1.png").into_bytes(),
            ),
            ("word/styles.xml".to_string(), base_styles("").into_bytes()),
            ("word/media/image1.png".to_string(), tiny_png()),
        ];
        let result = import_owned_parts(&parts, &options).expect("image import");
        assert_eq!(result.document.title, "Image Test.oxpub");
        let pictures: Vec<&LayoutElement> = all_elements(&result)
            .into_iter()
            .filter(|element| matches!(element.payload, ElementPayload::PictureFrame { .. }))
            .collect();
        assert_eq!(pictures.len(), 2);
        let inline = pictures
            .iter()
            .find(|element| element.y < 120.0)
            .expect("inline picture");
        let anchored = pictures
            .iter()
            .find(|element| element.id != inline.id)
            .expect("anchored picture");
        assert!((inline.width - 72.0).abs() < 0.01);
        assert!((inline.height - 36.0).abs() < 0.01);
        assert!((inline.y - 72.0).abs() < 0.01);
        assert!((inline.x - (72.0 + (468.0 - 72.0) * 0.5)).abs() < 0.01);
        assert!((anchored.x - 72.0).abs() < 0.01);
        assert!((anchored.y - 144.0).abs() < 0.01);
        assert!((anchored.width - 36.0).abs() < 0.01);
        let ElementPayload::PictureFrame {
            image_path,
            effective_dpi,
            caption,
            alt_text,
            decorative,
            asset_name,
            ..
        } = &inline.payload
        else {
            panic!("inline picture");
        };
        let path = image_path.as_ref().expect("picture path");
        assert!(Path::new(path).exists());
        assert_eq!(*effective_dpi, 4);
        assert_eq!(caption, "Inline image");
        // Word's real Alt Text description (`wp:docPr/@descr`) maps to alt text, not the
        // picture name or asset filename; imports are never marked decorative automatically.
        assert_eq!(alt_text, "Inline image");
        assert!(!*decorative);
        assert!(asset_name.ends_with(".png"));
        let ElementPayload::PictureFrame {
            alt_text,
            decorative,
            ..
        } = &anchored.payload
        else {
            panic!("anchored picture");
        };
        assert_eq!(alt_text, "Anchored image");
        assert!(!*decorative);
        assert_eq!(result.asset_paths.len(), 1);
        assert!(result.asset_paths[0].exists());
        // wrapSquare is now mapped into the native obstacle settings rather than warned about.
        assert!(!result
            .warnings
            .iter()
            .any(|warning| warning.contains("text wrap")));
        assert_eq!(anchored.text_wrap.mode, TextWrapMode::Square);
        assert_eq!(anchored.text_wrap.side, TextWrapSide::BothSides);
        assert_eq!(inline.text_wrap, TextWrapSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn docx_alt_text_uses_description_only_and_never_falls_back() {
        // A real Word Alt Text description becomes alt text; the picture name/filename and the
        // existing caption fallback are not accessibility descriptions.
        let (with_descr, dir) = import_anchored_body(&inline_drawing("rIdImg1", 914_400, 457_200));
        let picture = anchored_picture(&with_descr);
        let ElementPayload::PictureFrame {
            alt_text,
            decorative,
            caption,
            ..
        } = &picture.payload
        else {
            panic!("inline picture");
        };
        assert_eq!(alt_text, "Inline image");
        assert!(!*decorative);
        assert_eq!(caption, "Inline image");
        let _ = std::fs::remove_dir_all(&dir);

        // Without `wp:docPr/@descr` the importer leaves alt text empty: no filename, picture-name
        // or caption fallback, and pictures are never auto-marked decorative.
        let body =
            inline_drawing("rIdImg1", 914_400, 457_200).replace(" descr=\"Inline image\"", "");
        assert!(!body.contains("descr="), "fixture must omit descr");
        let (without_descr, dir) = import_anchored_body(&body);
        let picture = anchored_picture(&without_descr);
        let ElementPayload::PictureFrame {
            alt_text,
            decorative,
            caption,
            ..
        } = &picture.payload
        else {
            panic!("inline picture");
        };
        assert!(
            alt_text.is_empty(),
            "missing description must import as empty alt text, got {alt_text:?}"
        );
        assert!(!*decorative);
        // Existing caption fallback behavior is unchanged by the accessibility mapping.
        assert_eq!(caption, "InlinePic");
        let _ = std::fs::remove_dir_all(&dir);

        // Word's Alt Text "Title" (`wp:docPr/@title`) is used when no Description is present.
        let body = inline_drawing("rIdImg1", 914_400, 457_200)
            .replace(" descr=\"Inline image\"", " title=\"Bicycle\"");
        assert!(!body.contains("descr="), "fixture must omit descr");
        let (title_only, dir) = import_anchored_body(&body);
        let picture = anchored_picture(&title_only);
        let ElementPayload::PictureFrame {
            alt_text,
            decorative,
            ..
        } = &picture.payload
        else {
            panic!("inline picture");
        };
        assert_eq!(alt_text, "Bicycle");
        assert!(!*decorative);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maps_anchored_image_wrap_modes_sides_and_behind_text() {
        let cases: &[(&str, &str, bool, TextWrapMode, TextWrapSide)] = &[
            (
                "wrapSquare",
                "",
                false,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            ),
            (
                "wrapSquare",
                r#"wrapText="left""#,
                false,
                TextWrapMode::Square,
                TextWrapSide::LeftSide,
            ),
            (
                "wrapSquare",
                r#"wrapText="right""#,
                false,
                TextWrapMode::Square,
                TextWrapSide::RightSide,
            ),
            (
                "wrapSquare",
                r#"wrapText="largest""#,
                false,
                TextWrapMode::Square,
                TextWrapSide::LargestGap,
            ),
            (
                "wrapSquare",
                r#"wrapText="bothSides""#,
                false,
                TextWrapMode::Square,
                TextWrapSide::BothSides,
            ),
            (
                "wrapTight",
                r#"wrapText="left""#,
                false,
                TextWrapMode::Tight,
                TextWrapSide::LeftSide,
            ),
            (
                "wrapThrough",
                r#"wrapText="right""#,
                false,
                TextWrapMode::Contour,
                TextWrapSide::RightSide,
            ),
            (
                "wrapTopAndBottom",
                "",
                false,
                TextWrapMode::Jump,
                TextWrapSide::BothSides,
            ),
            (
                "wrapNone",
                "",
                false,
                TextWrapMode::None,
                TextWrapSide::BothSides,
            ),
            (
                "wrapSquare",
                "",
                true,
                TextWrapMode::None,
                TextWrapSide::BothSides,
            ),
            (
                "wrapSquare",
                r#"wrapText="left""#,
                true,
                TextWrapMode::None,
                TextWrapSide::BothSides,
            ),
        ];
        for &(wrap, wrap_attrs, behind_doc, expected_mode, expected_side) in cases {
            let body = anchored_drawing_with(
                "rIdImg1",
                914_400,
                457_200,
                914_400,
                1_828_800,
                behind_doc,
                wrap,
                wrap_attrs,
                Some([0, 0, 0, 0]),
            );
            let (result, dir) = import_anchored_body(&body);
            let picture = anchored_picture(&result);
            assert_eq!(
                picture.text_wrap.mode, expected_mode,
                "mode for {wrap} {wrap_attrs} (behind={behind_doc})"
            );
            assert_eq!(
                picture.text_wrap.side, expected_side,
                "side for {wrap} {wrap_attrs} (behind={behind_doc})"
            );
            assert!(
                !result
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("not mapped")),
                "stale wrap warning for {wrap} {wrap_attrs}: {:?}",
                result.warnings
            );
            let has_approx_warning = result
                .warnings
                .iter()
                .any(|warning| warning.contains("approximated"));
            if !behind_doc && matches!(wrap, "wrapTight" | "wrapThrough") {
                assert!(
                    has_approx_warning,
                    "tight/through geometry must keep an approximation warning"
                );
            } else {
                assert!(
                    !has_approx_warning,
                    "no approximation warning expected for {wrap} {wrap_attrs}"
                );
            }
            assert_eq!(
                result
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("behind text")),
                behind_doc,
                "behind-text warning mismatch for {wrap} {wrap_attrs}"
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn warns_for_unsupported_wrap_elements_and_side_flags() {
        let body = anchored_drawing_with(
            "rIdImg1",
            914_400,
            457_200,
            914_400,
            1_828_800,
            false,
            "wrapPolygonLike",
            "",
            Some([0, 0, 0, 0]),
        );
        let (result, dir) = import_anchored_body(&body);
        assert_eq!(
            anchored_picture(&result).text_wrap,
            TextWrapSettings::default()
        );
        assert!(result.warnings.iter().any(|warning| {
            warning.contains("wrapPolygonLike") && warning.contains("not supported")
        }));
        let _ = std::fs::remove_dir_all(&dir);

        let body = anchored_drawing_with(
            "rIdImg1",
            914_400,
            457_200,
            914_400,
            1_828_800,
            false,
            "wrapSquare",
            r#"wrapText="diagonal""#,
            Some([0, 0, 0, 0]),
        );
        let (result, dir) = import_anchored_body(&body);
        let wrap = &anchored_picture(&result).text_wrap;
        assert_eq!(wrap.mode, TextWrapMode::Square);
        assert_eq!(wrap.side, TextWrapSide::BothSides);
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("diagonal") && warning.contains("both sides")));
        assert!(!result
            .warnings
            .iter()
            .any(|warning| warning.contains("not mapped")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maps_wrap_distances_from_anchor_and_wrap_element_and_clamps() {
        // Wrap distances commonly live on wp:anchor; the wrap element has no distance attrs.
        let body = anchored_drawing_with(
            "rIdImg1",
            914_400,
            457_200,
            914_400,
            1_828_800,
            false,
            "wrapSquare",
            r#"wrapText="right""#,
            Some([127_000, 0, 190_500, 254_000]),
        );
        let (result, dir) = import_anchored_body(&body);
        assert_eq!(
            anchored_picture(&result).text_wrap,
            TextWrapSettings {
                mode: TextWrapMode::Square,
                side: TextWrapSide::RightSide,
                top_pt: 10.0,
                bottom_pt: 0.0,
                left_pt: 15.0,
                right_pt: 20.0,
            }
        );
        let _ = std::fs::remove_dir_all(&dir);

        // Explicit wrap-element distances win over the anchor fallback.
        let body = anchored_drawing_with(
            "rIdImg1",
            914_400,
            457_200,
            914_400,
            1_828_800,
            false,
            "wrapSquare",
            r#"wrapText="left" distT="12700" distB="25400" distL="38100" distR="50800""#,
            Some([127_000, 127_000, 127_000, 127_000]),
        );
        let (result, dir) = import_anchored_body(&body);
        assert_eq!(
            anchored_picture(&result).text_wrap,
            TextWrapSettings {
                mode: TextWrapMode::Square,
                side: TextWrapSide::LeftSide,
                top_pt: 1.0,
                bottom_pt: 2.0,
                left_pt: 3.0,
                right_pt: 4.0,
            }
        );
        let _ = std::fs::remove_dir_all(&dir);

        // No distance anywhere uses the model default (6 pt); explicit zero stays zero.
        let body = anchored_drawing_with(
            "rIdImg1",
            914_400,
            457_200,
            914_400,
            1_828_800,
            false,
            "wrapSquare",
            "",
            Some([0, 0, 0, 0]),
        )
        .replace(r#"distT="0" distB="0" distL="0" distR="0""#, "");
        let (result, dir) = import_anchored_body(&body);
        assert_eq!(
            anchored_picture(&result).text_wrap,
            TextWrapSettings {
                mode: TextWrapMode::Square,
                side: TextWrapSide::BothSides,
                ..TextWrapSettings::default()
            }
        );
        let _ = std::fs::remove_dir_all(&dir);

        // Negative distances clamp to zero, huge ones to the model maximum, and malformed ones
        // fall back to the anchor value (6 pt here).
        let body = anchored_drawing_with(
            "rIdImg1",
            914_400,
            457_200,
            914_400,
            1_828_800,
            false,
            "wrapSquare",
            r#"distT="-12700" distB="1e30" distL="not-a-number" distR="12700""#,
            Some([0, 0, 76_200, 0]),
        );
        let (result, dir) = import_anchored_body(&body);
        assert_eq!(
            anchored_picture(&result).text_wrap,
            TextWrapSettings {
                mode: TextWrapMode::Square,
                side: TextWrapSide::BothSides,
                top_pt: 0.0,
                bottom_pt: MAX_TEXT_WRAP_DISTANCE_PT,
                left_pt: 6.0,
                right_pt: 1.0,
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_image_formats_warn_without_failing() {
        let body = inline_drawing("rIdImg1", 914_400, 457_200);
        let dir = unique_temp_dir("emf");
        let options = DocxImportOptions {
            extract_assets_dir: Some(dir.clone()),
            ..DocxImportOptions::default()
        };
        let parts = vec![
            (
                "word/document.xml".to_string(),
                document_xml(&body, LETTER_SECT).into_bytes(),
            ),
            (
                "word/_rels/document.xml.rels".to_string(),
                drawing_rels("media/image1.emf").into_bytes(),
            ),
            ("word/styles.xml".to_string(), base_styles("").into_bytes()),
            ("word/media/image1.emf".to_string(), b"not-an-emf".to_vec()),
        ];
        let result = import_owned_parts(&parts, &options).expect("import should not fail");
        assert!(all_elements(&result)
            .iter()
            .all(|element| !matches!(element.payload, ElementPayload::PictureFrame { .. })));
        assert!(result.asset_paths.is_empty());
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("Unsupported image format")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn applies_bullet_and_decimal_list_markers() {
        let numbering = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="space"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/><w:suff w:val="space"/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/><w:sz w:val="22"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#.to_string();
        let list_paragraph = |num_id: &str, text: &str| {
            format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num_id}"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
            )
        };
        let body = format!(
            "{}{}{}{}",
            list_paragraph("2", "Bullet"),
            list_paragraph("1", "One"),
            list_paragraph("2", "Second bullet"),
            list_paragraph("1", "Two")
        );
        let mut parts = simple_parts_with_body(&body);
        parts.push(("word/numbering.xml", numbering));
        let result = import_text(&parts);
        assert!(has_text(&result, "• Bullet"));
        assert!(has_text(&result, "• Second bullet"));
        // The bullet level's synthetic Symbol font must not leak onto the mapped Unicode bullet.
        match &find_frame(&result, "• Bullet").payload {
            ElementPayload::TextFrame { style, .. } => assert_eq!(style.font_family, "Calibri"),
            _ => panic!("bullet frame"),
        }
        assert!(has_text(&result, "1. One"));
        // The numbering instance is shared across the intervening bullet list, so it continues
        // at 2 rather than restarting.
        assert!(has_text(&result, "2. Two"));
        assert!(!result
            .warnings
            .iter()
            .any(|warning| warning.contains("missing numbering definition")));
    }

    #[test]
    fn maps_first_line_and_hanging_indents_into_frame_geometry() {
        let long = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega";
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:t xml:space="preserve">NoIndent {0}</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:ind w:left="720" w:firstLine="720"/></w:pPr><w:r><w:t xml:space="preserve">FirstLine {0}</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:r><w:t xml:space="preserve">HangingLeft {0}</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:ind w:hanging="360"/></w:pPr><w:r><w:t xml:space="preserve">HangingNoLeft {0}</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:ind w:firstLine="720"/></w:pPr><w:r><w:t xml:space="preserve">FirstLineOnly {0}</w:t></w:r></w:p>"#,
                r#"<w:p><w:pPr><w:ind w:left="720" w:right="360" w:hanging="360"/></w:pPr><w:r><w:t xml:space="preserve">HangingRight {0}</w:t></w:r></w:p>"#,
            ),
            long
        );
        let result = import_text(&simple_parts_with_body(&body));

        // No indent keeps the historical geometry: x = content-left, full content width.
        assert_indented_frame(&result, "NoIndent ", 72.0, 468.0, [0.0; 4], 0.0, 0.0, 0.0);
        // Positive firstLine (720 twips = 36 pt) shifts only the first line; with a left indent
        // the frame x moves right as before and width shrinks by that left indent.
        assert_indented_frame(
            &result,
            "FirstLine ",
            108.0,
            432.0,
            [0.0; 4],
            36.0,
            36.0,
            0.0,
        );
        // Hanging with a left indent: the 36 pt left indent lives in the left padding, the frame
        // starts at the column edge, normal lines keep their old x, and the first line extends
        // 18 pt (360 twips) left of them.
        assert_indented_frame(
            &result,
            "HangingLeft ",
            72.0,
            468.0,
            [0.0, 0.0, 0.0, 36.0],
            -18.0,
            18.0,
            36.0,
        );
        // Hanging without a left indent keeps the normal frame geometry; the engine clamps the
        // first line to the frame's left edge, so visible layout stays flush at the frame edge.
        assert_indented_frame(
            &result,
            "HangingNoLeft ",
            72.0,
            468.0,
            [0.0; 4],
            -18.0,
            0.0,
            0.0,
        );
        // Positive firstLine without a left indent only sets the signed field.
        assert_indented_frame(
            &result,
            "FirstLineOnly ",
            72.0,
            468.0,
            [0.0; 4],
            36.0,
            36.0,
            0.0,
        );
        // The right indent still narrows the hanging frame: width = column - right indent.
        assert_indented_frame(
            &result,
            "HangingRight ",
            72.0,
            450.0,
            [0.0, 0.0, 0.0, 36.0],
            -18.0,
            18.0,
            36.0,
        );
        // The old approximation warning must be gone now that indents are mapped.
        assert!(!result
            .warnings
            .iter()
            .any(|warning| warning.contains("First-line and hanging indents")));
    }

    #[test]
    fn maps_body_page_and_numpages_fields_to_dynamic_tokens() {
        let body = format!(
            r#"<w:p>{}{}{}{}{}</w:p><w:p><w:fldSimple w:instr=" PAGE "><w:r><w:t>2</w:t></w:r></w:fldSimple><w:r><w:t xml:space="preserve"> / </w:t></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>4</w:t></w:r></w:fldSimple></w:p>"#,
            text_run("Page "),
            complex_field_xml(" PAGE ", &text_run("1")),
            text_run(" of "),
            complex_field_xml(" NUMPAGES ", &text_run("3")),
            text_run(".")
        );
        let result = import_text(&simple_parts_with_body(&body));
        assert!(has_text(&result, "Page {#page} of {#total}."));
        assert!(has_text(&result, "{#page} / {#total}"));
        assert!(!has_text(&result, "Page 1 of 3"));
        let frame = find_frame(&result, "Page {#page}");
        let ElementPayload::TextFrame { text, runs, .. } = &frame.payload else {
            panic!("text frame");
        };
        assert_eq!(text, "Page {#page} of {#total}.");
        for run in runs {
            assert!(text.is_char_boundary(run.start));
            assert!(text.is_char_boundary(run.end));
            assert!(run.start < run.end);
        }
    }

    #[test]
    fn maps_body_page_field_split_across_runs_without_duplicating_cached_result() {
        let body = concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">1 </w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> PA</w:instrText></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve">GE \* MERGEFORMAT </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t>1</w:t></w:r><w:r><w:t>1</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> 1</w:t></w:r></w:p>"#,
        );
        let result = import_text(&simple_parts_with_body(body));
        assert!(has_text(&result, "1 {#page} 1"));
        assert!(!has_text(&result, "{#page}{#page}"));
        assert!(!has_text(&result, "111"));
        let frame = find_frame(&result, "{#page}");
        let ElementPayload::TextFrame {
            text, style, runs, ..
        } = &frame.payload
        else {
            panic!("text frame");
        };
        assert_eq!(text, "1 {#page} 1");
        let token_start = text.find("{#page}").expect("token text");
        let token_end = token_start + "{#page}".len();
        let resolved =
            crate::model::resolve_text_runs(text, style, runs, &result.document.character_styles);
        assert!(
            resolved.iter().any(|(start, end, run_style)| {
                *start <= token_start && *end >= token_end && run_style.bold
            }),
            "the token should keep the cached result run formatting: {resolved:?}"
        );
    }

    #[test]
    fn keeps_unrelated_body_fields_cached_including_sectionpages() {
        let body = concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">Section </w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> SECTIONPAGES </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> / ref </w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF _Toc1 \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>4</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> / if </w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> IF PAGE &gt; 1 "1" "0" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><w:t xml:space="preserve"> / date </w:t></w:r>"#,
            r#"<w:fldSimple w:instr=" DATE "><w:r><w:t>2026-01-01</w:t></w:r></w:fldSimple>"#,
            r#"</w:p>"#,
        );
        let result = import_text(&simple_parts_with_body(body));
        assert!(has_text(
            &result,
            "Section 2 / ref 4 / if 1 / date 2026-01-01"
        ));
        assert!(!has_text(&result, "{#total}"));
        assert!(!has_text(&result, "{#page}"));
    }

    #[test]
    fn handles_nested_fields_without_rewriting_their_cached_results() {
        // A nested PAGE field in the outer field's instruction contributes no visible text.
        let nested_in_instruction = concat!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> IF </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>1</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> &gt; 1 "Yes" "No" </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>No</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        );
        let result = import_text(&simple_parts_with_body(nested_in_instruction));
        assert!(has_text(&result, "No"));
        assert!(!has_text(&result, "{#page}"));

        // A nested PAGE field inside another field's cached result stays cached; rewriting it
        // would alter the outer field's cached value.
        let nested_in_result = concat!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> QUOTE </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:t>1</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><w:t>!</w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        );
        let result = import_text(&simple_parts_with_body(nested_in_result));
        assert!(has_text(&result, "1!"));
        assert!(!has_text(&result, "{#page}"));
    }

    #[test]
    fn maps_header_footer_text_and_page_fields_to_master_page() {
        let header = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t xml:space="preserve">Header </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:hdr>"#.to_string();
        let footer = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Footer text</w:t></w:r></w:p></w:ftr>"#.to_string();
        let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdHeader" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rIdFooter" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#.to_string();
        let section = format!(
            r#"<w:headerReference w:type="default" r:id="rIdHeader"/><w:headerReference w:type="first" r:id="rIdHeader"/><w:footerReference w:type="default" r:id="rIdFooter"/>{LETTER_SECT}"#
        );
        let parts = vec![
            (
                "word/document.xml",
                document_xml("<w:p><w:r><w:t>Body</w:t></w:r></w:p>", &section),
            ),
            ("word/styles.xml", base_styles("")),
            ("word/_rels/document.xml.rels", rels),
            ("word/header1.xml", header),
            ("word/footer1.xml", footer),
        ];
        let result = import_text(&parts);
        let doc = &result.document;
        assert!(doc.show_master_items);
        assert_eq!(doc.master_page.elements.len(), 2);
        assert_eq!(doc.page_numbering.format, PageNumberFormat::Decimal);
        let master_texts: Vec<(&str, &TextStyle, f32)> = doc
            .master_page
            .elements
            .values()
            .filter_map(|element| match &element.payload {
                ElementPayload::TextFrame { text, style, .. } => {
                    Some((text.as_str(), style, element.y))
                }
                _ => None,
            })
            .collect();
        let header = master_texts
            .iter()
            .find(|(text, _, _)| text.contains("Header"))
            .expect("header frame");
        assert_eq!(header.0, "Header {#page}");
        assert!((header.2 - 36.0).abs() < 0.01);
        let footer = master_texts
            .iter()
            .find(|(text, _, _)| text.contains("Footer text"))
            .expect("footer frame");
        assert_eq!(footer.1.align, HorizontalAlign::Center);
        assert!(footer.2 > 600.0 && footer.2 < 792.0);
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("First-page and even-page")));
        // Body content stays on the regular page, not the master.
        assert!(has_text(&result, "Body"));
    }

    #[test]
    fn appends_footnote_text_and_keeps_equation_text() {
        let body = r#"<w:p><w:r><w:t xml:space="preserve">Text with note</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Equation: </w:t></w:r><m:oMath><m:r><m:t>x</m:t></m:r><m:r><m:t>=1</m:t></m:r></m:oMath></w:p>"#;
        let footnotes = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:t>Footnote body</w:t></w:r></w:p></w:footnote></w:footnotes>"#.to_string();
        let mut parts = simple_parts_with_body(body);
        parts.push(("word/footnotes.xml", footnotes));
        let result = import_text(&parts);
        assert_eq!(result.document.pages.len(), 2);
        assert!(has_text(&result, "Text with note[1]"));
        assert!(has_text(&result, "Footnotes"));
        assert!(has_text(&result, "[1] Footnote body"));
        assert!(has_text(&result, "Equation: x=1"));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("Footnotes")));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("Equations")));
    }

    #[test]
    fn handles_bom_entities_unicode_tabs_and_breaks() {
        let body = r#"<w:p><w:r><w:t>A &amp; B &lt; C &#x1F600; café</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve"> Bold</w:t></w:r></w:p><w:p><w:r><w:t>one</w:t><w:tab/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r></w:p>"#;
        let xml = document_xml(body, LETTER_SECT);
        let mut document_bytes = vec![0xEF, 0xBB, 0xBF];
        document_bytes.extend_from_slice(xml.as_bytes());
        let parts = vec![
            ("word/document.xml".to_string(), document_bytes),
            ("word/styles.xml".to_string(), base_styles("").into_bytes()),
        ];
        let result = import_owned_parts(&parts, &DocxImportOptions::default()).expect("import");
        let frame = find_frame(&result, "A & B");
        let ElementPayload::TextFrame {
            text, style, runs, ..
        } = &frame.payload
        else {
            panic!("text frame");
        };
        assert_eq!(text, "A & B < C 😀 café Bold");
        for run in runs {
            assert!(text.is_char_boundary(run.start));
            assert!(text.is_char_boundary(run.end));
            assert!(run.start < run.end);
        }
        let resolved =
            crate::model::resolve_text_runs(text, style, runs, &result.document.character_styles);
        let bold = resolved
            .iter()
            .find(|(_, _, run_style)| run_style.bold)
            .expect("bold run");
        assert_eq!(&text[bold.0..bold.1], " Bold");

        let tab_frame = find_frame(&result, "one");
        match &tab_frame.payload {
            ElementPayload::TextFrame { text, .. } => {
                assert_eq!(text, "one    two\nthree");
            }
            _ => panic!("text frame"),
        }
    }

    #[test]
    fn caps_pages_with_a_warning() {
        let mut body = String::new();
        for index in 1..=5 {
            body.push_str(&format!(
                r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>Page block {index}</w:t></w:r></w:p>"#
            ));
        }
        let options = DocxImportOptions {
            max_pages: 2,
            ..DocxImportOptions::default()
        };
        let result = import_parts(&simple_parts_with_body(&body), &options).expect("import");
        assert_eq!(result.document.pages.len(), 2);
        assert!(has_text(&result, "Page block 1"));
        assert!(has_text(&result, "Page block 2"));
        assert!(!has_text(&result, "Page block 3"));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("import limit of 2 page")));
    }

    #[test]
    fn malformed_and_degraded_inputs_return_errors_or_warnings() {
        let options = DocxImportOptions::default();
        assert!(import_docx_bytes(b"", &options).is_err());
        assert!(import_docx_bytes(b"this is not a zip archive", &options).is_err());

        let no_document = zip_bytes(&[("word/styles.xml", b"<w:styles/>")]);
        assert!(import_docx_bytes(&no_document, &options).is_err());

        let valid_parts = simple_parts_with_body("<w:p><w:r><w:t>Hello</w:t></w:r></w:p>");
        let owned: Vec<(String, Vec<u8>)> = valid_parts
            .iter()
            .map(|(name, data)| (name.to_string(), data.as_bytes().to_vec()))
            .collect();
        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_slice()))
            .collect();
        let valid = zip_bytes(&refs);
        assert!(import_docx_bytes(&valid[..valid.len() / 2], &options).is_err());

        let malformed = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>"#
            .to_string();
        let error = import_parts(&[("word/document.xml", malformed)], &options)
            .expect_err("malformed XML must be rejected");
        assert!(error.contains("malformed") || error.contains("XML"));

        // Missing optional parts degrade to warnings.
        let no_styles = import_parts(
            &[(
                "word/document.xml",
                document_xml("<w:p><w:r><w:t>No styles</w:t></w:r></w:p>", LETTER_SECT),
            )],
            &options,
        )
        .expect("missing styles is not fatal");
        assert_eq!(text_frames(&no_styles).len(), 1);
        assert!(no_styles
            .warnings
            .iter()
            .any(|warning| warning.contains("styles.xml is missing")));
    }

    #[test]
    fn resolves_style_chains_theme_fonts_and_missing_heading_fallbacks() {
        let theme = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Test"><a:themeElements><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Aptos Display"/></a:majorFont><a:minorFont><a:latin typeface="Aptos"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#.to_string();
        let styles = styles_xml(
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="24"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="BodyText"><w:name w:val="Body Text"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="120"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>"#,
        );
        let body = r#"<w:p><w:pPr><w:pStyle w:val="BodyText"/></w:pPr><w:r><w:t>Theme body</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Fallback heading</w:t></w:r></w:p>"#;
        let result = import_text(&[
            ("word/document.xml", document_xml(body, LETTER_SECT)),
            ("word/styles.xml", styles),
            ("word/theme/theme1.xml", theme),
        ]);
        let body_frame = find_frame(&result, "Theme body");
        match &body_frame.payload {
            ElementPayload::TextFrame {
                style,
                paragraph_style_id,
                ..
            } => {
                assert_eq!(style.font_family, "Aptos");
                assert!((style.font_size - 12.0).abs() < 0.01);
                assert!(style.italic);
                let id = paragraph_style_id.expect("linked paragraph style");
                let named = result.document.text_style_by_id(id).expect("named style");
                assert_eq!(named.name, "Body Text");
                assert!(named.style.italic);
                assert_eq!(named.style.font_family, "Aptos");
            }
            _ => panic!("body text frame"),
        }
        let heading = find_frame(&result, "Fallback heading");
        match &heading.payload {
            ElementPayload::TextFrame {
                style,
                paragraph_style_id,
                ..
            } => {
                assert!((style.font_size - 16.0).abs() < 0.01);
                assert!(style.bold);
                assert!(paragraph_style_id.is_some());
            }
            _ => panic!("heading frame"),
        }
    }

    #[test]
    fn imports_text_box_text_as_flow_content_with_warning() {
        let body = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="TextBox"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:txbx><w:txbxContent><w:p><w:r><w:t>Boxed text</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
        let result = import_text(&simple_parts_with_body(body));
        assert!(has_text(&result, "Boxed text"));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("text box")));
    }

    #[test]
    fn maps_page_size_orientation_margins_columns_and_page_numbering() {
        let body = r#"<w:p><w:r><w:t>Left column</w:t></w:r></w:p><w:p><w:r><w:br w:type="column"/></w:r><w:r><w:t>Right column</w:t></w:r></w:p>"#;
        let section = r#"<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/><w:pgMar w:top="720" w:right="1080" w:bottom="720" w:left="1440" w:header="720" w:footer="720"/><w:cols w:num="2" w:space="720"/><w:pgNumType w:fmt="upperRoman" w:start="3"/>"#;
        let result = import_text(&[
            ("word/document.xml", document_xml(body, section)),
            ("word/styles.xml", base_styles("")),
        ]);
        let doc = &result.document;
        assert_eq!(doc.format, PageFormat::LetterLandscape);
        assert_eq!(doc.pages.len(), 1);
        assert!((doc.margins.top - 36.0).abs() < 0.01);
        assert!((doc.margins.bottom - 36.0).abs() < 0.01);
        assert!((doc.margins.inside_left - 72.0).abs() < 0.01);
        assert!((doc.margins.outside_right - 54.0).abs() < 0.01);
        assert_eq!(doc.page_numbering.format, PageNumberFormat::RomanUpper);
        assert_eq!(doc.page_numbering.start_number, 3);
        let left = find_frame(&result, "Left column");
        let right = find_frame(&result, "Right column");
        // Content width 792 - 72 - 54 = 666; two columns with a 36pt gutter -> 315 each.
        assert!((left.width - 315.0).abs() < 0.01);
        assert!((left.x - 72.0).abs() < 0.01);
        assert!((right.width - 315.0).abs() < 0.01);
        assert!((right.x - (72.0 + 315.0 + 36.0)).abs() < 0.01);
        assert!(doc.pages[0].elements.contains_key(&left.id));
        assert!(doc.pages[0].elements.contains_key(&right.id));
    }
}
