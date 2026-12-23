# Shield bubble, recharge and repair

The effects of PLAN §3.3 and §3.4 (`kyper_client/src/shield.rs`, `item_effects.rs`), close up. All are
quickstart matches with `KYPER_QUICKSTART=1 KYPER_SEED=6 KYPER_NO_AI=1 KYPER_GUARD_ALERT=off
KYPER_SHIP_AT=0,0 KYPER_WEAPON=cannon KYPER_SCREENSHOT_SCALE=2 KYPER_SCREENSHOT_SECS=6`. The times of
the presses depend on how long the start takes; shift them if a shot misses the moment.

- `ship.png`: a bolt on a full shield, on a weak one, and breaking it. `KYPER_DRIFTER=3.4,0.3,0,0
  KYPER_AIM=1,0.05 KYPER_HOLD=fire@4 KYPER_CAMERA_HEIGHT=16`, `KYPER_SHIELD=1`, `0.25`, `0.05`.
- `transport.png`: the same on a transport. `KYPER_TRANSPORT_AT=7,0 KYPER_AIM=1,0 KYPER_HOLD=fire@2.1
  KYPER_CAMERA_HEIGHT=24`, `KYPER_SHIELD=1`, `0.2`, `0.01`.
- `recharge.png`: a shield charge on a broken shield, on a weak one, and its finish.
  `KYPER_ITEMS=shield_charge KYPER_CAMERA_HEIGHT=12`, `KYPER_SHIELD=0 KYPER_HOLD=item@3.6-3.7`,
  `KYPER_SHIELD=0.3 KYPER_HOLD=item@3.75-3.85`, `KYPER_SHIELD=0 KYPER_HOLD=item@3.3-3.4`.
- `repair.png`: a repair kit in use, and its finish. `KYPER_ITEMS=repair_kit
  KYPER_PART_DAMAGE=0.5,0.5 KYPER_CAMERA_HEIGHT=12`, `KYPER_HOLD=item@3.6-3.7`, `item@3.3-3.4`.
