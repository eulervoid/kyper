//! Machines (`kyper_sim::machine`) in the HUD: the prompt to pack up the one on the beam, a ring
//! round it that fills up meanwhile, and notices for the players whose machines are in trouble.
//! Why a press packs nothing up is said with the other refusals of the interact button (`mining`).

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::camera::{PlayerView, ViewUi};
use crate::hud::{HudNotice, HudPrompts};
use crate::input::ControlledShip;
use crate::prompt::{PromptText, prompt};
use crate::render::MINING_RIG_COLOR;
use crate::roster::InputDevice;
use crate::salvage::draw_progress_ring;
use crate::ui::{self, UiFont, colors, item_name};
use crate::{GameState, LocalShip};

/// Round a machine, above it (m).
const RING_RADIUS: f32 = 2.0;
const RING_Z: f32 = 2.5;

pub fn plugin(app: &mut App) {
    app.add_systems(
        OnEnter(GameState::Match),
        spawn_prompts.after(crate::hud::spawn_huds),
    )
    .add_systems(
        Update,
        (update_prompts, draw_packing_rings, show_alarms).run_if(in_state(GameState::Match)),
    );
}

/// Why the hold doesn't take a machine that is packed up.
pub fn no_room_text(kind: MachineKind) -> String {
    format!("NO ROOM IN THE HOLD FOR THE {}", item_name(kind.item()))
}

#[derive(Component)]
struct PackingPrompt;

/// One prompt per view, in its HUD's prompt slot.
fn spawn_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    slots: Query<Entity, With<HudPrompts>>,
) {
    for slot in &slots {
        commands.spawn((
            PackingPrompt,
            PromptText::default(),
            font.text("", ui::TEXT_SIZE, MINING_RIG_COLOR),
            ChildOf(slot),
        ));
    }
}

/// How far (`0..=1`) the ship named `name` is with packing up `machine` at `tick`.
fn progress(
    done_tick: u64,
    tick: SimTick,
    machine: &Machine,
    name: &Name,
    config: &MachineConfig,
) -> f32 {
    let total = config.ticks_to_pack(machine, name).max(1) as f32;
    (1.0 - done_tick.saturating_sub(tick.0) as f32 / total).clamp(0.0, 1.0)
}

/// While the view's ship has a machine on its beam: the button to hold, how far it is, or that
/// the hold has no room for it.
fn update_prompts(
    tick: Res<SimTick>,
    config: Res<MachineConfig>,
    hold_config: Res<HoldConfig>,
    caps: ButtonCaps,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(&Name, &TractorBeam, &Clamp, &Hold, &Packing), Without<ShipInactive>>,
    machines: Query<(&Machine, Option<&Synthesizer>)>,
    mut prompts: Query<(&mut PromptText, &ViewUi), With<PackingPrompt>>,
) {
    let content = |ship: Entity| {
        let (name, beam, clamp, hold, packing) = ships.get(ship).ok()?;
        let to_pack = machine_to_pack(beam, Some(hold), &hold_config, |entity| {
            machines.get(entity).ok()
        });
        let (entity, machine) = match to_pack {
            Ok(to_pack) => to_pack,
            // The canister's prompt says what to do with a synthesizer that isn't (`canister`).
            Err(PackRefusal::NoMachineOnBeam | PackRefusal::SynthesizerNotEmpty) => return None,
            Err(PackRefusal::NoRoom(kind)) => return Some(no_room_text(kind).into()),
        };
        let is_theft = !machine.owner.is(name);
        let what = item_name(machine.kind.item());
        if let Packing::Working {
            machine: packed,
            done_tick,
        } = *packing
            && packed == entity
        {
            let doing = if is_theft { "STEALING" } else { "PACKING UP" };
            let percent = progress(done_tick, *tick, machine, name, &config) * 100.0;
            return Some(format!("{doing} THE {what} / {percent:02.0}%").into());
        }
        // Not with a rock in its arms.
        if *clamp != Clamp::Open {
            return None;
        }
        let device = controllers
            .iter()
            .find(|(_, controlled)| controlled.0 == ship)
            .map_or(InputDevice::KeyboardMouse, |(device, _)| *device);
        let doing = if is_theft { "STEAL" } else { "PACK UP" };
        Some(prompt![
            "HOLD ",
            caps.action(device, ShipAction::Interact),
            format!(" TO {doing} THE {what}")
        ])
    };
    for (mut text, camera) in &mut prompts {
        let shown: Option<PromptText> =
            views.get(camera.0).ok().and_then(|view| content(view.ship));
        text.set_if_neq(shown.unwrap_or_default());
    }
}

/// A ring round each machine a local ship packs up, filling up.
fn draw_packing_rings(
    tick: Res<SimTick>,
    config: Res<MachineConfig>,
    ships: Query<(&Name, &Packing), With<LocalShip>>,
    machines: Query<(&Machine, &GlobalTransform)>,
    mut gizmos: Gizmos,
) {
    for (name, packing) in &ships {
        let Packing::Working {
            machine: entity,
            done_tick,
        } = *packing
        else {
            continue;
        };
        let Ok((machine, transform)) = machines.get(entity) else {
            continue;
        };
        draw_progress_ring(
            &mut gizmos,
            transform.translation() + Vec3::Z * RING_Z,
            RING_RADIUS,
            progress(done_tick, *tick, machine, name, &config),
            MINING_RIG_COLOR,
        );
    }
}

/// Tells the players of this game whose machines they are of trouble with them.
fn show_alarms(
    mut alarms: MessageReader<MachineAlarm>,
    mut notices: MessageWriter<HudNotice>,
    ships: Query<(Entity, &Name), With<LocalShip>>,
) {
    for alarm in alarms.read() {
        let what = item_name(alarm.kind.item());
        let (text, color) = match alarm.trouble {
            MachineTrouble::UnderFire => (format!("YOUR {what} IS UNDER FIRE"), colors::REFUSAL),
            MachineTrouble::BeingStolen => {
                (format!("YOUR {what} IS BEING STOLEN"), colors::REFUSAL)
            }
            MachineTrouble::Stolen => (format!("YOUR {what} WAS STOLEN"), colors::LOSS),
            MachineTrouble::Destroyed => (format!("YOUR {what} WAS DESTROYED"), colors::LOSS),
        };
        for (ship, _) in ships.iter().filter(|(_, name)| **name == alarm.owner) {
            notices.write(HudNotice {
                ship,
                text: text.clone(),
                color,
            });
        }
    }
}
