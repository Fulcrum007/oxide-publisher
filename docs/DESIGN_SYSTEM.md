# Oxide Studio Publisher — Design System (v1.4 "Clarity")

This is the working design reference for the Windows desktop app. It borrows **principles** from
Apple's Human Interface Guidelines and Windows Fluent — hierarchy, restraint, consistency,
accessibility, platform-native file/print dialogs, document-centric feedback — while keeping the
density a prepress operator needs. It does not imitate macOS visuals on Windows.

## Principles

1. **Canvas first.** Chrome recedes; the page, guides and selection are the brightest things on
   screen. No saturated block competes with artwork.
2. **Dense, not cramped.** A 4 pt spacing rhythm and 24/26/28/34 pt control heights keep tools
   reachable without tiny hit targets or 9 pt labels.
3. **One accent action per surface.** Primary actions use the accent fill; secondary actions are
   quiet; destructive actions are outlined in danger red. Filter chips and active tabs use a soft
   accent fill with an accent icon, never a full neon block.
4. **One icon language.** All UI icons come from the bundled Phosphor regular font via
   `src/icons.rs`; emoji are not used as chrome icons. Icon-only controls always have a tooltip
   and an accessible label, and support Enter/Space when focused.
5. **Plain language.** Prefer verbs and specifics ("Export PDF", "Remove background") over
   jargon-only labels; technical terms that must stay ("Imposition", "Creep", "DEVMODE") are
   explained by inline help/tooltips or the README.
6. **Quiet surfaces, clear boundaries.** Panels use neutral surfaces with hairline borders and
   one soft shadow scale; selected/active states use accent-soft fills; focus uses a visible
   1.5 pt focus ring.

## Tokens (`src/theme.rs`)

### Spacing and shape

| Token | Value | Use |
|---|---:|---|
| `SPACE_1` | 4 pt | Tight pairs (icon + label, label + value) |
| `SPACE_2` | 8 pt | Default item gap, toolbar groups |
| `SPACE_3` | 12 pt | Card padding, section internals |
| `SPACE_4` | 16 pt | Dialog padding, major groups |
| `SPACE_5` | 24 pt | Empty-state breathing room |

Radii: `RADIUS_SM` 5 (controls/chips), `RADIUS_MD` 7 (cards/inputs), `RADIUS_LG` 10
(windows/dialogs). Control heights: compact 24, toolbar 26, default 28, large 34; icon buttons
28×28. Panels: tool rail 48, sidebar 316, top bar 34.

### Type scale

| Token | Size | Use |
|---|---:|---|
| `TYPE_CAPTION` | 10.5 | Metadata, helper text (never smaller) |
| `TYPE_SMALL` | 11 | Secondary body/help |
| `TYPE_LABEL` | 12 | Buttons, field labels |
| `TYPE_BODY` | 12.5 | Default text |
| `TYPE_SECTION` | 13 | Inspector section headings (semibold) |
| `TYPE_TITLE` | 15 | Dialog titles (semibold) |
| `TYPE_DISPLAY` | 18 | Window/empty-state headings (semibold) |

The app keeps the Windows system font (Segoe UI family on Windows) and uses the custom semibold
family only for headings/buttons.

### Colour and contrast

Palette fields are semantic: `panel_bg`, `deck_bg`, `surface`, `surface_hover`,
`surface_active`, `input_bg`, `ribbon_bg`, `border`, `text_main`, `text_muted`,
`text_disabled`, `accent`, `accent_hover`, `accent_soft`, `on_accent`, `success`, `warning`,
`danger`, `focus_ring`, `selection_box`, `handle_border`, plus the print/guide colours.

Automated tests (`theme::tests::light_and_dark_palettes_meet_text_contrast_targets`) enforce:

- primary text on panel ≥ 7:1;
- muted text on panel and on cards ≥ 4.5:1;
- accent text on panel ≥ 4.5:1;
- primary-button label (`on_accent`) on accent ≥ 4.5:1;
- success/warning/danger text on cards ≥ 4.5:1.

In dark mode the accent is brightened and `on_accent` becomes a dark ink, because white text on a
bright blue accent does not meet small-text contrast. Any accent-filled control must use
`pal.on_accent` for its label/icon.

## Components (`src/ui_kit.rs`)

- **Typography helpers:** `text_caption`, `text_label`, `text_body`, `text_section`, `text_title`,
  `text_display`, `text_muted`, `text_accent`, `icon_text`.
- **Icon buttons:** `icon_button` / `icon_button_enabled` — borderless 28×28, hover surface,
  active accent-soft chip, focus ring, keyboard activation, accessible label + tooltip.
- **Command buttons:** `primary_button` (accent fill), `secondary_button` (surface + border),
  `ghost_button` (transparent), `danger_button` (danger outline/ink), `toolbar_button`
  (icon + label; active soft chip).
- **Menus:** `menu_item(ui, icon, label, shortcut)` with right-aligned shortcut text.
- **Containers:** `card`, `section` (collapsing inspector group with icon heading), `badge`
  (neutral/accent/success/warning/danger tones), `empty_state`, `nav_row`, `toolbar_separator`,
  `section_rule`.
- **Dialogs:** `dialog_window` (icon + title, fixed width, padded, centered, resizable optional)
  and `dialog_footer` (separator + right-aligned actions; add primary first, then Cancel).
  Dialogs keep platform-native file/print dialogs for OS integration.

## Iconography

`egui_phosphor` 0.5 (MIT/Apache-2.0; Phosphor Icons MIT) targets egui 0.27 exactly. The font is
added as a fallback to the proportional family **and to every custom/document family**, so icons
inside semibold headings and document font previews do not become tofu. `src/icons.rs` maps
semantic names (`SELECT`, `IMAGE`, `CROP`, `MORE`, `PROPS`, …) to Phosphor glyphs. When adding a
UI action: pick an existing semantic name; if none fits, add one constant in `icons.rs` rather
than typing a glyph or emoji in a panel.

## Platform conventions

- Keep Win32 `PrintDlg`, `IFileOpenDialog`/`IFileSaveDialog`, `MessageBox`-style confirmations and
  native window chrome where they matter for Windows users; custom egui dialogs are reserved for
  app workflows that have no native equivalent (recovery, job progress, data merge, spread
  preview, Print Setup preview).
- Keyboard shortcuts remain `Ctrl+…` (Windows), shown in menu rows. Focus rings and Tab order
  follow the platform; icon buttons are focusable and activate on Enter/Space.
- Do not introduce macOS-only patterns (traffic lights, menu bar at top of screen, SF Symbols,
  Apple font) into the Windows build. The HIG borrow is conceptual.

## What this pass deliberately did not do

- No full Activity/Inbox-style sidebar or document browser; the tool rail + inspector model is
  right for an expert DTP workspace.
- No 44 pt touch targets: this is a mouse/keyboard Windows app; 28 pt controls with 4–8 pt gaps
  are the desktop-appropriate scale. Touch/trackpad users still get generous icon hit areas.
- No localization framework yet; copy is short and label-based, so future extraction is simple.
- No motion system beyond egui's standard hover/press feedback and reduced-motion-friendly
  transitions (no decorative animation).
- Table cell and inline text editing remain single-line/canvas-managed; see README limitations.

## Verification checklist

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test` (palette contrast + UI-kit headless layout tests included)
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] Light and dark mode at 1900×1000; 1400×900 toolbar rows; 125% UI scale
- [ ] Tool rail, topbar overflow menu, inspector sections, menus, Print Setup, recovery, job
      progress, data merge, spread preview
- [ ] Screenshots stored under `target/release/ui-verification/`
