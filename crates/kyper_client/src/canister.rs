//! Canisters: their model (see `models`), whose window shows how full they are and whose
//! signal lamps blink by their state, and each view's prompt while its ship's beam holds
//! one.
//!
//! The lamps make a canister easy to spot once it is seen, but don't expose it: like
//! everything else it is drawn only in the views whose player sees it (PLAN §7.3), so
//! a canister in a rock's shadow stays hidden.

use bevy::prelude::*;
use kyper_sim::canister::filled_canister;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::button_labels::ButtonLabels;
use crate::camera::PlayerView;
use crate::hud::HudLayout;
use crate::input::ControlledShip;
use crate::lighting::LitMaterial;
use crate::models::{CanisterSignal, Model, ModelLamp, Models};
use crate::render::CRYSTAL_COLOR;
use crate::roster::InputDevice;
use crate::ui::{self, UiFont};

pub fn plugin(app: &mut App) {
    app.add_observer(add_canister_visuals)
        .add_systems(OnEnter(GameState::Match), spawn_prompts.after(crate::start_match))
        .add_systems(Update, show_signals)
        .add_systems(Update, update_prompt.run_if(in_state(GameState::Match)));
}

fn add_canister_visuals(add: On<Add<Canister>>, models: Res<Models>, mut commands: Commands) {
    models.insert_visuals(Model::Canister, &mut commands.entity(add.entity), None);
}

/// Switches each canister's signal lamps to the look for its state.
fn show_signals(
    config: Res<CanisterConfig>,
    models: Res<Models>,
    canisters: Query<(&Canister, &Children)>,
    mut lamps: Query<&mut MeshMaterial3d<LitMaterial>, With<ModelLamp>>,
) {
    for (canister, children) in &canisters {
        let Some(material) = models.canister_signal(CanisterSignal::of(canister, &config)) else {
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

/// One prompt per view, above its HUD, where the salvage prompt goes: that one only shows
/// while the beam is free, this one while it holds a canister.
fn spawn_prompts(mut commands: Commands, font: Res<UiFont>, views: Query<Entity, With<PlayerView>>) {
    let layout = HudLayout::for_split(views.iter().count() > 1);
    for camera in &views {
        commands.spawn((
            DespawnOnExit(GameState::Match),
            UiTargetCamera(camera),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                bottom: px(layout.prompt_bottom()),
                justify_content: JustifyContent::Center,
                ..default()
            },
            children![(CanisterPrompt, font.text("", ui::TEXT, CRYSTAL_COLOR))],
        ));
    }
}

/// While the view's ship's beam holds a canister: how full it is, and "Hold F to fill"
/// while the hold has crystals for it (with the button of the view's player), "filling"
/// while they go in, or where to take it.
fn update_prompt(
    config: Res<CanisterConfig>,
    labels: ButtonLabels,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(Entity, &ShipInput, &TractorBeam, &Cargo), Without<ShipInactive>>,
    canisters: Query<&Canister>,
    mut prompts: Query<(&mut Text, &ComputedUiTargetCamera), With<CanisterPrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let view = camera.get().and_then(|camera| views.get(camera).ok());
        let ship = view.and_then(|view| ships.get(view.ship).ok());
        let content = match ship.and_then(|ship| Some((ship, canisters.get(ship.2.target()?).ok()?))) {
            None => String::new(),
            Some(((entity, input, beam, cargo), canister)) => {
                let level = format!("CANISTER {:02.0}/{:02.0}", canister.units.floor(), config.capacity);
                let filling = filled_canister(input, beam).is_some();
                if canister.is_full(&config) {
                    format!("{level} FULL / TOW IT TO A TRANSPORT")
                } else if cargo.units == 0 {
                    format!("{level} / TOW IT TO A TRANSPORT")
                } else if filling {
                    format!("{level} / FILLING")
                } else {
                    let device =
                        controllers.iter().find(|(_, controlled)| controlled.0 == entity).map(|(device, _)| *device);
                    let deploy = device.map_or("F", |device| labels.label(device, "F", GamepadButton::South));
                    format!("{level} / HOLD {deploy} TO FILL")
                }
            }
        };
        if text.0 != content {
            text.0 = content;
        }
    }
}
