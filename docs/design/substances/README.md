# Substances

How Brack, Halcene, Morvane and the gas Ethrine look (PLAN §6.2, §6.4, §12.2), 2026-12-24. All at Retina scale
except `rocks_in_match.png` and `trade.png`, with `KYPER_QUICKSTART=1 KYPER_NO_AI=1 KYPER_SEED=6`.

- `rocks_starlight.png`, `rocks_shadow.png`: the same six rocks in the star's light and in the
  shadow of a structure, away from any ship's light. From top to bottom Brack, Halcene and
  Morvane; on the left poor (`0.5` drills), on the right rich (`1.2`). With `KYPER_NO_FOG=1
  KYPER_AIM=-1,0 KYPER_CAMERA_HEIGHT=62` and, for the shadow, `KYPER_SHIP_AT=17,-5
  KYPER_ROCKS="28.5,6,4,brack,boulder,0.5;37.5,6,4,brack,boulder,1.2;28.5,-4.5,4,halcene,boulder,0.5;37.5,-4.5,4,halcene,boulder,1.2;28.5,-15,4,morvane,boulder,0.5;37.5,-15,4,morvane,boulder,1.2"`;
  for the starlight, all of it 25.5 m farther right.
- `rocks_in_match.png`: poor ones above, rich ones below, a bare one on the right, from 50 m.
- `loose.png`: `KYPER_DROP=1`'s chunks from 28 m: from top to bottom Bracene, Morvane, Pressed
  Brack, Halcene and Brack, of 6, 3, 1 and 30 units.
- `machines.png`: a synthesizer with its tanks of Brack and Halcene, canisters, and a compressing
  rig on a rock with Brack (`KYPER_RIG=compressing KYPER_SYNTHESIZER=-9,-8,4`).
- `trade.png`: icons and names, the frames and names in the class colours (§12.2).
- `gas_vented.png` (2026-12-25): 90 units of Ethrine, 0.6, 1.5, 4 and 9 s after shots opened the rock, with
  `KYPER_SEED=7 KYPER_SHIP_AT=0,0 KYPER_AIM=0,1 KYPER_ROCKS="0,13,5,ethrine;13,2,4" KYPER_HOLD=fire@2.5-3`.
- `gas_found.png` (likewise): a puff in the headlight beside a gas rock that a prospector found,
  with its callout, and an arrow with a ring to another one.
