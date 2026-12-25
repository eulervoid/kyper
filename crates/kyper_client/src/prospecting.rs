//! Prospectors on the client (`docs/PLAN.md` §3.4): what a ship's drones found
//! ([`Survey`]) is news to its player alone. Each new find is a notice in their view
//! ([`HudNotice`]) and a sound ([`ProspectorFound`], `crate::audio`); from then on the rock
//! shows its veins to them, hidden vein or not ([`KnownDeposits`], `crate::substances`), has a callout
//! while in view (`crate::hud`'s callouts) and an arrow at the view's edge while out of it
//! (`crate::render`). Everyone who sees the drone sees it scan ([`draw_scans`]).

use avian2d::prelude::{SpatialQuery, SpatialQueryFilter};
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::camera::PlayerView;
use crate::hud::HudNotice;
use crate::render::{BEAM_Z, ETHRINE_COLOR, LocalSight, PROBE_COLOR, SightGizmos, substance_color};
use crate::{GameState, LocalShip, ui, units};

/// The scan is a beam that sweeps over the rock this often (radians/s of the swing), trailed by
/// fainter ones this far (s) behind each other.
const SWEEP_RATE: f32 = 4.0;
const SWEEP_TRAIL: usize = 5;
const SWEEP_TRAIL_SECS: f32 = 0.035;
const SWEEP_ALPHA: f32 = 0.8;
/// How much of the rock's width the beam sweeps.
const SWEEP_SHARE: f32 = 0.8;

pub fn plugin(app: &mut App) {
    app.add_message::<ProspectorFound>().add_systems(
        Update,
        (tell_finds, draw_scans::<0>, draw_scans::<1>).run_if(in_state(GameState::Match)),
    );
}

/// The deposits the local players know of: those that show, and the hidden veins their
/// prospectors found. (Rocks look the same in both halves of a split screen, so a find of one
/// local player shows for the other too; its marks are the finder's own.)
#[derive(SystemParam)]
pub struct KnownDeposits<'w, 's> {
    showing: Query<'w, 's, &'static SubstanceDeposit>,
    surveys: Query<'w, 's, &'static Survey, With<LocalShip>>,
}

impl KnownDeposits<'_, '_> {
    pub fn in_rock(&self, rock: Entity) -> Option<&SubstanceDeposit> {
        self.showing.get(rock).ok().or_else(|| {
            self.surveys
                .iter()
                .find_map(|survey| survey.deposit_in(rock))
        })
    }
}

/// A prospector of `ship`, a local player's, found something of `class` in a rock.
#[derive(Message, Debug, Clone, Copy)]
pub struct ProspectorFound {
    pub ship: Entity,
    pub ship_position: Vec2,
    pub class: Rarity,
}

/// Tells each view's player what their prospectors found since the last frame.
pub(crate) fn tell_finds(
    views: Query<&PlayerView>,
    ships: Query<(&Survey, &Clamp, &Transform)>,
    rocks: Query<(&Transform, Has<SubstanceDeposit>), With<Asteroid>>,
    mut told: Local<EntityHashMap<EntityHashSet>>,
    mut found: MessageWriter<ProspectorFound>,
    mut notices: MessageWriter<HudNotice>,
) {
    told.retain(|&ship, _| views.iter().any(|view| view.ship == ship));
    for view in &views {
        let Ok((survey, clamp, ship_transform)) = ships.get(view.ship) else {
            continue;
        };
        let ship_position = ship_transform.translation.truncate();
        let told = told.entry(view.ship).or_default();
        for find in &survey.finds {
            let Ok((rock_transform, shows)) = rocks.get(find.rock) else {
                continue;
            };
            if !told.insert(find.rock) {
                continue;
            }
            // Found by clamping on, which has a notice of its own (`crate::mining`).
            if clamp.rock() == Some(find.rock) && matches!(find.finding, Finding::Gas(_)) {
                continue;
            }
            let distance = units::length(
                rock_transform
                    .translation
                    .truncate()
                    .distance(ship_position),
            );
            let (text, color, class) = match find.finding {
                Finding::Substances(deposit) => {
                    let kind = deposit.kind.substance();
                    let substances = ui::substance_name(kind);
                    let text = if shows {
                        format!("PROSPECTOR FOUND {substances} / {distance}")
                    } else {
                        format!("PROSPECTOR FOUND A HIDDEN VEIN / {substances} / {distance}")
                    };
                    (text, substance_color(kind), Thing::Substance(kind).rarity())
                }
                Finding::Gas(_) => (
                    format!("PROSPECTOR FOUND GAS / {} / {distance}", ui::ETHRINE_NAME),
                    ETHRINE_COLOR,
                    ui::ETHRINE_RARITY,
                ),
            };
            notices.write(HudNotice {
                ship: view.ship,
                text,
                color,
            });
            found.write(ProspectorFound {
                ship: view.ship,
                ship_position,
                class,
            });
        }
    }
}

/// The beam of each prospector that scans, sweeping over its rock, in the views that see the
/// drone.
fn draw_scans<const VIEW: usize>(
    mut gizmos: Gizmos<SightGizmos<VIEW>>,
    time: Res<Time>,
    sight: LocalSight,
    spatial: SpatialQuery,
    views: Query<&PlayerView>,
    probes: Query<(Entity, &Probe, &Transform)>,
    rocks: Query<(&Transform, &AsteroidShape)>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    for (entity, probe, transform) in &probes {
        let ProbeKind::Prospector {
            task: ProspectorTask::Scanning { rock, .. },
        } = probe.kind
        else {
            continue;
        };
        let clarity = sight.clarity(view, entity);
        let Ok((rock_transform, shape)) = rocks.get(rock) else {
            continue;
        };
        if clarity <= 0.0 {
            continue;
        }
        let drone = transform.translation.truncate();
        let to_rock = rock_transform.translation.truncate() - drone;
        let Ok(towards) = Dir2::new(to_rock) else {
            continue;
        };
        let width = (shape.reach() / to_rock.length()).min(1.0).asin() * SWEEP_SHARE;
        let filter = SpatialQueryFilter::from_excluded_entities([entity]);
        for trail in 0..SWEEP_TRAIL {
            let secs = time.elapsed_secs() - trail as f32 * SWEEP_TRAIL_SECS;
            let direction = Rot2::radians(width * (secs * SWEEP_RATE).sin()) * towards;
            let hit = spatial.cast_ray_predicate(
                drone,
                direction,
                to_rock.length() + shape.reach(),
                true,
                &filter,
                &|hit| hit == rock,
            );
            let Some(hit) = hit else { continue };
            let end = drone + direction * hit.distance;
            let alpha = SWEEP_ALPHA * clarity * (1.0 - trail as f32 / SWEEP_TRAIL as f32);
            gizmos.line(
                drone.extend(BEAM_Z),
                end.extend(BEAM_Z),
                PROBE_COLOR.with_alpha(alpha),
            );
        }
    }
}
