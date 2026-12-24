//! Canisters: their model (see `models`), whose window shows how full they are and whose
//! signal lamps blink by their state, loose and on ships' mounts, and each view's prompt
//! while its ship's beam holds one.
//!
//! The lamps make a canister easy to spot once it is seen, but don't expose it: like
//! everything else it is drawn only in the views whose player sees it (PLAN §7.3), so
//! a canister in a rock's shadow stays hidden.

use bevy::prelude::*;
use kyper_sim::canister::canister_action;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::camera::{PlayerView, ViewUi};
use crate::hud::HudPrompts;
use crate::input::ControlledShip;
use crate::lighting::SceneMaterial;
use crate::models::{CanisterSignal, Model, ModelLamp, Models};
use crate::prompt::{PromptText, prompt};
use crate::render::CRYSTAL_COLOR;
use crate::roster::InputDevice;
use crate::ship_model::ShipModelPart;
use crate::ui::{self, UiFont};

pub fn plugin(app: &mut App) {
    app.add_observer(add_canister_visuals)
        .add_systems(
            OnEnter(GameState::Match),
            spawn_prompts.after(crate::hud::spawn_huds),
        )
        .add_systems(Update, (show_mounted_canisters, show_signals).chain())
        .add_systems(Update, update_prompt.run_if(in_state(GameState::Match)));
}

fn add_canister_visuals(add: On<Add<Canister>>, models: Res<Models>, mut commands: Commands) {
    models.insert_visuals(Model::Canister, &mut commands.entity(add.entity), None);
}

/// A canister on a ship's mount, drawn where it hangs: a child of the ship, with what it
/// holds for its fill strip and lamps. Rebuilt with the ship's model.
#[derive(Component)]
pub(crate) struct MountedCanisterModel {
    mount: usize,
    pub crystals: Crystals,
}

/// Each ship's mounted canisters on its hull, following its [`CanisterMounts`].
fn show_mounted_canisters(
    config: Res<CanisterConfig>,
    models: Res<Models>,
    ships: Query<(Entity, &CanisterMounts, &ShipStats, Option<&Children>), With<Ship>>,
    mut drawn: Query<&mut MountedCanisterModel>,
    mut commands: Commands,
) {
    for (ship, mounts, stats, children) in &ships {
        let mut shown = vec![false; mounts.slots().len()];
        for &child in children.into_iter().flatten() {
            let Ok(mut model) = drawn.get_mut(child) else {
                continue;
            };
            match (mounts.get(model.mount), shown.get_mut(model.mount)) {
                (Some(canister), Some(shown @ false)) => {
                    *shown = true;
                    if model.crystals != canister.crystals {
                        model.crystals = canister.crystals;
                    }
                }
                (Some(_), Some(true) | None) | (None, _) => commands.entity(child).despawn(),
            }
        }
        for (mount, canister) in mounts.mounted() {
            let (Some(false), Some(at)) = (shown.get(mount), stats.canister_mounts.get(mount))
            else {
                continue;
            };
            let centre = at.canister_centre(config.half_size);
            let mut model = commands.spawn((
                Name::new("Mounted canister"),
                MountedCanisterModel {
                    mount,
                    crystals: canister.crystals,
                },
                ShipModelPart,
                Transform::from_translation(centre.extend(0.0)),
                ChildOf(ship),
            ));
            models.insert_visuals(Model::Canister, &mut model, None);
        }
    }
}

/// Switches each canister's signal lamps to the look for its state.
fn show_signals(
    models: Res<Models>,
    canisters: Query<(&Canister, &Children)>,
    mounted: Query<(&MountedCanisterModel, &Children)>,
    mut lamps: Query<&mut MeshMaterial3d<SceneMaterial>, With<ModelLamp>>,
) {
    let canisters = canisters
        .iter()
        .map(|(canister, children)| (canister.crystals, children))
        .chain(
            mounted
                .iter()
                .map(|(model, children)| (model.crystals, children)),
        );
    for (crystals, children) in canisters {
        let Some(material) = models.canister_signal(CanisterSignal::of(crystals)) else {
            continue;
        };
        for &child in children {
            if let Ok(mut lamp) = lamps.get_mut(child)
                && lamp.0 != *material
            {
                lamp.0 = material.clone();
            }
        }
    }
}

#[derive(Component)]
struct CanisterPrompt;

/// One prompt per view, in its HUD's prompt slot with the salvage prompt: that one only shows
/// while the beam is free, this one while it holds a canister.
fn spawn_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    slots: Query<Entity, With<HudPrompts>>,
) {
    for slot in &slots {
        commands.spawn((
            CanisterPrompt,
            PromptText::default(),
            font.text("", ui::TEXT_SIZE, CRYSTAL_COLOR),
            ChildOf(slot),
        ));
    }
}

/// While the view's ship's beam holds a canister: how full it is, and the button that opens
/// the inventory overlay to fill it from the hold or empty it into the hold (the view's
/// player's own), "filling" or "emptying" while crystals move, or what to do with it: reel
/// it onto a free mount, or tow it to a transport.
fn update_prompt(
    config: Res<CanisterConfig>,
    hold_config: Res<HoldConfig>,
    caps: ButtonCaps,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(Entity, &ShipInput, &TractorBeam, &Hold, &CanisterMounts), Without<ShipInactive>>,
    canisters: Query<&Canister>,
    mut prompts: Query<(&mut PromptText, &ViewUi), With<CanisterPrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let view = views.get(camera.0).ok();
        let ship = view.and_then(|view| ships.get(view.ship).ok());
        let content =
            match ship.and_then(|ship| Some((ship, canisters.get(ship.2.target()?).ok()?))) {
                None => PromptText::default(),
                Some(((entity, input, beam, hold, mounts), canister)) => {
                    let level = format!(
                        "CANISTER {:02}/{:02}",
                        canister.crystals.units(),
                        config.capacity
                    );
                    let can_fill = !hold.crystals().is_empty() && canister.has_room(&config);
                    let can_empty =
                        !canister.crystals.is_empty() && hold.room_for_crystals(&hold_config) > 0;
                    let device = controllers
                        .iter()
                        .find(|(_, controlled)| controlled.0 == entity)
                        .map_or(InputDevice::KeyboardMouse, |(device, _)| *device);
                    let inventory = caps.action(device, ShipAction::ToggleInventory);
                    let carry = if mounts.has_free_mount() {
                        "REEL IN TO MOUNT"
                    } else {
                        "TOW IT TO A TRANSPORT"
                    };
                    match (
                        canister_action(input)
                            .filter(|(carried, ..)| {
                                Some(*carried) == beam.target().map(CarriedCanister::Towed)
                            })
                            .map(|(_, transfer, _)| transfer),
                        can_fill,
                        can_empty,
                    ) {
                        (Some(CanisterTransfer::Fill), true, _) => prompt![level, " / FILLING"],
                        (Some(CanisterTransfer::Empty), _, true) => prompt![level, " / EMPTYING"],
                        (_, true, true) => {
                            prompt![level, " / ", inventory, " TO FILL OR EMPTY"]
                        }
                        (_, true, false) => prompt![level, " / ", inventory, " TO FILL"],
                        (_, false, true) => {
                            prompt![level, " / ", inventory, " TO EMPTY / ", carry]
                        }
                        (_, false, false) => prompt![level, " / ", carry],
                    }
                }
            };
        text.set_if_neq(content);
    }
}
