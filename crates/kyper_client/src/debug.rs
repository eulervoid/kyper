//! Debug tooling. F1: world inspector, F2: tuning panel (`KYPER_TUNING_PANEL=1` starts with
//! it open, for screenshots), F3: physics gizmos, F4: reveal all
//! (see `render`), F5: the sim's light and sight tests and the rocks' star footprints (to
//! check the rendered lighting, star shadows and sight shadows against them;
//! `KYPER_LIGHT_TEST=1` starts with it on, for screenshots),
//! F6: drop one of each item, the found weapons, one of each module and a half-full canister
//! next to the first local player's ship (`KYPER_DROP=1` drops them once as the match starts, for screenshots).
//!
//! `KYPER_SCREENSHOT=<file.png>` saves a screenshot after a few seconds and exits
//! (to check visuals without a window). `KYPER_SCREENSHOT_SECS` sets the delay, counted from
//! the end of the loading screen, which a quickstart's match follows at once;
//! several (`5,5.1,5.2`) save a series in one run, to `<file>-1.png` and so on. The game
//! then opens no OS window (`main` leaves out winit), and the camera that would draw to the
//! window (the composite camera, which shows the views and the menus) renders into an
//! offscreen image of the primary `Window`'s size (1280×720). Capturing a window
//! wouldn't work anyway: macOS hands out no frame for an occluded one. If the image never
//! comes back from the GPU, the client logs an error and exits with a failure code.
//! `KYPER_SCREENSHOT_SCALE=2` renders it at twice the pixels, like a Retina display (to
//! check the UI's fine lines), and `KYPER_SCREENSHOT_SIZE=2560x720` in a window of that
//! size, e.g. a very wide one.
//!
//! `KYPER_QUICKSTART=1` skips the base station once: the match starts, with keyboard & mouse until
//! another device takes over. `KYPER_QUICKSTART=<secs>` also sets the match length. With
//! `KYPER_QUICKSTART_PLAYERS=2`, a second local player joins without a device, flown by
//! the AI, so split-screen can be checked with a screenshot. Quickstart matches fly the
//! free loadout and leave the profiles alone. `KYPER_QUICKSTART=loadout|trade|station|match|settings`
//! stays at the base station instead, on that tab, where a second player joins on the keyboard if
//! the first one has a gamepad (`KYPER_CONTROLLER`). `KYPER_PRESS=e,down,enter` presses those keys
//! there one after the other, or on the results or the in-match menu, to check in a screenshot
//! run where the focus goes (`up`, `down`, `left`, `right`, `enter`, `escape` or a letter; `wait`
//! waits a second; `launch` holds the button that launches, for the rest of the run). `KYPER_PROFILE_DIR=<dir>` keeps the profiles,
//! the controls, the preferences and the identity key there instead of the user's data directory. `KYPER_STATION_TURN=<degrees>`
//! holds the station beside the panel still, turned that far.
//!
//! `KYPER_SHIP=light|medium|heavy` sets the stock fitting of a local quickstart match's
//! players (the base station fits the others), `KYPER_BOW=basic|ram|scanner|salvage` its bow,
//! `KYPER_CORE=basic|large|fusion` its core, `KYPER_STERN=small|large|double|vectored` its stern engine
//! `KYPER_JETS=basic|strong|vectored` the jets on both its mounts and
//! `KYPER_SIDE_ENGINES=small|large|double|vectored` the engines on its first frame's flanks.
//! `KYPER_SHIP_COLOR=pink,lime` paints the ships of a local quickstart match's players, in
//! their order (the names of `ShipColor`).
//! `KYPER_STEERING=absolute|relative|point` presets the steering scheme of the local
//! players, on keyboard and mouse as well as on gamepads. Like `KYPER_GRAPHICS` and
//! `KYPER_RENDER_SCALE`, it goes before what is saved in `preferences.ron`, for this run only.
//! `KYPER_CONTROLLER=xbox|playstation|switch` sets the type of every controller: what prompts
//! call its buttons, and which ones confirm and cancel. In `KYPER_SCREENSHOT` runs the first
//! local player then plays with a made-up one, so the prompts show with none connected, and
//! `KYPER_PRESS` presses its buttons (`enter` confirms, `escape` is Start, the arrows are the d-pad).
//!
//! For screenshots that come out the same every run (to compare before and after a
//! change): `KYPER_SEED=<n>` starts every match with that world seed, so the asteroid
//! field and everything else drawn from `SimRng` repeats, and `KYPER_NO_AI=1` leaves the
//! AI slots empty. In `KYPER_SCREENSHOT` runs the local ships ignore their devices, mouse
//! cursor included, so the ship keeps its spawn heading. `KYPER_HOLD=fire,beam` holds
//! buttons for them instead (in any run: the devices are then ignored too), through the
//! normal input path, to check weapon visuals. `<button>@<secs>` holds it from that long
//! after the match started, `<button>@<from>-<until>` between those times, a press (e.g.
//! `beam,interact@1.5-1.6` presses the interact button once the beam holds). Buttons: `fire`, `beam`, `reel_in`,
//! `reel_out`, `brake`, `interact`, `back`, `beacon`, `item` (held long enough, it opens the item
//! menu), `swap_weapon`, `inventory` (a press opens the inventory overlay, e.g.
//! `inventory@1-1.1`), `inventory_confirm`, `inventory_throw`. They name actions, so they do the
//! same whatever input these have. `KYPER_REMAP=Brake:Key(KeyB),Beacon:Pad(North)` gives actions
//! other inputs, on every type of controller, as the file of the controls has them (the names
//! are in `bindings.rs`); such a run saves no controls. `KYPER_AIM=<x>,<y>` aims
//! the turret that way meanwhile (a world direction, `0,1` up), so the beam can catch
//! something beside the ship (e.g. `KYPER_DROP`'s canister, at `-1,0.2`).
//! `KYPER_ITEMS=probe,probe,rocket` fills a quickstart's local holds with those items
//! (`shield_charge`, `repair_kit`, `probe`, `drone_probe`, `prospector`, `collector_drone`,
//! `rocket`, `mine`, `emp_rocket`,
//! `emp_mine`, `flare`, `smoke`, `decoy`, `mining_rig`, `compressing_rig`, `canister_depot`,
//! `synthesizer`, `warp_beacon`), the first of them ready to use
//! (`KYPER_HOLD=item@1-1.05`), and `KYPER_WEAPON=cannon` fits that
//! weapon (`mining_laser`, `cannon`, `charge_cannon`, `grenade_launcher`, `ion_cannon`).
//!
//! `KYPER_LOOT=relic|rare|exotic|legendary` puts a relic or a data core of that class into every
//! hatch, to look at a discovery, and `KYPER_LOOT=materials` a repair kit, scrap and electronics.
//!
//! `KYPER_SHIP_AT=<x>,<y>` puts the local ships there (m) once the match started, to look
//! at a spot away from the spawn area (local matches only). The client logs where the fog
//! clouds lie. `KYPER_DRIFTER=<x>,<y>,<vx>,<vy>` adds an unpiloted ship there that flies at
//! that velocity (m/s) for the whole match, to watch a ship cross shadows, fog and the
//! glimpse band in a screenshot sequence (local matches only); `<x>,<y>,<vx>,<vy>,<aim x>,<aim y>`
//! has its lights on, the headlight pointing that way. `KYPER_DRIFTER_HOLD=fire,beam,thrust` holds
//! buttons for it (`thrust` along its aim, without moving it any faster), with `KYPER_WEAPON` fitted
//! and its lights off, to look at the effects of a hidden ship.
//! `KYPER_SHIP_COLORS_AT=<x>,<y>` lines up an unpiloted ship of every colour round there, in two
//! rows of five, to compare the liveries in starlight, shadow or a headlight (local matches only).
//! `KYPER_ROCKS=<x>,<y>,<radius>[,<substances>[,<family>[,<drills>]]][;...]` adds rocks at rest there, to
//! shoot at or to compare (local matches only), with `brack`, `halcene` or `morvane` in
//! them (`hidden_halcene`: a hidden vein), `ethrine` (a gas rock) or nothing (empty), and of a family (`boulder` unless given, `splinter`,
//! `slab`, `block`, `twin`, `bitten`), so rich that they keep `drills` ships' drills busy (1
//! unless given; a motherlode from 1.6). Screenshot runs log where the
//! biggest rocks, the derelicts, the mines, the rocks with substances and the extraction zones lie, to put the ship next to one. `KYPER_RIG=1` then sets a
//! drilling mining rig on the rock with substances nearest the first local ship, once, to look at one
//! (`KYPER_RIG=compressing` a compressing rig, on the nearest with Brack; local
//! matches only; screenshot runs can't aim one). `KYPER_DEPOT=<canisters>` likewise sets a
//! canister depot of that ship on the nearest rock, with that many of its canisters floating off
//! its tip for the collectors to fetch. `KYPER_SYNTHESIZER=<dx>,<dy>,<canisters>` sets a synthesizer
//! of that ship that far (m) from it in free space, with that many canisters around it for the
//! collectors to fetch, two of Brack to one of Halcene. `KYPER_SENTRY=own|peaceful|hostile`
//! sets a sentry on the nearest rock, the ship's own or an AI ship's; a hostile one was shot at by
//! the ship. `KYPER_CAMERA_HEIGHT=<m>` sets the
//! follow camera's height (70 m with one view), to look at things closer up.
//! `KYPER_GRAPPLERS=<count>` keeps that many grapplers within 30 m of the first local ship,
//! new ones appearing 14 m off where `KYPER_AIM` points, so held fire shoots one after the
//! other (local matches only). `KYPER_REMATCH=1` starts the next quickstart match as soon
//! as one ends, to run many in one go.
//! `KYPER_GUARD_ALERT=lockdown` holds the Guards' alert at that stage all match long, from
//! the start (`unaware`, `patrol`, `search`, `lockdown`; `off` keeps them away, `clock` is
//! the normal rise), to look at squads without waiting (local matches and `KYPER_HOST`).
//! `KYPER_GUARD_PROBE_AT=<x>,<y>` drops a GuardProbe there (m) once the match started, to
//! look at one without waiting for a squad to drop it (local matches only).
//! `KYPER_GUARD_SCOUT=<dx>,<dy>[,<secs>]` puts a Guard scout that far (m) from the first
//! local ship, once, `secs` (default 0) into the match, to look at its signal (local
//! matches only; with `KYPER_SCREENSHOT_SECS` a little later, as the signal lasts 1.5 s).
//! `KYPER_GUARD_SQUAD_AT=<x>,<y>[,<secs>]` warps a squad of three in there, once, `secs`
//! (default 0) into the match, to look at the warp (local matches only): a patrol, or one of the
//! stage that `KYPER_GUARD_ALERT` holds, whose ships may carry data cores.
//! `KYPER_BREAKUPS=grappler,scavenger` keeps breaking up one of each of those in front of the
//! first local ship, a row for each: the next one along every 0.15 s, so one screenshot shows a
//! burst at every age (`nest`, `canister`, `mining_rig`, `canister_depot`, `synthesizer`,
//! `collector`, `probe`, `decoy`, `guard_probe`,
//! `guard_scout`, `transport`; local matches only).
//! `KYPER_SHIP_ENDS=<dx>,<dy>,<secs>` puts a ship of every end that far (m) from the first local
//! ship and destroys them `secs` into the match, 8 m apart along x: a derelict, an explosion and a
//! Guard ship's derelict, all drifting to the right with 40 units aboard (local matches only).
//! `KYPER_COLLISION_ASSIST=on|off` sets whether players' ships brake by themselves before
//! obstacles (local matches and `KYPER_HOST`, also `kyper_server`; on a joined server, its
//! setting counts). The tuning panel switches it during a local match.
//! `KYPER_TURN_ASSIST=on|off` does the same for whether the hull waits with its turn towards
//! the thrust (TWIN-STICK and POINT) while an obstacle is in the way.
//! `KYPER_PART_DAMAGE=0.3,1,0,0.6` sets every ship's parts that can break to those shares of
//! their strength for the whole match (`0` is broken; parts in the order of
//! `ShipStats::breakable_parts`, the ones left out stay whole), to look at damaged ships and
//! their HUD (local matches only).
//! `KYPER_SHIELD=<share>` sets the local ships' shields to that share of their charge once, half a
//! second into the match, and holds all others there, so held fire keeps hitting (or breaking) the
//! same shield. `KYPER_TRANSPORT_AT=<x>,<y>` puts a transport there that waits for the local
//! ship, to look at shields being hit and recharged, or to dock (`KYPER_AIM=0,1
//! KYPER_HOLD=beam,interact@1.5-1.6` from behind it); `KYPER_TRANSPORT_AT=<x>,<y>,<secs>` has it
//! warp in after that long, and `KYPER_TRANSPORT_LOAD=<units>` puts Brack aboard, to
//! see how full it is (204 is full; local matches only). `KYPER_TRANSPORT_DOWN=<secs>` shoots
//! down every transport that long into the match, with a ship aboard if it has docked by then.
//! `KYPER_NOTICES=1` keeps the longest notices showing in every view's notice area, and
//! the longest salvage and canister prompts in its prompt slot, to check that nothing in
//! the HUD draws over anything else.
//!
//! `KYPER_MOTION_REPORT=<secs>` flies the own ship and prints how smoothly everything was drawn
//! after that long in a match, and `KYPER_LATENCY=<ms>` delays what the server sends (see
//! `debug/motion_report.rs`).
//!
//! To measure frame cost: `KYPER_RENDER_STATS=1` logs the frame time every second, and in
//! `KYPER_SCREENSHOT` runs renders as fast as it can instead of at 60 Hz, so in a release
//! build `frame_time` shows what a frame costs, on the CPU or the GPU, whichever takes longer
//! (`debug/frames_in_flight.rs`). (Bevy's `RenderDiagnosticsPlugin` can't time
//! passes on Metal, which has no timestamps inside encoders, and uncapped it runs out of
//! counter sample buffers and loses the device.) `KYPER_NO_FOG=1` leaves the fog clouds
//! undrawn, to compare. `KYPER_PIPELINE_REPORT=1` logs which pipelines compile in which
//! frame and how long it waits for them (see `debug/pipeline_report.rs`).
//! `KYPER_RENDER_SCALE=100|75|50` draws the views with that share of the screen's pixels per
//! side (`graphics::RenderScale`).
//!
//! `KYPER_HOST=1` presses the base station's Host once: starts `kyper_server` with its
//! rules (`KYPER_QUICKSTART=<secs>` sets the match length), joins it with the keyboard &
//! mouse and prints `invite <code>`. `KYPER_JOIN=<code>` joins that server with the keyboard &
//! mouse. With `KYPER_READY=1`, a game that joined a server readies up once seated (once per
//! run), so the server starts its match without anyone pressing Ready. Two processes with
//! `KYPER_SCREENSHOT` show a networked match from both sides.
//! With `KYPER_JOIN` or `KYPER_HOST`, `KYPER_BUY=repair_kit,shield_charge` buys those items on the server once the
//! profile arrived (once per run) and takes them into the loadout.
//!
//! `KYPER_TRIGGER_TRACE=1` logs, every frame a gamepad player fires or beams (and the
//! frame it stops), the analog value and digital state Bevy holds for RT2 and LT2, to
//! find which layer still says held when fire or the beam hangs. Join at the base station
//! with the gamepad: `KYPER_QUICKSTART` joins with keyboard and mouse.
//!
//! `KYPER_AUDIO_DEVICE=<name>` plays the sound on the first output device whose name
//! contains `<name>` (e.g. `BlackHole`, to run the game without hearing it).
//! `KYPER_SCREENSHOT` runs play on `BlackHole` unless it names another device.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{
    camera::{ImageRenderTarget, RenderTarget},
    diagnostic::FrameCount,
    input::{
        ButtonState, InputSystems,
        common_conditions::input_toggle_active,
        gamepad::{RawGamepadButtonChangedEvent, RawGamepadEvent},
        keyboard::{Key, KeyboardInput},
    },
    prelude::*,
    render::{
        render_resource::TextureFormat,
        view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
    },
    window::PrimaryWindow,
};
use bevy_egui::{EguiGlobalSettings, EguiPlugin, PrimaryEguiContext};
use bevy_inspector_egui::quick::WorldInspectorPlugin;
use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
use kyper_sim::breakup::BREAKUP_TICKS;
use kyper_sim::canister::canister_bundle;
use kyper_sim::depot::spawn_depot;
use kyper_sim::grappler::grappler_bundle;
use kyper_sim::rig::spawn_rig;
use kyper_sim::salvage::{DerelictLoot, Loot, Stowage};
use kyper_sim::sentry::spawn_ship_sentry;
use kyper_sim::synthesizer::spawn_synthesizer;
use kyper_sim::transport::transport_bundle;
use kyper_sim::{pickup::pickup_physics, prelude::*};

use kyper_net::protocol::{LobbyChannel, ProfileRequest, Readiness, ServerRoster, SetReadiness};
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Segment, Spine, Stern};
use kyper_sim::is_authoritative;
use lightyear::prelude::{LocalId, MessageSender};

use crate::base_station::{ServerProfile, Tab};
use crate::bindings::{self, BindingSet, BoundInput, SavedControls};
use crate::button_labels::{
    ButtonCap, ButtonLayout, ButtonLayouts, LayoutChoice, PadButton, SystemCap,
};
use crate::camera::{CompositeCamera, FollowCamera, PlayerView};
use crate::device_takeover::DeviceTakeover;
use crate::hud::{HudNotice, HudPrompts};
use crate::input::{ControlledShip, HeldInput, HeldPress, PlayerController};
use crate::item_menu::ReadyItem;
use crate::livery;
use crate::match_menu::MENU_BUTTON;
use crate::prompt::prompt;
use crate::roster::{InputDevice, MAX_LOCAL_PLAYERS, Roster};
use crate::ui::{self, UiFont, colors};
use crate::{GameState, LocalShip, LocalShips, net};

mod frames_in_flight;
mod motion_report;
mod pipeline_report;
mod tuning_panel;

pub fn plugin(app: &mut App) {
    select_audio_device(app);
    if let Ok(value) = std::env::var("KYPER_GUARD_ALERT") {
        match GuardSchedule::parse(&value) {
            Some(schedule) => {
                info!("KYPER_GUARD_ALERT: the Guards come in by {schedule:?}");
                app.insert_resource(GuardConfig {
                    schedule,
                    ..default()
                });
            }
            None => warn!(
                "KYPER_GUARD_ALERT: no schedule {value:?} (off, clock, unaware, patrol, search, lockdown)"
            ),
        }
    }
    app.insert_resource(CollisionAssistConfig::from_env());
    app.insert_resource(TurnAssistConfig::from_env());
    if std::env::var_os("KYPER_RENDER_STATS").is_some() {
        app.add_plugins((
            bevy::diagnostic::FrameTimeDiagnosticsPlugin::default(),
            bevy::diagnostic::LogDiagnosticsPlugin::default(),
        ));
    }
    app.add_plugins((
        EguiPlugin::default(),
        WorldInspectorPlugin::new().run_if(input_toggle_active(false, KeyCode::F1)),
        frames_in_flight::plugin,
        motion_report::plugin,
        pipeline_report::plugin,
        tuning_panel::plugin,
        PhysicsDebugPlugin,
    ))
    .add_systems(Startup, |mut store: ResMut<GizmoConfigStore>| {
        store.config_mut::<PhysicsGizmos>().0.enabled = false;
    })
    // The inspectors draw over the window, not into the image of the first camera spawned.
    .insert_resource(EguiGlobalSettings {
        auto_create_primary_context: false,
        ..default()
    })
    .add_observer(|add: On<Add<CompositeCamera>>, mut commands: Commands| {
        commands.entity(add.entity).insert(PrimaryEguiContext);
    })
    .add_systems(
        Update,
        (
            toggle_physics_gizmos,
            log_gamepads,
            drop_items
                .run_if(in_state(GameState::Match))
                .run_if(is_authoritative),
        ),
    )
    .add_systems(
        Update,
        trace_triggers.run_if(|| std::env::var_os("KYPER_TRIGGER_TRACE").is_some()),
    )
    .add_systems(PostStartup, render_offscreen_for_screenshot)
    .add_systems(
        Startup,
        remap_from_env.run_if(|| std::env::var_os("KYPER_REMAP").is_some()),
    )
    .add_systems(
        Startup,
        connect_made_up_gamepad
            .run_if(|| screenshot_requested() && std::env::var_os("KYPER_CONTROLLER").is_some()),
    )
    .add_systems(
        PreUpdate,
        set_controller_type
            .run_if(|| std::env::var_os("KYPER_CONTROLLER").is_some())
            .after(InputSystems)
            .before(DeviceTakeover),
    )
    .add_systems(
        Update,
        screenshot_and_exit
            .run_if(resource_exists::<ScreenshotRequest>)
            .run_if(not(in_state(GameState::WarmUp))),
    )
    .add_systems(
        OnEnter(GameState::BaseStation),
        // Quickstart first: hosting takes its match length.
        (quickstart, host_or_join).chain(),
    )
    .add_systems(
        Update,
        ready_once_seated
            .run_if(not(in_state(GameState::Match)))
            .run_if(|| std::env::var("KYPER_READY").is_ok_and(|value| value == "1")),
    )
    .add_systems(
        Update,
        (
            press_menu_keys
                .run_if(|| std::env::var_os("KYPER_PRESS").is_some())
                .run_if(not(in_state(GameState::WarmUp))),
            buy_once_joined.run_if(|| std::env::var_os("KYPER_BUY").is_some()),
        ),
    )
    .add_systems(
        OnEnter(GameState::Match),
        (
            // After the match took its AI count from the roster.
            fix_match_settings.after(crate::start_match),
            // After the quickstart's AI player lost its controller, so none is held.
            hold_buttons
                .after(crate::start_match)
                .after(hand_quickstart_player_to_ai),
        ),
    )
    .add_systems(
        OnEnter(GameState::Match),
        (
            join_quickstart_ai_player.before(crate::start_match),
            hand_quickstart_player_to_ai.after(crate::start_match),
        )
            .run_if(resource_exists::<QuickstartAiPlayer>),
    )
    .add_systems(
        OnEnter(GameState::Match),
        show_longest_prompts
            .after(crate::hud::spawn_huds)
            .run_if(|| std::env::var_os("KYPER_NOTICES").is_some()),
    )
    .add_systems(
        Update,
        post_longest_notices
            .run_if(in_state(GameState::Match))
            .run_if(|| std::env::var_os("KYPER_NOTICES").is_some()),
    )
    .add_systems(
        Update,
        (
            fill_hatches.run_if(|| std::env::var_os("KYPER_LOOT").is_some()),
            ready_first_item.run_if(|| std::env::var_os("KYPER_ITEMS").is_some()),
            set_sentry_once.run_if(|| std::env::var_os("KYPER_SENTRY").is_some()),
            set_rig_once.run_if(|| std::env::var_os("KYPER_RIG").is_some()),
            set_depot_once.run_if(|| std::env::var_os("KYPER_DEPOT").is_some()),
            set_synthesizer_once.run_if(|| std::env::var_os("KYPER_SYNTHESIZER").is_some()),
            drop_guard_probe_once.run_if(|| std::env::var_os("KYPER_GUARD_PROBE_AT").is_some()),
            line_up_breakups.run_if(|| std::env::var_os("KYPER_BREAKUPS").is_some()),
            show_ship_ends.run_if(|| std::env::var_os("KYPER_SHIP_ENDS").is_some()),
            hold_part_damage.run_if(|| std::env::var_os("KYPER_PART_DAMAGE").is_some()),
            hold_shields.run_if(|| std::env::var_os("KYPER_SHIELD").is_some()),
            spawn_scout_once.run_if(|| std::env::var_os("KYPER_GUARD_SCOUT").is_some()),
            warp_in_squad_once
                .run_if(|| std::env::var_os("KYPER_GUARD_SQUAD_AT").is_some())
                .run_if(resource_exists::<SimRng>),
        )
            .chain()
            .run_if(in_state(GameState::Match))
            .run_if(is_authoritative),
    )
    .add_systems(
        Update,
        (draw_light_test, draw_star_footprints).run_if(input_toggle_active(
            std::env::var_os("KYPER_LIGHT_TEST").is_some(),
            KeyCode::F5,
        )),
    )
    .add_systems(
        OnEnter(MatchState::Running),
        spawn_drifter
            .after(PlaceWorld)
            .run_if(is_authoritative)
            .run_if(|| std::env::var_os("KYPER_DRIFTER").is_some()),
    )
    // In a tick: between ticks, drawing puts positions back to where the last one left them.
    .add_systems(
        FixedUpdate,
        move_ships_once
            .before(SimSet::Input)
            .run_if(in_state(MatchState::Running))
            .run_if(is_authoritative)
            .run_if(|| std::env::var_os("KYPER_SHIP_AT").is_some()),
    )
    .add_systems(
        Update,
        spawn_own_transport
            .run_if(in_state(MatchState::Running))
            .run_if(is_authoritative)
            .run_if(|| std::env::var_os("KYPER_TRANSPORT_AT").is_some()),
    )
    .add_systems(
        FixedUpdate,
        shoot_down_transports_once
            .before(SimSet::Damage)
            .run_if(in_state(MatchState::Running))
            .run_if(is_authoritative)
            .run_if(|| std::env::var_os("KYPER_TRANSPORT_DOWN").is_some()),
    )
    .add_systems(
        OnEnter(MatchState::Running),
        line_up_ship_colors
            .after(PlaceWorld)
            .run_if(is_authoritative)
            .run_if(|| std::env::var_os("KYPER_SHIP_COLORS_AT").is_some()),
    )
    .add_systems(
        OnEnter(MatchState::Running),
        spawn_rocks
            .after(PlaceWorld)
            .run_if(is_authoritative)
            .run_if(|| std::env::var_os("KYPER_ROCKS").is_some()),
    )
    .add_systems(
        Update,
        log_big_rocks
            .run_if(in_state(GameState::Match))
            .run_if(|| std::env::var_os("KYPER_SCREENSHOT").is_some()),
    )
    .add_systems(
        Update,
        keep_grapplers
            .run_if(in_state(GameState::Match))
            .run_if(is_authoritative)
            .run_if(|| std::env::var_os("KYPER_GRAPPLERS").is_some()),
    )
    .add_systems(
        Update,
        rematch
            .run_if(not(in_state(GameState::Match)))
            .run_if(|| std::env::var_os("KYPER_REMATCH").is_some()),
    )
    .add_systems(FixedUpdate, fly_drifters.before(SimSet::Control));
}

/// `KYPER_GRAPPLERS`, see the module docs.
fn keep_grapplers(
    mut commands: Commands,
    config: Res<GrapplerConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<&Position, (With<Ship>, Without<ShipInactive>)>,
    grapplers: Query<&Position, With<Grappler>>,
) {
    let wanted: usize = std::env::var("KYPER_GRAPPLERS")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(1);
    let Some(ship) = local_ships.0.first().and_then(|&ship| ships.get(ship).ok()) else {
        return;
    };
    let near = grapplers
        .iter()
        .filter(|grappler| grappler.distance(ship.0) < 30.0)
        .count();
    let ahead = aim_from_env().unwrap_or(Vec2::Y);
    for index in near..wanted {
        let aside = ahead.perp() * 1.5 * index as f32;
        commands.spawn(grappler_bundle(&config, ship.0 + ahead * 14.0 + aside));
        info!("KYPER_GRAPPLERS: one appears");
    }
}

/// `KYPER_REMATCH`, see the module docs: by way of the base station, like a player.
fn rematch(
    state: Res<State<GameState>>,
    mut next_state: ResMut<NextState<GameState>>,
    mut matches: Local<u32>,
) {
    match state.get() {
        GameState::Results => next_state.set(GameState::BaseStation),
        GameState::BaseStation => {
            *matches += 1;
            info!("KYPER_REMATCH: match {}", *matches);
            next_state.set(GameState::Match);
        }
        GameState::WarmUp | GameState::Match => {}
    }
}

/// `KYPER_DRIFTER`'s ship: flies at this velocity, whatever happens to it.
#[derive(Component)]
struct Drifter(Vec2);

fn spawn_drifter(mut commands: Commands, config: Res<ShipConfig>) {
    let value = std::env::var("KYPER_DRIFTER").unwrap_or_default();
    let numbers: Vec<f32> = value
        .split(',')
        .filter_map(|number| number.trim().parse().ok())
        .collect();
    let (x, y, vx, vy, lit_aim) = match numbers[..] {
        [x, y, vx, vy] => (x, y, vx, vy, None),
        [x, y, vx, vy, aim_x, aim_y] => (x, y, vx, vy, Some(Vec2::new(aim_x, aim_y))),
        _ => {
            warn!("KYPER_DRIFTER: {value:?} is no x,y,vx,vy or x,y,vx,vy,aim x,aim y");
            return;
        }
    };
    let ship = spawn_ship(&mut commands, &config, Vec2::new(x, y));
    let held = std::env::var("KYPER_DRIFTER_HOLD").ok();
    let holds = |button: &str| {
        let mut held = held.iter().flat_map(|held| held.split(','));
        held.any(|name| name.trim() == button)
    };
    if let Some(aim) = lit_aim {
        commands.entity(ship).insert(ShipInput {
            aim,
            lights: held.is_none(),
            fire: holds("fire"),
            beam: holds("beam"),
            steering: Steering::Absolute {
                thrust: if holds("thrust") {
                    aim.normalize_or_zero()
                } else {
                    Vec2::ZERO
                },
            },
            ..default()
        });
        if let Some(weapon) = weapon_from_env() {
            commands.entity(ship).insert(Weapons::new(weapon));
        }
    }
    commands.entity(ship).insert(Drifter(Vec2::new(vx, vy)));
    info!("KYPER_DRIFTER: a ship flies from ({x}, {y}) at ({vx}, {vy}) m/s");
}

/// `KYPER_SHIP_COLORS_AT`, see the module docs.
fn line_up_ship_colors(mut commands: Commands, config: Res<ShipConfig>) {
    let value = std::env::var("KYPER_SHIP_COLORS_AT").unwrap_or_default();
    let numbers: Vec<f32> = value
        .split(',')
        .filter_map(|number| number.trim().parse().ok())
        .collect();
    let [x, y] = numbers[..] else {
        warn!("KYPER_SHIP_COLORS_AT: {value:?} is no x,y");
        return;
    };
    let columns = ShipColor::ALL.len().div_ceil(2);
    for (index, color) in ShipColor::ALL.into_iter().enumerate() {
        let (row, column) = (index / columns, index % columns);
        let offset = Vec2::new(
            (column as f32 - (columns - 1) as f32 / 2.0) * 3.5,
            if row == 0 { 2.5 } else { -2.5 },
        );
        let ship = spawn_ship(&mut commands, &config, Vec2::new(x, y) + offset);
        commands.entity(ship).insert(color);
    }
}

/// `KYPER_ROCKS`, see the module docs.
fn spawn_rocks(
    mut commands: Commands,
    config: Res<AsteroidFieldConfig>,
    drill_config: Res<DrillConfig>,
) {
    let value = std::env::var("KYPER_ROCKS").unwrap_or_default();
    for (index, rock) in value.split(';').enumerate() {
        let fields: Vec<&str> = rock.split(',').map(str::trim).collect();
        let numbers: Vec<f32> = fields
            .iter()
            .take(3)
            .filter_map(|number| number.parse().ok())
            .collect();
        let drills = fields
            .get(5)
            .and_then(|number| number.parse().ok())
            .unwrap_or(1.0);
        let substances = |kind| Some(SubstanceDeposit::feeding(kind, drills, &drill_config));
        let substances_name = fields.get(3).copied().unwrap_or_default();
        let (is_hidden, kind_name) = match substances_name.strip_prefix("hidden_") {
            Some(kind_name) => (true, kind_name),
            None => (false, substances_name),
        };
        let deposit = match kind_name {
            "" | "ethrine" => None,
            "brack" => substances(DepositKind::Brack),
            "halcene" => substances(DepositKind::Halcene),
            "morvane" => substances(DepositKind::Morvane),
            other => {
                warn!("KYPER_ROCKS: {other:?} is no substance that is mined");
                None
            }
        };
        let [x, y, radius] = numbers[..] else {
            warn!("KYPER_ROCKS: {rock:?} is no x,y,radius");
            continue;
        };
        let family = match fields.get(4) {
            None | Some(&"") => RockFamily::Boulder,
            Some(name) => {
                let named = RockFamily::ALL
                    .into_iter()
                    .find(|family| format!("{family:?}").eq_ignore_ascii_case(name));
                let Some(family) = named else {
                    warn!("KYPER_ROCKS: {name:?} is no family of rocks");
                    continue;
                };
                family
            }
        };
        let shape = AsteroidShape::procedural(family, index as u64, radius);
        let mut rock = commands.spawn(asteroid_bundle(shape, &config, Vec2::new(x, y), 0.0));
        match deposit {
            Some(deposit) if is_hidden => {
                rock.insert(HiddenVein(deposit));
            }
            Some(deposit) => {
                rock.insert(deposit);
            }
            None => {}
        }
        if kind_name == "ethrine" {
            rock.insert(GasPocket { units: 90 });
        }
    }
}

fn fly_drifters(mut drifters: Query<(&Drifter, &mut LinearVelocity)>) {
    for (drifter, mut velocity) in &mut drifters {
        velocity.0 = drifter.0;
    }
}

/// Picks the output device named in `KYPER_AUDIO_DEVICE`, before the audio stream starts.
/// Screenshot runs default to BlackHole, as they run in the background.
fn select_audio_device(app: &mut App) {
    use bevy_seedling::platform::{
        AudioStreamConfig,
        cpal::{CpalConfig, CpalOutputConfig, default_host_enumerator},
    };
    let wanted = match std::env::var("KYPER_AUDIO_DEVICE") {
        Ok(name) => name,
        Err(_) if screenshot_requested() => "BlackHole".into(),
        Err(_) => return,
    };
    let devices = default_host_enumerator().output_devices();
    let Some(device) = devices.into_iter().find(|device| {
        device
            .name
            .as_ref()
            .is_some_and(|name| name.contains(&wanted))
    }) else {
        warn!("Audio: no output device named like {wanted:?}, using the default");
        return;
    };
    info!("Audio: playing on {:?}", device.name);
    app.insert_resource(AudioStreamConfig(CpalConfig {
        output: CpalOutputConfig {
            device_id: Some(device.id),
            ..default()
        },
        ..default()
    }));
}

/// Logs gamepad connections and (throttled) raw input, to diagnose controller issues.
fn log_gamepads(
    mut connections: MessageReader<bevy::input::gamepad::GamepadConnectionEvent>,
    gamepads: Query<(Entity, &Gamepad)>,
    time: Res<Time>,
    mut last_log: Local<f32>,
) {
    for event in connections.read() {
        info!("gamepad {:?}: {:?}", event.gamepad, event.connection);
    }
    if time.elapsed_secs() - *last_log < 0.5 {
        return;
    }
    for (entity, pad) in &gamepads {
        let pressed: Vec<_> = pad.get_pressed().collect();
        let (l, r) = (pad.left_stick(), pad.right_stick());
        if !pressed.is_empty() || l.length() > 0.1 || r.length() > 0.1 {
            info!("gamepad {entity}: left {l:.2} right {r:.2} pressed {pressed:?}");
            *last_log = time.elapsed_secs();
        }
    }
}

/// See `KYPER_TRIGGER_TRACE` in the module docs.
fn trace_triggers(
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<&ShipInput>,
    gamepads: Query<&Gamepad>,
    frames: Res<FrameCount>,
    mut held: Local<bevy::platform::collections::HashMap<Entity, bool>>,
) {
    for (device, ship) in &controllers {
        let InputDevice::Gamepad(gamepad_entity) = *device else {
            continue;
        };
        let (Ok(input), Ok(gamepad)) = (ships.get(ship.0), gamepads.get(gamepad_entity)) else {
            continue;
        };
        let now_held = input.fire || input.beam;
        let was_held = held.insert(ship.0, now_held).unwrap_or(false);
        if !now_held && !was_held {
            continue;
        }
        let trigger = |button| {
            let value = gamepad.get(button).unwrap_or(f32::NAN);
            format!(
                "{value:.4} {}",
                if gamepad.pressed(button) {
                    "pressed"
                } else {
                    "released"
                }
            )
        };
        info!(
            "frame {} gamepad {gamepad_entity}: fire {} beam {} | RT2 {} | LT2 {}",
            frames.0,
            input.fire,
            input.beam,
            trigger(GamepadButton::RightTrigger2),
            trigger(GamepadButton::LeftTrigger2),
        );
    }
}

/// The device of the second quickstart player: a gamepad that doesn't exist, so nothing
/// else drives the ship.
const QUICKSTART_AI_DEVICE: InputDevice = InputDevice::Gamepad(Entity::PLACEHOLDER);

/// Set by `KYPER_QUICKSTART_PLAYERS=2`: the second local player's ship is flown by the AI.
#[derive(Resource)]
struct QuickstartAiPlayer;

/// `KYPER_HOST` and `KYPER_JOIN`, see the module docs.
fn host_or_join(
    mut commands: Commands,
    roster: Res<Roster>,
    settings: Res<MatchSettings>,
    mut notice: ResMut<net::SessionNotice>,
    mut done: Local<bool>,
) {
    if std::mem::replace(&mut *done, true) {
        return;
    }
    if hosting_from_env() {
        if let Err(failed) = crate::child_server::host(&mut commands, &roster, &settings) {
            *notice = failed;
        }
    } else if let Ok(code) = std::env::var("KYPER_JOIN")
        && let Err(error) = net::join(&mut commands, &code)
    {
        warn!("KYPER_JOIN: can't join with {code:?}: {error}");
        *notice = net::SessionNotice::NotAnInviteCode;
    }
}

fn hosting_from_env() -> bool {
    std::env::var("KYPER_HOST").is_ok_and(|value| value == "1")
}

/// `KYPER_READY`, see the module docs.
fn ready_once_seated(
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    mut senders: Query<&mut MessageSender<SetReadiness>>,
    mut done: Local<bool>,
) {
    let net::Session::Join { client } = *session else {
        return;
    };
    if *done || net::own_seat(*session, &server_rosters, &local_ids).is_none() {
        return;
    }
    if let Ok(mut sender) = senders.get_mut(client) {
        info!("KYPER_READY: ready");
        sender.send::<LobbyChannel>(SetReadiness(Readiness::Ready));
        *done = true;
    }
}

/// `KYPER_CONTROLLER`, see the module docs.
fn controller_type_from_env() -> Option<ButtonLayout> {
    match std::env::var("KYPER_CONTROLLER").ok()?.as_str() {
        "xbox" => Some(ButtonLayout::Xbox),
        "playstation" => Some(ButtonLayout::PlayStation),
        "switch" => Some(ButtonLayout::Nintendo),
        other => {
            warn!("KYPER_CONTROLLER: no type named {other:?} (xbox, playstation, switch)");
            None
        }
    }
}

/// Every gamepad that connects is of the type `KYPER_CONTROLLER` names.
fn set_controller_type(
    mut commands: Commands,
    connected: Query<Entity, (Added<Gamepad>, Without<LayoutChoice>)>,
) {
    if connected.is_empty() {
        return;
    }
    if let Some(layout) = controller_type_from_env() {
        for gamepad in &connected {
            commands
                .entity(gamepad)
                .insert(LayoutChoice::Chosen(layout));
        }
    }
}

/// The first local player of a screenshot run plays with a gamepad nobody holds.
fn connect_made_up_gamepad(mut commands: Commands, mut roster: ResMut<Roster>) {
    let gamepad = commands.spawn((Name::new("Made-up gamepad"), Gamepad::default()));
    roster.take_over(InputDevice::Gamepad(gamepad.id()));
}

/// `KYPER_PRESS`, see the module docs: a key every half second, once the loading screen is gone.
///
/// After slow frames several keys are due at once. They still go out a few frames apart: a key
/// pressed in two consecutive frames counts as held, so the menu would take it as one press.
fn press_menu_keys(
    time: Res<Time<Real>>,
    frames: Res<FrameCount>,
    window: Single<Entity, With<PrimaryWindow>>,
    roster: Res<Roster>,
    layouts: ButtonLayouts,
    mut keyboard: MessageWriter<KeyboardInput>,
    mut gamepads: MessageWriter<RawGamepadEvent>,
    mut held_button: Local<Option<(Entity, GamepadButton)>>,
    mut elapsed_secs: Local<f32>,
    mut pressed: Local<usize>,
    mut last_press_frame: Local<u32>,
) {
    const FIRST_SECS: f32 = 2.0;
    const EACH_SECS: f32 = 0.5;
    const FRAMES_BETWEEN: u32 = 4;
    *elapsed_secs += time.delta_secs();
    if frames.0.wrapping_sub(*last_press_frame) < FRAMES_BETWEEN {
        return;
    }
    let mut set_button = |gamepad, button, value| {
        let change = RawGamepadButtonChangedEvent::new(gamepad, button, value);
        gamepads.write(RawGamepadEvent::Button(change));
    };
    if let Some((gamepad, button)) = held_button.take() {
        *last_press_frame = frames.0;
        set_button(gamepad, button, 0.0);
        return;
    }
    let due = ((*elapsed_secs - FIRST_SECS) / EACH_SECS).max(0.0) as usize;
    let value = std::env::var("KYPER_PRESS").unwrap_or_default();
    // A wait takes the place of two keys.
    let keys = value.replace("wait", ",");
    let Some(name) = keys.split(',').nth(*pressed).filter(|_| *pressed < due) else {
        return;
    };
    *pressed += 1;
    *last_press_frame = frames.0;
    let letter = |letter: &str| Key::Character(letter.into());
    let (key_code, logical_key, button) = match name {
        "" => return,
        "up" => (KeyCode::ArrowUp, Key::ArrowUp, GamepadButton::DPadUp.into()),
        "down" => (
            KeyCode::ArrowDown,
            Key::ArrowDown,
            GamepadButton::DPadDown.into(),
        ),
        "left" => (
            KeyCode::ArrowLeft,
            Key::ArrowLeft,
            GamepadButton::DPadLeft.into(),
        ),
        "right" => (
            KeyCode::ArrowRight,
            Key::ArrowRight,
            GamepadButton::DPadRight.into(),
        ),
        "enter" => (KeyCode::Enter, Key::Enter, PadButton::Confirm),
        "escape" => (KeyCode::Escape, Key::Escape, MENU_BUTTON.into()),
        "q" => (KeyCode::KeyQ, letter("q"), ui::PREVIOUS_TAB_BUTTON.into()),
        "e" => (KeyCode::KeyE, letter("e"), ui::NEXT_TAB_BUTTON.into()),
        "p" => (ui::SWITCH_PLAYER_KEY, letter("p"), ui::SWITCH_PLAYER_BUTTON),
        "x" => (ui::QUICK_MOVE_KEY, letter("x"), PadButton::QuickMove),
        "launch" => (ui::LAUNCH_KEY, letter("f"), PadButton::Launch),
        other => {
            warn!("KYPER_PRESS: no key {other:?}");
            return;
        }
    };
    let stays_held = name == "launch";
    if let InputDevice::Gamepad(gamepad) = roster.first_device() {
        let button = layouts.of_gamepad(gamepad).position(button);
        set_button(gamepad, button, 1.0);
        if !stays_held {
            *held_button = Some((gamepad, button));
        }
        return;
    }
    let states: &[ButtonState] = match stays_held {
        true => &[ButtonState::Pressed],
        false => &[ButtonState::Pressed, ButtonState::Released],
    };
    for &state in states {
        keyboard.write(KeyboardInput {
            key_code,
            logical_key: logical_key.clone(),
            state,
            text: None,
            repeat: false,
            window: *window,
        });
    }
}

/// `KYPER_BUY`, see the module docs.
fn buy_once_joined(
    session: Res<net::Session>,
    profiles: Query<&ServerProfile>,
    mut senders: Query<&mut MessageSender<ProfileRequest>>,
    mut done: Local<bool>,
) {
    let net::Session::Join { client } = *session else {
        return;
    };
    let (false, Ok(ServerProfile(own)), Ok(mut sender)) =
        (*done, profiles.get(client), senders.get_mut(client))
    else {
        return;
    };
    *done = true;
    let value = std::env::var("KYPER_BUY").unwrap_or_default();
    let mut loadout = own.profile.loadout.clone();
    for name in value.split(',').filter(|name| !name.is_empty()) {
        let Some(kind) = item_named(name) else {
            warn!("KYPER_BUY: no item {name:?}");
            continue;
        };
        info!("KYPER_BUY: {name}");
        sender.send::<LobbyChannel>(ProfileRequest::Buy(Thing::Item(kind)));
        loadout.carried.items.push(kind);
    }
    // The server takes requests in order: this one sees the items bought.
    sender.send::<LobbyChannel>(ProfileRequest::SetLoadout(Box::new(loadout)));
}

fn quickstart(
    mut commands: Commands,
    mut roster: ResMut<Roster>,
    mut settings: ResMut<MatchSettings>,
    mut next_state: ResMut<NextState<GameState>>,
    mut done: Local<bool>,
) {
    let Ok(value) = std::env::var("KYPER_QUICKSTART") else {
        return;
    };
    if std::mem::replace(&mut *done, true) {
        return;
    }
    if let Ok(secs) = value.parse::<u64>()
        && secs > 1
    {
        settings.duration = std::time::Duration::from_secs(secs);
    }
    let players = std::env::var("KYPER_QUICKSTART_PLAYERS");
    let two_players = players.is_ok_and(|players| players == "2");
    if let Some(tab) = Tab::ALL
        .into_iter()
        .find(|tab| tab.caption().eq_ignore_ascii_case(&value))
    {
        commands.insert_resource(tab);
        // The keyboard is always there; a gamepad that is not connected would leave.
        if two_players && roster.first_device() != InputDevice::KeyboardMouse {
            roster.add_second(InputDevice::KeyboardMouse);
        }
        return;
    }
    if two_players {
        commands.insert_resource(QuickstartAiPlayer);
    }
    let fitting = fitting_from_env();
    let items = items_from_env();
    let weapon = weapon_from_env();
    if fitting.is_some() || !items.is_empty() || weapon.is_some() {
        for index in 0..MAX_LOCAL_PLAYERS {
            let mut loadout = Loadout {
                fitting: fitting
                    .as_ref()
                    .map_or(LoadoutFitting::default(), LoadoutFitting::whole),
                ..default()
            };
            loadout.carried.items = items.clone();
            loadout.own_weapon = weapon;
            settings.loadouts.insert(player_name(index), loadout);
        }
    }
    for (index, color) in ship_colors_from_env().into_iter().enumerate() {
        settings.ship_colors.insert(player_name(index), color);
    }
    // A hosted server starts its match once everyone is ready.
    if !hosting_from_env() {
        next_state.set(GameState::Match);
    }
}

/// `KYPER_SHIP_COLOR`'s colours, by player.
fn ship_colors_from_env() -> Vec<ShipColor> {
    let value = std::env::var("KYPER_SHIP_COLOR").unwrap_or_default();
    let names = value.split(',').filter(|name| !name.is_empty());
    let named = |name: &str| {
        let color = ShipColor::ALL
            .into_iter()
            .find(|&color| livery::name(color).eq_ignore_ascii_case(name));
        if color.is_none() {
            warn!("KYPER_SHIP_COLOR: no colour {name:?}");
        }
        color
    };
    names.filter_map(named).collect()
}

/// The item named `name` in `KYPER_BUY` and `KYPER_ITEMS`.
fn item_named(name: &str) -> Option<ItemKind> {
    match name {
        "shield_charge" => Some(ItemKind::ShieldCharge),
        "repair_kit" => Some(ItemKind::RepairKit),
        "probe" => Some(ItemKind::BasicProbe),
        "drone_probe" => Some(ItemKind::DroneProbe),
        "prospector" => Some(ItemKind::Prospector),
        "collector_drone" => Some(ItemKind::CollectorDrone),
        "rocket" => Some(ItemKind::Rocket),
        "mine" => Some(ItemKind::Mine),
        "emp_rocket" => Some(ItemKind::EmpRocket),
        "emp_mine" => Some(ItemKind::EmpMine),
        "flare" => Some(ItemKind::Flare),
        "smoke" => Some(ItemKind::Smoke),
        "decoy" => Some(ItemKind::Decoy),
        "mining_rig" => Some(ItemKind::MiningRig),
        "canister_depot" => Some(ItemKind::CanisterDepot),
        "synthesizer" => Some(ItemKind::Synthesizer),
        "compressing_rig" => Some(ItemKind::CompressingRig),
        "sentry_kit" => Some(ItemKind::SentryKit),
        "warp_beacon" => Some(ItemKind::WarpBeacon),
        _ => None,
    }
}

/// `KYPER_ITEMS=probe,probe,drone_probe`: what a quickstart's local ships carry in.
fn items_from_env() -> Vec<ItemKind> {
    let value = std::env::var("KYPER_ITEMS").unwrap_or_default();
    value
        .split(',')
        .filter(|name| !name.is_empty())
        .filter_map(|name| {
            item_named(name).or_else(|| {
                warn!(
                    "KYPER_ITEMS: no item {name:?} (shield_charge, repair_kit, probe, drone_probe)"
                );
                None
            })
        })
        .collect()
}

/// `KYPER_WEAPON`, see the module docs.
fn weapon_from_env() -> Option<WeaponKind> {
    match std::env::var("KYPER_WEAPON").ok()?.as_str() {
        "mining_laser" => Some(WeaponKind::MiningLaser),
        "cannon" => Some(WeaponKind::Cannon),
        "charge_cannon" => Some(WeaponKind::ChargeCannon),
        "grenade_launcher" => Some(WeaponKind::GrenadeLauncher),
        "ion_cannon" => Some(WeaponKind::IonCannon),
        other => {
            warn!(
                "KYPER_WEAPON: no weapon {other:?} (mining_laser, cannon, charge_cannon, \
                 grenade_launcher, ion_cannon)"
            );
            None
        }
    }
}

/// `KYPER_SHIP`'s stock fitting (or the medium one) with `KYPER_BOW`'s bow,
/// `KYPER_CORE`'s core, `KYPER_STERN`'s stern engine, `KYPER_JETS`' jets and `KYPER_SIDE_ENGINES`'
/// engines on the first frame, if any is set.
fn fitting_from_env() -> Option<Fitting> {
    let ship = std::env::var("KYPER_SHIP").ok();
    let bow = std::env::var("KYPER_BOW").ok();
    let core = std::env::var("KYPER_CORE").ok();
    let stern = std::env::var("KYPER_STERN").ok();
    let jets = std::env::var("KYPER_JETS").ok();
    let side_engines = std::env::var("KYPER_SIDE_ENGINES").ok();
    if [&ship, &bow, &core, &stern, &jets, &side_engines]
        .iter()
        .all(|value| value.is_none())
    {
        return None;
    }
    let stock = match ship.as_deref() {
        None | Some("medium") => StockFitting::Medium,
        Some("light") => StockFitting::Light,
        Some("heavy") => StockFitting::Heavy,
        Some(other) => {
            warn!("KYPER_SHIP: no stock fitting named {other:?} (light, medium, heavy)");
            StockFitting::Medium
        }
    };
    let bow = match bow.as_deref() {
        None | Some("basic") => Bow::Basic,
        Some("ram") => Bow::Ram,
        Some("scanner") => Bow::Scanner,
        Some("salvage") => Bow::Salvage,
        Some(other) => {
            warn!("KYPER_BOW: no bow named {other:?} (basic, ram, scanner, salvage)");
            Bow::Basic
        }
    };
    let core = match core.as_deref() {
        None | Some("basic") => Core::Basic,
        Some("large") => Core::Large,
        Some("fusion") => Core::Fusion,
        Some(other) => {
            warn!("KYPER_CORE: no core named {other:?} (basic, large, fusion)");
            Core::Basic
        }
    };
    let mut stock_spine = stock.fitting().spine().clone();
    let engine_named = |variable: &str, name: &str| match name {
        "small" => Some(Engine::Small),
        "large" => Some(Engine::Large),
        "double" => Some(Engine::Double),
        "vectored" => Some(Engine::Vectored),
        other => {
            warn!("{variable}: no engine named {other:?} (small, large, double, vectored)");
            None
        }
    };
    let stern_engine = stern
        .and_then(|name| engine_named("KYPER_STERN", &name))
        .or(stock_spine.stern.engine);
    if let Some(engine) = side_engines.and_then(|name| engine_named("KYPER_SIDE_ENGINES", &name)) {
        let segments = stock_spine.fore.iter_mut().chain(&mut stock_spine.aft);
        let mut frames = segments.filter(|segment| matches!(segment, Segment::Frame { .. }));
        match frames.next() {
            Some(frame) => *frame = Segment::frame(Some(engine)),
            None => warn!("KYPER_SIDE_ENGINES: the ship has no frame (KYPER_SHIP=heavy has)"),
        }
    }
    let jets = match jets.as_deref() {
        None | Some("basic") => Jets::Basic,
        Some("strong") => Jets::Strong,
        Some("vectored") => Jets::Vectored,
        Some(other) => {
            warn!("KYPER_JETS: no jets named {other:?} (basic, strong, vectored)");
            Jets::Basic
        }
    };
    let spine = Spine {
        bow,
        bow_jets: jets,
        core,
        stern: Stern {
            engine: stern_engine,
            jets,
        },
        ..stock_spine
    };
    Fitting::new(spine)
        .inspect_err(|error| warn!("KYPER_SHIP and co.: not a fitting that flies: {error}"))
        .ok()
}

/// Joins the second quickstart player only now: the base station drops gamepads that aren't
/// connected.
fn join_quickstart_ai_player(mut roster: ResMut<Roster>) {
    roster.add_second(QUICKSTART_AI_DEVICE);
}

/// Swaps the quickstart's deviceless player's controller for an AI pilot.
fn hand_quickstart_player_to_ai(
    mut commands: Commands,
    controllers: Query<(Entity, &InputDevice, &ControlledShip)>,
) {
    // Once: back at the base station, the deviceless player is gone.
    commands.remove_resource::<QuickstartAiPlayer>();
    for (controller, device, ship) in &controllers {
        if *device == QUICKSTART_AI_DEVICE {
            commands.entity(controller).despawn();
            commands.entity(ship.0).insert(AiPilot::default());
        }
    }
}

/// How often a screenshot run renders: 60 times a second, or as fast as it can with
/// `KYPER_RENDER_STATS`, so the frame time shows what the frame costs.
pub fn screenshot_frame_interval() -> std::time::Duration {
    if std::env::var_os("KYPER_RENDER_STATS").is_some() {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_secs_f64(1.0 / 60.0)
    }
}

/// Where the biggest rocks, the derelicts, the mines and the rocks with substances lie, for `KYPER_SHIP_AT` (see the module docs).
fn log_big_rocks(
    mut logged: Local<bool>,
    rocks: Query<(&AsteroidShape, &Position)>,
    deposits: Query<(&SubstanceDeposit, &AsteroidShape, &Position)>,
    veins: Query<(&HiddenVein, &Position)>,
    pockets: Query<(&GasPocket, &Position)>,
    derelicts: Query<(&Derelict, &Position)>,
    mines: Query<&Position, With<Mine>>,
) {
    if *logged || rocks.is_empty() {
        return;
    }
    *logged = true;
    let mut rocks: Vec<_> = rocks.iter().collect();
    rocks.sort_by(|(a, _), (b, _)| b.area().total_cmp(&a.area()));
    for (shape, position) in rocks.iter().take(6) {
        info!(
            "rock at {} ({:.0} m², {:.1} m tall, {:?})",
            position.0,
            shape.area(),
            shape.height,
            shape.source
        );
    }
    for (derelict, position) in &derelicts {
        info!("{:?} at {}", derelict.kind, position.0);
    }
    for position in &mines {
        info!("mine at {}", position.0);
    }
    for (deposit, shape, position) in &deposits {
        info!(
            "{:?} substances in the rock at {} ({:.0} m², {:.2} units/s)",
            deposit.kind,
            position.0,
            shape.area(),
            deposit.richness
        );
    }
    for (vein, position) in &veins {
        info!(
            "hidden {:?} vein in the rock at {}",
            vein.0.kind, position.0
        );
    }
    for (pocket, position) in &pockets {
        info!(
            "{} units of gas in the rock at {}",
            pocket.units, position.0
        );
    }
}

/// The first of `KYPER_ITEMS` is the one the item button uses.
fn ready_first_item(mut ready_items: Query<&mut ReadyItem, Added<ReadyItem>>) {
    for mut ready in &mut ready_items {
        ready.0 = items_from_env().first().copied();
    }
}

/// `KYPER_LOOT`, see the module docs.
fn fill_hatches(mut loot: Query<&mut DerelictLoot, Added<DerelictLoot>>) {
    let mut materials = Materials::NONE;
    let wanted = match std::env::var("KYPER_LOOT").unwrap_or_default().as_str() {
        "relic" => Loot::Valuable(Valuable::Relic),
        "rare" => Loot::Valuable(Valuable::DataCore(Rarity::Rare)),
        "exotic" => Loot::Valuable(Valuable::DataCore(Rarity::Exotic)),
        "legendary" => Loot::Valuable(Valuable::DataCore(Rarity::Legendary)),
        "materials" => {
            materials.add(Materials::of(MaterialKind::Scrap, 3));
            materials.add(Materials::of(MaterialKind::Electronics, 2));
            Loot::Item(ItemKind::RepairKit)
        }
        other => {
            warn_once!("KYPER_LOOT: {other:?} is not relic, rare, exotic, legendary or materials");
            return;
        }
    };
    for mut loot in &mut loot {
        loot.0.fill(Stowage {
            loot: wanted,
            materials,
        });
    }
}

/// `KYPER_NOTICES`, see the module docs: the longest notices, posted again before the
/// last ones go.
fn post_longest_notices(
    time: Res<Time>,
    mut last_posted_secs: Local<Option<f32>>,
    views: Query<&PlayerView>,
    mut notices: MessageWriter<HudNotice>,
) {
    let now = time.elapsed_secs();
    if last_posted_secs.is_some_and(|last| now - last < 3.0) {
        return;
    }
    *last_posted_secs = Some(now);
    for view in &views {
        for text in [
            "PROBE FOUND 12 SHIPS / NEAREST 1234 M",
            "CANISTER NOT READY YET",
            crate::mining::NOTHING_TO_DRILL,
        ] {
            notices.write(HudNotice {
                ship: view.ship,
                text: text.to_string(),
                color: colors::REFUSAL,
            });
        }
    }
}

/// `KYPER_NOTICES`, see the module docs: the longest prompts, both at once (in a match,
/// one at a time).
fn show_longest_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    slots: Query<Entity, With<HudPrompts>>,
) {
    for slot in &slots {
        for text in [
            prompt![ButtonCap::Trigger("LT"), " TO SALVAGE"],
            prompt![
                "CANISTER 00/20 / ",
                ButtonCap::System(SystemCap::View),
                " TO EMPTY / TOW IT TO A TRANSPORT"
            ],
        ] {
            commands.spawn((
                text,
                font.text("", ui::TEXT_SIZE, colors::HUD_HIGHLIGHT),
                ChildOf(slot),
            ));
        }
    }
}

/// `KYPER_SHIP_AT`, see the module docs.
fn move_ships_once(
    mut moved: Local<bool>,
    local_ships: Res<LocalShips>,
    mut ships: Query<(&mut Position, &mut Transform), With<Ship>>,
) {
    if *moved || local_ships.0.is_empty() {
        return;
    }
    *moved = true;
    let value = std::env::var("KYPER_SHIP_AT").unwrap_or_default();
    let spot = value
        .split_once(',')
        .and_then(|(x, y)| Some(Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?)));
    let Some(spot) = spot else {
        warn!("KYPER_SHIP_AT: {value:?} is no position, give x,y");
        return;
    };
    for (index, ship) in local_ships.0.iter().enumerate() {
        if let Ok((mut position, mut transform)) = ships.get_mut(*ship) {
            let offset = Vec2::X * 6.0 * index as f32;
            position.0 = spot + offset;
            transform.translation = (spot + offset).extend(transform.translation.z);
        }
    }
    info!("KYPER_SHIP_AT: local ships moved to {spot}");
}

/// `KYPER_GUARD_PROBE_AT`, see the module docs.
fn drop_guard_probe_once(
    mut commands: Commands,
    mut dropped: Local<bool>,
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
) {
    if *dropped {
        return;
    }
    *dropped = true;
    let value = std::env::var("KYPER_GUARD_PROBE_AT").unwrap_or_default();
    let spot = value
        .split_once(',')
        .and_then(|(x, y)| Some(Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?)));
    let Some(spot) = spot else {
        warn!("KYPER_GUARD_PROBE_AT: {value:?} is no position, give x,y");
        return;
    };
    spawn_guard_probe(&mut commands, &config, spot, tick.0);
    info!("KYPER_GUARD_PROBE_AT: a GuardProbe dropped at {spot}");
}

/// `KYPER_GUARD_SCOUT`, see the module docs.
fn spawn_scout_once(
    mut commands: Commands,
    mut spawned: Local<bool>,
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<GuardConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<&Position, With<Ship>>,
) {
    let (Some(running), Some(&ship)) = (running, local_ships.0.first()) else {
        return;
    };
    if *spawned {
        return;
    }
    let value = std::env::var("KYPER_GUARD_SCOUT").unwrap_or_default();
    let numbers: Vec<f32> = value
        .split(',')
        .filter_map(|number| number.trim().parse().ok())
        .collect();
    let (offset, secs) = match numbers[..] {
        [dx, dy] => (Vec2::new(dx, dy), 0.0),
        [dx, dy, secs] => (Vec2::new(dx, dy), secs),
        _ => {
            warn!("KYPER_GUARD_SCOUT: {value:?} is no dx,dy[,secs]");
            *spawned = true;
            return;
        }
    };
    let into = tick.0.saturating_sub(running.start_tick) as f64 / kyper_sim::TICK_HZ;
    let Ok(ship_position) = ships.get(ship) else {
        return;
    };
    if into < secs as f64 {
        return;
    }
    *spawned = true;
    let at = ship_position.0 + offset;
    let towards = Dir2::new(-offset).unwrap_or(Dir2::Y);
    commands.spawn(guard_scout_bundle(&config, at, towards, at));
    info!("KYPER_GUARD_SCOUT: a scout at {at}");
}

/// `KYPER_GUARD_SQUAD_AT`, see the module docs.
fn warp_in_squad_once(
    mut commands: Commands,
    mut spawned: Local<bool>,
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<GuardConfig>,
    ship_config: Res<ShipConfig>,
    arena: Res<kyper_sim::arena::ArenaConfig>,
    mut rng: ResMut<SimRng>,
) {
    let Some(running) = running.filter(|_| !*spawned) else {
        return;
    };
    let value = std::env::var("KYPER_GUARD_SQUAD_AT").unwrap_or_default();
    let numbers: Vec<f32> = value
        .split(',')
        .filter_map(|number| number.trim().parse().ok())
        .collect();
    let (place, secs) = match numbers[..] {
        [x, y] => (Vec2::new(x, y), 0.0),
        [x, y, secs] => (Vec2::new(x, y), secs),
        _ => {
            warn!("KYPER_GUARD_SQUAD_AT: {value:?} is no x,y[,secs]");
            *spawned = true;
            return;
        }
    };
    let into = tick.0.saturating_sub(running.start_tick) as f64 / kyper_sim::TICK_HZ;
    if into < secs as f64 {
        return;
    }
    *spawned = true;
    let stage = running
        .guard_alert(&config, tick.0)
        .and_then(|alert| alert.stage(&config))
        .unwrap_or(&config.patrol);
    let inward = -arena.nearest_edge(place).outward;
    let slots =
        [0.0, -1.0, 1.0].map(|side| place + inward.perp() * side * config.formation_spacing);
    spawn_squad_at(
        &mut commands,
        &mut rng,
        &config,
        stage,
        &ship_config,
        &slots,
        inward,
        tick.0,
        1,
    );
    info!("KYPER_GUARD_SQUAD_AT: a squad warped in at {place}");
}

/// `KYPER_PART_DAMAGE`, see the module docs.
fn hold_part_damage(mut ships: Query<&mut PartConditions, With<Ship>>) {
    let value = std::env::var("KYPER_PART_DAMAGE").unwrap_or_default();
    let shares: Vec<f32> = value
        .split(',')
        .filter_map(|share| share.trim().parse().ok())
        .collect();
    for mut conditions in &mut ships {
        conditions.set_shares(&shares);
    }
}

/// `KYPER_SHIELD`, see the module docs.
fn hold_shields(
    tick: Res<SimTick>,
    mut shields: Query<(&mut Shield, Has<LocalShip>)>,
    mut local_ones_set: Local<bool>,
) {
    const SETTLED_TICK: u64 = 32;
    let share = std::env::var("KYPER_SHIELD")
        .ok()
        .and_then(|share| share.parse::<f32>().ok());
    let Some(share) = share.filter(|_| tick.0 >= SETTLED_TICK) else {
        return;
    };
    for (mut shield, is_local) in &mut shields {
        if !(is_local && *local_ones_set) {
            shield.charge = shield.max * share.clamp(0.0, 1.0);
        }
    }
    *local_ones_set = true;
}

/// `KYPER_TRANSPORT_AT`, see the module docs.
fn spawn_own_transport(
    mut commands: Commands,
    mut spawned: Local<bool>,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    arena: Res<kyper_sim::arena::ArenaConfig>,
    local_ships: Res<LocalShips>,
) {
    let Some(&caller) = local_ships.0.first().filter(|_| !*spawned) else {
        return;
    };
    *spawned = true;
    let value = std::env::var("KYPER_TRANSPORT_AT").unwrap_or_default();
    let mut numbers = value.split(',').map(|number| number.trim().parse::<f32>());
    let (Some(Ok(x)), Some(Ok(y))) = (numbers.next(), numbers.next()) else {
        warn!("KYPER_TRANSPORT_AT: {value:?} is no x,y");
        return;
    };
    let place = Vec2::new(x, y);
    let (facing, state) = match numbers.next() {
        Some(Ok(warp_secs)) => {
            let edge = arena.nearest_edge(place);
            let lane = Lane {
                start: place + *edge.outward * arena.distance_to_exit(place, edge.outward),
                end: place - *edge.outward * config.half_size.y,
            };
            let warp_tick = tick.0 + (warp_secs * kyper_sim::TICK_HZ as f32) as u64;
            (
                lane.direction(),
                TransportState::WarpingIn { lane, warp_tick },
            )
        }
        Some(Err(_)) | None => (
            Vec2::Y,
            TransportState::Waiting {
                departs_tick: u64::MAX,
            },
        ),
    };
    let load = std::env::var("KYPER_TRANSPORT_LOAD")
        .ok()
        .and_then(|units| units.parse().ok())
        .unwrap_or(0);
    let container_capacity = config.container_capacity;
    commands
        .spawn(transport_bundle(&config, caller, place, facing, state))
        .entry::<Transport>()
        .and_modify(move |mut transport| {
            transport.stow(
                Substances::of(SubstanceKind::Brack, load),
                container_capacity,
            );
        });
}

/// `KYPER_TRANSPORT_DOWN`, see the module docs.
fn shoot_down_transports_once(
    mut is_done: Local<bool>,
    tick: Res<SimTick>,
    running: Res<RunningMatch>,
    mut transports: Query<(Entity, &Position, &mut Shield), With<Transport>>,
    mut damage: MessageWriter<kyper_sim::health::Damage>,
) {
    let value = std::env::var("KYPER_TRANSPORT_DOWN").unwrap_or_default();
    let Ok(secs) = value.trim().parse::<f32>() else {
        warn!("KYPER_TRANSPORT_DOWN: {value:?} is no number of seconds");
        return;
    };
    let match_ticks = tick.0.saturating_sub(running.start_tick);
    if *is_done || (match_ticks as f32) < secs * kyper_sim::TICK_HZ as f32 {
        return;
    }
    *is_done = true;
    for (transport, position, mut shield) in &mut transports {
        shield.charge = 0.0;
        damage.write(kyper_sim::health::Damage {
            target: transport,
            amount: 1e6,
            point: position.0,
            direction: Vec2::X,
            area: HitArea::Point,
            kind: kyper_sim::health::DamageKind::Force,
            source: None,
        });
    }
}

/// How far [`show_ship_ends`] got.
#[derive(Default)]
enum ShipEndsShown {
    #[default]
    Nothing,
    Ships([(Entity, ShipEnd); 3]),
    Ends,
}

/// `KYPER_SHIP_ENDS`, see the module docs.
fn show_ship_ends(
    mut commands: Commands,
    mut shown: Local<ShipEndsShown>,
    tick: Res<SimTick>,
    config: Res<ShipConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<&Position, With<Ship>>,
    mut doomed_ships: Query<(&mut Health, &mut Shield, &mut Hold)>,
    mut damage: MessageWriter<kyper_sim::health::Damage>,
) {
    const SPACING: f32 = 8.0;
    let value = std::env::var("KYPER_SHIP_ENDS").unwrap_or_default();
    let numbers: Vec<f32> = value
        .split(',')
        .filter_map(|number| number.trim().parse().ok())
        .collect();
    let [x, y, secs] = numbers[..] else {
        warn!("KYPER_SHIP_ENDS: {value:?} is no dx,dy,secs");
        return;
    };
    match &*shown {
        ShipEndsShown::Nothing => {
            let first = local_ships.0.first();
            let Some(local) = first.and_then(|&ship| ships.get(ship).ok()) else {
                return;
            };
            let mut index = 0.0;
            let spawned = [
                (ShipEnd::Derelict, false),
                (ShipEnd::Explosion, false),
                (ShipEnd::Derelict, true),
            ]
            .map(|(end, is_guard)| {
                let at = local.0 + Vec2::new(x + index * SPACING, y);
                index += 1.0;
                let ship = spawn_ship(&mut commands, &config, at);
                commands
                    .entity(ship)
                    .insert(avian2d::prelude::LinearVelocity(Vec2::X * 1.5));
                if is_guard {
                    commands.entity(ship).insert(GuardShip {
                        role: GuardRole::Formation,
                        firepower: 1.0,
                    });
                }
                (ship, end)
            });
            *shown = ShipEndsShown::Ships(spawned);
        }
        ShipEndsShown::Ships(doomed) if tick.0 as f32 >= secs * kyper_sim::TICK_HZ as f32 => {
            for &(ship, end) in doomed {
                let (Ok(position), Ok((mut health, mut shield, mut hold))) =
                    (ships.get(ship), doomed_ships.get_mut(ship))
                else {
                    continue;
                };
                shield.charge = 0.0;
                health.current = 1.0;
                hold.set_substances(Substances::of(SubstanceKind::Brack, 40));
                damage.write(kyper_sim::health::Damage {
                    target: ship,
                    amount: match end {
                        ShipEnd::Derelict => 10.0,
                        ShipEnd::Explosion => 100.0,
                    },
                    point: position.0,
                    direction: Vec2::X,
                    area: HitArea::Point,
                    kind: kyper_sim::health::DamageKind::Force,
                    source: None,
                });
            }
            *shown = ShipEndsShown::Ends;
        }
        ShipEndsShown::Ships(_) | ShipEndsShown::Ends => {}
    }
}

/// `KYPER_BREAKUPS`, see the module docs.
fn line_up_breakups(
    mut commands: Commands,
    mut last_step: Local<u64>,
    tick: Res<SimTick>,
    local_ships: Res<LocalShips>,
    ships: Query<&Position, With<Ship>>,
) {
    const STEP_TICKS: u64 = 10;
    const PER_ROW: u64 = 12;
    const SPACING: Vec2 = Vec2::new(4.0, 6.0);
    let step = tick.0 / STEP_TICKS;
    let Some(ship) = local_ships.0.first().and_then(|&ship| ships.get(ship).ok()) else {
        return;
    };
    if std::mem::replace(&mut *last_step, step) == step {
        return;
    }
    let slot = (step % PER_ROW) as f32 - (PER_ROW - 1) as f32 / 2.0;
    let value = std::env::var("KYPER_BREAKUPS").unwrap_or_default();
    for (row, name) in value.split(',').enumerate() {
        let (of, radius) = match name.trim() {
            "grappler" => (Breakable::Grappler, 0.45),
            "scavenger" => (Breakable::Scavenger, 0.5),
            "nest" => (Breakable::Nest, 1.6),
            "canister" => (Breakable::Canister, 0.63),
            "mining_rig" => (Breakable::Rig(RigKind::Mining), 0.8),
            "collector" => (Breakable::Collector, 0.5),
            "canister_depot" => (Breakable::CanisterDepot, 1.3),
            "synthesizer" => (Breakable::Synthesizer, 3.0),
            "sentry" => (Breakable::Sentry, 0.6),
            "probe" => (Breakable::Probe, 0.25),
            "decoy" => (Breakable::Decoy, 0.3),
            "guard_probe" => (Breakable::GuardProbe, 0.55),
            "guard_scout" => (Breakable::GuardScout, 0.5),
            "transport" => (Breakable::Transport, 3.5),
            _ => continue,
        };
        let until_tick = tick.0 + BREAKUP_TICKS;
        commands.spawn((
            Breakup {
                of,
                velocity: Vec2::ZERO,
                radius,
                until_tick,
            },
            Exposure { until_tick },
            Position(ship.0 + SPACING * Vec2::new(slot, row as f32 + 1.0)),
        ));
    }
}

/// `KYPER_SENTRY`, see the module docs.
fn set_sentry_once(
    mut commands: Commands,
    mut set: Local<bool>,
    config: Res<SentryConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<(Entity, &Position, &Name), With<Ship>>,
    rocks: Query<(Entity, &CrossSection, &Position, &Rotation), With<SubstanceDeposit>>,
    mut damage: MessageWriter<kyper_sim::health::Damage>,
) {
    let own = local_ships.0.first().and_then(|&ship| ships.get(ship).ok());
    let Some((ship, position, own_name)) = own.filter(|_| !*set) else {
        return;
    };
    let rival_name = ships
        .iter()
        .map(|(_, _, name)| name)
        .find(|name| *name != own_name);
    let value = std::env::var("KYPER_SENTRY").unwrap_or_default();
    let (owner, is_hostile) = match value.as_str() {
        "peaceful" => (rival_name, false),
        "hostile" => (rival_name, true),
        _ => (Some(own_name), false),
    };
    // The rocks and the AI ships may come a frame after the ship.
    let (Some(owner), Some((spot, pose))) = (owner, nearest_machine_spot(position.0, rocks.iter()))
    else {
        return;
    };
    *set = true;
    let sentry = spawn_ship_sentry(&mut commands, &config, owner.clone(), spot, pose);
    if is_hostile {
        damage.write(kyper_sim::health::Damage {
            target: sentry,
            amount: 1.0,
            point: spot.surface,
            direction: Vec2::X,
            area: HitArea::Point,
            kind: kyper_sim::health::DamageKind::Force,
            source: Some(ship),
        });
    }
    info!("KYPER_SENTRY: sentry of {owner} set at {}", spot.surface);
}

/// `KYPER_RIG`, see the module docs.
fn set_rig_once(
    mut commands: Commands,
    mut set: Local<bool>,
    config: Res<RigConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<(&Position, &Name), With<Ship>>,
    rocks: Query<(
        Entity,
        &CrossSection,
        &Position,
        &Rotation,
        &SubstanceDeposit,
    )>,
) {
    let kind = match std::env::var("KYPER_RIG").as_deref() {
        Ok("compressing") => RigKind::Compressing,
        Ok(_) | Err(_) => RigKind::Mining,
    };
    let Some((ship, name)) = local_ships.0.first().and_then(|&ship| ships.get(ship).ok()) else {
        return;
    };
    if *set {
        return;
    }
    let drillable = rocks
        .iter()
        .filter(|(.., deposit)| kind.drills(deposit.kind))
        .map(|(rock, section, position, rotation, _)| (rock, section, position, rotation));
    // The rocks may come a frame after the ships.
    let Some((spot, pose)) = nearest_machine_spot(ship.0, drillable) else {
        return;
    };
    *set = true;
    spawn_rig(&mut commands, &config, kind, name.clone(), spot, pose);
    info!("KYPER_RIG: rig set at {}", spot.surface);
}

/// The spot nearest to `at` on any of `rocks`, and that rock's pose.
fn nearest_machine_spot<'a>(
    at: Vec2,
    rocks: impl Iterator<Item = (Entity, &'a CrossSection, &'a Position, &'a Rotation)>,
) -> Option<(MachineSpot, Isometry2d)> {
    rocks
        .filter_map(|(rock, section, position, rotation)| {
            let pose = Isometry2d::new(position.0, Rot2::from(*rotation));
            let (surface, normal) = section.nearest_surface(pose.inverse() * at)?;
            let spot = MachineSpot {
                rock,
                surface: pose * surface,
                normal: pose.rotation * normal,
            };
            Some((spot, pose))
        })
        .min_by(|(a, _), (b, _)| {
            let distance = |spot: &MachineSpot| spot.surface.distance(at);
            distance(a).total_cmp(&distance(b))
        })
}

/// `KYPER_DEPOT`, see the module docs.
#[expect(clippy::too_many_arguments)]
fn set_depot_once(
    mut commands: Commands,
    mut set: Local<bool>,
    config: Res<DepotConfig>,
    tug_config: Res<TugConfig>,
    canister_config: Res<CanisterConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<(&Position, &Name), With<Ship>>,
    rocks: Query<(Entity, &CrossSection, &Position, &Rotation)>,
) {
    let Some((ship, name)) = local_ships.0.first().and_then(|&ship| ships.get(ship).ok()) else {
        return;
    };
    if *set {
        return;
    }
    // The rocks may come a frame after the ships.
    let Some((spot, pose)) = nearest_machine_spot(ship.0, rocks.iter()) else {
        return;
    };
    *set = true;
    spawn_depot(
        &mut commands,
        &config,
        &tug_config,
        name.clone(),
        spot,
        pose,
    );
    let count: u32 = std::env::var("KYPER_DEPOT")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(0);
    for index in 0..count {
        // Fanned out off the depot's tip.
        let angle = (index as f32 + 0.5) / count as f32 * 2.0 - 1.0;
        let away = Rot2::radians(angle) * spot.normal;
        let canister = Canister {
            substances: Substances::of(SubstanceKind::Brack, canister_config.capacity),
            custody: Custody::PushedOut {
                owner: name.clone(),
            },
        };
        commands.spawn(canister_bundle(
            &canister_config,
            canister,
            spot.surface + away * (14.0 + 3.0 * index as f32),
            Rot2::radians(angle * 2.0),
        ));
    }
    info!("KYPER_DEPOT: depot set at {}", spot.surface);
}

/// `KYPER_SYNTHESIZER`, see the module docs.
fn set_synthesizer_once(
    mut commands: Commands,
    mut set: Local<bool>,
    config: Res<SynthesizerConfig>,
    tug_config: Res<TugConfig>,
    canister_config: Res<CanisterConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<(&Position, &Name), With<Ship>>,
) {
    let Some((ship, name)) = local_ships.0.first().and_then(|&ship| ships.get(ship).ok()) else {
        return;
    };
    if std::mem::replace(&mut *set, true) {
        return;
    }
    let value = std::env::var("KYPER_SYNTHESIZER").unwrap_or_default();
    let numbers: Vec<f32> = value
        .split(',')
        .filter_map(|number| number.trim().parse().ok())
        .collect();
    let [right, up, count] = numbers[..] else {
        warn!("KYPER_SYNTHESIZER takes <dx>,<dy>,<canisters>");
        return;
    };
    let at = ship.0 + Vec2::new(right, up);
    let site = MachineSite::InSpace(Isometry2d::from_translation(at));
    spawn_synthesizer(&mut commands, &config, &tug_config, name.clone(), site);
    for index in 0..count as u32 {
        let kind = if index % 3 == 2 {
            SubstanceKind::Halcene
        } else {
            SubstanceKind::Brack
        };
        let away = Rot2::radians(index as f32 * TAU / count) * Vec2::Y;
        commands.spawn(canister_bundle(
            &canister_config,
            Canister {
                substances: Substances::of(kind, canister_config.capacity),
                custody: Custody::PushedOut {
                    owner: name.clone(),
                },
            },
            at + away * 14.0,
            Rot2::IDENTITY,
        ));
    }
}

/// Applies `KYPER_SEED` and `KYPER_NO_AI` (see the module docs).
fn fix_match_settings(mut settings: ResMut<MatchSettings>) {
    if let Ok(seed) = std::env::var("KYPER_SEED") {
        match seed.parse() {
            Ok(seed) => settings.seed = Some(seed),
            Err(error) => warn!("KYPER_SEED: {seed:?} is no seed ({error})"),
        }
    }
    if std::env::var_os("KYPER_NO_AI").is_some() {
        settings.ai_count = 0;
    }
}

/// `KYPER_AIM`, see the module docs.
fn aim_from_env() -> Option<Vec2> {
    let value = std::env::var("KYPER_AIM").ok()?;
    let direction = value.split_once(',').and_then(|(x, y)| {
        Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?).try_normalize()
    });
    if direction.is_none() {
        warn!("KYPER_AIM: {value:?} is no direction, give x,y");
    }
    direction
}

/// `KYPER_REMAP`, see the module docs.
fn remap_from_env(mut controls: ResMut<SavedControls>) {
    let Ok(changes) = std::env::var("KYPER_REMAP") else {
        return;
    };
    controls.keep_nothing();
    for change in changes.split(',') {
        let parsed = change
            .split_once(':')
            .and_then(|(action, input)| Some((bindings::parse(action)?, bindings::parse(input)?)));
        let Some((action, input)) = parsed else {
            warn!("KYPER_REMAP: {change:?} isn't <action>:<input>");
            continue;
        };
        let sets: &[BindingSet] = match input {
            BoundInput::Key(_) | BoundInput::Mouse(_) => &[BindingSet::KeyboardMouse],
            BoundInput::Pad(_) => &[
                BindingSet::Gamepad(ButtonLayout::Xbox),
                BindingSet::Gamepad(ButtonLayout::Nintendo),
                BindingSet::Gamepad(ButtonLayout::PlayStation),
            ],
        };
        for &set in sets {
            match controls.assign(set, action, input) {
                Ok(swapped) => info!("KYPER_REMAP: {change} on {set:?}, along with {swapped:?}"),
                Err(error) => warn!("KYPER_REMAP: {change} on {set:?}: {error:?}"),
            }
        }
    }
}

/// Hands the local ships to `KYPER_HOLD`, or to no input in screenshot runs (see the module
/// docs).
fn hold_buttons(
    mut commands: Commands,
    time: Res<Time>,
    controllers: Query<Entity, With<PlayerController>>,
) {
    let presses = match std::env::var("KYPER_HOLD") {
        Ok(names) => names
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .filter_map(|name| {
                name.parse::<HeldPress>()
                    .inspect_err(|error| warn!("KYPER_HOLD: {error}"))
                    .ok()
            })
            .collect(),
        Err(_) if std::env::var_os("KYPER_SCREENSHOT").is_some() => Vec::new(),
        Err(_) => return,
    };
    let aim = aim_from_env();
    for controller in &controllers {
        commands.entity(controller).insert(HeldInput {
            presses: presses.clone(),
            aim,
            since_secs: time.elapsed_secs(),
        });
    }
}

/// Items, weapons, modules, valuables and materials come from salvage; F6 drops them right away
/// for testing (and a canister, `KYPER_DROP` once as the match starts).
fn drop_items(
    keys: Res<ButtonInput<KeyCode>>,
    config: Res<PickupConfig>,
    canister_config: Res<CanisterConfig>,
    local_ships: Res<LocalShips>,
    ships: Query<&Position, Without<ShipInactive>>,
    mut commands: Commands,
    mut dropped_by_env: Local<bool>,
) {
    let Some(Ok(ship)) = local_ships.0.first().map(|&ship| ships.get(ship)) else {
        return;
    };
    let by_env = !*dropped_by_env && std::env::var_os("KYPER_DROP").is_some();
    if !keys.just_pressed(KeyCode::F6) && !by_env {
        return;
    }
    *dropped_by_env = true;
    let drops = [
        (Pickup::Item(ItemKind::ShieldCharge), Vec2::new(-1.5, 3.0)),
        (Pickup::Item(ItemKind::RepairKit), Vec2::new(1.5, 3.0)),
        (
            Pickup::Weapon(WeaponKind::ChargeCannon),
            Vec2::new(-1.5, 4.5),
        ),
        (
            Pickup::Weapon(WeaponKind::GrenadeLauncher),
            Vec2::new(1.5, 4.5),
        ),
        (Pickup::Weapon(WeaponKind::Cannon), Vec2::new(0.0, 6.0)),
        (Pickup::Weapon(WeaponKind::IonCannon), Vec2::new(3.0, 4.5)),
        (Pickup::Item(ItemKind::BasicProbe), Vec2::new(-1.5, 7.5)),
        (Pickup::Item(ItemKind::DroneProbe), Vec2::new(1.5, 7.5)),
        (Pickup::Item(ItemKind::CollectorDrone), Vec2::new(0.0, 7.5)),
        (Pickup::Item(ItemKind::Rocket), Vec2::new(0.0, 9.0)),
        (Pickup::Item(ItemKind::Mine), Vec2::new(-2.25, 10.5)),
        (Pickup::Item(ItemKind::EmpRocket), Vec2::new(-1.5, 9.0)),
        (Pickup::Item(ItemKind::EmpMine), Vec2::new(1.5, 9.0)),
        (Pickup::Item(ItemKind::Flare), Vec2::new(-0.75, 10.5)),
        (Pickup::Item(ItemKind::Smoke), Vec2::new(0.75, 10.5)),
        (Pickup::Item(ItemKind::Decoy), Vec2::new(2.25, 10.5)),
        (Pickup::Item(ItemKind::WarpBeacon), Vec2::new(0.0, 12.0)),
        (Pickup::Item(ItemKind::MiningRig), Vec2::new(-1.5, 12.0)),
        (Pickup::Item(ItemKind::CompressingRig), Vec2::new(1.5, 12.0)),
    ];
    // A row of one module of each kind.
    let modules = Module::ALL.into_iter().enumerate().map(|(index, module)| {
        let x = (index as f32 - (Module::ALL.len() - 1) as f32 / 2.0) * 1.2;
        (Pickup::Module(module), Vec2::new(x, 7.5))
    });
    let valuables = Valuable::ALL.into_iter().enumerate().map(|(index, kind)| {
        let x = (index as f32 - (Valuable::ALL.len() - 1) as f32 / 2.0) * 1.2;
        (Pickup::Valuable(kind), Vec2::new(x, -3.0))
    });
    let materials = MaterialKind::BY_WORTH.into_iter().enumerate();
    let materials = materials.map(|(index, kind)| {
        (
            Pickup::Material(kind),
            Vec2::new(index as f32 * 1.2 - 1.2, -4.5),
        )
    });
    // Loose substances of each kind beside the ship, each a row of chunks of different sizes.
    let chunks = [6, 3, 1, 30].into_iter().enumerate();
    let kinds = SubstanceKind::BY_WORTH.into_iter().enumerate();
    let substances = kinds.flat_map(|(row, kind)| {
        chunks.clone().map(move |(column, units)| {
            let offset = Vec2::new(4.0 + column as f32 * 1.5, 3.0 - row as f32 * 1.5);
            (Pickup::Substances { kind, units }, offset)
        })
    });
    let found = valuables.chain(materials).chain(substances);
    for (pickup, offset) in drops.into_iter().chain(modules).chain(found) {
        let position = ship.0 + offset;
        commands.spawn((
            Name::new("Pickup"),
            pickup,
            pickup_physics(&config),
            Position(position),
            Rotation::IDENTITY,
            Transform::from_translation(position.extend(0.0)),
        ));
    }
    // And canisters, half full, of a mined kind and a compact one of the same colour.
    for (kind, x) in [
        (SubstanceKind::Halcene, -5.0),
        (SubstanceKind::Pressed, -6.5),
    ] {
        let canister = Canister::unowned(Substances::of(kind, canister_config.capacity / 2));
        commands.spawn(canister_bundle(
            &canister_config,
            canister,
            ship.0 + Vec2::new(x, 1.0),
            Rot2::IDENTITY,
        ));
    }
}

fn toggle_physics_gizmos(keys: Res<ButtonInput<KeyCode>>, mut store: ResMut<GizmoConfigStore>) {
    if keys.just_pressed(KeyCode::F3) {
        let config = store.config_mut::<PhysicsGizmos>().0;
        config.enabled = !config.enabled;
    }
}

/// `KYPER_SCREENSHOT` is set: the game runs without an OS window (`main`).
pub fn screenshot_requested() -> bool {
    std::env::var_os("KYPER_SCREENSHOT").is_some()
}

/// `KYPER_SCREENSHOT_SCALE`, see the module docs: the screenshot's scale factor.
pub fn screenshot_scale() -> Option<f32> {
    let value = std::env::var("KYPER_SCREENSHOT_SCALE").ok()?;
    let scale = value
        .parse()
        .ok()
        .filter(|scale: &f32| scale.is_finite() && *scale > 0.0);
    if scale.is_none() {
        eprintln!("KYPER_SCREENSHOT_SCALE: {value:?} is no scale, give a number above 0");
    }
    scale
}

/// `KYPER_SCREENSHOT_SIZE=<width>x<height>`, see the module docs: the size of the window the
/// screenshot is taken in, before `KYPER_SCREENSHOT_SCALE`.
pub fn screenshot_size() -> Option<UVec2> {
    let value = std::env::var("KYPER_SCREENSHOT_SIZE").ok()?;
    let size = value
        .split_once('x')
        .and_then(|(width, height)| Some(UVec2::new(width.parse().ok()?, height.parse().ok()?)))
        .filter(|size| size.min_element() > 0);
    if size.is_none() {
        eprintln!("KYPER_SCREENSHOT_SIZE: {value:?} is no size, give <width>x<height>");
    }
    size
}

/// Set by `KYPER_SCREENSHOT`: where and when to save a screenshot of the cameras' views.
#[derive(Resource)]
struct ScreenshotRequest {
    path: std::path::PathBuf,
    /// One per screenshot, in order.
    delays_secs: Vec<f32>,
    /// The offscreen image the composite camera renders into.
    target: RenderTarget,
}

/// Points the composite camera at an offscreen image of the window's size, which renders
/// whether or not the window is visible.
fn render_offscreen_for_screenshot(
    mut commands: Commands,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<Entity, With<CompositeCamera>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Ok(path) = std::env::var("KYPER_SCREENSHOT") else {
        return;
    };
    let delays_secs = std::env::var("KYPER_SCREENSHOT_SECS")
        .ok()
        .and_then(|delays| delays.split(',').map(|secs| secs.parse().ok()).collect())
        .unwrap_or_else(|| vec![4.0]);
    let size = window.physical_size();
    let image = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
    // The screenshot must name the exact target the camera renders to (scale factor
    // included), or it captures a texture the camera never draws into.
    let target = RenderTarget::Image(ImageRenderTarget {
        handle: images.add(image),
        scale_factor: window.scale_factor(),
    });
    commands.entity(*camera).insert(target.clone());
    commands.insert_resource(ScreenshotRequest {
        path: path.into(),
        delays_secs,
        target,
    });
}

/// How long to wait for the image to come back from the GPU before giving up on it.
const SCREENSHOT_TIMEOUT_SECS: f32 = 20.0;
/// The most a single frame adds to that wait. On a busy machine the whole client can stall
/// for longer than the timeout, and the image can only arrive in the frames after that.
const SCREENSHOT_WAIT_PER_FRAME_SECS: f32 = 0.25;

impl ScreenshotRequest {
    /// Where the screenshot at `index` goes: a series is numbered from 1.
    fn path_of(&self, index: usize) -> std::path::PathBuf {
        if self.delays_secs.len() == 1 {
            return self.path.clone();
        }
        let stem = self.path.file_stem().unwrap_or_default().display();
        let extension = self.path.extension().unwrap_or_default().display();
        self.path
            .with_file_name(format!("{stem}-{}.{extension}", index + 1))
    }
}

/// Marks a screenshot on its way back from the GPU.
#[derive(Component)]
struct PendingScreenshot;

/// Runs once the loading screen is gone, so the delays don't depend on how long that takes.
fn screenshot_and_exit(
    mut commands: Commands,
    request: Res<ScreenshotRequest>,
    time: Res<Time<Real>>,
    pending: Query<(), With<PendingScreenshot>>,
    mut elapsed_secs: Local<f32>,
    mut taken: Local<usize>,
    mut waited_secs: Local<f32>,
    mut exit: MessageWriter<AppExit>,
) {
    *elapsed_secs += time.delta_secs();
    if let Some(&delay_secs) = request.delays_secs.get(*taken) {
        if *elapsed_secs > delay_secs {
            commands
                .spawn((Screenshot(request.target.clone()), PendingScreenshot))
                .observe(save_to_disk(request.path_of(*taken)))
                .observe(|captured: On<ScreenshotCaptured>, mut commands: Commands| {
                    commands
                        .entity(captured.entity)
                        .remove::<PendingScreenshot>();
                });
            *taken += 1;
        }
        return;
    }
    if pending.is_empty() {
        exit.write(AppExit::Success);
        return;
    }
    *waited_secs += time.delta_secs().min(SCREENSHOT_WAIT_PER_FRAME_SECS);
    if *waited_secs > SCREENSHOT_TIMEOUT_SECS {
        error!(
            "No screenshot saved to {}: the image did not come back from the GPU",
            request.path.display()
        );
        exit.write(AppExit::error());
    }
}

/// How far (m) from a camera the footprints of rocks are drawn: past the corner of a view.
const FOOTPRINT_REACH: f32 = 90.0;

/// Outlines each solid body's star footprint (PLAN §7.2), where the sim says its shadow
/// lies on the plane, in orange: the rendered shadow's soft edge should be centred on it.
/// The outline is the edges of the footprint's triangles that no other triangle shares.
fn draw_star_footprints(
    mut gizmos: Gizmos,
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    cameras: Query<&Transform, With<FollowCamera>>,
    casters: Query<(&Position, &Rotation, &ShadowCaster)>,
) {
    let star = config.star_vector(*tick);
    // Shared edges cancel out; points are compared to a tenth of a millimetre, as a
    // clipped vertex comes out of both of its triangles' arithmetic.
    let key = |point: Vec2| (point * 1e4).round().as_ivec2();
    let mut edges: bevy::platform::collections::HashMap<(IVec2, IVec2), (Vec2, Vec2, u32)> =
        default();
    for (position, rotation, caster) in &casters {
        let near_a_camera = cameras
            .iter()
            .any(|camera| camera.translation.truncate().distance(position.0) < FOOTPRINT_REACH);
        if !near_a_camera {
            continue;
        }
        let local_star = (rotation.inverse() * star.truncate()).extend(star.z);
        edges.clear();
        for triangle in caster.footprint(local_star).parts() {
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                let (start, end) = (triangle[a], triangle[b]);
                let (key_start, key_end) = (key(start), key(end));
                let ordered = if (key_start.x, key_start.y) < (key_end.x, key_end.y) {
                    (key_start, key_end)
                } else {
                    (key_end, key_start)
                };
                edges.entry(ordered).or_insert((start, end, 0)).2 += 1;
            }
        }
        let to_world = |point: Vec2| (position.0 + *rotation * point).extend(0.05);
        for (start, end, _) in edges.values().filter(|(.., count)| *count == 1) {
            gizmos.line(
                to_world(*start),
                to_world(*end),
                Color::srgb(1.0, 0.55, 0.1),
            );
        }
    }
}

/// Spacing (m) of the points the light test samples.
const LIGHT_TEST_SPACING: f32 = 0.5;
/// Half-size (m) of the square around each camera the light test covers.
const LIGHT_TEST_REACH: f32 = 24.0;

/// Marks points in the plane that the sim considers dark with a red dash, the darker the
/// redder (how lit they are: star, then light sources, PLAN §7.3), and those the view's
/// ship can't see even in plain view (sight shadow, or beyond its optics) with a blue one
/// across it, using the sim's own tests. Rendered shadows and fog should line up with
/// them, except that the renderer leaves out lights of things no local player can see.
/// What the view's ship glimpses (PLAN §7.3) gets a yellow ring, as strong as clearly the
/// sim says it is made out, so the fade can be checked against the band.
fn draw_light_test(
    mut gizmos: Gizmos,
    config: Res<LightConfig>,
    surroundings: Surroundings,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    cameras: Query<(&Transform, Option<&PlayerView>), With<FollowCamera>>,
    ships: Query<(&Position, &Optics), (With<Ship>, Without<ShipInactive>)>,
    sights: Query<&Sight>,
    positions: Query<&Position>,
) {
    let no_filter = SpatialQueryFilter::default();
    for view in cameras.iter().filter_map(|(_, view)| view) {
        let glimpsed = sights
            .get(view.ship)
            .map(|sight| sight.glimpsed.as_slice())
            .unwrap_or_default();
        for glimpse in glimpsed {
            if let Ok(position) = positions.get(glimpse.entity) {
                gizmos.circle(
                    Isometry3d::from_translation(position.0.extend(0.5)),
                    2.5,
                    Color::srgba(1.0, 0.85, 0.2, 0.25 + 0.75 * glimpse.clarity),
                );
            }
        }
    }
    for (camera, view) in &cameras {
        let sight = view.and_then(|view| ships.get(view.ship).ok());
        let center =
            (camera.translation.truncate() / LIGHT_TEST_SPACING).round() * LIGHT_TEST_SPACING;
        let steps = (LIGHT_TEST_REACH / LIGHT_TEST_SPACING) as i32;
        for y in -steps..=steps {
            for x in -steps..=steps {
                let point = center + Vec2::new(x as f32, y as f32) * LIGHT_TEST_SPACING;
                // Inside a rock; the sim never tests points there.
                if spatial
                    .point_intersections(point, &no_filter)
                    .iter()
                    .any(|entity| sections.contains(*entity))
                {
                    continue;
                }
                let darkness = 1.0 - surroundings.light_at(point, &no_filter);
                if darkness > 0.01 {
                    let mark = point.extend(0.45);
                    gizmos.line(
                        mark - Vec3::X * 0.08,
                        mark + Vec3::X * 0.08,
                        Color::srgba(1.0, 0.2, 0.2, darkness),
                    );
                }
                // `update_sight`'s range and line-of-sight tests, from the observer.
                let out_of_sight = sight.is_some_and(|(origin, optics)| {
                    let distance = origin.0.distance(point);
                    distance > config.sensor_radius
                        && (distance > optics.range
                            || surroundings.blocked(origin.0, point, &no_filter))
                });
                if out_of_sight {
                    let mark = point.extend(0.45);
                    gizmos.line(
                        mark - Vec3::Y * 0.08,
                        mark + Vec3::Y * 0.08,
                        Color::srgb(0.3, 0.6, 1.0),
                    );
                }
            }
        }
    }
}

/// `KYPER_CAMERA_HEIGHT`, see the module docs.
pub(crate) fn camera_height() -> Option<f32> {
    static HEIGHT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *HEIGHT.get_or_init(|| std::env::var("KYPER_CAMERA_HEIGHT").ok()?.parse().ok())
}
