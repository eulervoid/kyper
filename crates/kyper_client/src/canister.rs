//! Canisters: their model (see `models`), whose window shows how full they are and whose
//! signal lamps blink by their state, and each view's prompt while its ship's beam holds
//! one.
//!
//! The lamps make a canister easy to spot once it is seen, but don't expose it: like
//! everything else it is drawn only in the views whose player sees it (PLAN §7.3), so
//! a canister in a rock's shadow stays hidden.

use bevy::prelude::*;
use kyper_sim::canister::canister_action;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::button_labels::ButtonLabels;
use crate::camera::PlayerView;
use crate::hud::HudPrompts;
use crate::input::{ControlledShip, INVENTORY_BUTTON, INVENTORY_KEY};
use crate::lighting::SceneMaterial;
use crate::models::{CanisterSignal, Model, ModelLamp, Models};
use crate::render::CRYSTAL_COLOR;
use crate::roster::InputDevice;
use crate::ui::{self, UiFont};

pub fn plugin(app: &mut App) {
    app.add_observer(add_canister_visuals)
        .add_systems(
            OnEnter(GameState::Match),
            spawn_prompts.after(crate::hud::spawn_huds),
        )
        .add_systems(Update, show_signals)
        .add_systems(Update, update_prompt.run_if(in_state(GameState::Match)));
}

fn add_canister_visuals(add: On<Add<Canister>>, models: Res<Models>, mut commands: Commands) {
    models.insert_visuals(Model::Canister, &mut commands.entity(add.entity), None);
}

/// Switches each canister's signal lamps to the look for its state.
fn show_signals(
    models: Res<Models>,
    canisters: Query<(&Canister, &Children)>,
    mut lamps: Query<&mut MeshMaterial3d<SceneMaterial>, With<ModelLamp>>,
) {
    for (canister, children) in &canisters {
        let Some(material) = models.canister_signal(CanisterSignal::of(canister)) else {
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
            font.text("", ui::TEXT, CRYSTAL_COLOR),
            ChildOf(slot),
        ));
    }
}

/// While the view's ship's beam holds a canister: how full it is, and the button that opens
/// the inventory overlay to fill it from the hold or empty it into the hold (the view's
/// player's own), "filling" or "emptying" while crystals move, or where to take it.
fn update_prompt(
    config: Res<CanisterConfig>,
    hold_config: Res<HoldConfig>,
    labels: ButtonLabels,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(Entity, &ShipInput, &TractorBeam, &Hold), Without<ShipInactive>>,
    canisters: Query<&Canister>,
    mut prompts: Query<(&mut Text, &ComputedUiTargetCamera), With<CanisterPrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let view = camera.get().and_then(|camera| views.get(camera).ok());
        let ship = view.and_then(|view| ships.get(view.ship).ok());
        let content =
            match ship.and_then(|ship| Some((ship, canisters.get(ship.2.target()?).ok()?))) {
                None => String::new(),
                Some(((entity, input, beam, hold), canister)) => {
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
                        .map(|(device, _)| *device);
                    let inventory = device.map_or(INVENTORY_KEY, |device| {
                        labels.label(device, INVENTORY_KEY, INVENTORY_BUTTON)
                    });
                    match (
                        canister_action(input)
                            .filter(|(carried, ..)| {
                                Some(*carried) == beam.target().map(CarriedCanister::Towed)
                            })
                            .map(|(_, transfer, _)| transfer),
                        can_fill,
                        can_empty,
                    ) {
                        (Some(CanisterTransfer::Fill), true, _) => format!("{level} / FILLING"),
                        (Some(CanisterTransfer::Empty), _, true) => format!("{level} / EMPTYING"),
                        (_, true, true) => format!("{level} / {inventory} TO FILL OR EMPTY"),
                        (_, true, false) => format!("{level} / {inventory} TO FILL"),
                        (_, false, true) => {
                            format!("{level} / {inventory} TO EMPTY / TOW IT TO A TRANSPORT")
                        }
                        (_, false, false) => format!("{level} / TOW IT TO A TRANSPORT"),
                    }
                }
            };
        if text.0 != content {
            text.0 = content;
        }
    }
}
