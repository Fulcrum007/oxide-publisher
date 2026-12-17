# Oxide Studio Publisher Pro 1.49.0

A native Windows desktop-publishing (DTP) application for offices, schools, and small businesses, written in Rust with
`eframe`/`egui` 0.27, Win32/GDI+/WIC interop, and ONNX portrait background removal.

## Who this is for

Oxide Studio Publisher is built for everyday desktop publishing in offices, schools, barangays,
MSMEs, and small publishers: flyers, brochures, newsletters, certificates, cards, labels, tickets,
decals, and short print runs. It runs offline and saves a shareable single-file project.

## Support development

Oxide Studio Publisher is free to use. If it saves you time, optional donations can be sent
through BDO, GCash, or PayPal via **Support Development** in the About or Help window. Donations
do not unlock extra features; the app is fully usable without them.

## License

Oxide Studio Publisher is released under the [Oxide Studio Publisher Donationware License](LICENSE):
free to use, including commercial use; donations are optional; the software itself may not be
sold; and all copies must retain the license notice.

## First run and drag-and-drop

On first launch, a four-step welcome tour introduces pages, drag-and-drop, layout tools, and
saving. Replay it from **Help → Welcome Tour**. Dragging files over the canvas shows a drop target;
dropping an image places it on the page, dropping a `.docx` imports pages, and dropping an `.oxpub`
opens the project.

Image drops target the picture frame under the pointer whether or not it was selected, and select
that frame afterward; unrelated objects layered above it no longer block the target. Stacking
order supports **Bring to Front**, **Bring Forward**, **Send Backward**, and **Send to Back**
(`Home`, `Alt+]`, `Alt+[`, `End`).

The window remembers its last position and size between launches. Closing maximized restores the
maximized state but preserves the last normal window rectangle for when it is unmaximized.

Version 1.6 "Typography & Tables" adds a real **rich-text engine** with threaded/auto-flowing
text frames, linked paragraph styles, character styles and inline style runs, English
hyphenation, and offline **Windows spellcheck** (the built-in Windows Spell Checking service, no
bundled dictionary). It also upgrades tables with **clipboard TSV/CSV paste**, **multi-cell
formatting**, **merge/split cells**, and **auto-fit rows/columns**. Version 1.6.1 makes threaded
editing follow the caret: typing at the end of one linked frame continues in the next linked
frame, and the fit/overset check always uses the whole frame chain. Version 1.8.0 adds
**Publisher-style direct text editing**: click inside a text frame to place the caret at that
character, click its border (or Ctrl+click) to select the frame, double-click to select a word,
and drawing a text frame enters editing immediately. Version 1.9 adds Affinity-inspired layout
controls: artistic frame text with frame-to-text auto-size, Alt-click overlap cycling and
group-member selection, an Interaction & Snapping manager with per-candidate controls, object text
wrap (Square / Tight / Contour / Jump with side and distance controls), and editable Word DOCX
import with a post-import warnings report. Version 1.10 adds Word-compatible **first-line and
hanging indentation**, **Reveal Formatting**, a heading **Navigation** window, **Document
Statistics** and **Formatting Marks (¶)**; the DOCX importer now maps first-line/hanging indents,
anchored-image wrap settings and body PAGE/NUMPAGES fields. Version 1.11 adds document-asset
reliability (missing image links and font-family diagnostics with auto-relink/locate/replace),
vector-PDF table cell wrapping, and a user-visible Undo/Redo History window. Version 1.12 adds
accessibility foundations for images: per-picture **Alt text** and **Decorative** fields, Word
DrawingML `descr`/`title` alt-text import, and a non-blocking "Image Missing Alt Text" preflight
advisory. PDF tagging remains future work. Version 1.13 adds **row-level table pagination**:
split Word tables automatically at import (leading `tblHeader` rows repeated on continuations)
and a native Table inspector command to split a selected table across pages with an explicit
header-row count. Existing table JSON is unchanged. Version 1.14 adds the **Style Manager**
(rename/edit/duplicate/delete/apply paragraph styles with one undo and refreshed linked frames)
and **rich-run previews in the inline text editor** (bold/italic/color/size/decoration per
character run while editing). Version 1.15 adds **based-on paragraph style inheritance** (effective
snapshots, per-field override masks, parent-change propagation to descendants and linked frames,
cycle-safe base changes, and guarded delete/duplicate/load repair). Next-style, character
styles and full WYSIWYG wrap fidelity remain future work. Version 1.16 adds an opt-in **Tagged PDF**
export for the experimental vector path: basic structure tree/marked content, text/table paragraphs,
picture figures with alt text, artifacts for decorative/shape content, document language and
title display preference. It is not PDF/UA (fonts are not embedded; tables gained semantic
`/Table`/`/TR`/`/TH`/`/TD` structure in v1.23).
Version 1.17 adds the **Character Style Manager** (rename/edit tri-state overrides/duplicate/delete/
apply character styles with usage and one undo per edit). Version 1.18 adds **explicit cross-page text
threading**: a story can link through continuation frames on later normal pages, with page-aware
layout, click/caret mapping, preflight, deletion/unlink preservation and PDF/print output. The
command "Continue Story on Next Page" adds a continuation (and a page if needed); text overflow
never creates pages automatically, and sections/spreads remain future work. Version 1.19 adds
persisted table header-row counts and a document-wide **Auto-Paginate Tables** command (Page menu
and Table inspector) that one-click splits all overflowing normal-page tables across pages using
the existing row splitter, with one undo and no continuous reflow. Version 1.20 adds **page-numbering
sections**: section starts with their own format/start/show-on-first-page settings, section-aware
`{#page}`/`{#p}`/`{#serial}` tokens, page-mutation coherence, and section management in the Page
Numbering dialog. Per-section headers/footers/setups, masters and editable spreads remain future
work. Version 1.21 adds opt-in **content-driven table row auto-fit** (`auto_row_heights`): row
heights/frame height follow wrapped 11 pt cell text, merge-aware, refreshed on cell edits, structure
changes, column widths, CSV/paste, Find/Replace and Auto-Paginate; manual row heights are disabled
while on. Existing tables stay on stored heights unless the Table inspector checkbox is enabled.
Version 1.22 adds native **paragraph spacing before/after** on text styles: per-transition vertical
gaps (after + before) in the shared rich/threaded layout, suppressed before the story's first
paragraph/after its last and at new frame/column tops; counted in overflow/auto-size; editable in
Text & Typography and the Paragraph Style Manager, with based-on inheritance overrides. Zero spacing
keeps prior layouts unchanged. Version 1.23 upgrades opt-in **Tagged PDF** with semantic heading
roles (`/H1`..`/H6`, `/Title`, `/Subtitle` from linked paragraph style names) and real
`/Table` → `/TR` → `/TH`/`/TD` structure (row-major, merged-cell spans, empty cells, header-row
selection); it is still not PDF/UA because fonts remain non-embedded. Version 1.24 adds **Next style**
on paragraph styles (a style-definition property, not inherited through Based on) and **Insert →
Next-Style Paragraph (new frame)**: after the selected frame's story it creates a new independent
text frame with the next style (same style if none), selects it and starts inline editing; it reuses
the story-head style and creates one page if the frame does not fit. True per-paragraph styles and
Enter-based next-style inside one frame remain future work. Version 1.25 adds a session-only
**Facing Pages** view in the main canvas: the active page and its facing page are shown side by
side at one scale, the active page stays editable, and clicking the facing preview activates that
page in place. Fit commands fit both pages while the view is on. Cross-page object editing and
editable shared spread objects remain future work. Version 1.26 begins **WYSIWYG inline editing**:
for standalone single-column top-aligned fixed text frames without tokens, tabs, justification or
auto-fit, the editor paints the committed rich layout (hyphenation, wrap obstacles, first-line
indent, paragraph spacing, character runs, alignment, shadow/outline) and its caret/selection/click
geometry follows the same line breaks via a custom egui galley; other frames keep the legacy editor.
Version 1.27 broadens that path to empty frames, Top/Center/Bottom vertical alignment,
justified lines (stretched whitespace glyph/caret geometry) and auto-shrink-to-fit. Threaded
stories, multi-column, tokens/tabs, artistic/no-wrap, overflow and auto-size still fall back.
Version 1.28 extends WYSIWYG to auto-size frames (FitHeight/FitBoth) and artistic/no-wrap frames
when the fitted lines fit; live fitting uses the same natural-size math as the committed auto-size
pass. Threaded stories, tokens/tabs, overflow and stale/out-of-box artistic lines still fall back. Version 1.29
adds **multi-column WYSIWYG editing** for standalone frames:
column-aware click/drag selection, visual Up/Down/Home/End across columns, and keyboard focus
retry/guard fixes so single-click typing and clipboard paste work in the editor. Version 1.30
extends WYSIWYG to **threaded stories**: linked single-column frames use the committed rich layout
and caret for head/continuation editing, with the editor following the caret frame and canvas pan
compensation so context-strip layout changes don't move the page under the pointer. Threaded
multi-column, FitHeight/FitBoth, rotated, token/tab/overflow frames still fall back. Version 1.31
extends threaded WYSIWYG to **per-frame multi-column chains** (1–6 columns, including mixed
1→3/2→3 chains), stored FitHeight/FitBoth modes on linked frames treated as fixed/ignored,
chain-wide column-aware click/drag/selection and keyboard navigation, and anchor switching.
Version 1.32 adds **tab-character WYSIWYG** for eligible standalone/threaded frames (literal tabs
use the committed rich engine's tab advance; typing Tab inserts one literal tab without leaving the
editor). Version 1.33 adds a **vertical overflow scroll viewport** for standalone single-column
WYSIWYG frames: the editor remains clipped to the content box, scrolls internally with the wheel or
caret movement, and keeps caret/click/selection geometry aligned without changing frame geometry.
Version 1.34 extends that viewport to **right-side horizontal overflow** for wide left-aligned
lines (including artistic/no-wrap and FitHeight wide lines): horizontal/Shift+wheel or caret moves
scroll the text within the frame, click/selection/typing stay aligned, and frame geometry is
unchanged. Version 1.34.1 fixes rotated single-frame resize drift: resized geometry is now always
derived from the drag-start rect so the previous frame's rotated x/y can't compound while dragging.
Version 1.35 adds **Swap Images**: with two filled, editable PictureFrames selected, clicking either
in-frame swap icon (or the context-menu command) exchanges their image packages—source, crop,
flips, alt/decorative state, DPI, caption and color mode—while frame geometry and styling stay.
Version 1.36 expands Publisher-style image handling: pointer-aware drop placement, drop-to-fill/replace
rules, default managed copies of external images, multi-file drop creating new frames, displayed-pixel
Copy, Copy Source, and pointer-anchored internal/external paste. Version 1.37 reads PNG/JPEG/TIFF
source DPI metadata for natural new-frame size (96-DPI fallback) and makes Change Picture on a
filled frame use the same crop-reset/alt-clear rules as drop-on-filled. Version 1.38 adds the
copy-vs-link import preference (Assets & Fonts), a **Make Local** command for linked pictures,
automatic collection of app-data clipboard/processed/imported-DOCX images into `<stem>_assets`
when a project is saved, and the linked/local source status in the picture context menu. Version
1.39 adds explicit **Fit Frame to Image**, **Fill Frame with Image**, and **Reset Picture** commands
that clear the crop before fitting or restore the full image placement. Version 1.40 refreshes the
About and Help experience in clear, task-oriented language, removes the built-in starter-template
launchers and the inert printer card from the print layout dialog, pins the dialog's export/close
footer so it stays reachable, and scales Artistic Text font sizes when a frame is resized. Version 1.41
stores projects as compressed ZIP-based `.oxpub` files and embeds images by default, with an
optional link mode and legacy JSON compatibility; the redundant Package Project command was
removed now that a normal save produces one shareable project file. Version 1.42 uses ClearType
subpixel text for Windows page previews and thumbnails (high-DPI print/PDF rasters keep grayscale
AA for print fidelity) and gives Linux a modern system UI font fallback. Application chrome
continues to use epaint's smooth grayscale antialiasing. Version 1.42.1 left-aligns and widens the
Help contents pane so topic names read as a conventional navigation list. Version 1.42.2 makes
the top-level menus scroll within the visible screen at high UI scales, so no command is clipped.
Version 1.42.3 gives the top menu bar a calmer borderless-at-rest treatment and tones down the
document title in the contextual strip. Version 1.42.4 raises the compact UI type scale for better
readability at 100% and adds a 150% UI scale choice. Version 1.42.5 moves positioning to office/SME
publishing, Version 1.42.6 removes obsolete suite wording from documentation and sample content,
Version 1.42.7 removes repeated unsupported-feature disclaimers, and Version 1.43.0 adds the new
application icon for the executable, window and installer. Version 1.44.0 registers `.oxpub` as
a per-user file association, opens a `.oxpub` path passed on the command line/double-click, uses
a larger icon mark, and sets the process priority to Above Normal on Windows. Version 1.45.0 adds
optional BDO, GCash and PayPal donation QR codes under Support Development. Version 1.46.0 adds
a first-run welcome tour and a visible drag-and-drop overlay on the canvas. Version 1.47.0 remembers
the last window position, size, and maximized state. Version 1.47.1 fixes wrapping/clipping in the
About dialog and Help shortcut reference. Version 1.48.0 adds stepwise Bring Forward / Send
Backward ordering and makes image drops target any picture frame under the pointer, even when it
was not selected or is layered under another object. Version 1.49.0 adds the Donationware License.
Version 1.5 "Productivity"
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
- Four layout layers, alignment/distribution, grouping, rotation, picture cropping/flipping.
- **Swap Images (v1.35)**: select exactly two editable, image-filled PictureFrames and click the
  in-frame swap icon (or choose **Swap Images** from the context menu). Image source, crop, flips,
  alt/decorative flags, DPI, caption and color mode exchange while frame geometry, rotation,
  fill/stroke/shadow, text wrap, layer and names stay; one undo step. Missing image references swap
  too and remain visible to preflight. The icon is selection chrome and is not exported.
- **Compressed, self-contained projects (v1.41)**: new `.oxpub` files are ZIP containers with
  compressed document JSON and embedded image assets, one copy per source path. Link mode in
  Assets & Fonts keeps selected external files linked instead. Legacy JSON projects open and are
  migrated on their next save; the separate Package Project command is no longer needed.
- **Publisher-style image import and clipboard (v1.36)**: external images dropped, pasted or
  inserted are copied by default to `<project-stem>_assets` beside a saved project (app-data
  `clipboard_assets` until saved), preserving basenames with `_2`, `_3` collision suffixes.
  A single drop lands at the pointer (clamped to the page), fills an editable empty PictureFrame,
  replaces an editable filled frame's image with crop reset and alt/decorative cleared, or creates
  a new frame above other objects; multiple dropped files always create new offset frames selected
  together under one undo. Internal picture paste creates a new frame at the pointer with original
  crop/rotation/effects/alt, external image paste creates a new frame (or fills a selected empty
  placeholder), Copy publishes displayed crop/flip/color pixels, and **Copy Source** publishes the
  raw source file. Edits are one undo step; rejected files and copy failures leave no snapshot or
  managed file. View → Assets & Fonts has an **Embed images in saved project files** preference (on by default);
  unchecking it links file-based imports to their original paths and leaves them external on save. Linked pictures have a context
  menu **Make Local** command (one undo, source file retained). Link-mode saves still collect images
  in app-data clipboard/processed/imported-DOCX asset folders into `<stem>_assets`; default embedding
  includes images from those folders and other links directly in the project. New-frame natural size reads PNG
  pHYs, JPEG JFIF/EXIF and TIFF source DPI metadata (scalar, fallback 96 DPI); filled-frame
  Change Picture (double-click/Choose Image) resets crop and clears alt/decorative like drop
  replacement. Picture-frame context commands add **Fit Frame to Image** (clear crop and resize the
  frame height to the full image aspect, keeping width/position), **Fill Frame with Image** (centered
  proportional crop, frame geometry unchanged, clamped and reported at extreme aspects), and
  **Reset Picture** (clear crop and both flips and restore the full image extent). See limitations
  for remaining refresh/cache controls and the Picture Frame tool's
  legacy replace behavior.
- **Rotated-frame resize fix (v1.34.1)**: single-frame resizing is now always computed from the
  drag-start geometry, so rotated text/picture frames keep their opposite corner fixed instead of
  drifting while a handle is dragged.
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
  **Cross-page continuation**: Text Flow → **Continue Story on Next Page** appends an empty
  continuation at the end of the selected frame's story on the page after the current last frame,
  creating that page only when it does not exist (it is the only threading page-creation path;
  text overflow never creates pages). Frames may link across normal pages in either direction
  (master↔normal links are rejected; master↔master remains same-page). Layout, wrap obstacles,
  click/caret mapping, inline editing, preflight and both PDF/print paths resolve the whole chain
  page-aware; page N prints only that page's frames. Cross-page stories with `{#page}`/CSV tokens
  expand the token once from the HEAD frame's page for every frame (master stories retain
  per-render-page token expansion). Clicking a later-page continuation opens editing on the head's
  page; the caret does not auto-switch pages while typing. Deleting a head promotes the next
  continuation and moves story text/runs/style/links to it; deleting a continuation reconnects its
  neighbors; deleting the tail clears the previous link. Per-section headers/page setups/masters,
  editable spreads and automatic page flow are still future work.
- **Direct text editing (Publisher-style)**:
  - **Single click inside the text area** of an ungrouped, editable text frame enters inline
    editing with the caret at the clicked character (mapped through the committed rich layout,
    including threaded stories and tokens). Editing an empty frame starts at offset 0; clicking
    the lower empty area of a frame places the caret at the end of that frame's text. Typing with
    the Text tool click/drag creates a frame and immediately enters editing at its start.
  - **The frame border is the object handle.** A 5-pixel band just inside each edge (capped at 30%
    of tiny frames) plus a 4-pixel band just outside the frame on empty canvas selects/moves the
    frame instead of editing; handles resize/rotate as before. Hovering the text area shows an
    I-beam, hovering either border band shows a move cursor and a subtle accent outline.
    **Ctrl+click** inside the text also selects the frame without editing; **Shift+click** keeps
    its existing multi-select behavior; dragging inside a frame while it is not being edited still
    moves it; dragging the border moves it; dragging inside the active editor selects text.
  - **Double-click inside text selects a word** (the first click opens the editor at that
    character, the second click word-selects); it no longer resets the caret to the story end.
    **F2** edits the selected text frame at the story end, and Insert Heading/Body Text still
    start at the end. **Grouped text frames keep the old behavior** (single click selects the
    group; double-click edits at the clicked position); **tables still use double-click** for
    cell editing; pictures and shapes are unchanged.
  - Editing still follows the caret across linked frames, so typing at the end of a frame
    continues in the next/overflowing frame; fit/overset remains chain-wide. A click on a frame's
    last character/below its text keeps the editor in the **clicked** frame while the caret sits
    on that frame's boundary; once typing moves the caret, normal next-frame following resumes.
    Clicking elsewhere in the story that is already being edited (lower empty area, another
    column, another linked frame) repositions the existing caret without restarting the edit.
  - **Rich-run preview while editing**: the inline editor builds its overlay/measure layout from the
    same resolved base + inline character runs as the committed text, so bold/italic/underline/
    strike, font family/size and color show per run while typing. The text string and byte/char
    indices are untouched; runs are rendered only when their sections contiguously tile the raw
    story, otherwise the editor safely falls back to the base style. Token expansion never applies
    raw run offsets to expanded preview text.
  - **WYSIWYG inline layout (v1.26–v1.34 increments)**: for eligible **standalone** and **threaded**
    TextFrame stories that are unrotated and contain no `{#tokens` or placeholder hints, the editor
    paints the committed rich layout as an underlay. Literal tabs are supported: each raw tab maps
    to exactly one hidden glyph using the committed engine's tab advance (the same 4× space epaint
    advance), so caret/click/selection geometry matches, and justified whitespace spans rescale tab
    advances with other whitespace. Pressing Tab inserts one literal `\t` without leaving the editor.
    Multi-column
    frames (1..=6 columns) are included: the editor rect spans all columns and a column-aware
    interaction layer maps clicks/drags/double-click selection, visual Up/Down and Home/End across
    columns (plus Shift variants and Ctrl+Home/End) to the rich rows while typing/Backspace/delete,
    horizontal arrows, clipboard, undo/redo and IME remain native TextEdit behavior. Single-click
    editing queues focus and retries until the TextEdit actually receives it, so typing/clipboard
    paste work immediately; property commits that land on the first editor frame do not cancel it.
    Hyphenation, soft hyphens (including used breaks), wrap obstacles, first-line/hanging indent
    (when it stays in the content box), paragraph spacing, left/center/right/**justified**
    alignment, Top/Center/Bottom vertical alignment, character runs, per-span shadow/outline/
    underline/strike, styled **auto-shrink-to-fit**, **auto-size FitHeight/FitBoth**, **artistic
    no-wrap** (including wide left-aligned lines via the horizontal viewport), and CRLF/empty
    paragraphs all preview as committed. **Empty frames**
    get a synthetic caret row at the correct content x/y (Left/Center/Right, Top/Center/Bottom,
    padding/positive indent); blank underlay and typing work through the same path. A custom egui
    galley maps one hidden row per rich visual line and one glyph per raw character, so TextEdit's
    caret, selection, click/drag, Home/End, Up/Down, IME and undo geometry follows the rich line
    breaks and x/advance positions; justified lines stretch whitespace glyph advances to the rich
    span width, and the underlay is repainted before TextEdit so cursor/selection stay visible.
    For FitHeight/FitBoth, the layouter re-fits the live string with the same natural-size helper as
    the committed auto-size pass so mapped rows use the geometry the next pass will store.
    **Vertical and right-side horizontal overflow** in standalone single-column WYSIWYG frames are
    supported through an internal two-axis scroll viewport clipped exactly to the content box.
    Unshifted wheel scrolls y; a horizontal wheel/trackpad delta or Shift+wheel scrolls x; the page
    stays put when the editor owns that axis, and page pan still works outside the editor. Caret
    movement/typing follows the overflow tail, clicks/selections map through the scrolled x/y rich
    geometry, scrollbars stay hidden, text is never drawn outside the frame, and frame geometry is
    unchanged. Left-side horizontal spill (center/right-aligned over-wide lines, where line.x is
    before the content pad), multi-column/threaded overflow, negative-indent content, rotated/token
    frames, empty frames with obstacles/unusable width, and layouts still failing
    mapping/after-fit checks fall back to the previous egui editor. The underlay may lag a mutation
    by one repaint while TextEdit's galley follows the live string.
  - **Threaded WYSIWYG (v1.30/v1.31)**: when every frame in a linked story is an unrotated
    TextFrame (1..=6 columns per frame, including mixed chains such as 1→3 or 2→3) with
    non-negative first-line indent, finite positive geometry, no tokens/placeholders and all
    frames' rich lines fit their content boxes (literal tabs are supported), editing uses the
    committed layout for the entire
    chain. Stored FitHeight/FitBoth modes on linked frames are ignored as fixed by the threaded
    engine and are accepted. All frames' rows (with per-frame column geometry) are mapped into one
    custom galley; only the active anchor frame's columns are painted under the editor (other
    frames remain normally rendered); the anchor follows typing across frames. Empty continuation
    frames are allowed; chains may include 2+ frames. Runs/justification/hyphenation/obstacles/
    paragraph spacing/vertical alignment work per frame when mapping is lossless. The column-aware
    overlay is clipped to the anchor frame's full content height and maps clicks/drags/double/
    triple selection and Up/Down/Home/End (plus Ctrl/Shift) across columns and story frames;
    clicking another story frame re-anchors. Same-page typing that spills into a continuation moves
    the anchor and continues; cross-page chains keep the existing page-navigation policy (typing
    does not auto-navigate pages; opening a later-page continuation edits the story head on its
    page). Threaded tokens/placeholders, rotation, negative hanging indent, invalid column
    counts/widths, unsafe geometry, overflow/overset, empty frames with obstacles and mapping
    failures fall back. Cross-frame pointer-drag/Shift-click selection is not part of the overlay
    (only the active anchor's columns); keyboard navigation can cross frames. Canvas pan is
    compensated when a changing top context strip moves the canvas origin, so the page does not
    move under the pointer across selection/edit transitions.
  - **Undo stays clean while browsing text**: clicking text only captures a pending undo base;
    it is pushed on the first real mutation (typing or placeholder clearing), so clicking through
    unedited frames does not fill the undo history. Creating a text frame pushes one snapshot for
    the frame and defers a second (empty-frame) base, so Undo first removes typed text and a second
    Undo removes the frame.
- **Artistic text & auto-size (Affinity-inspired)**: Insert → Artistic Text creates a heading/caption
  that does not wrap and grows/shrinks with its content. Any text frame can switch between **Frame
  text** and **Artistic** in Inspector → Text & Typography, and choose **Fixed frame size**, **Fit
  frame height to text**, or **Fit frame to text (W & H)**. The canvas applies auto-size every idle
  frame (skipped mid-drag) so the frame follows typing, style changes and wrapping; **Fit text to
  frame (shrink font)** remains the separate auto-shrink option. Auto-size and Artistic apply to
  standalone frames; linked stories keep their geometry (the stored preference returns if
  unlinked). Dragging a standalone Artistic Text frame's handles scales its base font size
  proportionally with the frame (corner/edge handles stay proportional); multi-selection resize
  scales artistic fonts by the geometric mean of the resize. Fit frame height keeps the width and
  wraps; Fit both measures the natural unwrapped size (explicit newlines only).
- **Word-style first-line / hanging indentation**: Inspector → Text & Typography → **First-line
  indent** (signed points). Positive values indent the first wrapped line of every explicit
  paragraph to the right of the frame's normal content-left; negative values create a **hanging
  indent** whose first line extends left (clamped to the frame/column edge in column 0). Continuation
  lines start at the normal left edge; columns, wrap obstacles, hyphenation, alignment/justification,
  auto-size, linked stories and click mapping all use the shifted interval. A non-zero value routes
  the frame through the rich layout; zero preserves the historical path exactly. The Word DOCX
  importer now maps `w:firstLine`/`w:hanging` instead of warning, using left padding for hanging
  indents so subsequent lines stay aligned. While inline editing, **Tab inserts a literal tab/indent
  at the caret** (Publisher/Word behavior); table cells keep Tab-to-next-cell and Ctrl+Tab switches
  document tabs. Custom tab stops are not yet supported.
- **Word-style diagnostics and navigation**: **View → Show Formatting Marks (¶)** overlays pilcrows
  at paragraph ends (and middle dots for spaces/tabs in rich text) on the pasteboard only—never
  printed/exported. **Inspector → Reveal Formatting** shows the linked paragraph style, resolved
  font/colour/alignment, direct overrides versus the style snapshot, inline-run/column/inset/
  auto-size/artistic/wrap details and the first-line indent. **View → Navigation…** lists headings
  inferred from Heading 1–6/Title/Subtitle paragraph styles (with a bold/large-type fallback) and
  jumps to the page/frame on click. **View → Document Statistics…** reports pages, frames, tables,
  pictures, shapes, words and characters for normal pages.
- **Assets & Fonts diagnostics** (`View → Assets & Fonts…`): lists missing image files across
  the master and all pages (placeholders without a path are skipped) and missing font families
  used by frame base styles, paragraph style definitions and character-style overlays. Missing
  images can be auto-relinked when a unique same-name file exists in the project folder,
  `<stem>_assets`, or the app-data clipboard/processed/imported-DOCX asset folders; ambiguous
  candidates are reported rather than guessed. A per-row **Locate…** updates one frame with an
  undo step. Opening a project auto-relinks unique matches before the saved baseline is recorded
  (so a successful repair does not make the file dirty). Missing fonts are replaced explicitly:
  choose an installed family and Apply Replacement rewrites every affected frame paragraph style
  and character-style override while preserving all other properties, with one undo step.
- **History window** (`View → History…`): shows earlier undo states, the current state and later
  redo states for the active tab with page/object summaries; clicking a state jumps through the
  normal undo/redo path, so view state, preflight invalidation and selection cleanup stay
  consistent. Up to 40 states are retained; this is session/tab history, not persisted named
  versions and action names are not stored.
- **Picture accessibility foundations**: the Picture Properties inspector has an **Accessibility**
  section with **Alt text** and **Decorative image (no alt text required)**. Alt text is preserved
  when an image is marked decorative (the field is disabled, not erased). The Word DOCX importer
  maps DrawingML `wp:docPr/@descr` (Alt Text Description) or, when that is blank, `@title` to Alt
  text; it never falls back to filenames/captions. Preflight adds an informational, non-blocking
  **Image Missing Alt Text** advisory for real images (image path present, not decorative, alt
  empty/whitespace) on pages and master. New `PictureFrame` fields `alt_text` and `decorative` are
  optional JSON fields omitted at defaults, so a v1.11 document’s serialized baseline is unchanged.
  Tagged PDF, PDF `/Alt`/`/Lang`, VML-picture alt mapping and multi-selection alt propagation are
  not implemented yet.
- **Overlapping objects & group selection**: **Alt+click** cycles through objects/overlapping
  objects under the pointer (groups count as one unit) and shows an outline of the next target;
  the status bar reports `n/total`. **Ctrl+click** a grouped object selects that member for
  property editing without breaking the group; when **Auto-select objects inside groups** is on
  (View → Interaction & Snapping…), a plain click selects the member too. Dragging a selected
  member still moves the whole group, and Shift+click keeps group multi-select.
- **Interaction & Snapping manager** (View → Interaction & Snapping…): a master Magnetic Snapping
  switch plus per-candidate toggles for Page edges, Page centres, Margins, Column & row layout
  guides, Ruler guides, Alignment grid, Object edges and Object centres, and a screen-pixel snap
  threshold slider. Settings persist in app data. Guide creation snaps with the same candidates;
  snapping to the alignment grid is independent of whether the grid is painted, while guide
  candidates are only active when their guide layer is visible. Move drags show live snapped guide
  lines for the active target.
- **Page numbering & sections**: Insert → Format Page Numbers… and Page → Format Page Numbers &
  Sections… manage a page-number format (`{#page}`/`{#p}`/`{#serial}`) and **Start New Section
  Here** / **Remove Section Start Here**. Sections are stored by stable page ID and validated on
  load/save; each section has its own format, starting number and show-on-first-page setting, so
  numbering can restart or switch styles mid-document. Page insert/duplicate/delete/reorder keeps
  section anchors coherent (a deleted start page transfers the section to the first surviving page
  of its old range; Page 1 always has the first section). `{#total}` remains total document pages;
  `{#serial}` is the formatted section page number and is never suppressed. With no sections,
  document-wide page numbering retains the legacy behavior. Headers/footers and page setups remain
  single-master/global; per-section masters, editable spreads and full multi-section page setups
  are not implemented.
- **Object text wrap**: any selected picture, shape, text frame or table can become a wrap obstacle
  via Inspector → Text Wrap. Modes: **Square** (bounds), **Tight** (ellipse/circle silhouette where
  applicable, otherwise bounds), **Contour** (ellipse/circle outline approximation; images/frames
  fall back to bounds) and **Jump** (text skips the object's vertical band). Sides: Both Sides,
  Left Side, Right Side or Largest Gap, with independent top/bottom/left/right distances. Text
  frames on the same page flow around visible obstacles through the shared rich/threaded layout, so
  canvas, preflight and PDF export agree; a story never wraps around itself or its own frames.
- **Editable Word DOCX import**: File → Import Word Document (.docx)… or drag-drop a `.docx` file
  creates a new editable tab (treated as unsaved work). Imports paragraphs, heading/body styles,
  direct character formatting, alignment, spacing, left/right **and first-line/hanging indents**,
  tables (cell text/runs, merged cells, shading, borders, widths/heights), inline/anchored images
  (extracted as assets), page size/margins, page and section breaks, and headers/footers where
  practical. Anchored pictures now map Word wrap modes to native **TextWrapSettings** (Square /
  Tight / Contour / Jump; sides and distances; Tight/Through silhouettes approximated by
  bounds/ellipse), and top-level body **PAGE/NUMPAGES** fields become editable `{#page}`/`{#total}`
  tokens. Unsupported or approximated Word features (tab stops, keep/widow controls, table styles,
  exact tight/through contours and image alpha, etc.) are listed in the post-import **Word Import
  Report** rather than silently dropped.
- **Frame-following story editing**: while editing a threaded story, the inline editor follows the
  caret into whichever linked frame holds it. Typing that fills the current frame continues in
  the next linked frame automatically (caret and editor jump forward with the text); editing
  mid-story keeps the caret in that frame and reflows later frames. Fit/overset stays chain-wide,
  so a story is not overset while any linked frame still has room.
- **Linked paragraph styles & character styles**: save the primary text frame's typography as a
  named paragraph style, apply it to selected story heads, update linked frames by saving under
  the same name, or detach/delete it. Add starter character styles (Strong, Emphasis, Underline,
  Accent, Strong Accent), capture a selection's formatting as a new character style, and
  apply/clear inline style runs to selected text. Character runs follow typing, replacements and
  pasted content, stay aligned to UTF-8 character boundaries, and travel in `.oxpub`/templates.
  **Style Manager** (Paragraph Styles → Manage Styles…, also View → Style Manager…): lists paragraph
  styles with frame/page/master usage counts; select one to stage a new name and typography
  (font, size, color, bold/italic/underline/strike, line height, auto-shrink, alignment, outline
  and shadow except shadow blur), then Rename / Apply Changes update the definition and every
  linked frame in one undo step. Duplicate, Apply to Selection, Update from Selection and Delete
  reuse the existing link/unlink behavior. Name collisions, empty names, the 128-style cap and
  no-op edits are rejected without a snapshot. **Next style** (v1.24) is a style-definition property
  (not inherited through Based on; self allowed; dangling refs cleared by repair/delete) used by
  **Insert → Next-Style Paragraph (new frame)** and the Text & Typography / Text Flow buttons. The
  command resolves the story head's style, creates one independent empty frame after the story's
  last frame with the next style (or same style if none), starts inline editing, and inserts one
  page if it does not fit; it does not add an in-frame paragraph or auto-thread the new frame.
  **Based on** inheritance: the Style Manager can link a style to another paragraph style via a
  None/eligible-parent chooser. Effective values are stored in the style snapshot; a per-field
  override mask records what the child changed, so editing the parent propagates every non-
  overridden field through children/grandchildren and refreshes their linked frames (runs and
  frame-only properties such as indent/columns/hyphenation/padding preserved). Setting a child
  field equal to its parent clears that field's override; changing the base is cycle-safe and
  preserves the current look by marking differing fields as overrides; detaching clears the mask.
  Deleting a parent detaches direct children with their current effective look, grandchildren stay
  attached to those children, and Duplicate produces a standalone copy. `shadow` is one override
  unit. **Character Style Manager** (Character Styles → Manage Character Styles…, also View →
  Character Style Manager…): lists character styles with run/frame/page/master usage; the selected
  style has a staged name and tri-state overrides for font family/size/color/bold/italic/underline/
  strikethrough (Inherit = no override, On/Off = explicit Some(true/false); clearing a checkbox
  returns to inherit). Rename / Apply Changes / Duplicate / Delete use one undo per actual change;
  Apply to Selection reuses the existing text-selection path. Runs reference style IDs, so editing
  a definition refreshes all uses without rewriting frames. No Update from Selection for character
  styles; name collisions, empty names, the 64-style cap and no-ops are rejected without changing
  the document. **Paragraph spacing** (`space_before_pt`/`space_after_pt` on TextStyle, default 0)
  adds after+next-before vertical gaps at paragraph transitions inside a story; enabled in the
  Text & Typography inspector and Paragraph Style Manager; gaps count toward overflow, columns,
  frames and auto-size, but are suppressed before the first paragraph, after the last and at
  frame/column tops. Next style is implemented as a frame-based command above; true per-paragraph
  styles, Enter-based next-style, keep-with-next/together, widows/orphans, custom tab stops and
  table/object styles are not implemented yet. Word DOCX `basedOn` chains and Word paragraph
  spacing mapping remain flattened/frame-placement-based rather than mapped onto these fields.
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
  and vector PDF export. **Table pagination:** Word import splits overflowing tables by row at
  page/column boundaries and repeats leading `tblHeader` rows; Table elements now persist an
  optional `header_rows` count (0 on legacy files; leading Word header count imported). The Table
  inspector edits **Header rows to repeat** and offers **Split Table Across Pages** for an explicit
  one-time split of the selected table; **Page → Auto-Paginate Tables** (also Table inspector →
  Pagination → Auto-Paginate All Tables) scans all normal pages, splits overflowing tables with
  their persisted header counts and moves single-fragment tables, with one undo for the whole
  command and skipped/unfixable/limit cases reported. Fragments are ordinary Table elements
  storing the effective header count they contain; a later split of a continuation repeats its
  own stored headers once (no double repetition).
  **Auto-fit rows to content** (Table inspector Row Heights; persisted `auto_row_heights`, default
  false/omitted on legacy files): row heights and frame height follow wrapped 11 pt cell text using
  the shared layout estimate, including merged-cell spanned widths and vertical-merge row-height
  deficits. Enabling recalculates immediately; cell edits, structure changes, column widths,
  CSV/paste, Find & Replace/spellcheck edits and Auto-Paginate Tables refresh them. Manual frame/
  row heights are disabled while auto mode is on; disabling keeps current heights. Auto-Paginate
  Tables uses content heights for auto-mode tables during planning/splitting (report notes tables
  resized); legacy tables keep stored heights.
- **Snippets & Custom Templates** (File/Insert → Templates & Snippets…): save the current
  selection as a reusable snippet (relative positions, groups and fresh IDs on insert), save the
  current document as a named template (also listed under File → New from Custom Template), and delete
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
- **Facing Pages** main-canvas view (View menu; session-only): shows the active page and its facing
  page side by side at the same zoom (pages pair 1&2, 3&4, … using the Spread Preview pairing), with
  a 24 pt gap and a cached 96-DPI preview of the facing page. The active page remains fully
  editable; clicking the facing page activates it in place (pan compensation keeps the pair
  visually stable) and clears selection/editors. Fit Page/Fit to Window becomes **Fit Spread**
  while on and centers both pages plus the gap; an unpaired final page shows a "No facing page"
  placeholder. Hidden while editing the master page; preview textures refresh by page-content hash
  and are pruned/cleared when unused.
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
cargo test                              # 730 unit tests at the time of writing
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

- `.oxpub` is a compressed ZIP container with a `document.json` (same schema and `schema_version`);
  legacy plain-JSON files load through `serde(default)` and legacy page-range buffers are
  converted. New v1.3 fields and `Booklet` are not understood by pre-1.3 builds, and older builds
  cannot open the new compressed container. Embedded images are extracted to an app-data cache for
  display and re-embedded on save.
- On open the document is validated/repaired (finite numbers, unique IDs and groups, tables,
  layers/guides, element/table/crop bounds). `validate_for_save` runs before every write. External
  clipboard JSON for `LayoutElement`/arrays is sanitized: values are finite-checked and clamped,
  table/crop/column invariants are enforced, unknown layers are mapped, and >512 tables, >1000
  elements or non-finite values are rejected.
- Saves, autosaves, PDFs, batch files and diagnostics are written atomically where the destination
  is a file (temp sibling + sync + rename).
- Installing registers `.oxpub` for the current user (`HKCU\Software\Classes`) and opens the
  selected file through `oxide-studio-publisher.exe "%1"`. Double-clicking or **Open with** opens
  it as a project; the app also accepts a `.oxpub` path as its command-line argument. Uninstall
  removes the association. On Windows the process runs at **Above Normal** priority.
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
- **Tagged PDF (experimental)** (Print Setup; auto-enables Vector PDF): adds a structure tree
  and marked content (`/StructTreeRoot` → `/Document` → per-page `/Sect`), `/MarkInfo`, `/Tabs /S`,
  page `/StructParents` + `/ParentTree`, a PDF language (`/Lang`; default `en-US`, editable in
  Print Setup) and `/ViewerPreferences /DisplayDocTitle`. Linked paragraph styles named
  Heading 1-6/Title/Subtitle become `/H1`..`/H6`/`/Title`/`/Subtitle`; ordinary text is `/P`.
  A Table becomes `/Table` → `/TR` → `/TH` or `/TD` in row-major order (merged origin cells carry
  `/RowSpan`/`/ColSpan`, covered cells are omitted, empty cells still get structure/MCID, fully
  covered rows still get a `/TR`). Header cells use persisted `header_rows`, falling back to a
  header fill on row 1 when no count is persisted. Non-decorative pictures are `/Figure` with
  `/Alt` from their Alt text; decorative pictures, shapes, crop marks and table outer borders are
  artifacts. Reading order is paint order (master content then page elements). Tagged output is
  single-page vector only (N-up/Booklet rejected). It is **not PDF/UA**: fonts remain base-14 and
  are not embedded, heading detection is style-name-only (based-on/custom names/bold/size are not
  used), there are no table `/Scope`/`/Headers`/`/Summary` or thead/tbody grouping, no
  heading/list roles beyond the style-name rule, pictures with empty alt are figures without
  `/Alt`, and there is no user-controlled reading order/accessibility checker beyond missing-alt.
  Default untagged raster/vector output is unchanged.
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

- **Shared layout, now partially WYSIWYG in the editor.** The inline editor uses the committed rich
  line breaks and geometry for the v1.26 eligible subset (see above), but the other frames still
  use egui wrapping and the legacy editor; exports remain non-pixel-identical. Canvas, preflight and both PDF exporters share
  the rich/threaded story engine for frames with character runs, hyphenation or flow links, and
  the legacy `text_layout` core for plain single frames. Each backend uses different font metrics
  (egui, approx, GDI+, base-14), so line breaks and fitted sizes can differ near boundaries. Raster
  rich text is drawn span-by-span, so measured-versus-rendered word gaps can be wider than on
  canvas; vector export substitutes base-14 fonts and turns unsupported WinAnsi glyphs into `?`.
  Table cell text wraps in canvas, raster PDF and (since v1.11) vector PDF. The vector path uses
  a 10 pt base-14 estimate and centers multi-line blocks while canvas top-aligns, so line breaks
  and vertical placement can differ. Legacy tables use stored row heights (manual Auto-fit Rows
  stays available); an opt-in Table inspector **Auto-fit rows to content** mode recalculates
  content-driven heights and frame height on edits. Table pagination still produces explicit
  fragments: Word import splits overflowing tables and repeats detected header rows; the per-table
  command and document-wide Auto-Paginate Tables use stored heights for legacy tables and effective
  content heights for auto-mode tables. There is no continuous reflow after later edits and no
  merging/shrinking when rows later fit; auto mode does not create/move pages itself.
- **Typography & table scope (v1.6).** These are intentionally focused implementations:
  - **Paragraph styles** are linked to story heads through `paragraph_style_id`. Saving a style
    updates linked frames; continuation frames always follow their head frame, so applying a
    paragraph style to a continuation is not offered (select the head). Style definitions are
    `TextStyle` snapshots with optional based-on inheritance and per-field override masks (v1.15);
    true per-paragraph styles and nested/object styles are not implemented (Next style exists as a
    frame-based command; v1.24), and deleting a style unlinks its
    frames. **Character styles** override the seven character fields (family, size, colour, bold,
    italic, underline, strikethrough) and are stored as UTF-8 byte-range runs on the story head;
    runs follow typing, Find/Replace and spellcheck edits. A text selection remains usable for
    Inspector Apply/Capture after the inline editor closes; changing another selection or the text
    clears/invalidates it. The Character Style Manager can rename/edit tri-state overrides/
    duplicate/delete/apply existing character styles; there is no character-style Update from
    Selection, and runs are repaired (clipped/last-wins) rather than rejected. Paragraph styles can
    be renamed/edited/duplicated/inherited via the Style Manager; native paragraph spacing exists
    (v1.22); shadow blur is preserved rather than editable; keep-with-next/together, widow/orphan
    control, tab stops and table/object styles remain future work.
  - **Threaded frames** can link explicit continuation frames across normal pages (v1.18) or be
    created same-page by selecting frames in top-to-bottom/left-to-right order; the story lives on
    the head frame. A continuation frame must have empty text/runs. Flow links may join normal-page
    frames on any pages, or master-page frames with other master-page frames (never master↔normal);
    repair clears dangling/non-text/self/non-mutual links and breaks cycles. **Continue Story on
    Next Page** appends a continuation and creates a page only if the next page is absent; text
    overflow itself never creates pages. Unlink clears the whole chain; deleting a head promotes
    the next continuation and moves story text/runs/style/paragraph-style/hyphenation links to it;
    deleting a continuation reconnects neighbors; deleting the tail clears the previous link.
    Cross-page stories expand `{#page}`/CSV tokens once from the head page for every frame; master
    stories keep per-render-page expansion. There is no automatic caret page-switch while typing,
    no automatic page flow on overflow, and no per-section headers/page setups/masters or editable
    spreads yet (page-numbering sections are supported since v1.20).
  - **Frame-following inline editing** maps the caret's raw story byte offset to the linked frame
    that holds it and anchors the editor there; at end-of-story the editor follows the last frame
    that contains text, so typing crosses into the next frame as soon as the prior one is full.
    Stories containing `{#token}` placeholders stay anchored in the head frame because
    rich-layout offsets are into expanded text. Standalone eligible frames now use the v1.26
    WYSIWYG rich underlay/custom galley; threaded stories, columns != 1, justified/auto-size/
    auto-shrink/centered-or-bottom-aligned/rotated/empty/token/tab frames still use egui's plain
    wrapping with one line height. In those fallback cases hyphenation, wrap obstacles, columns
    and first-line/hanging indents are not previewed, so the overlay can briefly show a boundary
    line twice; the committed layout is exact. Run styling falls back to the base style for the
    one layout pass in which the string mutates and for token-expanded text; auto-fit editor
    geometry still derives from the base-only fallback preview. For a cross-page story, clicking or
    F2-editing a later-page continuation switches to and edits the story head's page; typing at the
    end still spills into continuations but the view does not automatically follow across pages.
  - **Direct text editing** is a click-to-edit gesture: the caret offset is mapped from the
    committed rich layout. For the v1.26 eligible WYSIWYG subset the editor's caret sits on the
    clicked rich-layout glyph; fallback frames still wrap with egui text and fixed line height, so
    on styled or unequal-width fallback stories the caret may sit near—not pixel-identically on—the
    clicked glyph while editing. The committed layout is exact. Rotated text frames open an upright edit
    card; multi-column frames still use a single-column editor overlay (a click in column 2 can
    seed a caret that is clipped in the overlay); a click in the empty/rotated continuation of a
    thread falls back to the last frame with lines or the story head. Grouped frames select the
    group on single click and need a double-click to edit; the grouped double-click enters at the
    clicked offset but does not preselect the clicked word (the normal ungrouped double-click
    selects the word). The frame-select border is a 5 px inside band plus a 4 px outside band on
    empty canvas; while editing, the TextEdit covers the frame's inside band, so use the outside
    band, click elsewhere, or press Esc to leave editing, and exit editing before dragging handles
    that lie underneath the editor. Ctrl+click selects only when the click is not already owned by
    the active editor. Very small selected frames can be mostly covered by their 14 px handles;
    double-click still opens the editor. Caret seeding uses "prefer next row" for non-end offsets,
    so a click just right of a wrapped row can show the caret at the start of the next row. A
    click-through with no typing pushes no undo snapshot; the pending base is pushed on the first
    text mutation or placeholder clear. Creating a text frame pushes one creation snapshot and
    defers the empty-frame base, so Undo first reverts typed text and a second Undo removes the
    frame; Escape without typing leaves a single Undo that removes the frame.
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
  - **v1.9 layout additions**:
    - **Artistic text & auto-size** apply to standalone single-frame stories only; linked frames
      ignore them (the stored setting returns if unlinked). The auto-size pass runs before canvas
      layout on idle frames and is skipped mid-drag, so manually resizing an auto-size frame snaps
      back to the fitted size on the next idle frame—switch it to Fixed to resize freely. Fit frame
      height wraps at the current width; Fit frame to text (W & H) measures natural unwrapped
      lines and can become very wide (multi-column FitBoth multiplies the natural width by the
      column count). The inline editor overlay now previews character runs but still uses the
      legacy egui wrap/line-height path, and the dimmed master-page underlay still uses the plain
      layout path, so no-wrap/rich wraps may differ there while editing or peeking at master items;
      committed page layout and export use the rich path. Extreme text beyond the
      model's 100,000 pt dimension cap or the engine's 20,000-line cap can still overflow/truncate.
    - **Overlap cycling / group members**: Alt+click cycles visible editable objects (groups count
      as one unit unless Auto-select inside groups is on) and clears a prior text edit; Alt+click
      inside the active TextEdit belongs to the editor. Ctrl+click/Auto-select leaf-selects a
      member for property editing, but dragging or resizing still transforms the whole group and
      multi-object Inspector edits keep their existing primary-only group behavior. Alt+click does
      not drag-duplicate or cycle locked/hidden objects. Plain group selection and Shift+click
      group behavior are unchanged when Auto-select is off (the default).
    - **Snapping manager**: the candidate toggles apply to object move drags and new guide
      placement, not resize-handle snapping (which uses guides/page/margins as before); guide
      candidates are active only while their layer is visible, the alignment grid can snap while
      hidden, and the threshold is measured in screen pixels. Snap settings are global app
      preferences (not per-document), and there is no profile/import-export yet.
    - **Text wrap** is a line-level rectangular/ellipse approximation: Square uses bounds, Tight
      uses an Ellipse/Circle chord where applicable (otherwise bounds), Contour uses the
      Ellipse/Circle outline and falls back to bounds for images, frames and other shapes (image
      alpha is not sampled), and Jump skips the obstacle's vertical band. Distances expand the
      obstacle; sides, Largest Gap and multiple obstacles are supported. Both Sides makes both
      available intervals eligible per line and alignment (or Largest Gap) picks one, rather than
      filling two independent text columns around the object in the same line. A story never wraps
      around itself or its own frames; obstacles are collected on the same page/master and require
      a visible layer. The inline editor overlay previews character runs but not wrap obstacles,
      columns or hyphenation, and table cell text wraps with per-backend text estimates. PDF export,
      preflight and canvas share the wrapped layout.
    - **v1.10 Word-compatibility additions**:
      - **First-line / hanging indent** is signed on each TextFrame and applied to the first wrapped
        line of every explicit paragraph. Positive values reduce the first line's interval; hanging
        values extend it left, clamped to frame-local 0 in column 0 (later columns clamp to their
        own left edge, so a hanging line cannot enter the gutter). Continuation lines use the
        normal column left. Threaded stories use each frame's own value (a paragraph whose first
        line lands in a continuation frame uses that frame's indent, not the head's). The model
        clamps the stored value to ±1,000 pt; the rich engine sanitizes non-finite values. Native
        paragraph Space before/Space after exist (v1.22) between paragraphs of a story; tab stops,
        keep-with-next/keep-together, widow/orphan control and per-paragraph styles remain
        unimplemented because frames are independent objects, not a fully paginated Word paragraph
        flow.
        The inline editor's Tab inserts a literal `\t` which the layout treats as whitespace with a
        measured width; it is not a smart tab that jumps to the next custom/default tab stop, and
        Shift+Tab/backtab and the Inspector's Content multiline field keep normal focus behavior.
        The DOCX importer still expands Word tabs to four spaces because those files may carry
        custom tab stops.
      - **Formatting Marks** is a viewport-only diagnostic: paragraph pilcrows are shown in rich and
        legacy main-canvas text (space/tab dots only in rich text because legacy lines expose one
        pre-measured string), and nothing is exported or painted in the inline editor/dimmed master
        underlay. **Reveal Formatting** describes the linked paragraph style and direct overrides
        but does not compare every internal layout decision (e.g. hyphenation/justify flags).
        **Navigation** infers headings from named paragraph styles or bold/large text; untagged
        body text is not listed, and continuation frames/empty frames are skipped. **Document
        Statistics** covers normal pages only (not master items) and counts tokens as text; it is
        not a Word-style per-section/selection count.
    - **Word DOCX import** is a structural editable conversion, not a byte-for-byte Word layout
      clone: paragraphs become independent editable text frames (paragraph styles/direct formatting
      and runs are preserved where our model has equivalents), tables are reconstructed with
      merges/shading/formats, images are extracted as assets, and page size/margins/page breaks
      drive page creation. First-line/hanging indents and anchored-image wrap settings are now
      mapped to native fields (Tight/Through wrap silhouettes still fall back to bounds/ellipse),
      and top-level body PAGE/NUMPAGES fields become tokens. Word-only layout features (tab stops,
      keep/widow controls, table styles, true image-alpha contour wrap, text boxes/shapes,
      footnotes, SmartArt/charts, equations, precise section columns and some header/footer
      constructs) are approximated or skipped and listed in the Word Import Report. Line breaks use
      the approximate measurer; paragraph frames are fixed-height estimates and independent, so
      editing one paragraph does not reflow later paragraphs/pages automatically—expect to adjust
      pagination after import. The paragraph-height estimate does not include the new first-line
      indent, so an extreme positive indent can add a wrapped line beyond the estimated height;
      tables never split across pages and a tall table can overflow; only the final section's page
      setup and non-differing default headers/footers are represented; footnotes/endnotes are
      appended as plain text; image crop/rotation/alpha and inline-image paragraph splitting are
      not preserved. Body PAGE/NUMPAGES mapping only applies to top-level fields with an empty or
      ASCII-digit cached result; SECTIONPAGES, non-numeric/roman results, table-cell fields and
      nested fields stay cached. Source DOCX files are never modified; media extracts to
      `<stem>_docx_assets` beside the source. If that folder cannot be created, embedded images are
      skipped and reported as a warning rather than failing the import.
  - **v1.11 asset/history additions**:
    - **Missing-image auto-relink** is filename-based and deliberately conservative: it scans the
      project folder and `<stem>_assets` non-recursively plus the app-data clipboard/processed/
      imported-DOCX asset roots (one level for DOCX imports). It does not walk arbitrary
      subfolders, a unique same-name file can still be the wrong asset, and automatic relinking on
      open has no undo entry because it primes the saved baseline. Manual Locate and font
      replacement are single undo steps. Hidden/locked pictures are checked as references.
      **Font availability** uses the installed family cache and exact trimmed names, so a case-only
      mismatch can appear as missing; table cell formatting is intentionally not rewritten.
      Neither fonts nor images are embedded by normal Save—the existing portable packaging command
      copies images, and fonts remain external.
    - **History** exposes the existing undo/redo snapshot stacks (up to 40 states) with page/object
      summaries; action names are not stored, states are not persisted as named versions, and
      snapshots are per-tab/session. Jumping replays the normal undo/redo path (so it can take a
      moment for multi-step jumps) rather than restoring a named version.
    - **Vector PDF table cells** now wrap using base-14 width estimates, 10 pt type and a centered
      multi-line block; canvas uses 11 pt Segoe UI and top alignment, and raster uses GDI+. Line
      breaks/vertical placement can therefore differ by backend, explicit newlines now render as
      multiple lines in vector PDF, and row heights still do not auto-grow.
  - **v1.12 accessibility foundations**:
    - Alt text/decorative state are editing and preflight features only; **PDF output is not
      tagged**, has no structure tree/reading order, no PDF `/Alt` or `/Lang`, and raster PDFs
      remain page images. An accessibility advisory therefore does not make exported PDFs
      accessible. DOCX alt mapping covers DrawingML `descr`/`title` only; legacy VML pictures get
      empty alt. Alt/decorative edits are primary-only under multi-selection, and watermarks/new
      images start non-decorative with empty alt. Preflight reports missing alt as Info and only
      when the picture has a real image path, is not decorative, and its alt is empty/whitespace.
  - **v1.13 table pagination**:
    - DOCX import splits overflowing tables automatically, but only at Word page/column flow
      boundaries and with repeated leading `tblHeader` rows. The native **Split Table Across Pages**
      command is an explicit one-time operation: legacy tables use stored row heights (run
      Auto-fit Rows first for content-accurate heights); auto-mode tables use content-fit heights.
      It inserts continuation pages after the source page, does not reflow other objects
      or reuse later pages, and leaves page labels unrenumbered. Repeated header rows are independent table rows—editing a header on one
      fragment does not update its copies. Header counts are now persisted (`header_rows`, v1.19);
      a fragment stores the effective count it contains so a later split does not double-repeat.
      Later edits still do not auto-reflow.
    - Vertical merge groups are kept together when they fit a page; groups taller than a page are
      cut with a warning and the merge origin text/format copied into the continuation. Merges
      crossing header/body boundaries are clipped with a warning. All-header tables are split with
      zero repeated headers. Header and single rows taller than a page are best-effort and can
      overflow. Continuation fragments are not in the first fragment's group. Alt-row stripe phase
      can shift on native fragments because renderers stripe by local row parity; DOCX imports have
      no table fills. Table text wrap metrics still differ between canvas/raster/vector PDF. Rows
      auto-grow/shrink after content edits only when the per-table auto-fit mode is enabled
      (v1.21); legacy tables keep stored heights and Auto-fit Rows remains manual.
  - **v1.14 style-manager and editor-preview limits**:
    - **Style Manager** edits named paragraph style definitions only: based-on inheritance,
      the Character Style Manager and a frame-based Next style exist, but true per-paragraph
      next-style, table/object styles and keep/widow/tab controls do not. Name/definition/base
      edits are staged and applied with one undo; shadow blur is preserved rather than editable;
      deletion is immediate (undoable) with no confirmation dialog.
      Usage counts include linked frames on pages/master; the manager does not rewrite frames that
      were detached or carry direct overrides. Changing a style uses the existing resolved
      `TextStyle`; all other style fields and runs are preserved.
    - **Inline editor limits (v1.14 → v1.26 first WYSIWYG increment)**: the v1.26 rich-underlay/
      custom-galley path covers only standalone, single-frame, single-column, top-aligned, Fixed,
      unrotated, non-token, non-tab, non-justified, non-auto-shrink/non-artistic frames whose
      non-empty lines fit the content box; there editing text/caret/selection follows rich layout
      (hyphenation, wrap obstacles, first-line/hanging indent, paragraph spacing, runs, alignment,
      shadow/outline). Other frames keep egui wrapping and a fixed line height, so hyphenation, wrap
      obstacles, columns, no-wrap/artistic, auto-fit and first-line/hanging indents are not
      previewed there; token stories keep raw anchors. The WYSIWYG underlay lags one mutation by one
      repaint; an empty story falls back; a per-string fallback inside the layouter hides text for
      that pass; formatting marks aren't painted while editing. On fallback/mutation passes styling
      can drop to base. Visible editor shadow/outline on the fallback path still uses the previous
      measure galleys (committed rendering is exact).
  - **v1.15 based-on inheritance limits**:
    - Inheritance is paragraph-style-only and uses a bool mask per field (`shadow` atomic); there
      is no per-field "reset to parent" button (setting a field equal to the parent clears its
      override on Apply Changes), no true per-paragraph next-style (only the frame-based Next
      style command), and no inheritance UI for character/table/object
      styles. Word DOCX `basedOn` chains remain flattened at import. Changing a base keeps the
      current effective look by turning differing fields into overrides; this can produce many
      overrides when attaching an existing style. Load repair normalizes stale effective snapshots
      and clears orphan/self/cyclic bases (cycles break deterministically), which can change what a
      hand-edited file displays; `validate_for_save` rejects broken inheritance. Deleting a parent
      detaches direct children and their existing look is preserved. Shadow blur remains preserved
      but not editable. The Style Manager's base/definition change is one undo transaction; there
      is no app-instance unit test of that wrapper (the underlying combined model path is tested),
      though it was live-verified.
  - **v1.16 tagged PDF limits**:
    - Tagging is opt-in, vector-only and single-page/One-page-per-sheet only; N-up/Booklet tagged
      exports are rejected with a clear error. It is **not PDF/UA/PDF/A**: base-14 fonts remain
      non-embedded, headings come only from linked style names (Heading 1-6/Title/Subtitle; no
      lists or custom/based-on detection), tables now have semantic `/Table`/`/TR`/`/TH`/`/TD`
      structure (v1.23) but no thead/tbody, `/Scope`, `/Headers`, `/Summary` or row/col count
      attributes, shapes are artifacts, and pictures
      with empty alt are `/Figure` without `/Alt` (preflight still warns). Reading order is paint
      order (master elements before page elements), with no user control or accessibility checker
      beyond missing-alt/DPI advisories. `/Lang` defaults to `en-US`, is trimmed/blank-fallback and
      not BCP-47 validated; language changes mark the document dirty even for untagged exports.
      `/Lang` is emitted only when tagged; default untagged raster/vector output remains unchanged.
      Batch uses the same forced-vector options, and the batch settings summary does not mention
      the tagged flag; the CLI `oxide-diag` still emits untagged PDFs. A tagged request from code
      with vector disabled fails validation rather than silently untagging.
  - **v1.17 character-style manager limits**:
    - Character styles remain partial override sets over seven character fields; there is no
      character-style inheritance, no "Update from Selection" button, and no table/object styles.
      The manager's stale text-selection Apply action reuses the existing app method, which still
      pushes an undo snapshot even when the selection already carries that exact style. Name
      uniqueness is among character styles only; names are trimmed/capped at 128 chars and the cap
      remains 64. Usage counts include only valid current runs. Editing a style updates all uses
      through run IDs. Deleting a style runs the existing run-cleanup path. No `.oxpub` format
      changes.
  - **v1.18 cross-page flow limits**:
    - Cross-page threading is **manual**: `Continue Story on Next Page` appends a continuation and
      creates a page only when the next page does not exist; overflow at the last frame never
      creates a page. No sections, spreads, automatic page flow, or caret auto page-switch. Clicking
      a later-page continuation edits the story head's page.
    - Normal↔master flow links are prohibited; master flow remains same-master. Page-number/CSV
      tokens in a cross-page story expand once from the head page for all frames; master stories
      keep per-render-page expansion. Page creation uses existing page insertion (labels/other
      objects/current page range behavior apply); no automatic reflow of other objects.
    - Cross-page layout/caret/PDF tests exist; raster PDF uses the same scope but has no dedicated
      cross-page test (Windows raster tests pass). The app command's undo wrapper is clone-based but
      has no app-instance test; the pure command has tests and the UI was live-verified.
    - Same-page threaded rendering/layout comparisons remain byte-identical in tests.
  - **v1.19 table auto-pagination limits**:
    - Auto-Paginate Tables is a **one-click command**, not continuous background reflow: later
      edits do not split, merge or shrink fragments automatically; other pages/objects are not
      reflowed; tables are processed only on normal pages and master tables are skipped; no content
      other than table elements is moved. Master-page editing refuses the command. Page/object/ID
      caps can skip tables, reported in the command status; a row taller than a page may split
      with warnings rather than loop. `header_rows` is persisted (0 on legacy files) and
      included in fingerprints/thumbnail hashes; fragments store the effective repeated count they
      contain. Legacy tables use **stored** row heights; v1.21 auto-mode tables recalculate
      content-driven heights before planning, so split capacity and display agree. Repeated header
      copies remain independent tables. Vertical merge/
      header fallbacks, alt-row stripe phase and stored-height row sizing remain as in v1.13.
      Undo/command wrapper is clone-based; pure/document-level behavior and split paths are tested,
      but the app-instance command is not unit-tested (live UI verified).
  - **v1.20 page-numbering section limits**:
    - Sections are **numbering-only**: no per-section headers/footers, page sizes/margins, multiple
      master pages or editable spreads. So a chapter's header cannot differ by section, and there
      is no section overview panel—the active page selects its section in the page-numbering
      dialog. Sections are stored by page ID; every page mutation path must keep starts valid, and
      legacy global `page_numbering` still governs when no sections exist. Deleting a section's
      start page transfers/removes the section by the documented rule; page insertion/duplication
      adds pages to the containing section rather than creating new starts. Page 1 always pivots
      the first section. `{#total}` remains document-wide; `{#serial}` is formatted from the
      section's number and never suppressed. Validation rejects stale/duplicate/unsorted starts
      and missing Page-1 starts; repair normalizes. DOCX section/page-number mapping is not
      implemented. Section numbering is not printed inside PDF structure tags (PDF/UA tag
      semantics remain general). Command UI is clone/undo-session based; app-level tests cover
      fingerprint/reorder, and the editor path was live-verified.
  - **v1.21 table auto-fit limits**:
    - **Opt-in, per table**: `auto_row_heights` defaults false; new/imported tables do not enable it
      automatically, so legacy/new tables keep stored heights until the inspector checkbox is
      checked. It uses the shared 11 pt estimated layout core, not GDI+/base-14 metrics; row height
      is capped at 2000 pt, merged-cell widths and vertical-span deficits are handled, but the
      estimate can differ from rendered wrap on other backends. When on, manual row/frame heights
      are disabled/overridden and vertical canvas resizing snaps back to content; multi-selection
      auto-mode edits apply to the primary table only. Disabling keeps the current heights.
      Recalculation triggers cover cell edit commits, add/remove row/col, merge/split, paste/CSV,
      column widths, transform release, Find/Replace, spellcheck and Auto-Paginate; direct
      programmatic model mutation bypasses triggers until the next trigger/repair/paginate. Master
      tables auto-fit on edit paths but Auto-Paginate never refreshes/paginates them. Continuous
      page reflow/merge fragments after later edits remains out of scope.
  - **v1.22 paragraph spacing limits**:
    - Spacing is **style/story-level** (`space_before_pt`/`space_after_pt` on TextStyle), so every
      paragraph in a story shares it; true per-paragraph styles and Enter-based next-style are
      not implemented (Next style exists as the frame-based command, v1.24). The gap
      is `after(previous) + before(next)` at each paragraph transition; no gap before the first/after
      the last paragraph, and none at the top of a new frame/column. It is not scaled by auto-shrink
      and counts toward flow/overflow/auto-size as vertical distance only (no extra spans or source
      offsets). Clicking in a gap maps to the nearer line; the inline editor overlay does not
      preview spacing (same limitation as hyphenation/wrap obstacles/columns/indent). Word DOCX
      paragraph spacing is still handled by frame placement offsets and is not mapped into these
      style fields, so imported Word paragraph styles keep spacing 0 (no double spacing, but no
      style-level spacing value to edit). Zero spacing retains prior layouts. No keep-with-next/
      together, widow/orphan controls or custom tab stops.
  - **v1.23 tagged-PDF semantic limits**:
    - Heading roles are derived only from linked paragraph style names `Heading 1`..`Heading 6`,
      `Title`, `Subtitle` (whitespace-insensitive/case-insensitive); custom styles, based-on names,
      bold/size heuristics and lists are not inferred. Threaded continuations follow the story
      head's role even if the continuation frame has another paragraph_style_id. Paragraph style
      edits update roles at export.
    - Tables emit `/Table` → `/TR` → `/TH`/`/TD` with cells owning direct MCIDs; no nested `/P` in
      cells, no thead/tbody grouping, `/Scope`, `/Headers`, `/Summary`, row/col count attributes,
      or per-cell heading roles. Header cells use persisted `header_rows`, else a header fill on
      row 1. Merged origin cells carry `/RowSpan`/`/ColSpan`; covered cells are omitted and fully
      covered rows are empty `/TR` elements. Empty cells still emit cell painting/MCID. Reading
      order is still paint order (master then page); no user control or accessibility checker
      beyond missing-alt. Still **not PDF/UA** (fonts non-embedded), no bookmarks/outlines, and
      tagged export remains single-page vector only. Untagged/N-up/raster output unchanged.
  - **v1.24 next-style limits**:
    - **Frame-based only**: `next_style_id` is used by Insert → Next-Style Paragraph (new frame) to
      create one independent empty text frame after the selected story's last frame using the
      story-head paragraph style's Next style; no true per-paragraph style model exists, Enter inside
      one frame never applies Next style, and multi-paragraph frames are not split by style. The
      command uses the head style (even if a continuation frame has another link), starts inline
      editing, copies width/x/columns/padding/vertical align/hyphenate/first-line indent/opacity/
      layer from the story's last frame, resets rotation/wrap/auto-size to fixed, and selects the new
      frame. If the source is on the master page, or the story crosses master pages, it refuses.
    - Placement uses a 12 pt gap below the last frame's rotated AABB with a 96 pt frame height
      clamped to page content; if it doesn't fit, exactly one new page is inserted after the story's
      page and the frame goes at the top margin. No auto-flow/threading is created, rotation is not
      copied, text wrap is reset so existing text layout is not disturbed, only one page is created,
      and new paragraph frames are not part of the source story. Next refs allow self; missing refs
      are cleared on repair/delete and not inherited through Based on; duplicate copies the
      reference as-is. One-undo is app-level/live-verified, not app-instance unit-tested.
  - **v1.25 Facing Pages limits**:
    - Preview-assisted single-page editing only: the active page is fully editable, the facing page
      is a read-only 96-DPI raster (soft above ~133% zoom); no simultaneous cross-page object
      editing, no shared spread objects, no cross-page selections/drags, and no implicit spread
      models or page insertion. Pages pair 1&2, 3&4, … using the existing Spread Preview pairing; a
      single page or unpaired trailing page has no facing page (placeholder). Fit Spread reserves the
      facing slot even when unpaired. A click on the facing preview activates that page and clears
      selection/editors; pan compensation keeps the pair visually stable, but double-clicking the
      facing page activates on the first click and the second click is an ordinary active-page
      click. The view is hidden/disabled while editing the master page (session flag retained; refit
      on return), and content overflow from active-page elements can paint above the facing preview.
      Preview textures use the shared 96-DPI rasterizer/hash invalidation and one-page cache; not
      persisted in `.oxpub`; app-level event/drawing/cache behavior is live-verified only.
  - **v1.34 WYSIWYG editor limits**:
    - The committed-layout path is automatic for standalone single-frame stories (1..=6 columns,
      empty, vertical, justified, auto-shrink, FitHeight/FitBoth, artistic/no-wrap, literal tabs,
      single-column vertical and right-side horizontal overflow, tokens/rotation excluded) and for
      **threaded** stories when every frame is an unrotated TextFrame with 1..=6 columns,
      non-negative first-line indent, finite positive geometry, no tokens/placeholders and all
      rich lines fit their content boxes. Stored FitHeight/FitBoth modes on linked frames are
      ignored by the chain layout and accepted as fixed. Threaded stories map all chain frames'
      rows with per-frame column geometry into one custom galley; only the anchor frame's columns
      are painted under the editor, other frames remain normally rendered, and the anchor follows
      typing on the same page. Empty continuation frames, 2+ frame chains, mixed column counts and
      cross-page chains are included; cross-page chains keep the existing page policy. Same-page
      continuation editing/typing and chain-wide keyboard anchor switching are included.
    - **Standalone single-column vertical and right-side horizontal overflow** use an internal
      two-axis scroll viewport clipped exactly to the content box. Left-aligned wide lines
      (including artistic/no-wrap and FitHeight wide lines) whose glyphs start inside the content
      box can be edited; unshifted wheel scrolls y, horizontal wheel/trackpad delta or Shift+wheel
      scrolls x, and the editor only claims axes it can scroll. New sessions reset scroll offsets
      to 0 and bring the seeded caret into view; scrollbars stay hidden; underlay scrolls with the
      blank-visual galley; click/drag/selection/caret hit-testing uses the scrolled x/y rich
      geometry; frame width/height are never changed; undo/focus/AccessKit still work. Fitting
      frames have no viewport. Still fallback: **left-side horizontal spill** (center/right-aligned
      over-wide lines where line.x starts before the content pad), **multi-column and threaded
      overflow** (including last-frame overset tails that require reconstructing committed chain
      lines), tokens/placeholders, rotation, negative hanging indent, invalid column counts/widths,
      unsafe geometry, empty frames with wrap obstacles and mapping failures.
    - Literal tabs are now WYSIWYG: each raw `\t` maps one hidden glyph with the committed engine's
      tab advance (epaint's 4× space advance), including tabs dropped as wrap whitespace (zero-width
      glyph), adjacent/multiple tabs, leading/middle tabs, justification (tab advances rescale with
      whitespace), columns, threads and auto-size/auto-shrink. Typing Tab inserts one literal tab
      and keeps the editor active. This is not a custom tab-stop system; those remain future work.
    - Still fallback: threaded tokens/placeholders, rotation, negative hanging indent, invalid
      column counts/widths, zero/non-finite/unsafe geometry, left-spilling wide lines,
      multi-column/threaded overflow, empty frames with wrap obstacles/unusable width, and
      after-fit overflow. Master token-free frames can be eligible. Per-string fallback hides text
      for one pass; underlay can lag a mutation one repaint; formatting marks not painted while
      editing. Auto-size stored rect/underlay can lag one repaint; stale runs can reflow one frame
      late.
    - Standalone and threaded multi-column use a column-aware interaction layer (for threads clipped
      to the anchor frame's full content height); clicks/drags/double/triple selection map to the
      correct frame/column/row/raw offset, Up/Down/Home/End and Shift/Ctrl variants cross columns
      and story frames, and clicking another story frame re-anchors. Cross-frame pointer-drag/
      Shift-click selection is not part of the overlay (active anchor columns only). Single-click
      focus is queued and retried until TextEdit owns focus; only frames where the TextEdit/
      AccessKit node exists request focus (a real AccessKit focus crash found in development is
      fixed with tests); property commits don't cancel a just-started edit; an outside press
      finishes an unfocused editor. A canvas viewport-pan fix keeps document content stationary
      under the pointer when the context-strip height changes between selection/edit transitions.
    - The WYSIWYG path only engages when the frame is already on the rich committed renderer
      (for example character runs, justification, auto-size/auto-shrink, multi-column or threaded
      structure); a plain default left-aligned, fixed, single-column frame without runs continues
      to use the legacy editor, which matches its committed rendering. Tabs alone do not force the
      rich path. Live testing confirms this distinction (a tab-only fixed frame used the legacy
      editor; adding a character run activated the scrollable WYSIWYG overflow).
    - Glyph rows map every raw character with zero-advance hidden glyphs for dropped whitespace/
      soft hyphens/CR and no glyph for synthetic hyphens; tabs use a hidden tab-advance glyph
      rather than being replaced by spaces; row visuals stay empty. The custom galley targets egui
      0.27 internals with no new dependency. Headless real-app tests cover standalone 1-/2-column
      plus threaded head/continuation single/double-click typing, tab click/typing/Tab-key
      insertion, justified tab geometry, tabbed columns/threads/auto-size, mixed-column keyboard
      navigation, pointer selection/drag within anchor columns, anchor switching, focus retry,
      AccessKit validity, cross-page multi-column mapping, pan stability, single-column
      vertical/right-horizontal/two-axis overflow scroll/caret/wheel/click/drag/typing/undo and
      left-spill fallback; live checks confirmed standalone multi-column typing, threaded
      head/continuation typing, mixed-column continuation typing, a tabbed standalone fixture,
      vertical overflow scrolling/typing, and wide left-aligned artistic FitHeight/Fixed lines:
      Shift+wheel scrolled text horizontally without panning the page (page remained fixed),
      Ctrl+Home scrolled to the line start, End scrolled to the overflow end and typing appended
      with frame geometry unchanged. Not every interaction is exhaustively live-verified (rapid
      double-click at arbitrary boundaries, full drag selection across frames, IME, cross-page
      spill navigation). Empty FitBoth can auto-size to a tiny square and wrap the placeholder
      hint (auto-size/placeholder limitation). Rich underlay draws committed shadow/outline;
      fallback shadow/outline measure remains legacy. The editor still uses egui TextEdit for
      mutation/cursor/selection/IME/undo.
  - **Still external/backlog after v1.34:** remaining WYSIWYG fallback coverage (threaded
    tokens, rotation, left-spilling horizontal, multi-column/threaded overflow),
    true per-paragraph styles/Enter-based next-style,
    keep-with-next/together, widow/orphan control, custom tab stops, table/cell/object styles,
    continuous table
    reflow/merge, true/editable spread objects and simultaneous cross-page editing, automatic page
    flow on overflow, per-section headers/footers
    and page setups/odd-even/first-page variants, multiple master pages, fields/TOC/cross-
    references/footnotes, comments/track changes, resize-handle snapping, advanced formatting/
    regex Find & Replace, paste options, named/persisted version history, command
    palette/custom shortcuts, batch background removal/batch relink, per-row merge image tokens,
    multi-selection rotation, alt-drag duplicate/step-and-repeat, and editable group-level numeric
    transforms in the inspector.
- **Image import/copy (v1.36–v1.41) limits:** New `.oxpub` saves use a compressed ZIP container.
  Images are embedded by default, with each source path stored once inside the project; the Assets &
  Fonts **Embed images in saved project files** preference can be unchecked to link file-based
  imports instead. Pasted raster data still needs a managed file. Linked paths remain external in
  link mode; default-mode saves embed readable image files. Legacy JSON `.oxpub` files still open,
  but older app versions cannot open compressed containers. Source DPI metadata is honored for PNG,
  JPEG (JFIF/EXIF) and TIFF where present; other formats and invalid/implausible values use the
  96-DPI fallback. Clipboard paste reads only the first CF_HDROP image. Refresh from File, Open
  Containing Folder, orphan-asset cleanup, automatic embedded-cache cleanup and explicit shared-asset
  Make Independent remain on the backlog. The separate Package Project command was removed because
  normal saves now produce shareable single-file projects. Picture-replace via double-click/Choose
  Image uses crop-reset/alt-clear; the Picture Frame tool's explicit insert/replace action keeps its
  historical crop/alt retention. The 32-bit DIB/alpha and decode limits are unchanged; large-image
  caching by path+mtime is not yet implemented. Office/OLE private clipboard formats and remote URL
  fetching are intentionally unsupported.
- **Font rendering:** application chrome is drawn by epaint with grayscale glyph masks, so it
  cannot use ClearType or full-RGB subpixel antialiasing without replacing the UI text renderer.
  Windows page previews and thumbnails use GDI+ ClearTypeGridFit at up to 150 DPI; high-DPI
  print/PDF rasters keep grayscale AA. Linux UI selects a modern system UI font fallback but does
  not expose FreeType hinting/subpixel settings.
- **PDF vector path (experimental):** PDF output is RGB; the vector builder uses base-14 fonts,
  raw uncompressed RGB images without alpha, limited gradients/shadows/opacity/shape/picture
  clipping and justified text.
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
- **Facing Pages view is a preview-assisted single-page editor**, not true editable spreads: only
  the active page is editable, the facing page is a read-only 96-DPI raster, and there are no
  shared/cross-page objects or simultaneous editing of both pages. Clicking the facing preview
  activates it; Fit Spread includes the facing slot even when unpaired and, in master mode, the
  view is hidden while the session flag is retained. Spread Preview itself remains read-only.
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
