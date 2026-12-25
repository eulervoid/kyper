# Controls screen

What every button and key does, and changing it (`docs/PLAN.md` §3.2,
`kyper_client/src/controls_screen.rs`; the drawings are in `icons/devices`).

- `controller-xbox.png`, `controller-playstation@2x.png`: a row has the focus, and what it is on
  lights up in the drawing.
- `controller-playstation-waiting.png`: a row waits for its button.
- `controller-switch-swapped.png`: the brake took X from swapping weapons; both are marked.
- `keyboard-mouse.png`: the keys in use stand out.
- `letting-go.png`: clamped onto a rock, the back button is beside the drill's icon
  (`KYPER_QUICKSTART=1 KYPER_SEED=7 KYPER_NO_AI=1 KYPER_AIM=-1,0
  KYPER_HOLD=beam@1-3,interact@2-2.1`, `KYPER_SCREENSHOT_SECS=14`).
- `in-match-menu.png`, `in-match-split-screen.png`: the menu, where E and Q confirm and close, and the
  screen over a split-screen match, for the device that opened the menu.

Screenshots: `KYPER_QUICKSTART=settings KYPER_CONTROLLER=xbox|playstation|switch
KYPER_PRESS=up,enter,...` (no `KYPER_CONTROLLER` for the keyboard), with a fresh
`KYPER_PROFILE_DIR`, as changes are saved there; in a match `KYPER_QUICKSTART=1 KYPER_MENU=1
KYPER_PRESS=down,down,down,down,down,down,enter`. All drawings at once, with the `device_sheet` test:
`KYPER_DEVICE_SHEET=/tmp/sheet.rgba cargo test --workspace device_sheet -- --ignored --nocapture`,
then `magick -size 1160x2800 -depth 8 rgba:/tmp/sheet.rgba
sheet.png`.
