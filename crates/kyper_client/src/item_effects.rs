//! Items at work on the ship that uses them (PLAN §3.4). Presentation only.
//!
//! While a ship uses an item (`ItemUse::Using`), an effect on it follows that state and ends
//! with it, whatever ended it ([`UseGlow`]): a shield charge fills the shield's bubble
//! (`crate::shield`), a repair kit runs a bright green seam up and down the hull and stitches
//! small crosses into it, unlike any spark or shield. When the item takes effect,
//! [`ItemTookEffect`] tells once, and a clear finish shows: the bubble flashes, or the seam
//! splits and wipes over the hull while crosses fly off all round it.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;
use lightyear::prelude::ConfirmedHistory;

use crate::confirmed::confirmed_state;
use crate::explosion::{ExpiresAfter, FadingFlash};
use crate::glimpse::shines_by_itself;
use crate::lighting::{
    LightPool, SceneBuffers, SceneMaterial, SightFog, additive_glow, scene_material,
};
use crate::random::decoration_random;

/// How quickly (1/s) an effect fades in and out with the item's use.
const EASE_RATE: f32 = 6.0;

const REPAIR_COLOR: LinearRgba = LinearRgba::rgb(0.5, 5.0, 1.4);
const REPAIR_LIGHT: LightPool = LightPool {
    radius: 5.0,
    brightness: 0.0,
    color: LinearRgba::rgb(0.3, 1.8, 0.6),
};
const REPAIR_LIGHT_BRIGHTNESS: f32 = 0.6;
/// Height (m) of the repair over the hull and turret.
const REPAIR_Z: f32 = 0.6;
/// Half the seam's length (m) along the hull, and how far it reaches past its sides.
const SEAM_HALF_LENGTH: f32 = 0.4;
const SEAM_OVERHANG: f32 = 0.5;
/// How often the seam runs over the whole hull during one use.
const SEAM_RUNS: f32 = 3.0;
/// Crosses a second, how long (s) each shows, and their size (m).
const CROSSES_HZ: f32 = 16.0;
const CROSS_SECS: f32 = 0.45;
const CROSS_SIZE: f32 = 0.35;
/// The finish: how long (s) it takes, and the crosses that fly off and how fast (m/s).
const FINISH_SECS: f32 = 0.6;
const FINISH_CROSSES: u32 = 10;
const FINISH_CROSS_SPEED: f32 = 2.2;
const FINISH_FLASH: f32 = 2.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<RepairAssets>()
        .add_message::<ItemTookEffect>()
        .add_systems(
            Update,
            (
                detect_item_effects,
                show_repairs,
                finish_repairs,
                wipe_seams,
                move_crosses,
            )
                .chain(),
        );
}

/// An item a ship used taking effect, once per item. Not when its use was cancelled.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct ItemTookEffect {
    pub ship: Entity,
    pub kind: ItemKind,
}

/// The item use the client last saw a ship in, and how many of the item it had then.
#[derive(Component, Clone, Copy, PartialEq)]
pub(crate) struct SeenItemUse {
    item_use: ItemUse,
    count: u32,
}

/// A use that ended took effect if it used the item up: leaving play cancels it and keeps
/// the item, and one thrown out of the hold meanwhile was gone before. Of a rival, whose hold a
/// client doesn't know, every use that ended in play counts.
pub(crate) fn detect_item_effects(
    mut ships: Query<(
        Entity,
        (&ItemUse, Option<&ConfirmedHistory<ItemUse>>),
        Option<(&Hold, Option<&ConfirmedHistory<Hold>>)>,
        (Has<ShipInactive>, Option<&ConfirmedHistory<ShipInactive>>),
        Option<&mut SeenItemUse>,
    )>,
    mut effects: MessageWriter<ItemTookEffect>,
    mut commands: Commands,
) {
    for (ship, item_use, hold, inactive, seen) in &mut ships {
        let Some(&item_use) = confirmed_state(item_use.0, item_use.1) else {
            continue;
        };
        let hold = match hold {
            Some((hold, confirmed)) => match confirmed_state(hold, confirmed) {
                Some(hold) => Some(hold),
                None => continue,
            },
            None => None,
        };
        // A ship that is destroyed spills its hold, which would look like using it up.
        let inactive = inactive.0
            || inactive
                .1
                .is_some_and(|confirmed| confirmed.newest_present().is_some());
        let now = SeenItemUse {
            item_use,
            count: match item_use {
                ItemUse::Idle => 0,
                ItemUse::Using { kind, .. } => hold.map_or(0, |hold| hold.count(kind)),
            },
        };
        let Some(mut seen) = seen else {
            commands.entity(ship).insert(now);
            continue;
        };
        if let ItemUse::Using { kind, .. } = seen.item_use
            && item_use != seen.item_use
            && hold.is_none_or(|hold| hold.count(kind) < seen.count)
            && !inactive
        {
            effects.write(ItemTookEffect { ship, kind });
        }
        seen.set_if_neq(now);
    }
}

/// How an effect shows that lasts as long as an item's use: it eases in, follows the use, and
/// eases out where it was when the use ends.
#[derive(Default)]
pub(crate) struct UseGlow {
    /// How strongly it shows (0..1).
    pub level: f32,
    /// How far the use is (0..1).
    pub progress: f32,
}

impl UseGlow {
    /// Follows a ship's use of `kind`, `delta` (s) later. From the predicted state, so it
    /// starts at once: a correction only moves it.
    pub fn follow(
        &mut self,
        item_use: Option<&ItemUse>,
        kind: ItemKind,
        tick: &SimTick,
        config: &ItemConfig,
        delta: f32,
    ) {
        let step = EASE_RATE * delta;
        match item_use {
            Some(ItemUse::Using {
                kind: used,
                done_tick,
            }) if *used == kind => {
                let left = done_tick.saturating_sub(tick.0) as f32
                    / config.ticks_to_use(kind).max(1) as f32;
                self.progress = (1.0 - left).clamp(0.0, 1.0);
                self.level = (self.level + step).min(1.0);
            }
            _ => self.level = (self.level - step).max(0.0),
        }
    }

    pub fn shows(&self) -> bool {
        self.level > 0.0
    }
}

#[derive(Resource)]
struct RepairAssets {
    /// Across x from -1 to 1 and along y from -1 to 1, brightest along the middle.
    seam: Handle<Mesh>,
    /// 1 m across.
    cross: Handle<Mesh>,
    material: Handle<SceneMaterial>,
}

impl FromWorld for RepairAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let material = world
            .resource_mut::<Assets<SceneMaterial>>()
            .add(scene_material(
                &scene_buffers,
                additive_glow(REPAIR_COLOR),
                SightFog::Covered,
            ));
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self {
            seam: meshes.add(seam_mesh()),
            cross: meshes.add(cross_mesh()),
            material,
        }
    }
}

/// A repair under way, on the ship.
#[derive(Component)]
struct Repair {
    /// The seam, a child of the ship.
    seam: Entity,
    glow: UseGlow,
}

/// Part of a repair's finish: a seam wiping from `from` to `to` (y, m) over the hull.
#[derive(Component)]
struct SeamWipe {
    from: f32,
    to: f32,
    age: f32,
}

/// A small cross that swells and shrinks away as it drifts, in the ship's frame.
#[derive(Component)]
struct RepairCross {
    velocity: Vec2,
    size: f32,
    age: f32,
    secs: f32,
}

/// Runs the seam over a ship while it uses a repair kit, and stitches crosses into the hull.
#[allow(clippy::too_many_arguments)]
fn show_repairs(
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<ItemConfig>,
    assets: Res<RepairAssets>,
    mut ships: Query<(Entity, &ItemUse, &ShipStats, Option<&mut Repair>)>,
    mut seams: Query<(&mut Transform, &mut LightPool)>,
    mut random_state: Local<u32>,
    mut commands: Commands,
) {
    let delta = time.delta_secs();
    let mut random = decoration_random(*random_state | 1);
    for (ship, item_use, stats, repair) in &mut ships {
        let repairing = matches!(
            item_use,
            ItemUse::Using {
                kind: ItemKind::RepairKit,
                ..
            }
        );
        let Some(mut repair) = repair else {
            if repairing {
                let seam = commands
                    .spawn((
                        Name::new("Repair seam"),
                        Mesh3d(assets.seam.clone()),
                        MeshMaterial3d(assets.material.clone()),
                        Transform::from_scale(Vec3::ZERO),
                        REPAIR_LIGHT,
                        shines_by_itself(),
                        ChildOf(ship),
                    ))
                    .id();
                commands.entity(ship).insert(Repair {
                    seam,
                    glow: UseGlow::default(),
                });
            }
            continue;
        };
        repair
            .glow
            .follow(Some(item_use), ItemKind::RepairKit, &tick, &config, delta);
        if !repair.glow.shows() && !repairing {
            commands.entity(repair.seam).despawn();
            commands.entity(ship).remove::<Repair>();
            continue;
        }
        let hull = stats.bounds();
        if let Ok((mut transform, mut light)) = seams.get_mut(repair.seam) {
            // Up and down the hull, slower at its ends.
            let run = repair.glow.progress * SEAM_RUNS * std::f32::consts::PI;
            let y = hull.min.y.lerp(hull.max.y, 0.5 - 0.5 * run.cos());
            *transform = seam_at(&hull, y, repair.glow.level);
            light.brightness = REPAIR_LIGHT_BRIGHTNESS * repair.glow.level;
        }
        if repairing && random() < CROSSES_HZ * delta {
            let at = hull.center()
                + Vec2::new(random() - 0.5, random() - 0.5) * (hull.size() + Vec2::splat(0.3));
            let cross = RepairCross {
                velocity: Vec2::ZERO,
                size: CROSS_SIZE * (0.7 + 0.6 * random()),
                age: 0.0,
                secs: CROSS_SECS,
            };
            spawn_cross(&mut commands, &assets, ship, at, cross);
        }
    }
    *random_state = (random() * u32::MAX as f32) as u32;
}

/// The seam across a `hull` at `y`, as thick as `level` (0..1).
fn seam_at(hull: &Rect, y: f32, level: f32) -> Transform {
    Transform::from_xyz(hull.center().x, y, REPAIR_Z).with_scale(Vec3::new(
        hull.half_size().x + SEAM_OVERHANG,
        SEAM_HALF_LENGTH * level,
        1.0,
    ))
}

fn spawn_cross(
    commands: &mut Commands,
    assets: &RepairAssets,
    ship: Entity,
    at: Vec2,
    cross: RepairCross,
) {
    commands.spawn((
        Name::new("Repair cross"),
        Mesh3d(assets.cross.clone()),
        MeshMaterial3d(assets.material.clone()),
        Transform::from_translation(at.extend(REPAIR_Z)).with_scale(Vec3::ZERO),
        ExpiresAfter(Timer::from_seconds(cross.secs, TimerMode::Once)),
        cross,
        shines_by_itself(),
        ChildOf(ship),
    ));
}

/// Two seams wipe from the hull's middle over bow and stern, crosses fly off all round and
/// the ship flashes green.
fn finish_repairs(
    mut effects: MessageReader<ItemTookEffect>,
    ships: Query<&ShipStats>,
    assets: Res<RepairAssets>,
    mut commands: Commands,
) {
    for effect in effects.read() {
        let ItemTookEffect {
            ship,
            kind: ItemKind::RepairKit,
        } = *effect
        else {
            continue;
        };
        let Ok(stats) = ships.get(ship) else {
            continue;
        };
        let hull = stats.bounds();
        let middle = hull.center().y;
        for to in [hull.max.y + SEAM_HALF_LENGTH, hull.min.y - SEAM_HALF_LENGTH] {
            commands.spawn((
                Name::new("Repair finish"),
                SeamWipe {
                    from: middle,
                    to,
                    age: 0.0,
                },
                Mesh3d(assets.seam.clone()),
                MeshMaterial3d(assets.material.clone()),
                seam_at(&hull, middle, 1.0),
                ExpiresAfter(Timer::from_seconds(FINISH_SECS, TimerMode::Once)),
                shines_by_itself(),
                ChildOf(ship),
            ));
        }
        for index in 0..FINISH_CROSSES {
            let angle = std::f32::consts::TAU * index as f32 / FINISH_CROSSES as f32;
            let outward = Vec2::from_angle(angle);
            let cross = RepairCross {
                velocity: outward * FINISH_CROSS_SPEED,
                size: CROSS_SIZE * 1.3,
                age: 0.0,
                secs: FINISH_SECS,
            };
            let at = hull.center() + outward * hull.half_size();
            spawn_cross(&mut commands, &assets, ship, at, cross);
        }
        commands.spawn((
            Name::new("Repair flash"),
            LightPool {
                brightness: FINISH_FLASH,
                ..REPAIR_LIGHT
            },
            FadingFlash {
                peak: FINISH_FLASH,
                age: 0.0,
                duration: FINISH_SECS,
            },
            Transform::from_xyz(0.0, 0.0, REPAIR_Z),
            ExpiresAfter(Timer::from_seconds(FINISH_SECS, TimerMode::Once)),
            ChildOf(ship),
        ));
    }
}

fn wipe_seams(time: Res<Time>, mut wipes: Query<(&mut SeamWipe, &mut Transform)>) {
    for (mut wipe, mut transform) in &mut wipes {
        wipe.age += time.delta_secs();
        let progress = (wipe.age / FINISH_SECS).min(1.0);
        transform.translation.y = wipe.from.lerp(wipe.to, progress);
        transform.scale.y = SEAM_HALF_LENGTH * 1.4 * (1.0 - progress.powi(3));
    }
}

fn move_crosses(time: Res<Time>, mut crosses: Query<(&mut RepairCross, &mut Transform)>) {
    let delta = time.delta_secs();
    for (mut cross, mut transform) in &mut crosses {
        cross.age += delta;
        let progress = (cross.age / cross.secs).min(1.0);
        transform.translation += (cross.velocity * delta).extend(0.0);
        // Quickly there, slowly gone.
        let swell = (progress.sqrt() * std::f32::consts::PI).sin();
        transform.scale = Vec3::splat(cross.size * swell);
    }
}

/// A hot line in a soft glow that fades out past the hull's sides. Fine enough that the fade
/// shows no triangles.
fn seam_mesh() -> Mesh {
    const COLUMNS: u32 = 16;
    const ROWS: u32 = 24;
    let across = |index: u32, count: u32| 2.0 * index as f32 / count as f32 - 1.0;
    let fade = |distance: f32| (1.0 - distance * distance).powi(2);
    let mut positions = Vec::new();
    let mut brightness = Vec::new();
    for row in 0..=ROWS {
        let y = across(row, ROWS);
        let glow = 0.12 * fade(y) + 0.9 * (-(y / 0.13).powi(2)).exp();
        for column in 0..=COLUMNS {
            let x = across(column, COLUMNS);
            positions.push([x, y, 0.0]);
            brightness.push(glow * fade(x));
        }
    }
    let width = COLUMNS + 1;
    let indices = (0..ROWS)
        .flat_map(|row| (0..COLUMNS).map(move |column| row * width + column))
        .flat_map(|first| {
            let above = first + width;
            [first, first + 1, above + 1, first, above + 1, above]
        })
        .collect();
    glow_mesh(positions, brightness, indices)
}

fn cross_mesh() -> Mesh {
    const HALF_WIDTH: f32 = 0.13;
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    // One bar across, and two that meet it: overlapping ones would add up.
    for bar in [
        Rect::new(-0.5, -HALF_WIDTH, 0.5, HALF_WIDTH),
        Rect::new(-HALF_WIDTH, HALF_WIDTH, HALF_WIDTH, 0.5),
        Rect::new(-HALF_WIDTH, -0.5, HALF_WIDTH, -HALF_WIDTH),
    ] {
        let first = positions.len() as u32;
        positions.extend([
            [bar.min.x, bar.min.y, 0.0],
            [bar.max.x, bar.min.y, 0.0],
            [bar.max.x, bar.max.y, 0.0],
            [bar.min.x, bar.max.y, 0.0],
        ]);
        indices.extend([0, 1, 2, 0, 2, 3].map(|corner| first + corner));
    }
    let brightness = vec![1.0; positions.len()];
    glow_mesh(positions, brightness, indices)
}

/// A flat mesh facing up whose vertices glow by `brightness`. With the same attributes as the
/// mining laser's beam, so it shares its pipeline (`crate::warm_up`).
fn glow_mesh(positions: Vec<[f32; 3]>, brightness: Vec<f32>, indices: Vec<u32>) -> Mesh {
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let colors: Vec<[f32; 4]> = brightness
        .into_iter()
        .map(|level| [level, level, level, 1.0])
        .collect();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use lightyear::prelude::Tick;

    use super::*;

    const USING: ItemUse = ItemUse::Using {
        kind: ItemKind::RepairKit,
        done_tick: 64,
    };

    fn hold(kits: usize) -> Hold {
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(1_000_000);
        for _ in 0..kits {
            assert!(hold.add(Thing::Item(ItemKind::RepairKit), &config));
        }
        hold
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_message::<ItemTookEffect>()
            .add_systems(Update, detect_item_effects);
        app
    }

    fn effects(app: &mut App) -> usize {
        app.update();
        app.world_mut()
            .resource_mut::<Messages<ItemTookEffect>>()
            .drain()
            .count()
    }

    #[test]
    fn a_use_that_ends_tells_only_if_it_used_the_item_up() {
        let mut app = app();
        let done = app.world_mut().spawn((USING, hold(2))).id();
        let cancelled = app.world_mut().spawn((USING, hold(2))).id();
        let destroyed = app.world_mut().spawn((USING, hold(2))).id();
        assert_eq!(effects(&mut app), 0);

        app.world_mut()
            .entity_mut(cancelled)
            .insert((ItemUse::Idle, ShipInactive::Aboard));
        app.world_mut().entity_mut(destroyed).insert((
            ItemUse::Idle,
            hold(0),
            ShipInactive::Aboard,
        ));
        assert_eq!(effects(&mut app), 0);

        app.world_mut()
            .entity_mut(done)
            .insert((ItemUse::Idle, hold(1)));
        assert_eq!(effects(&mut app), 1);
        assert_eq!(effects(&mut app), 0);
    }

    #[test]
    fn a_predicted_end_tells_nothing_until_the_server_confirms_it() {
        let mut app = app();
        let (mut confirmed_use, mut confirmed_hold) = (
            ConfirmedHistory::<ItemUse>::default(),
            ConfirmedHistory::<Hold>::default(),
        );
        confirmed_use.insert_present(Tick(1), USING);
        confirmed_hold.insert_present(Tick(1), hold(1));
        let ship = app
            .world_mut()
            .spawn((USING, hold(1), confirmed_use, confirmed_hold))
            .id();
        assert_eq!(effects(&mut app), 0);

        // Ended, taken back by a rollback and ended again.
        for state in [
            (ItemUse::Idle, hold(0)),
            (USING, hold(1)),
            (ItemUse::Idle, hold(0)),
        ] {
            app.world_mut().entity_mut(ship).insert(state);
            assert_eq!(effects(&mut app), 0);
        }
        let mut entity = app.world_mut().entity_mut(ship);
        entity
            .get_mut::<ConfirmedHistory<ItemUse>>()
            .unwrap()
            .insert_present(Tick(2), ItemUse::Idle);
        entity
            .get_mut::<ConfirmedHistory<Hold>>()
            .unwrap()
            .insert_present(Tick(2), hold(0));
        assert_eq!(effects(&mut app), 1);
        assert_eq!(effects(&mut app), 0);
    }
}
