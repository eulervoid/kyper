//! Docking on the client (`docs/PLAN.md` §6.5): what to do next to get aboard, why a press of
//! the attach button did nothing, and the transport's docking arms.
//!
//! The arms (`Model::DockingUpperArm`, `Model::DockingForearm`) ride on rails along the
//! transport's nacelles. Folded beside the berth while it waits, they swing out wide behind it
//! as the winch reels the ship in, close on its flanks, and run up the rails with it into the
//! berth, where they hold it on the way out. They throw dust where they bite, and gas blows
//! out of the berth as the ship seats in it. While the transport waits, the lamps along its
//! berth run inwards and its rear end shines, to show where to beam it.
//!
//! Presentation only: the sim's [`TransportState`] and [`dock_spot`] say what happens. The
//! arms follow the predicted state; what happens once (dust, gas, sounds) is shown from the
//! confirmed one ([`DockingStep`]).

use avian2d::prelude::{Position, Rotation};
use bevy::prelude::*;
use kyper_sim::prelude::*;
use lightyear::prelude::ConfirmedHistory;

use crate::GameState;
use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::camera::{PlayerView, ViewUi};
use crate::confirmed::confirmed_state;
use crate::hit::{HitAssets, spawn_docking_dust, spawn_muzzle_smoke};
use crate::hud::{HudNotice, HudPrompts};
use crate::input::{ControlledShip, LetGoPressed};
use crate::lighting::LightPool;
use crate::mining::{BEACON_LIGHT, angle_at_shoulder};
use crate::models::{DOCKING_FOREARM_LENGTH, DOCKING_UPPER_ARM_LENGTH, Model, ModelLamp, Models};
use crate::prompt::{PromptText, prompt};
use crate::render::evac_color;
use crate::roster::InputDevice;
use crate::ui::{self, UiFont, colors};

pub fn plugin(app: &mut App) {
    app.add_systems(
        OnEnter(GameState::Match),
        spawn_prompts.after(crate::hud::spawn_huds),
    )
    .add_systems(
        Update,
        (update_prompts, tell_broken_off).run_if(in_state(GameState::Match)),
    )
    .add_message::<DockingStepped>()
    .add_observer(add_docking_arms)
    .add_systems(
        Update,
        (
            move_docking_arms,
            switch_docking_lights,
            (detect_docking_steps, show_docking_steps).chain(),
        ),
    );
}

/// What to say about a press of the interact button by a ship whose beam is on a transport it
/// can't dock with. `None` if its beam is on no transport.
pub fn refusal_text(refusal: DockRefusal) -> Option<&'static str> {
    match refusal {
        DockRefusal::NoTransportOnBeam => None,
        DockRefusal::NotTheCaller => Some("NOT YOUR TRANSPORT"),
        DockRefusal::NotWaiting => Some("IT TAKES NOBODY IN NOW"),
        DockRefusal::NotTheStern => Some("BEAM ITS REAR END TO DOCK"),
    }
}

#[derive(Component)]
struct DockingPrompt;

/// One prompt per view, in its HUD's prompt slot.
fn spawn_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    slots: Query<Entity, With<HudPrompts>>,
) {
    for slot in &slots {
        commands.spawn((
            DockingPrompt,
            PromptText::default(),
            font.text("", ui::TEXT_SIZE, evac_color(true)),
            ChildOf(slot),
        ));
    }
}

/// While the view's ship's transport waits for it or takes it in: the next step.
fn update_prompts(
    config: Res<TransportConfig>,
    caps: ButtonCaps,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(&TractorBeam, &Clamp), Without<ShipInactive>>,
    transports: Query<&Transport>,
    mut prompts: Query<(&mut PromptText, &ViewUi), With<DockingPrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let content = views
            .get(camera.0)
            .ok()
            .and_then(|view| {
                let (beam, clamp) = ships.get(view.ship).ok()?;
                let transport = transports.iter().find(|transport| {
                    transport.caller == view.ship && transport.is_coming_for_caller()
                })?;
                let device = controllers
                    .iter()
                    .find(|(_, controlled)| controlled.0 == view.ship)
                    .map_or(InputDevice::KeyboardMouse, |(device, _)| *device);
                let interact = caps.action(device, ShipAction::Interact);
                let back = caps.action(device, ShipAction::Back);
                match transport.state {
                    TransportState::Waiting { .. } => {
                        if *clamp != Clamp::Open {
                            return Some(prompt![
                                "TRANSPORT WAITS / ",
                                back,
                                " TO LET GO OF THE ROCK"
                            ]);
                        }
                        let spot = dock_spot(&config, view.ship, beam, |target| {
                            transports.get(target).ok()
                        });
                        Some(match spot {
                            Ok(_) => prompt![interact, " TO DOCK"],
                            Err(DockRefusal::NotTheStern) => {
                                prompt!["NOT THERE / BEAM ITS REAR END"]
                            }
                            Err(
                                DockRefusal::NoTransportOnBeam
                                | DockRefusal::NotTheCaller
                                | DockRefusal::NotWaiting,
                            ) => prompt!["BEAM YOUR TRANSPORT'S REAR END, THEN ", interact],
                        })
                    }
                    TransportState::Docking {
                        stage: DockingStage::ReelingIn { .. },
                        ..
                    } => Some(prompt!["REELING IN / ", back, " TO LET GO"]),
                    TransportState::Docking {
                        stage: DockingStage::Gripping { .. },
                        ..
                    } => Some(prompt!["ARMS CLOSING / ", back, " TO LET GO"]),
                    TransportState::WarpingIn { .. }
                    | TransportState::Aborted { .. }
                    | TransportState::Loading { .. }
                    | TransportState::Berthing { .. }
                    | TransportState::Departing { .. }
                    | TransportState::Hauling { .. }
                    | TransportState::LeavingEmpty { .. } => None,
                }
            })
            .unwrap_or_default();
        text.set_if_neq(content);
    }
}

/// A press of the back button breaks docking off within this time (s), if it does.
const PRESS_MEMORY_SECS: f32 = 0.5;

/// Says so when docking breaks off without a press of the player's own: the beam snapped, or
/// the way in is blocked.
fn tell_broken_off(
    time: Res<Time>,
    mut presses: MessageReader<LetGoPressed>,
    mut notices: MessageWriter<HudNotice>,
    views: Query<&PlayerView>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    transports: Query<&Transport>,
    mut pressed_secs: Local<bevy::ecs::entity::EntityHashMap<f32>>,
    mut docking: Local<bevy::ecs::entity::EntityHashSet>,
) {
    let now = time.elapsed_secs();
    for press in presses.read() {
        pressed_secs.insert(press.ship, now);
    }
    for ship in views.iter().map(|view| view.ship) {
        let own = |matches: fn(TransportState) -> bool| {
            transports
                .iter()
                .any(|transport| transport.caller == ship && matches(transport.state))
        };
        if own(|state| matches!(state, TransportState::Docking { .. })) {
            docking.insert(ship);
            continue;
        }
        if !docking.remove(&ship) || own(TransportState::carries_caller) {
            continue;
        }
        let let_go = pressed_secs
            .get(&ship)
            .is_some_and(|pressed| now - pressed < PRESS_MEMORY_SECS);
        if !let_go && active_ships.contains(ship) {
            notices.write(HudNotice {
                ship,
                text: "DOCKING BROKEN OFF".to_string(),
                color: colors::REFUSAL,
            });
        }
    }
}

/// Where the rails for the arms' shoulders lie along the nacelles (`transport.py`): this far
/// (m) out from the middle, from the rear end to the front (y, in the transport's frame).
const RAIL_X: f32 = 1.76;
const RAIL_REAR: f32 = -6.4;
const RAIL_FRONT: f32 = -3.0;
/// How high (m) the arms swing: over the nacelles, their claws reaching down to the ship.
const ARM_Z: f32 = 0.78;
/// How far (m) behind its nose the arms grip a ship: ahead of its canisters.
const GRIP_BEHIND_NOSE: f32 = 1.5;
/// How far (m) off its flank an open claw waits.
const OPEN_CLAW_GAP: f32 = 1.1;
/// How fast (1/s) the arms move along their way: slowly while they unfold, so the eye can
/// follow, and quickly between open and gripping, to keep up with the sim's `grip_ticks`.
const ARMS_FOLD_RATE: f32 = 0.55;
const ARMS_GRIP_RATE: f32 = 2.0;
/// Where along their way ([`DockingArms`]) they are held wide open.
const ARMS_OPEN: f32 = 0.5;

/// How far along the arms of a transport are drawn: 0 folded, [`ARMS_OPEN`] held wide open
/// behind it, 1 gripping the ship. They move there from wherever they are.
#[derive(Component, Default)]
struct DockingArms(f32);

/// A part of one of a transport's docking arms, a child of the transport.
#[derive(Component, Clone, Copy)]
struct DockingArmPart {
    /// `1` for the arm on the right (`+X`), `-1` for the left.
    side: f32,
    segment: DockingArmSegment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DockingArmSegment {
    UpperArm,
    Forearm,
}

/// The light on a waiting transport's rear end, a child of it.
#[derive(Component)]
struct SternLight;

fn add_docking_arms(add: On<Add<Transport>>, models: Res<Models>, mut commands: Commands) {
    let mut transport = commands.entity(add.entity);
    transport.insert(DockingArms::default());
    transport.with_children(|parent| {
        for side in [-1.0, 1.0] {
            for (segment, model) in [
                (DockingArmSegment::UpperArm, Model::DockingUpperArm),
                (DockingArmSegment::Forearm, Model::DockingForearm),
            ] {
                let mut part = parent.spawn((
                    DockingArmPart { side, segment },
                    Transform::default(),
                    Visibility::default(),
                ));
                models.insert_visuals(model, &mut part, None);
            }
        }
        parent.spawn((
            SternLight,
            LightPool {
                brightness: 0.0,
                ..BEACON_LIGHT
            },
        ));
    });
}

/// How far (m) out the hull of a ship reaches at `y`, in its frame.
fn flank(stats: &ShipStats, y: f32) -> f32 {
    stats
        .modules
        .iter()
        .map(|placed| Rect::from_center_size(placed.centre, placed.size))
        .filter(|area| (area.min.y..=area.max.y).contains(&y))
        .map(|area| area.max.x)
        .fold(0.3, f32::max)
}

/// Where a docking arm's joints are, in the transport's frame.
#[derive(Clone, Copy, Debug)]
struct ArmJoints {
    shoulder: Vec2,
    elbow: Vec2,
    claw: Vec2,
}

impl ArmJoints {
    /// The arm on `side`, `arms` along its way ([`DockingArms`]), for a ship whose middle is at
    /// `ship_place`; `seated` is how far (0..1) that is into the berth.
    fn new(side: f32, arms: f32, stats: Option<&ShipStats>, ship_place: Vec2, seated: f32) -> Self {
        let shoulder = Vec2::new(side * RAIL_X, RAIL_REAR.lerp(RAIL_FRONT, seated));
        let (grip_y, flank) = stats.map_or((0.0, 0.6), |stats| {
            let grip_y = stats.bounds().max.y - GRIP_BEHIND_NOSE;
            (grip_y, flank(stats, grip_y))
        });
        let grip = ship_place + Vec2::new(side * flank, grip_y);
        let open = grip + Vec2::X * side * OPEN_CLAW_GAP;
        // As a direction, from straight out to the side towards the rear, and a distance: so
        // the arm swings round its shoulder instead of folding through it.
        let polar = |point: Vec2| {
            let reach = (point - shoulder) * Vec2::new(side, 1.0);
            ((-reach.y).atan2(reach.x), reach.length())
        };
        let folded = (-0.1, 0.4);
        let (from, to, share) = if arms < ARMS_OPEN {
            (folded, polar(open), arms / ARMS_OPEN)
        } else {
            (
                polar(open),
                polar(grip),
                (arms - ARMS_OPEN) / (1.0 - ARMS_OPEN),
            )
        };
        let share = share.smoothstep(0.0, 1.0);
        let (angle, reach) = (from.0.lerp(to.0, share), from.1.lerp(to.1, share));
        let longest = DOCKING_UPPER_ARM_LENGTH + DOCKING_FOREARM_LENGTH - 0.02;
        let reach = reach.min(longest);
        let towards = |angle: f32| Vec2::new(side * angle.cos(), -angle.sin());
        let bend = angle_at_shoulder(reach, DOCKING_UPPER_ARM_LENGTH, DOCKING_FOREARM_LENGTH);
        Self {
            shoulder,
            // The elbow stands off to the outside.
            elbow: shoulder + towards(angle - bend) * DOCKING_UPPER_ARM_LENGTH,
            claw: shoulder + towards(angle) * reach,
        }
    }

    fn transform(&self, segment: DockingArmSegment) -> Transform {
        let (from, to) = match segment {
            DockingArmSegment::UpperArm => (self.shoulder, self.elbow),
            DockingArmSegment::Forearm => (self.elbow, self.claw),
        };
        Transform::from_translation(from.extend(ARM_Z))
            .with_rotation(Quat::from_rotation_z(Vec2::Y.angle_to(to - from)))
    }
}

/// How far (0..1) a ship in the arms is into the berth.
fn seated(config: &TransportConfig, state: TransportState, stats: &ShipStats, tick: f32) -> f32 {
    let (grip, berth) = (config.grip_place(stats).y, config.berth_place(stats).y);
    config
        .place_in_arms(state, stats, tick)
        .map_or(0.0, |place| (place.y - grip) / (berth - grip))
}

/// Moves each transport's arms to where its state has them.
fn move_docking_arms(
    time: Res<Time>,
    fixed_time: Res<Time<Fixed>>,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    ships: Query<&ShipStats>,
    mut transports: Query<(&Transport, &mut DockingArms, &Children)>,
    mut parts: Query<(&DockingArmPart, &mut Transform)>,
) {
    let now = tick.0 as f32 + fixed_time.overstep_fraction() - 1.0;
    for (transport, mut arms, children) in &mut transports {
        let wanted = match transport.state {
            TransportState::Docking { stage, .. } => match stage {
                DockingStage::ReelingIn { .. } => ARMS_OPEN,
                DockingStage::Gripping { until_tick } => {
                    let left = (until_tick as f32 - now) / config.docking.grip_ticks.max(1) as f32;
                    ARMS_OPEN.lerp(1.0, 1.0 - left.clamp(0.0, 1.0))
                }
            },
            TransportState::Berthing { .. } | TransportState::Departing { .. } => 1.0,
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Loading { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => 0.0,
        };
        let rate = if arms.0 > ARMS_OPEN || wanted > ARMS_OPEN {
            ARMS_GRIP_RATE
        } else {
            ARMS_FOLD_RATE
        };
        let next = arms.0.move_towards(wanted, rate * time.delta_secs());
        if arms.0 != next {
            arms.0 = next;
        }
        let stats = ships.get(transport.caller).ok();
        let (place, seated) = stats.map_or((config.winch() - Vec2::Y * 2.5, 0.0), |stats| {
            let place = config
                .place_in_arms(transport.state, stats, now)
                .unwrap_or_else(|| config.grip_place(stats));
            (place, seated(&config, transport.state, stats, now))
        });
        for &child in children {
            if let Ok((part, mut transform)) = parts.get_mut(child) {
                transform.set_if_neq(
                    ArmJoints::new(part.side, arms.0, stats, place, seated).transform(part.segment),
                );
            }
        }
    }
}

/// While a transport waits for its caller or takes it in, the lamps along its berth and on its
/// rear end are lit.
fn switch_docking_lights(
    time: Res<Time>,
    config: Res<TransportConfig>,
    transports: Query<(&Transport, &Children)>,
    mut lamps: Query<(&ModelLamp, &mut Visibility)>,
    mut lights: Query<(&mut LightPool, &mut Transform), With<SternLight>>,
) {
    let pulse = 0.65 + 0.35 * (time.elapsed_secs() * 4.0).sin();
    for (transport, children) in &transports {
        let on = match transport.state {
            TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Berthing { .. } => true,
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Loading { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => false,
        };
        for &child in children {
            if let Ok((lamp, mut visibility)) = lamps.get_mut(child)
                && lamp.is_docking_light()
            {
                visibility.set_if_neq(if on {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                });
            }
            if let Ok((mut light, mut transform)) = lights.get_mut(child) {
                light.brightness = if on {
                    BEACON_LIGHT.brightness * pulse
                } else {
                    0.0
                };
                transform.translation = config.winch().extend(0.5);
            }
        }
    }
}

/// How far a transport has got with docking, as the client last showed it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockingStep {
    /// Not docking, or not yet or no longer there.
    Apart,
    ReelingIn,
    Gripping,
    /// The arms have gripped and pull the ship in.
    Gripped,
    /// The ship sits in the berth.
    Seated,
}

impl DockingStep {
    /// Whether the ship is in the transport's arms for good, and part of it.
    pub fn holds_ship(self) -> bool {
        match self {
            DockingStep::Gripped | DockingStep::Seated => true,
            DockingStep::Apart | DockingStep::ReelingIn | DockingStep::Gripping => false,
        }
    }

    fn of(state: TransportState) -> Self {
        match state {
            TransportState::Docking { stage, .. } => match stage {
                DockingStage::ReelingIn { .. } => DockingStep::ReelingIn,
                DockingStage::Gripping { .. } => DockingStep::Gripping,
            },
            TransportState::Berthing { .. } => DockingStep::Gripped,
            TransportState::Departing { .. } => DockingStep::Seated,
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Loading { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => DockingStep::Apart,
        }
    }
}

/// Docking went a step on, or was broken off.
#[derive(Message, Clone, Copy, Debug)]
pub struct DockingStepped {
    pub transport: Entity,
    pub from: DockingStep,
    pub to: DockingStep,
}

/// Compares each transport's confirmed state with the one shown last. A transport the client
/// first sees in the middle of docking shows nothing.
fn detect_docking_steps(
    mut transports: Query<(
        Entity,
        &Transport,
        Option<&ConfirmedHistory<Transport>>,
        Option<&mut DockingStep>,
    )>,
    mut stepped: MessageWriter<DockingStepped>,
    mut commands: Commands,
) {
    for (transport, predicted, confirmed, shown) in &mut transports {
        let Some(state) = confirmed_state(predicted, confirmed) else {
            continue;
        };
        let step = DockingStep::of(state.state);
        match shown {
            Some(mut shown) if *shown != step => {
                stepped.write(DockingStepped {
                    transport,
                    from: *shown,
                    to: step,
                });
                *shown = step;
            }
            Some(_) => {}
            None => {
                commands.entity(transport).insert(step);
            }
        }
    }
}

/// Dust where the claws bite, and gas blown out of the berth as the arms unfold, let go, and
/// seat the ship.
fn show_docking_steps(
    mut stepped: MessageReader<DockingStepped>,
    config: Res<TransportConfig>,
    hit_assets: Res<HitAssets>,
    transports: Query<(&Transport, &Position, &Rotation)>,
    ships: Query<&ShipStats>,
    mut commands: Commands,
) {
    for step in stepped.read() {
        let Ok((transport, position, rotation)) = transports.get(step.transport) else {
            continue;
        };
        let Ok(stats) = ships.get(transport.caller) else {
            continue;
        };
        let world = |local: Vec2, z: f32| (position.0 + *rotation * local).extend(z);
        let mut seed = step.transport.to_bits() as u32;
        let mut gas = |commands: &mut Commands, at: Vec2, direction: Vec2| {
            seed = seed.wrapping_mul(0x9e37_79b1).wrapping_add(1);
            spawn_muzzle_smoke(
                commands,
                &hit_assets,
                world(at, ARM_Z),
                *rotation * direction.normalize_or(Vec2::NEG_Y),
                seed,
                bevy::camera::visibility::RenderLayers::default(),
            );
        };
        for side in [-1.0, 1.0] {
            let shoulder = Vec2::new(side * RAIL_X, RAIL_REAR);
            match step.to {
                DockingStep::ReelingIn => gas(&mut commands, shoulder, Vec2::new(side, -0.4)),
                DockingStep::Gripping => {}
                DockingStep::Gripped => {
                    let claw =
                        ArmJoints::new(side, 1.0, Some(stats), config.grip_place(stats), 0.0).claw;
                    for (offset, direction) in [
                        (Vec2::Y * 0.3, Vec2::new(side, 0.7)),
                        (Vec2::Y * -0.3, Vec2::new(side, -0.7)),
                    ] {
                        gas(&mut commands, claw + offset, direction);
                    }
                    spawn_docking_dust(
                        &mut commands,
                        &hit_assets,
                        world(claw, 0.3),
                        *rotation * Vec2::new(side, 0.0),
                        step.transport.to_bits() as u32 ^ side.to_bits(),
                    );
                }
                // Out of the berth, past the ship's flanks.
                DockingStep::Seated => {
                    for y in [0.4, 1.3, 2.2] {
                        let at = Vec2::new(side * 1.2, -config.half_size.y + y);
                        gas(&mut commands, at, Vec2::new(side * 0.4, -1.0));
                    }
                }
                DockingStep::Apart => match step.from {
                    DockingStep::ReelingIn | DockingStep::Gripping => {
                        gas(&mut commands, shoulder, Vec2::new(side, -1.0));
                    }
                    DockingStep::Apart | DockingStep::Gripped | DockingStep::Seated => {}
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock_ships() -> impl Iterator<Item = ShipStats> {
        StockFitting::ALL
            .into_iter()
            .map(|stock| ShipStats::new(&stock.fitting(), &ModuleConfig::default()))
    }

    /// The arms reach every stock ship where the sim grips it and where it berths, and hold on
    /// to it all the way.
    #[test]
    fn the_arms_reach_the_ship_from_grip_to_berth() {
        let config = TransportConfig::default();
        for stats in stock_ships() {
            let (grip, berth) = (config.grip_place(&stats), config.berth_place(&stats));
            for step in 0..=10 {
                let seated = step as f32 / 10.0;
                let place = grip.lerp(berth, seated);
                for side in [-1.0, 1.0] {
                    let arm = ArmJoints::new(side, 1.0, Some(&stats), place, seated);
                    let y = stats.bounds().max.y - GRIP_BEHIND_NOSE;
                    let held = place + Vec2::new(side * flank(&stats, y), y);
                    assert!(arm.claw.distance(held) < 0.05, "{arm:?} {held}");
                    let upper = arm.shoulder.distance(arm.elbow);
                    let forearm = arm.elbow.distance(arm.claw);
                    assert!((upper - DOCKING_UPPER_ARM_LENGTH).abs() < 0.01);
                    assert!((forearm - DOCKING_FOREARM_LENGTH).abs() < 0.05, "{forearm}");
                    assert!(arm.elbow.x * side > arm.claw.x * side, "bent outwards");
                }
            }
        }
    }

    /// Folded, the arms lie on the nacelles, clear of the berth.
    #[test]
    fn folded_arms_stay_on_the_hull() {
        let config = TransportConfig::default();
        for side in [-1.0, 1.0] {
            let arm = ArmJoints::new(side, 0.0, None, Vec2::ZERO, 0.0);
            for joint in [arm.shoulder, arm.elbow, arm.claw] {
                assert!(joint.abs().cmple(config.half_size).all(), "{arm:?}");
                assert!(joint.x.abs() > 1.4, "{arm:?}");
            }
        }
    }
}
