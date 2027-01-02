# Windows print test matrix

The print path is compile/static-verified in CI. Real driver behavior (paper substitution,
copies/collation, orientation, printable-area offsets, duplex/spooler quirks) must be checked on
real printers before a release is promoted. Use this matrix for each release candidate.

## Automated preparation

```powershell
# 1. Build the release binaries (GUI + console diagnostics).
cargo build --release

# 2. Capture the environment and available printers/paper sizes.
.\target\release\oxide-diag.exe print-diagnostics --out print-diagnostics.txt

# 3. Generate a known test page (A4 portrait, crop marks, edge markers, mixed text/shapes).
.\target\release\oxide-diag.exe print-sample --output print-test-a4.pdf --dpi 300
.\target\release\oxide-diag.exe print-sample --output print-test-a4-600.pdf --dpi 600
```

`print-diagnostics.txt` records the default printer, all installed printers, driver/port, device
capabilities, printable offset, DirectML/ONNX runtime availability, and app/OS versions.

## Test printers

| Printer | Driver | Port | Notes |
|---|---|---|---|
| Microsoft Print to PDF | Microsoft | PORTPROMPT: | Always available; checks spooling/fit only. |
| Office laser (A4) | | | A4, duplex if available. |
| Office inkjet (Letter) | | | Letter, photo/custom if available. |
| Label / thermal printer | | | Custom size, e.g. 4×6 in / 100×150 mm. |

Record the actual printer name and driver version from `print-diagnostics.txt` in the release
notes.

## Matrix

For each printer, open the generated PDF in the default viewer and print it from the app as well
(the app's print path uses Win32 PrintDlg/DEVMODE, not the PDF viewer). Mark each cell
**Pass / Fail / N/A** with notes.

### 1. Basic output
- [ ] A4 portrait, 1 copy, 300 DPI: corner markers visible where they fall inside the printer's printable area; no silent scaling.
- [ ] A4 portrait, 1 copy, 600 DPI: text/crop marks crisp; no memory spike or crash.
- [ ] A4 landscape, 1 copy: orientation matches the app's target paper.
- [ ] Letter portrait, 1 copy: sheet is Letter (not silently A4 or vice versa).
- [ ] Custom paper, e.g. 100×150 mm: paper size honored or a visible `[printer driver paper substitution]` warning appears.
- [ ] Target paper smaller than document page: app refuses with a clear "does not fit" message; it does not silently scale or clip.

### 2. Copies / collation
- [ ] 1 copy.
- [ ] 3 copies: exactly 3 sets, correct order.
- [ ] 3 copies with collation enabled: sets are collated.
- [ ] 3 copies with collation disabled: pages are grouped by page (driver behavior documented).
- [ ] Multi-page job with 2 copies: each copy contains every page.

### 3. Printable area / actual size
- [ ] Default margins: content is centered on the physical page at actual size; sheet edges in the printer's unprintable margins may clip and the status names that condition.
- [ ] Printer with large unprintable margins: `[actual size; printer margins may clip sheet edges]` warning appears; the output is not scaled down.
- [ ] Borderless-capable printer: borderless mode selected in the driver for edge-to-edge output; the app does not scale the sheet.

### 4. N-up / imposition
- [ ] Multiple Copies Per Sheet (e.g. 2×3 labels on A4): tile count matches preview; cut marks do not overprint neighboring tiles.
- [ ] Multiple Pages Per Sheet (sequential N-up): page order is left-to-right, top-to-bottom.
- [ ] Crop marks: interior marks fit within gutter; zero-gutter mode draws no interior marks.
- [ ] Start row/column offsets honored.
- [ ] Booklet (2-up saddle stitch): sides are ordered front/back; user prints duplex "flip on short edge"; blank padding pages are blank; creep moves inner pages toward the spine; 4-page and 8-page documents verified. See the Booklet section below.
- [ ] Mirror output: text/images mirrored when enabled.

### 4a. Cutting bleed (Multiple Copies, Multiple Pages, Mixed Tiles)
- [ ] Cutting bleed 0: output matches the existing layout exactly.
- [ ] Cutting bleed 1 mm/side: final 86Ã—54 mm tile prints at 88Ã—56 mm; cut borders/crop marks remain at 86Ã—54 mm.
- [ ] Printed footprints do not overlap; gaps apply between printed bleed edges; final trim gap includes 2Ã— bleed.
- [ ] N-up auto capacity changes as expected: 1Ã—1 on PVC ID Sheet drops from 7Ã—11 (77) to 6Ã—10 (60) tiles at 1 mm/side.
- [ ] Mixed tiles using Fill (or Fit that already fills the final tile) scale artwork into the bleed; letterboxed Fit tiles keep their fit.
- [ ] One-page and Booklet layouts do not enlarge for cutting bleed.
- [ ] Preview, Windows print, and PDF all show the same enlarged footprint and final trim marks.

### 5. Booklet specifics (2-up saddle stitch)
- [ ] 4 pages: Side 1 = pages 4 | 1, Side 2 = pages 2 | 3.
- [ ] 8 pages: sides = 8|1, 2|7, 6|3, 4|5.
- [ ] 5 pages: padded to 8; pages 6–8 are blank; no crash.
- [ ] Creep 0 pt; creep 2 pt: inner sheet pages shift toward the spine by sheet index × creep; outer sheet unchanged.
- [ ] Print duplex flip-on-short-edge; fold; page order reads correctly. (Printer duplex is external to the app; the app emits one side per PDF/print page.)
- [ ] If the target sheet cannot fit two document pages: clear error before printing.

### 6. Error handling
- [ ] Printer offline / spooler error: clear warning, no panic, app remains usable.
- [ ] Cancel a long print job: job stops at the next sheet boundary, partial pages are noted, printer queue can be cleared manually.
- [ ] Print while another PDF/ONNX job is running: blocked with a clear message.
- [ ] Print to File is disabled or handled safely (no silent `PRN`/invalid output).
- [ ] No 0-byte `DirectML.dll` is present beside the executable; Windows System32 DirectML is used.

### 7. Layout/orientation cross-checks
- [ ] A4 document printed on A4 printer: 100% / actual size.
- [ ] A4 document with custom target (A3) and printer A4: the A3 sheet is centered on the A4 physical page at actual size; content outside A4 clips and the clipping warning appears; no scaling.
- [ ] Text, table, shape, rotated element, and picture crop match the PDF proof.
- [ ] Crop marks are outside the trim and inside the sheet margin.
- [ ] Single-page PDF with `Include Crop & Bleed Marks`: MediaBox = page + 2×bleed, TrimBox = page inset.
- [ ] N-up PDF: TrimBox = MediaBox = sheet size.

## Sign-off

| Item | Result | Tester | Date | Notes |
|---|---|---|---|---|
| Microsoft Print to PDF | | | | |
| Laser A4 | | | | |
| Inkjet Letter | | | | |
| Label/custom | | | | |
| Booklet duplex | | | | |
| Cancel/spooler errors | | | | |

Attach `print-diagnostics.txt` and the generated PDFs to the release notes. Hardware results are
environmental and cannot be replaced by CI.
