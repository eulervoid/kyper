# Kyper — Prototype Plan

A multiplayer (PvPvE) top-down physics space game in the spirit of Asteroids, with tactical and extraction-shooter elements. Built with **Bevy** and **Avian** physics.

The first prototype has minimal graphics. It focuses on mechanics, physics and controls, and starts as single player to iterate on feel. The code is architected for server-authoritative networking with client-side prediction (lightyear) from day one.

---

## 1. Game Concept

- Each player flies a ship with a **gun** and a **tractor beam** (grappling-hook style).
- **Crystals** grow on asteroids. Players harvest them by shooting them off, by breaking asteroids apart, or by deploying an **extractor** that fills a towable **canister**.
- Cargo is banked by calling an **evac transport**: a big ship that flies in from outside the arena, picks you up and flies out again. Others can intercept it.
- **Risk:** unattended canisters and dropped cargo can be stolen by other players and AI. Ships can **hide in asteroid shadows**.
- Matches last 5–10 minutes. PvPvE: human players plus AI ships.

---

## 2. Technical Foundations

### 2.1 Physics in 2D, rendering in 3D
- The simulation uses **`avian2d`**. Everything happens in the XY plane.
- Rendering uses Bevy's **3D renderer**: extruded asteroid polygons and simple ship meshes. The camera sits above the plane and looks straight down.
- **Lighting is a custom 2D pass, not Bevy's 3D lights and shadow maps.** The sim's light model is 2D (rocks are prisms of a known height, ship lights sit in the plane), so the renderer ray-traces that same model in a world-aligned light texture. Materials sample the texture by world XY (see §7.4).
- Visual-only depth effects (particles, mesh height) are allowed but never affect gameplay.

### 2.2 Netcode-ready architecture (rules from day one)
- **All gameplay runs in `FixedUpdate`** at a fixed tick rate. `Update` only does presentation: rendering, visual interpolation, VFX, UI.
- **One input component per ship.** Each ship has a per-tick action component, `ShipInput`: thrust vector, aim vector, fire, beam fire/release, reel in/out, brake, deploy. The local device, the AI and the network all write it the same way.
- **Plugin split:**
  - `SimPlugin` (shared): headless and deterministic-friendly. It knows nothing about cameras, gamepads or meshes.
  - `ClientPlugin`: input, rendering, camera, audio.
  - `ServerPlugin` (later): authority, AI, interest management.
- **Determinism hygiene:**
  - Seeded RNG, with the seed supplied by the match or server.
  - No wall-clock time in the simulation.
  - No iteration over unordered collections where the order affects the outcome.
- **Version pinning:** choose the Bevy version that **lightyear** supports, not necessarily the newest Bevy, and the matching Avian version. Use lightyear's Avian integration when networking arrives.

### 2.3 Netcode strategy
- Server-authoritative (lightyear 0.31, `LightyearAvianPlugin` in Position mode).
- **Predicted** on every client: all ships and asteroids (lightyear's recommended setup for interacting physics bodies). Other ships are predicted from rebroadcast inputs. This removes the predicted/interpolated handover when towing.
- **Interpolated:** may come back later for far-away bodies if prediction cost becomes a problem.
- **Interest management:** the server only replicates entities the player can perceive (see §7). Hidden ships are never sent, so wallhacks have nothing to show. This also saves bandwidth.
- **Main risk (resolved in Milestone 5):** towing between a predicted ship and an interpolated body. Predicting everything sidesteps it; see §10.1 for measurements.
- **Target scale:** 16–32 players per match with prediction limited to nearby entities and interest management. Split-screen supports at most 2 local players; anything more goes over the network.

### 2.4 Arena
- A bounded arena with a soft boundary force pushing back toward the centre. No screen wrap-around.

### 2.5 Libraries

Checked on 2026-11-28; the full set resolves to a single Bevy 0.20.1 and a single Avian 0.8.0.

| Purpose | Crate | Version | Notes |
|---|---|---|---|
| Engine | `bevy` | 0.20 | Lightyear 0.31 targets Bevy 0.20. |
| Physics | `avian2d` | 0.8 | Consider the `enhanced-determinism` feature for netcode. |
| Networking (later) | `lightyear`, `lightyear_avian2d` | 0.31 | Official avian2d integration. |
| Input | `bevy_enhanced_input` | 0.27 | Lightyear integration via `lightyear_inputs_bei`. Input contexts for menu vs. ship. |
| UI | Bevy UI (built-in) | – | HUD and menus. The game needs little UI. |
| Debug / tuning | `bevy_egui`, `bevy-inspector-egui` | 0.43 / 0.38 | Live tuning of physics values. Debug only. |
| Physics debug | Avian debug renderer | – | Colliders, joints, raycasts. |
| RNG | `rand` + `rand_chacha` | – | One seeded generator owned by the simulation. |
| Geometry | Own code on Bevy's math types | – | Convex polygon cutting, shadow polygons. |
| Mesh cutting (client) | `parry3d` | 0.31 | `TriMesh::split` cuts asteroid meshes and caps the cut face. |
| Rock surfaces (client) | `noise` | 0.9 | Bumps on procedural asteroids. |
| Custom asteroid models | `gltf` | 1.4 | Loaded in the sim too, which needs their outline. |
| Particles (later) | `bevy_hanabi` | 0.20 | Polish only. |

Considered and rejected:
- `leafwing-input-manager` (fine, but `bevy_enhanced_input` is the more modern design).
- GPUI (wants to own the window and the input; no real Bevy embedding).
- Rune (pre-release, patches wgpu and winit, no embedding path).

Dev builds use Bevy's `dynamic_linking` feature.

---

## 3. Ship & Controls

### 3.1 Flight model
- Mostly Newtonian with **very slight linear and angular damping**. All values are tunable.
- **Brake:** an active brake that reduces velocity relative to the world frame.
- **Hull and turret** turn separately (`kyper_sim/src/ship.rs`):
  - The **hull** (the body's `Rotation` and its triangle collider) turns towards the thrust input. Without thrust, it keeps its heading, so drifting, braking and bumps don't swing it round. A PD controller on angular acceleration (`turn_stiffness`, `turn_damping`, `max_angular_accel`) turns it, so turning feels the same regardless of mass.
  - The **turret** (`Turret`, a world-space angle) points straight along the aim, with no turn delay. Without aim, it keeps its angle. It is plain state, replicated and predicted like `Gun`.
  - The turret carries the gun (direction and muzzle), the tractor beam's search direction and the headlight, so the light shows where you aim. The hull carries the canister deploy ray. Recoil pushes the body through its centre, against the barrel.
- **Thrusters** are visual. Forces act through the centre, and `fly_ships` records what it applied (thrust plus brake, and turning) in `Propulsion`. The client (`kyper_client/src/thruster.rs`) gives a body a layout of nozzles (`Thrusters`); each fires as much as its push lines up with that force, plus its share of the turn from its lever. The ship has a main engine, two retros and a front and rear side thruster on each flank. Other bodies (drones, seekers) get thrusters by writing `Propulsion` and giving their model a layout.
- *Later idea:* "match velocity with target body" (Outer Wilds style).

### 3.2 Control scheme: twin-stick

| Action | Gamepad | Keyboard & Mouse |
|---|---|---|
| Thrust direction | Left stick | WASD |
| Aim (turret: gun, beam, headlight) | Right stick | Mouse position |
| Fire gun | RT | Left mouse |
| Fire / hold tractor beam | LT | Right mouse |
| Reel in / out | RB / LB | Mouse wheel or Q / E |
| Use shield charge / repair kit | D-pad up / down | 1 / 2 |
| Brake | Left stick click or B | Space |
| Deploy extractor | A | F |
| Call evac transport (hold) | X | X |

The input layer is device-agnostic, for example `leafwing-input-manager`. Its output is written into `ShipInput`.

### 3.3 Shield, hull & death
*Planned (Milestone 11).* Ships carry a strong **shield** over a fragile **hull**. The shield doesn't regenerate on its own; it only refills from shield charges (§3.4), so every fight has a lasting cost and loot (§6.6) matters.

- **Shield** (`Shield { charge, max }`, 100): takes all damage first, from shots and impacts alike.
- **The breaking hit doesn't carry over.** The hit that empties the shield deals no hull damage, so a break is a clear warning and a moment to react, never a one-shot.
- **Hull** (`Health`, 25): what's left after the shield. A gun hit deals 10, so a ship with a broken shield dies to about three hits.
- **Shield break** sends `ShieldBroken` (VFX, HUD), and the flash exposes the ship for 1 s (§7.3).
- Only ships have shields. Asteroids, canisters and transports keep plain `Health`.
- `apply_damage` stays the single place damage lands. It routes a hit to `Shield` when the target has charge left, and to `Health` otherwise.
- Respawn restores the full shield and hull.
- When a ship is destroyed, **all cargo drops** as physics pickups, and so do its carried items (§3.4).
- Prototype: respawn during the match. A match setting switches to **permadeath** (classic extraction rules: out until the next match).

### 3.4 Items
*Planned (Milestone 11).*

- Two consumables: `ItemKind::ShieldCharge` and `ItemKind::RepairKit`. Ships carry up to 2 of each (`Inventory`). Items are found by salvaging (§6.6) and collected like crystal pickups.
- **Shield charge:** restores 50 shield, so two refill it. It also works on a broken shield.
- **Repair kit:** restores the full hull.
- **Using an item** takes 1 s, and the ship is exposed meanwhile (§7.3). Damage doesn't interrupt it.
  - Input: `ShipInput::use_item: Option<ItemKind>`. While a use is under way, the ship holds `ItemUse::Using { kind, done_tick }`, otherwise `ItemUse::Idle`.
  - Using an item that wouldn't help (full shield or full hull) does nothing and costs nothing.
- Items don't bank at evac; they're for surviving the run.

---

## 4. Gun

- Projectiles are physics bodies or fast sensors, with a small recoil impulse on the ship. The gun sits on the turret (§3.1).
- They damage ships and asteroids, and knock crystals loose from asteroid surfaces.

---

## 5. Tractor Beam

Implemented in `kyper_sim/src/beam.rs`.

- **Fire:** hold the beam button. While nothing is caught, it latches onto the first dynamic body along the turret direction (§3.1) within `range`.
- **Rope model:** a one-sided spring (it only pulls) between the ship and the exact hit point on the target. It is not an Avian joint:
  - Equal and opposite forces act on the two bodies, so the mass behaviour comes from momentum. Small rocks get yanked in; the ship swings around big ones.
  - Stiffness uses the pair's reduced mass, so the rope feels equally firm for any pairing.
  - The force is capped at `max_force`. Under more load the rope stretches, and past `break_stretch` it **snaps**.
  - All state lives in one plain component (`TractorBeam`), which makes it easy to replicate and predict.
- **Reel in/out:** changes the rope length (`reel_speed`, clamped to `min_length` and `range`).
- **Breaks when:** the button is released, the line of sight is blocked by another body, the rope is overstretched, the target is destroyed, or the ship dies. After a snap, the button must be released before the beam can fire again.
- The beam is visible, so using it gives away your position (see §7).

---

## 6. Asteroids, Resources & Extraction

### 6.1 Asteroids
- Gameplay shape is a **convex polygon**. Mass is derived from area times density.
- An asteroid comes from a **source**: a procedural rock (seed + radius) or a custom glTF model from `assets/asteroids` (its outline is the convex hull of its vertices seen from above). Every fragment stores its source and the list of cuts that carved it out, in the uncut asteroid's frame.
- The client rebuilds the 3D mesh of any fragment from that data by cutting the source mesh with vertical planes (`kyper_client/src/asteroid_mesh.rs`), so pieces look like parts of the original rock. Only a few floats per cut need replicating.
- Custom models must be closed (watertight), or the cut faces stay open. Concave models collide as their convex hull.
- **Breaking apart:**
  - When an asteroid's health is depleted, it is cut along a line through the impact point. Cutting a convex polygon always gives two convex pieces.
  - The pieces inherit velocity, plus a small separation impulse.
  - Pieces below a minimum area become dust or despawn.
- When an asteroid breaks, **all surface crystals fall off, plus a bonus from "inside"**, proportional to the asteroid's area.

### 6.2 Crystals
- They grow over time at seeded points on asteroid surfaces.
- Every asteroid has a finite **reserve** inside it (proportional to area). Growth and extraction both draw from it, so a rock can be exhausted.
- Growth and extraction happen in steps every 2 s (whole-unit increments; rare network updates).
- Shooting close to a grown crystal knocks its whole units off as small **physics pickups** that drift with momentum.
- When an asteroid breaks, all surface crystals spill, plus 30% of the reserve (out of the crack, towards the shooter). The rest of the reserve is shared between the fragments by area.
- A ship collects a pickup by flying close to it or reeling it in with the tractor beam.

### 6.3 Cargo
- Each ship has a cargo capacity, kept as an upgradable stat for later.
- When the ship dies, all of its cargo drops as pickups.

### 6.4 Canister (extractor)
- Extractor and canister are one object for now. Deploy (F / South) welds a **canister** onto the asteroid in front of the ship, using a fixed joint. There is a 5 s cooldown.
- While welded, it slowly fills from the asteroid's reserve.
- Anyone can tow it away with the tractor beam. The weld snaps when its force exceeds a threshold, and extraction stops. Towing is slow and conspicuous.
- If the asteroid breaks, the canister comes loose.
- Shooting a canister open spills its contents as pickups.
- Banking canisters: tow one to your evac transport when docking (§6.5).

### 6.5 Evac transport
Implemented in `kyper_sim/src/transport.rs`. Replaces the black holes of Milestone 7.

- **Calling:** hold the beacon button for 1.5 s. Holding it exposes the ship (§7.3), and releasing early cancels. The beacon is where the ship was when the call went out.
- **One transport per ship at a time.** While yours is on its way or waiting, you can't call another; once it leaves empty, you can. Several players can have transports out at once.
- **Inbound:** the transport appears outside the arena, within about 60° of the beacon's direction from the centre, and flies straight to the beacon at 7 m/s. It is a kinematic body, so it shoves rocks and ships out of the way instead of steering around them.
- **Waiting:** it waits at the beacon for 10 s. The caller docks by flying within 3 m of its hull. Docking moves the ship's cargo, plus whatever it tows (canister or crystal), aboard. The ship is out of play (`ShipInactive::Aboard`) and rides along.
- **Departing:** the transport flies straight on, out the far side of the arena. Its load is banked for the caller only once it leaves the arena (`ShipInactive::Extracted`). Banked units count across runs. Permadeath and the match end come in Milestone 10.
- If the caller dies, or doesn't dock in time, the transport leaves empty.
- **Interception:** transports are always visible and always vulnerable (800 health), but armoured while moving (they take 25% damage). Waiting at the beacon, they take full damage. Shooting one down while it departs spills its load as pickups and destroys the caller with it.
- HUD: evac status (ready, calling, inbound, waiting, enemy evac). Arrows next to the ship point to every transport (orange: yours, red: someone else's).
- Not yet: other players docking with someone else's transport, cancelling a call.

### 6.6 Salvage: wrecks & satellites
*Planned (Milestone 11).* Old shipwrecks and satellites drift around the arena. They hold shield charges, repair kits and some crystals.

- **Wrecks:** large, very heavy dynamic bodies. They are convex hulls like asteroids, but they can't be destroyed, and a ship can tow one only barely. Each wreck has 3–4 **salvage spots** (hatches) at fixed local offsets.
- **Satellites:** small dynamic bodies with a single salvage spot. A ship can easily tow one, for example into a shadow before salvaging it.
- Both block light and cast shadows like asteroids. This needs the sim's shadow test and the lighting pass to read a shared shadow-caster component (outline and height) instead of `AsteroidShape`.
- **Salvaging:**
  - Hold the deploy button (A / F) within 3 m of an unlooted spot. Near a spot the button salvages; anywhere else it deploys a canister as before.
  - Salvaging takes 2 s on a wreck and 1.5 s on a satellite.
  - The ship must stay in range and slow (under 2 m/s relative to the body). Leaving, speeding up or releasing the button cancels, and progress resets.
  - The ship is exposed while salvaging (§7.3).
  - The ship holds `Salvage::Working { body, spot, done_tick }`, otherwise `Salvage::Idle`.
- **On completion** the spot's contents pop out as pickups drifting towards the ship, and the spot is spent. Anyone nearby can grab them, so salvaging next to a rival is a risk.
- **Loot** is rolled authoritatively at world spawn and stays hidden until opened:
  - A wreck spot holds a shield charge (40%), a repair kit (25%), 3–8 crystals (30%) or nothing (5%).
  - A satellite holds one item, a shield charge or a repair kit.
- **Pickups:** `CrystalPickup` becomes `Pickup`, an enum with `Crystals { units }` and `Item(ItemKind)` variants. Collecting a pickup sends crystals to `Cargo` and items to `Inventory`. A pickup with no room left stays where it is.
- **World:** 3 wrecks and 6 satellites per match, placed away from spawn points. They don't respawn during a match.
- **Client:** placeholder extruded hulls first, glTF models later. Unlooted spots show a small blinking marker, and spent spots go dark. A HUD prompt reads "hold A to salvage" and shows a progress ring.

---

## 7. Light, Shadow & Visibility

Visibility is **gameplay logic computed in the simulation**, not just a rendering effect.

### 7.1 Light sources
- **The star:** fixed, with an optional moving or rotating mode so shadows sweep over time.
- **Ship lights:** each ship's own light, such as a headlight cone and/or a small radius.
- *Later:* **light probes**, which can be deployed and shot down, using the same light system.

### 7.2 Shadows
- The star sits low (20° elevation). Each asteroid has a height (bigger rocks are taller), so its shadow is `height/2 / tan(elevation)` long.
- A point is in shadow if the ray towards the star hits an asteroid within that rock's shadow length. The renderer traces the same rays (§7.4), so what you see is what the game computes.
- Ship lights: a 6 m pool plus a 28 m headlight cone on the turret, which follows the aim. Toggle with L or North (Y); they start on. They light anything they reach unblocked, including your own ship, so lights let you see into shadows but make you visible. They are rendered by the same 2D lighting pass (§7.4).
- A point is **lit** if any light reaches it without being blocked.

### 7.3 Visibility rule
Ship B is visible to observer A if any of these holds:
1. B is **lit** by any light **and** A has **line of sight** to B (fog of war: asteroids block vision), or
2. B is within A's small **close-range sensor radius**.

Actions that reveal you (temporarily or while active): firing, strong thrust, using the tractor beam, and your own lights. Holding the beacon exposes the ship while it charges. Using an item and salvaging expose the ship while they last, and a shield break exposes it for 1 s (planned, §3.3, §3.4, §6.6). Firing, thrust above 80% and the beam each expose the ship for 1 s. Sensor radius: 8 m. Ships and canisters follow the rule; asteroids, crystals and transports are always visible.

### 7.4 Rendering
- Space look: black background, tiny parallax stars, faint nebula noise, and a very faint unlit grid. Lit space shows as a faint dust glow; shadows stay dark. Small dust motes floating around the plane catch the light, faintly in starlight and brightly in ship lights, so headlight beams read as volumes. Ships, pickups and projectiles cast no shadows (they don't in the sim either).
- **2D ray-traced lighting** (replaces the shadow-mapped dust sheets of Milestone 8). Each frame, on the GPU:
  1. Draw asteroid hulls into a world-aligned **height texture** (each rock's half-height `h/2`). Build a **distance field** from it with the jump-flood algorithm.
  2. **Star:** each pixel marches towards the star, stepping by the distance field. The ray rises at `tan(elevation)`, and the pixel is in shadow where the height texture is above the ray. This is the sim's shadow test (§7.2), so the hard edge matches gameplay exactly. Sampling the ray at a few heights gives the soft, volume-like shadow trails the dust sheets gave.
  3. **Ship lights:** pool and headlight cone, marched in the plane. Any rock blocks them, as in the sim. Both fade out smoothly a little past the sim's range (pool ×1.6, headlight ×1.8, soft cone sides); like the soft star trails, the tail is cosmetic.
  4. The result is a world-aligned light texture. Dust, grid, asteroid and ship materials sample it by world XY, so 3D meshes keep their shape and normals. Channels: r = star (hard, the sim's test), g = star (soft), b = ship lights, a = star ceiling (the lowest height the star reaches there, past every rock but the one the point sits on). Ships and other things in the plane use r, so they look lit exactly where the sim says. Rock surfaces read b and a just inside their surface, where their own rock never blocks them: they compare their own height against the ceiling, so a shadow falls across them continuously, and shade ship light by facing towards the ship light positions, which they get each frame.
- **Later: radiance cascades.** They add 2D global illumination at a cost independent of the number of lights, so emissive things (beam, projectiles, thrusters, crystals, transports) light the scene. They reuse the height and distance-field textures.
  5. Implementation (`kyper_client::lighting`): compute passes before the cameras render, on a 1024² field of 0.125 m texels that follows the camera. Heights come from a point-in-hull test per texel, so hull edges are exact. The jump flood gives the distance to the nearest hull edge, inside and outside rocks. The light texture is addressed toroidally by world texel, so materials sample it by world XY alone. Channels: r = star (hard, the sim's test), g = star (soft), b = ship lights. The dust shows a crisp step at the hard edge plus the soft trails.
- **The sim stays the source of truth.** Penumbrae and bounced light are cosmetic. Hidden objects aren't drawn, so a glow never reveals one. The HUD, not the lighting, tells the player whether their own ship is hidden (`HIDDEN` / `SEEN`, from the other ships' sight).
- Existing Bevy 2D lighting crates (`bevy_light_2d`, `bevy_firefly`, `bevy_lit`, `bevy_magic_light_2d`, `solis_2d`) target Bevy's 2D camera, older Bevy versions and in-plane lights only, so we build our own. `bevy_lit` is a useful reference for distance-field marching.
- F4 (debug) reveals everything. F5 (debug) marks the points the sim considers dark, using its own tests, so rendered shadows can be checked against it. Move the star with `star_rotation_speed` (F2).
- Ships and objects the local player can't see are not drawn.
- When networked, the server applies the same rule for interest management (§2.3).

---

## 8. AI Ships

- Bots write `ShipInput` just like players do. They run only on the authoritative instance (single player or server).
- AI uses the same visibility rules as players, so hiding works against AI too.
- Goal priorities, re-evaluated every 16 ticks:
  1. Engage a visible enemy within 30 m: aim at the intercept point and keep medium range. Handicaps keep them beatable: they open fire only after a reaction time (`reaction_ticks`, 1 s), fire in bursts (`burst_ticks` 0.25 s on, `burst_pause_ticks` 0.75 s off) and misjudge the intercept by up to `aim_error` (0.2 rad), re-rolled every time they think.
  2. Evacuate once the hold is 60% full: call a transport if none is out, then meet it at the beacon.
  3. Collect pickups within 40 m.
  4. Mine: hover off the nearest crystal-bearing rock and shoot crystals off.
  5. Wander.
- Steering is seek with arrival plus raycast avoidance of rocks.
- The client spawns 3 AI ships (`AiConfig::count`).
- `cargo test --release --workspace soak_ai_match -- --ignored --nocapture` runs 4 AI ships for 3 simulated minutes and prints what they did. First run: 213 crystals banked, fights with deaths, about 0.3 ms per tick.
- Not yet: fleeing when damaged, intercepting other transports, stealing or deploying canisters, using the beam, toggling lights.

---

## 9. Hazards

AI ships are simulated players. Hazards are the rest of the PvE: things that belong to nobody and threaten every ship alike. None of this is built yet.

### 9.1 Principles
- **Physics bodies first.** A hazard is a dynamic body wherever it makes sense, so the tractor beam can grab it. Then players turn hazards against each other: tow a mine into a rival, sling a seeker, drag a turret's rock into someone's mining spot.
- **Same visibility rules.** Hazards that target ships only target what they can see under §7.3. Going dark and hiding in shadow works against them, and the actions that expose you (firing, hard thrust, the beam) draw them.
- **Readable.** Every lethal hazard warns before it hurts (arming blink, searchlight, lock-on), so deaths feel fair.
- **Not ships.** Hazards don't write `ShipInput`; they run their own small systems. Triggering and target choice are authoritative-only, like world spawning (§10.1); the bodies are predicted like rocks.

### 9.2 Shared building blocks
- **Explosion:** area damage plus an outward impulse that falls off with distance. Rocks block it (line of sight), so they are cover. Used by mines, seekers and volatile rocks. The client shows it with the existing explosion effect.
- **Hazard sight:** whether a hazard at a point can see a ship, using the same lit-and-line-of-sight test and sensor radius as ships.

### 9.3 Hazard types
In build order:
1. **Proximity mine.** A small dynamic body, dark unless lit, so the headlight reveals mines but also reveals you. A ship within the trigger radius arms it: it blinks for a short delay, then explodes. Towable.
2. **Seeker mine.** Drifts until it sees a ship within its acquisition range, then thrusts towards it, preferring exposed ships. It has limited fuel, so it can be outrun or baited into rocks and rivals. Explodes on contact or when shot. Towable and slingable.
3. **Asteroid turret.** Welded to a rock like a canister (§6.4). A searchlight sweeps a visible cone: ships caught in it are lit for everyone, and the turret fires at the ones it sees. Breaking the rock knocks it loose and kills it. Towing the rock moves the turret, which keeps firing. Placed on crystal-rich rocks.
4. **Grappler drone.** A drone with its own tractor beam. It latches onto a ship and reels it towards rocks and other hazards. Break free the usual ways (§5): shoot it, overpower the rope, or put a rock in the line of sight.
5. **Scavenger drones.** Tugs that tow unattended canisters and loose pickups back to a nest. Follow one to raid the nest, or beam its load away mid-tow.

Later:
- **Volatile asteroids:** rich rocks that explode when broken or after being towed too long.
- **Limpets:** stick to a hull and ping its position or drain cargo; scrape them off on rocks or get another ship to pull them off.
- **Flash mines:** no damage, but they light a ship up for everyone for a few seconds. Also a candidate for a player-deployed item.
- **Solar flare:** an announced event that damages everything lit by the star, so shadows become shelter.
- **Beam jammers:** zones or shootable buoys inside which beams snap.

---

## 10. Milestones

| # | Milestone | Contents |
|---|---|---|
| 1 | **Setup** | Cargo workspace, versions pinned to what lightyear supports, `SimPlugin`/`ClientPlugin` split, fixed timestep, `ShipInput`, debug tools (physics gizmos, inspector). |
| 2 | **Flight** | Twin-stick controls (gamepad + keyboard/mouse), damping, brake, follow camera, convex asteroids of varied mass, arena bounds. Tune feel. |
| 3 | **Gun & destruction** | Projectiles, recoil, health, respawn, asteroid splitting, debris cleanup. |
| 4 | **Tractor beam** | Raycast, joint attach, reel in/out, strength limit, release, beam visual. Heavy tuning. |
| 5 | **Networking test** ✅ | Minimal lightyear setup: 2 clients, predicted own ship, towing a body (predicted/interpolated handover). Confirms the main risk before building more. Results in §10.1. |
| 6 | **Resources** ✅ | Crystal growth, knocking crystals off, pickups, cargo, drop on death, break-apart yields, extractor and canister. |
| 7 | **Black holes** ✅ | Open/close schedule, banking, mild gravity, end of run. Since replaced by the evac transport (§6.5). |
| 8 | **Light & visibility** ✅ | Star (optionally moving), ship lights, shadow polygons, visibility rule, rendering only what the player can see. |
| 9 | **AI ships** ✅ | Basic behaviour that respects visibility. |
| 10 | **Match loop & multiplayer** | Match timer and scoring, respawn/permadeath setting, split-screen (max 2 local players), then full lightyear networking with interest management. |
| 11 | **Shields & salvage** | Shield over a fragile hull (§3.3), shield charges and repair kits (§3.4), lootable wrecks and satellites (§6.6). Can come before Milestone 10. |

### 10.1 Milestone 5 results (netcode spike)
`cargo run -p kyper_net -- report <secs> <latency_ms>` runs a headless server and two scripted clients over UDP on localhost (client 1 grabs, reels in and tows a rock; client 2 flies circles) and compares client positions against the server at the same tick. 20 s runs:

| Latency (one way, 20% jitter, 2% loss) | Own ship error p95 | Other ship error p95 | Towed rock error | Rollbacks per client |
|---|---|---|---|---|
| 0 ms | ≤ 0.2 m (one client 1.2 m, see below) | ≤ 1.8 m | 0 m | 380–1460 |
| 60 ms | 0–3.7 m (varies per run, see below) | 2.8–3.7 m | 0 m | 700–1370 (≈ 5–7k resimulated ticks) |

Findings:
- Towing works under prediction: the towed rock matches the server exactly.
- Repeated runs show that in many runs one client's *own* ship is also off by ~3.5 m (p95) at 60 ms. The error matches what extrapolating with stale inputs gives, so the server is probably applying that client's inputs late or missing some. This was already present at the Milestone 5 commit. Investigate in Milestone 10: input delay, `InputConfig::packet_redundancy`, timeline sync.
- Other ships are off by a few metres at 60 ms. That's expected, because their inputs arrive late and the last known input is extrapolated. Visual correction smoothing will hide most of it.
- Rollbacks are frequent: about one per 1–2 ticks at 60 ms. That's fine for 2 players and 60 rocks, but cost has to be watched as the world grows. Next levers: rollback tolerances, predicting only nearby bodies, and input delay.
- Decisions that must not diverge are authoritative-only (`SimPlugin::spawn_world`): world spawning and respawn location. Predicting the respawn with a client-side RNG caused 100+ m errors.
- Float state needs rollback tolerances (`Health`, `TractorBeam` length); exact equality caused constant rollbacks.
- Physics enable/disable follows the `ShipInactive` marker (formerly `ShipDestroyed`) through observers, so it stays correct when the netcode adds or removes the marker during replication or rollback.

Open for Milestone 10: pre-spawned predicted projectiles, client-side asteroid splitting (prediction vs. server despawn), damage/destroy messages re-emitted during rollback, `SimRng` use in predicted systems, and a rendered networked client.

### Later / backlog
- Match velocity with a target body.
- Light probes (shootable).
- Ship upgrades (cargo capacity, beam strength, etc.).
- Radiance-cascade global illumination (§7.4).
- Better graphics, VFX, audio.
- Larger player counts and performance profiling.
