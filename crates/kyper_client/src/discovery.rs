//! Finding something rare (PLAN §12.2): when a hatch that a local player's ship opened turns out
//! to hold something rare or better, [`HatchDiscovered`] tells it once. The player hears it
//! (`crate::audio`), and a glint in the class's colour shows on the hatch, in their view only,
//! and on its row in their inventory overlay (`crate::inventory_overlay`).
//!
//! What a hatch holds and who opened it reach a network client apart: the contents come with the
//! derelict, which isn't in every update, and the ship may be on the next hatch by then. So a
//! ship's hatch counts as its own for a while after it was last seen working on it
//! ([`WorkedHatches`]).

use std::time::Duration;

use bevy::{app::Propagate, camera::visibility::RenderLayers, prelude::*};
use kyper_sim::TICK_HZ;
use kyper_sim::salvage::HatchContents;
use kyper_sim::{fitting::Bow, prelude::*};
use lightyear::prelude::ConfirmedHistory;

use crate::camera::PlayerView;
use crate::confirmed::confirmed_state;
use crate::explosion::{ExpiresAfter, FadingFlash};
use crate::lighting::{
    LightPool, SceneBuffers, SceneMaterial, SightFog, additive_glow, scene_material,
};
use crate::render::glow_disc;
use crate::ui::colors;
use crate::{GameState, LocalShip};

/// How long (s) a glint shows, and the share of it in which it flares up.
const GLINT_SECS: f32 = 0.9;
const GLINT_RISE: f32 = 0.15;
/// Reach (m) of a rare thing's glint, and how wide its rays are for their length.
const GLINT_RADIUS: f32 = 2.4;
const RAY_WIDTH: f32 = 0.07;
/// How bright a glint is, in multiples of its class's colour.
const GLINT_GLOW: f32 = 2.5;
/// How far (radians) its rays turn while it shows.
const GLINT_TURN: f32 = 0.5;
/// The light it throws on the derelict: its reach in multiples of the glint's, and how bright.
const GLINT_LIGHT_REACH: f32 = 2.5;
const GLINT_LIGHT: f32 = 2.0;
/// Height (m) of a glint over the derelict's hull, above its search lamp.
const GLINT_LIFT: f32 = 0.4;

pub fn plugin(app: &mut App) {
    app.init_resource::<GlintAssets>()
        .add_message::<HatchDiscovered>()
        .add_systems(
            Update,
            (detect_discoveries, spawn_glints, move_glints)
                .chain()
                .run_if(in_state(GameState::Match)),
        );
}

/// A hatch that `ship`, a local player's, opened holds something of a class above common. Once
/// per hatch.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct HatchDiscovered {
    pub ship: Entity,
    pub derelict: Entity,
    pub spot: usize,
    pub class: Rarity,
}

/// Which of a derelict's hatches the client has seen the contents of.
#[derive(Component)]
pub(crate) struct SeenHatches(Vec<bool>);

impl SeenHatches {
    fn of(contents: &HatchContents) -> Self {
        Self(contents.0.iter().map(Option::is_some).collect())
    }
}

/// The hatches a local ship was seen working on lately, each with when it last was.
#[derive(Component, Default)]
pub(crate) struct WorkedHatches(Vec<WorkedHatch>);

struct WorkedHatch {
    derelict: Entity,
    spot: usize,
    seen_at: Duration,
}

/// How long after a ship was last seen working on a hatch it is the one that opened it: far
/// longer than the contents take to arrive, but less than any other ship needs, even with a
/// salvage bow, which would have to start over.
fn opener_window(derelict: &Derelict, config: &SalvageConfig) -> Duration {
    let opening_secs = config.salvage_ticks(&derelict.kind, Bow::Salvage) as f32 / TICK_HZ as f32;
    Duration::from_secs_f32(opening_secs / 2.0)
}

/// Goes by what the server says: the contents aren't predicted, and a rollback may take a
/// predicted opening back and make it again.
pub(crate) fn detect_discoveries(
    time: Res<Time>,
    config: Res<SalvageConfig>,
    mut ships: Query<
        (
            Entity,
            &Salvage,
            Option<&ConfirmedHistory<Salvage>>,
            Option<&mut WorkedHatches>,
        ),
        With<LocalShip>,
    >,
    mut derelicts: Query<(
        Entity,
        &Derelict,
        Ref<HatchContents>,
        Option<&mut SeenHatches>,
    )>,
    mut discoveries: MessageWriter<HatchDiscovered>,
    mut commands: Commands,
) {
    let now = time.elapsed();
    for (derelict_entity, derelict, contents, seen) in &mut derelicts {
        if !contents.is_changed() {
            continue;
        }
        let Some(mut seen) = seen else {
            commands
                .entity(derelict_entity)
                .insert(SeenHatches::of(&contents));
            continue;
        };
        for (spot, seen) in seen.0.iter_mut().enumerate() {
            let Some(loot) = contents.revealed(spot) else {
                continue;
            };
            if std::mem::replace(seen, true) {
                continue;
            }
            let Some(class) = loot.rarity().filter(|&class| class > Rarity::Common) else {
                continue;
            };
            let window = opener_window(derelict, &config);
            let opener = ships.iter().find(|(.., worked)| {
                worked.is_some_and(|worked| {
                    worked.0.iter().any(|hatch| {
                        (hatch.derelict, hatch.spot) == (derelict_entity, spot)
                            && now.saturating_sub(hatch.seen_at) < window
                    })
                })
            });
            if let Some((ship, ..)) = opener {
                discoveries.write(HatchDiscovered {
                    ship,
                    derelict: derelict_entity,
                    spot,
                    class,
                });
            }
        }
    }

    for (ship, salvage, confirmed, worked) in &mut ships {
        let Some(mut worked) = worked else {
            commands.entity(ship).insert(WorkedHatches::default());
            continue;
        };
        let working = confirmed_state(salvage, confirmed).and_then(Salvage::hatch);
        worked.0.retain(|hatch| {
            let is_recent = derelicts
                .get(hatch.derelict)
                .is_ok_and(|(_, derelict, ..)| {
                    now.saturating_sub(hatch.seen_at) < opener_window(derelict, &config)
                });
            is_recent && Some((hatch.derelict, hatch.spot)) != working
        });
        if let Some((derelict, spot)) = working {
            worked.0.push(WorkedHatch {
                derelict,
                spot,
                seen_at: now,
            });
        }
    }
}

#[derive(Resource)]
struct GlintAssets {
    /// 1 m in radius.
    glow: Handle<Mesh>,
    rare: Handle<SceneMaterial>,
    exotic: Handle<SceneMaterial>,
    legendary: Handle<SceneMaterial>,
}

impl FromWorld for GlintAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        // Like the search lamp's halo: a derelict shows through the fog of war too.
        let mut glowing = |class: Rarity| {
            materials.add(scene_material(
                &scene_buffers,
                additive_glow(colors::rarity(class).to_linear() * GLINT_GLOW),
                SightFog::Unfogged,
            ))
        };
        let (rare, exotic, legendary) = (
            glowing(Rarity::Rare),
            glowing(Rarity::Exotic),
            glowing(Rarity::Legendary),
        );
        Self {
            glow: world.resource_mut::<Assets<Mesh>>().add(glow_disc(1.0)),
            rare,
            exotic,
            legendary,
        }
    }
}

/// A glint on a hatch, a child of the derelict.
#[derive(Component)]
pub(crate) struct Glint {
    pub discovered: HatchDiscovered,
    age_secs: f32,
}

impl Glint {
    /// How far it is (0..1).
    pub fn progress(&self) -> f32 {
        (self.age_secs / GLINT_SECS).min(1.0)
    }

    /// How strongly it shows (0..1): up at once, then slowly away.
    pub fn strength(&self) -> f32 {
        let progress = self.progress();
        if progress < GLINT_RISE {
            progress / GLINT_RISE
        } else {
            let left = (1.0 - progress) / (1.0 - GLINT_RISE);
            left * left
        }
    }
}

/// How much bigger than a rare thing's the glint of this class is.
fn glint_scale(class: Rarity) -> f32 {
    match class {
        Rarity::Common | Rarity::Rare => 1.0,
        Rarity::Exotic => 1.4,
        Rarity::Legendary => 1.9,
    }
}

fn spawn_glints(
    mut discoveries: MessageReader<HatchDiscovered>,
    assets: Res<GlintAssets>,
    views: Query<&PlayerView>,
    derelicts: Query<&Derelict>,
    mut commands: Commands,
) {
    for &discovered in discoveries.read() {
        let material = match discovered.class {
            // Never told.
            Rarity::Common => continue,
            Rarity::Rare => &assets.rare,
            Rarity::Exotic => &assets.exotic,
            Rarity::Legendary => &assets.legendary,
        };
        let Some(view) = views.iter().find(|view| view.ship == discovered.ship) else {
            continue;
        };
        let Ok(derelict) = derelicts.get(discovered.derelict) else {
            continue;
        };
        let at = derelict.spots[discovered.spot].offset;
        let layers = RenderLayers::layer(PlayerView::own_layer(view.index));
        let part = |width: f32, length: f32| {
            (
                Mesh3d(assets.glow.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_scale(Vec3::new(width, length, 1.0)),
            )
        };
        commands.spawn((
            Name::new("Hatch glint"),
            Glint {
                discovered,
                age_secs: 0.0,
            },
            Transform::from_translation(at.extend(derelict.kind.height() * 0.5 + GLINT_LIFT))
                .with_scale(Vec3::ZERO),
            Visibility::default(),
            LightPool {
                radius: GLINT_RADIUS * glint_scale(discovered.class) * GLINT_LIGHT_REACH,
                brightness: GLINT_LIGHT,
                color: colors::rarity(discovered.class).to_linear(),
            },
            FadingFlash {
                peak: GLINT_LIGHT,
                age: 0.0,
                duration: GLINT_SECS,
            },
            // The rays and the pool's light, too.
            Propagate(layers),
            ExpiresAfter(Timer::from_seconds(GLINT_SECS, TimerMode::Once)),
            ChildOf(discovered.derelict),
            // Four rays, and a glow in their middle.
            children![part(1.0, RAY_WIDTH), part(RAY_WIDTH, 1.0), part(0.5, 0.5)],
        ));
    }
}

fn move_glints(time: Res<Time>, mut glints: Query<(&mut Glint, &mut Transform)>) {
    for (mut glint, mut transform) in &mut glints {
        glint.age_secs += time.delta_secs();
        let radius = GLINT_RADIUS * glint_scale(glint.discovered.class) * glint.strength();
        transform.scale = Vec3::new(radius, radius, 1.0);
        transform.rotation = Quat::from_rotation_z(glint.progress() * GLINT_TURN);
    }
}

#[cfg(test)]
mod tests {
    use bevy::time::TimeUpdateStrategy;
    use kyper_sim::salvage::Loot;
    use lightyear::prelude::Tick;

    use super::*;

    const RARE: Loot = Loot::Valuable(Valuable::DataCore(Rarity::Rare));

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .init_resource::<SalvageConfig>()
            .add_message::<HatchDiscovered>()
            .add_systems(Update, detect_discoveries);
        app
    }

    /// A wreck with three sealed hatches.
    fn wreck(app: &mut App) -> Entity {
        let spot = SalvageSpot {
            offset: Vec2::ZERO,
            state: SpotState::Sealed,
        };
        let derelict = Derelict {
            kind: DerelictKind::Wreck,
            spots: vec![spot; 3],
        };
        app.world_mut()
            .spawn((derelict, HatchContents(vec![None; 3])))
            .id()
    }

    fn working(body: Entity, spot: usize) -> Salvage {
        Salvage::Working {
            body,
            spot,
            done_tick: 192,
        }
    }

    fn reveal(app: &mut App, wreck: Entity, spot: usize, loot: Loot) {
        app.world_mut().get_mut::<HatchContents>(wreck).unwrap().0[spot] = Some(loot.into());
    }

    /// What is told over the next `updates` updates of 50 ms.
    fn told(app: &mut App, updates: usize) -> Vec<HatchDiscovered> {
        let mut told = Vec::new();
        for _ in 0..updates {
            app.update();
            told.extend(
                app.world_mut()
                    .resource_mut::<Messages<HatchDiscovered>>()
                    .drain(),
            );
        }
        told
    }

    #[test]
    fn a_hatch_tells_once_and_only_of_something_rare() {
        let mut app = app();
        let wreck = wreck(&mut app);
        let ship = app.world_mut().spawn((LocalShip, working(wreck, 0))).id();
        assert_eq!(told(&mut app, 60), []);

        // The ship is on the next hatch by the time the contents are known.
        *app.world_mut().get_mut::<Salvage>(ship).unwrap() = working(wreck, 1);
        assert_eq!(told(&mut app, 5), []);
        reveal(&mut app, wreck, 0, RARE);
        let discovered = HatchDiscovered {
            ship,
            derelict: wreck,
            spot: 0,
            class: Rarity::Rare,
        };
        assert_eq!(told(&mut app, 5), [discovered]);

        // Emptied, and the next one holds nothing special.
        reveal(&mut app, wreck, 0, Loot::Nothing);
        reveal(&mut app, wreck, 1, Loot::Item(ItemKind::RepairKit));
        assert_eq!(told(&mut app, 5), []);
        *app.world_mut().get_mut::<Salvage>(ship).unwrap() = working(wreck, 2);
        assert_eq!(told(&mut app, 60), []);
        reveal(
            &mut app,
            wreck,
            2,
            Loot::Substances {
                kind: SubstanceKind::Morvane,
                units: 3,
            },
        );
        let told = told(&mut app, 5);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].class, Rarity::Exotic);
    }

    /// Of two local ships and an AI ship on one wreck, each player hears of their own hatch only.
    #[test]
    fn only_the_ship_that_opened_the_hatch_is_told() {
        let mut app = app();
        let wreck = wreck(&mut app);
        let [first, second] = [0, 1].map(|spot| {
            app.world_mut()
                .spawn((LocalShip, working(wreck, spot)))
                .id()
        });
        app.world_mut().spawn(working(wreck, 2));
        assert_eq!(told(&mut app, 60), []);
        reveal(&mut app, wreck, 1, RARE);
        reveal(&mut app, wreck, 2, RARE);
        let told_of = told(&mut app, 5);
        assert_eq!(told_of.len(), 1);
        assert_eq!((told_of[0].ship, told_of[0].spot), (second, 1));

        // The first lets go, and the second opens the hatch it left.
        app.world_mut().entity_mut(first).insert(Salvage::Idle);
        app.world_mut().entity_mut(second).insert(working(wreck, 0));
        assert_eq!(told(&mut app, 60), []);
        reveal(&mut app, wreck, 0, RARE);
        let told_of = told(&mut app, 5);
        assert_eq!(told_of.len(), 1);
        assert_eq!((told_of[0].ship, told_of[0].spot), (second, 0));
    }

    /// Someone else opens the hatch a player let go of: nothing is told.
    #[test]
    fn a_hatch_let_go_of_is_not_told() {
        let mut app = app();
        let wreck = wreck(&mut app);
        let ship = app.world_mut().spawn((LocalShip, working(wreck, 0))).id();
        assert_eq!(told(&mut app, 20), []);
        app.world_mut().entity_mut(ship).insert(Salvage::Idle);
        // As long as the other one needs.
        assert_eq!(told(&mut app, 60), []);
        reveal(&mut app, wreck, 0, RARE);
        assert_eq!(told(&mut app, 5), []);
    }

    #[test]
    fn a_predicted_opening_tells_nothing_and_a_rollback_nothing_again() {
        let mut app = app();
        let wreck = wreck(&mut app);
        let mut confirmed = ConfirmedHistory::<Salvage>::default();
        confirmed.insert_present(Tick(1), working(wreck, 0));
        let ship = app
            .world_mut()
            .spawn((LocalShip, working(wreck, 0), confirmed))
            .id();
        assert_eq!(told(&mut app, 60), []);

        // Opened, taken back by a rollback and opened again.
        for salvage in [working(wreck, 1), working(wreck, 0), working(wreck, 1)] {
            app.world_mut().entity_mut(ship).insert(salvage);
            assert_eq!(told(&mut app, 2), []);
        }
        app.world_mut()
            .get_mut::<ConfirmedHistory<Salvage>>(ship)
            .unwrap()
            .insert_present(Tick(200), working(wreck, 1));
        reveal(&mut app, wreck, 0, RARE);
        assert_eq!(told(&mut app, 2).len(), 1);

        // Rolled back once more.
        for salvage in [working(wreck, 0), working(wreck, 1)] {
            app.world_mut().entity_mut(ship).insert(salvage);
            app.world_mut()
                .get_mut::<HatchContents>(wreck)
                .unwrap()
                .set_changed();
            assert_eq!(told(&mut app, 2), []);
        }
    }

    /// What was open before the player came is no discovery.
    #[test]
    fn hatches_that_were_open_already_are_not_told() {
        let mut app = app();
        let wreck = wreck(&mut app);
        reveal(&mut app, wreck, 0, RARE);
        app.world_mut().spawn((LocalShip, working(wreck, 1)));
        assert_eq!(told(&mut app, 20), []);
    }
}
