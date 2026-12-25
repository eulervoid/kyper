## General
- We are still in rapid development mode, so you don't need to worry about braking changes
- When running kyper in the background for testing or taking screenshots, use the BlackHole audio device (`KYPER_AUDIO_DEVICE=BlackHole`), so that sound does not get sent to the real audio out; `KYPER_SCREENSHOT` runs pick it on their own

## Design
- Check design decisions against the game and its rules in `docs/PLAN.md`: the concept in §1, the look (art direction) in §7.4
- Don't be afraid to question previous assumptions if something does not click
- Consider future implications of your changes, but lean towards simplicity and **don't over-engineer**
- Use precise language and take great care that the names and concepts you use are descriptive and consistent 
- When two concepts compete for one name, don't separate them with a synonym or a prefix.
  - For example, don't use `Settings` and `Config` to describe two different types of configuration object. 
  - Make what separates them part of the name and keep the rest of the name consistent, like `InputConfig` and `OutputConfig`
- Practice type driven design and make illegal states unrepresentable
- Model domain states with algebraic data types (enums) so each variant carries only the data valid for that state
- Avoid boolean flags and stringly-typed values when an enum describes the options; avoid `Option<T>` pairs that must be both `Some` or both `None`
- Match exhaustively: avoid `_ =>` wildcard arms on enums we own, so adding a variant produces compiler errors at every place that needs updating
- Encode state machines in types, either as enum variants or typestate (distinct types per state), so invalid transitions fail to compile
- Wrap primitives in newtypes for domain concepts where mixing up or corrupting a value would be costly or hard to notice (e.g. `UserId` vs `OrderId`) 
  - If a type from the ecosystem exists (`url::Url`, `std::num::NonZero*`, `non-empty-string`, `jiff`), use it; don't hand-roll one
  - Before adding a newtype, name the bug it prevents and the places that rely on its invariant; if there is no concrete bug, use the plain type
  - Keep fields private and validate once in a constructor (`TryFrom`/`parse`) for the types that do pass this test
- **DON'T OVERDO IT**: if you can't clearly justify why the type level encoding is worth it, go with the simpler option

## Code
- Write idiomatic, readable code, avoid overly clever tricks and unnecessary abstractions
- Use clear and descriptive variable names, avoid single letters and overly short abbreviations
- Before planning an implementation, check for published crates, don't reinvent the wheel
- Code is formatted with `cargo fmt` (default config); run `cargo fmt --all` before committing

## Testing
- Make an effort to keep tests performant
- Skip test for parts your changes don't touch on intermediate steps
- Run the full suite only before a merge or if you made a large refactor
- Keep checks in proportion to the change: once they answer the question, stop and submit. Several agents share this machine, so every long run slows down all the others
  - Combine name filters in one run (`cargo test --workspace -- cannon loadout`) instead of one run per filter
  - Run the AI measurements (`crates/kyper_sim/tests/ai_measurements.rs`: `ai_scorecard`, `ai_duels`, the soaks; `cargo test --release --workspace --test ai_measurements <name> -- --ignored --nocapture`) only if the task asks for them or the change is meant to alter how the AI plays: once at the end with the default 16 seeds, against the numbers already in `docs/PLAN.md` or the task where they still apply. While working, use a headless test or 2–3 seeds
  - A result within chance is a valid result: report it as such, don't add seeds or keep tuning until it looks clear
  - Never run two measurements at once, and use `--release` only for measurements
- The sim's headless tests are one target, `crates/kyper_sim/tests/headless/`, with a module per topic (`cargo test --workspace --test headless rigs::` runs one). Before writing a helper, look in `tests/common/mod.rs`, which holds those that several modules use
- Always build, check and test with `--workspace`, never `-p <crate>`; narrow test runs with a name filter instead (`cargo test --workspace beam`)
  - Cargo resolves features per build, so `-p` compiles a separate copy of Bevy that misses the shared build cache and bloats `target/`
- `cargo run` has no `--workspace` and `cargo run --bin <name>` builds a single package, so to run a binary, `cargo build --workspace` and start it from `target/debug/`
  - Client: `./target/debug/kyper`; add `KYPER_SCREENSHOT=/tmp/kyper.png` to save a screenshot after a few seconds and exit, to check visuals without looking at the window (`KYPER_SCREENSHOT_SECS` sets the delay from the end of the loading screen, several like `5,5.1,5.2` save a series to look at an effect, `KYPER_SCREENSHOT_SCALE=2` renders at Retina scale to check the HUD's fine lines, `KYPER_SCREENSHOT_SIZE=2560x720` takes it in a window of that size; such runs open no window, so they don't get in the way of whoever uses the machine); the client opens on the base station, so add `KYPER_QUICKSTART=1` to join with keyboard and mouse and start a match right away (`KYPER_QUICKSTART=<secs>` also sets the match length); add `KYPER_QUICKSTART_PLAYERS=2` for a split-screen match with a second, AI-flown local player
  - Assets: the client carries `crates/kyper_client/assets` in its binary, so a changed file needs a `cargo build --workspace`; to try files out without one, `BEVY_ASSET_ROOT=crates/kyper_client` reads the `assets` folder in there instead (relative to where you start it)
  - Menus: `KYPER_QUICKSTART=loadout|trade|station|match|settings` stays at the base station on that tab, `KYPER_MENU=1` opens the in-match menu, and `KYPER_PRESS=down,right,enter` presses those keys one after the other, to check where the focus goes
  - Repeatable screenshots (to compare before and after): `KYPER_SEED=<n>` fixes the world, `KYPER_NO_AI=1` leaves out the AI ships, `KYPER_SHIP_AT=<x>,<y>` puts the local ships somewhere else (e.g. by a fog cloud; the client logs where they lie); screenshot runs ignore the mouse and keyboard, and `KYPER_HOLD=fire,beam` holds buttons instead (e.g. to check weapon visuals; all names in `crates/kyper_client/src/debug.rs`); `KYPER_REMAP=Brake:Key(KeyB),Beacon:Pad(North)` gives actions other inputs for the run (names in `crates/kyper_client/src/bindings.rs`)
  - One run draws wrong all the way through (backdrop, stars or models missing, textures in one flat colour) and the same run again is fine: look for a GPU reset at that time in `/Library/Logs/DiagnosticReports/gpuEvent-*.ips`. It hits every process that uses the GPU and can lose the meshes and textures they were uploading; wgpu doesn't report it yet (gfx-rs/wgpu#10875). In the report, `guilty_dm` seems to say what hung: 0 vertex, 1 fragment, 2 compute (0 also stands in reports that name no process). Which processes caused it (`…ErrorHang`, `…ErrorPageFault`) and which only lost work (`…ErrorInnocentVictim`; these can draw wrong or hang themselves afterwards) is in the system log, outside the agents' sandbox and only for some days: `/usr/bin/log show --info --start '<time>' --end '<time>' --predicate 'eventMessage CONTAINS "kIOGPU" OR eventMessage CONTAINS "GPURestart"'`. An empty log says nothing where `RUST_LOG=off` is set, as in the agents' sandbox
  - Networked play: `./target/debug/kyper_server` prints `invite <code>` (`--help` for the settings); `KYPER_JOIN=<code>` joins it and `KYPER_READY=1` readies up, so the match starts unattended. `KYPER_HOST=1` instead starts `kyper_server` from the client (the Host button of the base station's MATCH tab) and joins it; a second client can join the code it prints. Give each client its own `KYPER_PROFILE_DIR`
  - Smoothness of what is drawn: `KYPER_MOTION_REPORT=7` flies the own ship and prints jitter, frame work and rollbacks after 7 s of a match, to compare a local match with a networked one; `KYPER_LATENCY=<ms>` delays what the server sends
  - Freezes from shaders compiling: `KYPER_PIPELINE_REPORT=1` logs which pipelines compile in which frame; none should in a match (`crates/kyper_client/src/warm_up.rs`)
  - Netcode spike: `./target/debug/kyper_net report 20 50` (see its `main.rs` for the other modes)
- Other agents share this machine: end only processes you started, by PID (or your harness's stop tool), never with `pkill -f`/`killall` on a pattern, which also kills other agents' builds and wait loops

## Commits
- Write a short one-line subject; add a body only when the why is not obvious from the diff
