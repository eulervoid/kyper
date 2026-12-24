//! The gun's heat and its shots, on the turret models. Presentation only.
//!
//! - **Heat glow:** a ship's barrel glows like hot metal as the cannon heats up: nothing
//!   while it is cool, dull dark red close to overheating, bright orange-red the moment it
//!   overheats, cooling back through dark red over the lock (`Heat`). A faint red pool of
//!   light at the barrel goes with it while it is hot. A charge cannon's rails glow violet
//!   while it charges instead, a grenade launcher's barrel is warm after each shot,
//!   cooling as it loads the next, and a mining laser's emitter glows red while its beam
//!   is on (the beam itself is `crate::laser`). Each ship's barrel has its own material for this.
//! - **Muzzle flash:** every shot flashes at the muzzle for a few frames: a star of light
//!   pointing along the shot and a short pool of light, yellow for bolts, violet and bigger
//!   with the charge for charged shots, a big fiery one blowing out smoke for shells. Each
//!   turret model has its own barrel, so the flash sits at its weapon's `muzzle_offset`
//!   and the heat light over its barrel. The flash is a child of the shooter's turret, so it
//!   stays at the muzzle as the ship moves, and is drawn (and lights the field) only in the
//!   views that see the shooter.
//!
//! The flash goes with `ShotFired`, once per shot, not with sim messages or the projectile
//! being added, which a rollback repeats.

use bevy::{
    app::Propagate,
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;

use crate::GameState;
use crate::hit::{HitAssets, spawn_muzzle_smoke};
use crate::laser::LASER_AXIS_Z;
use crate::lighting::{LightPool, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::render::{SentryHead, TurretModel};
use crate::shot::ShotFired;

/// How long a muzzle flash lasts: about four frames.
const FLASH_SECS: f32 = 0.07;
/// The bolt's flash: the colour of its light (`PROJECTILE_LIGHT` in `render`), brighter.
const BOLT_FLASH_LIGHT: LightPool = LightPool {
    radius: 4.5,
    brightness: 3.0,
    color: LinearRgba::rgb(1.7, 1.15, 0.35),
};
const CHARGED_FLASH_LIGHT: LightPool = LightPool {
    radius: 4.5,
    brightness: 3.0,
    color: LinearRgba::rgb(1.2, 0.8, 1.9),
};
/// A shell's flash: propellant fire, wide and bright.
const SHELL_FLASH_LIGHT: LightPool = LightPool {
    radius: 7.0,
    brightness: 4.0,
    color: LinearRgba::rgb(1.9, 1.0, 0.3),
};
const ION_FLASH_LIGHT: LightPool = LightPool {
    radius: 5.5,
    brightness: 3.5,
    color: LinearRgba::rgb(0.5, 0.9, 2.0),
};
/// How much bigger a shell's flash star is than a bolt's.
const SHELL_FLASH_SIZE: f32 = 2.4;
/// Just above a sentry's barrel, in its head's frame.
const SENTRY_FLASH_Z: f32 = 0.25;

/// The heat glow's colours on the way from cold (0) to just overheated (1), roughly a
/// blackbody's: dark red, red, orange. HDR, so the hot end blooms.
const HEAT_GLOW: [(f32, LinearRgba); 5] = [
    (0.0, LinearRgba::rgb(0.0, 0.0, 0.0)),
    (0.25, LinearRgba::rgb(0.25, 0.01, 0.0)),
    (0.55, LinearRgba::rgb(0.8, 0.05, 0.0)),
    (0.8, LinearRgba::rgb(1.6, 0.25, 0.02)),
    (1.0, LinearRgba::rgb(2.4, 0.65, 0.08)),
];
/// How hot the barrel gets while the cannon fires: at the brink of overheating, a dull
/// dark red. Overheating makes it jump to 1.
const FIRING_GLOW_MAX: f32 = 0.3;
/// Below this heat the barrel shows nothing.
const FIRING_GLOW_FROM: f32 = 0.35;
/// What the paint darkens to as it heats, so the glow shows on it rather than washing
/// out to white: soot-dark metal.
const HOT_METAL_COLOR: LinearRgba = LinearRgba::rgb(0.04, 0.035, 0.03);
/// The mining laser's emitter while its beam is on.
const LASER_GLOW: LinearRgba = LinearRgba::rgb(2.2, 0.35, 0.2);
/// The charge cannon's barrel at a full charge.
const CHARGE_GLOW: LinearRgba = LinearRgba::rgb(1.6, 0.8, 3.0);
/// The ion cannon's spindle once it is ready to fire.
const ION_GLOW: LinearRgba = LinearRgba::rgb(0.5, 0.9, 2.4);
/// The pool of light at a red-hot barrel, at its hottest.
const HEAT_LIGHT: LightPool = LightPool {
    radius: 2.2,
    brightness: 0.8,
    color: LinearRgba::rgb(1.6, 0.25, 0.05),
};

/// Where a turret model's barrel is, in the turret's frame (`tools/cad/kyper_cad/turrets.py`).
struct BarrelLayout {
    /// Height of the muzzle flash: just above the barrel's top.
    flash_z: f32,
    /// The heat light, over the middle of the barrel.
    heat_light_at: Vec3,
}

fn barrel_layout(weapon: WeaponKind) -> BarrelLayout {
    match weapon {
        WeaponKind::MiningLaser => BarrelLayout {
            flash_z: LASER_AXIS_Z,
            heat_light_at: Vec3::new(0.0, 1.1, LASER_AXIS_Z),
        },
        WeaponKind::Cannon => BarrelLayout {
            flash_z: 0.25,
            heat_light_at: Vec3::new(0.0, 0.75, 0.25),
        },
        WeaponKind::ChargeCannon => BarrelLayout {
            flash_z: 0.25,
            heat_light_at: Vec3::new(0.0, 1.05, 0.25),
        },
        WeaponKind::GrenadeLauncher => BarrelLayout {
            flash_z: 0.4,
            heat_light_at: Vec3::new(0.0, 0.6, 0.42),
        },
        WeaponKind::IonCannon => BarrelLayout {
            flash_z: 0.42,
            heat_light_at: Vec3::new(0.0, 0.9, 0.42),
        },
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<FlashAssets>()
        .add_observer(flash_muzzle)
        .add_systems(Update, (heat_barrels, fade_muzzle_flashes));
}

/// A ship's barrel: its own copy of the turret paint, whose glow follows the gun.
#[derive(Component, Clone)]
pub struct Barrel {
    pub paint: Handle<SceneMaterial>,
    /// The paint's colour and glow when cold.
    pub cold_color: LinearRgba,
    pub cold_emissive: LinearRgba,
}

/// The pool of light at a hot barrel, a child of the turret model.
#[derive(Component)]
struct BarrelHeatLight;

/// The muzzle flash's star: one mesh, one material per kind.
#[derive(Resource)]
struct FlashAssets {
    star: Handle<Mesh>,
    bolt: Handle<SceneMaterial>,
    charged: Handle<SceneMaterial>,
    shell: Handle<SceneMaterial>,
    ion: Handle<SceneMaterial>,
}

impl FromWorld for FlashAssets {
    fn from_world(world: &mut World) -> Self {
        let star = world.resource_mut::<Assets<Mesh>>().add(flash_star());
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        // Two-sided: flipped flashes are mirrored.
        let mut glowing = |color: LinearRgba| {
            let base = StandardMaterial {
                base_color: color.into(),
                unlit: true,
                cull_mode: None,
                ..default()
            };
            materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
        };
        Self {
            star,
            bolt: glowing(LinearRgba::rgb(9.0, 5.5, 1.4)),
            charged: glowing(LinearRgba::rgb(5.0, 2.8, 9.0)),
            shell: glowing(LinearRgba::rgb(10.0, 4.0, 0.8)),
            ion: glowing(LinearRgba::rgb(2.0, 4.5, 11.0)),
        }
    }
}

/// A flat star around the muzzle (the origin) pointing along +Y: a long spike forward,
/// shorter ones out to the sides and a stub back into the barrel.
fn flash_star() -> Mesh {
    // (angle from +Y, length) of each spike, in turn around the star.
    const SPIKES: [(f32, f32); 8] = [
        (0.0, 1.1),
        (0.6, 0.55),
        (1.45, 0.35),
        (2.4, 0.2),
        (std::f32::consts::PI, 0.25),
        (-2.4, 0.2),
        (-1.45, 0.35),
        (-0.6, 0.55),
    ];
    const INNER_RADIUS: f32 = 0.16;
    let point = |angle: f32, length: f32| {
        (Rot2::radians(angle) * Vec2::Y * length)
            .extend(0.0)
            .to_array()
    };
    let mut positions = vec![[0.0, 0.0, 0.0]];
    for (index, &(angle, length)) in SPIKES.iter().enumerate() {
        let (next_angle, _) = SPIKES[(index + 1) % SPIKES.len()];
        // Halfway to the next spike, the long way round across ±π.
        let mut between = (angle + next_angle) / 2.0;
        if next_angle < angle {
            between += std::f32::consts::PI;
        }
        positions.push(point(angle, length));
        positions.push(point(between, INNER_RADIUS));
    }
    let rim = positions.len() as u32 - 1;
    // A fan around the centre; the rim counter-clockwise seen from above.
    let indices = (1..=rim)
        .flat_map(|vertex| [0, vertex, vertex % rim + 1])
        .collect();
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices))
}

/// A muzzle flash dying away from its peak.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct MuzzleFlash {
    scale: Vec3,
    brightness: f32,
    age: f32,
}

/// Flashes the muzzle of the shooter's turret (a ship's or a sentry's) for a new
/// projectile.
fn flash_muzzle(
    fired: On<ShotFired>,
    assets: Res<FlashAssets>,
    hit_assets: Res<HitAssets>,
    configs: WeaponConfigs,
    sentry_config: Res<SentryConfig>,
    projectiles: Query<(&Projectile, &Transform)>,
    shooters: Query<(&Children, &Propagate<RenderLayers>)>,
    turrets: Query<(Option<&TurretModel>, Has<SentryHead>)>,
    mut commands: Commands,
) {
    let Ok((projectile, transform)) = projectiles.get(fired.entity) else {
        return;
    };
    let Ok((children, Propagate(layers))) = shooters.get(projectile.shooter) else {
        return;
    };
    let turret = children.iter().find_map(|child| match turrets.get(child) {
        Ok((Some(TurretModel(weapon)), _)) => Some((
            child,
            configs.muzzle_offset(*weapon),
            barrel_layout(*weapon).flash_z,
        )),
        Ok((None, true)) => Some((child, sentry_config.muzzle_offset, SENTRY_FLASH_Z)),
        _ => None,
    });
    let Some((turret, muzzle_offset, flash_z)) = turret else {
        return;
    };
    let (material, light, size) = match projectile.kind {
        ProjectileKind::Bolt => (assets.bolt.clone(), BOLT_FLASH_LIGHT, 1.0),
        ProjectileKind::Charged { charge } => {
            let light = LightPool {
                radius: CHARGED_FLASH_LIGHT.radius * (1.0 + charge),
                ..CHARGED_FLASH_LIGHT
            };
            (assets.charged.clone(), light, 1.3 + 1.2 * charge)
        }
        ProjectileKind::Ion => (assets.ion.clone(), ION_FLASH_LIGHT, 1.6),
        // Both blow smoke out of the tube.
        ProjectileKind::Shell | ProjectileKind::Rocket | ProjectileKind::EmpRocket => {
            let direction = (transform.rotation * Vec3::Y).truncate();
            let at = transform.translation.truncate().extend(flash_z);
            let seed = fired.entity.to_bits() as u32;
            spawn_muzzle_smoke(
                &mut commands,
                &hit_assets,
                at,
                direction,
                seed,
                layers.clone(),
            );
            (assets.shell.clone(), SHELL_FLASH_LIGHT, SHELL_FLASH_SIZE)
        }
    };
    // Every flash a little different: longer or wider, flipped or not.
    let random = |shift: u32| {
        ((fired.entity.to_bits() as u32)
            .wrapping_mul(2654435761)
            .rotate_left(shift)
            % 1000) as f32
            / 1000.0
    };
    let flip = if random(3) < 0.5 { -1.0 } else { 1.0 };
    let scale = size * Vec3::new(flip * (0.8 + 0.4 * random(11)), 0.8 + 0.5 * random(19), 1.0);
    commands.entity(turret).with_child((
        Name::new("Muzzle flash"),
        MuzzleFlash {
            scale,
            brightness: light.brightness,
            age: 0.0,
        },
        Mesh3d(assets.star.clone()),
        MeshMaterial3d(material),
        light,
        Transform::from_xyz(0.0, muzzle_offset, flash_z).with_scale(scale),
        // The views that see the shooter, which it would inherit only later in the frame: its
        // light must not reach the others' views even for a frame.
        layers.clone(),
    ));
}

/// The flash shrinks and its light dies away, then it is gone.
fn fade_muzzle_flashes(
    time: Res<Time>,
    mut flashes: Query<(Entity, &mut MuzzleFlash, &mut Transform, &mut LightPool)>,
    mut commands: Commands,
) {
    for (entity, mut flash, mut transform, mut light) in &mut flashes {
        flash.age += time.delta_secs();
        let remaining = 1.0 - flash.age / FLASH_SECS;
        if remaining <= 0.0 {
            commands.entity(entity).despawn();
            continue;
        }
        transform.scale = flash.scale * Vec3::new(remaining.sqrt(), remaining, 1.0);
        light.brightness = flash.brightness * remaining * remaining;
    }
}

/// How hot the barrel looks, `0..=1`: nothing below `FIRING_GLOW_FROM` heat, up to
/// `FIRING_GLOW_MAX` at the brink of overheating; 1 when it overheats, cooling back to 0
/// over the lock.
fn barrel_heat(heat: Heat, tick: SimTick, config: &CannonConfig) -> f32 {
    match heat {
        Heat::Firing(level) => {
            ((level - FIRING_GLOW_FROM) / (1.0 - FIRING_GLOW_FROM)).clamp(0.0, 1.0)
                * FIRING_GLOW_MAX
        }
        Heat::Overheated { until_tick } => {
            let left =
                until_tick.saturating_sub(tick.0) as f32 / config.overheat_ticks.max(1) as f32;
            // Quickly out of the bright orange, a long while in dull red.
            left.clamp(0.0, 1.0).powf(1.5)
        }
    }
}

/// How hot a grenade launcher's barrel looks, `0..=1`: a dull red right after a shot,
/// cooling as it loads the next.
fn launcher_heat(next_fire_tick: u64, tick: SimTick, config: &GrenadeLauncherConfig) -> f32 {
    let left = next_fire_tick.saturating_sub(tick.0) as f32 / config.cooldown_ticks.max(1) as f32;
    left.clamp(0.0, 1.0).powi(2) * FIRING_GLOW_MAX
}

/// The glow of metal `heat` (`0..=1`) hot, along `HEAT_GLOW`.
fn heat_glow(heat: f32) -> LinearRgba {
    let upper = HEAT_GLOW
        .iter()
        .position(|&(at, _)| at >= heat)
        .unwrap_or(HEAT_GLOW.len() - 1)
        .max(1);
    let ((from_at, from), (to_at, to)) = (HEAT_GLOW[upper - 1], HEAT_GLOW[upper]);
    let blend = ((heat - from_at) / (to_at - from_at)).clamp(0.0, 1.0);
    from.mix(&to, blend)
}

/// Sets each barrel's glow from its ship's gun, and the light of a red-hot one.
fn heat_barrels(
    tick: Res<SimTick>,
    configs: WeaponConfigs,
    ships: Query<(&Weapons, &ShipInput, Has<ShipInactive>)>,
    barrels: Query<(Entity, &Barrel, &TurretModel, &ChildOf, Option<&Children>)>,
    mut heat_lights: Query<&mut LightPool, With<BarrelHeatLight>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    for (turret, barrel, TurretModel(shown), child_of, children) in &barrels {
        let Ok((weapons, input, inactive)) = ships.get(child_of.parent()) else {
            continue;
        };
        let (glow, heat) = match *weapons.active() {
            Weapon::MiningLaser(_) => {
                let on = !inactive && weapons.fires_mining_laser(input);
                (if on { LASER_GLOW } else { LinearRgba::NONE }, 0.0)
            }
            Weapon::Cannon(Cannon { heat, .. }) => {
                let heat = barrel_heat(heat, *tick, &configs.cannon);
                (heat_glow(heat), heat)
            }
            Weapon::ChargeCannon(ChargeCannon { charge, .. }) => {
                let level = match charge {
                    Charge::Idle => 0.0,
                    Charge::Charging { since_tick } => {
                        configs.charge_cannon.charge(since_tick, tick.0)
                    }
                };
                (CHARGE_GLOW * level, 0.0)
            }
            Weapon::GrenadeLauncher(GrenadeLauncher { next_fire_tick }) => {
                let heat = launcher_heat(next_fire_tick, *tick, &configs.grenade_launcher);
                (heat_glow(heat), heat)
            }
            // Builds up for the next shot.
            Weapon::IonCannon(IonCannon { next_fire_tick }) => {
                let left = next_fire_tick.saturating_sub(tick.0) as f32
                    / configs.ion_cannon.cooldown_ticks.max(1) as f32;
                let ready = 1.0 - left.clamp(0.0, 1.0);
                (ION_GLOW * ready.powi(2), 0.0)
            }
        };
        let emissive = barrel.cold_emissive + glow;
        // Fully dark by the time it is red: the glow is the colour.
        let color = barrel
            .cold_color
            .mix(&HOT_METAL_COLOR, (heat / FIRING_GLOW_MAX).min(1.0));
        // Only touch the material when the glow changes, so it isn't re-uploaded every frame.
        if materials.get(&barrel.paint).is_some_and(|paint| {
            paint.base.emissive != emissive || paint.base.base_color.to_linear() != color
        }) && let Some(mut paint) = materials.get_mut(&barrel.paint)
        {
            paint.base.emissive = emissive;
            paint.base.base_color = color.into();
        }

        // Only red-hot metal casts light: the overheated part of the curve.
        let brightness =
            HEAT_LIGHT.brightness * ((heat - FIRING_GLOW_MAX) / (1.0 - FIRING_GLOW_MAX)).max(0.0);
        let light = children
            .into_iter()
            .flatten()
            .find_map(|&child| heat_lights.get(child).ok().map(|_| child));
        match light.and_then(|light| heat_lights.get_mut(light).ok()) {
            Some(mut light) => {
                if light.brightness != brightness {
                    light.brightness = brightness;
                }
            }
            None => {
                commands.entity(turret).with_child((
                    Name::new("Barrel heat light"),
                    BarrelHeatLight,
                    LightPool {
                        brightness,
                        ..HEAT_LIGHT
                    },
                    Transform::from_translation(barrel_layout(*shown).heat_light_at),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_barrel_is_cold_at_low_heat_and_hottest_when_it_overheats() {
        let config = CannonConfig::default();
        let tick = SimTick(1000);
        assert_eq!(barrel_heat(Heat::Firing(0.3), tick, &config), 0.0);
        let brink = barrel_heat(Heat::Firing(0.99), tick, &config);
        assert!(
            brink > 0.2 && brink <= FIRING_GLOW_MAX,
            "dull red at the brink: {brink}"
        );
        let overheated = Heat::Overheated {
            until_tick: tick.0 + config.overheat_ticks as u64,
        };
        assert_eq!(barrel_heat(overheated, tick, &config), 1.0);
        let cooled = Heat::Overheated { until_tick: tick.0 };
        assert_eq!(
            barrel_heat(cooled, tick, &config),
            0.0,
            "cold again as the lock ends"
        );
    }

    #[test]
    fn the_heat_glow_goes_from_black_through_red_to_orange() {
        assert_eq!(heat_glow(0.0), LinearRgba::BLACK);
        let dull = heat_glow(FIRING_GLOW_MAX);
        assert!(
            dull.red > 5.0 * dull.green && dull.red < 1.0,
            "dull dark red: {dull:?}"
        );
        let hot = heat_glow(1.0);
        assert!(
            hot.red > 2.0 && hot.green > 0.25 * hot.red,
            "bright orange: {hot:?}"
        );
    }
}
