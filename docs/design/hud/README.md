# HUD redesign: variants

Four ways to make the HUD strip (`kyper_client/src/hud.rs`) simpler: icons and small diagrams instead of labelled text columns. They share one set of icons and differ in **where** things go. `0-current.png` is today's strip for comparison.

Each variant has four images over a real game screenshot (seed 3, the ship under a big rock):

- `<variant>-main.png`: one view, 1280×720, at true scale (11 px Departure Mono, as in the game)
- `<variant>-main@2x.png`: the same at 2×, to look at the icons up close
- `<variant>-split.png`: split screen, with player 1 on keyboard and player 2 on an Xbox gamepad
- `<variant>-sheet.png`: the icons and their states at 2×, the prompts for each device, and where the variant puts the HUD and the notices

**The situation** is the same in every variant. Player 1 is mid-match (02:41) and **drilling a rock with rare crystals**. Their shield is at 55 %, a **probe is ready** (2, `[R]`), the hold has 16 of 32 crystals (common and rare, plus some cargo), and they are **glimpsed**. Two notices are showing. In split screen, player 2 is idle with a hit hull, a rocket ready (`[RB]`) and their **evac incoming** (T-12), with a `CLEAR THE LANE` notice.

## The variants

| | Variant | Idea | Notices go |
|-|-|-|-|
| A | **Strip** (`a-strip-*`) | Keep today's framed bottom strip and its order, but drop the labels: icons and gauges only. It is about 560 px wide, so it stays **one row in split screen** (today it needs two). The least change. | A lane of their own, 3 lines high, right above the strip; prompts go above the lane |
| B | **Corners** (`b-corners-*`) | Split the HUD by subject. The **ship** goes bottom left: a diagram of the ship with the shield as a ring of segments around it and the hull as bands inside, plus the gun and the item. The **haul** goes bottom right: drill, hold, canisters, banked and evac. The **match** goes top centre: clock and signal. The bottom centre stays free for the world. | Top centre, hanging under the clock |
| C | **Around the ship** (`c-ship-*`) | What matters in a fight sits on a thin ring around your own ship, where your eyes already are: the shield as the lower arc, the hull as ticks inside it, gun heat on the left, the signal eye and the item beside the ship. The drill icon only shows while the drill works. The haul is one quiet line along the bottom edge and the clock sits top right. The most radical, and the one that most needs a playtest: the ring shares the space with the beam, rocks and the ship's own shield. | Top centre |
| D | **Rail** (`d-rail-*`) | One narrow instrument column on the view's outer edge, read top to bottom: clock, signal, shield and hull as vertical bars, gun, item, drill, the hold as a **tube filling in layers** of crystal colour, canisters, banked, evac. Vertical gauges suit the narrow halves of a split screen, where the rails sit on the outer edges. | Bottom centre, where the strip used to be; prompts above them |

**My pick:** D. It reads in one sweep, gives the notices the whole bottom centre, and works best in split screen. A is the safe choice if the strip should stay. B's ship diagram (shield ring, hull bands) could replace D's two bars in a mix.

## Shared icons (on every sheet)

- **Shield and hull:** the shield as 10 segments in `SHIELD_COLOR`, the last one partly lit. The hull has one cell per gun hit it can take, as today. A broken shield flashes the track, and a low hull lights its last cell.
- **Hold:** a gauge in runs of each crystal kind's colour, with other cargo (items, modules) in grey and a tick every 8 units. It lights up when full.
- **Drill:** a side view of the ship's nose, the bit and the rock:
  - *idle*: bit stowed, no rock
  - *approaching*: chevrons up towards the rock
  - *drilling*: arms clamped, bit in the rock, in the crystals' colour
  - *releasing*: arms open, chevrons back down
- **Signal:** an eye, over today's concealment meter (with its threat mark):
  - *hidden*: closed
  - *glimpsed*: half open, with the upper lid dashed
  - *exposed*: open and inverted, like today's `SEEN` block, the one thing worth shouting about
- **Evac:** an arrow lifting off a pad, in a ring:
  - *ready*: dim, with the beacon key
  - *calling*: the ring fills while the beacon is held
  - *incoming*: an orange ring that counts down the warp
  - *lane blocked*: struck through, then the cooldown
- **Prompts:** keyboard keys and gamepad buttons share one keycap. PlayStation face buttons are drawn as their shapes, because the labels (`SQUARE`, `CROSS`) are too long for a keycap.
- **Clock and counts** stay as text: numbers read faster than any gauge.

## Notes

- **Crystal kind colours** (teal common, violet rare) are placeholders: the mining redesign that brings crystal kinds is not on `main` yet, so these follow whatever colours it picks.
- **Split screen** is composed from two cropped single-view screenshots: split-screen screenshot runs currently panic (draft task #oypv7x). In the game, a split view's camera sits a little higher.
- **The drill states** follow the beam-drilling task (#tjcuuf): `Idle`, `Approaching`, `Drilling` and `Releasing`. Its `Clamping` state could share the drilling icon with the arms half closed.

## Regenerating

The mockups are plain HTML and SVG in `src/`. The variant files are `a-strip.html` to `d-rail.html`. The shared parts are `icons.js` (the icons and the situation), `sheet.js` (the detail sheet) and `hud.css` (the palette and the font from `crates/kyper_client/assets/fonts`). Render them with:

```sh
docs/design/hud/src/render.sh            # every variant
docs/design/hud/src/render.sh b-corners  # one
```

It needs headless Chromium (Playwright's, or set `CHROME`) and ImageMagick (`magick`), which cuts the PNGs to 256 colours. The backgrounds `src/bg-*.png` come from `KYPER_SEED=3 KYPER_NO_AI=1 KYPER_SHIP_AT=-126,92 KYPER_QUICKSTART=1 KYPER_SCREENSHOT=…` with the HUD left out (a local, uncommitted change).
