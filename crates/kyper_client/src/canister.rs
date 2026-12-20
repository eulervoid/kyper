//! Canisters: their model (see `models`), whose window shows how full they are and whose
//! signal lamps blink by their state, and each view's prompt while its ship's beam holds
//! one.
//!
//! The lamps make a canister easy to spot once it is seen, but don't expose it: like
//! everything else it is drawn only in the views whose player sees it (PLAN §7.3), so
//! a canister in a rock's shadow stays hidden.

use avian2d::prelude::{Position, SpatialQuery};
use bevy::prelude::*;
use kyper_sim::canister::canister_transfer;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::button_labels::ButtonLabels;
use crate::camera::PlayerView;
use crate::hud::{HudLayout, HudNotice};
use crate::input::{ControlledShip, DeployPressed};
use crate::lighting::SceneMaterial;
use crate::models::{CanisterSignal, Model, ModelLamp, Models};
use crate::render::CRYSTAL_COLOR;
use crate::roster::InputDevice;
use crate::ui::{self, UiFont};

pub fn plugin(app: &mut App) {
    app.add_observer(add_canister_visuals)
        .add_systems(
            OnEnter(GameState::Match),
            spawn_prompts.after(crate::start_match),
        )
        .add_systems(Update, show_signals)
        .add_systems(
            Update,
            (update_prompt, explain_refused_deploys).run_if(in_state(GameState::Match)),
        );
}

/// The canister's orange bands.
const REFUSED_DEPLOY_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);

/// A deploy press that does nothing says why in the HUD, by the sim's own rule
/// ([`deploy_spot`]).
fn explain_refused_deploys(
    mut presses: MessageReader<DeployPressed>,
    mut notices: MessageWriter<HudNotice>,
    tick: Res<SimTick>,
    config: Res<CanisterConfig>,
    spatial: SpatialQuery,
    ships: Query<(&Position, &Turret, &CanisterDeployer), Without<ShipInactive>>,
    asteroids: Query<(), With<Asteroid>>,
) {
    for press in presses.read() {
        let Ok((position, turret, deployer)) = ships.get(press.ship) else {
            continue;
        };
        let refusal = deploy_spot(
            &config,
            tick.0,
            &spatial,
            press.ship,
            position.0,
            turret,
            deployer,
            |entity| asteroids.contains(entity),
        )
        .err();
        let text = match refusal {
            None => continue,
            Some(DeployRefusal::NoneLeft) => "NO CANISTERS LEFT".to_string(),
            Some(DeployRefusal::CoolingDown) => "CANISTER NOT READY YET".to_string(),
            Some(DeployRefusal::NoRockInReach) => format!(
                "AIM AT A ROCK WITHIN {:.0} M TO DEPLOY A CANISTER",
                config.deploy_range
            ),
        };
        notices.write(HudNotice {
            ship: press.ship,
            text,
            color: REFUSED_DEPLOY_COLOR,
        });
    }
}

fn add_canister_visuals(add: On<Add<Canister>>, models: Res<Models>, mut commands: Commands) {
    models.insert_visuals(Model::Canister, &mut commands.entity(add.entity), None);
}

/// Switches each canister's signal lamps to the look for its state.
fn show_signals(
    config: Res<CanisterConfig>,
    models: Res<Models>,
    canisters: Query<(&Canister, &Children)>,
    mut lamps: Query<&mut MeshMaterial3d<SceneMaterial>, With<ModelLamp>>,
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
fn spawn_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    views: Query<Entity, With<PlayerView>>,
) {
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

/// While the view's ship's beam holds a canister: how full it is, and which buttons fill
/// it from the hold or empty it into the hold (with the buttons of the view's player),
/// "filling" or "emptying" while crystals move, or where to take it.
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
        let content = match ship
            .and_then(|ship| Some((ship, canisters.get(ship.2.target()?).ok()?)))
        {
            None => String::new(),
            Some(((entity, input, beam, hold), canister)) => {
                let level = format!(
                    "CANISTER {:02.0}/{:02.0}",
                    canister.units.floor(),
                    config.capacity
                );
                let can_fill = hold.crystals() > 0 && canister.has_room(&config);
                let can_empty = canister.units >= 1.0 && hold.room_for_crystals(&hold_config) > 0;
                let device = controllers
                    .iter()
                    .find(|(_, controlled)| controlled.0 == entity)
                    .map(|(device, _)| *device);
                let button =
                    |key, button| device.map_or(key, |device| labels.label(device, key, button));
                let fill = format!("{} FILL", button("3", GamepadButton::DPadUp));
                let empty = format!("{} EMPTY", button("4", GamepadButton::DPadDown));
                match (
                    canister_transfer(input, beam).map(|(_, transfer)| transfer),
                    can_fill,
                    can_empty,
                ) {
                    (Some(CanisterTransfer::Fill), true, _) => format!("{level} / FILLING"),
                    (Some(CanisterTransfer::Empty), _, true) => format!("{level} / EMPTYING"),
                    (_, true, true) => format!("{level} / HOLD {fill} / {empty}"),
                    (_, true, false) => format!("{level} / HOLD {fill}"),
                    (_, false, true) => format!("{level} / HOLD {empty} / TOW IT TO A TRANSPORT"),
                    (_, false, false) => format!("{level} / TOW IT TO A TRANSPORT"),
                }
            }
        };
        if text.0 != content {
            text.0 = content;
        }
    }
}
