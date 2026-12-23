# The arena

The square arena of PLAN §2.4 (`kyper_sim::arena::ArenaConfig`): 10 × 10 grid cells, the
asteroid field in the inner 8 × 8 and an open ring round it. All in a quickstart match
(`KYPER_QUICKSTART=300 KYPER_SEED=5 KYPER_NO_AI=1 KYPER_GUARD_ALERT=off`), quantised to 256
colours.

- `whole-arena.png`: from 640 m up (`KYPER_CAMERA_HEIGHT=640
  KYPER_SCREENSHOT_SIZE=1000x1000`): one extraction zone on each side.
- `corner.png`: the ship in J10 (`KYPER_SHIP_AT=235,235`).
- `field-border.png`: where the field (left) meets the ring (`KYPER_SHIP_AT=200,-25`), with
  a satellite out in it.
- `zone-at-the-edge.png`: the red edge and zone G10's dashed outline 1.5 m inside it, in
  split-screen (`KYPER_SHIP_AT=75,235 KYPER_QUICKSTART_PLAYERS=2`).
- `lane.png`: a transport's lane straight across the nearest side
  (`KYPER_SHIP_AT=75,215 KYPER_HOLD=beacon`).
- `spar-leaving.png`: the megastructure sinking away past the edge on a 32:9 window
  (`KYPER_SHIP_AT=165,-245 KYPER_SCREENSHOT_SIZE=2560x720`).
