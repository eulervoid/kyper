# The inventory overlay

The overlay of PLAN §6.9 (`kyper_client/src/inventory_overlay.rs`), open in a quickstart
match (`KYPER_QUICKSTART=1 KYPER_SEED=7 KYPER_NO_AI=1`, quantised to 256 colours).

- `catch.png`: a tap of the beam button caught a wreck, which opened the overlay and locked
  the beam (`KYPER_SHIP_AT=29.7,-14 KYPER_AIM=0,1 KYPER_HOLD=beam@1-1.3`,
  `KYPER_SCREENSHOT_SECS=9`); the last hint says how to let go.
- `wreck.png` (and `swap.png`; both from before the beam opened the overlay by itself: today
  leave out the `inventory` press, which would close it, and put the ship by a wreck the log
  names): next to a wreck whose beam has opened its hatches (`KYPER_SHIP_AT=-55,-16
  KYPER_AIM=0,1 KYPER_HOLD=beam@1,inventory@16-16.1`, `KYPER_SCREENSHOT_SECS=20`), the hold
  full of mining rigs and a shield charge (`KYPER_ITEMS`). The focused large engine doesn't
  fit: it and the mining laser are dimmed, and the mining rig row is marked as making room
  for it.
- `swap.png`: the same, a South later (`inventory_confirm@17-17.1`): the focus is on the
  marked rig, the large engine is marked as what room is made for, and the hint says the
  next South swaps them.
- `canister.png`: towing `KYPER_DROP`'s canister (`KYPER_AIM=-1,0.2
  KYPER_HOLD=beam@1,inventory@3-3.1`, `KYPER_SCREENSHOT_SECS=5`): its rare crystals in
  NEARBY, which lists only what the beam holds.
- `take.png`, `pickup.png`: the beam on one of `KYPER_DROP`'s pickups (`KYPER_CONTROLLER=xbox
  KYPER_AIM=-0.5,1 KYPER_HOLD=beam@1`): its callout names the button that takes it, the others
  only what they are; and with the overlay open (`inventory@3-3.1`), the pickup in NEARBY.
- `keyboard.png`: the same on the keyboard, where E takes and Q closes.
- `crystals_take.png`, `crystals_nearby.png`, `crystals_split.png`: the beam on one of
  `KYPER_DROP`'s chunks of crystals (`KYPER_CONTROLLER=xbox KYPER_AIM=1,0 KYPER_HOLD=beam@1`), of
  6, 3, 1 and 30 units per kind: its callout says units, weight and the button; with the overlay
  open (`inventory@3-3.1`), its row in NEARBY; and in split-screen.
- `crystals_spill.png`: a canister shot open (`KYPER_AIM=-1,0.2 KYPER_HOLD=fire@0.5-3.5`): its 40
  units, on the left, lie about in a few chunks of different sizes.
- `split.png`: split-screen (`KYPER_QUICKSTART_PLAYERS=2`): the left view's overlay on its
  left edge, the columns stacked to keep clear of the ship.
- `mounted.png`: `KYPER_DROP`'s canister reeled onto the hull (`KYPER_SEED=3 KYPER_AIM=-1,0.2
  KYPER_HOLD=beam@0.5-3,reel_in@0.5-3,inventory@4-4.1 KYPER_CAMERA_HEIGHT=20`,
  `KYPER_SCREENSHOT_SECS=5`): it hangs on the cargo pod's left flank, its fill strip showing,
  and is a HOLD row under `ON THE HULL`.
- `scrolled.png`, `split_scrolled.png`: a hold with more kinds than fit (one of everything, put
  there by a temporary patch): the list followed the focus down to a module, and in split-screen
  the wheel scrolled only the left player's list. The other screenshots are from before the
  panel had a fixed size.
