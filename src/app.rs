use crate::jobs::atomic_write_file;
use crate::*;
use eframe::egui;

// Used to discard a partially spooled print job when the user cancels after
// StartDoc succeeded (EndDoc would flush the partial pages to the printer).
#[cfg(target_os = "windows")]
#[link(name = "gdi32")]
extern "system" {
    fn AbortDoc(hdc: *mut std::ffi::c_void) -> i32;
}
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::time::Instant;

// 6. TOOLS, INTERACTION STATE & APPLICATION CONTROLLER
// ============================================================================

/// Autosave session file (all tabs + baselines). Kept alongside the legacy
/// single-document `AUTOSAVE_FILE` so old recovery files can still be opened.
pub const AUTOSAVE_SESSION_FILE: &str = "oxide_autosave_session.json";

/// On-disk representation of one tab in an autosave session.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AutosaveSessionTab {
    doc: PublisherDocument,
    current_project_path: Option<String>,
    print_setup_settings: PrintSetupSettings,
    last_saved_state_json: String,
}

/// On-disk representation of the whole multi-tab workspace.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AutosaveSession {
    version: u32,
    active_idx: usize,
    tabs: Vec<AutosaveSessionTab>,
}

/// Origin of an in-flight background-removal job. Used to verify on the UI
/// thread that the target tab/element still exists (and still holds the same
/// source image) before applying the processed result.
#[derive(Clone, Debug)]
pub(crate) struct OnnxJobTarget {
    pub tab_idx: usize,
    pub elem_id: ElementId,
    pub master: bool,
    /// Originating page ID (None for master elements) so the result still lands
    /// on the right page if the user navigates/reorders pages while the job runs.
    pub page_id: Option<u64>,
    pub original_path: String,
}

/// Cached dirty-tracking state. Computing `content_json` (a full serde
/// serialization) on every UI frame is expensive, so the cache stores a
/// content fingerprint plus the serialized content and baseline. The
/// fingerprint is computed each call (cheap structural hash, no allocations for
/// the document body); `content_json` is only recomputed when the fingerprint
/// or the baseline actually changes.
#[derive(Default)]
pub(crate) struct ContentCache {
    valid: bool,
    fingerprint: u64,
    baseline: String,
    #[allow(dead_code)]
    cached_json: String,
    dirty: bool,
}

impl ContentCache {
    fn evaluate(
        &mut self,
        fingerprint: u64,
        baseline: &str,
        compute_json: impl FnOnce() -> String,
    ) -> bool {
        if self.valid && self.fingerprint == fingerprint && self.baseline == baseline {
            return self.dirty;
        }
        let json = compute_json();
        let dirty = json != baseline;
        self.valid = true;
        self.fingerprint = fingerprint;
        self.baseline = baseline.to_string();
        self.cached_json = json;
        self.dirty = dirty;
        dirty
    }

    fn invalidate(&mut self) {
        self.valid = false;
    }
}

fn hash_opt_string<H: Hasher>(h: &mut H, value: &Option<String>) {
    match value {
        Some(s) => {
            1u8.hash(h);
            s.hash(h);
        }
        None => 0u8.hash(h),
    }
}

fn hash_fill_content<H: Hasher>(h: &mut H, fill: &FillStyle) {
    match fill {
        FillStyle::None => 0u8.hash(h),
        FillStyle::Solid(c) => {
            1u8.hash(h);
            c.hash(h);
        }
        FillStyle::LinearGradient {
            start_color,
            end_color,
            angle_deg,
        } => {
            2u8.hash(h);
            start_color.hash(h);
            end_color.hash(h);
            angle_deg.to_bits().hash(h);
        }
    }
}

fn hash_stroke_content<H: Hasher>(h: &mut H, stroke: &StrokeStyle) {
    stroke.color.hash(h);
    stroke.width.to_bits().hash(h);
    stroke.dashed.hash(h);
    stroke.dotted.hash(h);
    std::mem::discriminant(&stroke.dash_pattern).hash(h);
}

fn hash_shadow_content<H: Hasher>(h: &mut H, shadow: &ShadowEffect) {
    shadow.enabled.hash(h);
    shadow.offset_x.to_bits().hash(h);
    shadow.offset_y.to_bits().hash(h);
    shadow.blur.to_bits().hash(h);
    shadow.color.hash(h);
}

fn hash_text_style_content<H: Hasher>(h: &mut H, style: &TextStyle) {
    style.font_family.hash(h);
    style.font_size.to_bits().hash(h);
    style.line_height_factor.to_bits().hash(h);
    style.space_after_pt.to_bits().hash(h);
    style.space_before_pt.to_bits().hash(h);
    style.color.hash(h);
    std::mem::discriminant(&style.align).hash(h);
    style.bold.hash(h);
    style.italic.hash(h);
    style.underline.hash(h);
    style.strikethrough.hash(h);
    style.outline_width.to_bits().hash(h);
    style.outline_color.hash(h);
    hash_shadow_content(h, &style.shadow);
    style.auto_shrink_to_fit.hash(h);
}

fn hash_text_style_overrides<H: Hasher>(h: &mut H, overrides: &TextStyleOverrides) {
    overrides.font_family.hash(h);
    overrides.font_size.hash(h);
    overrides.line_height_factor.hash(h);
    overrides.space_after_pt.hash(h);
    overrides.space_before_pt.hash(h);
    overrides.color.hash(h);
    overrides.align.hash(h);
    overrides.bold.hash(h);
    overrides.italic.hash(h);
    overrides.underline.hash(h);
    overrides.strikethrough.hash(h);
    overrides.outline_width.hash(h);
    overrides.outline_color.hash(h);
    overrides.shadow.hash(h);
    overrides.auto_shrink_to_fit.hash(h);
}

fn hash_document_text_style_content<H: Hasher>(h: &mut H, style: &DocumentTextStyle) {
    style.id.hash(h);
    style.name.hash(h);
    style.based_on.hash(h);
    // Next style is a style-definition property included in content_json; it must dirty the
    // document exactly like the other style-definition fields.
    style.next_style_id.hash(h);
    hash_text_style_content(h, &style.style);
    hash_text_style_overrides(h, &style.overrides);
}

fn hash_document_character_style_content<H: Hasher>(h: &mut H, style: &DocumentCharacterStyle) {
    style.id.hash(h);
    style.name.hash(h);
    let overrides = &style.overrides;
    hash_opt_string(h, &overrides.font_family);
    overrides.font_size.map(f32::to_bits).hash(h);
    overrides.font_scale.map(f32::to_bits).hash(h);
    overrides.tracking_pt.map(f32::to_bits).hash(h);
    overrides.word_spacing_pt.map(f32::to_bits).hash(h);
    overrides.baseline_shift_pt.map(f32::to_bits).hash(h);
    overrides.color.hash(h);
    overrides.bold.hash(h);
    overrides.italic.hash(h);
    overrides.underline.hash(h);
    overrides.strikethrough.hash(h);
}

fn hash_element_content<H: Hasher>(h: &mut H, elem: &LayoutElement) {
    elem.id.hash(h);
    elem.name.hash(h);
    elem.x.to_bits().hash(h);
    elem.y.to_bits().hash(h);
    elem.width.to_bits().hash(h);
    elem.height.to_bits().hash(h);
    elem.rotation_deg.to_bits().hash(h);
    elem.opacity.to_bits().hash(h);
    elem.locked.hash(h);
    elem.visible.hash(h);
    elem.layer_id.hash(h);
    if let Some(binding) = elem.smart_connector {
        1u8.hash(h);
        binding.start.element_id.hash(h);
        std::mem::discriminant(&binding.start.port).hash(h);
        binding.end.element_id.hash(h);
        std::mem::discriminant(&binding.end.port).hash(h);
    } else {
        0u8.hash(h);
    }
    if let Some(path) = &elem.vector_path {
        1u8.hash(h);
        path.closed.hash(h);
        path.nodes.len().hash(h);
        for node in &path.nodes {
            node.x.to_bits().hash(h);
            node.y.to_bits().hash(h);
        }
    } else {
        0u8.hash(h);
    }
    match &elem.payload {
        ElementPayload::TextFrame {
            text,
            style,
            columns,
            column_gutter_pt,
            padding_pt,
            vertical_align,
            is_overset,
            paragraph_style_id,
            runs,
            hyphenate,
            flow_prev,
            flow_next,
            artistic,
            auto_size,
            first_line_indent_pt,
            ..
        } => {
            1u8.hash(h);
            text.hash(h);
            paragraph_style_id.hash(h);
            artistic.hash(h);
            std::mem::discriminant(auto_size).hash(h);
            first_line_indent_pt.to_bits().hash(h);
            for run in runs {
                run.start.hash(h);
                run.end.hash(h);
                run.style_id.hash(h);
            }
            hyphenate.hash(h);
            flow_prev.hash(h);
            flow_next.hash(h);
            style.font_family.hash(h);
            style.font_size.to_bits().hash(h);
            style.line_height_factor.to_bits().hash(h);
            style.space_after_pt.to_bits().hash(h);
            style.space_before_pt.to_bits().hash(h);
            style.color.hash(h);
            std::mem::discriminant(&style.align).hash(h);
            style.bold.hash(h);
            style.italic.hash(h);
            style.underline.hash(h);
            style.strikethrough.hash(h);
            style.kerning_enabled.hash(h);
            style.outline_width.to_bits().hash(h);
            style.outline_color.hash(h);
            hash_shadow_content(h, &style.shadow);
            style.auto_shrink_to_fit.hash(h);
            columns.hash(h);
            column_gutter_pt.to_bits().hash(h);
            for p in padding_pt {
                p.to_bits().hash(h);
            }
            std::mem::discriminant(vertical_align).hash(h);
            is_overset.hash(h);
        }
        ElementPayload::Shape {
            kind,
            fill,
            stroke,
            shadow,
        } => {
            2u8.hash(h);
            std::mem::discriminant(kind).hash(h);
            if let ShapeKind::Rectangle { corner_radius }
            | ShapeKind::RoundedRect { corner_radius } = kind
            {
                corner_radius.to_bits().hash(h);
            }
            hash_fill_content(h, fill);
            hash_stroke_content(h, stroke);
            hash_shadow_content(h, shadow);
        }
        ElementPayload::Table {
            rows,
            cols,
            cells,
            col_widths,
            row_heights,
            auto_row_heights,
            header_rows,
            cell_padding_pt,
            border_color,
            border_width,
            header_fill,
            alt_row_fill,
            merged_cells,
            cell_formats,
        } => {
            3u8.hash(h);
            rows.hash(h);
            cols.hash(h);
            cells.hash(h);
            for w in col_widths {
                w.to_bits().hash(h);
            }
            for rh in row_heights {
                rh.to_bits().hash(h);
            }
            auto_row_heights.hash(h);
            header_rows.hash(h);
            cell_padding_pt.to_bits().hash(h);
            border_color.hash(h);
            border_width.to_bits().hash(h);
            header_fill.hash(h);
            alt_row_fill.hash(h);
            for m in merged_cells {
                m.row.hash(h);
                m.col.hash(h);
                m.row_span.hash(h);
                m.col_span.hash(h);
            }
            for f in cell_formats {
                f.row.hash(h);
                f.col.hash(h);
                f.format.bold.hash(h);
                f.format.italic.hash(h);
                f.format.underline.hash(h);
                f.format.color.hash(h);
                f.format.fill.hash(h);
                std::mem::discriminant(&f.format.align).hash(h);
            }
        }
        ElementPayload::PictureFrame {
            asset_name,
            image_path,
            effective_dpi,
            caption,
            alt_text,
            decorative,
            fill,
            stroke,
            corner_radius,
            shadow,
            crop,
            color_mode,
            adjustments,
            flip_h,
            flip_v,
            lock_aspect_ratio,
        } => {
            4u8.hash(h);
            asset_name.hash(h);
            image_path.hash(h);
            effective_dpi.hash(h);
            caption.hash(h);
            alt_text.hash(h);
            decorative.hash(h);
            hash_fill_content(h, fill);
            hash_stroke_content(h, stroke);
            corner_radius.to_bits().hash(h);
            hash_shadow_content(h, shadow);
            crop.left.to_bits().hash(h);
            crop.right.to_bits().hash(h);
            crop.top.to_bits().hash(h);
            crop.bottom.to_bits().hash(h);
            std::mem::discriminant(color_mode).hash(h);
            adjustments.fingerprint().hash(h);
            flip_h.hash(h);
            flip_v.hash(h);
            lock_aspect_ratio.hash(h);
        }
    }
}

fn hash_page_content<H: Hasher>(h: &mut H, page: &DocumentPage) {
    page.id.hash(h);
    page.label.hash(h);
    page.elements.len().hash(h);
    for (key, elem) in &page.elements {
        key.hash(h);
        hash_element_content(h, elem);
    }
}

fn hash_page_numbering<H: Hasher>(h: &mut H, numbering: &PageNumberingSettings) {
    std::mem::discriminant(&numbering.format).hash(h);
    numbering.start_number.hash(h);
    numbering.show_on_first_page.hash(h);
}

fn hash_page_sections<H: Hasher>(h: &mut H, sections: &[PageSection]) {
    sections.len().hash(h);
    for section in sections {
        section.start_page_id.hash(h);
        hash_page_numbering(h, &section.page_numbering);
    }
}

/// Structural fingerprint of exactly the fields included in
/// `PublisherDocument::content_json` (view/session fields excluded). The print
/// setup is serialized generically so new print-setup fields are covered
/// automatically.
fn content_fingerprint(doc: &PublisherDocument, print_setup: &PrintSetupSettings) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    doc.schema_version.hash(&mut h);
    doc.title.hash(&mut h);
    match doc.format {
        PageFormat::LetterPortrait => 0u8.hash(&mut h),
        PageFormat::LetterLandscape => 1u8.hash(&mut h),
        PageFormat::FolioPortrait => 2u8.hash(&mut h),
        PageFormat::FolioLandscape => 3u8.hash(&mut h),
        PageFormat::LegalPortrait => 4u8.hash(&mut h),
        PageFormat::LegalLandscape => 5u8.hash(&mut h),
        PageFormat::A4Portrait => 6u8.hash(&mut h),
        PageFormat::A4Landscape => 7u8.hash(&mut h),
        PageFormat::A3Portrait => 8u8.hash(&mut h),
        PageFormat::A3Landscape => 9u8.hash(&mut h),
        PageFormat::Tabloid => 10u8.hash(&mut h),
        PageFormat::BusinessCardUS => 11u8.hash(&mut h),
        PageFormat::VehicleDecal => 12u8.hash(&mut h),
        PageFormat::A5Portrait => 14u8.hash(&mut h),
        PageFormat::A5Landscape => 15u8.hash(&mut h),
        PageFormat::A6Portrait => 16u8.hash(&mut h),
        PageFormat::A6Landscape => 17u8.hash(&mut h),
        PageFormat::Photo3RPortrait => 18u8.hash(&mut h),
        PageFormat::Photo3RLandscape => 19u8.hash(&mut h),
        PageFormat::Photo4RPortrait => 20u8.hash(&mut h),
        PageFormat::Photo4RLandscape => 21u8.hash(&mut h),
        PageFormat::Photo5RPortrait => 22u8.hash(&mut h),
        PageFormat::Photo5RLandscape => 23u8.hash(&mut h),
        PageFormat::Photo8RPortrait => 24u8.hash(&mut h),
        PageFormat::Photo8RLandscape => 25u8.hash(&mut h),
        PageFormat::Photo10RPortrait => 26u8.hash(&mut h),
        PageFormat::Photo10RLandscape => 27u8.hash(&mut h),
        PageFormat::PvcIdSheet => 28u8.hash(&mut h),
        PageFormat::PvcIdSheetLandscape => 29u8.hash(&mut h),
        PageFormat::Custom {
            width_pt,
            height_pt,
        } => {
            13u8.hash(&mut h);
            width_pt.to_bits().hash(&mut h);
            height_pt.to_bits().hash(&mut h);
        }
    }
    doc.margins.top.to_bits().hash(&mut h);
    doc.margins.bottom.to_bits().hash(&mut h);
    doc.margins.inside_left.to_bits().hash(&mut h);
    doc.margins.outside_right.to_bits().hash(&mut h);
    doc.margins.bleed.to_bits().hash(&mut h);
    doc.pages.len().hash(&mut h);
    for page in &doc.pages {
        hash_page_content(&mut h, page);
    }
    hash_page_content(&mut h, &doc.master_page);
    doc.next_element_id.hash(&mut h);
    doc.user_guides.len().hash(&mut h);
    for guide in &doc.user_guides {
        std::mem::discriminant(&guide.orientation).hash(&mut h);
        guide.position_pt.to_bits().hash(&mut h);
    }
    doc.layers.len().hash(&mut h);
    for layer in &doc.layers {
        layer.id.hash(&mut h);
        layer.name.hash(&mut h);
        layer.visible.hash(&mut h);
        layer.locked.hash(&mut h);
        layer.printable.hash(&mut h);
        layer.color_tag.hash(&mut h);
    }
    std::mem::discriminant(&doc.color_scheme).hash(&mut h);
    hash_page_numbering(&mut h, &doc.page_numbering);
    hash_page_sections(&mut h, &doc.sections);
    doc.element_groups.len().hash(&mut h);
    for (elem_id, group_id) in &doc.element_groups {
        elem_id.hash(&mut h);
        group_id.hash(&mut h);
    }
    doc.csv_headers.hash(&mut h);
    doc.csv_rows.hash(&mut h);
    hash_opt_string(&mut h, &doc.author);
    doc.text_styles.len().hash(&mut h);
    for style in &doc.text_styles {
        hash_document_text_style_content(&mut h, style);
    }
    doc.character_styles.len().hash(&mut h);
    for style in &doc.character_styles {
        hash_document_character_style_content(&mut h, style);
    }
    doc.chart_groups.len().hash(&mut h);
    for (group_id, chart) in &doc.chart_groups {
        group_id.hash(&mut h);
        std::mem::discriminant(&chart.kind).hash(&mut h);
        chart.title.hash(&mut h);
        chart.categories.hash(&mut h);
        chart.series.len().hash(&mut h);
        for series in &chart.series {
            series.name.hash(&mut h);
            for value in &series.values {
                value.to_bits().hash(&mut h);
            }
        }
    }
    doc.symbols.len().hash(&mut h);
    for (symbol_id, symbol) in &doc.symbols {
        symbol_id.hash(&mut h);
        symbol.name.hash(&mut h);
        symbol.elements.len().hash(&mut h);
        for elem in &symbol.elements {
            hash_element_content(&mut h, elem);
        }
    }
    doc.symbol_groups.len().hash(&mut h);
    for (group_id, symbol_id) in &doc.symbol_groups {
        group_id.hash(&mut h);
        symbol_id.hash(&mut h);
    }
    doc.anchors.len().hash(&mut h);
    for (name, element_id) in &doc.anchors {
        name.hash(&mut h);
        element_id.hash(&mut h);
    }
    doc.endnotes.len().hash(&mut h);
    for (id, text) in &doc.endnotes {
        id.hash(&mut h);
        text.hash(&mut h);
    }
    doc.hyperlinks.len().hash(&mut h);
    for (id, url) in &doc.hyperlinks {
        id.hash(&mut h);
        url.hash(&mut h);
    }
    for (key, url) in &doc.cell_hyperlinks {
        key.hash(&mut h);
        url.hash(&mut h);
    }
    doc.shape_overlays.len().hash(&mut h);
    for (id, overlay) in &doc.shape_overlays {
        id.hash(&mut h);
        overlay.color.hash(&mut h);
        overlay.opacity.to_bits().hash(&mut h);
        overlay.blend.hash(&mut h);
    }
    doc.luts.len().hash(&mut h);
    for (id, profile) in &doc.luts {
        id.hash(&mut h);
        profile.name.hash(&mut h);
        profile.lut.content_id().hash(&mut h);
    }
    let ps_json = serde_json::to_string(print_setup).unwrap_or_default();
    ps_json.hash(&mut h);
    h.finish()
}

/// True when a path points at one of the autosave files (session or legacy).
fn is_autosave_path(path: &str) -> bool {
    std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| {
            n.eq_ignore_ascii_case(AUTOSAVE_SESSION_FILE) || n.eq_ignore_ascii_case(AUTOSAVE_FILE)
        })
        .unwrap_or(false)
}

/// Describe recovery data present at the given session/legacy paths without
/// mutating the live workspace. Reads/parses each candidate at most once and is
/// panic-free for corrupt JSON (returns an explanatory error summary instead).
fn describe_recovery_from_paths(
    session_path: &std::path::Path,
    legacy_paths: &[std::path::PathBuf],
) -> String {
    if session_path.is_file() {
        let content = match fs::read_to_string(session_path) {
            Ok(c) => c,
            Err(e) => {
                return format!(
                    "An auto-saved session file was found but could not be read ({}). Recover will fail; Discard removes the recovery data.",
                    e
                );
            }
        };
        return match serde_json::from_str::<AutosaveSession>(&content) {
            Ok(session) if session.version == 1 && !session.tabs.is_empty() => {
                let tabs = session.tabs.len();
                let pages: usize = session.tabs.iter().map(|t| t.doc.pages.len()).sum();
                let active = session.active_idx.min(tabs - 1) + 1;
                format!(
                    "An auto-saved multi-tab session was found: {} tab(s), {} page(s) total (active tab {}). Recover restores all tabs; Discard deletes the recovery data.",
                    tabs, pages, active
                )
            }
            Ok(session) => format!(
                "An auto-save session file was found but is not usable (version {}, {} tab(s)). Recover will fail; Discard deletes the recovery data.",
                session.version,
                session.tabs.len()
            ),
            Err(e) => format!(
                "An auto-save session file was found but could not be parsed ({}). Recover will fail; Discard deletes the recovery data.",
                e
            ),
        };
    }
    let legacy_path = legacy_paths.iter().find(|p| p.is_file());
    if let Some(path) = legacy_path {
        return match fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|c| {
                serde_json::from_str::<PublisherDocument>(&c).map_err(|e| e.to_string())
            }) {
            Ok(doc) => format!(
                "A legacy single-document auto-save was found: {} page(s). Recover opens it as an untitled document; Discard deletes the recovery data.",
                doc.pages.len()
            ),
            Err(e) => format!(
                "A legacy auto-save file was found but could not be read ({}). Recover will fail; Discard deletes the recovery data.",
                e
            ),
        };
    }
    String::new()
}

/// View/session fields that should survive undo/redo. They are excluded from the
/// dirty baseline (`content_json`); restoring a full snapshot must not make the
/// view jump back to an old page or revert guide/master/unit toggles.
#[derive(Clone, Copy, Debug)]
struct ViewSnapshot {
    active_page_id: Option<u64>,
    active_page_idx: usize,
    editing_master_page: bool,
    show_master_items: bool,
    guides: LayoutGuideSettings,
    unit_system: UnitSystem,
    active_layer_id: u8,
}

fn capture_view_state(doc: &PublisherDocument) -> ViewSnapshot {
    ViewSnapshot {
        active_page_id: doc.pages.get(doc.active_page_idx).map(|p| p.id),
        active_page_idx: doc.active_page_idx,
        editing_master_page: doc.editing_master_page,
        show_master_items: doc.show_master_items,
        guides: doc.guides,
        unit_system: doc.unit_system,
        active_layer_id: doc.active_layer_id,
    }
}

fn apply_view_state(doc: &mut PublisherDocument, view: ViewSnapshot) {
    doc.editing_master_page = view.editing_master_page;
    doc.show_master_items = view.show_master_items;
    doc.guides = view.guides;
    doc.unit_system = view.unit_system;
    let page_idx = view
        .active_page_id
        .and_then(|id| doc.pages.iter().position(|p| p.id == id))
        .unwrap_or_else(|| view.active_page_idx.min(doc.pages.len().saturating_sub(1)));
    doc.active_page_idx = page_idx;
    if doc.layers.iter().any(|l| l.id == view.active_layer_id) {
        doc.active_layer_id = view.active_layer_id;
    } else {
        doc.active_layer_id = doc.layers.first().map(|l| l.id).unwrap_or(0);
    }
}

/// Apply an eyedropper/palette color to one element payload. Returns the
/// notification message via `notify_msg`; does not touch undo or caches.
fn apply_color_to_payload(
    payload: &mut ElementPayload,
    rgba: [u8; 4],
    is_stroke: bool,
    notify_msg: &mut Option<&'static str>,
) {
    match payload {
        ElementPayload::TextFrame { style, .. } => {
            if !is_stroke {
                style.color = rgba;
                *notify_msg = Some("Changed Text Color");
            } else {
                style.outline_color = rgba;
                if style.outline_width == 0.0_f32 {
                    style.outline_width = 1.5_f32;
                }
                *notify_msg = Some("Changed Text Outline Color");
            }
        }
        ElementPayload::Shape { fill, stroke, .. } => {
            if is_stroke {
                stroke.color = rgba;
                if stroke.width == 0.0_f32 {
                    stroke.width = 1.5_f32;
                }
                *notify_msg = Some("Changed Border Color");
            } else {
                *fill = FillStyle::Solid(rgba);
                *notify_msg = Some("Changed Fill Color");
            }
        }
        ElementPayload::PictureFrame { stroke, fill, .. } => {
            if is_stroke {
                stroke.color = rgba;
                if stroke.width == 0.0_f32 {
                    stroke.width = 1.5_f32;
                }
                *notify_msg = Some("Changed Border Color");
            } else {
                *fill = FillStyle::Solid(rgba);
                *notify_msg = Some("Changed Tint Color");
            }
        }
        ElementPayload::Table { border_color, .. } => {
            if is_stroke {
                *border_color = rgba;
                *notify_msg = Some("Changed Table Border Color");
            }
        }
    }
}

/// Highest element ID currently present on any page or on the master page.
fn max_existing_element_id(doc: &PublisherDocument) -> ElementId {
    let mut max_id: ElementId = 0;
    for page in &doc.pages {
        for (&key, elem) in &page.elements {
            max_id = max_id.max(key).max(elem.id);
        }
    }
    for (&key, elem) in &doc.master_page.elements {
        max_id = max_id.max(key).max(elem.id);
    }
    max_id
}

pub const INKSCAPE_PALETTE: [[u8; 4]; 48] = [
    // Monochromes & Grays
    [0, 0, 0, 255],
    [30, 30, 30, 255],
    [60, 60, 60, 255],
    [90, 90, 90, 255],
    [128, 128, 128, 255],
    [160, 160, 160, 255],
    [192, 192, 192, 255],
    [220, 220, 220, 255],
    [240, 240, 240, 255],
    [255, 255, 255, 255],
    // Reds & Pinks
    [128, 0, 0, 255],
    [178, 34, 34, 255],
    [220, 20, 60, 255],
    [255, 0, 0, 255],
    [255, 99, 71, 255],
    [255, 105, 180, 255],
    [255, 20, 147, 255],
    [199, 21, 133, 255],
    // Oranges & Yellows
    [255, 69, 0, 255],
    [255, 140, 0, 255],
    [255, 165, 0, 255],
    [255, 215, 0, 255],
    [255, 255, 0, 255],
    [240, 230, 140, 255],
    // Greens & Teals
    [85, 107, 47, 255],
    [0, 100, 0, 255],
    [34, 139, 34, 255],
    [0, 128, 0, 255],
    [50, 205, 50, 255],
    [0, 255, 0, 255],
    [127, 255, 0, 255],
    [0, 255, 127, 255],
    [46, 139, 87, 255],
    [32, 178, 170, 255],
    [0, 128, 128, 255],
    [0, 206, 209, 255],
    // Cyans, Blues & Purples
    [0, 255, 255, 255],
    [70, 130, 180, 255],
    [30, 144, 255, 255],
    [0, 102, 204, 255],
    [0, 0, 255, 255],
    [0, 0, 139, 255],
    [25, 25, 112, 255],
    [75, 0, 130, 255],
    [138, 43, 226, 255],
    [148, 0, 211, 255],
    [186, 85, 211, 255],
    [139, 69, 19, 255],
];

pub const CANVA_PALETTE: [[u8; 4]; 24] = [
    // Neutrals
    [0, 0, 0, 255],
    [45, 55, 72, 255],
    [113, 128, 150, 255],
    [160, 174, 192, 255],
    [226, 232, 240, 255],
    [255, 255, 255, 255],
    // Vibrant Blues & Teals
    [0, 82, 204, 255],
    [0, 102, 255, 255],
    [0, 196, 204, 255],
    [0, 163, 137, 255],
    [0, 135, 90, 255],
    [87, 217, 163, 255],
    // Warm Oranges & Reds
    [255, 171, 0, 255],
    [255, 139, 0, 255],
    [255, 86, 48, 255],
    [222, 53, 11, 255],
    [191, 38, 0, 255],
    [255, 116, 82, 255],
    // Purples & Soft Tints
    [101, 84, 192, 255],
    [82, 67, 170, 255],
    [234, 230, 255, 255],
    [222, 235, 255, 255],
    [227, 252, 239, 255],
    [255, 240, 179, 255],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EyedropperTarget {
    Fill,
    Outline,
    TextColor,
    TextOutline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Pointer,
    Hand,
    Eyedropper,
    TextFrame,
    Table,
    PictureFrame,
    // Pure Vector Shapes
    Rectangle,
    RoundedRect,
    Ellipse,
    Triangle,
    Diamond,
    Star,
    Hexagon,
    Callout,
    Heart,
    Cloud,
    Octagon,
    // Lines & Annotations
    Line,
    Arrow,
    DimensionLine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarDeck {
    Properties,
    Pages,
    Layers,
    Preflight,
}

#[derive(Clone, Copy, Debug)]
pub struct CanvasViewport {
    pub pan: egui::Vec2,
    pub zoom: f32,
    pub canvas_origin: egui::Pos2,
}

impl CanvasViewport {
    pub fn doc_to_screen(&self, doc: egui::Pos2) -> egui::Pos2 {
        egui::pos2(
            self.canvas_origin.x + self.pan.x + doc.x * self.zoom,
            self.canvas_origin.y + self.pan.y + doc.y * self.zoom,
        )
    }

    pub fn screen_to_doc(&self, screen: egui::Pos2) -> egui::Pos2 {
        egui::pos2(
            (screen.x - self.canvas_origin.x - self.pan.x) / self.zoom,
            (screen.y - self.canvas_origin.y - self.pan.y) / self.zoom,
        )
    }

    pub fn doc_rect_to_screen(&self, r: egui::Rect) -> egui::Rect {
        egui::Rect::from_min_max(self.doc_to_screen(r.min), self.doc_to_screen(r.max))
    }
}

/// Gap between the active page and its facing page in the main canvas, in document points. It is
/// part of the "spread" used for Fit Spread and is scaled together with the pages.
pub const FACING_PAGE_GAP_PT: f32 = 24.0_f32;

/// Which side of the active page a facing page sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FacingSide {
    Left,
    Right,
}

/// The facing page of the active page and the side it occupies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FacingNeighbor {
    pub page_idx: usize,
    pub side: FacingSide,
}

/// Document-space geometry of the active page and its facing slot. `facing_rect` is always the
/// slot on the correct side for the active page's parity, even when `neighbor` is `None` (the last
/// unpaired left page or a single-page document): callers draw a "no facing page" status instead
/// of a page image, and Fit Spread reserves that slot too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacingSpreadLayout {
    pub page_size: egui::Vec2,
    pub active_rect: egui::Rect,
    pub facing_rect: egui::Rect,
    /// Bounding rect of the active page, the facing slot and the gap between them.
    pub spread_rect: egui::Rect,
    pub neighbor: Option<FacingNeighbor>,
}

/// Returns the facing page of `active_idx` under the shared Spread Preview pairing rules
/// (`imposition::spread_pairs`: pages 1&2, 3&4, ...). Even active indices are left pages, so their
/// facing page is the next page on the right; odd active indices are right pages, so their facing
/// page is the previous page on the left. A single page, an empty document, and an unpaired final
/// left page (odd page count) have no facing page (`None`). An out-of-range active index has none.
pub fn facing_neighbor(active_idx: usize, page_count: usize) -> Option<FacingNeighbor> {
    for (left, right) in crate::imposition::spread_pairs(page_count) {
        if left == active_idx {
            return right.map(|page_idx| FacingNeighbor {
                page_idx,
                side: FacingSide::Right,
            });
        }
        if right == Some(active_idx) {
            return Some(FacingNeighbor {
                page_idx: left,
                side: FacingSide::Left,
            });
        }
    }
    None
}

/// Whether the Facing Pages view is actually shown: the session toggle is on, the master page is
/// not being edited (it has no facing page) and the document has at least one page. The toggle
/// itself is left untouched so the view returns when leaving master-page editing.
pub fn facing_view_active(
    show_facing_pages: bool,
    editing_master_page: bool,
    page_count: usize,
) -> bool {
    show_facing_pages && !editing_master_page && page_count > 0
}

/// Builds the document-space spread geometry for the active page. Page 0 is the left page of the
/// first spread (pages 1&2), page 1 the right page, and so on. The facing slot is placed on the
/// right for even active indices and on the left for odd active indices, with
/// [`FACING_PAGE_GAP_PT`] between the sheets. `spread_rect` includes the gap and any blank facing
/// slot, so fitting it keeps both pages plus the spine gap centered.
pub fn facing_spread_layout(
    active_idx: usize,
    page_count: usize,
    page_size: egui::Vec2,
) -> FacingSpreadLayout {
    let page_size = egui::vec2(page_size.x.max(0.0_f32), page_size.y.max(0.0_f32));
    let active_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, page_size);
    let neighbor = facing_neighbor(active_idx, page_count);
    let facing_rect = if active_idx.is_multiple_of(2) {
        egui::Rect::from_min_size(
            egui::pos2(page_size.x + FACING_PAGE_GAP_PT, 0.0_f32),
            page_size,
        )
    } else {
        egui::Rect::from_min_size(
            egui::pos2(-(page_size.x + FACING_PAGE_GAP_PT), 0.0_f32),
            page_size,
        )
    };
    FacingSpreadLayout {
        page_size,
        active_rect,
        facing_rect,
        spread_rect: active_rect.union(facing_rect),
        neighbor,
    }
}

/// Returns the page that a primary click at `screen_pos` targets when it lands on the facing
/// preview, or `None` for the active page, the spine gap, the pasteboard or any blank facing slot.
/// The caller is responsible for excluding ruler/UI zones and for not activating when no facing
/// page exists.
pub fn facing_page_at_screen_pos(
    viewport: &CanvasViewport,
    layout: &FacingSpreadLayout,
    screen_pos: egui::Pos2,
) -> Option<usize> {
    let neighbor = layout.neighbor?;
    viewport
        .doc_rect_to_screen(layout.facing_rect)
        .contains(screen_pos)
        .then_some(neighbor.page_idx)
}

/// Zoom/pan result of fitting a document-space rect into a canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasFit {
    pub zoom: f32,
    pub pan: egui::Vec2,
}

/// Fits `content` (document-space rect) into `canvas_size` using the historical Fit Page rules:
/// 50 px margin on every side, at least 100 px of available space per axis and a zoom clamp of
/// 0.15..=4.0. The content is centered, including any document-space offset (the left facing page
/// of a spread has a negative `min.x`), and the returned pan maps document origin to
/// `canvas_origin + pan`. With `content = (0,0)..page_dim` this reproduces the original single-page
/// fit exactly.
pub fn fit_content_in_canvas(canvas_size: egui::Vec2, content: egui::Rect) -> CanvasFit {
    let margin = 50.0_f32;
    let avail_w = (canvas_size.x - margin * 2.0_f32).max(100.0_f32);
    let avail_h = (canvas_size.y - margin * 2.0_f32).max(100.0_f32);
    let width = content.width().max(1.0_f32);
    let height = content.height().max(1.0_f32);
    let zoom = (avail_w / width)
        .min(avail_h / height)
        .clamp(0.15_f32, 4.0_f32);
    let pan = egui::vec2(
        (canvas_size.x - width * zoom) * 0.5_f32 - content.min.x * zoom,
        (canvas_size.y - height * zoom) * 0.5_f32 - content.min.y * zoom,
    );
    CanvasFit { zoom, pan }
}

/// Pan that keeps a clicked facing page at its screen position after it becomes the active page.
/// The clicked page moves from `facing_rect.min` in document space to the origin, so adding that
/// offset (times zoom) to the pan leaves both pages exactly where they were: the clicked page
/// becomes the active page in place and the old active page becomes the facing page on the other
/// side without a jump. Only X changes for the side-by-side layouts; Y is preserved.
pub fn facing_switch_pan(pan: egui::Vec2, zoom: f32, facing_rect: egui::Rect) -> egui::Vec2 {
    egui::vec2(
        pan.x + facing_rect.min.x * zoom,
        pan.y + facing_rect.min.y * zoom,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    TopLeft,
    TopCenter,
    TopRight,
    RightCenter,
    BottomRight,
    BottomCenter,
    BottomLeft,
    LeftCenter,
    RotateStalk,
}

pub struct ActiveDragState {
    pub initial_mouse_doc: egui::Pos2,
    pub initial_elem_rect: egui::Rect,
    pub initial_rotation: f32,
    pub handle: Option<ResizeHandle>,
    /// Initial base font size for a standalone artistic-text resize drag, so every drag frame
    /// scales from the same origin instead of compounding.
    pub initial_artistic_font_size: Option<f32>,
    pub multi_origins: Vec<(ElementId, f32, f32)>,
    /// Multi-selection resize origins: `(id, local rect, rotation)` for every selected editable
    /// element at drag start. Empty for single-element transforms and moves. When non-empty,
    /// `initial_elem_rect` is the combined selection AABB and `handle` resizes the whole group.
    pub multi_resize: Vec<(ElementId, egui::Rect, f32, Option<f32>)>,
    /// True when every selected editable element had aspect lock on at drag start. Combined with
    /// the live Shift modifier this decides whether the multi-selection scales uniformly
    /// (preserving relative layout/image aspect ratios) or freely.
    pub multi_resize_all_locked: bool,
}

pub struct ActiveDrawState {
    pub start_doc_pos: egui::Pos2,
}

/// Natural image size uses source resolution metadata when present and this deterministic
/// 96-DPI fallback otherwise.
const IMAGE_IMPORT_FALLBACK_DPI: f32 = 96.0_f32;

/// One validated external image after its bytes have been placed in the managed folder.
#[derive(Clone, Debug)]
struct ImportedImageFile {
    path: String,
    width: usize,
    height: usize,
    source_dpi: f32,
}

/// Natural picture frame size in points from pixel dimensions and one scalar source DPI, clamped
/// to the page while preserving pixel aspect ratio. Invalid DPI values use the 96-DPI fallback.
fn natural_image_size_from_source(
    width: usize,
    height: usize,
    source_dpi: f32,
    page_width: f32,
    page_height: f32,
) -> (f32, f32) {
    let dpi = if source_dpi.is_finite() && source_dpi > 0.0_f32 {
        source_dpi
    } else {
        IMAGE_IMPORT_FALLBACK_DPI
    };
    let page_w = page_width.max(1.0_f32);
    let page_h = page_height.max(1.0_f32);
    let nat_w = (width as f32 * 72.0_f32 / dpi).max(1.0_f32);
    let nat_h = (height as f32 * 72.0_f32 / dpi).max(1.0_f32);
    let scale = if nat_w > page_w || nat_h > page_h {
        (page_w / nat_w).min(page_h / nat_h)
    } else {
        1.0_f32
    };
    ((nat_w * scale).max(1.0_f32), (nat_h * scale).max(1.0_f32))
}

/// Centered crop that makes an image's remaining aspect match the existing frame. The bool is
/// true when the required crop exceeded the editor's 95% combined-crop limit and was clamped.
fn picture_fill_frame_crop(
    image_width: f32,
    image_height: f32,
    frame_width: f32,
    frame_height: f32,
) -> Option<(ImageCrop, bool)> {
    if !(image_width.is_finite()
        && image_height.is_finite()
        && frame_width.is_finite()
        && frame_height.is_finite())
        || image_width <= 0.0
        || image_height <= 0.0
        || frame_width <= 0.0
        || frame_height <= 0.0
    {
        return None;
    }
    const MAX_TOTAL_CROP: f32 = 0.95_f32;
    let image_aspect = image_width / image_height;
    let frame_aspect = frame_width / frame_height;
    let mut crop = ImageCrop::default();
    if image_aspect > frame_aspect {
        let total = 1.0_f32 - frame_aspect / image_aspect;
        let clamped = total > MAX_TOTAL_CROP;
        let side = total.min(MAX_TOTAL_CROP) * 0.5_f32;
        crop.left = side;
        crop.right = side;
        Some((crop, clamped))
    } else if image_aspect < frame_aspect {
        let total = 1.0_f32 - image_aspect / frame_aspect;
        let clamped = total > MAX_TOTAL_CROP;
        let side = total.min(MAX_TOTAL_CROP) * 0.5_f32;
        crop.top = side;
        crop.bottom = side;
        Some((crop, clamped))
    } else {
        Some((crop, false))
    }
}

/// A validated batch of managed image copies. Dropping without [`Self::commit`] removes only the
/// files this batch created, so failed or abandoned imports leave no managed copies behind.
struct PreparedImageFiles {
    images: Vec<ImportedImageFile>,
    created_paths: Vec<std::path::PathBuf>,
}

impl PreparedImageFiles {
    fn commit(&mut self) {
        self.created_paths.clear();
    }
}

impl Drop for PreparedImageFiles {
    fn drop(&mut self) {
        for path in &self.created_paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Target decision for a single image dropped over the active page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImagePointerTarget {
    New,
    FillEmpty(ElementId),
    Replace(ElementId),
    Locked,
}

/// Target decision for an already-validated single image import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageImportTarget {
    New,
    FillEmpty(ElementId),
    Replace(ElementId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PdfImportDestination {
    NewDocument,
    CurrentPage,
}

#[derive(Clone, Debug)]
pub(crate) struct PdfImportDialogState {
    pub path: String,
    pub page_count: usize,
    pub page_range: String,
    pub dpi: f32,
    pub destination: PdfImportDestination,
    pub status: String,
}

/// Current text selection inside the inline text editor, in UTF-8 byte offsets of the edited
/// story text. Used to apply character styles (v1.6). Only valid while `editing_text_id` is set
/// and the selection belongs to that element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextEditSelection {
    pub element_id: ElementId,
    pub start: usize,
    pub end: usize,
}

/// A rectangular cell selection inside one table. `anchor` is where the drag started (or the
/// edited cell) and `focus` is the other corner; callers normalize to a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableCellSelection {
    pub table_id: ElementId,
    pub anchor_row: usize,
    pub anchor_col: usize,
    pub focus_row: usize,
    pub focus_col: usize,
}

impl TableCellSelection {
    /// Inclusive, normalized |(first_row, first_col, last_row, last_col)|.
    pub fn normalized(&self) -> (usize, usize, usize, usize) {
        (
            self.anchor_row.min(self.focus_row),
            self.anchor_col.min(self.focus_col),
            self.anchor_row.max(self.focus_row),
            self.anchor_col.max(self.focus_col),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DtpAction {
    ToggleLock,
    ToggleCropMode,
    AlignLeft,
    AlignHCenter,
    AlignRight,
    AlignTop,
    AlignVCenter,
    AlignBottom,
    SetTextAlign(HorizontalAlign),
    SetTextVAlign(VerticalAlign),
    SetTextColumns(usize),
    RotCcw,
    RotCw,
    Rot180,
    BringToFront,
    BringForward,
    SendBackward,
    SendToBack,
    GroupSelected,
    UngroupSelected,
    ConnectSmartConnector,
    DetachSmartConnector,
    ClipImageToShape,
    Duplicate,
    Delete,
    Copy,
    CopySource,
    Cut,
    Paste,
    FlipH,
    FlipV,
    ToggleLockAspect,
    ResetAspect,
    ResetOriginalSize,
    ChooseImage,
    MakeImageLocal,
    FitFrameToImage,
    FillFrameWithImage,
    ResetPicture,
    ResetCrop,
    RemoveBg(IdBackdrop),
    AddTableRow,
    DelTableRow,
    AddTableCol,
    DelTableCol,
}

pub(crate) const DEFAULT_SHAPE_FILL: [u8; 4] = [242, 244, 247, 255];
pub(crate) const DEFAULT_SHAPE_STROKE: [u8; 4] = [55, 65, 81, 255];
pub(crate) const DEFAULT_SHAPE_STROKE_WIDTH: f32 = 1.25_f32;
pub(crate) const DEFAULT_PICTURE_FILL: [u8; 4] = [247, 248, 250, 255];
pub(crate) const DEFAULT_PICTURE_STROKE: [u8; 4] = [156, 163, 175, 255];

pub(crate) fn default_shape_payload(kind: ShapeKind) -> ElementPayload {
    ElementPayload::Shape {
        kind,
        fill: if kind.is_thin_line() {
            FillStyle::None
        } else {
            FillStyle::Solid(DEFAULT_SHAPE_FILL)
        },
        stroke: StrokeStyle {
            color: DEFAULT_SHAPE_STROKE,
            width: DEFAULT_SHAPE_STROKE_WIDTH,
            dashed: false,
            dotted: false,
            dash_pattern: DashPattern::Solid,
        },
        shadow: ShadowEffect::default(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignTargetMode {
    RelativeToMargins,
    RelativeToObjects,
}

impl AlignTargetMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::RelativeToMargins => "Margins",
            Self::RelativeToObjects => "Objects",
        }
    }
}

pub struct DecodedImageResult {
    pub cache_key: ImageCacheKey,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub struct DocumentTab {
    pub doc: PublisherDocument,
    pub undo_stack: Vec<PublisherDocument>,
    pub redo_stack: Vec<PublisherDocument>,
    pub viewport: CanvasViewport,
    pub current_project_path: Option<String>,
    pub last_saved_state_json: String,
    pub print_setup_settings: PrintSetupSettings,
    pub first_frame_fit: bool,
    pub is_dirty: bool,
}

impl DocumentTab {
    pub fn placeholder() -> Self {
        Self {
            doc: PublisherDocument::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            viewport: CanvasViewport {
                pan: egui::Vec2::ZERO,
                zoom: 1.0_f32,
                canvas_origin: egui::Pos2::ZERO,
            },
            current_project_path: None,
            last_saved_state_json: String::new(),
            print_setup_settings: PrintSetupSettings::default(),
            first_frame_fit: true,
            is_dirty: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetUnit {
    Points,
    Inches,
    Millimeters,
    Centimeters,
}

impl SheetUnit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Points => "pt",
            Self::Inches => "in",
            Self::Millimeters => "mm",
            Self::Centimeters => "cm",
        }
    }

    pub fn to_pt(self, val: f64) -> f64 {
        match self {
            Self::Points => val,
            Self::Inches => val * 72.0_f64,
            Self::Millimeters => val * (72.0_f64 / 25.4_f64),
            Self::Centimeters => val * (72.0_f64 / 2.54_f64),
        }
    }

    pub fn from_pt(self, pt: f64) -> f64 {
        match self {
            Self::Points => pt,
            Self::Inches => pt / 72.0_f64,
            Self::Millimeters => pt * (25.4_f64 / 72.0_f64),
            Self::Centimeters => pt * (2.54_f64 / 72.0_f64),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetBackdropChoice {
    KeepCurrent,
    Backdrop(IdBackdrop),
}

impl SheetBackdropChoice {
    pub fn label(self) -> &'static str {
        match self {
            Self::KeepCurrent => "Keep Current Image",
            Self::Backdrop(b) => b.label(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SheetImpositionConfig {
    pub unit: SheetUnit,
    pub sheet_w: f64,
    pub sheet_h: f64,
    pub item_w: f64,
    pub item_h: f64,
    pub margin: f64,
    pub gap_x: f64,
    pub gap_y: f64,
    pub rows: usize,
    pub cols: usize,
    pub backdrop: SheetBackdropChoice,
    pub draw_cut_marks: bool,
}

impl SheetImpositionConfig {
    pub fn auto_fit_grid(&mut self) {
        let avail_w = (self.sheet_w - 2.0_f64 * self.margin).max(0.0_f64);
        let avail_h = (self.sheet_h - 2.0_f64 * self.margin).max(0.0_f64);
        let step_w = (self.item_w + self.gap_x).max(0.01_f64);
        let step_h = (self.item_h + self.gap_y).max(0.01_f64);
        self.cols = (((avail_w + self.gap_x + 1e-6_f64) / step_w).floor() as usize).clamp(1, 50);
        self.rows = (((avail_h + self.gap_y + 1e-6_f64) / step_h).floor() as usize).clamp(1, 50);
    }
}

impl Default for SheetImpositionConfig {
    fn default() -> Self {
        let mut cfg = Self {
            unit: SheetUnit::Inches,
            sheet_w: 8.27_f64,
            sheet_h: 11.69_f64,
            item_w: 2.0_f64,
            item_h: 2.0_f64,
            margin: 0.375_f64,
            gap_x: 0.125_f64,
            gap_y: 0.125_f64,
            rows: 5,
            cols: 3,
            backdrop: SheetBackdropChoice::KeepCurrent,
            draw_cut_marks: true,
        };
        cfg.auto_fit_grid();
        cfg
    }
}

pub struct OxidePublisherApp {
    pub(crate) doc: PublisherDocument,
    pub(crate) undo_stack: Vec<PublisherDocument>,
    pub(crate) redo_stack: Vec<PublisherDocument>,
    pub tabs: Vec<DocumentTab>,
    pub active_tab_idx: usize,
    pub pending_close_tab_idx: Option<usize>,
    pub show_sheet_imposition_dialog: bool,
    pub sheet_imposition_cfg: SheetImpositionConfig,
    pub(crate) clipboard: Option<LayoutElement>,
    pub(crate) clipboard_multi: Vec<LayoutElement>,
    pub(crate) clipboard_multi_grouped: bool,
    pub(crate) clipboard_symbol_id: Option<u64>,
    pub(crate) clipboard_symbol_definition: Option<DocumentSymbol>,
    pub(crate) last_copied_clipboard_seq: Option<u32>,
    pub(crate) was_ctrl_v_down: bool,
    pub(crate) viewport: CanvasViewport,
    /// Screen-space canvas rect from the previous canvas frame. Used to resolve pointer-based
    /// image drop/paste placement and to reject coordinates over panels outside the canvas.
    pub(crate) last_canvas_rect: Option<egui::Rect>,
    pub eyedropper_target: Option<EyedropperTarget>,
    pub active_fill_color: [u8; 4],
    pub active_stroke_color: [u8; 4],
    pub eyedropper_loaded_color: Option<([u8; 4], bool)>,
    pub recent_colors: Vec<[u8; 4]>,
    pub eyedropper_page_buffer: Option<(u32, u32, Vec<u8>)>,
    pub show_eyedropper_dialog: bool,
    pub last_saved_state_json: String,
    pub show_exit_confirmation_dialog: bool,
    pub show_about_dialog: bool,
    pub show_help_guide_dialog: bool,
    pub show_preferences_dialog: bool,
    pub preferences_tab: usize,
    pub show_onboarding_dialog: bool,
    pub onboarding_step: usize,
    pub(crate) restore_window_maximized: bool,
    pub show_support_dialog: bool,
    pub(crate) support_qr_tab: usize,
    pub(crate) support_qr_textures: [Option<egui::TextureHandle>; 3],
    pub help_guide_tab: usize,
    pub help_search_query: String,
    pub author_name: String,
    pub(crate) active_tool: ToolKind,
    pub(crate) selected_id: Option<ElementId>,
    pub(crate) selected_ids: std::collections::BTreeSet<ElementId>,
    pub(crate) selected_page_indices: std::collections::BTreeSet<usize>,
    pub(crate) page_selection_anchor: Option<usize>,
    pub(crate) scroll_to_page_idx: Option<usize>,
    pub studio_settings: StudioSettings,
    pub last_autosave: Instant,
    pub last_generated_auto_refresh: Instant,
    // v1.3 background jobs: one job at a time plus worker channel/cancel flag.
    pub(crate) active_job: Option<BackgroundJobStatus>,
    pub(crate) job_rx: Option<std::sync::mpsc::Receiver<JobEvent>>,
    pub(crate) job_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) job_started_at: Option<Instant>,
    pub(crate) pending_onnx_target: Option<OnnxJobTarget>,
    // v1.3 recovery prompt (mandatory; only Recover/Discard).
    pub show_recovery_prompt: bool,
    pub recovery_summary: String,
    // v1.3 workflow dialogs.
    pub show_data_merge_dialog: bool,
    pub show_spread_preview: bool,
    pub spread_preview_idx: usize,
    pub show_page_rename_dialog: bool,
    pub page_rename_idx: usize,
    pub page_rename_buffer: String,
    pub csv_source_path: Option<String>,
    // v1.5 productivity: Find & Replace dialog/state.
    pub show_find_replace_dialog: bool,
    pub find_query: String,
    pub replace_query: String,
    pub find_match_case: bool,
    pub find_whole_word: bool,
    pub find_current_page_only: bool,
    pub find_include_master: bool,
    pub find_hits: Vec<find_replace::FindHit>,
    pub find_index: usize,
    pub find_status: String,
    pub find_focus_requested: bool,
    // v1.5 productivity: Snippets & custom templates library dialog/state.
    pub show_library_dialog: bool,
    pub show_style_gallery: bool,
    pub style_gallery_category: style_gallery::GalleryCategory,
    pub style_gallery_search: String,
    pub show_chart_dialog: bool,
    pub chart_dialog_editing_group: Option<u64>,
    pub chart_dialog_spec: ChartSpec,
    pub show_path_node_dialog: bool,
    pub path_node_edit_id: Option<ElementId>,
    pub path_node_buffer: VectorPath,
    pub show_warp_dialog: bool,
    pub warp_mode: crate::vector_warp::WarpMode,
    pub warp_amount: f32,
    pub warp_frequency: f32,
    pub warp_subdivisions: usize,
    pub show_export_studio: bool,
    pub export_studio_grayscale: bool,
    pub export_studio_srgb_intent: bool,
    pub export_studio_custom_icc: Option<Vec<u8>>,
    pub export_studio_custom_icc_name: Option<String>,
    pub show_index_dialog: bool,
    pub index_terms_buffer: String,
    pub show_xref_dialog: bool,
    pub show_anchor_dialog: bool,
    pub anchor_name_buffer: String,
    pub show_endnote_dialog: bool,
    pub endnote_draft_buffer: String,
    pub endnote_snapshot_taken: bool,
    pub show_hyperlink_dialog: bool,
    pub hyperlink_buffer: String,
    pub show_cell_hyperlink_dialog: bool,
    pub cell_hyperlink_buffer: String,
    pub show_shape_overlay_dialog: bool,
    pub shape_overlay_color: [u8; 4],
    pub shape_overlay_opacity: f32,
    pub shape_overlay_blend: OverlayBlendMode,
    pub show_curve_dialog: bool,
    pub curve_drafts: [[f32; 5]; 4],
    pub curve_channel: usize,
    pub show_symbol_rename_dialog: bool,
    pub show_symbol_manager_dialog: bool,
    pub show_symbol_template_dialog: bool,
    pub symbol_template_id: Option<u64>,
    pub symbol_template_draft: Vec<LayoutElement>,
    pub symbol_rename_id: Option<u64>,
    pub symbol_rename_buffer: String,
    pub snippet_name_buffer: String,
    pub template_name_buffer: String,
    pub library_status: String,
    // v1.5 productivity: Text Styles save/apply buffer.
    pub new_text_style_name: String,
    // v1.6 text engine: character styles, inline selection and threading.
    pub new_character_style_name: String,
    pub text_edit_selection: Option<TextEditSelection>,
    /// v1.6.1: frame that hosts the inline-editor overlay for a threaded story (the frame
    /// containing the caret) and the last known raw caret byte offset in the story head.
    pub text_edit_frame_id: Option<ElementId>,
    pub text_edit_caret: Option<usize>,
    /// Pre-edit document captured when a click starts inline editing. It is pushed to the undo
    /// stack only on the first real mutation (typing placeholder clear), so browsing text frames
    /// with single clicks neither fills the undo history with no-op snapshots nor loses the undo
    /// point for the edit. Discarded on edit finish/cancel or when another action snapshots.
    pub text_edit_undo_pending: Option<PublisherDocument>,
    /// Frame the user clicked to start editing. Used only while the caret is not yet moved (or
    /// while it sits exactly on a frame boundary) so the editor appears in the clicked frame even
    /// when the boundary offset would normally resolve to the next linked frame. Cleared on the
    /// first text mutation/cursor movement.
    pub text_edit_preferred_frame: Option<ElementId>,
    /// True on the first editor frame of a genuinely new edit: seed a fresh TextEditState (empty
    /// internal undoer). False for same-story reposition/re-focus, which keeps the existing
    /// TextEdit undo history and only moves the cursor.
    pub text_edit_seed_fresh: bool,
    // v1.6 spellcheck dialog/state.
    pub show_spellcheck_dialog: bool,
    pub spell_issues: Vec<spellcheck::SpellIssue>,
    pub spell_index: usize,
    pub spell_ignored: std::collections::BTreeSet<String>,
    pub spell_status: String,
    pub spell_suggestion_idx: usize,
    // v1.6 table upgrades: multi-cell selection.
    pub table_cell_selection: Option<TableCellSelection>,
    pub table_selection_dragging: bool,
    // Cached content fingerprint + JSON used by dirty tracking (interior mutability
    // because has_unsaved_changes takes &self and is called per frame by the UI).
    pub(crate) dirty_cache: std::cell::RefCell<ContentCache>,
    pub print_preview_tex: Option<(u64, egui::TextureHandle)>,
    pub soft_proof_grayscale: bool,
    pub soft_proof_icc_enabled: bool,
    pub soft_proof_icc: Option<Vec<u8>>,
    pub soft_proof_icc_name: Option<String>,
    pub soft_proof_icc_kind: Option<&'static str>,
    pub soft_proof_gamut_warning: bool,
    pub page_thumbnail_cache: std::collections::HashMap<u64, (u64, egui::TextureHandle)>,
    pub(crate) story_layout_cache: crate::text_story::StoryLayoutCache,
    pub(crate) live_geometry_cache: crate::ui_canvas::LiveGeometryCacheRef,
    pub(crate) preflight_issues: Vec<PreflightIssue>,
    pub(crate) preflight_dirty: bool,
    #[allow(dead_code)]
    pub(crate) imposition_mode: ImpositionMode,
    pub(crate) active_deck: SidebarDeck,
    pub(crate) show_right_sidebar: bool,
    pub(crate) show_rulers: bool,
    pub(crate) show_grid: bool,
    /// Session-only Facing Pages view (never serialized into .oxpub): show the active page and its
    /// facing page side by side in the main canvas. Hidden while editing the master page.
    pub show_facing_pages: bool,
    /// Screen position where the current primary press started when it began on the facing
    /// preview page. Kept for the release frame (egui clears `press_origin` on release) so the
    /// click activates the facing page and cannot fall through to the active-page tools.
    pub(crate) facing_press_origin: Option<egui::Pos2>,
    /// Interaction & snapping preferences window.
    pub(crate) show_snap_manager: bool,
    /// Word-style document navigation (headings) and statistics windows.
    pub(crate) show_navigation_window: bool,
    pub(crate) show_document_stats: bool,
    /// User-visible Undo/Redo history window (session-level snapshots).
    pub(crate) show_history_window: bool,
    /// Non-modal Style Manager window (named paragraph style editor).
    pub(crate) show_style_manager: bool,
    /// Style id selected in the Style Manager list.
    pub(crate) style_manager_selected_id: Option<u64>,
    /// Staged style name edited in the Style Manager (renamed on button click).
    pub(crate) style_manager_name_buffer: String,
    /// Staged style definition edited in the Style Manager (applied on button click).
    pub(crate) style_manager_style: TextStyle,
    /// Staged based-on parent chosen in the Style Manager (applied with "Apply Changes").
    pub(crate) style_manager_based_on: Option<u64>,
    /// Style id whose stored definition was loaded into the staged buffers.
    pub(crate) style_manager_loaded_id: Option<u64>,
    /// Stored name/definition the staged buffers were loaded from, used to detect both unsaved
    /// staged edits and changes made to the style elsewhere while the window is open.
    pub(crate) style_manager_base_name: String,
    pub(crate) style_manager_base_style: TextStyle,
    /// Stored based-on parent the staged parent choice was loaded from.
    pub(crate) style_manager_base_based_on: Option<u64>,
    /// Staged paragraph style chosen as the Next style (applied with "Apply Changes").
    pub(crate) style_manager_next_style: Option<u64>,
    /// Stored Next style the staged choice was loaded from.
    pub(crate) style_manager_base_next_style: Option<u64>,
    /// Last result/error message shown inside the Style Manager window.
    pub(crate) style_manager_status: String,
    /// Non-modal Character Style Manager window (named character style editor).
    pub(crate) show_character_style_manager: bool,
    /// Character style id selected in the Character Style Manager list.
    pub(crate) character_style_manager_selected_id: Option<u64>,
    /// Staged character style name edited in the Character Style Manager (renamed on button click).
    pub(crate) character_style_manager_name_buffer: String,
    /// Staged character style overrides edited in the Character Style Manager (applied on click).
    pub(crate) character_style_manager_overrides: CharacterStyleOverrides,
    /// Character style id whose stored definition was loaded into the staged buffers.
    pub(crate) character_style_manager_loaded_id: Option<u64>,
    /// Stored name/overrides the staged buffers were loaded from, used to detect both unsaved
    /// staged edits and changes made to the style elsewhere while the window is open.
    pub(crate) character_style_manager_base_name: String,
    pub(crate) character_style_manager_base_overrides: CharacterStyleOverrides,
    /// Last result/error message shown inside the Character Style Manager window.
    pub(crate) character_style_manager_status: String,
    /// Assets & Fonts window: missing image links and font availability diagnostics.
    pub(crate) show_assets_fonts_window: bool,
    pub(crate) assets_fonts_image_status: String,
    pub(crate) assets_fonts_font_status: String,
    /// Last chosen replacement family per missing font family (Assets & Fonts window).
    pub(crate) font_replacement_choices: HashMap<String, String>,
    /// Draw nonprinting marks (paragraph marks, space dots) on the pasteboard.
    pub(crate) show_formatting_marks: bool,
    /// Post-import report for the last Word DOCX import.
    pub(crate) show_docx_import_report: bool,
    pub(crate) docx_import_summary: String,
    pub(crate) docx_import_warnings: Vec<String>,
    pub(crate) export_crop_marks: bool,
    pub(crate) status_notification: Option<(String, Instant)>,
    #[allow(dead_code)]
    pub(crate) scale_factor: f32,
    pub(crate) dark_mode: bool,
    pub(crate) active_drag: Option<ActiveDragState>,
    pub(crate) active_draw: Option<ActiveDrawState>,
    pub(crate) marquee_start: Option<egui::Pos2>,
    pub(crate) dragging_new_guide: Option<GuideOrientation>,
    pub(crate) mouse_doc_pos: egui::Pos2,
    pub(crate) show_page_number_dialog: bool,
    pub(crate) show_page_setup_dialog: bool,
    pub(crate) show_insert_page_dialog: bool,
    pub(crate) pdf_import_dialog: Option<PdfImportDialogState>,
    pub(crate) update_dialog_open: bool,
    pub(crate) update_checking: bool,
    pub(crate) update_downloading: bool,
    pub(crate) update_latest: Option<updater::ReleaseInfo>,
    pub(crate) update_error: Option<String>,
    pub(crate) update_downloaded: Option<String>,
    pub(crate) update_install_ack: bool,
    pub(crate) update_check_silent: bool,
    pub(crate) update_check_rx:
        Option<std::sync::mpsc::Receiver<Result<updater::ReleaseInfo, String>>>,
    pub(crate) update_download_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    pub show_print_setup_dialog: bool,
    pub show_print_layout_options_subdialog: bool,
    pub print_setup_settings: PrintSetupSettings,
    pub print_preview_sheet_idx: usize,
    pub(crate) insert_page_count: usize,
    pub(crate) insert_page_target_idx: usize,
    pub(crate) insert_page_mode_duplicate: bool,
    pub(crate) insert_page_position_mode: usize, // 0 = After Current, 1 = Before Current, 2 = At End
    pub(crate) editing_text_id: Option<ElementId>,
    pub(crate) first_frame_fit: bool,
    pub align_mode: AlignTargetMode,
    pub current_project_path: Option<String>,
    /// File passed by Windows via a `.oxpub` association. Opened after the recovery prompt is
    /// resolved so recovery data is never overwritten.
    pending_initial_project_path: Option<String>,
    pub editing_table_cell: Option<(ElementId, usize, usize)>,
    pub context_menu: Option<(egui::Pos2, Option<ElementId>)>,
    pub font_cache: FontCache,
    pub loaded_fonts: egui::FontDefinitions,
    pub system_font_list: Vec<String>,
    pub valid_font_families: std::collections::HashSet<String>,
    pub pending_font_families: std::collections::HashSet<String>,
    pub font_search_query: String,
    pub just_started_text_edit: bool,
    pub just_started_table_edit: bool,
    pub is_crop_mode: bool,
    pub crop_aspect_lock: Option<f32>,
    pub crop_custom_aspect: [f32; 2],
    pub active_crop_handle: Option<ResizeHandle>,
    pub crop_initial_full_rect: Option<egui::Rect>,
    pub selected_user_guide: Option<usize>,
    pub dragging_user_guide: Option<usize>,
    pub show_layout_guides_dialog: bool,
    pub element_aspect_locked: bool,

    #[allow(dead_code)]
    pub(crate) image_texture_cache: std::collections::HashMap<ImageCacheKey, egui::TextureHandle>,
    #[allow(dead_code)]
    pub(crate) custom_image_input_path: String,
    pub(crate) image_loader_tx: std::sync::mpsc::Sender<DecodedImageResult>,
    pub(crate) image_loader_rx: std::sync::mpsc::Receiver<DecodedImageResult>,
    pub(crate) pending_image_loads:
        std::sync::Arc<std::sync::Mutex<std::collections::HashSet<ImageCacheKey>>>,
    pub(crate) failed_image_loads:
        std::sync::Arc<std::sync::Mutex<std::collections::HashSet<ImageCacheKey>>>,
    pub(crate) active_snap_lines_x: Vec<f32>,
    pub(crate) active_snap_lines_y: Vec<f32>,
}

pub fn strip_copy_parentheticals(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut rest = label;
    while let Some(open) = rest.find('(') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find(')') {
            let inner = after_open[..close].trim();
            let lower = inner.to_ascii_lowercase();
            let is_copy_tag = lower == "copy" || lower.starts_with("copy ");
            if !is_copy_tag {
                out.push('(');
                out.push_str(&after_open[..close]);
                out.push(')');
            }
            rest = &after_open[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn split_text_into_tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut in_ws = false;
    for (i, &b) in bytes.iter().enumerate() {
        let is_ws = b == b' ' || b == b'\t' || b == b'\n' || b == b'\r';
        if in_ws && !is_ws {
            tokens.push(&text[start..i]);
            start = i;
            in_ws = false;
        } else if !in_ws && is_ws {
            in_ws = true;
        }
    }
    if start < text.len() {
        tokens.push(&text[start..]);
    }
    tokens
}

pub fn resolve_safe_font_family(
    valid_font_families: &std::collections::HashSet<String>,
    base_family: &str,
    bold: bool,
    italic: bool,
) -> egui::FontFamily {
    let target = if bold && italic {
        format!("{}-BoldItalic", base_family)
    } else if bold {
        format!("{}-Bold", base_family)
    } else if italic {
        format!("{}-Italic", base_family)
    } else {
        base_family.to_string()
    };

    if valid_font_families.contains(&target) {
        egui::FontFamily::Name(target.into())
    } else if bold && valid_font_families.contains(&format!("{}-Bold", base_family)) {
        egui::FontFamily::Name(format!("{}-Bold", base_family).into())
    } else if italic && valid_font_families.contains(&format!("{}-Italic", base_family)) {
        egui::FontFamily::Name(format!("{}-Italic", base_family).into())
    } else if valid_font_families.contains(base_family) {
        egui::FontFamily::Name(base_family.to_string().into())
    } else if base_family == "Consolas" || base_family == "Courier New" {
        egui::FontFamily::Monospace
    } else if bold {
        semibold_family()
    } else {
        egui::FontFamily::Proportional
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PdfExportMode {
    /// OnePagePerSheet -> single pages; any N-up/Booklet layout -> N-up.
    LayoutAware,
    /// Force the single-page builder (explicit "Export PDF (Single Pages)").
    ForceSingle,
    /// Force the N-up/sheet builder (explicit "Export Tiled PDF").
    ForceNup,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PagePanelAction {
    Select { idx: usize, ctrl: bool, shift: bool },
    AddBlankAfter(usize),
    AddBlankTop,
    Duplicate(usize),
    Delete(usize),
    DeleteSelected,
    MoveUp(usize),
    MoveDown(usize),
    Rename(usize, String),
}

/// Move one page to a new index while keeping `active_page_idx` attached to the
/// same physical page (by page ID). Returns the resulting active page index, or
/// `None` when the move is a no-op/out of range.
fn reorder_page_preserving_active(
    doc: &mut PublisherDocument,
    from_idx: usize,
    to_idx: usize,
) -> Option<usize> {
    let len = doc.pages.len();
    if len == 0 || from_idx >= len || to_idx >= len || from_idx == to_idx {
        return None;
    }
    let active_page_id = doc.pages.get(doc.active_page_idx).map(|p| p.id);
    let moved = doc.pages.remove(from_idx);
    doc.pages.insert(to_idx, moved);
    // Sections follow their start page IDs; re-anchor the first section on the new first page
    // when reordering moved the old Page 1 section start away from the front.
    doc.normalize_sections();
    if let Some(id) = active_page_id {
        if let Some(new_idx) = doc.pages.iter().position(|p| p.id == id) {
            doc.active_page_idx = new_idx;
        }
    }
    if doc.active_page_idx >= doc.pages.len() {
        doc.active_page_idx = doc.pages.len().saturating_sub(1);
    }
    Some(doc.active_page_idx)
}

/// Result of [`split_table_across_pages`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TablePageSplitOutcome {
    pub fragment_count: usize,
    pub pages_inserted: usize,
    pub started_on_new_page: bool,
    pub warnings: Vec<table_ops::TableSplitWarning>,
}

/// Result of attempting to split one table across pages, including the cap outcomes the
/// document-wide Auto-Paginate command reports as skipped reasons.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TablePageSplitAttempt {
    Split(TablePageSplitOutcome),
    /// The table fits, has fewer than two rows, or cannot be split into more fragments.
    NoChange,
    /// The document page cap would be exceeded; nothing was mutated.
    PageLimit {
        needed_pages: usize,
        available_pages: usize,
    },
    /// The element/page ID space cannot hold the continuation fragments/pages; nothing was
    /// mutated.
    ObjectLimit,
}

/// Split a table element into row-level page fragments.
///
/// This is the document-only core of the native "Split Table Across Pages" command so the page
/// arithmetic can be unit-tested without egui. It:
///
/// * measures the page's real content band from `doc.format` and `doc.margins` (with the same
///   over-large-margin fallback as the DOCX importer),
/// * keeps the first fragment at the table's current `x`/`y` when the header rows plus the first
///   body row fit in the remaining space; otherwise the split starts on a newly inserted page at
///   the top content margin,
/// * inserts new pages immediately after `page_idx` for continuation fragments (existing later
///   pages are shifted, not reused; other objects are not reflowed),
/// * places every continuation at `y = content_top`, preserving `x`, `width` and every other
///   element attribute, and
/// * repeats the table's persisted `header_rows` leading rows on each continuation by using
///   [`table_ops::plan_table_split`] + [`table_ops::fragment_table_data`], and stores the
///   effective repeated-header count on every fragment so a later split of a continuation
///   repeats exactly those leading rows (never a second copy of the source header rows),
/// * refuses to mutate the document when the page cap or the element/page ID space would be
///   exceeded.
///
/// The first fragment keeps the original element id (selection and group membership survive);
/// continuation fragments receive fresh ids and are not added to any group. Returns `None` when
/// the page/table is invalid, the table already fits, or it has fewer than two rows.
fn split_table_across_pages(
    doc: &mut PublisherDocument,
    page_idx: usize,
    table_id: ElementId,
) -> Option<TablePageSplitOutcome> {
    match try_split_table_across_pages(doc, page_idx, table_id) {
        TablePageSplitAttempt::Split(outcome) => Some(outcome),
        TablePageSplitAttempt::NoChange
        | TablePageSplitAttempt::PageLimit { .. }
        | TablePageSplitAttempt::ObjectLimit => None,
    }
}

fn try_split_table_across_pages(
    doc: &mut PublisherDocument,
    page_idx: usize,
    table_id: ElementId,
) -> TablePageSplitAttempt {
    let Some(original) = doc
        .pages
        .get(page_idx)
        .and_then(|page| page.elements.get(&table_id))
        .cloned()
    else {
        return TablePageSplitAttempt::NoChange;
    };
    let ElementPayload::Table {
        rows,
        merged_cells,
        header_rows,
        auto_row_heights,
        ..
    } = &original.payload
    else {
        return TablePageSplitAttempt::NoChange;
    };
    if *rows < 2 {
        return TablePageSplitAttempt::NoChange;
    }
    let header_rows = *header_rows;
    let auto_rows = *auto_row_heights;
    // Auto-mode tables are planned with the heights their content requires (the same values a
    // refresh stores); legacy tables keep their stored heights exactly.
    let effective_row_heights = table_ops::effective_table_row_heights(&original);
    let row_heights = effective_row_heights.as_slice();
    let dims = doc.format.dimensions_pt();
    let (content_top, content_bottom) =
        table_ops::page_content_vertical_band(dims.y, doc.margins.top, doc.margins.bottom);
    let full_capacity = (content_bottom - content_top).max(1.0);
    let mut remaining = (content_bottom - original.y).max(0.0);
    let total_height = table_ops::table_rows_total_height(row_heights, *rows);
    if !table_ops::table_split_needed(total_height, remaining) {
        return TablePageSplitAttempt::NoChange;
    }
    let minimum_first =
        table_ops::table_split_minimum_first_height(row_heights, *rows, header_rows);
    let mut started_on_new_page = false;
    if remaining + table_ops::SPLIT_CAPACITY_EPSILON_PT < minimum_first
        && original.y > content_top + 0.01
    {
        started_on_new_page = true;
        remaining = full_capacity;
    }
    let plan = table_ops::plan_table_split(
        *rows,
        row_heights,
        merged_cells,
        header_rows,
        remaining,
        full_capacity,
    );
    let fragment_count = plan.fragments.len();
    if fragment_count == 0 || (fragment_count == 1 && !started_on_new_page) {
        return TablePageSplitAttempt::NoChange;
    }

    // Prepare the fragment elements before touching the page list.
    let mut fragments: Vec<LayoutElement> = Vec::with_capacity(fragment_count);
    if fragment_count == 1 {
        // The table fits on a fresh page: just move it there, unchanged.
        let mut moved = original.clone();
        if auto_rows {
            // An auto-mode table stores the content-required heights even when it only moves.
            moved.height = effective_row_heights.iter().sum::<f32>().max(1.0);
            if let ElementPayload::Table { row_heights, .. } = &mut moved.payload {
                *row_heights = effective_row_heights.clone();
            }
        }
        fragments.push(moved);
    } else {
        let ElementPayload::Table {
            rows: source_rows,
            cols,
            cells,
            col_widths,
            cell_padding_pt,
            border_color,
            border_width,
            header_fill,
            alt_row_fill,
            merged_cells,
            cell_formats,
            ..
        } = &original.payload
        else {
            return TablePageSplitAttempt::NoChange;
        };
        let source = table_ops::TableFragmentData {
            rows: *source_rows,
            cols: *cols,
            cells: cells.clone(),
            col_widths: col_widths.clone(),
            row_heights: effective_row_heights.clone(),
            merged_cells: merged_cells.clone(),
            cell_formats: cell_formats.clone(),
        };
        for fragment in &plan.fragments {
            let data = table_ops::fragment_table_data(&source, &fragment.source_rows);
            let mut element = original.clone();
            element.height = data.row_heights.iter().sum();
            element.payload = ElementPayload::Table {
                rows: data.rows,
                cols: data.cols,
                cells: data.cells,
                col_widths: data.col_widths,
                row_heights: data.row_heights,
                auto_row_heights: auto_rows,
                header_rows: fragment.header_rows,
                cell_padding_pt: *cell_padding_pt,
                border_color: *border_color,
                border_width: *border_width,
                header_fill: *header_fill,
                alt_row_fill: *alt_row_fill,
                merged_cells: data.merged_cells,
                cell_formats: data.cell_formats,
            };
            fragments.push(element);
        }
    }

    let base_name = original.name.clone();
    let first_fragment_page = if started_on_new_page {
        page_idx + 1
    } else {
        page_idx
    };
    let pages_to_insert = if started_on_new_page {
        fragment_count
    } else {
        fragment_count.saturating_sub(1)
    };

    // Respect the document page cap and the element/page ID space before mutating anything.
    // Every continuation is a new element; the first fragment keeps the original id.
    if doc.pages.len().saturating_add(pages_to_insert) > MAX_DOCUMENT_PAGES {
        return TablePageSplitAttempt::PageLimit {
            needed_pages: pages_to_insert,
            available_pages: MAX_DOCUMENT_PAGES.saturating_sub(doc.pages.len()),
        };
    }
    let continuation_ids = fragment_count.saturating_sub(1) as u64;
    let max_existing_id = max_existing_element_id(doc);
    let mut next_element_id = if continuation_ids > 0 {
        let Some(first_id) = max_existing_id.checked_add(1) else {
            return TablePageSplitAttempt::ObjectLimit;
        };
        let first_id = first_id.max(doc.next_element_id).max(1);
        if first_id.checked_add(continuation_ids - 1).is_none() {
            return TablePageSplitAttempt::ObjectLimit;
        }
        first_id
    } else {
        max_existing_id
            .saturating_add(1)
            .max(doc.next_element_id)
            .max(1)
    };
    let mut next_page_id = if pages_to_insert > 0 {
        let max_page_id = doc.pages.iter().map(|page| page.id).max().unwrap_or(0);
        let Some(first_page_id) = max_page_id.checked_add(1) else {
            return TablePageSplitAttempt::ObjectLimit;
        };
        let first_page_id = first_page_id.max(1);
        if first_page_id
            .checked_add((pages_to_insert as u64).saturating_sub(1))
            .is_none()
        {
            return TablePageSplitAttempt::ObjectLimit;
        }
        first_page_id
    } else {
        doc.pages
            .iter()
            .map(|page| page.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1)
    };

    doc.pages[page_idx].elements.remove(&table_id);
    for offset in 0..pages_to_insert {
        let insert_at = page_idx + 1 + offset;
        let page_id = next_page_id;
        next_page_id = next_page_id.saturating_add(1);
        doc.pages.insert(
            insert_at,
            DocumentPage::new(page_id, format!("Page {}", insert_at + 1)),
        );
    }

    for (index, mut fragment) in fragments.into_iter().enumerate() {
        let destination = first_fragment_page + index;
        if index == 0 {
            // Keep the first fragment's id so the selection (and any group membership) survives.
            fragment.y = if started_on_new_page {
                content_top
            } else {
                original.y
            };
        } else {
            fragment.id = next_element_id;
            next_element_id = next_element_id.saturating_add(1);
            fragment.y = content_top;
            fragment.name = format!("{} (continued {})", base_name, index);
        }
        // x, width, rotation, opacity, locking, visibility, layer and text wrap are preserved.
        if let Some(page) = doc.pages.get_mut(destination) {
            page.elements.insert(fragment.id, fragment);
        }
    }
    if next_element_id > doc.next_element_id {
        doc.next_element_id = next_element_id;
    }
    TablePageSplitAttempt::Split(TablePageSplitOutcome {
        fragment_count,
        pages_inserted: pages_to_insert,
        started_on_new_page,
        warnings: plan.warnings,
    })
}

/// True when a normal-page table's effective row heights (content-driven for auto-mode tables,
/// stored heights for legacy tables) exceed the space remaining below its current position on the
/// page (same geometry as the per-table split command). Master-page tables are never passed here
/// by the document-wide command.
fn table_overflows_page(doc: &PublisherDocument, element: &LayoutElement) -> bool {
    let ElementPayload::Table { rows, .. } = &element.payload else {
        return false;
    };
    let dims = doc.format.dimensions_pt();
    let (remaining, _full) = table_ops::table_vertical_capacities(
        dims.y,
        doc.margins.top,
        doc.margins.bottom,
        element.y,
    );
    // Auto-mode tables are measured with their effective content-driven heights; legacy tables
    // use their stored row heights.
    let row_heights = table_ops::effective_table_row_heights(element);
    let total = table_ops::table_rows_total_height(&row_heights, *rows);
    table_ops::table_split_needed(total, remaining)
}

/// Summary of the document-wide Auto-Paginate Tables action. Used for the status message and
/// asserted by the document-only tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AutoPaginateTablesReport {
    /// Tables split into two or more fragments.
    pub tables_split: usize,
    /// Tables that fit on a fresh page and were moved there as one fragment.
    pub tables_moved: usize,
    pub pages_inserted: usize,
    pub warnings: usize,
    /// Normal-page tables that already fit and were left alone.
    pub tables_fit_skipped: usize,
    /// Tables on the master page (never paginated).
    pub master_tables_skipped: usize,
    pub page_limit_skips: usize,
    pub object_limit_skips: usize,
    /// Overflowing tables that could not be split further (e.g. one row taller than the page).
    pub no_change_skips: usize,
    /// Auto-mode tables whose row heights/frame height were refreshed to match their content
    /// before planning (only when the stored heights were stale). Skipped tables still count here.
    pub tables_resized: usize,
    /// The original id of the first table that changed (the first fragment keeps that id), so
    /// the app can select and scroll to it after the run.
    pub first_changed_table: Option<ElementId>,
}

impl AutoPaginateTablesReport {
    pub(crate) fn changed(&self) -> bool {
        self.tables_split > 0 || self.tables_moved > 0 || self.tables_resized > 0
    }
}

fn auto_paginate_tables_summary(report: &AutoPaginateTablesReport) -> String {
    let mut skipped: Vec<String> = Vec::new();
    if report.tables_fit_skipped > 0 {
        skipped.push(format!("{} already fit", report.tables_fit_skipped));
    }
    if report.master_tables_skipped > 0 {
        skipped.push(format!(
            "{} on the master page",
            report.master_tables_skipped
        ));
    }
    if report.no_change_skips > 0 {
        skipped.push(format!(
            "{} could not be split further",
            report.no_change_skips
        ));
    }
    if report.page_limit_skips > 0 {
        skipped.push(format!(
            "{} skipped at the page limit",
            report.page_limit_skips
        ));
    }
    if report.object_limit_skips > 0 {
        skipped.push(format!(
            "{} skipped at the object/ID limit",
            report.object_limit_skips
        ));
    }
    if !report.changed() {
        return if skipped.is_empty() {
            "No tables overflow their pages".to_string()
        } else {
            format!(
                "No tables were auto-paginated ({} skipped)",
                skipped.join(", ")
            )
        };
    }
    let mut message = format!(
        "Auto-paginated tables: {} split, {} moved, {} page(s) inserted",
        report.tables_split, report.tables_moved, report.pages_inserted
    );
    if report.tables_resized > 0 {
        message.push_str(&format!(
            ", {} auto-mode table(s) row-fitted",
            report.tables_resized
        ));
    }
    if report.warnings > 0 {
        message.push_str(&format!(", {} layout warning(s)", report.warnings));
    }
    if !skipped.is_empty() {
        message.push_str(&format!("; skipped: {}", skipped.join(", ")));
    }
    message
}

/// Document-only core of Auto-Paginate Tables.
///
/// Scans normal pages in order (master-page tables are skipped) for tables whose effective
/// heights overflow the page. Auto-mode tables are first refreshed to their content-required row
/// heights (stored and reported in `tables_resized`); legacy tables keep their stored heights.
/// Each overflowing table is split with its own persisted `header_rows` using
/// [`try_split_table_across_pages`]. Because splitting inserts fragment pages immediately after
/// the source page, the scan advances into those new pages and will attempt a newly created
/// continuation fragment only if it still overflows. Every element id is attempted at most once,
/// so an unsplittable fragment cannot cause an endless loop. Page-cap and ID-space refusals leave
/// the table as it was after the auto-fit refresh and are counted as skips. Other objects are
/// never reflowed.
fn auto_paginate_tables_in_document(doc: &mut PublisherDocument) -> AutoPaginateTablesReport {
    let master_tables_skipped = doc
        .master_page
        .elements
        .values()
        .filter(|element| matches!(&element.payload, ElementPayload::Table { .. }))
        .count();
    // Auto-mode tables always plan from content-required heights. Refresh them first (normal
    // pages only; master tables are never paginated) so the overflow decision, the split plan and
    // the stored/displayed heights all agree. Legacy tables are untouched by this pass.
    let mut tables_resized = 0usize;
    for page in &mut doc.pages {
        for element in page.elements.values_mut() {
            if table_ops::refresh_auto_fit_row_heights(element) {
                tables_resized += 1;
            }
        }
    }
    let mut report = AutoPaginateTablesReport {
        master_tables_skipped,
        tables_resized,
        ..Default::default()
    };
    for page in &doc.pages {
        for element in page.elements.values() {
            if matches!(&element.payload, ElementPayload::Table { .. })
                && !table_overflows_page(doc, element)
            {
                report.tables_fit_skipped += 1;
            }
        }
    }

    let mut attempted: HashSet<ElementId> = HashSet::new();
    let mut page_idx = 0usize;
    while page_idx < doc.pages.len() {
        let mut candidates: Vec<ElementId> = Vec::new();
        if let Some(page) = doc.pages.get(page_idx) {
            for (id, element) in &page.elements {
                if attempted.contains(id) {
                    continue;
                }
                if matches!(&element.payload, ElementPayload::Table { .. })
                    && table_overflows_page(doc, element)
                {
                    candidates.push(*id);
                }
            }
        }
        for id in candidates {
            if !attempted.insert(id) {
                continue;
            }
            match try_split_table_across_pages(doc, page_idx, id) {
                TablePageSplitAttempt::Split(outcome) => {
                    if outcome.fragment_count > 1 {
                        report.tables_split += 1;
                    } else {
                        report.tables_moved += 1;
                    }
                    report.pages_inserted += outcome.pages_inserted;
                    report.warnings += outcome.warnings.len();
                    if report.first_changed_table.is_none() {
                        report.first_changed_table = Some(id);
                    }
                }
                TablePageSplitAttempt::NoChange => report.no_change_skips += 1,
                TablePageSplitAttempt::PageLimit { .. } => report.page_limit_skips += 1,
                TablePageSplitAttempt::ObjectLimit => report.object_limit_skips += 1,
            }
        }
        page_idx += 1;
    }
    report
}

fn initial_project_arg_from_args<I>(args: I) -> Option<String>
where
    I: IntoIterator<Item = std::ffi::OsString>,
{
    args.into_iter().find_map(|arg| {
        let path = std::path::PathBuf::from(arg);
        let extension = path.extension().and_then(|extension| extension.to_str())?;
        extension
            .eq_ignore_ascii_case("oxpub")
            .then(|| path.to_string_lossy().to_string())
    })
}

/// Move selected elements one position in the page's BTreeMap z-order. Selections move as
/// blocks: adjacent selected elements keep their relative order and never jump over each other.
fn step_z_order(
    order: &[ElementId],
    selected: &HashSet<ElementId>,
    forward: bool,
) -> Vec<ElementId> {
    let mut next = order.to_vec();
    if next.len() < 2 {
        return next;
    }
    if forward {
        for index in (0..next.len() - 1).rev() {
            if selected.contains(&next[index]) && !selected.contains(&next[index + 1]) {
                next.swap(index, index + 1);
            }
        }
    } else {
        for index in 1..next.len() {
            if selected.contains(&next[index]) && !selected.contains(&next[index - 1]) {
                next.swap(index, index - 1);
            }
        }
    }
    next
}

impl OxidePublisherApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self::new_with_ctx(&cc.egui_ctx);
        app.restore_window_maximized = app.studio_settings.window_maximized;
        if !app.studio_settings.onboarding_complete && !app.show_recovery_prompt {
            app.show_onboarding_dialog = true;
        }
        app.maybe_start_startup_update_check();
        app
    }

    /// Build the app against a plain egui context. The eframe constructor only needs the context;
    /// keeping this separate lets tests drive the real UI without constructing an eframe frame.
    pub(crate) fn new_with_ctx(ctx: &egui::Context) -> Self {
        let font_cache = FontCache::load_or_create();
        let (loaded_fonts, valid_font_families, system_font_list) =
            setup_cleartype_fonts(ctx, &font_cache);
        let studio_settings = StudioSettings::load();
        let initial_scale = studio_settings.ui_scale.clamp(0.85_f32, 1.5_f32);
        let dark_mode = studio_settings.dark_mode;
        apply_studio_theme(ctx, dark_mode);
        ctx.set_pixels_per_point(initial_scale);

        let default_doc = PublisherDocument::default();
        let issues = PreflightEngine::audit(&default_doc);
        let default_print_setup = default_doc.print_setup.clone().unwrap_or_default();
        let (image_loader_tx, image_loader_rx) = std::sync::mpsc::channel();

        let mut app = Self {
            doc: default_doc,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            tabs: vec![DocumentTab::placeholder()],
            active_tab_idx: 0,
            pending_close_tab_idx: None,
            show_sheet_imposition_dialog: false,
            sheet_imposition_cfg: SheetImpositionConfig::default(),
            clipboard: None,
            clipboard_multi: Vec::new(),
            clipboard_multi_grouped: false,
            clipboard_symbol_id: None,
            clipboard_symbol_definition: None,
            last_copied_clipboard_seq: None,
            was_ctrl_v_down: false,
            viewport: CanvasViewport {
                pan: egui::Vec2::ZERO,
                zoom: 1.0_f32,
                canvas_origin: egui::Pos2::ZERO,
            },
            last_canvas_rect: None,
            eyedropper_target: None,
            active_fill_color: DEFAULT_SHAPE_FILL,
            active_stroke_color: DEFAULT_SHAPE_STROKE,
            eyedropper_loaded_color: None,
            recent_colors: Vec::new(),
            eyedropper_page_buffer: None,
            show_eyedropper_dialog: true,
            last_saved_state_json: String::new(),
            show_exit_confirmation_dialog: false,
            show_about_dialog: false,
            show_help_guide_dialog: false,
            show_preferences_dialog: false,
            preferences_tab: 0,
            show_onboarding_dialog: false,
            onboarding_step: 0,
            restore_window_maximized: false,
            show_support_dialog: false,
            support_qr_tab: 0,
            support_qr_textures: [None, None, None],
            help_guide_tab: 0,
            help_search_query: String::new(),
            author_name: "Dan Borja".to_string(),
            active_tool: ToolKind::Pointer,
            selected_id: None,
            selected_ids: std::collections::BTreeSet::new(),
            selected_page_indices: std::collections::BTreeSet::new(),
            page_selection_anchor: Some(0),
            scroll_to_page_idx: None,
            studio_settings,
            last_autosave: Instant::now(),
            last_generated_auto_refresh: Instant::now(),
            active_job: None,
            job_rx: None,
            job_cancel: None,
            job_started_at: None,
            pending_onnx_target: None,
            show_recovery_prompt: false,
            recovery_summary: String::new(),
            show_data_merge_dialog: false,
            show_spread_preview: false,
            spread_preview_idx: 0,
            show_page_rename_dialog: false,
            page_rename_idx: 0,
            page_rename_buffer: String::new(),
            csv_source_path: None,
            show_find_replace_dialog: false,
            find_query: String::new(),
            replace_query: String::new(),
            find_match_case: false,
            find_whole_word: false,
            find_current_page_only: false,
            find_include_master: true,
            find_hits: Vec::new(),
            find_index: 0,
            find_status: String::new(),
            find_focus_requested: false,
            show_library_dialog: false,
            show_style_gallery: false,
            style_gallery_category: style_gallery::GalleryCategory::Shapes,
            style_gallery_search: String::new(),
            show_chart_dialog: false,
            chart_dialog_editing_group: None,
            chart_dialog_spec: charts::default_chart_spec(),
            show_path_node_dialog: false,
            path_node_edit_id: None,
            path_node_buffer: VectorPath::default(),
            show_warp_dialog: false,
            warp_mode: crate::vector_warp::WarpMode::default(),
            warp_amount: 0.1_f32,
            warp_frequency: 1.0_f32,
            warp_subdivisions: 4,
            show_export_studio: false,
            export_studio_grayscale: false,
            export_studio_srgb_intent: false,
            export_studio_custom_icc: None,
            export_studio_custom_icc_name: None,
            show_index_dialog: false,
            index_terms_buffer: String::new(),
            show_xref_dialog: false,
            show_anchor_dialog: false,
            anchor_name_buffer: String::new(),
            show_endnote_dialog: false,
            endnote_draft_buffer: String::new(),
            endnote_snapshot_taken: false,
            show_hyperlink_dialog: false,
            hyperlink_buffer: String::new(),
            show_cell_hyperlink_dialog: false,
            cell_hyperlink_buffer: String::new(),
            show_shape_overlay_dialog: false,
            shape_overlay_color: [0, 0, 0, 255],
            shape_overlay_opacity: 0.0_f32,
            shape_overlay_blend: OverlayBlendMode::Normal,
            show_curve_dialog: false,
            curve_drafts: [
                [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
                [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
                [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
                [0.0_f32, 0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32],
            ],
            curve_channel: 0,
            show_symbol_rename_dialog: false,
            show_symbol_manager_dialog: false,
            show_symbol_template_dialog: false,
            symbol_template_id: None,
            symbol_template_draft: Vec::new(),
            symbol_rename_id: None,
            symbol_rename_buffer: String::new(),
            snippet_name_buffer: String::new(),
            template_name_buffer: String::new(),
            library_status: String::new(),
            new_text_style_name: String::new(),
            new_character_style_name: String::new(),
            text_edit_selection: None,
            text_edit_frame_id: None,
            text_edit_caret: None,
            text_edit_undo_pending: None,
            text_edit_preferred_frame: None,
            text_edit_seed_fresh: false,
            show_spellcheck_dialog: false,
            spell_issues: Vec::new(),
            spell_index: 0,
            spell_ignored: std::collections::BTreeSet::new(),
            spell_status: String::new(),
            spell_suggestion_idx: 0,
            table_cell_selection: None,
            table_selection_dragging: false,
            dirty_cache: std::cell::RefCell::new(ContentCache::default()),
            print_preview_tex: None,
            soft_proof_grayscale: false,
            soft_proof_icc_enabled: false,
            soft_proof_icc: None,
            soft_proof_icc_name: None,
            soft_proof_icc_kind: None,
            soft_proof_gamut_warning: false,
            page_thumbnail_cache: std::collections::HashMap::new(),
            story_layout_cache: crate::text_story::new_story_layout_cache(),
            live_geometry_cache: crate::ui_canvas::new_live_geometry_cache(),
            preflight_issues: issues,
            preflight_dirty: false,
            imposition_mode: ImpositionMode::SinglePage,
            active_deck: SidebarDeck::Properties,
            show_right_sidebar: true,
            show_rulers: true,
            show_grid: false,
            show_facing_pages: false,
            facing_press_origin: None,
            show_snap_manager: false,
            show_navigation_window: false,
            show_document_stats: false,
            show_history_window: false,
            show_style_manager: false,
            style_manager_selected_id: None,
            style_manager_name_buffer: String::new(),
            style_manager_style: TextStyle::default(),
            style_manager_based_on: None,
            style_manager_loaded_id: None,
            style_manager_base_name: String::new(),
            style_manager_base_style: TextStyle::default(),
            style_manager_base_based_on: None,
            style_manager_next_style: None,
            style_manager_base_next_style: None,
            style_manager_status: String::new(),
            show_character_style_manager: false,
            character_style_manager_selected_id: None,
            character_style_manager_name_buffer: String::new(),
            character_style_manager_overrides: CharacterStyleOverrides::default(),
            character_style_manager_loaded_id: None,
            character_style_manager_base_name: String::new(),
            character_style_manager_base_overrides: CharacterStyleOverrides::default(),
            character_style_manager_status: String::new(),
            show_assets_fonts_window: false,
            assets_fonts_image_status: String::new(),
            assets_fonts_font_status: String::new(),
            font_replacement_choices: HashMap::new(),
            show_formatting_marks: false,
            show_docx_import_report: false,
            docx_import_summary: String::new(),
            docx_import_warnings: Vec::new(),
            export_crop_marks: true,
            status_notification: Some((
                "Oxide Studio Publisher Professional ready".into(),
                Instant::now(),
            )),
            scale_factor: initial_scale,
            dark_mode,
            active_drag: None,
            active_draw: None,
            marquee_start: None,
            dragging_new_guide: None,
            mouse_doc_pos: egui::Pos2::ZERO,
            show_page_number_dialog: false,
            show_page_setup_dialog: false,
            show_insert_page_dialog: false,
            pdf_import_dialog: None,
            update_dialog_open: false,
            update_checking: false,
            update_downloading: false,
            update_latest: None,
            update_error: None,
            update_downloaded: None,
            update_install_ack: false,
            update_check_silent: false,
            update_check_rx: None,
            update_download_rx: None,
            show_print_setup_dialog: false,
            show_print_layout_options_subdialog: false,
            print_setup_settings: default_print_setup,
            print_preview_sheet_idx: 0,
            insert_page_count: 1,
            insert_page_target_idx: 0,
            insert_page_mode_duplicate: false,
            insert_page_position_mode: 0, // 0 = After Current
            editing_text_id: None,
            first_frame_fit: true,
            align_mode: AlignTargetMode::RelativeToMargins,
            current_project_path: None,
            pending_initial_project_path: None,
            editing_table_cell: None,
            context_menu: None,
            font_cache,
            loaded_fonts,
            system_font_list,
            valid_font_families,
            pending_font_families: std::collections::HashSet::new(),
            font_search_query: String::new(),
            just_started_text_edit: false,
            just_started_table_edit: false,
            is_crop_mode: false,
            crop_aspect_lock: None,
            crop_custom_aspect: [16.0_f32, 9.0_f32],
            active_crop_handle: None,
            crop_initial_full_rect: None,
            selected_user_guide: None,
            dragging_user_guide: None,
            show_layout_guides_dialog: false,
            element_aspect_locked: true,

            image_texture_cache: std::collections::HashMap::new(),
            custom_image_input_path: String::new(),
            image_loader_tx,
            image_loader_rx,
            pending_image_loads: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashSet::new(),
            )),
            failed_image_loads: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashSet::new(),
            )),
            active_snap_lines_x: Vec::new(),
            active_snap_lines_y: Vec::new(),
        };
        app.adapt_print_setup_for_document();
        app.last_saved_state_json = app.doc.content_json(&app.print_setup_settings);
        // v1.3: recovery is a mandatory prompt (only Recover / Discard). Inspect
        // the session/legacy autosave once so the summary matches what recovery
        // will load; never parse the same file twice here.
        let has_recovery = app.autosave_available();
        if has_recovery {
            app.recovery_summary = app.describe_autosave_recovery();
        }
        app.show_recovery_prompt = has_recovery;
        app
    }

    /// Pick up the `.oxpub` path passed by Windows when a project is double-clicked or opened
    /// through the file association. Opening is deferred until any recovery prompt is resolved.
    pub fn open_initial_project_from_args(&mut self) {
        if self.pending_initial_project_path.is_none() {
            self.pending_initial_project_path =
                initial_project_arg_from_args(std::env::args_os().skip(1));
            if self.pending_initial_project_path.is_some() {
                // Opening a project from Explorer should not be delayed by the welcome tour.
                self.show_onboarding_dialog = false;
            }
        }
    }

    pub(crate) fn open_pending_initial_project(&mut self) {
        if self.show_recovery_prompt {
            return;
        }
        if let Some(path) = self.pending_initial_project_path.take() {
            self.open_project_from_path(&path);
        }
    }

    pub(crate) fn ensure_support_qr_texture(&mut self, ctx: &egui::Context, tab: usize) {
        if tab >= self.support_qr_textures.len() || self.support_qr_textures[tab].is_some() {
            return;
        }
        let (name, bytes): (&str, &[u8]) = match tab {
            0 => (
                "oxide-support-bdo-qr",
                include_bytes!("../assets/support/bdo-qr.png"),
            ),
            1 => (
                "oxide-support-gcash-qr",
                include_bytes!("../assets/support/gcash-qr.png"),
            ),
            _ => (
                "oxide-support-paypal-qr",
                include_bytes!("../assets/support/paypal-qr.png"),
            ),
        };
        if let Ok(image) = image::load_from_memory(bytes) {
            let rgba = image.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.support_qr_textures[tab] =
                Some(ctx.load_texture(name, pixels, egui::TextureOptions::LINEAR));
        }
    }

    /// Close the welcome tour and remember that it was completed. Pass `open_help` when the
    /// last action was "Open Help Center" so the user lands on the help start page.
    pub fn complete_onboarding(&mut self, open_help: bool) {
        self.show_onboarding_dialog = false;
        if !self.studio_settings.onboarding_complete {
            self.studio_settings.onboarding_complete = true;
            self.studio_settings.save();
        }
        if open_help {
            self.help_guide_tab = 0;
            self.show_help_guide_dialog = true;
        }
    }

    pub fn replay_onboarding(&mut self) {
        self.onboarding_step = 0;
        self.show_onboarding_dialog = true;
    }

    /// Track normal window geometry each frame. The settings are written on exit, and when
    /// maximized/minimized we keep the last normal rectangle so unmaximizing restores it.
    pub(crate) fn remember_window_geometry(&mut self, ctx: &egui::Context) {
        let info = ctx.input(|i| i.viewport().clone());
        if info.minimized == Some(true) || info.fullscreen == Some(true) {
            return;
        }
        if let Some(maximized) = info.maximized {
            self.studio_settings.window_maximized = maximized;
        }
        if info.maximized == Some(true) {
            return;
        }
        if let Some(inner) = info.inner_rect {
            let width = inner.width();
            let height = inner.height();
            if width.is_finite() && height.is_finite() && width >= 200.0_f32 && height >= 200.0_f32
            {
                self.studio_settings.window_width = width;
                self.studio_settings.window_height = height;
            }
        }
        if let Some(outer) = info.outer_rect {
            let x = outer.min.x;
            let y = outer.min.y;
            if x.is_finite() && y.is_finite() {
                self.studio_settings.window_x = Some(x);
                self.studio_settings.window_y = Some(y);
            }
        }
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        self.status_notification = Some((msg.into(), Instant::now()));
    }

    pub fn clear_transient_modes(&mut self) {
        self.is_crop_mode = false;
        self.crop_aspect_lock = None;
        self.active_crop_handle = None;
        self.crop_initial_full_rect = None;
        self.selected_user_guide = None;
        self.dragging_user_guide = None;
        self.active_drag = None;
        self.marquee_start = None;
    }

    pub fn ensure_font_loaded(&mut self, ctx: &egui::Context, family: &str) {
        if family.is_empty()
            || self.valid_font_families.contains(family)
            || self.pending_font_families.contains(family)
        {
            return;
        }

        let Some(item) = self
            .font_cache
            .fonts
            .iter()
            .find(|f| f.family == family)
            .cloned()
        else {
            self.loaded_fonts.families.insert(
                egui::FontFamily::Name(family.to_string().into()),
                vec!["segoe_ui".into()],
            );
            self.pending_font_families.insert(family.to_string());
            ctx.set_fonts(self.loaded_fonts.clone());
            ctx.request_repaint();
            return;
        };

        let mut load_variant = |file: &str, suffix: &str, face_index: u32| -> Option<String> {
            let p = resolve_font_path(file)?;
            let bytes = fs::read(&p).ok()?;
            if !is_valid_font(&bytes, face_index) {
                return None;
            }
            let key = format!("lazy_{}_{}", item.family.replace(' ', "_"), suffix);
            self.loaded_fonts
                .font_data
                .insert(key.clone(), make_font_data(bytes, face_index));
            Some(key)
        };

        if let Some(rk) = load_variant(&item.regular_file, "reg", item.regular_index) {
            let bk = item
                .bold_file
                .as_deref()
                .and_then(|f| load_variant(f, "bold", item.bold_index));
            let ik = item
                .italic_file
                .as_deref()
                .and_then(|f| load_variant(f, "italic", item.italic_index));
            let bik = item
                .bold_italic_file
                .as_deref()
                .and_then(|f| load_variant(f, "bi", item.bold_italic_index));

            self.loaded_fonts.families.insert(
                egui::FontFamily::Name(item.family.clone().into()),
                vec![rk.clone(), "segoe_ui".into()],
            );
            self.pending_font_families.insert(item.family.clone());

            let b_name = format!("{}-Bold", item.family);
            self.loaded_fonts.families.insert(
                egui::FontFamily::Name(b_name.clone().into()),
                vec![
                    bk.clone().unwrap_or_else(|| rk.clone()),
                    rk.clone(),
                    "segoe_ui".into(),
                ],
            );
            self.pending_font_families.insert(b_name);

            let i_name = format!("{}-Italic", item.family);
            self.loaded_fonts.families.insert(
                egui::FontFamily::Name(i_name.clone().into()),
                vec![
                    ik.clone().unwrap_or_else(|| rk.clone()),
                    rk.clone(),
                    "segoe_ui".into(),
                ],
            );
            self.pending_font_families.insert(i_name);

            let bi_name = format!("{}-BoldItalic", item.family);
            self.loaded_fonts.families.insert(
                egui::FontFamily::Name(bi_name.clone().into()),
                vec![
                    bik.or(bk).or(ik).unwrap_or_else(|| rk.clone()),
                    rk,
                    "segoe_ui".into(),
                ],
            );
            self.pending_font_families.insert(bi_name);
        } else {
            self.loaded_fonts.families.insert(
                egui::FontFamily::Name(item.family.clone().into()),
                vec!["segoe_ui".into()],
            );
            self.pending_font_families.insert(item.family.clone());
        }

        ctx.set_fonts(self.loaded_fonts.clone());
        ctx.request_repaint();
    }

    pub fn get_safe_font_family(
        &self,
        base_family: &str,
        bold: bool,
        italic: bool,
    ) -> egui::FontFamily {
        resolve_safe_font_family(&self.valid_font_families, base_family, bold, italic)
    }

    /// Adapt print settings once for documents that have no saved print setup
    /// (`doc.print_setup` is `None`): choose a paper/orientation that fits the
    /// document and a sensible multi-up mode. Called from `new`,
    /// `new_document_tab`, `open_project_from_path` and the last-tab reset --
    /// never from `open_print_setup_dialog` (which must not overwrite choices
    /// the user made in the current session).
    pub fn adapt_print_setup_for_document(&mut self) {
        if self.doc.print_setup.is_some() {
            return;
        }
        // Never overwrite an explicit Booklet choice: the user selected a
        // layout that needs a two-page-wide sheet; ensure_print_job_fits_document
        // reports a clear error instead of silently falling back to 1-up.
        if self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet {
            return;
        }
        let norm_fmt = self.doc.format.normalize_standard();
        let doc_dim = norm_fmt.dimensions_pt();
        // If the current target paper cannot physically contain the page (e.g. a
        // custom 600x400 pt page with the default A4 host), use the document's
        // own format as the sheet so printing/export is not refused later.
        let target_dim = self.print_setup_settings.target_paper.dimensions_pt();
        if target_dim.x + 0.5_f32 < doc_dim.x || target_dim.y + 0.5_f32 < doc_dim.y {
            self.print_setup_settings.target_paper = norm_fmt;
        }
        let is_full_sheet = matches!(
            norm_fmt,
            PageFormat::LetterPortrait
                | PageFormat::LetterLandscape
                | PageFormat::FolioPortrait
                | PageFormat::FolioLandscape
                | PageFormat::LegalPortrait
                | PageFormat::LegalLandscape
                | PageFormat::A4Portrait
                | PageFormat::A4Landscape
                | PageFormat::A3Portrait
                | PageFormat::A3Landscape
                | PageFormat::Tabloid
                | PageFormat::PvcIdSheet
                | PageFormat::PvcIdSheetLandscape
        ) || (doc_dim.x.min(doc_dim.y) >= 500.0_f32
            && doc_dim.x.max(doc_dim.y) >= 700.0_f32);
        if is_full_sheet {
            self.print_setup_settings.target_paper = norm_fmt;
            self.print_setup_settings.layout_mode = PrintLayoutMode::OnePagePerSheet;
            self.print_setup_settings.copies_count = 1;
        } else {
            let mut probe = self.print_setup_settings.clone();
            probe.layout_mode = PrintLayoutMode::MultipleCopiesPerSheet;
            probe.auto_calculate_grid = true;
            let probe_grid = probe.calculate_grid(&self.doc);
            if probe_grid.tiles_per_sheet > 1 {
                self.print_setup_settings.layout_mode = if self.doc.pages.len() > 1 {
                    PrintLayoutMode::MultiplePagesPerSheet
                } else {
                    PrintLayoutMode::MultipleCopiesPerSheet
                };
                self.print_setup_settings.copies_count = probe_grid.tiles_per_sheet;
            } else {
                self.print_setup_settings.layout_mode = PrintLayoutMode::OnePagePerSheet;
                self.print_setup_settings.copies_count = 1;
            }
        }
        self.print_setup_settings.source_page_idx = self
            .print_setup_settings
            .source_page_idx
            .min(self.doc.pages.len().saturating_sub(1));
    }

    /// Verify the configured target sheet can contain a document page.
    /// When there is no saved per-document print setup, adapt once to a fitting
    /// paper; when the user explicitly saved a smaller target sheet, refuse
    /// rather than clipping content.
    pub fn ensure_print_job_fits_document(&mut self) -> bool {
        if self.print_setup_settings.layout_mode == PrintLayoutMode::MixedTiles {
            let layout = self.print_setup_settings.calculate_mixed_layout(&self.doc);
            if let Some(err) = layout.error {
                self.notify(format!("Cannot print: {}", err));
                return false;
            }
            return true;
        }
        let page_dim = self.doc.format.dimensions_pt();
        let cutting_bleed = self.print_setup_settings.effective_cutting_bleed_pt();
        let booklet = self.print_setup_settings.layout_mode == PrintLayoutMode::Booklet;
        // Booklet sides place two document pages side by side; everything else
        // needs room for one page (tiles are placed by the calculated grid).
        let required_dim = if booklet {
            egui::vec2(page_dim.x * 2.0_f32, page_dim.y)
        } else {
            egui::vec2(
                page_dim.x + cutting_bleed * 2.0_f32,
                page_dim.y + cutting_bleed * 2.0_f32,
            )
        };
        let mut sheet_dim = self.print_setup_settings.target_paper.dimensions_pt();
        let fits =
            sheet_dim.x + 0.5_f32 >= required_dim.x && sheet_dim.y + 0.5_f32 >= required_dim.y;
        if fits {
            return true;
        }
        if self.doc.print_setup.is_none() {
            self.adapt_print_setup_for_document();
            sheet_dim = self.print_setup_settings.target_paper.dimensions_pt();
            if sheet_dim.x + 0.5_f32 >= required_dim.x && sheet_dim.y + 0.5_f32 >= required_dim.y {
                return true;
            }
        }
        let unit = self.doc.unit_system;
        let page_label = unit.format_pair(page_dim.x, page_dim.y);
        let sheet_label = unit.format_pair(sheet_dim.x, sheet_dim.y);
        let required_label = unit.format_pair(required_dim.x, required_dim.y);
        if booklet {
            self.notify(format!(
                "Booklet layout needs a target sheet at least {} (two {} pages side by side). Choose a larger landscape sheet (for example A3 landscape for A4 portrait pages).",
                required_label, page_label
            ));
        } else {
            if cutting_bleed > 0.001_f32 {
                self.notify(format!(
                    "Print Setup target sheet ({}) is smaller than the document page plus cutting bleed ({}). Choose a larger target paper before printing/exporting.",
                    sheet_label, required_label
                ));
            } else {
                self.notify(format!(
                    "Print Setup target sheet ({}) is smaller than the document page ({}). Choose a larger target paper before printing/exporting.",
                    sheet_label, page_label
                ));
            }
        }
        false
    }

    fn layer_allows_edit(&self, layer_id: u8) -> bool {
        self.doc
            .layers
            .iter()
            .find(|l| l.id == layer_id)
            .map(|l| l.visible && !l.locked)
            .unwrap_or(true)
    }

    pub(crate) fn element_is_locked_for_edit(&self, elem: &LayoutElement) -> bool {
        elem.locked || !self.layer_allows_edit(elem.layer_id)
    }

    fn element_is_selectable(&self, elem: &LayoutElement) -> bool {
        elem.visible && !self.element_is_locked_for_edit(elem)
    }

    fn current_page_map(&self) -> Option<&BTreeMap<ElementId, LayoutElement>> {
        if self.doc.editing_master_page {
            Some(&self.doc.master_page.elements)
        } else {
            self.doc
                .pages
                .get(self.doc.active_page_idx)
                .map(|p| &p.elements)
        }
    }

    fn group_member_ids_current_page(&self, gid: u64) -> Vec<ElementId> {
        let Some(page) = self.current_page_map() else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for (&id, &g) in &self.doc.element_groups {
            if g == gid {
                if let Some(elem) = page.get(&id) {
                    if self.element_is_selectable(elem) {
                        ids.push(id);
                    }
                }
            }
        }
        ids
    }

    fn next_group_id(&self) -> u64 {
        let max_id = self.doc.element_groups.values().max().copied().unwrap_or(0);
        let mut candidate = max_id.saturating_add(1).max(1);
        if candidate == u64::MAX {
            // u64::MAX is reserved/rejected by validate_for_save; reuse the
            // smallest unused positive group ID instead of overflowing.
            let used: HashSet<u64> = self.doc.element_groups.values().copied().collect();
            candidate = 1;
            while used.contains(&candidate) && candidate < u64::MAX - 1 {
                candidate += 1;
            }
        }
        candidate
    }

    fn allocate_page_id(&self) -> u64 {
        let max_id = self.doc.pages.iter().map(|p| p.id).max().unwrap_or(0);
        let mut candidate = max_id.saturating_add(1).max(1);
        while self.doc.pages.iter().any(|p| p.id == candidate) {
            let next = candidate.saturating_add(1);
            if next == candidate {
                break;
            }
            candidate = next;
        }
        candidate
    }

    /// Guarantee `doc.next_element_id` is ahead of every element ID currently
    /// present on any page or on the master page, and return it.
    fn ensure_next_element_id_ahead(&mut self) -> ElementId {
        let max_existing = max_existing_element_id(&self.doc);
        let min_next = max_existing.saturating_add(1).max(1);
        if self.doc.next_element_id < min_next {
            self.doc.next_element_id = min_next;
        }
        self.doc.next_element_id
    }

    /// Allocate a globally unique element ID (never collides with existing
    /// page/master elements) and advance `next_element_id`.
    pub fn allocate_next_id(&mut self) -> ElementId {
        let id = self.ensure_next_element_id_ahead();
        self.doc.next_element_id = id.checked_add(1).unwrap_or(id);
        id
    }

    /// Re-key every element on the current page/master page to fresh globally
    /// unique IDs, in `desired_order` first and then any remaining elements in
    /// their original BTreeMap order. Returns old-id -> new-id. Group
    /// memberships for all page IDs are remapped; `next_element_id` is updated.
    fn reassign_page_element_ids(
        &mut self,
        desired_order: &[ElementId],
    ) -> HashMap<ElementId, ElementId> {
        let editing_master = self.doc.editing_master_page;
        let start_id = self.ensure_next_element_id_ahead();
        let old_elements: BTreeMap<ElementId, LayoutElement> = if editing_master {
            std::mem::take(&mut self.doc.master_page.elements)
        } else if let Some(page) = self.doc.pages.get_mut(self.doc.active_page_idx) {
            std::mem::take(&mut page.elements)
        } else {
            return HashMap::new();
        };

        let mut remaining = old_elements;
        let mut next_id = start_id;
        let mut remap: HashMap<ElementId, ElementId> = HashMap::new();
        let mut rebuilt: BTreeMap<ElementId, LayoutElement> = BTreeMap::new();
        let move_old_to = |old_id: ElementId,
                           remaining: &mut BTreeMap<ElementId, LayoutElement>,
                           remap: &mut HashMap<ElementId, ElementId>,
                           rebuilt: &mut BTreeMap<ElementId, LayoutElement>,
                           next_id: &mut ElementId| {
            if let Some(mut elem) = remaining.remove(&old_id) {
                let new_id = *next_id;
                *next_id = (*next_id).checked_add(1).unwrap_or(new_id);
                elem.id = new_id;
                rebuilt.insert(new_id, elem);
                remap.insert(old_id, new_id);
            }
        };
        for &old_id in desired_order {
            if remap.contains_key(&old_id) {
                continue;
            }
            move_old_to(
                old_id,
                &mut remaining,
                &mut remap,
                &mut rebuilt,
                &mut next_id,
            );
        }
        for old_id in remaining.keys().copied().collect::<Vec<_>>() {
            move_old_to(
                old_id,
                &mut remaining,
                &mut remap,
                &mut rebuilt,
                &mut next_id,
            );
        }

        let mut rebuilt_elements: Vec<LayoutElement> = rebuilt.into_values().collect();
        crate::connectors::remap_smart_connector_bindings(&mut rebuilt_elements, &remap);
        let rebuilt: BTreeMap<ElementId, LayoutElement> = rebuilt_elements
            .into_iter()
            .map(|elem| (elem.id, elem))
            .collect();
        if editing_master {
            self.doc.master_page.elements = rebuilt;
        } else if let Some(page) = self.doc.pages.get_mut(self.doc.active_page_idx) {
            page.elements = rebuilt;
        }
        self.doc.next_element_id = next_id.max(self.doc.next_element_id);

        // Remap group memberships for every page element that got a new ID.
        let old_page_ids: Vec<ElementId> = remap.keys().copied().collect();
        let mut moved_groups: Vec<(ElementId, u64)> = Vec::new();
        for old_id in old_page_ids {
            if let Some(gid) = self.doc.element_groups.remove(&old_id) {
                moved_groups.push((old_id, gid));
            }
        }
        for (old_id, gid) in moved_groups {
            if let Some(&new_id) = remap.get(&old_id) {
                self.doc.element_groups.insert(new_id, gid);
            }
        }
        remap
    }

    pub fn has_unsaved_changes(&self) -> bool {
        // Compare content only (view/session state excluded) and include the
        // live print setup, so print-setup changes dirty the document while
        // page navigation / master view / unit toggles do not.
        //
        // The fingerprint is cheap and allocation-free for the document body;
        // the expensive `content_json` serialization only runs when content or
        // the saved baseline actually changed (cached JSON + hash).
        let fingerprint = content_fingerprint(&self.doc, &self.print_setup_settings);
        let mut cache = self.dirty_cache.borrow_mut();
        cache.evaluate(fingerprint, &self.last_saved_state_json, || {
            self.doc.content_json(&self.print_setup_settings)
        })
    }

    /// Force the next dirty check to reserialize content. Called on
    /// snapshots/undo/redo/save/open boundaries in addition to the automatic
    /// fingerprint check (so baseline transitions are always safe).
    pub(crate) fn invalidate_dirty_cache(&self) {
        self.dirty_cache.borrow_mut().invalidate();
    }

    /// Cheap structural fingerprint of everything content_json covers, including
    /// the live print setup (JPEG quality/vector/Booklet creep/pages range).
    /// UI caches (print-preview keys, spread previews, thumbnails) can use this
    /// instead of re-hashing every page each frame; equal fingerprints mean
    /// equal rendered content.
    pub fn content_fingerprint(&self) -> u64 {
        content_fingerprint(&self.doc, &self.print_setup_settings)
    }

    pub fn has_any_unsaved_changes(&self) -> bool {
        if self.has_unsaved_changes() {
            return true;
        }
        self.tabs
            .iter()
            .enumerate()
            .any(|(i, t)| i != self.active_tab_idx && t.is_dirty)
    }

    // ========================================================================
    // v1.3 BACKGROUND JOBS
    // ========================================================================

    pub fn job_active(&self) -> bool {
        self.active_job.is_some()
    }

    /// Seconds since the current job started (for the progress window). `None`
    /// when no job is active.
    pub fn job_elapsed_secs(&self) -> Option<u64> {
        self.job_started_at.map(|t| t.elapsed().as_secs())
    }

    /// Request cancellation of the active job. The worker checks the flag
    /// between pages/sheets/rows/stages and reports `JobOutcome::Cancelled`.
    pub fn cancel_active_job(&mut self) {
        if let Some(flag) = &self.job_cancel {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(status) = self.active_job.as_mut() {
                if status.cancellable {
                    status.stage = "Cancelling...".to_string();
                }
            }
        }
    }

    /// Start a job if none is active. Returns the reporter handed to the worker
    /// thread; the receiver/cancel flag are stored on the app. Enforces the
    /// one-job-at-a-time rule.
    fn begin_job(
        &mut self,
        kind: JobKind,
        title: impl Into<String>,
        cancellable: bool,
    ) -> Option<JobReporter> {
        if self.job_active() {
            self.notify("A background job is already running");
            return None;
        }
        if self.show_recovery_prompt {
            self.notify("Resolve the auto-save recovery prompt before starting a background job");
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.active_job = Some(BackgroundJobStatus::new(kind, title, cancellable));
        self.job_rx = Some(rx);
        self.job_cancel = Some(cancel.clone());
        self.job_started_at = Some(Instant::now());
        Some(JobReporter::new(tx, cancel))
    }

    fn update_now_unix() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0)
    }

    /// Manual "Check for Updates" action; opens the update dialog and starts a background check.
    pub fn check_for_updates(&mut self) {
        self.update_dialog_open = true;
        self.start_update_check(true);
    }

    /// Opt-in startup check. Respects the 24-hour cache and does not run during recovery or the
    /// first-run tour.
    pub fn maybe_start_startup_update_check(&mut self) {
        if !self.studio_settings.check_updates_on_startup
            || self.show_recovery_prompt
            || !self.studio_settings.onboarding_complete
        {
            return;
        }
        let now = Self::update_now_unix();
        if now.saturating_sub(self.studio_settings.last_update_check_unix) < 86_400 {
            return;
        }
        self.start_update_check(false);
    }

    fn start_update_check(&mut self, manual: bool) {
        if self.update_checking {
            if manual {
                self.update_check_silent = false;
                self.update_dialog_open = true;
            }
            return;
        }
        if self.update_downloading {
            if manual {
                self.update_dialog_open = true;
                self.update_error = Some(
                    "An update download is already in progress. Wait for it to finish.".to_string(),
                );
            }
            return;
        }
        if manual {
            self.update_dialog_open = true;
            self.update_error = None;
            self.update_latest = None;
            self.update_downloaded = None;
            self.update_install_ack = false;
        } else {
            self.update_error = None;
        }
        self.update_check_silent = !manual;
        self.update_checking = true;
        self.studio_settings.last_update_check_unix = Self::update_now_unix();
        self.studio_settings.save();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::updater::fetch_latest_release());
        });
        self.update_check_rx = Some(rx);
    }

    /// Drain update-check and update-download workers. Safe to call every frame.
    pub fn poll_updates(&mut self, ctx: &egui::Context) {
        let mut waiting = false;
        if let Some(rx) = self.update_check_rx.take() {
            match rx.try_recv() {
                Ok(result) => {
                    let silent = self.update_check_silent;
                    self.update_check_silent = false;
                    self.update_checking = false;
                    match result {
                        Ok(release) => {
                            let newer = crate::updater::is_newer_version(
                                &release.version,
                                crate::updater::current_version(),
                            );
                            if silent && newer {
                                self.notify(format!(
                                    "Update {} available — use Help → Check for Updates...",
                                    release.version
                                ));
                            }
                            self.update_install_ack = false;
                            self.update_latest = Some(release);
                            self.update_error = None;
                        }
                        Err(err) => {
                            if !silent {
                                self.update_error = Some(err);
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.update_check_rx = Some(rx);
                    waiting = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.update_checking = false;
                    let silent = self.update_check_silent;
                    self.update_check_silent = false;
                    if !silent {
                        self.update_error =
                            Some("The update check ended unexpectedly.".to_string());
                    }
                }
            }
        }
        if let Some(rx) = self.update_download_rx.take() {
            match rx.try_recv() {
                Ok(result) => {
                    self.update_downloading = false;
                    match result {
                        Ok(path) => {
                            self.update_downloaded = Some(path);
                            self.update_error = None;
                        }
                        Err(err) => {
                            self.update_error = Some(err);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.update_download_rx = Some(rx);
                    waiting = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.update_downloading = false;
                    self.update_error = Some("The update download ended unexpectedly.".to_string());
                }
            }
        }
        if waiting || self.update_checking || self.update_downloading {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    pub fn start_update_download(&mut self) {
        if self.update_downloading || self.update_downloaded.is_some() {
            return;
        }
        let Some(release) = self.update_latest.clone() else {
            self.update_error = Some("Check for updates first.".to_string());
            return;
        };
        if !crate::updater::is_newer_version(&release.version, crate::updater::current_version()) {
            return;
        }
        if release.sha256.as_deref().unwrap_or("").is_empty() {
            self.update_error = Some(
                "This release has no SHA-256 digest, so automatic installation is disabled. Use Open Release Page."
                    .to_string(),
            );
            return;
        }
        self.update_error = None;
        self.update_downloading = true;
        self.update_install_ack = false;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::updater::download_installer(&release));
        });
        self.update_download_rx = Some(rx);
    }

    pub fn install_update_and_restart(&mut self) {
        if !self.update_install_ack {
            self.update_error = Some(
                "Confirm that you understand this release is unsigned before installing."
                    .to_string(),
            );
            return;
        }
        let Some(path) = self.update_downloaded.clone() else {
            self.update_error = Some("Download the update first.".to_string());
            return;
        };
        if self.has_any_unsaved_changes() {
            self.update_error = Some(
                "Save or close every document with unsaved changes before installing the update."
                    .to_string(),
            );
            return;
        }
        self.studio_settings.save();
        match crate::updater::install_and_restart(std::path::Path::new(&path)) {
            Ok(()) => std::process::exit(0),
            Err(err) => self.update_error = Some(err),
        }
    }

    /// Drain background job events and apply completed outcomes on the UI
    /// thread. Call once early in every `update()`; this requests repaints
    /// while a job is running. Leaves the published `active_job`/`job_rx`/
    /// `job_cancel` contract fields cleared when the job finishes.
    pub fn poll_jobs(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.job_rx.take() else {
            return;
        };
        let mut active = self.active_job.take();
        let had_active = active.is_some();
        let (mut outcomes, disconnected) = drain_job_events(&rx, &mut active);
        if disconnected && outcomes.is_empty() && had_active {
            outcomes.push(JobOutcome::Failed(
                "The background worker ended unexpectedly".to_string(),
            ));
        }
        if outcomes.is_empty() {
            if disconnected && !had_active {
                // Stale receiver with no active job: drop it instead of
                // keeping a dead channel around.
                self.job_rx = None;
                return;
            }
            self.active_job = active;
            self.job_rx = Some(rx);
            if self.active_job.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            return;
        }
        let title = active
            .as_ref()
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "Background job".to_string());
        self.active_job = None;
        self.job_rx = None;
        self.job_cancel = None;
        self.job_started_at = None;
        for outcome in outcomes.drain(..) {
            self.apply_job_outcome(outcome, &title);
        }
        self.pending_onnx_target = None;
        ctx.request_repaint();
    }

    fn apply_job_outcome(&mut self, outcome: JobOutcome, title: &str) {
        match outcome {
            JobOutcome::Pdf {
                path,
                open_after,
                summary,
            } => {
                let msg = if summary.trim().is_empty() {
                    format!("Exported PDF: {}", path)
                } else {
                    summary
                };
                self.notify(msg);
                if open_after && !path.trim().is_empty() && !open_path_in_default_app(&path) {
                    self.notify(format!(
                        "PDF saved, but it could not be opened automatically: {}",
                        path
                    ));
                }
            }
            JobOutcome::Print { message } => {
                self.notify(if message.trim().is_empty() {
                    "Print job finished".to_string()
                } else {
                    message
                });
            }
            JobOutcome::BackgroundRemoved {
                tab_idx,
                elem_id,
                master,
                output_path,
                backdrop,
            } => {
                self.apply_background_removed(tab_idx, elem_id, master, &output_path, backdrop);
            }
            JobOutcome::Batch {
                folder,
                files,
                failures,
            } => {
                let mut msg = format!(
                    "Data-merge export finished: {} PDF file(s) saved to {}",
                    files, folder
                );
                if !failures.is_empty() {
                    let shown: Vec<&str> = failures.iter().take(5).map(|s| s.as_str()).collect();
                    msg.push_str(&format!(
                        " — {} failure(s): {}{}",
                        failures.len(),
                        shown.join("; "),
                        if failures.len() > shown.len() {
                            format!(" (+{} more)", failures.len() - shown.len())
                        } else {
                            String::new()
                        }
                    ));
                }
                if !folder.trim().is_empty() && !open_path_in_default_app(&folder) {
                    msg.push_str(" [output folder could not be opened]");
                }
                self.notify(msg);
            }
            JobOutcome::Cancelled => {
                self.notify(format!("{} cancelled", title));
            }
            JobOutcome::Failed(err) => {
                self.notify(format!("{} failed: {}", title, err));
            }
        }
    }

    /// Apply a finished background-removal result to its originating tab and
    /// element, but only if that exact target (and its source image) still
    /// exists. Otherwise the processed file is kept and its path is reported.
    fn apply_background_removed(
        &mut self,
        tab_idx: usize,
        elem_id: ElementId,
        master: bool,
        output_path: &str,
        backdrop: IdBackdrop,
    ) {
        let saved_fallback = || {
            format!(
                "Background removal finished, but the target element changed or no longer exists. Processed image saved: {}",
                output_path
            )
        };
        let Some(target) = self.pending_onnx_target.take() else {
            self.notify(saved_fallback());
            return;
        };
        if target.tab_idx != tab_idx || target.elem_id != elem_id || target.master != master {
            self.notify(saved_fallback());
            return;
        }
        let Some((out_w, out_h)) = Self::fast_image_dimensions(output_path) else {
            self.notify(format!(
                "Background removal produced an unreadable image: {}",
                output_path
            ));
            return;
        };
        let target_doc: Option<&PublisherDocument> = if tab_idx == self.active_tab_idx {
            Some(&self.doc)
        } else {
            self.tabs.get(tab_idx).map(|t| &t.doc)
        };
        let target_ok = target_doc
            .map(|doc| {
                let page = if master {
                    &doc.master_page
                } else {
                    match doc.pages.iter().find(|p| Some(p.id) == target.page_id) {
                        Some(p) => p,
                        None => return false,
                    }
                };
                page.elements
                    .get(&elem_id)
                    .map(|elem| match &elem.payload {
                        ElementPayload::PictureFrame {
                            image_path: Some(p),
                            ..
                        } => p == &target.original_path,
                        _ => false,
                    })
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if !target_ok {
            self.notify(saved_fallback());
            return;
        }

        let fname = std::path::Path::new(output_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("id_matte.png")
            .to_string();

        if tab_idx == self.active_tab_idx {
            self.snapshot_for_undo();
            let page = if master {
                &mut self.doc.master_page
            } else if let Some(p) = self
                .doc
                .pages
                .iter_mut()
                .find(|p| Some(p.id) == target.page_id)
            {
                p
            } else {
                self.notify(saved_fallback());
                return;
            };
            let applied = if let Some(elem) = page.elements.get_mut(&elem_id) {
                if let ElementPayload::PictureFrame {
                    asset_name,
                    image_path,
                    effective_dpi,
                    crop,
                    ..
                } = &mut elem.payload
                {
                    *asset_name = fname.clone();
                    *image_path = Some(output_path.to_string());
                    *effective_dpi =
                        calculate_effective_dpi(out_w, out_h, elem.width, elem.height, crop);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if applied {
                self.invalidate_dirty_cache();
                self.preflight_dirty = true;
                self.print_preview_tex = None;
                self.eyedropper_page_buffer = None;
                self.notify(format!(
                    "Background Removed ({}): applied to the picture frame ({} × {} px)",
                    backdrop.label(),
                    out_w,
                    out_h
                ));
            } else {
                self.notify(saved_fallback());
            }
            return;
        }

        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            if tab.undo_stack.len() >= 40 {
                tab.undo_stack.remove(0);
            }
            tab.undo_stack.push(tab.doc.clone());
            tab.redo_stack.clear();
            let applied = {
                let page = if master {
                    &mut tab.doc.master_page
                } else if let Some(p) = tab
                    .doc
                    .pages
                    .iter_mut()
                    .find(|p| Some(p.id) == target.page_id)
                {
                    p
                } else {
                    self.notify(saved_fallback());
                    return;
                };
                if let Some(elem) = page.elements.get_mut(&elem_id) {
                    if let ElementPayload::PictureFrame {
                        asset_name,
                        image_path,
                        effective_dpi,
                        crop,
                        ..
                    } = &mut elem.payload
                    {
                        *asset_name = fname.clone();
                        *image_path = Some(output_path.to_string());
                        *effective_dpi =
                            calculate_effective_dpi(out_w, out_h, elem.width, elem.height, crop);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if applied {
                tab.is_dirty =
                    tab.doc.content_json(&tab.print_setup_settings) != tab.last_saved_state_json;
                self.notify(format!(
                    "Background Removed ({}): applied to a background tab ({} × {} px)",
                    backdrop.label(),
                    out_w,
                    out_h
                ));
            } else {
                self.notify(saved_fallback());
            }
        } else {
            self.notify(saved_fallback());
        }
    }

    /// Summarize existing autosave recovery data for the mandatory startup
    /// prompt. Reads/parses each candidate at most once and never mutates or
    /// repairs the live workspace.
    fn describe_autosave_recovery(&self) -> String {
        let legacy = [
            app_data_path(AUTOSAVE_FILE),
            std::path::PathBuf::from(AUTOSAVE_FILE),
        ];
        describe_recovery_from_paths(&app_data_path(AUTOSAVE_SESSION_FILE), &legacy)
    }

    pub fn tab_display_title(&self, idx: usize) -> String {
        let raw = if idx == self.active_tab_idx {
            self.doc.title.as_str()
        } else {
            self.tabs
                .get(idx)
                .map(|t| t.doc.title.as_str())
                .unwrap_or("Untitled")
        };
        let clean = raw.trim_end_matches(".oxpub");
        if clean.is_empty() {
            "Untitled".to_string()
        } else {
            clean.to_string()
        }
    }

    fn swap_active_with_slot(&mut self, slot_idx: usize) {
        if let Some(slot) = self.tabs.get_mut(slot_idx) {
            std::mem::swap(&mut self.doc, &mut slot.doc);
            std::mem::swap(&mut self.undo_stack, &mut slot.undo_stack);
            std::mem::swap(&mut self.redo_stack, &mut slot.redo_stack);
            std::mem::swap(&mut self.viewport, &mut slot.viewport);
            std::mem::swap(
                &mut self.current_project_path,
                &mut slot.current_project_path,
            );
            std::mem::swap(
                &mut self.last_saved_state_json,
                &mut slot.last_saved_state_json,
            );
            std::mem::swap(
                &mut self.print_setup_settings,
                &mut slot.print_setup_settings,
            );
            std::mem::swap(&mut self.first_frame_fit, &mut slot.first_frame_fit);
            slot.is_dirty =
                slot.doc.content_json(&slot.print_setup_settings) != slot.last_saved_state_json;
        }
    }

    pub fn switch_to_tab(&mut self, target_idx: usize) {
        if target_idx >= self.tabs.len() || target_idx == self.active_tab_idx {
            return;
        }
        self.swap_active_with_slot(self.active_tab_idx);
        self.active_tab_idx = target_idx;
        self.swap_active_with_slot(target_idx);
        self.invalidate_dirty_cache();
        self.selected_page_indices.clear();
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = None;
        self.select_single(None);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.print_preview_tex = None;
        self.page_thumbnail_cache.clear();
        self.eyedropper_page_buffer = None;
        self.clear_transient_modes();
        self.assets_fonts_image_status.clear();
        self.assets_fonts_font_status.clear();
        self.preflight_issues = PreflightEngine::audit(&self.doc);
    }

    pub fn new_document_tab(&mut self, doc: PublisherDocument, msg: impl Into<String>) {
        self.csv_source_path = None;
        self.swap_active_with_slot(self.active_tab_idx);
        self.tabs.push(DocumentTab::placeholder());
        self.active_tab_idx = self.tabs.len() - 1;
        self.doc = doc;
        self.selected_page_indices.clear();
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.print_setup_settings = self.doc.print_setup.clone().unwrap_or_default();
        self.adapt_print_setup_for_document();
        self.last_saved_state_json = self.doc.content_json(&self.print_setup_settings);
        self.invalidate_dirty_cache();
        self.current_project_path = None;
        self.assets_fonts_image_status.clear();
        self.assets_fonts_font_status.clear();
        self.select_single(None);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.print_preview_tex = None;
        self.page_thumbnail_cache.clear();
        self.eyedropper_page_buffer = None;
        self.clear_transient_modes();
        self.first_frame_fit = true;
        self.preflight_issues = PreflightEngine::audit(&self.doc);
        self.notify(msg);
    }

    /// Create a blank document using preference defaults (measurement unit).
    pub fn new_blank_document_with_preferences(&mut self) {
        let doc = PublisherDocument {
            unit_system: self.studio_settings.default_unit_system,
            ..PublisherDocument::default()
        };
        self.new_document_tab(doc, "Created New Blank Document");
    }

    pub fn request_close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        let dirty = if idx == self.active_tab_idx {
            self.has_unsaved_changes()
        } else {
            self.tabs[idx].is_dirty
        };
        if dirty {
            if idx != self.active_tab_idx {
                self.switch_to_tab(idx);
            }
            self.pending_close_tab_idx = Some(idx);
        } else {
            self.force_close_tab(idx);
        }
    }

    pub fn force_close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if self.tabs.len() <= 1 {
            self.doc = PublisherDocument::default();
            self.undo_stack.clear();
            self.redo_stack.clear();
            self.print_setup_settings = PrintSetupSettings::default();
            self.adapt_print_setup_for_document();
            self.last_saved_state_json = self.doc.content_json(&self.print_setup_settings);
            self.invalidate_dirty_cache();
            self.current_project_path = None;
            self.csv_source_path = None;
            self.active_tab_idx = 0;
            self.selected_page_indices.clear();
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = None;
            self.select_single(None);
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.print_preview_tex = None;
            self.page_thumbnail_cache.clear();
            self.eyedropper_page_buffer = None;
            self.clear_transient_modes();
            self.first_frame_fit = true;
            self.assets_fonts_image_status.clear();
            self.assets_fonts_font_status.clear();
            self.preflight_issues = PreflightEngine::audit(&self.doc);
            self.optimize_memory();
            self.notify("Closed document");
            return;
        }

        if idx == self.active_tab_idx {
            self.tabs.remove(idx);
            let new_idx = idx.min(self.tabs.len() - 1);
            let next_tab = std::mem::replace(&mut self.tabs[new_idx], DocumentTab::placeholder());
            self.doc = next_tab.doc;
            self.undo_stack = next_tab.undo_stack;
            self.redo_stack = next_tab.redo_stack;
            self.viewport = next_tab.viewport;
            self.current_project_path = next_tab.current_project_path;
            self.csv_source_path = None;
            self.last_saved_state_json = next_tab.last_saved_state_json;
            self.invalidate_dirty_cache();
            self.print_setup_settings = next_tab.print_setup_settings;
            self.first_frame_fit = next_tab.first_frame_fit;
            self.active_tab_idx = new_idx;
            self.selected_page_indices.clear();
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = None;
            self.select_single(None);
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.print_preview_tex = None;
            self.page_thumbnail_cache.clear();
            self.eyedropper_page_buffer = None;
            self.clear_transient_modes();
            self.assets_fonts_image_status.clear();
            self.assets_fonts_font_status.clear();
            self.preflight_issues = PreflightEngine::audit(&self.doc);
        } else {
            self.tabs.remove(idx);
            if idx < self.active_tab_idx {
                self.active_tab_idx -= 1;
            }
        }
        self.optimize_memory();
        self.notify("Closed tab");
    }

    pub fn compute_page_thumbnail_hash(&self, page_idx: usize) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        page_idx.hash(&mut h);
        let dim = self.doc.format.dimensions_pt();
        dim.x.to_bits().hash(&mut h);
        dim.y.to_bits().hash(&mut h);
        // Renderers always include master-page elements (the view toggle is
        // UI-only), so master content always participates in the hash.
        hash_page_numbering(&mut h, &self.doc.page_numbering);
        hash_page_sections(&mut h, &self.doc.sections);
        // {#total}, CSV header tokens and the CSV row count all affect the
        // rendered text.
        self.doc.pages.len().hash(&mut h);
        self.doc.csv_headers.hash(&mut h);
        self.doc.csv_rows.len().hash(&mut h);
        if !self.doc.csv_rows.is_empty() {
            self.doc.csv_rows[page_idx % self.doc.csv_rows.len()].hash(&mut h);
        }
        for l in &self.doc.layers {
            l.id.hash(&mut h);
            l.visible.hash(&mut h);
            l.printable.hash(&mut h);
        }
        let hash_fill =
            |fill: &FillStyle, hasher: &mut std::collections::hash_map::DefaultHasher| match fill {
                FillStyle::None => 0u8.hash(hasher),
                FillStyle::Solid(c) => {
                    1u8.hash(hasher);
                    c.hash(hasher);
                }
                FillStyle::LinearGradient {
                    start_color,
                    end_color,
                    angle_deg,
                } => {
                    2u8.hash(hasher);
                    start_color.hash(hasher);
                    end_color.hash(hasher);
                    angle_deg.to_bits().hash(hasher);
                }
            };
        let hash_elem =
            |elem: &LayoutElement, hasher: &mut std::collections::hash_map::DefaultHasher| {
                elem.id.hash(hasher);
                elem.x.to_bits().hash(hasher);
                elem.y.to_bits().hash(hasher);
                elem.width.to_bits().hash(hasher);
                elem.height.to_bits().hash(hasher);
                elem.rotation_deg.to_bits().hash(hasher);
                elem.opacity.to_bits().hash(hasher);
                elem.visible.hash(hasher);
                elem.layer_id.hash(hasher);
                match &elem.payload {
                    ElementPayload::TextFrame {
                        text,
                        style,
                        columns,
                        column_gutter_pt,
                        padding_pt,
                        vertical_align,
                        ..
                    } => {
                        1u8.hash(hasher);
                        text.hash(hasher);
                        style.font_family.hash(hasher);
                        style.font_size.to_bits().hash(hasher);
                        style.line_height_factor.to_bits().hash(hasher);
                        style.space_after_pt.to_bits().hash(hasher);
                        style.space_before_pt.to_bits().hash(hasher);
                        style.color.hash(hasher);
                        (style.align as u8).hash(hasher);
                        style.bold.hash(hasher);
                        style.italic.hash(hasher);
                        style.underline.hash(hasher);
                        style.strikethrough.hash(hasher);
                        style.outline_width.to_bits().hash(hasher);
                        style.outline_color.hash(hasher);
                        style.shadow.enabled.hash(hasher);
                        style.shadow.offset_x.to_bits().hash(hasher);
                        style.shadow.offset_y.to_bits().hash(hasher);
                        style.shadow.blur.to_bits().hash(hasher);
                        style.shadow.color.hash(hasher);
                        style.auto_shrink_to_fit.hash(hasher);
                        columns.hash(hasher);
                        column_gutter_pt.to_bits().hash(hasher);
                        for p in padding_pt {
                            p.to_bits().hash(hasher);
                        }
                        (*vertical_align as u8).hash(hasher);
                    }
                    ElementPayload::Shape {
                        kind,
                        fill,
                        stroke,
                        shadow,
                    } => {
                        2u8.hash(hasher);
                        std::mem::discriminant(kind).hash(hasher);
                        if let ShapeKind::Rectangle { corner_radius }
                        | ShapeKind::RoundedRect { corner_radius } = kind
                        {
                            corner_radius.to_bits().hash(hasher);
                        }
                        hash_fill(fill, hasher);
                        stroke.color.hash(hasher);
                        stroke.width.to_bits().hash(hasher);
                        (stroke.effective_dash_pattern() as u8).hash(hasher);
                        shadow.enabled.hash(hasher);
                        shadow.offset_x.to_bits().hash(hasher);
                        shadow.offset_y.to_bits().hash(hasher);
                        shadow.blur.to_bits().hash(hasher);
                        shadow.color.hash(hasher);
                    }
                    ElementPayload::PictureFrame {
                        image_path,
                        alt_text,
                        decorative,
                        fill,
                        stroke,
                        corner_radius,
                        shadow,
                        crop,
                        color_mode,
                        flip_h,
                        flip_v,
                        ..
                    } => {
                        3u8.hash(hasher);
                        image_path.hash(hasher);
                        // Alt text/decorative do not change pixels, but they are document content:
                        // including them keeps every content-keyed cache honest.
                        alt_text.hash(hasher);
                        decorative.hash(hasher);
                        hash_fill(fill, hasher);
                        stroke.color.hash(hasher);
                        stroke.width.to_bits().hash(hasher);
                        (stroke.effective_dash_pattern() as u8).hash(hasher);
                        corner_radius.to_bits().hash(hasher);
                        shadow.enabled.hash(hasher);
                        shadow.offset_x.to_bits().hash(hasher);
                        shadow.offset_y.to_bits().hash(hasher);
                        shadow.blur.to_bits().hash(hasher);
                        shadow.color.hash(hasher);
                        crop.left.to_bits().hash(hasher);
                        crop.right.to_bits().hash(hasher);
                        crop.top.to_bits().hash(hasher);
                        crop.bottom.to_bits().hash(hasher);
                        color_mode.hash(hasher);
                        flip_h.hash(hasher);
                        flip_v.hash(hasher);
                    }
                    ElementPayload::Table {
                        rows,
                        cols,
                        cells,
                        col_widths,
                        row_heights,
                        auto_row_heights,
                        header_rows,
                        cell_padding_pt,
                        border_color,
                        border_width,
                        header_fill,
                        alt_row_fill,
                        merged_cells,
                        cell_formats,
                    } => {
                        4u8.hash(hasher);
                        rows.hash(hasher);
                        cols.hash(hasher);
                        cells.hash(hasher);
                        for cw in col_widths {
                            cw.to_bits().hash(hasher);
                        }
                        for rh in row_heights {
                            rh.to_bits().hash(hasher);
                        }
                        auto_row_heights.hash(hasher);
                        header_rows.hash(hasher);
                        cell_padding_pt.to_bits().hash(hasher);
                        border_color.hash(hasher);
                        border_width.to_bits().hash(hasher);
                        header_fill.hash(hasher);
                        alt_row_fill.hash(hasher);
                        for m in merged_cells {
                            m.row.hash(hasher);
                            m.col.hash(hasher);
                            m.row_span.hash(hasher);
                            m.col_span.hash(hasher);
                        }
                        for f in cell_formats {
                            f.row.hash(hasher);
                            f.col.hash(hasher);
                            f.format.bold.hash(hasher);
                            f.format.italic.hash(hasher);
                            f.format.underline.hash(hasher);
                            f.format.color.hash(hasher);
                            f.format.fill.hash(hasher);
                            std::mem::discriminant(&f.format.align).hash(hasher);
                        }
                    }
                }
            };
        // Master elements are always printed/rendered (view toggle is UI-only).
        self.doc.master_page.id.hash(&mut h);
        for elem in self.doc.master_page.elements.values() {
            hash_elem(elem, &mut h);
        }
        if let Some(pg) = self.doc.pages.get(page_idx) {
            pg.id.hash(&mut h);
            for elem in pg.elements.values() {
                hash_elem(elem, &mut h);
            }
        }
        h.finish()
    }

    pub fn run_preflight_if_dirty(&mut self) {
        if self.preflight_dirty {
            self.preflight_issues = PreflightEngine::audit(&self.doc);
            self.preflight_dirty = false;
        }
    }

    fn push_undo_snapshot(&mut self, snapshot: PublisherDocument) {
        if self.undo_stack.len() >= 40 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(snapshot);
        self.redo_stack.clear();
        self.eyedropper_page_buffer = None;
        self.print_preview_tex = None;
        self.preflight_dirty = true;
        self.invalidate_dirty_cache();
    }

    pub fn snapshot_for_undo(&mut self) {
        // Any explicit action snapshot supersedes a pending click-into-edit undo base.
        self.text_edit_undo_pending = None;
        let snapshot = self.doc.clone();
        self.push_undo_snapshot(snapshot);
    }

    /// Called by the inline editor on the first real text mutation: commit the pre-edit base
    /// captured when the click opened the editor. If no base is pending (F2/insert actions that
    /// snapshotted eagerly, or an external action that superseded it), this is a no-op.
    pub(crate) fn commit_text_edit_undo_pending(&mut self) {
        if let Some(base) = self.text_edit_undo_pending.take() {
            self.push_undo_snapshot(base);
        }
    }

    /// v1.3 multi-selection inspector: propagate the editable changes made to
    /// the primary element to the rest of the selected elements on the same
    /// page/master page. Locked/non-selectable targets are skipped. Returns the
    /// number of secondary elements updated.
    pub fn propagate_primary_edit_to_selection(
        &mut self,
        primary_id: ElementId,
        before: &LayoutElement,
        after: &LayoutElement,
        master: bool,
    ) -> usize {
        // A grouped object (or a mixed selection containing group members) keeps its members'
        // relative layout. Propagating absolute geometry/formatting to individual members would
        // collapse or distort the group, so keep the pre-v1.3 primary-only behaviour for these
        // selections; canvas drags and Arrange still transform the whole group.
        let group_involved = self.doc.element_groups.contains_key(&primary_id)
            || self
                .selected_ids
                .iter()
                .any(|id| self.doc.element_groups.contains_key(id));
        if group_involved {
            return 0;
        }
        let editable_ids: std::collections::BTreeSet<ElementId> = {
            let page = if master {
                &self.doc.master_page
            } else {
                match self.doc.pages.get(self.doc.active_page_idx) {
                    Some(p) => p,
                    None => return 0,
                }
            };
            self.selected_ids
                .iter()
                .copied()
                .filter(|id| {
                    page.elements
                        .get(id)
                        .map(|e| self.element_is_selectable(e))
                        .unwrap_or(false)
                })
                .collect()
        };
        let updated = {
            let page = if master {
                &mut self.doc.master_page
            } else {
                match self.doc.pages.get_mut(self.doc.active_page_idx) {
                    Some(p) => p,
                    None => return 0,
                }
            };
            multi_edit::propagate_primary_edit(page, &editable_ids, primary_id, before, after)
        };
        if updated > 0 {
            self.invalidate_dirty_cache();
            self.preflight_dirty = true;
            self.print_preview_tex = None;
        }
        updated
    }

    /// v1.3 multi-selection inspector: push one undo snapshot representing the
    /// pre-edit state of all edited selected elements. Called after the edit
    /// session (when the primary was already mutated), so `before` is restored
    /// into a clone of the current document; undo then reverts the whole
    /// multi-element edit in one step.
    pub fn push_selected_pre_edit_undo(
        &mut self,
        before: Vec<(ElementId, LayoutElement)>,
        master: bool,
    ) {
        if before.is_empty() {
            return;
        }
        let mut snapshot = self.doc.clone();
        let active_idx = snapshot.active_page_idx;
        let mut restored = 0usize;
        {
            let page = if master {
                &mut snapshot.master_page
            } else if let Some(p) = snapshot.pages.get_mut(active_idx) {
                p
            } else {
                return;
            };
            for (id, elem) in before {
                // Only restore elements that still exist; never resurrect an
                // element removed by another operation during the edit session.
                if let Some(slot) = page.elements.get_mut(&id) {
                    *slot = elem;
                    restored += 1;
                }
            }
        }
        if restored > 0 {
            self.push_undo_snapshot(snapshot);
        }
    }

    /// Number of undo operations needed to reach the `state_index`-th stored undo snapshot
    /// (`0` = oldest). `None` when the index does not identify a stored state.
    fn history_past_undo_steps(state_index: usize, undo_len: usize) -> Option<usize> {
        (state_index < undo_len).then_some(undo_len - state_index)
    }

    /// Number of redo operations needed to reach the `future_offset`-th future state counted from
    /// the nearest one (`0` = the next redo). `None` when no such future state exists.
    fn history_future_redo_steps(future_offset: usize, redo_len: usize) -> Option<usize> {
        (future_offset < redo_len).then_some(future_offset + 1)
    }

    /// Jump to an earlier undo snapshot by repeatedly applying the normal undo path, so view state,
    /// selection cleanup, preflight invalidation and the redo stack stay consistent with Ctrl+Z.
    pub fn restore_history_past(&mut self, state_index: usize) {
        let Some(steps) = Self::history_past_undo_steps(state_index, self.undo_stack.len()) else {
            return;
        };
        for _ in 0..steps {
            self.undo();
        }
        self.notify("History: restored an earlier state");
    }

    /// Jump to a future redo state counted from the nearest one by applying the normal redo path.
    pub fn restore_history_future(&mut self, future_offset: usize) {
        let Some(steps) = Self::history_future_redo_steps(future_offset, self.redo_stack.len())
        else {
            return;
        };
        for _ in 0..steps {
            self.redo();
        }
        self.notify("History: restored a newer state");
    }

    pub fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            // Safety guard: ensure undo never corrupts or leaves the document with 0 pages
            if prev.pages.is_empty() {
                return;
            }
            // Keep the user's current page/master/guide/unit view; undo restores
            // content only (the snapshot's view fields may be stale).
            let view = capture_view_state(&self.doc);
            self.redo_stack.push(self.doc.clone());
            self.doc = prev;
            apply_view_state(&mut self.doc, view);
            self.invalidate_dirty_cache();
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(self.doc.active_page_idx);
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = None;
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.text_edit_undo_pending = None;
            self.text_edit_preferred_frame = None;
            self.text_edit_seed_fresh = false;
            self.clear_transient_modes();
            // Ensure selected_id exists in restored document
            if let Some(id) = self.selected_id {
                let elements = if self.doc.editing_master_page {
                    &self.doc.master_page.elements
                } else if let Some(pg) = self.doc.pages.get(self.doc.active_page_idx) {
                    &pg.elements
                } else {
                    &self.doc.master_page.elements
                };
                if !elements.contains_key(&id) {
                    self.selected_id = None;
                }
                self.selected_ids.retain(|eid| elements.contains_key(eid));
            } else {
                self.selected_ids.clear();
            }
            if let Ok(mut failed) = self.failed_image_loads.lock() {
                failed.clear();
            }
            self.print_preview_tex = None;
            self.eyedropper_page_buffer = None;
            self.preflight_issues = PreflightEngine::audit(&self.doc);
            self.notify("Undo (Ctrl+Z)");
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            if next.pages.is_empty() {
                return;
            }
            let view = capture_view_state(&self.doc);
            self.undo_stack.push(self.doc.clone());
            self.doc = next;
            apply_view_state(&mut self.doc, view);
            self.invalidate_dirty_cache();
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(self.doc.active_page_idx);
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = None;
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.text_edit_undo_pending = None;
            self.text_edit_preferred_frame = None;
            self.text_edit_seed_fresh = false;
            self.clear_transient_modes();
            if let Some(id) = self.selected_id {
                let elements = if self.doc.editing_master_page {
                    &self.doc.master_page.elements
                } else if let Some(pg) = self.doc.pages.get(self.doc.active_page_idx) {
                    &pg.elements
                } else {
                    &self.doc.master_page.elements
                };
                if !elements.contains_key(&id) {
                    self.selected_id = None;
                }
                self.selected_ids.retain(|eid| elements.contains_key(eid));
            } else {
                self.selected_ids.clear();
            }
            if let Ok(mut failed) = self.failed_image_loads.lock() {
                failed.clear();
            }
            self.print_preview_tex = None;
            self.eyedropper_page_buffer = None;
            self.preflight_issues = PreflightEngine::audit(&self.doc);
            self.notify("Redo (Ctrl+Y)");
        }
    }

    pub fn set_selected_text_align(&mut self, align: HorizontalAlign) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                if let ElementPayload::TextFrame { style, .. } = &mut elem.payload {
                    style.align = align;
                }
            }
            self.editing_text_id = None;
            self.notify(format!("Text Align: {:?}", align));
        }
    }

    pub fn set_selected_text_valign(&mut self, valign: VerticalAlign) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                if let ElementPayload::TextFrame { vertical_align, .. } = &mut elem.payload {
                    *vertical_align = valign;
                }
            }
            self.editing_text_id = None;
            self.notify(format!("Vertical Align: {:?}", valign));
        }
    }

    pub fn set_selected_text_columns(&mut self, cols: usize) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                if let ElementPayload::TextFrame { columns, .. } = &mut elem.payload {
                    *columns = cols;
                }
            }
            self.editing_text_id = None;
            self.notify(format!("Columns: {}", cols));
        }
    }

    pub fn palette(&self) -> StudioPalette {
        if self.dark_mode {
            PALETTE_DARK
        } else {
            PALETTE_LIGHT
        }
    }

    /// True when the Facing Pages view is logically shown: the toggle is on, the master page is
    /// not being edited (the master page has no facing page) and the document has at least one
    /// page. When this is false the canvas, fit and click handling behave exactly as before.
    pub fn facing_pages_visible(&self) -> bool {
        facing_view_active(
            self.show_facing_pages,
            self.doc.editing_master_page,
            self.doc.pages.len(),
        )
    }

    /// Document-space spread layout for the active page when Facing Pages is visible, else `None`.
    pub fn facing_layout(&self) -> Option<FacingSpreadLayout> {
        self.facing_pages_visible().then(|| {
            facing_spread_layout(
                self.doc.active_page_idx,
                self.doc.pages.len(),
                self.doc.format.dimensions_pt(),
            )
        })
    }

    /// Turns the session-only Facing Pages view on or off and schedules a fit on the next canvas
    /// frame, so turning it on fits the spread and turning it off fits the active page again.
    /// The flag is UI/session state only and is never written to the document or .oxpub.
    pub fn set_facing_pages_view(&mut self, show: bool) {
        if self.show_facing_pages == show {
            return;
        }
        self.show_facing_pages = show;
        self.first_frame_fit = true;
        let message = if show {
            if self.doc.editing_master_page {
                "Facing Pages On (hidden while editing the master page)"
            } else {
                "Facing Pages On — Fit Spread"
            }
        } else {
            "Facing Pages Off — Fit Page"
        };
        self.notify(message);
    }

    /// Activates the current facing page because it was clicked in the Facing Pages view. Uses the
    /// existing page-activation semantics (`select_page_with_modifiers`, which clears element
    /// selection, inline text/table editors, guides, marquee and drag state and selects the page
    /// in the Pages deck), then compensates the pan so the clicked page stays on its screen
    /// position and the old active page becomes the facing page without a visual jump. Returns
    /// true when the switch happened.
    pub fn activate_facing_neighbor(&mut self, neighbor: FacingNeighbor) -> bool {
        let Some(layout) = self.facing_layout() else {
            return false;
        };
        if layout.neighbor != Some(neighbor) || neighbor.page_idx >= self.doc.pages.len() {
            return false;
        }
        let new_pan = facing_switch_pan(self.viewport.pan, self.viewport.zoom, layout.facing_rect);
        self.clear_inline_editors();
        self.select_page_with_modifiers(neighbor.page_idx, false, false);
        // A facing-page click is never a creation drag; drop any stray draw state defensively.
        self.active_draw = None;
        self.viewport.pan = new_pan;
        self.scroll_to_page_idx = Some(neighbor.page_idx);
        self.notify(format!(
            "Switched to Page {} (Facing Pages)",
            neighbor.page_idx + 1
        ));
        true
    }

    /// Fit to Window (Ctrl+0). With Facing Pages visible the **spread** is fitted: the active page,
    /// the facing slot and the gap between them are centered together. With the view off (or
    /// hidden in master-page editing) the original single-page fit is used unchanged.
    pub fn fit_page_to_window(&mut self, canvas_rect: egui::Rect) {
        let page_dim = self.doc.format.dimensions_pt();
        let spread_layout = self.facing_layout();
        let content = match spread_layout {
            Some(layout) => layout.spread_rect,
            None => egui::Rect::from_min_size(egui::Pos2::ZERO, page_dim),
        };
        let fit = fit_content_in_canvas(canvas_rect.size(), content);
        self.viewport.zoom = fit.zoom;
        self.viewport.pan = fit.pan;
        let label = if spread_layout.is_some() {
            "Fit Spread"
        } else {
            "Fit Page"
        };
        self.notify(format!("{} ({:.0}%)", label, fit.zoom * 100.0_f32));
    }

    pub fn duplicate_selected(&mut self) {
        let mut src_ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !src_ids.contains(&id) {
                src_ids.push(id);
            }
        }
        if src_ids.is_empty() {
            return;
        }

        // Keep only current-page, visible, unlocked source elements.
        let mut found: Vec<(ElementId, LayoutElement)> = Vec::new();
        let mut skipped_locked = 0usize;
        {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                match self.doc.pages.get(self.doc.active_page_idx) {
                    Some(page) => page,
                    None => return,
                }
            };
            for sid in &src_ids {
                if let Some(elem) = page.elements.get(sid) {
                    if self.element_is_locked_for_edit(elem) {
                        skipped_locked += 1;
                    } else if elem.visible {
                        found.push((*sid, elem.clone()));
                    }
                }
            }
        }
        if found.is_empty() {
            if skipped_locked > 0 {
                self.notify("Cannot duplicate locked object(s); unlock them first");
            }
            return;
        }

        let src_id_list: Vec<ElementId> = found.iter().map(|(id, _)| *id).collect();
        let was_grouped = if src_id_list.len() > 1 {
            // Require every duplicated source to belong to the *same* group.
            let mut gids = src_id_list
                .iter()
                .filter_map(|id| self.doc.element_groups.get(id).copied());
            match gids.next() {
                Some(gid) => gids.all(|g| g == gid),
                None => false,
            }
        } else {
            false
        };
        let new_gid = if was_grouped {
            Some(self.next_group_id())
        } else {
            None
        };
        let duplicate_symbol_id = if was_grouped {
            src_id_list
                .first()
                .and_then(|id| self.doc.element_groups.get(id).copied())
                .and_then(|gid| {
                    let member_count = self
                        .current_page_map()?
                        .keys()
                        .filter(|id| self.doc.element_groups.get(*id) == Some(&gid))
                        .count();
                    (member_count == src_id_list.len())
                        .then(|| self.doc.symbol_groups.get(&gid).copied())
                        .flatten()
                })
        } else {
            None
        };

        self.snapshot_for_undo();
        let new_ids: Vec<ElementId> = (0..found.len()).map(|_| self.allocate_next_id()).collect();
        let old_to_new: std::collections::HashMap<ElementId, ElementId> = src_id_list
            .iter()
            .copied()
            .zip(new_ids.iter().copied())
            .collect();
        let mut prepared = Vec::with_capacity(found.len());
        for ((_, mut dup), new_id) in found.into_iter().zip(new_ids.iter().copied()) {
            dup.id = new_id;
            dup.name = format!("{} (Copy)", dup.name);
            dup.x += 18.0_f32;
            dup.y += 18.0_f32;
            prepared.push(dup);
        }
        crate::connectors::remap_smart_connector_bindings(&mut prepared, &old_to_new);
        let mut created_ids: Vec<ElementId> = Vec::with_capacity(new_ids.len());
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for dup in prepared {
                let new_id = dup.id;
                page.elements.insert(new_id, dup);
                created_ids.push(new_id);
            }
        }

        if !created_ids.is_empty() {
            if let Some(gid) = new_gid {
                for &nid in &created_ids {
                    self.doc.element_groups.insert(nid, gid);
                }
                if let Some(symbol_id) = duplicate_symbol_id {
                    if self.doc.symbols.contains_key(&symbol_id) {
                        self.doc.symbol_groups.insert(gid, symbol_id);
                    }
                }
            }
            self.selected_id = created_ids.last().copied();
            self.selected_ids = created_ids.iter().copied().collect();
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.clear_transient_modes();
            self.print_preview_tex = None;
            self.preflight_issues = PreflightEngine::audit(&self.doc);
            let count = created_ids.len();
            let mut msg = if count == 1 {
                "Duplicated Element".to_string()
            } else {
                format!("Duplicated {} Elements", count)
            };
            if skipped_locked > 0 {
                msg.push_str(&format!(" (skipped {} locked)", skipped_locked));
            }
            self.notify(msg);
        }
    }

    pub fn delete_selected(&mut self) {
        let mut candidates: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !candidates.contains(&id) {
                candidates.push(id);
            }
        }
        if candidates.is_empty() {
            return;
        }

        let mut to_delete: Vec<ElementId> = Vec::new();
        let mut skipped_locked = 0usize;
        {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                match self.doc.pages.get(self.doc.active_page_idx) {
                    Some(page) => page,
                    None => return,
                }
            };
            for id in candidates {
                if let Some(elem) = page.elements.get(&id) {
                    if self.element_is_locked_for_edit(elem) {
                        skipped_locked += 1;
                    } else {
                        to_delete.push(id);
                    }
                }
            }
        }
        if to_delete.is_empty() {
            if skipped_locked > 0 {
                self.notify("Cannot delete locked object(s); unlock them first");
            }
            return;
        }

        self.snapshot_for_undo();
        // Remove the frames while keeping any threaded story alive: deleting a continuation
        // reconnects its neighbours, deleting a head promotes the next continuation with the
        // story text/runs/style. The helper works across pages/master (needed for cross-page
        // chains); one snapshot above covers the whole batch.
        let removed =
            crate::text_story::remove_elements_preserving_story(&mut self.doc, &to_delete);
        self.selected_id = None;
        self.selected_ids.clear();
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.print_preview_tex = None;
        self.preflight_issues = PreflightEngine::audit(&self.doc);
        self.optimize_memory();
        let mut msg = if removed == 1 {
            "Deleted Element".to_string()
        } else {
            format!("Deleted {} Elements", removed)
        };
        if skipped_locked > 0 {
            msg.push_str(&format!(" (skipped {} locked)", skipped_locked));
        }
        self.notify(msg);
    }

    pub fn copy_selected(&mut self, ctx: Option<&egui::Context>) {
        self.last_copied_clipboard_seq = None;
        self.clipboard_symbol_id = None;
        self.clipboard_symbol_definition = None;
        let mut src_ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !src_ids.contains(&id) {
                src_ids.push(id);
            }
        }
        if src_ids.is_empty() {
            return;
        }

        if src_ids.len() > 1 {
            let was_grouped = self.is_selection_single_group();
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            let copied: Vec<LayoutElement> = src_ids
                .iter()
                .filter_map(|id| page.elements.get(id).cloned())
                .collect();
            if copied.is_empty() {
                return;
            }
            let mut clipboard_symbol_id = None;
            if was_grouped {
                if let Some(gid) = src_ids
                    .first()
                    .and_then(|id| self.doc.element_groups.get(id).copied())
                {
                    let member_count = page
                        .elements
                        .keys()
                        .filter(|id| self.doc.element_groups.get(*id) == Some(&gid))
                        .count();
                    if member_count == src_ids.len() {
                        clipboard_symbol_id = self.doc.symbol_groups.get(&gid).copied();
                    }
                }
            }
            self.clipboard = copied.last().cloned();
            self.clipboard_multi = copied.clone();
            self.clipboard_multi_grouped = was_grouped;
            self.clipboard_symbol_id = clipboard_symbol_id;
            self.clipboard_symbol_definition =
                clipboard_symbol_id.and_then(|symbol_id| self.doc.symbols.get(&symbol_id).cloned());
            if let Some(c) = ctx {
                if let Ok(json_str) = serde_json::to_string(&copied) {
                    c.output_mut(|o| o.copied_text = json_str);
                }
            }
            let count = copied.len();
            self.notify(if was_grouped {
                format!("Copied Group ({} elements)", count)
            } else {
                format!("Copied {} elements", count)
            });
            return;
        }

        self.clipboard_multi.clear();
        self.clipboard_multi_grouped = false;
        if let Some(&id) = src_ids.first() {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get(&id) {
                self.clipboard = Some(elem.clone());
                let mut text_to_clipboard = None;

                match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        text_to_clipboard = Some(text.clone());
                        let preview = if text.chars().count() > 20 {
                            format!("{}...", text.chars().take(20).collect::<String>())
                        } else {
                            text.clone()
                        };
                        self.notify(format!("Copied Text ({})", preview));
                    }
                    ElementPayload::Table { rows, cells, .. } => {
                        let mut tsv = String::new();
                        for r in 0..*rows {
                            if let Some(row) = cells.get(r) {
                                tsv.push_str(&row.join("\t"));
                                tsv.push('\n');
                            }
                        }
                        text_to_clipboard = Some(tsv);
                        self.notify("Copied Table (Shareable with Excel / Word)");
                    }
                    ElementPayload::PictureFrame {
                        image_path,
                        color_mode,
                        adjustments,
                        crop,
                        flip_h,
                        flip_v,
                        ..
                    } => {
                        let mut copied_bmp = false;
                        if let Some(ref p) = image_path {
                            #[cfg(target_os = "windows")]
                            {
                                copied_bmp = copy_displayed_image_to_windows_clipboard(
                                    p,
                                    *color_mode,
                                    adjustments,
                                    crop,
                                    *flip_h,
                                    *flip_v,
                                );
                            }
                        }
                        if copied_bmp {
                            #[cfg(target_os = "windows")]
                            {
                                self.last_copied_clipboard_seq = Some(get_windows_clipboard_seq());
                            }
                            if let Some(c) = ctx {
                                c.output_mut(|o| o.copied_text.clear());
                            }
                            self.notify("Copied Image Frame & Bitmap to Clipboard");
                        } else {
                            if let Ok(json_str) = serde_json::to_string(elem) {
                                text_to_clipboard = Some(json_str);
                            }
                            self.notify(format!("Copied '{}'", elem.name));
                        }
                    }
                    _ => {
                        if let Ok(json_str) = serde_json::to_string(elem) {
                            text_to_clipboard = Some(json_str);
                        }
                        self.notify(format!("Copied '{}'", elem.name));
                    }
                }

                if let (Some(c), Some(t)) = (ctx, text_to_clipboard) {
                    c.output_mut(|o| o.copied_text = t);
                }
            }
        }
    }

    pub fn cut_selected(&mut self, ctx: Option<&egui::Context>) {
        self.copy_selected(ctx);
        self.delete_selected();
    }

    /// Ensure a copied symbol instance can keep its association when pasted into another tab.
    fn ensure_clipboard_symbol_available(&mut self) {
        let Some(symbol_id) = self.clipboard_symbol_id else {
            return;
        };
        let Some(definition) = self.clipboard_symbol_definition.clone() else {
            return;
        };
        if let Ok(definition_json) = serde_json::to_string(&definition.elements) {
            if let Some(existing_id) = self.doc.symbols.iter().find_map(|(id, symbol)| {
                let same = serde_json::to_string(&symbol.elements)
                    .map(|json| json == definition_json)
                    .unwrap_or(false);
                same.then_some(*id)
            }) {
                self.clipboard_symbol_id = Some(existing_id);
                return;
            }
        }
        let mut imported = definition;
        let mut target_id = symbol_id;
        if self.doc.symbols.contains_key(&target_id) {
            target_id = self
                .doc
                .symbols
                .keys()
                .copied()
                .max()
                .unwrap_or(0)
                .saturating_add(1)
                .max(1);
            if target_id == u64::MAX {
                return;
            }
            let base: String = format!("{} Imported", imported.name.trim())
                .chars()
                .take(110)
                .collect();
            let mut name = base.clone();
            let mut suffix = 2u32;
            while self.doc.symbols.values().any(|symbol| symbol.name == name) {
                name = format!("{} {}", base, suffix);
                suffix = suffix.saturating_add(1);
            }
            imported.name = name;
        } else if self
            .doc
            .symbols
            .values()
            .any(|symbol| symbol.name == imported.name)
        {
            let base: String = format!("{} Imported", imported.name.trim())
                .chars()
                .take(110)
                .collect();
            let mut name = base.clone();
            let mut suffix = 2u32;
            while self.doc.symbols.values().any(|symbol| symbol.name == name) {
                name = format!("{} {}", base, suffix);
                suffix = suffix.saturating_add(1);
            }
            imported.name = name;
        }
        imported.id = target_id;
        self.doc.symbols.insert(target_id, imported);
        self.clipboard_symbol_id = Some(target_id);
        self.clipboard_symbol_definition = self.doc.symbols.get(&target_id).cloned();
    }

    /// Publish the raw source file behind the selected picture frame (no crop/flip/color transform)
    /// to the OS clipboard. This is the explicit "Copy Source" command; normal Copy publishes the
    /// displayed picture. Source files are never deleted by this action.
    pub fn copy_selected_source(&mut self) -> bool {
        let Some(id) = self.selected_id else {
            self.notify("Select a Picture Frame to copy its source image");
            return false;
        };
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get(&id) else {
            self.notify("Select a Picture Frame to copy its source image");
            return false;
        };
        let ElementPayload::PictureFrame {
            image_path: Some(path),
            ..
        } = &elem.payload
        else {
            self.notify("Selected object has no source image");
            return false;
        };
        if path.trim().is_empty() {
            self.notify("Selected object has no source image");
            return false;
        }
        self.last_copied_clipboard_seq = None;
        #[cfg(target_os = "windows")]
        {
            if copy_image_to_windows_clipboard(path) {
                self.notify("Copied Source Image to Clipboard");
                return true;
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = path;
        }
        self.notify("Failed to copy source image to clipboard");
        false
    }

    pub fn paste_clipboard_content(&mut self, raw_text_opt: Option<String>) {
        self.paste_clipboard_content_at(raw_text_opt, None);
    }

    pub fn paste_clipboard_content_at(
        &mut self,
        raw_text_opt: Option<String>,
        paste_screen: Option<egui::Pos2>,
    ) {
        let has_text = raw_text_opt
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        #[cfg(target_os = "windows")]
        if !has_text && !cfg!(test) {
            let is_own_image_copy = self.last_copied_clipboard_seq
                == Some(get_windows_clipboard_seq())
                && matches!(
                    self.clipboard.as_ref().map(|e| &e.payload),
                    Some(ElementPayload::PictureFrame { .. })
                );
            if !is_own_image_copy
                && self
                    .import_external_clipboard_image_at(paste_screen)
                    .is_some()
            {
                return;
            }
        }
        if !has_text && self.clipboard.is_none() && self.clipboard_multi.is_empty() {
            return;
        }
        if let Some(ref raw) = raw_text_opt {
            let trimmed = raw.trim();
            let path = std::path::Path::new(trimmed);
            if path.exists() && path.is_file() && Self::is_supported_image_path(path) {
                self.import_external_image_path_at(trimmed, paste_screen);
                return;
            }
        }
        // Structured internal single-image paste: preserve all original metadata and place a new
        // frame at the pointer (or viewport center). This deliberately runs before the generic
        // element JSON paste branch, which would otherwise offset it.
        if let Some(raw) = raw_text_opt.as_deref() {
            let trimmed = raw.trim();
            if let Ok(Some(elems)) = self.doc.parse_pasted_elements_json(trimmed) {
                if elems.len() == 1
                    && matches!(elems[0].payload, ElementPayload::PictureFrame { .. })
                {
                    self.paste_picture_element_at(elems[0].clone(), paste_screen);
                    return;
                }
            }
        } else if self.clipboard_multi.is_empty() {
            if let Some(elem) = self.clipboard.clone() {
                if matches!(elem.payload, ElementPayload::PictureFrame { .. }) {
                    self.paste_picture_element_at(elem, paste_screen);
                    return;
                }
            }
        }
        self.snapshot_for_undo();
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();

        if let Some(raw) = raw_text_opt {
            let trimmed = raw.trim();

            // 0. If OS clipboard text matches our internal copied TextFrame or Table, preserve full formatting!
            if let Some(ref clip_elem) = self.clipboard {
                let matches_internal = match &clip_elem.payload {
                    ElementPayload::TextFrame { text, .. } => text == &raw,
                    ElementPayload::Table { rows, cells, .. } => {
                        let mut tsv = String::new();
                        for r in 0..*rows {
                            if let Some(row) = cells.get(r) {
                                tsv.push_str(&row.join("\t"));
                                tsv.push('\n');
                            }
                        }
                        tsv.trim() == trimmed
                    }
                    _ => false,
                };
                if matches_internal {
                    let mut elem = clip_elem.clone();
                    elem.id = new_id;
                    elem.name = format!("{} (Pasted)", elem.name);
                    elem.x += 16.0_f32;
                    elem.y += 16.0_f32;
                    elem.smart_connector = None;
                    let page = if self.doc.editing_master_page {
                        &mut self.doc.master_page
                    } else {
                        &mut self.doc.pages[self.doc.active_page_idx]
                    };
                    page.elements.insert(new_id, elem);
                    self.select_single(Some(new_id));
                    self.preflight_issues = PreflightEngine::audit(&self.doc);
                    self.notify("Pasted Element (Preserved Formatting)");
                    return;
                }
            }

            // 1. Try Oxide element JSON (single LayoutElement or Vec<LayoutElement>
            // from our own clipboard or another document). The model sanitizes
            // and validates every element (finite floats, tables <= 512, crop,
            // columns, layer mapping) before we allocate fresh IDs and insert.
            match self.doc.parse_pasted_elements_json(trimmed) {
                Ok(Some(elems)) if !elems.is_empty() => {
                    let new_gid = if self.clipboard_multi_grouped && elems.len() > 1 {
                        Some(self.next_group_id())
                    } else {
                        None
                    };
                    let mut new_ids = Vec::with_capacity(elems.len());
                    new_ids.push(new_id);
                    for _ in 1..elems.len() {
                        new_ids.push(self.allocate_next_id());
                    }
                    let old_ids: Vec<ElementId> = elems.iter().map(|elem| elem.id).collect();
                    let old_to_new: std::collections::HashMap<ElementId, ElementId> = old_ids
                        .iter()
                        .copied()
                        .zip(new_ids.iter().copied())
                        .collect();
                    let mut prepared = Vec::with_capacity(elems.len());
                    for (mut elem, nid) in elems.into_iter().zip(new_ids.iter().copied()) {
                        elem.id = nid;
                        elem.name = format!("{} (Pasted)", elem.name);
                        elem.x += 16.0_f32;
                        elem.y += 16.0_f32;
                        prepared.push(elem);
                    }
                    crate::connectors::remap_smart_connector_bindings(&mut prepared, &old_to_new);
                    {
                        let page = if self.doc.editing_master_page {
                            &mut self.doc.master_page
                        } else {
                            &mut self.doc.pages[self.doc.active_page_idx]
                        };
                        for elem in prepared {
                            page.elements.insert(elem.id, elem);
                        }
                    }
                    if let Some(gid) = new_gid {
                        self.ensure_clipboard_symbol_available();
                        for &nid in &new_ids {
                            self.doc.element_groups.insert(nid, gid);
                        }
                        if let Some(symbol_id) = self.clipboard_symbol_id {
                            if self.doc.symbols.contains_key(&symbol_id) {
                                self.doc.symbol_groups.insert(gid, symbol_id);
                            }
                        }
                    }
                    if new_ids.len() == 1 {
                        self.select_single(Some(new_id));
                        self.preflight_issues = PreflightEngine::audit(&self.doc);
                        self.notify("Pasted Element");
                    } else {
                        self.selected_id = new_ids.last().copied();
                        self.selected_ids = new_ids.iter().copied().collect();
                        self.preflight_issues = PreflightEngine::audit(&self.doc);
                        self.notify(format!("Pasted {} Elements", new_ids.len()));
                    }
                    return;
                }
                Ok(_) => {
                    // Not pasteable element JSON: fall through to TSV / plain text.
                }
                Err(err) => {
                    self.notify(format!("Cannot paste element: {}", err));
                    return;
                }
            }

            // 2. Try Tab-Separated Table data (from Excel, Word, Google Sheets, web tables)
            if raw.contains('\t') && raw.contains('\n') {
                let lines: Vec<&str> = raw.lines().filter(|l| !l.is_empty()).collect();
                if !lines.is_empty() {
                    let mut cells = Vec::new();
                    let mut max_cols = 1;
                    for l in &lines {
                        let row: Vec<String> =
                            l.split('\t').map(|s| s.trim().to_string()).collect();
                        max_cols = max_cols.max(row.len());
                        cells.push(row);
                    }
                    let num_rows = cells.len();
                    if num_rows > 512 || max_cols > 512 {
                        self.notify("Pasted table exceeds the 512 × 512 cell limit");
                        return;
                    }
                    for r in &mut cells {
                        while r.len() < max_cols {
                            r.push(String::new());
                        }
                    }
                    let col_w = 80.0_f32;
                    let row_h = 24.0_f32;
                    let total_w = (col_w * max_cols as f32).min(page_dim.x - 40.0);
                    let total_h = (row_h * num_rows as f32).min(page_dim.y - 40.0);
                    let actual_cw = total_w / max_cols as f32;
                    let actual_rh = total_h / num_rows as f32;

                    let elem = LayoutElement {
                        id: new_id,
                        name: format!("Pasted Table #{}", new_id),
                        x: (page_dim.x - total_w).max(20.0) * 0.5,
                        y: (page_dim.y - total_h).max(20.0) * 0.5,
                        width: total_w,
                        height: total_h,
                        rotation_deg: 0.0,
                        opacity: 1.0,
                        locked: false,
                        visible: true,
                        layer_id: self.doc.active_layer_id,
                        text_wrap: Default::default(),
                        payload: ElementPayload::Table {
                            rows: num_rows,
                            cols: max_cols,
                            cells,
                            col_widths: vec![actual_cw; max_cols],
                            row_heights: vec![actual_rh; num_rows],
                            auto_row_heights: false,
                            header_rows: 0,
                            cell_padding_pt: 4.0,
                            border_color: [180, 200, 225, 255],
                            border_width: 1.0,
                            header_fill: Some([225, 235, 250, 255]),
                            alt_row_fill: Some([248, 250, 254, 255]),
                            merged_cells: Vec::new(),
                            cell_formats: Vec::new(),
                        },
                        smart_connector: None,

                        vector_path: None,
                    };
                    let page = if self.doc.editing_master_page {
                        &mut self.doc.master_page
                    } else {
                        &mut self.doc.pages[self.doc.active_page_idx]
                    };
                    page.elements.insert(new_id, elem);
                    self.select_single(Some(new_id));
                    self.preflight_issues = PreflightEngine::audit(&self.doc);
                    self.notify(format!(
                        "Pasted Table ({} × {}) from External App",
                        num_rows, max_cols
                    ));
                    return;
                }
            }

            // 4. Plain text from external app
            if !trimmed.is_empty() {
                let w = 280.0_f32;
                let est_lines = (raw.len() / 35).max(raw.lines().count()).max(1);
                let h = (est_lines as f32 * 20.0_f32).clamp(40.0_f32, 400.0_f32);
                let elem = LayoutElement {
                    id: new_id,
                    name: format!("Pasted Text #{}", new_id),
                    x: (page_dim.x - w) * 0.5,
                    y: (page_dim.y - h) * 0.5,
                    width: w,
                    height: h,
                    rotation_deg: 0.0,
                    opacity: 1.0,
                    locked: false,
                    visible: true,
                    layer_id: self.doc.active_layer_id,
                    text_wrap: Default::default(),
                    payload: ElementPayload::TextFrame {
                        text: raw,
                        style: TextStyle::default(),
                        columns: 1,
                        column_gutter_pt: 0.0,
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
                };
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                page.elements.insert(new_id, elem);
                self.select_single(Some(new_id));
                self.preflight_issues = PreflightEngine::audit(&self.doc);
                self.notify("Pasted Text from External App");
                return;
            }
        }

        // 5a. Fallback: paste internal multi-element / group clipboard
        if !self.clipboard_multi.is_empty() {
            let elems = self.clipboard_multi.clone();
            let new_gid = if self.clipboard_multi_grouped && elems.len() > 1 {
                Some(self.next_group_id())
            } else {
                None
            };
            let mut new_ids = Vec::with_capacity(elems.len());
            new_ids.push(new_id);
            for _ in 1..elems.len() {
                new_ids.push(self.allocate_next_id());
            }
            {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                for (mut elem, nid) in elems.into_iter().zip(new_ids.iter().copied()) {
                    elem.id = nid;
                    elem.name = format!("{} (Pasted)", elem.name);
                    elem.x += 16.0_f32;
                    elem.y += 16.0_f32;
                    page.elements.insert(nid, elem);
                }
            }
            if let Some(gid) = new_gid {
                self.ensure_clipboard_symbol_available();
                for &nid in &new_ids {
                    self.doc.element_groups.insert(nid, gid);
                }
                if let Some(symbol_id) = self.clipboard_symbol_id {
                    if self.doc.symbols.contains_key(&symbol_id) {
                        self.doc.symbol_groups.insert(gid, symbol_id);
                    }
                }
            }
            self.selected_id = new_ids.last().copied();
            self.selected_ids = new_ids.iter().copied().collect();
            self.preflight_issues = PreflightEngine::audit(&self.doc);
            self.notify(format!("Pasted {} Elements", new_ids.len()));
            return;
        }

        // 5. Fallback: paste internal clipboard
        if let Some(mut elem) = self.clipboard.clone() {
            elem.id = new_id;
            elem.name = format!("{} (Pasted)", elem.name);
            elem.x += 16.0_f32;
            elem.y += 16.0_f32;
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            page.elements.insert(new_id, elem);
            self.select_single(Some(new_id));
            self.preflight_issues = PreflightEngine::audit(&self.doc);
            self.notify("Pasted Element");
        }
    }

    pub fn paste_clipboard(&mut self) {
        self.paste_clipboard_content(None);
    }

    pub fn bring_to_front(&mut self) {
        let mut target_ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !target_ids.contains(&id) {
                target_ids.push(id);
            }
        }
        if target_ids.is_empty() {
            return;
        }
        target_ids.sort_unstable();

        let old_page_ids: Vec<ElementId> = self
            .current_page_map()
            .map(|page| page.keys().copied().collect())
            .unwrap_or_default();
        if old_page_ids.is_empty() {
            return;
        }
        let target_ids: Vec<ElementId> = target_ids
            .into_iter()
            .filter(|id| old_page_ids.contains(id))
            .collect();
        if target_ids.is_empty() {
            return;
        }

        let primary_old = self.selected_id;
        let mut old_selected: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = primary_old {
            if !old_selected.contains(&id) {
                old_selected.push(id);
            }
        }

        // Desired stacking order: unselected elements in original BTreeMap
        // order first, then the selected elements (sorted) on top.
        let target_set: HashSet<ElementId> = target_ids.iter().copied().collect();
        let mut desired: Vec<ElementId> = old_page_ids
            .iter()
            .copied()
            .filter(|id| !target_set.contains(id))
            .collect();
        desired.extend(target_ids.iter().copied());

        self.snapshot_for_undo();
        let remap = self.reassign_page_element_ids(&desired);
        if remap.is_empty() {
            return;
        }

        self.selected_ids.clear();
        for old_id in &old_selected {
            if let Some(&new_id) = remap.get(old_id) {
                self.selected_ids.insert(new_id);
            }
        }
        self.selected_id = primary_old
            .and_then(|p| remap.get(&p).copied())
            .or_else(|| {
                target_ids
                    .iter()
                    .rev()
                    .find_map(|id| remap.get(id).copied())
            })
            .or_else(|| self.selected_ids.iter().next().copied());
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.preflight_dirty = true;
        self.notify(if target_ids.len() == 1 {
            "Brought to Front".to_string()
        } else {
            format!("Brought {} Elements to Front", target_ids.len())
        });
    }

    pub fn send_to_back(&mut self) {
        let mut target_ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !target_ids.contains(&id) {
                target_ids.push(id);
            }
        }
        if target_ids.is_empty() {
            return;
        }
        target_ids.sort_unstable();

        let old_page_ids: Vec<ElementId> = self
            .current_page_map()
            .map(|page| page.keys().copied().collect())
            .unwrap_or_default();
        if old_page_ids.is_empty() {
            return;
        }
        let target_ids: Vec<ElementId> = target_ids
            .into_iter()
            .filter(|id| old_page_ids.contains(id))
            .collect();
        if target_ids.is_empty() {
            return;
        }

        let primary_old = self.selected_id;
        let mut old_selected: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = primary_old {
            if !old_selected.contains(&id) {
                old_selected.push(id);
            }
        }

        // Every element on the page gets a fresh globally unique ID. Selected
        // elements come first in BTreeMap order (bottom of the z-order), then
        // the remaining elements in their original order. This never reuses
        // low IDs from another page or the master page.
        self.snapshot_for_undo();
        let remap = self.reassign_page_element_ids(&target_ids);
        if remap.is_empty() {
            return;
        }

        self.selected_ids.clear();
        for old_id in &old_selected {
            if let Some(&new_id) = remap.get(old_id) {
                self.selected_ids.insert(new_id);
            }
        }
        self.selected_id = primary_old
            .and_then(|p| remap.get(&p).copied())
            .or_else(|| self.selected_ids.iter().next().copied());
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.preflight_dirty = true;
        self.notify(if target_ids.len() == 1 {
            "Sent to Back".to_string()
        } else {
            format!("Sent {} Elements to Back", target_ids.len())
        });
    }

    pub fn bring_forward(&mut self) {
        self.move_selected_z_order(true);
    }

    pub fn send_backward(&mut self) {
        self.move_selected_z_order(false);
    }

    fn move_selected_z_order(&mut self, forward: bool) {
        let mut target_ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !target_ids.contains(&id) {
                target_ids.push(id);
            }
        }
        if target_ids.is_empty() {
            return;
        }
        target_ids.sort_unstable();

        let old_page_ids: Vec<ElementId> = self
            .current_page_map()
            .map(|page| page.keys().copied().collect())
            .unwrap_or_default();
        if old_page_ids.len() < 2 {
            return;
        }
        let target_ids: Vec<ElementId> = target_ids
            .into_iter()
            .filter(|id| old_page_ids.contains(id))
            .collect();
        if target_ids.is_empty() {
            return;
        }

        let selected_set: HashSet<ElementId> = target_ids.iter().copied().collect();
        let desired = step_z_order(&old_page_ids, &selected_set, forward);
        if desired == old_page_ids {
            self.notify(if forward {
                "Already at the Front"
            } else {
                "Already at the Back"
            });
            return;
        }

        let primary_old = self.selected_id;
        let mut old_selected: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = primary_old {
            if !old_selected.contains(&id) {
                old_selected.push(id);
            }
        }

        self.snapshot_for_undo();
        let remap = self.reassign_page_element_ids(&desired);
        if remap.is_empty() {
            return;
        }
        self.selected_ids.clear();
        for old_id in &old_selected {
            if let Some(&new_id) = remap.get(old_id) {
                self.selected_ids.insert(new_id);
            }
        }
        self.selected_id = primary_old
            .and_then(|p| remap.get(&p).copied())
            .or_else(|| {
                target_ids
                    .iter()
                    .rev()
                    .find_map(|id| remap.get(id).copied())
            })
            .or_else(|| self.selected_ids.iter().next().copied());
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.preflight_dirty = true;
        self.notify(if forward {
            if target_ids.len() == 1 {
                "Brought Forward".to_string()
            } else {
                format!("Brought {} Elements Forward", target_ids.len())
            }
        } else if target_ids.len() == 1 {
            "Sent Backward".to_string()
        } else {
            format!("Sent {} Elements Backward", target_ids.len())
        });
    }

    pub fn insert_page_number_box(&mut self, align: egui::Align2) {
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        let m = self.doc.margins;
        let w = 80.0_f32;
        let h = 24.0_f32;
        let (x, y) = match align {
            egui::Align2::LEFT_TOP => (m.inside_left, m.top),
            egui::Align2::CENTER_TOP => ((page_dim.x - w) * 0.5_f32, m.top),
            egui::Align2::RIGHT_TOP => (page_dim.x - m.outside_right - w, m.top),
            egui::Align2::LEFT_BOTTOM => (m.inside_left, page_dim.y - m.bottom - h),
            egui::Align2::CENTER_BOTTOM => ((page_dim.x - w) * 0.5_f32, page_dim.y - m.bottom - h),
            egui::Align2::RIGHT_BOTTOM => {
                (page_dim.x - m.outside_right - w, page_dim.y - m.bottom - h)
            }
            _ => ((page_dim.x - w) * 0.5_f32, page_dim.y - m.bottom - h),
        };
        let elem = LayoutElement {
            id: new_id,
            name: format!("Page Number #{}", new_id),
            x,
            y,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "{#page}".to_string(),
                style: TextStyle {
                    font_family: "Segoe UI".to_string(),
                    font_size: 11.0_f32,
                    align: match align {
                        egui::Align2::LEFT_TOP | egui::Align2::LEFT_BOTTOM => HorizontalAlign::Left,
                        egui::Align2::RIGHT_TOP | egui::Align2::RIGHT_BOTTOM => {
                            HorizontalAlign::Right
                        }
                        _ => HorizontalAlign::Center,
                    },
                    color: [60, 70, 85, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Center,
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
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.notify("Inserted Page Number Box ({#page})");
    }

    pub fn insert_serial_decal_box(&mut self) {
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        let w = 180.0_f32;
        let h = 48.0_f32;
        let elem = LayoutElement {
            id: new_id,
            name: format!("Serial Decal Box #{}", new_id),
            x: (page_dim.x - w) * 0.5_f32,
            y: (page_dim.y - h) * 0.5_f32,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "{#serial}".to_string(),
                style: TextStyle {
                    font_family: "Consolas".to_string(),
                    font_size: 32.0_f32,
                    bold: true,
                    align: HorizontalAlign::Center,
                    color: [180, 20, 20, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Center,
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
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.notify("Inserted Serial Number Decal ({#serial})");
    }

    /// Insert an artistic-text heading that grows/shrinks with its content (no wrapping), in the
    /// same single-click editing flow as Heading/Body Text. Auto-size is applied by the canvas
    /// pass on the next frame, so the frame settles to the text's natural size.
    pub fn insert_artistic_text(&mut self) {
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        let w = 240.0_f32;
        let h = 44.0_f32;
        let elem = LayoutElement {
            id: new_id,
            name: format!("Artistic Text #{}", new_id),
            x: (page_dim.x - w) * 0.5_f32,
            y: page_dim.y * 0.25_f32,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "Artistic Text".to_string(),
                style: TextStyle {
                    font_family: "Segoe UI".to_string(),
                    font_size: 28.0_f32,
                    bold: true,
                    align: HorizontalAlign::Left,
                    color: [20, 25, 35, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Top,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: true,
                auto_size: crate::model::TextAutoSize::FitBoth,
                first_line_indent_pt: 0.0,
                text_path: None,
            },
            smart_connector: None,

            vector_path: None,
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.active_tool = ToolKind::Pointer;
        self.editing_text_id = Some(new_id);
        self.just_started_text_edit = true;
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = None;
        self.text_edit_preferred_frame = None;
        self.text_edit_seed_fresh = true;
        self.notify("Added Artistic Text — type to resize automatically (Esc to finish)");
    }

    pub fn insert_heading(&mut self) {
        let existing = self
            .doc
            .text_styles
            .iter()
            .find(|style| style.name.eq_ignore_ascii_case("Heading 1"))
            .map(|style| (style.id, style.style.clone()));
        let (existing_id, heading_style) = match existing {
            Some((id, style)) => (Some(id), style),
            None => (
                None,
                TextStyle {
                    font_family: "Segoe UI".to_string(),
                    font_size: 32.0_f32,
                    bold: true,
                    align: HorizontalAlign::Center,
                    color: [20, 25, 35, 255],
                    ..Default::default()
                },
            ),
        };
        self.snapshot_for_undo();
        let heading_style_id = existing_id.or_else(|| {
            let id = self.doc.upsert_text_style("Heading 1", &heading_style);
            (id != 0).then_some(id)
        });
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        let w = 400.0_f32;
        let h = 50.0_f32;
        let elem = LayoutElement {
            id: new_id,
            name: format!("Heading #{}", new_id),
            x: (page_dim.x - w) * 0.5_f32,
            y: page_dim.y * 0.25_f32,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: String::new(),
                style: heading_style,
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Center,
                is_overset: false,
                paragraph_style_id: heading_style_id,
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
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.active_tool = ToolKind::Pointer;
        self.editing_text_id = Some(new_id);
        self.just_started_text_edit = true;
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = None;
        self.text_edit_preferred_frame = None;
        self.text_edit_seed_fresh = true;
        self.notify("Added Heading");
    }

    pub fn insert_curved_text(&mut self) {
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        let size = 240.0_f32;
        let elem = LayoutElement {
            id: new_id,
            name: format!("Curved Text #{}", new_id),
            x: (page_dim.x - size) * 0.5_f32,
            y: (page_dim.y - size) * 0.5_f32,
            width: size,
            height: size,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: "CURVED TEXT".to_string(),
                style: TextStyle {
                    font_family: "Segoe UI".to_string(),
                    font_size: 36.0_f32,
                    bold: true,
                    align: HorizontalAlign::Center,
                    color: [24, 32, 48, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Center,
                is_overset: false,
                paragraph_style_id: None,
                runs: Vec::new(),
                hyphenate: false,
                flow_prev: None,
                flow_next: None,
                artistic: false,
                auto_size: crate::model::TextAutoSize::Fixed,
                first_line_indent_pt: 0.0,
                text_path: Some(crate::model::TextPathSettings::default()),
            },
            smart_connector: None,

            vector_path: None,
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.active_tool = ToolKind::Pointer;
        self.clear_inline_editors();
        self.print_preview_tex = None;
        self.notify("Added Curved Text — edit it in the Properties inspector");
    }

    pub fn insert_body_text(&mut self) {
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        let w = 320.0_f32;
        let h = 72.0_f32;
        let elem = LayoutElement {
            id: new_id,
            name: format!("Body Text #{}", new_id),
            x: (page_dim.x - w) * 0.5_f32,
            y: page_dim.y * 0.44_f32,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: String::new(),
                style: TextStyle {
                    font_family: "Segoe UI".to_string(),
                    font_size: 13.0_f32,
                    bold: false,
                    align: HorizontalAlign::Left,
                    color: [40, 45, 55, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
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
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.active_tool = ToolKind::Pointer;
        self.editing_text_id = Some(new_id);
        self.just_started_text_edit = true;
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = None;
        self.text_edit_preferred_frame = None;
        self.text_edit_seed_fresh = true;
        self.notify("Added Body Text");
    }

    /// Change the selected text frame to UPPERCASE, lowercase, or Title Case.
    pub fn change_selected_text_case(&mut self, mode: crate::text_case::TextCaseMode) -> bool {
        let Some(id) = self.selected_id else {
            self.notify("Select a text frame first");
            return false;
        };
        let Some(page) = self.current_page_map() else {
            return false;
        };
        let Some(elem) = page.get(&id) else {
            return false;
        };
        if elem.locked {
            self.notify("Unlock the text frame before changing case");
            return false;
        }
        let ElementPayload::TextFrame {
            text, flow_prev, ..
        } = &elem.payload
        else {
            self.notify("Select a text frame to change case");
            return false;
        };
        if flow_prev.is_some() {
            self.notify("Select the first frame of a threaded story to change case");
            return false;
        }
        if text.is_empty() {
            self.notify("The text frame is empty");
            return false;
        }
        if text.contains("{#") {
            self.notify("Text case conversion is not available for token-containing text");
            return false;
        }
        let old_text = text.clone();
        let new_text = crate::text_case::convert(&old_text, mode);
        if new_text == old_text {
            self.notify("Text is already in the requested case");
            return false;
        }
        self.snapshot_for_undo();
        let page = &mut self.doc.pages[self.doc.active_page_idx];
        let Some(body) = page.elements.get_mut(&id) else {
            return false;
        };
        let ElementPayload::TextFrame { text, runs, .. } = &mut body.payload else {
            return false;
        };
        adjust_text_runs_for_edit(runs, &old_text, &new_text);
        *text = new_text;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Changed text case");
        true
    }

    /// Convert the first character of a standalone text frame into a drop-cap frame
    /// with a square wrap obstacle, removing it from the body text.
    pub fn apply_drop_cap_to_selection(&mut self) -> bool {
        if self.doc.editing_master_page {
            self.notify("Apply Drop Cap on a document page, not the master page");
            return false;
        }
        let Some(id) = self.selected_id else {
            self.notify("Select a standalone text frame first");
            return false;
        };
        let Some(page) = self.current_page_map() else {
            return false;
        };
        let Some(elem) = page.get(&id) else {
            return false;
        };
        if elem.locked {
            self.notify("Unlock the text frame before applying a Drop Cap");
            return false;
        }
        let ElementPayload::TextFrame {
            text,
            style,
            flow_prev,
            flow_next,
            artistic,
            padding_pt,
            ..
        } = &elem.payload
        else {
            self.notify("Select a text frame to apply a Drop Cap");
            return false;
        };
        if flow_prev.is_some() || flow_next.is_some() {
            self.notify("Drop Cap requires a standalone text frame (not a threaded story)");
            return false;
        }
        if *artistic {
            self.notify("Drop Cap is not available for Artistic Text");
            return false;
        }
        let Some(first) = text.chars().next() else {
            self.notify("The text frame is empty");
            return false;
        };
        if first.is_whitespace() {
            self.notify("Remove leading whitespace before applying a Drop Cap");
            return false;
        }
        let first_len = first.len_utf8();
        let old_text = text.clone();
        let new_text = old_text[first_len..].to_string();
        let base_size = style.font_size;
        let line_height = style.line_height_factor;
        let cap_size = (base_size * 3.0_f32).clamp(18.0_f32, 160.0_f32);
        let mut cap_style = style.clone();
        cap_style.font_size = cap_size;
        cap_style.bold = true;
        cap_style.underline = false;
        cap_style.strikethrough = false;
        cap_style.space_before_pt = 0.0_f32;
        cap_style.space_after_pt = 0.0_f32;
        let cap_width = (cap_size * 0.8_f32).max(base_size * 1.4_f32);
        let cap_height = (base_size * line_height * 3.0_f32).max(cap_size * 0.9_f32);
        let body_x = elem.x;
        let body_y = elem.y;
        let cap_x = body_x + padding_pt[3];
        let cap_y = body_y + padding_pt[0];
        let rotation_deg = elem.rotation_deg;
        let layer_id = elem.layer_id;
        self.snapshot_for_undo();
        let cap_id = self.allocate_next_id();
        let page = &mut self.doc.pages[self.doc.active_page_idx];
        if let Some(body) = page.elements.get_mut(&id) {
            if let ElementPayload::TextFrame { text, runs, .. } = &mut body.payload {
                adjust_text_runs_for_edit(runs, &old_text, &new_text);
                *text = new_text;
            }
        }
        let cap = LayoutElement {
            id: cap_id,
            name: format!("Drop Cap {}", cap_id),
            x: cap_x,
            y: cap_y,
            width: cap_width,
            height: cap_height,
            rotation_deg,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id,
            text_wrap: TextWrapSettings {
                mode: TextWrapMode::Square,
                side: TextWrapSide::BothSides,
                top_pt: 0.0_f32,
                bottom_pt: 2.0_f32,
                left_pt: 4.0_f32,
                right_pt: 4.0_f32,
            },
            payload: ElementPayload::TextFrame {
                text: first.to_string(),
                style: cap_style,
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [0.0_f32; 4],
                vertical_align: VerticalAlign::Top,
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
            smart_connector: None,
            vector_path: None,
        };
        page.elements.insert(cap_id, cap);
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Applied Drop Cap and enabled square text wrap");
        true
    }

    // ========================================================================
    // MICROSOFT PUBLISHER ALIGNMENT & DISTRIBUTION SUITE
    // ========================================================================

    // ========================================================================
    // MICROSOFT PUBLISHER PAGE NAVIGATION & MANAGEMENT SUITE
    // ========================================================================

    pub fn page_add_batch(&mut self, count: usize, position_mode: usize, target_idx: usize) {
        if count == 0 {
            return;
        }
        self.snapshot_for_undo();
        let total = self.doc.pages.len();
        let mut insert_pos = match position_mode {
            1 => target_idx.min(total),       // Before target
            2 => total,                       // At End
            _ => (target_idx + 1).min(total), // After target (default)
        };

        for _i in 0..count {
            let next_id = self.allocate_page_id();
            let label = format!("Page {}", insert_pos + 1);
            self.doc
                .pages
                .insert(insert_pos, DocumentPage::new(next_id, label));
            insert_pos += 1;
        }
        self.doc.normalize_sections();

        self.doc.active_page_idx = (insert_pos - 1).min(self.doc.pages.len().saturating_sub(1));
        self.selected_page_indices.clear();
        self.selected_page_indices.insert(self.doc.active_page_idx);
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = Some(self.doc.active_page_idx);
        self.doc.editing_master_page = false;
        self.select_single(None);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.notify(format!(
            "Added {} new pages (total: {})",
            count,
            self.doc.pages.len()
        ));
    }

    pub fn page_duplicate_batch(&mut self, count: usize, position_mode: usize, source_idx: usize) {
        if count == 0 || source_idx >= self.doc.pages.len() {
            return;
        }
        self.snapshot_for_undo();
        let src_page = self.doc.pages[source_idx].clone();
        let total = self.doc.pages.len();
        let mut insert_pos = match position_mode {
            1 => source_idx.min(total),       // Before source
            2 => total,                       // At End
            _ => (source_idx + 1).min(total), // After source (default)
        };

        for _ in 0..count {
            let next_id = self.allocate_page_id();
            let mut dup = src_page.clone();
            dup.id = next_id;
            dup.label = format!("Page {}", insert_pos + 1);
            let mut new_elements = std::collections::BTreeMap::new();
            let mut group_remap: std::collections::HashMap<u64, u64> =
                std::collections::HashMap::new();
            let mut element_remap: std::collections::HashMap<ElementId, ElementId> =
                std::collections::HashMap::new();
            for (old_id, mut elem) in dup.elements {
                let new_id = self.allocate_next_id();
                elem.id = new_id;
                element_remap.insert(old_id, new_id);
                if let Some(&old_gid) = self.doc.element_groups.get(&old_id) {
                    let new_gid = *group_remap
                        .entry(old_gid)
                        .or_insert_with(|| self.next_group_id());
                    if let Some(&symbol_id) = self.doc.symbol_groups.get(&old_gid) {
                        self.doc.symbol_groups.insert(new_gid, symbol_id);
                    }
                    self.doc.element_groups.insert(new_id, new_gid);
                }
                new_elements.insert(new_id, elem);
            }
            let mut elements: Vec<LayoutElement> = new_elements.into_values().collect();
            crate::connectors::remap_smart_connector_bindings(&mut elements, &element_remap);
            dup.elements = elements.into_iter().map(|elem| (elem.id, elem)).collect();
            self.doc.pages.insert(insert_pos, dup);
            insert_pos += 1;
        }
        self.doc.normalize_sections();

        self.doc.active_page_idx = (insert_pos - 1).min(self.doc.pages.len().saturating_sub(1));
        self.selected_page_indices.clear();
        self.selected_page_indices.insert(self.doc.active_page_idx);
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = Some(self.doc.active_page_idx);
        self.doc.editing_master_page = false;
        self.select_single(None);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.notify(format!(
            "Created {} duplicate(s) of Page {}",
            count,
            source_idx + 1
        ));
    }

    pub fn page_add_blank(&mut self, after_idx: Option<usize>) {
        self.snapshot_for_undo();
        let next_id = self.allocate_page_id();
        let insert_pos = match after_idx {
            Some(idx) => (idx + 1).min(self.doc.pages.len()),
            None => self.doc.pages.len(),
        };
        self.doc.pages.insert(
            insert_pos,
            DocumentPage::new(next_id, format!("Page {}", insert_pos + 1)),
        );
        self.doc.normalize_sections();
        self.doc.active_page_idx = insert_pos;
        self.selected_page_indices.clear();
        self.selected_page_indices.insert(self.doc.active_page_idx);
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = Some(self.doc.active_page_idx);
        self.doc.editing_master_page = false;
        self.select_single(None);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.notify(format!("Added Page {}", insert_pos + 1));
    }

    pub fn page_duplicate(&mut self, p_idx: usize) {
        if p_idx < self.doc.pages.len() {
            self.snapshot_for_undo();
            let cur = self.doc.pages[p_idx].clone();
            let next_id = self.allocate_page_id();
            let mut dup = cur;
            dup.id = next_id;
            dup.label = format!("Page {}", p_idx + 2);
            // Re-key elements to ensure unique IDs and clone group memberships
            let mut new_elements = std::collections::BTreeMap::new();
            let mut group_remap: std::collections::HashMap<u64, u64> =
                std::collections::HashMap::new();
            let mut element_remap: std::collections::HashMap<ElementId, ElementId> =
                std::collections::HashMap::new();
            for (old_id, mut elem) in dup.elements {
                let new_id = self.allocate_next_id();
                elem.id = new_id;
                element_remap.insert(old_id, new_id);
                if let Some(&old_gid) = self.doc.element_groups.get(&old_id) {
                    let new_gid = *group_remap
                        .entry(old_gid)
                        .or_insert_with(|| self.next_group_id());
                    if let Some(&symbol_id) = self.doc.symbol_groups.get(&old_gid) {
                        self.doc.symbol_groups.insert(new_gid, symbol_id);
                    }
                    self.doc.element_groups.insert(new_id, new_gid);
                }
                new_elements.insert(new_id, elem);
            }
            let mut elements: Vec<LayoutElement> = new_elements.into_values().collect();
            crate::connectors::remap_smart_connector_bindings(&mut elements, &element_remap);
            dup.elements = elements.into_iter().map(|elem| (elem.id, elem)).collect();
            let insert_pos = p_idx + 1;
            self.doc.pages.insert(insert_pos, dup);
            self.doc.normalize_sections();
            self.doc.active_page_idx = insert_pos;
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(self.doc.active_page_idx);
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = Some(self.doc.active_page_idx);
            self.doc.editing_master_page = false;
            self.select_single(None);
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.clear_transient_modes();
            self.notify(format!(
                "Duplicated Page {} to Page {}",
                p_idx + 1,
                insert_pos + 1
            ));
        }
    }

    pub fn select_page_with_modifiers(&mut self, p_idx: usize, ctrl: bool, shift: bool) {
        let total = self.doc.pages.len();
        if p_idx >= total {
            return;
        }
        self.selected_page_indices.retain(|&i| i < total);

        if shift {
            let anchor = if self.selected_page_indices.is_empty() {
                self.doc.active_page_idx.min(total - 1)
            } else {
                self.page_selection_anchor
                    .filter(|&a| a < total)
                    .unwrap_or_else(|| self.doc.active_page_idx.min(total - 1))
            };
            if !ctrl {
                self.selected_page_indices.clear();
            }
            let (lo, hi) = if anchor <= p_idx {
                (anchor, p_idx)
            } else {
                (p_idx, anchor)
            };
            for i in lo..=hi {
                self.selected_page_indices.insert(i);
            }
            self.page_selection_anchor = Some(anchor);
            self.doc.active_page_idx = p_idx;
        } else if ctrl {
            if self.selected_page_indices.is_empty() && self.doc.active_page_idx < total {
                self.selected_page_indices.insert(self.doc.active_page_idx);
            }
            if self.selected_page_indices.contains(&p_idx) {
                if self.selected_page_indices.len() > 1 {
                    self.selected_page_indices.remove(&p_idx);
                    if self.doc.active_page_idx == p_idx {
                        if let Some(&fb) = self.selected_page_indices.iter().next_back() {
                            self.doc.active_page_idx = fb;
                        }
                    }
                }
            } else {
                self.selected_page_indices.insert(p_idx);
                self.doc.active_page_idx = p_idx;
            }
            self.page_selection_anchor = Some(p_idx);
        } else {
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(p_idx);
            self.page_selection_anchor = Some(p_idx);
            self.doc.active_page_idx = p_idx;
        }

        self.eyedropper_page_buffer = None;
        self.doc.editing_master_page = false;
        self.select_single(None);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();

        let n = self.selected_page_indices.len();
        if n > 1 {
            self.notify(format!("Selected {} pages (Right-click to delete)", n));
        } else {
            self.notify(format!("Switched to Page {}", self.doc.active_page_idx + 1));
        }
    }

    pub fn page_delete(&mut self, p_idx: usize) {
        if self.doc.pages.len() > 1 && p_idx < self.doc.pages.len() {
            let old_active_idx = self.doc.active_page_idx.min(self.doc.pages.len() - 1);
            let old_active_id = self.doc.pages.get(old_active_idx).map(|p| p.id);
            self.snapshot_for_undo();
            // Deleting a page removes its frames; reconnect/promote the remaining frames of any
            // threaded story (possibly on other pages) before the page itself disappears.
            let page_element_ids: Vec<ElementId> = self
                .doc
                .pages
                .get(p_idx)
                .map(|page| page.elements.keys().copied().collect())
                .unwrap_or_default();
            let _ = crate::text_story::remove_elements_preserving_story(
                &mut self.doc,
                &page_element_ids,
            );
            if let Some(removed_page_id) = self.doc.pages.get(p_idx).map(|page| page.id) {
                self.doc
                    .prepare_sections_for_page_removal(&[removed_page_id]);
            }
            let removed = self.doc.pages.remove(p_idx);
            let removed_id = removed.id;
            self.doc.normalize_sections();
            for eid in removed.elements.keys() {
                self.doc.element_groups.remove(eid);
            }
            // Keep viewing the same page when an earlier page was removed; when
            // the viewed page itself was deleted, show the page now at its
            // index (or the previous page if it was last).
            let new_len = self.doc.pages.len();
            let fallback = if p_idx < old_active_idx {
                old_active_idx.saturating_sub(1)
            } else {
                old_active_idx
            }
            .min(new_len.saturating_sub(1));
            let new_active = if old_active_id == Some(removed_id) {
                p_idx.min(new_len.saturating_sub(1))
            } else if let Some(id) = old_active_id {
                self.doc
                    .pages
                    .iter()
                    .position(|p| p.id == id)
                    .unwrap_or(fallback)
            } else {
                fallback
            };
            self.doc.active_page_idx = new_active.min(new_len.saturating_sub(1));
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(self.doc.active_page_idx);
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = Some(self.doc.active_page_idx);
            self.select_single(None);
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.print_preview_tex = None;
            self.eyedropper_page_buffer = None;
            self.clear_transient_modes();
            self.optimize_memory();
            self.notify(format!("Deleted Page {}", p_idx + 1));
        } else if self.doc.pages.len() <= 1 {
            self.notify("Cannot delete the only page in document");
        }
    }

    pub fn page_delete_multiple(&mut self, indices: &[usize]) {
        let total = self.doc.pages.len();
        if total <= 1 {
            self.notify("Cannot delete the only page in document");
            return;
        }
        let mut to_remove: Vec<usize> = indices.iter().copied().filter(|&i| i < total).collect();
        to_remove.sort_unstable();
        to_remove.dedup();
        if to_remove.is_empty() {
            return;
        }
        let mut kept_one = false;
        if to_remove.len() >= total {
            to_remove.remove(0);
            kept_one = true;
        }
        if to_remove.is_empty() {
            self.notify("Cannot delete the only page in document");
            return;
        }
        let old_active_idx = self.doc.active_page_idx.min(total - 1);
        let removed_below_active = to_remove.iter().filter(|&&i| i < old_active_idx).count();
        self.snapshot_for_undo();
        let removed_count = to_remove.len();
        let removed_page_ids: Vec<u64> = to_remove
            .iter()
            .filter_map(|&p_idx| self.doc.pages.get(p_idx))
            .map(|page| page.id)
            .collect();
        // Reconnect/promote surviving story frames before removing the pages (see page_delete).
        let page_element_ids: Vec<ElementId> = to_remove
            .iter()
            .filter_map(|&p_idx| self.doc.pages.get(p_idx))
            .flat_map(|page| page.elements.keys().copied())
            .collect();
        let _ =
            crate::text_story::remove_elements_preserving_story(&mut self.doc, &page_element_ids);
        // Let sections transfer their start to the next surviving page of their range before
        // the pages (and the old order) disappear.
        self.doc
            .prepare_sections_for_page_removal(&removed_page_ids);
        for &p_idx in to_remove.iter().rev() {
            let removed = self.doc.pages.remove(p_idx);
            for eid in removed.elements.keys() {
                self.doc.element_groups.remove(eid);
            }
        }
        self.doc.normalize_sections();
        // The page at the old active slot (after earlier removals) becomes
        // active; if the active page itself was removed this is the following
        // page (or the previous one when the active page was last).
        self.doc.active_page_idx = old_active_idx
            .saturating_sub(removed_below_active)
            .min(self.doc.pages.len().saturating_sub(1));
        self.selected_page_indices.clear();
        self.selected_page_indices.insert(self.doc.active_page_idx);
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = Some(self.doc.active_page_idx);
        self.select_single(None);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.print_preview_tex = None;
        self.eyedropper_page_buffer = None;
        self.clear_transient_modes();
        self.optimize_memory();
        if kept_one {
            self.notify(format!(
                "Deleted {} page(s) (kept 1 remaining page)",
                removed_count
            ));
        } else {
            self.notify(format!("Deleted {} selected page(s)", removed_count));
        }
    }

    pub fn page_move_up(&mut self, p_idx: usize) {
        if p_idx > 0 && p_idx < self.doc.pages.len() {
            self.snapshot_for_undo();
            self.doc.pages.swap(p_idx, p_idx - 1);
            self.doc.normalize_sections();
            self.doc.active_page_idx = p_idx - 1;
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(self.doc.active_page_idx);
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = Some(self.doc.active_page_idx);
            self.select_single(None);
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.print_preview_tex = None;
            self.clear_transient_modes();
            self.notify(format!("Moved Page to Position {}", p_idx));
        }
    }

    pub fn page_move_down(&mut self, p_idx: usize) {
        if p_idx + 1 < self.doc.pages.len() {
            self.snapshot_for_undo();
            self.doc.pages.swap(p_idx, p_idx + 1);
            self.doc.normalize_sections();
            self.doc.active_page_idx = p_idx + 1;
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(self.doc.active_page_idx);
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = Some(self.doc.active_page_idx);
            self.select_single(None);
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.print_preview_tex = None;
            self.clear_transient_modes();
            self.notify(format!("Moved Page to Position {}", p_idx + 2));
        }
    }

    pub fn page_rename(&mut self, p_idx: usize, new_label: String) {
        if p_idx < self.doc.pages.len() && !new_label.trim().is_empty() {
            self.snapshot_for_undo();
            self.doc.pages[p_idx].label = new_label.trim().to_string();
            self.notify(format!("Renamed Page {}", p_idx + 1));
        }
    }

    /// Reorder one page (drag/drop or menu). Snapshot first, keep the active
    /// page identity (by page ID), reset page/element selection and scroll to
    /// the active page. `source_page_idx` is clamped to the new page count.
    pub fn page_reorder(&mut self, from_idx: usize, to_idx: usize) {
        let len = self.doc.pages.len();
        if len == 0 || from_idx >= len || to_idx >= len {
            self.notify("Invalid page reorder target");
            return;
        }
        if from_idx == to_idx {
            return;
        }
        self.snapshot_for_undo();
        if let Some(active) = reorder_page_preserving_active(&mut self.doc, from_idx, to_idx) {
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(active);
            self.page_selection_anchor = Some(active);
            self.scroll_to_page_idx = Some(active);
            self.select_single(None);
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.print_preview_tex = None;
            self.print_preview_sheet_idx = 0;
            self.print_setup_settings.source_page_idx = self
                .print_setup_settings
                .source_page_idx
                .min(self.doc.pages.len().saturating_sub(1));
            self.clear_transient_modes();
            self.invalidate_dirty_cache();
            self.preflight_dirty = true;
            self.notify(format!(
                "Reordered Page {} to Position {}",
                from_idx + 1,
                to_idx + 1
            ));
        }
    }

    /// Open the page-rename modal for a page, prefilled with its current label.
    pub fn open_page_rename_dialog(&mut self, p_idx: usize) {
        if p_idx < self.doc.pages.len() {
            self.page_rename_idx = p_idx;
            self.page_rename_buffer = self.doc.pages[p_idx].label.clone();
            self.show_page_rename_dialog = true;
        }
    }

    /// Commit the page-rename modal. Empty labels are rejected and leave the
    /// dialog open; success closes the dialog and pushes an undo snapshot via
    /// `page_rename`.
    pub fn confirm_page_rename_dialog(&mut self) -> bool {
        if self.page_rename_idx >= self.doc.pages.len() {
            self.show_page_rename_dialog = false;
            return false;
        }
        let label = self.page_rename_buffer.trim().to_string();
        if label.is_empty() {
            self.notify("Page name cannot be empty");
            return false;
        }
        self.page_rename(self.page_rename_idx, label);
        self.show_page_rename_dialog = false;
        true
    }

    pub fn cancel_page_rename_dialog(&mut self) {
        self.show_page_rename_dialog = false;
    }

    // ========================================================================
    // MEMORY & CACHE OPTIMIZER (SCRIBUS / GIMP / LIBREOFFICE ARCHITECTURE)
    // ========================================================================

    pub fn optimize_memory(&mut self) {
        // 1. Collect all image keys currently referenced across all pages & master page
        let mut referenced_keys: std::collections::HashSet<ImageCacheKey> =
            std::collections::HashSet::new();
        for page in &self.doc.pages {
            for elem in page.elements.values() {
                if let ElementPayload::PictureFrame {
                    image_path: Some(ref p),
                    color_mode,
                    adjustments,
                    ..
                } = elem.payload
                {
                    referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
                }
            }
        }
        for elem in self.doc.master_page.elements.values() {
            if let ElementPayload::PictureFrame {
                image_path: Some(ref p),
                color_mode,
                adjustments,
                ..
            } = elem.payload
            {
                referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
            }
        }
        for (ti, tab) in self.tabs.iter().enumerate() {
            if ti == self.active_tab_idx {
                continue;
            }
            for page in &tab.doc.pages {
                for elem in page.elements.values() {
                    if let ElementPayload::PictureFrame {
                        image_path: Some(ref p),
                        color_mode,
                        adjustments,
                        ..
                    } = elem.payload
                    {
                        referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
                    }
                }
            }
            for elem in tab.doc.master_page.elements.values() {
                if let ElementPayload::PictureFrame {
                    image_path: Some(ref p),
                    color_mode,
                    adjustments,
                    ..
                } = elem.payload
                {
                    referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
                }
            }
        }
        {
            let mut collect_doc = |d: &PublisherDocument| {
                for page in &d.pages {
                    for elem in page.elements.values() {
                        if let ElementPayload::PictureFrame {
                            image_path: Some(ref p),
                            color_mode,
                            adjustments,
                            ..
                        } = elem.payload
                        {
                            referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
                        }
                    }
                }
                for elem in d.master_page.elements.values() {
                    if let ElementPayload::PictureFrame {
                        image_path: Some(ref p),
                        color_mode,
                        adjustments,
                        ..
                    } = elem.payload
                    {
                        referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
                    }
                }
            };
            for snap in &self.undo_stack {
                collect_doc(snap);
            }
            for snap in &self.redo_stack {
                collect_doc(snap);
            }
            for (ti, tab) in self.tabs.iter().enumerate() {
                if ti == self.active_tab_idx {
                    continue;
                }
                for snap in &tab.undo_stack {
                    collect_doc(snap);
                }
                for snap in &tab.redo_stack {
                    collect_doc(snap);
                }
            }
        }
        if let Some(ref elem) = self.clipboard {
            if let ElementPayload::PictureFrame {
                image_path: Some(ref p),
                color_mode,
                adjustments,
                ..
            } = elem.payload
            {
                referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
            }
        }
        for elem in &self.clipboard_multi {
            if let ElementPayload::PictureFrame {
                image_path: Some(ref p),
                color_mode,
                adjustments,
                ..
            } = elem.payload
            {
                referenced_keys.insert(image_cache_key(p, color_mode, &adjustments));
            }
        }

        // 2. Evict any texture handle not present in the document
        let before_count = self.image_texture_cache.len();
        self.image_texture_cache
            .retain(|k, _| referenced_keys.contains(k));
        let freed_textures = before_count.saturating_sub(self.image_texture_cache.len());
        let active_page_ids: std::collections::HashSet<u64> =
            self.doc.pages.iter().map(|p| p.id).collect();
        self.page_thumbnail_cache
            .retain(|pid, _| active_page_ids.contains(pid));

        // 3. Bound the undo stack to 40 deep states (consistent with snapshot_for_undo)
        let before_undo = self.undo_stack.len();
        if self.undo_stack.len() > 40 {
            let drain_count = self.undo_stack.len() - 40;
            self.undo_stack.drain(0..drain_count);
        }
        let freed_undo = before_undo.saturating_sub(self.undo_stack.len());

        // 4. Retain failure entries only for still-referenced assets to prevent re-queue loops
        if let Ok(mut failed) = self.failed_image_loads.lock() {
            failed.retain(|k| referenced_keys.contains(k));
        }

        if freed_textures > 0 || freed_undo > 0 {
            self.notify(format!(
                "Memory Optimized: Freed {} stale GPU textures, pruned {} undo states",
                freed_textures, freed_undo
            ));
        }
    }

    pub fn is_selection_single_group(&self) -> bool {
        if self.selected_ids.len() < 2 {
            return false;
        }
        let mut iter = self.selected_ids.iter();
        let Some(first) = iter.next() else {
            return false;
        };
        let Some(&gid) = self.doc.element_groups.get(first) else {
            return false;
        };
        iter.all(|id| self.doc.element_groups.get(id) == Some(&gid))
    }

    pub fn selection_has_any_group(&self) -> bool {
        if let Some(id) = self.selected_id {
            if self.doc.element_groups.contains_key(&id) {
                return true;
            }
        }
        self.selected_ids
            .iter()
            .any(|id| self.doc.element_groups.contains_key(id))
    }

    fn active_selected_unlocked_ids(&self) -> Vec<ElementId> {
        let mut ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let Some(page) = self.current_page_map() else {
            return Vec::new();
        };
        ids.into_iter()
            .filter(|id| {
                page.get(id)
                    .map(|e| self.element_is_selectable(e))
                    .unwrap_or(false)
            })
            .collect()
    }

    fn selected_bounds(&self, ids: &[ElementId]) -> Option<egui::Rect> {
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        };
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for id in ids {
            if let Some(e) = page.elements.get(id) {
                min_x = min_x.min(e.x);
                min_y = min_y.min(e.y);
                max_x = max_x.max(e.x + e.width);
                max_y = max_y.max(e.y + e.height);
            }
        }
        if min_x.is_finite() {
            Some(egui::Rect::from_min_max(
                egui::pos2(min_x, min_y),
                egui::pos2(max_x, max_y),
            ))
        } else {
            None
        }
    }

    pub fn align_selected_left(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        let Some(bounds) = self.selected_bounds(&ids) else {
            return;
        };
        self.snapshot_for_undo();
        let align_to_each_other = self.align_mode == AlignTargetMode::RelativeToObjects
            && ids.len() > 1
            && !self.is_selection_single_group();
        if align_to_each_other {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.x = bounds.min.x;
                }
            }
            self.notify("Aligned Selected Objects Left");
            return;
        }
        let target_x = match self.align_mode {
            AlignTargetMode::RelativeToMargins => self.doc.margins.inside_left,
            AlignTargetMode::RelativeToObjects => {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                let other_min_x = page
                    .elements
                    .iter()
                    .filter(|(&eid, _)| !ids.contains(&eid))
                    .map(|(_, e)| e.x)
                    .fold(f32::INFINITY, f32::min);
                if other_min_x.is_finite() {
                    other_min_x
                } else {
                    self.doc.margins.inside_left
                }
            }
        };
        let dx = target_x - bounds.min.x;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for id in &ids {
            if let Some(elem) = page.elements.get_mut(id) {
                elem.x += dx;
            }
        }
        let mode_str = if self.align_mode == AlignTargetMode::RelativeToMargins {
            "To Margin"
        } else {
            "To Objects"
        };
        self.notify(format!("Aligned Left ({})", mode_str));
    }

    pub fn align_selected_h_center(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        let Some(bounds) = self.selected_bounds(&ids) else {
            return;
        };
        self.snapshot_for_undo();
        let align_to_each_other = self.align_mode == AlignTargetMode::RelativeToObjects
            && ids.len() > 1
            && !self.is_selection_single_group();
        if align_to_each_other {
            let cx = bounds.center().x;
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.x = cx - elem.width * 0.5_f32;
                }
            }
            self.notify("Aligned Selected Objects Center H");
            return;
        }
        let page_w = self.doc.format.dimensions_pt().x;
        let target_center_x = match self.align_mode {
            AlignTargetMode::RelativeToMargins => {
                let m = self.doc.margins;
                (m.inside_left + (page_w - m.outside_right)) * 0.5_f32
            }
            AlignTargetMode::RelativeToObjects => {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                let mut sum_center = 0.0_f32;
                let mut count = 0;
                for (&eid, e) in &page.elements {
                    if !ids.contains(&eid) {
                        sum_center += e.x + e.width * 0.5_f32;
                        count += 1;
                    }
                }
                if count > 0 {
                    sum_center / count as f32
                } else {
                    page_w * 0.5_f32
                }
            }
        };
        let dx = target_center_x - bounds.center().x;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for id in &ids {
            if let Some(elem) = page.elements.get_mut(id) {
                elem.x += dx;
            }
        }
        let mode_str = if self.align_mode == AlignTargetMode::RelativeToMargins {
            "To Margin"
        } else {
            "To Objects"
        };
        self.notify(format!("Aligned Center Horizontal ({})", mode_str));
    }

    pub fn align_selected_right(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        let Some(bounds) = self.selected_bounds(&ids) else {
            return;
        };
        self.snapshot_for_undo();
        let align_to_each_other = self.align_mode == AlignTargetMode::RelativeToObjects
            && ids.len() > 1
            && !self.is_selection_single_group();
        if align_to_each_other {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.x = bounds.max.x - elem.width;
                }
            }
            self.notify("Aligned Selected Objects Right");
            return;
        }
        let page_w = self.doc.format.dimensions_pt().x;
        let target_right = match self.align_mode {
            AlignTargetMode::RelativeToMargins => page_w - self.doc.margins.outside_right,
            AlignTargetMode::RelativeToObjects => {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                let other_max_right = page
                    .elements
                    .iter()
                    .filter(|(&eid, _)| !ids.contains(&eid))
                    .map(|(_, e)| e.x + e.width)
                    .fold(f32::NEG_INFINITY, f32::max);
                if other_max_right.is_finite() {
                    other_max_right
                } else {
                    page_w - self.doc.margins.outside_right
                }
            }
        };
        let dx = target_right - bounds.max.x;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for id in &ids {
            if let Some(elem) = page.elements.get_mut(id) {
                elem.x += dx;
            }
        }
        let mode_str = if self.align_mode == AlignTargetMode::RelativeToMargins {
            "To Margin"
        } else {
            "To Objects"
        };
        self.notify(format!("Aligned Right ({})", mode_str));
    }

    pub fn align_selected_top(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        let Some(bounds) = self.selected_bounds(&ids) else {
            return;
        };
        self.snapshot_for_undo();
        let align_to_each_other = self.align_mode == AlignTargetMode::RelativeToObjects
            && ids.len() > 1
            && !self.is_selection_single_group();
        if align_to_each_other {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.y = bounds.min.y;
                }
            }
            self.notify("Aligned Selected Objects Top");
            return;
        }
        let target_y = match self.align_mode {
            AlignTargetMode::RelativeToMargins => self.doc.margins.top,
            AlignTargetMode::RelativeToObjects => {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                let other_min_y = page
                    .elements
                    .iter()
                    .filter(|(&eid, _)| !ids.contains(&eid))
                    .map(|(_, e)| e.y)
                    .fold(f32::INFINITY, f32::min);
                if other_min_y.is_finite() {
                    other_min_y
                } else {
                    self.doc.margins.top
                }
            }
        };
        let dy = target_y - bounds.min.y;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for id in &ids {
            if let Some(elem) = page.elements.get_mut(id) {
                elem.y += dy;
            }
        }
        let mode_str = if self.align_mode == AlignTargetMode::RelativeToMargins {
            "To Margin"
        } else {
            "To Objects"
        };
        self.notify(format!("Aligned Top ({})", mode_str));
    }

    pub fn align_selected_v_center(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        let Some(bounds) = self.selected_bounds(&ids) else {
            return;
        };
        self.snapshot_for_undo();
        let align_to_each_other = self.align_mode == AlignTargetMode::RelativeToObjects
            && ids.len() > 1
            && !self.is_selection_single_group();
        if align_to_each_other {
            let cy = bounds.center().y;
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.y = cy - elem.height * 0.5_f32;
                }
            }
            self.notify("Aligned Selected Objects Middle");
            return;
        }
        let page_h = self.doc.format.dimensions_pt().y;
        let target_middle_y = match self.align_mode {
            AlignTargetMode::RelativeToMargins => {
                let m = self.doc.margins;
                (m.top + (page_h - m.bottom)) * 0.5_f32
            }
            AlignTargetMode::RelativeToObjects => {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                let mut sum_center = 0.0_f32;
                let mut count = 0;
                for (&eid, e) in &page.elements {
                    if !ids.contains(&eid) {
                        sum_center += e.y + e.height * 0.5_f32;
                        count += 1;
                    }
                }
                if count > 0 {
                    sum_center / count as f32
                } else {
                    page_h * 0.5_f32
                }
            }
        };
        let dy = target_middle_y - bounds.center().y;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for id in &ids {
            if let Some(elem) = page.elements.get_mut(id) {
                elem.y += dy;
            }
        }
        let mode_str = if self.align_mode == AlignTargetMode::RelativeToMargins {
            "To Margin"
        } else {
            "To Objects"
        };
        self.notify(format!("Aligned Middle ({})", mode_str));
    }

    pub fn align_selected_bottom(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        let Some(bounds) = self.selected_bounds(&ids) else {
            return;
        };
        self.snapshot_for_undo();
        let align_to_each_other = self.align_mode == AlignTargetMode::RelativeToObjects
            && ids.len() > 1
            && !self.is_selection_single_group();
        if align_to_each_other {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.y = bounds.max.y - elem.height;
                }
            }
            self.notify("Aligned Selected Objects Bottom");
            return;
        }
        let page_h = self.doc.format.dimensions_pt().y;
        let target_bottom = match self.align_mode {
            AlignTargetMode::RelativeToMargins => page_h - self.doc.margins.bottom,
            AlignTargetMode::RelativeToObjects => {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                let other_max_bottom = page
                    .elements
                    .iter()
                    .filter(|(&eid, _)| !ids.contains(&eid))
                    .map(|(_, e)| e.y + e.height)
                    .fold(f32::NEG_INFINITY, f32::max);
                if other_max_bottom.is_finite() {
                    other_max_bottom
                } else {
                    page_h - self.doc.margins.bottom
                }
            }
        };
        let dy = target_bottom - bounds.max.y;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for id in &ids {
            if let Some(elem) = page.elements.get_mut(id) {
                elem.y += dy;
            }
        }
        let mode_str = if self.align_mode == AlignTargetMode::RelativeToMargins {
            "To Margin"
        } else {
            "To Objects"
        };
        self.notify(format!("Aligned Bottom ({})", mode_str));
    }

    pub fn distribute_elements_horizontal(&mut self) {
        // Distribute only the currently selected unlocked/visible elements,
        // never every element on the page.
        let selected = self.active_selected_unlocked_ids();
        let mut ids: Vec<(ElementId, f32)> = {
            let Some(page) = self.current_page_map() else {
                return;
            };
            selected
                .iter()
                .filter_map(|id| page.get(id).map(|e| (*id, e.x)))
                .collect()
        };
        if ids.len() >= 3 {
            self.snapshot_for_undo();
            ids.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            let first_x = ids[0].1;
            let last_x = ids[ids.len() - 1].1;
            let step = (last_x - first_x) / (ids.len() - 1) as f32;
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for (i, (id, _)) in ids.iter().enumerate() {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.x = first_x + i as f32 * step;
                }
            }
            self.print_preview_tex = None;
            self.notify("Distributed Objects Horizontally");
        } else {
            self.notify("Select 3+ unlocked visible objects to distribute horizontally");
        }
    }

    pub fn distribute_elements_vertical(&mut self) {
        let selected = self.active_selected_unlocked_ids();
        let mut ids: Vec<(ElementId, f32)> = {
            let Some(page) = self.current_page_map() else {
                return;
            };
            selected
                .iter()
                .filter_map(|id| page.get(id).map(|e| (*id, e.y)))
                .collect()
        };
        if ids.len() >= 3 {
            self.snapshot_for_undo();
            ids.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            let first_y = ids[0].1;
            let last_y = ids[ids.len() - 1].1;
            let step = (last_y - first_y) / (ids.len() - 1) as f32;
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for (i, (id, _)) in ids.iter().enumerate() {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.y = first_y + i as f32 * step;
                }
            }
            self.print_preview_tex = None;
            self.notify("Distributed Objects Vertically");
        } else {
            self.notify("Select 3+ unlocked visible objects to distribute vertically");
        }
    }

    // ========================================================================
    // NATIVE PDF EXPORT & PRINT ENGINE
    // ========================================================================

    pub fn save_project(&mut self) {
        // Never mutate `doc.print_setup` (or the tab title/path) before the
        // write succeeds: Save As may be cancelled and the write may fail.
        if let Some(path) = self.current_project_path.clone() {
            let _ = self.write_project_to_file(&path);
        } else {
            self.save_project_as();
        }
    }

    pub fn save_project_as(&mut self) {
        let def_name = if self.doc.title.ends_with(".oxpub") {
            self.doc.title.clone()
        } else {
            format!("{}.oxpub", self.doc.title)
        };
        if let Some(path) = save_project_file_dialog(&def_name) {
            let fname = std::path::Path::new(&path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&def_name)
                .to_string();
            // Commit path/title/baseline only after the atomic write succeeds.
            if self.write_document_with_title(&path, Some(&fname)) {
                self.current_project_path = Some(path);
            }
        }
    }

    /// Build the document that should be serialized: content plus the live
    /// print settings (which are not synced into `doc` until a save) and an
    /// optional new title (for Save As).
    fn build_save_document(&self, title_override: Option<&str>) -> PublisherDocument {
        let mut doc = self.doc.clone();
        doc.print_setup = Some(self.print_setup_settings.clone());
        if let Some(title) = title_override {
            doc.title = title.to_string();
        }
        doc
    }

    /// Validate, serialize and atomically write the project. Updates the live
    /// document's `print_setup`/title, the dirty baseline and Recent Files only
    /// after the write (and rename) succeeded.
    pub(crate) fn write_document_with_title(
        &mut self,
        path: &str,
        title_override: Option<&str>,
    ) -> bool {
        if self.studio_settings.refresh_generated_before_save {
            let _ = self.refresh_generated_content_before_save();
        }
        let mut doc_for_write = self.build_save_document(title_override);
        // Default mode embeds images in the compressed project; link mode collects app-data
        // working copies and keeps ordinary external paths as links.
        let embed_images = self.studio_settings.copy_external_images_to_project;
        let created_assets = if embed_images {
            Vec::new()
        } else {
            let asset_roots = crate::asset_manager::managed_appdata_image_roots();
            match crate::asset_manager::collect_managed_appdata_images_into_project(
                &mut doc_for_write,
                std::path::Path::new(path),
                &asset_roots,
            ) {
                Ok(created) => created,
                Err(err) => {
                    self.notify(format!("Save Failed: {}", err));
                    return false;
                }
            }
        };
        let cleanup_created_assets = |created: &[std::path::PathBuf]| {
            for created_path in created {
                let _ = std::fs::remove_file(created_path);
            }
        };
        if let Err(err) = doc_for_write.validate_for_save() {
            cleanup_created_assets(&created_assets);
            self.notify(format!("Save Failed: {}", err));
            return false;
        }
        let project_bytes = match crate::project_file::encode_project_bytes(
            &doc_for_write,
            embed_images,
            &crate::project_file::embedded_assets_root(),
        ) {
            Ok(bytes) => bytes,
            Err(err) => {
                cleanup_created_assets(&created_assets);
                self.notify(format!("Save Failed: {}", err));
                return false;
            }
        };
        if let Err(err) = atomic_write_file(path, &project_bytes) {
            cleanup_created_assets(&created_assets);
            self.notify(format!("Save Failed: {}", err));
            return false;
        }
        // Commit in-memory state only after the destination holds the new file.
        // Re-open the just-written bytes so embedded images are cached and live paths no longer
        // depend on the original source files for the next save. `doc_for_write` includes the
        // validated title/print setup, and any link-mode app-data collection is already applied.
        self.doc = crate::project_file::decode_project_bytes(
            &project_bytes,
            std::path::Path::new(path),
            &crate::project_file::embedded_assets_root(),
        )
        .unwrap_or(doc_for_write);
        self.last_saved_state_json = self.doc.content_json(&self.print_setup_settings);
        self.invalidate_dirty_cache();
        self.studio_settings.push_recent(path);
        // Once every open tab is clean there is no recovery work left; remove
        // stale autosave session/legacy files so the next launch offers
        // nothing misleading. Never delete recovery data while the mandatory
        // startup recovery prompt is still open.
        if !self.show_recovery_prompt && !self.has_any_unsaved_changes() {
            self.clear_autosave();
        }
        let fname = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project.oxpub")
            .to_string();
        self.notify(format!("Saved Project: {}", fname));
        true
    }

    pub fn select_single(&mut self, id: Option<ElementId>) {
        let mut new_selected_id: Option<ElementId> = None;
        let mut new_selected_ids: std::collections::BTreeSet<ElementId> =
            std::collections::BTreeSet::new();
        if let Some(eid) = id {
            let page_has_eid = self
                .current_page_map()
                .map(|page| page.contains_key(&eid))
                .unwrap_or(false);
            if page_has_eid {
                new_selected_id = Some(eid);
                // Group expansion is restricted to existing, visible,
                // unlocked members on the current page so cross-page IDs,
                // stale IDs, locked members and hidden layers are not pulled
                // into the selection.
                if let Some(&gid) = self.doc.element_groups.get(&eid) {
                    new_selected_ids.extend(self.group_member_ids_current_page(gid));
                }
                new_selected_ids.insert(eid);
            }
        }
        self.selected_id = new_selected_id;
        self.selected_ids = new_selected_ids;
        // A table cell range only belongs to the table that is still selected.
        if self
            .table_cell_selection
            .map(|s| Some(s.table_id) != self.selected_id)
            .unwrap_or(false)
        {
            self.table_cell_selection = None;
            self.table_selection_dragging = false;
        }
        if self
            .text_edit_selection
            .map(|s| Some(s.element_id) != self.selected_id)
            .unwrap_or(false)
            || (self.editing_text_id.is_some() && self.editing_text_id != self.selected_id)
        {
            self.text_edit_selection = None;
            self.text_edit_frame_id = None;
            self.text_edit_caret = None;
        }
    }

    /// Select exactly one element even when it belongs to a group, without expanding the group.
    /// Used by the Affinity-style "select inside group" gestures (Ctrl+click, or a plain click
    /// when Auto-select objects inside groups is enabled). Dragging the member still expands the
    /// group in the canvas, so this changes what the Inspector edits, not group integrity.
    pub fn select_leaf_single(&mut self, id: Option<ElementId>) {
        let mut new_selected_id: Option<ElementId> = None;
        let mut new_selected_ids: std::collections::BTreeSet<ElementId> =
            std::collections::BTreeSet::new();
        if let Some(eid) = id {
            let page_has_eid = self
                .current_page_map()
                .map(|page| page.contains_key(&eid))
                .unwrap_or(false);
            if page_has_eid {
                new_selected_id = Some(eid);
                new_selected_ids.insert(eid);
            }
        }
        self.selected_id = new_selected_id;
        self.selected_ids = new_selected_ids;
        if self
            .table_cell_selection
            .map(|s| Some(s.table_id) != self.selected_id)
            .unwrap_or(false)
        {
            self.table_cell_selection = None;
            self.table_selection_dragging = false;
        }
        if self
            .text_edit_selection
            .map(|s| Some(s.element_id) != self.selected_id)
            .unwrap_or(false)
            || (self.editing_text_id.is_some() && self.editing_text_id != self.selected_id)
        {
            self.text_edit_selection = None;
            self.text_edit_frame_id = None;
            self.text_edit_caret = None;
        }
    }

    pub fn toggle_select_multi(&mut self, eid: ElementId) {
        let selectable = self
            .current_page_map()
            .and_then(|page| page.get(&eid))
            .map(|elem| self.element_is_selectable(elem))
            .unwrap_or(false);
        if !selectable {
            // Removing a stale selected id is still allowed; adding a new
            // element requires it to exist, be visible and be unlocked.
            if self.selected_ids.contains(&eid) {
                self.selected_ids.remove(&eid);
                if self.selected_id == Some(eid) {
                    self.selected_id = self.selected_ids.iter().next().copied();
                }
            }
            return;
        }
        if self.selected_ids.contains(&eid) {
            self.selected_ids.remove(&eid);
            if self.selected_id == Some(eid) {
                self.selected_id = self.selected_ids.iter().next().copied();
            }
            if let Some(cur) = self.selected_id {
                if !self.selected_ids.contains(&cur) {
                    self.selected_id = self.selected_ids.iter().next().copied();
                }
            }
        } else {
            if let Some(cur) = self.selected_id {
                let cur_exists = self
                    .current_page_map()
                    .map(|page| page.contains_key(&cur))
                    .unwrap_or(false);
                if cur_exists {
                    self.selected_ids.insert(cur);
                }
            }
            if let Some(&gid) = self.doc.element_groups.get(&eid) {
                let members = self.group_member_ids_current_page(gid);
                self.selected_ids.extend(members);
            }
            self.selected_ids.insert(eid);
            self.selected_id = Some(eid);
        }
    }

    pub fn group_selected(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        if ids.len() < 2 {
            self.notify("Select 2+ unlocked objects (Shift+Click) to group");
            return;
        }
        self.snapshot_for_undo();
        let new_gid = self.next_group_id();
        let count = ids.len();
        for &id in &ids {
            self.doc.element_groups.insert(id, new_gid);
        }
        self.selected_ids = ids.iter().copied().collect();
        if self
            .selected_id
            .map(|id| !ids.contains(&id))
            .unwrap_or(true)
        {
            self.selected_id = ids.last().copied();
        }
        self.preflight_dirty = true;
        self.notify(format!("Grouped {} objects (Ctrl+G)", count));
    }

    pub fn ungroup_selected(&mut self) {
        let mut target_gids = std::collections::HashSet::new();
        if let Some(id) = self.selected_id {
            if let Some(&g) = self.doc.element_groups.get(&id) {
                target_gids.insert(g);
            }
        }
        for &id in &self.selected_ids {
            if let Some(&g) = self.doc.element_groups.get(&id) {
                target_gids.insert(g);
            }
        }
        if target_gids.is_empty() {
            self.notify("Selected object is not in a group");
            return;
        }
        self.snapshot_for_undo();
        self.doc
            .element_groups
            .retain(|_, g| !target_gids.contains(g));
        self.notify("Ungrouped objects (Ctrl+Shift+G)");
    }

    /// The selected image + top closed shape pair eligible for "Clip Image to Shape", if any.
    pub(crate) fn clip_image_to_shape_candidate(&self) -> Option<(ElementId, ElementId)> {
        let ids = self.active_selected_unlocked_ids();
        if ids.len() != 2 {
            return None;
        }
        let page = self.current_page_map()?;
        let image_id = ids.iter().copied().find(|id| {
            matches!(
                page.get(id).map(|elem| &elem.payload),
                Some(ElementPayload::PictureFrame {
                    image_path: Some(path),
                    ..
                }) if !path.trim().is_empty()
            )
        })?;
        let shape_id = ids.iter().copied().find(|id| {
            *id != image_id
                && matches!(
                    page.get(id).map(|elem| &elem.payload),
                    Some(ElementPayload::Shape { kind, .. }) if !kind.is_line_like()
                )
        })?;
        let image_pos = page.keys().position(|id| *id == image_id)?;
        let shape_pos = page.keys().position(|id| *id == shape_id)?;
        (shape_pos > image_pos).then_some((image_id, shape_id))
    }

    /// Clip the selected picture to the selected shape above it. The clip is baked into a new
    /// transparent PNG so canvas, print previews, and PDF export all use the same mask; undo
    /// restores the original image frame and shape.
    pub fn clip_selected_image_to_shape(&mut self) {
        let Some((image_id, shape_id)) = self.clip_image_to_shape_candidate() else {
            self.notify("Select one picture and one closed shape above it to clip");
            return;
        };
        let (image_elem, shape_elem) = {
            let Some(page) = self.current_page_map() else {
                self.notify("No active page is available for clipping");
                return;
            };
            let (Some(image_elem), Some(shape_elem)) =
                (page.get(&image_id).cloned(), page.get(&shape_id).cloned())
            else {
                self.notify("The selected picture or shape no longer exists");
                return;
            };
            (image_elem, shape_elem)
        };
        let shape_kind = match &shape_elem.payload {
            ElementPayload::Shape { kind, .. } => *kind,
            _ => return,
        };
        let ElementPayload::PictureFrame {
            image_path: Some(source_path),
            crop,
            color_mode,
            adjustments,
            flip_h,
            flip_v,
            ..
        } = &image_elem.payload
        else {
            self.notify("The selected picture has no image source");
            return;
        };
        let Some((image_w, image_h, source_rgba)) = crate::win32_media::displayed_image_rgba(
            source_path,
            *color_mode,
            adjustments,
            crop,
            *flip_h,
            *flip_v,
        ) else {
            self.notify("Could not load the selected picture for clipping");
            return;
        };
        let Some(mask_alpha) = crate::shape_clip::clip_mask_alpha(
            shape_kind,
            [
                shape_elem.x,
                shape_elem.y,
                shape_elem.width,
                shape_elem.height,
            ],
            shape_elem.rotation_deg,
            [
                image_elem.x,
                image_elem.y,
                image_elem.width,
                image_elem.height,
            ],
            image_elem.rotation_deg,
            (image_w, image_h),
        ) else {
            self.notify("The selected shape has no closed area over the picture");
            return;
        };
        let mut masked_rgba = source_rgba;
        for (pixel, coverage) in masked_rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(mask_alpha.iter())
        {
            pixel[3] = ((pixel[3] as u16 * *coverage as u16) / 255_u16) as u8;
        }
        let source_stem = std::path::Path::new(source_path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("image");
        let base_stem = format!("{source_stem}_clip");
        let Some(saved_path) = crate::asset_manager::save_generated_png(
            self.current_project_path
                .as_deref()
                .map(std::path::Path::new),
            &base_stem,
            image_w,
            image_h,
            &masked_rgba,
        )
        .ok() else {
            self.notify("Could not save the clipped image asset");
            return;
        };
        self.snapshot_for_undo();
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page.elements
            } else {
                &mut self.doc.pages[self.doc.active_page_idx].elements
            };
            if let Some(elem) = page.get_mut(&image_id) {
                if let ElementPayload::PictureFrame {
                    image_path,
                    effective_dpi,
                    crop,
                    color_mode,
                    adjustments,
                    flip_h,
                    flip_v,
                    corner_radius,
                    stroke,
                    shadow,
                    ..
                } = &mut elem.payload
                {
                    *image_path = Some(saved_path.to_string_lossy().into_owned());
                    *effective_dpi = calculate_effective_dpi(
                        image_w,
                        image_h,
                        elem.width,
                        elem.height,
                        &ImageCrop::default(),
                    );
                    *crop = ImageCrop::default();
                    *color_mode = ImageColorMode::Original;
                    *adjustments = ImageAdjustments::default();
                    *flip_h = false;
                    *flip_v = false;
                    *corner_radius = 0.0_f32;
                    stroke.width = 0.0_f32;
                    shadow.enabled = false;
                }
            }
            page.remove(&shape_id);
        }
        self.doc.element_groups.remove(&shape_id);
        self.select_single(Some(image_id));
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!("Clipped image to shape '{}'", shape_elem.name));
    }

    pub fn export_page_proof_image(&mut self) {
        let raw_title = self
            .doc
            .title
            .trim_end_matches(".oxpub")
            .trim_end_matches(".pdf");
        let def_name = format!("{}_p{}_proof.png", raw_title, self.doc.active_page_idx + 1);
        if let Some(export_path) = save_image_proof_dialog(&def_name) {
            #[cfg(target_os = "windows")]
            {
                if let Some((w, h, rgb)) = NativePageRasterizer::render_page_layout_to_rgb(
                    &self.doc,
                    self.doc.active_page_idx,
                    300.0_f32,
                ) {
                    if let Some(img) = image::RgbImage::from_raw(w, h, rgb) {
                        match img.save(&export_path) {
                            Ok(_) => {
                                let opened = open_path_in_default_app(&export_path);
                                self.notify(format!(
                                    "Exported 300 DPI Proof: {} ({}×{} px){}",
                                    export_path,
                                    w,
                                    h,
                                    if opened { "" } else { " (could not open file)" }
                                ));
                            }
                            Err(e) => self.notify(format!("Proof Export Failed: {}", e)),
                        }
                    }
                } else {
                    self.notify("Failed to rasterize page proof");
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = export_path;
                self.notify("300 DPI GDI+ proof export is available on Windows");
            }
        }
    }

    pub fn package_project_with_images(&mut self) {
        // Packaging is an export: it writes a self-contained copy without
        // changing the live document's print setup, path or dirty baseline.
        let def_name = if self.doc.title.ends_with(".oxpub") {
            self.doc.title.clone()
        } else {
            format!("{}.oxpub", self.doc.title)
        };
        if let Some(dest_path) = save_project_file_dialog(&def_name) {
            let dest_p = std::path::Path::new(&dest_path);
            let stem = dest_p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("project");
            let assets_folder_name = format!("{}_assets", stem);
            let assets_dir = dest_p
                .parent()
                .map(|p| p.join(&assets_folder_name))
                .unwrap_or_else(|| std::path::PathBuf::from(&assets_folder_name));

            let mut portable_doc = self.doc.clone();
            portable_doc.print_setup = Some(self.print_setup_settings.clone());
            let package_title = dest_p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&def_name)
                .to_string();
            portable_doc.title = package_title;
            if let Err(err) = portable_doc.validate_for_save() {
                self.notify(format!("Package Failed: {}", err));
                return;
            }

            // Map each unique source image path to a unique asset filename so
            // two images with the same basename never overwrite each other.
            let mut asset_map: HashMap<String, String> = HashMap::new();
            let mut used_names: HashSet<String> = HashSet::new();
            let mut created_dir = false;
            let (relocate_result, copied_assets): (Result<(), String>, usize) = {
                let mut relocate = |elem: &mut LayoutElement| -> Result<(), String> {
                    let ElementPayload::PictureFrame {
                        image_path: Some(ref mut path_str),
                        ..
                    } = elem.payload
                    else {
                        return Ok(());
                    };
                    let src = std::path::Path::new(path_str.as_str());
                    if path_str.trim().is_empty() || !src.is_file() {
                        return Err(format!(
                            "Missing image for '{}': {}",
                            elem.name,
                            if path_str.is_empty() {
                                "(empty path)"
                            } else {
                                path_str.as_str()
                            }
                        ));
                    }
                    let source_key = path_str.clone();
                    let asset_name = if let Some(existing) = asset_map.get(&source_key) {
                        existing.clone()
                    } else {
                        let file_name = src
                            .file_name()
                            .and_then(|n| n.to_str())
                            .filter(|n| !n.is_empty())
                            .ok_or_else(|| format!("Invalid image file name: {}", path_str))?;
                        let file_stem = src
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("image");
                        let extension = src
                            .extension()
                            .and_then(|e| e.to_str())
                            .filter(|e| !e.is_empty());
                        let mut candidate = file_name.to_string();
                        let mut suffix = 2usize;
                        while used_names.contains(&candidate.to_ascii_lowercase()) {
                            candidate = match extension {
                                Some(ext) => format!("{}_{}.{}", file_stem, suffix, ext),
                                None => format!("{}_{}", file_stem, suffix),
                            };
                            suffix += 1;
                        }
                        used_names.insert(candidate.to_ascii_lowercase());
                        asset_map.insert(source_key.clone(), candidate.clone());
                        candidate
                    };
                    if !created_dir {
                        std::fs::create_dir_all(&assets_dir).map_err(|e| {
                            format!(
                                "Could not create image folder '{}': {}",
                                assets_dir.display(),
                                e
                            )
                        })?;
                        created_dir = true;
                    }
                    let dst = assets_dir.join(&asset_name);
                    let same_file = src == dst
                        || (dst.exists()
                            && std::fs::canonicalize(src).ok() == std::fs::canonicalize(&dst).ok());
                    if !same_file {
                        std::fs::copy(src, &dst).map_err(|e| {
                            format!(
                                "Could not copy image '{}' to '{}': {}",
                                src.display(),
                                dst.display(),
                                e
                            )
                        })?;
                    }
                    *path_str = format!("{}/{}", assets_folder_name, asset_name);
                    Ok(())
                };
                let mut result = Ok(());
                for elem in portable_doc.master_page.elements.values_mut() {
                    if let Err(err) = relocate(elem) {
                        result = Err(err);
                        break;
                    }
                }
                if result.is_ok() {
                    'pages: for pg in &mut portable_doc.pages {
                        for elem in pg.elements.values_mut() {
                            if let Err(err) = relocate(elem) {
                                result = Err(err);
                                break 'pages;
                            }
                        }
                    }
                }
                drop(relocate);
                let count = asset_map.len();
                (result, count)
            };
            if let Err(err) = relocate_result {
                self.notify(format!("Package Failed: {}", err));
                return;
            }

            let json_str = match serde_json::to_string_pretty(&portable_doc) {
                Ok(s) => s,
                Err(err) => {
                    self.notify(format!("Package Failed: {}", err));
                    return;
                }
            };
            match atomic_write_file(&dest_path, json_str.as_bytes()) {
                Ok(_) => {
                    self.studio_settings.push_recent(&dest_path);
                    self.notify(format!(
                        "Packaged Portable Project ({} image(s) bundled in {})",
                        copied_assets, assets_folder_name
                    ));
                }
                Err(e) => self.notify(format!("Package Save Failed: {}", e)),
            }
        }
    }

    pub fn load_csv_data_merge(&mut self) {
        if let Some(path) = open_csv_file_dialog() {
            match std::fs::read_to_string(&path) {
                Ok(content) => {
                    let (headers, rows) = parse_csv_content(&content);
                    if headers.is_empty() || rows.is_empty() {
                        self.notify("CSV file has no data rows");
                        return;
                    }
                    self.snapshot_for_undo();
                    let preview_tokens: Vec<String> = headers
                        .iter()
                        .take(4)
                        .map(|h| format!("{{#{}}}", h))
                        .collect();
                    let row_count = rows.len();
                    self.doc.csv_headers = headers;
                    self.doc.csv_rows = rows;
                    self.csv_source_path = Some(path.clone());
                    self.print_preview_tex = None;
                    self.notify(format!(
                        "CSV Loaded ({} rows) — Use tokens: {}",
                        row_count,
                        preview_tokens.join(", ")
                    ));
                }
                Err(e) => self.notify(format!("CSV Read Error: {}", e)),
            }
        }
    }

    /// Picture frame `(name, current_path)` at a location, or `None` when the element is missing
    /// or is not a picture frame.
    fn picture_element_info(
        &self,
        location: crate::asset_manager::AssetLocation,
        element_id: ElementId,
    ) -> Option<(String, Option<String>)> {
        let page = match location {
            crate::asset_manager::AssetLocation::Master => &self.doc.master_page,
            crate::asset_manager::AssetLocation::Page(index) => self.doc.pages.get(index)?,
        };
        let element = page.elements.get(&element_id)?;
        match &element.payload {
            ElementPayload::PictureFrame { image_path, .. } => {
                Some((element.name.clone(), image_path.clone()))
            }
            _ => None,
        }
    }

    /// Candidate directories searched by automatic image relinking for the active project.
    fn image_candidate_dirs(&self) -> Vec<std::path::PathBuf> {
        crate::asset_manager::image_candidate_directories(
            self.current_project_path
                .as_deref()
                .map(std::path::Path::new),
        )
    }

    /// Manual "Auto-Relink Missing Images": relink only unique file-name matches with one undo
    /// snapshot. The returned plan is also stored as the Assets & Fonts image status.
    pub fn auto_relink_missing_images(&mut self) -> crate::asset_manager::ImageRelinkPlan {
        let dirs = self.image_candidate_dirs();
        let missing = crate::asset_manager::collect_missing_images(&self.doc);
        let plan = crate::asset_manager::plan_image_relinks(&missing, &dirs, cfg!(windows));
        if !plan.relinked.is_empty() {
            self.snapshot_for_undo();
            let applied = crate::asset_manager::apply_image_relinks(&mut self.doc, &plan);
            if applied > 0 {
                self.invalidate_dirty_cache();
                self.preflight_dirty = true;
                self.print_preview_tex = None;
            }
        }
        let status = plan.status_text();
        self.assets_fonts_image_status = status.clone();
        self.notify(status);
        plan
    }

    /// Per-row "Locate..." action: update only the chosen picture frame's path using the existing
    /// open-image dialog. Uses one undo snapshot and marks preflight dirty.
    pub fn locate_and_relink_image(
        &mut self,
        location: crate::asset_manager::AssetLocation,
        element_id: ElementId,
    ) {
        let Some((element_name, current_path)) = self.picture_element_info(location, element_id)
        else {
            let status = "That picture frame is no longer in the document.".to_string();
            self.assets_fonts_image_status = status.clone();
            self.notify(status);
            return;
        };
        let Some(path) = open_image_file_dialog() else {
            return;
        };
        if !std::path::Path::new(&path).is_file() {
            let status = format!(
                "Cannot relink '{}': the selected file no longer exists.",
                element_name
            );
            self.assets_fonts_image_status = status.clone();
            self.notify(status);
            return;
        }
        if current_path.as_deref() == Some(path.as_str()) {
            let status = format!("'{}' already points to {}.", element_name, path);
            self.assets_fonts_image_status = status.clone();
            self.notify(status);
            return;
        }
        self.snapshot_for_undo();
        if crate::asset_manager::relink_image_element(&mut self.doc, location, element_id, &path) {
            self.invalidate_dirty_cache();
            self.preflight_dirty = true;
            self.print_preview_tex = None;
            let status = format!("Relinked '{}' to {}.", element_name, path);
            self.assets_fonts_image_status = status.clone();
            self.notify(status);
        } else {
            let status = format!("Could not relink '{}'.", element_name);
            self.assets_fonts_image_status = status.clone();
            self.notify(status);
        }
    }

    /// Replace all uses of one missing font family with an installed replacement. Updates text
    /// frame base styles, paragraph style definitions and character-style overrides; uses one
    /// undo snapshot, preserves every other style property, and marks preflight dirty.
    pub fn replace_missing_font_family(
        &mut self,
        ctx: &egui::Context,
        from: &str,
        to: &str,
    ) -> usize {
        let from = from.trim();
        let to = to.trim();
        if from.is_empty() || to.is_empty() || from == to {
            let status =
                "Choose a different installed font family to replace all uses.".to_string();
            self.assets_fonts_font_status = status.clone();
            self.notify(status);
            return 0;
        }
        if !self.system_font_list.iter().any(|family| family == to) {
            let status = format!(
                "'{}' is not an installed font family. Rebuild the font cache and try again.",
                to
            );
            self.assets_fonts_font_status = status.clone();
            self.notify(status);
            return 0;
        }
        let usage_count = crate::asset_manager::collect_font_usages(&self.doc)
            .get(from)
            .map(Vec::len)
            .unwrap_or(0);
        if usage_count == 0 {
            let status = format!("No remaining uses of '{}' were found.", from);
            self.assets_fonts_font_status = status.clone();
            self.notify(status);
            return 0;
        }
        self.snapshot_for_undo();
        let counts = crate::asset_manager::replace_font_family(&mut self.doc, from, to);
        if counts.total() == 0 {
            let status = format!("Could not replace '{}'.", from);
            self.assets_fonts_font_status = status.clone();
            self.notify(status);
            return 0;
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        // Make the replacement available to the canvas immediately via the existing lazy loader.
        self.ensure_font_loaded(ctx, to);
        let status = format!(
            "Replaced {} use(s) of '{}' with '{}' ({} text frame(s), {} paragraph style(s), {} character style(s)).",
            counts.total(),
            from,
            to,
            counts.frames,
            counts.paragraph_styles,
            counts.character_styles
        );
        self.assets_fonts_font_status = status.clone();
        self.notify(status);
        counts.total()
    }

    pub fn open_project_from_path(&mut self, path: &str) {
        // If already open in a tab, switch directly to it
        if self
            .current_project_path
            .as_deref()
            .map(|p| p.eq_ignore_ascii_case(path))
            .unwrap_or(false)
        {
            self.notify("Project is already open in the current tab");
            return;
        }
        if let Some(existing_idx) = self.tabs.iter().enumerate().find_map(|(i, t)| {
            if i != self.active_tab_idx
                && t.current_project_path
                    .as_deref()
                    .map(|p| p.eq_ignore_ascii_case(path))
                    .unwrap_or(false)
            {
                Some(i)
            } else {
                None
            }
        }) {
            self.switch_to_tab(existing_idx);
            self.notify("Switched to already-open project tab");
            return;
        }
        match crate::project_file::read_project_json(path) {
            Ok(content) => {
                match serde_json::from_str::<PublisherDocument>(&content) {
                    Ok(mut loaded_doc) => {
                        // Repair/validate untrusted model data before it reaches
                        // any UI or exporter. On failure keep the current state.
                        if let Err(err) = loaded_doc.repair_loaded_document() {
                            self.notify(format!("Project Repair Error: {}", err));
                            return;
                        }
                        // Resolve relative image paths against project folder for portable .oxpub projects
                        if let Some(base_dir) = std::path::Path::new(path).parent() {
                            let resolve_rel = |elem: &mut LayoutElement| {
                                if let ElementPayload::PictureFrame {
                                    image_path: Some(ref mut p_str),
                                    ..
                                } = elem.payload
                                {
                                    let p = std::path::Path::new(p_str.as_str());
                                    if p.is_relative() {
                                        let joined = base_dir.join(p);
                                        if joined.exists() {
                                            *p_str = joined.to_string_lossy().to_string();
                                        }
                                    }
                                }
                            };
                            for elem in loaded_doc.master_page.elements.values_mut() {
                                resolve_rel(elem);
                            }
                            for pg in &mut loaded_doc.pages {
                                for elem in pg.elements.values_mut() {
                                    resolve_rel(elem);
                                }
                            }
                        }

                        // Auto-relink missing images from local candidate folders. This runs
                        // after relative-path resolution and before the saved-state baseline is
                        // captured, so a successful relink on open is not an unsaved edit.
                        let auto_relink_plan = {
                            let dirs = crate::asset_manager::image_candidate_directories(Some(
                                std::path::Path::new(path),
                            ));
                            let missing = crate::asset_manager::collect_missing_images(&loaded_doc);
                            crate::asset_manager::plan_image_relinks(&missing, &dirs, cfg!(windows))
                        };
                        let auto_relinked = crate::asset_manager::apply_image_relinks(
                            &mut loaded_doc,
                            &auto_relink_plan,
                        );

                        let cur_is_pristine_blank = self.current_project_path.is_none()
                            && !self.has_unsaved_changes()
                            && self.doc.pages.len() == 1
                            && self.doc.pages[0].elements.is_empty()
                            && self.doc.master_page.elements.is_empty();
                        if !cur_is_pristine_blank {
                            self.swap_active_with_slot(self.active_tab_idx);
                            self.tabs.push(DocumentTab::placeholder());
                            self.active_tab_idx = self.tabs.len() - 1;
                        }
                        // Opening a project always starts with a fresh undo/redo
                        // history: never leave a pre-open blank snapshot that
                        // Undo could restore and Save could write over the file.
                        self.undo_stack.clear();
                        self.redo_stack.clear();
                        for (idx, pg) in loaded_doc.pages.iter_mut().enumerate() {
                            let cleaned = strip_copy_parentheticals(&pg.label);
                            pg.label = if cleaned.is_empty() {
                                format!("Page {}", idx + 1)
                            } else {
                                cleaned
                            };
                        }
                        if let Some(ref a) = loaded_doc.author {
                            self.author_name = a.clone();
                        }
                        self.doc = loaded_doc;
                        if self.doc.pages.is_empty() {
                            self.doc
                                .pages
                                .push(DocumentPage::new(1, "Page 1".to_string()));
                        }
                        if self.doc.active_page_idx >= self.doc.pages.len() {
                            self.doc.active_page_idx = self.doc.pages.len().saturating_sub(1);
                        }
                        self.selected_page_indices.clear();
                        self.page_selection_anchor = Some(self.doc.active_page_idx);
                        self.scroll_to_page_idx = None;
                        self.print_setup_settings =
                            self.doc.print_setup.clone().unwrap_or_default();
                        self.adapt_print_setup_for_document();
                        self.current_project_path = Some(path.to_string());
                        self.assets_fonts_image_status = if auto_relink_plan.is_empty() {
                            String::new()
                        } else {
                            auto_relink_plan.status_text()
                        };
                        self.assets_fonts_font_status.clear();
                        self.font_replacement_choices.clear();
                        self.last_saved_state_json =
                            self.doc.content_json(&self.print_setup_settings);
                        self.invalidate_dirty_cache();
                        self.csv_source_path = None;
                        self.studio_settings.push_recent(path);
                        self.selected_id = None;
                        self.selected_ids.clear();
                        self.editing_text_id = None;
                        self.editing_table_cell = None;
                        self.print_preview_tex = None;
                        self.print_preview_sheet_idx = 0;
                        self.page_thumbnail_cache.clear();
                        self.clear_transient_modes();
                        self.first_frame_fit = true;
                        self.preflight_issues = PreflightEngine::audit(&self.doc);
                        self.optimize_memory();
                        let fname = std::path::Path::new(path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("project.oxpub")
                            .to_string();
                        if auto_relinked > 0 {
                            self.notify(format!(
                                "Opened Project: {} — auto-relinked {} missing image(s)",
                                fname, auto_relinked
                            ));
                        } else {
                            self.notify(format!("Opened Project: {}", fname));
                        }
                    }
                    Err(e) => self.notify(format!("Project Parse Error: {}", e)),
                }
            }
            Err(e) => self.notify(format!("File Read Error: {}", e)),
        }
    }

    pub fn open_project(&mut self) {
        if let Some(path) = open_project_file_dialog() {
            self.open_project_from_path(&path);
        }
    }

    /// Pick a PDF and open the multi-page import dialog.
    pub fn import_pdf_pages(&mut self) {
        if let Some(path) = open_pdf_file_dialog() {
            self.begin_pdf_import(path);
        }
    }

    fn begin_pdf_import(&mut self, path: String) {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.notify(format!("Could not read PDF: {}", err));
                return;
            }
        };
        if bytes.len() as u64 > crate::win32_media::MAX_IMAGE_FILE_BYTES {
            self.notify("PDF is larger than the 256 MiB import limit.");
            return;
        }
        let Some(page_count) = crate::import_formats::pdf_page_count_from_bytes(&bytes) else {
            self.notify("Could not read this PDF or it is password-protected.");
            return;
        };
        if page_count == 0 {
            self.notify("The PDF has no pages.");
            return;
        }
        self.pdf_import_dialog = Some(PdfImportDialogState {
            path,
            page_count,
            page_range: "1".to_string(),
            dpi: 300.0,
            destination: PdfImportDestination::NewDocument,
            status: String::new(),
        });
    }

    /// Render and apply the pending PDF import. Errors are returned for display in the dialog.
    pub(crate) fn confirm_pdf_import(&mut self) -> Result<(), String> {
        let Some(state) = self.pdf_import_dialog.clone() else {
            return Err("No PDF import is pending.".to_string());
        };
        let pages =
            crate::import_formats::parse_pdf_page_range(&state.page_range, state.page_count)?;
        if state.destination == PdfImportDestination::CurrentPage && pages.len() != 1 {
            return Err(
                "Choose one page for current-page placement, or import multiple pages as a new document."
                    .to_string(),
            );
        }
        let bytes =
            std::fs::read(&state.path).map_err(|err| format!("Could not read PDF: {}", err))?;
        if bytes.len() as u64 > crate::win32_media::MAX_IMAGE_FILE_BYTES {
            return Err("PDF is larger than the 256 MiB import limit.".to_string());
        }
        let rendered = crate::import_formats::render_pdf_pages(&bytes, &pages, state.dpi)
            .ok_or_else(|| {
                format!(
                    "Could not render the selected PDF pages at {:.0} DPI. They may be unsupported, too large, or too many.",
                    state.dpi
                )
            })?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_dir =
            std::env::temp_dir().join(format!("oxide_pdf_import_{}_{}", std::process::id(), stamp));
        std::fs::create_dir_all(&temp_dir)
            .map_err(|err| format!("Could not create PDF import workspace: {}", err))?;
        let result = (|| -> Result<(), String> {
            let mut temp_paths = Vec::with_capacity(rendered.len());
            for (index, page) in rendered.iter().enumerate() {
                let path = temp_dir.join(format!("page_{:03}.png", index + 1));
                if !crate::import_formats::save_png_rgba(&path, page.width, page.height, &page.rgba)
                {
                    return Err("Could not write a rendered PDF page.".to_string());
                }
                temp_paths.push(path);
            }
            match state.destination {
                PdfImportDestination::NewDocument => {
                    self.import_pdf_pages_as_new_document(&state.path, &rendered, &temp_paths)
                }
                PdfImportDestination::CurrentPage => {
                    self.import_pdf_page_on_current_page(&temp_paths[0], state.dpi)
                }
            }
        })();
        let _ = std::fs::remove_dir_all(&temp_dir);
        result
    }

    fn import_pdf_pages_as_new_document(
        &mut self,
        source_path: &str,
        rendered: &[crate::import_formats::PdfPageRaster],
        temp_paths: &[std::path::PathBuf],
    ) -> Result<(), String> {
        let mut managed_paths = Vec::with_capacity(temp_paths.len());
        let mut created_paths = Vec::new();
        for temp in temp_paths {
            match crate::asset_manager::copy_image_into_managed(None, temp) {
                Ok(copied) => {
                    if copied.copied {
                        created_paths.push(copied.stored_path.clone());
                    }
                    managed_paths.push(copied.stored_path);
                }
                Err(err) => {
                    for path in created_paths {
                        let _ = std::fs::remove_file(path);
                    }
                    return Err(err);
                }
            }
        }

        let first = &rendered[0];
        let mut doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: first.width_pt,
            height_pt: first.height_pt,
        });
        let source_stem = std::path::Path::new(source_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("PDF Import");
        doc.title = format!("{} (PDF).oxpub", source_stem);
        doc.pages.clear();
        let page_dim = doc.format.dimensions_pt();

        for (index, page) in rendered.iter().enumerate() {
            let page_id = (index + 1) as u64;
            let mut document_page =
                DocumentPage::new(page_id, format!("PDF Page {}", page.source_page + 1));
            let asset_path = &managed_paths[index];
            let asset_name = asset_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("pdf_page.png")
                .to_string();
            let src_w = page.width_pt.max(1.0_f32);
            let src_h = page.height_pt.max(1.0_f32);
            let scale = (page_dim.x / src_w).min(page_dim.y / src_h);
            let frame_w = (src_w * scale).clamp(1.0_f32, page_dim.x);
            let frame_h = (src_h * scale).clamp(1.0_f32, page_dim.y);
            let frame_x = (page_dim.x - frame_w) * 0.5_f32;
            let frame_y = (page_dim.y - frame_h) * 0.5_f32;
            let elem_id = doc.next_element_id;
            doc.next_element_id = doc.next_element_id.saturating_add(1);
            let elem = LayoutElement {
                id: elem_id,
                name: format!("PDF Page {}", page.source_page + 1),
                x: frame_x,
                y: frame_y,
                width: frame_w,
                height: frame_h,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: doc.active_layer_id,
                text_wrap: Default::default(),
                payload: ElementPayload::PictureFrame {
                    asset_name,
                    image_path: Some(asset_path.to_string_lossy().to_string()),
                    effective_dpi: calculate_effective_dpi(
                        page.width,
                        page.height,
                        frame_w,
                        frame_h,
                        &ImageCrop::default(),
                    ),
                    caption: format!("PDF Page {}", page.source_page + 1),
                    alt_text: format!("PDF page {}", page.source_page + 1),
                    decorative: false,
                    stroke: StrokeStyle {
                        color: [175, 185, 200, 255],
                        width: 0.0_f32,
                        dashed: false,
                        dotted: false,
                        dash_pattern: DashPattern::Solid,
                    },
                    fill: FillStyle::Solid([255, 255, 255, 255]),
                    corner_radius: 0.0_f32,
                    shadow: ShadowEffect::default(),
                    crop: ImageCrop::default(),
                    color_mode: ImageColorMode::Original,
                    flip_h: false,
                    flip_v: false,
                    lock_aspect_ratio: self.studio_settings.lock_picture_aspect_ratio_on_insert,
                    adjustments: Default::default(),
                },
                smart_connector: None,

                vector_path: None,
            };
            document_page.elements.insert(elem_id, elem);
            doc.pages.push(document_page);
        }
        self.new_document_tab(doc, format!("Imported {} PDF page(s)", rendered.len()));
        Ok(())
    }

    fn import_pdf_page_on_current_page(
        &mut self,
        temp_path: &std::path::Path,
        dpi: f32,
    ) -> Result<(), String> {
        let sources = [temp_path.to_path_buf()];
        let Some(mut prepared) = self.prepare_image_imports(&sources) else {
            return Err("Could not copy the rendered PDF page.".to_string());
        };
        if let Some(image) = prepared.images.first_mut() {
            image.source_dpi = dpi;
        }
        let target = self
            .selected_empty_picture_frame()
            .map(ImageImportTarget::FillEmpty)
            .unwrap_or(ImageImportTarget::New);
        let anchor = self.viewport_center_doc();
        if !self.finish_single_image_import(&mut prepared, target, anchor) {
            return Err("Could not place the rendered PDF page.".to_string());
        }
        Ok(())
    }

    /// Pick a Word document and import it into a new editable tab.
    pub fn import_docx(&mut self) {
        if let Some(path) = open_docx_file_dialog() {
            self.import_docx_from_path(&path);
        }
    }

    /// Import a `.docx` into a new tab as editable Publisher objects. The import starts dirty and
    /// untitled (Current Project Path stays empty) so Save prompts for a new `.oxpub`; extracted
    /// media lives in `<docx-stem>_docx_assets` beside the source document. If that folder cannot
    /// be created the importer skips embedded images with a warning instead of failing the import.
    pub fn import_docx_from_path(&mut self, path: &str) {
        let source = std::path::Path::new(path);
        let stem = source
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Imported Word Document");
        let base_name = format!("{}.oxpub", stem);
        let assets_dir = source
            .parent()
            .map(|dir| dir.join(format!("{}_docx_assets", stem)));
        let options = crate::docx_import::DocxImportOptions {
            base_name: Some(base_name),
            extract_assets_dir: assets_dir,
            ..Default::default()
        };
        match crate::docx_import::import_docx(source, &options) {
            Ok(mut result) => {
                if let Err(err) = result.document.repair_loaded_document() {
                    self.notify(format!("Word Import Repair Error: {}", err));
                    return;
                }
                let pages = result.document.pages.len();
                let warnings = result.warnings;
                let title = result.document.title.clone();
                let warning_count = warnings.len();
                let summary = format!(
                    "Imported '{}' as '{}' — {} page{} editable, {} image{} extracted, {} approximation/skip warning{}.",
                    source
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("document.docx"),
                    title,
                    pages,
                    if pages == 1 { "" } else { "s" },
                    result.asset_paths.len(),
                    if result.asset_paths.len() == 1 { "" } else { "s" },
                    warning_count,
                    if warning_count == 1 { "" } else { "s" }
                );
                self.docx_import_summary = summary.clone();
                self.docx_import_warnings = warnings;
                self.show_docx_import_report = warning_count > 0;
                self.new_document_tab(result.document, summary.clone());
                // Imported content is unsaved work: do not treat the import as a save baseline.
                self.last_saved_state_json = String::new();
                self.invalidate_dirty_cache();
                self.notify(summary);
            }
            Err(err) => {
                self.notify(format!("Word Import Failed: {}", err));
            }
        }
    }

    /// Atomically write the project. Returns `true` only when validation,
    /// serialization, the temp-file sync and the final rename all succeeded.
    pub fn write_project_to_file(&mut self, path: &str) -> bool {
        self.write_document_with_title(path, None)
    }

    // ------------------------------------------------------------------
    // Multi-tab autosave session
    // ------------------------------------------------------------------

    fn build_autosave_session(&self) -> AutosaveSession {
        let count = self.tabs.len().max(1);
        let mut tabs = Vec::with_capacity(count);
        for idx in 0..count {
            if idx == self.active_tab_idx {
                tabs.push(AutosaveSessionTab {
                    doc: self.doc.clone(),
                    current_project_path: self.current_project_path.clone(),
                    print_setup_settings: self.print_setup_settings.clone(),
                    last_saved_state_json: self.last_saved_state_json.clone(),
                });
            } else if let Some(tab) = self.tabs.get(idx) {
                tabs.push(AutosaveSessionTab {
                    doc: tab.doc.clone(),
                    current_project_path: tab.current_project_path.clone(),
                    print_setup_settings: tab.print_setup_settings.clone(),
                    last_saved_state_json: tab.last_saved_state_json.clone(),
                });
            }
        }
        AutosaveSession {
            version: 1,
            active_idx: self.active_tab_idx.min(tabs.len().saturating_sub(1)),
            tabs,
        }
    }

    /// Atomically write all open tabs plus their paths/print setups/dirty
    /// baselines and the active-tab index.
    pub fn autosave_now(&self) -> bool {
        // While the mandatory recovery prompt is open, never overwrite the
        // recovery data the prompt refers to.
        if self.show_recovery_prompt {
            return false;
        }
        let session = self.build_autosave_session();
        // Refuse to overwrite a good recovery session with a document that
        // cannot be saved/repaired (non-finite values, newer schema, broken
        // table/ID invariants), otherwise recovery itself would fail.
        for tab in &session.tabs {
            let mut doc = tab.doc.clone();
            doc.print_setup = Some(tab.print_setup_settings.clone());
            if doc.validate_for_save().is_err() {
                return false;
            }
        }
        let json = match serde_json::to_string(&session) {
            Ok(s) => s,
            Err(_) => return false,
        };
        atomic_write_file(app_data_path(AUTOSAVE_SESSION_FILE), json.as_bytes()).is_ok()
    }

    pub fn autosave_available(&self) -> bool {
        app_data_path(AUTOSAVE_SESSION_FILE).is_file()
            || app_data_path(AUTOSAVE_FILE).is_file()
            || std::path::Path::new(AUTOSAVE_FILE).is_file()
    }

    /// Remove both the multi-tab session and any legacy single-document
    /// autosave files. Called after successful recovery and by the UI after a
    /// successful explicit save/clean exit.
    pub fn clear_autosave(&mut self) {
        let _ = std::fs::remove_file(app_data_path(AUTOSAVE_SESSION_FILE));
        let _ = std::fs::remove_file(app_data_path(AUTOSAVE_FILE));
        let _ = std::fs::remove_file(AUTOSAVE_FILE);
        self.show_recovery_prompt = false;
        self.recovery_summary.clear();
        self.last_autosave = Instant::now();
    }

    /// Replace the workspace with recovered tabs. Active tab fields mirror the
    /// active recovered entry; inactive tabs are stored in `self.tabs`.
    /// `force_dirty` is used for legacy recovery so the untitled document must
    /// be explicitly saved (never silently overwritten at the autosave path).
    fn install_recovered_tabs(
        &mut self,
        mut recovered: Vec<AutosaveSessionTab>,
        active_idx: usize,
        force_dirty: bool,
    ) {
        if recovered.is_empty() {
            return;
        }
        let active_idx = active_idx.min(recovered.len() - 1);
        let mut slots: Vec<DocumentTab> = Vec::with_capacity(recovered.len());
        let mut active_tab: Option<AutosaveSessionTab> = None;
        for (idx, mut tab) in recovered.drain(..).enumerate() {
            // Never associate a recovered tab with the autosave file itself.
            if tab
                .current_project_path
                .as_deref()
                .map(is_autosave_path)
                .unwrap_or(false)
            {
                tab.current_project_path = None;
            }
            if idx == active_idx {
                active_tab = Some(tab);
                slots.push(DocumentTab::placeholder());
                continue;
            }
            let is_dirty = force_dirty
                || tab.doc.content_json(&tab.print_setup_settings) != tab.last_saved_state_json;
            slots.push(DocumentTab {
                doc: tab.doc,
                undo_stack: Vec::new(),
                redo_stack: Vec::new(),
                viewport: CanvasViewport {
                    pan: egui::Vec2::ZERO,
                    zoom: 1.0_f32,
                    canvas_origin: egui::Pos2::ZERO,
                },
                current_project_path: tab.current_project_path,
                last_saved_state_json: tab.last_saved_state_json,
                print_setup_settings: tab.print_setup_settings,
                first_frame_fit: true,
                is_dirty,
            });
        }
        let Some(active_tab) = active_tab else {
            return;
        };
        self.tabs = slots;
        self.active_tab_idx = active_idx;
        self.doc = active_tab.doc;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.viewport = CanvasViewport {
            pan: egui::Vec2::ZERO,
            zoom: 1.0_f32,
            canvas_origin: egui::Pos2::ZERO,
        };
        self.current_project_path = active_tab.current_project_path;
        self.print_setup_settings = active_tab.print_setup_settings;
        self.last_saved_state_json = active_tab.last_saved_state_json;
        self.invalidate_dirty_cache();
        self.csv_source_path = None;
        self.first_frame_fit = true;
        if force_dirty {
            // Untitled recovered document: baseline empty => has_unsaved true.
            self.last_saved_state_json = String::new();
            if self.doc.print_setup.is_none() {
                self.adapt_print_setup_for_document();
            }
        }
        self.print_setup_settings.source_page_idx = self
            .print_setup_settings
            .source_page_idx
            .min(self.doc.pages.len().saturating_sub(1));
        if let Some(ref author) = self.doc.author {
            self.author_name = author.clone();
        }
        self.selected_page_indices.clear();
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = None;
        self.selected_id = None;
        self.selected_ids.clear();
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.print_preview_tex = None;
        self.print_preview_sheet_idx = 0;
        self.page_thumbnail_cache.clear();
        self.eyedropper_page_buffer = None;
        self.clear_transient_modes();
        self.preflight_issues = PreflightEngine::audit(&self.doc);
        self.pending_close_tab_idx = None;
        self.optimize_memory();
        self.last_autosave = Instant::now();
    }

    /// Recover the last autosave session (or, if no session file exists, the
    /// legacy single-document autosave). Refuses to overwrite a workspace that
    /// currently has unsaved changes. On success the autosave files are cleared.
    pub fn recover_autosave(&mut self) -> bool {
        if self.job_active() {
            self.notify("Wait for or cancel the background job before recovering an auto-save");
            return false;
        }
        if self.has_any_unsaved_changes() {
            self.notify("Save or close unsaved changes before recovering an auto-save");
            return false;
        }
        let session_path = app_data_path(AUTOSAVE_SESSION_FILE);
        if session_path.is_file() {
            let content = match std::fs::read_to_string(&session_path) {
                Ok(c) => c,
                Err(e) => {
                    self.notify(format!("Auto-save read error: {}", e));
                    return false;
                }
            };
            let session: AutosaveSession = match serde_json::from_str(&content) {
                Ok(s) => s,
                Err(e) => {
                    self.notify(format!("Auto-save parse error: {}", e));
                    return false;
                }
            };
            if session.version != 1 {
                self.notify(format!(
                    "Auto-save session version {} is not supported",
                    session.version
                ));
                return false;
            }
            if session.tabs.is_empty() {
                self.notify("Auto-save session contains no tabs");
                return false;
            }
            let mut repaired: Vec<AutosaveSessionTab> = Vec::with_capacity(session.tabs.len());
            for (idx, mut tab) in session.tabs.into_iter().enumerate() {
                if let Err(err) = tab.doc.repair_loaded_document() {
                    self.notify(format!(
                        "Auto-save recovery failed for tab {}: {}",
                        idx + 1,
                        err
                    ));
                    return false;
                }
                repaired.push(tab);
            }
            let count = repaired.len();
            let active_idx = session.active_idx.min(count.saturating_sub(1));
            self.install_recovered_tabs(repaired, active_idx, false);
            self.clear_autosave();
            self.notify(format!(
                "Recovered {} tab(s) from auto-save (review and Save As)",
                count
            ));
            return true;
        }

        // Legacy single-document fallback: open as an untitled dirty document
        // with NO project path, so Save cannot overwrite the autosave file.
        let legacy_path = [
            app_data_path(AUTOSAVE_FILE),
            std::path::PathBuf::from(AUTOSAVE_FILE),
        ]
        .into_iter()
        .find(|p| p.is_file());
        let Some(legacy_path) = legacy_path else {
            self.notify("No auto-save found");
            return false;
        };
        let content = match std::fs::read_to_string(&legacy_path) {
            Ok(c) => c,
            Err(e) => {
                self.notify(format!("Auto-save read error: {}", e));
                return false;
            }
        };
        let mut doc = match serde_json::from_str::<PublisherDocument>(&content) {
            Ok(d) => d,
            Err(e) => {
                self.notify(format!("Auto-save parse error: {}", e));
                return false;
            }
        };
        if let Err(err) = doc.repair_loaded_document() {
            self.notify(format!("Auto-save recovery failed: {}", err));
            return false;
        }
        for (idx, pg) in doc.pages.iter_mut().enumerate() {
            let cleaned = strip_copy_parentheticals(&pg.label);
            pg.label = if cleaned.is_empty() {
                format!("Page {}", idx + 1)
            } else {
                cleaned
            };
        }
        let print_setup_settings = doc.print_setup.clone().unwrap_or_default();
        let tab = AutosaveSessionTab {
            doc,
            current_project_path: None,
            print_setup_settings,
            last_saved_state_json: String::new(),
        };
        self.install_recovered_tabs(vec![tab], 0, true);
        self.clear_autosave();
        self.notify("Recovered legacy auto-saved document as untitled (use Save As)");
        true
    }

    pub fn table_add_row(&mut self) {
        const MAX_TABLE_DIM: usize = 512;
        let Some(id) = self.selected_id else {
            return;
        };
        let at_limit = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            page.elements
                .get(&id)
                .map(|e| {
                    matches!(
                        &e.payload,
                        ElementPayload::Table { rows, cols, .. }
                            if *rows >= MAX_TABLE_DIM || *cols == 0 || *cols > MAX_TABLE_DIM
                    )
                })
                .unwrap_or(false)
        };
        if at_limit {
            self.notify("Table row limit reached (max 512 rows / 512 columns)");
            return;
        }
        self.snapshot_for_undo();
        let did_add = {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                if let ElementPayload::Table {
                    rows,
                    cols,
                    cells,
                    row_heights,
                    ..
                } = &mut elem.payload
                {
                    let c = *cols;
                    let r = *rows;
                    if r == 0 || c == 0 || r >= MAX_TABLE_DIM || c > MAX_TABLE_DIM {
                        false
                    } else {
                        while cells.len() < r {
                            cells.push(vec![String::new(); c]);
                        }
                        cells.truncate(r);
                        for row in cells.iter_mut() {
                            while row.len() < c {
                                row.push(String::new());
                            }
                            row.truncate(c);
                        }
                        row_heights.resize(r, 26.0_f32);
                        *rows = r + 1;
                        cells.push(vec![String::new(); c]);
                        row_heights.push(26.0_f32);
                        elem.height += 26.0_f32;
                        true
                    }
                } else {
                    false
                }
            } else {
                false
            }
        };
        if did_add {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                crate::table_ops::refresh_auto_fit_row_heights(elem);
            }
            self.notify("Added Table Row");
        }
    }

    pub fn table_remove_row(&mut self) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let did_remove = {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    if let ElementPayload::Table {
                        rows,
                        cols,
                        cells,
                        row_heights,
                        header_rows,
                        merged_cells,
                        cell_formats,
                        ..
                    } = &mut elem.payload
                    {
                        if *rows > 1 {
                            *rows -= 1;
                            *header_rows = (*header_rows).min(*rows);
                            cells.pop();
                            if let Some(h) = row_heights.pop() {
                                elem.height = (elem.height - h).max(20.0);
                            }
                            let normalized =
                                table_ops::normalize_merges(*rows, *cols, merged_cells);
                            *merged_cells = normalized;
                            cell_formats.retain(|f| f.row < *rows && f.col < *cols);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if did_remove {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    crate::table_ops::refresh_auto_fit_row_heights(elem);
                }
                if let Some((tid, cr, _)) = self.editing_table_cell {
                    if tid == id {
                        let page = if self.doc.editing_master_page {
                            &self.doc.master_page
                        } else {
                            &self.doc.pages[self.doc.active_page_idx]
                        };
                        if let Some(elem) = page.elements.get(&id) {
                            if let ElementPayload::Table { rows, .. } = &elem.payload {
                                if cr >= *rows {
                                    self.editing_table_cell = None;
                                }
                            }
                        }
                    }
                }
                self.notify("Removed Table Row");
            }
        }
    }

    pub fn table_add_col(&mut self) {
        const MAX_TABLE_DIM: usize = 512;
        let Some(id) = self.selected_id else {
            return;
        };
        let at_limit = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            page.elements
                .get(&id)
                .map(|e| {
                    matches!(
                        &e.payload,
                        ElementPayload::Table { rows, cols, .. }
                            if *cols >= MAX_TABLE_DIM || *rows == 0 || *rows > MAX_TABLE_DIM
                    )
                })
                .unwrap_or(false)
        };
        if at_limit {
            self.notify("Table column limit reached (max 512 rows / 512 columns)");
            return;
        }
        self.snapshot_for_undo();
        let did_add = {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                if let ElementPayload::Table {
                    rows,
                    cols,
                    cells,
                    col_widths,
                    row_heights,
                    ..
                } = &mut elem.payload
                {
                    let r = *rows;
                    let c = *cols;
                    if r == 0 || c == 0 || r > MAX_TABLE_DIM || c >= MAX_TABLE_DIM {
                        false
                    } else {
                        cells.resize_with(r, || vec![String::new(); c]);
                        for row in cells.iter_mut() {
                            row.truncate(c);
                            row.resize(c, String::new());
                        }
                        col_widths.truncate(c);
                        col_widths.resize(c, 80.0_f32);
                        row_heights.truncate(r);
                        row_heights.resize(r, 26.0_f32);
                        *cols = c + 1;
                        for row in cells.iter_mut() {
                            row.push(String::new());
                        }
                        col_widths.push(80.0_f32);
                        elem.width += 80.0_f32;
                        true
                    }
                } else {
                    false
                }
            } else {
                false
            }
        };
        if did_add {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                crate::table_ops::refresh_auto_fit_row_heights(elem);
            }
            self.notify("Added Table Column");
        }
    }

    pub fn table_remove_col(&mut self) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let did_remove = {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    if let ElementPayload::Table {
                        rows,
                        cols,
                        cells,
                        col_widths,
                        merged_cells,
                        cell_formats,
                        ..
                    } = &mut elem.payload
                    {
                        if *cols > 1 {
                            *cols -= 1;
                            for r in cells.iter_mut() {
                                r.pop();
                            }
                            if let Some(w) = col_widths.pop() {
                                elem.width = (elem.width - w).max(40.0);
                            }
                            let normalized =
                                table_ops::normalize_merges(*rows, *cols, merged_cells);
                            *merged_cells = normalized;
                            cell_formats.retain(|f| f.row < *rows && f.col < *cols);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if did_remove {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    crate::table_ops::refresh_auto_fit_row_heights(elem);
                }
                if let Some((tid, _, cc)) = self.editing_table_cell {
                    if tid == id {
                        let page = if self.doc.editing_master_page {
                            &self.doc.master_page
                        } else {
                            &self.doc.pages[self.doc.active_page_idx]
                        };
                        if let Some(elem) = page.elements.get(&id) {
                            if let ElementPayload::Table { cols, .. } = &elem.payload {
                                if cc >= *cols {
                                    self.editing_table_cell = None;
                                }
                            }
                        }
                    }
                }
                self.notify("Removed Table Column");
            }
        }
    }

    pub fn toggle_crop_mode(&mut self) {
        self.is_crop_mode = !self.is_crop_mode;
        self.crop_aspect_lock = None;
        self.active_crop_handle = None;
        self.crop_initial_full_rect = None;
        self.notify(if self.is_crop_mode {
            "Crop Mode Active (Drag Handles)"
        } else {
            "Crop Mode Closed"
        });
    }

    pub fn toggle_selected_lock_aspect(&mut self) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let status = {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    if let ElementPayload::PictureFrame {
                        lock_aspect_ratio, ..
                    } = &mut elem.payload
                    {
                        *lock_aspect_ratio = !*lock_aspect_ratio;
                        Some(*lock_aspect_ratio)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(locked) = status {
                self.notify(if locked {
                    "Locked Aspect Ratio"
                } else {
                    "Unlocked Aspect Ratio (Free Scale)"
                });
            }
        }
    }

    pub fn reset_selected_crop(&mut self) {
        self.crop_aspect_lock = None;
        self.active_crop_handle = None;
        self.crop_initial_full_rect = None;
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let did_reset = {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    let base_rect = elem.rect();
                    if let ElementPayload::PictureFrame {
                        image_path,
                        crop,
                        effective_dpi,
                        flip_h,
                        flip_v,
                        ..
                    } = &mut elem.payload
                    {
                        // Crop offsets are stored relative to the unflipped image;
                        // use the same full-rect calculation as the crop UI so
                        // Reset Cropping also works for flipped pictures.
                        let full_rect =
                            crate::ui_canvas::picture_full_rect(base_rect, crop, *flip_h, *flip_v);
                        elem.x = full_rect.min.x;
                        elem.y = full_rect.min.y;
                        elem.width = full_rect.width();
                        elem.height = full_rect.height();
                        *crop = ImageCrop::default();
                        if let Some(ref p) = image_path {
                            if let Some((ow, oh)) = Self::fast_image_dimensions(p) {
                                *effective_dpi =
                                    calculate_effective_dpi(ow, oh, elem.width, elem.height, crop);
                            }
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if did_reset {
                self.preflight_issues = PreflightEngine::audit(&self.doc);
                self.notify("Reset Image Cropping to Full Dimensions");
            }
        }
    }

    /// Build the PDF job options from the live print setup (JPEG quality,
    /// experimental vector/tagged flags, document language, metadata). Page
    /// selection is passed separately.
    /// Load a custom RGB ICC profile for the PDF OutputIntent.
    pub fn load_custom_icc_output_intent(&mut self) -> bool {
        let Some(path) = crate::win32_media::open_icc_file_dialog() else {
            return false;
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.notify(format!("Could not read ICC profile: {}", error));
                return false;
            }
        };
        if !crate::pdf_export::rgb_icc_profile_valid(&bytes) {
            self.notify(
                "ICC profile must be a valid RGB profile (CMYK/Gray profiles are not supported)",
            );
            return false;
        }
        let name = std::path::Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Custom RGB ICC")
            .to_string();
        self.export_studio_custom_icc = Some(bytes);
        self.export_studio_custom_icc_name = Some(name.clone());
        self.notify(format!("Loaded custom RGB ICC OutputIntent: {}", name));
        true
    }

    /// Remove the custom RGB ICC OutputIntent profile.
    pub fn clear_custom_icc_output_intent(&mut self) -> bool {
        if self.export_studio_custom_icc.is_none() {
            return false;
        }
        self.export_studio_custom_icc = None;
        self.export_studio_custom_icc_name = None;
        self.notify("Removed custom RGB ICC OutputIntent");
        true
    }

    /// Load an RGB or CMYK ICC profile for the print-preview soft proof.
    pub fn load_soft_proof_icc(&mut self) -> bool {
        let Some(path) = crate::win32_media::open_soft_proof_icc_file_dialog() else {
            return false;
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.notify(format!("Could not read proof ICC profile: {}", error));
                return false;
            }
        };
        let Some(kind) = crate::pdf_export::soft_proof_icc_profile_kind(&bytes) else {
            self.notify("Proof ICC profile must be a valid RGB or CMYK profile");
            return false;
        };
        let name = std::path::Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Soft Proof ICC")
            .to_string();
        self.soft_proof_icc = Some(bytes);
        self.soft_proof_icc_name = Some(name.clone());
        self.soft_proof_icc_kind = Some(kind);
        self.soft_proof_icc_enabled = true;
        self.notify(format!("Loaded {} soft-proof ICC profile: {}", kind, name));
        true
    }

    /// Remove the print-preview soft-proof ICC profile.
    pub fn clear_soft_proof_icc(&mut self) -> bool {
        if self.soft_proof_icc.is_none() {
            return false;
        }
        self.soft_proof_icc = None;
        self.soft_proof_icc_name = None;
        self.soft_proof_icc_kind = None;
        self.soft_proof_icc_enabled = false;
        self.soft_proof_gamut_warning = false;
        self.notify("Removed soft-proof ICC profile");
        true
    }

    fn pdf_export_options(&self, page_indices: Option<Vec<usize>>) -> PdfExportOptions {
        let title = self
            .doc
            .title
            .trim()
            .trim_end_matches(".oxpub")
            .trim_end_matches(".pdf")
            .trim()
            .to_string();
        let title = if title.is_empty() {
            "Untitled".to_string()
        } else {
            title
        };
        let author = self
            .doc
            .author
            .clone()
            .filter(|a| !a.trim().is_empty())
            .or_else(|| {
                let a = self.author_name.trim();
                if a.is_empty() {
                    None
                } else {
                    Some(a.to_string())
                }
            });
        let grayscale = self.export_studio_grayscale;
        let tagged = self.print_setup_settings.pdf_tagged && !grayscale;
        PdfExportOptions {
            jpeg_quality: self.print_setup_settings.pdf_jpeg_quality.jpeg_quality(),
            // Tagged PDF is only produced by the vector builder; forcing vector
            // here makes a tagged request never fall back to an untagged raster
            // file even if the persisted settings are inconsistent.
            vector: (self.print_setup_settings.pdf_vector || tagged) && !grayscale,
            tagged,
            tagged_language: Some(self.print_setup_settings.pdf_language.clone()),
            page_indices,
            metadata_title: Some(title),
            metadata_author: author,
            metadata_creator: Some("Oxide Studio Publisher".to_string()),
            grayscale,
            srgb_output_intent: self.export_studio_srgb_intent,
            custom_output_intent_icc: self.export_studio_custom_icc.clone(),
            anchor_bookmarks: self.print_setup_settings.pdf_anchor_bookmarks,
        }
    }

    /// Layout-aware PDF export: OnePagePerSheet -> single-page builder honoring
    /// the print range; N-up/Booklet -> imposed-sheet builder combining all
    /// selected sheet indices via `build_nup_pdf_stream_with_options`.
    pub fn export_pdf_to_file(&mut self, open_after: bool) {
        self.start_pdf_export_job(PdfExportMode::LayoutAware, open_after);
    }

    /// Explicit "Export PDF (Single Pages)": forces the single-page builder even
    /// when the print layout is N-up/Booklet. When the layout is OnePagePerSheet
    /// the print range is honored (all / custom / current previewed page);
    /// otherwise all document pages are exported because a sheet range does not
    /// map to page indices.
    pub fn export_single_pages_pdf_to_file(&mut self, open_after: bool) {
        self.start_pdf_export_job(PdfExportMode::ForceSingle, open_after);
    }

    fn start_pdf_export_job(&mut self, mode: PdfExportMode, open_after: bool) {
        if self.job_active() {
            self.notify("A background job is already running");
            return;
        }
        if self.show_recovery_prompt {
            self.notify("Resolve the auto-save recovery prompt before exporting");
            return;
        }
        let _ = self.refresh_generated_tables_for_export();
        let layout = self.print_setup_settings.layout_mode;
        let use_nup = match mode {
            PdfExportMode::ForceSingle => false,
            PdfExportMode::ForceNup => true,
            PdfExportMode::LayoutAware => layout != PrintLayoutMode::OnePagePerSheet,
        };
        if self.print_setup_settings.pdf_tagged && use_nup {
            self.notify(
                "Tagged PDF is only supported for single-page vector exports (One page per sheet). Switch the layout or turn off Tagged PDF.",
            );
            return;
        }
        let mut page_indices: Option<Vec<usize>> = None;
        let mut sheet_count: Option<usize> = None;
        if use_nup {
            if !self.ensure_print_job_fits_document() {
                return;
            }
            let grid = self.print_setup_settings.calculate_grid(&self.doc);
            let sheets = match self
                .print_setup_settings
                .validate_page_range(grid.total_sheets)
            {
                Ok(sheets) if !sheets.is_empty() => sheets,
                Ok(_) => {
                    self.notify("No sheets selected in the page range");
                    return;
                }
                Err(err) => {
                    self.notify(format!("Invalid sheet range: {}", err));
                    return;
                }
            };
            sheet_count = Some(sheets.len());
        } else if layout == PrintLayoutMode::OnePagePerSheet {
            // Single-page export honors the print range (page count == sheet count).
            let total_pages = self.doc.pages.len().max(1);
            let pages = match self.print_setup_settings.validate_page_range(total_pages) {
                Ok(pages) if !pages.is_empty() => pages,
                Ok(_) => {
                    self.notify("No pages selected in the page range");
                    return;
                }
                Err(err) => {
                    self.notify(format!("Invalid page range: {}", err));
                    return;
                }
            };
            page_indices = Some(pages);
        }

        let raw_title = self
            .doc
            .title
            .trim()
            .trim_end_matches(".oxpub")
            .trim_end_matches(".pdf")
            .trim();
        let raw_title = if raw_title.is_empty() {
            "Untitled"
        } else {
            raw_title
        };
        let def_name = if use_nup {
            format!("{}_tiled.pdf", raw_title)
        } else {
            format!("{}.pdf", raw_title)
        };
        let Some(export_path) = save_pdf_file_dialog(&def_name) else {
            return;
        };

        let dpi = self
            .print_setup_settings
            .print_dpi
            .clamp(150.0_f32, 600.0_f32);
        // Single-page exports honor both the Print deck's crop-marks switch and
        // the print setup's mark setting; N-up reads settings inside the builder.
        let crop_marks = self.export_crop_marks || self.print_setup_settings.draw_crop_marks;
        let options = self.pdf_export_options(page_indices);
        let doc = self.doc.clone();
        let settings = self.print_setup_settings.clone();
        let job_title = if use_nup {
            "Exporting Imposed PDF"
        } else {
            "Exporting PDF"
        };
        let Some(reporter) = self.begin_job(JobKind::PdfExport, job_title, true) else {
            return;
        };
        let cancel = reporter.cancel_flag();
        let path_for_job = export_path.clone();
        let title_for_progress = job_title.to_string();
        std::thread::spawn(move || {
            let result = {
                let mut progress = |cur: usize, total: usize, stage: &str| {
                    reporter.progress(format!("{}: {}", title_for_progress, stage), cur, total);
                };
                if use_nup {
                    NativePdfExport::build_nup_pdf_stream_with_options(
                        &doc,
                        &settings,
                        &options,
                        &cancel,
                        &mut progress,
                    )
                } else {
                    NativePdfExport::build_pdf_stream_with_options(
                        &doc,
                        crop_marks,
                        dpi,
                        &options,
                        &cancel,
                        &mut progress,
                    )
                }
            };
            match result {
                Ok(bytes) => {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        reporter.finish(JobOutcome::Cancelled);
                        return;
                    }
                    match atomic_write_file(&path_for_job, &bytes) {
                        Ok(()) => {
                            let sz_kb = bytes.len() as f32 / 1024.0_f32;
                            let summary = if use_nup {
                                format!(
                                    "Exported {} sheet(s) to PDF ({} DPI): {} ({:.1} KB)",
                                    sheet_count.unwrap_or(1),
                                    dpi.round(),
                                    path_for_job,
                                    sz_kb
                                )
                            } else {
                                format!(
                                    "Saved PDF ({} DPI): {} ({:.1} KB)",
                                    dpi.round(),
                                    path_for_job,
                                    sz_kb
                                )
                            };
                            reporter.finish(JobOutcome::Pdf {
                                path: path_for_job,
                                open_after,
                                summary,
                            });
                        }
                        Err(err) => {
                            reporter
                                .finish(JobOutcome::Failed(format!("Failed to save PDF: {}", err)));
                        }
                    }
                }
                Err(err) => reporter.finish(crate::jobs::cancelled_or_failed(err)),
            }
        });
    }

    pub fn open_print_setup_dialog(&mut self) {
        self.print_preview_sheet_idx = 0;
        self.print_preview_tex = None;
        let total_pages = self.doc.pages.len().max(1);
        self.print_setup_settings.source_page_idx =
            self.doc.active_page_idx.min(total_pages.saturating_sub(1));

        // Print Setup is adapted once when a document with no saved setup is
        // created/opened (see `adapt_print_setup_for_document`). Opening the
        // dialog must not reset the user's session choices.
        let grid = self.print_setup_settings.calculate_grid(&self.doc);
        if self.print_setup_settings.copies_count == 0 {
            self.print_setup_settings.copies_count = grid.tiles_per_sheet.max(1);
        }
        if !self.print_setup_settings.print_all_pages
            && self.print_setup_settings.page_range_text.trim().is_empty()
        {
            self.print_setup_settings.page_range_text = format!("1-{}", grid.total_sheets.max(1));
        }
        self.print_preview_sheet_idx = self
            .print_preview_sheet_idx
            .min(grid.total_sheets.saturating_sub(1));
        self.show_print_setup_dialog = true;
    }

    /// Explicit "Export Tiled/Imposed PDF": forces the N-up/sheet builder (the
    /// current layout, including Booklet) and always opens the result.
    pub fn export_nup_pdf_to_file(&mut self) {
        self.start_pdf_export_job(PdfExportMode::ForceNup, true);
    }

    /// v1.3 CSV data merge: export one PDF per CSV row. Each row is represented
    /// by a clone of the document with `csv_rows = vec![row]`; current print
    /// settings/PDF options are honored. Files are written atomically into
    /// `<csv parent>/_merge` (or Documents/oxide_merge_<timestamp> when no CSV
    /// source path is known). Progress/cancel are per row; failures do not abort
    /// the remaining rows and are reported in the outcome.
    pub fn start_csv_batch_export(&mut self) {
        if self.job_active() {
            self.notify("A background job is already running");
            return;
        }
        if self.show_recovery_prompt {
            self.notify("Resolve the auto-save recovery prompt before starting a batch export");
            return;
        }
        if self.doc.csv_rows.is_empty() {
            self.notify("Load a CSV with at least one data row before starting a batch export");
            return;
        }
        if let Err(err) = self.doc.validate_for_save() {
            self.notify(format!("Cannot start batch export: {}", err));
            return;
        }
        let layout = self.print_setup_settings.layout_mode;
        let use_nup = layout != PrintLayoutMode::OnePagePerSheet;
        if self.print_setup_settings.pdf_tagged && use_nup {
            self.notify(
                "Tagged PDF is only supported for single-page vector exports (One page per sheet). Switch the layout or turn off Tagged PDF.",
            );
            return;
        }
        let mut page_indices: Option<Vec<usize>> = None;
        if use_nup {
            if !self.ensure_print_job_fits_document() {
                return;
            }
            let grid = self.print_setup_settings.calculate_grid(&self.doc);
            match self
                .print_setup_settings
                .validate_page_range(grid.total_sheets)
            {
                Ok(sheets) if !sheets.is_empty() => {}
                Ok(_) => {
                    self.notify("No sheets selected in the page range");
                    return;
                }
                Err(err) => {
                    self.notify(format!("Invalid sheet range: {}", err));
                    return;
                }
            }
        } else {
            let total_pages = self.doc.pages.len().max(1);
            match self.print_setup_settings.validate_page_range(total_pages) {
                Ok(pages) if !pages.is_empty() => page_indices = Some(pages),
                Ok(_) => {
                    self.notify("No pages selected in the page range");
                    return;
                }
                Err(err) => {
                    self.notify(format!("Invalid page range: {}", err));
                    return;
                }
            }
        }

        let timestamp = crate::jobs::utc_timestamp_compact();
        let row_count = self.doc.csv_rows.len();
        let plan =
            crate::jobs::plan_csv_batch(self.csv_source_path.as_deref(), row_count, &timestamp);
        let output_dir = plan.output_dir.clone();
        let output_dir_display = output_dir.clone();
        let filenames = plan.filenames.clone();
        let csv_source_path = self.csv_source_path.clone();
        let dpi = self
            .print_setup_settings
            .print_dpi
            .clamp(150.0_f32, 600.0_f32);
        let crop_marks = self.export_crop_marks || self.print_setup_settings.draw_crop_marks;
        let options = self.pdf_export_options(page_indices);
        let doc = self.doc.clone();
        let settings = self.print_setup_settings.clone();
        let title = format!("Batch Export ({} row(s))", row_count);
        let Some(reporter) = self.begin_job(JobKind::BatchMerge, title, true) else {
            return;
        };
        let cancel = reporter.cancel_flag();
        std::thread::spawn(move || {
            if let Err(err) = std::fs::create_dir_all(&output_dir) {
                reporter.finish(JobOutcome::Failed(format!(
                    "Could not create output folder {}: {}",
                    output_dir, err
                )));
                return;
            }
            let rows = doc.csv_rows.clone();
            let total = rows.len();
            let mut files = 0usize;
            let mut failures: Vec<String> = Vec::new();
            let mut noop_progress = |_cur: usize, _total: usize, _stage: &str| {};
            for (idx, row) in rows.into_iter().enumerate() {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    reporter.finish(JobOutcome::Cancelled);
                    return;
                }
                reporter.progress(format!("Exporting row {}/{}", idx + 1, total), idx, total);
                let fname = filenames.get(idx).cloned().unwrap_or_else(|| {
                    crate::jobs::batch_row_filename(csv_source_path.as_deref(), idx)
                });
                let mut row_doc = doc.clone();
                row_doc.csv_rows = vec![row];
                let result = if use_nup {
                    NativePdfExport::build_nup_pdf_stream_with_options(
                        &row_doc,
                        &settings,
                        &options,
                        &cancel,
                        &mut noop_progress,
                    )
                } else {
                    NativePdfExport::build_pdf_stream_with_options(
                        &row_doc,
                        crop_marks,
                        dpi,
                        &options,
                        &cancel,
                        &mut noop_progress,
                    )
                };
                match result {
                    Ok(bytes) => {
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            reporter.finish(JobOutcome::Cancelled);
                            return;
                        }
                        let path = std::path::Path::new(&output_dir).join(&fname);
                        match atomic_write_file(&path, &bytes) {
                            Ok(()) => files += 1,
                            Err(err) => failures.push(format!("{}: {}", fname, err)),
                        }
                    }
                    Err(err) => {
                        if crate::jobs::is_cancel_error(&err) {
                            reporter.finish(JobOutcome::Cancelled);
                            return;
                        }
                        failures.push(format!("{}: {}", fname, err));
                    }
                }
                reporter.progress(
                    format!("Finished row {}/{}", idx + 1, total),
                    idx + 1,
                    total,
                );
            }
            reporter.finish(JobOutcome::Batch {
                folder: output_dir,
                files,
                failures,
            });
        });
        self.notify(format!(
            "Starting data-merge export of {} row(s) into {}...",
            row_count, output_dir_display
        ));
    }

    pub fn print_nup_document(&mut self) {
        if self.job_active() {
            self.notify("A background job is already running");
            return;
        }
        if self.show_recovery_prompt {
            self.notify("Resolve the auto-save recovery prompt before printing");
            return;
        }
        let _ = self.refresh_generated_tables_for_export();
        if !self.ensure_print_job_fits_document() {
            return;
        }
        let grid = self.print_setup_settings.calculate_grid(&self.doc);
        let target_sheets = match self
            .print_setup_settings
            .validate_page_range(grid.total_sheets)
        {
            Ok(sheets) if !sheets.is_empty() => sheets,
            Ok(_) => {
                self.notify("No sheets selected in the page range");
                return;
            }
            Err(err) => {
                self.notify(format!("Invalid sheet range: {}", err));
                return;
            }
        };
        let job_copies = self.print_setup_settings.print_job_copies.clamp(1, 999);

        #[cfg(target_os = "windows")]
        {
            let owner_hwnd = active_window_hwnd();
            let mut pd: PRINTDLGW = unsafe { std::mem::zeroed() };
            pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
            pd.hwndOwner = owner_hwnd as *mut std::ffi::c_void;
            pd.Flags = 0x00000400 /* PD_RETURNDEFAULT */;
            let _ = unsafe { PrintDlgW(&mut pd) };

            let mut paper_substituted = false;
            // Patch driver-native DEVMODEW (dmOrientation + dmPaperSize / custom dimensions + dmCopies)
            if !pd.hDevMode.is_null() {
                let target_fmt = self.print_setup_settings.target_paper.normalize_standard();
                let sheet_dim = target_fmt.dimensions_pt();
                let is_landscape = sheet_dim.x > sheet_dim.y;
                let short_mm10 =
                    ((sheet_dim.x.min(sheet_dim.y) / POINTS_PER_MM) * 10.0_f32).round() as i32;
                let long_mm10 =
                    ((sheet_dim.x.max(sheet_dim.y) / POINTS_PER_MM) * 10.0_f32).round() as i32;

                let driver_lookup =
                    unsafe { find_printer_paper_id_for_size(pd.hDevNames, short_mm10, long_mm10) };
                let fallback_paper: i16 = match target_fmt {
                    PageFormat::LetterPortrait | PageFormat::LetterLandscape => 1, // DMPAPER_LETTER
                    PageFormat::Tabloid => 3, // DMPAPER_TABLOID
                    PageFormat::LegalPortrait | PageFormat::LegalLandscape => 5, // DMPAPER_LEGAL (8.5 x 14 in)
                    PageFormat::A3Portrait | PageFormat::A3Landscape => 8,       // DMPAPER_A3
                    PageFormat::A4Portrait | PageFormat::A4Landscape => 9,       // DMPAPER_A4
                    PageFormat::FolioPortrait | PageFormat::FolioLandscape => 14, // DMPAPER_FOLIO (8.5 x 13 in)
                    _ => 256,                                                     // DMPAPER_USER
                };

                let dm_ptr = unsafe { GlobalLock(pd.hDevMode) as *mut u8 };
                if !dm_ptr.is_null() {
                    let dm_orient: i16 = if is_landscape {
                        2 /* DMORIENT_LANDSCAPE */
                    } else {
                        1 /* DMORIENT_PORTRAIT */
                    };
                    let dm_copies: i16 =
                        self.print_setup_settings.print_job_copies.clamp(1, 999) as i16;
                    unsafe {
                        // Clear stale DM_FORMNAME (0x10000), DM_PAPERLENGTH (0x4), DM_PAPERWIDTH (0x8)
                        // and force DM_SCALE (0x10) at 100% so the driver does not shrink the sheet.
                        let base_fields = (std::ptr::read_unaligned(dm_ptr.add(72) as *const u32)
                            & !(0x0001_0000 | 0x0000_0004 | 0x0000_0008))
                            | 0x0000_0010;
                        std::ptr::write_unaligned(dm_ptr.add(84) as *mut i16, 100);

                        match driver_lookup {
                            PrinterPaperLookup::Matched(driver_paper_id) => {
                                std::ptr::write_unaligned(
                                    dm_ptr.add(72) as *mut u32,
                                    base_fields | 0x0000_0001 | 0x0000_0002 | 0x0000_0100, // DM_ORIENTATION | DM_PAPERSIZE | DM_COPIES
                                );
                                std::ptr::write_unaligned(dm_ptr.add(76) as *mut i16, dm_orient);
                                std::ptr::write_unaligned(
                                    dm_ptr.add(78) as *mut i16,
                                    driver_paper_id,
                                );
                                std::ptr::write_unaligned(dm_ptr.add(86) as *mut i16, dm_copies);
                            }
                            PrinterPaperLookup::NotInDriverTable => {
                                // Driver has no native form matching this size: request user-defined dimensions in 0.1 mm
                                std::ptr::write_unaligned(
                                    dm_ptr.add(72) as *mut u32,
                                    base_fields
                                        | 0x0000_0001
                                        | 0x0000_0002
                                        | 0x0000_0004
                                        | 0x0000_0008
                                        | 0x0000_0100,
                                );
                                std::ptr::write_unaligned(dm_ptr.add(76) as *mut i16, dm_orient);
                                std::ptr::write_unaligned(dm_ptr.add(78) as *mut i16, 256i16); // DMPAPER_USER
                                std::ptr::write_unaligned(
                                    dm_ptr.add(80) as *mut i16,
                                    long_mm10.clamp(500, 32767) as i16,
                                ); // dmPaperLength
                                std::ptr::write_unaligned(
                                    dm_ptr.add(82) as *mut i16,
                                    short_mm10.clamp(500, 32767) as i16,
                                ); // dmPaperWidth
                                std::ptr::write_unaligned(dm_ptr.add(86) as *mut i16, dm_copies);
                            }
                            PrinterPaperLookup::QueryFailed => {
                                paper_substituted = true;
                                let use_custom_dims = matches!(
                                    target_fmt,
                                    PageFormat::FolioPortrait
                                        | PageFormat::FolioLandscape
                                        | PageFormat::PvcIdSheet
                                        | PageFormat::PvcIdSheetLandscape
                                        | PageFormat::Custom { .. }
                                );
                                let mut fields =
                                    base_fields | 0x0000_0001 | 0x0000_0002 | 0x0000_0100;
                                if use_custom_dims {
                                    fields |= 0x0000_0004 | 0x0000_0008;
                                    std::ptr::write_unaligned(
                                        dm_ptr.add(80) as *mut i16,
                                        long_mm10.clamp(500, 32767) as i16,
                                    );
                                    std::ptr::write_unaligned(
                                        dm_ptr.add(82) as *mut i16,
                                        short_mm10.clamp(500, 32767) as i16,
                                    );
                                }
                                std::ptr::write_unaligned(dm_ptr.add(72) as *mut u32, fields);
                                std::ptr::write_unaligned(dm_ptr.add(76) as *mut i16, dm_orient);
                                std::ptr::write_unaligned(
                                    dm_ptr.add(78) as *mut i16,
                                    fallback_paper,
                                );
                                std::ptr::write_unaligned(dm_ptr.add(86) as *mut i16, dm_copies);
                            }
                        }
                        GlobalUnlock(pd.hDevMode);
                    }
                }
            }

            let max_page_u32 = grid.total_sheets.max(1).min(u32::MAX as usize) as u32;
            let mut page_ranges = [PRINTPAGERANGE {
                nFromPage: 1,
                nToPage: max_page_u32,
            }];
            let mut callback = PrintDialogCallback::new(job_copies as u32);
            let mut pd_ex: PRINTDLGEXW = unsafe { std::mem::zeroed() };
            pd_ex.lStructSize = std::mem::size_of::<PRINTDLGEXW>() as u32;
            pd_ex.hwndOwner = owner_hwnd as *mut std::ffi::c_void;
            pd_ex.hDevMode = pd.hDevMode;
            pd_ex.hDevNames = pd.hDevNames;
            pd_ex.Flags = 0x00000100 /* PD_RETURNDC */
                | 0x00040000 /* PD_USEDEVMODECOPIESANDCOLLATE */
                | 0x00000004 /* PD_NOSELECTION */
                | 0x00080000 /* PD_DISABLEPRINTTOFILE */
                | 0x01000000 /* PD_EXCLUSIONFLAGS */;
            pd_ex.ExclusionFlags = 0x0000_1100; // PD_EXCL_COPIESANDCOLLATE (DM_COPIES | DM_COLLATE)
            pd_ex.nPageRanges = 1;
            pd_ex.nMaxPageRanges = 1;
            pd_ex.lpPageRanges = page_ranges.as_mut_ptr();
            pd_ex.nMinPage = 1;
            pd_ex.nMaxPage = max_page_u32;
            pd_ex.nCopies = job_copies as u32;
            pd_ex.lpCallback = callback.as_unknown();
            pd_ex.nStartPage = 0xFFFF_FFFF_u32; // START_PAGE_GENERAL
            let mut hr = unsafe { PrintDlgExW(&mut pd_ex) };
            if hr != 0 {
                // Prefer the modern Print property sheet even if a configuration rejects
                // the callback object. Retry PrintDlgEx without the callback before
                // considering the legacy PrintDlgW fallback.
                pd_ex.lpCallback = std::ptr::null_mut();
                pd_ex.dwResultAction = 0;
                pd_ex.nPageRanges = 1;
                pd_ex.lpPageRanges = page_ranges.as_mut_ptr();
                hr = unsafe { PrintDlgExW(&mut pd_ex) };
            }
            let mut result_action = if hr == 0 { pd_ex.dwResultAction } else { 0 };
            let mut copies_were_user_edited = callback.copies_were_user_edited();

            if hr != 0 {
                // PrintDlgEx is unavailable on some configurations. Fall back to the older
                // PrintDlg dialog so Print never becomes a silent no-op, then let the
                // copy-count safety net below apply the app value.
                let max_page_u16 = grid.total_sheets.max(1).min(u16::MAX as usize) as u16;
                pd.Flags = 0x00000100 /* PD_RETURNDC */
                    | 0x00040000 /* PD_USEDEVMODECOPIESANDCOLLATE */
                    | 0x00000004 /* PD_NOSELECTION */
                    | 0x00080000 /* PD_DISABLEPRINTTOFILE */;
                pd.nMinPage = 1;
                pd.nMaxPage = max_page_u16;
                pd.nFromPage = 1;
                pd.nToPage = max_page_u16;
                pd.nCopies = job_copies as u16;
                if unsafe { PrintDlgW(&mut pd) } == 0 {
                    let error = unsafe { CommDlgExtendedError() };
                    unsafe {
                        if !pd.hDevMode.is_null() {
                            GlobalFree(pd.hDevMode);
                        }
                        if !pd.hDevNames.is_null() {
                            GlobalFree(pd.hDevNames);
                        }
                    }
                    if error != 0 {
                        self.notify(format!(
                            "Print Error: Windows print dialog failed (0x{:04X})",
                            error
                        ));
                    }
                    return;
                }
                result_action = 1;
                copies_were_user_edited = false;
            } else {
                // PrintDlgEx uses the handles supplied in PRINTDLGEXW; transfer the final values
                // back to the PRINTDLG used for cleanup and the spool job.
                pd.hDevMode = pd_ex.hDevMode;
                pd.hDevNames = pd_ex.hDevNames;
                pd.hDC = pd_ex.hDC;
                pd.Flags = pd_ex.Flags;
                if pd_ex.nPageRanges > 0 {
                    pd.nFromPage = page_ranges[0].nFromPage.min(u16::MAX as u32) as u16;
                    pd.nToPage = page_ranges[0].nToPage.min(u16::MAX as u32) as u16;
                } else {
                    pd.nFromPage = 1;
                    pd.nToPage = max_page_u32.min(u16::MAX as u32) as u16;
                }
                pd.nCopies = pd_ex.nCopies.min(u16::MAX as u32) as u16;
            }

            if result_action != 1 {
                // PD_RESULT_PRINT is 1. Cancel/Apply must not start a print job.
                unsafe {
                    if !pd.hDevMode.is_null() {
                        GlobalFree(pd.hDevMode);
                    }
                    if !pd.hDevNames.is_null() {
                        GlobalFree(pd.hDevNames);
                    }
                }
                return;
            }

            if pd.hDC.is_null() {
                unsafe {
                    if !pd.hDevMode.is_null() {
                        GlobalFree(pd.hDevMode);
                    }
                    if !pd.hDevNames.is_null() {
                        GlobalFree(pd.hDevNames);
                    }
                }
                self.notify("Print Error: Failed to obtain printer device context");
                return;
            }

            let mut hdc = pd.hDC;

            // The user may have changed the copy count in the native Print
            // dialog; read the final DM_COPIES for an accurate notification.
            let mut reported_copies = job_copies;
            if !pd.hDevMode.is_null() {
                unsafe {
                    let dm_ptr = GlobalLock(pd.hDevMode) as *const u8;
                    if !dm_ptr.is_null() {
                        let dm_copies = std::ptr::read_unaligned(dm_ptr.add(86) as *const i16);
                        if dm_copies >= 1 {
                            reported_copies = dm_copies as usize;
                        }
                        GlobalUnlock(pd.hDevMode);
                    }
                }
            }

            // Driver presets (for example "CTO Stickers - Panlabas") carry their own
            // dmCopies value and can reset the native Copies edit to 1 even when the
            // user does not switch printers. If that happened, reapply the app's
            // Copies of print job to the DEVMODE and the existing printer DC before
            // spooling. Deliberate non-1 choices in the native dialog are preserved.
            if !copies_were_user_edited && reported_copies != job_copies && !pd.hDevMode.is_null() {
                unsafe {
                    let dm_ptr = GlobalLock(pd.hDevMode) as *mut u8;
                    if !dm_ptr.is_null() {
                        let fields = std::ptr::read_unaligned(dm_ptr.add(72) as *const u32);
                        std::ptr::write_unaligned(
                            dm_ptr.add(72) as *mut u32,
                            fields | 0x0000_0100, // DM_COPIES
                        );
                        std::ptr::write_unaligned(
                            dm_ptr.add(86) as *mut i16,
                            job_copies.clamp(1, 999) as i16,
                        );
                        let reset = ResetDCW(hdc, dm_ptr as *const std::ffi::c_void);
                        GlobalUnlock(pd.hDevMode);
                        if !reset.is_null() {
                            hdc = reset;
                            reported_copies = job_copies;
                        }
                    }
                }
            }

            // Keep physical output at 1:1 even if the printer preset or native dialog
            // changed the driver's scale percentage.
            if !pd.hDevMode.is_null() {
                unsafe {
                    let dm_ptr = GlobalLock(pd.hDevMode) as *mut u8;
                    if !dm_ptr.is_null() {
                        let fields = std::ptr::read_unaligned(dm_ptr.add(72) as *const u32);
                        let scale = std::ptr::read_unaligned(dm_ptr.add(84) as *const i16);
                        if fields & 0x0000_0010 == 0 || scale != 100 {
                            std::ptr::write_unaligned(
                                dm_ptr.add(72) as *mut u32,
                                fields | 0x0000_0010,
                            );
                            std::ptr::write_unaligned(dm_ptr.add(84) as *mut i16, 100);
                            let reset = ResetDCW(hdc, dm_ptr as *const std::ffi::c_void);
                            if !reset.is_null() {
                                hdc = reset;
                            }
                        }
                        GlobalUnlock(pd.hDevMode);
                    }
                }
            }

            // Check if user selected custom page range in the native Windows Print Dialog
            let sheets_to_print: Vec<usize> = if (pd.Flags & 0x00000002/* PD_PAGENUMS */) != 0 {
                let from = (pd.nFromPage as usize).saturating_sub(1);
                let to = (pd.nToPage as usize).min(grid.total_sheets);
                if from < to {
                    (from..to).collect()
                } else {
                    target_sheets.clone()
                }
            } else {
                target_sheets.clone()
            };

            // Copies are owned by the printer driver: PD_USEDEVMODECOPIESANDCOLLATE
            // + DM_COPIES (patched above) make the spooler duplicate each sheet.
            // We therefore spool each physical sheet exactly once. StartDoc is
            // deliberately NOT called here: the worker owns the print job and
            // calls StartDoc exactly once on the DC it receives.

            // Print at actual size. The raster image is sized from the printer's
            // device resolution and placed at 1:1 on the physical page; it is
            // never scaled down to fit the printable area. DC coordinates start
            // at the printable-area origin, so PHYSICALOFFSETX/Y are subtracted
            // when converting physical-page coordinates to DC coordinates.
            let horz_res = unsafe {
                GetDeviceCaps(hdc, 8 /* HORZRES */)
            };
            let vert_res = unsafe {
                GetDeviceCaps(hdc, 10 /* VERTRES */)
            };
            let dpi_x = unsafe {
                GetDeviceCaps(hdc, 88 /* LOGPIXELSX */)
            };
            let dpi_y = unsafe {
                GetDeviceCaps(hdc, 90 /* LOGPIXELSY */)
            };
            let physical_w = unsafe {
                GetDeviceCaps(hdc, 110 /* PHYSICALWIDTH */)
            };
            let physical_h = unsafe {
                GetDeviceCaps(hdc, 111 /* PHYSICALHEIGHT */)
            };
            let physical_offset_x = unsafe {
                GetDeviceCaps(hdc, 112 /* PHYSICALOFFSETX */)
            };
            let physical_offset_y = unsafe {
                GetDeviceCaps(hdc, 113 /* PHYSICALOFFSETY */)
            };
            let dpi_x = if dpi_x > 0 { dpi_x as f32 } else { 96.0_f32 };
            let dpi_y = if dpi_y > 0 { dpi_y as f32 } else { 96.0_f32 };
            let exact_w = (grid.sheet_dim.x / POINTS_PER_INCH * dpi_x)
                .round()
                .max(1.0_f32) as i32;
            let exact_h = (grid.sheet_dim.y / POINTS_PER_INCH * dpi_y)
                .round()
                .max(1.0_f32) as i32;
            let (dest_x, dest_y, dest_w, dest_h) = actual_size_print_destination(
                exact_w,
                exact_h,
                physical_w,
                physical_h,
                physical_offset_x,
                physical_offset_y,
            );
            let clipped_to_printable =
                (horz_res > 0 && exact_w > horz_res) || (vert_res > 0 && exact_h > vert_res);

            let dpi = self
                .print_setup_settings
                .print_dpi
                .clamp(150.0_f32, 600.0_f32);
            let doc_for_job = self.doc.clone();
            let settings_for_job = self.print_setup_settings.clone();
            let Some(reporter) = self.begin_job(JobKind::Print, "Printing", true) else {
                unsafe {
                    DeleteDC(hdc);
                    if !pd.hDevMode.is_null() {
                        GlobalFree(pd.hDevMode);
                    }
                    if !pd.hDevNames.is_null() {
                        GlobalFree(pd.hDevNames);
                    }
                }
                return;
            };
            let cancel = reporter.cancel_flag();
            let hdc_raw = hdc as usize;
            // The printer DC and its DEVMODE/DEVNAMES handles were created on the
            // UI thread. The worker takes sole ownership of the DC from here (it is
            // used by one thread at a time and is freed with DeleteDC by the
            // worker); driver metadata handles are released now on the UI thread.
            unsafe {
                if !pd.hDevMode.is_null() {
                    GlobalFree(pd.hDevMode);
                }
                if !pd.hDevNames.is_null() {
                    GlobalFree(pd.hDevNames);
                }
            }
            let sheets_job = sheets_to_print;
            let dest = (dest_x, dest_y, dest_w, dest_h);
            let reported_copies_job = reported_copies;
            let clipped_job = clipped_to_printable;
            let substituted_job = paper_substituted;
            let title_job = if self.doc.title.is_empty() {
                "Oxide Studio Publisher".to_string()
            } else {
                self.doc.title.clone()
            };
            std::thread::spawn(move || {
                let hdc = hdc_raw as *mut std::ffi::c_void;
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    unsafe {
                        DeleteDC(hdc);
                    }
                    reporter.finish(JobOutcome::Cancelled);
                    return;
                }
                let doc_name_wide: Vec<u16> = format!("{}\0", title_job).encode_utf16().collect();
                let doc_info = DOCINFOW {
                    cbSize: std::mem::size_of::<DOCINFOW>() as i32,
                    lpszDocName: doc_name_wide.as_ptr(),
                    lpszOutput: std::ptr::null(),
                    lpszDatatype: std::ptr::null(),
                    fwType: 0,
                };
                let start_doc_res = unsafe { StartDocW(hdc, &doc_info) };
                if start_doc_res <= 0 {
                    unsafe {
                        DeleteDC(hdc);
                    }
                    reporter.finish(JobOutcome::Failed(
                        "Could not initialize print job in Windows Spooler".to_string(),
                    ));
                    return;
                }
                let (dest_x, dest_y, dest_w, dest_h) = dest;
                let mut spooled_ok = 0usize;
                let mut spooled_err = 0usize;
                let mut cancelled = false;
                let total_sheets = sheets_job.len();
                for (i, &s_idx) in sheets_job.iter().enumerate() {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        cancelled = true;
                        break;
                    }
                    reporter.progress(
                        format!("Spooling sheet {}/{}", i + 1, total_sheets),
                        i,
                        total_sheets,
                    );
                    if unsafe { StartPage(hdc) } <= 0 {
                        spooled_err += 1;
                        continue;
                    }
                    let mut sheet_ok = false;
                    if let Some((w_px, h_px, rgb_bytes)) =
                        NativePageRasterizer::render_sheet_layout_to_rgb(
                            &doc_for_job,
                            &settings_for_job,
                            s_idx,
                            dpi,
                            true,
                        )
                    {
                        let expected_len = (w_px as usize)
                            .saturating_mul(h_px as usize)
                            .saturating_mul(3);
                        if w_px > 0 && h_px > 0 && rgb_bytes.len() >= expected_len {
                            let row_stride = (w_px as usize * 3).div_ceil(4) * 4;
                            let mut bgr_data = vec![0u8; row_stride.saturating_mul(h_px as usize)];
                            for y in 0..h_px as usize {
                                let src_y = h_px as usize - 1 - y; // bottom-up
                                let src_row = src_y * (w_px as usize) * 3;
                                let dst_row = y * row_stride;
                                for x in 0..w_px as usize {
                                    let s_i = src_row + x * 3;
                                    let d_i = dst_row + x * 3;
                                    bgr_data[d_i] = rgb_bytes[s_i + 2]; // B
                                    bgr_data[d_i + 1] = rgb_bytes[s_i + 1]; // G
                                    bgr_data[d_i + 2] = rgb_bytes[s_i]; // R
                                }
                            }

                            let bmi = BITMAPINFO {
                                bmiHeader: BITMAPINFOHEADER {
                                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                    biWidth: w_px as i32,
                                    biHeight: h_px as i32, // Positive = bottom-up DIB (universally supported by all Windows drivers)
                                    biPlanes: 1,
                                    biBitCount: 24,
                                    biCompression: 0, // BI_RGB
                                    biSizeImage: (row_stride * h_px as usize) as u32,
                                    biXPelsPerMeter: 0,
                                    biYPelsPerMeter: 0,
                                    biClrUsed: 0,
                                    biClrImportant: 0,
                                },
                                bmiColors: [0],
                            };

                            let dib_res = unsafe {
                                StretchDIBits(
                                    hdc,
                                    dest_x,
                                    dest_y,
                                    dest_w,
                                    dest_h,
                                    0,
                                    0,
                                    w_px as i32,
                                    h_px as i32,
                                    bgr_data.as_ptr() as *const std::ffi::c_void,
                                    &bmi,
                                    0,          // DIB_RGB_COLORS
                                    0x00CC0020, // SRCCOPY
                                )
                            };
                            sheet_ok = dib_res > 0;
                        }
                    }
                    let ep_res = unsafe { EndPage(hdc) };
                    if sheet_ok && ep_res > 0 {
                        spooled_ok += 1;
                    } else {
                        spooled_err += 1;
                    }
                }

                let end_doc_res = if cancelled {
                    // Discard the partially spooled job instead of flushing the
                    // already-started pages to the printer.
                    unsafe {
                        AbortDoc(hdc);
                    }
                    0
                } else {
                    unsafe { EndDoc(hdc) }
                };
                unsafe {
                    DeleteDC(hdc);
                }
                if cancelled {
                    reporter.finish(JobOutcome::Cancelled);
                    return;
                }
                let mut msg = if spooled_err == 0 && end_doc_res > 0 {
                    format!(
                        "Sent {} sheet(s) × {} {} to printer (driver-managed copies)",
                        spooled_ok,
                        reported_copies_job,
                        if reported_copies_job == 1 {
                            "copy"
                        } else {
                            "copies"
                        }
                    )
                } else {
                    format!(
                        "Printer Spooler Warning: {} sheet(s) succeeded, {} failed{}",
                        spooled_ok,
                        spooled_err,
                        if end_doc_res <= 0 {
                            " (EndDoc failed)"
                        } else {
                            ""
                        }
                    )
                };
                if clipped_job {
                    msg.push_str(" [actual size; printer margins may clip sheet edges]");
                }
                if substituted_job {
                    msg.push_str(" [printer driver paper substitution]");
                }
                reporter.finish(JobOutcome::Print { message: msg });
            });
        }

        #[cfg(not(target_os = "windows"))]
        {
            let pdf_bytes = match NativePdfExport::build_nup_pdf_stream(
                &self.doc,
                &self.print_setup_settings,
            ) {
                Ok(bytes) => bytes,
                Err(err) => {
                    self.notify(format!("Print Failed: {}", err));
                    return;
                }
            };
            let raw_title = self
                .doc
                .title
                .trim_end_matches(".oxpub")
                .trim_end_matches(".pdf")
                .replace(|c: char| !c.is_alphanumeric() && c != '_' && c != '-', "_");
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let print_path = std::env::temp_dir()
                .join(format!("oxide_tiled_print_{}_{}.pdf", raw_title, timestamp));
            if let Err(err) = atomic_write_file(&print_path, &pdf_bytes) {
                self.notify(format!("Print Failed: {}", err));
                return;
            }
            let path_str = print_path.to_string_lossy().to_string();
            match std::process::Command::new("lp").arg(&path_str).spawn() {
                Ok(_) => self.notify(format!(
                    "Sent {} sheet(s) to CUPS lp ({} copy/copies requested by print settings)",
                    target_sheets.len(),
                    job_copies
                )),
                Err(err) => self.notify(format!("Print Failed: could not run lp: {}", err)),
            }
        }
    }

    pub fn print_document(&mut self) {
        let _ = self.refresh_generated_tables_for_export();
        self.open_print_setup_dialog();
    }

    // ========================================================================
    // NATIVE IMAGE LOADER, PICKER & TEXTURE CACHE
    // ========================================================================

    pub fn apply_sheet_imposition(&mut self) {
        let Some(id) = self.selected_id else {
            self.notify("Select a Picture Frame first to impose onto a sheet");
            return;
        };
        let src_info = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            match page.elements.get(&id) {
                Some(elem) => match &elem.payload {
                    ElementPayload::PictureFrame {
                        image_path: Some(p),
                        ..
                    } => Some((p.clone(), elem.clone())),
                    _ => None,
                },
                None => None,
            }
        };
        let Some((mut img_path, template_elem)) = src_info else {
            self.notify("Selected element must be a Picture Frame with an image");
            return;
        };

        if let SheetBackdropChoice::Backdrop(bg) = self.sheet_imposition_cfg.backdrop {
            match remove_background_onnx(&img_path, bg) {
                Ok(processed) => img_path = processed,
                Err(err) => {
                    self.notify(err);
                    return;
                }
            }
        }

        let cfg = &self.sheet_imposition_cfg;
        let sheet_w_pt = cfg.unit.to_pt(cfg.sheet_w).max(36.0_f64) as f32;
        let sheet_h_pt = cfg.unit.to_pt(cfg.sheet_h).max(36.0_f64) as f32;
        let item_w_pt = cfg.unit.to_pt(cfg.item_w).max(9.0_f64) as f32;
        let item_h_pt = cfg.unit.to_pt(cfg.item_h).max(9.0_f64) as f32;
        let margin_pt = cfg.unit.to_pt(cfg.margin).max(0.0_f64) as f32;
        let gap_x_pt = cfg.unit.to_pt(cfg.gap_x).max(0.0_f64) as f32;
        let gap_y_pt = cfg.unit.to_pt(cfg.gap_y).max(0.0_f64) as f32;
        let rows = cfg.rows.max(1);
        let cols = cfg.cols.max(1);

        let mut sheet_doc = PublisherDocument::create_blank_document(PageFormat::Custom {
            width_pt: sheet_w_pt,
            height_pt: sheet_h_pt,
        });
        sheet_doc.unit_system = match cfg.unit {
            SheetUnit::Points => UnitSystem::Points,
            SheetUnit::Inches => UnitSystem::Inches,
            SheetUnit::Millimeters => UnitSystem::Millimeters,
            SheetUnit::Centimeters => UnitSystem::Centimeters,
        };
        sheet_doc.margins = PageMargins {
            top: margin_pt,
            bottom: margin_pt,
            inside_left: margin_pt,
            outside_right: margin_pt,
            bleed: 0.0_f32,
        };
        sheet_doc.title = format!("Imposed Sheet ({}x{})", cols, rows);
        // The imposed sheet is already the final print sheet: print/export it
        // 1:1 at its custom size instead of adapting it as a small sticker
        // (which would tile the sheet multiple times).
        sheet_doc.print_setup = Some(PrintSetupSettings {
            target_paper: PageFormat::Custom {
                width_pt: sheet_w_pt,
                height_pt: sheet_h_pt,
            },
            layout_mode: PrintLayoutMode::OnePagePerSheet,
            copies_count: 1,
            source_page_idx: 0,
            ..Default::default()
        });
        let printable_layer_ids: HashSet<u8> = sheet_doc
            .layers
            .iter()
            .filter(|l| l.visible && l.printable)
            .map(|l| l.id)
            .collect();
        if let Some(page) = sheet_doc.pages.get_mut(0) {
            let mut next_id = 1u64;
            let mut placed_count = 0usize;
            for r in 0..rows {
                for c in 0..cols {
                    let x_pt = margin_pt + (c as f32) * (item_w_pt + gap_x_pt);
                    let y_pt = margin_pt + (r as f32) * (item_h_pt + gap_y_pt);
                    if x_pt + item_w_pt > sheet_w_pt + 0.01_f32
                        || y_pt + item_h_pt > sheet_h_pt + 0.01_f32
                    {
                        continue;
                    }
                    let mut clone_elem = template_elem.clone();
                    clone_elem.id = next_id;
                    next_id += 1;
                    clone_elem.x = x_pt;
                    clone_elem.y = y_pt;
                    clone_elem.width = item_w_pt;
                    clone_elem.height = item_h_pt;
                    clone_elem.locked = false;
                    clone_elem.visible = true;
                    // The sheet document starts with the default layers; map
                    // the cloned item onto a visible, printable layer so it is
                    // not silently dropped from print/PDF (e.g. layer 3).
                    if !printable_layer_ids.contains(&clone_elem.layer_id) {
                        clone_elem.layer_id = 1;
                    }
                    if let ElementPayload::PictureFrame {
                        asset_name,
                        image_path,
                        ..
                    } = &mut clone_elem.payload
                    {
                        *asset_name = std::path::Path::new(&img_path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("imposed_photo.png")
                            .to_string();
                        *image_path = Some(img_path.clone());
                    }
                    page.elements.insert(clone_elem.id, clone_elem);
                    placed_count += 1;

                    if cfg.draw_cut_marks {
                        // Cut marks live on a printable layer and are drawn
                        // outward from each corner, limited to the available
                        // gap/margin so they never overprint neighbouring tiles.
                        let cut_stroke = StrokeStyle {
                            color: [90, 100, 115, 255],
                            width: 0.5_f32,
                            dashed: false,
                            dotted: false,
                            dash_pattern: DashPattern::Solid,
                        };
                        const DESIRED_MARK_LEN: f32 = 5.0_f32;
                        const MIN_MARK_LEN: f32 = 2.0_f32;
                        let gap_half_x = (gap_x_pt * 0.5_f32).max(0.0_f32);
                        let gap_half_y = (gap_y_pt * 0.5_f32).max(0.0_f32);
                        let edge_right = (sheet_w_pt - (x_pt + item_w_pt)).max(0.0_f32);
                        let edge_bottom = (sheet_h_pt - (y_pt + item_h_pt)).max(0.0_f32);
                        let corners = [
                            (x_pt, y_pt, -1.0_f32, -1.0_f32),
                            (x_pt + item_w_pt, y_pt, 1.0_f32, -1.0_f32),
                            (x_pt, y_pt + item_h_pt, -1.0_f32, 1.0_f32),
                            (x_pt + item_w_pt, y_pt + item_h_pt, 1.0_f32, 1.0_f32),
                        ];
                        for (cx, cy, dx, dy) in corners {
                            let h_avail = if dx < 0.0_f32 {
                                if c == 0 {
                                    margin_pt
                                } else {
                                    gap_half_x
                                }
                            } else if c + 1 >= cols {
                                edge_right
                            } else {
                                gap_half_x
                            };
                            let v_avail = if dy < 0.0_f32 {
                                if r == 0 {
                                    margin_pt
                                } else {
                                    gap_half_y
                                }
                            } else if r + 1 >= rows {
                                edge_bottom
                            } else {
                                gap_half_y
                            };
                            let mut push_mark = |lx: f32, ly: f32, lw: f32, lh: f32| {
                                let m_id = next_id;
                                next_id += 1;
                                page.elements.insert(
                                    m_id,
                                    LayoutElement {
                                        id: m_id,
                                        name: "Cut Mark".to_string(),
                                        x: lx,
                                        y: ly,
                                        width: lw,
                                        height: lh,
                                        rotation_deg: 0.0_f32,
                                        opacity: 0.75_f32,
                                        locked: true,
                                        visible: true,
                                        layer_id: 1,
                                        text_wrap: Default::default(),
                                        payload: ElementPayload::Shape {
                                            kind: ShapeKind::Line,
                                            fill: FillStyle::None,
                                            stroke: cut_stroke,
                                            shadow: ShadowEffect::default(),
                                        },
                                        smart_connector: None,

                                        vector_path: None,
                                    },
                                );
                            };
                            let h_len = DESIRED_MARK_LEN.min(h_avail);
                            if h_len >= MIN_MARK_LEN {
                                let lx = if dx < 0.0_f32 { cx - h_len } else { cx };
                                push_mark(lx, cy, h_len, 0.0_f32);
                            }
                            let v_len = DESIRED_MARK_LEN.min(v_avail);
                            if v_len >= MIN_MARK_LEN {
                                let ly = if dy < 0.0_f32 { cy - v_len } else { cy };
                                push_mark(cx, ly, 0.0_f32, v_len);
                            }
                        }
                    }
                }
            }
            sheet_doc.next_element_id = next_id;
            self.new_document_tab(
                sheet_doc,
                format!(
                    "Created {}x{} Imposed Sheet ({} items)",
                    cols, rows, placed_count
                ),
            );
            return;
        }

        self.new_document_tab(
            sheet_doc,
            format!("Created {}x{} Imposed Sheet", cols, rows),
        );
    }

    /// v1.3: run AI background removal on a background worker. The target
    /// tab/element/source image are captured so the result is applied on the UI
    /// thread only if the exact element still exists and still uses that source
    /// image; otherwise the processed file path is reported.
    pub fn remove_bg_for_selected(&mut self, backdrop: IdBackdrop) {
        let Some(id) = self.selected_id else {
            self.notify("Select a Picture Frame with an image first");
            return;
        };
        let img_path = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            match page.elements.get(&id) {
                Some(elem) => {
                    if !matches!(elem.payload, ElementPayload::PictureFrame { .. }) {
                        None
                    } else if self.element_is_locked_for_edit(elem) {
                        self.notify("Selected Picture Frame is locked; unlock it before removing its background");
                        return;
                    } else if let ElementPayload::PictureFrame {
                        image_path: Some(p),
                        ..
                    } = &elem.payload
                    {
                        Some(p.clone())
                    } else {
                        None
                    }
                }
                None => None,
            }
        };
        let Some(src_path) = img_path else {
            self.notify("Select a Picture Frame with an image first");
            return;
        };
        if self.job_active() {
            self.notify("A background job is already running");
            return;
        }
        if self.show_recovery_prompt {
            self.notify("Resolve the auto-save recovery prompt before removing backgrounds");
            return;
        }
        let tab_idx = self.active_tab_idx;
        let master = self.doc.editing_master_page;
        let page_id = if master {
            None
        } else {
            self.doc.pages.get(self.doc.active_page_idx).map(|p| p.id)
        };
        let title = format!("Removing Background ({})", backdrop.label());
        let Some(reporter) = self.begin_job(JobKind::BackgroundRemoval, title, true) else {
            return;
        };
        self.pending_onnx_target = Some(OnnxJobTarget {
            tab_idx,
            elem_id: id,
            master,
            page_id,
            original_path: src_path.clone(),
        });
        let cancel = reporter.cancel_flag();
        std::thread::spawn(move || {
            reporter.progress("Running AI matte inference (indeterminate)", 0, 0);
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                reporter.finish(JobOutcome::Cancelled);
                return;
            }
            match remove_background_onnx_with_cancel(&src_path, backdrop, &cancel) {
                Ok(out_path) => {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        // The matte completed just as the user cancelled; do not leave an
                        // orphaned processed asset behind for a job reported as cancelled.
                        let _ = std::fs::remove_file(&out_path);
                        reporter.finish(JobOutcome::Cancelled);
                    } else {
                        reporter.finish(JobOutcome::BackgroundRemoved {
                            tab_idx,
                            elem_id: id,
                            master,
                            output_path: out_path,
                            backdrop,
                        });
                    }
                }
                Err(err) => reporter.finish(crate::jobs::cancelled_or_failed(err)),
            }
        });
        self.notify(format!(
            "Removing background ({}) in the background...",
            backdrop.label()
        ));
    }

    fn managed_image_project_path(&self) -> Option<&std::path::Path> {
        self.current_project_path
            .as_deref()
            .map(std::path::Path::new)
    }

    /// Validate source images and place their bytes in the current project's managed image folder.
    /// Unsupported/undecodable files are skipped with a notice; a copy failure aborts the whole
    /// batch and drops any files this batch already created.
    fn prepare_image_imports(
        &mut self,
        sources: &[std::path::PathBuf],
    ) -> Option<PreparedImageFiles> {
        let project_path = self.current_project_path.clone();
        let copy_external_files = self.studio_settings.copy_external_images_to_project;
        let mut prepared = PreparedImageFiles {
            images: Vec::new(),
            created_paths: Vec::new(),
        };
        for source in sources {
            if !Self::is_supported_image_path(source) {
                continue;
            }
            let source_str = source.to_string_lossy();
            let Some((width, height)) = Self::fast_image_dimensions(&source_str) else {
                self.notify(format!(
                    "Skipped unsupported or unreadable image: {}",
                    source
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("image")
                ));
                continue;
            };
            let copied = if copy_external_files {
                match crate::asset_manager::copy_image_into_managed(
                    project_path.as_deref().map(std::path::Path::new),
                    source,
                ) {
                    Ok(copied) => copied,
                    Err(err) => {
                        self.notify(format!("Image Import Failed: {}", err));
                        return None;
                    }
                }
            } else {
                crate::asset_manager::ManagedImageCopy {
                    stored_path: source.clone(),
                    copied: false,
                }
            };
            if copied.copied {
                prepared.created_paths.push(copied.stored_path.clone());
            }
            let stored_path = copied.stored_path.to_string_lossy().to_string();
            let source_dpi = crate::win32_media::source_image_dpi(&stored_path)
                .unwrap_or(IMAGE_IMPORT_FALLBACK_DPI);
            prepared.images.push(ImportedImageFile {
                path: stored_path,
                width,
                height,
                source_dpi,
            });
        }
        if prepared.images.is_empty() {
            None
        } else {
            Some(prepared)
        }
    }

    fn active_page_rect_doc(&self) -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, self.doc.format.dimensions_pt())
    }

    fn pointer_over_canvas(&self, screen: egui::Pos2) -> bool {
        // Before the first canvas layout there is no stored rect; treat the pointer as canvas-space
        // so direct module/API calls with a known screen point still resolve predictably.
        self.last_canvas_rect
            .is_none_or(|rect| rect.contains(screen))
    }

    fn viewport_center_doc(&self) -> egui::Pos2 {
        if let Some(rect) = self.last_canvas_rect {
            self.viewport.screen_to_doc(rect.center())
        } else {
            let page = self.doc.format.dimensions_pt();
            egui::pos2(page.x * 0.5_f32, page.y * 0.5_f32)
        }
    }

    /// Pointer doc position when the pointer is over the canvas; otherwise the viewport center.
    fn image_import_anchor(&self, screen: Option<egui::Pos2>) -> egui::Pos2 {
        match screen {
            Some(pos) if self.pointer_over_canvas(pos) => self.viewport.screen_to_doc(pos),
            _ => self.viewport_center_doc(),
        }
    }

    /// Resolve the picture-frame target under a drop screen position. Only the active page (or
    /// master) participates, matching canvas hit-testing; drops outside the page create a new frame.
    fn image_pointer_target(&self, drop_screen: Option<egui::Pos2>) -> ImagePointerTarget {
        let Some(screen) = drop_screen else {
            return ImagePointerTarget::New;
        };
        if !self.pointer_over_canvas(screen) {
            return ImagePointerTarget::New;
        }
        let page_screen = self
            .viewport
            .doc_rect_to_screen(self.active_page_rect_doc());
        if !page_screen.contains(screen) {
            return ImagePointerTarget::New;
        }
        let doc_pos = self.viewport.screen_to_doc(screen);
        let Some(id) = self.top_visible_picture_frame_at(doc_pos) else {
            return ImagePointerTarget::New;
        };
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            &self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get(&id) else {
            return ImagePointerTarget::New;
        };
        let ElementPayload::PictureFrame { image_path, .. } = &elem.payload else {
            return ImagePointerTarget::New;
        };
        if self.element_is_locked_for_edit(elem) {
            return ImagePointerTarget::Locked;
        }
        if image_path
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            ImagePointerTarget::FillEmpty(id)
        } else {
            ImagePointerTarget::Replace(id)
        }
    }

    fn selected_empty_picture_frame(&self) -> Option<ElementId> {
        let id = self.selected_id?;
        let elem = self.current_page_map()?.get(&id)?;
        if !elem.visible || self.element_is_locked_for_edit(elem) {
            return None;
        }
        let ElementPayload::PictureFrame { image_path, .. } = &elem.payload else {
            return None;
        };
        image_path
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
            .then_some(id)
    }

    fn natural_picture_size_for_import(&self, image: &ImportedImageFile) -> (f32, f32) {
        let page = self.doc.format.dimensions_pt();
        natural_image_size_from_source(image.width, image.height, image.source_dpi, page.x, page.y)
    }

    /// Top-left position that centers a frame of `width` × `height` on `center` and keeps the whole
    /// frame inside the page rect.
    fn picture_frame_position_for_center(
        &self,
        center: egui::Pos2,
        width: f32,
        height: f32,
    ) -> (f32, f32) {
        let page = self.active_page_rect_doc();
        let x = (center.x - width * 0.5_f32).clamp(0.0_f32, (page.width() - width).max(0.0_f32));
        let y = (center.y - height * 0.5_f32).clamp(0.0_f32, (page.height() - height).max(0.0_f32));
        (x, y)
    }

    fn insert_new_picture_frame_from_image(
        &mut self,
        image: &ImportedImageFile,
        anchor: egui::Pos2,
        offset: egui::Vec2,
    ) -> ElementId {
        let fname = std::path::Path::new(&image.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image.png")
            .to_string();
        let (target_w, target_h) = self.natural_picture_size_for_import(image);
        let (x, y) = self.picture_frame_position_for_center(anchor + offset, target_w, target_h);
        let real_dpi = calculate_effective_dpi(
            image.width,
            image.height,
            target_w,
            target_h,
            &ImageCrop::default(),
        );
        let new_id = self.allocate_next_id();
        let elem = LayoutElement {
            id: new_id,
            name: format!("Picture: {}", fname),
            x,
            y,
            width: target_w,
            height: target_h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::PictureFrame {
                asset_name: fname.clone(),
                image_path: Some(image.path.clone()),
                effective_dpi: real_dpi,
                caption: fname,
                alt_text: String::new(),
                decorative: false,
                stroke: StrokeStyle {
                    color: [175, 185, 200, 255],
                    width: 0.0_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                fill: FillStyle::Solid([255, 255, 255, 255]),
                corner_radius: 0.0_f32,
                shadow: ShadowEffect::default(),
                crop: ImageCrop::default(),
                color_mode: ImageColorMode::Original,
                flip_h: false,
                flip_v: false,
                lock_aspect_ratio: self.studio_settings.lock_picture_aspect_ratio_on_insert,
                adjustments: Default::default(),
            },
            smart_connector: None,

            vector_path: None,
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        new_id
    }

    fn fill_empty_picture_frame_from_image(
        &mut self,
        elem_id: ElementId,
        image: &ImportedImageFile,
    ) -> bool {
        let fname = std::path::Path::new(&image.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image.png")
            .to_string();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&elem_id) else {
            return false;
        };
        let (frame_w, frame_h) = (elem.width, elem.height);
        let ElementPayload::PictureFrame {
            asset_name,
            image_path,
            effective_dpi,
            crop,
            ..
        } = &mut elem.payload
        else {
            return false;
        };
        if !image_path
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            return false;
        }
        *asset_name = fname;
        *image_path = Some(image.path.clone());
        *effective_dpi = calculate_effective_dpi(image.width, image.height, frame_w, frame_h, crop);
        true
    }

    /// Replace the image on a filled frame while preserving geometry, rotation and frame-level
    /// styling. Crop is reset and stale accessibility text is cleared; flips and color mode are
    /// deliberately preserved as frame display settings.
    fn replace_picture_frame_image_for_import(
        &mut self,
        elem_id: ElementId,
        image: &ImportedImageFile,
    ) -> bool {
        let fname = std::path::Path::new(&image.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image.png")
            .to_string();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&elem_id) else {
            return false;
        };
        let (frame_w, frame_h) = (elem.width, elem.height);
        let ElementPayload::PictureFrame {
            asset_name,
            image_path,
            effective_dpi,
            crop,
            alt_text,
            decorative,
            ..
        } = &mut elem.payload
        else {
            return false;
        };
        let default_crop = ImageCrop::default();
        *asset_name = fname;
        *image_path = Some(image.path.clone());
        *crop = default_crop;
        *alt_text = String::new();
        *decorative = false;
        *effective_dpi =
            calculate_effective_dpi(image.width, image.height, frame_w, frame_h, &default_crop);
        true
    }

    fn mark_image_import_changed(&mut self) {
        self.preflight_dirty = true;
        self.preflight_issues = PreflightEngine::audit(&self.doc);
        self.print_preview_tex = None;
        self.invalidate_dirty_cache();
    }

    fn finish_single_image_import(
        &mut self,
        prepared: &mut PreparedImageFiles,
        target: ImageImportTarget,
        anchor: egui::Pos2,
    ) -> bool {
        let Some(image) = prepared.images.first().cloned() else {
            return false;
        };
        let fname = std::path::Path::new(&image.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image.png")
            .to_string();
        self.clear_inline_editors();
        self.clear_transient_modes();
        self.snapshot_for_undo();
        let mutated = match target {
            ImageImportTarget::New => {
                Some(self.insert_new_picture_frame_from_image(&image, anchor, egui::Vec2::ZERO))
            }
            ImageImportTarget::FillEmpty(id) => self
                .fill_empty_picture_frame_from_image(id, &image)
                .then_some(id),
            ImageImportTarget::Replace(id) => self
                .replace_picture_frame_image_for_import(id, &image)
                .then_some(id),
        };
        let Some(target_id) = mutated else {
            // The target changed between validation and mutation: keep the document and undo
            // history untouched and let `prepared` clean up newly copied files.
            self.undo_stack.pop();
            return false;
        };
        prepared.commit();
        self.select_single(Some(target_id));
        self.mark_image_import_changed();
        let message = match target {
            ImageImportTarget::New => format!("Inserted Image: {}", fname),
            ImageImportTarget::FillEmpty(_) => format!("Filled Picture Frame: {}", fname),
            ImageImportTarget::Replace(_) => format!("Replaced Image: {}", fname),
        };
        self.notify(message);
        true
    }

    /// Paste a structured internal picture element as a new frame at the pointer (or viewport
    /// center). Existing frames are never overwritten; all image metadata (crop, rotation, effects,
    /// alt text, path) comes from the internal clipboard, not from the OS raster clipboard.
    fn paste_picture_element_at(
        &mut self,
        mut elem: LayoutElement,
        paste_screen: Option<egui::Pos2>,
    ) -> bool {
        if !matches!(elem.payload, ElementPayload::PictureFrame { .. }) {
            return false;
        }
        let anchor = self.image_import_anchor(paste_screen);
        let (x, y) = self.picture_frame_position_for_center(anchor, elem.width, elem.height);
        self.clear_inline_editors();
        self.clear_transient_modes();
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        elem.id = new_id;
        elem.name = format!("{} (Pasted)", elem.name);
        elem.x = x;
        elem.y = y;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.mark_image_import_changed();
        self.notify("Pasted Image Element");
        true
    }

    /// Finish an external paste of one file path. The selected editable empty placeholder is filled;
    /// otherwise a new frame is placed at the pointer/viewport center. Filled and locked frames are
    /// never overwritten by paste.
    fn import_external_image_path_at(
        &mut self,
        path: &str,
        paste_screen: Option<egui::Pos2>,
    ) -> bool {
        let target = self
            .selected_empty_picture_frame()
            .map(ImageImportTarget::FillEmpty)
            .unwrap_or(ImageImportTarget::New);
        let anchor = self.image_import_anchor(paste_screen);
        let sources = [std::path::PathBuf::from(path)];
        let Some(mut prepared) = self.prepare_image_imports(&sources) else {
            return false;
        };
        self.finish_single_image_import(&mut prepared, target, anchor)
    }

    #[cfg(target_os = "windows")]
    fn import_external_clipboard_image_at(
        &mut self,
        paste_screen: Option<egui::Pos2>,
    ) -> Option<bool> {
        let target = self
            .selected_empty_picture_frame()
            .map(ImageImportTarget::FillEmpty)
            .unwrap_or(ImageImportTarget::New);
        let anchor = self.image_import_anchor(paste_screen);
        let managed_dir =
            crate::asset_manager::managed_image_directory(self.managed_image_project_path());
        let source = match paste_image_from_windows_clipboard_into(&managed_dir) {
            Ok(Some(source)) => source,
            Ok(None) => return None,
            Err(err) => {
                self.notify(format!("Image Paste Failed: {}", err));
                return Some(false);
            }
        };
        let source_path = source.path().to_string();
        let cleanup_raster = matches!(source, crate::win32_media::ClipboardImageSource::Raster(_));
        let sources = [std::path::PathBuf::from(&source_path)];
        let Some(mut prepared) = self.prepare_image_imports(&sources) else {
            if cleanup_raster {
                let _ = std::fs::remove_file(&source_path);
            }
            return Some(false);
        };
        let ok = self.finish_single_image_import(&mut prepared, target, anchor);
        if !ok && cleanup_raster {
            let _ = std::fs::remove_file(&source_path);
        }
        Some(ok)
    }

    /// Change Picture entry point (double-click / context Choose Image / toolbar Image) without a
    /// native dialog. Filled PictureFrames use the same strict content replacement as drop-on-filled
    /// (reset crop, clear alt/decorative, preserve flips/color/caption and all frame styling); empty
    /// placeholders fill in place and preserve pending alt/crop/geometry.
    pub(crate) fn change_picture_for_selected_from_path(&mut self, path: &str) -> bool {
        let Some(id) = self.selected_id else {
            self.notify("Select an unlocked Picture Frame before choosing an image");
            return false;
        };
        let target = self
            .current_page_map()
            .and_then(|page| page.get(&id))
            .and_then(|elem| {
                let ElementPayload::PictureFrame { image_path, .. } = &elem.payload else {
                    return None;
                };
                if self.element_is_locked_for_edit(elem) {
                    return None;
                }
                let empty = image_path
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty();
                Some(if empty {
                    ImageImportTarget::FillEmpty(id)
                } else {
                    ImageImportTarget::Replace(id)
                })
            });
        let Some(target) = target else {
            self.notify("Select an unlocked Picture Frame before choosing an image");
            return false;
        };
        let sources = [std::path::PathBuf::from(&path)];
        let Some(mut prepared) = self.prepare_image_imports(&sources) else {
            return false;
        };
        let image = prepared.images[0].clone();
        let fname = std::path::Path::new(&image.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image.png")
            .to_string();
        self.clear_inline_editors();
        self.clear_transient_modes();
        self.snapshot_for_undo();
        let mutated = match target {
            ImageImportTarget::FillEmpty(target_id) => {
                self.fill_empty_picture_frame_from_image(target_id, &image)
            }
            ImageImportTarget::Replace(target_id) => {
                self.replace_picture_frame_image_for_import(target_id, &image)
            }
            ImageImportTarget::New => false,
        };
        if !mutated {
            self.undo_stack.pop();
            return false;
        }
        prepared.commit();
        self.mark_image_import_changed();
        self.notify(match target {
            ImageImportTarget::FillEmpty(_) => format!("Filled Picture Frame: {}", fname),
            ImageImportTarget::Replace(_) => format!("Replaced Image: {}", fname),
            ImageImportTarget::New => format!("Inserted Image: {}", fname),
        });
        true
    }

    /// Current selected picture's tone curves: RGB, red, green, blue.
    pub fn selected_picture_curves(&self) -> Option<[[f32; 5]; 4]> {
        let id = self.selected_id?;
        let elem = self.current_page_map()?.get(&id)?;
        match &elem.payload {
            ElementPayload::PictureFrame { adjustments, .. } => Some([
                adjustments.curve,
                adjustments.curve_red,
                adjustments.curve_green,
                adjustments.curve_blue,
            ]),
            _ => None,
        }
    }

    /// Apply RGB and per-channel five-point tone curves to the selected picture frame.
    pub fn apply_curves_to_selected_picture(&mut self, curves: [[f32; 5]; 4]) -> bool {
        let Some(id) = self.selected_id else {
            self.notify("Select a picture frame to apply a curve");
            return false;
        };
        let is_picture = self
            .current_page_map()
            .and_then(|page| page.get(&id))
            .map(|elem| matches!(elem.payload, ElementPayload::PictureFrame { .. }))
            .unwrap_or(false);
        if !is_picture {
            self.notify("Select a picture frame to apply a curve");
            return false;
        }
        let mut curves = curves;
        for curve in &mut curves {
            for (index, value) in curve.iter_mut().enumerate() {
                *value = if value.is_finite() {
                    value.clamp(0.0_f32, 1.0_f32)
                } else {
                    index as f32 * 0.25_f32
                };
            }
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&id) else {
            return false;
        };
        let ElementPayload::PictureFrame { adjustments, .. } = &mut elem.payload else {
            return false;
        };
        adjustments.curve = curves[0];
        adjustments.curve_red = curves[1];
        adjustments.curve_green = curves[2];
        adjustments.curve_blue = curves[3];
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Updated image tone curve");
        true
    }

    /// Import a `.cube` 3D LUT and apply it to the selected filled picture frame.
    pub fn import_lut_for_selected_picture(&mut self) -> bool {
        let Some(id) = self.selected_id else {
            self.notify("Select a picture frame to load a LUT");
            return false;
        };
        let is_picture = self
            .current_page_map()
            .and_then(|page| page.get(&id))
            .map(|elem| {
                matches!(
                    &elem.payload,
                    ElementPayload::PictureFrame {
                        image_path: Some(_),
                        ..
                    }
                )
            })
            .unwrap_or(false);
        if !is_picture {
            self.notify("Select a filled picture frame to load a LUT");
            return false;
        }
        let Some(path) = crate::win32_media::open_lut_file_dialog() else {
            return false;
        };
        let profile = match crate::lut::parse_cube_file(&path) {
            Ok(profile) => profile,
            Err(error) => {
                self.notify(format!("LUT import failed: {}", error));
                return false;
            }
        };
        let lut_id = profile.id;
        let lut_name = profile.name.clone();
        crate::lut::register_lut(lut_id, &profile.lut);
        self.snapshot_for_undo();
        self.doc.luts.insert(lut_id, profile);
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&id) else {
            return false;
        };
        let ElementPayload::PictureFrame { adjustments, .. } = &mut elem.payload else {
            return false;
        };
        adjustments.lut_id = lut_id;
        adjustments.lut_amount = 100.0_f32;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!("Loaded LUT: {}", lut_name));
        true
    }

    /// Clear the LUT from the selected picture frame (the profile remains in the document).
    pub fn clear_lut_from_selected_picture(&mut self) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        let has_lut = self
            .current_page_map()
            .and_then(|page| page.get(&id))
            .map(|elem| match &elem.payload {
                ElementPayload::PictureFrame { adjustments, .. } => adjustments.lut_id != 0,
                _ => false,
            })
            .unwrap_or(false);
        if !has_lut {
            return false;
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&id) else {
            return false;
        };
        let ElementPayload::PictureFrame { adjustments, .. } = &mut elem.payload else {
            return false;
        };
        adjustments.lut_id = 0;
        adjustments.lut_amount = 100.0_f32;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Cleared picture LUT");
        true
    }

    pub fn choose_image_for_selected(&mut self) {
        if self.selected_id.is_none() {
            return;
        }
        let Some(path) = open_image_file_dialog() else {
            return;
        };
        let _ = self.change_picture_for_selected_from_path(&path);
    }

    /// Copy the selected linked picture into the current project's managed asset folder and
    /// update only this frame's image path/metadata. Existing local copies are left alone.
    pub(crate) fn make_selected_image_local(&mut self) -> bool {
        let Some(id) = self.selected_id else {
            self.notify("Select a Picture Frame to make it local");
            return false;
        };
        let source_path = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            let Some(elem) = page.elements.get(&id) else {
                self.notify("Select a Picture Frame to make it local");
                return false;
            };
            if self.element_is_locked_for_edit(elem) {
                self.notify("Selected Picture Frame is locked");
                return false;
            }
            let ElementPayload::PictureFrame {
                image_path: Some(path),
                ..
            } = &elem.payload
            else {
                self.notify("Selected object has no image to make local");
                return false;
            };
            if path.trim().is_empty() {
                self.notify("Selected object has no image to make local");
                return false;
            }
            path.clone()
        };
        let source = std::path::PathBuf::from(&source_path);
        if !source.is_file() {
            self.notify("Image file is missing; use Assets & Fonts to relink it first");
            return false;
        }
        let project_path = self.current_project_path.clone();
        if crate::asset_manager::image_is_managed_local(
            project_path.as_deref().map(std::path::Path::new),
            &source,
        ) {
            self.notify("Selected image is already a local project asset");
            return false;
        }
        let copied = match crate::asset_manager::copy_image_into_managed(
            project_path.as_deref().map(std::path::Path::new),
            &source,
        ) {
            Ok(copied) => copied,
            Err(err) => {
                self.notify(format!("Make Local Failed: {}", err));
                return false;
            }
        };
        let new_path = copied.stored_path.to_string_lossy().to_string();
        let new_name = copied
            .stored_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image")
            .to_string();
        self.snapshot_for_undo();
        let updated = {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                if let ElementPayload::PictureFrame {
                    image_path,
                    asset_name,
                    effective_dpi,
                    crop,
                    ..
                } = &mut elem.payload
                {
                    *image_path = Some(new_path.clone());
                    *asset_name = new_name.clone();
                    if let Some((ow, oh)) = Self::fast_image_dimensions(&new_path) {
                        *effective_dpi =
                            calculate_effective_dpi(ow, oh, elem.width, elem.height, crop);
                    }
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if !updated {
            if copied.copied {
                let _ = std::fs::remove_file(&copied.stored_path);
            }
            self.undo_stack.pop();
            self.notify("Make Local Failed: the picture frame is no longer available");
            return false;
        }
        self.mark_image_import_changed();
        self.notify(format!(
            "Copied image into local project assets: {}",
            new_name
        ));
        true
    }

    fn fast_image_dimensions(path: &str) -> Option<(usize, usize)> {
        if let Some((w, h)) = probe_image_dimensions(path) {
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
        if let Ok((w, h)) = image::image_dimensions(path) {
            if w > 0 && h > 0 {
                return Some((w as usize, h as usize));
            }
        }
        load_image_bytes(path)
            .map(|(w, h, _)| (w, h))
            .filter(|(w, h)| *w > 0 && *h > 0)
    }

    pub fn apply_loaded_image_to_element(&mut self, elem_id: ElementId, path: &str) {
        self.replace_picture_frame_keeping_attrs(elem_id, path, true);
    }

    pub fn replace_picture_frame_keeping_attrs(
        &mut self,
        elem_id: ElementId,
        path: &str,
        update_name: bool,
    ) {
        let fname = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.png")
            .to_string();
        // Never replace an element with an image that cannot be decoded.
        let Some((orig_w, orig_h)) = Self::fast_image_dimensions(path) else {
            self.notify(format!("Unsupported or unreadable image: {}", fname));
            return;
        };

        let mut updated_info: Option<(u32, f32, f32)> = None;
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&elem_id) {
                if update_name {
                    elem.name = format!("Picture: {}", fname);
                }
                if let ElementPayload::PictureFrame {
                    asset_name,
                    image_path,
                    crop,
                    effective_dpi,
                    ..
                } = &mut elem.payload
                {
                    *asset_name = fname.clone();
                    *image_path = Some(path.to_string());
                    let new_dpi =
                        calculate_effective_dpi(orig_w, orig_h, elem.width, elem.height, crop);
                    *effective_dpi = new_dpi;
                    updated_info = Some((new_dpi, elem.width, elem.height));
                }
            }
        }

        if let Some((real_dpi, w, h)) = updated_info {
            self.preflight_dirty = true;
            self.print_preview_tex = None;
            self.notify(format!(
                "Replaced Image: {} ({} DPI, {:.0} × {:.0} pt)",
                fname, real_dpi, w, h
            ));
        }
    }

    pub fn handle_dropped_image(&mut self, path: &str) {
        let mut selected_pic_id = None;
        if let Some(id) = self.selected_id {
            let selected_pic_state = {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                page.elements.get(&id).map(|e| {
                    (
                        matches!(e.payload, ElementPayload::PictureFrame { .. }),
                        self.element_is_locked_for_edit(e),
                    )
                })
            };
            if let Some((true, locked)) = selected_pic_state {
                if locked {
                    self.notify(
                        "Selected Picture Frame is locked; unlock it before replacing its image",
                    );
                    return;
                }
                selected_pic_id = Some(id);
            }
        }

        let sources = [std::path::PathBuf::from(path)];
        let Some(mut prepared) = self.prepare_image_imports(&sources) else {
            return;
        };
        let image = prepared.images[0].clone();
        self.clear_inline_editors();
        self.clear_transient_modes();
        self.snapshot_for_undo();
        if let Some(id) = selected_pic_id {
            // The explicit Picture Frame tool / double-click Choose Image path retains its legacy
            // in-place replacement semantics; drop-on-frame uses the stricter replacement below.
            self.replace_picture_frame_keeping_attrs(id, &image.path, false);
            prepared.commit();
            self.mark_image_import_changed();
            return;
        }

        let anchor = self.viewport_center_doc();
        let new_id = self.insert_new_picture_frame_from_image(&image, anchor, egui::Vec2::ZERO);
        prepared.commit();
        self.select_single(Some(new_id));
        self.mark_image_import_changed();
        let fname = std::path::Path::new(&image.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image.png");
        self.notify(format!("Inserted Image: {}", fname));
    }

    pub fn is_supported_image_path(path: &std::path::Path) -> bool {
        if !path.is_file() {
            return false;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if crate::import_formats::is_import_format_extension(&ext) {
            return true;
        }
        if matches!(
            ext.as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "bmp"
                | "gif"
                | "tiff"
                | "tif"
                | "webp"
                | "svg"
                | "ico"
                | "heic"
                | "heif"
        ) {
            return true;
        }
        ext.is_empty() && image::image_dimensions(path).is_ok()
    }

    pub fn handle_dropped_files(&mut self, paths: Vec<std::path::PathBuf>) {
        self.handle_dropped_files_at(paths, None);
    }

    /// Drag/drop entry point with the drop screen position captured from egui's pointer. A single
    /// image targets an editable PictureFrame under the pointer; multiple files always create new
    /// frames around the drop point.
    pub fn handle_dropped_files_at(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        drop_screen: Option<egui::Pos2>,
    ) {
        if paths.is_empty() {
            return;
        }

        let mut image_paths: Vec<std::path::PathBuf> = Vec::new();
        for p in paths {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "oxpub" {
                self.open_project_from_path(&p.to_string_lossy());
            } else if ext == "docx" {
                self.import_docx_from_path(&p.to_string_lossy());
            } else if Self::is_supported_image_path(&p) {
                image_paths.push(p);
            }
        }

        if image_paths.is_empty() {
            return;
        }

        if image_paths.len() == 1 {
            let target = match self.image_pointer_target(drop_screen) {
                ImagePointerTarget::Locked => {
                    self.notify(
                        "Picture Frame is locked; unlock it or drop on the page to insert a new image",
                    );
                    return;
                }
                ImagePointerTarget::FillEmpty(id) => ImageImportTarget::FillEmpty(id),
                ImagePointerTarget::Replace(id) => ImageImportTarget::Replace(id),
                ImagePointerTarget::New => ImageImportTarget::New,
            };
            // Validate and managed-copy after target resolution, so an unusable/locked target
            // neither starts an undo step nor leaves a copied asset behind.
            let Some(mut prepared) = self.prepare_image_imports(&image_paths) else {
                return;
            };
            let anchor = self.image_import_anchor(drop_screen);
            self.finish_single_image_import(&mut prepared, target, anchor);
            return;
        }

        let Some(mut prepared) = self.prepare_image_imports(&image_paths) else {
            return;
        };
        let anchor = self.image_import_anchor(drop_screen);
        self.clear_inline_editors();
        self.clear_transient_modes();
        self.snapshot_for_undo();
        let mut affected_ids: Vec<ElementId> = Vec::with_capacity(prepared.images.len());
        for (index, image) in prepared.images.iter().enumerate() {
            let offset = egui::vec2(index as f32 * 18.0_f32, index as f32 * 18.0_f32);
            affected_ids.push(self.insert_new_picture_frame_from_image(image, anchor, offset));
        }
        prepared.commit();

        if !affected_ids.is_empty() {
            self.selected_ids.clear();
            for &eid in &affected_ids {
                self.selected_ids.insert(eid);
            }
            self.selected_id = affected_ids.last().copied();
            self.mark_image_import_changed();
            self.notify(format!("Dropped {} images", affected_ids.len()));
        }
    }

    pub fn insert_image_watermark(&mut self) {
        let Some(source_path) = open_image_file_dialog() else {
            return;
        };
        let sources = [std::path::PathBuf::from(&source_path)];
        let Some(mut prepared) = self.prepare_image_imports(&sources) else {
            return;
        };
        let image = prepared.images[0].clone();
        let path = image.path.clone();
        let fname = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("watermark.png")
            .to_string();
        let (orig_w, orig_h) = (image.width, image.height);
        self.clear_inline_editors();
        self.clear_transient_modes();
        self.snapshot_for_undo();

        let page_dim = self.doc.format.dimensions_pt();
        let m = self.doc.margins;
        let max_w = (page_dim.x - m.inside_left - m.outside_right).max(100.0_f32) * 0.72_f32;
        let max_h = (page_dim.y - m.top - m.bottom).max(100.0_f32) * 0.72_f32;

        let (target_w, target_h, real_dpi) = {
            let aspect = (orig_w as f32 / orig_h.max(1) as f32).max(0.05_f32);
            let (tw, th) = if max_w / aspect <= max_h {
                (max_w.round(), (max_w / aspect).round())
            } else {
                ((max_h * aspect).round(), max_h.round())
            };
            let dpi = calculate_effective_dpi(orig_w, orig_h, tw, th, &ImageCrop::default());
            (tw.max(24.0_f32), th.max(24.0_f32), dpi)
        };

        let new_id = self.allocate_next_id();
        let elem = LayoutElement {
            id: new_id,
            name: format!("Watermark: {}", fname),
            x: (page_dim.x - target_w) * 0.5_f32,
            y: (page_dim.y - target_h) * 0.5_f32,
            width: target_w,
            height: target_h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::PictureFrame {
                asset_name: fname.clone(),
                image_path: Some(path),
                effective_dpi: real_dpi,
                caption: fname.clone(),
                alt_text: String::new(),
                decorative: false,
                stroke: StrokeStyle {
                    color: [175, 185, 200, 255],
                    width: 0.0_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                fill: FillStyle::None,
                corner_radius: 0.0_f32,
                shadow: ShadowEffect::default(),
                crop: ImageCrop::default(),
                color_mode: ImageColorMode::WashoutWatermark,
                flip_h: false,
                flip_v: false,
                lock_aspect_ratio: self.studio_settings.lock_picture_aspect_ratio_on_insert,
                adjustments: Default::default(),
            },
            smart_connector: None,

            vector_path: None,
        };
        let has_existing = {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            let had_any = !page.elements.is_empty();
            page.elements.insert(new_id, elem);
            had_any
        };
        self.select_single(Some(new_id));
        if has_existing {
            // Move watermark behind existing artwork while keeping a single undo step
            self.send_to_back();
            self.undo_stack.pop();
        }
        self.preflight_issues = PreflightEngine::audit(&self.doc);
        prepared.commit();
        self.notify(format!("Inserted Watermark: {} (Washout Mode)", fname));
    }

    pub fn insert_image_polaroid(&mut self) {
        let Some(source_path) = open_image_file_dialog() else {
            return;
        };
        let sources = [std::path::PathBuf::from(&source_path)];
        let Some(mut prepared) = self.prepare_image_imports(&sources) else {
            return;
        };
        let image = prepared.images[0].clone();
        let path = image.path.clone();
        let p = std::path::Path::new(&path);
        let fname = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo.png")
            .to_string();
        let caption_default = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Memories")
            .replace('_', " ");
        let (orig_w, orig_h) = (image.width, image.height);
        self.clear_inline_editors();
        self.clear_transient_modes();
        self.snapshot_for_undo();

        let page_dim = self.doc.format.dimensions_pt();
        let max_photo_w = (page_dim.x * 0.45_f32).clamp(140.0_f32, 230.0_f32);
        let max_photo_h = (page_dim.y * 0.40_f32).clamp(140.0_f32, 240.0_f32);

        let (photo_w, photo_h, real_dpi) = {
            let aspect = (orig_w as f32 / orig_h.max(1) as f32).max(0.2_f32);
            let (pw, ph) = if max_photo_w / aspect <= max_photo_h {
                (max_photo_w.round(), (max_photo_w / aspect).round())
            } else {
                ((max_photo_h * aspect).round(), max_photo_h.round())
            };
            let dpi = calculate_effective_dpi(orig_w, orig_h, pw, ph, &ImageCrop::default());
            (pw.max(60.0_f32), ph.max(60.0_f32), dpi)
        };

        let pad_side = 14.0_f32;
        let pad_top = 14.0_f32;
        let pad_bottom = 48.0_f32;
        let card_w = photo_w + pad_side * 2.0_f32;
        let card_h = photo_h + pad_top + pad_bottom;
        let card_x = (page_dim.x - card_w) * 0.5_f32;
        let card_y = (page_dim.y - card_h) * 0.5_f32;

        let card_id = self.allocate_next_id();
        let photo_id = self.allocate_next_id();
        let cap_id = self.allocate_next_id();

        let card_elem = LayoutElement {
            id: card_id,
            name: format!("Polaroid Card: {}", fname),
            x: card_x,
            y: card_y,
            width: card_w,
            height: card_h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle {
                    corner_radius: 2.0_f32,
                },
                fill: FillStyle::Solid([252, 252, 250, 255]),
                stroke: StrokeStyle {
                    color: [215, 220, 228, 255],
                    width: 0.75_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                shadow: ShadowEffect {
                    enabled: true,
                    offset_x: 4.0_f32,
                    offset_y: 6.0_f32,
                    blur: 10.0_f32,
                    color: [0, 0, 0, 65],
                },
            },
            smart_connector: None,

            vector_path: None,
        };

        let photo_elem = LayoutElement {
            id: photo_id,
            name: format!("Polaroid Photo: {}", fname),
            x: card_x + pad_side,
            y: card_y + pad_top,
            width: photo_w,
            height: photo_h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::PictureFrame {
                asset_name: fname.clone(),
                image_path: Some(path),
                effective_dpi: real_dpi,
                caption: caption_default.clone(),
                alt_text: String::new(),
                decorative: false,
                stroke: StrokeStyle {
                    color: [200, 205, 212, 255],
                    width: 0.5_f32,
                    dashed: false,
                    dotted: false,
                    dash_pattern: DashPattern::Solid,
                },
                fill: FillStyle::Solid([255, 255, 255, 255]),
                corner_radius: 0.0_f32,
                shadow: ShadowEffect::default(),
                crop: ImageCrop::default(),
                color_mode: ImageColorMode::Original,
                flip_h: false,
                flip_v: false,
                lock_aspect_ratio: self.studio_settings.lock_picture_aspect_ratio_on_insert,
                adjustments: Default::default(),
            },
            smart_connector: None,

            vector_path: None,
        };

        let cap_elem = LayoutElement {
            id: cap_id,
            name: format!("Polaroid Caption: {}", fname),
            x: card_x + pad_side,
            y: card_y + pad_top + photo_h + 8.0_f32,
            width: photo_w,
            height: pad_bottom - 14.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: caption_default,
                style: TextStyle {
                    font_family: "Segoe Print".to_string(),
                    font_size: 13.0_f32,
                    italic: false,
                    align: HorizontalAlign::Center,
                    color: [45, 50, 60, 255],
                    ..Default::default()
                },
                columns: 1,
                column_gutter_pt: 0.0_f32,
                padding_pt: [2.0_f32; 4],
                vertical_align: VerticalAlign::Center,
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
        };

        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            page.elements.insert(card_id, card_elem);
            page.elements.insert(photo_id, photo_elem);
            page.elements.insert(cap_id, cap_elem);
        }

        let new_gid = self.next_group_id();
        self.doc.element_groups.insert(card_id, new_gid);
        self.doc.element_groups.insert(photo_id, new_gid);
        self.doc.element_groups.insert(cap_id, new_gid);
        self.select_single(Some(photo_id));
        self.preflight_issues = PreflightEngine::audit(&self.doc);
        prepared.commit();
        self.notify(format!(
            "Inserted Polaroid: {} (Grouped — double-click caption to edit)",
            fname
        ));
    }

    pub fn reset_image_aspect_ratio(&mut self) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let mut did_reset = false;
            {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    if let ElementPayload::PictureFrame {
                        image_path: Some(ref p),
                        ref crop,
                        ref mut effective_dpi,
                        ..
                    } = elem.payload
                    {
                        if let Some((orig_w, orig_h)) = Self::fast_image_dimensions(p) {
                            let vis_w =
                                (orig_w as f32 * (1.0 - crop.left - crop.right).max(0.05)).max(1.0);
                            let vis_h =
                                (orig_h as f32 * (1.0 - crop.top - crop.bottom).max(0.05)).max(1.0);
                            let aspect = vis_w / vis_h;
                            elem.height = (elem.width / aspect).round().max(10.0);
                            *effective_dpi = calculate_effective_dpi(
                                orig_w,
                                orig_h,
                                elem.width,
                                elem.height,
                                crop,
                            );
                            did_reset = true;
                        }
                    }
                }
            }
            if did_reset {
                self.preflight_issues = PreflightEngine::audit(&self.doc);
                self.notify("Reset Image Aspect Ratio");
            }
        }
    }

    /// Resize the selected picture frame to the full uncropped image aspect (keeping the current
    /// width and frame position) and clear its crop. This is an explicit "Fit Frame to Image"
    /// geometry change; it is never applied implicitly.
    pub fn fit_picture_frame_to_image(&mut self) {
        let Some(id) = self.selected_id else {
            return;
        };
        let Some((orig_w, orig_h)) = ({
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            page.elements.get(&id).and_then(|elem| {
                if let ElementPayload::PictureFrame {
                    image_path: Some(path),
                    ..
                } = &elem.payload
                {
                    Self::fast_image_dimensions(path)
                } else {
                    None
                }
            })
        }) else {
            self.notify("No readable image is linked to the selected picture frame");
            return;
        };
        if orig_w == 0 || orig_h == 0 {
            return;
        }
        self.snapshot_for_undo();
        let mut changed = false;
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                let frame_width = elem.width;
                if let ElementPayload::PictureFrame {
                    image_path: Some(ref path),
                    crop,
                    effective_dpi,
                    ..
                } = &mut elem.payload
                {
                    let new_height = (frame_width * orig_h as f32 / orig_w as f32)
                        .round()
                        .max(10.0_f32);
                    elem.height = new_height;
                    *crop = ImageCrop::default();
                    if let Some((ow, oh)) = Self::fast_image_dimensions(path) {
                        *effective_dpi =
                            calculate_effective_dpi(ow, oh, frame_width, new_height, crop);
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.mark_image_import_changed();
            self.notify("Fit Frame to Image (crop cleared)");
        } else {
            self.undo_stack.pop();
        }
    }

    /// Crop the selected picture proportionally to fill the existing frame (centered overflow).
    /// Frame geometry is unchanged; extreme aspect mismatches clamp at the 95% crop limit and say
    /// so instead of silently assuming a perfect fill.
    pub fn fill_picture_frame_with_image(&mut self) {
        let Some(id) = self.selected_id else {
            return;
        };
        let info = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            page.elements.get(&id).and_then(|elem| {
                if let ElementPayload::PictureFrame {
                    image_path: Some(path),
                    crop,
                    ..
                } = &elem.payload
                {
                    Self::fast_image_dimensions(path)
                        .map(|dims| (dims, *crop, elem.width, elem.height))
                } else {
                    None
                }
            })
        };
        let Some(((ow, oh), old_crop, width, height)) = info else {
            self.notify("No readable image is linked to the selected picture frame");
            return;
        };
        let Some((new_crop, clamped)) =
            picture_fill_frame_crop(ow as f32, oh as f32, width, height)
        else {
            return;
        };
        if new_crop == old_crop {
            self.notify("Image already fills the frame");
            return;
        }
        self.snapshot_for_undo();
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                if let ElementPayload::PictureFrame {
                    image_path: Some(ref path),
                    crop,
                    effective_dpi,
                    ..
                } = &mut elem.payload
                {
                    *crop = new_crop;
                    if let Some((iw, ih)) = Self::fast_image_dimensions(path) {
                        *effective_dpi = calculate_effective_dpi(iw, ih, width, height, crop);
                    }
                }
            }
        }
        self.mark_image_import_changed();
        self.notify(if clamped {
            "Fill Frame (crop limited to 95%; frame aspect is extreme)"
        } else {
            "Fill Frame (centered proportional crop)"
        });
    }

    /// Clear crop and both flips and expand the frame to the full source image extent (the same
    /// full-image placement used by Reset Cropping). Frame geometry changes only when this explicit
    /// reset command is invoked.
    pub fn reset_picture_to_original(&mut self) {
        let Some(id) = self.selected_id else {
            return;
        };
        self.snapshot_for_undo();
        let mut changed = false;
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&id) {
                let base_rect = elem.rect();
                let mut full_rect = None;
                let mut new_w = 0.0_f32;
                let mut new_h = 0.0_f32;
                if let ElementPayload::PictureFrame {
                    image_path,
                    crop,
                    effective_dpi,
                    flip_h,
                    flip_v,
                    ..
                } = &mut elem.payload
                {
                    let full =
                        crate::ui_canvas::picture_full_rect(base_rect, crop, *flip_h, *flip_v);
                    new_w = full.width().max(10.0_f32);
                    new_h = full.height().max(10.0_f32);
                    *flip_h = false;
                    *flip_v = false;
                    *crop = ImageCrop::default();
                    full_rect = Some(full);
                    if let Some(ref path) = image_path {
                        if let Some((ow, oh)) = Self::fast_image_dimensions(path) {
                            *effective_dpi = calculate_effective_dpi(ow, oh, new_w, new_h, crop);
                        }
                    }
                    changed = true;
                }
                if let Some(full) = full_rect {
                    elem.x = full.min.x;
                    elem.y = full.min.y;
                    elem.width = new_w;
                    elem.height = new_h;
                }
            }
        }
        if changed {
            self.mark_image_import_changed();
            self.notify("Reset Picture (crop and flips cleared)");
        } else {
            self.undo_stack.pop();
        }
    }

    pub fn reset_image_to_original_size(&mut self) {
        if let Some(id) = self.selected_id {
            self.snapshot_for_undo();
            let mut did_reset = false;
            {
                let page = if self.doc.editing_master_page {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[self.doc.active_page_idx]
                };
                if let Some(elem) = page.elements.get_mut(&id) {
                    if let ElementPayload::PictureFrame {
                        image_path: Some(ref p),
                        ref crop,
                        ref mut effective_dpi,
                        ..
                    } = elem.payload
                    {
                        if let Some((orig_w, orig_h)) = Self::fast_image_dimensions(p) {
                            elem.width = (orig_w as f32 * 0.75_f32).round();
                            elem.height = (orig_h as f32 * 0.75_f32).round();
                            *effective_dpi = calculate_effective_dpi(
                                orig_w,
                                orig_h,
                                elem.width,
                                elem.height,
                                crop,
                            );
                            did_reset = true;
                        }
                    }
                }
            }
            if did_reset {
                self.preflight_issues = PreflightEngine::audit(&self.doc);
                self.notify("Restored Original 1:1 Size");
            }
        }
    }

    pub fn get_or_load_image_texture(
        cache: &mut std::collections::HashMap<ImageCacheKey, egui::TextureHandle>,
        ctx: &egui::Context,
        path: &str,
        mode: ImageColorMode,
        adjustments: &ImageAdjustments,
    ) -> Option<egui::TextureHandle> {
        let cache_key = image_cache_key(path, mode, adjustments);
        if let Some(tex) = cache.get(&cache_key) {
            return Some(tex.clone());
        }
        if let Some((w, h, mut rgba)) = load_image_bytes(path) {
            crate::image_edit::apply_image_adjustments_to_pixels(&mut rgba, w, h, adjustments);
            apply_color_mode_to_pixels(&mut rgba, mode);
            let (dw, dh, drgba) = downsample_rgba_if_needed(w, h, rgba, 1280);
            let color_img = egui::ColorImage::from_rgba_unmultiplied([dw, dh], &drgba);
            let tex_name = format!("{}::{:?}::{:016x}", path, mode, adjustments.fingerprint());
            let tex = ctx.load_texture(&tex_name, color_img, egui::TextureOptions::LINEAR);
            cache.insert(cache_key, tex.clone());
            return Some(tex);
        }
        None
    }

    pub fn toggle_lock_selected(&mut self) {
        let mut ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return;
        }
        self.snapshot_for_undo();
        let target_lock = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            let primary = self.selected_id.unwrap_or(ids[0]);
            !page
                .elements
                .get(&primary)
                .map(|e| e.locked)
                .unwrap_or(false)
        };
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.locked = target_lock;
                }
            }
        }
        if target_lock {
            self.editing_text_id = None;
            self.editing_table_cell = None;
            self.clear_transient_modes();
        }
        let n = ids.len();
        self.notify(if target_lock {
            if n == 1 {
                "Locked Object (Cannot be moved)".to_string()
            } else {
                format!("Locked {} Objects", n)
            }
        } else {
            if n == 1 {
                "Unlocked Object".to_string()
            } else {
                format!("Unlocked {} Objects", n)
            }
        });
    }

    pub fn rotate_selected_180(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        if ids.is_empty() {
            return;
        }
        self.snapshot_for_undo();
        let mut last_rot = 0.0_f32;
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.rotation_deg = (elem.rotation_deg + 180.0_f32) % 360.0_f32;
                    last_rot = elem.rotation_deg;
                }
            }
        }
        self.notify(if ids.len() == 1 {
            format!("Inverted 180° ({:.0}°)", last_rot)
        } else {
            format!("Inverted {} Objects 180°", ids.len())
        });
    }

    pub fn rotate_selected_90_ccw(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        if ids.is_empty() {
            return;
        }
        self.snapshot_for_undo();
        let mut last_rot = 0.0_f32;
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.rotation_deg = (elem.rotation_deg + 270.0_f32) % 360.0_f32;
                    last_rot = elem.rotation_deg;
                }
            }
        }
        self.notify(if ids.len() == 1 {
            format!("Rotated 90° CCW ({:.0}°)", last_rot)
        } else {
            format!("Rotated {} Objects 90° CCW", ids.len())
        });
    }

    pub fn flip_selected_horizontal(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        if ids.is_empty() {
            return;
        }
        // A true mirror is only representable for pictures (flip flag) and
        // arrows (mirrorable shape kind). Rotating text/tables/other shapes
        // would silently produce the wrong geometry, so skip and report them.
        let mut supported: Vec<ElementId> = Vec::new();
        let mut skipped = 0usize;
        {
            let Some(page) = self.current_page_map() else {
                return;
            };
            for id in &ids {
                match page.get(id).map(|e| &e.payload) {
                    Some(ElementPayload::PictureFrame { .. }) => supported.push(*id),
                    Some(ElementPayload::Shape {
                        kind: ShapeKind::Arrow | ShapeKind::ArrowLeft | ShapeKind::DoubleArrow,
                        ..
                    }) => supported.push(*id),
                    Some(_) => skipped += 1,
                    None => {}
                }
            }
        }
        if supported.is_empty() {
            self.notify("Flip horizontally supports unlocked pictures and arrows only");
            return;
        }
        self.snapshot_for_undo();
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &supported {
                if let Some(elem) = page.elements.get_mut(id) {
                    match &mut elem.payload {
                        ElementPayload::PictureFrame { flip_h, .. } => {
                            *flip_h = !*flip_h;
                        }
                        ElementPayload::Shape { kind, .. } => match kind {
                            ShapeKind::Arrow => *kind = ShapeKind::ArrowLeft,
                            ShapeKind::ArrowLeft => *kind = ShapeKind::Arrow,
                            ShapeKind::DoubleArrow => {}
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
        }
        self.print_preview_tex = None;
        self.preflight_dirty = true;
        let mut msg = if supported.len() == 1 {
            "Flipped Horizontally (Shift+H)".to_string()
        } else {
            format!("Flipped {} Objects Horizontally (Shift+H)", supported.len())
        };
        if skipped > 0 {
            msg.push_str(&format!(" — skipped {} unsupported object(s)", skipped));
        }
        self.notify(msg);
    }

    pub fn flip_selected_vertical(&mut self) {
        let ids = self.active_selected_unlocked_ids();
        if ids.is_empty() {
            return;
        }
        let mut supported: Vec<ElementId> = Vec::new();
        let mut skipped = 0usize;
        {
            let Some(page) = self.current_page_map() else {
                return;
            };
            for id in &ids {
                match page.get(id).map(|e| &e.payload) {
                    Some(ElementPayload::PictureFrame { .. }) => supported.push(*id),
                    // Arrows are horizontally symmetric, so a vertical flip is
                    // already their mirror image (supported no-op).
                    Some(ElementPayload::Shape {
                        kind: ShapeKind::Arrow | ShapeKind::ArrowLeft | ShapeKind::DoubleArrow,
                        ..
                    }) => supported.push(*id),
                    Some(_) => skipped += 1,
                    None => {}
                }
            }
        }
        if supported.is_empty() {
            self.notify("Flip vertically supports unlocked pictures and arrows only");
            return;
        }
        self.snapshot_for_undo();
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &supported {
                if let Some(elem) = page.elements.get_mut(id) {
                    if let ElementPayload::PictureFrame { flip_v, .. } = &mut elem.payload {
                        *flip_v = !*flip_v;
                    }
                }
            }
        }
        self.print_preview_tex = None;
        self.preflight_dirty = true;
        let mut msg = if supported.len() == 1 {
            "Flipped Vertically (Shift+V)".to_string()
        } else {
            format!("Flipped {} Objects Vertically (Shift+V)", supported.len())
        };
        if skipped > 0 {
            msg.push_str(&format!(" — skipped {} unsupported object(s)", skipped));
        }
        self.notify(msg);
    }

    pub fn adjust_selected_font_size(&mut self, delta: f32) {
        let ids = self.active_selected_unlocked_ids();
        let has_text = {
            let page = if self.doc.editing_master_page {
                &self.doc.master_page
            } else {
                &self.doc.pages[self.doc.active_page_idx]
            };
            ids.iter().any(|id| {
                page.elements
                    .get(id)
                    .map(|e| matches!(e.payload, ElementPayload::TextFrame { .. }))
                    .unwrap_or(false)
            })
        };
        if !has_text {
            return;
        }
        self.snapshot_for_undo();
        let mut last_sz = 0.0_f32;
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    if let ElementPayload::TextFrame { style, .. } = &mut elem.payload {
                        style.font_size = (style.font_size + delta).clamp(4.0_f32, 288.0_f32);
                        last_sz = style.font_size;
                    }
                }
            }
        }
        self.notify(format!("Font Size: {:.1} pt (Ctrl+[/])", last_sz));
    }

    pub fn sample_color_at_doc_pt(&mut self, doc_pt: egui::Pos2) -> ([u8; 4], String) {
        let page_dim = self.doc.format.dimensions_pt();

        // 1. High-Performance Raster Eyedropper: Sample exact RGB pixel from rendered page buffer!
        // This guarantees that text outlines, gradients, image pixels, and shadows are 100% accurate!
        if !self.doc.editing_master_page && self.eyedropper_page_buffer.is_none() {
            #[cfg(target_os = "windows")]
            {
                self.eyedropper_page_buffer = NativePageRasterizer::render_page_layout_to_rgb(
                    &self.doc,
                    self.doc.active_page_idx,
                    150.0_f32,
                );
            }
        }

        if let (false, &Some((w_px, h_px, ref rgb))) =
            (self.doc.editing_master_page, &self.eyedropper_page_buffer)
        {
            if doc_pt.x >= 0.0
                && doc_pt.x <= page_dim.x
                && doc_pt.y >= 0.0
                && doc_pt.y <= page_dim.y
            {
                let px_x = ((doc_pt.x / page_dim.x.max(1.0)) * w_px as f32).round() as usize;
                let px_y = ((doc_pt.y / page_dim.y.max(1.0)) * h_px as f32).round() as usize;
                let px_x = px_x.min(w_px.saturating_sub(1) as usize);
                let px_y = px_y.min(h_px.saturating_sub(1) as usize);
                let idx = (px_y * (w_px as usize) + px_x) * 3;
                if idx + 2 < rgb.len() {
                    let c = [rgb[idx], rgb[idx + 1], rgb[idx + 2], 255];
                    let elements = if self.doc.editing_master_page {
                        &self.doc.master_page.elements
                    } else {
                        &self.doc.pages[self.doc.active_page_idx].elements
                    };
                    let elem_name = elements
                        .values()
                        .rev()
                        .find(|e| e.visible && e.contains_doc_pt(doc_pt))
                        .map(|e| e.name.clone())
                        .unwrap_or_else(|| "Canvas Page".into());
                    return (c, format!("{}: Pixel ({}, {})", elem_name, px_x, px_y));
                }
            }
        }

        // 2. Mathematical Vector Fallback
        let elements = if self.doc.editing_master_page {
            &self.doc.master_page.elements
        } else {
            &self.doc.pages[self.doc.active_page_idx].elements
        };

        for (_id, elem) in elements.iter().rev() {
            let is_layer_visible = self
                .doc
                .layers
                .iter()
                .find(|l| l.id == elem.layer_id)
                .map(|l| l.visible)
                .unwrap_or(true);
            if elem.visible && is_layer_visible && elem.contains_doc_pt(doc_pt) {
                if let Some(res) = self.extract_elem_color(elem, doc_pt) {
                    return res;
                }
            }
        }

        if !self.doc.editing_master_page && self.doc.show_master_items {
            for (_id, elem) in self.doc.master_page.elements.iter().rev() {
                let is_layer_visible = self
                    .doc
                    .layers
                    .iter()
                    .find(|l| l.id == elem.layer_id)
                    .map(|l| l.visible)
                    .unwrap_or(true);
                if elem.visible && is_layer_visible && elem.contains_doc_pt(doc_pt) {
                    if let Some(res) = self.extract_elem_color(elem, doc_pt) {
                        return res;
                    }
                }
            }
        }

        (
            [255, 255, 255, 255],
            "Canvas Background (White)".to_string(),
        )
    }

    fn extract_elem_color(
        &self,
        elem: &LayoutElement,
        doc_pt: egui::Pos2,
    ) -> Option<([u8; 4], String)> {
        let r = elem.rect();
        let local_pt = if elem.rotation_deg == 0.0_f32 {
            doc_pt
        } else {
            let center = r.center();
            let rad = -elem.rotation_deg.to_radians();
            let dx = doc_pt.x - center.x;
            let dy = doc_pt.y - center.y;
            egui::pos2(
                center.x + dx * rad.cos() - dy * rad.sin(),
                center.y + dx * rad.sin() + dy * rad.cos(),
            )
        };

        match &elem.payload {
            ElementPayload::Shape { fill, stroke, .. } => {
                let sw = stroke.width.max(1.0);
                let near_border = sw > 0.0
                    && ((local_pt.x - r.min.x).abs() <= sw * 1.5
                        || (r.max.x - local_pt.x).abs() <= sw * 1.5
                        || (local_pt.y - r.min.y).abs() <= sw * 1.5
                        || (r.max.y - local_pt.y).abs() <= sw * 1.5);
                if near_border && stroke.color[3] > 0 {
                    return Some((stroke.color, format!("{}: Border", elem.name)));
                }
                match fill {
                    FillStyle::Solid(fc) => Some((*fc, format!("{}: Fill", elem.name))),
                    FillStyle::LinearGradient {
                        start_color,
                        end_color,
                        ..
                    } => {
                        let t = ((local_pt.x - r.min.x) / r.width().max(1.0)).clamp(0.0, 1.0);
                        let lerp =
                            |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                        let c = [
                            lerp(start_color[0], end_color[0]),
                            lerp(start_color[1], end_color[1]),
                            lerp(start_color[2], end_color[2]),
                            255,
                        ];
                        Some((c, format!("{}: Gradient", elem.name)))
                    }
                    FillStyle::None => {
                        if stroke.width > 0.0 {
                            Some((stroke.color, format!("{}: Stroke", elem.name)))
                        } else {
                            None // Transparent fill passes through
                        }
                    }
                }
            }
            ElementPayload::TextFrame {
                text,
                style,
                padding_pt,
                ..
            } => {
                let pad_l = padding_pt[3];
                let pad_t = padding_pt[0];
                let pad_r = padding_pt[1];
                let pad_b = padding_pt[2];
                let text_w = estimate_pdf_text_width(text.trim(), style.font_size, style.bold);
                let text_h = style.font_size * style.line_height_factor.clamp(0.8, 3.0);
                let usable_w = (r.width() - pad_l - pad_r).max(10.0);
                let usable_h = (r.height() - pad_t - pad_b).max(10.0);

                let x0 = match style.align {
                    HorizontalAlign::Left | HorizontalAlign::Justified => r.min.x + pad_l,
                    HorizontalAlign::Center => r.min.x + pad_l + (usable_w - text_w).max(0.0) * 0.5,
                    HorizontalAlign::Right => r.max.x - pad_r - text_w,
                };
                let y0 = r.min.y + pad_t + (usable_h - text_h).max(0.0) * 0.5;
                let text_box = egui::Rect::from_min_size(
                    egui::pos2(x0 - 4.0, y0 - 4.0),
                    egui::vec2(text_w + 8.0, text_h + 8.0),
                );

                if text_box.contains(local_pt) || text.trim().is_empty() {
                    let has_outline = style.outline_width > 0.0 && style.outline_color[3] > 0;
                    if has_outline {
                        Some((
                            style.color,
                            format!(
                                "Text: {} (Outline: #{:02X}{:02X}{:02X})",
                                elem.name,
                                style.outline_color[0],
                                style.outline_color[1],
                                style.outline_color[2]
                            ),
                        ))
                    } else {
                        Some((style.color, format!("Text: {}", elem.name)))
                    }
                } else {
                    None // Pass-through to shape or banner underneath!
                }
            }
            ElementPayload::PictureFrame {
                image_path,
                asset_name,
                fill,
                stroke,
                crop,
                flip_h,
                flip_v,
                ..
            } => {
                let path_to_try = image_path.as_deref().or(Some(asset_name.as_str()));
                if let Some(path) = path_to_try {
                    if let Some((w, h, rgba)) = load_image_bytes(path) {
                        let mut u = ((local_pt.x - r.min.x) / r.width().max(1.0)).clamp(0.0, 1.0);
                        let mut v = ((local_pt.y - r.min.y) / r.height().max(1.0)).clamp(0.0, 1.0);
                        if *flip_h {
                            u = 1.0 - u;
                        }
                        if *flip_v {
                            v = 1.0 - v;
                        }
                        let eff_l = crop.left.clamp(0.0, 0.90);
                        let eff_r = crop.right.clamp(0.0, (0.95 - eff_l).max(0.0));
                        let eff_t = crop.top.clamp(0.0, 0.90);
                        let eff_b = crop.bottom.clamp(0.0, (0.95 - eff_t).max(0.0));
                        let img_u = eff_l + u * (1.0 - eff_l - eff_r);
                        let img_v = eff_t + v * (1.0 - eff_t - eff_b);
                        let px_x = ((img_u * (w as f32)).round() as usize).min(w.saturating_sub(1));
                        let px_y = ((img_v * (h as f32)).round() as usize).min(h.saturating_sub(1));
                        let idx = (px_y * w + px_x) * 4;
                        if idx + 3 < rgba.len() {
                            let a = rgba[idx + 3];
                            if a > 30 {
                                return Some((
                                    [rgba[idx], rgba[idx + 1], rgba[idx + 2], 255],
                                    format!("Image Pixel ({}, {})", px_x, px_y),
                                ));
                            }
                        }
                    }
                }
                if let FillStyle::Solid(fc) = fill {
                    Some((*fc, format!("{}: Frame Fill", elem.name)))
                } else if stroke.width > 0.0 {
                    Some((stroke.color, format!("{}: Frame Border", elem.name)))
                } else {
                    None
                }
            }
            ElementPayload::Table {
                border_color,
                header_fill,
                alt_row_fill,
                rows,
                row_heights,
                ..
            } => {
                let rel_y = local_pt.y - r.min.y;
                let eff_row_h = if row_heights.len() == *rows {
                    row_heights.clone()
                } else {
                    vec![r.height() / (*rows as f32).max(1.0); *rows]
                };
                let mut accum = 0.0;
                let mut hit_r = 0;
                for (ri, &rh) in eff_row_h.iter().enumerate() {
                    accum += rh;
                    if rel_y <= accum {
                        hit_r = ri;
                        break;
                    }
                }
                if hit_r == 0 {
                    if let Some(hf) = header_fill {
                        return Some((*hf, format!("{}: Header Cell", elem.name)));
                    }
                } else if hit_r % 2 == 1 {
                    if let Some(af) = alt_row_fill {
                        return Some((*af, format!("{}: Alt Cell", elem.name)));
                    }
                }
                Some((*border_color, format!("{}: Table Border", elem.name)))
            }
        }
    }

    pub fn apply_eyedropper_color(&mut self, rgba: [u8; 4], is_outline: bool) {
        let hex = format!("#{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2]);
        let target = self.eyedropper_target.take();
        let editable_targets = !self.active_selected_unlocked_ids().is_empty();
        let has_any_selection = self.selected_id.is_some() || !self.selected_ids.is_empty();
        // Only create an undo step when a document element will really change.
        if editable_targets {
            self.snapshot_for_undo();
        }

        // Always update active working colors and recent swatches (GIMP standard)
        if !is_outline {
            self.active_fill_color = rgba;
        } else {
            self.active_stroke_color = rgba;
        }
        if !self.recent_colors.contains(&rgba) {
            self.recent_colors.insert(0, rgba);
            if self.recent_colors.len() > 16 {
                self.recent_colors.pop();
            }
        }

        // Targeted pick from Inspector buttons (Text Color, Text Outline, Fill, Border)
        if let Some(target) = target {
            match target {
                EyedropperTarget::TextColor => {
                    self.set_selected_color(rgba, false);
                    self.notify(format!("Eyedropper: Set Text Color to {}", hex));
                }
                EyedropperTarget::TextOutline => {
                    self.set_selected_color(rgba, true);
                    self.notify(format!("Eyedropper: Set Text Outline to {}", hex));
                }
                EyedropperTarget::Fill => {
                    self.set_selected_color(rgba, false);
                    self.notify(format!("Eyedropper: Set Fill Color to {}", hex));
                }
                EyedropperTarget::Outline => {
                    self.set_selected_color(rgba, true);
                    self.notify(format!("Eyedropper: Set Border Color to {}", hex));
                }
            }
            self.active_tool = ToolKind::Pointer;
            self.eyedropper_page_buffer = None;
            return;
        }

        // Intelligent Eyedropper: apply directly to editable selected elements.
        if editable_targets {
            self.set_selected_color(rgba, is_outline);
            if !is_outline {
                self.notify(format!("💧 Sampled {} into Fill", hex));
            } else {
                self.notify(format!("💧 Sampled {} into Outline", hex));
            }
        } else if has_any_selection {
            self.notify(format!(
                "Selection is locked; {} only updated the active color",
                hex
            ));
        } else {
            if !is_outline {
                self.notify(format!("💧 Sampled {} into Active Fill", hex));
            } else {
                self.notify(format!("💧 Sampled {} into Active Outline", hex));
            }
        }
    }

    pub fn set_selected_color(&mut self, rgba: [u8; 4], is_stroke: bool) {
        let target_ids = self.active_selected_unlocked_ids();
        if target_ids.is_empty() {
            return;
        }
        let mut notify_msg: Option<&'static str> = None;
        if self.doc.editing_master_page {
            for id in &target_ids {
                if let Some(elem) = self.doc.master_page.elements.get_mut(id) {
                    apply_color_to_payload(&mut elem.payload, rgba, is_stroke, &mut notify_msg);
                }
            }
        } else if let Some(page) = self.doc.pages.get_mut(self.doc.active_page_idx) {
            for id in &target_ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    apply_color_to_payload(&mut elem.payload, rgba, is_stroke, &mut notify_msg);
                }
            }
        }
        if let Some(msg) = notify_msg {
            self.print_preview_tex = None;
            self.eyedropper_page_buffer = None;
            self.preflight_dirty = true;
            self.notify(msg);
        }
    }

    pub fn set_selected_fill(&mut self, new_fill: FillStyle) {
        let target_ids = self.active_selected_unlocked_ids();
        if target_ids.is_empty() {
            return;
        }
        let has_shape = self
            .current_page_map()
            .map(|page| {
                target_ids.iter().any(|id| {
                    page.get(id)
                        .map(|e| matches!(e.payload, ElementPayload::Shape { .. }))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        if !has_shape {
            return;
        }
        self.snapshot_for_undo();
        let mut did_update = false;
        if self.doc.editing_master_page {
            for id in &target_ids {
                if let Some(elem) = self.doc.master_page.elements.get_mut(id) {
                    if let ElementPayload::Shape { fill, .. } = &mut elem.payload {
                        *fill = new_fill;
                        did_update = true;
                    }
                }
            }
        } else if let Some(page) = self.doc.pages.get_mut(self.doc.active_page_idx) {
            for id in &target_ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    if let ElementPayload::Shape { fill, .. } = &mut elem.payload {
                        *fill = new_fill;
                        did_update = true;
                    }
                }
            }
        }
        if did_update {
            self.print_preview_tex = None;
            self.preflight_dirty = true;
            self.notify("Removed Fill (Transparent)");
        }
    }

    pub fn set_selected_stroke_width(&mut self, w: f32) {
        let target_ids = self.active_selected_unlocked_ids();
        if target_ids.is_empty() {
            return;
        }
        self.snapshot_for_undo();
        let mut notify_msg: Option<&'static str> = None;
        if self.doc.editing_master_page {
            for id in &target_ids {
                if let Some(elem) = self.doc.master_page.elements.get_mut(id) {
                    match &mut elem.payload {
                        ElementPayload::Shape { stroke, .. } => {
                            stroke.width = w;
                            notify_msg = Some("Removed Border");
                        }
                        ElementPayload::PictureFrame { stroke, .. } => {
                            stroke.width = w;
                            notify_msg = Some("Removed Border");
                        }
                        ElementPayload::Table { border_width, .. } => {
                            *border_width = w;
                            notify_msg = Some("Removed Border");
                        }
                        ElementPayload::TextFrame { style, .. } => {
                            style.outline_width = w;
                            notify_msg = Some(if w == 0.0 {
                                "Removed Text Outline"
                            } else {
                                "Changed Text Outline Width"
                            });
                        }
                    }
                }
            }
        } else if let Some(page) = self.doc.pages.get_mut(self.doc.active_page_idx) {
            for id in &target_ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    match &mut elem.payload {
                        ElementPayload::Shape { stroke, .. } => {
                            stroke.width = w;
                            notify_msg = Some("Removed Border");
                        }
                        ElementPayload::PictureFrame { stroke, .. } => {
                            stroke.width = w;
                            notify_msg = Some("Removed Border");
                        }
                        ElementPayload::Table { border_width, .. } => {
                            *border_width = w;
                            notify_msg = Some("Removed Border");
                        }
                        ElementPayload::TextFrame { style, .. } => {
                            style.outline_width = w;
                            notify_msg = Some(if w == 0.0 {
                                "Removed Text Outline"
                            } else {
                                "Changed Text Outline Width"
                            });
                        }
                    }
                }
            }
        }
        if let Some(msg) = notify_msg {
            self.print_preview_tex = None;
            self.preflight_dirty = true;
            self.notify(msg);
        }
    }

    pub fn insert_table_direct(&mut self, rows: usize, cols: usize) {
        if rows == 0 || cols == 0 || rows > 512 || cols > 512 {
            self.notify("Table dimensions must be between 1 and 512 rows/columns");
            return;
        }
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        let w = 240.0_f32;
        let h = (rows as f32) * 26.0_f32;
        let col_w = w / (cols as f32).max(1.0);
        let row_h = 26.0_f32;
        let elem = LayoutElement {
            id: new_id,
            name: format!("Table #{}", new_id),
            x: (page_dim.x - w) * 0.5_f32,
            y: (page_dim.y - h) * 0.5_f32,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows,
                cols,
                cells: vec![vec![String::new(); cols]; rows],
                col_widths: vec![col_w; cols],
                row_heights: vec![row_h; rows],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 4.0_f32,
                border_color: [180, 200, 225, 255],
                border_width: 1.0_f32,
                header_fill: Some([225, 235, 250, 255]),
                alt_row_fill: Some([248, 250, 254, 255]),
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
            smart_connector: None,

            vector_path: None,
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.editing_table_cell = Some((new_id, 0, 0));
        self.just_started_table_edit = true;
        self.notify("Inserted Table (Type text directly in cells)");
    }

    pub fn insert_shape_direct(&mut self, kind: ShapeKind, name: &str) {
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let page_dim = self.doc.format.dimensions_pt();
        // Thin line kinds are rotated rects (length × 2 pt). Double-headed arrows and left
        // arrows used to fall through to a 100×100 square; the orthogonal connector keeps a
        // real bounding box for its bends.
        let thin_line = kind.is_thin_line();
        let w = if thin_line { 150.0_f32 } else { 100.0_f32 };
        let h = if thin_line { 2.0_f32 } else { 100.0_f32 };
        let elem = LayoutElement {
            id: new_id,
            name: format!("{} #{}", name, new_id),
            x: (page_dim.x - w) * 0.5_f32,
            y: (page_dim.y - h) * 0.5_f32,
            width: w,
            height: h,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            text_wrap: Default::default(),
            payload: default_shape_payload(kind),
            smart_connector: None,

            vector_path: None,
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.select_single(Some(new_id));
        self.active_tool = ToolKind::Pointer;
        self.notify(format!("Inserted {}", name));
    }

    /// True when exactly two unlocked, non-connector objects are selected on the current page.
    pub fn can_create_smart_connector(&self) -> bool {
        if self.selected_ids.len() != 2 {
            return false;
        }
        let Some(elements) = self.current_page_map() else {
            return false;
        };
        self.selected_ids.iter().all(|id| {
            elements
                .get(id)
                .map(|elem| {
                    !elem.locked
                        && elem.smart_connector.is_none()
                        && !matches!(
                            elem.payload,
                            ElementPayload::Shape {
                                kind: ShapeKind::OrthogonalConnector,
                                ..
                            }
                        )
                })
                .unwrap_or(false)
        })
    }

    pub fn selected_has_smart_connector(&self) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        self.current_page_map()
            .and_then(|elements| elements.get(&id))
            .map(|elem| elem.smart_connector.is_some())
            .unwrap_or(false)
    }

    /// Create a smart connector between the two selected objects. The connector's route is
    /// derived from the target boxes and updates live when either object moves.
    pub fn connect_selected_with_smart_connector(&mut self) -> bool {
        if !self.can_create_smart_connector() {
            self.notify("Select exactly two unlocked objects to connect");
            return false;
        }
        let mut ids = self.selected_ids.iter().copied();
        let Some(start_id) = ids.next() else {
            return false;
        };
        let Some(end_id) = ids.next() else {
            return false;
        };
        let Some(binding) = crate::connectors::binding_between(start_id, end_id) else {
            return false;
        };
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let elem = LayoutElement {
            id: new_id,
            name: format!("Smart Connector #{}", new_id),
            x: 0.0_f32,
            y: 0.0_f32,
            width: 1.0_f32,
            height: 1.0_f32,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            smart_connector: Some(binding),
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::OrthogonalConnector,
                fill: FillStyle::None,
                stroke: StrokeStyle {
                    color: DEFAULT_SHAPE_STROKE,
                    width: DEFAULT_SHAPE_STROKE_WIDTH,
                    ..StrokeStyle::default()
                },
                shadow: ShadowEffect::default(),
            },

            vector_path: None,
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        page.elements.insert(new_id, elem);
        self.doc.refresh_smart_connectors();
        self.select_single(Some(new_id));
        self.active_tool = ToolKind::Pointer;
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Created Smart Connector (routed and attached)");
        true
    }

    /// Convert the selected attached connector into a free-standing orthogonal connector.
    pub fn detach_selected_smart_connector(&mut self) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        let attached = self
            .current_page_map()
            .and_then(|elements| elements.get(&id))
            .map(|elem| elem.smart_connector.is_some())
            .unwrap_or(false);
        if !attached {
            return false;
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        if let Some(elem) = page.elements.get_mut(&id) {
            elem.smart_connector = None;
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Detached Smart Connector");
        true
    }

    /// Apply a curated Style Gallery preset to every matching selected object.
    pub fn apply_gallery_preset_to_selected(
        &mut self,
        preset: style_gallery::GalleryPreset,
    ) -> usize {
        let ids = self.active_selected_unlocked_ids();
        if ids.is_empty() {
            self.notify("Select one or more objects for the Style Gallery");
            return 0;
        }
        let has_match = self
            .current_page_map()
            .map(|page| {
                ids.iter().any(|id| {
                    page.get(id)
                        .map(|elem| match preset.category() {
                            style_gallery::GalleryCategory::Shapes => matches!(
                                elem.payload,
                                ElementPayload::Shape { .. } | ElementPayload::PictureFrame { .. }
                            ),
                            style_gallery::GalleryCategory::Text => {
                                matches!(elem.payload, ElementPayload::TextFrame { .. })
                            }
                            style_gallery::GalleryCategory::Images => {
                                matches!(elem.payload, ElementPayload::PictureFrame { .. })
                            }
                        })
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        if !has_match {
            self.notify(format!(
                "Style Gallery '{}' needs a matching selected object",
                preset.name()
            ));
            return 0;
        }
        self.snapshot_for_undo();
        let mut count = 0usize;
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for id in ids {
            if let Some(elem) = page.elements.get_mut(&id) {
                if preset.apply_to_element(elem) {
                    count += 1;
                }
            }
        }
        if count > 0 {
            self.clear_transient_modes();
            self.invalidate_dirty_cache();
            self.preflight_dirty = true;
            self.print_preview_tex = None;
            self.notify(format!(
                "Applied '{}' Gallery style to {} object(s)",
                preset.name(),
                count
            ));
        }
        count
    }

    /// Find the chart group represented by the current selection, if any.
    pub fn selected_chart_group(&self) -> Option<u64> {
        let mut ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids.into_iter().find_map(|id| {
            self.doc
                .element_groups
                .get(&id)
                .copied()
                .filter(|gid| self.doc.chart_groups.contains_key(gid))
        })
    }

    fn chart_group_bounds(&self, group_id: u64) -> Option<egui::Rect> {
        let page = self.current_page_map()?;
        let mut bounds: Option<egui::Rect> = None;
        for (id, elem) in page {
            if self.doc.element_groups.get(id).copied() == Some(group_id) {
                let rect = elem.rect();
                bounds = Some(match bounds {
                    Some(existing) => existing.union(rect),
                    None => rect,
                });
            }
        }
        bounds
    }

    pub fn open_new_chart_dialog(&mut self) {
        self.chart_dialog_editing_group = None;
        self.chart_dialog_spec = charts::default_chart_spec();
        self.show_chart_dialog = true;
    }

    pub fn open_edit_chart_dialog(&mut self) -> bool {
        let Some(group_id) = self.selected_chart_group() else {
            self.notify("Select a chart to edit it");
            return false;
        };
        let Some(spec) = self.doc.chart_groups.get(&group_id).cloned() else {
            self.notify("Selected group is not a chart");
            return false;
        };
        self.chart_dialog_editing_group = Some(group_id);
        self.chart_dialog_spec = spec;
        self.show_chart_dialog = true;
        true
    }

    /// Insert a new chart group or rebuild the chart group being edited.
    pub fn apply_chart_dialog(&mut self) -> bool {
        let mut spec = self.chart_dialog_spec.clone();
        charts::normalize_chart_spec(&mut spec);
        let editing_group = self.chart_dialog_editing_group;
        let (origin, width, height, group_id) = if let Some(group_id) = editing_group {
            let Some(bounds) = self.chart_group_bounds(group_id) else {
                self.notify("The selected chart has no visible group members");
                return false;
            };
            (
                bounds.min,
                bounds.width().max(240.0_f32),
                bounds.height().max(180.0_f32),
                group_id,
            )
        } else {
            let mut group_id = self.next_group_id();
            while self.doc.chart_groups.contains_key(&group_id) {
                group_id = group_id.saturating_add(1).max(1);
            }
            let page_dim = self.doc.format.dimensions_pt();
            let width = 420.0_f32.min((page_dim.x - 40.0_f32).max(240.0_f32));
            let height = 280.0_f32.min((page_dim.y - 40.0_f32).max(180.0_f32));
            (
                egui::pos2(
                    (page_dim.x - width) * 0.5_f32,
                    (page_dim.y - height) * 0.5_f32,
                ),
                width,
                height,
                group_id,
            )
        };

        let old_group_ids: Vec<ElementId> = if editing_group.is_some() {
            self.current_page_map()
                .map(|page| {
                    page.iter()
                        .filter(|(id, _)| {
                            self.doc.element_groups.get(id).copied() == Some(group_id)
                        })
                        .map(|(id, _)| *id)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        self.snapshot_for_undo();
        let first_id = self.allocate_next_id();
        let (elements, next_id) = charts::build_chart_elements(
            &spec,
            origin,
            width,
            height,
            first_id,
            group_id,
            self.doc.active_layer_id,
        );
        self.doc.next_element_id = next_id.max(self.doc.next_element_id);
        let new_ids: Vec<ElementId> = elements.iter().map(|elem| elem.id).collect();
        for id in &old_group_ids {
            self.doc.element_groups.remove(id);
        }
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in old_group_ids {
                page.elements.remove(&id);
            }
            for elem in elements {
                page.elements.insert(elem.id, elem);
            }
        }
        for id in new_ids {
            self.doc.element_groups.insert(id, group_id);
        }
        self.doc.chart_groups.insert(group_id, spec);
        self.show_chart_dialog = false;
        self.chart_dialog_editing_group = None;
        if let Some(first_id) = self
            .doc
            .element_groups
            .iter()
            .find(|(_, gid)| **gid == group_id)
            .map(|(id, _)| *id)
        {
            self.select_single(Some(first_id));
        }
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(if editing_group.is_some() {
            "Updated Chart"
        } else {
            "Inserted Chart"
        });
        true
    }

    pub fn selected_has_vector_path(&self) -> bool {
        let mut ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        self.current_page_map()
            .map(|page| {
                ids.iter().any(|id| {
                    page.get(id)
                        .map(|elem| elem.vector_path.is_some())
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    }

    /// Apply a wave, arc, bulge, or pinch warp to the selected path or supported shape.
    pub fn apply_selected_path_warp(
        &mut self,
        mode: crate::vector_warp::WarpMode,
        amount_percent: f32,
        frequency: f32,
        subdivisions: usize,
    ) -> bool {
        let Some(id) = self
            .selected_id
            .or_else(|| self.selected_ids.iter().next().copied())
        else {
            self.notify("Select a path or supported shape to warp");
            return false;
        };
        let eligible = self
            .current_page_map()
            .and_then(|page| page.get(&id))
            .map(|elem| {
                !elem.locked
                    && elem.smart_connector.is_none()
                    && (elem.vector_path.is_some()
                        || matches!(
                            &elem.payload,
                            ElementPayload::Shape { kind, .. }
                                if vector_path::shape_local_polygon(*kind).is_some()
                        ))
            })
            .unwrap_or(false);
        if !eligible {
            self.notify("Select an unlocked vector path or supported shape to warp");
            return false;
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&id) else {
            return false;
        };
        if elem.vector_path.is_none() && !vector_path::convert_shape_to_path(elem) {
            self.notify("This shape cannot be converted to a path for warping");
            return false;
        }
        let Some(path) = elem.vector_path.clone() else {
            self.notify("The selection has no vector path to warp");
            return false;
        };
        let amount = if amount_percent.is_finite() {
            (amount_percent / 100.0_f32).clamp(0.0_f32, 0.25_f32)
        } else {
            0.0_f32
        };
        let mut warped =
            crate::vector_warp::warp_path(&path, mode, amount, frequency, subdivisions);
        if matches!(
            mode,
            crate::vector_warp::WarpMode::Bulge
                | crate::vector_warp::WarpMode::Pinch
                | crate::vector_warp::WarpMode::Twist
        ) {
            let min_x = warped
                .nodes
                .iter()
                .map(|node| node.x)
                .fold(f32::INFINITY, f32::min);
            let max_x = warped
                .nodes
                .iter()
                .map(|node| node.x)
                .fold(f32::NEG_INFINITY, f32::max);
            let min_y = warped
                .nodes
                .iter()
                .map(|node| node.y)
                .fold(f32::INFINITY, f32::min);
            let max_y = warped
                .nodes
                .iter()
                .map(|node| node.y)
                .fold(f32::NEG_INFINITY, f32::max);
            if min_x.is_finite()
                && max_x.is_finite()
                && min_y.is_finite()
                && max_y.is_finite()
                && (min_x < 0.0_f32 || min_y < 0.0_f32 || max_x > 1.0_f32 || max_y > 1.0_f32)
            {
                let old_x = elem.x;
                let old_y = elem.y;
                let old_width = elem.width.max(1.0e-3_f32);
                let old_height = elem.height.max(1.0e-3_f32);
                let span_x = (max_x - min_x).max(1.0e-3_f32);
                let span_y = (max_y - min_y).max(1.0e-3_f32);
                for node in &mut warped.nodes {
                    node.x = ((node.x - min_x) / span_x).clamp(0.0_f32, 1.0_f32);
                    node.y = ((node.y - min_y) / span_y).clamp(0.0_f32, 1.0_f32);
                }
                elem.x = old_x + min_x * old_width;
                elem.y = old_y + min_y * old_height;
                elem.width = old_width * span_x;
                elem.height = old_height * span_y;
            }
        }
        elem.vector_path = Some(warped);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Warped vector path");
        true
    }

    pub fn can_convert_selected_shape_to_path(&self) -> bool {
        let Some(id) = self.selected_id.or_else(|| {
            (self.selected_ids.len() == 1)
                .then(|| self.selected_ids.iter().next().copied())
                .flatten()
        }) else {
            return false;
        };
        self.current_page_map()
            .and_then(|page| page.get(&id))
            .map(|elem| {
                !elem.locked
                    && elem.vector_path.is_none()
                    && elem.smart_connector.is_none()
                    && matches!(
                        &elem.payload,
                        ElementPayload::Shape { kind, .. }
                            if vector_path::shape_local_polygon(*kind).is_some()
                    )
            })
            .unwrap_or(false)
    }

    pub fn convert_selected_shape_to_path(&mut self) -> bool {
        if !self.can_convert_selected_shape_to_path() {
            self.notify("Select one supported unlocked shape to convert to a path");
            return false;
        }
        let Some(id) = self
            .selected_id
            .or_else(|| self.selected_ids.iter().next().copied())
        else {
            return false;
        };
        self.snapshot_for_undo();
        let changed = {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            page.elements
                .get_mut(&id)
                .map(vector_path::convert_shape_to_path)
                .unwrap_or(false)
        };
        if !changed {
            self.notify("This shape cannot be converted to a path");
            return false;
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Converted shape to editable path");
        true
    }

    fn selected_boolean_pair(&self) -> Option<(ElementId, ElementId)> {
        if self.selected_ids.len() != 2 {
            return None;
        }
        let mut ids = self.selected_ids.iter().copied();
        let a = ids.next()?;
        let b = ids.next()?;
        let page = self.current_page_map()?;
        let left = page.get(&a)?;
        let right = page.get(&b)?;
        if left.locked || right.locked {
            return None;
        }
        if vector_path::element_page_polygon(left).is_none()
            || vector_path::element_page_polygon(right).is_none()
        {
            return None;
        }
        Some((a, b))
    }

    pub fn can_boolean_selected_paths(&self) -> bool {
        self.selected_boolean_pair().is_some()
    }

    pub fn boolean_selected_paths(&mut self, op: vector_path::PathBooleanOp) -> bool {
        let Some((left_id, right_id)) = self.selected_boolean_pair() else {
            self.notify("Select exactly two closed shapes/paths for Shape Operations");
            return false;
        };
        let (left, right) = {
            let Some(page) = self.current_page_map() else {
                return false;
            };
            let Some(left) = page.get(&left_id).cloned() else {
                return false;
            };
            let Some(right) = page.get(&right_id).cloned() else {
                return false;
            };
            (left, right)
        };
        let Some(result) = vector_path::boolean_elements(&left, &right, op) else {
            self.notify("Shape Operations did not produce a usable polygon");
            return false;
        };
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let mut result_elem = left;
        result_elem.id = new_id;
        result_elem.name = format!("{} Path #{}", op.label(), new_id);
        result_elem.x = result.bounds.min.x;
        result_elem.y = result.bounds.min.y;
        result_elem.width = result.bounds.width().max(1.0_f32);
        result_elem.height = result.bounds.height().max(1.0_f32);
        result_elem.rotation_deg = 0.0_f32;
        result_elem.visible = true;
        result_elem.smart_connector = None;
        result_elem.vector_path = Some(VectorPath {
            nodes: result.nodes,
            closed: true,
        });
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            page.elements.remove(&left_id);
            page.elements.remove(&right_id);
            page.elements.insert(new_id, result_elem);
        }
        self.doc.element_groups.remove(&left_id);
        self.doc.element_groups.remove(&right_id);
        self.select_single(Some(new_id));
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        if result.simplified {
            self.notify(format!(
                "{} Path: result simplified to the largest contour",
                op.label()
            ));
        } else {
            self.notify(format!("{} Path", op.label()));
        }
        true
    }

    /// Split two closed shapes into their non-overlapping regions: left-only, intersection,
    /// and right-only. This is the non-interactive "Divide" shape-builder operation.
    pub fn divide_selected_paths(&mut self) -> bool {
        let Some((left_id, right_id)) = self.selected_boolean_pair() else {
            self.notify("Select exactly two closed shapes/paths for Divide");
            return false;
        };
        let (left, right) = {
            let Some(page) = self.current_page_map() else {
                return false;
            };
            let Some(left) = page.get(&left_id).cloned() else {
                return false;
            };
            let Some(right) = page.get(&right_id).cloned() else {
                return false;
            };
            (left, right)
        };
        let mut regions: Vec<(LayoutElement, vector_path::PathBooleanResult, &'static str)> =
            Vec::new();
        for (source, op, other, label) in [
            (
                &left,
                vector_path::PathBooleanOp::Intersect,
                &right,
                "Intersection",
            ),
            (
                &left,
                vector_path::PathBooleanOp::Subtract,
                &right,
                "Left Region",
            ),
            (
                &right,
                vector_path::PathBooleanOp::Subtract,
                &left,
                "Right Region",
            ),
        ] {
            if let Some(result) = vector_path::boolean_elements(source, other, op) {
                regions.push((source.clone(), result, label));
            }
        }
        if regions.is_empty() {
            self.notify("Divide did not produce any usable regions");
            return false;
        }
        self.snapshot_for_undo();
        let mut new_ids = Vec::new();
        for (source, result, label) in &regions {
            let new_id = self.allocate_next_id();
            let mut result_elem = source.clone();
            result_elem.id = new_id;
            result_elem.name = format!("Divide {} #{}", label, new_id);
            result_elem.x = result.bounds.min.x;
            result_elem.y = result.bounds.min.y;
            result_elem.width = result.bounds.width().max(1.0_f32);
            result_elem.height = result.bounds.height().max(1.0_f32);
            result_elem.rotation_deg = 0.0_f32;
            result_elem.visible = true;
            result_elem.smart_connector = None;
            result_elem.vector_path = Some(VectorPath {
                nodes: result.nodes.clone(),
                closed: true,
            });
            new_ids.push((new_id, result_elem));
        }
        let first_new_id = new_ids.first().map(|(id, _)| *id);
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            page.elements.remove(&left_id);
            page.elements.remove(&right_id);
            for (new_id, result_elem) in new_ids {
                page.elements.insert(new_id, result_elem);
            }
        }
        self.doc.element_groups.remove(&left_id);
        self.doc.element_groups.remove(&right_id);
        self.select_single(first_new_id);
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!("Divided into {} region(s)", regions.len()));
        true
    }

    pub fn open_path_node_editor(&mut self, id: ElementId) -> bool {
        let Some(path) = self
            .current_page_map()
            .and_then(|page| page.get(&id))
            .and_then(|elem| elem.vector_path.clone())
        else {
            self.notify("Select a path shape to edit its nodes");
            return false;
        };
        self.path_node_edit_id = Some(id);
        self.path_node_buffer = path;
        self.show_path_node_dialog = true;
        true
    }

    pub fn apply_path_node_editor(&mut self) -> bool {
        let Some(id) = self.path_node_edit_id else {
            return false;
        };
        let mut path = self.path_node_buffer.clone();
        path.nodes.truncate(10_000);
        for node in &mut path.nodes {
            if !node.x.is_finite() {
                node.x = 0.0_f32;
            }
            if !node.y.is_finite() {
                node.y = 0.0_f32;
            }
            node.x = node.x.clamp(0.0_f32, 1.0_f32);
            node.y = node.y.clamp(0.0_f32, 1.0_f32);
        }
        if path.closed && path.nodes.len() < 3 {
            self.notify("A closed path needs at least three nodes");
            return false;
        }
        if !path.closed && path.nodes.len() < 2 {
            self.notify("An open path needs at least two nodes");
            return false;
        }
        self.snapshot_for_undo();
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            let Some(elem) = page.elements.get_mut(&id) else {
                return false;
            };
            elem.vector_path = Some(path);
        }
        self.show_path_node_dialog = false;
        self.path_node_edit_id = None;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Updated Path Nodes");
        true
    }

    /// Build an editable two-column contents table from text frames linked to Heading 1..6
    /// paragraph styles. Page numbers use the document's page-numbering sections/format.
    /// (group id, symbol id) for the primary selected element when it is a symbol instance.
    pub fn selected_symbol_instance(&self) -> Option<(u64, u64)> {
        let mut ids: Vec<ElementId> = self.selected_ids.iter().copied().collect();
        if let Some(id) = self.selected_id {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        for id in ids {
            if let Some(group_id) = self.doc.element_groups.get(&id).copied() {
                if let Some(symbol_id) = self.doc.symbol_groups.get(&group_id).copied() {
                    return Some((group_id, symbol_id));
                }
            }
        }
        None
    }

    /// Open the rename dialog for a symbol definition.
    pub fn open_symbol_rename_dialog(&mut self, symbol_id: u64) -> bool {
        let Some(symbol) = self.doc.symbols.get(&symbol_id) else {
            return false;
        };
        self.symbol_rename_id = Some(symbol_id);
        self.symbol_rename_buffer = symbol.name.clone();
        self.show_symbol_rename_dialog = true;
        true
    }

    /// Open the template editor for an existing symbol definition.
    pub fn open_symbol_template_dialog(&mut self, symbol_id: u64) -> bool {
        let Some(symbol) = self.doc.symbols.get(&symbol_id) else {
            self.notify("Symbol not found");
            return false;
        };
        if symbol.elements.is_empty() {
            self.notify("Symbol has no template elements");
            return false;
        }
        self.symbol_template_id = Some(symbol_id);
        self.symbol_template_draft = symbol.elements.clone();
        self.show_symbol_template_dialog = true;
        true
    }

    /// Rename a symbol definition while preserving its ID and all instance associations.
    pub fn rename_symbol(&mut self, symbol_id: u64, raw_name: &str) -> bool {
        let trimmed = raw_name.trim();
        let name: String = trimmed.chars().take(120).collect();
        if name.is_empty() {
            self.notify("Symbol name cannot be empty");
            return false;
        }
        let Some(current) = self.doc.symbols.get(&symbol_id).map(|s| s.name.clone()) else {
            self.notify("Symbol not found");
            return false;
        };
        if current == name {
            self.notify("Symbol name is unchanged");
            return false;
        }
        self.snapshot_for_undo();
        if let Some(symbol) = self.doc.symbols.get_mut(&symbol_id) {
            symbol.name = name.clone();
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!("Renamed Symbol to {}", name));
        true
    }

    /// Delete a symbol definition and detach all linked instances into normal groups.
    pub fn delete_symbol(&mut self, symbol_id: u64) -> bool {
        let Some(name) = self
            .doc
            .symbols
            .get(&symbol_id)
            .map(|symbol| symbol.name.clone())
        else {
            self.notify("Symbol not found");
            return false;
        };
        self.snapshot_for_undo();
        self.doc.symbols.remove(&symbol_id);
        let before = self.doc.symbol_groups.len();
        self.doc
            .symbol_groups
            .retain(|_, linked_symbol| *linked_symbol != symbol_id);
        let detached = before.saturating_sub(self.doc.symbol_groups.len());
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!(
            "Deleted {} ({} instance(s) detached)",
            name, detached
        ));
        true
    }

    /// Duplicate a symbol definition under a new ID and unique name.
    pub fn duplicate_symbol(&mut self, symbol_id: u64) -> Option<u64> {
        let symbol = self.doc.symbols.get(&symbol_id).cloned()?;
        let new_id = self
            .doc
            .symbols
            .keys()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        if new_id == u64::MAX {
            self.notify("Symbol ID limit reached");
            return None;
        }
        let base: String = format!("{} Copy", symbol.name.trim())
            .chars()
            .take(110)
            .collect();
        let mut name = base.clone();
        let mut suffix = 2u32;
        while self
            .doc
            .symbols
            .values()
            .any(|existing| existing.name == name)
        {
            name = format!("{} {}", base, suffix);
            suffix = suffix.saturating_add(1);
        }
        self.snapshot_for_undo();
        self.doc.symbols.insert(
            new_id,
            DocumentSymbol {
                id: new_id,
                name: name.clone(),
                elements: symbol.elements,
            },
        );
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!("Duplicated Symbol as {}", name));
        Some(new_id)
    }

    /// Turn the selected elements (or the primary group) into a linked symbol definition.
    pub fn create_symbol_from_selection(&mut self) -> bool {
        let selected = self.active_selected_unlocked_ids();
        if selected.is_empty() {
            self.notify("Select one or more objects to create a Symbol");
            return false;
        }
        let Some(page) = self.current_page_map() else {
            return false;
        };
        let group_ids: std::collections::HashSet<u64> = selected
            .iter()
            .filter_map(|id| self.doc.element_groups.get(id).copied())
            .collect();
        let group_id = if group_ids.is_empty() {
            self.next_group_id()
        } else if group_ids.len() == 1 {
            *group_ids.iter().next().expect("one group id")
        } else {
            self.notify("Select elements from one group at a time to create a Symbol");
            return false;
        };
        if self.doc.symbol_groups.contains_key(&group_id) {
            self.notify("That group is already a Symbol; use Update Symbol from Selection");
            return false;
        }
        let member_ids: Vec<ElementId> = if group_ids.is_empty() {
            selected.clone()
        } else {
            page.iter()
                .filter(|(id, _)| self.doc.element_groups.get(id).copied() == Some(group_id))
                .map(|(id, _)| *id)
                .collect()
        };
        if member_ids.is_empty() {
            return false;
        }
        let member_elements: Vec<LayoutElement> = member_ids
            .iter()
            .filter_map(|id| page.get(id).cloned())
            .collect();
        let template = symbols::capture_template(&member_elements);
        if template.is_empty() {
            self.notify("The selection could not be captured as a Symbol");
            return false;
        }
        let base_name = member_elements
            .first()
            .map(|elem| elem.name.trim())
            .filter(|name| !name.is_empty())
            .unwrap_or("Symbol");
        let name = format!("Symbol: {}", base_name);
        self.snapshot_for_undo();
        if group_ids.is_empty() {
            for id in &selected {
                self.doc.element_groups.insert(*id, group_id);
            }
        }
        let symbol_id = self
            .doc
            .symbols
            .keys()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        self.doc.symbols.insert(
            symbol_id,
            DocumentSymbol {
                id: symbol_id,
                name: name.clone(),
                elements: template,
            },
        );
        self.doc.symbol_groups.insert(group_id, symbol_id);
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!(
            "Created {} ({} element(s))",
            name,
            member_elements.len()
        ));
        true
    }

    /// Insert a linked instance of a symbol at the center of the active page.
    pub fn insert_symbol_instance(&mut self, symbol_id: u64) -> bool {
        let Some(symbol) = self.doc.symbols.get(&symbol_id).cloned() else {
            self.notify("Symbol not found");
            return false;
        };
        if symbol.elements.is_empty() {
            self.notify("Symbol has no elements");
            return false;
        }
        let (width, height) = symbols::template_bounds(&symbol.elements);
        let page_dim = self.doc.format.dimensions_pt();
        let instance_count = self
            .doc
            .symbol_groups
            .values()
            .filter(|id| **id == symbol_id)
            .count();
        let offset = (instance_count % 5) as f32 * 18.0_f32;
        let origin = symbols::centered_origin(
            egui::pos2(page_dim.x * 0.5_f32 + offset, page_dim.y * 0.5_f32 + offset),
            width,
            height,
        );
        self.snapshot_for_undo();
        let ids: Vec<ElementId> = (0..symbol.elements.len())
            .map(|_| self.allocate_next_id())
            .collect();
        let elements = symbols::instantiate_symbol(
            &symbol.elements,
            origin,
            width,
            height,
            &ids,
            self.doc.active_layer_id,
        );
        if elements.is_empty() {
            self.notify("Could not instantiate the Symbol");
            return false;
        }
        let group_id = self.next_group_id();
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for elem in &elements {
                page.elements.insert(elem.id, elem.clone());
            }
        }
        for elem in &elements {
            self.doc.element_groups.insert(elem.id, group_id);
        }
        self.doc.symbol_groups.insert(group_id, symbol_id);
        self.select_single(elements.first().map(|elem| elem.id));
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!("Inserted {} instance", symbol.name));
        true
    }

    /// Replace other instances of the selected symbol with the selected group's current layout.
    pub fn update_selected_symbol(&mut self) -> bool {
        let Some((source_group_id, symbol_id)) = self.selected_symbol_instance() else {
            self.notify("Select a Symbol instance first");
            return false;
        };
        let Some(page) = self.current_page_map() else {
            return false;
        };
        let source_elements: Vec<LayoutElement> = page
            .iter()
            .filter(|(id, _)| self.doc.element_groups.get(id).copied() == Some(source_group_id))
            .map(|(_, elem)| elem.clone())
            .collect();
        let template = symbols::capture_template(&source_elements);
        if template.is_empty() {
            self.notify("The selected Symbol has no elements to capture");
            return false;
        }
        self.replace_symbol_template_inner(symbol_id, template, Some(source_group_id))
    }

    /// Replace a symbol definition and rebuild every linked instance from a template.
    pub fn replace_symbol_template(
        &mut self,
        symbol_id: u64,
        template: Vec<LayoutElement>,
    ) -> bool {
        let template = symbols::capture_template(&template);
        if template.is_empty() {
            self.notify("The Symbol template cannot be empty");
            return false;
        }
        let updated = self.replace_symbol_template_inner(symbol_id, template, None);
        if updated {
            self.select_single(None);
        }
        updated
    }

    fn replace_symbol_template_inner(
        &mut self,
        symbol_id: u64,
        template: Vec<LayoutElement>,
        skip_group: Option<u64>,
    ) -> bool {
        if !self.doc.symbols.contains_key(&symbol_id) {
            self.notify("Symbol not found");
            return false;
        }
        let instance_groups: Vec<u64> = self
            .doc
            .symbol_groups
            .iter()
            .filter(|(_, sid)| **sid == symbol_id)
            .map(|(gid, _)| *gid)
            .filter(|gid| Some(*gid) != skip_group)
            .collect();
        self.snapshot_for_undo();
        if let Some(symbol) = self.doc.symbols.get_mut(&symbol_id) {
            symbol.elements = template.clone();
        }
        let mut updated = 0usize;
        for group_id in instance_groups {
            let mut location = None;
            for (page_index, candidate) in self.doc.pages.iter().enumerate() {
                if candidate
                    .elements
                    .values()
                    .any(|elem| self.doc.element_groups.get(&elem.id).copied() == Some(group_id))
                {
                    location = Some((false, page_index));
                    break;
                }
            }
            if location.is_none()
                && self
                    .doc
                    .master_page
                    .elements
                    .values()
                    .any(|elem| self.doc.element_groups.get(&elem.id).copied() == Some(group_id))
            {
                location = Some((true, 0));
            }
            let Some((is_master, page_index)) = location else {
                continue;
            };
            let (old_ids, origin, target_width, target_height, layer_id) = {
                let page = if is_master {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[page_index]
                };
                let elements: Vec<&LayoutElement> = page
                    .elements
                    .iter()
                    .filter(|(id, _)| self.doc.element_groups.get(id).copied() == Some(group_id))
                    .map(|(_, elem)| elem)
                    .collect();
                let Some(first) = elements.first() else {
                    continue;
                };
                let min_x = elements
                    .iter()
                    .map(|elem| elem.x)
                    .fold(f32::INFINITY, f32::min);
                let min_y = elements
                    .iter()
                    .map(|elem| elem.y)
                    .fold(f32::INFINITY, f32::min);
                let max_x = elements
                    .iter()
                    .map(|elem| elem.x + elem.width)
                    .fold(f32::NEG_INFINITY, f32::max);
                let max_y = elements
                    .iter()
                    .map(|elem| elem.y + elem.height)
                    .fold(f32::NEG_INFINITY, f32::max);
                (
                    elements.iter().map(|elem| elem.id).collect::<Vec<_>>(),
                    egui::pos2(min_x, min_y),
                    (max_x - min_x).max(1.0_f32),
                    (max_y - min_y).max(1.0_f32),
                    first.layer_id,
                )
            };
            let ids: Vec<ElementId> = (0..template.len())
                .map(|_| self.allocate_next_id())
                .collect();
            let elements = symbols::instantiate_symbol(
                &template,
                origin,
                target_width,
                target_height,
                &ids,
                layer_id,
            );
            for id in &old_ids {
                self.doc.element_groups.remove(id);
            }
            {
                let page = if is_master {
                    &mut self.doc.master_page
                } else {
                    &mut self.doc.pages[page_index]
                };
                for id in &old_ids {
                    page.elements.remove(id);
                }
                for elem in &elements {
                    page.elements.insert(elem.id, elem.clone());
                }
            }
            for elem in &elements {
                self.doc.element_groups.insert(elem.id, group_id);
            }
            updated += 1;
        }
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!(
            "Updated Symbol template ({} instance(s) refreshed)",
            updated
        ));
        true
    }

    /// Detach the selected group from its symbol definition.
    pub fn detach_selected_symbol(&mut self) -> bool {
        let Some((group_id, _)) = self.selected_symbol_instance() else {
            self.notify("Select a Symbol instance first");
            return false;
        };
        self.snapshot_for_undo();
        self.doc.symbol_groups.remove(&group_id);
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Detached Symbol (elements remain as a normal group)");
        true
    }

    /// Current selection's shape overlay, when the selection is a shape.
    pub fn selected_shape_overlay(&self) -> Option<ColorOverlay> {
        let id = self.selected_id?;
        let page = self.current_page_map()?;
        let elem = page.get(&id)?;
        matches!(elem.payload, ElementPayload::Shape { .. })
            .then(|| self.doc.shape_overlays.get(&id).copied())
            .flatten()
    }

    /// Apply a non-destructive color overlay to the selected shape.
    pub fn apply_shape_overlay_from_selection(&mut self, overlay: ColorOverlay) -> bool {
        let Some(id) = self.selected_id else {
            self.notify("Select a shape to apply a Color Overlay");
            return false;
        };
        let is_shape = self
            .current_page_map()
            .and_then(|page| page.get(&id))
            .map(|elem| matches!(elem.payload, ElementPayload::Shape { .. }))
            .unwrap_or(false);
        if !is_shape {
            self.notify("Color Overlay is currently available for shapes only");
            return false;
        }
        let overlay = overlay.sanitized();
        self.snapshot_for_undo();
        if overlay.opacity <= 0.0_f32 {
            self.doc.shape_overlays.remove(&id);
        } else {
            self.doc.shape_overlays.insert(id, overlay);
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Updated shape Color Overlay");
        true
    }

    /// Remove the selected shape's Color Overlay.
    pub fn remove_shape_overlay_from_selection(&mut self) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        if !self.doc.shape_overlays.contains_key(&id) {
            return false;
        }
        self.snapshot_for_undo();
        self.doc.shape_overlays.remove(&id);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Removed shape Color Overlay");
        true
    }

    /// Current selection's external hyperlink URL, if any.
    pub fn selected_hyperlink_url(&self) -> Option<String> {
        let id = self.selected_id?;
        self.doc.hyperlinks.get(&id).cloned()
    }

    /// Display name for the primary selected element, if it is on the active page.
    pub fn selected_element_name(&self) -> Option<String> {
        let id = self.selected_id?;
        self.current_page_map().and_then(|page| {
            page.get(&id).map(|elem| {
                if elem.name.trim().is_empty() {
                    format!("Element {}", elem.id)
                } else {
                    elem.name.clone()
                }
            })
        })
    }

    /// Attach an external URL hyperlink to the selected element.
    pub fn apply_hyperlink_from_selection(&mut self, url: &str) -> bool {
        let url = url.trim();
        if url.is_empty() {
            self.notify("Enter a URL first");
            return false;
        }
        if url.chars().any(char::is_control) {
            self.notify("Hyperlink URLs cannot contain control characters or line breaks");
            return false;
        }
        let Some(id) = self.selected_id else {
            self.notify("Select an object to attach a hyperlink to");
            return false;
        };
        let on_page = self
            .current_page_map()
            .map(|page| page.contains_key(&id))
            .unwrap_or(false);
        if !on_page {
            self.notify("The selected object is not on the active page");
            return false;
        }
        self.snapshot_for_undo();
        self.doc.hyperlinks.insert(id, url.to_string());
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Attached external hyperlink");
        true
    }

    /// Remove the selected element's external hyperlink.
    pub fn remove_hyperlink_from_selection(&mut self) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        if !self.doc.hyperlinks.contains_key(&id) {
            return false;
        }
        self.snapshot_for_undo();
        self.doc.hyperlinks.remove(&id);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Removed external hyperlink");
        true
    }

    /// The single selected table cell (table id, row, col), if exactly one cell is selected.
    pub fn selected_table_cell_address(&self) -> Option<(ElementId, usize, usize)> {
        let selection = self.table_cell_selection?;
        let (row0, col0, row1, col1) = selection.normalized();
        if row0 != row1 || col0 != col1 {
            return None;
        }
        let elem = self.current_page_map()?.get(&selection.table_id)?;
        let ElementPayload::Table { rows, cols, .. } = &elem.payload else {
            return None;
        };
        if row0 >= *rows || col0 >= *cols {
            return None;
        }
        Some((selection.table_id, row0, col0))
    }

    /// Current single selected table cell's external hyperlink URL, if any.
    pub fn selected_cell_hyperlink_url(&self) -> Option<String> {
        let (table_id, row, col) = self.selected_table_cell_address()?;
        self.doc
            .cell_hyperlinks
            .get(&PublisherDocument::cell_hyperlink_key(table_id, row, col))
            .cloned()
    }

    /// Attach an external URL hyperlink to the single selected table cell.
    pub fn apply_cell_hyperlink_from_selection(&mut self, url: &str) -> bool {
        let url = url.trim();
        if url.is_empty() {
            self.notify("Enter a URL first");
            return false;
        }
        if url.chars().any(char::is_control) {
            self.notify("Hyperlink URLs cannot contain control characters or line breaks");
            return false;
        }
        let Some((table_id, row, col)) = self.selected_table_cell_address() else {
            self.notify("Select exactly one table cell first");
            return false;
        };
        let key = PublisherDocument::cell_hyperlink_key(table_id, row, col);
        self.snapshot_for_undo();
        self.doc.cell_hyperlinks.insert(key, url.to_string());
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Attached table-cell hyperlink");
        true
    }

    /// Remove the single selected table cell's external URL hyperlink.
    pub fn remove_cell_hyperlink_from_selection(&mut self) -> bool {
        let Some((table_id, row, col)) = self.selected_table_cell_address() else {
            return false;
        };
        let key = PublisherDocument::cell_hyperlink_key(table_id, row, col);
        if !self.doc.cell_hyperlinks.contains_key(&key) {
            return false;
        }
        self.snapshot_for_undo();
        self.doc.cell_hyperlinks.remove(&key);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Removed table-cell hyperlink");
        true
    }

    /// Insert a live endnote marker (resolves to `[N]`) at the selected text frame.
    pub fn insert_endnote_marker(&mut self, id: u64) -> bool {
        if !self.doc.endnotes.contains_key(&id) {
            self.notify("Endnote not found");
            return false;
        }
        self.insert_live_label(format!("{{#endnote:{}}}", id), "Inserted endnote marker")
    }

    /// Insert a static, editable Endnotes text frame on the active page.
    pub fn insert_endnotes_list(&mut self) -> bool {
        if self.doc.endnotes.is_empty() {
            self.notify("No endnotes to list");
            return false;
        }
        let mut body = String::from("Endnotes\n");
        let display_order = self.doc.endnote_display_order();
        let mut entries: Vec<(u64, &String)> = self
            .doc
            .endnotes
            .iter()
            .map(|(id, text)| (display_order.get(id).copied().unwrap_or(*id), text))
            .collect();
        entries.sort_by_key(|(number, _)| *number);
        for (number, text) in entries {
            body.push_str(&format!("{}. {}\n", number, text.trim()));
        }
        let page_dim = self.doc.format.dimensions_pt();
        self.insert_body_text();
        let Some(frame_id) = self.selected_id else {
            return false;
        };
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&frame_id) else {
            return false;
        };
        elem.name = "Endnotes".to_string();
        elem.x = 60.0_f32;
        elem.y = 80.0_f32;
        elem.width = (page_dim.x - 120.0_f32).max(220.0_f32);
        elem.height = (page_dim.y - 160.0_f32).max(140.0_f32);
        let ElementPayload::TextFrame { text, .. } = &mut elem.payload else {
            return false;
        };
        *text = body;
        self.editing_text_id = None;
        self.just_started_text_edit = false;
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = None;
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify("Inserted static Endnotes list (editable text frame)");
        true
    }

    /// Insert a static page-bottom footnote list for endnote markers on the active page.
    pub fn insert_page_footnotes(&mut self) -> bool {
        if self.doc.editing_master_page {
            self.notify("Insert Page Footnotes from a document page, not the master page");
            return false;
        }
        let mut ids = std::collections::BTreeSet::new();
        {
            let page = &self.doc.pages[self.doc.active_page_idx];
            for elem in page.elements.values() {
                match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        for id in publication::endnote_ids_in_text(text) {
                            ids.insert(id);
                        }
                    }
                    ElementPayload::Table { cells, .. } => {
                        for row in cells {
                            for cell in row {
                                for id in publication::endnote_ids_in_text(cell) {
                                    ids.insert(id);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut body = String::from("Footnotes\n");
        let mut count = 0usize;
        let display_order = self
            .doc
            .endnote_display_order_for_page(self.doc.active_page_idx);
        let mut entries: Vec<(u64, &str)> = Vec::new();
        for id in ids {
            if let Some(text) = self.doc.endnotes.get(&id) {
                entries.push((display_order.get(&id).copied().unwrap_or(id), text.as_str()));
                count += 1;
            }
        }
        entries.sort_by_key(|(number, _)| *number);
        for (number, text) in entries {
            body.push_str(&format!("{}. {}\n", number, text.trim()));
        }
        if count == 0 {
            self.notify("No endnote markers with note text on this page");
            return false;
        }
        let page_dim = self.doc.format.dimensions_pt();
        let left = self.doc.margins.inside_left.max(0.0_f32);
        let right = self.doc.margins.outside_right.max(0.0_f32);
        let bottom = self.doc.margins.bottom.max(0.0_f32);
        let width = (page_dim.x - left - right).max(220.0_f32);
        let height = (page_dim.y * 0.2_f32).clamp(80.0_f32, 220.0_f32);
        let y = (page_dim.y - bottom - height).max(0.0_f32);
        self.insert_body_text();
        let Some(frame_id) = self.selected_id else {
            return false;
        };
        let page = &mut self.doc.pages[self.doc.active_page_idx];
        let Some(elem) = page.elements.get_mut(&frame_id) else {
            return false;
        };
        elem.name = "Page Footnotes".to_string();
        elem.x = left;
        elem.y = y;
        elem.width = width;
        elem.height = height;
        let ElementPayload::TextFrame { text, .. } = &mut elem.payload else {
            return false;
        };
        *text = body;
        self.editing_text_id = None;
        self.just_started_text_edit = false;
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = None;
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!(
            "Inserted {} page footnote(s) at the page bottom",
            count
        ));
        true
    }

    /// Jump to the first page/element containing the given endnote marker.
    pub fn go_to_endnote_reference(&mut self, note_id: u64) -> bool {
        let mut found: Option<(usize, ElementId)> = None;
        'pages: for (page_index, page) in self.doc.pages.iter().enumerate() {
            for (element_id, elem) in &page.elements {
                if elem.name == "Page Footnotes" || elem.name == "Endnotes" {
                    continue;
                }
                let contains = match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        publication::endnote_ids_in_text(text).contains(&note_id)
                    }
                    ElementPayload::Table { cells, .. } => cells
                        .iter()
                        .flatten()
                        .any(|cell| publication::endnote_ids_in_text(cell).contains(&note_id)),
                    _ => false,
                };
                if contains {
                    found = Some((page_index, *element_id));
                    break 'pages;
                }
            }
        }
        let Some((page_index, element_id)) = found else {
            self.notify(format!("No reference marker found for note {}", note_id));
            return false;
        };
        self.select_page_with_modifiers(page_index, false, false);
        self.select_single(Some(element_id));
        self.scroll_to_page_idx = Some(page_index);
        self.notify(format!(
            "Jumped to reference for note {} on page {}",
            note_id,
            page_index + 1
        ));
        true
    }

    /// Create or retarget a user-named anchor at the selected element on the active page.
    pub fn create_or_update_anchor_from_selection(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            self.notify("Anchor name cannot be empty");
            return false;
        }
        if name.contains('{') || name.contains('}') {
            self.notify("Anchor names cannot contain braces");
            return false;
        }
        if name.chars().count() > 80 {
            self.notify("Anchor names are limited to 80 characters");
            return false;
        }
        let Some(element_id) = self.selected_id else {
            self.notify("Select an object to anchor");
            return false;
        };
        let Some(page) = self.current_page_map() else {
            return false;
        };
        if !page.contains_key(&element_id) {
            self.notify("The selected object is not on the active page");
            return false;
        }
        let existed = self.doc.anchors.contains_key(name);
        self.snapshot_for_undo();
        self.doc.anchors.insert(name.to_string(), element_id);
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(if existed {
            format!("Updated anchor \"{}\"", name)
        } else {
            format!("Created anchor \"{}\"", name)
        });
        true
    }

    /// Remove a named anchor; it does not remove the target element.
    pub fn remove_anchor(&mut self, name: &str) -> bool {
        if !self.doc.anchors.contains_key(name) {
            return false;
        }
        self.snapshot_for_undo();
        self.doc.anchors.remove(name);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!("Removed anchor \"{}\"", name));
        true
    }

    /// Insert a live page-number cross-reference to a heading/element.
    /// Appends to the selected text frame, or creates a new text frame when none is selected.
    pub fn insert_cross_reference(&mut self, target_id: ElementId, target_title: &str) -> bool {
        let token = format!("{{#refpage:{}}}", target_id);
        let label = if target_title.trim().is_empty() {
            format!("page {}", token)
        } else {
            format!("See {} (page {})", target_title.trim(), token)
        };
        self.insert_live_label(label, "Inserted live page cross-reference")
    }

    /// Insert a live cross-reference targeting a user-named anchor.
    pub fn insert_cross_reference_anchor(&mut self, anchor: &str, target_title: &str) -> bool {
        let anchor = anchor.trim();
        if anchor.is_empty() {
            return false;
        }
        let token = format!("{{#refpage:anchor:{}}}", anchor);
        let label = if target_title.trim().is_empty() {
            format!("page {}", token)
        } else {
            format!("See {} (page {})", target_title.trim(), token)
        };
        self.insert_live_label(label, "Inserted live page cross-reference")
    }

    /// Insert a live cross-reference that resolves to the target heading/title text.
    pub fn insert_cross_reference_title(&mut self, target_id: ElementId) -> bool {
        let token = format!("{{#reftitle:{}}}", target_id);
        self.insert_live_label(token, "Inserted live title cross-reference")
    }

    /// Insert a live title cross-reference targeting a user-named anchor.
    pub fn insert_cross_reference_title_anchor(&mut self, anchor: &str) -> bool {
        let anchor = anchor.trim();
        if anchor.is_empty() {
            return false;
        }
        let token = format!("{{#reftitle:anchor:{}}}", anchor);
        self.insert_live_label(token, "Inserted live title cross-reference")
    }

    fn insert_live_label(&mut self, label: String, notice: &str) -> bool {
        let selected_text = self.selected_id.and_then(|id| {
            self.current_page_map().and_then(|page| {
                page.get(&id).and_then(|elem| {
                    matches!(elem.payload, ElementPayload::TextFrame { .. }).then_some(id)
                })
            })
        });
        if let Some(frame_id) = selected_text {
            let is_continuation = {
                let page = if self.doc.editing_master_page {
                    &self.doc.master_page
                } else {
                    &self.doc.pages[self.doc.active_page_idx]
                };
                matches!(
                    page.elements.get(&frame_id).map(|elem| &elem.payload),
                    Some(ElementPayload::TextFrame {
                        flow_prev: Some(_),
                        ..
                    })
                )
            };
            if is_continuation {
                self.notify(
                    "Select the first frame of a threaded story to insert a cross-reference",
                );
                return false;
            }
            self.snapshot_for_undo();
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            let Some(elem) = page.elements.get_mut(&frame_id) else {
                return false;
            };
            let ElementPayload::TextFrame { text, .. } = &mut elem.payload else {
                return false;
            };
            if !text.is_empty() && !text.ends_with(char::is_whitespace) {
                text.push(' ');
            }
            text.push_str(&label);
        } else {
            self.insert_body_text();
            let Some(frame_id) = self.selected_id else {
                return false;
            };
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            let Some(ElementPayload::TextFrame { text, .. }) = page
                .elements
                .get_mut(&frame_id)
                .map(|elem| &mut elem.payload)
            else {
                return false;
            };
            *text = label;
            self.editing_text_id = None;
            self.just_started_text_edit = false;
            self.text_edit_selection = None;
            self.text_edit_frame_id = None;
            self.text_edit_caret = None;
        }
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(notice);
        true
    }

    /// Rebuild all generated Table of Contents / Index tables from current document content,
    /// preserving table position, column widths, and row-height pattern.
    pub fn refresh_generated_tables(&mut self) -> bool {
        self.refresh_generated_tables_inner(true)
    }

    fn refresh_generated_tables_inner(&mut self, snapshot: bool) -> bool {
        struct GeneratedTableUpdate {
            page_index: usize,
            element_id: ElementId,
            cells: Vec<Vec<String>>,
            row_heights: Vec<f32>,
            height: f32,
            kind: &'static str,
        }
        let headings = publication::heading_entries(&self.doc);
        let mut updates: Vec<GeneratedTableUpdate> = Vec::new();
        for (page_index, page) in self.doc.pages.iter().enumerate() {
            for (element_id, elem) in &page.elements {
                let ElementPayload::Table {
                    cols,
                    cells,
                    row_heights,
                    ..
                } = &elem.payload
                else {
                    continue;
                };
                if *cols != 2 {
                    continue;
                }
                let (kind, entries) = if elem.name == "Table of Contents" {
                    ("Table of Contents", None)
                } else if elem.name == "Index" {
                    let terms: Vec<String> = cells
                        .iter()
                        .skip(1)
                        .filter_map(|row| row.first())
                        .map(|term| term.trim().to_string())
                        .filter(|term| !term.is_empty())
                        .collect();
                    let terms = publication::parse_index_terms(&terms.join("\n"));
                    ("Index", Some(publication::index_entries(&self.doc, &terms)))
                } else {
                    continue;
                };
                let body_height = row_heights
                    .get(1)
                    .copied()
                    .or_else(|| row_heights.last().copied())
                    .unwrap_or(22.0_f32)
                    .max(4.0_f32);
                let page_dim = self.doc.format.dimensions_pt();
                let available_height = (page_dim.y
                    - self.doc.margins.top.max(0.0_f32)
                    - self.doc.margins.bottom.max(0.0_f32))
                .max(120.0_f32);
                let max_entries = ((available_height / body_height).floor() as usize)
                    .saturating_sub(1)
                    .max(1);
                let mut new_cells: Vec<Vec<String>> = Vec::new();
                if kind == "Table of Contents" {
                    new_cells.push(vec!["Contents".to_string(), "Page".to_string()]);
                    for entry in headings.iter().take(max_entries) {
                        new_cells.push(vec![
                            format!(
                                "{}{}",
                                "  ".repeat(entry.level.saturating_sub(1)),
                                entry.title
                            ),
                            format!("{{#refpage:{}}}", entry.element_id),
                        ]);
                    }
                } else {
                    new_cells.push(vec!["Term".to_string(), "Pages".to_string()]);
                    for entry in entries.as_deref().unwrap_or(&[]).iter().take(max_entries) {
                        let page_cell = if entry.page_targets.is_empty() {
                            entry.pages.clone()
                        } else {
                            entry
                                .page_targets
                                .iter()
                                .map(|id| format!("{{#refpage:{}}}", id))
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        new_cells.push(vec![entry.term.clone(), page_cell]);
                    }
                }
                let new_rows = new_cells.len();
                let new_heights: Vec<f32> = (0..new_rows)
                    .map(|index| row_heights.get(index).copied().unwrap_or(body_height))
                    .collect();
                let new_height: f32 = new_heights.iter().sum();
                if new_cells != *cells || new_heights != *row_heights {
                    updates.push(GeneratedTableUpdate {
                        page_index,
                        element_id: *element_id,
                        cells: new_cells,
                        row_heights: new_heights,
                        height: new_height,
                        kind,
                    });
                }
            }
        }
        if updates.is_empty() {
            self.notify("No generated TOC/Index tables need updating");
            return false;
        }
        if snapshot {
            self.snapshot_for_undo();
        }
        let mut toc_count = 0usize;
        let mut index_count = 0usize;
        for update in updates {
            let Some(page) = self.doc.pages.get_mut(update.page_index) else {
                continue;
            };
            let Some(elem) = page.elements.get_mut(&update.element_id) else {
                continue;
            };
            let ElementPayload::Table {
                rows,
                cells,
                row_heights,
                ..
            } = &mut elem.payload
            else {
                continue;
            };
            *rows = update.cells.len();
            *cells = update.cells;
            *row_heights = update.row_heights;
            elem.height = update.height;
            if update.kind == "Table of Contents" {
                toc_count += 1;
            } else {
                index_count += 1;
            }
        }
        if toc_count == 0 && index_count == 0 {
            self.notify("No generated tables were updated");
            return false;
        }
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!(
            "Updated generated tables ({} TOC, {} Index)",
            toc_count, index_count
        ));
        true
    }

    /// Refresh TOC/Index tables before export or print without replacing the current
    /// status message when there is nothing to update.
    fn refresh_generated_tables_for_export(&mut self) -> bool {
        let previous_notification = self.status_notification.clone();
        let footnotes_updated = if self.print_setup_settings.auto_create_page_footnotes {
            self.generate_page_footnote_frames_all_pages()
        } else {
            false
        };
        let tables_updated = self.refresh_generated_tables();
        let notes_updated = self.refresh_note_frames();
        let updated = footnotes_updated || tables_updated || notes_updated;
        if !updated {
            self.status_notification = previous_notification;
        }
        updated
    }

    /// Refresh generated TOC/Index tables and existing note frames without adding an undo
    /// snapshot. Used when the user opts into save-time generated-content refresh.
    pub(crate) fn refresh_generated_content_before_save(&mut self) -> bool {
        let previous_notification = self.status_notification.clone();
        let tables_updated = self.refresh_generated_tables_inner(false);
        let notes_updated = self.refresh_note_frames_inner(false);
        let updated = tables_updated || notes_updated;
        if !updated {
            self.status_notification = previous_notification;
        }
        updated
    }

    /// True when the current selection is a generated table or note frame.
    pub(crate) fn selection_touches_generated_content(&self) -> bool {
        let page = if self.doc.editing_master_page {
            &self.doc.master_page
        } else {
            let Some(page) = self.doc.pages.get(self.doc.active_page_idx) else {
                return false;
            };
            page
        };
        self.selected_ids
            .iter()
            .chain(self.selected_id.iter())
            .any(|id| {
                page.elements
                    .get(id)
                    .map(|elem| {
                        matches!(
                            elem.name.as_str(),
                            "Table of Contents" | "Index" | "Endnotes" | "Page Footnotes"
                        )
                    })
                    .unwrap_or(false)
            })
    }

    /// Rebuild static "Endnotes" and per-page "Page Footnotes" text frames from the
    /// current endnote text and marker references.
    pub fn refresh_note_frames(&mut self) -> bool {
        self.refresh_note_frames_inner(true)
    }

    /// Create missing per-page Page Footnotes frames for every page that has reference markers.
    pub fn generate_page_footnote_frames_all_pages(&mut self) -> bool {
        let mut needed: Vec<(usize, String)> = Vec::new();
        for (page_index, page) in self.doc.pages.iter().enumerate() {
            if page.elements.values().any(|elem| {
                elem.name == "Page Footnotes"
                    && matches!(elem.payload, ElementPayload::TextFrame { .. })
            }) {
                continue;
            }
            let mut ids = std::collections::BTreeSet::new();
            for elem in page.elements.values() {
                if elem.name == "Page Footnotes" || elem.name == "Endnotes" {
                    continue;
                }
                match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        for id in publication::endnote_ids_in_text(text) {
                            ids.insert(id);
                        }
                    }
                    ElementPayload::Table { cells, .. } => {
                        for row in cells {
                            for cell in row {
                                for id in publication::endnote_ids_in_text(cell) {
                                    ids.insert(id);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            let display_order = self.doc.endnote_display_order_for_page(page_index);
            let mut entries: Vec<(u64, &str)> =
                ids.into_iter()
                    .filter_map(|id| {
                        self.doc.endnotes.get(&id).map(|text| {
                            (display_order.get(&id).copied().unwrap_or(id), text.as_str())
                        })
                    })
                    .collect();
            if entries.is_empty() {
                continue;
            }
            entries.sort_by_key(|(number, _)| *number);
            let mut body = String::from("Footnotes\n");
            for (number, text) in entries {
                body.push_str(&format!("{}. {}\n", number, text.trim()));
            }
            needed.push((page_index, body));
        }
        if needed.is_empty() {
            self.notify("No pages need new Page Footnotes frames");
            return false;
        }
        self.snapshot_for_undo();
        let page_dim = self.doc.format.dimensions_pt();
        let left = self.doc.margins.inside_left.max(0.0_f32);
        let right = self.doc.margins.outside_right.max(0.0_f32);
        let bottom = self.doc.margins.bottom.max(0.0_f32);
        let width = (page_dim.x - left - right).max(220.0_f32);
        let height = (page_dim.y * 0.2_f32).clamp(80.0_f32, 220.0_f32);
        let y = (page_dim.y - bottom - height).max(0.0_f32);
        let mut created = 0usize;
        for (page_index, body) in needed {
            let new_id = self.allocate_next_id();
            let elem = LayoutElement {
                id: new_id,
                name: "Page Footnotes".to_string(),
                x: left,
                y,
                width,
                height,
                rotation_deg: 0.0_f32,
                opacity: 1.0_f32,
                locked: false,
                visible: true,
                layer_id: self.doc.active_layer_id,
                text_wrap: Default::default(),
                smart_connector: None,
                vector_path: None,
                payload: ElementPayload::TextFrame {
                    text: body,
                    style: TextStyle {
                        font_family: "Segoe UI".to_string(),
                        font_size: 13.0_f32,
                        bold: false,
                        align: HorizontalAlign::Left,
                        color: [40, 45, 55, 255],
                        ..Default::default()
                    },
                    columns: 1,
                    column_gutter_pt: 0.0_f32,
                    padding_pt: [2.0_f32; 4],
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
            };
            if let Some(page) = self.doc.pages.get_mut(page_index) {
                page.elements.insert(new_id, elem);
                created += 1;
            }
        }
        let _ = self.refresh_note_frames_inner(false);
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!(
            "Created {} Page Footnotes frame(s) and refreshed existing note frames",
            created
        ));
        created > 0
    }

    fn refresh_note_frames_inner(&mut self, snapshot: bool) -> bool {
        struct NoteFrameUpdate {
            page_index: usize,
            element_id: ElementId,
            text: String,
        }
        let display_order = self.doc.endnote_display_order();
        let endnotes_body = {
            let mut body = String::from("Endnotes\n");
            let mut entries: Vec<(u64, &String)> = self
                .doc
                .endnotes
                .iter()
                .map(|(id, text)| (display_order.get(id).copied().unwrap_or(*id), text))
                .collect();
            entries.sort_by_key(|(number, _)| *number);
            for (number, text) in entries {
                body.push_str(&format!("{}. {}\n", number, text.trim()));
            }
            body
        };
        let mut updates: Vec<NoteFrameUpdate> = Vec::new();
        for (page_index, page) in self.doc.pages.iter().enumerate() {
            let mut ids = std::collections::BTreeSet::new();
            for elem in page.elements.values() {
                if elem.name == "Page Footnotes" || elem.name == "Endnotes" {
                    continue;
                }
                match &elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        for id in publication::endnote_ids_in_text(text) {
                            ids.insert(id);
                        }
                    }
                    ElementPayload::Table { cells, .. } => {
                        for row in cells {
                            for cell in row {
                                for id in publication::endnote_ids_in_text(cell) {
                                    ids.insert(id);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            let page_order = self.doc.endnote_display_order_for_page(page_index);
            let mut footnotes_body = String::from("Footnotes\n");
            let mut note_entries: Vec<(u64, &String)> = Vec::new();
            for id in ids {
                if let Some(text) = self.doc.endnotes.get(&id) {
                    note_entries.push((page_order.get(&id).copied().unwrap_or(id), text));
                }
            }
            note_entries.sort_by_key(|(number, _)| *number);
            for (number, text) in note_entries {
                footnotes_body.push_str(&format!("{}. {}\n", number, text.trim()));
            }
            for (element_id, elem) in &page.elements {
                let desired = if elem.name == "Endnotes" {
                    &endnotes_body
                } else if elem.name == "Page Footnotes" {
                    &footnotes_body
                } else {
                    continue;
                };
                if let ElementPayload::TextFrame { text, .. } = &elem.payload {
                    if text != desired {
                        updates.push(NoteFrameUpdate {
                            page_index,
                            element_id: *element_id,
                            text: desired.clone(),
                        });
                    }
                }
            }
        }
        if updates.is_empty() {
            self.notify("No Endnotes/Page Footnotes frames need updating");
            return false;
        }
        if snapshot {
            self.snapshot_for_undo();
        }
        let mut count = 0usize;
        for update in updates {
            let Some(page) = self.doc.pages.get_mut(update.page_index) else {
                continue;
            };
            let Some(elem) = page.elements.get_mut(&update.element_id) else {
                continue;
            };
            if let ElementPayload::TextFrame { text, .. } = &mut elem.payload {
                *text = update.text;
                count += 1;
            }
        }
        if count == 0 {
            return false;
        }
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!("Refreshed {} note frame(s)", count));
        true
    }

    /// Renumber endnote keys and markers by first reference order in the document.
    pub fn renumber_endnotes_by_reference_order(&mut self) -> bool {
        if self.doc.endnotes.is_empty() {
            self.notify("No endnotes to renumber");
            return false;
        }
        let mapping = self.doc.endnote_display_order();
        if mapping.iter().all(|(old, new)| old == new) {
            self.notify("Endnotes are already numbered in reference order");
            return false;
        }
        self.snapshot_for_undo();
        let old_notes = std::mem::take(&mut self.doc.endnotes);
        self.doc.endnotes = old_notes
            .into_iter()
            .map(|(id, text)| (mapping.get(&id).copied().unwrap_or(id), text))
            .collect();
        for page in &mut self.doc.pages {
            for elem in page.elements.values_mut() {
                match &mut elem.payload {
                    ElementPayload::TextFrame { text, .. } => {
                        *text = publication::rewrite_endnote_ids(text, &mapping);
                    }
                    ElementPayload::Table { cells, .. } => {
                        for row in cells {
                            for cell in row {
                                *cell = publication::rewrite_endnote_ids(cell, &mapping);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let _ = self.refresh_note_frames_inner(false);
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(format!(
            "Renumbered {} endnote(s) by first reference order",
            mapping.len()
        ));
        true
    }

    pub fn insert_table_of_contents(&mut self) -> bool {
        if self.doc.editing_master_page {
            self.notify("Insert Table of Contents from a document page, not the master page");
            return false;
        }
        let mut entries = publication::heading_entries(&self.doc);
        if entries.is_empty() {
            self.notify(
                "No headings found. Apply a Heading 1..6 paragraph style to the text you want listed.",
            );
            return false;
        }
        let page_dim = self.doc.format.dimensions_pt();
        let left = self.doc.margins.inside_left.max(0.0_f32);
        let right = self.doc.margins.outside_right.max(0.0_f32);
        let top = self.doc.margins.top.max(0.0_f32);
        let bottom = self.doc.margins.bottom.max(0.0_f32);
        let width = (page_dim.x - left - right).max(300.0_f32);
        let row_height = 22.0_f32;
        let available_height = (page_dim.y - top - bottom).max(120.0_f32);
        let max_entries = ((available_height / row_height).floor() as usize)
            .saturating_sub(1)
            .max(1);
        let truncated = entries.len() > max_entries;
        entries.truncate(max_entries);
        let rows = entries.len() + 1;
        let mut cells: Vec<Vec<String>> = Vec::with_capacity(rows);
        cells.push(vec!["Contents".to_string(), "Page".to_string()]);
        for entry in &entries {
            let indent = "  ".repeat(entry.level.saturating_sub(1));
            cells.push(vec![
                format!("{}{}", indent, entry.title),
                format!("{{#refpage:{}}}", entry.element_id),
            ]);
        }
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let elem = LayoutElement {
            id: new_id,
            name: "Table of Contents".to_string(),
            x: left,
            y: top,
            width,
            height: rows as f32 * row_height,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows,
                cols: 2,
                cells,
                col_widths: vec![width * 0.82_f32, width * 0.18_f32],
                row_heights: vec![row_height; rows],
                auto_row_heights: false,
                header_rows: 1,
                cell_padding_pt: 3.0_f32,
                border_color: [190, 203, 220, 255],
                border_width: 0.75_f32,
                header_fill: Some([232, 239, 249, 255]),
                alt_row_fill: Some([248, 250, 253, 255]),
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
        };
        {
            let page = &mut self.doc.pages[self.doc.active_page_idx];
            page.elements.insert(new_id, elem);
        }
        self.select_single(Some(new_id));
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(if truncated {
            format!(
                "Inserted Table of Contents ({} entries; truncated to fit the page)",
                rows - 1
            )
        } else {
            format!("Inserted Table of Contents ({} entries)", rows - 1)
        });
        true
    }

    /// Build an editable index table by searching all pages for user-supplied terms.
    /// Append the first non-empty line of the selected text frame as an index term.
    pub fn append_selected_text_to_index_terms(&self, terms: &mut String) -> bool {
        let Some(id) = self.selected_id else {
            return false;
        };
        let Some(page) = self.current_page_map() else {
            return false;
        };
        let Some(elem) = page.get(&id) else {
            return false;
        };
        let ElementPayload::TextFrame { text, .. } = &elem.payload else {
            return false;
        };
        let Some(term) = text.lines().map(str::trim).find(|line| !line.is_empty()) else {
            return false;
        };
        if !terms.trim().is_empty() && !terms.ends_with('\n') {
            terms.push('\n');
        }
        terms.push_str(term);
        true
    }

    pub fn insert_index_from_terms(&mut self, terms_text: &str) -> bool {
        if self.doc.editing_master_page {
            self.notify("Insert Index from a document page, not the master page");
            return false;
        }
        let terms = publication::parse_index_terms(terms_text);
        if terms.is_empty() {
            self.notify("Enter one or more index terms");
            return false;
        }
        let entries = publication::index_entries(&self.doc, &terms);
        if entries.is_empty() {
            self.notify("No index terms were found in the document text");
            return false;
        }
        let page_dim = self.doc.format.dimensions_pt();
        let left = self.doc.margins.inside_left.max(0.0_f32);
        let right = self.doc.margins.outside_right.max(0.0_f32);
        let top = self.doc.margins.top.max(0.0_f32);
        let bottom = self.doc.margins.bottom.max(0.0_f32);
        let width = (page_dim.x - left - right).max(300.0_f32);
        let row_height = 22.0_f32;
        let available_height = (page_dim.y - top - bottom).max(120.0_f32);
        let max_entries = ((available_height / row_height).floor() as usize)
            .saturating_sub(1)
            .max(1);
        let truncated = entries.len() > max_entries;
        let entries = &entries[..entries.len().min(max_entries)];
        let rows = entries.len() + 1;
        let mut cells: Vec<Vec<String>> = Vec::with_capacity(rows);
        cells.push(vec!["Term".to_string(), "Pages".to_string()]);
        for entry in entries {
            let page_cell = if entry.page_targets.is_empty() {
                entry.pages.clone()
            } else {
                entry
                    .page_targets
                    .iter()
                    .map(|id| format!("{{#refpage:{}}}", id))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            cells.push(vec![entry.term.clone(), page_cell]);
        }
        self.snapshot_for_undo();
        let new_id = self.allocate_next_id();
        let elem = LayoutElement {
            id: new_id,
            name: "Index".to_string(),
            x: left,
            y: top,
            width,
            height: rows as f32 * row_height,
            rotation_deg: 0.0_f32,
            opacity: 1.0_f32,
            locked: false,
            visible: true,
            layer_id: self.doc.active_layer_id,
            smart_connector: None,
            vector_path: None,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows,
                cols: 2,
                cells,
                col_widths: vec![width * 0.74_f32, width * 0.26_f32],
                row_heights: vec![row_height; rows],
                auto_row_heights: false,
                header_rows: 1,
                cell_padding_pt: 3.0_f32,
                border_color: [190, 203, 220, 255],
                border_width: 0.75_f32,
                header_fill: Some([232, 239, 249, 255]),
                alt_row_fill: Some([248, 250, 253, 255]),
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
        };
        {
            let page = &mut self.doc.pages[self.doc.active_page_idx];
            page.elements.insert(new_id, elem);
        }
        self.select_single(Some(new_id));
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.print_preview_tex = None;
        self.notify(if truncated {
            format!(
                "Inserted Index ({} terms; truncated to fit the page)",
                rows - 1
            )
        } else {
            format!("Inserted Index ({} terms)", rows - 1)
        });
        true
    }

    pub fn rotate_selected_90(&mut self, clockwise: bool) {
        let ids = self.active_selected_unlocked_ids();
        if ids.is_empty() {
            return;
        }
        self.snapshot_for_undo();
        let mut last_rot = 0.0_f32;
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for id in &ids {
                if let Some(elem) = page.elements.get_mut(id) {
                    elem.rotation_deg = if clockwise {
                        (elem.rotation_deg + 90.0_f32) % 360.0_f32
                    } else {
                        (elem.rotation_deg + 270.0_f32) % 360.0_f32
                    };
                    last_rot = elem.rotation_deg;
                }
            }
        }
        self.notify(if ids.len() == 1 {
            format!("Rotated to {:.0}°", last_rot)
        } else {
            format!("Rotated {} Objects", ids.len())
        });
    }

    // =========================================================================
    // v1.5 productivity: Find & Replace
    // =========================================================================

    pub fn find_options(&self) -> crate::find_replace::FindOptions {
        crate::find_replace::FindOptions {
            case_sensitive: self.find_match_case,
            whole_word: self.find_whole_word,
            current_page_only: self.find_current_page_only,
            include_master: self.find_include_master,
        }
    }

    /// Re-scan the document for the current query/options. Resets the current hit to the first
    /// match but does not jump/select; the caller chooses a hit.
    pub fn find_refresh(&mut self) -> usize {
        let query = self.find_query.clone();
        self.find_index = 0;
        if query.is_empty() {
            self.find_hits.clear();
            self.find_status = "Enter text to find.".to_string();
            return 0;
        }
        let options = self.find_options();
        self.find_hits = crate::find_replace::find_all(&self.doc, &query, &options);
        let n = self.find_hits.len();
        self.find_status = if n == 0 {
            format!("No matches for \"{}\".", query)
        } else {
            format!("{} match(es).", n)
        };
        n
    }

    /// Jump to (and select) a hit. Returns false if the hit/page is stale.
    pub fn jump_to_find_hit(&mut self, idx: usize) -> bool {
        let Some(hit) = self.find_hits.get(idx).cloned() else {
            return false;
        };
        let total = self.find_hits.len();
        if !hit.is_master {
            if hit.page_index >= self.doc.pages.len() {
                return false;
            }
            self.doc.active_page_idx = hit.page_index;
        } else if hit.page_index < self.doc.pages.len() {
            // Master hits are reported on the page where the issue applies; use that context.
            self.doc.active_page_idx = hit.page_index;
        }
        self.doc.editing_master_page = hit.is_master;
        self.selected_page_indices.clear();
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.clear_transient_modes();
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.just_started_text_edit = false;
        self.just_started_table_edit = false;
        self.select_single(Some(hit.element_id));
        self.find_index = idx;
        let where_tag = if hit.is_master {
            "Master".to_string()
        } else {
            format!("Page {}", hit.page_index + 1)
        };
        self.find_status = format!("Match {} of {} · {}", idx + 1, total, where_tag);
        true
    }

    /// Find the next/previous match, refreshing the hit list first. Returns the selected index.
    pub fn find_next_hit(&mut self, forward: bool) -> Option<usize> {
        let query = self.find_query.clone();
        if query.is_empty() {
            self.find_status = "Enter text to find.".to_string();
            return None;
        }
        let options = self.find_options();
        let had_hits = !self.find_hits.is_empty();
        let current = self.find_index;
        self.find_hits = crate::find_replace::find_all(&self.doc, &query, &options);
        let n = self.find_hits.len();
        if n == 0 {
            self.find_index = 0;
            self.find_status = format!("No matches for \"{}\".", query);
            return None;
        }
        let next = if !had_hits {
            0
        } else if forward {
            (current % n + 1) % n
        } else {
            (current % n + n - 1) % n
        };
        self.jump_to_find_hit(next);
        Some(next)
    }

    /// Replace the current hit (single match). One undo step; validates the hit first.
    pub fn replace_current_find(&mut self) -> bool {
        let query = self.find_query.clone();
        if query.is_empty() {
            self.find_status = "Enter text to find.".to_string();
            return false;
        }
        if self.find_hits.is_empty() {
            self.find_refresh();
        }
        let Some(hit) = self.find_hits.get(self.find_index).cloned() else {
            self.find_status = "No current match; run Find first.".to_string();
            return false;
        };
        let replacement = self.replace_query.clone();
        let options = self.find_options();
        // Validate against a clone first so a stale hit never pushes a no-op undo state.
        let mut probe = self.doc.clone();
        if !crate::find_replace::replace_hit_in_document(
            &mut probe,
            &hit,
            &query,
            &replacement,
            &options,
        ) {
            self.find_status = "Match no longer valid; run Find again.".to_string();
            self.notify("Find: match no longer valid — run Find again");
            return false;
        }
        let old_idx = self.find_index;
        self.snapshot_for_undo();
        let replaced = crate::find_replace::replace_hit_in_document(
            &mut self.doc,
            &hit,
            &query,
            &replacement,
            &options,
        );
        if !replaced {
            self.find_status = "Match no longer valid; run Find again.".to_string();
            return false;
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.find_refresh();
        let remaining = self.find_hits.len();
        if remaining > 0 {
            let next = old_idx.min(remaining - 1);
            self.jump_to_find_hit(next);
        }
        self.find_status = format!("Replaced 1 match · {} remaining.", remaining);
        self.notify(format!("Replaced 1 match ({} remaining)", remaining));
        true
    }

    /// Replace every current match in scope. One undo step. Returns the number replaced.
    pub fn replace_all_find(&mut self) -> usize {
        let query = self.find_query.clone();
        if query.is_empty() {
            self.find_status = "Enter text to find.".to_string();
            return 0;
        }
        if self.find_hits.is_empty() {
            self.find_refresh();
        }
        if self.find_hits.is_empty() {
            self.find_status = format!("No matches for \"{}\".", query);
            return 0;
        }
        let replacement = self.replace_query.clone();
        let options = self.find_options();
        let mut probe = self.doc.clone();
        let probe_count = crate::find_replace::replace_all_in_document(
            &mut probe,
            &query,
            &replacement,
            &options,
        );
        if probe_count == 0 {
            self.find_status = "No matches to replace.".to_string();
            return 0;
        }
        self.snapshot_for_undo();
        let count = crate::find_replace::replace_all_in_document(
            &mut self.doc,
            &query,
            &replacement,
            &options,
        );
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.find_refresh();
        let remaining = self.find_hits.len();
        if remaining > 0 {
            self.jump_to_find_hit(0);
        }
        self.find_status = format!("Replaced {} match(es) · {} remaining.", count, remaining);
        self.notify(format!(
            "Replaced {} match(es) ({} remaining)",
            count, remaining
        ));
        count
    }

    // =========================================================================
    // v1.5 productivity: Select All by type / layer
    // =========================================================================

    fn select_matching_on_active_page(
        &mut self,
        label: &str,
        predicate: impl Fn(&LayoutElement) -> bool,
    ) -> usize {
        let matching: Vec<ElementId> = self
            .current_page_map()
            .map(|page| {
                page.iter()
                    .filter(|(_, elem)| self.element_is_selectable(elem) && predicate(elem))
                    .map(|(&id, _)| id)
                    .collect()
            })
            .unwrap_or_default();
        let mut ids: std::collections::BTreeSet<ElementId> = matching.into_iter().collect();
        // Keep groups complete: selecting a group member selects every editable member.
        let gids: std::collections::BTreeSet<u64> = ids
            .iter()
            .filter_map(|id| self.doc.element_groups.get(id).copied())
            .collect();
        for gid in gids {
            ids.extend(self.group_member_ids_current_page(gid));
        }
        let count = ids.len();
        self.selected_ids = ids;
        self.selected_id = self.selected_ids.iter().next_back().copied();
        self.selected_page_indices.clear();
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.clear_transient_modes();
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.just_started_text_edit = false;
        self.just_started_table_edit = false;
        if count == 0 {
            self.notify(format!("No {} on this page", label));
        } else {
            self.notify(format!("Selected {} object(s) — {}", count, label));
        }
        count
    }

    /// Select every editable object on the active page (same effective result as Ctrl+A).
    pub fn select_all_objects(&mut self) -> usize {
        self.select_matching_on_active_page("all objects", |_| true)
    }

    pub fn select_all_pictures(&mut self) -> usize {
        self.select_matching_on_active_page("images", |e| {
            matches!(e.payload, ElementPayload::PictureFrame { .. })
        })
    }

    pub fn select_all_text_frames(&mut self) -> usize {
        self.select_matching_on_active_page("text frames", |e| {
            matches!(e.payload, ElementPayload::TextFrame { .. })
        })
    }

    pub fn select_all_shapes(&mut self) -> usize {
        self.select_matching_on_active_page("shapes", |e| {
            matches!(e.payload, ElementPayload::Shape { .. })
        })
    }

    pub fn select_all_tables(&mut self) -> usize {
        self.select_matching_on_active_page("tables", |e| {
            matches!(e.payload, ElementPayload::Table { .. })
        })
    }

    pub fn select_all_on_active_layer(&mut self) -> usize {
        let layer_id = self.doc.active_layer_id;
        self.select_matching_on_active_page("objects on the active layer", move |e| {
            e.layer_id == layer_id
        })
    }

    /// Select every editable object sharing the primary selection's payload type (for shapes,
    /// the same shape kind ignoring corner radius/fill/stroke).
    pub fn select_all_same_type(&mut self) -> usize {
        let Some(primary_id) = self.selected_id else {
            self.notify("Select an object first to select matching types");
            return 0;
        };
        let Some(primary) = self
            .current_page_map()
            .and_then(|page| page.get(&primary_id))
        else {
            return 0;
        };
        enum TypeTag {
            Picture,
            Text,
            Table,
            Shape(std::mem::Discriminant<ShapeKind>),
        }
        let tag = match &primary.payload {
            ElementPayload::PictureFrame { .. } => TypeTag::Picture,
            ElementPayload::TextFrame { .. } => TypeTag::Text,
            ElementPayload::Table { .. } => TypeTag::Table,
            ElementPayload::Shape { kind, .. } => TypeTag::Shape(std::mem::discriminant(kind)),
        };
        self.select_matching_on_active_page("objects of the same type", move |e| {
            match (&tag, &e.payload) {
                (TypeTag::Picture, ElementPayload::PictureFrame { .. }) => true,
                (TypeTag::Text, ElementPayload::TextFrame { .. }) => true,
                (TypeTag::Table, ElementPayload::Table { .. }) => true,
                (TypeTag::Shape(d), ElementPayload::Shape { kind, .. }) => {
                    std::mem::discriminant(kind) == *d
                }
                _ => false,
            }
        })
    }

    // =========================================================================
    // v1.5 productivity: Import CSV into the selected table
    // =========================================================================

    /// Pick a CSV file and replace the selected table with its contents (header row included).
    /// Rows/columns grow as needed; the table frame size is preserved and tracks are re-weighted.
    pub fn import_csv_into_selected_table(&mut self) -> bool {
        let ids = self.active_selected_unlocked_ids();
        let table_id = {
            let page = self.current_page_map();
            let primary_table = self.selected_id.filter(|id| {
                page.and_then(|p| p.get(id))
                    .map(|e| matches!(e.payload, ElementPayload::Table { .. }))
                    .unwrap_or(false)
            });
            primary_table.or_else(|| {
                ids.iter().copied().find(|id| {
                    page.and_then(|p| p.get(id))
                        .map(|e| matches!(e.payload, ElementPayload::Table { .. }))
                        .unwrap_or(false)
                })
            })
        };
        let Some(table_id) = table_id else {
            self.notify("Select a table before importing CSV");
            return false;
        };
        let Some((frame_w, frame_h, old_cols, old_rows)) = self
            .current_page_map()
            .and_then(|p| p.get(&table_id))
            .and_then(|e| match &e.payload {
                ElementPayload::Table {
                    col_widths,
                    row_heights,
                    ..
                } => Some((e.width, e.height, col_widths.clone(), row_heights.clone())),
                _ => None,
            })
        else {
            return false;
        };
        let Some(path) = open_csv_file_dialog() else {
            return false;
        };
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) => {
                self.notify(format!("CSV Read Error: {}", e));
                return false;
            }
        };
        if content.len() > 32 * 1024 * 1024 {
            self.notify("CSV is too large for a table (32 MB limit)");
            return false;
        }
        let (headers, rows) = parse_csv_content(&content);
        let grid = match crate::table_csv::grid_from_csv(
            &headers, &rows, frame_w, frame_h, &old_cols, &old_rows,
        ) {
            Ok(grid) => grid,
            Err(err) => {
                self.notify(format!("Table Import Error: {}", err));
                return false;
            }
        };
        let still_table = self
            .current_page_map()
            .and_then(|p| p.get(&table_id))
            .map(|e| matches!(e.payload, ElementPayload::Table { .. }))
            .unwrap_or(false);
        if !still_table {
            self.notify("Table is no longer available");
            return false;
        }
        self.snapshot_for_undo();
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            if let Some(elem) = page.elements.get_mut(&table_id) {
                if let ElementPayload::Table {
                    rows,
                    cols,
                    cells,
                    col_widths,
                    row_heights,
                    header_rows,
                    merged_cells,
                    cell_formats,
                    ..
                } = &mut elem.payload
                {
                    *rows = grid.rows;
                    *cols = grid.cols;
                    *cells = grid.cells;
                    *col_widths = grid.col_widths;
                    *row_heights = grid.row_heights;
                    *header_rows = (*header_rows).min(*rows);
                    *merged_cells = Vec::new();
                    *cell_formats = Vec::new();
                }
                crate::table_ops::refresh_auto_fit_row_heights(elem);
            }
        }
        self.editing_table_cell = None;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        let file_name = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("CSV")
            .to_string();
        self.notify(format!(
            "Imported {} into table ({} rows × {} columns, header row included)",
            file_name, grid.rows, grid.cols
        ));
        true
    }

    // =========================================================================
    // v1.6: Linked paragraph styles, character styles, inline runs, text flow
    // =========================================================================

    /// Text frame IDs affected by a selection, resolved to their story heads (so applying a
    /// paragraph style to a continuation frame styles the actual story).
    fn selected_text_heads(&self) -> Vec<ElementId> {
        let page = self.current_page_map();
        let mut heads: std::collections::BTreeSet<ElementId> = std::collections::BTreeSet::new();
        for id in self.active_selected_unlocked_ids() {
            let is_text = page
                .and_then(|p| p.get(&id))
                .map(|e| matches!(e.payload, ElementPayload::TextFrame { .. }))
                .unwrap_or(false);
            if !is_text {
                continue;
            }
            let head = crate::text_story::story_chain_in_document(&self.doc, id).0;
            heads.insert(head);
        }
        heads.into_iter().collect()
    }

    /// `TextStyle` of the primary selected text frame (the focused/primary selection first, then
    /// any other selected text frame). Used by Save Current and the Style Manager's Update from
    /// Selection so both capture the same frame's typography.
    fn primary_selected_text_style(&self) -> Option<TextStyle> {
        let page = self.current_page_map();
        let primary_style = self
            .selected_id
            .and_then(|id| page.and_then(|p| p.get(&id)))
            .and_then(|e| match &e.payload {
                ElementPayload::TextFrame { style, .. } => Some(style.clone()),
                _ => None,
            });
        primary_style.or_else(|| {
            self.selected_ids.iter().find_map(|id| {
                page.and_then(|p| p.get(id)).and_then(|e| match &e.payload {
                    ElementPayload::TextFrame { style, .. } => Some(style.clone()),
                    _ => None,
                })
            })
        })
    }

    /// Save the primary selected text frame's style as a linked paragraph style. Saving under an
    /// existing name updates that style in place and re-applies it to every linked frame.
    pub fn save_selected_as_text_style(&mut self) -> Option<u64> {
        let style = self.primary_selected_text_style();
        let Some(style) = style else {
            self.notify("Select a text frame to save its style");
            return None;
        };
        let selected_heads: std::collections::BTreeSet<ElementId> =
            self.selected_text_heads().into_iter().collect();
        let name = self.new_text_style_name.clone();
        self.snapshot_for_undo();
        let id = self.doc.upsert_text_style(&name, &style);
        if id == 0 {
            self.notify("Paragraph style could not be saved (style limit reached)");
            return None;
        }
        // Effective styles for this style and its based-on descendants: upsert re-resolved
        // descendants, so their linked frames must refresh too.
        let mut affected_styles: std::collections::BTreeMap<u64, TextStyle> =
            std::collections::BTreeMap::new();
        if let Some(stored) = self.doc.text_style_by_id(id) {
            affected_styles.insert(id, stored.style.clone());
        }
        for descendant_id in self.doc.text_style_descendant_ids(id) {
            if let Some(stored) = self.doc.text_style_by_id(descendant_id) {
                affected_styles.insert(descendant_id, stored.style.clone());
            }
        }
        // Link the selected story heads, and propagate to every frame already linked to this style
        // or one of its descendants.
        let mut linked = 0usize;
        for page in self
            .doc
            .pages
            .iter_mut()
            .chain(std::iter::once(&mut self.doc.master_page))
        {
            for (&elem_id, elem) in page.elements.iter_mut() {
                let selected = selected_heads.contains(&elem_id);
                let target_style_id = if selected {
                    Some(id)
                } else {
                    match &elem.payload {
                        ElementPayload::TextFrame {
                            paragraph_style_id: Some(linked_id),
                            ..
                        } if affected_styles.contains_key(linked_id) => Some(*linked_id),
                        _ => None,
                    }
                };
                let Some(target_style_id) = target_style_id else {
                    continue;
                };
                let Some(target_style) = affected_styles.get(&target_style_id) else {
                    continue;
                };
                if apply_text_style_to_element(elem, target_style) {
                    if let ElementPayload::TextFrame {
                        paragraph_style_id, ..
                    } = &mut elem.payload
                    {
                        if selected {
                            *paragraph_style_id = Some(id);
                        }
                    }
                    linked += 1;
                }
            }
        }
        let saved_name = self
            .doc
            .text_style_by_id(id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Paragraph Style".to_string());
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.new_text_style_name.clear();
        self.notify(format!(
            "Paragraph style saved: {} (linked {} frame(s))",
            saved_name, linked
        ));
        Some(id)
    }

    /// Merge Style Manager edits onto the current stored definition: start from `current` and
    /// copy only the fields the manager exposes. The manager exposes every `TextStyle` field
    /// except `shadow.blur`, which is always preserved from the stored definition.
    fn merge_style_manager_text_style(current: &TextStyle, edited: &TextStyle) -> TextStyle {
        let mut merged = current.clone();
        merged.font_family = edited.font_family.clone();
        merged.font_size = edited.font_size;
        merged.line_height_factor = edited.line_height_factor;
        merged.space_after_pt = edited.space_after_pt;
        merged.space_before_pt = edited.space_before_pt;
        merged.color = edited.color;
        merged.align = edited.align;
        merged.bold = edited.bold;
        merged.italic = edited.italic;
        merged.underline = edited.underline;
        merged.strikethrough = edited.strikethrough;
        merged.outline_width = edited.outline_width;
        merged.outline_color = edited.outline_color;
        merged.auto_shrink_to_fit = edited.auto_shrink_to_fit;
        merged.shadow.enabled = edited.shadow.enabled;
        merged.shadow.offset_x = edited.shadow.offset_x;
        merged.shadow.offset_y = edited.shadow.offset_y;
        merged.shadow.color = edited.shadow.color;
        // `merged.shadow.blur` intentionally stays `current.shadow.blur`: the Style Manager does
        // not expose blur, so an old/staged value must not overwrite a definition edited
        // elsewhere.
        merged
    }

    /// Run a Style Manager document operation against a clone of `doc`. On success returns the
    /// updated clone and the operation result; on failure the original document is untouched and
    /// no undo snapshot is needed. Callers decide whether a success is a real change (for
    /// example via [`TextStyleDefinitionUpdate::is_noop`]).
    fn try_style_manager_document<T>(
        doc: &PublisherDocument,
        op: impl FnOnce(&mut PublisherDocument) -> Result<T, TextStyleManagerError>,
    ) -> Result<(PublisherDocument, T), TextStyleManagerError> {
        let mut updated = doc.clone();
        let result = op(&mut updated)?;
        Ok((updated, result))
    }

    /// Record a failed Style Manager operation in the window status and the global status bar.
    fn style_manager_error(&mut self, err: TextStyleManagerError) {
        let message = err.message();
        self.style_manager_status = message.clone();
        self.notify(message);
    }

    /// Commit a document produced by a Style Manager operation that actually changed it: push
    /// exactly one undo snapshot and use the same dirty/preflight invalidation as other style
    /// actions. Called only after the operation succeeded on a clone.
    fn commit_style_manager_change(&mut self, updated: PublisherDocument) {
        self.text_edit_undo_pending = None;
        let snapshot = std::mem::replace(&mut self.doc, updated);
        self.push_undo_snapshot(snapshot);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
    }

    /// Load the selected paragraph style's stored name and definition into the Style Manager's
    /// staged editor buffers. A missing selection clears the editor.
    pub(crate) fn style_manager_load_editor(&mut self) {
        let stored = self.style_manager_selected_id.and_then(|id| {
            self.doc.text_style_by_id(id).map(|style| {
                (
                    style.id,
                    style.name.clone(),
                    style.style.clone(),
                    style.based_on,
                    style.next_style_id,
                )
            })
        });
        match stored {
            Some((id, name, style, based_on, next_style_id)) => {
                self.style_manager_name_buffer = name.clone();
                self.style_manager_style = style.clone();
                self.style_manager_based_on = based_on;
                self.style_manager_next_style = next_style_id;
                self.style_manager_base_name = name;
                self.style_manager_base_style = style;
                self.style_manager_base_based_on = based_on;
                self.style_manager_base_next_style = next_style_id;
                self.style_manager_loaded_id = Some(id);
            }
            None => {
                self.style_manager_selected_id = None;
                self.style_manager_name_buffer.clear();
                self.style_manager_style = TextStyle::default();
                self.style_manager_based_on = None;
                self.style_manager_next_style = None;
                self.style_manager_base_name.clear();
                self.style_manager_base_style = TextStyle::default();
                self.style_manager_base_based_on = None;
                self.style_manager_base_next_style = None;
                self.style_manager_loaded_id = None;
            }
        }
    }

    /// Synchronize the Style Manager editor with the document before drawing the window.
    ///
    /// The selected id falls back to the first style when it vanishes (Delete/Undo). The editor
    /// is reloaded when the selection changes, and unmodified staged values are reloaded when the
    /// stored style changed elsewhere (Undo, inspector Apply, Save Current). Unsaved staged edits
    /// are kept, with the baseline moved to the newly stored state.
    pub(crate) fn style_manager_sync_editor(&mut self) {
        let selection_exists = self
            .style_manager_selected_id
            .map(|id| self.doc.text_style_by_id(id).is_some())
            .unwrap_or(false);
        if !selection_exists {
            self.style_manager_selected_id = self.doc.text_styles.first().map(|style| style.id);
        }
        let Some(id) = self.style_manager_selected_id else {
            self.style_manager_load_editor();
            return;
        };
        if self.style_manager_loaded_id != Some(id) {
            self.style_manager_load_editor();
            return;
        }
        let Some(stored) = self.doc.text_style_by_id(id) else {
            self.style_manager_load_editor();
            return;
        };
        let stored_name = stored.name.clone();
        let stored_style = stored.style.clone();
        let stored_based_on = stored.based_on;
        let stored_next_style = stored.next_style_id;
        let stored_changed = stored_name != self.style_manager_base_name
            || stored_style != self.style_manager_base_style
            || stored_based_on != self.style_manager_base_based_on
            || stored_next_style != self.style_manager_base_next_style;
        if stored_changed {
            let text_staged_dirty = self.style_manager_name_buffer != self.style_manager_base_name
                || self.style_manager_style != self.style_manager_base_style;
            let base_staged_dirty = self.style_manager_based_on != self.style_manager_base_based_on;
            let next_staged_dirty =
                self.style_manager_next_style != self.style_manager_base_next_style;
            // Unmodified editor buffers follow the newly stored name/effective style; a staged
            // parent/next-style choice is never discarded by that refresh. Modified text edits stay
            // staged, with only the baseline moved (existing behavior).
            if !text_staged_dirty {
                self.style_manager_name_buffer = stored_name.clone();
                self.style_manager_style = stored_style.clone();
            }
            self.style_manager_base_name = stored_name;
            self.style_manager_base_style = stored_style;
            self.style_manager_base_based_on = stored_based_on;
            self.style_manager_base_next_style = stored_next_style;
            if !base_staged_dirty {
                self.style_manager_based_on = stored_based_on;
            }
            if !next_staged_dirty {
                self.style_manager_next_style = stored_next_style;
            }
        }
        // A staged based-on choice can go stale when its parent is deleted or another style's
        // inheritance changes while the window is open. Never leave the staged buffer pointing at
        // a missing/self/cyclic parent; fall back to what the document now stores.
        if let Some(parent_id) = self.style_manager_based_on {
            if !self.doc.text_style_can_be_based_on(id, parent_id) {
                self.style_manager_based_on = match self.style_manager_base_based_on {
                    Some(stored_parent)
                        if self.doc.text_style_can_be_based_on(id, stored_parent) =>
                    {
                        Some(stored_parent)
                    }
                    _ => None,
                };
            }
        }
        // A staged next style can go stale when its target style is deleted while the window is
        // open. Never leave the staged buffer pointing at a missing style; fall back to what the
        // document now stores (or "same style" when that is missing too).
        if let Some(next_id) = self.style_manager_next_style {
            if self.doc.text_style_by_id(next_id).is_none() {
                self.style_manager_next_style = match self.style_manager_base_next_style {
                    Some(stored_next) if self.doc.text_style_by_id(stored_next).is_some() => {
                        Some(stored_next)
                    }
                    _ => None,
                };
            }
        }
    }

    /// Rename a named paragraph style from the Style Manager. The style keeps its id, definition
    /// and all frame links; trimmed/capped names must be non-empty and unique. Returns the stored
    /// name, or the refusal reason. Renaming to the same normalized name is a no-op (no snapshot).
    pub fn rename_text_style(
        &mut self,
        style_id: u64,
        new_name: &str,
    ) -> Result<String, TextStyleManagerError> {
        let Some(old_name) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        // Work on a clone so a refused rename cannot leave a partial change or a stray undo step.
        match Self::try_style_manager_document(&self.doc, |doc| {
            doc.rename_text_style(style_id, new_name)
        }) {
            Ok((_updated, applied_name)) if applied_name == old_name => {
                self.style_manager_status = format!("Style name is already \"{}\".", applied_name);
                Ok(applied_name)
            }
            Ok((updated, applied_name)) => {
                self.commit_style_manager_change(updated);
                let message = format!(
                    "Renamed paragraph style \"{}\" to \"{}\" (id and linked frames unchanged).",
                    old_name, applied_name
                );
                self.style_manager_status = message.clone();
                self.notify(message);
                Ok(applied_name)
            }
            Err(err) => {
                self.style_manager_error(err);
                Err(err)
            }
        }
    }

    /// Apply the Style Manager's edited properties to a named paragraph style and push the new
    /// definition to every frame currently linked to it (one undo snapshot). Fields the manager
    /// does not expose (`shadow.blur`) are preserved from the stored definition. Returns the
    /// update report; a no-op does not create an undo snapshot.
    pub fn update_text_style_definition(
        &mut self,
        style_id: u64,
        edited: &TextStyle,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some((name, current, based_on)) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| (style.name.clone(), style.style.clone(), style.based_on))
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        self.update_text_style_definition_with_based_on_and_name(
            style_id, &name, &current, edited, based_on, None,
        )
    }

    /// Apply the Style Manager's staged effective style and staged "Based on" parent in one
    /// transaction (one undo snapshot). The based-on parent is validated and overrides are derived
    /// from the final effective style, so a child field set back to the parent value becomes
    /// inherited. A no-op does not create an undo snapshot.
    pub fn update_text_style_definition_with_based_on(
        &mut self,
        style_id: u64,
        edited: &TextStyle,
        based_on: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some((name, current)) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| (style.name.clone(), style.style.clone()))
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        self.update_text_style_definition_with_based_on_and_name(
            style_id, &name, &current, edited, based_on, None,
        )
    }

    /// Apply the Style Manager's staged effective style, staged "Based on" parent and staged
    /// "Next style" reference in one transaction (one undo snapshot). The next-style reference is
    /// validated before the clone is committed; changing it never refreshes frames and never
    /// inherits through based-on. A no-op does not create an undo snapshot.
    pub fn update_text_style_definition_with_based_on_and_next_style(
        &mut self,
        style_id: u64,
        edited: &TextStyle,
        based_on: Option<u64>,
        next_style_id: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some((name, current)) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| (style.name.clone(), style.style.clone()))
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        self.update_text_style_definition_with_based_on_and_name(
            style_id,
            &name,
            &current,
            edited,
            based_on,
            Some(next_style_id),
        )
    }

    fn update_text_style_definition_with_based_on_and_name(
        &mut self,
        style_id: u64,
        name: &str,
        current: &TextStyle,
        edited: &TextStyle,
        based_on: Option<u64>,
        next_style: Option<Option<u64>>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let merged = Self::merge_style_manager_text_style(current, edited);
        let (updated, report) =
            match Self::try_style_manager_document(&self.doc, |doc| match next_style {
                Some(next_style_id) => doc
                    .update_text_style_definition_with_based_on_and_next_style(
                        style_id,
                        &merged,
                        based_on,
                        next_style_id,
                    ),
                None => doc.update_text_style_definition_with_based_on(style_id, &merged, based_on),
            }) {
                Ok(result) => result,
                Err(err) => {
                    self.style_manager_error(err);
                    return Err(err);
                }
            };
        if report.is_noop() {
            self.style_manager_status = format!(
                "No changes: \"{}\" and its linked frames already match.",
                name
            );
            return Ok(report);
        }
        self.commit_style_manager_change(updated);
        let message = if report.linked_frames == 0 {
            format!("Updated paragraph style \"{}\" (no linked frames).", name)
        } else {
            format!(
                "Updated paragraph style \"{}\" and refreshed {} linked frame(s).",
                name, report.linked_frames
            )
        };
        self.style_manager_status = message.clone();
        self.notify(message);
        Ok(report)
    }

    /// Change only a paragraph style's **Next style** reference (`None` clears it) through the
    /// same validated, one-snapshot path as "Apply Changes". The target must be `None` or an
    /// existing paragraph style (self is allowed). No linked frame changes; a no-op creates no
    /// undo snapshot.
    pub fn set_text_style_next_style(
        &mut self,
        style_id: u64,
        next_style_id: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some(name) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        let (updated, report) = match Self::try_style_manager_document(&self.doc, |doc| {
            doc.set_text_style_next_style(style_id, next_style_id)
        }) {
            Ok(result) => result,
            Err(err) => {
                self.style_manager_error(err);
                return Err(err);
            }
        };
        if report.is_noop() {
            self.style_manager_status =
                format!("No changes: next style for \"{}\" already matches.", name);
            return Ok(report);
        }
        self.commit_style_manager_change(updated);
        let next_name = next_style_id
            .and_then(|next_id| self.doc.text_style_by_id(next_id))
            .map(|style| style.name.clone());
        let message = match next_name {
            Some(next_name) => format!(
                "Paragraph style \"{}\" now uses \"{}\" as its next style for Insert Next-Style Paragraph.",
                name, next_name
            ),
            None => format!(
                "Paragraph style \"{}\" has no next style; Insert Next-Style Paragraph will reuse the same style.",
                name
            ),
        };
        self.style_manager_status = message.clone();
        self.notify(message);
        Ok(report)
    }

    /// Change only a paragraph style's "Based on" parent (or detach with `None`) through the same
    /// validated, one-snapshot path as "Apply Changes". The current effective look is preserved
    /// and the override mask is recomputed against the new parent.
    pub fn set_text_style_based_on(
        &mut self,
        style_id: u64,
        based_on: Option<u64>,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some(name) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        let (updated, report) = match Self::try_style_manager_document(&self.doc, |doc| {
            doc.set_text_style_based_on(style_id, based_on)
        }) {
            Ok(result) => result,
            Err(err) => {
                self.style_manager_error(err);
                return Err(err);
            }
        };
        if report.is_noop() {
            self.style_manager_status =
                format!("No changes: based-on for \"{}\" already matches.", name);
            return Ok(report);
        }
        self.commit_style_manager_change(updated);
        let parent_name = self
            .doc
            .text_style_by_id(style_id)
            .and_then(|style| style.based_on)
            .and_then(|parent_id| self.doc.text_style_by_id(parent_id))
            .map(|parent| parent.name.clone());
        let message = match parent_name {
            Some(parent_name) => format!(
                "Paragraph style \"{}\" now based on \"{}\" (effective look preserved).",
                name, parent_name
            ),
            None => format!(
                "Paragraph style \"{}\" is now standalone (detached from its based-on parent).",
                name
            ),
        };
        self.style_manager_status = message.clone();
        self.notify(message);
        Ok(report)
    }

    /// Duplicate a named paragraph style from the Style Manager under a unique `"Copy of ..."`
    /// name with a new id. Existing frame links are not changed. Returns the new id or the refusal
    /// reason (missing source, 128-style cap, exhausted id space).
    pub fn duplicate_text_style(&mut self, style_id: u64) -> Result<u64, TextStyleManagerError> {
        let Some(source_name) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        match Self::try_style_manager_document(&self.doc, |doc| doc.duplicate_text_style(style_id))
        {
            Ok((updated, new_id)) => {
                let new_name = updated
                    .text_style_by_id(new_id)
                    .map(|style| style.name.clone())
                    .unwrap_or_default();
                self.commit_style_manager_change(updated);
                let message = format!(
                    "Duplicated paragraph style \"{}\" as \"{}\" (existing frames keep their original style).",
                    source_name, new_name
                );
                self.style_manager_status = message.clone();
                self.notify(message);
                Ok(new_id)
            }
            Err(err) => {
                self.style_manager_error(err);
                Err(err)
            }
        }
    }

    /// Capture the primary selected text frame's `TextStyle` into the chosen paragraph style and
    /// refresh every frame currently linked to that style (one undo snapshot). Unlike Save
    /// Current, no frame's link is changed; use "Apply to Selection" to link frames. A no-op does
    /// not create an undo snapshot.
    pub fn update_text_style_from_selection(
        &mut self,
        style_id: u64,
    ) -> Result<TextStyleDefinitionUpdate, TextStyleManagerError> {
        let Some(name) = self
            .doc
            .text_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.style_manager_error(TextStyleManagerError::NotFound);
            return Err(TextStyleManagerError::NotFound);
        };
        let Some(captured) = self.primary_selected_text_style() else {
            self.style_manager_error(TextStyleManagerError::NoSelection);
            return Err(TextStyleManagerError::NoSelection);
        };
        let (updated, report) = match Self::try_style_manager_document(&self.doc, |doc| {
            doc.update_text_style_definition(style_id, &captured)
        }) {
            Ok(result) => result,
            Err(err) => {
                self.style_manager_error(err);
                return Err(err);
            }
        };
        if report.is_noop() {
            self.style_manager_status = format!(
                "Paragraph style \"{}\" already matches the selected frame.",
                name
            );
            return Ok(report);
        }
        self.commit_style_manager_change(updated);
        let message = if report.linked_frames == 0 {
            format!(
                "Updated paragraph style \"{}\" from the selected frame (no linked frames; frame links unchanged).",
                name
            )
        } else {
            format!(
                "Updated paragraph style \"{}\" from the selected frame and refreshed {} linked frame(s); frame links unchanged.",
                name, report.linked_frames
            )
        };
        self.style_manager_status = message.clone();
        self.notify(message);
        Ok(report)
    }

    /// Apply a linked paragraph style to every selected text frame's story (one undo step).
    pub fn apply_text_style_to_selection(&mut self, style_id: u64) -> usize {
        let Some(style) = self
            .doc
            .text_style_by_id(style_id)
            .map(|s| (s.name.clone(), s.style.clone()))
        else {
            self.notify("Paragraph style not found");
            return 0;
        };
        let heads = self.selected_text_heads();
        if heads.is_empty() {
            self.notify("Select one or more text frames to apply a paragraph style");
            return 0;
        }
        self.snapshot_for_undo();
        let mut count = 0usize;
        for page in self
            .doc
            .pages
            .iter_mut()
            .chain(std::iter::once(&mut self.doc.master_page))
        {
            for id in &heads {
                if let Some(elem) = page.elements.get_mut(id) {
                    if apply_text_style_to_element(elem, &style.1) {
                        if let ElementPayload::TextFrame {
                            paragraph_style_id, ..
                        } = &mut elem.payload
                        {
                            *paragraph_style_id = Some(style_id);
                        }
                        count += 1;
                    }
                }
            }
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Applied paragraph style \"{}\" to {} frame(s)",
            style.0, count
        ));
        count
    }

    /// Detach the selected text frames from their paragraph style (keeping the current look).
    pub fn detach_selected_paragraph_style(&mut self) -> usize {
        let heads = self.selected_text_heads();
        if heads.is_empty() {
            self.notify("Select a text frame to detach its paragraph style");
            return 0;
        }
        let mut targets = Vec::new();
        // Only selected story heads are detached; continuations carry no link of their own.
        for page in self
            .doc
            .pages
            .iter()
            .chain(std::iter::once(&self.doc.master_page))
        {
            for id in &heads {
                if let Some(elem) = page.elements.get(id) {
                    if let ElementPayload::TextFrame {
                        paragraph_style_id: Some(_),
                        ..
                    } = &elem.payload
                    {
                        targets.push(*id);
                    }
                }
            }
        }
        if targets.is_empty() {
            self.notify("Selected frame has no paragraph style link");
            return 0;
        }
        self.snapshot_for_undo();
        for page in self
            .doc
            .pages
            .iter_mut()
            .chain(std::iter::once(&mut self.doc.master_page))
        {
            for (id, elem) in page.elements.iter_mut() {
                if let ElementPayload::TextFrame {
                    paragraph_style_id, ..
                } = &mut elem.payload
                {
                    if targets.contains(id) {
                        *paragraph_style_id = None;
                    }
                }
            }
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Detached {} text frame(s) from their paragraph style",
            targets.len()
        ));
        targets.len()
    }

    pub fn delete_text_style(&mut self, style_id: u64) -> bool {
        let Some(name) = self.doc.text_style_by_id(style_id).map(|s| s.name.clone()) else {
            return false;
        };
        self.snapshot_for_undo();
        let removed = self.doc.delete_text_style(style_id);
        if removed {
            self.invalidate_dirty_cache();
            self.preflight_dirty = true;
            self.notify(format!(
                "Deleted paragraph style: {} (linked frames keep their current look)",
                name
            ));
        }
        removed
    }

    // =========================================================================
    // v1.6: Character styles and inline runs
    // =========================================================================

    /// Current inline-editor selection as `(head_element, start, end)` when it is a valid,
    /// non-empty byte range inside an edited TextFrame.
    fn active_text_edit_selection(&self) -> Option<(ElementId, usize, usize)> {
        let sel = self.text_edit_selection?;
        // The inline editor ends as soon as the user clicks an Inspector button; keep the last
        // selection usable for character-style actions while its frame is still the primary
        // selection. It is cleared by selection changes, new edits, or invalid text offsets.
        if sel.start >= sel.end || self.selected_id != Some(sel.element_id) {
            return None;
        }
        let page = self.current_page_map()?;
        let elem = page.get(&sel.element_id)?;
        let ElementPayload::TextFrame { text, .. } = &elem.payload else {
            return None;
        };
        if sel.end > text.len()
            || !text.is_char_boundary(sel.start)
            || !text.is_char_boundary(sel.end)
        {
            return None;
        }
        Some((sel.element_id, sel.start, sel.end))
    }

    pub fn text_edit_selection_available(&self) -> bool {
        self.active_text_edit_selection().is_some()
    }

    fn apply_character_style_to_active_selection(&mut self, style_id: u64) -> bool {
        let Some((elem_id, start, end)) = self.active_text_edit_selection() else {
            self.notify("Click a text frame and drag to select text first");
            return false;
        };
        if style_id != 0 && self.doc.character_style_by_id(style_id).is_none() {
            self.notify("Character style not found");
            return false;
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&elem_id) else {
            return false;
        };
        if let ElementPayload::TextFrame { text, runs, .. } = &mut elem.payload {
            apply_character_style_to_range(runs, text.len(), start, end, style_id);
        } else {
            return false;
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        let name = if style_id == 0 {
            "cleared".to_string()
        } else {
            self.doc
                .character_style_by_id(style_id)
                .map(|s| format!("\"{}\"", s.name))
                .unwrap_or_default()
        };
        self.notify(if style_id == 0 {
            "Cleared character style in selection".to_string()
        } else {
            format!("Applied character style {} to selection", name)
        });
        true
    }

    pub fn apply_character_style_to_text_selection(&mut self, style_id: u64) -> bool {
        self.apply_character_style_to_active_selection(style_id)
    }

    pub fn clear_character_style_from_text_selection(&mut self) -> bool {
        self.apply_character_style_to_active_selection(0)
    }

    /// Capture the effective formatting at the start of the selected range as a named character
    /// style. The stored overrides are the difference from the frame's base paragraph style, so
    /// applying the style elsewhere preserves the other frame's typography.
    pub fn save_selection_as_character_style(&mut self) -> Option<u64> {
        let Some((elem_id, start, _end)) = self.active_text_edit_selection() else {
            self.notify("Click a text frame and drag to select text first");
            return None;
        };
        let page = self.current_page_map()?;
        let ElementPayload::TextFrame {
            text, style, runs, ..
        } = &page.get(&elem_id)?.payload
        else {
            return None;
        };
        let base = style.clone();
        let effective = runs
            .iter()
            .find(|r| r.start <= start && start < r.end)
            .and_then(|r| self.doc.character_style_by_id(r.style_id))
            .map(|cs| resolve_character_style(&base, &cs.overrides))
            .unwrap_or_else(|| base.clone());
        let _ = text;
        let overrides = CharacterStyleOverrides {
            font_family: (effective.font_family != base.font_family)
                .then(|| effective.font_family.clone()),
            font_size: (effective.font_size != base.font_size).then_some(effective.font_size),
            font_scale: None,
            tracking_pt: (effective.tracking_pt != base.tracking_pt)
                .then_some(effective.tracking_pt),
            word_spacing_pt: (effective.word_spacing_pt != base.word_spacing_pt)
                .then_some(effective.word_spacing_pt),
            baseline_shift_pt: (effective.baseline_shift_pt != base.baseline_shift_pt)
                .then_some(effective.baseline_shift_pt),
            color: (effective.color != base.color).then_some(effective.color),
            bold: (effective.bold != base.bold).then_some(effective.bold),
            italic: (effective.italic != base.italic).then_some(effective.italic),
            underline: (effective.underline != base.underline).then_some(effective.underline),
            strikethrough: (effective.strikethrough != base.strikethrough)
                .then_some(effective.strikethrough),
        };
        if overrides == CharacterStyleOverrides::default() {
            self.notify("No character formatting in selection — apply a character style first");
            return None;
        }
        let name = self.new_character_style_name.clone();
        self.snapshot_for_undo();
        let id = self.doc.upsert_character_style(&name, &overrides);
        if id == 0 {
            self.notify("Character style could not be saved (style limit reached)");
            return None;
        }
        let saved_name = self
            .doc
            .character_style_by_id(id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Character Style".to_string());
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.new_character_style_name.clear();
        self.notify(format!("Character style saved: {}", saved_name));
        Some(id)
    }

    pub fn delete_character_style(&mut self, style_id: u64) -> bool {
        let Some(name) = self
            .doc
            .character_style_by_id(style_id)
            .map(|s| s.name.clone())
        else {
            return false;
        };
        let usage = self.doc.character_style_usage(style_id);
        self.snapshot_for_undo();
        let removed = self.doc.delete_character_style(style_id);
        if removed {
            self.invalidate_dirty_cache();
            self.preflight_dirty = true;
            self.notify(format!(
                "Deleted character style: {} ({} inline run(s) in {} frame(s) cleared; ranges fall back to the base style)",
                name,
                usage.runs,
                usage.frames()
            ));
        }
        removed
    }

    /// Add a small set of starter character styles (Strong, Emphasis, Underline, Accent,
    /// Strong Accent, Superscript, Subscript) without overwriting existing styles of the same name.
    pub fn add_starter_character_styles(&mut self) -> usize {
        let starters: [(&str, CharacterStyleOverrides); 7] = [
            (
                "Strong",
                CharacterStyleOverrides {
                    bold: Some(true),
                    ..Default::default()
                },
            ),
            (
                "Emphasis",
                CharacterStyleOverrides {
                    italic: Some(true),
                    ..Default::default()
                },
            ),
            (
                "Underline",
                CharacterStyleOverrides {
                    underline: Some(true),
                    ..Default::default()
                },
            ),
            (
                "Accent",
                CharacterStyleOverrides {
                    color: Some([204, 43, 43, 255]),
                    ..Default::default()
                },
            ),
            (
                "Strong Accent",
                CharacterStyleOverrides {
                    bold: Some(true),
                    color: Some([204, 43, 43, 255]),
                    ..Default::default()
                },
            ),
            (
                "Superscript",
                CharacterStyleOverrides {
                    font_scale: Some(0.65_f32),
                    baseline_shift_pt: Some(4.0_f32),
                    ..Default::default()
                },
            ),
            (
                "Subscript",
                CharacterStyleOverrides {
                    font_scale: Some(0.65_f32),
                    baseline_shift_pt: Some(-3.0_f32),
                    ..Default::default()
                },
            ),
        ];
        let mut added = 0usize;
        let existing: std::collections::BTreeSet<String> = self
            .doc
            .character_styles
            .iter()
            .map(|s| s.name.clone())
            .collect();
        self.snapshot_for_undo();
        for (name, overrides) in starters {
            if existing.contains(name) {
                continue;
            }
            if self.doc.upsert_character_style(name, &overrides) != 0 {
                added += 1;
            }
        }
        if added > 0 {
            self.invalidate_dirty_cache();
            self.preflight_dirty = true;
            self.notify(format!("Added {} starter character style(s)", added));
        } else {
            self.notify("Starter character styles are already present");
        }
        added
    }

    /// Run a Character Style Manager document operation against a clone of `doc`. On success
    /// returns the updated clone and the operation result; on failure the original document is
    /// untouched and no undo snapshot is needed. Callers decide whether a success is a real change
    /// (rename to the same name and an identical override set are no-ops).
    fn try_character_style_manager_document<T>(
        doc: &PublisherDocument,
        op: impl FnOnce(&mut PublisherDocument) -> Result<T, CharacterStyleManagerError>,
    ) -> Result<(PublisherDocument, T), CharacterStyleManagerError> {
        let mut updated = doc.clone();
        let result = op(&mut updated)?;
        Ok((updated, result))
    }

    /// Record a failed Character Style Manager operation in the window status and global status bar.
    fn character_style_manager_error(&mut self, err: CharacterStyleManagerError) {
        let message = err.message();
        self.character_style_manager_status = message.clone();
        self.notify(message);
    }

    /// Commit a document produced by a Character Style Manager operation that actually changed it:
    /// push exactly one undo snapshot and use the same dirty/preflight invalidation as other style
    /// actions. Called only after the operation succeeded on a clone.
    fn commit_character_style_manager_change(&mut self, updated: PublisherDocument) {
        self.text_edit_undo_pending = None;
        let snapshot = std::mem::replace(&mut self.doc, updated);
        self.push_undo_snapshot(snapshot);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
    }

    /// Load the selected character style's stored name and overrides into the Character Style
    /// Manager's staged editor buffers. A missing selection clears the editor.
    pub(crate) fn character_style_manager_load_editor(&mut self) {
        let stored = self.character_style_manager_selected_id.and_then(|id| {
            self.doc
                .character_style_by_id(id)
                .map(|style| (style.id, style.name.clone(), style.overrides.clone()))
        });
        match stored {
            Some((id, name, overrides)) => {
                self.character_style_manager_name_buffer = name.clone();
                self.character_style_manager_overrides = overrides.clone();
                self.character_style_manager_base_name = name;
                self.character_style_manager_base_overrides = overrides;
                self.character_style_manager_loaded_id = Some(id);
            }
            None => {
                self.character_style_manager_selected_id = None;
                self.character_style_manager_name_buffer.clear();
                self.character_style_manager_overrides = CharacterStyleOverrides::default();
                self.character_style_manager_base_name.clear();
                self.character_style_manager_base_overrides = CharacterStyleOverrides::default();
                self.character_style_manager_loaded_id = None;
            }
        }
    }

    /// Synchronize the Character Style Manager editor with the document before drawing the window.
    ///
    /// The selected id falls back to the first style when it vanishes (Delete/Undo). The editor is
    /// reloaded when the selection changes. When the stored style changed elsewhere (Undo,
    /// inspector Apply, Capture Selection) each unmodified staged field follows the stored value
    /// and the baseline moves; edits that are still staged are kept.
    pub(crate) fn character_style_manager_sync_editor(&mut self) {
        let selection_exists = self
            .character_style_manager_selected_id
            .map(|id| self.doc.character_style_by_id(id).is_some())
            .unwrap_or(false);
        if !selection_exists {
            self.character_style_manager_selected_id =
                self.doc.character_styles.first().map(|style| style.id);
        }
        let Some(id) = self.character_style_manager_selected_id else {
            self.character_style_manager_load_editor();
            return;
        };
        if self.character_style_manager_loaded_id != Some(id) {
            self.character_style_manager_load_editor();
            return;
        }
        let Some(stored) = self.doc.character_style_by_id(id) else {
            self.character_style_manager_load_editor();
            return;
        };
        let stored_name = stored.name.clone();
        let stored_overrides = stored.overrides.clone();
        if stored_name != self.character_style_manager_base_name
            || stored_overrides != self.character_style_manager_base_overrides
        {
            if self.character_style_manager_name_buffer == self.character_style_manager_base_name {
                self.character_style_manager_name_buffer = stored_name.clone();
            }
            if self.character_style_manager_overrides == self.character_style_manager_base_overrides
            {
                self.character_style_manager_overrides = stored_overrides.clone();
            }
            self.character_style_manager_base_name = stored_name;
            self.character_style_manager_base_overrides = stored_overrides;
        }
    }

    /// Rename a named character style from the Character Style Manager. The style keeps its id,
    /// overrides and all inline runs; trimmed/capped names must be non-empty and unique among
    /// character styles. Returns the stored name, or the refusal reason. Renaming to the same
    /// normalized name is a no-op (no snapshot).
    pub fn rename_character_style(
        &mut self,
        style_id: u64,
        new_name: &str,
    ) -> Result<String, CharacterStyleManagerError> {
        let Some(old_name) = self
            .doc
            .character_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.character_style_manager_error(CharacterStyleManagerError::NotFound);
            return Err(CharacterStyleManagerError::NotFound);
        };
        // Work on a clone so a refused rename cannot leave a partial change or a stray undo step.
        match Self::try_character_style_manager_document(&self.doc, |doc| {
            doc.rename_character_style(style_id, new_name)
        }) {
            Ok((_updated, applied_name)) if applied_name == old_name => {
                self.character_style_manager_status =
                    format!("Style name is already \"{}\".", applied_name);
                Ok(applied_name)
            }
            Ok((updated, applied_name)) => {
                let usage = updated.character_style_usage(style_id);
                self.commit_character_style_manager_change(updated);
                let message = format!(
                    "Renamed character style \"{}\" to \"{}\" (id and {} inline run(s) unchanged).",
                    old_name, applied_name, usage.runs
                );
                self.character_style_manager_status = message.clone();
                self.notify(message);
                Ok(applied_name)
            }
            Err(err) => {
                self.character_style_manager_error(err);
                Err(err)
            }
        }
    }

    /// Apply the Character Style Manager's staged overrides to a named character style (one undo
    /// snapshot). Every field is tri-state: `Some` overrides the base style, `None` inherits it, so
    /// clearing a field is possible. Runs reference the style by ID and naturally pick up the new
    /// definition; no frame or run is rewritten. Returns `true` when the stored definition changed;
    /// a no-op does not create an undo snapshot.
    pub fn update_character_style_overrides(
        &mut self,
        style_id: u64,
        edited: &CharacterStyleOverrides,
    ) -> Result<bool, CharacterStyleManagerError> {
        let Some(name) = self
            .doc
            .character_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.character_style_manager_error(CharacterStyleManagerError::NotFound);
            return Err(CharacterStyleManagerError::NotFound);
        };
        match Self::try_character_style_manager_document(&self.doc, |doc| {
            doc.update_character_style_overrides(style_id, edited)
        }) {
            Ok((_updated, false)) => {
                self.character_style_manager_status =
                    format!("No changes: \"{}\" already matches.", name);
                Ok(false)
            }
            Ok((updated, true)) => {
                let usage = updated.character_style_usage(style_id);
                self.commit_character_style_manager_change(updated);
                let message = format!(
                    "Updated character style \"{}\" (affects {} inline run(s) in {} frame(s)).",
                    name,
                    usage.runs,
                    usage.frames()
                );
                self.character_style_manager_status = message.clone();
                self.notify(message);
                Ok(true)
            }
            Err(err) => {
                self.character_style_manager_error(err);
                Err(err)
            }
        }
    }

    /// Duplicate a named character style from the Character Style Manager under a unique
    /// `"Copy of ..."` name with a new id. Existing runs keep their original style. Returns the new
    /// id or the refusal reason (missing source, 64-style cap, exhausted id space).
    pub fn duplicate_character_style(
        &mut self,
        style_id: u64,
    ) -> Result<u64, CharacterStyleManagerError> {
        let Some(source_name) = self
            .doc
            .character_style_by_id(style_id)
            .map(|style| style.name.clone())
        else {
            self.character_style_manager_error(CharacterStyleManagerError::NotFound);
            return Err(CharacterStyleManagerError::NotFound);
        };
        match Self::try_character_style_manager_document(&self.doc, |doc| {
            doc.duplicate_character_style(style_id)
        }) {
            Ok((updated, new_id)) => {
                let new_name = updated
                    .character_style_by_id(new_id)
                    .map(|style| style.name.clone())
                    .unwrap_or_default();
                self.commit_character_style_manager_change(updated);
                let message = format!(
                    "Duplicated character style \"{}\" as \"{}\" (existing runs keep their original style).",
                    source_name, new_name
                );
                self.character_style_manager_status = message.clone();
                self.notify(message);
                Ok(new_id)
            }
            Err(err) => {
                self.character_style_manager_error(err);
                Err(err)
            }
        }
    }

    // =========================================================================
    // v1.6: Threaded text frames (auto-flow) and hyphenation
    // =========================================================================

    /// Thread the selected text frames into one story (top-to-bottom, left-to-right). Existing
    /// text is concatenated into the first frame; continuation frames become empty flow slots and
    /// use the first frame's base style. Also breaks any old chains touching the selection.
    pub fn thread_selected_text_frames(&mut self) -> usize {
        let page = self.current_page_map();
        let Some(page) = page else {
            return 0;
        };
        let mut ids: Vec<ElementId> = self
            .active_selected_unlocked_ids()
            .into_iter()
            .filter(|id| {
                page.get(id)
                    .map(|e| matches!(e.payload, ElementPayload::TextFrame { .. }))
                    .unwrap_or(false)
            })
            .collect();
        ids.sort_by(|a, b| {
            let ea = page.get(a);
            let eb = page.get(b);
            let key = |e: Option<&LayoutElement>| {
                e.map(|e| (e.y, e.x, e.id))
                    .unwrap_or((f32::MAX, f32::MAX, 0))
            };
            key(ea)
                .partial_cmp(&key(eb))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        ids.dedup();
        if ids.len() < 2 {
            self.notify("Select two or more text frames to thread them");
            return 0;
        }
        // Gather (id, text, runs, style, paragraph_style_id, hyphenate) for the selected frames.
        struct Part {
            id: ElementId,
            text: String,
            runs: Vec<TextStyleRun>,
            style: TextStyle,
            paragraph_style_id: Option<u64>,
            hyphenate: bool,
        }
        let parts: Vec<Part> = ids
            .iter()
            .filter_map(|id| {
                let elem = page.get(id)?;
                if let ElementPayload::TextFrame {
                    text,
                    runs,
                    style,
                    paragraph_style_id,
                    hyphenate,
                    ..
                } = &elem.payload
                {
                    Some(Part {
                        id: *id,
                        text: text.clone(),
                        runs: runs.clone(),
                        style: style.clone(),
                        paragraph_style_id: *paragraph_style_id,
                        hyphenate: *hyphenate,
                    })
                } else {
                    None
                }
            })
            .collect();
        if parts.len() < 2 {
            return 0;
        }
        // Collect every frame whose old chain touches the selection so links stay consistent.
        let old_chain_ids: std::collections::BTreeSet<ElementId> = {
            let scope = crate::text_story::StoryScope::new(&self.doc);
            let mut ids_set = std::collections::BTreeSet::new();
            for &id in &ids {
                let (_, chain) = scope.chain(id);
                ids_set.extend(chain);
            }
            ids_set
        };
        // Build the combined story text + shifted runs.
        let mut story_text = String::new();
        let mut story_runs: Vec<TextStyleRun> = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            if part.text.is_empty() {
                continue;
            }
            if !story_text.is_empty() && !story_text.ends_with('\n') {
                story_text.push('\n');
            }
            let base_offset = story_text.len();
            for run in &part.runs {
                let s = (run.start + base_offset).min(story_text.len() + part.text.len());
                let e = (run.end + base_offset).min(story_text.len() + part.text.len());
                if s < e {
                    story_runs.push(TextStyleRun {
                        start: s,
                        end: e,
                        style_id: run.style_id,
                    });
                }
            }
            story_text.push_str(&part.text);
            let _ = i;
        }
        let head = parts[0].id;
        let head_style = parts[0].style.clone();
        let head_paragraph = parts[0].paragraph_style_id;
        let head_hyphenate = parts[0].hyphenate;
        let head_name = page
            .get(&head)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "first frame".to_string());
        self.snapshot_for_undo();
        // Break every old chain globally: a selected frame's old chain may continue on other
        // pages, and those links must be cleared before the new same-page links are written.
        let old_chain_vec: Vec<ElementId> = old_chain_ids.iter().copied().collect();
        let _ = crate::text_story::clear_flow_links(&mut self.doc, &old_chain_vec);
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        for (index, part) in parts.iter().enumerate() {
            let next = parts.get(index + 1).map(|p| p.id);
            let prev = if index == 0 {
                None
            } else {
                Some(parts[index - 1].id)
            };
            if let Some(elem) = page.elements.get_mut(&part.id) {
                if let ElementPayload::TextFrame {
                    text,
                    runs,
                    style,
                    paragraph_style_id,
                    hyphenate,
                    flow_prev,
                    flow_next,
                    ..
                } = &mut elem.payload
                {
                    if part.id == head {
                        *text = story_text.clone();
                        *runs = story_runs.clone();
                    } else {
                        text.clear();
                        runs.clear();
                    }
                    *style = head_style.clone();
                    *paragraph_style_id = head_paragraph;
                    *hyphenate = head_hyphenate;
                    *flow_prev = prev;
                    *flow_next = next;
                }
            }
        }
        self.selected_ids = parts.iter().map(|p| p.id).collect();
        self.selected_id = Some(head);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Threaded {} text frame(s) — text flows from '{}' through the chain",
            parts.len(),
            head_name
        ));
        parts.len()
    }

    /// Break the flow links of the selected text frames and any chain they belong to. Story text
    /// stays on the head frame; continuation frames become empty standalone frames.
    pub fn unlink_selected_text_frames(&mut self) -> usize {
        let page = self.current_page_map();
        let Some(page) = page else {
            return 0;
        };
        let touched: std::collections::BTreeSet<ElementId> = {
            let scope = crate::text_story::StoryScope::new(&self.doc);
            let mut touched = std::collections::BTreeSet::new();
            for id in self.active_selected_unlocked_ids() {
                let is_text = page
                    .get(&id)
                    .map(|e| matches!(e.payload, ElementPayload::TextFrame { .. }))
                    .unwrap_or(false);
                if !is_text {
                    continue;
                }
                let (_, chain) = scope.chain(id);
                if chain.len() > 1 {
                    touched.extend(chain);
                }
            }
            touched
        };
        if touched.is_empty() {
            self.notify("Selected text frame(s) are not part of a thread");
            return 0;
        }
        self.snapshot_for_undo();
        // Clear the whole chain wherever it lives (pages and/or master page).
        let touched_vec: Vec<ElementId> = touched.iter().copied().collect();
        let unlinked = crate::text_story::clear_flow_links(&mut self.doc, &touched_vec);
        self.editing_text_id = None;
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Unlinked {} frame(s); story text remains in the first frame",
            unlinked
        ));
        unlinked
    }

    /// Explicit "Continue Story on Next Page" command for the selected (or primary) text frame.
    ///
    /// Appends an empty continuation TextFrame to the end of the selected frame's story on the page
    /// after the story's current last frame, creating a new page at the end of the document when
    /// that page does not exist. The document is mutated on a clone first so an invalid story never
    /// adds an undo snapshot or renames page state; a successful command is one undo step, selects
    /// the new frame, switches to its page and notifies. Master-page frames (and stories touching
    /// the master page) are rejected. This is the only page creation path for threading: text
    /// overflow never creates pages automatically.
    pub fn continue_story_on_next_page(&mut self) -> bool {
        if self.doc.editing_master_page {
            self.notify("Continue Story is not available while editing the master page");
            return false;
        }
        let Some(frame_id) = self.selected_id.or_else(|| {
            if self.selected_ids.len() == 1 {
                self.selected_ids.iter().next().copied()
            } else {
                None
            }
        }) else {
            self.notify("Select a text frame to continue its story");
            return false;
        };
        let (is_text, locked) = match self
            .doc
            .pages
            .get(self.doc.active_page_idx)
            .and_then(|page| page.elements.get(&frame_id))
        {
            Some(elem) => (
                matches!(elem.payload, ElementPayload::TextFrame { .. }),
                self.element_is_locked_for_edit(elem),
            ),
            None => {
                self.notify("Select a text frame on the current page");
                return false;
            }
        };
        if !is_text {
            self.notify("Continue Story requires a text frame");
            return false;
        }
        if locked {
            self.notify("Cannot continue a locked text frame; unlock it first");
            return false;
        }
        // Validate and build on a clone so a rejected story leaves the document and undo stack
        // untouched. On success one snapshot captures the pre-command document.
        let mut draft = self.doc.clone();
        let outcome = match crate::text_story::continue_story_on_next_page(&mut draft, frame_id) {
            Ok(outcome) => outcome,
            Err(err) => {
                self.notify(format!("Continue Story: {}", err));
                return false;
            }
        };
        self.snapshot_for_undo();
        self.doc = draft;
        self.doc.active_page_idx = outcome
            .new_page_index
            .min(self.doc.pages.len().saturating_sub(1));
        self.doc.editing_master_page = false;
        self.selected_page_indices.clear();
        self.selected_page_indices.insert(self.doc.active_page_idx);
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = Some(self.doc.active_page_idx);
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.select_single(Some(outcome.new_frame_id));
        self.print_preview_tex = None;
        self.eyedropper_page_buffer = None;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Continued story on Page {} ({} continuation frame added)",
            outcome.new_page_index + 1,
            if outcome.created_page {
                "new page,"
            } else {
                "existing page,"
            }
        ));
        true
    }

    /// Resolve the single selected TextFrame for `Insert Next-Style Paragraph`. Requires exactly
    /// one selected element, on the active normal page, that is an editable text frame (not the
    /// master page). Shared by the command and its unit tests.
    fn next_style_paragraph_target_frame(
        doc: &PublisherDocument,
        editing_master_page: bool,
        selected_id: Option<ElementId>,
        selected_ids: &std::collections::BTreeSet<ElementId>,
    ) -> Result<ElementId, String> {
        if editing_master_page {
            return Err(
                "Insert Next-Style Paragraph is not available while editing the master page."
                    .to_string(),
            );
        }
        let mut ids: std::collections::BTreeSet<ElementId> = selected_ids.clone();
        if let Some(id) = selected_id {
            ids.insert(id);
        }
        if ids.is_empty() {
            return Err("Select one text frame to insert a next-style paragraph.".to_string());
        }
        if ids.len() != 1 {
            return Err(
                "Select exactly one text frame to insert a next-style paragraph.".to_string(),
            );
        }
        let Some(&frame_id) = ids.iter().next() else {
            unreachable!("one selected id was verified above");
        };
        let Some(page) = doc.pages.get(doc.active_page_idx) else {
            return Err("Select a text frame on the current page.".to_string());
        };
        let Some(elem) = page.elements.get(&frame_id) else {
            return Err("Select a text frame on the current page.".to_string());
        };
        if !matches!(elem.payload, ElementPayload::TextFrame { .. }) {
            return Err("Insert Next-Style Paragraph requires a text frame.".to_string());
        }
        let layer_allows_edit = doc
            .layers
            .iter()
            .find(|layer| layer.id == elem.layer_id)
            .map(|layer| layer.visible && !layer.locked)
            .unwrap_or(true);
        if elem.locked || !layer_allows_edit {
            return Err(
                "Cannot insert a next-style paragraph from a locked text frame; unlock it first."
                    .to_string(),
            );
        }
        Ok(frame_id)
    }

    /// Insert a new **independent** paragraph text frame after the selected text frame's story,
    /// using that story head's paragraph style's Next style (or the same style when Next style is
    /// unset/unresolvable). This is a frame-based Next style, not an in-frame paragraph: the new
    /// frame has no flow links, starts empty and gets the next style's effective snapshot and
    /// `paragraph_style_id`.
    ///
    /// The command requires exactly one selected, unlocked TextFrame on a normal page (never while
    /// editing the master page, and a story that includes the master page is refused). The work is
    /// done on a clone first: a refused command leaves the document, selection and undo stack
    /// untouched. On success there is exactly one undo snapshot; the new frame is selected (and
    /// inline editing starts on it), its page becomes the active page (a new page is created after
    /// the story's page only when the frame does not fit), and dirty/preflight state is invalidated.
    pub fn insert_next_style_paragraph(&mut self) -> bool {
        let frame_id = match Self::next_style_paragraph_target_frame(
            &self.doc,
            self.doc.editing_master_page,
            self.selected_id,
            &self.selected_ids,
        ) {
            Ok(frame_id) => frame_id,
            Err(err) => {
                self.notify(format!("Insert Next-Style Paragraph: {}", err));
                return false;
            }
        };
        // Mutate a clone first so a refused story/placement cannot leave a partial page or frame,
        // change selection or add an undo snapshot.
        let mut draft = self.doc.clone();
        let outcome = match draft.insert_next_style_paragraph_after_frame(frame_id) {
            Ok(outcome) => outcome,
            Err(err) => {
                self.notify(format!("Insert Next-Style Paragraph: {}", err));
                return false;
            }
        };

        self.snapshot_for_undo();
        self.doc = draft;
        self.doc.active_page_idx = outcome
            .page_index
            .min(self.doc.pages.len().saturating_sub(1));
        self.doc.editing_master_page = false;
        self.selected_page_indices.clear();
        self.selected_page_indices.insert(self.doc.active_page_idx);
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = Some(self.doc.active_page_idx);
        self.editing_table_cell = None;
        self.clear_transient_modes();
        self.select_single(Some(outcome.new_frame_id));
        self.active_tool = ToolKind::Pointer;
        // Start inline editing on the new empty frame with the same state as Insert Heading/Body
        // Text: safe here because the frame is empty, unlocked and already selected.
        self.editing_text_id = Some(outcome.new_frame_id);
        self.just_started_text_edit = true;
        self.text_edit_selection = None;
        self.text_edit_frame_id = None;
        self.text_edit_caret = None;
        self.text_edit_preferred_frame = None;
        self.text_edit_seed_fresh = true;
        self.print_preview_tex = None;
        self.eyedropper_page_buffer = None;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        let page_label = self
            .doc
            .pages
            .get(outcome.page_index)
            .map(|page| page.label.clone())
            .unwrap_or_else(|| format!("Page {}", outcome.page_index + 1));
        let message = if outcome.used_next_style {
            format!(
                "Inserted next-style paragraph \"{}\" as a new independent frame on {} — type to add text{}",
                outcome.style_name,
                page_label,
                if outcome.created_page {
                    " (new page created)"
                } else {
                    ""
                }
            )
        } else {
            format!(
                "Inserted paragraph \"{}\" as a new independent frame on {} (no next style set; reused the same style) — type to add text{}",
                outcome.style_name,
                page_label,
                if outcome.created_page {
                    " (new page created)"
                } else {
                    ""
                }
            )
        };
        self.notify(message);
        true
    }

    /// Toggle English automatic hyphenation on the selected text frames' stories.
    pub fn set_selected_text_hyphenation(&mut self, enabled: bool) -> usize {
        let heads = self.selected_text_heads();
        if heads.is_empty() {
            self.notify("Select a text frame to toggle hyphenation");
            return 0;
        }
        self.snapshot_for_undo();
        let mut count = 0usize;
        for page in self
            .doc
            .pages
            .iter_mut()
            .chain(std::iter::once(&mut self.doc.master_page))
        {
            for elem in page.elements.values_mut() {
                if let ElementPayload::TextFrame { hyphenate, .. } = &mut elem.payload {
                    // Set on selected story heads and selected chain members so the checkbox
                    // reflects the story; rendering always uses the head's flag.
                    if heads.contains(&elem.id) || self.selected_ids.contains(&elem.id) {
                        *hyphenate = enabled;
                        count += 1;
                    }
                }
            }
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Hyphenation {} on {} frame(s)",
            if enabled { "enabled" } else { "disabled" },
            count
        ));
        count
    }

    // =========================================================================
    // v1.5 productivity: Snippets & custom templates library
    // =========================================================================

    /// Save the current editable selection as a named reusable snippet in the local library.
    pub fn save_selection_as_snippet(&mut self) -> Result<String, String> {
        let mut ids: std::collections::BTreeSet<ElementId> =
            self.active_selected_unlocked_ids().into_iter().collect();
        let gids: std::collections::BTreeSet<u64> = ids
            .iter()
            .filter_map(|id| self.doc.element_groups.get(id).copied())
            .collect();
        for gid in gids {
            ids.extend(self.group_member_ids_current_page(gid));
        }
        let elements: Vec<LayoutElement> = self
            .current_page_map()
            .map(|page| ids.iter().filter_map(|id| page.get(id).cloned()).collect())
            .unwrap_or_default();
        if elements.is_empty() {
            let msg = "Select one or more objects to save as a snippet".to_string();
            self.library_status = msg.clone();
            self.notify(msg.clone());
            return Err(msg);
        }
        let groups: Vec<(ElementId, u64)> = self
            .doc
            .element_groups
            .iter()
            .filter(|(id, _)| ids.contains(id))
            .map(|(&id, &gid)| (id, gid))
            .collect();
        let name = self.snippet_name_buffer.clone();
        let result = library::save_snippet(&name, &elements, &groups);
        match result {
            Ok(actual) => {
                self.library_status =
                    format!("Saved snippet \"{}\" ({} objects).", actual, elements.len());
                self.notify(self.library_status.clone());
                self.snippet_name_buffer.clear();
                Ok(actual)
            }
            Err(err) => {
                self.library_status = format!("Snippet save failed: {}", err);
                self.notify(self.library_status.clone());
                Err(err)
            }
        }
    }

    /// Insert a saved snippet into the active page/master at page centre; returns object count.
    pub fn insert_snippet_named(&mut self, name: &str) -> Result<usize, String> {
        let snippet = match library::load_snippet(name) {
            Ok(s) => s,
            Err(err) => {
                self.library_status = format!("Snippet load failed: {}", err);
                self.notify(self.library_status.clone());
                return Err(err);
            }
        };
        if snippet.elements.is_empty() {
            let msg = "Snippet contains no objects".to_string();
            self.library_status = msg.clone();
            self.notify(msg.clone());
            return Err(msg);
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for elem in &snippet.elements {
            let aabb = elem.rotated_aabb();
            min_x = min_x.min(aabb.min.x);
            min_y = min_y.min(aabb.min.y);
            max_x = max_x.max(aabb.max.x);
            max_y = max_y.max(aabb.max.y);
        }
        if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
            let msg = "Snippet geometry is invalid".to_string();
            self.library_status = msg.clone();
            self.notify(msg.clone());
            return Err(msg);
        }
        let page_dim = self.doc.format.dimensions_pt();
        let offset_x = ((page_dim.x - (max_x - min_x)) * 0.5_f32).max(0.0);
        let offset_y = ((page_dim.y - (max_y - min_y)) * 0.5_f32).max(0.0);
        // Prefer the active layer only when it is usable; otherwise pick any visible/unlocked
        // layer so the snippet lands editable and selectable.
        let active_layer = self.doc.active_layer_id;
        let layer_id = self
            .doc
            .layers
            .iter()
            .find(|l| l.id == active_layer && l.visible && !l.locked)
            .map(|l| l.id)
            .or_else(|| {
                self.doc
                    .layers
                    .iter()
                    .find(|l| l.visible && !l.locked)
                    .map(|l| l.id)
            })
            .unwrap_or(active_layer);
        let mut next_group = self
            .doc
            .element_groups
            .values()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let mut group_map: BTreeMap<u64, u64> = BTreeMap::new();
        for &(_, old_gid) in &snippet.groups {
            group_map.entry(old_gid).or_insert_with(|| {
                let gid = next_group;
                next_group = next_group.saturating_add(1);
                gid
            });
        }
        self.snapshot_for_undo();
        let new_ids: Vec<ElementId> = snippet
            .elements
            .iter()
            .map(|_| self.allocate_next_id())
            .collect();
        let old_ids: Vec<ElementId> = snippet.elements.iter().map(|e| e.id).collect();
        let id_map: std::collections::HashMap<ElementId, ElementId> = old_ids
            .iter()
            .copied()
            .zip(new_ids.iter().copied())
            .collect();
        // Drop paragraph/character style references that don't exist in this document (snippets
        // may come from another document or from a style that was deleted). Do this before the
        // mutable page borrow so document character styles can be inspected.
        let mut prepared: Vec<LayoutElement> = snippet.elements.clone();
        for elem in &mut prepared {
            self.doc.sanitize_text_style_references_in_element(elem);
        }
        crate::connectors::remap_smart_connector_bindings(&mut prepared, &id_map);
        {
            let page = if self.doc.editing_master_page {
                &mut self.doc.master_page
            } else {
                &mut self.doc.pages[self.doc.active_page_idx]
            };
            for (mut elem, &new_id) in prepared.into_iter().zip(new_ids.iter()) {
                elem.id = new_id;
                elem.x += offset_x;
                elem.y += offset_y;
                elem.layer_id = layer_id;
                elem.visible = true;
                page.elements.insert(new_id, elem);
            }
        }
        for (old_id, old_gid) in &snippet.groups {
            if let (Some(&new_id), Some(&new_gid)) = (id_map.get(old_id), group_map.get(old_gid)) {
                self.doc.element_groups.insert(new_id, new_gid);
            }
        }
        let count = new_ids.len();
        self.selected_ids = new_ids.iter().copied().collect();
        self.selected_id = new_ids.last().copied();
        self.selected_page_indices.clear();
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.clear_transient_modes();
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.library_status = format!("Inserted snippet \"{}\" ({} objects).", name, count);
        self.notify(self.library_status.clone());
        Ok(count)
    }

    pub fn delete_snippet_named(&mut self, name: &str) -> bool {
        match library::delete_snippet(name) {
            Ok(()) => {
                self.library_status = format!("Deleted snippet \"{}\".", name);
                self.notify(self.library_status.clone());
                true
            }
            Err(err) => {
                self.library_status = format!("Snippet delete failed: {}", err);
                self.notify(self.library_status.clone());
                false
            }
        }
    }

    /// Save the current document as a named custom template in the local library.
    pub fn save_current_as_template(&mut self) -> Result<String, String> {
        let name = self.template_name_buffer.clone();
        let doc = self.build_save_document(None);
        if let Err(err) = doc.validate_for_save() {
            self.library_status = format!("Template save failed: {}", err);
            self.notify(self.library_status.clone());
            return Err(err);
        }
        match library::save_template(&name, &doc) {
            Ok(actual) => {
                self.library_status = format!("Saved template \"{}\".", actual);
                self.notify(self.library_status.clone());
                self.template_name_buffer.clear();
                Ok(actual)
            }
            Err(err) => {
                self.library_status = format!("Template save failed: {}", err);
                self.notify(self.library_status.clone());
                Err(err)
            }
        }
    }

    /// Open a saved custom template as a new document tab.
    pub fn open_custom_template(&mut self, name: &str) -> Result<(), String> {
        match library::load_template(name) {
            Ok(mut doc) => {
                doc.title = name.to_string();
                self.new_document_tab(doc, format!("New Document from Template: {}", name));
                self.library_status = format!("Opened custom template \"{}\".", name);
                self.notify(self.library_status.clone());
                Ok(())
            }
            Err(err) => {
                self.library_status = format!("Template load failed: {}", err);
                self.notify(self.library_status.clone());
                Err(err)
            }
        }
    }

    /// Open an embedded Rush ID template as a new document tab.
    pub fn open_builtin_rush_id_template(
        &mut self,
        template: &crate::builtin_templates::BuiltinTemplate,
    ) -> Result<(), String> {
        let cache_root = crate::project_file::embedded_assets_root();
        match crate::builtin_templates::load_rush_id_template(template, &cache_root) {
            Ok(doc) => {
                self.new_document_tab(
                    doc,
                    format!("New Document from Built-in Template: {}", template.name),
                );
                self.notify(format!("Opened built-in template \"{}\".", template.name));
                Ok(())
            }
            Err(err) => {
                self.notify(format!("Built-in template load failed: {}", err));
                Err(err)
            }
        }
    }

    pub fn delete_template_named(&mut self, name: &str) -> bool {
        match library::delete_template(name) {
            Ok(()) => {
                self.library_status = format!("Deleted template \"{}\".", name);
                self.notify(self.library_status.clone());
                true
            }
            Err(err) => {
                self.library_status = format!("Template delete failed: {}", err);
                self.notify(self.library_status.clone());
                false
            }
        }
    }

    // =========================================================================
    // v1.6: Text edit snapshots (keep inline runs aligned after arbitrary edits)
    // =========================================================================

    /// Capture the text of every text frame (pages + master) before an operation that may edit
    /// text through paths that do not update inline runs themselves (Find/Replace, spellcheck,
    /// inspector content edits). Returns `(page_index, is_master, element_id, text)`.
    fn text_frames_snapshot(&self) -> Vec<(usize, bool, ElementId, String)> {
        let mut out = Vec::new();
        for (page_index, page) in self.doc.pages.iter().enumerate() {
            for (&id, elem) in &page.elements {
                if let ElementPayload::TextFrame { text, .. } = &elem.payload {
                    out.push((page_index, false, id, text.clone()));
                }
            }
        }
        for (&id, elem) in &self.doc.master_page.elements {
            if let ElementPayload::TextFrame { text, .. } = &elem.payload {
                out.push((0, true, id, text.clone()));
            }
        }
        out
    }

    /// After text mutated, diff each changed frame and shift/replace its inline character runs.
    /// Inline-run frames keep their styling attached to the same characters across edits.
    fn adjust_text_runs_from_snapshot(&mut self, snapshot: &[(usize, bool, ElementId, String)]) {
        for (page_index, is_master, id, old_text) in snapshot {
            let new_text = {
                let page = if *is_master {
                    &self.doc.master_page
                } else {
                    match self.doc.pages.get(*page_index) {
                        Some(p) => p,
                        None => continue,
                    }
                };
                match page.elements.get(id).map(|e| &e.payload) {
                    Some(ElementPayload::TextFrame { text, .. }) => text.clone(),
                    _ => continue,
                }
            };
            if new_text == *old_text {
                continue;
            }
            let page = if *is_master {
                &mut self.doc.master_page
            } else {
                match self.doc.pages.get_mut(*page_index) {
                    Some(p) => p,
                    None => continue,
                }
            };
            if let Some(elem) = page.elements.get_mut(id) {
                if let ElementPayload::TextFrame { text, runs, .. } = &mut elem.payload {
                    if !runs.is_empty() {
                        adjust_text_runs_for_edit(runs, old_text, text);
                    }
                }
            }
        }
    }

    // =========================================================================
    // v1.6: Spellcheck (offline Windows Spell Checking API via spellcheck module)
    // =========================================================================

    pub fn spellcheck_available(&self) -> bool {
        spellcheck::available()
    }

    /// Scan the whole document for misspellings. Keeps the dialog open and resets to issue 0.
    pub fn spellcheck_scan(&mut self) -> usize {
        if !spellcheck::available() {
            self.spell_issues.clear();
            self.spell_index = 0;
            self.spell_suggestion_idx = 0;
            self.spell_status = "Windows Spell Checking is unavailable on this system.".to_string();
            return 0;
        }
        self.spell_issues = spellcheck::check_document(&self.doc, &self.spell_ignored);
        self.spell_index = 0;
        self.spell_suggestion_idx = 0;
        let n = self.spell_issues.len();
        self.spell_status = if n == 0 {
            "No spelling issues found.".to_string()
        } else {
            format!("{} issue(s) found.", n)
        };
        n
    }

    /// Select/jump to the issue at `idx` (and its page/table cell). Returns false if stale.
    pub fn spellcheck_jump_to(&mut self, idx: usize) -> bool {
        let Some(issue) = self.spell_issues.get(idx).cloned() else {
            return false;
        };
        if !issue.is_master {
            if issue.page_index >= self.doc.pages.len() {
                return false;
            }
            self.doc.active_page_idx = issue.page_index;
        } else if issue.page_index < self.doc.pages.len() {
            self.doc.active_page_idx = issue.page_index;
        }
        self.doc.editing_master_page = issue.is_master;
        self.selected_page_indices.clear();
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.clear_transient_modes();
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.just_started_text_edit = false;
        self.just_started_table_edit = false;
        self.select_single(Some(issue.element_id));
        self.table_cell_selection = match issue.target {
            spellcheck::SpellTarget::TableCell { row, col } => Some(TableCellSelection {
                table_id: issue.element_id,
                anchor_row: row,
                anchor_col: col,
                focus_row: row,
                focus_col: col,
            }),
            spellcheck::SpellTarget::TextFrame => None,
        };
        self.spell_index = idx;
        self.spell_suggestion_idx = 0;
        let where_tag = if issue.is_master {
            "Master".to_string()
        } else {
            format!("Page {}", issue.page_index + 1)
        };
        self.spell_status = format!(
            "Issue {} of {} · {} · \"{}\"",
            idx + 1,
            self.spell_issues.len(),
            where_tag,
            issue.word
        );
        true
    }

    fn spell_target_to_find(target: &spellcheck::SpellTarget) -> find_replace::FindTarget {
        match target {
            spellcheck::SpellTarget::TextFrame => find_replace::FindTarget::TextFrame,
            spellcheck::SpellTarget::TableCell { row, col } => {
                find_replace::FindTarget::TableCell {
                    row: *row,
                    col: *col,
                }
            }
        }
    }

    /// Replace the current issue with `suggestion` (one undo step). Returns false on a stale issue.
    pub fn spellcheck_replace_current(&mut self, suggestion: &str) -> bool {
        if suggestion.is_empty() {
            return false;
        }
        let Some(issue) = self.spell_issues.get(self.spell_index).cloned() else {
            return false;
        };
        let options = find_replace::FindOptions {
            case_sensitive: true,
            whole_word: true,
            current_page_only: false,
            include_master: true,
        };
        let hit = find_replace::FindHit {
            page_index: issue.page_index,
            is_master: issue.is_master,
            element_id: issue.element_id,
            target: Self::spell_target_to_find(&issue.target),
            start: issue.start,
            end: issue.end,
            preview: issue.context.clone(),
        };
        let before = self.text_frames_snapshot();
        let mut probe = self.doc.clone();
        if !find_replace::replace_hit_in_document(
            &mut probe,
            &hit,
            &issue.word,
            suggestion,
            &options,
        ) {
            self.spell_status = "Issue is stale; rescanning.".to_string();
            self.spellcheck_scan();
            return false;
        }
        self.snapshot_for_undo();
        let replaced = find_replace::replace_hit_in_document(
            &mut self.doc,
            &hit,
            &issue.word,
            suggestion,
            &options,
        );
        if !replaced {
            return false;
        }
        self.adjust_text_runs_from_snapshot(&before);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.spellcheck_scan();
        if !self.spell_issues.is_empty() {
            let next = self.spell_index.min(self.spell_issues.len() - 1);
            self.spellcheck_jump_to(next);
        }
        self.notify(format!("Changed \"{}\" to \"{}\"", issue.word, suggestion));
        true
    }

    /// Replace every occurrence of the current issue's word **that the spellchecker flagged**
    /// with `suggestion`. Unlike Find & Replace this deliberately does not touch protected spans
    /// (URLs, paths, e-mails, `{#tokens}`) because those were skipped by the scanner.
    pub fn spellcheck_change_all(&mut self, suggestion: &str) -> usize {
        if suggestion.is_empty() {
            return 0;
        }
        let Some(issue) = self.spell_issues.get(self.spell_index).cloned() else {
            return 0;
        };
        let target_word = issue.word.to_lowercase();
        let options = find_replace::FindOptions {
            case_sensitive: false,
            whole_word: true,
            current_page_only: false,
            include_master: true,
        };
        let mut hits: Vec<spellcheck::SpellIssue> = self
            .spell_issues
            .iter()
            .filter(|i| i.word.to_lowercase() == target_word)
            .cloned()
            .collect();
        if hits.is_empty() {
            self.spell_status = "No matching occurrences remain; rescanning.".to_string();
            self.spellcheck_scan();
            return 0;
        }
        // Replace from the end so earlier offsets in the same text field stay valid.
        hits.sort_by(|a, b| {
            (a.is_master, a.page_index, a.element_id, a.start)
                .cmp(&(b.is_master, b.page_index, b.element_id, b.start))
                .reverse()
        });
        let before = self.text_frames_snapshot();
        self.snapshot_for_undo();
        let mut count = 0usize;
        for hit_issue in &hits {
            let hit = find_replace::FindHit {
                page_index: hit_issue.page_index,
                is_master: hit_issue.is_master,
                element_id: hit_issue.element_id,
                target: Self::spell_target_to_find(&hit_issue.target),
                start: hit_issue.start,
                end: hit_issue.end,
                preview: hit_issue.context.clone(),
            };
            if find_replace::replace_hit_in_document(
                &mut self.doc,
                &hit,
                &hit_issue.word,
                suggestion,
                &options,
            ) {
                count += 1;
            }
        }
        if count == 0 {
            self.spell_status = "No matching occurrences remain; rescanning.".to_string();
            self.spellcheck_scan();
            return 0;
        }
        self.adjust_text_runs_from_snapshot(&before);
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.spellcheck_scan();
        if !self.spell_issues.is_empty() {
            let next = self.spell_index.min(self.spell_issues.len() - 1);
            self.spellcheck_jump_to(next);
        }
        self.notify(format!(
            "Changed {} occurrence(s) of \"{}\" to \"{}\"",
            count, issue.word, suggestion
        ));
        count
    }

    /// Skip only this occurrence for the current dialog session (without adding a global ignore).
    pub fn spellcheck_ignore_current(&mut self) -> bool {
        if self.spell_index >= self.spell_issues.len() {
            return false;
        }
        self.spell_issues.remove(self.spell_index);
        self.spell_suggestion_idx = 0;
        if self.spell_issues.is_empty() {
            self.spell_index = 0;
            self.spell_status = "No spelling issues found.".to_string();
            return true;
        }
        let next = self.spell_index.min(self.spell_issues.len() - 1);
        self.spellcheck_jump_to(next);
        true
    }

    /// Add the current word to the session ignore list and rescan.
    pub fn spellcheck_ignore_all(&mut self) -> bool {
        let Some(issue) = self.spell_issues.get(self.spell_index).cloned() else {
            return false;
        };
        self.spell_ignored.insert(issue.word.to_lowercase());
        self.spellcheck_scan();
        if !self.spell_issues.is_empty() {
            let next = self.spell_index.min(self.spell_issues.len() - 1);
            self.spellcheck_jump_to(next);
        }
        true
    }

    /// Open the spellcheck dialog and run a fresh scan.
    pub fn spellcheck_open(&mut self) {
        self.show_spellcheck_dialog = true;
        self.spell_status.clear();
        let _ = self.spellcheck_scan();
        if !self.spell_issues.is_empty() {
            self.spellcheck_jump_to(0);
        }
    }

    // =========================================================================
    // v1.6: Table upgrades — clipboard paste, auto-fit, merge/split, multi-cell formatting
    // =========================================================================

    fn selected_table_id(&self) -> Option<ElementId> {
        let page = self.current_page_map()?;
        let is_table = |id: &ElementId| {
            page.get(id)
                .map(|e| matches!(e.payload, ElementPayload::Table { .. }))
                .unwrap_or(false)
        };
        if let Some(id) = self.selected_id {
            if is_table(&id) {
                return Some(id);
            }
        }
        self.selected_ids.iter().copied().find(|id| is_table(id))
    }

    /// Inspector availability for the one-time pagination command: `(needs_split, rows)` for the
    /// primary selected table on a regular page. `None` on the master page or when the selection
    /// is not a table. "Needs split" uses the same page band and height math as
    /// [`split_table_across_pages`].
    pub(crate) fn selected_table_split_availability(&self) -> Option<(bool, usize)> {
        if self.doc.editing_master_page {
            return None;
        }
        let id = self.selected_id?;
        let page = self.current_page_map()?;
        let element = page.get(&id)?;
        let ElementPayload::Table { rows, .. } = &element.payload else {
            return None;
        };
        let dims = self.doc.format.dimensions_pt();
        let (remaining, _full) = table_ops::table_vertical_capacities(
            dims.y,
            self.doc.margins.top,
            self.doc.margins.bottom,
            element.y,
        );
        let row_heights = table_ops::effective_table_row_heights(element);
        let total = table_ops::table_rows_total_height(&row_heights, *rows);
        let needed = table_ops::table_split_needed(total, remaining);
        Some((needed, *rows))
    }

    /// Normalized cell selection on the selected table, clamped to its current dimensions.
    fn selected_table_cell_range(
        &self,
        table_id: ElementId,
        rows: usize,
        cols: usize,
    ) -> Option<(usize, usize, usize, usize)> {
        let sel = self.table_cell_selection?;
        if sel.table_id != table_id || rows == 0 || cols == 0 {
            return None;
        }
        let (mut r0, mut c0, mut r1, mut c1) = sel.normalized();
        r0 = r0.min(rows - 1);
        r1 = r1.min(rows - 1);
        c0 = c0.min(cols - 1);
        c1 = c1.min(cols - 1);
        Some((r0.min(r1), c0.min(c1), r0.max(r1), c0.max(c1)))
    }

    /// Copy a missing cell into the range? Not needed — helper for reading the table backing data.
    fn table_clipboard_measure(text: &str) -> f32 {
        // Table text is rendered at 11 pt proportional; this matches the preflight approximation
        // (0.55 em/char) used elsewhere. Auto-fit is an estimate and remains editable by hand.
        text.chars().count() as f32 * 11.0_f32 * 0.55_f32
    }

    /// Read clipboard text and paste a TSV/CSV grid into the selected table starting at the active
    /// cell selection (or top-left). Grows rows/columns, clears overlapped merges/formats and keeps
    /// the frame size. Returns true when the table changed.
    pub fn paste_clipboard_into_selected_table(&mut self) -> bool {
        let Some(table_id) = self.selected_table_id() else {
            self.notify("Select a table before pasting cell data");
            return false;
        };
        let Some(raw) = read_windows_clipboard_text() else {
            self.notify("Clipboard has no text table (copy cells from Word/Excel/Sheets first)");
            return false;
        };
        let pasted = match table_ops::parse_table_text(&raw) {
            Ok(rows) => rows,
            Err(err) => {
                self.notify(format!("Clipboard table error: {}", err));
                return false;
            }
        };
        let info = {
            let page = self.current_page_map();
            let Some(elem) = page.and_then(|p| p.get(&table_id)) else {
                self.notify("Table is no longer available");
                return false;
            };
            let ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                row_heights,
                merged_cells,
                cell_formats,
                ..
            } = &elem.payload
            else {
                return false;
            };
            (
                *rows,
                *cols,
                cells.clone(),
                col_widths.clone(),
                row_heights.clone(),
                elem.width,
                elem.height,
                merged_cells.clone(),
                cell_formats.clone(),
            )
        };
        let (rows, cols, cells, col_widths, row_heights, frame_w, frame_h, merges, formats) = info;
        let start = self
            .selected_table_cell_range(table_id, rows, cols)
            .map(|(r0, c0, _, _)| (r0, c0))
            .or_else(|| {
                self.editing_table_cell
                    .and_then(|(tid, r, c)| (tid == table_id).then_some((r, c)))
            })
            .unwrap_or((0, 0));
        let (start_row, start_col) = start;
        let result = match table_ops::paste_grid_into_table(
            rows,
            cols,
            &cells,
            &col_widths,
            &row_heights,
            start_row,
            start_col,
            &pasted,
            frame_w,
            frame_h,
        ) {
            Ok(result) => result,
            Err(err) => {
                self.notify(format!("Paste error: {}", err));
                return false;
            }
        };
        let end_row = (start_row + result.pasted_rows.saturating_sub(1)).min(result.rows - 1);
        let end_col = (start_col + result.pasted_cols.saturating_sub(1)).min(result.cols - 1);
        // Remove merges that overlap the overwritten rectangle; normalize against the new grid.
        let mut new_merges: Vec<table_ops::MergedCell> = merges
            .into_iter()
            .filter(|m| {
                let m_end_row = m.row.saturating_add(m.row_span);
                let m_end_col = m.col.saturating_add(m.col_span);
                !(m.row <= end_row
                    && m_end_row > start_row
                    && m.col <= end_col
                    && m_end_col > start_col)
            })
            .collect();
        new_merges = table_ops::normalize_merges(result.rows, result.cols, &new_merges);
        let mut new_formats = formats;
        let _ = table_ops::clear_format_range(
            &mut new_formats,
            result.rows,
            result.cols,
            start_row,
            start_col,
            end_row,
            end_col,
        );
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&table_id) else {
            return false;
        };
        if let ElementPayload::Table {
            rows,
            cols,
            cells,
            col_widths,
            row_heights,
            merged_cells,
            cell_formats,
            ..
        } = &mut elem.payload
        {
            *rows = result.rows;
            *cols = result.cols;
            *cells = result.cells;
            *col_widths = result.col_widths;
            *row_heights = result.row_heights;
            *merged_cells = new_merges;
            *cell_formats = new_formats;
        }
        crate::table_ops::refresh_auto_fit_row_heights(elem);
        self.table_cell_selection = None;
        self.table_selection_dragging = false;
        self.editing_table_cell = None;
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Pasted {}×{} cells into table at row {}, column {} ({}×{} now)",
            result.pasted_rows,
            result.pasted_cols,
            start_row + 1,
            start_col + 1,
            result.rows,
            result.cols
        ));
        true
    }

    /// Auto-fit the selected table's column widths to its unwrapped text and shrink the frame
    /// width to the sum. The measurement is the same 0.55 em/char estimate used by preflight.
    pub fn auto_fit_selected_table_columns(&mut self) -> bool {
        let Some(table_id) = self.selected_table_id() else {
            self.notify("Select a table to auto-fit columns");
            return false;
        };
        let info = {
            let page = self.current_page_map();
            let Some(elem) = page.and_then(|p| p.get(&table_id)) else {
                return false;
            };
            let ElementPayload::Table {
                rows,
                cols,
                cells,
                cell_padding_pt,
                ..
            } = &elem.payload
            else {
                return false;
            };
            (*rows, *cols, cells.clone(), *cell_padding_pt)
        };
        let (rows, cols, cells, padding) = info;
        let widths = table_ops::auto_fit_columns(
            &cells,
            rows,
            cols,
            padding,
            18.0_f32,
            2000.0_f32,
            &Self::table_clipboard_measure,
        );
        let total: f32 = widths.iter().sum();
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        if let Some(elem) = page.elements.get_mut(&table_id) {
            elem.width = total.max(1.0_f32);
            if let ElementPayload::Table { col_widths, .. } = &mut elem.payload {
                *col_widths = widths;
            }
            crate::table_ops::refresh_auto_fit_row_heights(elem);
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Auto-fit {} column(s) to {:.1} pt ({:.2} in)",
            cols,
            total.max(1.0_f32),
            total.max(1.0_f32) / POINTS_PER_INCH
        ));
        true
    }

    /// Auto-fit the selected table's row heights to its wrapped text (11 pt, 1.25 line height) and
    /// shrink the frame height to the sum.
    pub fn auto_fit_selected_table_rows(&mut self) -> bool {
        let Some(table_id) = self.selected_table_id() else {
            self.notify("Select a table to auto-fit rows");
            return false;
        };
        let info = {
            let page = self.current_page_map();
            let Some(elem) = page.and_then(|p| p.get(&table_id)) else {
                return false;
            };
            let ElementPayload::Table {
                rows,
                cols,
                cells,
                col_widths,
                cell_padding_pt,
                auto_row_heights,
                ..
            } = &elem.payload
            else {
                return false;
            };
            (
                *rows,
                *cols,
                cells.clone(),
                col_widths.clone(),
                elem.width,
                *cell_padding_pt,
                *auto_row_heights,
            )
        };
        let (rows, cols, cells, widths, frame_w, padding, auto_mode) = info;
        let widths = if widths.len() == cols && cols > 0 {
            widths
        } else {
            vec![(frame_w / cols.max(1) as f32).max(4.0); cols]
        };
        // In auto mode the command is the same content-driven recalculation (including merged
        // cells) the mode applies automatically; legacy tables keep the historical measurement.
        let legacy_heights = if auto_mode {
            Vec::new()
        } else {
            table_ops::auto_fit_rows(
                &cells,
                rows,
                cols,
                &widths,
                padding,
                table_ops::AUTO_FIT_TABLE_LINE_HEIGHT_PT,
                table_ops::AUTO_FIT_TABLE_MIN_ROW_HEIGHT_PT,
                table_ops::AUTO_FIT_TABLE_MAX_ROW_HEIGHT_PT,
                &Self::table_clipboard_measure,
            )
        };
        let mut total: f32 = legacy_heights.iter().sum();
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        if let Some(elem) = page.elements.get_mut(&table_id) {
            if auto_mode {
                crate::table_ops::refresh_auto_fit_row_heights(elem);
                total = elem.height;
            } else {
                elem.height = total.max(1.0_f32);
                if let ElementPayload::Table { row_heights, .. } = &mut elem.payload {
                    *row_heights = legacy_heights;
                }
            }
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Auto-fit {} row(s) to {:.1} pt ({:.2} in)",
            rows,
            total.max(1.0_f32),
            total.max(1.0_f32) / POINTS_PER_INCH
        ));
        true
    }

    /// One-time, user-triggered pagination of the selected table: split it into ordinary Table
    /// fragments on following pages, repeating the table's persisted `header_rows` top rows as
    /// headers on each continuation. The header count is stored in the Table payload, so a later
    /// split of a continuation repeats the same header rows without asking again.
    ///
    /// The split uses the current page's real format/margins and the table's current position:
    /// the first fragment stays at the table's y when the header rows plus the first body row fit
    /// in the remaining space, otherwise the table starts on a new page. Continuations are placed
    /// at the top content margin with the original x/width. New pages are inserted after the
    /// source page; following pages are shifted and other objects are never reflowed. One undo
    /// snapshot covers the whole split.
    pub fn split_selected_table_across_pages(&mut self) -> bool {
        let Some(table_id) = self.selected_table_id() else {
            self.notify("Select a table to split across pages");
            return false;
        };
        if self.doc.editing_master_page {
            self.notify("Table pagination is not available on the master page");
            return false;
        }
        let page_idx = self.doc.active_page_idx;
        let Some((needs_split, rows)) = self.selected_table_split_availability() else {
            return false;
        };
        if rows < 2 {
            self.notify("A table needs at least two rows to split across pages");
            return false;
        }
        if !needs_split {
            self.notify("The table already fits in the remaining space on this page");
            return false;
        }
        let requested_header_rows = self
            .current_page_map()
            .and_then(|page| page.get(&table_id))
            .and_then(|element| match &element.payload {
                ElementPayload::Table { header_rows, .. } => Some(*header_rows),
                _ => None,
            })
            .unwrap_or(0)
            .min(rows);
        self.snapshot_for_undo();
        let Some(outcome) = split_table_across_pages(&mut self.doc, page_idx, table_id) else {
            // Nothing changed (for example, a repeated header row plus one body row is taller
            // than the page body); drop the just-pushed no-op snapshot.
            self.undo_stack.pop();
            self.notify(
                "The table could not be split across pages (a header row plus one body row may be taller than the page body)",
            );
            return false;
        };

        if outcome.started_on_new_page {
            self.doc.active_page_idx = (page_idx + 1).min(self.doc.pages.len().saturating_sub(1));
        }
        self.selected_page_indices.clear();
        self.selected_page_indices.insert(self.doc.active_page_idx);
        self.page_selection_anchor = Some(self.doc.active_page_idx);
        self.scroll_to_page_idx = Some(self.doc.active_page_idx);
        // The first fragment keeps the original element id, so reselecting it keeps the user's
        // selection on the table they split. Cell-range/editor state refers to the old table shape
        // and is cleared rather than left stale.
        self.select_single(Some(table_id));
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.table_cell_selection = None;
        self.table_selection_dragging = false;
        self.print_preview_tex = None;
        self.print_preview_sheet_idx = 0;
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;

        let effective_header =
            table_ops::table_split_effective_header_rows(rows, requested_header_rows);
        let first_page = if outcome.started_on_new_page {
            page_idx + 2
        } else {
            page_idx + 1
        };
        let last_page = first_page + outcome.fragment_count.saturating_sub(1);
        let mut message = if outcome.fragment_count > 1 {
            let header_note = if effective_header > 0 {
                format!(", repeating {} header row(s)", effective_header)
            } else {
                String::new()
            };
            format!(
                "Split table into {} fragments across pages {}–{}{}",
                outcome.fragment_count, first_page, last_page, header_note
            )
        } else {
            let page_body_overflow = outcome.warnings.iter().any(|warning| {
                matches!(
                    warning,
                    table_ops::TableSplitWarning::RowExceedsCapacity { .. }
                )
            });
            if page_body_overflow {
                format!("Table moved to page {first_page}, but it still overflows the page body")
            } else {
                format!("Table moved to page {first_page} (it fits on one page)")
            }
        };
        if outcome.warnings.iter().any(|warning| {
            matches!(
                warning,
                table_ops::TableSplitWarning::RowExceedsCapacity { .. }
            )
        }) {
            message.push_str("; some rows are taller than the page body and may overflow");
        }
        if outcome.warnings.iter().any(|warning| {
            matches!(
                warning,
                table_ops::TableSplitWarning::VerticalMergeCut { .. }
            )
        }) {
            message.push_str("; a tall merged cell group was split");
        }
        if outcome.warnings.iter().any(|warning| {
            matches!(
                warning,
                table_ops::TableSplitWarning::HeaderCountClamped { .. }
            )
        }) {
            message.push_str("; header rows were reset because every row was marked as a header");
        }
        self.notify(message);
        true
    }

    /// Document-wide Auto-Paginate Tables action: scans every normal page and splits each table
    /// that overflows its page, using that table's persisted `header_rows` for continuation
    /// headers. Master-page tables and tables that fit are left untouched. Continuation fragments
    /// that still overflow are attempted, with each element attempted at most once so unsplittable
    /// rows cannot loop forever. The whole run is one undo snapshot, kept only when something
    /// actually changed; page/ID caps skip the affected table and are reported. Later edits do not
    /// reflow automatically (residual, same as the per-table command).
    pub fn auto_paginate_tables(&mut self) -> bool {
        if self.doc.editing_master_page {
            self.notify("Auto-Paginate Tables is not available while editing the master page");
            return false;
        }
        // Keep the pre-operation document locally so a no-op run never touches the Undo stack
        // (and cannot evict the oldest snapshot from a full history).
        let before = self.doc.clone();
        let report = auto_paginate_tables_in_document(&mut self.doc);
        if !report.changed() {
            self.notify(auto_paginate_tables_summary(&report));
            return false;
        }
        self.text_edit_undo_pending = None;
        self.push_undo_snapshot(before);

        if let Some(table_id) = report.first_changed_table {
            if let Some(page_idx) = self
                .doc
                .pages
                .iter()
                .position(|page| page.elements.contains_key(&table_id))
            {
                self.doc.active_page_idx = page_idx;
            }
            self.selected_page_indices.clear();
            self.selected_page_indices.insert(self.doc.active_page_idx);
            self.page_selection_anchor = Some(self.doc.active_page_idx);
            self.scroll_to_page_idx = Some(self.doc.active_page_idx);
            // The first fragment keeps the original id, so this selects the first changed table.
            self.select_single(Some(table_id));
        }
        self.editing_text_id = None;
        self.editing_table_cell = None;
        self.table_cell_selection = None;
        self.table_selection_dragging = false;
        self.print_preview_tex = None;
        self.print_preview_sheet_idx = 0;
        self.clear_transient_modes();
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(auto_paginate_tables_summary(&report));
        true
    }

    /// Merge the current multi-cell selection into one cell (top-left content wins).
    pub fn merge_selected_table_cells(&mut self) -> bool {
        let Some(table_id) = self.selected_table_id() else {
            self.notify("Select a table first");
            return false;
        };
        let Some((rows, cols)) = self.current_page_map().and_then(|p| {
            p.get(&table_id).and_then(|e| match &e.payload {
                ElementPayload::Table { rows, cols, .. } => Some((*rows, *cols)),
                _ => None,
            })
        }) else {
            return false;
        };
        let Some((r0, c0, r1, c1)) = self.selected_table_cell_range(table_id, rows, cols) else {
            self.notify("Shift+drag across cells first to choose a merge range");
            return false;
        };
        if r0 == r1 && c0 == c1 {
            self.notify("Select two or more cells to merge");
            return false;
        }
        let info = {
            let page = self.current_page_map();
            let Some(elem) = page.and_then(|p| p.get(&table_id)) else {
                return false;
            };
            let ElementPayload::Table {
                cells,
                merged_cells,
                cell_formats,
                ..
            } = &elem.payload
            else {
                return false;
            };
            (cells.clone(), merged_cells.clone(), cell_formats.clone())
        };
        let (cells, merges, mut formats) = info;
        let (new_cells, new_merges) =
            table_ops::merge_range_cells(rows, cols, &cells, &merges, r0, c0, r1, c1);
        let covered: Vec<(usize, usize)> = (r0..=r1)
            .flat_map(|r| (c0..=c1).map(move |c| (r, c)))
            .filter(|(r, c)| !(*r == r0 && *c == c0))
            .collect();
        let _ = table_ops::clear_formats_for_cells(&mut formats, &covered);
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        if let Some(elem) = page.elements.get_mut(&table_id) {
            if let ElementPayload::Table {
                cells,
                merged_cells,
                cell_formats,
                ..
            } = &mut elem.payload
            {
                *cells = new_cells;
                *merged_cells = new_merges;
                *cell_formats = formats;
            }
        }
        if let Some(elem) = page.elements.get_mut(&table_id) {
            crate::table_ops::refresh_auto_fit_row_heights(elem);
        }
        self.table_cell_selection = Some(TableCellSelection {
            table_id,
            anchor_row: r0,
            anchor_col: c0,
            focus_row: r1,
            focus_col: c1,
        });
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify(format!(
            "Merged cells rows {}–{}, columns {}–{}",
            r0 + 1,
            r1 + 1,
            c0 + 1,
            c1 + 1
        ));
        true
    }

    /// Split the merged cell under the current selection (or the edited cell).
    pub fn split_selected_table_cell(&mut self) -> bool {
        let Some(table_id) = self.selected_table_id() else {
            self.notify("Select a table first");
            return false;
        };
        let (rows, cols) = self
            .current_page_map()
            .and_then(|p| {
                p.get(&table_id).and_then(|e| match &e.payload {
                    ElementPayload::Table { rows, cols, .. } => Some((*rows, *cols)),
                    _ => None,
                })
            })
            .unwrap_or((0, 0));
        if rows == 0 || cols == 0 {
            return false;
        }
        let (r, c) = self
            .selected_table_cell_range(table_id, rows, cols)
            .map(|(r0, c0, _, _)| (r0, c0))
            .or_else(|| {
                self.editing_table_cell
                    .and_then(|(tid, r, c)| (tid == table_id).then_some((r, c)))
            })
            .unwrap_or((0, 0));
        let merges = self
            .current_page_map()
            .and_then(|p| p.get(&table_id))
            .and_then(|e| match &e.payload {
                ElementPayload::Table { merged_cells, .. } => Some(merged_cells.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let (new_merges, removed) = table_ops::split_cell(rows, cols, &merges, r, c);
        if !removed {
            self.notify("The selected cell is not merged");
            return false;
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        if let Some(elem) = page.elements.get_mut(&table_id) {
            if let ElementPayload::Table { merged_cells, .. } = &mut elem.payload {
                *merged_cells = new_merges;
            }
            crate::table_ops::refresh_auto_fit_row_heights(elem);
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify("Split cell");
        true
    }

    fn table_selection_active(&self) -> Option<(ElementId, usize, usize, usize, usize)> {
        let table_id = self.selected_table_id()?;
        let page = self.current_page_map()?;
        let ElementPayload::Table { rows, cols, .. } = &page.get(&table_id)?.payload else {
            return None;
        };
        let (r0, c0, r1, c1) = self.selected_table_cell_range(table_id, *rows, *cols)?;
        Some((table_id, r0, c0, r1, c1))
    }

    /// Visible cells (including merged spans) intersecting a selection rectangle. Formatting is
    /// applied to these top-left origins only, never to cells covered by a merge (which the model
    /// rejects on save).
    fn table_selection_visible_cells(
        &self,
        table_id: ElementId,
        r0: usize,
        c0: usize,
        r1: usize,
        c1: usize,
    ) -> Option<(usize, usize, Vec<table_ops::CellRect>)> {
        let page = self.current_page_map()?;
        let ElementPayload::Table {
            rows,
            cols,
            merged_cells,
            ..
        } = &page.get(&table_id)?.payload
        else {
            return None;
        };
        let cells = table_ops::visible_cells(*rows, *cols, merged_cells)
            .into_iter()
            .filter(|cell| {
                cell.row <= r1
                    && cell.row.saturating_add(cell.row_span) > r0
                    && cell.col <= c1
                    && cell.col.saturating_add(cell.col_span) > c0
            })
            .collect();
        Some((*rows, *cols, cells))
    }

    fn table_selection_format(
        &self,
    ) -> Option<(
        ElementId,
        usize,
        usize,
        usize,
        usize,
        table_ops::TableCellFormat,
    )> {
        let (table_id, r0, c0, r1, c1) = self.table_selection_active()?;
        let formats = self
            .current_page_map()
            .and_then(|p| p.get(&table_id))
            .and_then(|e| match &e.payload {
                ElementPayload::Table { cell_formats, .. } => Some(cell_formats.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let format = table_ops::format_at(&formats, r0, c0);
        Some((table_id, r0, c0, r1, c1, format))
    }

    fn apply_table_selection_format(
        &mut self,
        format: table_ops::TableCellFormat,
        message: &str,
    ) -> bool {
        let Some((table_id, r0, c0, r1, c1)) = self.table_selection_active() else {
            self.notify("Select table cells (Shift+drag) to format them");
            return false;
        };
        let Some((rows, cols, visible)) =
            self.table_selection_visible_cells(table_id, r0, c0, r1, c1)
        else {
            return false;
        };
        let mut formats = self
            .current_page_map()
            .and_then(|p| p.get(&table_id))
            .and_then(|e| match &e.payload {
                ElementPayload::Table { cell_formats, .. } => Some(cell_formats.clone()),
                _ => None,
            })
            .unwrap_or_default();
        for cell in &visible {
            let _ = table_ops::apply_format_to_range(
                &mut formats,
                rows,
                cols,
                cell.row,
                cell.col,
                cell.row,
                cell.col,
                format.clone(),
            );
            if cell.row_span > 1 || cell.col_span > 1 {
                let covered: Vec<(usize, usize)> = (cell.row..cell.row + cell.row_span)
                    .flat_map(|r| (cell.col..cell.col + cell.col_span).map(move |c| (r, c)))
                    .filter(|(r, c)| !(*r == cell.row && *c == cell.col))
                    .collect();
                let _ = table_ops::clear_formats_for_cells(&mut formats, &covered);
            }
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        let Some(elem) = page.elements.get_mut(&table_id) else {
            return false;
        };
        if let ElementPayload::Table { cell_formats, .. } = &mut elem.payload {
            *cell_formats = formats;
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        let rows_label = if r1 > r0 {
            format!("{}–{}", r0 + 1, r1 + 1)
        } else {
            (r0 + 1).to_string()
        };
        let cols_label = if c1 > c0 {
            format!("{}–{}", c0 + 1, c1 + 1)
        } else {
            (c0 + 1).to_string()
        };
        self.notify(format!(
            "{} — rows {}, cols {} ({} cell(s))",
            message,
            rows_label,
            cols_label,
            (r1 - r0 + 1) * (c1 - c0 + 1)
        ));
        true
    }

    pub fn toggle_table_selection_bold(&mut self) -> bool {
        let Some((_, _, _, _, _, mut fmt)) = self.table_selection_format() else {
            self.notify("Select table cells (Shift+drag) to format them");
            return false;
        };
        fmt.bold = !fmt.bold;
        let msg = if fmt.bold { "Bold" } else { "Bold off" };
        self.apply_table_selection_format(fmt, msg)
    }

    pub fn toggle_table_selection_italic(&mut self) -> bool {
        let Some((_, _, _, _, _, mut fmt)) = self.table_selection_format() else {
            self.notify("Select table cells (Shift+drag) to format them");
            return false;
        };
        fmt.italic = !fmt.italic;
        let msg = if fmt.italic { "Italic" } else { "Italic off" };
        self.apply_table_selection_format(fmt, msg)
    }

    pub fn toggle_table_selection_underline(&mut self) -> bool {
        let Some((_, _, _, _, _, mut fmt)) = self.table_selection_format() else {
            self.notify("Select table cells (Shift+drag) to format them");
            return false;
        };
        fmt.underline = !fmt.underline;
        let msg = if fmt.underline {
            "Underline"
        } else {
            "Underline off"
        };
        self.apply_table_selection_format(fmt, msg)
    }

    pub fn set_table_selection_text_color(&mut self, color: [u8; 4]) -> bool {
        let Some((_, _, _, _, _, mut fmt)) = self.table_selection_format() else {
            return false;
        };
        fmt.color = Some(color);
        self.apply_table_selection_format(fmt, "Text color")
    }

    pub fn set_table_selection_fill(&mut self, color: [u8; 4]) -> bool {
        let Some((_, _, _, _, _, mut fmt)) = self.table_selection_format() else {
            return false;
        };
        fmt.fill = Some(color);
        self.apply_table_selection_format(fmt, "Cell fill")
    }

    pub fn clear_table_selection_fill(&mut self) -> bool {
        let Some((_, _, _, _, _, mut fmt)) = self.table_selection_format() else {
            return false;
        };
        fmt.fill = None;
        self.apply_table_selection_format(fmt, "Fill cleared")
    }

    pub fn set_table_selection_align(&mut self, align: table_ops::TableCellAlign) -> bool {
        let Some((_, _, _, _, _, mut fmt)) = self.table_selection_format() else {
            return false;
        };
        fmt.align = Some(align);
        let msg = match align {
            table_ops::TableCellAlign::Left => "Align left",
            table_ops::TableCellAlign::Center => "Align center",
            table_ops::TableCellAlign::Right => "Align right",
        };
        self.apply_table_selection_format(fmt, msg)
    }

    pub fn clear_table_selection_formatting(&mut self) -> bool {
        let Some((table_id, r0, c0, r1, c1)) = self.table_selection_active() else {
            self.notify("Select table cells (Shift+drag) to clear formatting");
            return false;
        };
        let Some((rows, cols, visible)) =
            self.table_selection_visible_cells(table_id, r0, c0, r1, c1)
        else {
            return false;
        };
        let mut formats = self
            .current_page_map()
            .and_then(|p| p.get(&table_id))
            .and_then(|e| match &e.payload {
                ElementPayload::Table { cell_formats, .. } => Some(cell_formats.clone()),
                _ => None,
            })
            .unwrap_or_default();
        // Clear every visible selected cell, including cells covered by a merged span, so no
        // invalid covered-cell format can survive.
        for cell in &visible {
            let _ = table_ops::clear_format_range(
                &mut formats,
                rows,
                cols,
                cell.row,
                cell.col,
                cell.row + cell.row_span - 1,
                cell.col + cell.col_span - 1,
            );
        }
        self.snapshot_for_undo();
        let page = if self.doc.editing_master_page {
            &mut self.doc.master_page
        } else {
            &mut self.doc.pages[self.doc.active_page_idx]
        };
        if let Some(elem) = page.elements.get_mut(&table_id) {
            if let ElementPayload::Table { cell_formats, .. } = &mut elem.payload {
                *cell_formats = formats;
            }
        }
        self.invalidate_dirty_cache();
        self.preflight_dirty = true;
        self.notify("Cleared cell formatting");
        true
    }
}

/// Compute the destination rectangle, in printer DC device units, for actual-size output.
///
/// The sheet is centered on the physical page and is never scaled. `physical_offset_x/y`
/// describe the unprintable margins between the physical page origin and the DC origin
/// (the printable-area origin), so they are subtracted when converting physical-page
/// coordinates to DC coordinates.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn actual_size_print_destination(
    sheet_w: i32,
    sheet_h: i32,
    physical_w: i32,
    physical_h: i32,
    physical_offset_x: i32,
    physical_offset_y: i32,
) -> (i32, i32, i32, i32) {
    let sheet_w = sheet_w.max(1);
    let sheet_h = sheet_h.max(1);
    let page_x = if physical_w > 0 {
        (physical_w - sheet_w) / 2
    } else {
        0
    };
    let page_y = if physical_h > 0 {
        (physical_h - sheet_h) / 2
    } else {
        0
    };
    (
        page_x - physical_offset_x,
        page_y - physical_offset_y,
        sheet_w,
        sheet_h,
    )
}

#[cfg(test)]
mod app_tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> std::path::PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "oxide_app_test_{}_{}_{}",
            tag,
            std::process::id(),
            nonce
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn actual_size_print_destination_centers_on_the_physical_page() {
        assert_eq!(
            actual_size_print_destination(1000, 1500, 1000, 1500, 50, 60),
            (-50, -60, 1000, 1500)
        );
        assert_eq!(
            actual_size_print_destination(1000, 1500, 1200, 1600, 50, 60),
            (50, -10, 1000, 1500)
        );
        assert_eq!(
            actual_size_print_destination(1200, 1600, 1000, 1500, 50, 60),
            (-150, -110, 1200, 1600)
        );
        assert_eq!(
            actual_size_print_destination(72, 72, 0, 0, 0, 0),
            (0, 0, 72, 72)
        );
    }

    #[test]
    fn initial_project_arg_accepts_the_first_oxpub_path() {
        let args = vec![
            std::ffi::OsString::from("--flag"),
            std::ffi::OsString::from("notes.txt"),
            std::ffi::OsString::from(r"C:\Projects\Flyer.oxpub"),
            std::ffi::OsString::from("Second.oxpub"),
        ];
        assert_eq!(
            initial_project_arg_from_args(args),
            Some(r"C:\Projects\Flyer.oxpub".to_string())
        );
        assert!(initial_project_arg_from_args(Vec::<std::ffi::OsString>::new()).is_none());
    }

    #[test]
    fn step_z_order_moves_selected_blocks_one_position() {
        let order = vec![1_u64, 2, 3, 4, 5];
        let selected: HashSet<ElementId> = [2_u64, 4].into_iter().collect();
        assert_eq!(step_z_order(&order, &selected, true), vec![1, 3, 2, 5, 4]);
        assert_eq!(step_z_order(&order, &selected, false), vec![2, 1, 4, 3, 5]);

        let block: HashSet<ElementId> = [2_u64, 3].into_iter().collect();
        assert_eq!(step_z_order(&[1, 2, 3, 4], &block, true), vec![1, 4, 2, 3]);
        assert_eq!(step_z_order(&[1, 2, 3, 4], &block, false), vec![2, 3, 1, 4]);

        let top: HashSet<ElementId> = [4_u64].into_iter().collect();
        assert_eq!(step_z_order(&[1, 2, 3, 4], &top, true), vec![1, 2, 3, 4]);
        let bottom: HashSet<ElementId> = [1_u64].into_iter().collect();
        assert_eq!(
            step_z_order(&[1, 2, 3, 4], &bottom, false),
            vec![1, 2, 3, 4]
        );
    }

    #[test]
    fn atomic_write_replaces_target_and_leaves_no_temp_file() {
        let dir = temp_test_dir("atomic_ok");
        let target = dir.join("project.oxpub");
        std::fs::write(&target, b"old-content").unwrap();

        atomic_write_file(&target, b"new-content").expect("atomic write should succeed");

        assert_eq!(std::fs::read(&target).unwrap(), b"new-content");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(entries.len(), 1, "temporary file leaked: {:?}", entries);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_failure_preserves_target_and_cleans_temp() {
        let dir = temp_test_dir("atomic_fail");
        let target_dir = dir.join("target_dir");
        std::fs::create_dir(&target_dir).unwrap();

        // Renaming a file over a directory fails; the helper must clean up its
        // temp file and leave the original target untouched.
        let result = atomic_write_file(&target_dir, b"data");
        assert!(result.is_err());
        assert!(target_dir.is_dir());
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            entries.len(),
            1,
            "temporary file leaked after error: {:?}",
            entries
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_baseline_ignores_view_state_and_tracks_print_setup() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.active_page_idx = 1;
        let ps = PrintSetupSettings::default();
        let baseline = doc.content_json(&ps);

        // View/session-only fields must not change the dirty baseline.
        doc.active_page_idx = 0;
        doc.editing_master_page = true;
        doc.show_master_items = true;
        doc.guides.show_columns = true;
        doc.unit_system = UnitSystem::Millimeters;
        doc.active_layer_id = 2;
        assert_eq!(doc.content_json(&ps), baseline);

        // A print-setup change must dirty the document.
        let mut ps_changed = ps.clone();
        ps_changed.target_paper = PageFormat::LetterLandscape;
        assert_ne!(doc.content_json(&ps_changed), baseline);

        // A content change must dirty the document.
        doc.title = "Renamed Document.oxpub".to_string();
        assert_ne!(doc.content_json(&ps), baseline);
    }

    #[test]
    fn content_fingerprint_tracks_page_numbering_sections() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let ps = PrintSetupSettings::default();
        let baseline = content_fingerprint(&doc, &ps);
        doc.start_section_at_page(1).unwrap();
        let with_section = content_fingerprint(&doc, &ps);
        assert_ne!(
            with_section, baseline,
            "starting a section must invalidate the cached content fingerprint"
        );
        doc.sections[1].page_numbering.format = PageNumberFormat::RomanUpper;
        assert_ne!(
            content_fingerprint(&doc, &ps),
            with_section,
            "editing a section's numbering must invalidate the cached content fingerprint"
        );
    }

    #[test]
    fn autosave_session_roundtrips_all_tabs_and_recognizes_paths() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.title = "Tab A.oxpub".to_string();
        let ps = PrintSetupSettings::default();
        let baseline = doc.content_json(&ps);
        let session = AutosaveSession {
            version: 1,
            active_idx: 1,
            tabs: vec![
                AutosaveSessionTab {
                    doc: doc.clone(),
                    current_project_path: Some("C:/projects/A.oxpub".to_string()),
                    print_setup_settings: ps.clone(),
                    last_saved_state_json: baseline.clone(),
                },
                AutosaveSessionTab {
                    doc,
                    current_project_path: None,
                    print_setup_settings: ps,
                    last_saved_state_json: String::new(),
                },
            ],
        };
        let json = serde_json::to_string(&session).unwrap();
        let restored: AutosaveSession = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.version, 1);
        assert_eq!(restored.active_idx, 1);
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(
            restored.tabs[0].current_project_path.as_deref(),
            Some("C:/projects/A.oxpub")
        );
        assert_eq!(restored.tabs[0].last_saved_state_json, baseline);
        assert!(restored.tabs[1].current_project_path.is_none());
        assert!(is_autosave_path("C:/app/oxide_autosave.oxpub"));
        assert!(is_autosave_path("oxide_autosave_session.json"));
        assert!(!is_autosave_path("C:/projects/A.oxpub"));
    }

    #[test]
    fn undo_view_state_is_preserved_when_content_changes() {
        // Current view: page 2 (id 2), master mode, custom guides/units/layer.
        let mut current = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        current
            .pages
            .push(DocumentPage::new(2, "Page 2".to_string()));
        current.active_page_idx = 1;
        current.editing_master_page = true;
        current.show_master_items = true;
        current.guides.show_columns = true;
        current.guides.columns_count = 3;
        current.unit_system = UnitSystem::Millimeters;
        current.active_layer_id = 2;
        let view = capture_view_state(&current);

        // Restored snapshot has the pages in the opposite order and stale view state.
        let mut restored = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        restored.pages = vec![
            DocumentPage::new(2, "Page 2".to_string()),
            DocumentPage::new(1, "Page 1".to_string()),
        ];
        restored.active_page_idx = 0;
        restored.editing_master_page = false;
        restored.guides.show_columns = false;
        restored.unit_system = UnitSystem::Inches;
        restored.active_layer_id = 0;

        apply_view_state(&mut restored, view);
        // The same active page id follows its new position instead of the old index.
        assert_eq!(restored.active_page_idx, 0);
        assert_eq!(restored.pages[restored.active_page_idx].id, 2);
        assert!(restored.editing_master_page);
        assert!(restored.show_master_items);
        assert!(restored.guides.show_columns);
        assert_eq!(restored.guides.columns_count, 3);
        assert_eq!(restored.unit_system, UnitSystem::Millimeters);
        assert_eq!(restored.active_layer_id, 2);
    }

    #[test]
    fn max_existing_element_id_includes_master_page_elements() {
        // The brochure template has a master footer with id 999; the helper
        // must see master elements when computing the next free ID.
        let brochure = PublisherDocument::create_brochure_template();
        assert!(max_existing_element_id(&brochure) >= 999);
        assert!(brochure.next_element_id > max_existing_element_id(&brochure));

        let decal = PublisherDocument::create_decal_template();
        let decal_max = max_existing_element_id(&decal);
        assert!(decal_max > 0);
        assert!(decal.next_element_id > decal_max);
    }

    #[test]
    fn page_reorder_preserves_active_page_identity() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages.push(DocumentPage::new(3, "Page 3".to_string()));
        doc.active_page_idx = 1; // page id 2
        let active = reorder_page_preserving_active(&mut doc, 0, 2).unwrap();
        assert_eq!(
            doc.pages.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![2, 3, 1]
        );
        assert_eq!(active, 0);
        assert_eq!(doc.active_page_idx, 0);
        assert_eq!(doc.pages[doc.active_page_idx].id, 2);

        // Moving the active page itself keeps it active at its new position.
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages.push(DocumentPage::new(3, "Page 3".to_string()));
        doc.active_page_idx = 1;
        let active = reorder_page_preserving_active(&mut doc, 1, 2).unwrap();
        assert_eq!(
            doc.pages.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![1, 3, 2]
        );
        assert_eq!(active, 2);
        assert_eq!(doc.pages[active].id, 2);

        // No-op and out-of-range moves leave the document untouched.
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let before = doc.pages.iter().map(|p| p.id).collect::<Vec<_>>();
        assert!(reorder_page_preserving_active(&mut doc, 1, 1).is_none());
        assert!(reorder_page_preserving_active(&mut doc, 0, 9).is_none());
        assert_eq!(doc.pages.iter().map(|p| p.id).collect::<Vec<_>>(), before);
    }

    #[test]
    fn page_reorder_reanchors_first_section_on_new_first_page() {
        // Moving the Page 1 section start to the end leaves no section on the new Page 1; the
        // earliest remaining section start is re-anchored there (its settings are kept).
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages.push(DocumentPage::new(3, "Page 3".to_string()));
        doc.pages.push(DocumentPage::new(4, "Page 4".to_string()));
        doc.sections = vec![
            PageSection {
                start_page_id: 1,
                page_numbering: PageNumberingSettings {
                    format: PageNumberFormat::Decimal,
                    start_number: 1,
                    show_on_first_page: true,
                },
            },
            PageSection {
                start_page_id: 3,
                page_numbering: PageNumberingSettings {
                    format: PageNumberFormat::RomanLower,
                    start_number: 1,
                    show_on_first_page: true,
                },
            },
        ];
        doc.normalize_sections();
        let active = reorder_page_preserving_active(&mut doc, 0, 3).unwrap();
        assert_eq!(active, 3);
        assert_eq!(
            doc.pages.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![2, 3, 4, 1]
        );
        assert_eq!(
            doc.sections
                .iter()
                .map(|section| section.start_page_id)
                .collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(doc.resolve_page_number(0), "i");
        assert_eq!(doc.resolve_page_number(3), "1");
    }

    #[test]
    fn content_fingerprint_ignores_view_state_and_tracks_content_and_print_setup() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let ps = PrintSetupSettings::default();
        let base = content_fingerprint(&doc, &ps);

        // View/session state and the stored (non-live) print setup must not change
        // the fingerprint (content_json ignores them too).
        let mut view_only = doc.clone();
        view_only.active_page_idx = 1;
        view_only.editing_master_page = true;
        view_only.show_master_items = true;
        view_only.guides.show_columns = true;
        view_only.unit_system = UnitSystem::Millimeters;
        view_only.active_layer_id = 2;
        view_only.print_setup = Some(PrintSetupSettings::default());
        assert_eq!(content_fingerprint(&view_only, &ps), base);

        // Content mutations must change it.
        let mut title = doc.clone();
        title.title = "Renamed.oxpub".to_string();
        assert_ne!(content_fingerprint(&title, &ps), base);
        let mut page = doc.clone();
        page.pages[0].label = "Renamed Page".to_string();
        assert_ne!(content_fingerprint(&page, &ps), base);
        let mut csv = doc.clone();
        csv.csv_rows.push(vec!["A".to_string(), "B".to_string()]);
        assert_ne!(content_fingerprint(&csv, &ps), base);
        let mut layer = doc.clone();
        layer.layers[0].name = "Renamed Layer".to_string();
        assert_ne!(content_fingerprint(&layer, &ps), base);

        // Print settings (including the v1.3 quality/vector/creep fields) dirty.
        let mut ps_high = ps.clone();
        ps_high.pdf_jpeg_quality = PdfJpegQuality::High;
        assert_ne!(content_fingerprint(&doc, &ps_high), base);
        let mut ps_vector = ps.clone();
        ps_vector.pdf_vector = true;
        assert_ne!(content_fingerprint(&doc, &ps_vector), base);
        let mut ps_creep = ps.clone();
        ps_creep.booklet_creep_pt = 4.0_f32;
        assert_ne!(content_fingerprint(&doc, &ps_creep), base);
        let mut ps_tagged = ps.clone();
        ps_tagged.pdf_tagged = true;
        assert_ne!(content_fingerprint(&doc, &ps_tagged), base);
        let mut ps_language = ps.clone();
        ps_language.pdf_language = "de-DE".to_string();
        assert_ne!(content_fingerprint(&doc, &ps_language), base);
    }

    #[test]
    fn content_fingerprint_tracks_picture_accessibility_metadata() {
        // Built from JSON so this test does not depend on a picture-construction helper.
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        let elem: LayoutElement = serde_json::from_value(serde_json::json!({
            "id": 1,
            "name": "Photo",
            "x": 20.0,
            "y": 20.0,
            "width": 100.0,
            "height": 80.0,
            "payload": {
                "PictureFrame": {
                    "image_path": "C:/images/photo.png",
                    "alt_text": "",
                    "decorative": false
                }
            }
        }))
        .unwrap();
        doc.pages[0].elements.insert(1, elem);
        doc.next_element_id = 2;
        let ps = PrintSetupSettings::default();
        let base = content_fingerprint(&doc, &ps);

        // Alt text is document content even though it does not change rendered pixels:
        // editing it must dirty the document.
        if let ElementPayload::PictureFrame { alt_text, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *alt_text = "A red bicycle".to_string();
        }
        let with_alt = content_fingerprint(&doc, &ps);
        assert_ne!(
            with_alt, base,
            "editing alt text must change the content hash"
        );

        if let ElementPayload::PictureFrame { decorative, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *decorative = true;
        }
        let with_decorative = content_fingerprint(&doc, &ps);
        assert_ne!(
            with_decorative, with_alt,
            "toggling decorative must change the content hash"
        );
        assert_ne!(with_decorative, base);

        if let ElementPayload::PictureFrame { adjustments, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *adjustments = ImageAdjustments {
                brightness: 15.0_f32,
                ..ImageAdjustments::default()
            };
        }
        let with_adjustments = content_fingerprint(&doc, &ps);
        assert_ne!(
            with_adjustments, with_decorative,
            "image adjustments must change the content hash"
        );
    }

    #[test]
    fn content_fingerprint_tracks_table_header_rows() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, table_element_for_test(1, 2, 2, 20.0, 100.0));
        doc.next_element_id = 2;
        let ps = PrintSetupSettings::default();
        let base = content_fingerprint(&doc, &ps);
        if let ElementPayload::Table { header_rows, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *header_rows = 1;
        }
        assert_ne!(
            content_fingerprint(&doc, &ps),
            base,
            "changing the repeated header-row count must dirty the document"
        );
    }

    #[test]
    fn content_fingerprint_tracks_table_auto_row_heights() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, table_element_for_test(1, 2, 2, 20.0, 100.0));
        doc.next_element_id = 2;
        let ps = PrintSetupSettings::default();
        let base = content_fingerprint(&doc, &ps);
        // Toggle only the mode flag (heights stay as stored) so this proves the flag itself is
        // part of the content fingerprint.
        if let ElementPayload::Table {
            auto_row_heights, ..
        } = &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        {
            *auto_row_heights = true;
        }
        assert_ne!(
            content_fingerprint(&doc, &ps),
            base,
            "enabling auto-fit rows must dirty the document"
        );
    }

    #[test]
    fn content_fingerprint_tracks_paragraph_spacing_style_fields() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "aa\nbb"));
        doc.next_element_id = 2;
        let ps = PrintSetupSettings::default();
        let base = content_fingerprint(&doc, &ps);
        let ElementPayload::TextFrame { style, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        else {
            panic!("expected TextFrame");
        };
        style.space_after_pt = 12.0;
        let with_after = content_fingerprint(&doc, &ps);
        assert_ne!(
            with_after, base,
            "paragraph space after must dirty the document"
        );
        let ElementPayload::TextFrame { style, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        else {
            panic!("expected TextFrame");
        };
        style.space_before_pt = 4.0;
        let with_before = content_fingerprint(&doc, &ps);
        assert_ne!(
            with_before, with_after,
            "paragraph space before must dirty the document"
        );

        // Returning both fields to zero restores the original content fingerprint.
        let ElementPayload::TextFrame { style, .. } =
            &mut doc.pages[0].elements.get_mut(&1).unwrap().payload
        else {
            panic!("expected TextFrame");
        };
        style.space_after_pt = 0.0;
        style.space_before_pt = 0.0;
        assert_eq!(content_fingerprint(&doc, &ps), base);
    }

    #[test]
    fn content_cache_recomputes_only_on_fingerprint_or_baseline_change() {
        let mut cache = ContentCache::default();
        let mut calls = 0usize;
        let dirty = cache.evaluate(1, "saved", || {
            calls += 1;
            "saved".to_string()
        });
        assert!(!dirty);
        assert_eq!(calls, 1);

        // Same fingerprint + baseline -> cached result, no serialization.
        let dirty = cache.evaluate(1, "saved", || {
            calls += 1;
            "unexpected".to_string()
        });
        assert!(!dirty);
        assert_eq!(calls, 1);

        // Changed fingerprint -> recompute.
        let dirty = cache.evaluate(2, "saved", || {
            calls += 1;
            "changed".to_string()
        });
        assert!(dirty);
        assert_eq!(calls, 2);

        // Changed baseline -> recompute even with the same fingerprint.
        let dirty = cache.evaluate(2, "changed", || {
            calls += 1;
            "changed".to_string()
        });
        assert!(!dirty);
        assert_eq!(calls, 3);

        // Explicit invalidation (snapshot/undo/save boundaries) forces a recompute.
        cache.invalidate();
        let dirty = cache.evaluate(2, "changed", || {
            calls += 1;
            "changed".to_string()
        });
        assert!(!dirty);
        assert_eq!(calls, 4);
    }

    #[test]
    fn recovery_summary_counts_tabs_pages_and_handles_corrupt_and_legacy_files() {
        let dir = temp_test_dir("recovery_summary");
        let session_path = dir.join("session.json");
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let ps = PrintSetupSettings::default();
        let baseline = doc.content_json(&ps);
        let session = AutosaveSession {
            version: 1,
            active_idx: 1,
            tabs: vec![
                AutosaveSessionTab {
                    doc: doc.clone(),
                    current_project_path: Some("C:/a.oxpub".to_string()),
                    print_setup_settings: ps.clone(),
                    last_saved_state_json: baseline.clone(),
                },
                AutosaveSessionTab {
                    doc,
                    current_project_path: None,
                    print_setup_settings: ps,
                    last_saved_state_json: String::new(),
                },
            ],
        };
        std::fs::write(&session_path, serde_json::to_string(&session).unwrap()).unwrap();
        let summary = describe_recovery_from_paths(&session_path, &[]);
        assert!(summary.contains("2 tab(s)"), "{}", summary);
        assert!(summary.contains("4 page(s) total"), "{}", summary);
        assert!(summary.contains("active tab 2"), "{}", summary);

        // Corrupt session: descriptive error, no panic, no legacy fallback when
        // no legacy file exists.
        std::fs::write(&session_path, "{not valid json").unwrap();
        let summary = describe_recovery_from_paths(&session_path, &[]);
        assert!(summary.contains("could not be parsed"), "{}", summary);

        // Legacy-only recovery is described as an untitled single document.
        let legacy_path = dir.join("legacy.oxpub");
        let mut legacy_doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        legacy_doc
            .pages
            .push(DocumentPage::new(2, "Page 2".to_string()));
        std::fs::write(&legacy_path, serde_json::to_string(&legacy_doc).unwrap()).unwrap();
        let summary = describe_recovery_from_paths(
            &dir.join("missing_session.json"),
            std::slice::from_ref(&legacy_path),
        );
        assert!(summary.contains("legacy single-document"), "{}", summary);
        assert!(summary.contains("2 page(s)"), "{}", summary);

        // Corrupt legacy file: descriptive error, no panic.
        std::fs::write(&legacy_path, "garbage").unwrap();
        let summary =
            describe_recovery_from_paths(&dir.join("missing_session.json"), &[legacy_path]);
        assert!(summary.contains("could not be read"), "{}", summary);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_jump_steps_follow_normal_undo_redo_order() {
        // Undo stack is oldest..newest; reaching state 0 takes all undos, newest state one.
        assert_eq!(OxidePublisherApp::history_past_undo_steps(0, 3), Some(3));
        assert_eq!(OxidePublisherApp::history_past_undo_steps(1, 3), Some(2));
        assert_eq!(OxidePublisherApp::history_past_undo_steps(2, 3), Some(1));
        assert_eq!(OxidePublisherApp::history_past_undo_steps(3, 3), None);
        assert_eq!(OxidePublisherApp::history_past_undo_steps(0, 0), None);
        // Redo states are displayed nearest-first; each needs one more redo than its offset.
        assert_eq!(OxidePublisherApp::history_future_redo_steps(0, 2), Some(1));
        assert_eq!(OxidePublisherApp::history_future_redo_steps(1, 2), Some(2));
        assert_eq!(OxidePublisherApp::history_future_redo_steps(2, 2), None);
        assert_eq!(OxidePublisherApp::history_future_redo_steps(0, 0), None);
    }

    // ---- native table pagination -------------------------------------------

    fn text_element_for_test(id: ElementId, text: &str) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Text {id}"),
            x: 50.0,
            y: 50.0,
            width: 200.0,
            height: 100.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::TextFrame {
                text: text.to_string(),
                style: TextStyle::default(),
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

    fn table_element_for_test(
        id: ElementId,
        rows: usize,
        cols: usize,
        row_height: f32,
        y: f32,
    ) -> LayoutElement {
        LayoutElement {
            id,
            name: format!("Table {id}"),
            x: 50.0,
            y,
            width: 200.0,
            height: row_height * rows as f32,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Table {
                rows,
                cols,
                cells: (0..rows)
                    .map(|row| (0..cols).map(|col| format!("R{row}C{col}")).collect())
                    .collect(),
                col_widths: vec![100.0; cols],
                row_heights: vec![row_height; rows],
                auto_row_heights: false,
                header_rows: 0,
                cell_padding_pt: 4.0,
                border_color: [0, 0, 0, 255],
                border_width: 1.0,
                header_fill: None,
                alt_row_fill: None,
                merged_cells: Vec::new(),
                cell_formats: Vec::new(),
            },
            smart_connector: None,

            vector_path: None,
        }
    }

    fn set_test_table_header_rows(element: &mut LayoutElement, header_rows: usize) {
        if let ElementPayload::Table {
            header_rows: current,
            ..
        } = &mut element.payload
        {
            *current = header_rows;
        }
    }

    fn set_test_table_auto_row_heights(element: &mut LayoutElement, enabled: bool) {
        if let ElementPayload::Table {
            auto_row_heights, ..
        } = &mut element.payload
        {
            *auto_row_heights = enabled;
        }
    }

    /// Make every cell of a test table `text` characters long (used to force 2-line wraps at the
    /// 100 pt test column width: 20 chars * 6.05 pt > 92 pt wrap width).
    fn fill_test_table_cells(element: &mut LayoutElement, text: &str) {
        if let ElementPayload::Table { cells, .. } = &mut element.payload {
            for row in cells.iter_mut() {
                for cell in row.iter_mut() {
                    *cell = text.to_string();
                }
            }
        }
    }

    #[test]
    fn split_table_across_pages_repeats_header_and_inserts_continuation_page() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table_id = 1;
        let mut element = table_element_for_test(table_id, 12, 2, 100.0, 100.0);
        if let ElementPayload::Table {
            cell_formats,
            header_rows,
            ..
        } = &mut element.payload
        {
            *header_rows = 1;
            cell_formats.push(table_ops::TableCellFormatEntry {
                row: 0,
                col: 0,
                format: table_ops::TableCellFormat {
                    bold: true,
                    ..Default::default()
                },
            });
        }
        doc.pages[0].elements.insert(table_id, element);
        doc.pages
            .push(DocumentPage::new(2, "Existing Page 2".to_string()));
        doc.next_element_id = 2;

        let outcome = split_table_across_pages(&mut doc, 0, table_id).expect("split outcome");
        assert_eq!(outcome.fragment_count, 2);
        assert_eq!(outcome.pages_inserted, 1);
        assert!(!outcome.started_on_new_page);
        assert!(outcome.warnings.is_empty());
        // The new continuation page is inserted right after the source page; existing following
        // pages are shifted rather than reused.
        assert_eq!(doc.pages.len(), 3);
        assert_eq!(doc.pages[1].label, "Page 2");
        assert_eq!(doc.pages[2].label, "Existing Page 2");

        let first = doc.pages[0]
            .elements
            .get(&table_id)
            .expect("first fragment keeps its id");
        let continuation_id = *doc.pages[1]
            .elements
            .keys()
            .next()
            .expect("continuation fragment");
        assert_eq!(continuation_id, 2);
        let second = &doc.pages[1].elements[&continuation_id];
        assert_eq!(second.name, "Table 1 (continued 1)");
        let ElementPayload::Table {
            rows: first_rows,
            cells: first_cells,
            row_heights: first_heights,
            header_rows: first_header_rows,
            cell_formats: first_formats,
            ..
        } = &first.payload
        else {
            panic!("expected table");
        };
        let ElementPayload::Table {
            rows: second_rows,
            cells: second_cells,
            row_heights: second_heights,
            header_rows: second_header_rows,
            cell_formats: second_formats,
            ..
        } = &second.payload
        else {
            panic!("expected table");
        };
        // 100 pt rows from y=100 on a 612x792 page with 36 pt margins: the first fragment holds
        // its header and five body rows; the continuation repeats the header plus the other six.
        assert_eq!(*first_rows, 6);
        assert_eq!(*second_rows, 7);
        assert_eq!(first_cells[0], vec!["R0C0".to_string(), "R0C1".to_string()]);
        assert_eq!(
            second_cells[0],
            vec!["R0C0".to_string(), "R0C1".to_string()]
        );
        assert_eq!(
            second_cells[1],
            vec!["R6C0".to_string(), "R6C1".to_string()]
        );
        assert_eq!(
            second_cells[6],
            vec!["R11C0".to_string(), "R11C1".to_string()]
        );
        assert!(first_heights
            .iter()
            .all(|height| (*height - 100.0).abs() < 0.01));
        assert!(second_heights
            .iter()
            .all(|height| (*height - 100.0).abs() < 0.01));
        assert!((first.y - 100.0).abs() < 0.01);
        assert!((second.y - 36.0).abs() < 0.01);
        assert!((second.x - first.x).abs() < 0.01);
        assert!((second.width - first.width).abs() < 0.01);
        assert!((first.height - 600.0).abs() < 0.01);
        assert!((second.height - 700.0).abs() < 0.01);
        assert!(table_ops::format_at(first_formats, 0, 0).bold);
        assert!(table_ops::format_at(second_formats, 0, 0).bold);
        assert_eq!(*first_header_rows, 1);
        assert_eq!(*second_header_rows, 1);
        assert_eq!(doc.next_element_id, 3);
    }

    #[test]
    fn split_table_across_pages_starts_on_a_new_page_when_no_room_remains() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table_id = 1;
        let mut element = table_element_for_test(table_id, 5, 2, 50.0, 740.0);
        if let ElementPayload::Table { header_rows, .. } = &mut element.payload {
            *header_rows = 2;
        }
        doc.pages[0].elements.insert(table_id, element);
        doc.next_element_id = 2;

        let outcome = split_table_across_pages(&mut doc, 0, table_id).expect("move outcome");
        // The whole table fits a fresh page, so it is moved there unchanged rather than split with
        // an overflowing first row at the bottom of the old page.
        assert_eq!(outcome.fragment_count, 1);
        assert_eq!(outcome.pages_inserted, 1);
        assert!(outcome.started_on_new_page);
        assert!(outcome.warnings.is_empty());
        assert_eq!(doc.pages.len(), 2);
        assert!(doc.pages[0].elements.is_empty());
        let moved = doc.pages[1]
            .elements
            .get(&table_id)
            .expect("table moved to the new page");
        assert!((moved.y - 36.0).abs() < 0.01);
        assert!((moved.x - 50.0).abs() < 0.01);
        assert!((moved.width - 200.0).abs() < 0.01);
        assert!((moved.height - 250.0).abs() < 0.01);
        let ElementPayload::Table {
            rows, header_rows, ..
        } = &moved.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*rows, 5);
        assert_eq!(
            *header_rows, 2,
            "a table moved unchanged keeps its saved header-row count"
        );
        assert_eq!(moved.name, "Table 1");
    }

    #[test]
    fn split_table_across_pages_keeps_merge_groups_whole_and_remaps_formats() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table_id = 1;
        let mut element = table_element_for_test(table_id, 8, 2, 100.0, 36.0);
        if let ElementPayload::Table {
            cells,
            merged_cells,
            cell_formats,
            header_rows,
            ..
        } = &mut element.payload
        {
            *header_rows = 1;
            // Vertical merge over source rows 6..=7.
            cells[6][0] = "M".to_string();
            cells[7][0].clear();
            merged_cells.push(table_ops::MergedCell {
                row: 6,
                col: 0,
                row_span: 2,
                col_span: 1,
            });
            cell_formats.push(table_ops::TableCellFormatEntry {
                row: 0,
                col: 0,
                format: table_ops::TableCellFormat {
                    bold: true,
                    ..Default::default()
                },
            });
            cell_formats.push(table_ops::TableCellFormatEntry {
                row: 6,
                col: 1,
                format: table_ops::TableCellFormat {
                    fill: Some([252, 228, 214, 255]),
                    ..Default::default()
                },
            });
        }
        doc.pages[0].elements.insert(table_id, element);
        doc.next_element_id = 2;

        let outcome = split_table_across_pages(&mut doc, 0, table_id).expect("split outcome");
        assert_eq!(outcome.fragment_count, 2);
        assert!(!outcome.started_on_new_page);
        // The naive capacity boundary after row 6 would cut the merged group, so the first
        // fragment ends one row earlier and the merge stays intact on the continuation.
        assert!(outcome.warnings.is_empty());
        let first = &doc.pages[0].elements[&table_id];
        let continuation_id = *doc.pages[1].elements.keys().next().expect("continuation");
        let second = &doc.pages[1].elements[&continuation_id];
        let ElementPayload::Table {
            rows: first_rows,
            header_rows: first_header_rows,
            merged_cells: first_merges,
            cell_formats: first_formats,
            ..
        } = &first.payload
        else {
            panic!("expected table");
        };
        let ElementPayload::Table {
            rows: second_rows,
            header_rows: second_header_rows,
            cells: second_cells,
            merged_cells: second_merges,
            cell_formats: second_formats,
            ..
        } = &second.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*first_rows, 6);
        assert_eq!(*second_rows, 3);
        assert_eq!(*first_header_rows, 1);
        assert_eq!(*second_header_rows, 1);
        assert!(first_merges.is_empty());
        assert!(table_ops::format_at(first_formats, 0, 0).bold);
        assert_eq!(
            second_merges,
            &vec![table_ops::MergedCell {
                row: 1,
                col: 0,
                row_span: 2,
                col_span: 1
            }]
        );
        assert_eq!(second_cells[1][0], "M");
        assert_eq!(second_cells[2][0], "");
        assert!(table_ops::format_at(second_formats, 0, 0).bold);
        assert_eq!(
            table_ops::format_at(second_formats, 1, 1).fill,
            Some([252, 228, 214, 255])
        );
        assert!((second.y - 36.0).abs() < 0.01);
        assert!((second.height - 300.0).abs() < 0.01);
    }

    #[test]
    fn split_table_across_pages_resets_all_header_count_with_warning() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table_id = 1;
        let mut element = table_element_for_test(table_id, 4, 2, 200.0, 36.0);
        if let ElementPayload::Table { header_rows, .. } = &mut element.payload {
            *header_rows = 4;
        }
        doc.pages[0].elements.insert(table_id, element);
        doc.next_element_id = 2;

        let outcome = split_table_across_pages(&mut doc, 0, table_id).expect("split outcome");
        assert_eq!(outcome.fragment_count, 2);
        assert!(outcome
            .warnings
            .contains(&table_ops::TableSplitWarning::HeaderCountClamped {
                requested: 4,
                effective: 0
            }));
        // With every row marked as a header the split falls back to no repeated header.
        let ElementPayload::Table {
            rows, header_rows, ..
        } = &doc.pages[0].elements[&table_id].payload
        else {
            panic!("expected table");
        };
        assert_eq!(*rows, 3);
        assert_eq!(
            *header_rows, 0,
            "fragments store the effective header count when repetition is disabled"
        );
        let continuation_id = *doc.pages[1].elements.keys().next().expect("continuation");
        let ElementPayload::Table {
            rows: second_rows,
            cells: second_cells,
            header_rows: second_header_rows,
            ..
        } = &doc.pages[1].elements[&continuation_id].payload
        else {
            panic!("expected table");
        };
        assert_eq!(*second_rows, 1);
        assert_eq!(*second_header_rows, 0);
        assert_eq!(second_cells[0][0], "R3C0");
    }

    #[test]
    fn split_table_across_pages_is_a_noop_when_the_table_fits() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let table_id = 1;
        let element = table_element_for_test(table_id, 2, 2, 20.0, 100.0);
        doc.pages[0].elements.insert(table_id, element);
        doc.next_element_id = 2;
        assert!(split_table_across_pages(&mut doc, 0, table_id).is_none());
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].elements.len(), 1);
        assert!((doc.pages[0].elements[&table_id].height - 40.0).abs() < 0.01);
        assert_eq!(doc.next_element_id, 2);
    }

    #[test]
    fn auto_paginate_tables_splits_overflowing_tables_on_multiple_pages() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        // Page 1: one overflowing table (1 persisted header row) and one that fits.
        let mut overflowing = table_element_for_test(1, 10, 2, 100.0, 36.0);
        set_test_table_header_rows(&mut overflowing, 1);
        doc.pages[0].elements.insert(1, overflowing);
        doc.pages[0]
            .elements
            .insert(2, table_element_for_test(2, 2, 2, 20.0, 200.0));
        // Page 2: one overflowing table (2 persisted header rows) and one that fits.
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        let mut second_overflow = table_element_for_test(3, 8, 2, 100.0, 36.0);
        set_test_table_header_rows(&mut second_overflow, 2);
        doc.pages[1].elements.insert(3, second_overflow);
        doc.pages[1]
            .elements
            .insert(4, table_element_for_test(4, 2, 2, 20.0, 100.0));
        // Master-page tables must be left untouched even though this one would overflow.
        let mut master_table = table_element_for_test(5, 10, 2, 100.0, 36.0);
        set_test_table_header_rows(&mut master_table, 1);
        doc.master_page.elements.insert(5, master_table);
        doc.next_element_id = 6;

        let report = auto_paginate_tables_in_document(&mut doc);
        assert!(report.changed());
        assert_eq!(report.tables_split, 2);
        assert_eq!(report.tables_moved, 0);
        assert_eq!(report.pages_inserted, 2);
        assert_eq!(report.warnings, 0);
        assert_eq!(report.tables_fit_skipped, 2);
        assert_eq!(report.master_tables_skipped, 1);
        assert_eq!(report.page_limit_skips, 0);
        assert_eq!(report.object_limit_skips, 0);
        assert_eq!(report.no_change_skips, 0);
        assert_eq!(report.first_changed_table, Some(1));
        assert_eq!(doc.pages.len(), 4);
        assert_eq!(doc.next_element_id, 8);

        // Table 1: header + six body rows on page 1, its header + remaining three body rows on
        // the inserted continuation page. Both fragments keep the persisted header count.
        let first = &doc.pages[0].elements[&1];
        let ElementPayload::Table {
            rows: first_rows,
            cells: first_cells,
            header_rows: first_header_rows,
            ..
        } = &first.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*first_rows, 7);
        assert_eq!(*first_header_rows, 1);
        assert_eq!(first_cells[0][0], "R0C0");
        assert_eq!(first_cells[6][0], "R6C0");
        let continuation_id = *doc.pages[1]
            .elements
            .keys()
            .find(|id| **id != 2 && **id != 4)
            .expect("table 1 continuation page");
        let continuation = &doc.pages[1].elements[&continuation_id];
        let ElementPayload::Table {
            rows: continuation_rows,
            cells: continuation_cells,
            header_rows: continuation_header_rows,
            ..
        } = &continuation.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*continuation_rows, 4);
        assert_eq!(*continuation_header_rows, 1);
        assert_eq!(continuation_cells[0][0], "R0C0");
        assert_eq!(continuation_cells[1][0], "R7C0");
        assert_eq!(continuation_cells[3][0], "R9C0");

        // Table 3 (shifted to page 3 by the inserted page) keeps its two header rows on both
        // fragments.
        let first = &doc.pages[2].elements[&3];
        let ElementPayload::Table {
            rows: first_rows,
            cells: first_cells,
            header_rows: first_header_rows,
            ..
        } = &first.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*first_rows, 7);
        assert_eq!(*first_header_rows, 2);
        assert_eq!(first_cells[0][0], "R0C0");
        assert_eq!(first_cells[1][0], "R1C0");
        assert_eq!(first_cells[6][0], "R6C0");
        let continuation = &doc.pages[3].elements[&7];
        let ElementPayload::Table {
            rows: continuation_rows,
            cells: continuation_cells,
            header_rows: continuation_header_rows,
            ..
        } = &continuation.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*continuation_rows, 3);
        assert_eq!(*continuation_header_rows, 2);
        assert_eq!(continuation_cells[0][0], "R0C0");
        assert_eq!(continuation_cells[1][0], "R1C0");
        assert_eq!(continuation_cells[2][0], "R7C0");

        // The fitting tables and the master-page table are untouched.
        let fitting = &doc.pages[0].elements[&2];
        let ElementPayload::Table {
            rows, header_rows, ..
        } = &fitting.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*rows, 2);
        assert_eq!(*header_rows, 0);
        assert!((fitting.height - 40.0).abs() < 0.01);
        let fitting = &doc.pages[2].elements[&4];
        assert!((fitting.height - 40.0).abs() < 0.01);
        let master = &doc.master_page.elements[&5];
        let ElementPayload::Table {
            rows, header_rows, ..
        } = &master.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*rows, 10);
        assert_eq!(*header_rows, 1);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn auto_paginate_tables_noop_when_tables_fit_and_skips_master_tables() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages[0]
            .elements
            .insert(1, table_element_for_test(1, 2, 2, 20.0, 100.0));
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1]
            .elements
            .insert(2, table_element_for_test(2, 2, 2, 20.0, 36.0));
        let mut master_table = table_element_for_test(3, 10, 2, 100.0, 36.0);
        set_test_table_header_rows(&mut master_table, 1);
        doc.master_page.elements.insert(3, master_table);
        doc.next_element_id = 4;
        let before = serde_json::to_string(&doc).unwrap();

        let report = auto_paginate_tables_in_document(&mut doc);
        assert!(!report.changed());
        assert_eq!(report.tables_split, 0);
        assert_eq!(report.pages_inserted, 0);
        assert_eq!(report.tables_fit_skipped, 2);
        assert_eq!(report.master_tables_skipped, 1);
        assert_eq!(report.no_change_skips, 0);
        assert_eq!(report.first_changed_table, None);
        assert_eq!(doc.pages.len(), 2);
        assert_eq!(serde_json::to_string(&doc).unwrap(), before);
    }

    #[test]
    fn auto_paginate_tables_terminates_on_rows_taller_than_the_page() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        // Every 800 pt row is taller than the 720 pt page body, so each fragment still overflows.
        let mut table = table_element_for_test(1, 3, 2, 800.0, 36.0);
        set_test_table_header_rows(&mut table, 0);
        doc.pages[0].elements.insert(1, table);
        doc.next_element_id = 2;

        let report = auto_paginate_tables_in_document(&mut doc);
        assert!(report.changed());
        assert_eq!(report.tables_split, 1);
        assert_eq!(report.pages_inserted, 2);
        assert_eq!(report.warnings, 3);
        // The two one-row continuations still overflow, are attempted once, and cannot be split
        // further: the run terminates instead of creating pages forever.
        assert_eq!(report.no_change_skips, 2);
        assert_eq!(doc.pages.len(), 3);
        assert_eq!(doc.pages[0].elements.len(), 1);
        assert_eq!(doc.pages[1].elements.len(), 1);
        assert_eq!(doc.pages[2].elements.len(), 1);
    }

    #[test]
    fn auto_paginate_tables_skips_at_the_page_limit_without_mutating() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        while doc.pages.len() < MAX_DOCUMENT_PAGES {
            let id = doc.pages.len() as u64 + 1;
            doc.pages.push(DocumentPage::new(id, format!("Page {id}")));
        }
        let mut table = table_element_for_test(1, 10, 2, 100.0, 36.0);
        set_test_table_header_rows(&mut table, 1);
        doc.pages[0].elements.insert(1, table);
        doc.next_element_id = 2;
        let before = serde_json::to_string(&doc).unwrap();

        let report = auto_paginate_tables_in_document(&mut doc);
        assert!(!report.changed());
        assert_eq!(report.page_limit_skips, 1);
        assert_eq!(report.tables_split, 0);
        assert_eq!(doc.pages.len(), MAX_DOCUMENT_PAGES);
        assert_eq!(serde_json::to_string(&doc).unwrap(), before);
    }

    #[test]
    fn auto_paginate_tables_skips_when_the_object_id_space_is_exhausted() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let max_id = u64::MAX;
        let mut table = table_element_for_test(max_id, 10, 2, 100.0, 36.0);
        set_test_table_header_rows(&mut table, 1);
        doc.pages[0].elements.insert(max_id, table);
        doc.next_element_id = max_id;
        let before = serde_json::to_string(&doc).unwrap();

        let report = auto_paginate_tables_in_document(&mut doc);
        assert!(!report.changed());
        assert_eq!(report.object_limit_skips, 1);
        assert_eq!(report.tables_split, 0);
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(serde_json::to_string(&doc).unwrap(), before);
    }

    #[test]
    fn auto_paginate_refreshes_auto_rows_before_planning_and_splits_using_them() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let auto_text = "abcdefghijklmnopqrst";
        // Stored heights (30 * 20 = 600) fit the 720 pt page body, but the 2-line wrapped content
        // needs 31.5 pt per row (30 * 31.5 = 945), so auto mode must refresh before planning and
        // then split. Legacy tables with the same stored heights stay untouched (see the
        // companion test below).
        let mut table = table_element_for_test(1, 30, 2, 20.0, 36.0);
        set_test_table_auto_row_heights(&mut table, true);
        fill_test_table_cells(&mut table, auto_text);
        doc.pages[0].elements.insert(1, table);
        doc.next_element_id = 2;

        let report = auto_paginate_tables_in_document(&mut doc);
        assert!(report.changed());
        assert_eq!(report.tables_resized, 1);
        assert_eq!(report.tables_split, 1);
        assert_eq!(report.tables_moved, 0);
        assert_eq!(report.pages_inserted, 1);
        assert_eq!(report.tables_fit_skipped, 0);
        assert_eq!(report.first_changed_table, Some(1));
        assert_eq!(doc.pages.len(), 2);

        let first = &doc.pages[0].elements[&1];
        let ElementPayload::Table {
            rows: first_rows,
            row_heights: first_heights,
            auto_row_heights: first_auto,
            ..
        } = &first.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*first_rows, 22);
        assert!(*first_auto, "fragments keep the auto-fit mode");
        assert!(
            first_heights.iter().all(|h| (h - 31.5).abs() < 0.01),
            "{first_heights:?}"
        );
        assert!((first.height - first_heights.iter().sum::<f32>()).abs() < 0.01);
        assert!((first.height - 693.0).abs() < 0.01, "{}", first.height);

        let continuation = &doc.pages[1].elements[&2];
        let ElementPayload::Table {
            rows: continuation_rows,
            row_heights: continuation_heights,
            auto_row_heights: continuation_auto,
            ..
        } = &continuation.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*continuation_rows, 8);
        assert!(*continuation_auto);
        assert!(continuation_heights.iter().all(|h| (h - 31.5).abs() < 0.01));
        assert!((continuation.height - 252.0).abs() < 0.01);
        assert!(doc.validate_for_save().is_ok());
    }

    #[test]
    fn auto_paginate_keeps_legacy_stored_heights_and_refreshes_fitting_auto_tables() {
        // Legacy table with the same content and generously small stored heights: Auto-Paginate
        // must keep the stored heights and see the table as fitting.
        let mut legacy_doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut legacy = table_element_for_test(1, 30, 2, 20.0, 36.0);
        fill_test_table_cells(&mut legacy, "abcdefghijklmnopqrst");
        legacy_doc.pages[0].elements.insert(1, legacy);
        legacy_doc.next_element_id = 2;
        let before = serde_json::to_string(&legacy_doc).unwrap();
        let report = auto_paginate_tables_in_document(&mut legacy_doc);
        assert!(!report.changed());
        assert_eq!(report.tables_resized, 0);
        assert_eq!(report.tables_split, 0);
        assert_eq!(report.tables_fit_skipped, 1);
        assert_eq!(serde_json::to_string(&legacy_doc).unwrap(), before);

        // A short auto-mode table that fits still gets its stale heights refreshed; no pages are
        // inserted and the run reports a change (so the caller records one undo step).
        let mut auto_doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut table = table_element_for_test(1, 2, 2, 20.0, 100.0);
        set_test_table_auto_row_heights(&mut table, true);
        fill_test_table_cells(&mut table, "abcdefghijklmnopqrst");
        auto_doc.pages[0].elements.insert(1, table);
        auto_doc.next_element_id = 2;
        let report = auto_paginate_tables_in_document(&mut auto_doc);
        assert!(report.changed());
        assert_eq!(report.tables_resized, 1);
        assert_eq!(report.tables_split, 0);
        assert_eq!(report.pages_inserted, 0);
        assert_eq!(report.tables_fit_skipped, 1);
        assert_eq!(auto_doc.pages.len(), 1);
        let refreshed = &auto_doc.pages[0].elements[&1];
        let ElementPayload::Table { row_heights, .. } = &refreshed.payload else {
            panic!("expected table");
        };
        assert!(row_heights.iter().all(|h| (h - 31.5).abs() < 0.01));
        assert!((refreshed.height - 63.0).abs() < 0.01);

        // Master-page auto tables are never paginated or refreshed by Auto-Paginate Tables.
        let mut master_doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut master = table_element_for_test(2, 2, 2, 20.0, 36.0);
        set_test_table_auto_row_heights(&mut master, true);
        fill_test_table_cells(&mut master, "abcdefghijklmnopqrst");
        master_doc.master_page.elements.insert(2, master);
        let report = auto_paginate_tables_in_document(&mut master_doc);
        assert!(!report.changed());
        assert_eq!(report.tables_resized, 0);
        assert_eq!(report.tables_split, 0);
        assert_eq!(report.master_tables_skipped, 1);
        let master_heights = match &master_doc.master_page.elements[&2].payload {
            ElementPayload::Table { row_heights, .. } => row_heights.clone(),
            _ => panic!("expected table"),
        };
        assert_eq!(master_heights, vec![20.0, 20.0]);
    }

    #[test]
    fn split_table_across_pages_plans_auto_mode_with_effective_content_heights() {
        let content = "abcdefghijklmnopqrst";
        // Legacy table: stored 20 pt rows (600 total) fit, so no split and heights are untouched.
        let mut legacy_doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut legacy = table_element_for_test(1, 30, 2, 20.0, 36.0);
        fill_test_table_cells(&mut legacy, content);
        legacy_doc.pages[0].elements.insert(1, legacy);
        legacy_doc.next_element_id = 2;
        assert!(split_table_across_pages(&mut legacy_doc, 0, 1).is_none());
        assert_eq!(legacy_doc.pages.len(), 1);
        match &legacy_doc.pages[0].elements[&1].payload {
            ElementPayload::Table { row_heights, .. } => {
                assert!(row_heights.iter().all(|h| (*h - 20.0).abs() < 0.01));
            }
            _ => panic!("expected table"),
        }

        // Auto-mode table with the same stale stored heights is planned from content heights.
        let mut auto_doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let mut table = table_element_for_test(1, 30, 2, 20.0, 36.0);
        set_test_table_auto_row_heights(&mut table, true);
        fill_test_table_cells(&mut table, content);
        auto_doc.pages[0].elements.insert(1, table);
        auto_doc.next_element_id = 2;
        let outcome = split_table_across_pages(&mut auto_doc, 0, 1).expect("auto table must split");
        assert_eq!(outcome.fragment_count, 2);
        assert_eq!(outcome.pages_inserted, 1);
        assert_eq!(auto_doc.pages.len(), 2);
        let first = &auto_doc.pages[0].elements[&1];
        let ElementPayload::Table {
            rows: first_rows,
            row_heights: first_heights,
            auto_row_heights: first_auto,
            ..
        } = &first.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*first_rows, 22);
        assert!(*first_auto);
        assert!(first_heights.iter().all(|h| (h - 31.5).abs() < 0.01));
        assert!((first.height - 693.0).abs() < 0.01);
        let continuation = &auto_doc.pages[1].elements[&2];
        let ElementPayload::Table {
            rows: continuation_rows,
            row_heights: continuation_heights,
            ..
        } = &continuation.payload
        else {
            panic!("expected table");
        };
        assert_eq!(*continuation_rows, 8);
        assert!(continuation_heights.iter().all(|h| (h - 31.5).abs() < 0.01));
        assert!((continuation.height - 252.0).abs() < 0.01);
        assert!(auto_doc.validate_for_save().is_ok());
    }

    // ---- Style Manager app helpers -----------------------------------------

    #[test]
    fn style_manager_merge_preserves_unedited_shadow_blur_and_copies_exposed_fields() {
        let current = TextStyle {
            shadow: ShadowEffect {
                enabled: true,
                offset_x: 1.0,
                offset_y: 2.0,
                blur: 7.5,
                color: [1, 2, 3, 40],
            },
            ..Default::default()
        };
        let edited = TextStyle {
            font_family: "Georgia".to_string(),
            font_size: 30.0,
            line_height_factor: 1.4,
            tracking_pt: 0.0,
            word_spacing_pt: 0.0,
            kerning_enabled: true,
            baseline_shift_pt: 0.0,
            space_after_pt: 18.0,
            space_before_pt: 9.0,
            color: [9, 8, 7, 255],
            align: HorizontalAlign::Center,
            bold: true,
            italic: true,
            underline: true,
            strikethrough: true,
            outline_width: 3.0,
            outline_color: [4, 5, 6, 255],
            shadow: ShadowEffect {
                enabled: false,
                offset_x: 8.0,
                offset_y: 9.0,
                blur: 99.0,
                color: [10, 20, 30, 50],
            },
            auto_shrink_to_fit: true,
        };
        let merged = OxidePublisherApp::merge_style_manager_text_style(&current, &edited);
        assert_eq!(merged.font_family, "Georgia");
        assert_eq!(merged.font_size, 30.0);
        assert_eq!(merged.line_height_factor, 1.4);
        assert_eq!(merged.space_after_pt, 18.0);
        assert_eq!(merged.space_before_pt, 9.0);
        assert_eq!(merged.color, [9, 8, 7, 255]);
        assert_eq!(merged.align, HorizontalAlign::Center);
        assert!(merged.bold && merged.italic && merged.underline && merged.strikethrough);
        assert_eq!(merged.outline_width, 3.0);
        assert_eq!(merged.outline_color, [4, 5, 6, 255]);
        assert!(!merged.shadow.enabled);
        assert_eq!(merged.shadow.offset_x, 8.0);
        assert_eq!(merged.shadow.offset_y, 9.0);
        assert_eq!(merged.shadow.color, [10, 20, 30, 50]);
        assert!(merged.auto_shrink_to_fit);
        // The manager does not expose shadow blur, so the stored value wins over a stale buffer.
        assert_eq!(merged.shadow.blur, 7.5);
    }

    #[test]
    fn style_manager_document_transaction_keeps_original_on_failure() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let _ = doc.upsert_text_style("Body", &TextStyle::default());
        let baseline = doc.content_json(&PrintSetupSettings::default());

        let failed = OxidePublisherApp::try_style_manager_document(&doc, |draft| {
            draft.rename_text_style(1, "   ")
        });
        assert_eq!(failed.unwrap_err(), TextStyleManagerError::EmptyName);
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        let (updated, applied) = OxidePublisherApp::try_style_manager_document(&doc, |draft| {
            draft.rename_text_style(1, "  Display  ")
        })
        .expect("rename on a draft succeeds");
        assert_eq!(applied, "Display");
        // The draft changed, the original document was not touched.
        assert_eq!(updated.text_style_by_id(1).unwrap().name, "Display");
        assert_eq!(doc.text_style_by_id(1).unwrap().name, "Body");
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);
    }

    #[test]
    fn character_style_manager_document_transaction_keeps_original_on_failure() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        let id = doc.upsert_character_style(
            "Strong",
            &CharacterStyleOverrides {
                bold: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(id, 1);
        doc.upsert_character_style("Emphasis", &CharacterStyleOverrides::default());
        let baseline = doc.content_json(&PrintSetupSettings::default());

        let failed = OxidePublisherApp::try_character_style_manager_document(&doc, |draft| {
            draft.rename_character_style(1, "   ")
        });
        assert_eq!(failed.unwrap_err(), CharacterStyleManagerError::EmptyName);
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        let failed = OxidePublisherApp::try_character_style_manager_document(&doc, |draft| {
            draft.rename_character_style(1, "Emphasis")
        });
        assert_eq!(failed.unwrap_err(), CharacterStyleManagerError::NameTaken);
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        let failed = OxidePublisherApp::try_character_style_manager_document(&doc, |draft| {
            draft.update_character_style_overrides(999, &CharacterStyleOverrides::default())
        });
        assert_eq!(failed.unwrap_err(), CharacterStyleManagerError::NotFound);
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        let (updated, applied) =
            OxidePublisherApp::try_character_style_manager_document(&doc, |draft| {
                draft.rename_character_style(1, "  Stronger  ")
            })
            .expect("rename on a draft succeeds");
        assert_eq!(applied, "Stronger");
        assert_eq!(updated.character_style_by_id(1).unwrap().name, "Stronger");
        // Draft-only changes never touch the original.
        assert_eq!(doc.character_style_by_id(1).unwrap().name, "Strong");
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        let (updated, changed) =
            OxidePublisherApp::try_character_style_manager_document(&doc, |draft| {
                draft.update_character_style_overrides(1, &CharacterStyleOverrides::default())
            })
            .expect("override update on a draft succeeds");
        assert!(changed);
        assert_eq!(
            updated.character_style_by_id(1).unwrap().overrides,
            CharacterStyleOverrides::default()
        );
        assert_eq!(
            doc.character_style_by_id(1).unwrap().overrides.bold,
            Some(true)
        );
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);

        let (updated_again, changed) =
            OxidePublisherApp::try_character_style_manager_document(&updated, |draft| {
                draft.update_character_style_overrides(1, &CharacterStyleOverrides::default())
            })
            .expect("no-op override update succeeds");
        assert!(!changed);
        assert_eq!(
            updated_again.character_style_by_id(1).unwrap().overrides,
            CharacterStyleOverrides::default()
        );
        assert_eq!(doc.content_json(&PrintSetupSettings::default()), baseline);
    }

    #[test]
    fn content_fingerprint_and_json_track_text_style_next_style() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        let body = doc.upsert_text_style("Body", &TextStyle::default());
        let heading = doc.upsert_text_style(
            "Heading",
            &TextStyle {
                font_size: 24.0,
                ..Default::default()
            },
        );
        let ps = PrintSetupSettings::default();
        let base_fingerprint = content_fingerprint(&doc, &ps);
        let base_json = doc.content_json(&ps);

        let report = doc.set_text_style_next_style(heading, Some(body)).unwrap();
        assert!(report.definition_changed);
        let with_next_fingerprint = content_fingerprint(&doc, &ps);
        let with_next_json = doc.content_json(&ps);
        assert_ne!(
            with_next_fingerprint, base_fingerprint,
            "changing a style's next style must dirty the document"
        );
        assert_ne!(with_next_json, base_json);
        assert!(with_next_json.contains("\"next_style_id\":"));

        // Clearing it restores both the JSON and the structural fingerprint.
        let report = doc.set_text_style_next_style(heading, None).unwrap();
        assert!(report.definition_changed);
        assert_eq!(content_fingerprint(&doc, &ps), base_fingerprint);
        assert_eq!(doc.content_json(&ps), base_json);
    }

    #[test]
    fn next_style_paragraph_target_frame_requires_one_editable_text_frame() {
        let mut doc = PublisherDocument::create_blank_document(PageFormat::LetterPortrait);
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "Body frame"));
        let shape = LayoutElement {
            id: 2,
            name: "Box".to_string(),
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            rotation_deg: 0.0,
            opacity: 1.0,
            locked: false,
            visible: true,
            layer_id: 1,
            text_wrap: Default::default(),
            payload: ElementPayload::Shape {
                kind: ShapeKind::Rectangle { corner_radius: 0.0 },
                fill: FillStyle::Solid([200, 200, 200, 255]),
                stroke: StrokeStyle::default(),
                shadow: ShadowEffect::default(),
            },
            smart_connector: None,

            vector_path: None,
        };
        doc.pages[0].elements.insert(2, shape);
        doc.master_page
            .elements
            .insert(3, text_element_for_test(3, "Master frame"));
        let ids = |items: &[ElementId]| -> std::collections::BTreeSet<ElementId> {
            items.iter().copied().collect()
        };

        let err =
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, false, None, &ids(&[]))
                .unwrap_err();
        assert!(err.contains("Select one text frame"), "{err}");
        assert_eq!(
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, false, Some(1), &ids(&[1]))
                .unwrap(),
            1
        );
        // Two selected objects (even if only one is text) are refused.
        let err = OxidePublisherApp::next_style_paragraph_target_frame(
            &doc,
            false,
            Some(1),
            &ids(&[1, 2]),
        )
        .unwrap_err();
        assert!(err.contains("exactly one"), "{err}");
        // Non-text selections are refused.
        let err =
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, false, Some(2), &ids(&[2]))
                .unwrap_err();
        assert!(err.contains("requires a text frame"), "{err}");
        // Master-page editing is refused before looking at the selection.
        let err =
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, true, Some(1), &ids(&[1]))
                .unwrap_err();
        assert!(err.contains("master page"), "{err}");
        // A master-page element is not on the active normal page.
        let err =
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, false, Some(3), &ids(&[3]))
                .unwrap_err();
        assert!(err.contains("current page"), "{err}");
        // Locked frames and frames on locked layers are refused.
        doc.pages[0].elements.get_mut(&1).unwrap().locked = true;
        let err =
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, false, Some(1), &ids(&[1]))
                .unwrap_err();
        assert!(err.contains("locked"), "{err}");
        doc.pages[0].elements.get_mut(&1).unwrap().locked = false;
        doc.layers
            .iter_mut()
            .find(|layer| layer.id == 1)
            .unwrap()
            .locked = true;
        let err =
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, false, Some(1), &ids(&[1]))
                .unwrap_err();
        assert!(err.contains("locked"), "{err}");
        doc.layers
            .iter_mut()
            .find(|layer| layer.id == 1)
            .unwrap()
            .locked = false;
        assert_eq!(
            OxidePublisherApp::next_style_paragraph_target_frame(&doc, false, Some(1), &ids(&[1]))
                .unwrap(),
            1
        );
    }

    #[test]
    fn facing_view_is_hidden_while_editing_the_master_or_with_no_pages() {
        // Off by default: the flag alone controls whether anything is drawn.
        assert!(!facing_view_active(false, false, 3));
        // On for normal pages (even a single page shows the "no facing page" slot status).
        assert!(facing_view_active(true, false, 1));
        assert!(facing_view_active(true, false, 3));
        // Hidden while editing the master page; the flag itself stays on for the return.
        assert!(!facing_view_active(true, true, 3));
        // Nothing to show in a document without pages.
        assert!(!facing_view_active(true, false, 0));
    }

    #[test]
    fn facing_neighbor_follows_spread_pairing_rules() {
        // Empty and single-page documents have no facing page.
        assert_eq!(facing_neighbor(0, 0), None);
        assert_eq!(facing_neighbor(0, 1), None);
        // Two pages: index 0 is the left page, index 1 the right page.
        assert_eq!(
            facing_neighbor(0, 2),
            Some(FacingNeighbor {
                page_idx: 1,
                side: FacingSide::Right
            })
        );
        assert_eq!(
            facing_neighbor(1, 2),
            Some(FacingNeighbor {
                page_idx: 0,
                side: FacingSide::Left
            })
        );
        // Odd page count: the final left page (index 2 of 3) is unpaired.
        assert_eq!(
            facing_neighbor(0, 3),
            Some(FacingNeighbor {
                page_idx: 1,
                side: FacingSide::Right
            })
        );
        assert_eq!(facing_neighbor(2, 3), None);
        // Pages 3&4 (indices 2 and 3) form the second spread.
        assert_eq!(
            facing_neighbor(2, 4),
            Some(FacingNeighbor {
                page_idx: 3,
                side: FacingSide::Right
            })
        );
        assert_eq!(
            facing_neighbor(3, 4),
            Some(FacingNeighbor {
                page_idx: 2,
                side: FacingSide::Left
            })
        );
        // Five pages: index 4 is the unpaired left page. Out-of-range indices have no neighbor.
        assert_eq!(facing_neighbor(4, 5), None);
        assert_eq!(facing_neighbor(99, 4), None);
        // Every pair from the shared pairing helper maps back and forth consistently.
        for page_count in 1..=8 {
            for (left, right) in crate::imposition::spread_pairs(page_count) {
                assert_eq!(facing_neighbor(left, page_count).map(|n| n.page_idx), right);
                if let Some(right) = right {
                    assert_eq!(
                        facing_neighbor(right, page_count),
                        Some(FacingNeighbor {
                            page_idx: left,
                            side: FacingSide::Left
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn facing_spread_layout_places_pages_and_gap_by_active_side() {
        let page = egui::vec2(100.0_f32, 140.0_f32);
        // Active index 0 (left page of pages 1&2): the facing page sits to the right.
        let right = facing_spread_layout(0, 4, page);
        assert_eq!(right.page_size, page);
        assert_eq!(
            right.neighbor.map(|n| (n.page_idx, n.side)),
            Some((1, FacingSide::Right))
        );
        assert_eq!(
            right.active_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 140.0))
        );
        assert_eq!(
            right.facing_rect,
            egui::Rect::from_min_max(egui::pos2(124.0, 0.0), egui::pos2(224.0, 140.0))
        );
        assert_eq!(
            right.spread_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(224.0, 140.0))
        );
        assert_eq!(
            right.facing_rect.left() - right.active_rect.right(),
            FACING_PAGE_GAP_PT
        );

        // Active index 1 (right page of pages 1&2): the facing page sits to the left.
        let left = facing_spread_layout(1, 4, page);
        assert_eq!(
            left.neighbor.map(|n| (n.page_idx, n.side)),
            Some((0, FacingSide::Left))
        );
        assert_eq!(
            left.facing_rect,
            egui::Rect::from_min_max(egui::pos2(-124.0, 0.0), egui::pos2(-24.0, 140.0))
        );
        assert_eq!(
            left.spread_rect,
            egui::Rect::from_min_max(egui::pos2(-124.0, 0.0), egui::pos2(100.0, 140.0))
        );
        assert_eq!(
            left.active_rect.left() - left.facing_rect.right(),
            FACING_PAGE_GAP_PT
        );

        // Second spread: active 2 faces 3 on the right; active 3 faces 2 on the left.
        assert_eq!(
            facing_spread_layout(2, 4, page)
                .neighbor
                .map(|n| (n.page_idx, n.side)),
            Some((3, FacingSide::Right))
        );
        assert_eq!(
            facing_spread_layout(3, 4, page)
                .neighbor
                .map(|n| (n.page_idx, n.side)),
            Some((2, FacingSide::Left))
        );
        // Active 4 would be the unpaired final left page of a 5-page document.
        assert_eq!(facing_spread_layout(4, 5, page).neighbor, None);

        // Unpaired last left page (3 pages, index 2) and single-page document: no neighbor, but the
        // facing slot is still reserved on the right with the same gap.
        let unpaired = facing_spread_layout(2, 3, page);
        assert_eq!(unpaired.neighbor, None);
        assert_eq!(unpaired.facing_rect, right.facing_rect);
        assert_eq!(unpaired.spread_rect, right.spread_rect);
        let single = facing_spread_layout(0, 1, page);
        assert_eq!(single.neighbor, None);
        assert_eq!(single.facing_rect, right.facing_rect);
    }

    #[test]
    fn facing_fit_centers_the_whole_spread_including_gap() {
        let canvas = egui::vec2(800.0_f32, 800.0_f32);
        let page = egui::vec2(100.0_f32, 140.0_f32);
        // Spread = 2*100 + 24 = 224 wide, 140 tall. Available = 700x700, so
        // zoom = min(700/224, 700/140) = 3.125.
        let expected_zoom = 700.0_f32 / 224.0_f32;
        let left_active = facing_spread_layout(0, 2, page);
        let fit = fit_content_in_canvas(canvas, left_active.spread_rect);
        assert!((fit.zoom - expected_zoom).abs() < 1e-6_f32);
        let screen_spread = egui::Rect::from_min_size(
            egui::pos2(fit.pan.x, fit.pan.y),
            left_active.spread_rect.size() * fit.zoom,
        );
        // The spread is centered with equal 50 px margins, gap included.
        assert!((screen_spread.left() - 50.0_f32).abs() < 1e-4_f32);
        assert!((screen_spread.right() - 750.0_f32).abs() < 1e-4_f32);
        let expected_top = (800.0_f32 - 140.0_f32 * expected_zoom) * 0.5_f32;
        assert!((screen_spread.top() - expected_top).abs() < 1e-4_f32);
        // Active page on the left, facing page on the right, separated by the scaled gap.
        let active_screen =
            egui::Rect::from_min_size(egui::pos2(fit.pan.x, fit.pan.y), page * fit.zoom);
        let facing_screen = egui::Rect::from_min_size(
            egui::pos2(
                fit.pan.x + left_active.facing_rect.min.x * fit.zoom,
                fit.pan.y,
            ),
            page * fit.zoom,
        );
        assert!(
            (facing_screen.left() - active_screen.right() - FACING_PAGE_GAP_PT * fit.zoom).abs()
                < 1e-4_f32
        );

        // With active index 1 the spread still occupies the same centered screen rect and the
        // active page lands exactly where the facing page was before the switch.
        let right_active = facing_spread_layout(1, 2, page);
        let fit2 = fit_content_in_canvas(canvas, right_active.spread_rect);
        assert!((fit2.zoom - expected_zoom).abs() < 1e-6_f32);
        let screen_spread2 = egui::Rect::from_min_size(
            egui::pos2(
                fit2.pan.x + right_active.spread_rect.min.x * fit2.zoom,
                fit2.pan.y + right_active.spread_rect.min.y * fit2.zoom,
            ),
            right_active.spread_rect.size() * fit2.zoom,
        );
        assert!((screen_spread2.left() - 50.0_f32).abs() < 1e-4_f32);
        assert!((screen_spread2.right() - 750.0_f32).abs() < 1e-4_f32);
        assert!((screen_spread2.top() - expected_top).abs() < 1e-4_f32);
        let active_screen2 =
            egui::Rect::from_min_size(egui::pos2(fit2.pan.x, fit2.pan.y), page * fit2.zoom);
        assert!((active_screen2.left() - facing_screen.left()).abs() < 1e-4_f32);
        assert!((active_screen2.right() - facing_screen.right()).abs() < 1e-4_f32);
    }

    #[test]
    fn facing_off_fit_preserves_the_original_single_page_math() {
        let canvas = egui::vec2(800.0_f32, 800.0_f32);
        let page = egui::vec2(100.0_f32, 140.0_f32);
        let fit = fit_content_in_canvas(canvas, egui::Rect::from_min_size(egui::Pos2::ZERO, page));
        // Original Fit Page: avail 700x700; zoom=min(7,5)=5 clamped to 4.0;
        // pan=((800-400)/2, (800-560)/2).
        assert_eq!(fit.zoom, 4.0_f32);
        assert_eq!(fit.pan, egui::vec2(200.0, 120.0));
    }

    #[test]
    fn facing_click_switch_keeps_both_pages_at_their_screen_positions() {
        let page = egui::vec2(100.0_f32, 140.0_f32);
        let viewport = CanvasViewport {
            pan: egui::vec2(12.0, -18.0),
            zoom: 1.5_f32,
            canvas_origin: egui::pos2(30.0, 40.0),
        };
        for active in [0usize, 1, 2, 3] {
            let before = facing_spread_layout(active, 4, page);
            let neighbor = before.neighbor.expect("paired spread has a neighbor");
            let old_active_screen = viewport.doc_rect_to_screen(before.active_rect);
            let old_facing_screen = viewport.doc_rect_to_screen(before.facing_rect);
            let after_view = CanvasViewport {
                pan: facing_switch_pan(viewport.pan, viewport.zoom, before.facing_rect),
                ..viewport
            };
            let after = facing_spread_layout(neighbor.page_idx, 4, page);
            // The clicked page becomes active at its previous screen position.
            assert_eq!(
                after_view.doc_rect_to_screen(after.active_rect),
                old_facing_screen
            );
            // The old active page becomes the facing page at its previous screen position.
            assert_eq!(
                after_view.doc_rect_to_screen(after.facing_rect),
                old_active_screen
            );
            // The opposite page now faces the newly active page on the other side.
            let opposite_side = if neighbor.side == FacingSide::Right {
                FacingSide::Left
            } else {
                FacingSide::Right
            };
            assert_eq!(
                after.neighbor,
                Some(FacingNeighbor {
                    page_idx: active,
                    side: opposite_side
                })
            );
        }
    }

    #[test]
    fn facing_hit_test_targets_only_the_facing_page_image() {
        let page = egui::vec2(100.0_f32, 140.0_f32);
        let viewport = CanvasViewport {
            pan: egui::vec2(10.0, 20.0),
            zoom: 2.0_f32,
            canvas_origin: egui::pos2(5.0, 6.0),
        };
        let layout = facing_spread_layout(0, 4, page);
        let facing_screen = viewport.doc_rect_to_screen(layout.facing_rect);
        let active_screen = viewport.doc_rect_to_screen(layout.active_rect);
        assert_eq!(
            facing_page_at_screen_pos(&viewport, &layout, facing_screen.center()),
            Some(1)
        );
        assert_eq!(
            facing_page_at_screen_pos(
                &viewport,
                &layout,
                facing_screen.center() - egui::vec2(1.0, 1.0)
            ),
            Some(1)
        );
        // The active page and the spine gap between the pages are not facing-page hits.
        assert_eq!(
            facing_page_at_screen_pos(&viewport, &layout, active_screen.center()),
            None
        );
        let gap_screen = egui::Rect::from_min_max(
            egui::pos2(active_screen.right() + 1.0, active_screen.top()),
            egui::pos2(facing_screen.left() - 1.0, active_screen.bottom()),
        );
        assert_eq!(
            facing_page_at_screen_pos(&viewport, &layout, gap_screen.center()),
            None
        );
        // Points outside both sheets (pasteboard) do not hit the facing page.
        assert_eq!(
            facing_page_at_screen_pos(
                &viewport,
                &layout,
                facing_screen.right_top() + egui::vec2(5.0, 5.0)
            ),
            None
        );
        // A single page or an unpaired final left page has no facing hit target, even though the
        // blank facing slot is drawn there.
        for layout in [
            facing_spread_layout(0, 1, page),
            facing_spread_layout(2, 3, page),
        ] {
            let slot = viewport.doc_rect_to_screen(layout.facing_rect);
            assert_eq!(
                facing_page_at_screen_pos(&viewport, &layout, slot.center()),
                None
            );
        }
    }

    #[test]
    fn natural_image_size_uses_source_dpi_and_clamps_preserving_aspect() {
        let (w, h) = natural_image_size_from_source(300, 150, 300.0_f32, 600.0_f32, 800.0_f32);
        assert!((w - 72.0_f32).abs() < 0.001_f32);
        assert!((h - 36.0_f32).abs() < 0.001_f32);

        let (fallback_w, fallback_h) =
            natural_image_size_from_source(100, 50, 0.0_f32, 600.0_f32, 800.0_f32);
        assert!((fallback_w - 75.0_f32).abs() < 0.001_f32);
        assert!((fallback_h - 37.5_f32).abs() < 0.001_f32);

        let (clamped_w, clamped_h) =
            natural_image_size_from_source(6000, 3000, 96.0_f32, 300.0_f32, 400.0_f32);
        assert!((clamped_w - 300.0_f32).abs() < 0.001_f32);
        assert!((clamped_h - 150.0_f32).abs() < 0.001_f32);
        assert!((clamped_w / clamped_h - 2.0_f32).abs() < 0.0001_f32);
    }

    #[test]
    fn picture_fill_frame_crop_is_centered_and_limited() {
        let (wide, clamped) = picture_fill_frame_crop(400.0, 200.0, 100.0, 100.0).unwrap();
        assert!(!clamped);
        assert!((wide.left - 0.25).abs() < 0.0001 && (wide.right - 0.25).abs() < 0.0001);
        assert_eq!(wide.top, 0.0);
        assert_eq!(wide.bottom, 0.0);

        let (tall, clamped) = picture_fill_frame_crop(200.0, 400.0, 100.0, 100.0).unwrap();
        assert!(!clamped);
        assert!((tall.top - 0.25).abs() < 0.0001 && (tall.bottom - 0.25).abs() < 0.0001);
        assert_eq!(tall.left, 0.0);
        assert_eq!(tall.right, 0.0);

        let (same, clamped) = picture_fill_frame_crop(300.0, 200.0, 150.0, 100.0).unwrap();
        assert!(!clamped);
        assert_eq!(
            (same.left, same.right, same.top, same.bottom),
            (0.0, 0.0, 0.0, 0.0)
        );

        let (extreme, clamped) = picture_fill_frame_crop(4000.0, 100.0, 100.0, 100.0).unwrap();
        assert!(clamped);
        assert!((extreme.left - 0.475).abs() < 0.0001 && (extreme.right - 0.475).abs() < 0.0001);
        assert!(picture_fill_frame_crop(0.0, 100.0, 100.0, 100.0).is_none());
    }

    #[test]
    fn picture_clip_bakes_a_shape_mask_and_removes_the_shape() {
        let dir = temp_test_dir("picture_clip");
        let source = dir.join("source.png");
        let project = dir.join("project.oxpub");
        image::RgbaImage::from_pixel(64, 64, image::Rgba([220, 35, 35, 255]))
            .save(&source)
            .expect("write source image");
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.current_project_path = Some(project.to_string_lossy().to_string());
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0].elements.insert(
            1,
            LayoutElement {
                id: 1,
                name: "Picture".to_string(),
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                rotation_deg: 0.0,
                opacity: 1.0,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::PictureFrame {
                    asset_name: "source.png".to_string(),
                    image_path: Some(source.to_string_lossy().to_string()),
                    effective_dpi: 300,
                    caption: String::new(),
                    alt_text: String::new(),
                    decorative: false,
                    fill: FillStyle::None,
                    stroke: StrokeStyle::default(),
                    corner_radius: 4.0,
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
            },
        );
        doc.pages[0].elements.insert(
            2,
            LayoutElement {
                id: 2,
                name: "Ellipse Clip".to_string(),
                x: 25.0,
                y: 25.0,
                width: 50.0,
                height: 50.0,
                rotation_deg: 0.0,
                opacity: 1.0,
                locked: false,
                visible: true,
                layer_id: 1,
                text_wrap: Default::default(),
                payload: ElementPayload::Shape {
                    kind: ShapeKind::Ellipse,
                    fill: FillStyle::None,
                    stroke: StrokeStyle::default(),
                    shadow: ShadowEffect::default(),
                },
                smart_connector: None,

                vector_path: None,
            },
        );
        doc.next_element_id = 3;
        app.doc = doc;
        app.selected_id = Some(2);
        app.selected_ids = [1, 2].into_iter().collect();
        assert!(app.clip_image_to_shape_candidate().is_some());
        app.clip_selected_image_to_shape();
        assert!(!app.doc.pages[0].elements.contains_key(&2));
        let ElementPayload::PictureFrame {
            image_path,
            effective_dpi,
            crop,
            color_mode,
            flip_h,
            flip_v,
            corner_radius,
            stroke,
            shadow,
            ..
        } = &app.doc.pages[0].elements[&1].payload
        else {
            panic!("picture frame should remain");
        };
        let saved = image_path.as_ref().expect("clipped image path");
        assert_ne!(saved, &source.to_string_lossy());
        assert_eq!(*crop, ImageCrop::default());
        assert_eq!(*color_mode, ImageColorMode::Original);
        assert!(!*flip_h && !*flip_v);
        assert_eq!(*corner_radius, 0.0);
        assert_eq!(stroke.width, 0.0);
        assert!(!shadow.enabled);
        assert!(*effective_dpi > 0);
        let (w, h, rgba) = crate::win32_media::load_image_bytes(saved).expect("saved image");
        assert_eq!((w, h), (64, 64));
        assert!(rgba[(32 * w + 32) * 4 + 3] > 200);
        assert_eq!(rgba[3], 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn new_shapes_use_neutral_default_fill_and_stroke() {
        let ElementPayload::Shape { fill, stroke, .. } = default_shape_payload(ShapeKind::Ellipse)
        else {
            panic!("expected shape payload");
        };
        assert_eq!(fill, FillStyle::Solid([242, 244, 247, 255]));
        assert_eq!(stroke.color, [55, 65, 81, 255]);
        assert_eq!(stroke.width, 1.25_f32);

        let ElementPayload::Shape { fill, stroke, .. } = default_shape_payload(ShapeKind::Line)
        else {
            panic!("expected shape payload");
        };
        assert_eq!(fill, FillStyle::None);
        assert_eq!(stroke.color, [55, 65, 81, 255]);
        assert_eq!(stroke.width, 1.25_f32);
    }

    #[test]
    fn drop_cap_moves_first_character_to_a_square_wrap_frame() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "Hello world"));
        app.doc = doc;
        app.selected_id = Some(1);
        assert!(app.apply_drop_cap_to_selection());
        let page = &app.doc.pages[0];
        let ElementPayload::TextFrame { text, .. } = &page.elements[&1].payload else {
            panic!("body frame");
        };
        assert_eq!(text, "ello world");
        let cap = page
            .elements
            .values()
            .find(|elem| elem.id != 1)
            .expect("drop cap frame");
        assert_eq!(cap.text_wrap.mode, TextWrapMode::Square);
        assert_eq!(cap.text_wrap.side, TextWrapSide::BothSides);
        let ElementPayload::TextFrame { text, style, .. } = &cap.payload else {
            panic!("drop cap text frame");
        };
        assert_eq!(text, "H");
        assert!(style.bold);
        assert!(style.font_size > TextStyle::default().font_size);
    }

    #[test]
    fn text_case_changes_the_selected_frame() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "Welcome to OLD case"));
        app.doc = doc;
        app.selected_id = Some(1);
        assert!(app.change_selected_text_case(crate::text_case::TextCaseMode::Title));
        let ElementPayload::TextFrame { text, .. } = &app.doc.pages[0].elements[&1].payload else {
            panic!("text frame");
        };
        assert_eq!(text, "Welcome To Old Case");
    }

    #[test]
    fn refresh_generated_tables_updates_toc_rows() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.text_styles.push(DocumentTextStyle {
            id: 1,
            name: "Heading 1".to_string(),
            style: TextStyle {
                font_size: 24.0_f32,
                bold: true,
                ..TextStyle::default()
            },
            based_on: None,
            overrides: TextStyleOverrides::default(),
            next_style_id: None,
        });
        let mut first_heading = text_element_for_test(1, "First Heading");
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut first_heading.payload
        {
            *paragraph_style_id = Some(1);
        }
        doc.pages[0].elements.insert(1, first_heading);
        doc.next_element_id = 2;
        app.doc = doc;
        assert!(app.insert_table_of_contents());
        let mut second_heading = text_element_for_test(3, "Second Heading");
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut second_heading.payload
        {
            *paragraph_style_id = Some(1);
        }
        app.doc.pages[0].elements.insert(3, second_heading);
        app.doc.next_element_id = 4;
        assert!(app.refresh_generated_tables());
        let table = app.doc.pages[0]
            .elements
            .values()
            .find(|elem| elem.name == "Table of Contents")
            .expect("generated TOC");
        let ElementPayload::Table { rows, cells, .. } = &table.payload else {
            panic!("expected table");
        };
        assert_eq!(*rows, 3);
        assert_eq!(cells[1][0], "First Heading");
        assert_eq!(cells[2][0], "Second Heading");
    }

    #[test]
    fn refresh_generated_content_before_save_updates_toc_without_undo_snapshot() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.text_styles.push(DocumentTextStyle {
            id: 1,
            name: "Heading 1".to_string(),
            style: TextStyle {
                font_size: 24.0_f32,
                bold: true,
                ..TextStyle::default()
            },
            based_on: None,
            overrides: TextStyleOverrides::default(),
            next_style_id: None,
        });
        let mut first_heading = text_element_for_test(1, "First Heading");
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut first_heading.payload
        {
            *paragraph_style_id = Some(1);
        }
        doc.pages[0].elements.insert(1, first_heading);
        doc.next_element_id = 2;
        app.doc = doc;
        assert!(app.insert_table_of_contents());
        let mut second_heading = text_element_for_test(3, "Second Heading");
        if let ElementPayload::TextFrame {
            paragraph_style_id, ..
        } = &mut second_heading.payload
        {
            *paragraph_style_id = Some(1);
        }
        app.doc.pages[0].elements.insert(3, second_heading);
        app.doc.next_element_id = 4;
        let undo_before = app.undo_stack.len();
        assert!(app.refresh_generated_content_before_save());
        assert_eq!(app.undo_stack.len(), undo_before);
        let table = app.doc.pages[0]
            .elements
            .values()
            .find(|elem| elem.name == "Table of Contents")
            .expect("generated TOC");
        let ElementPayload::Table { rows, cells, .. } = &table.payload else {
            panic!("expected table");
        };
        assert_eq!(*rows, 3);
        assert_eq!(cells[2][0], "Second Heading");
    }

    #[test]
    fn selection_touches_generated_content_for_generated_frame_names() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_table_direct(2, 2);
        let id = app.selected_id.expect("table selected");
        app.selected_ids = [id].into_iter().collect();
        app.doc.pages[0].elements.get_mut(&id).expect("table").name =
            "Table of Contents".to_string();
        assert!(app.selection_touches_generated_content());
        app.doc.pages[0].elements.get_mut(&id).expect("table").name = "Ordinary Table".to_string();
        assert!(!app.selection_touches_generated_content());
    }

    #[test]
    fn export_refresh_suppresses_noop_notification() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.status_notification = Some(("keep me".to_string(), Instant::now()));
        assert!(!app.refresh_generated_tables_for_export());
        assert_eq!(
            app.status_notification
                .as_ref()
                .map(|(message, _)| message.as_str()),
            Some("keep me")
        );
    }

    #[test]
    fn refresh_note_frames_updates_endnotes_and_page_footnotes() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnotes.insert(1, "First note".to_string());
        doc.endnotes.insert(2, "Second note".to_string());
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "See{#endnote:2}"));
        let mut page_notes = text_element_for_test(2, "Footnotes\n2. Old");
        page_notes.name = "Page Footnotes".to_string();
        doc.pages[0].elements.insert(2, page_notes);
        let mut endnotes = text_element_for_test(3, "Endnotes\nOld");
        endnotes.name = "Endnotes".to_string();
        doc.pages[0].elements.insert(3, endnotes);
        doc.next_element_id = 4;
        app.doc = doc;

        assert!(app.refresh_note_frames());
        let page_text = match &app.doc.pages[0].elements[&2].payload {
            ElementPayload::TextFrame { text, .. } => text,
            _ => panic!("page footnote frame"),
        };
        assert!(page_text.contains("1. Second note"));
        assert!(!page_text.contains("Old"));
        let endnotes_text = match &app.doc.pages[0].elements[&3].payload {
            ElementPayload::TextFrame { text, .. } => text,
            _ => panic!("endnotes frame"),
        };
        assert!(endnotes_text.contains("1. Second note"));
        assert!(endnotes_text.contains("2. First note"));
        assert!(!app.refresh_note_frames());
    }

    #[test]
    fn page_local_note_frames_restart_numbers_per_page() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnote_page_local_numbering = true;
        doc.endnotes.insert(2, "Second note".to_string());
        doc.endnotes.insert(5, "Fifth note".to_string());
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "A{#endnote:5}"));
        let mut page_notes = text_element_for_test(2, "Footnotes\n2. Old");
        page_notes.name = "Page Footnotes".to_string();
        doc.pages[0].elements.insert(2, page_notes);
        doc.pages[1]
            .elements
            .insert(3, text_element_for_test(3, "B{#endnote:2}"));
        let mut page_notes = text_element_for_test(4, "Footnotes\n2. Old");
        page_notes.name = "Page Footnotes".to_string();
        doc.pages[1].elements.insert(4, page_notes);
        doc.next_element_id = 6;
        app.doc = doc;

        assert!(app.refresh_note_frames());
        for (page_index, frame_id, expected) in [
            (0usize, 2u64, "1. Fifth note"),
            (1usize, 4u64, "1. Second note"),
        ] {
            let text = match &app.doc.pages[page_index].elements[&frame_id].payload {
                ElementPayload::TextFrame { text, .. } => text,
                _ => panic!("page footnote frame"),
            };
            assert!(
                text.contains(expected),
                "page {} text: {}",
                page_index,
                text
            );
        }
    }

    #[test]
    fn go_to_endnote_reference_selects_marker_page_and_element() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnotes.insert(2, "Second note".to_string());
        doc.pages.push(DocumentPage::new(2, "Page 2".to_string()));
        doc.pages[1]
            .elements
            .insert(3, text_element_for_test(3, "See{#endnote:2}"));
        doc.next_element_id = 4;
        app.doc = doc;
        assert!(app.go_to_endnote_reference(2));
        assert_eq!(app.doc.active_page_idx, 1);
        assert_eq!(app.selected_id, Some(3));
        assert_eq!(app.scroll_to_page_idx, Some(1));
        assert!(!app.go_to_endnote_reference(99));
    }

    #[test]
    fn renumber_endnotes_uses_first_reference_order() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnotes.insert(2, "Second note".to_string());
        doc.endnotes.insert(5, "Fifth note".to_string());
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "A{#endnote:5} B{#endnote:2}"));
        doc.next_element_id = 2;
        app.doc = doc;

        assert!(app.renumber_endnotes_by_reference_order());
        assert_eq!(app.doc.endnotes[&1], "Fifth note");
        assert_eq!(app.doc.endnotes[&2], "Second note");
        let ElementPayload::TextFrame { text, .. } = &app.doc.pages[0].elements[&1].payload else {
            panic!("text frame");
        };
        assert_eq!(text, "A{#endnote:1} B{#endnote:2}");
        assert!(!app.renumber_endnotes_by_reference_order());
    }

    #[test]
    fn cell_hyperlink_applies_to_the_selected_table_cell() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, table_element_for_test(1, 2, 2, 20.0, 100.0));
        app.doc = doc;
        app.table_cell_selection = Some(TableCellSelection {
            table_id: 1,
            anchor_row: 0,
            anchor_col: 0,
            focus_row: 0,
            focus_col: 0,
        });
        assert!(app.apply_cell_hyperlink_from_selection("https://example.com/cell"));
        let key = PublisherDocument::cell_hyperlink_key(1, 0, 0);
        assert_eq!(
            app.doc.cell_hyperlinks.get(&key).map(String::as_str),
            Some("https://example.com/cell")
        );
        assert!(app.remove_cell_hyperlink_from_selection());
        assert!(app.doc.cell_hyperlinks.is_empty());
    }

    #[test]
    fn divide_two_overlapping_rectangles_creates_three_regions() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        assert_eq!(ids.len(), 2);
        {
            let page = &mut app.doc.pages[0];
            let left = page.elements.get_mut(&ids[0]).expect("left rectangle");
            left.x = 0.0_f32;
            left.y = 0.0_f32;
            left.width = 100.0_f32;
            left.height = 100.0_f32;
            let right = page.elements.get_mut(&ids[1]).expect("right rectangle");
            right.x = 50.0_f32;
            right.y = 0.0_f32;
            right.width = 100.0_f32;
            right.height = 100.0_f32;
        }
        app.selected_ids.clear();
        app.selected_ids.insert(ids[0]);
        app.selected_ids.insert(ids[1]);
        app.selected_id = Some(ids[0]);
        assert!(app.divide_selected_paths());
        let page = &app.doc.pages[0];
        assert_eq!(page.elements.len(), 3);
        assert!(page
            .elements
            .values()
            .all(|elem| elem.vector_path.is_some()));
    }

    #[test]
    fn copying_and_pasting_symbol_instance_preserves_symbol_association() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Ellipse, "Ellipse");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        assert!(app.create_symbol_from_selection());
        app.copy_selected(None);
        assert!(app.clipboard_symbol_id.is_some());
        let json = serde_json::to_string(&app.clipboard_multi).expect("clipboard JSON");
        app.paste_clipboard_content(Some(json));
        let symbol_id = *app.doc.symbols.keys().next().expect("symbol");
        assert_eq!(app.doc.symbol_groups.len(), 2);
        assert!(app
            .doc
            .symbol_groups
            .values()
            .all(|value| *value == symbol_id));
    }

    #[test]
    fn renaming_symbol_updates_definition_and_keeps_instances() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Ellipse, "Ellipse");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        assert!(app.create_symbol_from_selection());
        let symbol_id = *app.doc.symbols.keys().next().expect("symbol");
        assert!(app.rename_symbol(symbol_id, "Brand Mark"));
        assert_eq!(app.doc.symbols[&symbol_id].name, "Brand Mark");
        assert_eq!(
            app.selected_symbol_instance().map(|(_, id)| id),
            Some(symbol_id)
        );
        assert!(!app.rename_symbol(symbol_id, "   "));
    }

    #[test]
    fn page_duplication_and_object_duplication_keep_symbol_instances_linked() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Ellipse, "Ellipse");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        assert!(app.create_symbol_from_selection());
        let symbol_id = *app.doc.symbols.keys().next().expect("symbol");

        app.page_duplicate(0);
        assert_eq!(app.doc.symbol_groups.len(), 2);

        app.doc.active_page_idx = 0;
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        app.duplicate_selected();
        assert_eq!(app.doc.symbol_groups.len(), 3);
        assert!(app
            .doc
            .symbol_groups
            .values()
            .all(|value| *value == symbol_id));
    }

    #[test]
    fn bulge_warp_expands_element_bounds_and_renormalizes_path() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        let id = app.selected_id.expect("selected shape");
        let before = app.doc.pages[0].elements[&id].rect();
        assert!(app.apply_selected_path_warp(
            crate::vector_warp::WarpMode::Bulge,
            20.0_f32,
            1.0_f32,
            4,
        ));
        let elem = &app.doc.pages[0].elements[&id];
        assert!(elem.width > before.width() || elem.height > before.height());
        let path = elem.vector_path.as_ref().expect("warped path");
        assert!(path
            .nodes
            .iter()
            .all(|node| (0.0..=1.0).contains(&node.x) && (0.0..=1.0).contains(&node.y)));
    }

    #[test]
    fn starter_character_styles_include_superscript_and_subscript() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        assert_eq!(app.add_starter_character_styles(), 7);
        let superscript = app
            .doc
            .character_styles
            .iter()
            .find(|style| style.name == "Superscript")
            .expect("Superscript starter");
        let subscript = app
            .doc
            .character_styles
            .iter()
            .find(|style| style.name == "Subscript")
            .expect("Subscript starter");
        assert_eq!(superscript.overrides.font_scale, Some(0.65_f32));
        assert_eq!(subscript.overrides.font_scale, Some(0.65_f32));
        assert!(superscript.overrides.baseline_shift_pt.unwrap_or(0.0) > 0.0);
        assert!(subscript.overrides.baseline_shift_pt.unwrap_or(0.0) < 0.0);
    }

    #[test]
    fn inserted_heading_links_heading_1_paragraph_style_for_toc() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_heading();
        let id = app.selected_id.expect("selected heading frame");
        let style_id = {
            let ElementPayload::TextFrame {
                paragraph_style_id,
                text,
                ..
            } = &mut app.doc.pages[0]
                .elements
                .get_mut(&id)
                .expect("heading")
                .payload
            else {
                panic!("heading text frame");
            };
            *text = "Intro".to_string();
            paragraph_style_id.expect("heading style link")
        };
        assert_eq!(
            app.doc
                .text_style_by_id(style_id)
                .map(|style| style.name.as_str()),
            Some("Heading 1")
        );
        let entries = publication::heading_entries(&app.doc);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Intro");
    }

    #[test]
    fn generate_all_page_footnotes_creates_missing_frames() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnotes.insert(1, "First note".to_string());
        doc.endnotes.insert(2, "Second note".to_string());
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "See{#endnote:1}"));
        let mut second_page = DocumentPage::new(2, "Page 2".to_string());
        second_page
            .elements
            .insert(2, text_element_for_test(2, "See{#endnote:2}"));
        doc.pages.push(second_page);
        doc.next_element_id = 3;
        app.doc = doc;

        assert!(app.generate_page_footnote_frames_all_pages());
        for (page_index, page) in app.doc.pages.iter().enumerate().take(2) {
            let frame = page
                .elements
                .values()
                .find(|elem| elem.name == "Page Footnotes")
                .expect("generated page footnote frame");
            let ElementPayload::TextFrame { text, .. } = &frame.payload else {
                panic!("page footnote text frame");
            };
            assert!(text.contains(if page_index == 0 {
                "1. First note"
            } else {
                "2. Second note"
            }));
        }
        assert!(!app.generate_page_footnote_frames_all_pages());
    }

    #[test]
    fn export_refresh_auto_creates_page_footnotes_when_enabled() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.endnotes.insert(1, "First note".to_string());
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "See{#endnote:1}"));
        doc.next_element_id = 2;
        app.doc = doc;
        app.print_setup_settings.auto_create_page_footnotes = true;
        assert!(app.refresh_generated_tables_for_export());
        assert!(app.doc.pages[0]
            .elements
            .values()
            .any(|elem| elem.name == "Page Footnotes"));
    }

    #[test]
    fn deleting_symbol_detaches_instances_and_keeps_elements() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Ellipse, "Ellipse");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        assert!(app.create_symbol_from_selection());
        let symbol_id = *app.doc.symbols.keys().next().expect("symbol");
        let element_count = app.doc.pages[0].elements.len();
        assert!(app.delete_symbol(symbol_id));
        assert!(app.doc.symbols.is_empty());
        assert!(app.doc.symbol_groups.is_empty());
        assert_eq!(app.doc.pages[0].elements.len(), element_count);
        assert!(!app.delete_symbol(symbol_id));
    }

    #[test]
    fn duplicating_symbol_creates_unique_definition() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Ellipse, "Ellipse");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        assert!(app.create_symbol_from_selection());
        let symbol_id = *app.doc.symbols.keys().next().expect("symbol");
        let template_len = app.doc.symbols[&symbol_id].elements.len();
        let new_id = app.duplicate_symbol(symbol_id).expect("duplicated symbol");
        assert_ne!(new_id, symbol_id);
        assert_eq!(app.doc.symbols.len(), 2);
        assert_eq!(app.doc.symbols[&new_id].elements.len(), template_len);
        assert_eq!(app.doc.symbol_groups.len(), 1);
        let names: std::collections::BTreeSet<_> = app
            .doc
            .symbols
            .values()
            .map(|symbol| symbol.name.clone())
            .collect();
        assert_eq!(names.len(), 2);
    }

    #[test]
    fn replacing_symbol_template_rebuilds_linked_instances() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Ellipse, "Ellipse");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        assert!(app.create_symbol_from_selection());
        let symbol_id = *app.doc.symbols.keys().next().expect("symbol");
        let first = app.doc.symbols[&symbol_id].elements[0].clone();
        assert!(app.replace_symbol_template(symbol_id, vec![first]));
        assert_eq!(app.doc.symbols[&symbol_id].elements.len(), 1);
        assert_eq!(app.doc.pages[0].elements.len(), 1);
        assert_eq!(app.doc.symbol_groups.len(), 1);
    }

    #[test]
    fn pasting_symbol_instance_imports_definition_into_another_document() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.insert_shape_direct(ShapeKind::Rectangle { corner_radius: 0.0 }, "Rectangle");
        app.insert_shape_direct(ShapeKind::Ellipse, "Ellipse");
        let ids: Vec<ElementId> = app.doc.pages[0].elements.keys().copied().collect();
        app.selected_ids = ids.iter().copied().collect();
        app.selected_id = Some(ids[0]);
        assert!(app.create_symbol_from_selection());
        app.copy_selected(None);
        assert!(app.clipboard_symbol_definition.is_some());
        app.doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        app.selected_id = None;
        app.selected_ids.clear();
        app.paste_clipboard_content(None);
        assert_eq!(app.doc.symbols.len(), 1);
        assert_eq!(app.doc.symbol_groups.len(), 1);
        let symbol_id = *app
            .doc
            .symbol_groups
            .values()
            .next()
            .expect("symbol linked");
        assert!(app.doc.symbols.contains_key(&symbol_id));
        assert_eq!(app.doc.symbols[&symbol_id].elements.len(), 2);
        assert_eq!(app.doc.pages[0].elements.len(), 2);
    }

    #[test]
    fn append_selected_text_to_index_terms_uses_first_nonempty_line() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        let mut doc = PublisherDocument::create_blank_document(PageFormat::A4Portrait);
        doc.pages[0]
            .elements
            .insert(1, text_element_for_test(1, "\n  Alpha  \nBeta"));
        app.doc = doc;
        app.selected_id = Some(1);
        let mut terms = "Existing".to_string();
        assert!(app.append_selected_text_to_index_terms(&mut terms));
        assert_eq!(terms, "Existing\nAlpha");
    }

    #[test]
    fn new_blank_document_uses_preferred_measurement_unit() {
        let ctx = egui::Context::default();
        let mut app = OxidePublisherApp::new_with_ctx(&ctx);
        app.show_recovery_prompt = false;
        app.studio_settings.default_unit_system = crate::units::UnitSystem::Millimeters;
        app.new_blank_document_with_preferences();
        assert_eq!(app.doc.unit_system, crate::units::UnitSystem::Millimeters);
    }
}

// ============================================================================
