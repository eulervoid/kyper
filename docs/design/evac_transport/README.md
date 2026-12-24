# Evac transport, docking and the warp

What PLAN §6.5 describes (`kyper_client/src/docking.rs`, `warp.rs`, `lighting/warp_material.wesl`,
`tools/cad/kyper_cad/transport.py`). All are quickstart matches with `KYPER_QUICKSTART=1 KYPER_SEED=3
KYPER_NO_AI=1`, a series each (`KYPER_SCREENSHOT_SECS=5,5.1,...`), cropped, in reading order. The
times depend on how long the start takes; shift them if a series misses the moment.

- `docking.jpg`: beamed, reeled in with the arms open, gripped, pulled into the berth, away.
  `KYPER_SHIP_AT=-4,-108 KYPER_TRANSPORT_AT=0,-93 KYPER_CAMERA_HEIGHT=40 KYPER_AIM=0.05,1
  KYPER_HOLD=beam@0.2-1.2,interact@0.8-0.9`, 2 to 9 s.
- `warp_in.jpg`: the lane's front moving on, the rift cracking open, the hull coming through, the
  rift closing. `KYPER_SHIP_AT=-9,-88 KYPER_TRANSPORT_AT=0,-93,4`, 2.8 to 5.8 s
  (the blast on the left is a seeker's).
- `warp_out.jpg`: diving into the rift, then the jet. `KYPER_SHIP_AT=-14,-245
  KYPER_TRANSPORT_AT=0,-222,1`, 15.6 to 20.5 s (it waits 10 s first).
- `warp_blocked.jpg`: a rift over a rock, which shows best how it bends space; the lane is blocked,
  so it closes again. `KYPER_SHIP_AT=-9,-78 KYPER_TRANSPORT_AT=8,-76,4`, 3.2 to 4.6 s.
- `guards.jpg`: a squad coming in. `KYPER_SHIP_AT=-9,-88 KYPER_GUARD_SQUAD_AT=8,-88,2.6`, 2.6 to 3.5 s.
