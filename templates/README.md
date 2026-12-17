# LGU Calibration Sticker Template

`LGU Calibration Sticker Template.oxpub` is a 4.5 × 4.5 in editable mockup with
fictional LGU details. It is intended as a starting point, not an official sticker.

- Fictional LGU: **Lungsod ng Masigla, Lalawigan ng Tagumpay**
- Year: 2027
- Serial field: `{#serial}` (5-digit, page-numbering section)
- Ordinance: `C-024 - Series of 2027`
- Artwork layers: **Background & Emblems** and **Editable Text & Details**
- No external images: the seal, badges, hall line art, and mark are editable vector shapes

To use it in Oxide Studio:

- Open the `.oxpub` file directly, or
- Copy it into the app's custom templates folder
  (`%APPDATA%\OxideStudioPublisher\templates`) and choose
  **File → New from Custom Template → LGU Calibration Sticker Template**.

Regenerate the template and preview from the repository root:

```powershell
cargo run --example make_lgu_sticker_template
```

The preview is `LGU Calibration Sticker Preview.png` (300 DPI, 1350 × 1350).
