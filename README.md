# Oxide Studio Publisher Pro

A native Windows desktop-publishing (DTP) and prepress application written in Rust with
`eframe`/`egui` 0.27, Win32/GDI+/WIC interop, and optional ONNX background removal.

The current review/hardening pass fixed data-loss, document-corruption, modal-input, undo,
print/PDF, image/font, and untrusted-input defects. See [Known limitations](#known-limitations)
for what is intentionally not covered.

## Features

- Vector drawing tools (shapes, lines/arrows, dimension lines, connectors), picture frames,
  multi-column text frames, tables, and rich fills/strokes/shadows.
- Dual rulers, draggable guide lines, column/row guides, baseline grid, zoom/pan, and snapping.
- Master page design and multi-page documents with a page thumbnail deck and multi-tab workspace.
- Four prepress layers (visibility, lock, printable), alignment/distribution, grouping, rotation,
  and picture cropping/flipping.
- Templates (decal, brochure, business-card matrix, tent-card flyer) and batch sheet imposition.
- On-demand preflight: overset text, missing/low-DPI images, hairline strokes, bleed gaps, plus
  master-page auditing and expanded CSV/page-number tokens.
- N-up/step-and-repeat print layout, native Windows printing, page proofs, and PDF 1.7 export.
- CSV data merge, page/serial numbering, PNG/JPEG/WebP/SVG/TIFF/BMP/GIF input, HEIC through the
  Windows WIC/HEIF codec when installed, EXIF orientation for image-crate formats, and ONNX
  portrait background removal using the embedded `models/u2netp.onnx` model.

## Requirements

- Windows 10/11 x64 (the app and the PDF/print engine are Windows-specific; a reduced vector
  fallback exists for non-Windows builds but is not the supported target).
- Rust stable (tested with 1.99.1) and the MSVC build tools.
- `ort` downloads/caches a prebuilt ONNX Runtime at build time (network access or a warm cache
  is required on a clean machine).
- At runtime the executable imports `DirectML.dll`. Windows 11 includes it in `System32`; older
  Windows versions may need the DirectML redistributable placed beside the executable. Do not
  ship a zero-byte `DirectML.dll` next to the exe.

## Build, run, test

```powershell
cargo check --all-targets
cargo test                       # unit tests (86 at the time of writing)
cargo clippy --all-targets -- -D warnings   # clean
cargo run --release
```

Release output: `target/release/oxide-studio-publisher.exe`.
A ready-to-run package is rebuilt as `target/release/oxide-studio-publisher-1.2.7-win64.zip`
(executable + this README; DirectML is provided by Windows rather than bundled).

## Files and data

- `.oxpub` is plain JSON with a `schema_version`; older files without newer fields are accepted
  through `serde(default)`, and legacy range buffers are converted on load.
- On open the document is validated/repaired: non-finite numbers are rejected, IDs are made
  unique and `next_element_id` is advanced, tables/layers/guides are normalized, and unknown
  layers are mapped to a printable one. `validate_for_save` runs before every write.
- Project saves and autosaves are atomic (sibling temp file + sync + rename). Autosave is a
  multi-tab session in `%APPDATA%\OxideStudioPublisher\oxide_autosave_session.json`, with legacy
  `oxide_autosave.oxpub` recovery supported as an untitled dirty document.
- Settings, font cache, clipboard/processed assets, and the appended crash log also live under
  `%APPDATA%\OxideStudioPublisher` (falling back to `%LOCALAPPDATA%`).
- Packaging copies images into `<stem>_assets` with collision-free names and fails on missing or
  unreadable sources. It is an export copy and does not retarget the live document.

## Print and PDF behavior

- Windows PDF export renders pages/sheets with GDI+ at the chosen DPI (300/600), embeds JPEG
  pages, and writes correct MediaBox/CropBox/TrimBox/BleedBox values. Any page/sheet failure
  aborts the export instead of silently dropping pages. A 200 MP raster cap prevents OOM and
  returns an actionable error.
- Crop marks reserve at least 18 pt of bleed, fit inside that reserve, and interior N-up marks
  are clipped to the available gutter. With zero gutters no interior marks are drawn.
- Master-page content is always included in print/PDF/preview/thumbnails; the “Show Master Page
  Items” control is canvas-view-only.
- Cut marks from sheet imposition are placed on a printable layer, and an imposed sheet keeps
  its own custom sheet size for 1:1 printing.
- Printing lets the Windows driver manage copies/collation (`PD_USEDEVMODECOPIESANDCOLLATE`);
  the sheet is scaled/centered into the printer's actual printable area, and “Print to file” is
  disabled rather than silently mishandled.
- Non-Windows PDF uses the base-14 vector fallback. It is usable for simple text/shapes but is
  not fully WYSIWYG (see below).

## Known limitations

- **Text layout is not one shared engine.** The canvas (egui), GDI+ print/PDF raster path, and
  non-Windows vector path lay out and wrap text independently. Overset text is clipped in the
  canvas and raster/vector exporters, but line-height factors, column balancing, auto-shrink,
  justified text, and font substitution can still differ between canvas and output. The raster
  path still uses GDI+'s default line spacing. Preflight overset checks are estimates; master
  overset is expanded at page index 0 only.
- **Vector fallback** (non-Windows only) keeps base-14 fonts, ignores element/color alpha,
  gradients and several line/shape semantics, and stores images uncompressed without alpha.
  Windows never uses this path.
- **Flip** is a true mirror for pictures and arrows only; other element types are skipped with a
  notification rather than silently rotated. Rotating remains available for all elements.
- **Multi-selection editing:** canvas drags, palette colors, align/distribute/duplicate/delete,
  and transforms apply to the whole selection; the topbar/Properties inspector edits the primary
  element only and now says so explicitly.
- **Preflight** flags unassigned/missing/unreadable picture frames as errors, so image-placeholder
  templates show errors until their placeholders are filled.
- **Background removal** runs synchronously on the UI thread, assumes the first ONNX output is
  the matte, and caches a failed runtime initialization.
- **EXIF orientation** is applied on the `image` crate decode path (JPEG/TIFF/WebP); images that
  fall through to WIC/GDI+ (HEIC/ICO/codec-only formats) are not auto-oriented.
- **SVG** external/relative `<image href>` reads are intentionally blocked (data URIs only);
  small SVGs are upscaled up to 4× for rasterization, and system fonts are loaded once for
  `<text>`.
- **External JSON pasted as a clipboard LayoutElement** is not fully sanitized for arbitrary
  table/crop/column payloads; saving refuses invalid documents rather than writing them.
- Windows printing and real printer drivers are compile/static verified only; run a real-driver
  print test matrix before release.
- Font cache/asset files and the embedded ONNX model are the only bundled runtime data; no
  auto-updater or code signing is configured.
- No license file is currently present in the repository; licensing is up to the project owner.
