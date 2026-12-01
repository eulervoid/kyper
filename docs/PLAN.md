# Kyper — Prototype Plan

A multiplayer (PvPvE) top-down physics space game in the spirit of Asteroids, with tactical and extraction-shooter elements. Built with **Bevy** and **Avian** physics.

The first prototype has minimal graphics. It focuses on mechanics, physics and controls, and starts as single player to iterate on feel. The code is architected for server-authoritative networking with client-side prediction (lightyear) from day one.

---

## 1. Game Concept

- Each player flies a ship with a **gun** and a **tractor beam** (grappling-hook style).
- **Crystals** grow on asteroids. Players harvest them by shooting them off, by breaking asteroids apart, or by deploying an **extractor** that fills a towable **canister**. Canisters are portable crystal buffers: fill one from your hold (and empty it back), tow it, and any transport collects it.
- Cargo is banked by calling an **evac transport**: a big ship that warps in along a lane you must keep clear, picks you up and flies out again. Others can block its lane or intercept it.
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
  - `SimPlugin` (`kyper_sim`, shared): headless and deterministic-friendly. It knows nothing about cameras, gamepads or meshes.
  - The game client (`kyper_client`): input, rendering, camera, audio.
  - Networking (`kyper_net`, a library the game client depends on):
    - `protocol.rs`: `ProtocolPlugin`, i.e. which components replicate and which are predicted, their rollback conditions, and `ShipInput` as lightyear's input. Physics state goes over the wire in fixed point (§2.3).
    - `NetServerPlugin` (`server.rs`): authority; accepts clients, replicates to each client what it perceives (`interest.rs`), sends drifting bodies less often (`drift.rs`) and replicates the running match (`ServerMatch`). `start_server` opens it; the app spawns players' ships and gives them to their clients with `player_ship`. Later also AI.
    - `NetClientPlugin` (`client.rs`): predicts the world, adds the physics the replicated bodies don't carry, marks the own ship for input and follows the host's match. `connect` joins a server. The app writes the own ship's `ActionState<ShipInput>`.
    - `NetSharedPlugin` (`shared.rs`), added after either or both: the protocol and the sim on lightyear's timeline. The app sets up the match (`MatchSettings`, `MatchState`) itself.
    - Transports: `ServerTransport`/`ClientTransport` (`shared.rs`) pick iroh by invite code (`iroh.rs`, `IrohTransportPlugin`) for real play or UDP for local tests.
  - The `kyper_net` binary (`main.rs`, `spike.rs`) is the milestone 5 spike on top of the library: scripted input, state logging, `report`.
  - The dedicated server (`kyper_server`, lib + bin): headless, no players of its own; seats, ready-up and the match loop between its matches (§2.3).
- **Determinism hygiene:**
  - Seeded RNG, with the seed supplied by the match or server. Only the authoritative side has `SimRng`: a rollback doesn't restore it, so predicted systems draw no randomness (a client running one fails for the missing resource). Random decisions are the server's; a predicted system that ever needs randomness derives it from replicated state and the tick.
  - Sim messages (`Damage`, `Destroyed`, `ShieldBroken`, ...) are sent again on every resimulated tick. On clients their readers only change predicted state; presentation (explosions, shield hits, chip dust, sounds, HUD) keys off replicated or predicted state, never off the messages.
  - Predicted entities are spawned and despawned only by the authoritative side; a client waits up to about an RTT for the replicated spawn or despawn. A rollback restores a predicted entity's components but not the entity, and replicon ignores updates for an entity the client despawned, so a despawn the client mispredicted would lose the entity on that client for good. Shots are the exception (§10.1): clients pre-spawn them, and hide ended ones instead of despawning them (`kyper_net::shots`).
  - A rollback can spawn a predicted entity again (shots, on every replay that reaches their fire tick), so `Add` fires more than once for it. What lives on the entity (mesh, light) goes with `Add`; one-off effects (sound, muzzle flash) key on an id that stays the same across those spawns. For shots, `(shooter, fired_tick)`: the client's `ShotFired` fires once per shot.
  - No wall-clock time in the simulation.
  - No iteration over unordered collections where the order affects the outcome.
- **Version pinning:** choose the Bevy version that **lightyear** supports, not necessarily the newest Bevy, and the matching Avian version. Use lightyear's Avian integration when networking arrives.

### 2.3 Netcode strategy
- Server-authoritative (lightyear 0.31, `LightyearAvianPlugin` in Position mode).
- **Dedicated server and clients:** a headless `kyper_server` process is the authority; players join it. The game client is either a local game (split-screen, nobody can join) or a player who joined a server. lightyear's `p2p` session is for deterministic lockstep and isn't used.
- **The server** (`kyper_server`): `MinimalPlugins` + `ServerPlugin` (`NetServerPlugin`, `NetSharedPlugin { role: Server }`, the lobby) + `IrohTransportPlugin`. It prints `invite <code>` once reachable.
  - **Stable invite:** the iroh secret key lives in a file (`--key <path>`, default `kyper/server.key` in the user's data directory, 32 raw bytes, created on first start), so the invite code survives restarts. `IrohHost { secret_key }` and `ServerTransport::Iroh { secret_key }` take the key.
  - **Settings** from the command line: `--ships` (seats, 1–8), `--ai` (most AI ships in free seats; default all), `--secs`, `--death respawn|permadeath`, `--seed`. Players see them through `ServerSettings` and `ServerRoster`.
  - **Seats** (`lobby.rs`, `Seats`): players take a seat as they connect, in order; a full server kicks the newcomer. AI ships fill free seats up to `--ai`. The server publishes the seats as `ServerRoster`. At the start each seated player gets a ship at `PLAYER_SPAWNS[i]`, named `player_name(i)`, with `player_ship`; its loadout comes from the player's profile on the server (§11.8). A player who joins mid-match waits for the next one; one who leaves mid-match leaves a derelict (`abandon_player_ships`).
  - **Ready-up:** a joiner sends `SetReadiness(Readiness)` (lightyear message, client to server, `LobbyChannel`, ordered reliable), taken only in the lobby; `ServerRoster` shows each player's readiness. Once every seated player is ready (at least one), a countdown (`MatchCountdown`, 5 s) runs and is replicated as `ServerMatch::Countdown { seconds_left }`. Anyone un-readying, joining (not ready) or leaving stops it; it starts over if everyone left is ready.
  - **After the match** the results stay up for 20 s (`ResultsTimeout`); then the server is back in the lobby (`ServerMatch::Idle`) and every seat is not ready again. The lobby state is kept in resources like the match loop: neither `RunningMatch` nor `ResultsTimeout` means lobby. Times are in `LobbyTimes`.
- **The game client** (`kyper_client/src/net.rs`) always runs the sim on lightyear's server setup, with both lightyear plugin groups in the app: a local match is a server nobody joined. The lobby's **Join** takes a code, switches the `SimRole` resource to `Client` and connects (the role is picked at runtime because plugins can't be added after startup). In a joined lobby, Start opens the base station once seated, where the **Ready / Not ready** button takes Launch's place (§11.8); the status lines show the countdown. `KYPER_JOIN=<code>` joins without clicking; `KYPER_READY=1` also readies up once seated, so two processes (`kyper_server` and a client with `KYPER_SCREENSHOT`, or a client with `KYPER_HOST=1` and one with `KYPER_JOIN`) play a round unattended. With `KYPER_JOIN` or `KYPER_HOST=1`, `KYPER_QUICKSTART=base` opens the base station once seated and `KYPER_BUY=repair_kit,...` buys items on the server and takes them in.
  - **Local game:** renders the sim's world directly. Local players (split-screen too) and the AI write `ShipInput` into their ships; no prediction, and no server entity, so nobody can join. lightyear's `HostClient` isn't used: it allows one host client per app (split-screen has two local players), and `Replicate` would mark the authoritative world's entities `Predicted` for it.
  - **Host** (a playtest convenience, `child_server.rs`): the lobby's **Host** starts the `kyper_server` next to the game's executable as a child process, with the lobby's ships, time, death rule and seed, and `--key` in the profile directory (`child_server.key`, so its code is the same every time). It reads `invite <code>` from the child's stdout, prints it, joins the server like **Join** and shows the code to copy. The server's log goes to the game's stderr. Leaving, losing the server and quitting the game stop the child. If there is no binary next to the game, the lobby says so (`SessionNotice::ServerMissing`); if it ends before giving its code, `ServerFailed`. `KYPER_HOST=1` presses Host once, with the keyboard & mouse joined.
  - **Joiner:** follows the server's match through the replicated `ServerMatch` entity (its `RunningMatch`: seed and end tick), enters it once its own ship (`Controlled`) arrived, and renders the predicted world. lightyear 0.31 (replicon-based) keeps a predicted entity's server values in `ConfirmedHistory` on the same entity, so there is no separate confirmed copy and the client's rendering, HUD, lighting, sound and visibility read predicted state as they are. Only the authority spawns the world, runs the AI and ends the match (`is_authoritative`).
  - In an app with both lightyear plugins, the client side of predicted shots (`shots.rs`) only runs while the role is `Client`: in a local game, shots are the sim's own.
  - `ShipInput` is replicated and predicted: ships the server drives itself send no inputs, so clients predict them from their last replicated input. Bodies get `FrameInterpolate` for smooth rendering on both sides.
- **Transport:** iroh for play across networks without setup: no port forwarding, no VPN. The host's iroh endpoint ID is the invite code (the `Invite` component on the server entity, which the spike prints); clients dial it by that ID, iroh punches through NAT and falls back to n0's relays. It is built on `aeronet_iroh` + `lightyear_aeronet` (`kyper_net/src/iroh.rs`), with lightyear packets as QUIC datagrams (1024 bytes on both sides) and `raw_connection` instead of netcode, since iroh's connection is already encrypted and tied to the peer's key. Peer IDs are the first 8 bytes of the endpoint key. UDP + netcode stays for local play and tests.
- **Relays:** a client whose NAT blocks hole punching plays through a relay. The host has one connection to its relay, which carries the traffic of all its relayed clients. n0's public relays pass about 1 Mbit/s (~120 kB/s) per connection (measured; limits unpublished, tuned as needed, shared with every iroh user, no SLA, meant for development). At ~35–40 kB/s per client (§10.1), that is two or three relayed clients per host.
  - **Recommendation: run our own `iroh-relay`** for release (open source, no rate limit unless configured). One small server per region, its URL in the endpoint's relay map; set a per-connection limit well above a host's traffic, only against misbehaving clients. A host with 8 relayed clients sends ~0.3 MB/s (~1 GB per hour), so a server with a few TB of monthly egress carries thousands of host-hours. Until then, n0's public relays are fine for development and playtests with at most two relayed players.
  - Rejected: relying on n0's public relays (the limit is shared and unpublished, a match with several relayed players doesn't fit, and n0 asks not to use them in production). Paying n0 (shared relays: 5 MB/s, 100 GB/month included, then $0.09/GB; dedicated: $199/month per region) is the fallback if we don't want to run a server. It costs more than a small server and adds nothing we need.
- **Predicted** on every client: all ships and asteroids (lightyear's recommended setup for interacting physics bodies). Other ships are predicted from rebroadcast inputs. This removes the predicted/interpolated handover when towing.
- **Shots** are predicted the same way, and **pre-spawned** (`kyper_net/src/shots.rs`): each client spawns every shot its prediction fires, its own on the tick the trigger is pulled, rival ships' from their rebroadcast inputs. The server's copy takes it over by a hash of the fire tick and the shooter's server entity. A shot is identified by `Projectile::shooter` and `Projectile::fired_tick` on every side. See §10.1.
- **Interpolated:** may come back later for far-away bodies if prediction cost becomes a problem.
- **Interest management** (`interest.rs`, through lightyear's network visibility): the server sends each client only the `Observable` things (ships, hazards, canisters, explosions) its ships perceive: in their `Sight` (§7.3), within the sensor radius + 12 m, or tied by a beam to something perceived. After they leave perception, things stay sent for 64 ticks. Hidden ships are never sent, so wallhacks have nothing to show. Shots go only where their shooter is sent, and hits (`ProjectileHit`) only where their target is, or they would give a hidden ship away. Hidden things that make a sound within its hearing range of one of the client's ships are sent too (§7.5). Each ship's inputs go only to the clients that are sent the ship. A ship that comes into sight when line of sight clears arrives at most one send plus half an RTT late; sending it earlier would mean sending it through rocks.
- **Send rates** (`drift.rs`): rocks, pickups and derelicts are always sent (they follow no visibility rule, and rocks are occluders for the client's sight and lighting). While their velocity changes only by their own damping, every client predicts them exactly, so they go in every 5th replication send (4 Hz), and in every 20th (1 Hz) to clients with no ship within 100 m. After anything pushes them, they go in every send for 64 ticks. The schedule is replicon's priority, 1 or 0 per send: fractional priorities add up from the last *acknowledged* send, so with a few sends of latency a body would go out in every send.
- **Encoding:** `Position`, `Rotation` and velocities go in fixed point (mm, 1/65536 turn, mm/s, mrad/s): ~14 bytes per body instead of 28, far below the rollback tolerances. `ShipInput` goes in ~8 bytes (thrust and reel in 1/127 steps, aim as a 16-bit angle, buttons as bits); the sim rounds every input to the same steps (`ShipInput::sanitized`), so all sides simulate what the network carries. Clients send inputs once per tick, not once per frame.
- **Main risk (resolved in Milestone 5):** towing between a predicted ship and an interpolated body. Predicting everything sidesteps it; see §10.1 for measurements.
- **Target scale:** 16–32 players per match with prediction limited to nearby entities and interest management. Split-screen supports at most 2 local players; anything more goes over the network.

### 2.4 Arena
- A bounded arena (radius 225 m) with a soft boundary force pushing back toward the centre. No screen wrap-around. It is large for the number of ships, so there is room to slip away and hide; the asteroid field (135 rocks) and the hazards are scaled to keep it dense.

### 2.5 Libraries

Checked on 2026-11-28; the full set resolves to a single Bevy 0.20.1 and a single Avian 0.8.0.

| Purpose | Crate | Version | Notes |
|---|---|---|---|
| Engine | `bevy` | 0.20 | Lightyear 0.31 targets Bevy 0.20. |
| Physics | `avian2d` | 0.8 | Consider the `enhanced-determinism` feature for netcode. |
| Networking | `lightyear`, `lightyear_avian2d` | 0.31 | Official avian2d integration. |
| Network transport | `aeronet_iroh` (iroh 1.x), `lightyear_aeronet` | 0.22 / 0.31 | No-setup play across networks (§2.3). Adds ~170 crates to `kyper_net` and so to `kyper_client`. |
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
- **Brake:** press to brake to a stop; thrust cancels. The brake decelerates against the world frame at 30 m/s² (thrust gives about 25 m/s²) and lands on zero, then releases (`Brake`, part of the predicted ship state). Holding it keeps the ship still. It counts as thrust for the retros and for exposure.
- **Hull and turret** turn separately (`kyper_sim/src/ship.rs`):
  - The **hull** (the body's `Rotation` and its triangle collider) turns as the steering says (§11.6): towards the thrust input with twin-stick steering (`Steering::Absolute`), at the turn input's rate with rotate-and-thrust (`Steering::Relative`). Without thrust or turn input, it keeps its heading, so drifting, braking and bumps don't swing it round. Its spin follows a target turn rate (`turn_gain`, `heading_gain`) up to the ship class's `max_turn_rate` and `max_angular_accel`, so turning doesn't depend on mass.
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
| Fire / hold tractor beam (on a derelict: salvage) | LT | Right mouse |
| Reel in / out | RB / LB | E / Q |
| Brake (press to stop; thrust cancels) | Left stick click or East | Space |
| Deploy canister | South | F |
| Call evac transport (hold) | West | X |
| Fill the canister the beam holds from the hold (hold) | D-pad up | 3 |
| Empty the canister the beam holds into the hold (hold) | D-pad down | 4 |
| Use shield charge | D-pad left | 1 |
| Use repair kit | D-pad right | 2 |
| Toggle lights | North | L |
| Radar ping (§7.6) | Right stick click | R |
| Menu (open / close) | Start | Escape |

Face buttons are bound by position (South, East, West, North), as Bevy and SDL name them, not by the letter printed on them: Xbox pads print A at South, Nintendo-style pads (Switch, 8BitDo Pro 2) print B there. Prompts name a button by the letters (or shapes) on the player's own controller, detected from its reported name and vendor id (`button_labels.rs`); unknown pads get Xbox letters.

The input layer is `bevy_enhanced_input`; its output is written into `ShipInput`. Every ship action carries the name the menu's controls page lists it by (`ControlName` in `input.rs`), and the page labels its live bindings for the player's device, so it can't drift from them.

**In-match menu** (`match_menu.rs`). Start or Escape opens it, on either local player's device: Continue, Controls (the table above, for the opener's device, named by their controller's letters), Exit (back to the lobby with roster and settings, no results screen: the sim ends the match without `MatchResults`). It covers every view; the opener navigates it (D-pad / stick / arrows, South / Enter, or the mouse), Start / Escape on any local device closes it, East goes back a page. Its state, `MatchMenu` (a sub-state of `MatchState::Running`), says what it does to the match: `MenuMode::Pause` for a local match, which pauses virtual time and with it the fixed-step sim (timer and deadlines are ticks), physics, effects and sound (muted); `MenuMode::Overlay` for a networked match, which can't pause, so the ships fly on with neutral input. While it is open the ships' input is blocked, and once it closes their buttons stay off until released (`ShipInputGate`), so the closing press doesn't fire or deploy; the same holds for the press that starts a match.

### 3.3 Health & death
- Ships have a strong **shield** (100) over a fragile **hull** (25, `Health`). A gun hit deals 10, so a broken shield means about three more hits.
- All damage hits the shield first: shots, impacts and explosions. `apply_damage` (`kyper_sim/src/health.rs`) is the single place damage lands and routes each hit.
- **The breaking hit doesn't carry over:** the hit that empties the shield deals no hull damage, so a break is a warning, never a one-shot. It sends `ShieldBroken` and exposes the ship for 1 s (§7.3).
- The shield never regenerates on its own: only shield charges refill it (§3.4), so every fight has a lasting cost. Respawning restores the full shield and hull.
- Ships and transports have shields (§6.5). Asteroids, canisters and mines have plain health.
- **Impacts** hurt everything with `Health` (`kyper_sim/src/impact.rs`). A game rule on top of the physics: a light ship's velocity change is about the same from any rock heavier than itself, so instead, on every contact the solver pushes apart, each side with `Health` takes `damage × max(0, closing speed − threshold) × √(other mass / reference mass)` (`ImpactConfig`).
  - **Closing speed:** how fast the two bodies approach along the contact normal at the contact point, from their velocities (including spin) before the physics step (`PreStepVelocity`, required by every `RigidBody`). Not Avian's contact impulses, which overstate the real impulse about twofold, nor its `ContactPoint::normal_speed`, which contact recycling keeps stale after a hit.
  - **Symmetric:** flying into a still rock hurts exactly as much as being hit by it at the same speed; the target's own mass doesn't matter. The square root keeps pebbles relevant and boulders survivable across the ~400× range of rock masses. The factor is capped (`max_mass_factor`), which also covers kinematic transports.
  - **Threshold** 6 m/s: drifting rocks (up to about 3 m/s), docking and slow bumps are harmless. A 40 kg rock (about 3 m across, the reference) at 13 m/s, or flying into one at that speed, breaks a full shield; big rocks hit up to 4× as hard.
  - The hit carries the contact point and the direction into the target, so asteroids split through the impact. Mines go off; a transport's shield takes it like a ship's.
  - The hit is credited to the other body, or to the beam holder (ship or grappler) that towed or just threw it (§5). A body and the holder towing it don't hurt each other, so reeling in is safe. Pickups neither deal nor take impact damage: each hit near a crystal knocks more loose, which would feed itself.
- **No shield bar over anyone but yourself:** a shield's charge shows in how it takes hits (`kyper_client/src/shield.rs`), the same for ships and transports, triggered from the replicated `Shield` (not the message, which a rollback re-emits), and drawn as children of the shielded entity, so only in the views that see it.
  - The effects lie on the shield's outline (`ShieldOutline`): the points a set distance out from a core rectangle, a 1.8 m circle round a ship and a rounded box hugging a transport's long hull. A shot lights up the stretch of outline where its path crossed it.
  - A **full** shield answers a shot with a small, bright, crisp flare; an **emptier** one with a longer, dimmer, flickering arc and more sparks thrown further. Below 35% charge it also **crackles** between hits: short flickering arcs at random places, more often the emptier it is. Other hits (bumps, blasts) shimmer all round.
  - A **break** is a burst ring growing out from the outline, with the break sound; a transport's is brighter and longer, throws sparks all round, flashes the light field, and sounds deeper and louder.
- When a ship is destroyed, **all cargo drops** as physics pickups.
- `MatchSettings::death_rule`: **respawn** during the match, or **permadeath** (classic extraction rules: out until the next match, for destroyed and extracted ships alike).
- **A player who leaves mid-match** (quits, drops or is kicked) leaves their ship behind as a **derelict ship** (§6.7, `AbandonShip`): it drifts on with its hull and momentum, and its cargo, items and found weapons sit behind its hatches for anyone to salvage. Not a death: no explosion, nothing spills, and no kill is credited. The ship leaves the results. A ship that is out at the time (destroyed, aboard or extracted) leaves nothing.

### 3.4 Items
Implemented in `kyper_sim/src/item.rs`. Consumables a ship carries and uses on a button.

- **Shield charge:** restores 50 shield (two refill it), also on a broken shield. **Repair kit:** restores the full hull.
- A ship carries up to 2 of each (`Inventory`; caps in `ItemConfig`).
- **Using one takes 1 s** (`ItemUse::Using`), during which the ship is exposed (§7.3), like calling the evac. Damage doesn't interrupt it. The item is used up when the use completes, so a ship destroyed mid-use drops it. Using an item that can't help (full shield or full hull) does nothing and costs nothing.
- Items come as **pickups** (`Pickup::Item`, `kyper_sim/src/pickup.rs`), collected like crystals: fly close or reel them in with the beam (but unlike crystals, a ship doesn't draw them in from a few metres, §6.2). A pickup with no room left stays where it is.
- Items don't bank at evac: a towed item stays behind, carried ones stay with the ship for its next run. When the ship is destroyed, they **drop as pickups** with its cargo.
- Items come from salvaging wrecks and satellites (§6.7). F6 (debug) also drops one of each next to the ship.
- The HUD shows the carried items and a progress bar while using one.
- AI ships use items too (§8).

---

## 4. Gun

Implemented in `kyper_sim/src/weapon.rs`.

- Projectiles are physics bodies or fast sensors, with a small recoil impulse on the ship. The gun sits on the turret (§3.1).
- They damage ships and asteroids, and knock crystals loose from asteroid surfaces.
- **Weapon slots** (`Weapons`): a ship has slots, each holding one weapon; the trigger fires the first. This ship has one slot, holding the standard **cannon** unless it found something better. Ships with more slots will switch between them.
- **Cannon:** fires a bolt every 8 ticks while the trigger is held (10 damage, 60 m/s). Every shot adds heat (0.28) and the heat cools at 0.6 a second: held down, the fifth shot in a row **overheats** it and it is locked for 1.5 s; tapping about twice a second never does. The HUD shows its heat, and HOT while it is locked.
- **Charge cannon** (found, below): holding the trigger charges it, letting go fires one shot, and so does holding it 2.5 s. Its damage grows with the charge, from 10 at once to 60 at a full charge (1.5 s); recoil and the push on what it hits grow too. Its shots are faster (90 m/s) and it can't charge again for 0.5 s. While it charges, a faint line along its barrel shows where it aims, to everyone who sees the ship, and holding the trigger exposes the ship like firing does (§7.3).
- **Grenade launcher** (found, below): fires a slow shell (32 m/s) every 1.5 s while the trigger is held, so it can be dodged at range. The shell has no direct damage: it **explodes** (an explosion, §6.6: 4.5 m, 75 damage, 18 N·s; harder than a mine in a smaller radius) where it hits anything and where it runs out, after 1.75 s (about 57 m). The blast hurts everyone in it, **the shooter too**, so firing at something close is a risk; the AI holds fire while its target is within the blast radius plus 2.5 m, and leads the slower shell. Explosions are spawned only by the authoritative sim, so a predicted shell never explodes twice; a shell that strikes something also leaves a `ProjectileHit`.
- Each weapon's barrel is its own length, so its shots spawn at its own `muzzle_offset`: 1.6 m for the cannon, 1.95 m for the charge cannon's rails, 1.2 m for the launcher's short barrel. `WeaponConfigs` reads speed and offset per `WeaponKind`.
- **Finding weapons:** weapons come as pickups (`Pickup::Weapon`), collected like items. A ship takes one only in place of its standard cannon, so it never throws a found weapon away. A destroyed ship drops every weapon it found and goes back to the cannon; an extracted one keeps it. The charge cannon is in 20% of wreck hatches, the grenade launcher in 10% (§6.7). F6 (debug) also drops one of each.
- **Turret models** (CAD, `tools/cad/kyper_cad/player.py`): one per weapon, so a rival's gun reads at a glance: the cannon's slotted shroud, the charge cannon's long railgun (twin rails with a gap, coil blocks along them) and the grenade launcher's thick, short barrel with a drum magazine. The client swaps the model when the ship's weapon changes (picked up, or back to the cannon on death).
- The client draws charged shots violet, bigger and brighter the more they charged, and shells as fat yellow-green slugs, and plays a sound for each kind: a Bluezone gun shot from the Sonniss GDC 2024 bundle for the cannon, a placeholder from Kenney's CC0 Sci-Fi Sounds for the charge cannon, and for the launcher a placeholder thump (the rock hits, slowed down). The HUD's GUN field shows CANNON/HOT, CHARGE or LAUNCHER, the launcher's bar draining as it loads the next shell. A shell's explosion looks and sounds like a mine's.
- **Heat glow** (client, `gun.rs`): the barrel glows like hot metal as the cannon heats: nothing at low heat, a dull dark red at the brink of overheating, orange-red the moment it overheats, cooling back through dark red over the lock, in step with the HUD's heat bar. While red hot it casts a faint red light. A charge cannon's rails glow violet as it charges; a grenade launcher's barrel is dull red right after a shot and cools as it loads the next. Each ship paints its barrel with its own material for this.
- **Muzzle flash** (client): every shot flashes at the muzzle for about four frames, a star of light pointing along the shot and a short pool of light that lights up nearby rocks: yellow for bolts, violet and bigger with the charge for charged shots, a big fiery flash blowing out dust-like smoke for shells, sentries' too. It sits at the end of the barrel of the shooter's turret model. It sits on the shooter's turret and shows only in the views that see the shooter; it is cosmetic and reveals no one (§7.3).

---

## 5. Tractor Beam

Implemented in `kyper_sim/src/beam.rs`. Any body with a `TractorBeam` can hold one: ships, grapplers and scavengers (§6.6). The holder drives it through `BeamInput` (off, or on with an aim direction and a reel rate). Ships derive theirs every tick from their input and turret, and drones from their behaviour, so it is not networked.

- **Fire:** hold the beam button. While nothing is caught, it latches onto the first dynamic body along the turret direction (§3.1) within `range`.
- **Rope model:** a one-sided spring (it only pulls) between the ship and the exact hit point on the target. It is not an Avian joint:
  - Equal and opposite forces act on the two bodies, so the mass behaviour comes from momentum. Small rocks get yanked in; the ship swings around big ones.
  - Stiffness uses the pair's reduced mass, so the rope feels equally firm for any pairing.
  - The force is capped per holder: 400 N for a ship (`ship_max_force`), 150 N for grapplers and scavengers (`drone_max_force`). Under more load the rope stretches, and past `break_stretch` it **snaps**.
- **Towing boost:** while a ship's beam pulls a load, its engines push harder against the rope: by `ShipConfig::towing_boost` (0.75) times the rope's pull. Only thrust pointing away from the anchor counts, and the boost pushes straight away from it, so it moves the load but can't spin the ship up around an anchor into a slingshot. Against a heavy load thrust tends to 60 / (1 − 0.75) = 240 N. The boost fades out linearly with the ship's speed and is gone at 20 m/s (`towing_boost_top_speed`): heavy loads get going sooner, but nothing speeds up faster than on thrust alone above that. Free flight is unchanged. A ship dragged by a grappler isn't holding the beam, so it gets no boost there.
  - All state lives in one plain component (`TractorBeam`), which makes it easy to replicate and predict.
- **Reel in/out:** changes the rope length (`reel_speed`, clamped to `min_length` and `range`).
- **Breaks when:** the button is released, the line of sight is blocked by another body, the rope is overstretched, the target is destroyed, or the ship dies. After a snap, the button must be released before the beam can fire again.
- **Throwing:** a towed body and one released less than `throw_credit_ticks` (3 s) ago carry `ThrownBy`, so its impacts (§3.3) are credited to the holder that threw it (a ship, or a grappler for the ship it drags), for scoring kills by hurled rocks. Heavy rocks are slow to get going (the ship's thrust moves rock and ship together): with the towing boost, a 40 kg rock takes about 5 s of towing to reach 13 m/s (9 s on thrust alone), and an 18 kg one reaches 20 m/s in 4.7 s (7 s). A wreck (676 kg) gets 0.3 m/s² (0.09), a satellite 15.5 m/s² (12). `cargo test --workspace towing_speeds -- --ignored --nocapture` prints these.
- The beam is visible, so using it gives away your position (see §7).

---

## 6. Asteroids, Resources & Extraction

### 6.1 Asteroids
- Gameplay shape is a **convex polygon**. Mass is derived from area times density.
- An asteroid comes from a **source**: a procedural rock (seed + radius) or a custom glTF model from `assets/asteroids` (its outline is the convex hull of its vertices seen from above). Every fragment stores its source and the list of cuts that carved it out, in the uncut asteroid's frame.
- The client rebuilds the 3D mesh of any fragment from that data by cutting the source mesh with vertical planes (`kyper_client/src/asteroid_mesh.rs`), so pieces look like parts of the original rock. Only a few floats per cut need replicating. A procedural rock's source mesh is a subdivided icosphere (about 1000 vertices) stretched to the outline sideways and to the rock's height vertically, with noise lumps that only dent inwards; a band around its equator lies on the outline, with a vertex on every corner, so its silhouette is exactly the outline.
- The shape changes in place when a chip comes off (§6.1 *Chipping*). It is an immutable component, so every change, on the server or arriving by replication, goes through `Insert`: the collider (and with it the mass) and the occluder are rebuilt from it, and the client re-carves the mesh. The client keeps each rock's carved mesh and only applies the new cuts (about 0.3–0.7 ms per chip, against 7–14 ms from scratch for a rock with 15–20 cuts).
- **Height:** a procedural rock's height grows with its radius (at most 6 m, the occluder limit). A fragment is as tall as a procedural rock of its **thickness** (the outline's minimum width), but never taller than its parent, so thin pieces come out low instead of standing as tall walls. The height sets the shadow length and the occluder, and the client squashes the carved mesh vertically to match.
- Custom models must be closed (watertight), or the cut faces stay open. Concave models collide as their convex hull.
- **Chipping:** every hit that doesn't destroy a rock cuts a small cap off at the impact point (`chip_asteroids`, decided on the server). Rocks wear down under fire: cover erodes, shadows shrink.
  - The cut runs parallel to the surface, at a depth that grows with the square root of the damage (0.3 m for a gun hit, up to 1.5 m; hits under 0.2 m don't chip).
  - A convex rock can't lose a cap from the middle of a flat face and stay convex: a cut parallel to a flat face takes a slab off the whole face. A chip is therefore at most 5 times as wide as it is deep (by area); where the parallel cut would remove more, the nearest corner is cut off along its bisector instead, as big as a chip may be.
  - The rock keeps its local frame (welds, beam anchors and crystal slots stay put), so its outline is no longer centred on the origin. Health follows the area (health per m² stays the same).
  - Only cuts that still form an edge of the outline are kept, so a rock has tens of cuts at most however long it is shot.
  - A chip that passes the fragment minimums below flies off as a small asteroid, along the surface normal plus some of the shot's direction along the surface; anything smaller is dust. Gun chips are always dust.
  - The client shows a puff of dust and a few bits of rock where a chip comes off, if the viewed ship has line of sight to the spot. It reads the new cut from the replicated shape, not from a sim message.
- **Breaking apart:**
  - When an asteroid's health is depleted, it is cut along the shot's direction, on a line moved halfway from the impact point towards the centroid (`split_centroid_pull`), so a glancing hit still breaks the rock into two real pieces. Cutting a convex polygon always gives two convex pieces.
  - The pieces inherit velocity, plus a small separation impulse.
  - Rocks smaller than 4 m² (`crumble_area`) **crumble** instead: they are cut into quarters along and across the shot, which fly apart as chips or turn to dust.
  - Pieces below a minimum area (0.5 m²) or thinner than a minimum thickness (0.5 m) turn to dust.
  - Breaking is decided on the server; clients get the pieces by replication.
- When an asteroid breaks, **all surface crystals fall off, plus a bonus from "inside"**, proportional to the asteroid's area.

### 6.2 Crystals
- They grow over time at seeded points (slots) on asteroid surfaces, in **clusters**: each rock has 1 to 3 (up to one per 20 m of perimeter), and each cluster is a row of slots at least 0.9 m apart along the outline. The rest of the outline stays bare. The slot count is still 0.25 per metre of perimeter. So a chip through a cluster takes many crystals at once, and one off a bare side yields none.
- Every asteroid has a finite **reserve** inside it (proportional to area). Growth and extraction both draw from it, so a rock can be exhausted.
- Growth and extraction happen in steps every 2 s (whole-unit increments; rare network updates).
- Shooting close to a grown crystal knocks its whole units off as small **physics pickups** that drift with momentum.
- A chip takes the crystals on it (they spill) and its share of the reserve (chip area ÷ rock area). 30% of that share spills, rounded to whole units at random so that small chips spill their exact share on average; the rest goes into the chip if it is an asteroid, or is lost with the dust. Shooting a rich rock slowly mines it.
- When an asteroid breaks, all surface crystals spill, plus 30% of the reserve (out of the crack, towards the shooter). The rest of the reserve is shared between the fragments by area.
- Fragments (chips and broken pieces) keep the parent's slots that lie on their outline, emptied, so a broken cluster stays a cluster and a fragment off a bare stretch stays bare. Cut faces grow nothing.
- A ship collects a pickup by flying close to it (1.8 m) or reeling it in with the tractor beam.
- A ship **draws in crystal pickups** within 7 m (`PickupConfig::pull_radius`) while its hold has room and it is active: a force speeds them towards it, from 2 m/s at the edge to 12 m/s close in, until it collects them. Each goes to the nearest ship with room; one a tractor beam holds stays with the beam. Items and weapons aren't drawn in, so picking them up stays deliberate. It's quiet: no exposure. The pull is a plain force, so clients predict it like any other motion; collecting stays authoritative. Client: a drawn-in gem trails a glowing streak along its velocity.

### 6.3 Cargo
- Each ship has a cargo capacity (60 units), kept as an upgradable stat for later.
- **Weight:** every unit in the hold adds 0.032 kg (`CrystalConfig::unit_mass`) to the ship's 2.4 kg, so a full hold makes it about 80% heavier. Thrust and the brake are forces, so a loaded ship gets going and stops more slowly; turning is tuned per mass and feels the same. The mass is set every tick from the hold (`weigh_holds`), so a rollback that restores the hold restores the mass.
- **Cargo pods:** the ship carries its hold in six pods along its flanks, three a side. Each has a window whose crystal-coloured fill strip grows from the inboard end as the pod fills; the pods fill front to back, a pair at a time, so a loaded ship is visible to everyone who sees it. The strips are their own glTF materials (`cargo.<n>`, in fill order), a contract between `tools/cad/kyper_cad/style.py` and `kyper_client/src/models.rs`.
- When the ship dies, all of its cargo drops as pickups.

### 6.4 Canister
Implemented in `kyper_sim/src/canister.rs`. A **portable crystal buffer**: it holds up to 40 units (`capacity`), lighter to carry than a full hold, safe if the ship dies, but out in the open for anyone to take.

- **Loose ones:** at match start, 2 empty canisters per ship (`loose_per_ship`, counting the ships present by then) float at random spots, placed like the hazards (`hazard_spots`), clear of mines, seekers and derelicts. Placed last in the start-up chain, so the RNG sequence before it stays the same.
- **Deploying (extractor):** Deploy (F / South) welds a canister onto the asteroid in front of the ship, using a fixed joint. Each ship carries 2 (`CanisterDeployer::stock`, refilled when it respawns); a deploy uses one up, with a 5 s cooldown between deploys. HUD: `CANS 2 [F]`.
  - While welded, it slowly fills from the asteroid's reserve (0.5 units/s).
  - Anyone can tow it away with the tractor beam. The weld snaps when it is pulled over 60 N for 8 ticks in a row, and extraction stops. A steady beam pull does that; the jolt of a hit doesn't. Towing is slow and conspicuous.
  - If the asteroid breaks, or a chip takes the rock under it, the canister comes loose.
  - The weld (the rock and the pose on it) is part of the replicated state. Each side builds the joint from it (`kyper_sim/src/weld.rs`), so network clients weld, tow and snap canisters and sentries in prediction like the server.
- **Filling and emptying:** while the beam holds a canister, holding Fill (D-pad up / 3) moves one unit from the hold into it every 4 ticks (`fill_ticks`, as fast as a transport's tether), until the hold is empty or the canister full; holding Empty (D-pad down / 4) moves them back the same way, until the canister is empty or the hold full. `ShipInput::canister` is a `CanisterTransfer::{None, Fill, Empty}` (both held: fill wins), and `canister_transfer` pairs it with the beam's target. Without a canister on the beam the buttons do nothing, and holding the beam alone moves nothing, so towing a canister off never empties the hold by accident. Filling makes the ship lighter (§6.3) and keeps the crystals safe if it dies; emptying takes back your buffer, or loots a rival's canister you grabbed without shooting it open. The items moved to D-pad left / right for this; the D-pad means the same with or without a canister. Server-only, like loading a transport. Client: the same value flow along the beam as loading a transport (towards the ship while emptying), and a prompt above the HUD while the beam holds a canister, with the player's own buttons (`CANISTER 12/40 / HOLD UP FILL / DOWN EMPTY`, `/ FILLING`, `/ EMPTYING`, `/ TOW IT TO A TRANSPORT`).
- **Banking:** any transport that is waiting or loading collects loose canisters that come close (§6.5), and banks them for its caller. Towing a rival's canister to your transport is theft.
- **Stealing:** rivals tow them off; scavenger drones (§6.6) take loose and welded ones alike. Shooting a canister open spills its contents as pickups.
- **Look** (`tools/cad/kyper_cad/canister.py`): a ribbed tank lying along its long side, with orange bands, a tow ring at one end and a clamp foot at the other (the rock side when deployed). A window along its top holds a fill strip (`cargo.0`, the cargo pods' contract, §6.3) that grows from the foot as it fills. Four signal lamps (`lamp.signal`) blink by its state: slowly while extracting, fast when loose, steady crystal green when full. The lamps make a canister easy to spot once seen, but don't expose it: it follows the visibility rule (§7.3) like before, so one in a shadow stays hidden.

### 6.5 Evac transport
Implemented in `kyper_sim/src/transport.rs`. Replaces the black holes of Milestone 7.

- **Calling:** hold the beacon button for 1.5 s. Holding it exposes the ship (§7.3), and releasing early cancels. The beacon is where the ship was when the call went out.
- **One transport per ship at a time.** While yours is warping in or waiting, you can't call another; once it leaves empty, you can. Several players can have transports out at once.
- **Lane:** when the call goes out, the server picks a straight lane from the arena edge to the beacon, as wide as the transport (`lane_width`, 5 m), ending where the transport's nose will be. The candidates leave the beacon straight away from the arena centre (the edge point nearest the beacon) and at ±15° and ±30° from that (`lane_angles`); the one with the least debris wins. Choosing it is authoritative-only.
- **Telegraph:** the lane is shown for 8 s (`telegraph_ticks`), filling up from the edge as the countdown runs, in the caller's evac colour. Everyone sees it, so rivals can drag rocks into it; the caller clears it by breaking rocks or towing them out. Meanwhile the transport is in hyperspace: it exists (`TransportState::WarpingIn { lane, warp_tick }`), but doesn't collide, can't be hit and isn't drawn.
- **Clearance check at warp time:** the footprint area of the rocks, derelicts, canisters, mines and seekers overlapping the lane is summed (each body counts in full). Ships and pickups never block, so a rival can't cancel an evac just by parking in the lane.
  - **Blocked** (over 6 m², `blocking_area`): the warp aborts and the transport never appears (`TransportState::Aborted { retry_tick }`). The caller can call again after 6 s (`abort_cooldown_ticks`).
  - **Clear:** it warps in at the beacon in a flash. Every body still in the lane is knocked sideways out of it (12 m/s, `warp_in_knock_speed`), and ships there take 100 damage (`warp_in_damage`), the caller included: step out of your lane.
- If the caller dies before the warp, the call is dropped.
- **At the beacon,** what happens depends on the match's death rule (§3.3):
  - **Permadeath, docking** (`Waiting`): it waits at the beacon for 10 s. The caller docks by flying within 3 m of its hull. Docking moves the ship's cargo, plus whatever it tows (canister or crystal), aboard, joining the canisters it collected. The ship is out of play (`ShipInactive::Aboard`) and rides along: extracting ends its run.
  - **Respawn, tethering** (`Loading { departs_tick }`): the caller latches onto it with the tractor beam (the beam holds onto transports, though they are kinematic, so the rope pulls the ship to it), and while the beam holds, one crystal every 4 ticks (`transfer_ticks`, 16 a second) moves from its hold to the transport. Only the caller can load it, over several trips if it likes. It leaves (`Hauling { course, loads_until_tick }`) as soon as its containers are full (see below: 6 × 10 units, a full hold), after 45 s (`loading_ticks`), when the caller dies, or the moment it takes any hit, on the shield, the hull or a container, with whatever it has. Leaving on time, it still takes crystals over the tether for 3 s (`loading_grace_ticks`, until `loads_until_tick`) as it flies off, while the beam holds and until it is full, so a caller who comes back late can still top it up. Hit, or without its caller, it flees at once and takes no more (`loads_until_tick` is the tick it left). The caller stays in the arena and can call the next one once it has left.
- **Departing:** the transport takes the shortest route out: straight away from the arena centre, through where it is. It steers around rocks, derelicts, canisters, mines and seekers instead of shoving them; ships don't hold it up. Every 8 ticks it plans again: it tries headings within 45° of the direct one, nearest first, and takes the first one where its hull has 1 m of clearance for 25 m ahead. If none is clear, it brakes and holds until a gap opens (HUD: "HOLDING FOR A GAP"). It turns at up to 0.6 rad/s and speeds up or brakes at 2 m/s², up to 10 m/s. It flies where its hull points and always brakes in time to stop before touching what is ahead, so a contact is only a nudge. Steering carefully makes it slow to leave, which gives rivals time to intercept. The plan (`Course::{Heading, Holding}`) is part of the replicated, predicted state. At the arena edge it warps out with a flash (a short-lived `WarpOut` entity, which the client shows). Only then is its load banked for the caller: with the caller aboard (`ShipInactive::Extracted`), or straight to its `Banked` while it plays on. Banked units count across runs, until the match ends (§10.2).
- **Collecting canisters:** while it waits (`Waiting`), loads (`Loading`), or still takes cargo as it leaves (`Hauling` before `loads_until_tick`; `TransportState::collects_canisters`), a transport draws in loose canisters within 6 m of its hull (`canister_pull_range`) at up to 4 m/s and 8 m/s² (`canister_pull_speed`, `canister_pull_acceleration`), also ones a beam holds, so towing one there works while a beam towing one away wins. One whose centre comes within 1 m of the hull (`canister_collect_range`) goes aboard: its whole units are stowed in the containers like any load (overflowing into the emptiest). Welded canisters are left alone, and with every container shot open it takes none. Any transport takes any canister and banks it for its own caller. Canisters count towards the load: a loading transport that fills up leaves, a hauling one takes no more. A waiting one keeps waiting for its caller. Pulling runs on every instance like any force; collecting is authoritative.
- If the caller dies, or doesn't dock or load anything in time, the transport leaves with the canisters it collected (`Hauling`, banked for the caller at the edge), or empty without any. HUD: `WAITING +n T-nS` once it holds canisters.
- **Interception:** transports are always visible and always vulnerable: a strong **shield** (300, three times a ship's, `max_shield`) over a weak **hull** (60, `max_health`), the same `Shield` as ships (§3.3). A lone cannon needs about 30 bolts, some 15 s of sustained fire, to break the shield, then 6 for the hull, or 3 to shoot a container open (below). There is no health bar; the shield's charge shows in how it takes hits (§3.3). Any hit, on the shield, the hull or a container, sends a loading transport off. Shooting one down spills its load as pickups; one departing with its caller aboard destroys the caller with it. AI ships don't raid transports yet: they only fire at ships and seekers, so they never waste shots on one.
- **Cargo containers:** a transport holds its load in 6 containers along its flanks, two a row (`Transport::containers`, `Container::{Intact { units }, Breached}`), 10 units each (`container_capacity`). Loading fills them in order, front to back, left then right; a load bigger than all of them (docking with a full hold and a towed canister) overflows into the emptiest. Their footprints (`TransportConfig::containers`) reach out to the hull's flank, where shots and blasts land (a hit point is always on the collider's outline), and the model's containers have the same footprints (`tools/cad/kyper_cad/transport.py`, checked by a test in `models.rs`).
  - **Hit zones:** a hit landing on a container (generic: `health::HitZones`, rectangles in the body's frame, each with its own `Health`; `apply_damage` routes to them after the shield and before the hull), once the shield is down, damages that container, not the hull. 30 damage (`container_health`) shoots it open: it spills its units as crystal pickups out of its flank, flung outwards, and is `Breached` from then on, holding nothing. Shots on a breached container reach the hull through the hole. Breaching and spilling are authoritative; the containers replicate with the `Transport`, the zones' health is replicated and predicted.
  - The transport flies on with what is left and banks that at the edge. Shot down, it spills only what its intact containers still hold. So intercepting a haul rewards precision: crack containers for a share, or commit to the kill for the rest.
  - Client: each container's window has a crystal fill strip (the `cargo.<n>` contract, like the ship's pods) that grows with its units; a breached one shows its torn-open roof (`breach.<n>`), a small explosion with crystal sparks and dust on its flank, and sounds a small blast and a metal clang.
- HUD: evac status (ready, calling, `WARP T-nS / CLEAR LANE`, `LANE BLOCKED` then `COOLDOWN T-nS`, waiting, `TETHER IT` or `LOADING nn/60 T-nS` (what all its containers hold when full), and as it leaves on time `TETHER IT` or `LOADING nn/60 / LEAVING T-nS`, departing, `HAULING +n`, holding for a gap, enemy evac). A transport that takes cargo shows a crystal-coloured load bar beside its hull. Arrows next to the ship point to every transport (orange: yours, red: someone else's); while one is warping in, to the nearest point of its lane.
- Not yet: other players docking with someone else's transport, cancelling a call, clipping the blocking area to the part of a body inside the lane, AI pilots attacking rival transports (and aiming at their containers).

### 6.6 Hazards
Things that belong to nobody and threaten every ship. They are physics bodies the tractor beam can grab, so players can turn them against each other.

- **Explosion** (`kyper_sim/src/explosion.rs`, shared by all hazards): area damage plus an outward impulse, both falling off linearly to zero at the blast radius. Distance is measured to the nearest point of each body, so a big rock is hit where the blast reaches it. Occluders block the blast, so rocks are cover. Anything with health takes damage, asteroids included (they split). An explosion is a short-lived entity, not a message, so it replicates and the client shows it from replicated state. It lights itself up, so anyone with line of sight sees it (§7.3).
- **Mine** (`kyper_sim/src/mine.rs`): 40 small dynamic bodies scattered through the field when a match starts, clear of rocks and of each other. An active ship within 4 m arms one. It blinks for 0.6 s, then explodes (7 m, 70 damage at the centre), so a fast ship gets through and a careless one doesn't. It has 5 health: one shot sets it off, and its blast sets off the mines next to it. Mines follow the visibility rule (§7.3).
- **Seeker** (`kyper_sim/src/seeker.rs`): 14 small dynamic bodies, scattered like the mines when a match starts. A seeker drifts until it sees an active ship within 30 m, by the same rule as ships (§7.3). It picks exposed ships first, then the nearest, and keeps its target for as long as it sees it. It sees 45 m (`SeekerConfig::sight_range`, a margin over the acquire range), so a target that gets that far away is lost like one that hides. Firing, hard thrust and the beam draw it. When it loses sight of its target, it searches (§9.1): it thrusts at 8 m/s towards where it expects the ship and drifts again once there, so going dark in a shadow only shakes it off if the ship then slips away from where it was lost. While hunting, it steers for the target's velocity plus 14 m/s towards it (thrust capped at 16 N) and lights itself up with its flame. Its fuel lasts 5 s of hunting; then it is spent, an inert body. A hunting or searching seeker explodes (6 m, 60 damage at the centre) when it touches a ship or a rock, so it can be outrun or baited into rocks and rivals. Shooting one (5 health) sets it off in any state. It doesn't switch targets mid-hunt, so a ship can grab a seeker that is hunting someone else and sling it at them. State: `Seeker::{Drifting, Hunting, Searching, Spent}`. Target choice and detonation are authoritative; steering, fuel and the end of a search are predicted. Client: a searching seeker's flame is shorter and sputters, and its whine is lower.
- **Sentry** (`kyper_sim/src/sentry.rs`): a gun emplacement welded (`FixedJoint`) onto each of the 6 richest rocks (crystal reserve ≥ 120) when a match starts, at a random spot on the surface. Its searchlight, a real light source (§7.1), sweeps across its field of fire (±1.2 rad from the rock's normal) at 0.6 rad/s. It sees ships by the same rule as ships (§7.3). It locks onto the nearest ship it sees within 32 m and in its field of fire, and keeps it while it sees it there. It sees only that far (its sight range is its `range`), so a ship leaving the 32 m is lost and searched for like one that hides. While locked, the searchlight follows the ship, so the ship stays lit for everyone: shadows don't shake it off, but rocks in the way or distance do. When it loses the ship, it searches (§9.1): the searchlight sweeps ±0.25 rad around where it expects the ship, at the slow sweep rate, for 3 s, then resumes the full sweep. After 0.75 s of lock-on it fires the ships' projectiles, leading the target, two shots a second. It goes dead (an inert wreck, light off) when it is shot down (30 health), when its rock breaks, or when the weld is pulled over 120 N for 8 ticks in a row. A steady beam pull does that; the jolt of a hit doesn't. Towing the rock carries it along, still firing, so players can drag one into a rival's mining spot. State: `SentryMode::{Sweeping, Tracking, Searching}`. Target choice and death by shooting are authoritative; sweep, search, aim, shots and the weld are predicted (§6.4).
- **Grappler** (`kyper_sim/src/grappler.rs`): 6 small drones (about 2.2 kg, close to a ship), scattered like the mines when a match starts, clear of the other hazards and the derelicts. A grappler drifts until it sees an active ship within 30 m, by the same rule as ships (§7.3), and flies at the nearest one. It sees 45 m (`GrapplerConfig::sight_range`, a margin over the acquire range), so on the way it keeps a ship out to there. If it loses sight of the ship on the way, it searches (§9.1): it flies at 5 m/s (half its approach speed) to where it expects the ship and hovers there for 4 s, then drifts again. Within 15 m it fires its own tractor beam at it (§5, same rules). Once the beam holds the ship, it reels in and hauls it at up to 12 m/s (thrust capped at 40 N) towards the asteroid, mine or seeker nearest the ship. It slows down to stop 1.5 m short of whatever is in its way, so it doesn't wreck itself (§3.3) while the ship is pinned against the hazard. When the beam breaks or catches something else, it backs off for 2 s, then looks again. The usual ways out work: shoot it (20 health), put a rock in the line of sight, or out-thrust it (a ship's 60 N beats its 40 N). Its beam exposes it. State: `Grappler::{Drifting, Approaching, Searching, Reeling, Retreating}`. Target choice and death by shooting are authoritative; latching, reeling, retreating and the end of a search are predicted. Client: a dark green ball in a claw ring with a glowing emitter; its beam is drawn like a ship's.
- **Scavengers** (`kyper_sim/src/scavenger.rs`): PvE theft. Two **nests** per match, placed like the other hazards, each with 3 tug drones (about 2.4 kg). The nest is a static body (1.6 m, 150 health) the beam can't grab. It keeps a store of crystals and starts with 10. Shooting it open spills the store as pickups, so following a drone home is a raid worth doing. Both follow the visibility rule (§7.3), so the nest is found by following its drones or lighting it up. A waiting drone keeps within 5 m of its nest. It goes for the loot nearest to it within 60 m of the nest: a canister (welded or loose) or a crystal pickup that no beam holds and no other drone is after. Item pickups are left alone. It flies up, fires its own tractor beam (§5) once within 10 m with a clear line, reels the loot in and tows it home at up to 7 m/s. Its 80 N of thrust beats the 60 N weld, so it pulls an unattended canister off its rock. Within 4.5 m of the nest the load goes into the store (a canister counts as its crystals) and the drone waits again. It lets go as soon as another beam holds its load, so a ship can simply beam the load away. Other ways to stop it: shoot it (20 health) or put a rock in the line of sight. A drone whose nest is gone stops where it is. It doesn't attack ships, but its beam exposes it. State: `Scavenger { nest, task: ScavengerTask::{Waiting, Fetching, Towing} }` and `Nest { units }`. Loot choice, delivery and destruction are authoritative; fetching and towing are predicted. Client: amber tugs with two prongs and a glowing emitter, and a low hexagonal hive whose crystal store glows in the middle and grows with the store; beams are drawn like a ship's.
- AI ships keep clear of the mines they see and shoot down seekers hunting them (§8). Not yet: AI ships dealing with sentries, grapplers and scavengers, or raiding nests.
- Later: volatile rocks.

### 6.7 Salvage
Implemented in `kyper_sim/src/salvage.rs` (client: `kyper_client/src/salvage.rs`). Old **derelicts** drift through the field: 5 **wrecks** and 10 **satellites** per match, placed when it starts, clear of rocks, the spawn area and the hazards. They don't come back once looted. A player who leaves mid-match adds a **derelict ship** (§3.3).

- **Wreck:** a large hull (about 11 × 4 m, about 650 kg), so a ship can only just tow it. It has 3–4 hatches (salvage spots) at fixed places on its flanks. **Satellite:** small and light, easy to tow (into a shadow while salvaging, say), with one hatch. **Derelict ship:** the hull and empty mass of the ship it was, with a hatch for its cargo and one per item and found weapon it carried (2 s each); none if it carried nothing.
- Both are `Occluder`s: they block light, sight and blasts and cast star shadows. They can't be destroyed. Like asteroids, they are always visible.
- **Salvaging** goes over the tractor beam (§5): while a ship's beam holds a derelict, its sealed hatches open one after the other, nearest to the beam's anchor first. Each takes 3 s on a wreck and 2 s on a satellite. There is no button besides the beam and no speed limit, so a ship can tow a derelict while it empties; the beam's range and line of sight are the only limits. Releasing the beam, a snap or a blocked line of sight stops it, and the hatch in progress starts over. If two ships hold the same derelict, each works its own hatch: a hatch another ship is working on is left to it. The ship is exposed while salvaging (§7.3), on top of the beam. State: `Salvage::Idle` / `Salvage::Working { body, spot, done_tick }` on the ship.
- **Collecting:** an opened hatch's contents go straight into the beam holder's hold: crystals into the cargo, items into the inventory, a weapon in place of the standard cannon. Whatever doesn't fit drifts out of the hatch as pickups anyone can grab.
- **Loot** is rolled when the match starts and stays hidden: it lives in `DerelictLoot`, which only the server has, so clients can't see into a sealed hatch. A wreck hatch holds a shield charge (28%), a repair kit (17%), 3–8 crystals (21%), a charge cannon (20%, §4), a grenade launcher (10%, §4) or nothing (4%). The odds are per hatch, so a wreck with 3–4 hatches usually holds a weapon. A satellite holds a shield charge or a repair kit, never a weapon. The odds are in `SalvageConfig`; `LootTable::roll` picks from `(weight, loot)` pairs.
- **Opening** a hatch spends it (`SpotState::Spent`), and its contents drift out towards the ship as ordinary pickups, so anyone close can grab them.
- **Netcode:** `Derelict` (kind and spot states) and `Salvage` are replicated and predicted; clients rebuild the body from the kind. Only the server fills holds and spills loot.
- Client: placeholder extruded hulls. Sealed hatches blink green and spent ones go dark. A ring around the hatch being worked fills while salvaging. While the turret points the idle beam at a derelict with sealed hatches, the HUD prompts "HOLD LT TO SALVAGE" (right mouse on keyboard), then "SALVAGING". What a hatch puts into a ship's hold travels as a glowing mote in its kind's colour from the hatch along the beam into the ship.
- AI ships salvage nearby derelicts with the beam (§8).
- Not yet: glTF models.

---

## 7. Light, Shadow & Visibility

Visibility is **gameplay logic computed in the simulation**, not just a rendering effect.

### 7.1 Light sources
- **The star:** fixed, with an optional moving or rotating mode so shadows sweep over time.
- **Ship lights:** each ship's own light, such as a headlight cone and/or a small radius.
- **Sentry searchlights** (§6.6): a 1.5 m glow around the sentry plus a 32 m cone (half angle 0.18 rad) along its aim.
- Every light is a `LightSource` component (a pool plus a cone) on the entity that gives it off. It is present only while the light is on, and derived every tick, so it isn't networked. The sim's visibility and the lighting pass read the same component.
- *Later:* **light probes**, which can be deployed and shot down, using the same light system.

### 7.2 Shadows
- **Occluders** block light and sight: an `Occluder` component is a vertical prism (convex outline plus height, at most 6 m). Asteroids get one from their shape; other solid bodies (wrecks, satellites) can add one, and the sim and renderer treat them the same.
- The star sits very low (about 7° elevation, `star_elevation` 0.12 rad). Each occluder has a height (bigger rocks are taller), so its shadow is `height/2 / tan(elevation)` long: about 4× the height, up to 25 m behind the tallest rocks. Long shadows leave a lot of dark space to hide in.
- A point is in shadow if the ray towards the star hits an occluder within that occluder's shadow length. The renderer traces the same rays (§7.4), so what you see is what the game computes.
- The shadow ends at that length with a hard tip: a ship just inside it is hidden, one just past it is seen. Only the drawing fades it (§7.4); the fade is centred on that tip, and ships and the HUD keep the hard test.
- Ship lights: a 6 m pool plus a 28 m headlight cone on the turret, which follows the aim. Toggle with L or North; they start on. They light anything they reach unblocked, including your own ship, so lights let you see into shadows but make you visible. They are rendered by the same 2D lighting pass (§7.4).
- A point is **lit** if any light reaches it without being blocked.

### 7.3 Visibility rule
Ship B is visible to observer A if any of these holds (observers are ships and hazards that hunt ships, like seekers, sentries and grapplers; lights are ship lights and sentry searchlights):
1. B is **lit** by any light **and** A has **line of sight** to B (fog of war: occluders block vision) **and** B is within A's **sight range**, or
2. B is within A's small **close-range sensor radius**.

**Sight ranges** (`SightRange`, set from each observer kind's config when it is added): ships see 100 m (`LightConfig::ship_sight_range`), safely beyond the corner of a view at the follow camera's zoom (about 60 m on a 16:9 screen, 74 m on 21:9, 47 m on a split-screen half; a 32:9 screen's corner, about 107 m, is just past it). Players see nothing farther away anyway, and the AI (§8) and the HUD's `HIDDEN` / `SEEN` follow the same range. Hazards see only as far as they use their sight (§6.6): seekers and grapplers 45 m, sentries 32 m. Beyond its range an observer can't see a ship, so a ship it hunted becomes a lost contact there, and it hears that ship's noises (§7.5) like those of a hidden one. The range also keeps `update_sight` cheap: distance comes before any ray, and whether a target is lit is worked out only once some observer has it in range, once per tick.

Actions that reveal you (temporarily or while active): firing, strong thrust, using the tractor beam, and your own lights. Holding the beacon exposes the ship while it charges, and so do using an item and salvaging. Firing, thrust above 80%, the beam and a breaking shield (its flash gives you away) each expose the ship for 1 s. Sensor radius: 8 m. Ships, canisters, mines, seekers, sentries, grapplers, scavengers, nests and explosions follow the rule (an explosion is lit by its own flash and a working sentry by its searchlight's glow, so line of sight is enough); asteroids, derelicts (§6.7), crystals and transports are always visible.

**Contacts.** An observer remembers the ships it knows of but doesn't see, so breaking line of sight is a move others can read, and bluff (duck behind a rock, then go the other way). When a ship drops out of view, its observer records where it was, how it was moving and the tick (`Sight::contacts`, a `Contact` each): a *lost contact*. A radar ping (§7.6) adds contacts the same way. An observer holds at most one contact per ship, the newest. The contact is forgotten when the ship is seen again, is destroyed or extracted, or after 4 s (`LightConfig::contact_memory_ticks`). Every observer (ships, seekers, sentries, grapplers) keeps its own memory, and nothing is merged between local players. AI ships, seekers, grapplers and sentries search where they lost a ship (§8, §9.1): a little ahead of where it was lost, along its last velocity (`Contact::search_point`, 0.5 s ahead, `LightConfig::contact_lead_secs`). The HUD draws each contact as a blip that flashes and fades like a radar screen's phosphor.
- Like the rest of `Sight`, each side derives it every tick and nothing is replicated. Because it builds up over ticks, clients roll it back with the predicted world (`local_rollback`). A client's memory comes only from entities it already has, and the server's memories (a seeker's, a rival's) are never sent, so it leaks nothing.
- With interest management (§2.3), a hidden ship would be despawned on the client, which drops its contact like a destroyed ship. The client must keep a contact until it expires, or the server must tell it which ships died.

### 7.4 Rendering
- Space look: black background, tiny parallax stars, faint nebula noise, and a very faint unlit grid. The stars lie 60–460 m below the plane, dimmer the deeper they are (six layers, the deepest at 20 %), so the layers read as depth. Space lit by light sources (ship lights, searchlights, flashes) shows as a faint dust glow; everywhere else, starlight included, the dust stays dark. Small dust motes floating around the plane catch the light sources only, so headlight beams read as volumes. Ships, pickups and projectiles cast no shadows (they don't in the sim either).
- **2D ray-traced lighting** (replaces the shadow-mapped dust sheets of Milestone 8). Each frame, on the GPU:
  1. Draw occluder hulls into a world-aligned **height texture** (each occluder's half-height `h/2`). Build a **distance field** from it with the jump-flood algorithm.
  2. **Star:** each pixel marches towards the star, stepping by the distance field. The ray rises at `tan(elevation)`, and the pixel is in shadow where the height texture is above the ray. This is the sim's shadow test (§7.2), so the hard edge matches gameplay exactly. Sampling the ray at a few heights gives the soft, volume-like shadow trails the dust sheets gave.
  3. **Light sources**, each in its own colour: ship lights and sentry searchlights (cool white), and the client's `LightPool`s, which have a pool, a brightness and a colour but nothing in the sim: explosion flashes (warm), engine flames (blue, as strong as they burn) and projectiles (yellow). Pools of hidden things are left out, so a hidden ship's engines light nothing. Each one's pool and cone is marched in the plane. Any occluder blocks them, as in the sim. Both fade out smoothly a little past the sim's range (pool ×1.6, cone ×1.8, soft cone sides); like the soft star trails, the tail is cosmetic.
  4. **Sight:** each pixel marches towards the view's ship in the plane, stepping by the distance field like the light sources; where an occluder is in the way, it is in **sight shadow**. This is the sim's line-of-sight test (§7.3), so the fog edge is where ships stop being visible. The sensor radius is not drawn: clearing the fog inside it cut the shadows off in a hard ring around the ship, so the shadows run on through it, and what the sensor reveals behind a rock is drawn fogged.
  5. The result is two world-aligned light textures and a sight texture. Dust, grid, asteroid and ship materials, smoke and blast dust sample them by world XY, so 3D meshes keep their shape and normals. `star_light`: r = hard (the sim's test), g = soft (faded by the penumbra), b = star ceiling (the lowest height the star reaches there, past every occluder but the one the point sits on). `source_light`: rgb = the light sources' light, in their colours, so where a blue engine and a yellow projectile overlap, both show; a = the star ceiling's penumbra, as `star_light` has no channel left. Ships and other things in the plane use the hard star, so they look lit exactly where the sim says. Occluder surfaces (asteroids, derelicts) read the ceiling and the source light just inside their surface, where their own occluder never blocks them: they compare their own height against the ceiling, softened by its penumbra, so a shadow falls across them continuously, and shade light sources by facing towards their positions, which they get each frame. `sight`: r = 1 where the view's ship sees, 0 in sight shadow (Rgba8, the smallest format every backend can write from a compute shader).
- **Sight shadows** are the other half of the visibility rule, drawn: star shadow means "too dark to see a ship", sight shadow means "you can't see in there at all". Rocks cast it like a lamp at your ship would, so it sweeps as you move. It is drawn as fog: dust, grid and the things in the plane (ships, sentries, transports, effects) turn darker and nearly grey (35 % brightness, 20 % saturation), and the dust hides half of the stars behind it and shows a faint diagonal hatching, so fog reads differently from the black star shadow. Asteroids and derelicts are always visible and stay unfogged. Each view fogs from its own ship; there is no fog without one (no match, ship destroyed or aboard) or with F4. It costs about as much as one more light source of unlimited range (about 0.3 ms per view on an M3 Max).
- **Later: radiance cascades.** They add 2D global illumination at a cost independent of the number of lights, so emissive things (beam, projectiles, thrusters, crystals, transports) light the scene. They reuse the height and distance-field textures.
  6. Implementation (`kyper_client::lighting`): compute passes before the cameras render, on a 1280² field of 0.125 m texels (160 m) that follows the camera, so occluders up to a full shadow length off screen still cast into view. Heights come from a point-in-hull test per texel, so hull edges are exact. The jump flood gives the distance to the nearest hull edge, inside and outside occluders. Rays step by it, at least half a texel, and stop after `MAX_MARCH_STEPS` (192). Star rays take about 17 steps on average, so the cap doesn't bound the cost, but rays grazing along a rock edge need the long tail: a cap of 96 lets some hard shadow texels differ from the sim's test. One field costs about 3.5–4 ms on an M3 Max (1.7–2.9 ms at the earlier 1024²), and the jump flood takes as long as the trace. The light texture is addressed toroidally by world texel, so materials sample it by world XY alone. The dust shows a crisp edge near the caster that fades out towards the tip (the ceiling at height 0, with its penumbra), plus the soft trails.
  7. Split-screen: one field per view, around each camera, traced into its own layer of the light texture (a 2D array). The fields share the occluder list, but each gets only the light sources its view draws (below), and they take turns with the height and distance-field textures, so two views cost about twice one. Lit and glow materials sample the layer whose field centre is nearest the camera drawing them. Smoke and blast dust sample the layer whose field centre is nearest the effect, the same one in every view, because a particle effect's layer is one property for all views. That is just as good: a visible point lies within half a view's diagonal of its camera (under 60 m), well inside half a field (80 m), so the field nearest to it covers it too. One view traces one field, as before.
- **Penumbra:** the star has a size (`STAR_PENUMBRA`, the tan of its angular radius), so a shadow's edge softens with distance from its caster and its tip fades out instead of ending. Only the cosmetic layers fade: the dust and smoke, and rock surfaces. The fade is centred on the sim's tip, so half of it lies inside the hard shadow and half past it. Ships and other things in the plane keep the hard star, so they look lit exactly where the sim says, and the HUD's `HIDDEN` / `SEEN` stays the authority near a tip. Rejected: fading only inside the shadow (it looks shorter than it is, so a ship near the tip is hidden but looks lit) and only past it (a ship there looks hidden but is seen). Only the tip fades: softening the side edges too would take more rays per texel.
- **The sim stays the source of truth.** Penumbrae and bounced light are cosmetic. Hidden objects aren't drawn, so a glow never reveals one. The HUD, not the lighting, tells the player whether their own ship is hidden (`HIDDEN` / `SEEN`, from the other ships' sight).
- Existing Bevy 2D lighting crates (`bevy_light_2d`, `bevy_firefly`, `bevy_lit`, `bevy_magic_light_2d`, `solis_2d`) target Bevy's 2D camera, older Bevy versions and in-plane lights only, so we build our own. `bevy_lit` is a useful reference for distance-field marching.
- F4 (debug) reveals everything. F5 (debug) marks the points the sim considers dark (red) and those out of the view's ship's sight (blue), using its own tests, so rendered shadows and fog can be checked against them. Move the star with `star_rotation_speed` (F2).
- Ships and objects the local players can't see are not drawn. With two local players (split-screen), each half draws what its own player sees, as single player would: the other local ship too only if yours sees it. Each view renders its own layer (`PlayerView::own_layer`), and `render::apply_sight` puts each observable, children included, on the layers of the views that see it. Effects follow: an explosion, chip dust, a shield shimmer and the light a thing casts (its lights, engines, flashes) only show in the views that see it, so a glow never reveals to one player what only the other sees. Sound ignores sight (below).
- When networked, the server applies the same rule for interest management (§2.3).

### 7.5 Sound
Sound is the other half of stealth: a ship hiding in a shadow can't be seen, but it can be heard, by players and by bots. The client plays it (`kyper_client::audio`, on `bevy_seedling`) from its own state; the sim has its own noise for the AI (below), with the same hearing ranges.
- **Proximity:** every sound plays where it happens and is heard from the nearest local ship (each local ship carries a listener, so split-screen works), panned by where it is on screen and fading linearly to silence at its hearing range. Sight doesn't matter, so hiding means going quiet as well as dark.
- **Loops** follow their source, as loud as it works: engines (thrust and turning; pitch rises with thrust; heard to 40 m), tractor beams of ships, grapplers and scavengers (pitch rises with tension; 30 m; a scavenger towing loot home can be followed by ear), hunting seekers (35 m). Drifting with the engines idle is silent. A loop holds a sampler voice only while it is audible (its source working, within its hearing range of a listener) and for 1 s after, so voices scale with what is heard nearby, not with the number of ships.
- **One-shots:** shots, from ships and sentries (60 m; a charged shot to 80 m, louder and deeper the more it charged), explosions of mines, seekers and ships (120 m), shield hits (40 m: a short electronic sweep) and breaks (50 m: an electric arc crackling out), a mine's beep as it notices a ship and arms (35 m), a scavenger's chirp as it spots loot and sets off for it (35 m), hull hits (45 m: a ship's, a sentry's, a transport's), rock hits (45 m: a shot or a knock chipping an asteroid) and rock bumps (50 m: an asteroid knocking into anything). Hits are louder the more health they take. Bumps are read from the contacts the solver pushed apart, like impact damage (§3.3), and are as loud as they closed fast and as the lighter body is heavy; pebbles barely tick and resting contacts are silent. Each one-shot picks one of a few recordings and plays it a little faster or slower, so repeats don't sound mechanical.
- The loops are synthesized at startup from noise, sines and envelopes (`audio/synth.rs`), and the thrusters' roar is shaped live from noise. The one-shots are recordings in `assets/sounds`: cuts from the free Sonniss #GameAudioGDC bundles (shots, shield hits and breaks, rocks, explosions, the mine's and scavenger's signals; royalty free and without attribution, but the files must not be passed on as sound effects, so they need care if the repository goes public), and placeholders from Kenney's CC0 Sci-Fi Sounds for the rest (charged shots, hull hits). Hits, like the shield's sounds, come from the replicated health, not the sim's damage messages, so a rollback replaying the same hit plays nothing new. Rock bumps come from the client's own physics.
- When networked, the server keeps sending a hidden thing to a client while it makes a sound within that sound's hearing range of one of the client's ships (engines, beams, shots, hunting seekers, explosions; `kyper_net::interest`). The client plays the sound from what it predicts and doesn't draw what its own ships don't see.
- **Noise in the sim** (`kyper_sim::noise`): loud actions leave a `Noise` (its source, position, hearing range and tick) in the `Noises` resource for 1 s (`NOISE_TICKS`): shots of ships and sentries, thrust above the exposure threshold (80 %), working tractor beams, explosions of mines, seekers and ships, and breaking shields. The hearing ranges are the ones above (`NoiseKind::hearing_range`, which the client's mix reads too), so bots hear what players hear; the seeker whine and shield hits are client-only. AI ships (§8), seekers, grapplers and sentries that hear a noise whose source they can't see search where it was made, the way they search for a lost contact (§9.1); a sentry only turns to noises in its field of fire. Hearing goes through rocks and leaves `Sight` alone, so a heard ship is neither revealed nor drawn. A listener hears the nearest noise; a newer one redirects a search, which opens the door to decoys. Only the authoritative instance makes and hears noise: when networked, hearing stays on the server and nothing of it is replicated.

### 7.6 Radar
A ship can **ping**: a narrow radar beam along the turret that marks the ships in it **through rocks and shadows**, but only as a mark of where they were, not the ship itself. It counters hiding behind rocks the way lights counter hiding in shadows, and like lights it gives the user away. It is called radar, not "beam radar", so it isn't confused with the tractor beam (§5).

- **A ship system, not an item:** every ship has it, on a button (right stick click / R). Items (§3.4) are consumables found in salvage; a radar found only now and then would rarely be there when a rock hides someone. Its cost is the exposure, the warning to the target and a cooldown instead.
- **The beam:** each active ship other than the user's within 70 m (`RadarConfig::range`) and 0.08 rad (`half_angle`, ±4.6°: about 11 m wide at the far end, a big rock's width) of the turret direction, ignoring occluders, light and sight. One tick, not a sweep: the user aims where they suspect someone, so a ping confirms a hunch rather than scanning the arena. 70 m is about the corner of a 16:9 view (§7.3), so what it marks is on screen.
- **Marks:** each ship found becomes a contact (§7.3) of the user, with its position and velocity at the ping, so the HUD draws it as a blip and the AI could search it. A ship the user already sees gets no contact. A mark is a snapshot: the ship moves on, and the blip fades out with the 4 s memory.
- **Cooldown:** 6 s from one ping to the next (`RadarConfig::cooldown_ticks`), longer than a mark lasts, so the radar can't track a ship by pinging it again and again. The HUD's `RADAR` field shows it recharging. Pressing it early does nothing.
- **The user is exposed** for 1 s (`LightConfig::exposure_ticks`, like firing): anyone with line of sight in range sees them.
- **The target learns it was pinged, and from where:** every ship the ping found gets the user as a contact at the user's position, unless it already sees the user. So a ping trades positions with whoever it finds: the hider learns it was found, and where the hunter is, and can slip away from the mark or ambush the hunter. A ping that finds no one tells no one (except those who see the exposed user).
- **Against the stealth goals (§7):** hiding behind rocks still works against a ship that doesn't know where to look, against one whose radar is recharging, and against any hazard (they don't ping). The ping costs the user what lights cost (being seen) for one second, and costs them their own hiding place against the ship it found. It shows no ship: shots still need line of sight, and a pinged ship can be gone by the time someone flies round the rock.
- **Sim:** `ping_radars` (`kyper_sim/src/radar.rs`) runs right after `update_sight`, so it knows who sees whom this tick. `Radar` (the tick it can ping again) is replicated and predicted; contacts are part of `Sight` (rolled back locally, §7.3), so each side derives the same marks from the ships it has. With interest management (§2.3), the server must send a pinged ship's mark (or the ship) to the user, and the user's to the target.
- Not yet: AI ships pinging, a visible sweep in the world, a sound.

---

## 8. AI Ships

- Bots write `ShipInput` just like players do. They run only on the authoritative instance (single player or server).
- AI uses the same visibility rules as players, so hiding works against AI too.
- Goal priorities, re-evaluated every 16 ticks:
  1. Shoot down a seeker in sight that hunts the ship (§6.6): aim at the intercept point, with no handicaps, and back away from it. A hunting seeker lights itself, so a ship sees the seeker hunting it for as long as the seeker sees the ship; once it is out of sight, the seeker has lost the ship and searches for it (§9.1), which the pilot does not count as hunting.
  2. Engage a visible enemy within 30 m: aim at the intercept point and keep medium range. Handicaps keep them beatable: they open fire only after a reaction time (`reaction_ticks`, 1 s), fire in bursts (`burst_ticks` 0.25 s on, `burst_pause_ticks` 0.75 s off) and misjudge the intercept by up to `aim_error` (0.2 rad), re-rolled every time they think.
  3. Search for the enemy it was engaging once it has lost sight of it (`AiGoal::Search`): fly to where it expects the enemy (§7.3, lost contacts) at 7 m/s, half the cruise speed, with the lights on, sweeping the headlight ±0.7 rad across the course on the way and all around once there. Give up after 4 s (`search_ticks`). Seeing the enemy within 30 m again re-engages it (goal 2). A noise it heard since it last thought and whose source it can't see (§7.5) starts the same search where the noise was made, or redirects one, though a fresh lost contact comes first. So firing, hard thrust or the beam from a shadow behind a rock draws bots in, and going quiet matters against them too. The lights make a searching bot easy to spot and give away that it is looking: slip away, or wait in the dark and ambush it.
  4. Evacuate once the hold is 60% full: call a transport if none is out, then wait beside its lane at the beacon (out of the warp's way, within docking range) and dock. During the cooldown after a blocked lane, carry on with the goals below and call again afterwards.
  5. Stash the hold while no transport can be called (the cooldown after a blocked lane) and the hold is 60% full (`AiGoal::Stash`): fly to the nearest loose canister with room within 40 m, beam it and hold Fill until the hold is empty or the canister full.
  6. Bank canisters (`AiGoal::Bank`): while its transport collects canisters, tow the loose canister with crystals nearest its hull within 40 m (`bank_range`) there, its own or a rival's, to 3 m off the hull (`bank_standoff`), and let the transport draw it in. This comes after evacuating, so a pilot empties its hold over the tether first.
  7. Collect pickups within 40 m.
  8. Salvage the nearest derelict with sealed hatches within 40 m (§6.7) while no enemy is in sight: keep 6 m off its hull on the near side, relative to the drifting hull, and hold the beam on the nearest sealed hatch. If the beam catches something else (a rock in the way), let go and fire again. Once the beam is on, keep at it, ahead of searching, evacuating and collecting, until the derelict is empty or an enemy is in sight.
  9. Mine: hover off the nearest crystal-bearing rock and shoot crystals off.
  10. Wander.
- Steering is seek with arrival plus raycast avoidance of rocks. On top of that, bots keep out of the trigger radius of the mines they see, plus a 2.5 m margin (`AiConfig::mine_margin`): they steer sideways when their course passes too close and thrust straight away when inside.
- Weapons (§4): they lead every shot by its own weapon's speed. With a grenade launcher they hold fire (at enemies, seekers and crystals alike) while the target is within its blast radius plus `blast_margin` (2.5 m), out of their own blast.
- Items (§3.4): a shield charge as soon as the shield breaks, a repair kit once the hull drops below 70% (`AiConfig::repair_below`). Bots use items and salvage by the same rules and input as players, so both expose them.
- The lobby roster fills the match's ships (4 by default) with AI for every slot no local player took, so one player faces 3 AI ships (`MatchSettings::ai_count`).
- `cargo test --release --workspace soak_ai_match -- --ignored --nocapture` runs 4 AI ships for 3 simulated minutes and prints what they did. With hazards, salvage and the AI handicaps (2026-11-28): about 200 crystals banked, about 1.1 ms per tick in release. With searching AI ships and hazards (2026-11-29): 184 crystals banked (225 on the commit before, on the same machine; the runs diverge, so this is noise), 1.6 ms per tick on a busy machine (1.9 before). No AI ship searched in that run: in the open the star lights everyone, so fights end by distance, not by losing sight. With noise (2026-11-29): 165 crystals banked, 1.8 ms per tick; bots now spend about 8 % of their time searching (3874 of 46 080 pilot-ticks, none before), so the searches come from what they hear, and they take time from mining; the runs diverge, so the gap in crystals is within the noise between runs. With canisters (2026-11-29, debug build): 160 crystals banked; about 1.5 % of pilot-ticks stashing and 1 % banking canisters.
- Not yet: fleeing when damaged, intercepting other transports, deploying canisters, stealing canisters away from rivals' transports, using the beam other than to salvage, tether its transport and tow canisters, using the lights other than to search.

---

## 9. Hazards

AI ships are simulated players. Hazards are the rest of the PvE: things that belong to nobody and threaten every ship alike. The explosion, mines, seekers, sentries, grapplers and scavengers are built (§6.6); this section holds the principles and what comes next.

### 9.1 Principles
- **Physics bodies first.** A hazard is a dynamic body wherever it makes sense, so the tractor beam can grab it. Then players turn hazards against each other: tow a mine into a rival, sling a seeker, drag a turret's rock into someone's mining spot.
- **Same visibility rules.** Hazards that target ships only target what they can see under §7.3. Going dark and hiding in shadow works against them, and the actions that expose you (firing, hard thrust, the beam) draw them.
- **Readable.** Every lethal hazard warns before it hurts (arming blink, searchlight, lock-on), so deaths feel fair.
- **They come looking.** A hazard that loses sight of the ship it went for doesn't forget it at once: it searches where it expects the ship (§7.3, lost contacts), then gives up. Seekers thrust there and drift again on arrival, grapplers fly there and hover for a while, sentries sweep a narrow arc around the spot. They search the same way where they hear a noise whose source they can't see (§7.5), so a ship that fires or thrusts hard behind a rock draws them. A search looks different from a hunt (slower, and for seekers a shorter, sputtering flame), so a player can tell they were lost and slip away or set up an ambush. AI ships do the same (§8).
- **Not ships.** Hazards don't write `ShipInput`; they run their own small systems. Triggering and target choice are authoritative-only, like world spawning (§10.1); the bodies are predicted like rocks.

### 9.2 Shared building blocks
- **Explosion:** area damage plus an outward impulse that falls off with distance. Rocks block it (line of sight), so they are cover. Used by mines, seekers and volatile rocks. The client shows it, and a destroyed ship, with GPU particles (`bevy_hanabi`): a fireball that cools from white through orange and red into smoke. The smoke uses six-way lightmaps baked at startup from procedural density volumes, so each puff is lit from the star's side with self-shadowed folds, and the puffs are shaded together as one cloud that shadows its own far side, with noise anchored to the cloud breaking their outlines up so they merge; it reads the light field, so it goes dark in a rock's shadow and lights up in ship lights, searchlights and flashes, lit from their side (the direction is read from how their light changes across the field) and shadowing its own far side, and it erodes into wisps as it ages (`smoke.rs`). Dust lingers for several seconds after the smoke: fine motes thrown out wide and a faint, noisy haze that spreads and thins, both lit by the light field, so they glint in star and ship light and vanish in shadow (`blast_dust.rs`). Then come fast spark streaks, and a brief warm flash (a `LightPool`) in the light field, so nearby rocks light up and cast shadows. All of it is presentation only.
- **Hit effects** (`kyper_client/src/hit.rs`): where a shot lands, a small burst built like an explosion, only much smaller and shorter (sparks of 0.15–0.35 s reaching about half a metre, a few dozen particles at most): spark streaks thrown back out against the shot with a wide spread, **blue** where a shield takes the hit (the one that empties it too), **yellow** off a hull (ships without shield charge, derelicts, hazards, canisters, transports), **orange** off rock; a few motes of dust off hulls and rocks, lit by the light field like blast dust (a shield hit is a clean energy splash without dust); and a tiny flash (`LightPool`, 0.12 s) in the colour of the sparks. A shield hit shows where the shot crossed the shield's outline, and an emptier shield throws more sparks further (§3.3). Charged shots throw up to 2.5 times as far, with a bigger flash. The sim leaves a short-lived replicated `ProjectileHit` (target, surface, direction, shot kind) where a shot lands, on the authoritative side only, so the client shows each hit once from replicated state, not from `Damage` messages, which a rollback re-emits. Shown in the views whose player sees the target, or for always-visible targets (rocks, derelicts) has line of sight to the spot, so a hit never reveals a ship (§7.4). Each surface shares one effect asset; a hit only spawns a few short-lived entities, so rapid fire costs nothing measurable.
- **Hazard sight:** whether a hazard at a point can see a ship, using the same lit-and-line-of-sight test and sensor radius as ships, plus where it lost the ships it saw (`Sight::contacts`).

### 9.3 Hazard types
In build order:
1. **Proximity mine ✅** (built, §6.6). A small dynamic body, dark unless lit, so the headlight reveals mines but also reveals you. A ship within the trigger radius arms it: it blinks for a short delay, then explodes. Towable.
2. **Seeker mine ✅** (built, §6.6). Drifts until it sees a ship within its acquisition range, then thrusts towards it, preferring exposed ships. It has limited fuel, so it can be outrun or baited into rocks and rivals. Explodes on contact or when shot. Towable and slingable.
3. **Asteroid turret ✅** (built, §6.6). Welded to a rock like a canister (§6.4). A searchlight sweeps a visible cone: ships caught in it are lit for everyone, and the turret fires at the ones it sees. Breaking the rock knocks it loose and kills it. Towing the rock moves the turret, which keeps firing. Placed on crystal-rich rocks.
4. **Grappler drone ✅** (built, §6.6). A drone with its own tractor beam. It latches onto a ship and reels it towards rocks and other hazards. Break free the usual ways (§5): shoot it, overpower the rope, or put a rock in the line of sight.
5. **Scavenger drones ✅** (built, §6.6). Tugs that tow unattended canisters and loose pickups back to a nest. Follow one to raid the nest, or beam its load away mid-tow.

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
| 10 | **Match loop & multiplayer** | Match timer and scoring, respawn/permadeath setting, lobby and results screens and split-screen for up to 2 local players (§10.2, done), hosting and joining by invite code (§2.3, done), a dedicated server with seats and ready-up (§2.3, done), then a shared lobby and interest management. |

### 10.1 Milestone 5 results (netcode spike)
`./target/debug/kyper_net report [--iroh [--relay-only]] <secs> <latency_ms>` (after `cargo build --workspace`) runs a headless server and three scripted clients over UDP on localhost (client 1 grabs, reels in and tows a rock; client 2 flies circles, shooting at the nearest big rock for the first 10 s; client 3 flies off into the dark, waits there and comes back) and compares client positions against the server at the same tick. It also checks that every client ends with the same rocks and cuts as the server (chips replicate), and prints per client the server's input margin (how many ticks before it is simulated each tick's input arrived) and the frames longer than 50 ms. Samples of a ship in the 32 ticks after it respawns are skipped (see below). 20 s runs at Milestone 5 (2026-11-28; current numbers in the iroh table below):

| Latency (one way, 20% jitter, 2% loss) | Own ship error p95 | Other ship error p95 | Towed rock error | Rollbacks per client |
|---|---|---|---|---|
| 0 ms | ≤ 0.2 m (one client 1.2 m, see below) | ≤ 1.8 m | 0 m | 380–1460 |
| 60 ms | 0–3.7 m (predicted deaths, since fixed; see below) | 2.8–3.7 m | 0 m | 700–1370 (≈ 5–7k resimulated ticks) |

Findings:
- Towing works under prediction: the towed rock matches the server exactly.
- The ~3.5 m (p95) *own*-ship error in many 60 ms runs was not late input. Clients ran `destroy_ships` and could predict their own ship's death where the server had none. That `ShipInactive` can't be rolled back (the server never had it), so the client kept the ship physics-disabled during every resimulation, one prediction horizon (~9 ticks of flight) behind the server. With deaths back on the client, 2 of 6 UDP runs showed it again (3.7 and 3.9 m) with no late inputs at all. Fixed by making deaths server-only (#ditcpg); now own ships are within 0.006 m (p95; 0.35 m on a loaded machine).
- Inputs reach the server 2–4 ticks early (median margin). A client goes late only after frames over 50 ms (a loaded machine): runs without such frames had no late ticks, runs with 100+ such frames had up to 20% of ticks without input. Even then own-ship p95 stayed under 0.4 m, because a missing input is replaced with the previous one, which is usually the same. These are the runs where lightyear logs `server_late_input_mismatch` on the server.
- Server-only changes to a ship show up on clients one latency later: a death puts the predicted ship 1–4 m off for a sample or two, and a respawn (server-picked spot) 45–150 m for about 16 ticks. The report skips the 32 ticks after a respawn; the death samples stay in (they only show up in the maximum).
- Other ships are within a few centimetres at 60 ms (p95; a few tenths on a loaded machine, up to 4.6 m at Milestone 5, partly the same predicted deaths). Their inputs arrive late and the last known input is extrapolated; visual correction smoothing will hide what is left.
- Rollbacks are frequent: about one per 1–2 ticks at 60 ms. That's fine for 2 players and 60 rocks, but cost has to be watched as the world grows. Next levers: rollback tolerances, predicting only nearby bodies, and input delay.
- Decisions that must not diverge are authoritative-only (`SimPlugin::spawn_world`): world spawning and respawn location. Predicting the respawn with a client-side RNG caused 100+ m errors.
- Float state needs rollback tolerances (`Health`, `Shield`, `TractorBeam` length); exact equality caused constant rollbacks.
- Physics enable/disable follows the `ShipInactive` marker (formerly `ShipDestroyed`) through observers, so it stays correct when the netcode adds or removes the marker during replication or rollback.

**iroh transport** (measured 2026-11-28, the 60 ms rows 2026-11-30 after #ditcpg; 20 s runs, 2 clients). Ranges are per client:

| Run | Own ship p95 | Other ship p95 | Towed rock max | Rollbacks | RTT (lightyear, mean) |
|---|---|---|---|---|---|
| UDP, 0 ms (3 runs) | 0–2.3 m | 0–2.3 m | 0 m | 380–1500 | 6 ms |
| iroh, 0 ms (3 runs) | 0–2.3 m | 0–2.3 m | 0 m | 820–1310 | 11 ms |
| UDP, 60 ms (6 runs) | 0 m | 0–0.004 m | 0.06 m | 810–1300 | 67–70 ms |
| iroh, 60 ms (6 runs) | 0–0.006 m | 0–0.021 m | 0.82 m | 730–1190 | 70–76 ms |
| iroh, C1 relay-only, 0 ms (2 runs) | C1: 5–7 m | C1: 94–163 m | C1: 1.5 m | C1: ~145 | C1: 510–670 ms |

- On localhost iroh matches UDP. Every run started on the relay (150–240 ms) and went **direct** within about a second. iroh adds ~5 ms RTT (the hop through its tokio thread, polled once per frame).
- Datagram size: 1351–1414 B direct, 1162–1288 B over relays, above lightyear's 1024-byte packets on iroh links. A path below 1024 B would close the connection with `MtuTooSmall`.
- **Before the traffic cuts below, the relay fallback couldn't carry the spike's traffic.** A relayed client received only 65–118 kB/s of what the server sent; lightyear's RTT grew to 0.5–1.5 s and prediction fell apart; with both clients relayed (sharing the host's relay connection), 1–2 s. A shorter QUIC datagram send buffer didn't help, so the queue is beyond QUIC: n0's public relays are rate-limited per connection. Since the cuts, a relayed client is as fast as the relay path (see Traffic below).
- Clients ending with different rocks and cuts from the server (1 of 6 iroh runs and 2 of 7 UDP runs on 2026-11-28) was an artefact of the report: it compared the last 64-tick sample, before a late change on the server (e.g. a ship death taking rocks with it) could reach the clients. Shape changes reach clients up to ~32 ticks (0.5 s) after the server makes them; since the report allows for up to 64 ticks of shape lag (#tz3teg), no such case remained in 12 runs on 2026-11-30 before #plsve2. The late inputs logged in the same runs can't cause it: rock breaks and chips are server-only. After #plsve2, 1 of 62 iroh runs (0 of 6 over UDP) ended with both clients one cut behind the server, with the same rock count, for more than 64 ticks; not explained, and not reproduced in the other 61. In 30 of those runs dumped tick by tick (`SPIKE_DUMP`), a client's shapes always matched a server state at most 27 ticks old, apart from mixes of half-arrived changes (a chip's new fragment before its parent's new shape) for up to 14 ticks.
- On a loaded machine (load average 20–45, RTT 77–133 ms, many client frames over 50 ms), 6 + 6 runs gave own ships 0–0.35 m and other ships 0–0.35 m (p95), and 300–890 rollbacks.
- Build cost: `kyper_net`'s dependency tree grows from 257 to 428 crates (QUIC, rustls/ring, hyper/reqwest for relays, DNS, portmapper). On a clean build they take ~285 of 2419 CPU-seconds (12%), mostly in parallel with Bevy; the largest is `iroh` at 26 s. Touching `kyper_net` rebuilds in ~21 s. Only `kyper_net` (and through it `kyper_client`) depends on them.
- **Still to do:** a real run between two machines on different networks (e.g. one on a phone hotspot): path type, RTT and prediction accuracy across a real NAT. `server --iroh` on one machine and `client 1 tow --iroh <code>` on the other print the same `P` (path) and `L` (RTT) lines the report summarises.

**Asteroid breaks and chips stay server-only:** a client whose prediction destroys a rock keeps it (at zero health) until the server's pieces arrive, and sees chips when the new shape does. Predicting them isn't worth it yet: lightyear despawns pre-spawned entities spawned after the rollback tick on every rollback and respawns them in the replay, so with a rollback every 1–2 ticks each predicted piece and crystal pickup would be recreated under a new entity (beam targets lost, meshes rebuilt) until the server's copy matched it; `AsteroidShape` is immutable (its `Insert` observers rebuild collider and mesh), and predicted components must be mutable. The case where the delay matters, a towed rock, is predicted without the pieces: a beam lets go of a body whose health is gone, so the towing ship is freed on the same tick as on the server instead of pulling a rock the server already broke for up to 0.5 s.

**Predicted shots** (measured 2026-11-29; 20 s runs at 60 ms, 3 over UDP and 3 over iroh). The circling client fires about 75 shots per run and, every second, one shot the server never fires (`fire_ghost_shot` cuts its own gun's cooldown outside rollbacks). The report compares every shot a client showed, sampled at the end of each tick outside rollbacks, with the shots the server fired (`own shots` / `others' shots` lines):

| | Own shots | Rival's shots |
|---|---|---|
| Shown on the fire tick | 434 of 435 (late one: 2 ticks) | 428 of 435 (late ones: up to 7 ticks) |
| Duplicates, or a matched shot losing the server's copy | 0 | 0 |
| Taken over by the server's copy | 92–97% (the rest ended before the copy arrived) | 88–95% |
| Mispredicted: shown for | injected: 1–7 ticks | 1–13 ticks (the rival's input arrived late, or its ship was already dead on the server) |
| Spawned per shot (rollback replays) | median 5–6, max 9 (0 ms: 4, max 5) | median 6–7, max 10 |

- **Rival ships' shots are predicted**, not shown when the server's copy arrives: rival ships are predicted already, and a held trigger extrapolates, so almost all of them appear on their fire tick. A shot the server's copy reaches first keeps that copy (the replay's spawn is dropped); it didn't happen in these runs.
- **Rollback re-spawns shots.** Each one is despawned and fired again by every replay that reaches its fire tick until the server's copy takes it over, about 6 times at 60 ms. `Add<Projectile>` fires each time, so the shot's sound and muzzle flash go with the client's `ShotFired`, which fires once per `(shooter, fired_tick)`; only its mesh and light go with `Add`. After the takeover a shot keeps its entity.
- What lightyear's pre-spawning misses, handled in `shots.rs`:
  - A hit despawned a shot for good, so a rollback that undid the hit brought it back only if the replay fired it again. Ended shots are now hidden with `prediction_despawn`. Lightyear lifts *every* hidden entity on a rollback, so shots that ended before the rewound tick are hidden again, or they come back to life (seen: a shot the server ended on its fire tick reappeared 44 ticks later). The exception is a shot the server's copy has taken over: while the copy is here the server has it flying at the rewound tick, so it comes back and the replay decides again. Re-hiding it kept a hit the server didn't see (a rock out of sync, say) for the rest of the shot's life, and lightyear's history, frozen at the hit, mismatched the server's on every check. The spike measures this with ghost hits (`end_ghost_hit` ends one of the circling ship's matched shots every second, and `repeat_ghost_hits` ends it again in every replay through that tick): before, 1 of 9 such shots came back; now (2026-11-30, 4 runs at 60 ms over UDP) all of them do, about an RTT after the hit (one gap), and end on the server's tick, except those the server ended within a few ticks of the hit anyway.
  - Lightyear despawns a matched pre-spawned entity when a rollback rewinds to before its spawn (rollbacks reach up to ~14 ticks back at 60 ms), and the replay's copy can't be matched again. The orphan then vanishes when lightyear's 50-tick cleanup of unmatched pre-spawns takes it. Matched shots are kept out of that and hidden until the replay fires them again, then take the replay's state.
  - A rollback only drops the unmatched shots fired after the tick it rewinds to. Shots fired between the server's decision and the confirmed tick (a ship already dead on the server) flew on for 30–40 ticks. They are dropped once the server's replication has passed their fire tick (`ReplicationCheckpointMap::last_confirmed_tick`).
  - Avian loses track of a body's solver slot when an entity hidden by lightyear's `PredictionDisable` is despawned (a panic in `prepare_solver_bodies`), so hidden shots also get `RigidBodyDisabled`.
- A mispredicted shot disappears without an effect: it is despawned (by a rollback or once the server has passed its tick), not ended, so it shows no hit. It is visible for up to about an RTT before that. The game client doesn't run networked yet, so this was checked in the spike, not on screen.
- In a few shots per run, the client's hit is more than 2 ticks off the server's (`ended apart from the server`): the client hits a rock where the server misses, or the other way round, until a rollback corrects it.

**The other predicted kinds** (pickups, mines, seekers, grapplers, scavengers, nests, canisters, transports, derelicts, sentries, rocks) are despawned only by the authoritative side (§2.2): collecting, detonating, breaking, docking and warping out all run there, so a client never despawns one it would need back after a rollback. The cost is a delay of up to about an RTT before a collected pickup or a mine that went off disappears on a client; the mine's arming, and the hits and pulls that lead up to it, are predicted. Pre-spawning them as shots are wasn't worth it: lightyear would recreate each one under a new entity on every rollback (see the asteroid breaks above). `client_leaves_despawns_to_the_server` (headless test) holds a client to this.

**Traffic** (measured 2026-11-30; 20 s runs, 0 ms unless noted). `report` prints, per client: the bytes the server hands its link (after netcode, before UDP/iroh headers), the replication messages per channel, and the component data by entity kind and component (`traffic.rs`: each changed component at its wire size, for each client it is sent to). The table above predates the arena's growth to ~145 rocks plus derelicts and hazards.

Before (2 clients, `main` at 46d743c), component data per client by entity kind and the biggest components:

| | kB/s |
|---|---|
| Rocks (all) | 87 |
| — `Position`, `Rotation`, `LinearVelocity` (each) | 23 |
| — `AngularVelocity` | 12 |
| — `CrystalDeposit` | 6 |
| Pickups | 12 |
| Derelicts | 7 |
| Sentries | 7 |
| Ships | 3 |
| **Component data** | **118** |
| **On the link** | **182–191** |

Every rock went out in every send (20 Hz) with four `f32` components. The other ~70 kB/s were replicon's per-entity headers and inputs: clients sent an input message every frame (240 fps in the spike), and the server forwarded each one, ~25 kB/s per other ship.

What each cut did (link kB/s per client):

| Step | 2 clients | 3 clients |
|---|---|---|
| Before | 182–191 | |
| Interest management + drifting bodies at 4 Hz | 92–102 | |
| Inputs once per tick | 80–87 | |
| Drift that allows for damping (pickups) | 74–80 | |
| Far drifting bodies at 1 Hz, sends scheduled per body | 53–62 | 55–70 |
| `ShipInput` in 8 bytes | | 49–52 |
| Physics state in fixed point | | **38–41** (60 ms: 33–38) |

After: replication 21–22 kB/s (mutations 19–20, of which component data ~10.5: rocks 5.8, pickups 1.6, ships 1.1, sentries 1.0), inputs ~4 kB/s per other ship in view, the rest lightyear's packets (acks, pings, sync; ~8 kB/s of it goes away at 60 fps instead of the spike's 240). Not updating far rocks at all would save ~7 kB/s more, at the price of respawning them with full shapes when they come back; not worth it.

Prediction is as accurate as before: at 0 ms own ship, other ships and towed rock p95 ≤ 0.4 m (ships shown only while perceived), rocks in sync; at 60 ms (3 runs) own ship p95 ≤ 0.34 m, other ship p95 0.02–0.6 m (2.1 m around a ship's death), towed rock max ≤ 0.22 m, rocks in sync; lightyear RTT 84–94 ms (before: 110–169 ms, the link was congested).

Over n0's relays (`report --iroh --relay-only`, client 1 relayed):

| | Server → relayed client | Relayed client receives | RTT (lightyear, mean) | Relay path RTT | Own ship p95 | Other ship p95 | Towed rock p95 |
|---|---|---|---|---|---|---|---|
| Before (2 runs) | 338–350 kB/s offered | 117–118 kB/s | 1240–1510 ms | 88–273 ms | 78–90 m | 126–152 m | 11–16 m |
| After (2 runs, 3 clients) | 36 kB/s | 36 kB/s | 112–116 ms | 85–189 ms | 0.4–1.1 m | 5.2–5.6 m | 0.6–0.8 m |
| Both of 2 clients relayed (before the last two cuts) | 42–44 kB/s each | 42–43 kB/s | 148–150 ms | 80–180 ms | 0.4–7 m | 0.2–6.4 m | 0.4–2.2 m |

The relay path RTT is iroh's own estimate: from the host's side and from the client's, which differ. "Before" offered the relay three times what it passed, so n0's public relays carry ~120 kB/s (~1 Mbit/s) per connection. Other ships' errors at ~120 ms RTT are the expected extrapolation of late inputs.

The game client hosts and joins over the network (§2.3).

### 10.2 Milestone 10: match loop

The sim owns the match (`kyper_sim/src/match_loop.rs`); the client's screens only drive it, so the headless tests and the future server use the same loop.

- **`MatchSettings`** (AI count, duration, `DeathRule`, seed) describes the next match. The lobby builds it; a host replicates the same type to the players who joined.
- **`MatchState { Idle, Running }`** (sim): whoever hosts sets `Running`. On entering, the sim reseeds `SimRng` from the seed (random if unset; the same seed starts the same match), resets `SimTick` (standalone only; networked roles follow the netcode's timeline), and spawns the asteroid field and AI. All `SimSet`s and the tick only run while `Running`. Every match entity carries `DespawnOnExit(MatchState::Running)`, so nothing outlives its match; banked totals live on the ships and go with them.
- **End:** when the time is up, or early with permadeath once every ship is destroyed or extracted. The sim writes `MatchResults` (per ship: banked, extracted / destroyed / stranded) and returns to `Idle`.
- **Client:** `GameState { Lobby, Match, Results }`. Entering `Match` starts the sim's match and spawns the local players; the match ending leads to `Results`, and its button back to the `Lobby`, which keeps roster and settings. The session camera, starfield and lighting persist; HUD, controllers and the cameras of further views live as long as the match.
- **Roster:** `RosterSlot::Local { device }`, `Remote { client, peer }` or `Ai`; players come first, in the order they joined, and their ships are named by slot (`P1`, `P2`, ...). Up to two local players join with a button on their device (Enter/click or South/Start) and leave with Escape/East; a player who connects to a host takes an AI ship (turned away once all 8 ships are players'), and leaving or being kicked hands it back; AI fills the remaining ships. Each player's input contexts (menu and ship) only listen to their own device.
- **Menus:** Bevy UI with `bevy_ui_widgets` buttons and `bevy_input_focus` directional navigation, driven by a `MenuController` input context separate from the ship's `PlayerController`. The look follows the Departure Mono specimen: pixel font at multiples of 11 px, hairline rules, small uppercase labels, dark panels over the starfield.
- **Split-screen:** each local player gets a view, side by side with two (the camera a little higher, as each half is narrow), full screen with one. A view is a camera with a `PlayerView` naming its ship: it follows the ship, and the HUD strip (two rows when split), the salvage prompt and the evac pointers of that ship target it. A keyboard & mouse player aims through their own view's camera. Each view draws what its own ship sees (§7.4), and lighting traces a field per view. The lobby and results screens stay full screen.
- In-match menu: §3.2.
- **Networked matches** (§2.3): the lobby hosts or joins by invite code. The host's session entity carries what joiners follow: `ServerRoster` (the roster, slots reduced to `Local` / `Remote { peer }` / `Ai`), `ServerSettings(MatchSettings)` and `ServerMatch { Idle, Running(RunningMatch), Over(MatchResults) }`. Joiners show the host's roster (their own slot highlighted) and settings, read-only; the host can kick a joined player from the roster. The host starts the match; joiners enter `Match` once their ship arrives (the predicted world starts on the host's tick; they see it one round trip later), count down the host's `end_tick`, show the host's results (ships by name) and return to the lobby, still connected, when the host leaves the results. A match the host leaves early from the menu takes everyone back to the lobby without results. No ready state: joiners load nothing before a match. Not yet: late joining (a player who connects mid-match waits for the next one), split-screen on a joining game.
- **Leaving:** the lobby's LEAVE ends hosting (`Unlink` on the server, never `Stop`, see `IrohHost`) or leaves the host. A joined player who leaves, quits, crashes or is kicked loses their roster slot to the AI, and mid-match their ship becomes a derelict ship (§3.3). When the host goes (it leaves, quits or crashes) or kicks them, joiners return to their lobby as a local game with a notice why (host left / removed you / connection lost / couldn't reach); no host migration. A dropped player rejoins with the same invite code like anyone new. Retaking their ship mid-match isn't done: a rejoining client has a new iroh key, so nothing identifies it as the same player yet. iroh connections close after 5 s without a packet (keep-alive every second), so a dead peer is noticed in about 5–7 s, and a shorter relay hiccup is ridden out.

### Later / backlog
- Match velocity with a target body.
- Light probes (shootable).
- Ship upgrades: see §11.
- Radiance-cascade global illumination (§7.4).
- Better graphics, VFX, sound design (own sounds in place of Kenney's placeholders, §7.5).
- Larger player counts and performance profiling.

---

## 11. Progression & ship building (draft)

**Status: draft.** Direction agreed, details open. The steering prototype (§11.6) and the meta loop (§11.7, phase 2) are built; next are modules.

Between matches, players keep what they extracted, refine and craft it at the **base station**, and build the ship for their next raid from modules. In a raid, everything fitted or carried is at risk.

### 11.1 Vocabulary
| Concept | Name | Notes |
|---|---|---|
| Crystals and other resources a ship carries in a raid | **Hold** | today's `Cargo` |
| Items a ship carries in a raid | **Inventory** | today's `Inventory` |
| What the player keeps between raids | **Stash** | |
| What a ship takes into a raid | **Loadout** | its `Fitting` plus its inventory |
| What a ship brings out (or loses) | **Haul** | |
| A building block of a ship | **Module** | the frame segments are modules too |
| Where a module attaches | **Connector** | |
| Between raids: refining, crafting, fitting | **Base station** | the hangar screen |

"Hull" stays the health layer under the shield (§3.3); a ship's structure is its modules. `Turret` (the aim) becomes `Aim` once ships carry several turret modules.

### 11.2 Meta layer and sim boundary
- The sim never knows the stash. `MatchSettings` carries a `Loadout` per ship; `MatchResults` returns a `Haul` per ship (extracted: hold, inventory, modules; destroyed: what was lost).
- A new crate (`kyper_profile`) holds `Profile`, `Stash`, recipes and persistence: plain data and serde, no sim. Local files for local players; the server owns the profiles of players who joined it (§11.8).
- The client gets a base station screen between the lobby and the match.
- **Death:** stock modules are always free, so a player never runs out of a flyable ship. Found or crafted modules and carried items are lost and drop as pickups (as found weapons do today). In respawn matches a ship comes back with the stock fitting. *Open:* whether respawn matches should count for progression at all (for now they do, see §11.8).

### 11.3 Resources and crafting
- Several resources, each tied to a **place and its risk**, so where to go is the decision. First set:
  - **Common crystal** (today's): everywhere.
  - **Sun crystal:** on rocks in full starlight; mining it exposes you (§7.3).
  - **Shadow crystal:** deep in shadows, where mines and ambushes wait; you need your headlight.
  - **Volatile ore:** unstable rocks that explode when shot or towed too long (§9.3).
  - **Scrap alloy, electronics:** from derelicts (§6.7).
  - **Drone cores:** from destroyed seekers, sentries and scavenger nests.
- The hold counts each resource within one capacity. Each resource has its own **density**, so rare ones are heavy and slow the ship (§6.3). Pods show each resource's colour.
- **Refining happens at the base station only:** raw resources → refined materials. **Crafting:** refined materials plus components → modules and consumables. Recipes are a data table in `kyper_profile` (numbers to balance, not behaviour).
- Banked crystals become credits (exact economy open).

### 11.4 Modular ships
- Everything is a **module** joined at **connectors**, along a **spine**: a bow, N frame segments, a stern. Segments carry side connectors, mirrored by default. The base station screen is a list along the spine, not a free grid; the connector model allows a grid later.
- **Module kinds:**
  - **Core** (one per ship): bridge and reactor; sets the power budget and module limit. Better cores are a progression step.
  - **Frame segments:** lengthen the ship and add connectors. **Cargo pods** are segments too, so more cargo means a longer ship.
  - **Function modules:** engines, turrets, beam emitter, shield generator, sensors, launchers.
- **Connectors are typed:** `Structural`, `Hardpoint { arc }`, `Engine` (facing aft), `Utility`. A module only fits its kind of connector (enforced by the types). A turret's firing arc comes from its connector.
- **`Fitting`** is validated once (connectors, power budget, size cap). **`ShipStats`** are derived from it at spawn and replace the global `ShipConfig` numbers: compound collider, mass, centre of mass, real angular inertia (long ships turn slowly), thrust per direction from where the engines sit, hold capacity.
- The fitting is fixed for a life, so it replicates once; per-module state (turret angles, heat) is predicted.
- **Modules are hit zones** (`HitZones`, §6.5): shoot off an engine to slow a ship, breach a pod to spill its hold. Destroyed modules are disabled, not detached (the collider never changes mid-life).
- **Size costs:** bigger target, slower turns, more mass, maybe seen from further away. A hard size cap keeps ships able to pass rock gaps and dock with the evac.
- **Turrets:** each tracks the aim within its arc at its own turn rate; the trigger fires every turret of its fire group that can bear. Every ship keeps one 360° dorsal mount (beam, main gun); narrow arcs are the price of heavy weapons. A second fire group (rockets) needs a button: the gamepad layout gets reworked with fire groups.

### 11.5 Item ideas
- **Weapons:** rocket pod (dumbfire salvo, narrow arc); guided missile (locks only onto a ship you see, §7.3); flak; mining laser (strong on crystals, weak on shields); point defence (shoots seekers and rockets on its own); mine layer; torpedo (slow, heavy, towable); harpoon (rigid tether).
- **Utility modules:** beam variants (strong, long, twin); smoke launcher (a temporary occluder: a shadow to hide in); flare launcher (a light source to reveal or bait); heat sink (less exposure from thrust and fire); decoy (fake radar contact plus noise); sensor array; shield generators (capacity vs slow regen); armour plates; afterburner; inertial damper (stronger brake); collector magnet; drone bay (own scavenger or grappler); canister rack; better extractor; refinery is *not* one (refining is base-only).
- **Rare:** personal warp beacon (one-shot evac without a lane); secure vault (keeps N units on death); smuggler compartment (hidden from scans); beam jammer, flash mine, limpet launcher (§9.3) as player items.
- **Valuables:** black boxes and data cores from wrecks, rare crystal variants, artifacts.

### 11.6 Steering (prototype)
Modular ships make heading matter (turret arcs, engine layout, long ships), so steering moves towards **rotate-and-thrust** (Asteroids, SubSpace, Reassembly, Starsector), prototyped next to today's twin-stick scheme:
- `ShipInput::steering` is a `Steering`: `Absolute { thrust }` (twin-stick: world-space thrust, the hull turns towards it) or `Relative { thrust, turn }` (thrust in the hull's frame: `y` throttle, `x` strafe; `turn` sets a turn rate). AI ships fly `Absolute`.
- Relative: forward is full thrust, reverse and strafe weaker (per ship class). Turning drives the spin towards `turn × max_turn_rate`, limited by `max_angular_accel`; without turn input the spin stops. Both schemes turn the hull through the same turn-rate controller, so a class turns equally fast in either.
- Controls (relative): W/S or left stick up/down throttle, A/D or left stick left/right turn, Z/C strafe (keyboard only for now; the gamepad's bumpers reel the beam). The stick uses a per-axis dead zone so pushing up doesn't also turn. Aim is unchanged.
- **Ship classes** (prototype stand-ins for fittings, `ShipClass`): **light** (smaller, lighter, agile), **medium** (today's ship), **heavy** (twice as long, heavier, slow to turn, weak strafe). Each has its own hull outline (today's, scaled), mass, thrust split and turn limits. The model is today's, scaled.
- Lobby: **SHIP** (class of the local players' ships) and **STEERING** (scheme of the local players). `KYPER_SHIP=light|medium|heavy` and `KYPER_STEERING=absolute|relative` set them for quickstart runs.
- **Playtest (2026-12-01):** both schemes feel good; rotate-and-thrust is slightly preferred. Both stay, as a player setting.
- *Still open:* drift (an optional flight assist that cancels sideways drift), gamepad strafe, whether turning should come from real inertia instead of per-class limits (it will once fittings exist).

### 11.7 Phases
1. **Steering prototype** with ship classes (§11.6).
2. **Meta loop:** `Profile`, `Stash`, `Loadout`, `Haul` with today's items and weapons; base station screen; file persistence. *Built* (§11.8), joiners' profiles on the server too.
3. **Modules:** spine, core, frame segments, cargo pods, engines; `ShipStats` derived from the fitting.
4. **Multiple turrets:** hardpoints with arcs, fire groups.
5. **Resources and crafting:** new resources in the world, refining and recipes at the base station.
6. **Modules as hit zones.**
7. **More content:** rockets, missiles, utility modules, more cores.

### 11.8 Meta loop (as built)
Phase 2, with today's items and weapons.
- **Boundary:** `MatchSettings::loadouts` maps ship names to a `Loadout { weapon, inventory }` (one weapon slot, items within the `ItemConfig` caps); ships not listed (AI) fly the stock loadout (`Loadout::default()`: the cannon, no items). Names are the key because the sim doesn't spawn player ships and `ShipResult` already names them. Each `ShipResult` carries a `Haul { crystals, extracted, lost }`; the `Haul` component replaces `Banked`.
- **In the match** (`kyper_sim::loadout`): a ship's `Loadout` component is what its current run took in. Extracting moves its inventory and found weapons into `haul.extracted` and leaves it stock; being destroyed (also aboard a shot-down transport) or stranded at time-out puts the run's loadout into `haul.lost` (its gear drops as pickups as before).
- **Respawn matches:** a ship comes back with the stock loadout; only extracted hauls go to the stash. They count for progression like permadeath matches.
- **`kyper_profile`:** `Profile { stash, loadout }` (the loadout picked last), `Stash` (credits, items, found weapons; the cannon is free and never stashed). One RON file per local player slot (`profile-<n>.ron` in the user's data directory, or `KYPER_PROFILE_DIR`). Next to them, `identity.key`: the iroh secret key the game joins hosts with, made on the first join and kept, so a host knows the player by its endpoint ID between runs (the link's `RemoteEndpointId`; lightyear's 8-byte `PeerId` is cut from it). One identity per game, not per local player.
- **Settling:** launching takes the loadout out of the stash (and saves), so quitting mid-match loses it. The match's end banks the haul: crystals become credits (1 each), extracted gear goes into the stash. A match left without results gives the loadout back.
- **Base station** (client screen between lobby and match): per local player, the stash, loadout steppers (weapon, item counts) and buying items for credits (shield charge 20, repair kit 30; weapons are only found). Quickstart runs skip it, fly stock and leave profiles alone.
- **Results:** each ship's banked crystals plus what it brought out and lost.
- **Joiners** (players on a `kyper_server`, `kyper_server/src/profiles.rs`): the server owns their profiles, so they can't be edited. One RON file per player, `<endpoint id>.ron` in `--profiles <dir>` (default `kyper/profiles` in the user's data directory), keyed by the key the player joins with (the link's `RemoteEndpointId`); a new player starts with a new profile, and a file that doesn't load is played around and never overwritten.
  - **Messages** (`LobbyChannel`, ordered reliable, now both ways): the server sends each player their own profile only, `OwnProfile(Profile)`, once they join, after each request and when a match takes their loadout or settles it. The player changes it with `ProfileRequest::SetLoadout(Loadout)` (fitted to the stash and the `ItemConfig` caps, `Stash::fit`) and `ProfileRequest::Buy(ItemKind)` (`Stash::buy`); the server saves and sends the profile back. A request sent before `SetReadiness` is taken before it.
  - **Base station:** a joiner's lobby Start opens it once seated; it shows the profile the server sent (one column) and changes it by request only, and Launch becomes **Ready / Not ready**, with the server's countdown below. Back returns to the lobby (readiness stays).
  - **Settling on the server:** when the match starts, each player's ship takes their loadout (fitted) out of their stash into `MatchSettings::loadouts` under its name, and the profile is saved. The end banks each ship's haul from `MatchResults`. A match that ends without results (the server shutting down: Ctrl+C or SIGTERM, which `TerminalCtrlCHandlerPlugin` turns into `AppExit`) gives the loadouts back. A player who leaves mid-match loses what they took in: their ship becomes a derelict and isn't in the results.
  - Players of a local game keep the local profiles as above. Hosting from the lobby joins a child `kyper_server` (§2.3), so the host's players use profiles on it too, kept in `child_server_profiles` in the game's profile directory (`--profiles`, next to its key).
