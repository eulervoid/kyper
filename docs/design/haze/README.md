# The haze's star shadows

Star shadows in the haze of open space, averaged over a slab round the plane instead of cut out
of a sheet (PLAN §7.4, *Open space*; `kyper_client/src/lighting/haze.rs`). In a quickstart match
(`KYPER_QUICKSTART=1 KYPER_SEED=6 KYPER_NO_AI=1`), quantised to 256 colours; before on the left,
after on the right.

- `big-rock.png`: `KYPER_SHIP_AT=30,-50`.
- `small-rocks.png`: rocks of 1, 1.5, 2 and 3 m beside a bigger one, `KYPER_SHIP_AT=180,20
  KYPER_ROCKS="172,10,1;182,8,2;192,6,3;170,30,1.5"`.
- `megastructure.png`: `KYPER_SHIP_AT=0,0`.
- `flight-full-eco.png`: after only, in flight (`KYPER_MOTION_REPORT=60`), Full on the left and Eco
  on the right.
- `footprint.png`: after only, with the sim's footprints (F5) in orange: they run through the
  middle of the fade.
