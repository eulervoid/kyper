//! Canister depots on the client (`docs/PLAN.md` §6.4): the pylon and its lamps, the lights of
//! its collectors (and of ships' collector drones), and why a press set none.
//!
//! From the game's zoom three things tell a depot whose drones are at work: its running lamps
//! chase from the tip down to the rock, its collectors' perches are empty, and those that are
//! out carry a green light. With all of them waiting, the running lamps are off and the
//! collectors dark. The work lights burn for as long as it stands (the sim's `LightSource` adds
//! their pool, `lighting::lamps`); torn off its rock, all of it is dark.

use avian2d::prelude::Position;
use bevy::ecs::entity::EntityHashSet;
use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::hud::HudNotice;
use crate::input::{ItemUsed, WriteShipInput};
use crate::lighting::LightPool;
use crate::models::{Model, ModelLamp, Models};
use crate::render::{COLLECTOR_LENS_LIGHT, TugLens};
use crate::ui::colors;
use crate::units;

pub fn plugin(app: &mut App) {
    app.add_observer(add_depot_visuals)
        .add_systems(
            PreUpdate,
            // Before the fixed update takes it out of the hold.
            explain_refused_depots
                .after(WriteShipInput)
                .run_if(in_state(GameState::Match)),
        )
        .add_systems(Update, (run_depot_lamps, run_collector_lights));
}

fn add_depot_visuals(
    add: On<Add<Machine>>,
    machines: Query<&Machine>,
    models: Res<Models>,
    mut commands: Commands,
) {
    if machines
        .get(add.entity)
        .is_ok_and(|machine| machine.kind == MachineKind::CanisterDepot)
    {
        models.insert_visuals(Model::Depot, &mut commands.entity(add.entity), None);
    }
}

/// The work lamps burn while a depot stands, the running lamps chase while a collector is out.
/// Goes by the collectors this game knows of: a joined one isn't sent those out of its sight.
fn run_depot_lamps(
    machines: Query<(Entity, &Machine, &Children)>,
    tugs: Query<&Tug>,
    mut lamps: Query<(&ModelLamp, &mut Visibility)>,
) {
    let busy: EntityHashSet = tugs
        .iter()
        .filter(|tug| is_out(tug))
        .map(|tug| tug.home)
        .collect();
    for (entity, machine, children) in &machines {
        match machine.kind {
            MachineKind::CanisterDepot => {}
            // `mining` runs a rig's, `synthesizer` a synthesizer's; a sentry has a searchlight.
            MachineKind::Rig(_) | MachineKind::Synthesizer | MachineKind::Sentry => continue,
        }
        for &child in children {
            let Ok((lamp, mut visibility)) = lamps.get_mut(child) else {
                continue;
            };
            let on = machine.is_working() && (!lamp.is_running_lamp() || busy.contains(&entity));
            visibility.set_if_neq(shown_if(on));
        }
    }
}

/// Whether a tug is out for loot or on its way home with it.
fn is_out(tug: &Tug) -> bool {
    match tug.task {
        TugTask::Waiting => false,
        TugTask::Fetching { .. } | TugTask::Towing { .. } => true,
    }
}

/// A collector's light burns while it is out.
fn run_collector_lights(
    tugs: Query<(&Tug, &Children), Changed<Tug>>,
    mut lenses: Query<(&mut Visibility, &Children), With<TugLens>>,
    mut pools: Query<&mut LightPool>,
) {
    for (tug, children) in &tugs {
        match tug.kind {
            TugKind::MachineCollector { .. } | TugKind::ShipCollector { .. } => {}
            TugKind::Scavenger => continue,
        }
        let on = is_out(tug);
        for &child in children {
            let Ok((mut visibility, lights)) = lenses.get_mut(child) else {
                continue;
            };
            visibility.set_if_neq(shown_if(on));
            for &light in lights {
                if let Ok(mut pool) = pools.get_mut(light) {
                    pool.brightness = if on {
                        COLLECTOR_LENS_LIGHT.brightness
                    } else {
                        0.0
                    };
                }
            }
        }
    }
}

pub(crate) fn shown_if(on: bool) -> Visibility {
    if on {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

/// Using a depot that sets none says why in the HUD, by the sim's own rule
/// ([`DepotGround::spot`]).
fn explain_refused_depots(
    mut uses: MessageReader<ItemUsed>,
    mut notices: MessageWriter<HudNotice>,
    config: Res<MachineConfig>,
    ground: DepotGround,
    ships: Query<(&Position, &Turret, &Hold), Without<ShipInactive>>,
) {
    for used in uses.read() {
        if used.kind != ItemKind::CanisterDepot {
            continue;
        }
        let Ok((position, turret, hold)) = ships.get(used.ship) else {
            continue;
        };
        let text = match ground.spot(used.ship, position.0, turret, hold) {
            Ok(_) => continue,
            Err(DepotRefusal::NoDepot) => "NO DEPOT IN THE HOLD".to_string(),
            Err(DepotRefusal::NoRockInReach) => format!(
                "AIM AT A ROCK WITHIN {} TO SET THE DEPOT",
                units::length(config.reach)
            ),
            Err(DepotRefusal::NoRoom) => {
                "NO ROOM FOR THE DEPOT THERE: BACK OFF OR AIM AT A FLATTER SPOT".to_string()
            }
        };
        notices.write(HudNotice {
            ship: used.ship,
            text,
            color: colors::REFUSAL,
        });
    }
}
