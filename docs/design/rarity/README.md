# The classes of rarity

Every thing has a class (PLAN §12.2, `kyper_sim/src/rarity.rs`), shown in the colour of its name
and of the frame round its icon: rare amber, exotic violet, legendary lemon. Common things have
neither. Taken with `KYPER_SEED=7 KYPER_NO_AI=1 KYPER_SCREENSHOT_SCALE=2`, quantised to 256
colours.

- `trade.png`: `KYPER_QUICKSTART=trade KYPER_PRESS=up,down,down,down`, with a stash that has
  things of all four classes. On the focused row the icon sits on a dark tile, and the details
  name the thing in its class's colour.
- `loadout.png`: the same stash and a hold (`KYPER_QUICKSTART=loadout`).
- `overlay.png`: HOLD and NEARBY of the inventory overlay, with callouts beside it, whose leader
  and shelf are the frame (`KYPER_QUICKSTART=1 KYPER_DROP=1
  KYPER_ITEMS=shield_charge,drone_probe,emp_rocket,flare KYPER_AIM=-0.28,1
  KYPER_HOLD=beam@1-9,reel_in@1.5-2.5,inventory@3-3.1`, `KYPER_SCREENSHOT_SECS=4.5`).
