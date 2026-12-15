# Oxide Studio Publisher Pro 1.5.0

A native Windows desktop-publishing (DTP) and prepress application written in Rust with
`eframe`/`egui` 0.27, Win32/GDI+/WIC interop, and ONNX portrait background removal.

Version 1.5 "Productivity" adds document-wide **Find & Replace** (text frames, table cells,
master page, token-safe replacements), named **Text Styles**, **Select All by type** shortcuts,
**CSV import into tables**, and a local **Snippets & Custom Templates** library. Version 1.4.2
added multi-selection resizing: select several pictures/objects and drag the combined selection
handles to scale all of them together (proportional by default for locked pictures; hold Shift
for free scaling; one undo step). Version 1.4.1 fixed thin line/arrow/dimension-line creation
and selection. Version 1.4 "Clarity" is a design-system pass: one Phosphor icon language, a
contrast-tested light/dark palette, a 4 pt spacing/type scale, calmer surfaces, a two-row
contextual toolbar, consistent dialogs/buttons, an improved empty state, and unified menus. The
workflow features from 1.3 remain: background jobs with progress/cancel, PDF options and
saddle-stitch booklet layout, shared text layout, page rename/reorder, multi-selection
inspector edits, startup autosave recovery, CSV batch export, spread preview, printer
diagnostics, CI and release/installer tooling.

See [docs/DESIGN_SYSTEM.md](docs/DESIGN_SYSTEM.md) for tokens, components, accessibility targets
and the HIG/Fluent rationale.

## Features

- Vector drawing tools (shapes, lines/arrows, dimension lines, connectors), picture frames,
  multi-column text frames, tables, and rich fills/strokes/shadows.
- Dual rulers, draggable guides, column/row guides, baseline grid, zoom/pan, and snapping.
- Master page design, multi-page documents, Page thumbnails with rename + drag reorder, and a
  multi-tab workspace.
- Four prepress layers, alignment/distribution, grouping, rotation, picture cropping/flipping.
- Multi-selection inspector: geometry, opacity and matching-payload styles/fills apply to the
  whole selection with one undo step (groups keep primary-only editing; see limitations).
- **Find & Replace** (`Ctrl+F`, Edit menu): literal search across text frames and table cells on
  all pages and the master; Match case, Whole words, Current page only and Include master page
  options; result list with click-to-jump; Find Next/Previous; Replace and Replace All (one undo
  step each). `{#token}` placeholders are protected from partial edits.
- **Text Styles**: save the primary text frame's typography as a named document style, apply it
  to every selected text frame, update by saving under the same name, or delete it. Styles travel
  with the document, templates and packaged projects.
- **Select All submenu**: All Objects (`Ctrl+A`), Images (`Ctrl+Shift+I`), Text Frames
  (`Ctrl+Shift+T`), Shapes, Tables, Same Type as Primary and Active Layer; group-safe and
  restricted to editable objects. Select all images, then drag the combined handles to resize the
  whole set.
- **Table CSV import**: replace the selected table with a CSV file (header row included), growing
  rows/columns up to 512×512 while preserving the frame size, track weights and table styling.
- **Snippets & Custom Templates** (File/Insert → Templates & Snippets…): save the current
  selection as a reusable snippet (relative positions, groups and fresh IDs on insert), save the
  current document as a named template (also listed under File → New from Template), and delete
  entries. Stored locally under app data.
- Marquee selection is strict: an object is selected only when it is fully enclosed by the
  dragging frame; groups are selected only when all editable members are enclosed.
- v1.4 visual system: one Phosphor icon family, contrast-tested light/dark semantic palette,
  4 pt spacing/type tokens, tooltips + focus rings + keyboard-activatable icon buttons, two-row
  contextual toolbar with a "More" overflow menu, icon section headers, and consistent dialog
  framing/button hierarchy (see [docs/DESIGN_SYSTEM.md](docs/DESIGN_SYSTEM.md)).
- On-demand preflight: overset text, missing/low-DPI images, hairlines, bleed, master content
  checked per page after token expansion.
- N-up/step-and-repeat, sheet imposition, and a 2-up saddle-stitch **Booklet** layout mode with
  front/back ordering, blank padding, creep compensation, and preview/print/PDF parity.
- Windows printing (driver-managed copies, printable-area fit) and PDF 1.7 export with
  Media/Crop/Trim/Bleed boxes, crop marks, metadata, JPEG quality presets, page range, and an
  experimental vector export option.
- Background jobs with a progress/cancel window for PDF export, print spooling, background
  removal, and CSV batch export.
- Data merge: `{#column}` tokens, CSV preview with `Data Merge & Batch Export`, one PDF per row.
- Startup recovery prompt for an auto-saved multi-tab session (mandatory Recover/Discard).
- Read-only facing-page Spread Preview.
- Print Diagnostics and crash-log/app-data shortcuts, plus a console `oxide-diag` utility
  (`print-diagnostics`, `print-sample`, `export-pdf`).
- PNG/JPEG/WebP/SVG/TIFF/BMP/GIF input, HEIC through the installed Windows codec, EXIF orientation
  on the image-crate path, and ONNX portrait matting (`models/u2netp.onnx`).

## Requirements

- Windows 10/11 x64. The app and print/PDF engine are Windows-specific; a reduced vector fallback
  exists for non-Windows builds but is not the supported target.
- Rust stable (tested with 1.99.1) and the MSVC build tools.
- `ort` downloads/caches a prebuilt ONNX Runtime at build time (network or a warm cache is needed
  on a clean machine).
- **DirectML at runtime.** `oxide-studio-publisher.exe` and `oxide-diag.exe` statically link ONNX
  Runtime and import `DirectML.dll` (plus `dxgi.dll`/`d3d12.dll`) at load time; there is no
  separate `onnxruntime.dll`. Windows 11 supplies `C:\Windows\System32\DirectML.dll`. Windows 10
  needs the DirectML redistributable in System32 or beside the exe. The installer warns when
  System32 lacks DirectML. Never ship the zero-byte `DirectML.dll` placeholder or the debug
  symlink that `ort` creates in `target/`; `scripts/build-release.ps1` excludes them.
- Inference currently runs on ONNX Runtime's CPU provider (DirectML is a linked runtime
  dependency; background removal does not require a GPU).
- UI icons are bundled at build time via `egui-phosphor` 0.5 (MIT/Apache-2.0; Phosphor Icons
  MIT). The icon font is embedded in the executable; no runtime download is needed.

## Build, test, diagnostics, release

```powershell
cargo check --all-targets
cargo test                              # 238 unit tests at the time of writing
cargo clippy --all-targets -- -D warnings
cargo audit                             # patched serde_json/url; see .cargo/audit.toml
cargo build --release
cargo run --release                                  # launches the GUI (default-run)
cargo run --release --bin oxide-diag -- version     # console diagnostics binary
```

`oxide-diag` is a console binary that does not open a window:

```powershell
# Environment, DirectML/ONNX, default printer + printer list, driver/port, DEVMODE/device caps,
# paper sizes and printable area. Writes the report to a file as well.
.\target\release\oxide-diag.exe print-diagnostics --out print-diagnostics.txt

# Deterministic A4 test page (edge markers, colour bars, table, optional crop marks/vector).
.\target\release\oxide-diag.exe print-sample --output print-test.pdf --dpi 300 --crop-marks

# Headless export of a saved project (honours saved Print Setup, including N-up/Booklet).
.\target\release\oxide-diag.exe export-pdf --input project.oxpub --output out.pdf --dpi 300 --pages 1-3,5
```

Release packaging:

```powershell
.\scripts\build-release.ps1 -SkipChecks -Installer   # requires Inno Setup 6 for the installer
.\scripts\print-matrix.ps1                           # generates test PDFs + diagnostics for the manual matrix
```

The release workflow (`.github/workflows/release.yml`) builds the zip and Inno Setup installer on
a `v*` tag; signing runs only when `WINDOWS_CERT_PFX_BASE64` / `WINDOWS_CERT_PASSWORD` secrets are
configured. Without a certificate the artifacts are unsigned.

## Files and data

- `.oxpub` is plain JSON with `schema_version`; older files load through `serde(default)` and
  legacy page-range buffers are converted. New v1.3 fields and `Booklet` are not understood by
  pre-1.3 builds.
- On open the document is validated/repaired (finite numbers, unique IDs and groups, tables,
  layers/guides, element/table/crop bounds). `validate_for_save` runs before every write. External
  clipboard JSON for `LayoutElement`/arrays is sanitized: values are finite-checked and clamped,
  table/crop/column invariants are enforced, unknown layers are mapped, and >512 tables, >1000
  elements or non-finite values are rejected.
- Saves, autosaves, PDFs, batch files and diagnostics are written atomically where the destination
  is a file (temp sibling + sync + rename).
- Autosave is a multi-tab session under `%APPDATA%\OxideStudioPublisher` (fallback
  `%LOCALAPPDATA%`). On launch `Recover Unsaved Work?` is shown when an autosave exists; it must
  be answered with Recover or Discard, so the recovery data cannot be overwritten or silently
  deleted. Legacy `oxide_autosave.oxpub` recovery is supported as an untitled dirty document.
- Data merge batch output goes to `<CSV folder>\_merge` or
  `Documents\oxide_merge_<UTC timestamp>`; row files are `<stem>_row_0001.pdf` (reserved names
  sanitized). Cancel keeps already-written complete PDFs; no rollback is attempted.
- Settings, font cache, processed assets, clipboard assets, crash log and diagnostics live in the
  same app-data folder. Settings accept UTF-8/UTF-16 BOMs.
- v1.5 libraries: snippets are stored as `snippets/<name>.snippet.json` (normalized coordinates,
  element/group data, 500-element and 32 MiB caps); custom templates are full document JSON at
  `templates/<name>.oxpub` (64 MiB cap). Names are sanitized for Windows filenames and cannot
  escape those folders; corrupt entries are skipped in listings. Snippets keep image file paths
  as absolute/local paths, so moving the referenced images requires re-linking.
- Named text styles live in the document (`text_styles`, `serde(default)` for older files);
  `validate_for_save`/repair bound the list to 128 unique styles. They are frame-level snapshots,
  not linked paragraph/character styles.
- Packaging copies images into `<stem>_assets` with collision-free names and fails on missing
  sources; it does not retarget the live document.

## Print and PDF behavior

- Windows single-page and N-up PDFs render with GDI+ at the selected DPI (300/600), embed JPEG
  pages, and write Media/Crop/Trim/Bleed boxes. Any page/sheet failure aborts the export. A 200 MP
  raster cap returns a clear error instead of risking OOM.
- PDF options: JPEG quality (Auto/Compact/High/Maximum), metadata title/author/creator, page range
  (all/custom/current previewed page), crop marks, and an experimental **vector** builder
  (`Vector PDF` in Print Setup). Single-page export honors the page range; N-up/Booklet honor the
  side/sheet range.
- Crop marks reserve at least 18 pt bleed, fit that reserve, and interior N-up marks are limited
  by the available gutter. Zero-gutter sheets draw no interior marks.
- Master-page content is always included in print/PDF/preview/thumbnails; the "Show Master Page
  Items" control is canvas-view-only.
- Booklet is 2-up saddle stitch: each output side is one page (front/back alternate per physical
  sheet), pages are padded to a multiple of four, and left/right pages shift toward the spine by
  `sheet_index * creep`. Print duplex "flip on short edge" in the driver (or manually) and fold.
  The target sheet must fit two document pages (e.g., A3 landscape for A4 portrait pages).
- Printing runs `PrintDlg` on the UI thread and spools sheets in a background worker (one
  `StartDoc`, `AbortDoc` on cancel). The driver owns copies/collation
  (`PD_USEDEVMODECOPIESANDCOLLATE`), the sheet is scaled/centered into the actual printable area,
  and "Print to file" is disabled.
- Non-Windows PDF uses the base-14 vector fallback; non-Windows printing remains synchronous `lp`.

## Known limitations

- **Shared layout, not pixel-identical WYSIWYG.** Canvas, preflight, raster GDI+ and vector
  exporters now share `text_layout` line-breaking, explicit newlines, sequential columns, min/max
  auto-shrink, line-height and alignment/justify rules. Each uses different font metrics (egui,
  approx, GDI+, base-14), so line breaks and fitted sizes can differ near boundaries. Table cell
  text and the inline text editor still use their own layout. Raster justified decorations are
  drawn per word; vector uses base-14 substitutes, and unsupported WinAnsi glyphs become `?`.
  There is no full shared text-flow engine (linked frames, inline style runs, hyphenation).
- **v1.5 productivity scope.** These are deliberately frame-level/lightweight implementations:
  - **Text Styles** are named snapshots of a text frame's whole `TextStyle` (font, size, color,
    line height, alignment, bold/italic/underline/strike, outline, shadow, auto-shrink). They are
    not linked paragraph/character styles, do not style inline runs or table cells, and editing a
    frame after applying a style does not update the preset (save over the same name to update;
    rename = save under a new name and delete the old one). Applying replaces the text frame's
    whole style while preserving its text, columns, padding, geometry and overset state.
  - **Find & Replace** is literal (no regex/wildcards) and scans text-frame text and table cells
    only — not element names, layer names, CSV headers, CSV data outside tokens, or metadata.
    `{#token}` placeholders are protected from partial edits; a query that is exactly the full
    token may replace it deliberately. `Current page only` excludes the master page. Results do
    not auto-refresh while typing (Enter/Find buttons refresh); at most 10,000 hits are listed;
    Replace All does one pass per field and does not rescan its own output.
  - **Table CSV import** replaces the selected table's contents/row-column counts (header row
    becomes row 1), preserves the frame size and existing table styling, and re-weights tracks
    with a 4 pt minimum. It is not a merge/append, has no cell merge/split or multi-cell
    formatting/paste-TSV, no header auto-styling, caps at 512×512, and reads UTF-8 text up to
    32 MiB. Existing toolbar Add/Delete Row/Column controls still apply.
  - **Select All by type** operates on the active page (or master page in master view), includes
    only visible/unlocked editable objects, and expands groups so a group is never partially
    selected (so selecting all images may also include non-image members of a group that contains
    images). `Same Type` compares payload type and, for shapes, the shape kind.
  - **Snippets/custom templates** are local-only (no sharing/cloud, thumbnails or categories).
    Snippets store relative positions and group IDs, assign fresh IDs on insert at page centre,
    and keep picture paths as-is (absolute/local images still need to exist). Templates are full
    document snapshots and include named styles; previews are not generated. The Library dialog
    re-lists/validates files each frame (not cached for very large libraries).
  - **Still external/backlog after v1.5:** PDF/IDML/DOCX/RTF import, CMYK/ICC/PDF-X/embedded
    fonts, linked text frames/inline style runs/hyphenation, spellcheck, comments/review,
    versioned undo history, command palette/custom shortcuts, batch background removal/batch
    relink, per-row merge image tokens, multi-selection rotation, alt-drag duplicate/step-and-
    repeat, and editable group-level numeric transforms in the inspector.
- **No CMYK/ICC/PDF-X/XMP or embedded fonts.** PDF output is RGB. The vector path is experimental:
  base-14 fonts, raw uncompressed RGB images without alpha, limited gradients/shadows/opacity/
  shape/picture clipping and justified text; it is not a print-certified prepress path.
- **Booklet** is 2-up only (no 4-up signatures), one side per PDF/print page; duplex is external.
  Creep is a linear per-sheet offset. When creep overlaps halves, interior crop marks are
  suppressed and guides may overlap.
- **Printing hardware is not verified by CI.** Use `docs/PRINT_TEST_MATRIX.md`; the worker uses
  the PrintDlg-created HDC from another thread single-owner. If a driver rejects cross-thread DC
  use, a worker-side `CreateDCW` fallback is needed. Print dialog itself is intentionally modal.
- **Multi-selection inspector** propagates absolute geometry/opacity and matching-payload style/
  fill/crop/table-border/padding; text content, table cells/dimensions, image paths and identities
  are never copied. Any selection containing grouped objects stays primary-only to preserve the
  group's relative layout. Canvas drags and Arrange still transform the whole group.
- **Spread Preview is read-only**; editing is still single-page.
- **Preflight** flags unassigned/missing/unreadable picture frames, so placeholder templates show
  errors until filled. Master text is checked per page; non-text master issues once. Overset uses
  a 0.55-em approximate measurer for preflight and the shared 5 pt auto-shrink floor; a frame
  shorter than one line overflows non-empty text. Auto-shrink frames that cannot fit even at 5 pt
  are now reported.
- **Background removal** runs asynchronously on CPU; cancel is checked between load/resize/
  inference/composite/save (in-flight inference is not interruptible), and the generated PNG is
  re-probed before use. It takes the first ONNX output, caches a failed runtime init, and a cancel
  after successful output deletes the new file. HEIC/HEIF/RAW require installed Windows codecs;
  EXIF orientation applies only on the image-crate path (JPEG/TIFF/WebP), not WIC/GDI+.
- **SVG** external/relative `<image href>` reads are blocked (data URIs only); small SVGs are
  upscaled up to 4×, system fonts are loaded for `<text>`.
- **Data merge** uses `{#column}` tokens; there is no separate column-mapping UI. Batch rows use
  the current print range/options, PDF metadata uses the document title, and cancel leaves
  completed row PDFs.
- **Performance:** dirty tracking caches the content baseline; print preview and spread preview
  still recompute per-page hashes each frame, and undo snapshots clone the whole document (40
  entries). Very large documents (100+ pages) and 600 DPI exports can be slow; exports/prints are
  cancellable between pages/sheets.
- **Distribution:** no auto-updater; no code-signing certificate is included; hardware printer
  behavior and installer execution on a clean Windows 10 machine remain manual release checks.
  `oxide-diag` also imports DirectML, so on a Windows 10 machine without DirectML neither binary
  starts (the installer warns).
- No license file is currently present in the repository; licensing is up to the project owner.
