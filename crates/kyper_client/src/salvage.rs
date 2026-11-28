//! Derelicts and salvaging: placeholder hull meshes, a blinking marker on every sealed
//! hatch (dark once spent), a progress ring around each hatch a local ship salvages, and
//! each view's prompt. Derelicts are always visible, like asteroids.

use std::f32::consts::{FRAC_PI_2, TAU};

use avian2d::prelude::Position;
use bevy::prelude::*;
use kyper_sim::{prelude::*, salvage::sealed_spot_in_range};

use crate::lighting::{LightFieldTextures, LitMaterial, StarShadow};
use crate::render::extruded_polygon;
use crate::roster::{InputDevice, Roster};
use crate::ui::{self, UiFont};
use crate::camera::PlayerView;
use crate::hud::HudLayout;
use crate::{GameState, LocalShip, LocalShips};

const MARKER_COLOR: Color = Color::srgb(0.5, 1.0, 0.6);
/// Radius of the progress ring around a hatch being salvaged.
const RING_RADIUS: f32 = 0.9;

pub fn plugin(app: &mut App) {
    app.init_resource::<SalvageAssets>()
        .add_observer(add_derelict_visuals)
        .add_systems(OnEnter(GameState::Match), spawn_prompts.after(crate::start_match))
        .add_systems(Update, update_spot_markers)
        .add_systems(Update, (draw_progress_ring, update_prompt).run_if(in_state(GameState::Match)));
}

#[derive(Resource)]
struct SalvageAssets {
    wreck: Handle<LitMaterial>,
    satellite: Handle<LitMaterial>,
    marker: Handle<Mesh>,
    sealed: Handle<StandardMaterial>,
    spent: Handle<LitMaterial>,
}

impl FromWorld for SalvageAssets {
    fn from_world(world: &mut World) -> Self {
        let textures = world.resource::<LightFieldTextures>().clone();
        let mut lit = world.resource_mut::<Assets<LitMaterial>>();
        let wreck = lit.add(LitMaterial::new(&textures, Color::srgb(0.42, 0.36, 0.32), LinearRgba::BLACK, StarShadow::SurfaceHeight));
        let satellite = lit.add(LitMaterial::new(&textures, Color::srgb(0.75, 0.65, 0.35), LinearRgba::BLACK, StarShadow::SurfaceHeight));
        let spent = lit.add(LitMaterial::new(&textures, Color::srgb(0.12, 0.12, 0.12), LinearRgba::BLACK, StarShadow::SurfaceHeight));
        let marker = world.resource_mut::<Assets<Mesh>>().add(Sphere::new(0.18).mesh().ico(1).unwrap());
        let sealed = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: MARKER_COLOR,
            emissive: MARKER_COLOR.to_linear() * 2.0,
            unlit: true,
            ..default()
        });
        Self { wreck, satellite, marker, sealed, spent }
    }
}

/// The marker on top of a derelict's hatch, by index into `Derelict::spots`.
#[derive(Component)]
struct SpotMarker(usize);

fn add_derelict_visuals(
    add: On<Add<Derelict>>,
    derelicts: Query<&Derelict>,
    assets: Res<SalvageAssets>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok(derelict) = derelicts.get(add.entity) else {
        return;
    };
    let kind = derelict.kind;
    let material = match kind {
        DerelictKind::Wreck => assets.wreck.clone(),
        DerelictKind::Satellite => assets.satellite.clone(),
    };
    let mesh = meshes.add(extruded_polygon(kind.outline(), kind.height()));
    commands.entity(add.entity).insert((Mesh3d(mesh), MeshMaterial3d(material)));
    for (index, spot) in derelict.spots.iter().enumerate() {
        commands.entity(add.entity).with_child((
            SpotMarker(index),
            Mesh3d(assets.marker.clone()),
            // Starts glowing; `update_spot_markers` darkens it once spent.
            MeshMaterial3d(assets.sealed.clone()),
            Transform::from_translation(spot.offset.extend(kind.height() * 0.5 + 0.1)),
        ));
    }
}

/// Sealed hatches blink. Once spent, a marker goes dark for good: it swaps its glowing
/// material for a dull one, which also takes it out of this query.
fn update_spot_markers(
    time: Res<Time>,
    assets: Res<SalvageAssets>,
    derelicts: Query<(&Derelict, &Children)>,
    mut glowing: Query<(&SpotMarker, &mut Visibility), With<MeshMaterial3d<StandardMaterial>>>,
    mut commands: Commands,
) {
    let blink_on = time.elapsed_secs().fract() < 0.5;
    for (derelict, children) in &derelicts {
        for &child in children {
            let Ok((SpotMarker(index), mut visibility)) = glowing.get_mut(child) else {
                continue;
            };
            match derelict.spots.get(*index).map(|spot| spot.state) {
                Some(SpotState::Sealed) => {
                    visibility.set_if_neq(if blink_on { Visibility::Inherited } else { Visibility::Hidden });
                }
                Some(SpotState::Spent) | None => {
                    *visibility = Visibility::Inherited;
                    commands
                        .entity(child)
                        .remove::<MeshMaterial3d<StandardMaterial>>()
                        .insert(MeshMaterial3d(assets.spent.clone()));
                }
            }
        }
    }
}

/// A ring around each hatch a local ship is salvaging, filling up as it works.
fn draw_progress_ring(
    tick: Res<SimTick>,
    config: Res<SalvageConfig>,
    ships: Query<&Salvage, With<LocalShip>>,
    derelicts: Query<(&Derelict, &Children)>,
    markers: Query<(&SpotMarker, &GlobalTransform)>,
    mut gizmos: Gizmos,
) {
    for salvage in &ships {
        let Salvage::Working { body, spot, done_tick } = *salvage else {
            continue;
        };
        let Ok((derelict, children)) = derelicts.get(body) else {
            continue;
        };
        let Some(center) = children
            .iter()
            .filter_map(|child| markers.get(child).ok())
            .find(|(SpotMarker(index), _)| *index == spot)
            .map(|(_, transform)| transform.translation())
        else {
            continue;
        };
        let total = config.salvage_ticks(derelict.kind).max(1) as f32;
        let progress = (1.0 - done_tick.saturating_sub(tick.0) as f32 / total).clamp(0.0, 1.0);
        gizmos.circle(Isometry3d::from_translation(center), RING_RADIUS, ui::RULE).resolution(48);
        // Grows clockwise from the top. `arc_3d` lies in the XZ plane and sweeps
        // counter-clockwise from +X: tilt it into the screen plane and start it so it ends
        // at the top.
        let start = FRAC_PI_2 - progress * TAU;
        let rotation = Quat::from_rotation_z(start) * Quat::from_rotation_x(FRAC_PI_2);
        gizmos
            .arc_3d(progress * TAU, RING_RADIUS, Isometry3d::new(center, rotation), MARKER_COLOR)
            .resolution(48);
    }
}

#[derive(Component)]
struct SalvagePrompt;

/// One prompt per view, above its HUD.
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
            children![(SalvagePrompt, font.text("", ui::TEXT, MARKER_COLOR))],
        ));
    }
}

/// "Hold A to salvage" next to a sealed hatch, with the button of the view's player.
fn update_prompt(
    config: Res<SalvageConfig>,
    roster: Res<Roster>,
    local_ships: Res<LocalShips>,
    views: Query<&PlayerView>,
    ships: Query<(Entity, &Position, &Salvage), Without<ShipInactive>>,
    derelicts: Query<(Entity, &Derelict, &Position, &avian2d::prelude::Rotation)>,
    mut prompts: Query<(&mut Text, &ComputedUiTargetCamera), With<SalvagePrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let view = camera.get().and_then(|camera| views.get(camera).ok());
        let ship = view.and_then(|view| ships.get(view.ship).ok());
        let content = prompt_text(&config, &roster, &local_ships, ship, &derelicts);
        if text.0 != content {
            text.0 = content;
        }
    }
}

fn prompt_text(
    config: &SalvageConfig,
    roster: &Roster,
    local_ships: &LocalShips,
    ship: Option<(Entity, &Position, &Salvage)>,
    derelicts: &Query<(Entity, &Derelict, &Position, &avian2d::prelude::Rotation)>,
) -> String {
    match ship {
        None => String::new(),
        Some((_, _, Salvage::Working { .. })) => "SALVAGING".to_string(),
        Some((entity, position, Salvage::Idle)) => {
            if sealed_spot_in_range(derelicts.iter(), position.0, config.range).is_some() {
                let device = local_ships
                    .0
                    .iter()
                    .position(|&local| local == entity)
                    .and_then(|index| roster.local_devices().nth(index));
                let button = match device {
                    Some(InputDevice::KeyboardMouse) => "F",
                    Some(InputDevice::Gamepad(_)) | None => "A",
                };
                format!("HOLD {button} TO SALVAGE")
            } else {
                String::new()
            }
        }
    }
}
