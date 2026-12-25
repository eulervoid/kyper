# Icons for every item, weapon and module

The base station's 16×16 pixel art (`base_station::catalog`) replaced by the HUD's vector
line drawings (`kyper_client/src/icons.rs`), one icon per thing, the same everywhere.

- `sheet@4x.png`: every icon at 4× its HUD size, white as drawn (tinted on screen): HUD
  gauges, weapons, items, modules (two rows), clamp and drill, signal and evac (the buttons in prompts: `../button_caps`). Made
  with the `icon_sheet` test: `KYPER_ICON_SHEET=/tmp/sheet.rgba cargo test --workspace
  icon_sheet -- --ignored --nocapture`, then `magick -size <w>x<h> -depth 8 rgba:/tmp/sheet.rgba
  -background '#2a2a2a' -flatten sheet.png`.
- `details-size@2x.png`: every thing at the details panel's size (56 px) at 2×, tinted in
  its accent colour.
- `before-*@2x.png`, `after-*@2x.png`: the loadout and trader tabs with their details
  panels, before and after (`KYPER_QUICKSTART=base` or `trader`,
  `KYPER_SCREENSHOT_SCALE=2`, a fresh `KYPER_PROFILE_DIR`).
