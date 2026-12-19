# **Oxide Studio Publisher Pro 1.53.1**

**Offline-first Windows desktop publishing for offices, schools, LGUs, MSMEs, and small publishers.**

Create flyers, brochures, newsletters, certificates, cards, labels, tickets, decals, and short print runs on one PC. Save each project as a single `.oxpub` file with embedded images. No account or cloud upload is required.

**Offline by default, not by assumption:** no telemetry and no cloud sync. The only network access is an update check you manually trigger or explicitly opt into in About. Startup checks are off by default and run at most once every 24 hours.

[Download the latest release](https://github.com/Fulcrum007/oxide-publisher/releases) · [Report an issue](https://github.com/Fulcrum007/oxide-publisher/issues) · [Read the license](LICENSE)

**Design System:** See [docs/DESIGN\_SYSTEM.md](docs/DESIGN_SYSTEM.md) for UI tokens, components, accessibility targets, and HIG/Fluent design rationale.  

## **Contents**

* [Overview, Network & Privacy, Donations & License](#overview-network--privacy-donations--license)  
* [Getting Started & Workspace Basics](#getting-started--workspace-basics)  
* [Features](#features)  
* [Print & PDF Behavior](#print--pdf-behavior)  
* [Files & Data](#files--data)  
* [Requirements](#requirements)  
* [Build, Test, Diagnostics & Release](#build-test-diagnostics--release)  
* [Release History (v1.4 – v1.53.1)](#release-history-v14--v1531)  
* [Known Limitations & Backlog](#known-limitations--backlog)

## **Overview, Network & Privacy, Donations & License**

### **Who This Is For**

Oxide Studio Publisher is designed for everyday desktop publishing in offices, schools, barangays, MSMEs, and small publishers—including flyers, brochures, newsletters, certificates, cards, labels, tickets, decals, and short print runs. It is offline-first and saves projects as a single shareable file.

### **Network & Privacy**

* **No account, no cloud service, no telemetry, and no background sync.** Documents, images, fonts, and settings stay on your PC.
* **Update checks are the only network feature.** They contact `api.github.com` for the public `Fulcrum007/oxide-publisher` release metadata, then `github.com` for a verified installer when you choose to download one.
* **Update checks are opt-in or manual.** Startup checking is off by default, is enabled in About, and is cached for 24 hours. The Help menu and About dialog can check manually at any time.
* **Installer downloads are SHA-256 verified.** Release installers are currently unsigned; the update dialog requires an explicit acknowledgment before running one.

### **Support Development**

Oxide Studio Publisher is free to use. If it saves you time, you can send optional donations via **BDO**, **GCash**, or **PayPal** through **Support Development** in the **About** or **Help** window. Donations do not unlock extra features—the entire app is available without them.

### **License**

Released under the [Oxide Studio Publisher Donationware License](LICENSE):

* Free to use, including for commercial work.  
* Donations are completely optional.  
* The software itself may not be sold.  
* All copies must retain the license notice.

## **Getting Started & Workspace Basics**

* **First-Run Welcome Tour:** On first launch, a 4-step tour introduces pages, drag-and-drop, layout tools, and saving. Replay it anytime from **Help → Welcome Tour**.  
* **Drag-and-Drop:** Dragging files over the canvas displays a drop target:  
  * **Images** place onto the page. Dropping onto a picture frame under the pointer fills or replaces that frame—even if it is unselected or layered behind unrelated objects—and selects it afterward.  
  * .docx **files** import as editable pages in a new tab.  
  * .oxpub **files** open as a project.  
* **Window Memory:** The app remembers its last position, size, and maximized state across launches. Closing while maximized restores the maximized state on next launch while preserving the previous normal window size for when you unmaximize.

### **Layer Stacking Shortcuts**

| Action | Shortcut |
| :---- | :---- |
| **Bring to Front** | Home |
| **Bring Forward** | Alt+\] |
| **Send Backward** | Alt+\[ |
| **Send to Back** | End |

## **Features**

### **1\. Canvas, Layout & Workspace**

* **Drawing & Framing Tools:** Vector shapes, lines, arrows, dimension lines, connectors, picture frames, multi-column text frames, tables, and rich fills, strokes, and shadows.  
* **Measurement Units:** Switch between inches (in), millimeters (mm), centimeters (cm), and points (pt) from the status bar, Page Setup, or the ruler-corner button; sheet imposition has its own unit selector.  
* **Precision Guides & Workspace:** Dual rulers, draggable guides, column/row guides, baseline grid, zoom/pan, magnetic snapping, master pages, multi-page documents, page thumbnails (rename and drag-to-reorder), 4 layout layers, alignment/distribution, grouping, rotation, picture cropping/flipping, and a multi-tab workspace.  
* **Strict Marquee Selection:** Drag-selecting only picks objects fully enclosed inside the marquee box. Groups are selected only when all editable members are enclosed.  
* **Overlapping Objects & Group Selection:**  
  * Alt+click cycles through overlapping editable objects under the pointer (groups count as one unit), highlights the next target, and displays n/total in the status bar.  
  * Ctrl+click on a grouped object selects that individual member for property editing without ungrouping. Turning on **Auto-select objects inside groups** (**View → Interaction & Snapping…**) lets a plain click do the same. Dragging a selected member still moves the whole group, and Shift+click preserves group multi-select.  
* **Interaction & Snapping Manager (View → Interaction & Snapping…):** Includes a master Magnetic Snapping toggle, a screen-pixel snap threshold slider, and individual toggles for Page edges, Page centres, Margins, Column & row layout guides, Ruler guides, Alignment grid, Object edges, and Object centres. Settings persist in app data. Guide creation uses the same candidates; the alignment grid snaps even when hidden, while guide candidates only snap when their layer is visible. Live snap guide lines appear during move drags.  
* **Multi-Selection Inspector:** Geometry, opacity, and matching-payload styles/fills apply across the entire selection in a single undo step (groups keep primary-only editing).  
* **Rotated-Frame Resize Fix (v1.34.1):** Single-frame resizing calculates directly from drag-start geometry so rotated text and picture frames keep their opposite corner anchored without drifting.  
* **Facing Pages View (v1.25) & Spread Preview:**  
  * **View → Facing Pages** (session-only) shows the active page alongside its facing page at the same zoom (paired 1&2, 3&4, etc., matching Spread Preview) with a 24 pt gap and a cached 96-DPI preview. The active page remains editable; clicking the facing preview switches active pages in place with pan compensation and clears selection/editors.  
  * Fit Page / Fit to Window switches to **Fit Spread** while active. Unpaired final pages show a *"No facing page"* placeholder. Hidden in master view; preview textures refresh by page-content hash and clear when unused.  
  * A read-only **Spread Preview** is also available.  
* **UI Design System (v1.4):** Unified Phosphor icon family, contrast-tested light/dark semantic palette, 4 pt spacing/type tokens, tooltips, focus rings, keyboard-activatable icon buttons, two-row contextual toolbar with a "More" overflow menu, icon section headers, and consistent dialog framing.

### **2\. Direct & WYSIWYG Text Editing**

* **Publisher-Style Direct Editing (v1.8.0):**  
  * **Single-click inside text** of an ungrouped, editable frame enters inline editing with the caret at the exact clicked character (mapped through the rich layout, threads, and tokens). Clicking an empty frame starts at offset 0; clicking the lower empty area places the caret at the end of that frame's text. Drawing a frame with the Text tool enters editing immediately.  
  * **Border as Object Handle:** A 5 px inner band (capped at 30% on tiny frames) plus a 4 px outer band on empty canvas selects and moves the frame instead of editing. Hovering text shows an I-beam; hovering the border shows a move cursor and subtle accent outline. Ctrl+click inside text selects the frame without editing; Shift+click multi-selects. Dragging an unedited frame or its border moves it; dragging inside an active editor selects text.  
  * **Selection & Shortcuts:** Double-clicking inside text selects a word (first click enters editing, second selects the word without jumping to the story end). F2 edits the selected frame at the story end; Insert Heading/Body Text also start at the end. Grouped text frames keep legacy behavior (single-click selects group; double-click edits at the clicked position). Tables use double-click for cell editing; pictures and shapes are unchanged.  
* **Frame-Following Story Editing (v1.6.1):** While editing a threaded story, the inline editor follows the caret across linked frames. Typing past the end of one frame automatically continues in the next linked frame, and fit/overset checks apply across the entire chain. Clicking a frame's boundary keeps the editor in that frame until typing moves the caret; clicking elsewhere in the active story repositions the caret without restarting the edit.  
* **Rich-Run Preview While Editing (v1.14):** The inline editor displays per-run bold, italic, underline, strikethrough, font family, size, and color while typing without altering underlying byte/character indices. Runs render whenever they contiguously tile the story (otherwise falling back to the base style); token expansion never applies raw run offsets to expanded preview text.  
* **WYSIWYG Inline Layout (v1.26–v1.34):**  
  * **Eligible Frames:** Unrotated standalone and threaded TextFrame stories without {\#tokens} or placeholder hints paint the committed rich layout as an underlay beneath a custom egui galley (one hidden row per visual line, one glyph per raw character). This keeps caret placement, clicks, drag selection, Home/End, Up/Down, IME, and undo aligned to actual line breaks and glyph positions.  
  * **Supported Features in WYSIWYG:** Multi-column frames (1–6 columns, with column-aware navigation and selection), literal tabs (v1.32: each \\t uses the 4× space advance and rescales under justification; pressing Tab inserts \\t without exiting), hyphenation and soft hyphens, wrap obstacles, non-negative first-line/hanging indents, paragraph spacing, Left/Center/Right/Justified alignment, Top/Center/Bottom vertical alignment, character runs, per-span shadow/outline/underline/strike, auto-shrink-to-fit, auto-size (FitHeight/FitBoth using live natural-size fitting), artistic/no-wrap text, CRLF/empty paragraphs, and empty frames (via a synthetic caret row).  
  * **Two-Axis Overflow Viewport (v1.33–v1.34):** Standalone single-column WYSIWYG frames with vertical or right-side horizontal overflow (including wide left-aligned artistic/no-wrap and FitHeight lines) scroll internally within the clipped content box. Unshifted mouse wheel scrolls vertically; horizontal wheel/trackpad or Shift+wheel scrolls horizontally without panning the page. Caret movement follows the overflow tail, scrollbars stay hidden, and frame geometry stays fixed.  
  * **Threaded WYSIWYG (v1.30–v1.31):** Covers linked chains of unrotated TextFrames (1–6 columns per frame, including mixed chains like 1→3 or 2→3, empty continuations, and 2+ frames) where lines fit their content boxes. Stored FitHeight/FitBoth modes on linked frames are treated as fixed. Only the active anchor frame's columns paint under the editor; clicking another story frame re-anchors, same-page typing spills cleanly into continuations, and keyboard navigation crosses frames (cross-page chains keep their existing page policy). Canvas pan compensates automatically when top context-strip height changes.  
  * **Focus & Stability:** Single-click editing queues and retries focus until TextEdit owns it so typing and paste work immediately; first-frame property commits do not cancel edits.  
  * **Fallback Cases:** Left-side horizontal spill (over-wide center/right-aligned lines), multi-column or threaded overflow, negative hanging indents, rotated or token frames, empty frames with wrap obstacles or unusable width, and mapping/after-fit failures fall back to the legacy egui editor. The underlay may lag a mutation by one repaint.  
* **Clean Undo History While Browsing:** Clicking into text only stages a pending undo state and records it on the first real change (typing or clearing placeholder text), preventing unedited clicks from cluttering Undo. Creating a new text frame records one snapshot and defers an empty-frame base—so the first Undo removes typed text and the second removes the frame.

### **3\. Typography, Styles & Text Flow**

* **Threaded Text Frames & Cross-Page Continuation (v1.6, v1.18):**  
  * Select two or more text frames (top-to-bottom, left-to-right) and choose **Text Flow → Thread Selected Frames**. Text flows automatically from the head frame through continuations; only the final frame can report overset. Unlinking breaks the chain and keeps story text in the head frame. Links are validated and repaired on load/save.  
  * **Cross-Page Continuation:** Choose **Text Flow → Continue Story on Next Page** to add an empty continuation on the page after the story's last frame, creating that page only if it doesn't exist yet (text overflow itself never creates pages). Normal-page frames can link in either direction across pages (master↔normal links are blocked; master↔master stays same-page).  
  * Layout, wrap obstacles, click/caret mapping, preflight, and PDF/print output are chain- and page-aware. Cross-page {\#page} and CSV tokens expand once from the head frame's page for all frames (master stories keep per-page expansion). Clicking a later-page continuation opens editing on the head's page; typing does not auto-switch pages. Deleting a head promotes the next continuation with all story data; deleting a middle continuation reconnects neighbors; deleting the tail clears the previous link.  
* **Artistic Text & Auto-Size (v1.9, v1.40):**  
  * **Insert → Artistic Text** creates non-wrapping display text that resizes to its content.  
  * Any text frame can toggle between **Frame text** and **Artistic** in **Inspector → Text & Typography**, and choose **Fixed frame size**, **Fit frame height to text** (wraps at current width), or **Fit frame to text (W & H)** (measures natural unwrapped lines using explicit newlines). Auto-size runs on idle frames (skipped mid-drag); **Fit text to frame (shrink font)** remains a separate option.  
  * Applies to standalone frames (linked stories ignore auto-size/Artistic until unlinked). Dragging handles on a standalone Artistic Text frame scales its base font size proportionally; multi-selection resize scales by the geometric mean.  
* **First-Line & Hanging Indentation (v1.10):**  
  * Set signed point values in **Inspector → Text & Typography → First-line indent**. Positive values indent each paragraph's first line; negative values create a hanging indent (clamped to the frame/column edge in column 0). Continuation lines align to the normal left edge. Non-zero indents route through the rich layout engine; zero keeps the legacy path.  
  * While inline editing, Tab inserts a literal tab character (\\t) at the caret (tables keep Tab-to-next-cell; Ctrl+Tab switches document tabs).  
* **Paragraph Styles & Style Manager (v1.5, v1.14, v1.15, v1.22, v1.24):**  
  * Save typography as named paragraph styles (up to 128), apply to story heads, update linked frames by saving under the same name, or detach/delete.  
  * **Style Manager (Paragraph Styles → Manage Styles… / View → Style Manager…):** Lists styles with frame/page/master usage counts. Stage renames and typography changes (font, size, color, bold/italic/underline/strike, line height, auto-shrink, alignment, outline, shadow excluding blur) and apply to all linked frames in one undo step. Also supports Duplicate, Apply to Selection, Update from Selection, and Delete. Rejects collisions, empty names, cap overflows, and no-ops without creating an undo snapshot.  
  * **Based-On Inheritance (v1.15):** Link a paragraph style to a parent style. Effective values are stored in the snapshot with a per-field override mask (shadow is one atomic unit). Editing a parent propagates non-overridden fields to all descendants and linked frames while preserving inline runs and frame-only settings (indent, columns, hyphenation, padding). Setting a child field equal to its parent clears that override; changing bases is cycle-safe and preserves the child's current look via overrides; deleting a parent detaches direct children while keeping their look (grandchildren stay attached to those children); duplicating creates a standalone copy.  
  * **Next Style (v1.24):** A non-inherited style property (self-reference allowed; dangling references auto-cleared). Choosing **Insert → Next-Style Paragraph (new frame)** (or the Text & Typography / Text Flow buttons) creates an independent empty text frame after the story's last frame using the head's Next style (or the same style if none), selects it, starts inline editing, and inserts one page if needed.  
  * **Paragraph Spacing (v1.22):** Native space\_before\_pt and space\_after\_pt (default 0) add after \+ next\_before vertical gaps between paragraphs in a story. Suppressed before the first paragraph, after the last, and at frame/column tops. Counts toward overflow, columns, frames, and auto-size; editable in Text & Typography and Style Manager.  
* **Character Styles & Character Style Manager (v1.6, v1.17):**  
  * Includes starter styles (Strong, Emphasis, Underline, Accent, Strong Accent). Capture a text selection as a new style (up to 64\) and apply/clear inline style runs. Runs track typing, replacements, and paste, stay aligned to UTF-8 character boundaries, and save in .oxpub/templates.  
  * **Character Style Manager (Character Styles → Manage Character Styles… / View → Character Style Manager…):** Displays run/frame/page/master usage and tri-state overrides (*Inherit* / *On* / *Off*) for 7 properties: font family, size, color, bold, italic, underline, and strikethrough. Supports Rename, Apply Changes, Duplicate, Delete (one undo each), and Apply to Selection. Because runs reference style IDs, edits update all uses automatically.  
* **Object Text Wrap (v1.9):**  
  * Make any picture, shape, text frame, or table a wrap obstacle via **Inspector → Text Wrap**.  
  * **Modes:** **Square** (bounding box), **Tight** (ellipse/circle silhouette where applicable, else bounds), **Contour** (ellipse/circle outline approximation; images/frames use bounds), and **Jump** (skips the vertical band).  
  * **Sides & Distances:** Both Sides, Left Side, Right Side, or Largest Gap, with independent top/bottom/left/right margins. Shared across canvas, preflight, and PDF export; stories never wrap around themselves.  
* **Offline Hyphenation (v1.6):** Optional per-story English hyphenation using embedded en-US Knuth–Liang patterns (offline). Soft hyphens (U+00AD) are always honored across canvas, preflight, and exports.  
* **Offline Spellcheck (v1.6):** **Edit → Spellcheck…** (F7) scans text frames, table cells, and master pages using the built-in Windows Spell Checking service (no bundled dictionary). Supports Jump, suggestions, Change, Change All, Ignore, and Ignore All. Change All only updates flagged occurrences so URLs, paths, and {\#tokens} stay safe. Reports clearly if the Windows service is unavailable.

### **4\. Tables**

* **Import & Clipboard Paste:** Replace a selected table from a CSV file or paste TSV/CSV grids from the clipboard starting at the active cell. Tables expand automatically up to 512×512 while preserving frame/track geometry and resetting overlapping merges/formats.  
* **Multi-Cell Editing & Formatting:** Shift+drag across cells to select ranges; merge and split cells; apply bold, italic, underline, fill, text color, horizontal alignment (left/center/right), or clear formatting across multiple cells. Auto-fit columns to content and rows to wrapped text. Works across canvas, raster PDF, and vector PDF.  
* **Table Pagination (v1.13, v1.19):**  
  * Word DOCX imports automatically split overflowing tables at page/column boundaries and repeat leading tblHeader rows.  
  * Tables persist an optional header\_rows count (0 on legacy files). Edit **Header rows to repeat** or run **Split Table Across Pages** in the Table inspector for a one-time split.  
  * **Page → Auto-Paginate Tables** (also **Table inspector → Pagination → Auto-Paginate All Tables**) scans all normal pages, splits overflowing tables using their persisted header counts, and moves single-fragment tables in one undo step (reporting skipped, unfixable, or capped cases). Fragments remain ordinary tables storing their effective header count so later splits do not double-repeat headers.  
* **Content-Driven Row Auto-Fit (v1.21):** Opt-in **Auto-fit rows to content** (auto\_row\_heights, off by default) in Table inspector Row Heights automatically sizes row heights and frame height to wrapped 11 pt cell text, including merged-cell widths and vertical-merge height deficits. Recalculates on enable, cell edits, structure changes, column resizing, CSV/paste, Find & Replace, spellcheck, and Auto-Paginate. Manual row/frame height editing is disabled while on; disabling retains current heights.

### **5\. Images, Media & Accessibility**

* **Supported Media & Portrait Matting:** Supports PNG, JPEG, WebP, SVG, TIFF, BMP, GIF, plus HEIC via installed Windows codecs. Also imports **flattened PSD**, **PDF pages**, and **camera RAW** via the bundled FlashRaw decoder (DNG, CR2/CR3, NEF/NRW, ARW, RAF, RW2, ORF, PEF, SRW, and more). Image-picker PDF import renders page 1 at 300 DPI; **File → Import PDF Pages** supports page ranges at 150/300/600 DPI, either as a new document (one page per selected PDF page) or as a single page on the current page. These are raster sources: PSD layers, PDF text/objects, and RAW development controls are not editable. Applies EXIF orientation on the image-crate path and includes offline ONNX portrait background removal (models/u2netp.onnx).  
* **Compressed, Self-Contained Projects (v1.41):** .oxpub files are compressed ZIP containers storing document JSON and embedded images (one copy per source path), removing the need for a separate Package Project command. Legacy JSON files open normally and migrate on next save.  
* **Publisher-Style Import, Embedding & Clipboard (v1.36–v1.38):**  
  * **Embed vs. Link Mode:** **View → Assets & Fonts** includes **Embed images in saved project files** (enabled by default). Unchecking it links file-based imports to their original paths on save; linked pictures offer a context-menu **Make Local** command (one undo, source retained). Even in link mode, images from app-data clipboard/processed/imported-DOCX folders are collected into \<stem\>\_assets on save.  
  * **Managed Copies:** External images dropped, pasted, or inserted copy by default to \<project-stem\>\_assets beside a saved project (or app-data clipboard\_assets until saved), keeping base names with \_2, \_3 suffixes for collisions.  
  * **Smart Drop & Paste Rules:** Single drops land at the pointer (clamped to page), fill empty editable PictureFrames, replace filled frames (resetting crop and clearing alt/decorative), or create a new frame above other objects. Multi-file drops create offset frames selected together in one undo. Internal picture paste places a new frame at the pointer preserving crop/rotation/effects/alt; external paste creates a new frame or fills a selected empty placeholder. **Copy** copies displayed pixels (with crop/flip/color); **Copy Source** copies the raw source file. Failed copies or rejected files leave no undo snapshot or managed file.  
  * **DPI-Aware Natural Sizing & Replace (v1.37):** New-frame sizing reads PNG pHYs, JPEG JFIF/EXIF, and TIFF DPI metadata (96-DPI fallback). PSD, PDF, and camera RAW use 300 DPI for natural sizing. Changing a picture on a filled frame via double-click or Choose Image resets crop and clears alt/decorative just like drop replacement.  
* **Swap Images (v1.35):** Select exactly two filled, editable PictureFrames and click the in-frame swap icon (or **Swap Images** in the context menu) to exchange image source, crop, flips, alt/decorative flags, DPI, caption, and color mode while keeping each frame's geometry, rotation, styling, text wrap, layer, and name (one undo). Missing image links swap too; the swap icon is selection UI only and never exports.  
* **Explicit Picture Framing Commands (v1.39):** Context menu adds **Fit Frame to Image** (clears crop and adjusts frame height to match full image aspect, keeping width/position), **Fill Frame with Image** (centered proportional crop without changing frame geometry, clamped/reported at extreme aspects), and **Reset Picture** (clears crop and both flips to restore full image extent).  
* **Picture Accessibility Foundations (v1.12):** Picture Properties includes an **Accessibility** section with **Alt text** and **Decorative image (no alt text required)** (marking decorative disables without erasing alt text). Word DOCX import maps DrawingML wp:docPr/@descr (or @title if blank) without falling back to filenames/captions. Preflight adds a non-blocking **Image Missing Alt Text** advisory for real, non-decorative images with blank alt text. Stored as optional JSON fields (alt\_text, decorative) omitted at defaults.

### **6\. Productivity, Navigation, Import & Diagnostics**

* **Page Numbering & Sections (v1.20):** Managed via **Insert → Format Page Numbers…** and **Page → Format Page Numbers & Sections…**. Supports {\#page}, {\#p}, {\#serial}, and {\#total} tokens plus **Start New Section Here** / **Remove Section Start Here**. Sections bind to stable page IDs so each section can set its own numbering format, starting number, and show-on-first-page option. Page insert/duplicate/delete/reorder keeps section anchors coherent (deleting a start page transfers the section to the next surviving page; Page 1 always holds the first section). {\#total} stays document-wide; {\#serial} is never suppressed. Without sections, document-wide legacy numbering applies.  
* **Editable Word DOCX Import (v1.9, v1.10, v1.13):** Use **File → Import Word Document (.docx)…** or drag-and-drop a .docx file to open an editable new tab (marked unsaved). Imports paragraphs, heading/body styles, direct character formatting, alignment, spacing, left/right and first-line/hanging indents (w:firstLine/w:hanging), tables (text/runs, merges, shading, borders, widths/heights, automatic row splitting), inline/anchored images (extracted as assets), anchored-image wrap settings (TextWrapSettings), body PAGE/NUMPAGES fields (mapped to {\#page}/{\#total}), page size/margins, page/section breaks, and practical headers/footers. Unsupported or approximated features appear in a post-import **Word Import Report**.  
* **Find & Replace (**Ctrl+F**, Edit menu):** Literal search across text frames and table cells on all pages and the master page. Options: Match case, Whole words, Current page only, Include master page. Includes a clickable results list, Find Next/Previous, Replace, and Replace All (one undo each). {\#token} placeholders are protected against partial edits.  
* **Select All Submenu:** All Objects (Ctrl+A), Images (Ctrl+Shift+I), Text Frames (Ctrl+Shift+T), Shapes, Tables, Same Type as Primary, and Active Layer. Group-safe and restricted to editable objects.  
* **Word-Style Diagnostics & Navigation (v1.10):**  
  * **View → Show Formatting Marks (¶):** Displays paragraph pilcrows (and space/tab middle dots in rich text) on canvas only—never printed or exported.  
  * **Inspector → Reveal Formatting:** Shows linked paragraph style, resolved typography, direct overrides vs. style snapshot, inline runs, columns, insets, auto-size, artistic mode, wrap settings, and first-line indent.  
  * **View → Navigation…:** Lists headings from Heading 1–6 / Title / Subtitle paragraph styles (with a bold/large-text fallback) and jumps to the page/frame on click.  
  * **View → Document Statistics…:** Counts pages, frames, tables, pictures, shapes, words, and characters across normal pages.  
* **Assets & Fonts Diagnostics (**View → Assets & Fonts…**, v1.11):** Lists missing image files (pages and master; skips empty placeholders) and missing font families (frame base styles, paragraph styles, character overlays). Auto-relinks unique same-name matches in the project folder, \<stem\>\_assets, or app-data asset folders (ambiguous matches are reported, not guessed; opening a project auto-relinks before recording the saved baseline so files aren't marked dirty). Includes per-row **Locate…** (one undo) and explicit font **Apply Replacement** across all affected styles/overrides (one undo).  
* **Undo/Redo History Window (**View → History…**, v1.11):** Shows up to 40 session undo/redo states for the active tab with page/object summaries. Clicking a state jumps via the standard undo/redo path to keep view state, preflight, and selection consistent.  
* **Snippets & Custom Templates (v1.5, File/Insert → Templates & Snippets…):** Save selections as reusable snippets (preserving relative positions and groups with fresh IDs on insert) or save full documents as named templates (accessible under **File → New from Custom Template**). Stored locally in app data.  
* **Data Merge & Batch Export:** Uses {\#column} tokens with CSV preview and **Data Merge & Batch Export** to generate one PDF per row.  
* **Automatic Updates (v1.53.0):** **Help → Check for Updates...** (or the button in About) checks public GitHub Releases, compares versions, shows release notes and installer size, downloads the installer over HTTPS, verifies its SHA-256 digest, and can **Install and Restart**. Startup checks are opt-in in About and cached for 24 hours; the app remains offline unless checking. Release installers are currently unsigned, so Install and Restart requires explicit acknowledgment.  
* **On-Demand Preflight:** Checks overset text, missing/low-DPI images, missing alt text, hairlines, bleed, and master content per page after token expansion.  
* **Background Jobs & Crash Recovery:** Asynchronous progress/cancel dialog for PDF export, print spooling, background removal, and CSV batch export. Multi-tab autosave triggers a mandatory **Recover Unsaved Work?** (Recover/Discard) prompt on startup.  
* **Diagnostics & CLI:** Built-in Print Diagnostics, crash-log/app-data shortcuts, and the standalone console utility oxide-diag (print-diagnostics, print-sample, export-pdf, spellcheck, spellcheck-project).

## **Print & PDF Behavior**

* **Windows Raster PDF (PDF 1.7):** Single-page and N-up PDFs render via GDI+ at 300 or 600 DPI, embed JPEG pages, and write Media, Crop, Trim, and Bleed boxes. Any page/sheet failure aborts export; a 200 MP raster cap prevents out-of-memory crashes with a clear error.  
* **PDF Export Options:** JPEG quality presets (Auto / Compact / High / Maximum), document metadata (title, author, creator), page range (all, custom, or current previewed page—single-page honors page range; N-up/Booklet honor side/sheet range), crop marks, and an experimental **Vector PDF** builder in Print Setup.  
* **Tagged PDF (Experimental, v1.16 / v1.23):** Opt-in under Print Setup (auto-enables Vector PDF; single-page only—N-up/Booklet rejected).  
  * Writes a structure tree and marked content (/StructTreeRoot → /Document → per-page /Sect), /MarkInfo, /Tabs /S, /StructParents \+ /ParentTree, /Lang (default en-US, editable in Print Setup), and /ViewerPreferences /DisplayDocTitle.  
  * **Headings & Text:** Linked paragraph styles named Heading 1–Heading 6, Title, or Subtitle map to /H1–/H6, /Title, /Subtitle; standard text emits /P.  
  * **Tables:** Emit /Table → /TR → /TH or /TD in row-major order. Merged origins include /RowSpan//ColSpan, covered cells are omitted, empty cells keep structure/MCID, and fully covered rows still emit /TR. Header cells follow persisted header\_rows (falling back to a row-1 header fill).  
  * **Images & Artifacts:** Non-decorative pictures emit /Figure with /Alt from Alt text; decorative pictures, shapes, crop marks, and outer table borders are marked as artifacts. Reading order follows paint order (master content, then page elements).  
  * *Not PDF/UA compliant:* Fonts remain non-embedded base-14, heading roles rely strictly on style names, tables lack /Scope//Headers//Summary or thead/tbody grouping, empty-alt pictures lack /Alt, and there is no custom reading-order control. Default untagged output is unchanged.  
* **Crop Marks & Master Pages:** Crop marks reserve at least 18 pt bleed; interior N-up marks fit available gutters (zero-gutter sheets omit interior marks). Master-page items always print and export—**Show Master Page Items** affects canvas display only.  
* **Booklet Mode (2-Up Saddle Stitch):** Pairs front/back sides per physical sheet, pads pages to a multiple of 4, and shifts left/right pages toward the spine by sheet\_index \* creep. Print duplex ("flip on short edge") and fold. Target sheet must hold two document pages (e.g., A3 landscape for A4 portrait). Preview, print, and PDF match.  
* **Windows Printing & Non-Windows Fallback:** Opens PrintDlg on the UI thread and spools sheets on a background worker (single StartDoc, AbortDoc on cancel). The printer driver handles copies and collation (PD\_USEDEVMODECOPIESANDCOLLATE), sheets scale and center into the printable area, and "Print to file" is disabled. Non-Windows builds fall back to base-14 vector PDF and synchronous lp.

## **Files & Data**

* .oxpub **Container Format:** Compressed ZIP archive containing document.json (same schema and schema\_version) and embedded images. Legacy plain-JSON .oxpub files load via serde(default) and convert legacy page-range buffers; older pre-1.3 builds cannot read v1.3+ fields or Booklet, and pre-1.41 builds cannot open ZIP containers. Embedded images extract to an app-data cache for display and re-embed on save.  
* **Validation, Repair & Clipboard Sanitization:** Documents are validated and repaired on open (finite numbers, unique IDs/groups, tables, layers/guides, element/table/crop bounds), and validate\_for\_save runs before every write. External clipboard JSON for LayoutElement/arrays is sanitized: numbers are finite-checked and clamped, table/crop/column invariants enforced, unknown layers mapped, and payloads with more than 512 tables, more than 1,000 elements, or non-finite values are rejected.  
* **Atomic Writes:** Saves, autosaves, PDFs, batch outputs, and diagnostics write atomically to files via a temporary sibling file, sync, and rename.  
* **Windows Integration:** Installing registers .oxpub per-user (HKCU\\Software\\Classes) to launch oxide-studio-publisher.exe "%1" via double-click, **Open with**, or command-line argument (removed on uninstall). On Windows, the app runs at **Above Normal** process priority.  
* **Autosave & App Data:** Stored in %APPDATA%\\OxideStudioPublisher (fallback %LOCALAPPDATA%), alongside settings (supporting UTF-8/UTF-16 BOMs), font cache, processed/clipboard assets, crash logs, and diagnostics. On launch, existing multi-tab autosaves trigger a mandatory **Recover Unsaved Work?** (Recover/Discard) dialog so recovery data is never silently overwritten. Legacy oxide\_autosave.oxpub files recover as untitled unsaved documents.  
* **Data Merge Output:** Writes to \<CSV folder\>\\\_merge or Documents\\oxide\_merge\_\<UTC timestamp\> as \<stem\>\_row\_0001.pdf (reserved names sanitized). Canceling preserves completed PDFs without rolling back.  
* **Local Libraries:**  
  * **Snippets:** snippets/\<name\>.snippet.json (normalized coordinates, element/group data; capped at 500 elements and 32 MiB; image paths remain absolute/local and require relinking if moved).  
  * **Custom Templates:** Full document JSON at templates/\<name\>.oxpub (capped at 64 MiB).  
  * Filenames are sanitized for Windows and confined to their folders; corrupt entries are skipped.  
* **Style & Layout Schema Data:** Linked paragraph styles live in text\_styles (128 cap); character styles in character\_styles (64 cap). Text frames store paragraph\_style\_id, inline runs, hyphenate, and flow\_prev/flow\_next; tables store normalized merged\_cells and cell\_formats. All fields use serde(default) for backward compatibility with pre-1.6 files. Repair clips runs to UTF-8 boundaries, resolves overlapping runs last-wins, breaks flow cycles/bad links, normalizes merges, drops invalid formats, unlinks deleted styles, and reconciles styles pasted from other documents/snippets.  
* **Asset Collection Behavior:** Where external packaging/asset collection copies images into \<stem\>\_assets, it uses collision-free names, fails on missing sources, and does not retarget the live document (the standalone Package Project command was removed in v1.41 since normal saves now embed assets by default).

## **Requirements**

* **OS:** Windows 10 or Windows 11 (x64). The app and print/PDF engine are Windows-specific; a reduced vector fallback compiles on non-Windows platforms but is unsupported.  
* **Build Toolchain:** Rust stable (tested on 1.99.1) and MSVC build tools.  
* **ONNX Runtime (**ort**):** Downloads and caches a prebuilt ONNX Runtime at build time (requires internet access or a warm cache on a clean machine).  
* **DirectML Runtime Dependency:** oxide-studio-publisher.exe and oxide-diag.exe statically link ONNX Runtime and import DirectML.dll (plus dxgi.dll and d3d12.dll) at load time—there is no separate onnxruntime.dll.  
  * **Windows 11:** Includes C:\\Windows\\System32\\DirectML.dll.  
  * **Windows 10:** Requires the DirectML redistributable in System32 or alongside the executable (the installer warns if missing).  
  * **Packaging Caution:** Never ship the zero-byte DirectML.dll placeholder or debug symlink created by ort in target/; scripts/build-release.ps1 excludes them automatically.  
* **CPU Inference:** Background removal runs on ONNX Runtime's CPU provider—a GPU is not required even though DirectML is linked.  
* **Updates:** Internet access is needed only when the user checks for or downloads an update; update checks use public GitHub Releases and are off by default at startup.  
* **Icons:** Bundled at build time via egui-phosphor 0.5 (MIT/Apache-2.0; Phosphor Icons MIT). Embedded directly in the executable with no runtime downloads.

## **Build, Test, Diagnostics & Release**

### **Building & Testing**

```
cargo check --all-targets
cargo test                                         # 730 unit tests at the time of writing
cargo clippy --all-targets -- -D warnings
cargo audit                                        # patched serde_json/url; see .cargo/audit.toml
cargo build --release
cargo run --release                                # launches the GUI (default-run)
cargo run --release --bin oxide-diag -- version    # console diagnostics binary
```

### **Console Diagnostics (**oxide-diag**)**

oxide-diag runs purely in the console without opening a GUI window:

```
# Inspect environment, DirectML/ONNX, printers, drivers/ports, DEVMODE/device caps,
# paper sizes, and printable areas (also saves to file)
.\target\release\oxide-diag.exe print-diagnostics --out print-diagnostics.txt

# Generate a deterministic A4 test page (edge markers, color bars, table, optional crop marks/vector)
.\target\release\oxide-diag.exe print-sample --output print-test.pdf --dpi 300 --crop-marks

# Headless PDF export of a saved project (honors saved Print Setup, including N-up/Booklet)
.\target\release\oxide-diag.exe export-pdf --input project.oxpub --output out.pdf --dpi 300 --pages 1-3,5

# Run offline Windows spellcheck on text, a UTF-8 file, or a saved project (same scanner as F7)
.\target\release\oxide-diag.exe spellcheck "This is teh test."
.\target\release\oxide-diag.exe spellcheck-project --input project.oxpub
```

### **Release Packaging**

```
.\scripts\build-release.ps1 -SkipChecks -Installer # requires Inno Setup 6 for the installer
.\scripts\print-matrix.ps1                         # generates test PDFs + diagnostics for manual checks
```

The GitHub Actions workflow (.github/workflows/release.yml) builds the .zip archive and Inno Setup installer on any v\* tag. Code signing runs only when WINDOWS\_CERT\_PFX\_BASE64 and WINDOWS\_CERT\_PASSWORD secrets are configured; otherwise artifacts are unsigned.

## **Release History (v1.4 – v1.53.1)**

*Core foundations—including background jobs with progress/cancel, PDF options, saddle-stitch booklet layout, shared text layout, page rename/reorder, multi-selection inspector edits, startup autosave recovery, CSV batch export, spread preview, printer diagnostics, and CI/release tooling—remain intact across all releases.*

### **v1.40 – v1.53: Packaging, Usability & Polish**

* **v1.53.1:** Rewrote the README pitch and Network & Privacy section; added explicit unsigned-release acknowledgment before update installation; clarified that update checks are the only network feature.  
* **v1.53.0:** Added opt-in automatic update checks, GitHub installer download with SHA-256 verification, and Install and Restart.  
* **v1.52.1:** Synchronized README, About dialog, and Help Center with the new PSD/PDF/camera RAW and multi-page PDF import features.  
* **v1.52.0:** Added multi-page PDF import with page-range selection, DPI choices, new-document pages, and single-page current-page placement.  
* **v1.51.0:** Added flattened PSD, PDF page 1, and camera RAW import.  
* **v1.50.0:** Added centimeter measurements (cm) across the workspace unit selector, rulers, grids, snapping, page setup, and sheet imposition.  
* **v1.49.1:** Upgraded the ZIP dependency to clear audit advisories and fixed oversized test fixtures that OOM'd CI.
* **v1.49.0:** Added the Donationware License.
* **v1.48.0:** Added stepwise Bring Forward / Send Backward ordering; image drops now target any picture frame under the pointer even if unselected or covered by another object.  
* **v1.47.1:** Fixed text wrapping and clipping in the About dialog and Help shortcut reference.  
* **v1.47.0:** Remembered last window position, size, and maximized state.  
* **v1.46.0:** Added the 4-step first-run welcome tour and visible canvas drag-and-drop overlay.  
* **v1.45.0:** Added optional BDO, GCash, and PayPal donation QR codes under Support Development.  
* **v1.44.0:** Registered per-user .oxpub file association, command-line/double-click project opening, larger icon mark, and Above Normal Windows process priority.  
* **v1.43.0:** Added new application icon for the executable, window, and installer.  
* **v1.42.5 – v1.42.7:** Updated positioning for office/SME publishing (1.42.5), removed obsolete suite wording (1.42.6), and removed repeated unsupported-feature disclaimers (1.42.7).  
* **v1.42.1 – v1.42.4:** Left-aligned/widened Help contents pane (1.42.1), made top-level menus scrollable at high UI scales (1.42.2), refined borderless-at-rest menu bar and toned down contextual document title (1.42.3), raised compact UI type scale at 100%, and added a 150% UI scale option (1.42.4).  
* **v1.42:** Enabled ClearType subpixel rendering for Windows page previews and thumbnails (keeping grayscale AA for print/PDF rasters and epaint UI chrome) and modern Linux system UI font fallback.  
* **v1.41:** Switched .oxpub to a compressed ZIP container embedding images by default (optional link mode \+ legacy JSON compatibility); removed the redundant Package Project command.  
* **v1.40:** Rewrote About/Help in task-oriented language, removed starter-template launchers and the inert print-dialog printer card, pinned the print dialog export/close footer, and added proportional font scaling when resizing Artistic Text frames.

### **v1.35 – v1.39: Image Workflow Upgrades**

* **v1.39:** Added **Fit Frame to Image**, **Fill Frame with Image**, and **Reset Picture** commands.  
* **v1.38:** Added copy-vs-link import preference (Assets & Fonts), **Make Local** for linked pictures, automatic collection of app-data clipboard/processed/DOCX images into \<stem\>\_assets on save, and linked/local status in the picture context menu.  
* **v1.37:** Added PNG/JPEG/TIFF DPI metadata reading for natural new-frame size (96-DPI fallback); unified Change Picture crop-reset/alt-clear rules with drop-on-filled.  
* **v1.36:** Expanded Publisher-style image handling: pointer-aware drop placement, drop-to-fill/replace rules, default managed asset copies, multi-file offset drops, displayed-pixel Copy, Copy Source, and pointer-anchored internal/external paste.  
* **v1.35:** Added **Swap Images** via in-frame swap icon or context menu for two selected filled PictureFrames.

### **v1.26 – v1.34: WYSIWYG Inline Text Editing**

* **v1.34.1:** Fixed rotated single-frame resize drift by computing geometry from drag-start rect.  
* **v1.34:** Extended the WYSIWYG scroll viewport to right-side horizontal overflow for wide left-aligned lines (including artistic/no-wrap and FitHeight).  
* **v1.33:** Added internal vertical overflow scroll viewport for standalone single-column WYSIWYG frames.  
* **v1.32:** Added literal tab-character WYSIWYG support (Tab inserts \\t without leaving editor).  
* **v1.31:** Extended threaded WYSIWYG to per-frame multi-column chains (1–6 columns, including mixed chains), chain-wide navigation/selection, and anchor switching.  
* **v1.30:** Extended WYSIWYG to single-column threaded stories with caret-following anchor and canvas pan compensation.  
* **v1.29:** Added standalone multi-column WYSIWYG editing with column-aware selection/navigation and focus retry/guard fixes.  
* **v1.28:** Extended WYSIWYG to auto-size (FitHeight/FitBoth) and artistic/no-wrap frames when lines fit.  
* **v1.27:** Broadened WYSIWYG to empty frames, Top/Center/Bottom vertical alignment, justified lines, and auto-shrink-to-fit.  
* **v1.26:** Introduced WYSIWYG inline editing via committed rich underlay and custom egui galley for standalone single-column top-aligned fixed frames.

### **v1.14 – v1.25: Styles, Sections, Tables, Tagged PDF & Facing Pages**

* **v1.25:** Added session-only **Facing Pages** view on the main canvas with click-to-activate and Fit Spread.  
* **v1.24:** Added **Next style** on paragraph styles and **Insert → Next-Style Paragraph (new frame)**.  
* **v1.23:** Upgraded experimental Tagged PDF with semantic heading roles (/H1–/H6, /Title, /Subtitle) and /Table → /TR → /TH//TD structure.  
* **v1.22:** Added native paragraph spacing before/after (space\_before\_pt/space\_after\_pt) on text styles.  
* **v1.21:** Added opt-in content-driven table row auto-fit (auto\_row\_heights).  
* **v1.20:** Added page-numbering sections with section-aware {\#page}/{\#p}/{\#serial} tokens and page-mutation coherence.  
* **v1.19:** Added persisted table header\_rows and document-wide **Auto-Paginate Tables**.  
* **v1.18:** Added explicit cross-page text threading and **Continue Story on Next Page**.  
* **v1.17:** Added the **Character Style Manager** with tri-state overrides and usage tracking.  
* **v1.16:** Added opt-in experimental **Tagged PDF** export for the vector path.  
* **v1.15:** Added based-on paragraph style inheritance with per-field override masks and cycle-safe base changes.  
* **v1.14:** Added the **Style Manager** for paragraph styles and rich-run previews in the inline text editor.

### **v1.4 – v1.13: Core Engine, Typography, Word Import & Diagnostics**

* **v1.13:** Added row-level table pagination for Word import (tblHeader repeats) and manual **Split Table Across Pages**.  
* **v1.12:** Added image accessibility foundations (Alt text, Decorative flag, Word DrawingML alt import, preflight advisory).  
* **v1.11:** Added Assets & Fonts diagnostics (missing image auto-relink/Locate, font replacement), vector-PDF table cell wrapping, and the Undo/Redo History window.  
* **v1.10:** Added first-line/hanging indents, Reveal Formatting, Heading Navigation, Document Statistics, Formatting Marks (¶), and DOCX mapping for indents, anchored wraps, and PAGE/NUMPAGES fields.  
* **v1.9:** Added Affinity-inspired layout controls: Artistic text, frame auto-size, Alt-click overlap cycling, group-member selection, Interaction & Snapping manager, object text wrap, and editable Word DOCX import with report.  
* **v1.8.0:** Added Publisher-style direct text editing (click-to-caret, border handles, double-click word select, immediate typing on draw).  
* **v1.6.1:** Made threaded editing follow the caret across linked frames with chain-wide overset checks.  
* **v1.6 ("Typography & Tables"):** Added rich-text engine, threaded frames, linked paragraph styles, character styles/runs, offline English hyphenation, Windows spellcheck, and table upgrades (TSV/CSV paste, multi-cell formatting, merge/split, auto-fit).  
* **v1.5 ("Productivity"):** Added Find & Replace, named Text Styles, Select All by type, table CSV import, and local Snippets & Custom Templates.  
* **v1.4.2 / v1.4.1 / v1.4 ("Clarity"):** Added multi-selection resizing (1.4.2), fixed thin line/arrow/dimension-line creation and selection (1.4.1), and introduced the Phosphor/light-dark design system, contextual toolbar, and unified dialogs/menus (1.4).

## **Known Limitations & Backlog**

### **Layout & Rendering Consistency**

* **Cross-Backend Metric Differences:** Canvas, preflight, and PDF exporters share the rich/threaded story engine (for frames with runs, hyphenation, or flow links) and the legacy text\_layout core (for plain single frames). However, because egui, approximate layout, GDI+, and PDF base-14 use different font metrics, line breaks and fitted sizes can vary near boundaries.  
* **Raster & Vector Text Quirks:** Raster rich text draws span-by-span, which can make rendered word gaps slightly wider than on canvas. Vector PDF substitutes base-14 fonts and replaces unsupported WinAnsi glyphs with ?. Table cells wrap in canvas (11 pt Segoe UI, top-aligned), raster PDF (GDI+), and vector PDF (10 pt base-14 estimate, vertically centered), so wrapping and vertical placement differ across backends.  
* **UI Font Rendering:** Application chrome uses epaint grayscale glyph masks and cannot use ClearType without replacing the UI text renderer. Windows page previews and thumbnails use GDI+ ClearTypeGridFit up to 150 DPI, while print/PDF rasters keep grayscale antialiasing. Linux picks a modern system UI font fallback without exposing FreeType hinting/subpixel controls.

### **Inline & WYSIWYG Text Editing**

* **WYSIWYG Eligibility & Fallbacks (v1.34):**  
  * Plain default left-aligned, fixed, single-column frames without runs remain on the legacy egui editor (matching their committed rendering); tabs alone do not trigger the rich path.  
  * Still falling back to the legacy editor: left-side horizontal spill (over-wide center/right-aligned lines where line.x starts before content padding), multi-column and threaded overflow (including last-frame overset tails), rotated frames (which open an upright edit card), tokens/placeholders, negative hanging indents, invalid column counts/widths, unsafe/zero geometry, empty frames with wrap obstacles or unusable width, and after-fit/mapping failures.  
  * In fallback frames, hyphenation, wrap obstacles, columns, artistic/no-wrap, auto-fit, paragraph spacing, and indents are not previewed during editing, so the caret may sit near (not pixel-identically on) the clicked glyph and boundary lines can briefly double-display. Run styling can drop to base on a mutating pass or token-expanded text.  
* **WYSIWYG Visual & Interaction Details:**  
  * The underlay may lag a text mutation or auto-size rect update by one repaint; a per-string fallback inside the layouter hides text for one pass; formatting marks do not paint while editing.  
  * In threaded chains, pointer-drag and Shift+click selection stay within the active anchor frame's columns (keyboard navigation crosses frames). Clicking a later-page continuation edits on the story head's page; typing does not auto-switch pages.  
  * Empty FitBoth frames can shrink to a tiny square and wrap the placeholder hint.  
  * Literal tabs use a hidden 4×-space advance glyph (including zero-width dropped wrap tabs); custom tab stops are not yet supported.  
  * *Test coverage note:* Automated headless tests cover 1-/2-column, threaded, tab, overflow viewport, focus retry, AccessKit validity, and pan stability; live checks verified key scenarios, though not every edge case (rapid double-clicks at arbitrary boundaries, cross-frame drags, IME, cross-page spill navigation) is exhaustively live-verified.  
* **Direct Editing & Handles:**  
  * While editing, TextEdit covers the 5 px inner border band—use the 4 px outer band, click outside, or press Esc to exit before dragging handles underneath. Ctrl+click only selects if the active editor does not own the click. On very small frames, 14 px handles can cover most of the frame (double-click still edits).  
  * Caret seeding prefers the next row for non-end offsets, so clicking just right of a wrapped line may place the caret at the next line's start. Grouped double-click places the caret without word-selecting.

### **Typography, Styles, Flow & Indentation**

* **Paragraph Styles & Inheritance:** Linked to story heads only (continuations follow their head). Shadow blur is preserved rather than editable. Deletion is immediate (undoable) with no confirmation dialog. Based-on inheritance uses a boolean override mask (shadow atomic) with no per-field "Reset to parent" button (match the parent value to clear an override); attaching a new base marks differing fields as overrides; load repair normalizes stale snapshots and breaks orphan/self/cyclic bases deterministically.  
* **Character Styles:** Override 7 character properties only (64-style cap, names capped at 128 chars). No inheritance or "Update from Selection." Applying to a stale selection can push an undo snapshot even if the selection already uses that style.  
* **Paragraph Spacing & Next Style:** Spacing (space\_before\_pt/space\_after\_pt) is story/style-level, unscaled by auto-shrink, and not previewed in fallback editors; clicking a gap maps to the nearest line. **Next style** is frame-based only (Insert → Next-Style Paragraph): places a 96 pt frame 12 pt below the last frame's rotated bounding box (or inserts 1 new page if it doesn't fit), copies width/x/columns/padding/vertical align/hyphenate/indent/opacity/layer, resets rotation/wrap/auto-size to fixed, and refuses master-page sources. True per-paragraph styles and Enter-based next-style are not implemented.  
* **First-Line/Hanging Indent:** Clamped to ±1,000 pt. In threaded stories, each frame applies its own indent value rather than inheriting the head's. Hanging indents clamp to column 0 / each column's left edge so lines cannot enter gutters. Shift+Tab and the Inspector's Content box keep normal focus navigation.  
* **Threading & Page Sections:** Cross-page threading is strictly manual (overflow never creates pages). Sections (v1.20) control **page numbering only**—no per-section headers/footers, page sizes/margins, multiple masters, or section overview panel.  
* **Hyphenation & Spellcheck:** Hyphenation is en-US only, applied per story to all-alphabetic words of at least 5 characters (minimum 2 characters per side), with no custom word exception lists; auto-shrink applies only to single-frame rich stories. Spellcheck requires the Windows Spell Checking service and English pack; non-ASCII words (including curly apostrophes) are skipped due to UTF-16 suggestion slicing; URL/email/path/{\#token} protection is heuristic; Ignore/Ignore All are session-only.

### **Tables & Table Pagination**

* **Merges, Formatting & Navigation:** Merges are rectangular, non-nested, resolved largest-area-wins; covered cells stay empty and lose formatting. Cell formatting excludes per-cell font, border, padding, and vertical alignment. Clicking a merged cell edits the top-left cell, but Tab/Enter navigation still walks physical row-major cells. Auto-fit estimates (11 pt / 1.25 line height, 0.55-em width) are starting points.  
* **Row Auto-Fit (**auto\_row\_heights**):** Opt-in per table (off by default on new/imported tables). Capped at 2,000 pt per row using the 11 pt layout estimate (can differ from GDI+/base-14). Overrides manual row/frame heights and snaps vertical canvas drags back to content; multi-selection applies to the primary table only. Programmatic model mutations bypass triggers until the next edit/repair/paginate.  
* **Pagination:** Explicit one-time splits only—later edits never continuously reflow, merge, or shrink fragments, and other objects/pages are not reflowed. Master tables are skipped. Repeated headers are independent copies. Vertical merges taller than a page or crossing header/body boundaries are cut/clipped with warnings; all-header tables split with zero repeated headers; oversized single rows are best-effort. Continuation fragments leave the original group, and alternating-row stripe parity can shift per fragment.

### **Layout Controls, Facing Pages & Selection**

* **Artistic Text & Auto-Size:** Standalone frames only. Manually resizing an auto-size frame snaps back on the next idle pass (switch to Fixed to resize freely). Multi-column FitBoth multiplies natural unwrapped width by column count. Extreme text exceeding 100,000 pt dimensions or 20,000 lines can still overflow/truncate. Dimmed master underlays still use plain layout.  
* **Snapping & Group Selection:** Snapping toggles affect move drags and new guides only—not resize handles (which keep legacy guide/page/margin snapping). Snap settings are global preferences with no profiles or import/export. Alt+click does not drag-duplicate or cycle locked/hidden objects, and belongs to TextEdit when editing. Ctrl+click / Auto-select edits a group member's properties, but dragging/resizing still transforms the whole group.  
* **Text Wrap:** Uses rectangular and ellipse/circle chord approximations (no image-alpha sampling). **Both Sides** selects one eligible interval per line via alignment or Largest Gap rather than splitting a line into two side-by-side columns around an obstacle.  
* **Facing Pages:** Preview-assisted single-page editor, not true editable spreads. The facing page is a read-only 96-DPI raster (soft above \~133% zoom); no cross-page drags, shared spread objects, or simultaneous two-page editing. Double-clicking the facing page activates it on click 1 and treats click 2 as a normal active-page click. Overflow from active-page elements can paint over the facing preview. Not persisted in .oxpub.  
* **Selection & Find/Replace:** Multi-selection never copies text content, table cells/dimensions, image paths, or identities, and stays primary-only if any group is included. Select All operates on the active page (or master), expanding groups so groups are never partially selected. Find & Replace is literal-only (no regex/wildcards), scans text frames and table cells only, caps at 10,000 hits, does not auto-refresh while typing, and runs a single pass on Replace All (Current page only excludes master).  
* **Diagnostics Scopes:** Formatting Marks show space/tab dots in rich text only (not legacy lines, inline editors, or dimmed master underlays). Reveal Formatting omits some internal layout flags. Navigation skips untagged body text, empty frames, and continuations. Document Statistics covers normal pages only and counts tokens as text.

### **Word DOCX Import**

* **Structural Conversion, Not Exact Clone:** Paragraphs import as independent, fixed-height text frames, so editing one paragraph does not reflow subsequent paragraphs or pages. Height estimates exclude first-line indents (large positive indents can wrap extra lines).  
* **Partial/Approximated Word Features:** Tight/Through wrap silhouettes approximate to bounds/ellipse; basedOn style chains remain flattened; paragraph spacing uses frame placement offsets instead of native style spacing; tabs expand to four spaces; only the final section's page setup and non-differing default headers/footers import; footnotes/endnotes append as plain text; image crop, rotation, alpha, and inline-image paragraph splitting are dropped; legacy VML pictures receive empty alt text; DOCX section/page-number mapping is not implemented.  
* **Fields & Assets:** PAGE/NUMPAGES map only on top-level body fields with empty or ASCII-digit cached results (SECTIONPAGES, Roman numerals, table-cell fields, and nested fields stay cached). Media extracts to \<stem\>\_docx\_assets beside the source (original .docx is never modified; folder creation failures skip images with a warning). Tables split only at Word page/column boundaries; tall tables may overflow.

### **Images, Assets, History & Media**

* **Import, Embedding & Clipboard:** Default .oxpub saves embed images inside the ZIP; link mode keeps file paths external (pasted raster data still requires a managed file). DPI metadata is honored for PNG, JPEG, and TIFF; PSD, PDF, and camera RAW use 300 DPI; invalid/missing/other formats use 96 DPI. Clipboard paste reads only the first CF\_HDROP image. The Picture Frame tool's explicit insert/replace retains legacy crop/alt behavior (unlike double-click/Choose Image). 32-bit DIB/alpha/decode limits remain; Office/OLE private formats and remote URLs are intentionally unsupported.  
* **Flattened PSD, PDF & Camera RAW:** PSD import uses the merged composite (RGB/grayscale, 8-bit, optional alpha); layers, masks, and live text are not retained. PDF image-picker import renders page 1 at 300 DPI; multi-page import uses **File → Import PDF Pages** (page range, 150/300/600 DPI, new document or single current-page placement). PDF text/vector editing is not supported, and rendering runs synchronously without a cancel button yet. Camera RAW uses FlashRaw for common formats; unsupported cameras may fall back to installed Windows codecs. Large files remain limited by the 256 MiB source cap and 100 MP image limits.  
* **Assets & Fonts Diagnostics:** Auto-relink is filename-based and non-recursive (project folder, \<stem\>\_assets, and app-data roots—one level for DOCX), so a unique same-name file could theoretically match the wrong asset; on-open auto-relink creates no undo entry. Font availability uses exact trimmed names (case mismatches flag as missing), and replacement skips table cell formatting.  
* **History & Libraries:** History exposes up to 40 per-tab session snapshots without action names or persistent named versions (multi-step jumps replay normal undo/redo). Snippets and templates are local-only with no sharing, cloud sync, categories, or thumbnails; snippets store raw local image paths.  
* **Background Removal & SVG:** Background removal runs asynchronously on CPU and checks cancellation between stages (active inference cannot be interrupted; canceling after output deletes the generated file). Failed runtime init is cached; HEIC/HEIF need Windows codecs, while camera RAW uses the bundled FlashRaw decoder with a WIC fallback; EXIF orientation applies only on the image-crate path (JPEG/TIFF/WebP), not WIC/GDI+. SVG blocks external/relative \<image href\> (data URIs only), upscales small SVGs up to 4×, and loads system fonts for \<text\>.

### **Printing, PDF, Preflight, Data Merge, Performance & Distribution**

* **Experimental Vector PDF:** RGB output only; base-14 fonts, uncompressed RGB images without alpha, and limited support for gradients, shadows, opacity, clipping, and justified text.  
* **Experimental Tagged PDF (v1.16 / v1.23):** Vector and single-page only (N-up/Booklet rejected; requesting tagged with vector disabled fails validation). Not PDF/UA or PDF/A. Headings rely strictly on style names; tables omit thead/tbody, /Scope, /Headers, /Summary, and count attributes; /Lang is not BCP-47 validated and marks documents dirty even for untagged exports; batch summaries omit the tagged flag; oxide-diag emits untagged PDFs.  
* **Booklet & Printing:** Booklet supports 2-up only (no 4-up signatures), external duplexing, and linear creep (interior crop marks suppress if creep overlaps halves). Hardware printing is not verified in CI (use docs/PRINT\_TEST\_MATRIX.md); the background spooler uses the PrintDlg HDC cross-thread (drivers rejecting cross-thread DCs would require a CreateDCW fallback); PrintDlg is modal.  
* **Preflight & Data Merge:** Preflight flags unfilled picture placeholders as errors; master text checks per page (non-text once); plain frames use 0.55-em estimation; frames shorter than one line overflow; auto-shrink failing at 5 pt is flagged. Data merge has no column-mapping UI, inherits current print range/options, uses document title for metadata, and keeps completed PDFs on cancel.  
* **Performance & Distribution:** Print and spread previews recompute per-page hashes each frame, and undo stores up to 40 full-document clones—100+ page documents and 600 DPI exports can be slow (exports/prints cancel between pages/sheets). Auto-update uses GitHub Releases and verifies the published SHA-256 digest, but installers are currently unsigned; clean Windows 10 installer and hardware printer checks remain manual (oxide-diag also requires DirectML on Windows 10).  
* **Unit Test Coverage Note:** Several newer app-level undo wrappers (Style Manager inheritance, Cross-page continuation, Auto-Paginate Tables, Next-Style, Facing Pages UI) are covered by pure model tests and live UI verification rather than app-instance unit tests.

### **Backlog (Not Yet Implemented)**

* **WYSIWYG & Text:** Remaining WYSIWYG fallbacks (threaded tokens, rotation, left-spilling horizontal lines, multi-column/threaded overflow), true per-paragraph styles, Enter-based next-style, keep-with-next / keep-together, widow/orphan control, custom tab stops, and table/cell/object styles.  
* **Pagination & Layout:** Continuous table reflow/merging after edits, true editable spread objects and simultaneous cross-page editing, automatic page flow on text overflow, per-section headers/footers/page setups (odd/even/first-page variants), multiple master pages, fields/TOC/cross-references/footnotes, and comments/track changes.  
* **Editing & Workflow:** Resize-handle snapping, regex/advanced-formatting Find & Replace, paste options, named/persisted version history, command palette and custom shortcuts, multi-selection rotation, Alt-drag duplicate/step-and-repeat, and editable group-level numeric transforms in the Inspector.  
* **Assets & Batch:** Refresh from File, Open Containing Folder, orphan-asset cleanup, automatic embedded-cache cleanup, explicit shared-asset Make Independent, large-image path+mtime caching, batch background removal, batch relink, and per-row data-merge image tokens.
