//! Shield effects: a brief shimmer around a ship when its shield takes a hit, a burst
//! when it breaks. Presentation only.
//!
//! Triggered by the replicated `Shield` state, not by the sim's `ShieldBroken` message,
//! which can be emitted again during a rollback. The charge last shown is kept per ship,
//! so a rollback that replays to the same charge shows nothing new.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::ViewedShip;
use crate::lighting::{GlowMaterial, LightFieldTextures};
use crate::render::{RevealAll, seen_locally};

/// Above the hull and turret.
const SHIELD_Z: f32 = 0.5;
/// Ring radius around the ship (m); the hull reaches out to about 1 m.
const SHIELD_RADIUS: f32 = 1.3;
const SHIMMER_SECS: f32 = 0.25;
const SHIMMER_COLOR: LinearRgba = LinearRgba::rgb(0.6, 1.6, 2.4);
const BURST_SECS: f32 = 0.5;
/// How far the burst ring expands, relative to the shield radius.
const BURST_GROWTH: f32 = 2.5;
const BURST_COLOR: LinearRgba = LinearRgba::rgb(2.0, 5.0, 8.0);

pub fn plugin(app: &mut App) {
    app.init_resource::<ShieldAssets>()
        .add_message::<ShieldImpact>()
        .add_systems(Update, (detect_shield_impacts, show_shield_impacts, fade_shield_effects).chain());
}

/// A visible change of a ship's shield, derived from its replicated state.
#[derive(Message, Clone, Copy, Debug)]
pub enum ShieldImpact {
    Hit { ship: Entity },
    Break { ship: Entity },
}

/// The shield charge the client last showed for a ship.
#[derive(Component)]
struct ShownCharge(f32);

#[derive(Resource)]
struct ShieldAssets {
    ring: Handle<Mesh>,
}

impl FromWorld for ShieldAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self {
            ring: meshes.add(Annulus::new(0.88, 1.0).mesh().resolution(48)),
        }
    }
}

/// A ring around a ship that fades out (and, for a burst, grows) over `duration`.
/// A child of the ship, so it follows it and is hidden with it.
#[derive(Component)]
struct ShieldEffect {
    material: Handle<GlowMaterial>,
    color: LinearRgba,
    age: f32,
    duration: f32,
    growth: f32,
}

fn detect_shield_impacts(
    mut ships: Query<(Entity, &Shield, Option<&mut ShownCharge>), Changed<Shield>>,
    mut impacts: MessageWriter<ShieldImpact>,
    mut commands: Commands,
) {
    for (ship, shield, shown) in &mut ships {
        let Some(mut shown) = shown else {
            commands.entity(ship).insert(ShownCharge(shield.charge));
            continue;
        };
        if shield.charge < shown.0 {
            impacts.write(if shield.is_broken() {
                ShieldImpact::Break { ship }
            } else {
                ShieldImpact::Hit { ship }
            });
        }
        shown.0 = shield.charge;
    }
}

/// Only for ships the local player sees: a shimmer never reveals a ship (PLAN §7.4).
fn show_shield_impacts(
    mut impacts: MessageReader<ShieldImpact>,
    reveal: Res<RevealAll>,
    local: Option<Single<(Entity, &Sight), With<ViewedShip>>>,
    assets: Res<ShieldAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    let local = local.map(|single| single.into_inner());
    for impact in impacts.read() {
        let (ship, color, duration, growth) = match *impact {
            ShieldImpact::Hit { ship } => (ship, SHIMMER_COLOR, SHIMMER_SECS, 1.0),
            ShieldImpact::Break { ship } => (ship, BURST_COLOR, BURST_SECS, BURST_GROWTH),
        };
        if !seen_locally(&reveal, local, ship) {
            continue;
        }
        let material = materials.add(GlowMaterial::new(&textures, color.into(), Color::BLACK, Color::BLACK));
        let effect = commands
            .spawn((
                Name::new("Shield effect"),
                ShieldEffect { material: material.clone(), color, age: 0.0, duration, growth },
                Mesh3d(assets.ring.clone()),
                MeshMaterial3d(material),
                Transform::from_xyz(0.0, 0.0, SHIELD_Z).with_scale(Vec3::splat(SHIELD_RADIUS)),
            ))
            .id();
        commands.entity(ship).add_child(effect);
    }
}

fn fade_shield_effects(
    time: Res<Time>,
    mut effects: Query<(Entity, &mut ShieldEffect, &mut Transform)>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut effect, mut transform) in &mut effects {
        effect.age += time.delta_secs();
        let progress = effect.age / effect.duration;
        if progress >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let expansion = 1.0 - (1.0 - progress).powi(3);
        let scale = SHIELD_RADIUS * (1.0 + (effect.growth - 1.0) * expansion);
        transform.scale = Vec3::new(scale, scale, 1.0);
        if let Some(mut material) = materials.get_mut(&effect.material) {
            material.set_unlit_color(effect.color * (1.0 - progress).powi(2));
        }
    }
}

