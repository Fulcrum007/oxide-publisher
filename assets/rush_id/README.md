# Built-in Rush ID templates

These `.oxpub` containers are compiled into the executable by
`src/builtin_templates.rs` and appear under **File → New → Rush ID Templates**.
Each container is self-contained: `document.json` plus the replaceable sample
portrait `assets/rush_id_placeholder.png`.

Source files were the user's saved custom templates in the app-data
`templates` folder. The built-in copies correct stale document titles, merge
duplicate 1×1/2×2 tile specs into copy counts, and embed the sample photo so
the presets do not depend on `%APPDATA%` paths.

Contents:

* Rush ID 1x1 - 3R - 8pcs
* Rush ID 2x2 - 5R - 6pcs
* Rush ID Passport - 5R - 8pcs
* Rush ID Combo A - 3R - 2pcs 2x2 - 4pcs 1x1
* Rush ID Combo B - 5R - 4pcs 2x2 - 8pcs 1x1
* Rush ID Combo C - 4R - 4pcs Passport + 6pcs 1x1

The original custom file was named 2×2, but Combo C's saved tiles are four
35×45 mm Passport tiles plus six 1×1 tiles. The built-in label and tooltip now
match that actual mix.
