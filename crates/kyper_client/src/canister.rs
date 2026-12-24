//! Canisters: their model (see `models`), whose window shows how full they are and whose
//! signal lamps blink by their state, loose and on ships' mounts, and each view's prompt
//! while its ship's beam holds one, or a synthesizer that is filled and emptied like one.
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
use crate::inventory_overlay::{BeamedStoreKind, BeamedStores};
use crate::lighting::SceneMaterial;
use crate::models::{CanisterSignal, Model, ModelLamp, Models};
use crate::prompt::{PromptText, prompt};
use crate::render::SUBSTANCE_COLOR;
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
    pub substances: Substances,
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
                    if model.substances != canister.substances {
                        model.substances = canister.substances;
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
                    substances: canister.substances,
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
        .map(|(canister, children)| (canister.substances, children))
        .chain(
            mounted
                .iter()
                .map(|(model, children)| (model.substances, children)),
        );
    for (substances, children) in canisters {
        let Some(material) = models.canister_signal(CanisterSignal::of(substances)) else {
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
            font.text("", ui::TEXT_SIZE, SUBSTANCE_COLOR),
            ChildOf(slot),
        ));
    }
}

/// While the view's ship's beam holds a canister: how full it is, and the button that opens
/// the inventory overlay to fill it from the hold or empty it into the hold (the view's
/// player's own), "filling" or "emptying" while substances move, or what to do with it: reel
/// it onto a free mount, or tow it to a transport.
fn update_prompt(
    hold_config: Res<HoldConfig>,
    caps: ButtonCaps,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(Entity, &ShipInput, &TractorBeam, &Hold, &CanisterMounts), Without<ShipInactive>>,
    stores: BeamedStores,
    mut prompts: Query<(&mut PromptText, &ViewUi), With<CanisterPrompt>>,
) {
    let content = |ship: Entity| {
        let (entity, input, beam, hold, mounts) = ships.get(ship).ok()?;
        let store = stores.get(beam.target()?)?;
        let device = controllers
            .iter()
            .find(|(_, controlled)| controlled.0 == entity)
            .map_or(InputDevice::KeyboardMouse, |(device, _)| *device);
        let (what, otherwise) = match store.kind {
            BeamedStoreKind::Canister { capacity } => (
                format!("CANISTER {:02}/{capacity:02}", store.substances.units()),
                if mounts.has_free_mount() {
                    let bindings = caps.bindings.of_device(device);
                    let reel_in = caps.action(device, bindings.reel_in_action());
                    prompt![" / HOLD ", reel_in, " TO REEL IN AND MOUNT"]
                } else {
                    " / TOW IT TO A TRANSPORT".into()
                },
            ),
            BeamedStoreKind::Synthesizer { .. } => {
                ("SYNTHESIZER".to_string(), PromptText::default())
            }
        };
        let can_fill = store.takes_any_of(&hold.substances());
        let can_empty = !store.substances.is_empty() && hold.room_for_substances(&hold_config) > 0;
        // Empty, the prompt to pack it up says all there is to do (`machine`).
        if matches!(store.kind, BeamedStoreKind::Synthesizer { .. }) && !can_fill && !can_empty {
            return None;
        }
        let inventory = caps.action(device, ShipAction::ToggleInventory);
        let transfer = canister_action(input)
            .filter(|(carried, ..)| *carried == CarriedCanister::Towed(store.entity))
            .map(|(_, transfer, _)| transfer);
        Some(match (transfer, can_fill, can_empty) {
            (Some(CanisterTransfer::Fill), true, _) => prompt![what, " / FILLING"],
            (Some(CanisterTransfer::Empty), _, true) => prompt![what, " / EMPTYING"],
            (_, true, true) => prompt![what, " / ", inventory, " TO FILL OR EMPTY"],
            (_, true, false) => prompt![what, " / ", inventory, " TO FILL"],
            (_, false, true) => prompt![what, " / ", inventory, " TO EMPTY", otherwise],
            (_, false, false) => prompt![what, otherwise],
        })
    };
    for (mut text, camera) in &mut prompts {
        let view = views.get(camera.0).ok();
        let content = view.and_then(|view| content(view.ship)).unwrap_or_default();
        text.set_if_neq(content);
    }
}
