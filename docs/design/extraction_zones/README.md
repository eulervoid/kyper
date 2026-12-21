# Extraction zones

The extraction zones of PLAN §6.5 (`kyper_sim::extraction_zone`, `kyper_client/src/render.rs`
`add_extraction_zone_visuals`, `draw_zone_pointers`), in a quickstart match
(`KYPER_QUICKSTART=1 KYPER_SEED=1 KYPER_NO_AI=1`, quantised to 256 colours). This seed's
zones are B7, B2, H3 and G8.

- `no_zone.png`: at the spawn, out of every zone: the evac cell says `NO ZONE / B7` (the
  nearest), and faint orange arrows at the view's edges point to the four zones.
- `inside_b7.png`: in B7 (`KYPER_SHIP_AT=-158,84`): its dashed rim and name; the beacon's
  keycap shows, as it can be called here. The red line at the left is the arena edge.
- `calling_b7.png`: the same, holding the beacon (`KYPER_HOLD=beacon`): the short lane in
  from the edge.
