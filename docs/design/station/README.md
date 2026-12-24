# The base station: the Outpost

**Built** (2026-12-24): PLAN §7.4 describes the model and how it is drawn, §11.8 the room the panel leaves for it, §12.4 what it will grow into. The pictures are screenshots of the game.

- `station-tab.jpg`: the STATION tab (PLAN §11.8): a fabricator's next level and a thing that takes a higher level, each with its cost in the footer, an unknown blueprint, and a data core being decoded.
- `new-blueprints.jpg`: the results of a match that brought two blueprints.
- `tabs.jpg`: the other four tabs in the smallest window, 1280×720. The station is seen at a different turn on each.
- `full-hd.jpg` (1920×1080) and `ultrawide.jpg` (2560×1080): the LOADOUT tab with more room.
- `turn.jpg`: once round in steps of 60°. The star stays where it is, so the shadows move over the station.
- `full-and-eco.jpg`: Full on the left, Eco on the right.

The model comes from `tools/cad/kyper_cad/station.py` (`tools/cad/build.py` builds it). To take such a picture:

```sh
KYPER_SEED=6 KYPER_QUICKSTART=match KYPER_STATION_TURN=60 \
  KYPER_SCREENSHOT=/tmp/station.png KYPER_SCREENSHOT_SIZE=1920x1080 ./target/debug/kyper
```

`KYPER_STATION_TURN` holds the station still at that many degrees; without it, it turns once in 150 s.

`station-tab.jpg` is `KYPER_QUICKSTART=station` with a stocked profile in `KYPER_PROFILE_DIR` and
`KYPER_PRESS=up`, then `right` and as many `down` as it takes; for the data core
`KYPER_PRESS=up,down,down,down,enter KYPER_SCREENSHOT_SECS=4.8`.
