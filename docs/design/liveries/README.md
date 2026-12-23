# Liveries

The ship colours of PLAN §7.4 (`kyper_client/src/livery.rs`). Keep them in full colour: quantised to
256 colours, the paint turns grey. The order is that of `ShipColor::ALL`: cyan, azure, teal, green,
lime; yellow, orange, vermilion, pink, sand. The first three are quickstart matches with
`KYPER_QUICKSTART=1 KYPER_SEED=6 KYPER_NO_AI=1`.

- `starlight.png`: `KYPER_SHIP_COLORS_AT=14,0 KYPER_SHIP_AT=14,-7 KYPER_AIM=0,-1
  KYPER_CAMERA_HEIGHT=30`.
- `shadow.png`: most of them in the star shadow of the megastructure
  (`KYPER_SHIP_COLORS_AT=-14,7 KYPER_SHIP_AT=-15,0`, the rest as above).
- `headlight.png`: two runs side by side, with the own ship (lime) at `KYPER_SHIP_AT=11,-10` and
  `17,-10` (`KYPER_SHIP_COLORS_AT=14,-1 KYPER_AIM=0,1 KYPER_CAMERA_HEIGHT=32`), so that the cone
  reaches most of the colours.
- `own_and_other.png`: two players on a `kyper_server`, in orange and vermilion. The own ship
  burns cyan, the other one red-orange.
- `loadout.png`: the swatches on the LOADOUT tab, lime just picked.
