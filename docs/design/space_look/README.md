# The space look: dust motes and stars

The motes and stars of PLAN §7.4 (`kyper_client/src/render.rs`, `spawn_dust_motes` and
`spawn_starfield`), in a quickstart match (`KYPER_QUICKSTART=1 KYPER_SEED=6 KYPER_NO_AI=1
KYPER_SHIP_AT=0,0`, quantised to 256 colours).

- `before.png`, `after.png`: the old and the new look at 720p.
- `beam.png`: the headlight at Retina scale (`KYPER_SCREENSHOT_SCALE=2`), before and after.
- `flight.png`: the motes in flight (`KYPER_MOTION_REPORT=60`), at Retina scale.
- `parallax.png`: two shots with the ship 10 m apart (red, then cyan), before and after. The
  rock is in the plane; the less a star's two dots lie apart, the further away it looks.
- `parallax-split.png`: the same in split-screen, after.
