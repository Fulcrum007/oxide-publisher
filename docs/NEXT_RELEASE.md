# v1.3 "Production Workflow" release — team interface contract

This file is the coordination contract for the v1.3 roadmap work. It is intentionally
explicit about names and types so parallel edits compile on the first integration pass.
The lead owns this file and `src/lib.rs` / `src/main.rs`; do not rename these interfaces
without messaging the lead.

## New modules

| Module | Owner | Purpose |
|---|---|---|
| `src/multi_edit.rs` | lead | Already implemented: inspector edit diff + propagation to selected elements. |
| `src/text_layout.rs` | model-core | Shared text wrapping/column/auto-fit layout core + metrics abstraction + tests. |
| `src/imposition.rs` | model-core | Booklet side ordering, creep, spread pairs. Pure functions + tests. |
| `src/jobs.rs` | state-persistence | Background job types/workers and event loop. |
| `src/print_diag.rs` | win32-unsafe | Default printer/driver/DEVMODE/caps + runtime diagnostics report. |
| `src/ui_workflow.rs` | workflow-ui | Recovery prompt, job progress/cancel window, data-merge dialog, spread preview. |

`src/lib.rs` already declares all of these and re-exports `jobs`, `print_diag`, `multi_edit`.

## App state fields (state-persistence adds, UI reads)

```rust
// Background jobs (types live in jobs.rs)
pub(crate) active_job: Option<BackgroundJobStatus>,
pub(crate) job_rx: Option<std::sync::mpsc::Receiver<JobEvent>>,
pub(crate) job_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,

// Recovery prompt
pub show_recovery_prompt: bool,
pub recovery_summary: String,

// Workflow dialogs
pub show_data_merge_dialog: bool,
pub show_spread_preview: bool,
pub spread_preview_idx: usize,
pub show_page_rename_dialog: bool,
pub page_rename_idx: usize,
pub page_rename_buffer: String,

// Data-merge context
pub csv_source_path: Option<String>,
```

`new()` initializes `show_recovery_prompt = app.autosave_available()` and fills
`recovery_summary` from the session/legacy autosave (count tabs/pages; never parse twice in a
panic-prone way). The prompt is mandatory: it has only Recover / Discard; close requests and
Escape are ignored while it is open, so autosave cannot be overwritten or deleted accidentally.

## App methods (state-persistence)

```rust
pub fn poll_jobs(&mut self, ctx: &egui::Context);      // call from update(); drains job_rx
pub fn cancel_active_job(&mut self);                   // sets cancel flag
pub fn job_active(&self) -> bool;                      // active_job.is_some()

pub fn page_reorder(&mut self, from_idx: usize, to_idx: usize);
pub fn export_pdf_to_file(&mut self, open_after: bool);        // starts async PDF job
pub fn export_nup_pdf_to_file(&mut self);                      // starts async N-up PDF job
pub fn print_nup_document(&mut self);                          // PrintDlg on UI thread, then async spool job
pub fn remove_bg_for_selected(&mut self, backdrop: IdBackdrop); // starts async ONNX job
pub fn start_csv_batch_export(&mut self);                      // starts async batch PDF job
```
The existing synchronous implementations may be moved into private helpers / `jobs.rs`.
`utils::atomic_write_file` (currently private in app.rs) should be `pub(crate)` or moved to
`jobs.rs` so workers can write atomically.

`poll_jobs` applies finished outcomes on the UI thread:
- PDF: notify success/failure, optionally open the file via `open_path_in_default_app`.
- ONNX: re-probe the output; if the target tab/element still exists, snapshot + replace the
  image (preserving crop/style) and notify; otherwise notify the saved file path.
- Batch merge: notify folder/files/failures and open the output folder.
- Print: notify sheets/copies or the spool warning.
- Always clear `active_job`/`job_rx`/`job_cancel`; request repaint.

PDF job options come from `PrintSetupSettings`: `pdf_jpeg_quality`, `pdf_vector`, page range
(`print_all_pages` / `page_range_text`), crop marks, print DPI, layout mode. Single-page
(`OnePagePerSheet`) export must honor the range (all / custom / current previewed page via the
existing "Current Previewed Sheet" button). N-up export uses sheet range.

## `jobs.rs` types (state-persistence; UI reads)

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind { PdfExport, Print, BackgroundRemoval, BatchMerge }

#[derive(Clone, Debug)]
pub struct BackgroundJobStatus {
    pub kind: JobKind,
    pub title: String,
    pub stage: String,
    pub current: usize,
    pub total: usize,
    pub cancellable: bool,
}

#[derive(Clone, Debug)]
pub enum JobOutcome {
    Pdf { path: String, open_after: bool, summary: String },
    Print { message: String },
    BackgroundRemoved { tab_idx: usize, elem_id: ElementId, master: bool, output_path: String, backdrop: IdBackdrop },
    Batch { folder: String, files: usize, failures: Vec<String> },
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum JobEvent {
    Progress { stage: String, current: usize, total: usize },
    Finished(JobOutcome),
}
```
Only one job at a time; starting another while active notifies "A background job is already
running". Cancel is an `Arc<AtomicBool>`; workers check between pages/sheets/rows/stages and
return `JobOutcome::Cancelled`. PDF/merge workers should write atomically and not leave a
partial final file.

## `pdf_export.rs` API (pdf-print)

```rust
#[derive(Clone, Debug)]
pub struct PdfExportOptions {
    pub jpeg_quality: Option<u8>,   // None = Auto (existing DPI-based 96/100)
    pub vector: bool,               // request vector builder even on Windows (experimental)
    pub page_indices: Option<Vec<usize>>, // single-page only; None = all pages
    pub metadata_title: Option<String>,
    pub metadata_author: Option<String>,
    pub metadata_creator: Option<String>,
}
impl Default for PdfExportOptions { ... } // quality None, vector false, indices None, metadata None

pub fn build_pdf_stream_with_options(
    doc: &PublisherDocument, include_crop_marks: bool, dpi: f32,
    opts: &PdfExportOptions,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<Vec<u8>, String>;

pub fn build_nup_pdf_stream_with_options(
    doc: &PublisherDocument, settings: &PrintSetupSettings,
    opts: &PdfExportOptions,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<Vec<u8>, String>;
```
Existing `build_pdf_stream(doc, marks, dpi)` and `build_nup_pdf_stream(doc, settings)` remain as
wrappers with default options, no cancellation, no-op progress. Progress callback gets
`(current, total, stage_label)`; call it once per page/sheet (and at start/end). Cancel checked
before each page/sheet; when cancelled return `Err("Cancelled".into())` (jobs maps to Cancelled).
Progress/cancel in vector builders too. Metadata: add a PDF `/Info` dictionary if any metadata is
present (raster + vector); keep tests verifying xref/trailer correctness.

Page selection for single-page export: `page_indices` filters rasterized and vector pages while
keeping original doc page indices for page numbering/CSV token expansion. Reject empty/out-of-
range selections.

### New `PrintSetupSettings` fields (model-core adds)
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PdfJpegQuality { #[default] Auto, Compact, High, Maximum }
// Auto = existing DPI-based; Compact=80; High=92; Maximum=100.
pub pdf_jpeg_quality: PdfJpegQuality,
pub pdf_vector: bool,
pub booklet_creep_pt: f32, // only used by Booklet
```
`PrintLayoutMode` gains `Booklet` (2-up saddle-stitch sides; each output page is one side;
front/back alternate; duplex handling is left to the printer/user, with UI text saying so).
`calculate_grid` for Booklet: `cols=2`, `rows=1`, `page_dim = doc.format`, centered on the
target sheet, `total_sheets = padded_pages / 2` where `padded_pages = ceil(pages/4)*4`.
`start_row/col` ignored. `imposition::booklet_sides(page_count)` returns:
```rust
pub struct BookletSide { pub sheet: usize, pub front: bool, pub left: Option<usize>, pub right: Option<usize> }
pub fn booklet_sides(page_count: usize) -> Vec<BookletSide>;
pub fn booklet_creep_offset(sheet: usize, total_sheets: usize, creep_pt: f32) -> (f32, f32); // (left_x_shift, right_x_shift); left +, right -
pub fn spread_pairs(page_count: usize) -> Vec<(usize, Option<usize>)>; // pairs for facing-page preview
```
Renderer (`render_sheet_layout_to_rgb`, vector N-up, image collection) must honor Booklet:
left/right tile maps to the ordered pages (blank when None), plus creep offsets. Booklet only
fits if `2*page_width` fits the sheet; validate in app (`ensure_print_job_fits_document`) and
show a clear error. UI should flip a portrait target to landscape when Booklet is selected (only
if the user just selected Booklet), and expose creep.

## `text_layout.rs` API (model-core)

```rust
pub trait TextMeasurer { fn measure_width(&self, text: &str, font_size: f32) -> f32; }
pub struct ApproxTextMeasurer { pub avg_char_width_em: f32 } // deterministic fallback
pub struct TextLayoutInput<'a> {
    pub text: &'a str,
    pub frame_width: f32,
    pub frame_height: f32,
    pub padding_pt: [f32; 4],
    pub columns: usize,
    pub column_gutter_pt: f32,
    pub font_size: f32,
    pub line_height_factor: f32,
    pub auto_shrink: bool,
}
pub struct TextLayoutLine { pub text: String, pub column: usize, pub x: f32, pub y: f32, pub width: f32, pub line_height: f32 }
pub struct TextLayoutResult { pub lines: Vec<TextLayoutLine>, pub font_size: f32, pub total_lines: usize, pub overflow: bool, pub max_lines: usize }
pub fn layout_text(input: &TextLayoutInput<'_>, measurer: &dyn TextMeasurer) -> TextLayoutResult;
```
Behavior: handle explicit `\n`; word wrap; break long words by character; sequential column fill
(fill each column top-to-bottom, then next column); `auto_shrink` binary-searches font size in
`[5, font_size]`; report `overflow` when text does not fit at the minimum/fitted size. Coordinates
are relative to the frame's top-left, after padding, with line-height `font_size * factor`.
Preflight's overset check uses this (with `ApproxTextMeasurer`) for normal and master pages.
Per-page master preflight: audit master text on every page (reporting `is_master=true` and the
actual `page_index`) so `{#page}`/CSV tokens cannot hide overset; non-text master issues are
reported once (page 0). `audit_page` may need a "text only" / "non-text only" pass split.
Canvas integration (canvas-ui): use the shared core for `fitted_text_font_size` and, where
practical, line breaking; coordinate with model-core before editing `text_layout.rs`.

## `multi_edit.rs` integration (panels-update + state-persistence)

Helpers available:
```rust
multi_edit::capture_selected_before(page, selected_ids, primary_id) -> Vec<(ElementId, LayoutElement)>
multi_edit::propagate_primary_edit(page, selected_ids, primary_id, before, after) -> usize
```
App should expose (state-persistence):
```rust
pub fn propagate_primary_edit_to_selection(&mut self, primary_id: ElementId, before: &LayoutElement, after: &LayoutElement, master: bool) -> usize;
pub fn push_selected_pre_edit_undo(&mut self, before: Vec<(ElementId, LayoutElement)>, master: bool);
```
UI topbar/sidebar: when `track_*_edit` and `selected_ids.len()>1`, capture the selected elements
before editing; after the panel, if the primary changed: propagate; then on
`edit_session_should_snapshot`, push one multi-element undo snapshot (fallback to the existing
single-element helper). This makes X/Y/W/H, opacity, text style, fills/strokes, picture color/
crop/flip and table border/padding apply to the whole selection. Update the "edits apply to
primary only" hints to say all selected are edited (different payload kinds still only get
geometry). Table cells/dimensions, text content and image paths are never copied.

## Page rename/reorder (app + panels-update)

App: `page_reorder(from,to)` (snapshot, move page, preserve active page identity, reset
selection, notify); fields above for the rename dialog. UI: Pages deck rename button (and Page
menu item) opens the modal; drag thumbnails to reorder (use `page_reorder` on drop) while keeping
the existing up/down buttons. Rename validates non-empty via the existing `page_rename`.

## Recovery prompt (workflow-ui + panels-update)

`DialogFlags` gains `recovery`, `page_rename`, `data_merge`, `spread_preview`; `dialog_flags`
maps the fields above; `any_dialog_flag` includes them; `cancel_top_dialog` ignores Escape for
`recovery` (must choose), cancels the others. `ui_workflow::render_workflow_windows(ctx)` draws:
- Recovery prompt (no `.open` close; Recover -> `recover_autosave()` then set false on success;
  Discard -> `clear_autosave()` + set false). Show `recovery_summary`.
- Job progress window when `active_job.is_some()` (title, stage, progress bar; if total==0 show
  spinner/"working"; Cancel -> `cancel_active_job()`); non-modal.
- Data merge dialog when `show_data_merge_dialog`: CSV headers/row count, first rows preview,
  output folder hint (`<csv parent>/_merge`, fallback `Documents/oxide_merge_<UTC timestamp>`),
  "Export one PDF per row" -> `start_csv_batch_export()`, close; state changes via fields.
- Spread preview when `show_spread_preview`: two-page facing preview around
  `spread_preview_idx`, Prev/Next, page labels; render pages at 96 DPI via
  `NativePageRasterizer::render_page_layout_to_rgb` and `ctx.load_texture` (cache in egui temp
  data keyed by doc/page hash if easy); close button.
`ui_update` calls `self.poll_jobs(ctx)` early and `self.render_workflow_windows(ctx)` after the
other dialogs. Job progress is not part of modal gating.

## Booklet/Spread UI (panels-update / workflow-ui)

- Print Setup layout ComboBox: add "Saddle-Stitch Booklet (2-up sides; print duplex)".
  Selecting it switches a portrait target paper to its landscape counterpart (once) and shows
  creep + a duplex/spine hint. Disable auto-grid/start-row/col controls for Booklet.
- Print/PDF/Print Setup buttons validate range and call app methods (no direct `build_*`).
- Spread preview: add View/Pages entry; sets `show_spread_preview = true` and
  `spread_preview_idx` from active page pair index. Workflow-ui draws it.

## Print diagnostics (win32-unsafe + lead)

`win32_media`/`print_diag`: `pub fn collect_print_diagnostics() -> String` — app/OS version,
DirectML.dll presence/version (it is a load-time import of the exe), default printer, printer
list, driver/port, DEVMODE capabilities (paper sizes, copies, orientation, printable area from
GetDeviceCaps), ONNX runtime status. `main.rs` supports `--print-diagnostics [--out <file>]`
(no window) and `--version`. Win11 System32 DirectML is present; installer checks it and tells
users where to get it. No 0-byte DirectML/dll placeholders in packages.

## Definition of done / verification

- `cargo check --all-targets`, `cargo test`, `cargo clippy --all-targets -- -D warnings`.
- New tests: multi_edit (done), text layout, per-page master overset, booklet ordering/creep/
  spread, PDF options/quality/page selection/metadata/progress/cancel, jobs state transitions,
  page reorder, paste sanitization, recovery state, CSV batch planning, print diagnostics parse.
- Live UI check where feasible (headless/temp profile) for progress window, recovery prompt,
  multi-select inspector, page rename/reorder, data merge dialog, booklet preview, spread preview.
- Hardware printer behavior remains a manual test matrix (`docs/PRINT_TEST_MATRIX.md`).
- Update README/CHANGELOG; bump to 1.3.0 for the release package; regenerate zip/installer.
