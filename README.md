# Oxide Studio Publisher Pro 1.7.0

A native Windows desktop-publishing (DTP) and prepress application written in Rust with
`eframe`/`egui` 0.27, Win32/GDI+/WIC interop, and ONNX portrait background removal.

Version 1.6 "Typography & Tables" adds a real **rich-text engine** with threaded/auto-flowing
text frames, linked paragraph styles, character styles and inline style runs, English
hyphenation, and offline **Windows spellcheck** (the built-in Windows Spell Checking service, no
bundled dictionary). It also upgrades tables with **clipboard TSV/CSV paste**, **multi-cell
formatting**, **merge/split cells**, and **auto-fit rows/columns**. Version 1.6.1 makes threaded
editing follow the caret: typing at the end of one linked frame continues in the next linked
frame, and the fit/overset check always uses the whole frame chain. Version 1.7.0 adds
Publisher-style **overflow linking**: click the overflow "…" indicator on a story's last frame to
get a paint-bucket pointer, then click an existing text frame to thread into it or click blank
page to create a new linked frame that receives the overflow. Version 1.5 "Productivity"
added document-wide Find & Replace, named Text Styles, Select All by type, CSV import into
tables and a local Snippets & Custom Templates library. Version 1.4.2 added multi-selection
resizing, 1.4.1 fixed thin line/arrow/dimension-line creation and selection, and 1.4 "Clarity"
introduced the design system (Phosphor icons, contrast-tested light/dark palette, 4 pt spacing,
two-row contextual toolbar, unified dialogs and menus). Background jobs with progress/cancel,
PDF options and saddle-stitch booklet layout, shared text layout, page rename/reorder,
multi-selection inspector edits, startup autosave recovery, CSV batch export, spread preview,
printer diagnostics, and CI/release tooling remain.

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
- **Threaded text frames**: select two or more text frames (top-to-bottom, left-to-right) and
  choose Text Flow → Thread Selected Frames. Text flows automatically from the head frame through
  each continuation frame; only the final frame can report overset. Unlink breaks the chain and
  keeps the story text in the head frame. Flow links are repaired/validated on load and save.
- **Frame-following story editing**: while editing a threaded story, the inline editor follows the
  caret into whichever linked frame holds it. Typing that fills the current frame continues in
  the next linked frame automatically (caret and editor jump forward with the text); editing
  mid-story keeps the caret in that frame and reflows later frames. Fit/overset stays chain-wide,
  so a story is not overset while any linked frame still has room.
- **Publisher-style overflow linking ("…" → paint bucket)**: an overflowing story's last frame
  shows a clickable red "…" indicator at its bottom-right. Click it (or the indicator on any
  overflowing final frame) and the pointer becomes a paint-bucket cursor with a hint bar:
  - **Click an existing standalone text frame** and it is linked after the story tail; the
    overflow flows into it. If the target already contains text, that text is appended to the
    story end with a paragraph break (as Publisher joins text boxes).
  - **Click blank page** and a new linked text frame is created at that point, using the
    overflowing frame's width and a minimum 180 pt height, clamped inside the page; the overflow
    immediately appears in it and the new frame is selected.
  - Hovering a target text frame outlines it; hovering blank page ghosts the frame that a click
    would create. **Esc** cancels; clicking the same source frame, an already-linked frame, or a
    locked/hidden target keeps the mode armed and explains why. The mode is one undo step and
    clears on selection change, page switch, or editing.
  - The existing **Thread Selected Frames** command remains for linking pre-existing frames in
    bulk; Unlink still breaks a chain.
- **Linked paragraph styles & character styles**: save the primary text frame's typography as a
  named paragraph style, apply it to selected story heads, update linked frames by saving under
  the same name, or detach/delete it. Add starter character styles (Strong, Emphasis, Underline,
  Accent, Strong Accent), capture a selection's formatting as a new character style, and
  apply/clear inline style runs to selected text. Character runs follow typing, replacements and
  pasted content, stay aligned to UTF-8 character boundaries, and travel in `.oxpub`/templates.
- **Hyphenation**: optional English hyphenation per story (embedded en-US Knuth–Liang patterns,
  offline). Soft hyphens in text are always honoured. Canvas, preflight and both export paths use
  the same rich/threaded layout engine.
- **Spellcheck**: Edit → Spellcheck… (`F7`) scans text frames, table cells and the master page
  with the offline **Windows Spell Checking** service (no bundled dictionary). Jump to an issue,
  pick a suggestion, then Change / Change All / Ignore / Ignore All; Change All only rewrites
  occurrences the scanner flagged, so URLs, paths and `{#tokens}` are left untouched. The dialog
  reports clearly when the Windows language/spell-checking service is unavailable.
- **Select All submenu**: All Objects (`Ctrl+A`), Images (`Ctrl+Shift+I`), Text Frames
  (`Ctrl+Shift+T`), Shapes, Tables, Same Type as Primary and Active Layer; group-safe and
  restricted to editable objects. Select all images, then drag the combined handles to resize the
  whole set.
- **Table CSV import & clipboard paste**: replace the selected table with a CSV file, or paste a
  TSV/CSV grid from the clipboard starting at the active cell. Both grow rows/columns (up to
  512×512), keep the frame/track geometry and reset overlapping merges/formats.
- **Table upgrades**: Shift+drag across cells to select a range; merge and split cells; format
  multiple cells at once (bold, italic, underline, fill, text colour, left/centre/right
  alignment, clear formatting); auto-fit columns to their content and rows to wrapped text.
  Merged cells, per-cell formats and merged-cell editing/rendering work on canvas and in raster
  and vector PDF export.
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

# Offline Windows spellcheck on text, a UTF-8 text file, or a saved project (same scanner as F7).
.\target\release\oxide-diag.exe spellcheck "This is teh test."
.\target\release\oxide-diag.exe spellcheck-project --input project.oxpub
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
- Linked paragraph styles live in `text_styles` (128-style cap); character styles live in
  `character_styles` (64-style cap); text frames carry `paragraph_style_id`, inline `runs`,
  `hyphenate`, and `flow_prev`/`flow_next`; tables carry normalized `merged_cells` and
  `cell_formats`. All new fields use `serde(default)`, so pre-1.6 documents load unchanged.
  Repair/validation clip runs to UTF-8 boundaries, resolve overlapping runs last-wins, break flow
  cycles/bad links, normalize merges and drop invalid formats; old style references are unlinked
  on delete and reconciled when pasting snippets or elements from another document.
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

- **Shared layout, not pixel-identical WYSIWYG.** Canvas, preflight and both PDF exporters share
  the rich/threaded story engine for frames with character runs, hyphenation or flow links, and
  the legacy `text_layout` core for plain single frames. Each backend uses different font metrics
  (egui, approx, GDI+, base-14), so line breaks and fitted sizes can differ near boundaries. Raster
  rich text is drawn span-by-span, so measured-versus-rendered word gaps can be wider than on
  canvas; vector export substitutes base-14 fonts and turns unsupported WinAnsi glyphs into `?`.
  Table cell text is single-line (clipped) and uses its own wrapping estimate for auto-fit.
- **Typography & table scope (v1.6).** These are intentionally focused implementations:
  - **Paragraph styles** are linked to story heads through `paragraph_style_id`. Saving a style
    updates linked frames; continuation frames always follow their head frame, so applying a
    paragraph style to a continuation is not offered (select the head). Style definitions are
    whole-`TextStyle` snapshots (no inheritance, next-style or nested styles), and deleting a
    style unlinks its frames. **Character styles** override the seven character fields (family,
    size, colour, bold, italic, underline, strikethrough) and are stored as UTF-8 byte-range runs
    on the story head; runs follow typing, Find/Replace and spellcheck edits. A text selection
    remains usable for Inspector Apply/Capture after the inline editor closes; changing another
    selection or the text clears/invalidates it. There is no character-style editor for existing
    styles beyond capture/delete, and runs are repaired (clipped/last-wins) rather than rejected.
  - **Threaded frames** link only within one page (or the master page) and follow selection order
    top-to-bottom then left-to-right; the story lives on the head frame. A continuation frame must
    have empty text/runs. Unlink breaks links; **deleting the head frame discards the story text**
    (Undo restores it) — unlink first if you want to keep the text. Linked frames do not flow
    across page boundaries automatically.
  - **Frame-following inline editing** maps the caret's raw story byte offset to the linked frame
    that holds it and anchors the editor there; at end-of-story the editor follows the last frame
    that contains text, so typing crosses into the next frame as soon as the prior one is full.
    Stories containing `{#token}` placeholders stay anchored in the head frame because rich-layout
    offsets are into expanded text. Editor text is plain (runs/hyphenation are not previewed in
    the overlay), so when rich layout breaks lines differently (runs, hyphenation, or frames with
    different widths) the overlay can briefly show the boundary line twice while editing; the
    committed layout is exact. Double-click opens the editor at the story end; click inside the
    editor to move to another position.
  - **Overflow linking** works within the current page (or master page); linking to a frame on
    another page, or to a frame already linked to a different story, is refused with a status
    message. The "…" indicator exists only while the final frame actually overflows; to add an
    empty frame to a story that fits, use Thread Selected Frames or resize the last frame shorter.
    Clicking blank page creates a frame with the source frame's width and a minimum height of
    180 pt (clamped inside the page) — resize/move it afterwards for a custom shape. Clicking a
    non-text object is treated as blank page and places the new frame over it. Linking a
    non-empty target keeps its character-style runs (valid IDs) but adopts the head frame's
    paragraph/text style and joins with a paragraph break; the target's old paragraph style is
    not preserved.
  - **Hyphenation** is English (en-US embedded patterns) only; dictionary breaks apply to
    all-alphabetic words of at least 5 characters with at least 2 characters on each side, and
    soft hyphens (U+00AD) are always honoured. It is a paragraph/story switch, not per-word
    exception management; auto-shrink applies to single-frame rich stories only.
  - **Spellcheck** requires the Windows Spell Checking service and an English language pack; it is
    offline and uses no bundled dictionary. Non-ASCII words (including curly-apostrophe
    contractions) are intentionally not submitted because the underlying wrapper slices
    suggestions with UTF-16 indices. URL/e-mail/path/bare-domain and `{#token}` protection is
    heuristic. Change All rewrites only the occurrences present in the issue list (so protected
    spans are preserved); Ignore/Ignore All and suggestions are session-only and not persisted.
  - **Table upgrades**: merges are rectangular, non-nested, resolved largest-area-wins, and
    overlapping/normalized on load/save; covered cells keep empty text and lose their formats.
    Pasting/importing or adding/deleting rows/columns adjusts or clears merges/formats as needed;
    Auto-fit columns/rows use the 11 pt/1.25 line-height estimate and the 0.55-em char-width
    estimate, so treat results as a starting point. Cell formatting covers bold/italic/underline,
    text colour, fill and horizontal alignment (no per-cell font, border, padding or vertical
    alignment), applies to selected visible cells, and is rendered on canvas plus raster/vector
    PDF. Merged-cell editing maps clicks to the top-left cell; sequential Tab/Enter navigation
    still walks row-major physical cells.
  - **Find & Replace** is literal (no regex/wildcards) and scans text-frame text and table cells
    only — not element names, layer names, CSV headers, CSV data outside tokens, or metadata.
    `{#token}` placeholders are protected from partial edits; a query that is exactly the full
    token may replace it deliberately. `Current page only` excludes the master page. Results do
    not auto-refresh while typing (Enter/Find buttons refresh); at most 10,000 hits are listed;
    Replace All does one pass per field and does not rescan its own output.
  - **Snippets/custom templates** are local-only (no sharing/cloud, thumbnails or categories).
    Snippets store relative positions and group IDs, assign fresh IDs on insert at page centre,
    and keep picture paths as-is (absolute/local images still need to exist). Templates are full
    document snapshots and include paragraph/character styles; previews are not generated.
  - **Select All by type** operates on the active page (or master page in master view), includes
    only visible/unlocked editable objects, and expands groups so a group is never partially
    selected (so selecting all images may also include non-image members of a group that contains
    images). `Same Type` compares payload type and, for shapes, the shape kind.
  - **Still external/backlog after v1.6:** PDF/IDML/DOCX/RTF import (editable import was
    deliberately dropped in favour of native text/table work), CMYK/ICC/PDF-X/embedded fonts,
    comments/review, versioned undo history, command palette/custom shortcuts, batch background
    removal/batch relink, per-row merge image tokens, multi-selection rotation, alt-drag
    duplicate/step-and-repeat, and editable group-level numeric transforms in the inspector.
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
  errors until filled. Master text is checked per page; non-text master issues once. Rich/threaded
  frames are preflighted with the same story engine as canvas/export (only the final frame of a
  chain can report overset); plain frames use the 0.55-em approximate measurer. A frame shorter
  than one line overflows non-empty text, and auto-shrink frames that cannot fit even at 5 pt are
  reported.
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
