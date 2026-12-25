# Buttons in prompts

Every prompt draws the button it names as it looks on the player's device
(`kyper_client/src/icons/caps.rs`), inside its line of text (`prompt.rs`).

- `sheet@4x.png`: every cap at 4× its size, white as drawn (tinted on screen). Rows: Xbox,
  PlayStation, Switch; d-pad, sticks (moved, pressed) and an action without an input; mouse
  (moved, wheel, left, middle, right, back, forward); keys. Made with the `icon_sheet` test:
  `KYPER_ICON_SHEET_OF=caps KYPER_ICON_SHEET=/tmp/sheet.rgba cargo test --workspace
  icon_sheet -- --ignored --nocapture`, then `magick -size <w>x<h> -depth 8 rgba:/tmp/sheet.rgba
  -background '#2a2a2a' -flatten sheet.png`.
- `hud-strip@2x.png`, `overlay@2x.png`: the strip with the canister prompt, and callouts with
  the inventory overlay's hints, for Xbox, PlayStation, Switch and keyboard.
- `item-menu@2x.png`: the item menu's hint.
- `details@2x.png`: item descriptions at the base station, for Xbox, PlayStation and keyboard.
- `base-station-*.png`: the hints, and the list of controls before it got a screen of its own
  (`../controls`); the PlayStation one after the type
  was changed on that page.

Screenshots: `KYPER_CONTROLLER=xbox|playstation|switch` (none for the keyboard).
