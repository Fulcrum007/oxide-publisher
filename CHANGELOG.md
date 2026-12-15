# Changelog

## [1.4.2] — Multi-selection canvas resize (2026-12-15)

- **Dragging a resize handle with multiple objects selected now resizes every selected object**,
  not just the primary one. Multi-selections show one combined selection box with eight handles
  (no rotation stalk) around the union of the selected objects.
  - Dragging scales positions and sizes of all selected objects about the opposite side/corner,
    preserving their relative layout. **Aspect lock is honored:** when every selected editable
    object is aspect-locked (pictures default to locked), the whole selection scales uniformly;
    hold **Shift** before or during the drag to scale freely. Unlocked selections scale freely.
  - Rotated objects keep their rotation and scale their center and local size (uniform scaling
    is exact; free non-uniform scaling of a rotated object is necessarily approximate).
  - Table column widths/row heights follow the frame live; picture effective DPI is recomputed
    for every resized picture on release; preflight is re-audited once.
  - One undo step restores all affected objects (verified with Ctrl+Z); the selection remains
    active after the drag. Single-object handles/rotation behave exactly as before, and group
    selections scale as one unit on canvas.
  - Move-drag, click/Shift-click selection, marquee strict containment, crop mode and the
    topbar/inspector multi-edit paths are unchanged.
- Added tests for all handle anchors/scale factors (free and uniform, corner and edge, min-size
  clamp) and for scaling multiple objects, rotated elements and table tracks together.
- Live-verified with three picture frames: Select All → drag the combined bottom-right handle →
  all frames scale together from 1.7901 in to 2.2189 in; Ctrl+Z restores all three; clicking one
  frame returns the single-object handles and rotation stalk.

## [1.4.1] — Line-length / selection fix (2026-12-15)

- **Fixed lines, arrows and dimension lines becoming ~5× too long as soon as they were
  selected.** The topbar and Properties inspector use a 10 pt minimum for width/height, but
  line-like shapes are intentionally stored as a thin rotated rect (length × 2 pt). Reading
  that 2 pt thickness back into the editor clamped it to 10 pt; with the default aspect-ratio
  lock, the length was then multiplied by 5 (e.g. a 2.2 in drag became 11 in). Lines now use a
  1 pt editing floor and never use aspect-ratio locking; the 10 pt floor remains for area shapes.
- Line/arrow/dimension creation geometry was already start→release; new strokes now persist
  with exactly that length and direction. The creation frame also skips the selection/handle
  pass so the release point cannot start a resize on the brand-new element.
- Inserted left arrows, double-headed arrows and orthogonal connectors now use the same thin
  line geometry as straight lines/arrows (previously they were inserted as 100×100 squares).
- Added a regression test covering line-like minimum dimensions, ratio-lock exclusion and
  in-place dimension editing. Live-verified: a 2.20 in drag creates a 2.20 in line at 14.04°;
  line, vector arrow and inserted arrow all stay 2.08 in × 0.028 in (150 pt × 2 pt).

## [1.4.0] — "Clarity" design pass (2026-12-15)

### Design system
- Added a compact design system in `theme.rs`/`ui_kit.rs`: a 4 pt spacing rhythm, three corner
  radii, a seven-step type scale, semantic light/dark palette tokens (surfaces, accent-soft,
  on-accent ink, success/warning/danger, focus ring, disabled text) and contrast-tested text
  targets (WCAG 4.5:1 for secondary/semantic text, 7:1 for primary text).
- Bundled the Phosphor icon font (`egui-phosphor` for egui 0.27) and replaced the mixed
  emoji/Unicode tool rail, toolbar and dialog iconography with one consistent stroke family.
  Added a semantic `icons` module so icon choices are centralised.
- Added shared UI components: borderless icon buttons with hover/active/focus states and
  keyboard activation (Enter/Space), accessible labels and tooltips; primary/secondary/ghost/
  danger buttons; toolbar buttons; cards; inspector sections; badges; empty states; consistent
  dialog framing and right-aligned footer actions.
- Unified global egui visuals: neutral surfaces, soft selection fills, consistent control
  heights (28 pt), 8 px item spacing, floating scrollbars, calmer window chrome/shadows and a
  readable light/dark palette. Fixed dark mode's accent-on-accent contrast by using a dedicated
  on-accent ink token.

### Chrome and workflow
- Left tool rail now uses one coherent icon set; active tools use a restrained soft-accent chip
  instead of a saturated block.
- Contextual toolbar keeps its two-row structure, uses icon buttons and badges, and moves
  low-frequency trailing actions (opacity, front/back, lock, duplicate, delete) into a "More"
  overflow menu so row two fits at 1400 px without a third wrapped row.
- Sidebar tabs now use icon + label, equal-height soft-accent tabs; Inspector/Light/Dark toggles
  use icon buttons with tooltips.
- Properties inspector uses consistent icon section headers, readable typography, a clean empty
  state when nothing is selected, aligned field grids and shared primary/secondary buttons.
- Recovery, background-job progress, Data Merge & Batch Export and Spread Preview share the new
  dialog framing, typography, cards, badges and button hierarchy while preserving their
  mandatory/non-modal behavior and data-merge/spread semantics.
- Canvas context menus use the unified icon set; selection outline/handles, marquee, crop
  overlay, rulers and inline editor were tuned to the new tokens without changing hit-testing,
  crop, marquee or grid geometry.
- Menus use icon + label rows with shortcuts; primary actions have one accent treatment per
  surface.

### Integration fixes found during live verification
- Spread Preview cards are now width-constrained (`allocate_ui_with_layout`) so a right-aligned
  header row can no longer stretch each 440 px card to ~940 px and push the dialog off-screen.
- Page deck quick actions are compact icon buttons with tooltips, and header actions use the same
  icon-button hit targets, so the 316 px sidebar no longer squeezes "Delete" into a vertical
  one-character column; the tree of page actions is unchanged.
- Menu rows and kit buttons disable label wrapping (menus size to their longest row; wrapping
  rows move whole buttons instead of shrinking a label).
- Long status-bar notifications are truncated to the available width (full text in tooltip) so
  they cannot collide with the cursor readout/zoom controls; primary inspector sections
  (Transform, Text & Typography, Fill, Image Source, Table) default open.
- Added a headless regression test for fixed-width cards with right-aligned header rows.

### Verification
- 189 tests: palette contrast targets, installed design tokens, icon glyph integrity, UI-kit
  headless layout (including fixed-width cards), workflow helper tests, plus all existing
  canvas/model/PDF/print/state tests.
- Live-verified at 1900×1000 in light and dark, at 1400×900 in dark, and at 125% UI scale in dark
  (blank workspace): tool rail, menus, topbar rows, More overflow menu, inspector
  sections/empty state, pages/layers/print decks, Print Setup (both themes, scrolled actions),
  mandatory recovery prompt and restore, data merge empty/populated and export job progress,
  spread preview, and canvas selection chrome.

## [1.3.0] — Production Workflow release (2026-12-15)

### Background jobs and responsiveness
- Added a background job engine for PDF export, N-up export, data-merge batch export, background
  removal, and print spooling, with a progress window and Cancel. The UI no longer freezes while
  a large PDF or ONNX matte is being produced.
- Job results are applied on the UI thread with stale-target protection; cancelled/failed jobs
  leave no partial output files.

### PDF and prepress options
- Single-page PDF export now honors the Print Setup page range (all / custom / current previewed
  page).
- New PDF options: JPEG quality presets (Auto/Compact/High/Maximum), metadata (title/author/
  creator), and an experimental vector export path on Windows.
- PDFs include a `/Info` dictionary and correct Media/Crop/Trim/Bleed boxes in both raster and
  vector paths.
- New 2-up saddle-stitch Booklet layout mode with front/back side ordering, blank-page padding,
  printable creep, duplex guidance, and preview/PDF/print parity.
- Print diagnostics CLI (`oxide-diag print-diagnostics`) reports printers, drivers, device caps,
  printable area, DirectML/ONNX availability for the manual printer matrix.

### Text and preflight
- Shared text layout core for wrapping, explicit newlines, sequential column fill, auto-shrink,
  line height, alignment and justification. Canvas, preflight, GDI+ raster and vector PDF export
  all consume it (each with its own font metrics); raster line spacing now honors the layout
  factor and justified text follows the shared rules.
- Master-page overset is checked on every page after page-number/CSV token expansion (not only
  page 0); non-text master issues are reported once. Auto-shrink frames that cannot fit at 5 pt
  are now flagged.
- Fixed Print Setup's left pane scroll viewport collapsing to one row (which hid all controls
  below Print/Copies); all printer, paper, PDF quality/vector, Booklet, creep and export controls
  are visible and scrollable again.

### Workflow
- Multi-selection inspector: geometry, opacity, text style, fills/strokes, picture color/crop/
  flip, and table border/padding edits now apply to the whole selection; text content, table
  cells and image paths are never copied. One undo snapshot restores all edited elements.
- Marquee selection now selects an object only when it is fully enclosed by the selection
  frame (previously any intersection selected it). A group is selected only when all of its
  editable members are fully enclosed; locked/hidden members are ignored.
- Page rename dialog and drag-reorder in the Pages deck.
- Startup recovery prompt for an auto-saved session (mandatory Recover/Discard; autosave can no
  longer be silently overwritten or cleared before a choice is made).
- Data Merge dialog with CSV preview and batch export (one PDF per CSV row) into a `_merge`
  folder.
- Facing-page Spread Preview window (read-only) with previous/next navigation.
- Paste sanitization: externally pasted `LayoutElement` JSON is finite-checked, clamped and
  table/crop/column-normalized before it enters the document.
- Print Diagnostics and Open Crash Log/App Data menu entries.

### Performance and robustness
- Dirty-baseline and print-preview relevance caching to avoid serializing/hashing the whole
  document every frame.
- Settings loading tolerates a UTF-8 BOM; saved UI scale is verified at startup.
- Library crate split (`src/lib.rs`) so logic can be integration-tested headlessly; console
  diagnostics binary `oxide-diag`.
- CI: formatting, clippy `-D warnings`, unit/integration tests, dependency audit, coverage
  workflow (optional), release workflow with optional signing and Inno Setup installer.
- Security/dependencies: updated `serde_json` to 1.0.157 (RUSTSEC-2026-0649/0650/0659) and
  `url` to 2.5.9 (RUSTSEC-2026-0592). `.cargo/audit.toml` documents the single remaining
  advisory, a Unix-only `BROWSER` issue in `webbrowser` 0.8 pulled transitively by eframe 0.27;
  the Windows app does not expose URL opening and upgrading would require a major eframe
  upgrade. `cargo audit` exits 0 (unmaintained/yanked dependency warnings remain).
- Release packaging includes README, CHANGELOG and the print test matrix; zero-byte DirectML
  placeholders are removed and never shipped.

### Known limitations
- CMYK/ICC colour management, spot colours, PDF/X certification and embedded fonts are not
  implemented; the Windows vector path is experimental and uses base-14 font substitutes.
- Text layout still uses platform font metrics; canvas and GDI+/base-14 output can differ in
  glyph widths and line spacing.
- Booklet mode emits one side per page; duplex ("flip on short edge") is handled by the printer
  or manually. Creep is a linear per-sheet offset.
- Real printer hardware behavior requires the manual matrix in `docs/PRINT_TEST_MATRIX.md`.

## [1.2.7] — Review hardening

- Data integrity: load repair/save validation, schema versioning, atomic writes, autosave session
  recovery, unique IDs on z-order changes, accurate dirty tracking, undo clearing on open,
  undo/redo view preservation, page-selection fixes, flip-aware crop reset.
- PDF/print: Result-based exports, page boxes/bleed/crop marks, master content always included,
  gap-aware marks, text clipping and WinAnsi escaping, printable-area fit, driver-managed copies,
  imposed-sheet 1:1 setup, accurate notifications.
- UI: modal gating and stable close prompts, exit Save All, edit-session undo coalescing, toolbar
  wrapping, page-range status, preview invalidation, dark mode persistence, numeric guards.
- Win32/media/fonts: WIC GUIDs, TTC face indices, font validation, CSV parser, EXIF orientation,
  SVG external-href blocking, owner-aware dialogs, ShellExecute open, crash-hook guard.
- Canvas: crop panic elimination and rotated/flip crop correctness, line/arrow geometry, rotation
  stalk, rotated snapping, guide/inline-editor conflicts, locked/group handling, master rendering.
- 86 unit tests; clippy clean with `-D warnings`; git repository, README, CI, release package.
