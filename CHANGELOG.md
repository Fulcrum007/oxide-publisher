# Changelog

## [1.191.0] — Cutting bleed for tiled layouts (2027-01-02)

- Added an optional per-side **Cutting bleed** under Print & Multi-Up Layout
  Setup → Layout Options for Multiple Copies, Multiple Pages, and Mixed-size
  tiles. Default is 0; quick-set buttons provide 1 mm and 0.
- At 1 mm per side, a final 86 × 54 mm tile prints as 88 × 56 mm while the
  final trim size, cut borders, and crop marks remain 86 × 54 mm.
- Tiles are packed by their enlarged printed footprint, so gaps apply between
  printed bleed edges and neighboring bleed areas never overlap. Sheet capacity
  may drop (for example, 1×1 on PVC ID Sheet goes from 77 to 60 tiles).
- Artwork that fills a tile scales uniformly to cover the enlarged footprint;
  letterboxed Fit tiles keep their fit. One-page and Booklet layouts are
  unchanged.
- Preview, Windows print, N-up vector PDF, and raster PDF use the same
  bleed geometry.
- 925 tests pass; fmt/clippy clean.

## [1.190.0] — Actual-size Windows printing (2026-12-31)

- Removed Windows print fit-to-printable-area scaling. Sheets now print at
  actual size (1:1), sized from the printer's device DPI and centered on the
  physical page.
- Forced DEVMODE `DM_SCALE` to 100% before and after the native print dialog so
  driver presets or dialog changes do not shrink output.
- The `[scaled to fit printable area]` status is gone. If the selected sheet
  extends into the printer's unprintable margins, sheet edges may clip and the
  job status reports `[actual size; printer margins may clip sheet edges]`.
- Print Preview, PDF, N-up, Booklet, and Mixed-size tile geometry are unchanged
  and remain at their exact point dimensions.
- Target-sheet/document fit messages now show dimensions in the document's
  selected unit instead of always using inches.
- 920 tests pass; fmt/clippy clean.

## [1.189.1] — PVC ID Sheet landscape stays named (2026-12-31)

- Added a paired **PVC ID Sheet Landscape (300 × 200 mm)** page format.
- In Print & Multi-Up Layout Setup, choosing Landscape for PVC ID Sheet now
  selects the named landscape preset instead of switching to Custom Size.
- Page Setup, the target-sheet list, booklet rotation, Auto-Yield orientation
  comparison, and printer custom-form fallback recognize both PVC ID Sheet
  orientations.
- 917 tests pass; fmt/clippy clean.

## [1.189.0] — PVC ID Sheet page size (2026-12-31)

- Added **PVC ID Sheet (200 × 300 mm)** to Page Setup and to the Print & Multi-Up
  Layout Setup target sheet list.
- Added matching custom-dimension naming, portrait/landscape rotation support,
  page-setup normalization for existing 200 × 300 mm custom documents, booklet
  target rotation, Auto-Yield orientation comparison, and custom printer-form
  fallback for the new size.
- 916 tests pass; fmt/clippy clean.

## [1.188.1] — Correct built-in Rush ID Combo C label (2026-12-30)

- Renamed the built-in Rush ID Combo C template from "4pcs 2x2" to
  "4pcs Passport + 6pcs 1x1" so its menu label, document title, and tooltip match
  the saved 4 × 35×45 mm Passport + 6 × 1×1 tile mix.
- Layout, margins, gaps, and print setup are unchanged.
- 916 tests pass; fmt/clippy clean.

## [1.188.0] — Built-in Rush ID templates (2026-12-30)

- Added six embedded Rush ID sheet templates under **File → New → Rush ID Templates**:
  1×1 (3R, 8 copies), 2×2 (5R, 6 copies), Passport 35×45 mm (5R landscape, 8 copies),
  and Combos A (3R), B (5R), and C (4R).
- Each preset opens as a new document with the saved sheet layout, margins, gaps,
  crop marks, and a replaceable embedded sample portrait; no `%APPDATA%` image paths
  or local custom-template files are required.
- Corrected stale document titles, normalized duplicate mixed-tile specs into copy
  counts, and added the sample photo inside each `.oxpub` container.
- Added a built-in template load test covering print setup, tile counts, mixed layout
  calculation, and extracted embedded images.
- 916 tests pass; fmt/clippy clean.

## [1.187.0] — Tighter mixed-size tile packing (2026-12-30)

- Replaced the shelf/row packer for mixed-size tiles with a skyline bottom-left packer.
  Short tiles, including 1×1, now tuck into gaps alongside larger tiles instead of
  starting centered lone rows.
- The used block is centered on each sheet; margins, gaps, Passport auto-crop, and
  multi-sheet behavior are preserved.
- Added a regression test for a 5R landscape passport + 1×1 mix (one sheet, no overlaps,
  final 1×1 tucked against the block edge).
- 915 tests pass; fmt/clippy clean.

## [1.186.0] — Passport auto-crop (2026-12-30)

- The **Passport** quick-add tile now enables **Fill** automatically, so a 1×1 or 2×2
  source page is center-cropped to fill the 35×45 mm passport frame.
- Existing saved 35×45 mm tiles are migrated to Fill once. After that migration, an explicit
  Fill-off choice is preserved.
- Auto-crop is centered fill cropping, not face detection.
- Added preset and migration regression tests.
- 914 tests pass; fmt/clippy clean.

## [1.185.0] — Correct Passport tile preset (2026-12-30)

- Replaced the incorrect 2×2 "Passport" quick-add tile with separate **1×1**,
  **2×2**, **Passport (35×45 mm, Philippine standard)**, and **Custom** presets.
- Added preset dimension constants and a regression test for the physical sizes.
- 912 tests pass; fmt/clippy clean.

## [1.184.0] — Mixed-size tile layout (2026-12-29)

- Added **Mixed-size tiles (Rush ID / photo sheet)** to Print & Multi-Up Layout Setup.
  Each tile type has its own source page, physical width/height, copy count, and Fit/Fill
  behavior; quick-add presets create 1×1, 2×2/Passport, and Custom tiles.
- Tiles are sorted tallest-first and packed into automatically centered rows on one or
  more sheets using the configured margins and gaps. Supports up to 64 tile types, 999
  copies each, 10,000 total placements, and 0.25–120 in per side.
- Print Preview, Windows printing, and raster PDF share the same mixed placement.
  Vector/tagged PDF and PDF bookmarks/links are disabled for mixed mode on Windows in
  this release; non-Windows mixed PDF is rejected. Existing uniform N-up and booklet
  modes are unchanged.
- Per-tile manual positioning and rotation are not included in this first release.
- Added layout, packing, repair, serialization, raster rendering, and PDF regression
  tests.
- 911 tests pass; fmt/clippy clean.

## [1.183.0] — Compact tab-close prompt (2026-12-29)

- The **Save Changes Before Closing?** prompt now starts at its content height instead
  of egui's 420 pt default, removing the large blank area above its buttons in
  full-screen and normal windows.
- 906 tests pass; fmt/clippy clean.

## [1.182.0] — Measurements follow selected unit (2026-12-28)

- Print & Multi-Up custom sheet width/height, duplex registration offsets, booklet creep,
  paper labels, preview rulers, and bottom summaries now use the document's selected unit
  (in/mm/cm/pt).
- Page Setup presets, toolbar and Inspector format summaries, Data Merge print summaries,
  auto-yield advice, and booklet target notifications use the selected unit.
- Added unit-aware page-format names/labels and `UnitSystem::format_pair`; the custom sheet
  size bounds remain 0.25–120 in physically.
- Added tests for pair formatting and unit-aware page-format labels.
- 906 tests pass; fmt/clippy clean.

## [1.181.0] — Photo paper sizes and custom sheets (2026-12-28)

- Added A5, A6, and photo paper sizes 3R (3.5 × 5 in), 4R (4 × 6 in), 5R (5 × 7 in),
  8R (8 × 10 in), and 10R (10 × 12 in), in portrait and landscape, to page formats and
  **Print & Multi-Up Layout Setup**.
- Added **Custom Size...** to the print paper dropdown with width/height entry in inches
  (0.25–120 in). The Orientation control swaps custom width and height.
- Paper dropdown labels now use native dimensions without appending a duplicate imperial
  conversion.
- Updated booklet landscape targeting, auto-yield orientation pairs, and preset
  normalization for the new sizes.
- Added tests for dimensions, labels, normalization, custom-format clamping, and booklet
  orientation.
- 905 tests pass; fmt/clippy clean.

## [1.180.0] — Custom crop aspect ratio (2026-12-28)

- The Aspect Ratio menu now accepts a custom **width : height** value, such as 21:9 or
  2.39:1. Click Apply to lock the crop handles to that ratio without immediately cropping
  the image.
- The custom fields persist in app state, accept up to four decimal places, and reject
  non-positive or non-finite dimensions.
- Added tests for custom-ratio validation and aspect-locked crop dragging at a non-preset
  ratio.
- 903 tests pass; fmt/clippy clean.

## [1.179.0] — Aspect-locked crop handles (2026-12-27)

- Selecting a crop aspect ratio now sets a crop-mode aspect lock and enters crop mode; it
  no longer changes the stored crop immediately. Drag the aspect-ratio-locked handles, then
  confirm with Done Cropping, Enter/Escape, or a canvas click.
- Corner handles preserve the opposite corner; edge handles keep the opposite edge fixed and
  centre the perpendicular axis. Locked handles also work for flipped and rotated pictures.
- Added **Free (unlocked)** to the Aspect Ratio menu and disabled the crop margin sliders
  while a ratio is locked.
- Cleared the aspect lock on crop-mode exit, Reset All Cropping, selection changes, and
  document actions.
- 901 tests pass; fmt/clippy clean.

## [1.178.0] — Unified Crop controls (2026-12-27)

- Replaced the separate Crop toggle and Trim menu with a single **Crop** menu containing
  Crop on Canvas, Aspect Ratio presets, crop margins, and Reset All Cropping.
- Added the same aspect-ratio presets to **Inspector → Crop & Aspect Ratio** and removed
  the "Trimming" terminology from the crop UI.
- Aspect-ratio presets now participate in the same pin-full-image crop path as margin
  sliders, so selecting a preset also updates the picture frame aperture.
- Added selected-check icons to the aspect-ratio menu and a regression test for the shared
  preset list.
- 901 tests pass; fmt/clippy clean.

## [1.177.0] — Compact drag-and-drop hint (2026-12-27)

- The drag-and-drop overlay is now a bounded centered card instead of an unbounded
  full-width banner. Guidance is split into two short lines, so it no longer covers the
  canvas and inspector while files are dragged over the window.
- Added a width-bounded helper with regression coverage for large and small windows.
- Updated README, About, and Help Center text for the compact drop card.
- 900 tests pass; fmt/clippy clean.

## [1.176.0] — Documentation refresh (2026-12-27)

- Rewrote the README's linked-story and Threaded WYSIWYG entries for the
  v1.166.0–v1.175.0 work and added a **Recent Updates** section covering
  v1.170.0–v1.175.0.
- About dialog: replaced the crowded header history with a current overview, added a
  **What's New** section for v1.170.0–v1.175.0, and renamed the updater section to
  **Software Updates**.
- Help Center: added a **What's New** block to Start Here, expanded search keywords for
  dropdowns, sliders, grouped adjustments, and live editor text, and kept chapter details in
  sync with the current UI.
- 899 tests pass; fmt/clippy clean.

## [1.175.0] — Consistent dropdown chevrons (2026-12-27)

- Standardized dropdown affordances: every ComboBox and standalone dropdown menu button
  now uses the same Phosphor caret-down chevron. This covers the contextual toolbar
  (Original/Solid, Adjust, Trim, More, Remove BG), compact Image Adjustments Presets menus,
  the dash-pattern picker, and all combo boxes in dialogs and inspectors.
- Removed duplicate manual down chevrons from submenu items that already receive egui's
  automatic right arrow, and removed a duplicate manual right chevron from the context-menu
  Remove BG (AI) submenu.
- Added shared `ui_kit` dropdown-label and combo-box helpers, with regression tests for label
  formatting and the rendered combo chevron.
- 899 tests pass; fmt/clippy clean.

## [1.174.0] — Grouped Image Adjustments (2026-12-27)

- Split Image Adjustments into collapsible **Light & Color**, **Detail & Effects**, **Geometry**,
  **Overlay & Color Grading**, and **Mask & Levels** subsections. Geometry, Overlay & Color
  Grading, and Mask & Levels start collapsed; group open/closed state is remembered for the
  session.
- Added a **Modified groups only** filter that hides groups still matching the default values,
  backed by per-group change detection with regression coverage.
- Replaced the Image and White Balance preset button rows with compact **Presets** menus.
- Moved Straighten and Perspective help to hover tooltips to reduce vertical clutter.
- 897 tests pass; fmt/clippy clean.

## [1.173.0] — Inspector slider layout fix (2026-12-26)

- Added a shared label-above slider cell (`ui_kit::labeled_slider`) that clears egui's inline
  slider text, sizes the track to the available column, and associates the separate label for
  accessibility.
- Reworked Image Adjustments into clean label-above slider cells and separate rows for Bevel
  Light, Straighten, Perspective, Picture Mask, Levels, Color Overlay, LUT, Duotone Gradient,
  Split Toning, and Color Balance, eliminating overlapping labels, values, color swatches,
  combo boxes, and captions in narrow Properties panels.
- Applied the same slider layout to Trim, fill-gradient angle, preferences, shape-overlay, and
  vector-warp sliders.
- Added a regression test for narrow-cell slider width, label placement, inline-label clearing,
  and spacing restoration.
- 896 tests pass; fmt/clippy clean.

## [1.172.0] — Live text painting while typing (2026-12-26)

- Single-column threaded inline editors now paint the visible text from the live editor
  geometry instead of the previous frame's committed underlay. The text and caret therefore
  describe the same string in the frame where a keystroke reflows lines, removing the visible
  cursor lag and the appearance that characters are being overwritten in place during fast
  typing.
- Added sequential-typing regression tests for a long lazy story: per-character text and
  caret advancement, selection collapse, and caret row membership across wraps. Added the
  Ctrl+Backspace cross-frame word-deletion test and verified the deferred galley still covers
  every raw character exactly once.
- 895 tests pass; fmt/clippy clean.

## [1.171.0] — Preserve incremental prefix across narrow lazy windows (2026-12-26)

- A narrow windowed layout request no longer discards unchanged cached prefix frames that
  lie beyond the requested window. After a late edit, cursor resolution on an early page
  keeps the reusable middle frames, so later requests for the edited page still extend
  incrementally instead of recomposing the whole chain.
- Added a regression test for an edited final frame requested first through the head-page
  window and then extended to the full chain.
- 892 tests pass; fmt/clippy clean.

## [1.170.0] — Lazy downstream chain composition (2026-12-26)

- Chain layout is now progressive. `layout_chain` still produces a complete layout when a
  caller needs one (preflight/export), but the UI can request layouts only through the
  active frame or active frame + 1. Far frames carry cheap paragraph-only placeholder
  lines instead of being line-broken, and later full requests extend the cached layout
  from where it stopped.
- Caret resolution and active-page rendering now compose only through the frame they need.
  The threaded inline-editor plan uses a window through `anchor + 1`, and its live
  geometry uses a window-aware incremental layout instead of re-laying out the whole chain.
- Added the incremental line-cursor window layout engine, including correct non-final
  window-frame state, plus regression tests for windowed frames, progressive extension,
  lazy UI paths, and deferred far frames in the editor plan/geometry.
- 891 tests pass; fmt/clippy clean.

## [1.169.0] — Run-aware editor caching and preview (2026-12-26)

- Story layouts now retain resolved styled ranges. Incremental reuse compares the styled
  prefix, not the raw run list, so shifting character-run offsets after an edit no longer
  force the whole linked chain to be re-laid out.
- The threaded live editor now remaps the pre-edit runs onto egui's current string with
  the same `adjust_text_runs_for_edit` rule used by the commit path. Rich-run preview
  stays current during the frame, and the live geometry can reuse the cached prefix and
  cache the completed geometry for the next frame.
- Added tests for prefix reuse with shifted runs and live run remapping against a fresh
  run-styled rebuild. 887 tests pass; fmt/clippy clean.

## [1.168.0] — Single-pass editor row planning (2026-12-26)

- The threaded live editor no longer plans the whole story twice per frame: the
  geometry builder now skips the separate validation planning pass and validates rows
  once while assembling them.
- Row planning now skips span validation/allocation for reused prefix rows and uses a
  fast all-hidden plan for frames outside the anchor window. This reduces the remaining
  per-keystroke CPU work while keeping exact character-index/caret mapping.
- Unit tests no longer read the Windows OS clipboard when deciding whether to import an
  external image, making clipboard-dependent tests hermetic. Production paste behavior
  is unchanged.
- 885 tests pass; fmt/clippy clean.

## [1.167.0] — Dialog sizing fixes (2026-12-26)

- Preferences now sizes its scrolling content pane from the dialog's available body
  height instead of a fixed 340pt viewport, fills that height, and adds bottom padding.
  The Guides & Snapping tab is no longer clipped and the unused blank strip above the
  footer is gone.
- The Save Changes Before Exiting prompt no longer starts from egui's 420pt default
  height; it sizes to its content, removing the large blank area above the buttons.
- Verified with fmt/clippy and the full suite; the clipboard-dependent symbol paste
  test is environment-sensitive when the Windows clipboard currently contains an image.

## [1.166.0] — Word-processor inline editing and editor glyph caching (2026-12-26)

- Added a persistent live-editor geometry cache. Unchanged editor strings reuse the
  cached `Galley` without re-running rich layout or reconstructing glyph rows.
- Typing now reuses the previous galley's rows for unchanged leading frames and only
  rebuilds glyphs for the affected suffix.
- Only the anchor frame and its immediate neighboring frames are shaped into glyph
  rows. Farther frames keep exact hidden placeholder glyphs for character-index/caret
  mapping, so long 26-page threads no longer shape every page on every keystroke.
- Inline caret navigation now follows the caret across frame/page boundaries: pressing
  Up at the top of a continuation moves to the previous frame on its page, and typing
  past a frame's capacity follows the caret onto the continuation page. Click-seeded
  anchors still stay on the clicked page.
- Backspace at a continuation boundary deletes the preceding frame's text and reflows
  the succeeding text up into the earlier frame; cross-frame word/character deletion
  uses the same single-story model.
- Added regression tests for cross-page Up navigation, cross-frame backspace reflow,
  cached galley reuse, and row reuse matching a fresh rebuild. 885 tests pass;
  fmt/clippy clean.

## [1.165.0] — Linear-time multi-frame layout (2026-12-26)

- Multi-frame stories with more than two linked frames now use the incremental
  line-cursor wrap engine even without wrap obstacles or first-line indent. The
  historical batch engine re-wrapped the entire remaining story for every frame
  (quadratic in the number of frames); a 26-page chain could do roughly 350
  page-layouts per pass instead of about 26.
- Threaded inline editing now stays on the linear engine for prefix and suffix
  layouts, so editing near the start of a long story no longer triggers quadratic
  re-wrapping.
- Added a measurement-count regression test proving the multi-frame path does not
  re-wrap the remaining story per frame. 882 tests pass; fmt/clippy clean.

## [1.164.0] — Incremental linked-story layout (2026-12-26)

- Added a persistent story-layout cache across canvas frames, keyed by the document
  content fingerprint, render page, and story head.
- When text changes, the layout now reuses unchanged leading frames and re-lays only
  the affected suffix. Both the batch and wrap-aware engines accept a starting story
  offset plus paragraph-start/line-budget state; the live WYSIWYG editor uses the
  plan's cached chain layout for the same incremental pass.
- Editing near the end of a long linked story no longer re-lays every earlier page.
  Stories whose text and geometry did not change reuse all cached frame layouts.
- Added incremental-layout tests, including first-line-indent wrapping. 881 tests
  pass; fmt/clippy clean.

## [1.163.0] — Faster linked-story inline editing (2026-12-26)

- Added a per-frame `StoryScope` rich-layout cache keyed by `(render_page_index,
  story_head_id)`. Anchor resolution, frame rendering, and the inline-editor WYSIWYG
  plan now share the same scope, so a linked chain is laid out once per frame instead
  of once per consumer.
- The canvas now creates one story scope per frame and passes it through caret-anchor
  resolution into rendering and editor planning.
- Added a counting-measurer test proving repeated chain/frame layout calls reuse the
  cached layout. 879 tests pass; fmt/clippy clean.

## [1.162.0] — Cross-page linked-story editing on the last frame (2026-12-26)

- Inline editing of linked stories now supports the story head and continuation
  frames on different pages. Clicking a continuation edits on that page instead of
  jumping back to the story-head page.
- F2 on a linked story moves to the **last linked frame** and opens at the story
  end, preserving typing continuity across pages.
- The inline editor now reads the story head from its actual page while hosting
  the editor on the active continuation page. Same-page stories keep the head
  selected; cross-page continuation editing selects the continuation frame.
- Updated the cross-page continuation and F2 tests. 878 tests pass; fmt/clippy
  clean.

## [1.161.0] — Inline-only text editing and optional generated refresh (2026-12-26)

- Removed the **Content** multiline text box from the Text & Typography inspector.
  Text entry is now inline on the page only: click inside any editable frame or press
  F2. Linked/threaded stories are edited in any frame in the chain; the inspector is
  formatting and story properties only.
- Added the optional **General** preference **Auto-refresh generated TOC/Index and note
  frames after edits settle**. It is off by default, waits until text/table editing is
  inactive, skips while a generated frame is selected, and adds no undo snapshot.
- Added a preference-default assertion and a selection/generated-frame test. 877 tests
  pass; fmt/clippy clean.

## [1.160.0] — Cross-document symbol definition import (2026-12-26)

- Copying a multi-element symbol instance now also stores its symbol definition
  in the in-session clipboard. Pasting that instance into another open document
  imports the definition, or reuses an existing identical definition, and keeps
  the new instance linked.
- If the destination already uses the same symbol ID for a different definition,
  the imported definition receives a new ID and a unique “Imported” name.
- Added an app-level test. 876 tests pass; fmt/clippy clean.
- Partial-group copies, single-element symbol instances, and OS-clipboard JSON
  across app restarts or external paste still do not preserve the definition.

## [1.159.0] — Clickable inline endnote markers (2026-12-26)

- Inline `{#endnote:N}` markers in simple, unthreaded text frames now emit PDF
  link annotations. Clicking a marker jumps to the matching Page Footnotes line
  on the same page when available, otherwise to the Endnotes line, using an
  explicit `/XYZ` destination.
- Note-line links still jump to the first reference page. Inline marker links
  require a note frame in the exported selection.
- Rich/threaded/artistic text frames and table-cell markers are skipped; marker
  rectangles are measured with the Base14 metrics used by vector exports.
- Added metadata and PDF-destination tests. 875 tests pass; fmt/clippy clean.

## [1.158.0] — Workflow-based File and Insert menus (2026-12-26)

- Reorganized the **File** menu into **New**, **Open**, **Save**, **Import**,
  **Export**, and **Print** submenus. Word/PDF/CSV imports are in Import; page
  proof, Data Merge, Export Studio, and both PDF export commands are in Export;
  Print (Ctrl+P) and Print & Multi-Up Layout Setup are in Print.
- Reorganized the **Insert** menu into **Tables & Charts**, **Shapes**,
  **References & Notes**, **Page Numbers & Serial Numbers**, **Symbols**,
  **CSV Field**, and Templates & Snippets. Format Page Numbers and all automatic
  page/serial commands now share the Page Numbers & Serial Numbers submenu.
- Moved **Print Diagnostics**, **Open Crash Log / App Data**, and **Rebuild Font
  Cache** into **Edit → Preferences → Advanced**. Removed their File/Help menu
  duplicates.
- Updated README, About/Help Center text, and in-app menu paths. Full test suite
  and clippy remain green.

## [1.157.0] — Approximate gamut warning for ICC soft proof (2026-12-26)

- Print Setup's **Soft Proof Preview (ICC)** now has a **Gamut warning**
  checkbox. It overlays magenta on preview pixels whose sRGB → proof → sRGB
  round trip shifts by more than 16 levels in any channel.
- The warning is approximate and preview-only; it is not a proof-profile gamut
  map and does not change print/PDF output.
- The warning state is included in the print-preview texture cache key. Added
  direct tests for the overlay logic. 874 tests pass; fmt/clippy clean.

## [1.156.0] — Keystone perspective image controls (2026-12-26)

- Image Adjustments now has **Perspective Vertical** and **Perspective
  Horizontal** sliders from -100 to 100. Positive values enlarge the bottom/right
  edge; negative values enlarge the top/left edge.
- The controls use a keystone homography that keeps every sample inside the source
  frame, so the picture covers the frame without transparent corners. Both sliders
  can be combined and are stored non-destructively in `ImageAdjustments`.
- Added a vertical-perspective helper test. 873 tests pass; fmt/clippy clean.
- This is not a four-corner perspective crop, lens distortion correction, or
  perspective-aware image warping.

## [1.155.0] — ICC soft-proof preview (2026-12-26)

- Print Setup now offers **Soft Proof Preview (ICC)**. Load a valid RGB or CMYK
  `.icc`/`.icm` profile; the on-screen preview sheet is converted through that profile
  and back to sRGB with relative colorimetric intent.
- Added **Load Proof ICC...** / **Clear Proof ICC** controls and a profile label
  showing the file name and detected RGB/CMYK kind. The loaded proof profile is
  session-only.
- The transform uses `moxcms`; print/PDF output bytes are unchanged and no gamut
  warning is drawn.
- Added a transform test and verified a real CMYK profile locally. 872 tests pass;
  fmt/clippy clean.

## [1.154.0] — Clickable PDF note lines (2026-12-26)

- Generated **Endnotes** and **Page Footnotes** frames now emit PDF link
  annotations on numbered note lines. Clicking a line jumps to the first page
  containing that note's marker in single-page, N-up, and booklet exports when the
  reference page is part of the exported selection.
- Page-local and document-wide numbering both resolve correctly; the line parser
  skips wrapped continuation lines and only links numbered note lines.
- Added a PDF-link test. 871 tests pass; fmt/clippy clean.
- Inline note markers remain non-clickable, and there are still no backlinks.

## [1.153.0] — Symbol template element editor (2026-12-26)

- Symbol Manager now has **Template...** for each symbol. The editor lists template
  elements and can rename, duplicate, or remove them, then rebuild every linked
  instance from the edited template.
- Template geometry, styling, and content remain edited from an instance and applied
  with Update Symbol from Selection; the template editor handles element identity and
  composition.
- Refactored symbol template replacement into a shared helper and added an app-level
  test. 870 tests pass; fmt/clippy clean.

## [1.152.0] — Image straighten (2026-12-26)

- Image Adjustments now has a **Straighten** angle from -45° to 45°. Positive angles
  rotate clockwise; the image is zoomed to cover the frame with no transparent corners.
- Straighten is a non-destructive image adjustment stored with the picture frame and
  applied by the shared pipeline on canvas, print, PDF, and copied images.
- Added a 90° helper rotation test (the UI range remains ±45°). 869 tests pass;
  fmt/clippy clean.
- This is not perspective correction or content-aware cropping.

## [1.151.0] — Refresh generated content before saving (2026-12-26)

- Added the **General** preference **Refresh generated TOC/Index and note frames
  before saving**, default on.
- Saving now refreshes existing Table of Contents / Index tables and Endnotes/Page
  Footnotes frames without adding an undo snapshot. Missing Page Footnotes frames are
  still created only by explicit commands/export options.
- Added a test verifying the save-time refresh updates TOC rows without growing the
  undo stack. 868 tests pass; fmt/clippy clean.
- Live refresh during editing remains unimplemented.

## [1.150.0] — More picture mask shapes (2026-12-26)

- Picture Masks now include **Triangle**, **Diamond**, and **Star** in addition to
  Rectangle, Ellipse, and Rounded Rectangle. All use the same feather and invert
  controls and apply through the shared image adjustment pipeline.
- Added coverage tests for the new mask shapes. 867 tests pass; fmt/clippy clean.
- These are raster masks on picture-frame adjustments, not general layer masks or
  luminance masks.

## [1.149.0] — Go to endnote reference (2026-12-26)

- Endnotes dialog now has **Go to Reference** for each note. It jumps to the first
  page and text frame/table containing that note's marker, selects the element, and
  scrolls to its page.
- The action is navigation-only: it does not modify the document or create an undo
  state. If no marker exists it reports that instead of closing the dialog.
- Added an app-level navigation test. 866 tests pass; fmt/clippy clean.
- Still no clickable PDF note navigation, backlinks, or automatic reflow.

## [1.148.0] — Image crop aspect-ratio presets (2026-12-26)

- Added **Inspector → Trim → Aspect Ratio** for picture frames. Presets include Original,
  Square 1:1, Landscape 4:3 / 3:2 / 16:9 / 5:4, and Portrait 3:4 / 2:3 / 9:16.
- Presets compute a centered crop from the source image dimensions and update the
  picture frame with the existing pin-the-full-image trim behavior.
- Added a pure crop-preset test. 865 tests pass; fmt/clippy clean.
- Crop presets are non-destructive trim changes; they are not straighten, 90° rotate,
  or automatic subject-aware cropping.

## [1.147.0] — Page-local endnote numbering (2026-12-26)

- Added **Page-local numbering for Page Footnotes** to the Endnotes dialog. When
  enabled, markers and Page Footnotes frames restart at 1 on each page using that
  page's first-reference order. The global Endnotes list keeps document-wide numbers.
- `Refresh Note Frames`, All Pages Footnotes, and PDF export/print rebuild existing
  Page Footnotes frames with the active numbering mode.
- Added model and app-level page-local numbering tests. 864 tests pass; fmt/clippy
  clean.
- Still no automatic page reflow, backlinks, or clickable note navigation.

## [1.146.0] — Images menu and centered blocking prompts (2026-12-26)

- Added a top-level **Images** menu for Picture Frame, Image as Watermark, Image
  as Polaroid, LUT import/clear, and Image Curves. Those commands were removed from
  Insert, leaving that menu focused on tables, charts, long-document tools, shapes,
  page numbering, and templates.
- Blocking Save/Exit prompts and the mandatory recovery prompt are centered and fixed
  again. Non-blocking utility windows (Preferences, Help Center, About, Layout Options,
  Rename Page, Import PDF Pages, Batch/ID Sheet Imposition, Check for Updates, support,
  and background jobs) remain movable to the screen edges.
- 862 tests pass; fmt/clippy clean.

## [1.145.0] — Draggable child windows and Text menu (2026-12-25)

- Removed fixed anchors from compact dialogs and utility windows. Preferences, Help
  Center, About, Layout Options, Rename Page, Import PDF Pages, Save Changes prompts,
  Batch/ID Sheet Imposition, Check for Updates, support, and background-job windows now
  open from movable default positions and can be dragged to screen edges.
- Added a top-level **Text** menu containing Text Box, Heading, Artistic Text, Curved
  Text, Next-Style Paragraph, Drop Cap, and Change Case. Those commands were removed
  from Insert to shorten that menu.
- Compact dialogs still use the shared sized frame and clamp to the viewport; only the
  anchoring behavior changed.
- 862 tests pass; fmt/clippy clean.

## [1.144.0] — Reset persisted dialog sizes (2026-12-25)

- Fixed stale window geometry inherited from the eframe app-state file. Preferences
  and Help Center now use fresh window IDs, so older saved dimensions no longer keep
  the new proportional layout oversized.
- Preferences now uses an explicit content viewport height instead of deriving it from
  `available_height`, which was feeding the parent's screen-sized rect back into the
  window and stretching the window vertically.
- Sized dialogs now clamp `max_height` to their preference height, so an old persisted
  window rect cannot stretch them taller than intended.
- Preferences keeps the compact navigation card with no forced vertical stretch.
- 862 tests pass; fmt/clippy clean.

## [1.143.0] — Compact Preferences frame (2026-12-25)

- Removed the forced minimum height from the Preferences navigation card so the card
  hugs its tab list instead of stretching from top to bottom of the window.
- Reduced the Preferences window height from 560 to 540 while keeping the fixed width
  and body-height-aware content scrolling.
- 862 tests pass; fmt/clippy clean.

## [1.142.0] — Fix Preferences navigation layout (2026-12-25)

- Fixed the Preferences navigation rail: the framed section list now explicitly
  stacks its buttons vertically. The previous frame inherited the horizontal parent
  layout and wrapped tab labels character-by-character into overlapping columns.
- The left rail is now a fixed-width card again, with the content pane to its right.
- 862 tests pass; fmt/clippy clean.

## [1.141.0] — Uniform, proportional dialogs (2026-12-25)

- Added a shared sized-dialog frame with viewport-clamped width/height, consistent title
  bar, padding, and centered placement.
- Preferences now uses a fixed proportional 800×560 window with a framed navigation
  rail, a body-height-aware scrolling content pane, and a right-aligned footer. It no
  longer stretches to the full screen or leaves a large blank canvas.
- Help Center now uses the same shared dialog frame at 900×640, keeping its sidebar,
  searchable chapter list, and content pane aligned with other child windows.
- 862 tests pass; fmt/clippy clean.

## [1.140.0] — Preferences, menu categories, and searchable Help (2026-12-25)

- Added **Edit → Preferences...** (Ctrl+,) with General, Units & Editing, Appearance,
  Guides & Snapping, Images & Assets, Autosave & Recovery, and Advanced sections.
  Preferences apply immediately and persist separately from project files.
- Added preference-backed defaults for new blank-document measurement units, picture
  aspect-ratio locking on insert, autosave enable/interval, and unsaved-close prompts.
- Reorganized menus without removing commands:
  - **View** now groups Display & Panels, Snapping, and Managers; UI Scale moved to
    Preferences.
  - **Page** now groups Pages and Setup & Output.
  - **Arrange** now groups Align & Distribute and Order.
  - **Help** now exposes Help Center search, Preferences & Customization, Limits &
    Troubleshooting, Keyboard Shortcuts, and Replay Welcome Tour.
- The Help Center is now searchable by chapter title and feature keywords and includes
  two new chapters: **Preferences & Customization** and **Limits & Troubleshooting**.
- Added preference serialization/clamping tests and a new-document measurement-unit
  test. 862 tests pass; fmt/clippy clean.
- Document-specific page size, margins, guides, styles, Print Setup, and PDF options
  remain document settings rather than app preferences.

## [1.139.0] — Append selected text as an index term (2026-12-24)

- Build Index dialog now has **Append Selected Text**, which appends the first
  non-empty line of the selected text frame to the index term list. No visible
  document mutation occurs until Build Index is clicked.
- Added an app-level term-append test. 859 tests pass; fmt/clippy clean.
- Index terms are still manual/static; there are no inline index markers,
  subentries, or see/see-also references.

## [1.138.0] — Duplicate symbols from Symbol Manager (2026-12-24)

- Symbol Manager now has **Duplicate** per symbol. It creates a new symbol definition
  with a unique name and the same template elements, without creating new instances.
- Added an app-level duplication test. 858 tests pass; fmt/clippy clean.
- Still no dedicated symbol template editor or cross-document symbol-definition merge.

## [1.137.0] — Image color balance (2026-12-24)

- Image Adjustments now includes **Color Balance** with shadow, midtone, and highlight
  tint colors and Amount (0–100%). It applies luma-weighted three-range tints, preserves
  alpha, and is stored in the adjustment fingerprint.
- Added a midtone color-balance/alpha test. 857 tests pass; fmt/clippy clean.
- Color Balance is a three-range color picker/tint model, not a calibrated color-wheel
  or ICC color-managed grading tool.

## [1.136.0] — Symbol Manager dialog (2026-12-24)

- Added **Insert → Symbols → Manage Symbols...**. The dialog lists symbol
  definitions with linked instance counts and provides Insert, Rename, and Delete
  actions. Delete detaches instances into normal groups; Rename opens the existing
  rename dialog.
- 856 tests pass; fmt/clippy clean.
- Still no dedicated symbol template editor or cross-document symbol-definition merge.

## [1.135.0] — Delete symbols (2026-12-24)

- Added **Insert → Symbols → Delete Selected Symbol**. It removes the symbol
  definition and detaches all linked instances into normal groups; existing elements
  remain on their pages. Undo restores the definition and associations.
- Added an app-level delete-symbol test. 856 tests pass; fmt/clippy clean.
- Still no dedicated symbol template editor or symbol-manager dialog (rename/delete
  are available from the Symbols menu).

## [1.134.0] — Image split toning (2026-12-24)

- Image Adjustments now includes **Split Toning** with shadow tint color, highlight
  tint color, and Amount (0–100%). It applies luma-weighted tints to shadows and
  highlights, preserves alpha, and is stored in the adjustment fingerprint.
- Added a split-toning/alpha test. 855 tests pass; fmt/clippy clean.
- Split toning is a simple two-range luma-weighted tint, not a three-way color-balance
  wheel or ICC color-managed grading tool.

## [1.133.0] — Named anchors as PDF bookmarks (2026-12-24)

- Print Setup now includes **Include Named Anchors as PDF Bookmarks**. When enabled,
  named anchors are added as top-level PDF bookmarks alongside heading bookmarks in
  single-page, N-up, and booklet exports. Default is off.
- Added an anchor-bookmark selection test. 854 tests pass; fmt/clippy clean.
- Anchor bookmarks use the anchor name as the title and page order/name sorting; there
  is no per-anchor bookmark title or nesting level.

## [1.132.0] — Auto-create page footnotes on export (2026-12-24)

- Print Setup now has **Auto-create Page Footnotes on export/print**. When enabled,
  export/print preparation creates missing Page Footnotes frames for pages that contain
  endnote markers, then refreshes note frames as before. Default is off.
- Added an app-level test for the export-preparation path. 853 tests pass; fmt/clippy
  clean.
- Page-local footnote numbering/reflow and clickable note navigation remain
  unimplemented.

## [1.131.0] — Create page footnotes across all pages (2026-12-24)

- Endnotes dialog now has **All Pages Footnotes**, which creates missing
  `Page Footnotes` frames for every document page that references endnotes, then
  refreshes existing note frames. Existing page-footnote frames are left in place.
- Added an app-level multi-page generation test. 852 tests pass; fmt/clippy clean.
- Still an explicit command: no automatic per-page footnote creation/reflow or
  page-local numbering.

## [1.130.0] — Insert Heading links Heading 1 for TOC (2026-12-24)

- **Insert → Heading (32 pt)** now creates or reuses a `Heading 1` paragraph style
  and links the new frame to it. Heading frames therefore immediately qualify for
  Table of Contents, PDF bookmarks, navigation, and heading cross-references.
- Added an app-level test that inserts a heading, types text, and verifies it appears
  in `heading_entries`. 851 tests pass; fmt/clippy clean.
- Multi-heading paragraphs inside one frame remain unsupported because paragraph
  styles are frame-level.

## [1.129.0] — Live title cross-references (2026-12-24)

- Cross-Reference dialog now has **Insert target title instead of page number**.
  It inserts a live `{#reftitle:<element-id>}` or `{#reftitle:anchor:<name>}` token
  that resolves to the target's first non-empty text line (or element name for
  non-text targets). Title references participate in the same PDF link annotations as
  page references.
- Added title-reference resolution and PDF link tests. 850 tests pass; fmt/clippy clean.
- Still no section-number fields or arbitrary cross-reference numbering.

## [1.128.0] — Image white-balance presets (2026-12-24)

- Image Adjustments now has **White Balance** preset buttons: Daylight, Cloudy, Shade,
  Tungsten, and Fluorescent. Each sets the existing Temperature/Tint sliders to a
  bounded suggested value.
- Added a bounded/neutral-preset test. 849 tests pass; fmt/clippy clean.
- Presets are fixed suggestions, not scene analysis, camera-profile matching, or RAW
  white-balance metadata handling.

## [1.127.0] — Image median denoise (2026-12-24)

- Image Adjustments now includes **Denoise** (0–100%), a 3×3 per-channel median
  filter blended with the original pixels by strength. It runs after clarity and before
  sharpen, preserves alpha, and is stored in the adjustment fingerprint.
- Added an isolated-noise removal/alpha-preservation test. 848 tests pass; fmt/clippy
  clean.
- Denoise is a simple median filter, not a detail-preserving neural/edge-aware denoiser
  or a RAW-development stage.

## [1.126.0] — Image posterize and threshold (2026-12-24)

- Image Adjustments now includes **Posterize** (0 off; 2..32 RGB levels) and
  **Threshold** (0 off; 1..100% luma cutoff). Posterize quantizes each RGB channel;
  Threshold converts to pure black/white using Rec.709 luma. Alpha is preserved.
- Both are stored in `ImageAdjustments` and the adjustment fingerprint, and apply
  through the shared canvas/print/PDF/copied-image pipeline. Added a quantization test.
  847 tests pass; fmt/clippy clean.
- Posterize/Threshold are global picture filters, not masks, curves, or effects-stack
  entries.

## [1.125.0] — Character-style font scale and superscript/subscript presets (2026-12-24)

- Character styles now support a relative **Font scale** override (0.1x–10x),
  multiplying the effective font size. Starter character styles now include
  **Superscript** and **Subscript** presets (0.65x font scale with positive/negative
  baseline shift).
- Added font-scale resolution and starter-preset tests. 846 tests pass; fmt/clippy
  clean.
- Superscript/subscript presets use fixed baseline shifts (4 pt / -3 pt), not
  automatically scaled OpenType superscript/subscript features.

## [1.124.0] — Kerning and ligature toggle (2026-12-24)

- Added a **Kerning & Ligatures** checkbox to the text inspector. It is enabled by
  default; disabling it measures and lays out text per character, allowing kerning and
  ligature shaping to be turned off for technical/display text.
- Stored in `TextStyle` and `TextStyleOverrides`; paragraph-style inheritance and
  rich-path routing cover the disabled state. Added layout and routing tests. 845 tests
  pass; fmt/clippy clean.
- This is a kerning/ligature preservation control, not a full OpenType feature system:
  no discretionary ligatures, stylistic sets, small caps, or feature-specific shaping
  switches.

## [1.123.0] — Vector warp Twist mode (2026-12-24)

- Vector **Warp Path...** now offers **Twist** in addition to Wave, Arc, Bulge, and
  Pinch. Twist rotates nodes around the path center with radial falloff and may expand
  element bounds when needed.
- Added a twist rotation test. 844 tests pass; fmt/clippy clean.
- Remains destructive/polygon-only; no live warp envelope, mesh warp, or Bezier warp.

## [1.122.0] — Automatic endnote numbering by reference order (2026-12-24)

- Endnote markers now display sequential `[N]` numbers automatically in first-reference
  order across document pages/text frames/table cells, while stored note keys remain
  stable internally. Generated Endnotes and Page Footnotes frames use the same display
  numbers; unreferenced notes follow in stored-key order.
- Manual **Renumber by Reference Order** now uses the same shared display-order mapping
  to canonicalize stored keys/markers when desired.
- Added a model-level display-order test and updated note-frame expectations. 843 tests
  pass; fmt/clippy clean.
- Still global numbering only: no page-local footnote numbering, automatic note
  reflow/per-page placement, backlinks, or clickable note navigation.

## [1.121.0] — Image duotone gradient map (2026-12-24)

- Image Adjustments now includes a **Duotone Gradient** control with shadow color,
  highlight color, and Amount (0..100%). It maps each pixel's luma between the two
  colors and blends with the original image; alpha is preserved.
- Stored in `ImageAdjustments` and the adjustment fingerprint; applied live on canvas,
  print, PDF, and copied images. Added a luma-mapping test. 842 tests pass; fmt/clippy
  clean.
- It is a two-color luma map, not a multi-stop gradient editor, shape fill, or general
  effects-stack entry.

## [1.120.0] — Text word spacing (2026-12-24)

- Added **Word Spacing** to the text inspector (-20..100 pt), stored in `TextStyle` and
  overridable per run in Character Style Manager. Word spacing adds extra advance after
  each space character; negative values tighten word gaps.
- Rich text measures and lays out spaces with the extra advance, and frames with nonzero
  word spacing route through the rich engine. Added measurement, override, and rich-path
  tests. 841 tests pass; fmt/clippy clean.
- Applies to ordinary rich text only; curved text uses its path Tracking control. DOCX
  import does not synthesize word-spacing overrides.

## [1.119.0] — Vector warp Bulge and Pinch modes (2026-12-24)

- Vector **Warp Path...** now offers **Bulge** and **Pinch** modes in addition to Wave
  and Arc. They radially scale normalized nodes with a center falloff.
- Bulge/Pinch may expand the element bounds when warped nodes would leave 0..1; the
  path is renormalized into the new bounds. Wave/Arc still clamp to element bounds.
- Added radial warp and app bounds-expansion tests. 840 tests pass; fmt/clippy clean.
- Operation remains destructive/polygon-only; no live warp envelope, mesh warp, or
  Bezier warp.

## [1.118.0] — Renumber endnotes by reference order (2026-12-24)

- Added **Endnotes → Renumber by Reference Order**. It scans document pages/text
  frames/table cells for `{#endnote:N}` markers, assigns new numeric keys 1..N by first
  reference appearance (unreferenced notes follow in old-key order), rewrites markers,
  rekeys note text, and refreshes existing note frames.
- Added publication token-rewrite and app renumbering tests. 838 tests pass; fmt/clippy
  clean.
- Still manual, not live renumbering: adding/reordering markers does not renumber
  automatically until the command is run. No page-local footnote numbering/reflow,
  backlinks, or clickable note navigation.

## [1.117.0] — Refresh Endnotes/Page Footnotes frames (2026-12-24)

- Added **Endnotes → Refresh Note Frames**, which rebuilds existing "Endnotes" and
  per-page "Page Footnotes" text frames from the current endnote text and marker
  references, without changing frame position/size. PDF export/print also refresh
  them automatically alongside generated TOC/Index tables.
- Page-footnote refresh scans that page's text frames and table cells (excluding the
  note frames themselves) and rebuilds notes in stored-ID order.
- Added an app-level Endnotes/Page Footnotes refresh test. 836 tests pass; fmt/clippy
  clean.
- Markers are still plain `[N]` text by stored ID, not superscripted or auto-renumbered;
  no per-page footnote numbering/reflow, backlinks, or clickable note navigation.

## [1.116.0] — Picture mask rounded rectangle and invert (2026-12-24)

- Picture Edge Masks now offer a **Rounded Rectangle** shape in addition to None,
  Rectangle, and Ellipse. A new **Invert** toggle flips mask coverage, exposing the
  corners/outside while masking the center. Both are stored on the picture frame and
  included in the adjustment fingerprint.
- Added a rounded-rectangle/invert coverage test. 835 tests pass; fmt/clippy clean.
- Still a frame-edge alpha mask, not a vector-shape clip, luminance mask, layer mask,
  or general per-element mask stack.

## [1.115.0] — Auto-refresh TOC/Index before export and print (2026-12-24)

- Starting a PDF export or print job now refreshes generated Table of Contents and
  Index tables from current document content before page-range/grid validation, so
  exported entries and page counts match the latest headings/terms.
- Also refreshes before opening Print Setup. When there is nothing to update, the
  current status notification is preserved instead of showing the manual-command
  no-op message.
- Added an app-level notification-suppression test. 834 tests pass; fmt/clippy clean.
- No live background refresh while editing; generated tables still need manual Update
  Generated Tables or an export/print action to pick up later edits.

## [1.114.0] — Rotated PDF link annotations (2026-12-24)

- Cross-reference text frames, table cells, and external element URLs now emit PDF
  link annotations even when the source element/table is rotated. Rotated rectangles
  use an axis-aligned bounding box around the rotated frame or cell, including N-up
  mirroring.
- Added rotated external-frame and rotated table-cell URI-link tests. 833 tests pass;
  fmt/clippy clean.
- Rotated links use rectangular AABB hit regions rather than PDF quadrilateral/corner
  link geometry, so their clickable area can exceed the visual element.

## [1.113.0] — Preserve symbols on page/object duplication (2026-12-24)

- Page duplication and Duplicate Selected now map copied group IDs to the original
  symbol definition when the complete symbol instance is duplicated. Duplicated pages
  and objects remain linked for Update Symbol and Detach.
- Added an app-level page/object symbol-duplication test. 832 tests pass; fmt/clippy
  clean.
- Partial-group copies and cross-document pastes without the referenced symbol still do
  not carry an association; no dedicated symbol template editor yet.

## [1.112.0] — Rename symbols (2026-12-24)

- Added **Insert → Symbols → Rename Selected Symbol...** and a rename dialog. Renaming
  updates the symbol definition name while keeping its ID and all linked instances.
  Names are trimmed, non-empty, and capped at 120 characters.
- Added an app-level symbol rename test. 831 tests pass; fmt/clippy clean.
- Still no dedicated symbol template editor; page duplication and partial symbol-group
  copies remain unlinked.

## [1.111.0] — Preserve symbol association on copy/paste (2026-12-24)

- Copying a complete symbol instance and pasting it (including the internal JSON/OS
  clipboard path) now preserves its `symbol_groups` association, so the pasted copy
  remains linked for Update Symbol and Detach. Single-element or partial-group copies
  do not claim a symbol association.
- Added an app-level copy/paste symbol-association test. 830 tests pass; fmt/clippy clean.
- Still no symbol template editor or cross-document symbol-definition merge; pasting into
  a document without the referenced symbol does not create an association.

## [1.110.0] — Image bevel light angle and width (2026-12-24)

- Image Bevel now has **Bevel Light Angle** (0–360°) and **Bevel Width** (0–100%).
  Width controls the luminance-gradient sampling distance; angle rotates the highlight/
  shadow direction. Both are stored in the adjustment fingerprint and remain picture-only.
- Added a reversed-light direction test. 829 tests pass; fmt/clippy clean.
- Still a picture emboss, not a vector bevel or 3D lighting model.

## [1.109.0] — Text baseline shift (2026-12-24)

- Added **Baseline Shift** to the text inspector (-200..200 pt) and character styles.
  The value is stored in `TextStyle`, inherited through paragraph styles, and can be
  overridden per run. Positive values raise text; pair with a smaller font size for
  manual superscript/subscript.
- Rich text now routes baseline-shifted frames through the rich engine and offsets spans
  in canvas, vector PDF, and GDI rendering. Added override and rich-path tests. 828 tests
  pass; fmt/clippy clean.
- Baseline shift does not automatically resize glyphs, and curved text still uses its
  path baseline.

## [1.108.0] — Per-channel image curves (2026-12-24)

- Image Curves now offers a **Channel** selector: master RGB, Red, Green, and Blue.
  Each channel has its own five-point monotone-cubic curve. The master curve runs first,
  then the selected channel curves, after Levels and before shadow/highlight recovery.
- Added per-channel curve fields to the adjustment fingerprint and a channel-isolation
  test. 828 tests pass; fmt/clippy clean.
- Still five evenly spaced control points per channel; no arbitrary-point editor or
  parametric shadow/highlight curves.

## [1.107.0] — Picture edge masks (2026-12-24)

- Image Adjustments now includes a **Picture Mask** shape (`None`, `Rectangle`, `Ellipse`)
  and **Feather** (0–100%). The mask is applied at the end of the picture pipeline by
  attenuating alpha; center content stays opaque while edges/corners fade. It is stored on
  the frame, included in fingerprints, and applies on canvas, print, and PDFs.
- Added ellipse-corner and rectangle-edge mask tests. 827 tests pass; fmt/clippy clean.
- This is a picture-edge mask, not a general per-element mask layer, vector shape mask,
  luminance mask, or effects-list mask.

## [1.106.0] — Per-run tracking overrides (2026-12-24)

- Character styles can now override **Tracking** in the Character Style Manager. The
  optional override resolves into run styles used by the rich text engine, so tracking
  can vary by inline run; unset inherits the base paragraph/frame tracking.
- Extended character-style resolution, summary, and sanitizer tests. 826 tests pass;
  fmt/clippy clean.
- DOCX import does not synthesize tracking overrides; tracking remains a user-applied
  property. Tracked rich text still uses per-character spans and may not preserve
  kerning/ligatures.

## [1.105.0] — Custom RGB ICC OutputIntent (2026-12-24)

- Export Studio can now load a custom RGB `.icc`/`.icm` profile for the PDF
  OutputIntent. The profile is validated as an RGB ICC profile, cached in the session,
  and overrides the system-sRGB OutputIntent checkbox; it is embedded in single-page
  and N-up/booklet raster and vector PDFs. Pixel data is not converted.
- Added a minimal RGB ICC header validation and sRGB-override test. 826 tests pass;
  fmt/clippy clean.
- CMYK/Gray profiles are rejected; there is no ICC color conversion, custom profile
  selection in print rendering, ICC soft proofing, or gamut warning.

## [1.104.0] — Text tracking (2026-12-24)

- Added **Tracking** to the text inspector (-20..100 pt) and `TextStyle`. Positive values
  add advance after each character except the last; negative values tighten. Tracked
  frames route through the rich layout engine, which splits spans into per-character
  advances; paragraph-style inheritance tracks the new field. Added rich-layout and
  rich-path-routing tests. 825 tests pass; fmt/clippy clean.
- Tracking is frame/paragraph-style wide; there is no per-run tracking override, and
  curved text continues to use the path's own Tracking control.

## [1.103.0] — Image Vibrance and Clarity (2026-12-24)

- Image Adjustments now includes **Vibrance** (-100..100%) and **Clarity** (0..100%).
  Vibrance boosts/low-saturation-aware color, while Clarity is a large-radius local
  contrast unsharp pass before Sharpen. Both are non-destructive, picture-only,
  alpha-preserving, and included in adjustment fingerprints.
- Added vibrance and clarity unit tests. 823 tests pass; fmt/clippy clean.
- No masks, selective color ranges, or per-channel curves; Clarity uses a box-blur
  radius derived from image size.

## [1.102.0] — Grayscale soft-proof preview (2026-12-24)

- Print Setup now has a **Soft Proof Preview (grayscale)** checkbox. The print-preview
  sheet is converted with the same luminance formula as Grayscale Proof export; the
  preview cache key includes the toggle. Print and PDF output are unchanged.
- Added a grayscale soft-proof helper assertion. 821 tests pass; fmt/clippy clean.
- Preview-only luminance proofing; no ICC profile simulation, CMYK preview, gamut
  warning, or color-managed soft proofing.

## [1.101.0] — Shape Operations Divide (2026-12-24)

- Added **Shape Operations → Divide** for two selected closed shapes/paths. It replaces
  the pair with up to three editable path regions: left-only, intersection, and
  right-only, using the existing polygon boolean engine and source styling.
- Added an app-level overlapping-rectangle divide test. 821 tests pass; fmt/clippy clean.
- Divide is a non-interactive two-shape command; polygon-only, hole regions are
  simplified to the largest contour, and repeated manual region picking is not a
  continuous Shape Builder tool.

## [1.100.0] — Shape Color Overlay blend modes (2026-12-24)

- Shape Color Overlay now supports **Normal, Multiply, Screen, and Overlay** blending in
  addition to the color and opacity controls. Blending applies to the shape's fill and
  stroke colors while preserving alpha and shadow geometry.
- Extended the shape-overlay model test for Screen and Multiply. 820 tests pass;
  fmt/clippy clean.
- Still shape-only and color-based; not a general per-element compositing effects list.

## [1.99.0] — Table-cell external hyperlinks (2026-12-24)

- Added **Insert → Table Cell Hyperlink...** for exactly one selected table cell. Cell URLs
  are stored in `cell_hyperlinks` by table/row/column key and override cross-reference
  tokens in that cell for PDF link generation.
- Raster and vector PDFs, N-up, copies, and booklet sheets now emit `/URI` annotations for
  URL-bearing cells. Added app-level apply/remove tests and a vector PDF URI test.
  820 tests pass; fmt/clippy clean.
- Cell hyperlinks remain whole-cell and require one selected cell; rotated tables,
  merged-cell URL targeting beyond the visible cell rect, and element-level multi-cell
  URL editing are still limited.

## [1.98.0] — Image bevel/emboss (2026-12-24)

- Image Adjustments now has a **Bevel** slider (0..100%) that adds a directional
  luminance-gradient relief with top-left highlights and bottom-right shading. It is
  picture-only, non-destructive, alpha-preserving, and runs after Sharpen and before Grain.
- Added an image-level bevel edge test. 818 tests pass; fmt/clippy clean.
- This is a picture filter, not a general vector bevel or effects-list layer style.

## [1.97.0] — Five-point image tone curves (2026-12-24)

- Added **Insert → Image Curves...** for the selected picture. The dialog edits five evenly
  spaced RGB control points with a draggable monotone-cubic graph, plus Reset and Apply.
- Curves are stored per picture frame, included in the adjustment fingerprint, and applied
  after Levels before shadow/highlight recovery on the shared image pipeline. Added curve
  interpolation and midtone-darkening tests. 817 tests pass; fmt/clippy clean.
- RGB-only curve: no per-channel curves, parametric highlights/shadows curves, or masks.

## [1.96.0] — PDF named destinations for anchors (2026-12-24)

- Named anchors now export as a PDF `/Names` destination tree in single-page, N-up,
  copies, and booklet PDFs. Raster and vector builders share sorted anchor-to-page/sheet
  destinations; the name tree is appended after link annotations.
- Added named-destination assertions to the raster, vector single-page, and N-up link
  tests. 816 tests pass; fmt/clippy clean.
- Anchors without an empty name and without a visible document-page element are skipped;
  repeated anchor names use the first matching page.

## [1.95.0] — Clickable N-up and booklet links (2026-12-24)

- N-up, copies, and booklet PDF exports now emit link annotations for cross-reference
  text frames/table cells and external element URLs. Raster and vector N-up paths share
  the computed sheet rectangles; mirror-image exports reflect link rectangles too.
- Refactored link generation through a shared page context and added a vector N-up
  URI/cross-reference test. 816 tests pass; fmt/clippy clean.
- Page links, table-cell links, and URLs remain limited to the existing element/cell
  scope; rotated external-link elements and per-cell URL editing are still excluded.

## [1.94.0] — Update Generated Tables (2026-12-24)

- Added **Insert → Update Generated Tables** to rebuild Table of Contents and Index rows from
  current headings/index terms while preserving table position, column widths, and row-height
  pattern. Page cells keep live `{#refpage:...}` tokens.
- Added an app-level TOC refresh test. 815 tests pass; fmt/clippy clean.
- Refresh is manual, caps rows to the page's available height, and reads Index terms from the
  existing Index table's first column.

## [1.93.0] — 3D LUT import (2026-12-24)

- Added **Insert → Load LUT for Selected Picture...** for `.cube` 3D LUT files, plus **Clear LUT
  from Selected Picture**. Profiles are content-addressed, embedded in the document, and applied
  by the shared image pipeline at an adjustable amount.
- Added a trilinear 3D LUT sampler and `.cube` parser with identity/invert and validation tests.
  LUT profiles are registered from loaded documents and before PDF export. 814 tests pass;
  fmt/clippy clean.
- 1D LUTs are rejected; LUT_3D_SIZE is limited to 2..64; one LUT profile can be applied per picture.

## [1.92.0] — Text case conversion (2026-12-24)

- Added **Insert → Change Case** with UPPERCASE, lowercase, and Title Case for the selected text
  frame. Character runs are shifted through the existing run adjuster.
- Added case-conversion and app-level tests. 811 tests pass; fmt/clippy clean.
- Text case is destructive and unavailable for token-containing text, continuations, locked
  frames, or multi-frame selections.

## [1.91.0] — Image Hue and Lightness (2026-12-24)

- Image Adjustments now includes **Hue** (-180..180°) and **Lightness** (-100..100%) sliders,
  applied through an HSL round-trip after saturation. Existing saturation remains its own luma-mix
  control.
- Added HSL hue-rotation and lightness unit tests. 809 tests pass; fmt/clippy clean.
- Hue/Lightness are picture-only; the HSL model is global rather than selective color ranges.

## [1.90.0] — Shape Color Overlay (2026-12-24)

- Added **Insert → Shape Color Overlay...** for a selected shape. The overlay is stored in the
  document (`shape_overlays`) and blends the shape's fill and stroke colors non-destructively while
  preserving shape alpha and shadow.
- Canvas, Windows raster rendering, and vector PDF paths apply the overlay to solid fills, linear
  gradient stops, and strokes. Added model and vector-PDF tests. 808 tests pass; fmt/clippy clean.
- Shape-only: text and picture overlays remain separate, and there is no general effects stack,
  blend modes, bevel, or masks for shapes.

## [1.89.0] — Image Levels and Gamma (2026-12-24)

- Image Adjustments now includes **Levels** controls: input black point, white point, and midtone
  gamma. Black/white are percentages and gamma runs from 0.1× to 5.0×.
- Levels run in the shared image pipeline after exposure/white balance, preserving alpha and all
  other adjustment behavior.
- Added black/white remap and gamma tests. 806 tests pass; fmt/clippy clean.
- Levels are picture-only; there is still no tonal-curve editor or general per-element effects
  stack.

## [1.88.0] — Drop caps (2026-12-24)

- Added **Insert → Drop Cap (selected frame)**. It moves the first character of a standalone text
  frame into a larger bold drop-cap frame and enables a square wrap obstacle so the body text flows
  around it.
- Character runs in the body are shifted with the existing text-edit run adjuster. Added a drop-cap
  unit test. 805 tests pass; fmt/clippy clean.
- Drop caps require a standalone non-artistic text frame and remove the first character from the
  body; they are a typographic object pair, not a live linked drop-cap property.

## [1.87.0] — Page-bottom footnotes from endnote markers (2026-12-24)

- The Endnotes dialog now includes **Page Footnotes**: it scans the active page's text frames and
  table cells for `{#endnote:N}` markers and inserts a static Page Footnotes text frame at the
  page bottom, listing only notes referenced on that page.
- Added a marker-scanning unit test. 804 tests pass; fmt/clippy clean.
- This is still an endnote marker store with manual/static page-bottom placement; there is no
  automatic per-page footnote numbering/reflow or true footnote reference tracking.

## [1.86.0] — External element hyperlinks (2026-12-24)

- Added **Insert → Hyperlink...** to attach, replace, or remove an external URL on the selected
  element. Hyperlinks are stored in the project (`hyperlinks`) and included in the content
  fingerprint.
- Single-page raster and vector PDF exports make the whole element a `/Link` annotation with a
  `/URI` action. Internal cross-reference links continue to use page destinations.
- Added an external URI PDF test. 803 tests pass; fmt/clippy clean.
- N-up/booklet sheets, rotated-element link rectangles, named PDF destinations, and link editing
  for individual table cells are still not supported.

## [1.85.0] — Clickable table-cell cross-references (2026-12-24)

- Single-page PDF link extraction now also resolves cross-reference tokens inside table cells.
  Each linked cell becomes its own `/Link` annotation using the table's actual cell geometry
  (including merged-cell spans), and the TOC/Index page cells therefore become clickable.
- Added a table-cell cross-reference PDF test. 802 tests pass; fmt/clippy clean.
- Rotated tables, N-up/booklet sheets, arbitrary URL hyperlinks, and named PDF destinations are
  still not linked.

## [1.84.0] — Color Overlay blend modes (2026-12-24)

- The image **Color Overlay** effect now supports **Normal, Multiply, Screen, and Overlay** blend
  modes, with the existing opacity slider controlling blend strength.
- Added multiply/screen overlay tests. 801 tests pass; fmt/clippy clean.
- Blend modes are currently limited to the picture color-overlay effect; there is still no general
  per-element effects stack, mask stack, or bevel effect.

## [1.83.0] — Vector Wave/Arc Warp (2026-12-24)

- Added a **Warp Path...** context command for vector paths and supported shapes. Supported shapes
  are converted to editable paths as part of the operation.
- Warp dialog offers **Wave** and **Arc** modes with amplitude, wave frequency, and edge
  subdivisions. Edges are sampled into polygons before warping; nodes are clamped to element bounds.
- Added vector-warp unit tests. 800 tests pass; fmt/clippy clean.
- This is a destructive polygon-node warp, not a live effect: no Bezier handles, mesh grids, or
  non-destructive warp envelopes yet.

## [1.82.0] — Image Glow (2026-12-24)

- Image Adjustments now includes a non-destructive **Glow** slider (0..100%). Highlights are
  extracted, box-blurred, and screen-blended back into the RGB image while preserving alpha.
- Added a highlight-bloom test. 798 tests pass; fmt/clippy clean.
- Glow is picture-only; vector elements and a general effects stack still do not have glow,
  bevel, blend modes, or masks.

## [1.81.0] — Live Index page numbers (2026-12-24)

- Generated Index entries now retain one target element per matched page and write
  `{#refpage:<element-id>}` tokens into the Pages cells instead of static labels.
- Index page cells therefore update through the existing table-cell token renderer on canvas,
  raster/print, and vector PDF. Terms remain static; regenerate after term/content changes.
- Extended index-entry coverage for page targets. 797 tests pass; fmt/clippy clean.

## [1.80.0] — Image Color Overlay (2026-12-24)

- Image Adjustments now includes a non-destructive **Color Overlay** color swatch and 0..100%
  opacity. RGB is blended toward the overlay color in the shared image pipeline while alpha is
  preserved; it applies to canvas, print, PDF, and copied images.
- Added an overlay blend/alpha test. 797 tests pass; fmt/clippy clean.
- This is a picture-only overlay effect, not a full vector/photo effects stack; no blend modes,
  bevel, masks, or per-element effects list yet.

## [1.79.0] — Clickable cross-reference PDF links (2026-12-24)

- Single-page PDF exports now add internal `/Link` annotations for visible text frames containing
  cross-reference tokens. The annotation covers the text frame and targets the exported page of
  the first resolvable reference (Heading or named anchor).
- Implemented in both raster and vector single-page builders; annotations are attached to page
  `/Annots`. Whole-frame link rectangles are used because token-level glyph bounds are not tracked.
- Added vector extraction and raster annotation tests. 796 tests pass; fmt/clippy clean.
- N-up/booklet, TOC/Index table cells, arbitrary URL hyperlinks, and named PDF destinations are not
  included yet.

## [1.78.0] — Live TOC page numbers (2026-12-24)

- Generated Table of Contents page cells now store `{#refpage:<heading-id>}` tokens instead of
  static labels. Table-cell rendering expands live tokens on the canvas, raster/print path, and
  vector PDF, so TOC page numbers update when headings move.
- Table cells generally gain token expansion in all renderers, while cell editing still shows the
  raw cell text/token. TOC entries themselves remain a static editable table.
- Added a vector-PDF table-token test. 794 tests pass; fmt/clippy clean.

## [1.77.0] — Endnotes (2026-12-24)

- Added **Insert → Endnotes...** with in-document endnote text storage, editable endnote list,
  insertion of live markers (`{#endnote:N}` resolving to `[N]`), and generation of a static
  editable Endnotes text frame on the active page.
- Endnotes are serialized (`endnotes`) and included in the content fingerprint. Marker insertion
  follows the same selected-text-frame/new-text-frame flow as cross-references.
- Added token-resolution coverage for endnotes. 793 tests pass; fmt/clippy clean.
- Page-bottom footnotes, automatic numbering/reflow, and clickable note links are not included.

## [1.76.0] — Named anchors (2026-12-24)

- Added **Insert → Anchors...** to create/retarget or remove user-named anchors on a selected
  object. Anchors are stored in the project (`anchors`) and included in the content fingerprint.
- Cross-references can now target named anchors with `{#refpage:anchor:<name>}`; the picker lists
  Heading 1..6 targets and anchors together. Removing an anchor leaves the target object intact.
- Expanded cross-reference token tests for named anchors. 793 tests pass; fmt/clippy clean.
- Anchors are not yet clickable hyperlinks or PDF named destinations.

## [1.75.0] — Auto Tone and Auto White Balance (2026-12-24)

- Image Adjustments now includes **Auto Tone** (histogram percentile exposure/contrast suggestion)
  and **Auto White Balance** (gray-world temperature/tint suggestion) buttons.
- Both analyze the source image pixels and only update their relevant sliders; existing manual
  saturation, effects, and other adjustments are preserved.
- Added auto-tone/white-balance unit tests. 793 tests pass; fmt/clippy clean.
- These are simple histogram/gray-world helpers, not trained scene analysis or RAW development.

## [1.74.0] — N-up/booklet PDF bookmarks (2026-12-24)

- PDF bookmarks now also emit for N-up and booklet exports, in both raster and vector builders.
  Heading pages map to the exported sheet page object; repeated copies map to the first matching
  sheet.
- The vector N-up catalog now resolves bookmark and OutputIntent object IDs after image/sheet
  allocation, so N-up exports can also carry the sRGB OutputIntent.
- Added N-up bookmark mapping/vector PDF tests. 791 tests pass; fmt/clippy clean.
- Internal anchors/hyperlinks and footnotes/endnotes remain pending.

## [1.73.0] — Live page cross-references (2026-12-24)

- Added **Insert → Cross-Reference...**, listing Heading 1..6 targets with their current page
  labels.
- Cross-references use live tokens (`{#refpage:<element-id>}`) resolved through the document
  page-numbering rules, so page labels update when the target moves.
- Inserting appends to the selected text frame, or creates a new text frame when none is
  selected. The first frame of a threaded story is required.
- Added token-resolution tests. 790 tests pass; fmt/clippy clean.

## [1.72.0] — sRGB PDF output intent (2026-12-23)

- Added an optional **Embed sRGB ICC OutputIntent** control in Export Studio. Press Ready and
  Flattened Archival enable it; other profiles leave it off.
- Single-page raster and vector PDF exports can now embed the system sRGB ICC profile as a PDF
  OutputIntent (`/GTS_PDFA1`), declaring RGB content as sRGB without converting it.
- Added raster/vector output-intent tests using a synthetic ICC payload. 789 tests pass;
  fmt/clippy clean.
- This is RGB/sRGB color declaration only: no CMYK conversion, no soft-proof engine, and no PDF/A
  certification.

## [1.71.0] — Linked symbols (2026-12-23)

- Added **Insert → Symbols → Create Symbol from Selection, Insert Instance, Update Symbol from
  Selection, and Detach Symbol**.
- A symbol stores a relative template of a group/selection. Inserting creates fresh grouped
  elements; updating captures the selected instance's current layout and rescales other
  instances to their existing bounding boxes.
- Symbol definitions and group associations are serialized (`symbols`, `symbol_groups`) and
  included in the content fingerprint. Symbol templates are rendered as ordinary native objects.
- Added symbol capture/scaling tests. 787 tests pass; fmt/clippy clean.

## [1.70.0] — Photo grain and blur adjustments (2026-12-23)

- Added non-destructive **Blur** and **Grain** sliders to Image Adjustments (0..100%).
- Blur is a separable box blur whose radius scales with the image; Grain is deterministic
  monochrome film-grain noise. Both run through the shared image pipeline and preserve alpha.
- Added blur and grain unit tests. 786 tests pass; fmt/clippy clean.
- This is a selected Affinity Photo-style live-filter step, not a full raster/photo suite.

## [1.69.0] — Nested PDF bookmark outlines (2026-12-23)

- PDF bookmarks now build a nested outline tree from Heading 1..6 levels instead of a flat list.
  Chapter/parent entries carry child First/Last/Count links, and siblings carry Prev/Next links.
- Added a nested-outline unit test. 784 tests pass; fmt/clippy clean.
- N-up/booklet exports still do not emit bookmarks; PDF outline generation remains single-page.

## [1.68.0] — PDF bookmarks from headings (2026-12-23)

- Single-page PDF exports now emit a PDF **Outlines** tree from **Heading 1..6** text frames.
  Bookmarks target the exported page object, and heading levels are reflected with indentation.
- Works for both the raster PDF builder and the experimental vector PDF builder, including tagged
  vector exports. Page selection/order maps bookmarks to the exported page objects.
- N-up/booklet exports do not emit bookmarks yet. Added a raster/vector bookmark test; 783 tests
  pass, fmt/clippy clean.

## [1.67.0] — Generated Index (2026-12-23)

- Added **Insert → Index...** with a term list dialog. Oxide searches text frames and table cells
  for whole-word, case-insensitive matches and inserts an editable two-column Term/Pages table
  with resolved page labels.
- Repeated occurrences on one page are listed once; unmatched terms are omitted. Matching pages
  follow document order, while terms are sorted alphabetically. The table truncates to fit the
  current page.
- Added a reusable index parser/search in the `publication` module. 782 tests pass; fmt/clippy
  clean.
- This is a generated index, not a marked-index system: there are still no index markers,
  cross-references, footnotes/endnotes, anchors, hyperlinks, or PDF bookmarks.

## [1.66.0] — Generated Table of Contents (2026-12-23)

- Added **Insert → Table of Contents**, which scans document text frames linked to Heading 1..6
  paragraph styles and inserts an editable two-column contents table with resolved page numbers
  (honoring sections and page-number formats).
- Headings are collected in page/visual order, indented by heading level, and truncated to fit
  the current page. The generated contents is a normal table, so it can be restyled and edited.
- Added a reusable `publication` module for heading discovery. 780 tests pass; fmt/clippy clean.
- This is the first long-document phase: the contents table is static until regenerated. Index,
  cross-references, footnotes/endnotes, anchors, hyperlinks, and PDF bookmarks are still pending.

## [1.65.0] — Export Studio profiles (2026-12-23)

- Added **File → Export Studio...** with Screen RGB, Office Print, Press Ready, Grayscale
  Proof, Flattened Archival, and Tagged Accessible profiles. Each card sets DPI, vector/raster
  PDF mode, JPEG quality, crop marks, grayscale, and tagging.
- Added flattened raster **grayscale PDF export** and made vector output fall back to raster
  when grayscale is requested. Grayscale conversion is covered by a unit test.
- Added Export Studio dialog state and dialog gating. 779 tests pass; fmt/clippy clean.
- Note: this release does not include true CMYK conversion, ICC profile selection/embedding, or
  certified PDF/A output; the dialog states this limitation explicitly.

## [1.64.0] — Editable vector paths and boolean operations (2026-12-23)

- Added **Convert Shape to Path**, **Edit Path Nodes...**, and a **Shape Operations** submenu with
  Unite, Intersect, and Subtract for supported closed shapes/paths.
- Path nodes are edited in a dedicated grid editor (normalized coordinates, insert/remove,
  reverse, closed flag); double-clicking a path opens the same editor.
- Converted shapes keep fill, stroke, and shadow, and paths render on the canvas, Windows print
  rasterizer, and vector PDF. Boolean results use the largest contour and report when
  holes/multiple islands were simplified.
- Duplicate path shapes use the existing group/image pipeline and the stored `vector_path` field;
  path nodes are included in content hashing. 778 tests pass; fmt/clippy clean.

## [1.63.0] — Text Effects inspector (2026-12-23)

- Added a **Text Effects** section to the text inspector with one-click Ink, Display, Editorial
  Blue, Gold Leaf, Neon, Chalk, and Soft Shadow looks.
- Text looks remain editable through the existing Text Outline and Text Drop Shadow controls;
  curved text and ordinary text share the same style fields.
- 775 tests pass; fmt/clippy clean.

## [1.62.0] — Native grouped charts (2026-12-23)

- Added **Insert → Chart...** for bar, stacked bar, and line charts, with a title and a
  multi-series data grid (categories, series names, negative-capable numeric values).
- Charts are built from grouped native shapes and text frames, so they move, scale, group,
  print, and export through the existing vector PDF pipeline without a second renderer.
- Click a chart and use **Edit Chart...** from the context menu or **Insert → Edit Selected
  Chart...** to rebuild it in place at its current group bounds.
- Chart definitions are serialized in `chart_groups` and included in the content fingerprint.
  775 tests pass; fmt/clippy clean.

## [1.61.0] — Style Gallery (2026-12-23)

- Added **View → Style Gallery...** with searchable shape, text, and image presets.
- Shape looks style fill, stroke, and shadow; text looks style color, outline, and shadow;
  image looks apply the non-destructive adjustment presets.
- Presets apply to every matching unlocked selected object in one undoable step, leaving the
  gallery open for trying another look.
- Added a quick gallery menu entry and modal-style workflow rendering. 773 tests pass;
  fmt/clippy clean.

## [1.60.0] — Smart connectors with live attachment routing (2026-12-23)

- Added **Smart Connectors**: select exactly two unlocked objects, then use the top-bar link
  button or **Connect with Smart Connector** in the context menu.
- Connectors attach to facing sides, reroute automatically when target objects move, resize, or
  rotate, and refresh their stored bounding boxes for selection and saving.
- Added **Detach Smart Connector** in the context menu and top-bar selection badge to turn an
  attached connector into a free-standing orthogonal connector.
- Smart connector geometry is rendered from the live route on canvas, Windows raster printing,
  and vector PDF, and shadows honor the routed path. Copy/paste, duplication, page duplication,
  snippets, and page re-keying remap attachments or detach orphaned connectors.
- New target references are serialized on the element and included in content hashing. 770
  tests pass; fmt/clippy clean.

## [1.59.0] — Non-destructive image adjustments (2026-12-23)

- Added **Image Adjustments** in the Image inspector and a top-bar **Adjust** menu with
  Brightness, Contrast, Saturation, Exposure, Temperature, Tint, Highlights, Shadows, Sharpen,
  and Vignette controls.
- Added reusable looks: **Warm, Cool, Vivid, Fade, High Contrast, Portrait**, plus Reset.
- The shared image pipeline applies adjustments before color mode for the canvas, Print Preview,
  Windows printing, raster PDF, vector PDF, displayed-image clipboard copy, and Clip Image to
  Shape. Clip-to-shape bakes the adjusted result and clears the adjustment stack.
- Adjustments are stored on the picture frame, leaving source files untouched. Image cache keys
  (canvas, print, vector PDF, and GC) include an adjustment fingerprint; while sliders are
  dragged at most one decode per source asset is kept in flight.
- Image swapping now carries the adjustment stack with the other image content.
- Document repair/validation clamps and validates adjustment ranges; filters remain offline and
  deterministic. 767 tests pass; fmt/clippy clean.

## [1.58.6] — Prefer the modern Print property sheet (2026-12-23)

- When `PrintDlgExW` fails with the callback object, the print flow now retries
  `PrintDlgExW` **without** the callback first, keeping the modern themed Print property sheet.
  The legacy `PrintDlgW` dialog is now only the final fallback if both themed attempts fail.
- The app still applies the pre-spool copies safety net in the fallback path.
- Updated README/About/Help wording for the modern-dialog preference. 762 tests pass;
  fmt/clippy clean.

## [1.58.5] — Restore Print and harden the print callback (2026-12-23)

- Fixed the unresponsive Print button introduced by the `PrintDlgEx` callback path. The callback
  object now also implements `IObjectWithSite` and returns `IPrintDialogServices` through
  `SetSite`, matching the documented `PrintDlgEx` callback requirements.
- Added a fallback to `PrintDlgW` when `PrintDlgExW` fails. Both paths now surface a real
  Windows dialog error instead of silently doing nothing; cancel remains silent.
- Kept the driver preset/Printer Copies preservation logic in the fallback path through the
  pre-spool `DM_COPIES` + `ResetDCW` safety net.
- Expanded the callback test for the `IObjectWithSite` lookup. 762 tests pass; fmt/clippy clean.

## [1.58.4] — Keep app copies across printer presets (2026-12-23)

- The Print property sheet now uses `PD_EXCLUSIONFLAGS` with
  `PD_EXCL_COPIESANDCOLLATE` so driver property pages do not duplicate Copies/Collate controls.
- Added an `IPrintDialogCallback::HandleMessage` path for the native Copies edit. When a printer
  preset or driver Properties dialog writes a new copy count while the Copies edit is not
  focused, the app restores its **Copies of print job** value. Deliberate edits to the native
  Copies field (typing or the spinner) are detected and preserved.
- Added a final pre-spool safety net: if the selected driver preset still left a different
  copies value and the user did not edit the native Copies field, `DM_COPIES` is reapplied and
  `ResetDCW` updates the printer DC before `StartDoc`.
- The driver's own **Printing Preferences** preset editor may still display the preset's saved
  copy count while it is open; after it closes, the native Print dialog and the job use the app
  value. 762 tests pass; fmt/clippy clean.

## [1.58.3] — Preserve print copies when switching printers (2026-12-23)

- Switched the Windows print flow from `PrintDlgW` to `PrintDlgExW` with an
  `IPrintDialogCallback` whose `SelectionChange` suppresses the native dialog's automatic reset
  of Copies, Collate, and Print Range. Changing printers now keeps the application's
  `Copies of print job` value instead of falling back to 1.
- Added page-range handling for `PrintDlgExW` (single range, matching the previous behavior) and
  retained driver-managed copy/collation output.
- Added a callback unit test for interface lookup and the suppressed-reset return value, and
  documented the behavior in README, About, and Help. 762 tests pass; fmt/clippy clean.

## [1.58.2] — Print Setup can reach the full app screen height (2026-12-23)

- Let the Print Setup window move across the full app screen rectangle instead of stopping at
  the central workspace area between the top menus and bottom status bar. With its bounded
  height, the title bar can now be dragged all the way toward the top or bottom of the screen.
- Updated the README, About, and Help wording for the full-screen movement range. 761 tests
  pass; fmt/clippy clean.

## [1.58.1] — Move Print Setup window vertically (2026-12-22)

- Bounded the Print Setup dialog height to the workspace height minus a movement margin
  (clamped to 460–560 pt) and set a matching window max height. The dialog no longer fills the
  entire workspace height, so its title bar can be dragged vertically as well as horizontally.
- Kept the left settings pane scrollable and sized the preview from the bounded dialog height,
  so print controls remain reachable at the new height.
- Added a regression test for the bounded dialog-height calculation and updated the README,
  About, and Help text. 761 tests pass; fmt/clippy clean.

## [1.58.0] — Curved text inline editing (2026-12-22)

- Curved text frames now use the normal inline editor on click and F2, including caret placement,
  selection, word selection, typing, paste, and IME through the existing text editor.
- While a curved frame is being edited, the canvas hides the arc glyphs and shows a temporary
  **flat editing preview**. Finishing the edit (Esc or clicking away) restores the curved
  rendering while keeping the `text_path` settings; the path is not removed by editing.
- Added a canvas hint for this temporary flat-edit state and updated the Text inspector caption,
  Help, README, About, and the curved-text limits. The initial click/caret mapping and the edit
  session itself remain straight during the preview; inline character runs and
  underline/strikethrough still do not apply to curved glyphs.
- Added a regression test covering typing into a curved frame and preserving the curved path
  after exiting inline editing. 760 tests pass; fmt/clippy clean.

## [1.57.0] — Curved text for logos and badges (2026-12-22)

- Added **Insert → Curved Text (Arc)** and **Inspector → Curved Text** for any text frame.
  Text frames can now render single-line text on an arc or full circle.
- Added path controls for Start angle, Sweep angle, Baseline offset, Tracking, Start/Center/End
  alignment, and Fit text to path, plus Top arc, Bottom arc, and Full circle presets. Negative
  sweeps support bottom arcs and reverse reading direction; short full-circle text is centered
  at the top.
- Added shared ab_glyph-based path layout with glyph rotation at the path tangent. Glyph
  positions are consistent across canvas, Windows print, Print Preview, raster PDF, and the
  vector PDF path (base-14 substitutions apply as with other vector text).
- Curved text keeps editable text in the document, supports font size/family/bold/italic,
  fill, outline, drop shadow, page/serial/CSV token expansion, templates, copy/paste, undo,
  and repair/validation of path settings.
- Inline canvas editing is disabled for curved text (edit content in the inspector);
  underline/strikethrough are not applied to curved glyphs. Curved text is single-line and
  ascenders may extend outside the frame box.
- Updated README, About, Help, changelog, and added layout, serialization, raster, and vector
  PDF regression tests. 759 tests pass; fmt/clippy clean.

## [1.56.0] — Back-side duplex registration compensation (2026-12-22)

- Added **Print Setup → Duplex Registration** with an enable switch and back-side X/Y offsets
  from −25.4 to +25.4 mm. Positive X shifts back-side content right; positive Y shifts it down.
- Applied the offset to odd output sheet indices (booklet back sides, N-up/one-page second
  sides) in Windows printing and Print Preview. PDF export and the document itself are unchanged.
- Added offsets to print setup serialization/repair/validation and preview-cache hashing.
- Updated How It Works/Help/README documentation. 752 tests pass; fmt/clippy clean. Installer
  smoke: `oxide-diag 1.56.0`.

## [1.55.1] — Neutral default shape colors (2026-12-20)

- Changed new area-shape defaults to a neutral fill (`#F2F4F7`) and dark slate border
  (`#374151`) at 1.25 pt. Lines, arrows, and connectors use no fill and the same stroke.
- Changed empty picture-frame placeholders to `#F7F8FA` fill and `#9CA3AF` border.
- Aligned the active fill/outline swatch defaults with the new shape defaults.
- Updated README and Help documentation. 751 tests pass; fmt/clippy clean. Installer smoke:
  `oxide-diag 1.55.1`.

## [1.55.0] — Image clipping to shapes (2026-12-20)

- Added **Clip Image to Shape** to the canvas context menu when exactly one picture frame and
  one closed shape above it are selected. All closed area shapes are supported; line, arrow,
  dimension-line, and connector shapes are rejected.
- The shape is removed after clipping and Undo restores both objects. The result is baked into
  a transparent PNG in the project's managed image folder (crop, flips, and color mode are applied
  before masking, and the image frame is normalized to a plain clipped picture).
- Added shape-mask rendering, clipping tests, README/About/Help documentation, and a regression
  test. 750 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.55.0`.

## [1.54.1] — Fix automatic update installer path (2026-12-20)

- Fixed auto-update **Install and Restart** failing on normal Windows installations and
  reopening the previous version. The helper was passing a Rust-canonicalized `\\?\` path to
  Inno Setup's `/DIR`, which is not a valid folder name; the path is now normalized before the
  update launcher runs.
- Added a regression test for verbatim-path normalization. 745 tests pass; fmt/clippy clean.
  Installer smoke: `oxide-diag 1.54.1`.

## [1.54.0] — Apache-2.0 relicensing and SignPath readiness (2026-12-19)

- Relicensed Oxide Studio Publisher from the custom Donationware License to the
  **Apache License 2.0**. Donations remain optional; the no-resale restriction and commercial
  redistribution restriction were removed.
- Added `NOTICE` and updated the package to include `NOTICE`, privacy policy, code-signing, and
  design documentation.
- Added the README **Code signing policy** and `docs/PRIVACY.md`; documented SignPath Foundation
  application status and the local-only data/network behavior.
- Release workflow signs and verifies the final Inno Setup installer in addition to
  `oxide-studio-publisher.exe` and `oxide-diag.exe` when signing secrets are configured, with
  stricter signing-secret validation and temporary PFX cleanup.
- Added PFX/P12 ignore patterns. Public releases remain unsigned until SignPath approval or a
  certificate is configured.
- Updated About and Help license wording. 744 tests pass; fmt/clippy clean. Installer smoke:
  `oxide-diag 1.54.0`.

## [1.53.2] — Lean About dialog and changelog split (2026-12-19)

- Reduced the About dialog to identity, license, a one-sentence offline guarantee, and an
  Updates section. Removed the feature-grid marketing block; features remain in Help and README.
- Simplified the startup update checkbox label; the GitHub/network explanation now lives in the
  Updates section and update confirmation flow.
- Moved the long release history out of README; the top-level pitch now links to this CHANGELOG.
- 744 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.53.2`.

## [1.53.1] — Trust and privacy positioning (2026-12-19)

- Reworked the README top section with a concise pitch, download/issue/license links, and
  a dedicated **Network & Privacy** section. Replaced “works completely offline” with the
  accurate **offline-first** positioning and documented the exact GitHub endpoints used by
  update checks.
- Added explicit acknowledgment of unsigned installers before **Install and Restart**.
- Clarified in About and Help that update checks are the only network feature, startup checks
  are off by default, and document/image/settings data stays local.
- 744 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.53.1`.

## [1.53.0] — Automatic updates (2026-12-19)

- Added **Help → Check for Updates...** and an About dialog button. The app reads the latest
  public GitHub Release, compares versions, shows release notes and installer size, and can open
  the release page.
- Added opt-in **Check for updates on startup** (off by default, 24-hour check cache) with a
  non-blocking notification when a newer release exists.
- Added HTTPS installer download with published **SHA-256 verification**, background check/download
  workers, and **Install and Restart** (saves settings, blocks when documents have unsaved changes,
  runs the installer silently in the current install folder, and relaunches the app).
- Releases remain unsigned; the About dialog and update window warn about this and about the
  GitHub/network access used by update checks.
- Updated About, Help, README, and release notes. 744 tests pass; fmt/clippy clean. Installer
  smoke: `oxide-diag 1.53.0`.

## [1.52.1] — Documentation sync (2026-12-19)

- Updated the About dialog and Help Center to describe flattened PSD, PDF page 1, camera RAW,
  and multi-page PDF import, including page ranges, DPI choices, destinations, and their
  flattened/uneditable limits.
- Kept README, in-app Help, About capabilities, and CHANGELOG aligned with the new import features.
- 740 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.52.1`.

## [1.52.0] — Multi-page PDF import (2026-12-19)

- Added **File → Import PDF Pages...** with page-range parsing (`1`, `1-5`, `2,4,7-9`,
  `all`), 150/300/600 DPI choices, and a 200-page source limit.
- New-document mode renders each selected PDF page as a flattened picture at the chosen
  DPI on its own page; the document page size follows the first selected page. Current-page mode
  places one selected page as a picture (or fills a selected empty picture frame).
- Added aggregate render memory limits and page-range/unit tests. 740 tests pass;
  fmt/clippy clean. Installer smoke: `oxide-diag 1.52.0`.

## [1.51.0] — PSD, PDF, and camera RAW import (2026-12-19)

- Added **flattened PSD import** for 8-bit RGB/grayscale PSDs, preserving the merged composite
  and transparency. PSD layers, masks, and live text are not retained; CMYK and 16-bit PSDs are
  rejected (PSB is not supported).
- Added **PDF page import**: page 1 is rendered at 300 DPI as a flattened raster (with standard
  fonts/embedded fonts). PDF text/vector editing and page selection are not included.
- Added **camera RAW import** via the bundled FlashRaw decoder (DNG, CR2/CR3, NEF/NRW, ARW,
  RAF, RW2, ORF, PEF, SRW, and more), with WIC fallback where available. Added explicit
  memory/dimension limits and 300 DPI natural sizing.
- Updated the image picker, drag-and-drop support, Help text, README, and format limits.
- 738 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.51.0`.

## [1.50.0] — Centimeter measurements (2026-12-18)

- Added **centimeters (cm)** to the workspace `UnitSystem` alongside inches, millimeters, and points.
  Rulers, cursor/status readouts, page setup, numeric field steps, grid/snap intervals, bleed readout,
  Help text, and the ruler-corner unit cycle now support cm.
- Added cm to the Batch / ID Sheet Imposition unit selector and its point conversions.
- Added conversion/format and document-serialization tests. 732 tests pass; fmt/clippy clean.

## [1.49.1] — Dependency audit and CI hardening (2026-12-18)

- Upgraded the ZIP dependency from 2.6.1 to 9.10.0 to clear the RustSec advisories
  (RUSTSEC-2026-0367, -0368, -0369, -0429, -0545, -0548); adapted ZIP entry-name handling to the
  new `ZipResult<Cow<str>>` API.
- Fixed oversized BMP/DIB test fixtures that could request 17,179,869,238 bytes (the
  `i32::MIN` height case) and OOM a 16 GiB CI runner. Oversized headers now use header-only
  fixtures with a 64 MiB allocation guard.
- Granted `checks: write` to the CI workflow so `rustsec/audit-check` can publish its check result.
- 730 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.49.1`.

## [1.49.0] — Donationware License (2026-12-17)

- Added the **Oxide Studio Publisher Donationware License 1.0** (`LICENSE`): free to use,
  including commercial use; optional donations; the software itself may not be sold; copies and
  modified distributions must retain the license/notice and same terms.
- Added the license to Cargo package metadata, the release package/installer, README, About, and
  Help. Removed the old "no license file" note.
- 730 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.49.0`.

## [1.48.0] — Stepwise stacking order and unselected drop targets (2026-12-17)

- Added **Bring Forward** and **Send Backward** one-step Z-order commands alongside
  Bring to Front / Send to Back. Multi-selections move as a block and keep relative order.
- Added commands to the Arrange menu, contextual **More** menu, and canvas context menu;
  shortcuts are `Alt+]` / `Alt+[` (with `Home` / `End` for front/back). Help shortcut reference
  updated.
- Image drops now target the topmost picture frame under the pointer regardless of the current
  selection, and still skip unrelated objects layered above the frame. The target frame is
  selected after the image is placed/replaced.
- More reliable OS drop targeting: uses the real cursor position (Windows) for Explorer/OLE drags
  because the dropped-file event does not carry a pointer position and egui's last pointer can be
  stale.
- Added tests for stepwise Z-order behavior, selection remapping, unselected drop targets under a
  covering object, and updated test count to 730. Verified OS cursor conversion against egui's
  pointer position.
- 730 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.48.0`.

## [1.47.1] — Dialog overflow fixes (2026-12-17)

- Fixed the About dialog's capability rows overflowing into the scrollbar/right edge. Long
  descriptions now wrap inside a fixed label column, and the dialog's footer buttons stay pinned
  below a bounded scroll area.
- Fixed the Help Center keyboard-shortcuts table: action text now wraps inside the right pane
  instead of being clipped at the window edge, and column widths stay aligned.
- Removed a forced minimum content width in the Help right pane that could cause horizontal
  overflow at narrow window sizes.
- Verified at 125% and 150% UI scale with screenshots; scrolled content remains reachable.
- 727 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.47.1`.

## [1.47.0] — Remember window position and size (2026-12-17)

- Saves the last normal window position, inner size, and maximized state in app settings; restored
  on launch with a virtual-screen safety clamp so a disconnected monitor does not strand the window.
- Window tracking runs only while not minimized/maximized/fullscreen, preserving the last normal
  rectangle when the app is closed maximized.
- Settings are persisted on graceful exit. Verified by moving/resizing the live window, closing,
  relaunching, and confirming the exact restored rectangle.
- 727 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.47.0`.

## [1.46.0] — First-run welcome tour and drag-and-drop affordance (2026-12-17)

- Added a four-step first-run welcome tour (pages, drag-and-drop, layout tools, save/print/share)
  with Back/Next/Skip controls and replay from Help → Welcome Tour.
- Persisted `onboarding_complete` in settings; the tour is shown once on a normal first launch.
  Opening a `.oxpub` from Explorer skips it so the project is never delayed.
- Added a foreground drop-target card while files are dragged over the window. Existing drop
  handling remains: images place/fill, DOCX imports pages, and `.oxpub` opens a project.
- Added Help/README documentation for both features.
- 727 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.46.0`.

## [1.45.0] — Optional donation support (2026-12-17)

- Added **Support Development** entry points in the About footer and Help sidebar.
- Added a support dialog with BDO, GCash, and PayPal tabs. Each tab shows a QR image and
  instructions; BDO and GCash QR areas are cropped from the supplied payment posters so the codes
  display larger. QR textures are decoded on demand and cached while the app runs.
- Declared the app free to use in README, About and Help; donations are optional and do not unlock
  features.
- 727 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.45.0`.

## [1.44.0] — File association, CLI open, priority and larger icon (2026-12-17)

- Inno Setup now registers `.oxpub` under `HKCU\Software\Classes` with the
  `OxideStudio.oxpub` ProgID, executable icon, and open command
  `"oxide-studio-publisher.exe" "%1"`. `ChangesAssociations=yes` notifies Explorer; uninstall
  removes the association. The app accepts a `.oxpub` path from the command line (Windows
  double-click / Open With) and opens it after any recovery prompt is resolved, so recovery data
  is never overwritten.
- Added a Windows process-priority boost to **Above Normal** at startup.
- Enlarged the page/“O” mark inside the icon tile so it reads better at taskbar/shortcut sizes;
  regenerated PNG/ICO assets.
- `open_initial_project_from_args` helper plus a unit test for argument selection.
- 727 tests pass; fmt/clippy clean. Installer smoke and registry verification: `.oxpub` points to
  `OxideStudio.oxpub`, open command points to the installed exe, and uninstall removes both.

## [1.43.0] — Application icon (2026-12-17)

- Added a new Oxide Studio Publisher icon: a white page with folded corner, amber bookmark and
  blue "O" ring on a blue tile. Source raster/ICO assets live in `assets/`, and
  `scripts/generate_icon.py` regenerates them (Pillow).
- Embedded the icon into the Windows executable via `winres` build dependency (`build.rs`), set it
  as the egui window/taskbar icon from `assets/oxide-icon.png`, and used it as the Inno Setup
  installer icon (`SetupIconFile`).
- Added multi-resolution ICO entries from 16 to 256 px, with simplified artwork at 16/20/24 px.
- 726 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.43.0`.

## [1.42.7] — Focus docs on capabilities (2026-12-17)

- Removed repeated unsupported-feature disclaimers from README, About and Help (CMYK/spot/ICC,
  PDF/X, CorelDRAW/AI/PSD/PDF import, embedded fonts). The app does not claim these features, so
  the copy now focuses on what it actually does.
- Kept the positive office/SME positioning and the experimental PDF vector-path note.
- 726 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.42.7`.

## [1.42.6] — Drop obsolete "prepress suite" wording (2026-12-17)

- Removed the remaining "prepress replacement/suite" phrasing from the README, About modal,
  Help start page, and built-in sample content. The app is described simply as an office/SME
  publishing tool; its output is RGB PDF/JPG, with the printer/RIP handling output color.
- Kept the concrete capability limits (no CorelDRAW/AI/PSD/PDF import, no CMYK/spot/ICC/PDF-X,
  no embedded fonts) without positioning the product against an obsolete category.
- 726 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.42.6`.

## [1.42.5] — Honest positioning for office/MSME publishing (2026-12-17)

- Added a "Who this is for" section to the README and clarified that Oxide Studio is an
  office/school/barangay/MSME publishing tool, not a professional prepress replacement.
- Documented the compatibility boundary explicitly: no CorelDRAW/AI/PSD/PDF layout import, no
  CMYK/spot colours, ICC, PDF/X or embedded fonts; print shops needing those should keep
  CorelDRAW/Illustrator/InDesign/Photoshop.
- Updated the About modal and Help start page with the same honest scope statement. Changed the
  visible "Prepress Layers" labels to "Layout Layers", "Commercial Preflight" to "Preflight",
  "Commercial Crop & Bleed Marks" to "Crop & Bleed Marks", and toned down press-quality hover copy.
- Updated the package/product description and source header from "Prepress Suite" to
  "Desktop Publishing for Offices, Schools & Small Businesses".
- No engine or format changes. 726 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.42.5`.

## [1.42.4] — Readable compact typography (2026-12-17)

- Raised the UI type scale for 1x/non-Retina readability: captions 10.5→11.5 pt, small text
  11→12 pt, labels/buttons 12→12.5 pt, body 12.5→13 pt, section 13→14 pt, title 15→16 pt, display
  18→19.5 pt. Menus, buttons, inspector labels and help copy are noticeably larger at 100%
  (Compact) without changing the UI scale multiplier.
- Added **150% (Largest)** to View → UI Scale for users who need larger text. Existing 100%,
  115% and 125% choices remain.
- Kept the inline WYSIWYG editor's invisible `TextEdit` row metrics at the legacy 12 pt style so
  growing chrome typography does not make single-line/horizontal-overflow frames claim a vertical
  scroll viewport. The rich galley still uses document typography.
- 726 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.42.4`.
- Live 100% screenshot confirmed the larger type fits the layout without clipping.

## [1.42.3] — UI chrome polish (2026-12-17)

- Top-level menu labels now read as a calm text bar at rest (transparent inactive fill/stroke);
  hover/open states retain the app's rounded highlight and accent border.
- The active document title in the contextual strip is now a neutral semibold label rather than
  accent-blue secondary text, reducing visual competition with the action buttons.
- 726 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.42.3`.
- Live screenshot check at 125% UI scale confirmed the calmer menu bar and document title.

## [1.42.2] — High-DPI menu scrolling (2026-12-17)

- All top-level menus (File, Edit, Insert, View, Page, Arrange) now limit their height to the
  visible screen minus an 80 pt margin and scroll their contents when needed. The View menu's
  bottom commands (Fit Page/Spread, 1:1 Zoom, UI Scale) stay reachable at 125%/150% UI scale.
- Added `menu_scroll_max_height` and a unit test for the screen-height clamp.
- Made the UI test harness ignore the user's persisted UI scale (tests use 1.0x deterministic
  coordinates), preventing environment-dependent test failures.
- 726 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.42.2`.
- No live visual comparison of the scrolled menu at 125%/150% was completed; the change is a
  bounded `ScrollArea` around each top-level menu body.

## [1.42.1] — Help contents alignment (2026-12-17)

- Reworked the Help Center contents pane from centered `SelectableLabel` rows created with
  `add_sized` to left-aligned, full-width selectable `Button` rows. The pane is slightly wider
  (240 px) so long topic names have more room, while selected/hover styling and icons remain.
- No font-engine changes in this patch. The v1.42.0 font-rendering boundaries remain: epaint UI
  chrome is grayscale AA; Windows low-DPI page previews use ClearTypeGridFit; high-DPI print/PDF
  keeps grayscale AA; Linux/Windows-without-Segoe UI uses the system UI font fallback.
- 725 tests pass; fmt/clippy clean. Installer smoke: `oxide-diag 1.42.1`.

## [1.42.0] — ClearType previews and UI font fallbacks (2026-12-17)

### Windows page previews
- Windows GDI+ page/sheet rasters now use `ClearTypeGridFit` for on-screen previews and thumbnails
  (requested DPI ≤ 150). High-resolution print/PDF rasters (300/600 DPI) deliberately keep
  grayscale anti-aliasing so exported pages do not carry subpixel colour fringes. GDI+ text
  measurement stays on the grayscale hint to keep print layout consistent.
- Added a small pure helper for the DPI threshold and a test covering preview vs print values.

### UI fonts
- Linux (and Windows builds without Segoe UI) now select a modern system UI font fallback from the
  font cache — Inter, Cantarell, Roboto, Noto Sans, DejaVu Sans, Liberation Sans or Ubuntu — instead
  of leaving epaint's thin bundled fallback as the primary UI font. Semibold uses the matching
  cached bold face when available. Added a unit test for the preference order.
- Documented the honest boundary: application chrome is still rendered by epaint's grayscale
  glyph atlas and cannot use ClearType/full-RGB subpixel AA without replacing the UI text
  renderer. The function previously named `setup_cleartype_fonts` is still responsible for font
  selection only; its documentation now states this explicitly.
- No renderer/dependency migration was attempted. OS-level FreeType hinting/RGB settings are not
  exposed by epaint.

### Verification
- 725 tests pass (+2 new font/preview tests); fmt/clippy clean.
- Installer smoke: silent install → `oxide-diag 1.42.0` → silent uninstall.
- No live visual comparison of ClearType preview text was completed; the rendering change is
  limited to the GDI+ hint and font fallback selection.

## [1.41.0] — Compressed, self-contained projects (2026-12-17)

### Project container
- New `.oxpub` saves are compressed ZIP containers with a compact `document.json` and image
  entries under `assets/`. The document JSON itself is deflated. No new dependency: this reuses
  the existing `zip` crate used by DOCX import.
- Images are embedded by default. Each unique source path is stored once and frames share it; the
  Assets & Fonts setting is now **Embed images in saved project files (uncheck to link originals)**.
  Link-mode saves keep ordinary external paths external, while images that were already embedded
  are always re-embedded so opening and saving cannot turn them into transient links.
- Save embeds image data directly; app-data collection now runs only in link mode. After a
  successful save the live document is reloaded from the written bytes so its image paths point to
  stable extracted assets for the next save. Missing linked images do not block saving; preflight
  still reports them.
- Old JSON `.oxpub` projects remain readable and are migrated on the next save. Older app versions
  cannot open the new container; this compatibility boundary is documented.
- Load extracts embedded images to an app-data `embedded_assets/<project-hash>` cache and rewrites
  those frames to the extracted files for the existing repair, relink, rendering and export paths.
  The cache is replaced when the same project path is opened again; automatic cache cleanup for
  projects no longer opened is still a backlog item.

### Simpler packaging UI
- Removed the separate **Package Project with Images (Portable)** File command, since normal saves
  now produce one shareable project file. The internal helper remains for compatibility/test use.
  Updated Assets & Fonts copy, Help, README and image-project documentation.

### Verification
- 723 tests pass (+4): compressed-container round trip with shared/duplicate source paths,
  link-mode external paths plus JSON compression, legacy JSON and missing-image handling, and a
  real-app save using the compressed container. Existing tests remain green; fmt/clippy clean.
- Installer smoke: silent install → `oxide-diag 1.41.0` → silent uninstall.
- Live-window verification of opening a compressed project was not completed; the container
  round-trip and app-save paths are covered by tests. Fonts remain external; custom templates and
  autosave still use the existing JSON storage.

## [1.40.0] — Help, print-dialog and artistic-text polish (2026-12-17)

### Print & Multi-Up Layout
- Removed the inert "Default System Printer" card, freeing space in the settings column. Printer
  selection remains with the standard Windows print dialog.
- Settings now scroll independently above a pinned **Export PDF / Close** footer, so the bottom
  actions remain reachable at smaller window sizes and higher display scaling. The primary print
  action and copies controls stay at the top of the pane.

### Templates and menus
- Removed the built-in starter-template launchers from File (Delivery Vehicle Decal, Trifold
  Marketing Brochure, Calling Card Matrix, A5 Tent-Card Flyer). Custom templates saved by the user
  remain under **File → New from Custom Template** and in **Templates & Snippets...**. Updated
  related workflow tooltips, README and Help references.

### About, Help Center and documentation
- Reworked the About modal around a clear product overview and a capability grid (Page Layout,
  Type & Design, Images, Print & Share), replacing low-level engine specifications and deployment
  jargon. Version/availability copy now describes a local desktop application.
- Rewrote Help chapter 1 as **Start Here**: a plain-language first-document walkthrough, the
  workspace's main strengths, custom templates, and practical limits (file-referenced images,
  RGB/non-embedded-font PDF output, single-page tagged PDF). Renamed the chapter list to
  task-oriented titles; remaining detailed chapters stay available for reference.
- Updated Help's typography guidance to describe frame-scaled Artistic Text, and the README/test
  count accordingly.

### Artistic Text resize
- Dragging a standalone Artistic Text frame's handles now scales `style.font_size` live from the
  drag-start font size. All handles stay proportional so the text scales as an object; the frame
  geometry still follows the drag, and layouts continue to respect Fixed/FitHeight/FitBoth modes.
  Multi-selection resize scales artistic fonts by the geometric mean of the selected-frame scale.
  Linked/threaded stories keep their story-level font sizing. One undo snapshot per drag.

### Verification
- 719 tests pass (+1): new real-app artistic-text drag test and an extended multi-resize test that
  checks both frame geometry and 2× font scaling. Existing tests remain green; fmt/clippy clean.
- Installer smoke: silent install → `oxide-diag 1.40.0` → silent uninstall.
- Live-window verification of the new print footer and Help content was not completed; the
  changes are covered by compile/tests and may warrant a quick visual check at 125%/150% scaling.

## [1.39.0] — Fit Frame, Fill Frame and Reset Picture (2026-12-17)

Image-handling increment 4. No new deps/DLLs/schema.

### Named image commands
- Picture context menu now has **Fit Frame to Image**: clears the crop and resizes the frame
  height to the full, uncropped image aspect at the current width, keeping the frame's top-left
  position. This is an explicit geometry change, never automatic.
- **Fill Frame with Image**: keeps frame geometry and sets a centered proportional crop so the
  image covers the frame. The required crop is clamped to the existing 95% combined limit; when
  that limit is hit the status explicitly says the frame aspect is extreme rather than claiming a
  perfect fill. Uses the full source image, ignoring previous crop.
- **Reset Picture (Crop & Flips)**: clears crop and both flips and expands the frame to the full
  source image extent (same full-image placement logic as Reset Cropping, with flips cleared).
- All three update effective DPI and preflight/preview state, are one undo step (no-op cases do
  not push undo), and do not modify source files. Fit/Fill/Reset are available on editable filled
  picture frames; existing Reset Cropping, Reset Aspect Ratio and 1:1 Natural Size remain.

### Tests / verification
- 718 tests pass (+2): centered Fill crop math and 95% clamping, and a real-app test covering
  Fill → Fit → Reset with crop/flip/geometry assertions. Existing image import, DPI, Change
  Picture, Make Local, save collection, swap, WYSIWYG and resize tests remain green. fmt/clippy
  clean.
- Installer smoke: silent install → `oxide-diag 1.39.0` → silent uninstall.
- Live-window verification remains the v1.36 clipboard-image paste check; this increment's
  commands are covered by real-app harness tests. No new live-window check was completed.

### Remaining backlog
- Refresh from File, Open Containing Folder, orphan-asset cleanup, CF_HDROP multi-file paste,
  path+mtime image-cache invalidation, explicit shared-asset Make Independent, and the Picture
  Frame tool's legacy insert/replace metadata retention. Fit is provided as an explicit
  Fit Frame to Image geometry command; letterboxed in-frame Fit is not implemented.

## [1.38.0] — Copy-vs-link preference, Make Local and project asset collection (2026-12-17)

Image-handling increment 3. No new deps/DLLs/schema; image data remains external/path-based.

### Import preference and local copies
- Added StudioSettings `copy_external_images_to_project` (default true), exposed as an Assets &
  Fonts checkbox: "Copy external images into project assets (uncheck to link originals)". When
  unchecked, file-based drop/paste/insert paths link to the source file instead of creating a
  managed copy; raster clipboard images still need a managed file. Existing linked paths are not
  changed.
- Added `make_selected_image_local` and a picture context-menu **Make Local** command for linked
  editable picture frames. It copies the source into the project managed folder (or app-data
  clipboard_assets while unsaved), updates this frame's path/asset name/effective DPI, leaves the
  source file intact, and is one undo step. The picture context menu now shows whether the source
  is a local asset copy or a linked file and only offers Make Local for linked files.

### Project asset collection on Save
- Saving now collects pictures whose paths are inside app-data `clipboard_assets`,
  `processed_assets` or `imported_docx_assets` into the target project's `<stem>_assets` folder and
  rewrites the saved/live document paths. Deduplicates repeated references, leaves missing files
  alone for preflight, cleans up newly created files and keeps the document/undo untouched if
  collection, validation or writing fails. Normal linked paths outside those app-data roots stay
  linked. The live document is updated with the collected paths and saved-state baseline.

### Tests / verification
- 716 tests pass (+3): app-data image collection updates both master and page paths and skips
  non-root links; real-app link-mode import keeps the original source and makes no copy; real-app
  Make Local copies, updates metadata, preserves the source and undoes to the linked path. Existing
  drop, paste, DPI, Change Picture, swap, WYSIWYG and resize tests remain green. fmt/clippy clean.
- Installer smoke: silent install → `oxide-diag 1.38.0` → silent uninstall.
- No new live-window check this increment; real-app tests drive the UI paths. The previous live
  clipboard-paste check remains valid for the import pipeline.

### Remaining image-handling work
- Named Fit/Fill frame commands, Refresh from File, Open Containing Folder, orphan-asset cleanup,
  CF_HDROP multi-file paste and path+mtime cache invalidation. Pack for Sharing is already served by
  **Package Project with Images (Portable)**. Picture Frame tool keeps legacy insert/replace
  metadata semantics.

## [1.37.0] — Source DPI metadata and strict Change Picture (2026-12-17)

Image-handling increment 2. No new deps/DLLs/schema.

### Source DPI for imported images
- Added `source_image_dpi` (Windows media helper) reading PNG `pHYs`, JPEG JFIF APP0 and EXIF
  APP1 XResolution/YResolution/ResolutionUnit, and TIFF XResolution/YResolution/ResolutionUnit
  (both byte orders), scanning only the first 4 MiB. One scalar DPI (the smaller valid axis) is
  used so pixel aspect ratio is preserved; values outside 10–2400 DPI and formats without
  metadata fall back to 96 DPI.
- New-frame natural size uses the source DPI; explicit insert/drop/paste source dimensions and
  effective print DPI preflight are unchanged for existing frames. Added PNG/JPEG/TIFF header and
  natural-size tests, plus a real-app drop test using DPI-tagged PNG; EXIF orientation still
  rotates probe dimensions.

### Change Picture rules
- `change_picture_for_selected_from_path` is the non-dialog core for double-click/context
  Choose Image. On an editable filled PictureFrame it now matches drop-on-filled: preserve
  geometry/rotation/name/layer/fill/stroke/shadow, reset crop, clear alt_text, decorative=false;
  flips/color mode/caption stay. Empty placeholders fill in place and keep pending alt/crop.
  The chosen file goes through managed-copy import; failures keep undo/document untouched.
- The Picture Frame tool's explicit insert/replace behavior retains its historical crop/alt
  retention and is documented as such.
- Updated in-app Picture Frames help. 713 tests pass; fmt/clippy clean. Installer smoke:
  silent install → `oxide-diag 1.37.0` → silent uninstall. No additional live-window check was
  completed for this increment; the real-app harness drives full UI paths.

## [1.36.0] — Publisher-style image import, clipboard and managed assets (2026-12-17)

Image-handling increment 1. No new deps/DLLs/schema; the `.oxpub` image model remains
path-based (no embedded image bytes).

### Drag/drop semantics
- Captured the pointer position from egui's dropped-file event and added a positional drop path.
  Single-image drops target the topmost visible element under the pointer:
  - editable empty PictureFrame: fill in place (geometry/rotation/name/layer/frame styling,
    pending alt/decorative and crop retained);
  - editable filled PictureFrame: replace image in place; geometry/rotation/frame styling retained,
    crop reset to default, alt_text cleared, decorative=false; flips/color mode/caption retained;
  - locked PictureFrame: clean no-op notification, no replacement/new frame/asset copy/undo;
  - text frame/other object/empty page: create a new PictureFrame above/at the drop point.
- New frames are centered on the pointer, use natural size at the 96-DPI fallback, are scaled down
  to fit the page with aspect preserved, clamped inside the page, placed on the active layer, and
  selected. Multiple dropped images always create new offset frames, select all, and use one undo;
  the old selected-frames-in-reading-order population was removed. Master pages use the same rules.
- Canvas text/table editing finishes before the image is imported. Unsupported/undecodable files
  are rejected before snapshot or managed copying; copy failures remove files created by the batch
  and leave the document/undo/dirty state untouched.

### Managed asset copies
- External drop/paste/insert files copy by default into `<project-stem>_assets` beside a saved
  project, or app-data `clipboard_assets` for an unsaved project. Existing managed files are reused
  if identical; otherwise basenames are preserved with `_2`, `_3`... suffixing. Sources are never
  moved/deleted; existing linked paths are untouched on open/save. Copy failures abort without
  leftover files. Raster clipboard images save directly into the managed folder.
- CF_HDROP (file-list) clipboard paste now scans the file list for the first supported image and
  routes it through managed copying. CF_HDROP multi-file paste still imports only the first image.

### Copy/paste and replacement
- Normal picture Copy publishes the **displayed** state (crop, flip, color mode) as PNG/DIB;
  structured internal clipboard still keeps full original metadata. Added context-menu **Copy
  Source** publishing the raw source file. Cut removes only the frame and never deletes assets.
- Internal single-image paste creates a new frame at the pointer (or viewport center) with original
  crop/rotation/effects/alt/decorative/color/flips/path, selected and one undo step; it never
  overwrites a filled frame. External image paste creates a new frame, or fills a selected editable
  empty placeholder; filled/locked frames are not overwritten. Text/table editing is finished
  before placement; on Windows an image-only clipboard poll now also applies while a canvas text
  edit is active so it cannot silently replace text.
- Picture Frame tool / Choose Image / Watermark / Polaroid external files use managed copies;
  Choose Image retains its historical in-place crop/alt retention (see residuals).

### Tests / verification
- 705 tests pass (685 baseline + 20 new): OS drop pointer capture, pointer-centered new frame,
  fill/replace/reset/alt-clear, drop-on-text, locked target no-op, rejected file no snapshot,
  multi-file drop/new frames/name collisions, external paste, internal paste metadata/pointer,
  image-tool managed copy, master page, unsaved app-data assets, copy failure cleanup, managed
  directory/collision/reuse helpers, displayed crop/flip/color pixels. Existing WYSIWYG, swap and
  rotated-resize tests remain green. fmt/clippy clean.
- Installer smoke: silent install → `oxide-diag 1.36.0` → silent uninstall.
- No additional live-window drag test was completed for this increment; the real-app harness covers
  the OS drop path, pointer placement and the topbar/sidebar/canvas integration.

### Remaining image-handling work
- Explicit "Link instead" choice, unsaved-to-saved asset migration / Make Local, Refresh from File,
  Open Containing Folder and orphan-asset cleanup. Saved projects still use `<stem>_assets`;
  unsaved projects keep app-data clipboard_assets references until a later local-copy operation.
- Source DPI metadata for PNG/JPEG/TIFF (natural size currently always uses the 96-DPI fallback),
  named Fit/Fill frame commands, Pack for Sharing consolidation, CF_HDROP multi-file paste, and
  path+mtime image-cache invalidation. EXIF orientation is already applied by the image loader.
  Background-removal outputs stay in app-data processed_assets; DOCX-extracted images stay in
  imported_docx_assets.

## [1.35.0] — Swap Images between two PictureFrames (2026-12-16)

Feature release matching Publisher's picture-swap gesture. No new deps/DLLs/schema.

### Swap Images
- With exactly two editable, image-filled PictureFrames selected, a swap icon appears inside each
  selected frame's top-right corner. Clicking either icon exchanges their image contents. The
  icons are canvas-only chrome (never exported) and are hit-tested before move/resize handles.
- Also exposed as **Swap Images** in the canvas context menu.
- Image package exchanged: `image_path`, `asset_name`, crop, horizontal/vertical flip, alt text,
  decorative flag, effective DPI, caption and color mode. Frame geometry, rotation, name, layer,
  z-order, lock, lock-aspect-ratio, fill, stroke, corner radius, shadow and text-wrap settings stay
  with their frames.
- One undo snapshot; no image files are copied, moved or deleted. The document dirty/preflight
  state is invalidated. Effective DPI is refreshed from the image file when available, since it
  depends on the frame size and crop.
- Guarded off for fewer/more than two selected objects, empty/missing image references, locked or
  layer-locked frames, crop mode, active drags and text editing. Identical image packages are a
  no-op (no undo entry).
- Added a pure image-content helper plus real-app AccessKit-valid coverage that clicks the in-frame
  icon and checks the package/frame separation and selection state. 685 tests pass; fmt/clippy
  clean.

### Verification
- `cargo test` 685 passed; `cargo fmt --all -- --check` and
  `cargo clippy --all-targets -- -D warnings` clean.
- The new real-app harness test drives the full topbar/sidebar/canvas stack and the actual on-canvas
  icon click. No live-window click was completed for this increment.
- Installer smoke: silent install → `oxide-diag 1.35.0` → silent uninstall.

## [1.34.1] — Fix rotated single-frame resize drift (2026-12-16)

Bug-fix release reported from a screen recording: resizing a rotated frame (text or picture)
made it drift/jump across the page, often spiralling as the handle was dragged.

### Root cause
- Single-element resize writes the rotated element's centre-shifted world rect back into its stored
  `x`/`y`. The next drag frame read those already-rotated fields as if they were the local unrotated
  top-left, applied the resize width/height again, and then rotated the accumulated offset again.
  The feedback compounded per frame, producing the drift seen while dragging rotated frames. Plain
  unrotated frames were unaffected because their x/y stayed local.
- Extract `single_element_resize_rect` which computes the result solely from the drag-start rect,
  local mouse delta, handle and aspect-lock state, then rotates the new local centre shift exactly
  once about the original centre. The drag loop now calls this helper; it never feeds the previous
  frame's rotated x/y back into the local resize. Opposite edge/corner stays fixed in world space
  for every handle and rotation.

### Tests / verification
- New `single_resize_keeps_rotated_opposite_anchor_fixed` exercises all eight handles, rotations
  (18°, -45°, 90°, 180°, 270°) and both aspect-lock states, asserting the opposite world-space
  anchor stays fixed.
- New real-app `real_app_single_resize_of_rotated_frame_does_not_drift_across_drag_frames` simulates
  a multi-frame drag of a rotated text frame's bottom-right handle and checks growth, unchanged
  rotation, and the top-left world anchor. 684 tests pass; fmt/clippy clean.
- Live: rotated text frame fixture selected, bottom-right handle dragged over 12 steps; the
  frame grew (260×80 → 367×113 pt) with rotation 18° and the opposite corner stayed fixed
  (X/Y changed as expected while the rotated top-left world point stayed at ≈168.7,111.8 pt).
  Rotated picture fixture similarly grew (260×160 → 367×226 pt) with its top-left world point
  fixed at ≈181.1,143.7 pt. No compass spiralling; installer smoke silent install →
  `oxide-diag 1.34.1` → silent uninstall.

## [1.34.0] — WYSIWYG editor: right-side horizontal overflow (2026-12-16)

Ninth WYSIWYG increment. No new deps/DLLs/schema.

### Two-axis overflow scroll viewport
- Extended the standalone single-column WYSIWYG viewport from vertical-only to **vertical + right-side
  horizontal overflow**: left-aligned wide lines (including artistic/no-wrap and FitHeight wide
  lines) whose glyphs start inside the content box can be edited. Scope excludes left-side spill
  (center/right-aligned over-wide lines, where line.x starts before the content pad), which remains
  fallback because a content-box-clipped ScrollArea cannot expose negative content-x without a
  dynamic leading inset that also adjusts scroll state as overhang changes during typing/auto-size.
- Viewport stays exactly the content box; ScrollArea uses both axes, hidden scrollbars, min scrolled
  size 0, auto_shrink false. Content and frame width/height do not change. Fitting frames claim no
  viewport; vertical-only frames keep vertical-only behavior.
- Underlay is painted inside scroll content with both x/y offsets; its internal paint clip expands
  right/bottom for committed rows while the ScrollArea/content-box clip prevents paint outside the
  frame. Underlay and native TextEdit geometry share the same line positions.
- Gesture policy inside an overflowing editor: vertical wheel scrolls y; horizontal wheel/trackpad
  delta or Shift+wheel scrolls x (egui-winit converts Shift+wheel to horizontal Scroll); axes the
  editor cannot scroll are not claimed and retain page pan. Wheel outside the editor still pans.
  Both offsets reset to 0 on a new edit session; caret auto-scroll follows keyboard/typing/initial
  placement. Click/drag mapping after scrolling matches committed rich geometry.
- Fallback: left-side horizontal spill; multi-column and threaded overflow; tokens; rotation;
  negative hanging indent; empty-with-obstacles; invalid/unsafe geometry; mapping failures.
  Thread overflow still cannot reconstruct last-frame tails. Auto-size preserved; FitHeight/FitBoth
  right-overflow and auto-shrink vertical overflow can use viewport while fitted geometry catches up.
- 4 new tests (682 total): horizontal overflow wheel/caret/typing/undo, two-axis wheel/click/
  selection/typing alignment, FitHeight wide-line viewport, left-spill fallback; updated
  artistic/FitHeight/auto-size/tab/fit tests and help text. fmt/clippy clean.

### Live verification
- Fixture: standalone single-column 260×60 pt artistic frame, 14 pt, left-aligned wide single line
  with a bold character run (rich trigger). Fixed-size variant used for final checks.
- Clicked into text; text clipped at content box while editor active; Ctrl+Home scrolled to line
  start, End auto-scrolled to the overflow end, typing appended `z` ("...fixed frame.z") with frame
  still 260×60 pt and no crash. Shift+wheel over the editor scrolled text horizontally while the
  page stayed fixed; Ctrl+Home/End scrolled the viewport. A FitHeight variant also entered the
  WYSIWYG editor and auto-scrolled to the clicked end. Initial clicks outside the frame did nothing
  as expected; no fallback flash during the final fixed-size run.
- Installer smoke: silent install → `oxide-diag 1.34.0` → silent uninstall.
- Not live-exercised: horizontal wheel trackpad event, both-axis simultaneous wheel, drag/Shift
  selection after horizontal scroll, IME, undo shortcut live, center/right left-spill fallback
  transition (headless tests cover). Mirror/vertical-script and other platform drivers untested.

### Known residuals
- Still fallback: left-spilling center/right-aligned wide lines (requires dynamic leading inset),
  multi-column/threaded vertical/horizontal overflow, threaded last-frame overset tails
  (requires reconstructing lines beyond committed chain output), tokens/placeholders, rotation,
  negative hanging indent, invalid column counts/widths, unsafe geometry, empty frames with wrap
  obstacles, after-fit overflow and mapping failures.
- Tokens remain a redesign: expansion inserts/removes glyphs and can wrap across lines; raw
  caret/selection offsets inside expanded tokens have no raw byte equivalents and
  `frame_at_story_offset` returns None for token stories. A dedicated atomic-token/chip editor model
  (raw↔expanded mapping, wrapping, anchors, undo, IME) is needed before token WYSIWYG is safe.
- Custom tab stops remain unimplemented (fixed epaint advance only). Cross-frame pointer-drag/
  Shift-click selection is active-anchor only; keyboard navigation can cross frames. The WYSIWYG
  path requires the frame to be rich-active (runs, justification, auto-size, columns/threads);
  plain default fixed left single-column frames without runs use the legacy editor, which matches
  their rendering. Underlay/auto-size can lag a repaint; formatting marks aren't painted while
  editing; editor still uses egui TextEdit plus a custom egui 0.27 Galley; no new dependency. Empty
  FitBoth placeholder wrap remains an auto-size visual limitation.
- Remaining WYSIWYG work: tokens redesign, rotation, left-spilling horizontal and
  threaded/multi-column overflow. Then reassess other phases.

## [1.33.0] — WYSIWYG editor: single-column vertical overflow (2026-12-16)

Eighth WYSIWYG increment. No new deps/DLLs/schema; tokens/horizontal/threaded overflow and
rotation still fallback.

### Scrollable vertical overflow viewport
- Scope: **standalone, single-column rich-active WYSIWYG frames with vertical overflow**. The
  viewport is exactly the frame content box; frame width/height are never changed. Text is never
  painted outside the frame; the normal page-time content clip still applies.
- Editor uses an internal vertical `ScrollArea` (scrollbars hidden) with the rich underlay painted
  inside the viewport so it scrolls with the blank-visual TextEdit galley. New edit sessions reset
  scroll offset to 0 and bring the seeded caret into view if it starts in the overflow tail.
- Caret follows keyboard navigation/typing and start-at-story-end; wheel over the overflowing
  editor scrolls text and does not pan the page (Shift+wheel remains page horizontal pan). Fitting
  single-column editors have no scroll viewport, so wheel still pans the page as before. Click/drag
  selection maps to the scrolled rich geometry; undo/focus/AccessKit behavior is preserved.
- Auto-size and auto-shrink preserved; a single-column frame that still overflows vertically at
  minimum auto-shrink can use the viewport. Fitting/wide FitBoth/horizontal-overflow expectations
  remain fallback.
- Still fallback: horizontal overflow (including wide artistic/FitHeight no-wrap), multi-column
  overflow, threaded overflow (including last-frame overset tails), tokens/placeholders, rotation,
  negative hanging indent, empty frames with obstacles, invalid/unsafe geometry and mapping
  failures. No horizontal overflow scrolling.
- The WYSIWYG path remains gated on the frame being on the rich committed renderer; plain default
  fixed left single-column frames without runs still use the legacy editor (which matches their
  rendering). Tabs alone did not activate the rich path in live testing; adding a character run
  did.
- 3 new tests (678 total): real-app overflow keyboard/wheel/typing/undo, scrolled click/selection
  geometry, start-at-end/new-session reset; updated overflow/validation/auto-shrink/tab-overflow
  tests and kept thread/multi-column/horizontal/token/rotation fallbacks green. fmt/clippy clean.

### Live verification
- Fixture: standalone 350×80 pt fixed single-column frame, 14 pt, tabs and a bold character run
  (rich trigger), 7 lines so the content box shows ~4 lines and flags overset.
- Opened, clicked into the text: editor active and clipped to the frame. Mouse wheel over the
  editor scrolled the text to the overflow tail (page did not pan); Ctrl+Home/End scrolled the
  viewport to top/bottom; clicking and typing `q` in the overflow-visible text inserted it
  ("Line six with qtext"), frame stayed 1.1111 in high (80 pt), no crash. A first test without a
  rich trigger used the legacy editor and did not expose the scroll viewport, matching the gate.
- Installer smoke: silent install → `oxide-diag 1.33.0` → silent uninstall.
- Not live-exercised: scroll after drag/Shift selection, wheel-up at tail, undo shortcut live,
  IME, multi-column/threaded hover fallbacks. Headless real-app tests cover these.

### Known residuals
- Still fallback: horizontal overflow (wide artistic/FitHeight no-wrap), multi-column vertical/
  horizontal overflow, threaded overflow (including last-frame tails requiring reconstructed
  overflow lines), tokens/placeholders, rotation, negative hanging indent, invalid column counts
  or widths, unsafe geometry, empty frames with wrap obstacles, after-fit overflow and mapping
  failures. Threaded engine currently emits only fitting lines or an overset marker, so showing
  unseen last-frame tails would need reconstructing overflow lines rather than committed geometry.
- Tokens are a redesign, not a simple extension: expansion inserts/removes glyphs and can wrap
  across lines; raw caret/selection positions inside expanded tokens have no raw byte equivalents
  and `frame_at_story_offset` returns None for `{#token}` stories. A dedicated token model (atomic
  tokens/read-only chips, raw↔expanded mapping, wrapping/anchors/undo/IME) is needed before
  token WYSIWYG can be safe. Recommended to leave fallback unless that scope is accepted.
- Custom tab stops remain unimplemented (fixed epaint tab advance only). Cross-frame pointer-drag/
  Shift-click selection is active-anchor only; keyboard navigation can cross frames. Underlay/
  auto-size can lag a repaint; formatting marks aren't painted while editing. Editor still uses
  egui TextEdit plus a custom egui 0.27 Galley; no new dependency. Empty FitBoth placeholder wrap
  remains an auto-size visual limitation.
- Remaining WYSIWYG work: threaded tokens (redesign), rotation, threaded/multi-column and
  horizontal overflow; then reassess other phases.

## [1.32.0] — WYSIWYG editor: tab characters (2026-12-16)

Seventh WYSIWYG increment. No new deps/DLLs/schema; tokens/overflow/rotation still fallback.

### Literal tab support
- `\t` removed from the WYSIWYG exclusions (tokens `{#...}` and placeholder hints remain
  excluded). Tabs now flow through the existing raw-row/glyph pipeline for standalone and threaded
  frames, continuation/column anchors, auto-size FitHeight/FitBoth (including ignored stored modes
  on linked frames), auto-shrink, character runs, justification, multi-column and mixed-column
  threads.
- No custom tab stops added. The committed rich engine treats tabs as whitespace with epaint's
  fixed tab-advance glyph (currently 4× space); each raw tab maps to exactly one hidden editor
  glyph with that same advance. Tabs dropped as wrap whitespace remain one zero-width hidden glyph.
  Justified whitespace spans rescale tab advances with other whitespace (natural prefix advances
  scaled to `span.width`), so caret/click thresholds/selection endpoints and multi-tab internal
  boundaries match `source_offset_at_point_with_source`.
- Production logic change is the eligibility gate; the existing per-span glyph geometry already
  mapped admitted tabs losslessly. The editor keeps the literal `\t` raw character (Tab inserts one
  literal tab, stays focused, further typing works); the in-app help text was updated.
- Fallback: tokens/placeholders, rotation, negative hanging indent, overflow (including an overlong
  tab line test), invalid column counts/widths, unsafe geometry, empty frames with wrap obstacles
  and mapping failures. Vertical/horizontal overflow was not attempted.
- 7 new tests (675 total): tab row mapping at leading/middle/adjacent positions, justified tab
  caret/click/selection geometry, tab mapping across multi-column and threaded frames, auto-size/
  auto-shrink compatibility, tab overflow fallback, and real-app AccessKit-valid click/type/Tab
  insertion. Updated three existing eligibility/fallback expectations. fmt/clippy clean.

### Live verification
- Fixture: standalone auto-size FitHeight frame, 14 pt, four lines with paragraph-leading, middle,
  adjacent and multiple tabs ("Leading tab line", "Middle<TAB>Here", "Adjacent<TAB><TAB>Tabs",
  "After<TAB>columns<TAB>fields"). Committed layout shows tab advances; frame auto-sized.
- Opened the fixture, clicked in the tab gap after "Middle" and typed `w`: the character inserted at
  that tab position, editor active, auto-size height remained 1.0278 in (no fallback flash/size
  mismatch). Pressed Tab and typed `q`: a literal tab plus `q` appeared, editor stayed active, no
  crash. Head/threading/mixed-column prior live checks remain.
- Installer smoke: silent install → `oxide-diag 1.32.0` → silent uninstall.
- Not live-exercised: justified tab stretch, tab click/selection in continuation/columns/threads,
  Tab key inside a threaded editor, IME, drag selection. Headless real-app tests cover these.

### Known residuals
- Still fallback: tokens/placeholders, rotation, negative hanging indent, invalid column counts or
  widths, nonpositive/unsafe geometry, vertical/horizontal overflow, empty frames with wrap
  obstacles/unusable width, after-fit overflow and mapping failures. No overflow scrolling.
- Custom tab stops (tab-stop positions/leaders) remain unimplemented; tabs currently use the
  committed engine's fixed advance. Cross-frame pointer-drag/Shift-click selection is not part of
  the threaded overlay (active anchor columns only); keyboard navigation can cross frames.
  Cross-page chains keep existing policy. Underlay/auto-size can lag a repaint; formatting marks
  aren't painted while editing. Editor still uses egui TextEdit plus a custom egui 0.27 Galley;
  no new dependency. Empty FitBoth placeholder wrap remains an auto-size visual limitation.
- Remaining WYSIWYG work: threaded tokens, rotation and overflow (recommend overflow next:
  clipping vs scrolling, underlay/caret/hit-testing/auto-size alignment); then reassess other
  phases.

## [1.31.0] — WYSIWYG editor: multi-column threaded stories (2026-12-16)

Sixth WYSIWYG increment. No new deps/DLLs/schema; unsupported cases remain fallback.

### Threaded multi-column and stored auto-size modes
- Threaded WYSIWYG eligibility now allows any per-frame column count 1..=6, including mixed
  chains such as head 1 column → continuation 3 columns. Per-frame widths/gutters/column geometry
  are carried through the composite galley and anchor mapping; edit overlay is clipped to the
  anchor frame's full content height.
- The column-aware interaction layer is generalized across the chain: clicks, drag/double/triple
  selection and caret mapping use each row's frame/column/raw offset; Up/Down/Home/End and Ctrl/
  Shift variants cross columns and frame boundaries; clicking another story frame re-anchors. A
  follow-up repaint lets egui install its arrow/Tab focus-lock filter after TextEdit gains focus
  (otherwise the first arrow could leave the editor). Cross-frame pointer-drag/Shift-click
  selection remains outside the overlay (active anchor columns only); keyboard navigation can
  cross frames.
- Stored FitHeight/FitBoth modes on linked frames are now accepted and treated as fixed because
  the threaded engine ignores auto-size (chain layout/frame sizes unchanged; auto-size pass
  returns 0). Standalone fit behavior is unchanged.
- Fallback: threaded tokens/tabs/placeholders, rotation, negative hanging indent, invalid column
  counts/widths, nonpositive/invalid geometry, overflow/overset, empty frames with wrap obstacles,
  combined-plan/rebuild mapping failures.
- 11 new tests (668 total): multi-column thread mapping/source coverage, pointer mapping in
  continuation columns, mixed-column thread overlay, keyboard navigation across columns/frames,
  anchor switch, stored auto-size modes treated fixed, cross-page mapping eligibility, empty/
  obstacle/unusable-width fallbacks, and real-app AccessKit-valid continuation editing,
  click-anchor and drag selection. fmt/clippy clean.

### Live verification
- Fixture: linked head (1 column, stored FitHeight) → continuation (3 columns, 16 pt gutter,
  stored FitBoth), 14 pt text, no table, text filling all three continuation columns without
  overflow.
- Opened the fixture. Frames remained fixed (no auto-size growth from stored modes). Clicked the
  continuation's **third column** and typed `w`: the character inserted at the clicked position
  ("missing.w") in that column, the editor stayed active with status "Editing Threaded Story", and
  the head frame remained the selected story owner. No crash. Head/continuation single-column
  thread typing from v1.30 remains covered by tests and prior live checks.
- Not live-exercised: keyboard anchor switching across mixed columns, drag/Shift selection across
  columns, cross-page multi-column navigation, auto-size stored modes changing on live selection,
  fallback transitions. Unit/real-app headless tests cover these.

### Known residuals
- Still fallback: threaded tokens/tabs/placeholders, rotation, negative hanging indent, invalid
  column counts/widths, nonpositive/unsafe geometry, overflow/overset, empty frames with wrap
  obstacles/unusable width, after-fit overflow and mapping failures. No overflow scrolling.
- Cross-frame pointer-drag/Shift-click selection is not supported by the overlay; only the active
  anchor's columns. Cross-page chains keep the existing page policy (typing does not auto-navigate;
  later-page continuation edits head on its page). Underlay/auto-size can lag one repaint;
  formatting marks aren't painted while editing; the editor still uses egui TextEdit with a custom
  egui 0.27 Galley, no new dependency. Empty FitBoth placeholder wrap and other auto-size
  visual limitations remain.
- Remaining WYSIWYG work: threaded tokens/tabs/rotation/overflow and broader interaction
  verification; then reassess other phases.

## [1.30.0] — WYSIWYG editor: threaded stories and canvas pan stability (2026-12-16)

Fifth WYSIWYG increment. No new deps/DLLs/schema; fallback behavior for unsupported cases remains.

### Threaded WYSIWYG
- Threaded stories are now supported when every frame is a single-column, unrotated, Fixed-size
  TextFrame with non-negative first-line indent, finite positive geometry, no tokens/tabs/
  placeholders and all rich lines fit their content boxes. Chains of 2+ frames, empty continuation
  frames, runs, justification, hyphenation, wrap obstacles, paragraph spacing and vertical
  alignment work when mapping is lossless.
- All chain frames are laid out once (`StoryScope::layout_chain`); combined rows are validated
  against the complete raw story so each code point is represented exactly once. One custom galley
  contains rows from every frame in chain order; only the active anchor frame's rich lines are
  painted under the editor (other frames remain normally rendered); before/after rows are offset
  outside the edit clip with an anchor-content-height gap. Anchor follows the caret on the same
  page; same-page typing that spills into a continuation moves the anchor and continues. Cross-page
  chains retain existing policy (typing does not auto-navigate pages; opening a later-page
  continuation edits the head on its page). Underlay/caret use committed rich layout.
- Fallback remains for threaded multi-column, FitHeight/FitBoth, rotated frames, tokens/tabs/
  placeholders, negative hanging indent, zero/non-finite/unsafe geometry, per-string overflow/
  overset, empty frames with obstacles/unusable width, and mapping/geometry validation failures.
  Non-head continuation payload text is ignored by the story engine and not validated.

### Canvas pan stability (live-found root cause)
- Live testing found continuation double-click editing could start but lose focus/typing: a
  selection/edit-state change altered the top context strip height, moving the canvas origin 32 px
  on the next frame; the second click then mapped above the continuation and ended the edit.
  `render_pasteboard` now compensates `viewport.pan` whenever the canvas origin moves outside
  first-frame fit, keeping document content stationary under the pointer across strip/layout
  changes. A real-app regression test forces the strip-height change during a continuation
  double-click and asserts the edit survives, the caret stays in the continuation, the document
  under the pointer is unchanged and typing lands.
- Thread mapping/geometry/eligibility, empty anchor, live row redistribution, anchor switch,
  cross-page typing policy and off-page continuation click behavior are covered by 14 new tests
  (657 total). fmt/clippy clean.

### Live verification
- Opened the 3-frame `v16-demo` threaded fixture. Head single-click + typing inserted `w`/`q` in
  the head; after Esc, double-clicking the continuation text and typing inserted `w` into the
  continuation while the editor remained active; no crash. The page no longer moved under the
  pointer after the selection/context strip change. A later head single-click/typing pass also
  inserted text on the final build.
- Installer smoke: silent install → `oxide-diag 1.30.0` → silent uninstall.

### Known residuals
- Remaining fallback: threaded multi-column, threaded FitHeight/FitBoth auto-size, rotated thread
  frames, tokens/tabs/placeholders, negative hanging indent, unsafe/zero geometry, any overflow/
  overset, empty frames with obstacles/unusable width, after-fit overflow and mapping validation
  failures. No overflow scrolling. Master token-free frames remain eligible in standalone mode.
- Live testing covered head/continuation single/double-click typing and focus stability, but not
  every cross-page spill/navigation path, rapid double-click at arbitrary boundaries, full drag
  selection, multi-frame selection across pages, or IME. Focus retry and AccessKit safeguards remain
  in place; underlay and auto-size stored geometry can lag one repaint; formatting marks aren't
  painted while editing. Empty FitBoth placeholder wrap remains an auto-size/placeholder limitation.
  The editor still uses egui TextEdit for mutation/cursor/selection/IME/undo, with a custom egui
  0.27 Galley adapter.
- Remaining WYSIWYG work: threaded multi-column/auto-size, tokens/tabs/overflow and broader
  interaction verification; then reassess other phases.

## [1.29.0] — WYSIWYG editor: multi-column and focus/accessibility hardening (2026-12-16)

Fourth WYSIWYG increment. No new deps/DLLs/schema; fallback for unsupported frames unchanged.

### Multi-column WYSIWYG
- Eligibility now supports standalone multi-column frames (1..=6 columns); edit rect/response span
  the full content width, rich rows keep their column x/y, and empty multi-column stories synthesize
  a column-0 caret row. Auto-size/artistic/justified/vertical/auto-shrink/empty still apply when
  geometry fits; overflow/tokens/tabs/threads/rotation remain fallback.
- Added a column-aware interaction layer active for columns>1: an invisible non-focusable overlay
  owns pointer input while editing (gated against disabled UI/higher-layer widgets); clicks/drags/
  double/triple-click selection map through the rich layout via new
  `source_line_offset_at_point_with_source` and are applied through egui's TextCursorState,
  preserving native word/drag/shift semantics. Up/Down cross visual rows/columns preserving
  column-relative x; Home/End go to visual row bounds; Ctrl+Home/End go to story bounds; Shift
  variants keep the selection anchor. Native TextEdit pointer and vertical navigation handlers are
  suppressed; typing/Backspace/Delete, horizontal/word navigation, clipboard, undo/redo, Tab lock
  and IME stay native. Geometry is rebuilt only on interaction frames and reused for typing frames.
- New `rich_text::source_line_offset_at_point_with_source` chooses the line and source offset.

### Focus/AccessKit stability (found by live testing during this increment)
- Single-click edit starts must acquire real keyboard focus without requesting focus for a TextEdit
  node that does not exist yet: an intermediate direct-focus fix caused an AccessKit consumer panic
  (`self.nodes.contains_key(&self.focus)`), reproduced live and fixed. Focus is now queued from the
  edit-start action and requested only in frames where the TextEdit (and its AccessKit node) is
  rendered.
- Focus is now **retry-until-confirmed** rather than one-shot: an editor that loses the initial
  request in the same frame refocuses on later editor frames (only while editing); the pending
  marker retires after a later frame starts with the editor focused. A focused property control
  committing on focus-loss no longer cancels a just-started inline edit (`just_started_text_edit`
  guard). An outside press finishes an editor that never gained focus so shortcuts cannot stay
  disabled. Multi-column overlay presses request focus even before the overlay is in the previous
  frame's hit-test. AccessKit focus-node validity is asserted in tests.
- Added a private real-app test harness (`new_with_ctx`/`update_ui` + AccessKit validation) and
  tests for single/double-click typing in 1- and 2-column frames, focus retry, a property-commit
  guard, plus existing geometry/caret tests. 643 tests total; fmt/clippy clean.

### Live verification
- Opened a 2-column standalone frame, single-clicked column 2 and typed: text inserted at the caret
  and the editor stayed active; no crash. Ctrl+V with "ZZZ" pasted into the editor (text ended
  `missing.wZZZ`) rather than creating a new canvas frame.
- Single-column control: single-click + typing inserted the character; detected the same initial
  focus path works. Double-click typing in the 2-column frame worked at a tested word. The AccessKit
  panic and focus-loss regression found in intermediate builds are fixed in the final build.
- Installer smoke: silent install → `oxide-diag 1.29.0` → silent uninstall.

### Known residuals
- Still fallback: threaded stories, tokens `{#`, tabs, rotated frames, vertical/horizontal overflow,
  hanging indent into padding, fixed-artistic/FitHeight-artistic over-wide lines, empty frames with
  obstacles/unusable width, FitHeight/FitBoth cases still overflowing after fitting. No overflow
  scroll/clip. Multi-column geometry is not internal-scrolling.
- Focus/pointer behavior is tested via a real-app headless harness and live single/double-clicks,
  but a rapid double-click at arbitrary row boundaries, full drag selection, IME composition, and
  every modifier combination were not exhaustively live-verified. The overlay cursor/selection can
  lag one frame on a press frame. Auto-size stale-rect clipping and one-frame underlay lag remain.
  Empty FitBoth placeholder wrap remains an auto-size/placeholder limitation. The editor still uses
  egui TextEdit for mutation/cursor/selection/IME/undo.
- Remaining WYSIWYG work: threaded frames, tokens/tabs/overflow and further interaction hardening;
  then reassess other phases.

## [1.28.0] — WYSIWYG editor: auto-size and artistic/no-wrap (2026-12-16)

Third WYSIWYG increment. No new deps/DLLs/schema; prior fallback editor behavior remains for
anything not newly eligible.

### Auto-size and artistic coverage
- Static eligibility no longer requires Fixed auto-size or non-artistic; remaining requirements:
  standalone single-frame, single column, unrotated, no tokens/tabs/placeholder hints, rich path.
- **FitHeight/FitBoth auto-size**: the committed natural-size calculation was extracted to
  `text_story::auto_size_dimensions_for_styled` and reused by the editor's live layouter. For
  FitHeight/FitBoth, the layouter re-fits the current string's width/height (including FitBoth
  natural width and artistic no-wrap) and maps rows/carets against that geometry; the next
  auto-size pass stores the same result. Empty FitBoth gets a base-line caret row/square.
- **Artistic/no-wrap**: fixed artistic lines that fit are mapable; FitBoth artistic expands to
  natural width; FitHeight artistic is eligible only when fixed-width no-wrap lines fit. Wide
  fixed-artistic/FitHeight lines still fall back.
- Vertical alignment, justification, auto-shrink, positive first-line indent and empty stories
  continue to work under auto-size when the final fitted layout fits; geometry validation remains
  per-string and rejects out-of-box lines. Natural-size extraction is behavior-preserving (existing
  auto-size tests and a new equality test).
- 5 new tests (631 total): FitHeight live height growth/center/indent, FitBoth live width/height
  expansion (artistic/non-artistic, empty), artistic fixed fit/fallback, FitBoth first-line indent
  vs hanging rejection, and committed/live natural-size equality. fmt/clippy clean.

### Live verification
- Opened a fixture with a FitHeight frame (16 pt centered) and an artistic FitBoth frame (20 pt).
  Typed into the FitHeight frame: the frame grew to fit the new lines and the editor stayed in
  committed rich layout; typed into the artistic frame: its width expanded to the new text.
  No duplicate text; caret/underlay followed the typed characters. The one-repaint auto-size
  lag/clip was not observed as a problem with a normal pause.
- Installer smoke: silent install → `oxide-diag 1.28.0` → silent uninstall.

### Known residuals
- Still fallback: threaded stories, columns != 1, tokens `{#`, tabs, placeholder-hint frames,
  vertical/horizontal overflow, negative hanging indent entering padding, fixed-artistic or
  FitHeight-artistic lines wider than content, empty frames with wrap obstacles/unusable width,
  and layouts that still overflow after fitting. No scroll/clip behavior for overflow.
- Auto-size growth may clip/use the stale stored frame rect and underlay for one repaint while the
  layouter already fits the next geometry; stale runs can reflow one frame late. Auto-size + wrap
  obstacles/exotic auto-shrink combinations are not explicitly tested and fall back if geometry
  does not fit. Empty FitBoth can auto-size to a tiny base-line square and the placeholder hint may
  wrap (auto-size/placeholder limitation). App-level event dispatch for auto-size edits/selection/
  IME/undo/clipboard is not exhaustively live-tested; tests cover geometry and one headless
  TextEdit case per mode.
- Remaining WYSIWYG work: threaded stories, columns, tokens/tabs/overflow and interaction
  hardening; then reassess other phases.

## [1.27.0] — WYSIWYG editor: empty, vertical, justified, auto-shrink (2026-12-16)

Second WYSIWYG increment. No new deps/DLLs/schema; prior fallback editor behavior remains for
anything not newly eligible.

### Newly committed-layout coverage
- **Empty standalone frames**: synthesize one caret-only first line (padding, horizontal Left/
  Center/Right, Justified, Top/Center/Bottom vertical alignment, positive first-line indent,
  sanitized base line height; empty text is never auto-shrunk). Blank underlay; typing goes
  through the live-string custom galley. Empty frames with wrap obstacles, unusable content width,
  first line not fitting, negative hanging indent or auto-shrink empty still fall back.
- **Vertical alignment Top/Center/Bottom**: WYSIWYG rows carry rich line y minus top padding and
  TextEdit origin starts at content top, avoiding double vertical shifts; underlay still paints
  from rich line y. Tests cover row y/caret/click for all three.
- **Justified lines**: stretched whitespace spans rescale natural prefix advances to the rich
  `span.width`, so glyph positions/sizes, caret/selection boundaries and click thresholds match
  the underlay. Last lines stay natural; non-justified unchanged. Tests include single/multi-space
  stretches, caret/selection x at boundaries, click mapping vs `source_offset_at_point_with_source`.
- **Auto-shrink-to-fit**: eligible standalone frames use the rich layout's final fitted font size
  for both underlay and custom galley glyphs; tests compare against reference span job and require
  fallback when even the minimum layout overflows.
- `rich_text::empty_story_line` helper (frame spec → caret line); wired into plan and live
  layouter. 6 new tests (626 total); fmt/clippy clean. Existing v1.26 paths unchanged.

### Live verification
- Opened a fixture with (a) a justified, auto-shrunk, vertically centered 30 pt frame and (b) an
  empty right/bottom-aligned, 18 pt-indented frame. Double-click/click text frames and typed in
  both: the justified frame stayed in committed line geometry and accepted `x` at the clicked
  caret; the empty placeholder frame cleared on click, showed its caret at the right/bottom content
  point, and accepted `z`. The auto-shrunk/justified text remained visually fitted; auto-shrink
  while typing and selection drag were not live-exercised.
- Installer smoke: silent install → `oxide-diag 1.27.0` → silent uninstall.

### Known residuals
- Still fallback: threaded stories, columns != 1, FitHeight/FitBoth auto-size, artistic/no-wrap,
  tokens `{#`, tabs, overflow (vertical/horizontal), negative hanging first-line indent entering
  padding, empty frames with wrap obstacles/unusable width/first line not fitting, auto-shrink
  layouts still overflowing after shrink, rotated frames and plain/legacy paths.
- App-level event dispatch for center/bottom editing (edit-rect top, click ownership) was live
  checked but not headless-tested; live transitions from empty→first character and auto-shrink font
  changes while typing, justified selection drag, arbitrary stretched-gap click fractions and
  mixed whitespace were not exhaustively tested. Empty+auto-shrink caret uses base line height
  before typing. Underlay still lags one mutation by one repaint; formatting marks still not drawn.
- Remaining WYSIWYG work: threaded/columns/auto-fit/auto-size/tokens/tabs/overflow/artistic and
  hardening of selection/IME/undo/clipboard. Other phases remain per prior changelog.

## [1.26.0] — WYSIWYG inline editor, first increment (2026-12-16)

Phase 5 begins. No new DLLs/dependencies/schema changes; existing frames that are not eligible keep
the prior editor.

### Committed-layout editor path
- For eligible standalone TextFrames, the inline editor now paints the committed rich layout as an
  underlay (per-span styles/runs, hyphenation including inserted hyphen, wrap obstacles, first-line/
  hanging indent, paragraph spacing, left/center/right alignment, shadow/outline, underline/strike,
  CRLF/empty paragraphs) and uses a custom `egui::Galley` in TextEdit so caret, selection,
  click/drag, Home/End, Up/Down, IME and undo all navigate the rich visual lines and x positions.
- The custom galley has one row per rich visual line and one glyph per raw character; row
  char counts sum to the raw text length. Dropped whitespace, soft hyphens and CR become
  zero-advance hidden glyphs; inserted hyphenation hyphens have no raw glyph but the row's right
  edge/caret includes their advance. Row rects/geometry use rich line x/y/height; per-span glyph
  advances use the same no-wrap job as the rich painter. Row visuals are empty so TextEdit paints
  no duplicate text; `paint_rich_text_lines` paints underlay before TextEdit.
- The layouter recomputes rich line breaks for the live string using captured frame spec/base/
  runs/measurers; stale runs use base-only styling for that pass. A string leaving the subset gets
  a blank legacy-layout fallback for one frame, then the next plan either maps it or uses the old
  editor. Underlay may lag a mutation by one repaint; `resp.changed()` requests repaint.
- Eligibility (automatic) requires rich path, standalone chain length 1/unlinked, unrotated
  TextFrame, columns==1, vertical Top, Fixed auto-size, no auto-shrink, not justified/artistic, no
  tokens/tabs/placeholder text, and a non-empty lossless row plan whose lines fit the content box
  (no vertical/horizontal overflow or hanging indent outside padding). Master token-free frames are
  eligible. Fallback remains the previous behavior for threaded, rotated, multi-column, justified,
  center/bottom, auto-size, auto-shrink, token, tab, empty, overflowing or legacy-laid-out frames.
- `StoryScope::flow_spec_for_frame` and shared `chain_frame_specs` expose the exact committed
  FlowFrameSpec; test verifies master-page spec consistency. No layout behavior change for
  existing renderers. `rich_span_layout_job` extracted and shared by the rich painter.
- 9 new tests (620 total): eligibility/fallback list; raw→row planning with wrap, explicit/empty/
  trailing newline, CRLF, runs, soft hyphens, paragraph spacing, first-line indent, obstacles,
  center alignment; stale-layout rejects; custom galley text/row/rect/glyph/visual checks; cursor/
  click helpers (rows, clicks above/below, dropped whitespace boundaries, hard newlines, empty
  trailing whitespace); headless TextEdit caret seeding through the custom galley; master spec
  consistency. fmt/clippy clean.

### Live verification
- Opened a standalone fixture with hyphenation on and First-line indent 28 pt, double-clicked the
  story and verified editing showed the indented first line in the committed rich layout while the
  rest wrapped identically; typed `x`, Backspace, Enter and `q`, and exited with Esc. The editor
  accepted the mutations with the caret in the clicked/typed position; the committed text matched
  the editing layout (including the indent and paragraph break). Legacy fallback wasn't changed.
- Installer smoke: silent install → `oxide-diag 1.26.0` → silent uninstall.

### Known residuals
- First WYSIWYG increment only: fallback frames still use egui wrapping/fixed line height; coverage
  excludes threaded stories, columns != 1, justified, tokens, tabs, empty text, vertical
  Center/Bottom, auto-fit/auto-shrink, artistic/no-wrap, rotated frames and overflow/hanging lines.
  Underlay can lag one mutation by a repaint; formatting marks aren't painted while editing;
  per-string fallback hides text for one pass. Custom galley relies on egui 0.27 Galley internals
  (no new dependency); app-level click/drag/Home/End/Up/Down/IME/clipboard/undo behavior is only
  partly live-tested (typing, Backspace, Enter, click-caret and Esc commit). The editor still uses
  egui TextEdit for mutation/cursor/selection/IME/undo.
- Remaining phases: broaden WYSIWYG coverage; true per-paragraph styles/Enter-based next-style,
  keep/widow/tabs; true spreads/full sections; PDF/UA; continuous table reflow; history/comments/
  advanced Find & Replace.

## [1.25.0] — Facing Pages view in the main canvas (2026-12-16)

Fourteenth phase of the in-process gap work. No DLLs/dependencies/support files; no `.oxpub`
model/schema changes. Session-only UI view; existing canvas behavior unchanged when off.

### Facing Pages
- New session-only `show_facing_pages` (default off) with View → Facing Pages. Shows the active
  page and its facing page side by side at the same zoom, with a 24 pt gap; pages pair 1&2, 3&4,
  … per `imposition::spread_pairs`. Active even index faces next page on the right; active odd
  index faces previous page on the left. Single page or unpaired trailing left page shows a
  "No facing page" placeholder; Fit Spread reserves the facing slot even when unpaired.
- Facing page is drawn from a cached 96-DPI preview (GDI+ rasterizer, same hash invalidation as
  Spread Preview; separate `oxide_facing_pages_cache`, pruned to one page and cleared when off,
  in master mode, or when no real neighbor). No element rendering/handles/hit-testing runs for the
  neighbor; master content is included in the raster.
- Active page remains fully editable. A primary click whose press starts on the facing preview
  activates that page via existing page-selection semantics (clears selection, inline/table
  editors, guides, marquee/drag/tool state), adjusts pan so the clicked page stays at its screen
  position and the old active page becomes the facing page in place. Facing-page clicks/presses are
  intercepted so creation tools, element drag/click/double-click, hover/context menus and
  eyedropper do not fall through; pan/zoom still work. Double-click activates on the first click;
  the second is an ordinary active-page click.
- Fit Page/Fit to Window becomes **Fit Spread** while on (View menu, topbar/button, status bar):
  `fit_content_in_canvas` centers active+facing pages plus gap using the existing 50 px margin and
  0.15..=4.0 zoom clamp; when off, old fit behavior is preserved by test. Toggling the view requests
  a fit (spread on, page off); entering/leaving master mode refits. View is hidden/disabled in
  master-page editing (flag retained). Canvas context menu and status/labels reflect Fit Spread.
- 7 new tests (611 total): neighbor/pair mapping for 1..8 pages, active left/right, out-of-range,
  fit-spread geometry/center, no-facing placeholder, and page-position-preserving pan switch.
  fmt/clippy clean. Shared page-preview texture helper extracted from Spread Preview without
  changing its dialog/cache behavior.

### Live verification
- Opened a two-page fixture, enabled View → Facing Pages, and saw Page 1 active on the left with a
  cached "Facing page · Page 2" preview on the right at the same scale; Fit Page became **Fit
  Spread** and the status read "Fit Spread (83%)".
- Clicked the facing Page 2 preview: the status changed to "Switched to Page 2 (Facing Pages)", the
  pair remained in place with Page 2 active on the right and Page 1 preview on the left, and page 2
  content was editable.
- Installer smoke: silent install → `oxide-diag 1.25.0` → silent uninstall.

### Known residuals
- Preview-assisted single-page editing only: no simultaneous/cross-page object editing, shared
  spread objects, cross-page selection/drag, implicit spread model or page insertion. Facing
  preview is read-only 96-DPI raster (soft above ~133% zoom); active-page element overflow can
  paint above the preview. Master mode hides/disables the view (flag retained/refit on return).
  Single/unpaired final page has a placeholder; Fit Spread reserves the slot. Pairing follows
  Spread Preview (1&2, 3&4, …), not a separate binding/section-based spread model. View state is
  session-only, not saved in `.oxpub`; app-level event/drawing/cache behavior is live-verified only.
- Remaining phases: true per-paragraph styles/Enter-based next-style, keep/widow/tabs; true editable
  spreads/full sections; full WYSIWYG; PDF/UA (embedded fonts, lists, table thead/Scope/Headers/
  Summary, outlines, reading-order controls); continuous table reflow; named history, comments and
  advanced Find/paste.

## [1.24.0] — Next style metadata and next-style paragraph workflow (2026-12-16)

Thirteenth phase of the in-process gap work. No DLLs/dependencies/support files. No schema bump;
`DocumentTextStyle` gains optional `next_style_id` (serde default None, omitted when None).

### Model
- `DocumentTextStyle.next_style_id: Option<u64>` is a style-definition property (not a TextStyle
  field, not inherited through Based on; self allowed; duplicate copies the reference; missing/
  dangling targets are cleared on repair/delete and rejected by validation). Content fingerprints
  and dirty state include it. Style Manager stages **Next style** with Apply Changes; "None (same
  style)" reuses the style.
- No true per-paragraph style model: Next style is consumed by the frame command only, not by Enter
  inside a frame. Documented residual.

### Insert Next-Style Paragraph (new frame)
- New command (Insert menu, Text & Typography and Text Flow buttons): requires one selected
  unlocked TextFrame on a normal page. Resolves the story head/tail across links and uses the head
  paragraph style's valid Next style (or same style when none/missing). Creates one **independent**
  empty text frame after the story's last frame, with the target style snapshot, target
  paragraph_style_id, no runs/links; copies width/x/columns/padding/vertical align/hyphenate/first-
  line indent/opacity/layer from the story's last frame. Rotation reset to 0, auto-size Fixed,
  artistic false, wrap None (so existing text layout isn't disturbed), height 96 pt clamped to page
  content, 12 pt gap below the last frame's rotated AABB.
- If it doesn't fit, inserts exactly one new page after the story's page, preserves page sections
  and active page/selection, and places the frame at the top margin. Refuses master-page frames/
  stories crossing masters, unlinked/missing styles, non-text/multi/locked selections.
- New frame is selected and inline editing starts; one undo snapshot on success; dirty/preflight
  invalidated. Does not auto-thread/flow or add a paragraph inside the source frame.
- 7 new tests (604 total): serde/validation/repair, not-inherited/preserved/deleted/duplicated,
  command geometry/independence/style fallback/refusals, tail placement with page sections and
  insertion mid-document, content fingerprint/JSON, target-frame predicates. fmt/clippy clean.

### Live verification
- Loaded a fixture with Heading 1 → Next style Body, selected the heading, and invoked Insert →
  Next-Style Paragraph (new frame). A new empty **Body #8** frame (11 pt, width same, 96 pt high,
  below the heading) was created on Page 1, selected, and inline editing started; status reported
  "Inserted next-style paragraph 'Body' as a new independent frame on Page 1 — type to add text".
  View → Style Manager showed Heading 1 with **Next style: Body**.
- Installer smoke: silent install → `oxide-diag 1.24.0` → silent uninstall.

### Known residuals
- Frame-based only: no per-paragraph styles, no Enter-based next-style, no splitting a
  multi-paragraph frame by style, no automatic threading/flow of the new frame. New frame is
  independent; placement adds at most one page; rotation/wrap are reset; style changes don't
  auto-apply except through the command. Command one-undo is app-level/live-verified, not
  app-instance unit-tested. Style Manager staged next selection is covered via model ops/load-sync
  tests and live UI.
- Remaining phases: true per-paragraph styles and keep/widow/tabs; editable spreads/full sections;
  full WYSIWYG; PDF/UA (embedded fonts, lists, table thead/Scope/Headers/Summary, outlines,
  reading-order controls); continuous table reflow; named history, comments and advanced Find/paste.

## [1.23.0] — Semantic heading/table tags in tagged PDF (2026-12-16)

Twelfth phase of the in-process gap work. No DLLs/dependencies/support files; no layout/model/UI
option changes. Opt-in tagged vector PDF only; untagged/raster/N-up paths unchanged.

### Heading semantics
- Linked paragraph styles whose names normalize (trim, remove whitespace, ASCII-lowercase) to
  `heading1`..`heading6`, `title` or `subtitle` now produce `/H1`..`/H6`, `/Title`, `/Subtitle`
  structure roles; other text stays `/P`. Style-name-only (no bold/size/based-on heuristics).
- Normal and rich/threaded frames both resolve the role from the frame's paragraph_style_id; for
  threaded stories the story head's linked style wins, so continuations follow the head role.
- Existing figure/alt/artifact behavior is unchanged.

### Table semantics
- Tagged tables now emit `/Table` → one `/TR` per logical row → one `/TH` or `/TD` per visible
  origin cell, with direct cell marked-content MCIDs in row-major order. `/Table` and `/TR` are
  structure-only grouping nodes; untagged paths are no-ops.
- Cell fill/border/text (and empty-cell painting) are wrapped in the cell's BDC; the outer table
  border is an artifact. Merged origin cells carry `/A << /O /Table /ColSpan n >>` and/or
  `/RowSpan n`; covered cells are omitted. Fully covered rows still emit a `/TR` without `/K`.
- Header cells use persisted `header_rows` when >0 (clamped), otherwise row 0 if the legacy
  `header_fill` is set; all TD otherwise.
- Structure nodes carry parent/child links; Sect `/K` lists top-level nodes, Table `/K` lists TRs,
  TR `/K` lists cells, leaves `/K mcid`; ParentTree maps each MCID to its owning leaf. Object ids
  for pages/images/content streams are unchanged.
- 7 new tests (597 total) cover heading mapping, linked Heading 2 + threaded continuation, table
  row/cell hierarchy with matching ParentTree, merged/empty cells, header fallback, covered rows,
  and updated existing tagged expectations (untagged contains no table/structure tags). fmt/clippy
  clean.

### Live verification
- Loaded a tagged/vector fixture with its paragraph style renamed `Heading 1` and its persisted
  table, exported through the GUI (Ctrl+E), and validated the PDF with pypdf strict: 1 page, `/Lang
  en-US`, `/Tabs /S`, roles `Document, Sect, H1 x3, Table, TR x4, TH x3, TD x9`, ParentTree
  `/StructParents 0`. Agent-side pypdf/PyMuPDF validation also checked headings (Title/Subtitle/H1/
  P/H2) and table spans, merges/empty cells, and repaired=False.
- Installer smoke: silent install → `oxide-diag 1.23.0` → silent uninstall.

### Known residuals
- Still **not PDF/UA/PDF/A**: base-14 fonts are not embedded; no list roles; no heading heuristic
  beyond exact style names; no PDF outline/bookmarks; reading order remains paint order (master
  then page) with no user-controlled order or accessibility checker beyond missing-alt.
- Table structure omits thead/tbody, `/Scope`, `/Headers`, `/Summary`, row/col count attributes,
  and nested `/P` in cells; cells own direct MCIDs. Empty cells still emit cell painting; fully
  covered rows are empty TRs. Tagged export remains single-page vector only; N-up/booklet
  rejected; untagged/raster/N-up paths unchanged.
- Remaining phases: next-style/per-paragraph controls and keep/widow/tabs; editable spreads/full
  sections; full WYSIWYG; PDF/UA (embedded fonts, table thead/Scope/Headers, lists, outlines,
  reading-order controls); continuous table reflow; named history, comments and advanced
  Find/paste.

## [1.22.0] — Native paragraph space before/after (2026-12-16)

Eleventh phase of the in-process gap work. No DLLs/dependencies/support files. TextStyle gains
optional `space_before_pt`/`space_after_pt` with serde defaults 0 (zero spacing preserves layouts).

### Paragraph spacing
- TextStyle fields `space_after_pt`/`space_before_pt` (points, default 0, clamped 0..=1000;
  non-finite rejected/known sanitization); added to TextStyleOverrides, based-on inheritance,
  linked-frame refresh, style Manager/Inspector fields, content fingerprints and thumbnail hashes.
  Character styles remain character-only.
- Shared rich layout applies `space_after(previous) + space_before(next)` at each paragraph
  transition in a story. No gap before the first paragraph/after the last; gaps are suppressed at
  the top of a new frame/column. Empty paragraphs count as paragraphs. Gaps are vertical distance
  (line y shifts, no extra spans/source offsets); clicks in a gap map to the nearer line. Gap
  counts toward frame/column capacity, overflow, vertical alignment and auto-shrink; not scaled by
  auto-shrink. Paragraph split across frames keeps its transition at the real paragraph boundary.
  Plain frames with nonzero spacing route through the rich layout; zero spacing is the historical
  path (bit-identical tests).
- UI: Text & Typography inspector Space before/Space after (0..=1000 pt, existing undo session);
  Paragraph Style Manager staged Space before/after with Apply Changes; Reveal Formatting and
  direct-override summary report them. Style Manager/help text updated.
- DOCX: no double application. The importer still represents Word paragraph spacing as frame
  placement offsets; new style fields stay 0 for imported styles/frames (mapping to style spacing
  is a documented residual).
- 16 new tests (590 total): TextStyle serde/inheritance/override/clamp, gap-only-between-paragraphs,
  no leading/trailing, empty/trailing paragraph, split paragraph across frames, capacity/overflow/
  linked/two-column top suppression, wrap-aware indent+obstacle, sanitize/run-field-ignored, click
  mapping, auto-shrink, default-zero equality, plain-frame rich routing, threaded split boundary,
  auto-size height, content fingerprint. fmt/clippy clean.

### Live verification
- Opened a fixture with a single story containing two paragraphs, selected the frame, and set
  **Space before** from 0 to 40 pt in Text & Typography. The second paragraph moved down by the
  gap (text then overflowed the 250 pt test frame, demonstrating gap-aware flow/overflow). The
  inspector tooltip explains suppression at story/frame tops and the gap formula.
- Installer smoke: silent install → `oxide-diag 1.22.0` → silent uninstall.

### Known residuals
- Style/story-level only: every paragraph in a story shares spacing; no per-paragraph style,
  next-style, keep-with-next/together, widow/orphan control or custom tab stops.
- Gap suppressed at top of a new frame/column; no leading/trailing gap; fixed points not
  auto-shrink-scaled; inline editor does not preview spacing; DOCX style spacing remains
  frame-placement-based and not mapped into style fields. Clicking gaps maps to the nearer line.
- Remaining phases: next-style/per-paragraph controls and keep/widow/tabs; editable spreads/full
  sections; full WYSIWYG; PDF/UA semantics/embedded fonts; named history, comments and advanced
  Find/paste.

## [1.21.0] — Content-driven table row auto-fit (2026-12-16)

Tenth phase of the in-process gap work. No DLLs/dependencies/support files. Table JSON gains an
optional `auto_row_heights` bool with serde default false/omitted-when-false (existing tables are
unchanged; no schema bump).

### Per-table auto-fit
- New `ElementPayload::Table::auto_row_heights` (default false, omitted at false so untouched
  legacy serialization is byte-identical). Hashed in both content fingerprints; repair preserves
  the flag and refreshes stored auto heights/frame height. New tables (insert/canvas/paste/DOCX/CSV)
  default false so existing layouts and expectations don't silently change; user opts in via the
  inspector.
- Shared 11 pt estimated layout core is reused (`auto_fit_rows`): row height = wrapped line count ×
  13.75 pt + padding, min 16 pt/max 2000 pt; explicit newlines/Unicode/merge-aware widths handled.
  Merged-cell origins wrap at summed column width; covered cells are ignored; vertical merge
  deficits are distributed bottom-up across the spanned rows (each row capped). Frame height is set
  to the exact sum so renderers do not rescale.
- Enabling the mode immediately recalculates heights (one inspector undo/dirty step). While on:
  cell-edit commits, add/remove row/col, merge/split, clipboard/CSV paste, CSV import, Auto-fit
  Columns/Rows, column/frame width edits, canvas transform release, Find & Replace/spellcheck
  replacement, repair and Auto-Paginate prepass refresh heights. Disabling keeps current heights
  and stops recalculation. Manual per-row/frame height controls are disabled while auto mode is on;
  vertical content-fit resizing snaps back on release. Multi-selection auto-mode edits apply to the
  primary table only.
- Auto-Paginate Tables now plans with effective heights: content-fit for auto-mode tables, stored
  heights for legacy tables. Its report adds `tables_resized` when auto heights changed; split
  fragments inherit the mode and store planned heights/frame height. Master tables can auto-fit via
  edit paths but Auto-Paginate never refreshes/paginates them.
- 11 new tests (574 total): serde default/non-bool rejection/repair refresh, fingerprint, merged/
  vertical-span/min/newline/Unicode calculations, enable grow/shrink/no-op, disable freeze,
  Find/Replace triggers, Auto-Paginate legacy-vs-auto planning, master behavior, split fragment
  inheritance, multi-select primary-only. fmt/clippy clean.

### Live verification
- Opened the 55-row fixture, selected the table, scrolled to Row Heights and checked **Auto-fit rows
  to content**. The table frame height changed 13.75 → 24.0625 in, row heights changed 18 →
  31.5 pt and cells re-wrapped/reflowed to fit their content; the checkbox and tooltip show the
  opt-in semantics. (This fixture's previous run had 55 fixed rows; enabling auto mode is a
  deliberate document change.)
- Installer smoke: silent install → `oxide-diag 1.21.0` → silent uninstall.

### Known residuals
- **Opt-in and per-table**: `auto_row_heights` defaults false; no global default/auto-enable for
  new/imported tables. It uses an estimated shared layout (11 pt) rather than backend font metrics;
  rows are capped at 2000 pt; very tall rows still rely on existing split warnings.
- Triggers cover the instrumented UI/model paths; direct programmatic cell/structure/width
  mutations bypass until the next trigger/repair/paginate. Multi-selection auto edits are primary
  only. Master tables can auto-fit but are never auto-paginated.
- Continuous page reflow, merging/shrinking table fragments after later edits, row manual-height
  overrides while auto is on, and split chain synchronization remain out of scope. Auto-Paginate
  still requires explicit invocation.
- Remaining phases: next-style/paragraph controls; editable spreads/full sections; full WYSIWYG;
  PDF/UA semantics/embedded fonts; named history, comments and advanced Find/paste.

## [1.20.0] — Page-numbering sections (2026-12-16)

Ninth phase of the in-process gap work. No DLLs/dependencies/support files; optional `.oxpub`
`sections` field with serde default (no schema bump). Sections are numbering-only; per-section
headers/setups/masters and editable spreads remain future work.

### Sections model and numbering
- New `PageSection { start_page_id, page_numbering }` and `PublisherDocument.sections` (serde
  default empty). Legacy docs load with no sections and use the existing document-wide
  `page_numbering` byte-for-byte. When sections exist, starts are existing unique page IDs, sorted
  by page order, and the first section starts on Page 1; each page is governed by the latest
  section start at/before it. Global settings seed Page 1 when the first section is created and
  are restored when the only section is removed.
- `{#page}`/`{#p}` use the containing section's format and number (start_number + offset from its
  first page), suppressed only on the first page of that section when its show_on_first_page is
  false. `{#serial}` is the formatted section number and is never suppressed; `{#total}` remains
  the document page count. Master text expands per page via format_text_for_page, so it picks up
  the page's section number. Legacy no-section token behavior is unchanged.
- Section APIs: `start_section_at_page` (a new section inherits the containing format, starts at
  the page's current numeric value with show_on_first_page=true, so numbers don't change until
  edited), `remove_section_start_at_page` (merges into previous section; Page-1 start with other
  sections extends the next section back to Page 1; only section returns to document-wide mode),
  plus normalization/lookup helpers. Stale/duplicate/unsorted starts, missing Page-1 starts and
  out-of-range start numbers are validated; repair normalizes deterministically.
- Page mutation hooks keep anchors coherent: starts follow page IDs through insert, duplicate,
  reorder, move, delete (start page deletion transfers the start/settings to the first surviving
  page of its old range, or removes the section), batch delete, and front-insert/reorder
  re-anchoring. New/duplicated pages never create starts and join the containing section. Table
  split page insertions are after their source page and don't disturb anchors.
- `sections` is included in content_json, content_fingerprint and page-thumbnail hashes.

### UI and undo
- The Page Numbering dialog is now **Page & Serial Number Format** and shows "Editing Section X
  of Y (starts on Page N)" or "Editing document-wide page numbering (no sections)", plus the
  section-start list and **Start New Section Here** / **Remove Section Start Here** with success/
  error messages. Entry points: Insert → Format Page Numbers…, Page → Format Page Numbers &
  Sections…, Pages deck gear. Format/start/show controls edit the active page's section. Page
  edits and section commands use one undo snapshot per drag/typing/button session (existing
  edit-session capture now covers both page_numbering and sections), dirty/preflight invalidation.
- 12 new tests (563 total): legacy tokens; section format/restart/roman/alpha; first-page
  suppression and serial/total; migration seeding; Page-1 start; duplicate/invalid/over-max errors
  with no mutation; page insert before/inside/after/front/append; reorder/duplicate/delete transfer
  and removal; repair/validation; content_json legacy/round-trip; master token per page; app
  fingerprints and reorder re-anchor. fmt/clippy clean.

### Live verification
- Opened a two-page fixture, opened Page → Format Page Numbers & Sections, and saw the
  document-wide page-numbering state (format, start, show-on-first-page); clicked **Start New
  Section Here**. The dialog switched to "Editing Section 1 of 1 (starts on Page 1)", listed the
  section start and status "Started a section at Page 1 (1 section(s) total)". Page mutation and
  numbering semantics are covered by tests.
- Installer smoke: silent install → `oxide-diag 1.20.0` → silent uninstall.

### Known residuals
- Sections are **numbering-only**: no per-section headers/footers, page sizes/margins, multiple
  master pages, editable spreads, odd/even/first-page variants, or section overview panel. DOCX
  multi-section/header mapping is not implemented. `{#total}` is document-wide, not section-wide.
- Section starts must be kept coherent by every page-mutation path; repair normalizes bad data but
  can move/remove starts. Page-numbering dialog uses active page selection rather than a direct
  section list selector. Section changes do not alter PDF structure tags.
- Remaining phases: next-style/paragraph controls; editable spreads and full sections; full
  WYSIWYG; true content-driven table row growth/continuous reflow; PDF/UA semantics/embedded
  fonts; named history, comments and advanced Find/paste.

## [1.19.0] — Persisted table header rows & Auto-Paginate Tables (2026-12-16)

Eighth phase of the in-process gap work. No DLLs/dependencies/support files. Table JSON gains only
an optional `header_rows` field with serde default (legacy files load as 0); no schema bump.

### Persisted header rows
- `ElementPayload::Table { header_rows }` is persisted and validated (`header_rows <= rows`;
  repair clamps, `validate_for_save` rejects out-of-range); included in content fingerprints and
  page-thumbnail hashes. The session-only repeat-count state is removed.
- Table inspector **Header rows to repeat** edits the persisted value through the existing
  inspector undo/dirty session; **Split Table Across Pages** uses it. Add/remove row, CSV import,
  paste/repair and table sanitization keep header_rows within bounds. Fragment rule: each
  fragment stores the effective repeated-header count it actually contains, so a later split of a
  continuation never re-adds the original headers (no double repetition); all-header fallback to
  0 stored as 0.
- DOCX import stores the leading `tblHeader` count on the unsplit table and on each split
  continuation fragment (tests cover 1- and 2-row headers and re-planning a continuation).

### Auto-Paginate Tables
- New **Page → Auto-Paginate Tables** and **Table inspector → Pagination → Auto-Paginate All
  Tables** command. On normal pages it scans tables whose stored row-height sum exceeds the
  remaining page content band and splits/moves them using the existing row-level planner/splitter
  with each table's persisted header count. Master-page tables are skipped; master editing refuses
  the command. Continuation pages use the existing insertion helper; newly inserted fragments are
  only re-examined if still overflowing and every element id is attempted at most once, preventing
  loops for over-tall rows. Page/object/ID caps are checked before mutation and refused tables are
  reported.
- Report counts tables split/moved, pages inserted, layout warnings, fit-skipped, master-skipped,
  no-change/unfixable, page-limit and object-limit; the primary status message sums these. One undo
  snapshot covers the whole run (only on change); no-op/limit-only runs leave the undo stack and
  document unchanged. After a change the first changed table is selected on its page, scrolled to,
  stale edit/cell selection is cleared and dirty/preflight state invalidated.
- Uses stored row heights only; no content-aware height planning, row auto-growth, merging or
  continuous reflow after later edits. These remain explicit residuals.

### Tests and verification
- **551 tests passed, 0 failed** (+8): header_rows serde/round-trip/validation/repair/fingerprint,
  DOCX import and continuation header rules with no double repetition, split-command persistence,
  auto-pagination with multiple overflowing tables/pages and 1-/2-row headers, fit/master skips,
  no-op byte-identical, over-tall-row termination, page/element-ID cap skips, and existing
  same-page/cross-page/text-flow tests. fmt and clippy clean.
- Live GUI: opened the 55-row native fixture with persisted `header_rows=1`, ran Page →
  Auto-Paginate Tables. Status: "Auto-paginated tables: 1 split, 0 moved, 1 page(s) inserted";
  selected fragment showed 36 rows, Pages deck showed 2 pages, and page 2 displayed the repeated
  "Row 1" header followed by rows 37–55.
- Installer smoke: silent install → `oxide-diag 1.19.0` → silent uninstall.

### Known residuals
- Auto-Paginate Tables is a one-click document-wide command, not continuous automatic reflow:
  later edits do not re-split/merge, other objects/pages do not reflow, and rows larger than a page
  use the existing splitter warnings rather than looping. Master table pagination is unsupported.
- Table rows still do not auto-grow to fit content; the command uses stored heights (run Auto-fit
  Rows first). No table/cell styles, no table chain/edit synchronization beyond header copies.
- Remaining gap phases: sections/spreads; next-style/paragraph controls; full WYSIWYG; PDF/UA
  semantics/embedded fonts; named history, comments and advanced Find/paste.

## [1.18.0] — Explicit cross-page text threading (2026-12-16)

Seventh phase of the in-process gap work. No new DLLs/dependencies/support files; no new `.oxpub`
fields. Same-page story layout is preserved.

### Cross-page flow
- Flow validation/repair is document-wide: normal-page frames may link across any normal pages;
  master frames may link only to master frames (master↔normal cleared/rejected). Dangling,
  non-text, self, non-mutual and cyclic links are normalized as before; continuation frames keep
  empty text/runs (checked across pages). Element IDs remain globally unique.
- New `StoryScope` resolves chains, head text/style, layout, per-frame wrap obstacles from each
  frame's own page/master, caret offsets, click mapping and overflow across the document; existing
  page-map APIs remain for same-page tests/shortcuts. Page N renders only that page frame's
  portion; no head-text duplication. Preflight overset reports only the final frame. Same-page
  layout is compared byte-identically to the local-map path in tests.
- Token policy: cross-page normal stories expand `{#page}`/`{#total}`/CSV tokens once using the
  HEAD frame's page for every frame (safe, matching line breaks/mapping); master stories keep the
  historical per-render-page expansion. Documented as a residual.
- **Continue Story on Next Page** in the Text Flow inspector: appends an empty continuation to the
  selected story's tail on the next page after the current last frame, creating that page only
  when absent; copies last-frame x/y/width/height/rotation/opacity/layer/wrap/padding/columns/
  gutter/v-align/first-line-indent and head style/paragraph-style/hyphenation; mutual flow links;
  deterministic new element id. Master/mixed/invalid stories and locked frames no-op with
  messages. One undo snapshot; selects/switches to the new frame's page; dirty/preflight updates.
  Manual action only—overflow never creates pages automatically.
- Deletion/unlink uses document-wide story preservation: deleting a continuation reconnects its
  neighbors; deleting a head promotes the next continuation and moves story text/runs/style/
  paragraph-style/hyphenation; deleting a tail clears the prior flow_next. Thread/Unlink commands
  clear old chains globally; paragraph-style/hyphenation actions reach all story frames.
- Canvas painting and inline editing use StoryScope. Cross-page continuation clicks/F2 switch to
  the story head's page and edit there. Typing at story end still spills into later pages, but the
  view does not automatically switch pages. Vector and raster PDF/print resolve the same chain.
- **543 tests pass** (+8): model validation/repair incl. cross-page cycles; layout/caret mapping
  across pages (incl. overflow last-frame); per-frame obstacle scoping; token expansion; command
  page creation/link/style/master rejection/invalid no-mutation; unlink/delete story preservation;
  vector PDF cross-page render with no head duplication; same-page layout equivalence. fmt/clippy
  clean.

### Live verification
- Opened a fixture with a deliberately small 540-char story frame (plus a long added tail) on one
  page, selected it, and clicked Text Flow → Continue Story on Next Page. The app created Page 2,
  added/selected "TextFrame #1 (continued)", and the text flowed onto page 2 (status: "Continued
  story on Page 2 (new page, continuation frame added)"; Text Flow showed 2 frames, 1 linked, head
  TextFrame #1). Page 1 retained only its portion.
- Installer smoke: silent install → `oxide-diag 1.18.0` → silent uninstall.

### Known residuals
- No sections/spreads, automatic page flow on overflow, caret auto page-switching, or automatic
  reflow of other objects. A continuation click edits on the head page.
- Normal↔master links are prohibited; page tokens use the head page; page creation uses existing
  page insertion semantics (other pages/labels not reflowed).
- Cross-page raster PDF uses StoryScope but has no dedicated cross-page raster test (Windows
  raster tests pass); the app command wrapper is clone-based but not unit-tested via an app
  instance (pure command tests + live UI).
- Remaining gap phases: automatic native table pagination/true row growth; sections/spreads;
  next-style/paragraph controls; full WYSIWYG; PDF/UA semantics/embedded fonts; named history,
  comments and advanced Find/paste.

## [1.17.0] — Character Style Manager (2026-12-16)

Sixth phase of the in-process gap work. No DLLs/dependencies/support files and no `.oxpub` format
changes. This rounds out character styles on top of the v1.14 paragraph Style Manager and v1.15
based-on inheritance.

### Character Style Manager
- New non-modal **Character Style Manager**, reachable from **Character Styles → Manage Character
  Styles…** and **View → Character Style Manager…**; lists styles with valid-run and frame/page/
  master usage counts. Existing paragraph Style Manager and inline style capture/apply/delete
  behavior remain unchanged.
- Selected style editor stages a name and tri-state overrides for all seven character fields:
  - font family (installed-family combo with Inherit checkbox),
  - font size (Inherit checkbox + numeric field),
  - text color (Inherit checkbox + color picker),
  - bold / italic / underline / strikethrough each as **Inherit / On / Off**.
  Inherit/unchecked stores `None`; On/Off or a value stores `Some`. The model operation validates/
  sanitizes the full override set, preserves untouched fields and returns no-op when nothing
  changes.
- Buttons: **Rename**, **Apply Changes**, **Duplicate**, **Apply to Selection** (disabled with a
  visible hint when there is no text selection), and **Delete**. Each actual mutation uses one
  undo snapshot and the app's dirty/preflight invalidation; failures/no-ops leave the document
  untouched. Delete reuses the existing run-cleanup path and reports runs/frames cleared.
  Runs reference style IDs, so editing a definition updates every use without rewriting frames.
- Model APIs include character-style rename (trim/128-char/name-uniqueness), override updates,
  duplicate with unique `Copy of …` names and 64-style cap, usage counts (valid current runs after
  repair/clipping), and specific error messages. No serialization shape was added.
- 8 new tests cover rename/id/run preservation, override update/clear/round-trip, duplicate/cap/id
  exhaustion, usage counts with malformed/clipped runs, delete cleanup, error messages, clone
  transaction immutability and usage/delete labels. **535 tests passed, 0 failed**; fmt and clippy
  clean.

### Live verification
- Imported the rich-style DOCX, opened View → Character Style Manager, and verified the list
  showed imported `DOCX Bold`, `DOCX Italic`, and one 18 pt colored character style with run/
  frame usage counts. The selected style showed the seven tri-state override controls and all
  actions; clicking Duplicate created an unused unique "Copy of DOCX Bold" and reported that the
  original runs were unchanged. The window opened compactly and Escape/close paths are wired.
- Installer smoke: silent install → `oxide-diag 1.17.0` → silent uninstall.

### Known residuals
- No character-style **Update from Selection** (optional item omitted); staged apply/edit and
  tri-state fields are covered by tests/UI but deleting/renaming a style with runs is verified via
  unit tests, not live.
- `Apply to Selection` reuses the existing app method, which still pushes an undo snapshot even if
  the selection already carries that exact style.
- Still open: next-style, paragraph controls (spacing/keep/tabs), table/object styles, automatic
  native table pagination and true row growth, cross-page text flow/sections/spreads, full WYSIWYG,
  PDF/UA semantics/embedded fonts, named history, comments and advanced Find/paste.

## [1.16.0] — Opt-in tagged PDF (basic accessibility structure) (2026-12-16)

Fifth phase of the in-process gap work. No new DLLs/dependencies/support files. Untagged raster and
vector output remain unchanged; tagging is opt-in and vector-only.

### Tagged PDF
- `PdfExportOptions` gains `tagged` (default false) and `tagged_language`; `PrintSetupSettings` gains
  persisted `pdf_tagged` and `pdf_language` (`en-US`) with serde defaults, included in content/dirty
  fingerprints. UI adds **Tagged PDF (experimental, requires Vector PDF)** (checking it auto-enables
  Vector PDF; clearing Vector PDF clears tagged) and a compact **PDF language** field in Print Setup.
- Vector export emits a basic structure tree: `/StructTreeRoot` → `/Document` → one `/Sect` per
  exported page → `/P` for text frames/tables and `/Figure` for pictures, with `/P`/`/Pg`/`/K` and
  `/Alt` from the picture's Alt text. ParentTree `/Nums` maps page `/StructParents` to struct
  element arrays by MCID; pages get `/Tabs /S`. Catalog adds `/MarkInfo << /Marked true >>`, `/Lang`,
  `/ViewerPreferences << /DisplayDocTitle true >>`, and `/StructTreeRoot`. Decorative pictures,
  shapes and crop marks become artifacts; master content is tagged per page in existing paint order.
- Content streams wrap tagged elements in `/<Tag> << /MCID n >> BDC ... EMC`; raster, untagged
  vector, default output and all prior rendering paths are unchanged. Structure objects are
  appended after existing objects; Xref object IDs remain ascending.
- Tagged exports are single-page vector only: N-up/Booklet tagged requests are rejected with a clear
  message at app and builder level (rather than silently emitting untagged output). A tagged request
  passed to the exporter with vector disabled fails validation. `oxide-diag` still emits untagged
  PDFs; batch uses same forced-vector options and its settings summary does not mention the flag.
- This is **not PDF/UA/PDF/A**: base-14 fonts are not embedded, no heading/list roles, tables are one
  coarse `/P` (no Table/TR/TD), shapes are artifacts, reading order is paint order, and pictures with
  empty alt are figures without `/Alt`. `/Lang` trims/falls back to en-US and is not BCP-47 validated.

### Tests and verification
- **527 tests passed, 0 failed** (+9 pdf_export +1 model; plus extended app fingerprint test; 517
  baseline). fmt and clippy clean.
- New tests cover tagged/non-vector validation, N-up tagged rejection, untagged default unchanged,
  catalog/structure/ParentTree/StructParents chains, master/page reading order, text/table `/P`,
  picture `/Figure` + `/Alt`, decorative/shape artifacts, language/alt escaping, blank pages,
  raster never tagged, settings serde defaults and dirty tracking.
- Python validation (pypdf 7.2.0 + PyMuPDF 1.28.2, strict) passed for blank, marks, described image
  (including UTF-16 alt "Café graphic"), untagged vector and raster samples. Live GUI export of the
  v16 demo with Tagged PDF + Vector PDF enabled produced a 1-page PDF with `/Marked true`, `/Lang
  en-US`, `/StructTreeRoot`, 4 tags and 1 artifact; the same validator reported pypdf/pymupdf OK
  (live sample under `target/tagged-validation/sample-tagged-live.pdf`).
- Installer smoke: silent install → `oxide-diag 1.16.0` → silent uninstall.

### Known residuals
- Not PDF/UA or PDF/A; fonts remain base-14/non-embedded; no heading/list roles; tables coarsely
  tagged; shapes are artifacts; no reading-order controls or accessibility checker; N-up/booklet
  tagged rejected; language not BCP-47 validated and language/tag changes dirty even untagged
  exports; CLI/batch behavior as above. Accessible-PDF phase remains open beyond basic tags.
- Remaining structural phases: cross-page text flow/sections/spreads; automatic native table
  pagination/true row growth; next-style/character styles/paragraph controls; full WYSIWYG; plus
  named/persisted history, CMYK/ICC/PDF-X/embedded fonts, comments and advanced Find/paste.

## [1.15.0] — Based-on paragraph style inheritance (2026-12-16)

Fourth phase of the in-process gap work. No DLLs/dependencies/support files. `.oxpub` gains only
optional style fields with serde defaults; effective `TextStyle` snapshots keep all layout/export
consumers unchanged.

### Style inheritance
- `DocumentTextStyle` now has optional `based_on: Option<u64>` and a `TextStyleOverrides` bool mask
  covering every TextStyle field (`shadow` atomic). Styles without a parent remain standalone and
  clear the mask; invalid/orphan/self/cyclic bases and stale effective snapshots are normalized on
  load and rejected by `validate_for_save`.
- Parent edits propagate through children/grandchildren: non-overridden fields copy the parent's
  effective value, overridden fields keep the child's value, effective snapshots update, and every
  linked frame of the changed family is refreshed. Runs and frame-only properties (text, geometry,
  columns, first-line indent, hyphenation, padding, links) are preserved; unlinked frames are not
  touched. No-op edits do not push a snapshot.
- Override semantics: when applying a Style Manager edit, fields whose new effective value differs
  from the current parent are marked as overrides; a field set back to the parent's value clears
  its override. Standalone styles ignore/clear the mask. Changing `based_on` preserves the current
  effective look by deriving overrides against the new parent; self/descendant cycles and missing
  parents are rejected without change. Detach preserves the look and clears the mask.
- Deleting a parent detaches direct children with their effective look preserved; grandchildren
  remain attached to those children. Duplicating creates a standalone resolved copy with no links.
  The legacy `upsert_text_style` preserves an existing style's parent/mask and does not itself
  refresh linked frames (docx-import behavior); Save Current now refreshes the style and its
  descendant frames.
- Style Manager adds **Based on** (None + eligible parents, excluding self/descendants), staged
  until **Apply Changes** (one undo transaction that commits the effective style and base together),
  plus a live "Inherits from X; N field override(s)" indicator. Selecting another style discards
  uncommitted staged base/definition; stale staged parents fall back safely. Existing Rename/
  Duplicate/Apply/Update/Delete flows remain.
- DOCX import still flattens Word `basedOn` chains into independent style definitions; it does not
  populate the new based_on field. Next-style, character-style manager, paragraph controls, table/
  object styles and per-field inheritance editing UI remain future work.

### Tests and verification
- **517 tests passed, 0 failed** (+9 model tests; 4 test-only `..Default::default()` fixes in
  asset_manager test literals). fmt and clippy clean.
- Live GUI: imported the rich-style fixture, opened View → Style Manager, selected `heading 1`,
  staged Based on = Normal (indicator "Inherits from Normal; 4 field override(s)"), and clicked
  Apply Changes. The staged indicator cleared and the status read "Updated paragraph style
  "heading 1" and refreshed 1 linked frame(s)." No cycles/errors.
- Installer smoke: silent install → `oxide-diag 1.15.0` → silent uninstall.

### Known residuals
- No next-style behavior; no character-style manager or paragraph controls; no table/object styles.
- No per-field "reset to parent" control (set equal to parent to clear an override on Apply
  Changes); shadow blur remains preserved-not-editable; the base change is staged and applied as
  one transaction but there is no app-instance unit test of that thin wrapper (combined model path
  tested; live UI verified).
- Load-time repair can normalize stale snapshots in hand-edited files; deleting a parent detaches
  direct children; attaching a base can create many overrides to preserve the existing look.
- Remaining gap phases: tagged PDF; cross-page text flow/sections/spreads; automatic native table
  pagination/row growth; full WYSIWYG; named/persisted history; CMYK/ICC/PDF-X/embedded fonts;
  comments; advanced Find & Replace/paste options.

## [1.14.0] — Paragraph Style Manager & rich-run inline editor previews (2026-12-16)

Third phase of the in-process gap work. No new DLLs/dependencies/support files, no `.oxpub` format
changes. This phase is deliberately partial: inheritance/next-style and full WYSIWYG layout are
still open.

### Paragraph Style Manager
- New non-modal **Style Manager** accessible from **Paragraph Styles → Manage Styles…** and
  **View → Style Manager…**; lists named paragraph styles with linked frame/page/master usage.
- Select a style to stage a new name and definition, then **Rename** / **Apply Changes**. Staged
  edits do not touch the document until a button is clicked; each mutation uses one undo snapshot
  and refreshes every linked frame. Name collisions, empty names, 128-style cap and no-op operations
  are rejected without a snapshot or document change.
- Editor covers font family (installed list/search), size, color, bold, italic, underline,
  strikethrough, line height, auto-shrink, alignment, outline width/color and shadow enable/offset/
  color; only `shadow.blur` remains preserved-not-editable. Text runs, frame geometry, columns,
  padding, hyphenation, first-line indent and links are preserved when the definition is pushed.
- **Duplicate** creates a uniquely named copy/new id without relinking; **Apply to Selection** and
  **Delete** reuse existing style/link behavior; optional **Update from Selection** captures the
  primary frame's typography into the selected style. Usage counts are shown for pages/master.
- Window layout bug found in live smoke-testing was fixed before release: the style list ScrollArea
  previously expanded to full width and pushed the editor off-screen; the list and editor columns
  are now explicitly width-constrained.

### Rich-run inline editor preview
- While inline-editing a TextFrame, both the visible TextEdit and the vertical measure job now build
  their LayoutJobs from resolved base + inline character runs, using the same character-style
  resolution as committed rich text. Family/size/color/bold/italic/underline/strikethrough are
  previewed per run with a consistent fixed line height; text content and byte/char offsets are
  unchanged.
- Runs are applied only when their sections contiguously tile the exact string being laid out;
  otherwise the editor falls back to a single base-style section. Stale-run offsets during the
  mutation pass and token-expanded preview strings safely use base styling. Run offsets are clipped
  to UTF-8 boundaries, overlapping runs resolve last-wins, and missing/empty text remains safe.
- No committed canvas/PDF painting, table-cell editors or full layout behavior changed.

### Tests and verification
- **508 tests passed, 0 failed** (+16): 8 Style Manager/model/app/UI tests and 8 editor layout-job/
  section tests. fmt and clippy clean.
- Live GUI: imported a DOCX with a Heading 1 and bold/italic/red/size-18 runs; entered inline
  editing and verified the overlay showed the bold, italic, red 18 pt and normal runs. Opened
  View → Style Manager, selected `heading 1`, changed font size to 18 pt and clicked Apply Changes:
  status "Updated paragraph style "heading 1" and refreshed 1 linked frame(s)" and the linked frame
  updated. Paragraph Styles → Manage Styles button and View menu entry both open the window.
- Installer smoke: silent install → `oxide-diag 1.14.0` → silent uninstall.

### Known residuals
- **No based-on/next-style inheritance**; no character-style manager, table/object styles or
  paragraph controls (spacing before/after, tabs, keep-with-next, widow/orphan, paragraph-level
  indent rules). Style Manager edits a full `TextStyle` snapshot; management is paragraph-only.
- The inline editor remains egui's TextEdit: character runs preview, but hyphenation, wrap
  obstacles, columns, artistic/no-wrap geometry and first-line/hanging indent do not. Token
  stories show raw text and never remap run ranges onto expanded previews. Styling falls back to
  base for the mutation pass; auto-fit overlay geometry still derives from the base-only preview.
- Delete is immediate (undoable) without confirmation; window text notes this phase excludes
  inheritance/next-style and paragraph controls.
- Remaining gap phases: dynamic table row auto-growth and automatic native reflow/persisted
  headers; cross-page text flow/sections/spreads; tagged PDF; full WYSIWYG; named/persisted history;
  CMYK/ICC/PDF-X/embedded fonts; comments; advanced find/paste; other deferred items listed in
  README.

## [1.13.0] — Row-level table pagination & header repetition (2026-12-16)

Second phase of the in-process gap work; no DLLs/dependencies/support files, no Table JSON shape
change. Table fragments are ordinary Table elements, so existing canvas/PDF rendering applies.

### DOCX import
- Leading consecutive rows with `w:tblHeader` are treated as a repeating header set. Non-leading
  header marks are reported (imported as ordinary rows); the old "header-row repetition is not
  supported" warning is gone for handled cases.
- Tables that overflow the remaining Word flow/page are split by rows across pages/columns and
  placed as continuation Table fragments, repeating the detected header rows. Continuations follow
  the importer's normal `advance_column`/`place_flow` path so following paragraphs resume after the
  last fragment. Tables that fit are still a single unchanged table.
- Splitting preserves cells, column widths, row heights, padding, borders, header/alt fills,
  per-cell formats and merges. It greedily cuts at the deepest boundary that fits and avoids
  cutting through a vertical merge group; if a merge group is taller than a page or a merge
  crosses header/body, it uses a documented clipped/copy fallback and reports a warning. Rows or
  header+row taller than the page body are best-effort and warn rather than looping.

### Native command
- Table Properties → **Table Grid & Cell Geometry → Pagination** adds:
  * **Repeat header rows** (0..=row count; session-only, not stored in Table JSON), and
  * **Split Table Across Pages** — explicit one-time split of the selected table.
- The command measures the page format/margins, keeps the first fragment at its current position
  when header+first body row fit, otherwise starts it at the top of a newly inserted page;
  continuation fragments are inserted on pages immediately after the source page at the top
  content margin with the original x/width and other element attributes. One undo snapshot covers
  the split; the first fragment keeps the original element id/selection; cell-range/editor state is
  cleared; pages/selection/scroll update; notifications report fragment count, page range, repeated
  headers and fallback warnings. Master-page tables and tables that already fit are rejected.
- Vertical merge safety mirrors DOCX import. New pages shift existing later pages; other objects
  and existing page labels are not reflowed/renumbered. Repeat header rows are independent copies;
  later edits do not auto-reflow and splitting a continuation needs the count chosen again.

### Tests and verification
- **492 tests passed, 0 failed** (+21): pure split-plan/fragment/format/merge tests, page-band and
  capacity tests, DOCX long-table split/header/merge/format tests, non-leading-header warning test,
  and native split helper tests (page insertion, header repetition, move-to-new-page, no-op).
- fmt and clippy clean.
- Live GUI: imported a 31-row Word table with a repeating header — 2 pages, page 1 rows 1-18,
  page 2 repeated header + rows 19-30 and the following paragraph. Opened a 55-row native table,
  set Repeat header rows = 1, ran Split Table Across Pages: notification
  "Split table into 2 fragments across pages 1–2, repeating 1 header row(s)" and page 2 showed the
  repeated header plus rows 37-55. A 34-row table that fit was correctly refused by the command.
- Installer smoke: silent install → `oxide-diag 1.13.0` → silent uninstall.

### Known residuals (also README)
- No automatic native reflow after later edits; fragments inserted after the source page; later
  pages not reused; other objects/group membership not reflowed; header copies not linked; repeat
  count not persisted. Native fragments with repeated headers can shift alt-row stripe phase.
- Vertical-merge/header fallbacks clip/copy merge origins with warnings; over-tall single rows can
  overflow. Row heights are still stored heights (run Auto-fit Rows first); no new content-accurate
  auto-grow. Table/cell styles remain future work.
- Remaining gaps: tagged PDF, cross-page text flow/sections/spreads, style inheritance/edit-style
  UI, WYSIWYG rich inline editor, automatic native table pagination, table/cell styles.

## [1.12.0] — Accessibility foundations for images (2026-12-16)

First phase of the in-process "close the DTP gap" work; no new DLLs, dependencies, external tools
or support files. Existing painting/export behavior is unchanged; `.oxpub` remains compatible.

### Picture accessibility
- `PictureFrame` gains optional `alt_text: String` and `decorative: bool` fields (both
  `#[serde(default)]`, omitted when at defaults, no schema bump). Content/dirty hashing and page
  thumbnail hashes include them; existing v1.11 documents serialize their baseline identically.
- Picture Properties inspector adds an **Accessibility** section: multiline Alt text field plus
  "Decorative image (no alt text required)" checkbox. Checking decorative disables (but preserves)
  alt text; unchecking restores editing. Uses the normal inspector undo-pre-edit session, so one
  undo snapshots the pre-edit state; multi-selection applies accessibility to the primary image
  only (with a visible note).
- Preflight adds an **Info** "Image Missing Alt Text" advisory for real image frames with an image
  path, non-decorative, and empty/whitespace alt text. Placeholders and decorative images are
  skipped; page and master pictures report like other picture checks. It never becomes a print
  blocker/error and sits beside the existing DPI/missing-image issues.
- DOCX import maps DrawingML `wp:docPr/@descr` (Word Alt Text Description) to alt text, falling
  back to `@title` when description is blank. It never uses filename/caption/name fallbacks.
  VML pictures still import without alt mapping.
- 7 new tests cover alt-text preflight policy, decorative/placeholder skipping, page/master
  coverage, JSON round-trip/default omission, content fingerprint invalidation, and DOCX
  description/title mapping; existing preflight fixtures were updated with alt text where their
  checks are about DPI/missing images.

### What this does NOT do
- Tagged/accessible PDF is not implemented: no StructTreeRoot/MarkInfo/reading order, no PDF
  `/Alt` or `/Lang`, and raster PDFs are still page images. Alt text is editing/preflight
  metadata only. The DOCX importer does not map legacy VML image alt text. Watermarks/new images
  start non-decorative with empty alt. These are explicit residuals for the tagged-PDF phase.

### Verification
- **471 tests passed, 0 failed**; fmt and clippy clean.
- Live GUI: imported a DOCX containing two images, the first with Word Alt Text Description
  "Blue rectangle used for accessibility testing" and the second with none. Selecting the first
  showed the alt text in Properties → Accessibility; Print/Preflight listed "Image Missing Alt
  Text" for Word Image 2 only (Info), alongside low-DPI errors for both images.
- Installer smoke: silent install → `oxide-diag 1.12.0` → silent uninstall.

### Remaining gap phases (active roadmap)
- Tagged PDF and reading-order/accessibility checks beyond image alt text.
- Native table pagination/header repeat, true row sizing, table/cell styles.
- Cross-page text flow, sections/spreads, multiple masters, fields/TOC.
- Style inheritance/next-style/edit-style UI and paragraph controls (tab stops, keep/widow).
- WYSIWYG rich inline editor.
- Other deferred items: CMYK/ICC/PDF-X/embedded fonts, comments/track changes, named persisted
  history, advanced/regex Find & Replace, paste options, print matrix automation.

## [1.11.0] — Asset/font diagnostics, vector-table wrapping & History window (2026-12-15)

A reliability-focused release. No `.oxpub`/`.oxdocx` format changes; all existing documents and
render paths are unchanged unless a user invokes a new repair action.

### Assets & Fonts diagnostics/repair
- New `asset_manager` module with pure, tested helpers for image and font usage:
  * Missing images: every non-empty PictureFrame `image_path` whose file does not exist (master +
    all pages, including hidden/locked; empty placeholders skipped).
  * Safe relinking: filename matching (case-insensitive on Windows), candidate directories are the
    project folder, `<project-stem>_assets`, and the app-data `clipboard_assets`, `processed_assets`
    and `imported_docx_assets` roots (plus one level of imported-DOCX subfolders). Only **unique**
    filename matches are applied; ambiguous matches report full candidate paths and are never
    guessed. Valid paths are never overwritten.
  * Font usage from TextFrame base styles, paragraph style definitions and character-style font
    overrides; availability uses the installed family registry; blank families skipped.
  * Explicit font replacement updates every use of a missing family across frames, paragraph
    styles and character overrides while preserving all other style fields; table payloads are not
    touched.
- **View → Assets & Fonts…** non-modal window: missing-image summary/list with per-row Locate… and
  Auto-Relink Missing Images, missing-font summary/list with usage details and installed-family
  replacement combo + Apply Replacement; status text; X/Close/Escape handling.
- Opening a project now auto-relinks unique image matches after relative-path resolution and before
  the saved-state baseline, so a successful repair does not mark the file dirty; notification reports
  the relinked count. Manual relinks/replacements use one undo snapshot and mark preflight dirty.
- 14 asset_manager unit tests cover pages/master, placeholders, hidden/locked refs, unique/ambiguous/
  missing candidates, case handling, stale-path guards, font usage sources and replacement
  preservation.

### Vector PDF table wrapping
- The experimental vector PDF table renderer now wraps multi-line cell text within the cell inner
  width using the existing base-14 width estimator. Explicit newlines / CRLF / CR, whitespace
  normalization, greedy word wrapping, character-boundary splitting of long words, CJK/emoji and
  zero/odd widths are handled safely.
- Wrapped lines are emitted as separate `Tj` operations inside the cell clip, with per-line
  left/center/right alignment, bold/italic font tags and underline, including merged cells.
  Single-line cells keep the legacy stream/placement; multi-line cells use a centered line block at
  10 pt with 1.2× line height. Canvas/raster unchanged.
- 3 new tests cover wrapping edge cases and vector PDF multi-line/merged-cell streams.

### History window
- **View → History…** lists earlier undo states, the current state and later redo states for the
  active tab, with page/object summaries. Clicking a state replays the normal undo/redo path so view
  state, selection cleanup/preflight invalidation and redo/undo ordering remain consistent. Controls
  are disabled when no state exists; Escape/X/Close work. Undo stack remains capped at 40.
- History helper math is unit-tested; the window is session/tab history and does not persist named
  versions or action labels.

### Verification
- **464 tests passed, 0 failed**; fmt and clippy clean.
- Live GUI: imported a DOCX using a missing font `FakeFontXYZ` and an image, deleted the extracted
  image, opened View → Assets & Fonts (lists both missing references), applied the Segoe UI
  replacement (missing fonts dropped to 0 with a clear status); History listed State 1/Current,
  restored the earlier state, and Undo/Redo ordering remained valid.
- Installer smoke: silent install → `oxide-diag 1.11.0` → silent uninstall; packaged docs hashes
  verified.

### Known residuals (also README)
- Image relinking is shallow/candidate-based and auto-relink-on-open has no undo; same-name files
  can be wrong. Font matching is exact; fonts/images remain external unless portable packaging is
  used. History has no named/persisted versions or action labels and is limited to the 40-snapshot
  undo cap.
- Vector PDF table wrapping uses base-14 estimates (10 pt, centered multi-line) while canvas uses
  11 pt Segoe UI/top alignment; line breaks/vertical placement can differ. Row heights still do not
  auto-grow or paginate; table/header-repeat styles remain future work.
- Deferred structural/high-risk recommendations: WYSIWYG rich inline editor, cross-page text flow/
  sections/spreads, CMYK/ICC/PDF-X/embedded fonts, comments/track changes, full table pagination &
  header repeat, advanced find/replace, accessibility/tagged PDF, style inheritance/edit-style UI.

## [1.10.1] — Tab indents in inline text editing (2026-12-15)

- Pressing **Tab** while the inline text editor is active now inserts a tab/indent at the caret
  instead of moving keyboard focus to the next control. This is the Publisher/Word behavior: the
  inserted tab is stored in the story text and advances the caret/text in both the legacy and rich
  layout paths; the first live check inserted `\tx` after a word, and the committed frame retained
  the gap after Escape.
- **Table-cell editing still uses Tab to move to the next cell** (the single-line cell editor is
  intentionally separate); **Ctrl+Tab** continues to switch document tabs.
- The tab is a literal `\t` measured by the layout rather than a custom tab stop. Custom tab stops
  and per-paragraph tab rulers remain future work, and the DOCX importer still expands Word tab
  characters to four spaces (with its existing warning) because those files often carry custom tab
  stops. The Inspector's multiline **Content** field and other UI fields keep normal Tab focus
  navigation.
- Verification: inserted and committed Tab checked live; 446 unit tests remain green; installer
  smoke at 1.10.1.

## [1.10.0] — Word-compatible indentation, diagnostics & DOCX fidelity (2026-12-15)

A compatibility-preserving Word-inspired follow-up. Zero-value defaults keep every existing
`.oxpub` layout and visual output unchanged; the historical layout/text paths remain bit-identical
when the new fields are off.

### Word-style first-line and hanging indentation
- New signed `first_line_indent_pt` on `ElementPayload::TextFrame` (default `0.0`, serde default) and
  `FlowFrameSpec`; model finite checks and repair clamp finite values to ±1,000 pt and sanitize
  non-finite values to 0. `renders_with_rich_path` now routes a non-zero value through the rich
  layout, and click/source mapping uses the shifted first-line geometry.
- The rich engine applies the signed offset to the **first wrapped line of every explicit
  paragraph**: positive values indent it right (right edge fixed, minimum 1 pt first-line width);
  negative values are hanging indents that extend left, clamped to the frame's left edge in
  column 0 and to each later column's left edge. Continuation lines start at the normal content-left.
  It composes with wrap obstacles, columns, hyphenation/soft hyphens, character breaking,
  alignment/justification, vertical alignment, auto-shrink, auto-size (FitHeight/FitBoth),
  threaded stories (per-frame value) and paragraph continuation across frames.
- Inspector → Text & Typography now has **First-line indent** (signed pt, negative = hanging), and
  **Reveal Formatting** reports the value. The Word DOCX importer maps `w:firstLine` and `w:hanging`:
  positive values keep existing frame geometry, hanging indents move the left indent into frame
  padding so normal lines stay put while the first line extends left; the old
  "first-line/hanging indents are not represented" warning is gone. Applied to body and master
  header/footer paragraph frames; table-cell text remains as before.
- New/updated engine APIs: `MAX_FIRST_LINE_INDENT_PT`, `FlowFrameSpec::first_line_indent_pt`,
  `FlowFrameSpec::first_line_indent()`, plus `text_frame_natural_size`/`autosize_text_frames_on_page`
  and `layout_story_for_frame` carrying the field.

### Word-style diagnostics and navigation (safe, additive)
- **View → Show Formatting Marks (¶)**: viewport-only overlays pilcrows at paragraph ends and
  middle dots for whitespace in rich text; legacy plain-text frames show paragraph marks (legacy
  lines expose one pre-measured string, not whitespace spans). Never painted by export/print and
  not shown in the inline editor or dimmed master underlay.
- **Inspector → Reveal Formatting**: a collapsed section on text frames showing the linked paragraph
  style, resolved font/size/line height/alignment/colour/decorations, a direct-override summary
  against the style snapshot, inline-run count, columns/gutter/padding, auto-size/artistic/
  hyphenate/wrap mode/side and first-line indent.
- **View → Navigation…**: lists headings across normal pages inferred from Heading 1–6, Title,
  Subtitle paragraph styles with a bold/large-type fallback; click an entry to set the active page,
  select its frame and scroll there. Empty and continuation frames are skipped.
- **View → Document Statistics…**: pages, text frames, tables, pictures, shapes, words, characters
  (with/without spaces) for normal pages (master items excluded; tokens count as text).
- New pure helpers (`heading_level_for_frame`, `navigation_headings`, `document_statistics`,
  `direct_format_overrides_summary`) are unit-tested; helper tests cover named styles, Title,
  heuristic fallback, continuation/empty filtering, word/character counts and override summaries.

### DOCX importer fidelity fixes
- **Anchored-image text wrap is now mapped** into native `TextWrapSettings`: `wrapSquare` → Square,
  `wrapTight` → Tight, `wrapThrough` → Contour, `wrapTopAndBottom` → Jump, `wrapNone` → None;
  `wrapText` bothSides/left/right/largest → BothSides/LeftSide/RightSide/LargestGap (unknown flags
  warn and default to BothSides). Distances read wrap-element attributes first, then `wp:anchor`
  distances, EMU → points, clamped; explicit zero is preserved and absent sides use the 6 pt model
  default. Behind-text stays `None`/foreground with its existing warning. The stale "wrap not
  mapped" warning was removed; Tight/Through approximation and unknown-wrap warnings remain.
- **Body PAGE/NUMPAGES fields** now become `{#page}`/`{#total}` tokens where the cached result is
  empty or ASCII digits (top-level fields only; table cells, nested fields, non-numeric/roman
  results and SECTIONPAGES stay cached). Field token matching now checks only the leading field
  code, so `IF PAGE`/`PAGEREF`/other fields keep their cached results; `fldSimple` uses the same
  validation path.
- **First-line/hanging indents** now map into the native field (see above); the importer's
  paragraph-height estimate still excludes the first-line indent (extreme positive indents can
  under-measure by a wrapped line).
- Added 8 importer tests (wrap modes/sides/distances/behind-text, first-line/hanging geometry and
  actual rich layout, body PAGE/NUMPAGES, split result runs, unrelated/SECTIONPAGES, nested fields);
  total `cargo test`: **446 passed, 0 failed**.

### Verification
- **446 tests passed, 0 failed**; fmt and clippy clean on the final tree.
- Live GUI (`target/release/ui-verification-v110/`): first-line/hanging fixture rendered correctly
  in a two-paragraph frame; Show Formatting Marks displayed pilcrows; Navigation listed the bold
  artistic heading and jumped/selected it; Document Statistics showed counts; imported
  `indent_test.docx` showed the 0.5 in first-line indent and hanging-indent paragraph, with no
  first-line warning in the import report.
- Installer smoke: silent install → `oxide-diag 1.10.0` → silent uninstall; package docs hashes
  verified.

### Safe scope / deferred
- Safe, additive features were implemented. Structural Word-parity items were left for separate,
  larger releases because they would need new document models and pagination behavior: style
  inheritance/next-style/edit-style UI, tab stops and keep/widow controls, table pagination/header
  repeat and table/cell styles, multi-section page setups and odd/even/first headers,
  fields/TOC/cross-references/footnotes, comments/track changes, advanced formatting/regex Find &
  Replace, paste options, accessibility checks/tagged PDF, and resize-handle snapping. Known
  residuals for the implemented set are listed in README.

## [1.9.0] — Affinity-inspired layout controls, text wrap & Word DOCX import (2026-12-15)

A compatibility-preserving feature release built on the v1.8.0 single-click-editing tree. Existing
`.oxpub` files load with all new fields defaulted to the old behavior.

### Artistic text and frame-to-text auto-size
- New `TextAutoSize { Fixed, FitHeight, FitBoth }` on every TextFrame plus an `artistic` flag
  (serde defaults keep legacy files Fixed/non-artistic).
- **Insert → Artistic Text (auto-size)** creates a no-wrap heading/caption frame that immediately
  enters editing, like Heading/Body Text. The Inspector **Text & Typography** section now offers
  **Frame text / Artistic** and **Auto-size: Fixed frame size / Fit frame height to text / Fit frame
  to text (W & H)**; the existing auto-shrink option is labelled **Fit text to frame (shrink font)**.
- A canvas auto-size pass runs before layout and hit-testing on idle frames: FitHeight keeps width
  and fits all wrapped lines across columns; FitBoth measures natural unwrapped size (explicit
  newlines only, longest line + padding); empty text gets one base line height. The pass skips
  active drags and is idempotent; it never moves x/y or rotation. Auto-size and Artistic apply only
  to standalone single-frame stories; linked chains ignore them (the preference returns if unlinked).
- `FlowFrameSpec.no_wrap` makes the rich engine break only at explicit newlines for artistic text;
  `renders_with_rich_path` routes artistic/auto-size frames through the shared rich layout, so
  canvas, click mapping, preflight and PDF agree. New engine APIs:
  `text_frame_auto_size_active`, `text_frame_artistic_active`, `text_frame_natural_size`,
  `autosize_text_frames_on_page`.
- Content hashing for dirty/undo tracking now includes `artistic`/`auto_size`.

### Overlapping-object cycling and inside-group selection
- **Alt+click** cycles focused visible/editable objects under the pointer from topmost to deepest
  and wraps; groups count as one unit when Auto-select inside groups is off. While Alt is held the
  canvas outlines the next target; the status bar reports `Selected 'name' (n/total overlapping ·
  Alt+click cycles)`. Alt+click press does not start a drag and ends inline text editing; clicks
  inside the active TextEdit remain owned by the editor.
- **Ctrl+click** a grouped object leaf-selects that member (Inspector shows the individual object)
  for property editing; **View → Interaction & Snapping… → Auto-select objects inside groups**
  makes a plain click do the same. A new `select_leaf_single` helper selects exactly one member
  without expanding the group. Dragging/resizing a leaf-selected member still expands to and
  transforms the whole group (groups cannot be torn apart accidentally); Shift+click keeps whole
  group multi-select. Group selection stays the default when Auto-select is off.

### Interaction & Snapping manager
- New persisted `StudioSettings` preferences: magnetic-snapping master, snap threshold (screen px,
  clamped 2–24), and per-candidate toggles for **Page edges, Page centres, Margins, Column & row
  layout guides, Ruler guides, Alignment grid, Object edges, Object centres**, plus Auto-select
  inside groups. The View menu exposes the master toggle and a new **Interaction & Snapping…**
  window with all controls, a threshold slider and Reset; changes save immediately.
- Move-drag snapping now builds X/Y candidates through filtered collectors; grid candidates are
  independent of whether the alignment grid is painted, guide candidates require their guide layer
  to be visible, and object targets honour edge/centre toggles. The threshold uses the user's
  screen-pixel value converted by zoom instead of a fixed document threshold. Live snaps still draw
  the existing rose guide lines, and the manager explains what each target means.
- New-guide creation (ruler drags) uses the same candidates and threshold, so guides snap to page,
  margins, centres, guide/layout grids and the alignment grid according to the active toggles.
- Pure helpers (`snap_threshold_doc`, `alignment_grid_step_pt`, `collect_x_snap_targets`,
  `collect_y_snap_targets`, `push_grid_snap_targets`, `snap_guide_position`, `next_overlap_index`)
  are unit-tested.

### Object text wrap
- New `TextWrapSettings` on every `LayoutElement` (mode, side, top/bottom/left/right distance;
  defaults mode None, side BothSides, 6 pt distances), with
  `TextWrapMode { None, Square, Tight, Contour, Jump }` and
  `TextWrapSide { BothSides, LeftSide, RightSide, LargestGap }`.
- Inspector → **Text Wrap** works for selected pictures, shapes, text frames and tables. Mode None
  turns wrapping off; Square uses the object's (rotated) bounds expanded by distances; Tight uses
  an Ellipse/Circle chord where applicable and bounds otherwise; Contour approximates an
  Ellipse/Circle outline and falls back to bounds for images/frames/other shapes; Jump makes text
  skip the obstacle's full vertical band. Sides restrict/resolve the available interval per line;
  BothSides makes both intervals eligible and alignment (or LargestGap) chooses one. A Reset button
  restores 6 pt distances.
- The shared rich engine now does wrap-aware line layout (single-frame, multi-frame/threaded,
  columns, hyphenation, justification, auto-shrink and auto-size included). `text_story` collects
  obstacles from the same page (or master) into frame-local coordinates, excluding the frame's own
  story, hidden/locked objects and hidden layers; `page_has_text_wrap_obstacles` routes otherwise
  plain frames through the rich engine. Canvas (main paint), preflight and both PDF paths use the
  same wrapped layout; the legacy inline-editor overlay and dimmed master underlay do not preview
  wrapping (documented residual).
- New rich API: `WrapObstacle`, `FlowFrameSpec.wrap_obstacles`; `text_story` APIs
  `page_has_text_wrap_obstacles` and the existing layout APIs now carry wrap data.

### Editable Word DOCX import
- **File → Import Word Document (.docx)…** (and drag-drop `.docx` files) imports into a new
  editable tab, marks it as unsaved work, and opens a scrollable **Word Import Report** when the
  importer emits approximation/skip warnings. A new `docx_import` module (ZIP + quick-xml) provides
  `DocxImportOptions`, `DocxImportResult`, `import_docx` and `import_docx_bytes`.
- Supported: page size/orientation/margins/gutter and page-numbering start; page/column breaks,
  pageBreakBefore and next/continuous/odd/even section breaks; paragraphs mapped to independent
  editable frames with docDefaults + paragraph styles (basedOn) + direct pPr, alignment, spacing,
  indents, line rules, heading fallback sizes; inline runs (bold/italic/underline/strike/font/size/
  colour, theme fonts, character styles, direct overrides, hyperlinks, tabs, breaks, symbols);
  imported paragraph styles registered and linked, per-run differences stored as deduplicated
  character-style overrides; bullet/decimal/letter/roman lists with multilevel counters; tables
  reconstructed with grid widths, row heights, gridSpan/vMerge merges, shading, borders, cell
  padding/alignment and dominant-run cell formats; inline and anchored images extracted as assets
  (deduped, PNG/JPEG/GIF/BMP/TIFF/WebP plus sniffing) with extent/pixel sizing and anchor offsets;
  simple default headers/footers mapped to master frames with `{#page}`/`{#total}` token fields;
  readable-text fallbacks for text boxes, equations, SmartArt, footnotes/endnotes; tracked
  insertions kept/deletions omitted; repair+validate before returning the document.
- Explicitly warned/approximated: first-line/hanging indents, tab stops, superscripts/caps and most
  paragraph shading/borders/character spacing; Word table styles, header-row repeat, nested tables
  and figures inside cells; tables never split across pages and may overflow; image crop/rotation/
  alpha-contour wrap; first/even headers and non-final section setups; field results in the body;
  footnote/endnote content appended as plain text; equations/SmartArt/text boxes lose styling;
  charts/OLE/shapes without text skipped; comments/custom XML/watermarks/macros/encrypted DOCX and
  binary `.doc`. Known hard caps (500 pages default/10k max, 25k elements, 512×512 table, 200 unique
  warnings shown) protect memory. Paragraph frames are fixed-height estimates today (auto-height
  fitting is isolated in `paragraph_frame_height`/`make_text_frame_payload` for a later pass).

### Verification
- **415 tests passed, 0 failed**; fmt and clippy clean (full count re-checked on the final tree).
- Live GUI verification (`target/release/ui-verification-v190/`): fixture with artistic heading and
  overlapping grouped/ungrouped shapes; artistic heading edited from `Growing Heading` to
  `Growing qqHeading` and its auto-size frame grew live; Alt+click selected `Blue Top` (1/2 then
  group 2/2) and wrapped; Ctrl+click and Auto-select leaf-selected the grouped red member; the
  Interaction & Snapping manager opened with all candidate toggles; a shape drag snapped its X to
  the 0.50 in margin; a plain paragraph wrapped beside a Square-mode ellipse with the new Text Wrap
  Inspector controls; Word import of a python-docx report produced 2 pages, 7 text frames, 1 table
  and 1 extracted image with run formatting, merged/shaded table cells and a warnings report.
- Installer smoke: silent install → `oxide-diag 1.9.0` → uninstall (final artifact verification
  recorded in the release notes/evidence README).

### Known residuals (also in README)
- Artistic/auto-size: single-frame stories only; auto-size overrides manual resize while active;
  editor overlay and dimmed master underlay remain plain-layout previews; FitBoth natural width
  can become very wide; model/engine dimension and line caps still apply.
- Selection: Alt+click does not drag-duplicate or select locked/hidden objects; leaf-selected group
  members still transform the whole group; Auto-select is global app preference, off by default.
- Snapping: candidate toggles cover move drags and new guides, not resize handles; no profiles;
  guide candidates require visible guide layers; grid snapping can work while the grid is hidden.
- Text wrap: line-level interval approximation, not contour tracing or alpha sampling; BothSides
  picks one interval per line using alignment/largest gap rather than filling two columns; inline
  editor and tables do not preview wrapping; obstacle collection is same-page only.
- DOCX: structural editable conversion, not 1:1 Word layout; independent paragraph frames do not
  reflow across paragraphs/pages; line breaks use the approximate measurer; see the report and
  README for the full support matrix. PDF/IDML/RTF import remain out of scope.

## [1.8.0] — Publisher-style single-click text editing (2026-12-15)

Makes text frames directly editable the way Publisher is: a single click inside the text places
the caret at that character, while the frame border selects the object. (The earlier v1.7.0
overflow-link experiment was reverted and is not part of this release; this version proceeds from
the v1.6.1 tree.)

### Click-to-edit and selection model
- **Single click inside an ungrouped editable text frame's text area** opens the inline editor
  with the caret at the clicked character. The offset is mapped through the committed rich layout
  (rich/threaded path for all frames; the plain-frame rich/legacy parity is tested), then through
  the token expansion map back to raw head text, always on a UTF-8 boundary. Clicks below all text
  go to the end of the last visible line; clicks in empty frames start at offset 0.
- **Border/handles select instead of editing**: a 5 px screen-space band just inside each edge
  (capped at 30% of tiny frames) plus a 4 px outside band on empty canvas. Hovering the text area
  shows an I-beam; hovering a border band shows a move cursor and an accent outline.
  **Ctrl+click** inside text selects the frame without editing; **Shift+click** keeps multi-select;
  dragging inside an unedited frame still moves it; dragging inside the active editor selects
  text; handles resize/rotate as before. Group selection, tables (double-click cell editing),
  pictures, shapes and locked/hidden frames keep their existing behavior.
- **Double-click inside text selects a word** (first click opens the editor at the character,
  second click word-selects; the double-click branch no longer re-seeds the caret). Grouped text
  frames still enter editing on double-click at the clicked offset. **F2** now resolves the story
  head (never opens an empty editor on a continuation) and refuses locked/hidden text frames;
  Insert Heading/Body and F2 reset the active tool to Pointer. Text tool click/drag creates a
  frame and immediately enters editing at the start; immediate first keystrokes are kept (focus is
  requested before the first editor paint and the edit entry requests a repaint).
- **Threaded stories**: the editor opens in the frame containing the clicked caret offset. A
  click on a frame's boundary or below its text keeps the editor in the **clicked** frame while the
  caret stays on the boundary (preferred-frame hint), then normal next-frame following resumes
  once typing/caret movement moves it; the mapping returns exact boundary offsets rather than
  backing the caret up a character. Clicking elsewhere in the same story while editing (lower
  empty area, another column, another linked frame) repositions the existing caret without
  restarting the edit or adding undo history: the editor does not treat egui's focus surrender on
  a press outside the TextEdit as "finish" when that press is inside the active story's text, and
  re-seeding preserves the existing TextEdit state/undoer instead of resetting it. Multi-column
  mapping treats a click below a partially filled last column as the end of that column's text
  rather than an earlier column's line; the 4 px outside border band is also a press-drag move
  target matching its hover cursor. Plain frames containing soft hyphens now render through the
  rich path so canvas/export/preflight/mapping agree on line breaks.
- **Cursor seeding and focus**: the TextEdit now has a stable id and its cursor state is seeded
  from the click-mapped raw offset (converted to a char index; `prefer_next_row` for non-end
  offsets) before the first paint. Editor clicks/selections are protected from the canvas
  selection path only inside the actual TextEdit rect; clicks in the rest of the frame/other
  objects are no longer dead zones.
- **Undo**: clicking into text captures a pending pre-edit document; it is pushed only on the first
  real mutation (typing or placeholder clear), so click-through browsing does not fill the undo
  history. Creation pushes its existing snapshot and defers the empty-frame base, so Undo first
  reverts typed text to the empty frame and a second Undo removes the frame. External actions,
  finish/cancel, reconcile, undo/redo and selection clearing discard the pending base. F2/Insert
  keep their eager snapshots.
- New mapping APIs: `rich_text::source_offset_at_point` (source-less, tested) and
  `source_offset_at_point_with_source` (used by the app; exact for internal soft hyphens),
  plus `text_story::story_offset_at_point` (tokens, empty frames, exact boundary offsets).
  Mapping covers line/wrap/column selection, alignment/justification, hyphenation, token
  snapping, multi-column layout and non-finite inputs, with 12 new tests.
- Help panel, character-style hint, threading hint and status messages updated for the new
  click model; character-style "select text" messages now say "Click a text frame and drag…".

### Verification
- **373 tests passed, 0 failed**; fmt and clippy clean.
- Live GUI evidence (`target/release/ui-verification-v180/`): plain frame single click at a character
  + immediate first keystroke landed at the click (`character.xThen`); empty frame click + typing;
  Text tool creation + immediate typing; double-click selected the word under the pointer; border
  click ended editing and kept the frame selected; Shift+click multi-selected an empty frame;
  Ctrl+click selected the text frame without editing; group single-click selected the group;
  table single-click selected the table (no editor); second linked frame click placed the caret in
  that frame (`...clic|king...`) and typing inserted there (`clicQking`); head→second-frame switch
  while editing worked; token story click opened raw-token editing; rotated frame click opened the
  upright editing card with the caret near the clicked character. Clicking the lower empty area of
  an edited frame moved the caret to the story end while editing stayed active, and Ctrl+Z while
  still editing removed the earlier typed `x` — confirming the TextEdit undo history survived the
  reposition.
- Installer smoke: silent install → `oxide-diag 1.8.0` → uninstall.

### Known residuals (also in README)
- Inline editor is still plain egui text; styled/unequal-width frames can show a different wrap or
  boundary line while editing (the plain-frame fixture's 3-line editor vs 2-line rich frame at a
  boundary is a visible example); the committed layout is exact. Multi-column frames edit in a
  single-column overlay. Empty/rotated continuations fall back to the last frame with lines or the
  story head.
- Grouped double-click enters editing at the clicked offset but does not preselect the clicked
  word. Inside-border clicks and handles under the editor are owned by the TextEdit while editing;
  use the outside band/Esc or leave editing before dragging them. Tiny selected frames can be
  covered by their handles (double-click still edits). `prefer_next_row` is heuristic because the
  mapping returns only an offset.
- v1.7.0's overflow-link/bucket workflow remains withdrawn and is not included.

## [1.6.1] — Threaded typing follows the linked frame (2026-12-15)

A focused follow-up to 1.6.0's threaded text. Fit/overset was already chain-wide; this release
makes **typing at the end of a linked frame continue in the next linked frame**, like Publisher.

### Frame-following inline editing
- New `text_story::frame_at_story_offset`: maps a raw caret byte offset in the story head to the
  linked frame that contains it (and returns that frame's first visible byte for scrolling).
  End-of-story carets resolve to the last frame that has laid-out lines, so typing that fills one
  frame continues in the next; mid-story carets resolve to the frame whose line range contains
  them. `{#token}` stories are left anchored in the head (expanded offsets cannot be mapped back
  without a token map).
- The inline editor now hosts its overlay in the **caret frame**, not always the story head:
  the rich renderer suppresses only that frame's text, earlier frames stay rendered read-only,
  and the editor is scrolled so the caret frame's first line sits at its top. As the caret
  advances into a new frame, the overlay/caret moves there on the following frame while the
  story keeps flowing.
- The editor scroll uses a new galley row lookup (`galley_row_top_for_char`) so a character at a
  wrap boundary resolves to the **new** row rather than the previous row's end — without it the
  previous frame's last line was repeated at the top of the continuation overlay.
- Character-style Apply/Capture and text-selection retention keep working when the editor is in a
  continuation frame; clearing editing/selection resets the anchor and caret.
- Double-clicking a threaded story opens the editor at the story end in the frame holding the end
  (new notify text "Editing Threaded Story"); click inside the editor to reposition.

### Verification
- New tests: `frame_at_story_offset_follows_caret_across_linked_frames` (start/mid/end mapping),
  `frame_at_story_offset_skips_token_stories`, and
  `galley_row_top_prefers_the_new_row_at_a_wrap_boundary` (the boundary-scroll fix). Total suite:
  **357 passed, 0 failed**; fmt and clippy clean.
- Live GUI checks (screenshots in `target/release/ui-verification-v161/`): in a 3-frame threaded
  story, double-clicking the primary frame anchored the editor in the second frame with the caret
  at the story end; pasting enough text to fill that frame moved the editor/caret into the third
  frame while the first two frames stayed rendered. Overset/overflow remains reported only on the
  final frame.

### Known residuals (also in README)
- Editor overlay is plain text; when rich layout wraps differently (inline runs, hyphenation, or
  frames of different widths) the overlay can briefly show the boundary line twice while editing.
  The committed rich layout is exact. `{#token}` stories keep the previous head-anchored editor.
- Double-click does not map the clicked word to a story offset; it starts at the story end, and
  the user can click inside the editor to reposition.

## [1.6.0] — Typography & Tables (2026-12-15)

A native/offline text-and-table release. The v1.5 productivity tools, v1.4 design system and all
earlier workflow features remain. 354 unit/integration tests pass; `cargo fmt --all -- --check`
and `cargo clippy --all-targets -- -D warnings` are clean.

### Rich text engine, linked frames & styles
- **New rich-text layout core (`src/rich_text.rs`) + story resolver (`src/text_story.rs`).**
  Frames using inline runs, hyphenation or flow links are laid out by the shared rich engine;
  plain single frames keep the legacy `text_layout` path for backward compatibility. Canvas,
  preflight, raster GDI+ export and vector PDF export all consume the same story layout.
- **Threaded text frames with auto-flow**: select frames (top-to-bottom, then left-to-right) and
  use **Text Flow → Thread Selected Frames**; text that does not fit flows to the next frame and
  only the final frame reports overset. **Unlink** breaks the chain and keeps story text in the
  head. Flow links are restricted to one page/master, validated on load/save and cleared on paste.
- **Linked paragraph styles**: `text_styles` now carry a `paragraph_style_id` link. Applying a
  style links the story head; **Save Current** under the same name updates linked frames; Detach
  and Delete unlink/clear references. Continuation frames follow the head frame.
- **Character styles & inline style runs**: new `character_styles` (up to 64) and UTF-8 byte-range
  `runs` on text frames. Add starter styles (Strong, Emphasis, Underline, Accent, Strong Accent),
  capture a selection's formatting as a named style, and Apply/Clear from the Inspector. Runs
  override font family/size/colour/bold/italic/underline/strikethrough, follow typing and
  Find/Replace/spellcheck edits, and are validated/repaired on load/save and paste.
- **English hyphenation** (optional per story): embedded en-US patterns (no network), with soft
  hyphen (U+00AD) support. Canvas, preflight, raster and vector export share hyphenation and
  wrapping. Auto-shrink applies to single-frame rich stories.
- **Text Flow inspector** shows head/continuation/linked counts, head frame, thread/unlink and
  hyphenation controls; double-clicking a continuation redirects editing to the story head.

### Offline Windows spellcheck
- New **Edit → Spellcheck… (`F7`)** dialog scans text frames, table cells and the master page via
  the built-in **Windows Spell Checking** service (`ISpellChecker`; offline, no bundled
  dictionary). No issue list is shown when the service/language is unavailable; instead the
  dialog explains what to install.
- Issue list shows page/Master/table cell, misspelled word and context; clicking jumps to it and
  selects the frame/cell. Suggestions combo, **Change**, **Change All**, **Ignore**, **Ignore
  All**, **Rescan**, **Close**. Change replaces exactly one occurrence; Change All replaces only
  occurrences the scanner flagged (URLs, e-mail, paths and `{#tokens}` stay untouched).
- Own tokenizer/offset mapping, ignored-word set, per-document cache and COM per-thread guard.
  `oxide-diag spellcheck` / `spellcheck-file` / `spellcheck-project` expose the same scanner.

### Table upgrades
- **Clipboard TSV/CSV paste** into the selected table starting at the active cell/selection:
  quote-aware parser, grows rows/columns (512 cap), preserves outside cells, keeps the table
  frame size, and clears overlapped merges/formats. Verified with 4×3 TSV paste.
- **Multi-cell selection & formatting**: Shift+drag on a selected table selects a cell range
  (including merged spans); apply bold/italic/underline, fill, text colour, left/centre/right
  alignment, clear fill or clear formatting; toggles read the top-left cell's format.
- **Merge/split cells**: merge a rectangular range (top-left content wins; covered cells cleared),
  split the merged cell under the selection. Merges are normalized (largest-area-wins on
  overlaps), validated on save and adjust on row/column deletion.
- **Auto-fit columns/rows** using the shared text-layout measurer; updates track sizes and frame
  dimensions. **Table CSV import** and Add/Delete Row/Column keep working with merges/formats
  reconciled.
- **Canvas + PDF rendering**: merged spans draw without interior borders; fills, per-cell text
  colour, bold/italic/underline and alignment render in canvas, raster GDI+ and vector PDF (the
  vector inspector verified `/F2` bold table/text spans and exact fill RGB). Merged-cell inline
  editing maps clicks to the top-left cell and sizes the editor over the span.

### Fixes / integration
- Preflight now uses the rich/threaded story resolver for rich frames (only the last frame of a
  chain reports overset) and keeps the legacy approximate path for plain frames.
- Find/Replace and spellcheck replacements keep inline runs aligned via the model diff helper;
  pasted/inserted snippets reconcile style references and clear flow links.
- Inspector character-style actions retain the last text selection after the inline editor closes
  (clicking Apply no longer drops the selection); sidebar hint height is stable so buttons don't
  shift under the pointer.
- Table content hashing/dirty tracking includes merges and per-cell formats; model repair cleans
  covered-cell text/formats and rejects malformed merge/format data.
- `Cargo.toml` adds `hyphenation` (embedded en-US) and `win-spellcheck-rs` (Windows only); the
  release build includes both binaries as before.

### Verification & known residuals
- 354 tests (rich_text 32, model 59, table_ops 29, spellcheck 15, ui_workflow 14, ui_update 16,
  find_replace 12, plus app/PDF/UI tests); fmt/clippy clean.
- Live GUI verification (screenshots in `target/release/ui-verification-v160/`): threaded 3-frame
  story with overflow, hyphenation rendering, Strong character-style run (saved JSON
  `runs=[{start:1,end:10,style_id:1}]`), paragraph style save/link, TSV paste, auto-fit columns
  and rows, Shift+drag cell range, merge/bold/fill/split, spellcheck dialog and Change.
- Raster and vector PDFs of the same document were exported with `oxide-diag` and rendered with
  PyMuPDF; vector content shows threaded continuation text, bold inline runs and table fills.
- Known limits (see README "Known limitations"): different backend font metrics; deleting a
  threaded story head discards its story text (Undo restores; unlink first); hyphenation is
  en-US only; spellcheck skips non-ASCII words and its ignore list is session-only; table cell
  text/auto-fit remains an estimate; no per-cell font/border/padding; rich raster word spacing can
  be wider than canvas; optional versioned undo history / batch background removal was not part
  of this release.
- Release smoke: `oxide-diag 1.6.0`; installer silent-install/uninstall on this machine.

## [1.5.0] — Productivity pass (2026-12-15)

A workflow release focused on removing repetitive typing, selecting and rebuilding. All
additions are native/offline and covered by unit tests; the existing canvas, print/PDF and
recovery paths are unchanged.

### Find & Replace
- New **Edit → Find & Replace… (`Ctrl+F`)**, available even while typing/editing a text frame.
  Searches text-frame text and table cells across all pages and the master page, with Match case,
  Whole words, Current page only and Include master page options.
- Results list with page/Master/table-cell context and click-to-jump; Find Next/Previous,
  Replace (current match) and Replace All. Both replace actions are one undo step (verified with
  `Ctrl+Z`); stale hits are validated before replacing.
- Token-safe matching: `{#page}`, `{#serial}`, `{#column}` placeholders are never partially
  rewritten by ordinary queries (e.g. replacing `PAGE` leaves `{#page}` intact); a query that is
  exactly the whole token can still target it. Literal matching is Unicode-aware and
  newline-safe; max 10,000 listed hits.

### Named Text Styles
- New **Text Styles** inspector section for text frames: save the primary frame's typography
  under a name (same name updates it), apply a style to every selected text frame (multi-selection
  supported, one undo step), and delete presets. Empty names fall back automatically; styles are
  clamped/validated and capped at 128 per document.
- `PublisherDocument.text_styles` travels with `.oxpub`, templates and packaged projects; older
  documents load with an empty list (`serde(default)`). Styles are frame-level snapshots, not
  linked paragraph/character styles.

### Select All by type
- New **Edit → Select All** submenu: All Objects (`Ctrl+A`), Images (`Ctrl+Shift+I`), Text Frames
  (`Ctrl+Shift+T`), Shapes, Tables, Same Type as Primary and Active Layer. Group-safe; only
  editable visible/unlocked objects on the active page (or master view) are selected.
- Select all images then drag the combined selection handles to resize the whole image set; this
  pairs with the 1.4.2 multi-selection resize.

### Table CSV import
- **Table Grid & Cell Geometry → Import CSV…** replaces the selected table with a CSV file,
  including the header row as row 1. Rows/columns grow as needed (up to 512×512), the frame size
  is preserved, old column/row tracks are reused as relative weights (4 pt floor), and existing
  table styling (padding, borders, header/zebra fills) is kept. One undo step.

### Snippets & Custom Templates
- New **File/Insert → Templates & Snippets…** dialog and **File → New from Template → Custom
  Templates** entries.
- Save the current selection as a named snippet (relative positions, groups, fresh IDs and group
  IDs on insert, centred on the active page, active usable layer); insert copies with one undo
  step and selects the inserted objects. Save the current document as a named custom template and
  open it as a new tab; delete either entry. Names are sanitized (Windows-safe, no traversal);
  snippets are capped at 500 objects / 32 MiB, templates at 64 MiB; corrupt files are skipped.
- Files live under app data (`snippets/*.snippet.json`, `templates/*.oxpub`).

### Fixes / polish
- CSV file picker title is now generic ("Load CSV File") since it serves both data merge and table
  import.
- Template saves validate the document before writing; text style saves/repairs are covered by
  validation and content-fingerprint dirty tracking.
- Find/Library dialogs are modal-gated, Escape/close-aware, focus the query on open, fit a
  1400×900 window, and use the existing button/card/nav-row components.

### Verification
- **238 unit tests** pass (up from 192): find/replace (11 incl. tokens/Unicode/tables/master),
  library (11), table CSV grid (15), text styles/model (6 new), dialog/UI helper tests.
- `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings` and
  `cargo check --all-targets` are clean.
- Live-verified in the debug build: Find All/Replace All/undo while editing (including `Ctrl+F`
  during inline editing); save/apply text style (32 pt heading → 14 pt body style); select all
  images (`Ctrl+Shift+I`) then combined-handle resize (1.7901 → 2.2189 in for all three, text
  frames untouched); 3×3 table → CSV import (4×4 with header, weighted tracks); save snippet,
  insert copy, save custom template, open it from File → New from Template, delete both entries,
  and confirm library persistence across restart. The 1.5.0 release build was smoke-tested
  (`Ctrl+F` dialog, Snippets & Templates dialog, `oxide-diag 1.5.0`) and the installer
  silent-install/uninstall passed (`oxide-diag 1.5.0`).
- Evidence screenshots: `target/release/ui-verification-v150/` including
  `contact-sheet-v150.png`.

### Not in this pass
- Linked text frames/inline style runs/hyphenation, spellcheck, PDF/IDML/DOCX import,
  CMYK/ICC/PDF-X/embedded fonts, comments/review, version history, command palette/shortcut
  editor, batch background removal/relink/per-row merge images, multi-selection rotation,
  alt-drag duplicate/step-and-repeat, and editable group-level numeric inspector transforms.
  These are larger or platform-level items and were not bundled into this release.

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
