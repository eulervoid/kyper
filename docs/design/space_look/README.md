# The space look: dust motes and stars

The motes and stars of PLAN §7.4 (`kyper_client/src/dust_motes.rs`, and
`kyper_client/src/starfield.rs`), in a quickstart match (`KYPER_QUICKSTART=1 KYPER_SEED=6 KYPER_NO_AI=1
KYPER_SHIP_AT=0,0`, quantised to 256 colours).

- `before.png`, `after.png`: the old and the new look at 720p.
- `beam.png`: the headlight at Retina scale (`KYPER_SCREENSHOT_SCALE=2`), before and after.
- `flight.png`: the motes in flight (`KYPER_MOTION_REPORT=60`), at Retina scale.
- `parallax.png`: two shots with the ship 10 m apart (red, then cyan), before and after. The
  rock is in the plane; the less a star's two dots lie apart, the further away it looks.
- `parallax-split.png`: the same in split-screen, after.

Fewer motes in layers further apart (4 → 0.25 per m², −1.5/1/3.5 m → −12/1/12 m), before on
the left, after on the right:

- `sparse-motes.png`: the headlight in open space, and beside a rock (`KYPER_SHIP_AT=65.6,-100`).
- `sparse-motes-modes.png`: Eco (`KYPER_GRAPHICS=eco`), and one view of a split screen.
- `sparse-motes-flight.png`: after only, in flight, contrast doubled. The motes keep their
  brightness because TAA knows their motion (`MoteMotionMaterial`); without it, those 12 m off
  the plane turned into dark specks.

Stars with a soft core, a halo and a colour each, instead of flat discs:

- `star-halos.png`: before on the left, after on the right, magnified; from the top 720p,
  1440p (also Retina scale), Eco at 720p, and one view of a split screen at 720p.

Nothing ends in view past the arena's edge (`camera::farthest_seen`):

- `arena-edge.png`: the ship 25 m past the edge (`KYPER_SHIP_AT=250,20 KYPER_SCREENSHOT_SECS=0.6`),
  first as it is, then four times as bright. In each half: 16:9, before on the left and after
  on the right; below it 32:9 (`KYPER_SCREENSHOT_SIZE=2560x720`), before, then after.
