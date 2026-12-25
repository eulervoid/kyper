//! Callouts on the loose things near each view's ship, like those of a technical drawing:
//! a dot on the thing, a hairline leader at a fixed angle up to an elbow, and a shelf
//! with what it is above (its icon in its colour, its name in its class's, PLAN §12.2) and its
//! weight below, or
//! `NO ROOM` and dimmed when the hold can't take any of it (PLAN §3.4). Every pickup gets one,
//! substances with their units, and canisters (their units).
//! Only the pickup on the ship's beam can be taken (PLAN §6.9): it names the button that does,
//! `[A] TAKE`, and any other one that of the beam while that is free, `[LT] BEAM`, as the view's
//! player has them.
//!
//! The rocks with substances that the ship's prospectors found (PLAN §3.4) get one too, wherever
//! they are in view, but not the one the ship is clamped to.
//!
//! Only what the view draws gets one (PLAN §7.3): a pickup is drawn wherever its ship has
//! a line of sight to it (it is fogged out of sight, like the rest of the plane), a
//! canister as clearly as its [`DrawnClarity`](crate::glimpse::DrawnClarity) says. Callouts fade in and out with
//! distance, and only the nearest few show. The thing on the ship's own tractor beam counts
//! as at the ship, so it has its callout at full strength wherever it is: the beam reaches
//! much further than callouts do, and shows this way what it caught. One that would lie
//! under the open inventory overlay fades out: the overlay is see-through, and lists what
//! the beam holds itself.
//!
//! The label goes to the side of the thing away from the ship, so it never covers it;
//! labels on the same side stack outwards from the ship instead of overlapping, their
//! leaders keeping their angle and growing longer.

use std::borrow::Cow;

use bevy::{ecs::system::SystemParam, prelude::*};
use kyper_sim::prelude::*;

use crate::GameState;
use crate::bindings::{ShipAction, ShipBindings};
use crate::button_labels::{ButtonCap, ButtonCaps};
use crate::camera::{PlayerView, ViewUi};
use crate::hud::place_node;
use crate::icons::{Icon, IconNode, accent_color};
use crate::input::{ControlledShip, InventoryWorld};
use crate::inventory_overlay::{InventoryOverlay, OverlayNodes};
use crate::prompt::{PromptText, prompt};
use crate::render::{ETHRINE_COLOR, LOOSE_MODULE_COLOR, LocalSight, substance_color};
use crate::roster::InputDevice;
use crate::ui::{self, UiFont, colors};
use crate::units;

/// Things within this distance (m) of the view's ship are called out, fully within
/// [`FULL_RANGE`], fading out towards this. The thing on its beam is at any distance.
const RANGE: f32 = 15.0;
const FULL_RANGE: f32 = 11.0;
/// At most this many callouts per view, the nearest.
const MAX_CALLOUTS: usize = 6;
/// And on at most this many rocks its prospectors found, the nearest in view.
const MAX_FIND_CALLOUTS: usize = 5;
/// A callout fades in or out over this time (s) when the thing comes into or drops out
/// of sight.
const FADE_SECS: f32 = 0.2;
/// How bright a callout is while the hold has no room for the thing.
const NO_ROOM_DIM: f32 = 0.45;
/// The leader and the shelf are hairlines a little fainter than the text.
const LINE_ALPHA: f32 = 0.7;

/// Behind the label on a rock, whose substances glow too brightly to read it on.
const FIND_BACKING: Color = Color::srgba(0.01, 0.015, 0.03, 0.75);

/// The leader rises at this angle from the horizontal, at least [`LEADER_RISE`] (px).
const LEADER_ANGLE: f32 = std::f32::consts::FRAC_PI_3;
const LEADER_RISE: f32 = 22.0;
const DOT_SIZE: f32 = 3.0;
/// The label above the shelf (the name and the icon) and below it (the weight).
const NAME_HEIGHT: f32 = 16.0;
const DETAIL_HEIGHT: f32 = 12.0;
/// Labels on the same side stack this far (px) apart.
const ROW_PITCH: f32 = NAME_HEIGHT + DETAIL_HEIGHT + 4.0;
/// A label moves to the other side of its thing only once the thing is this far (px)
/// past the ship on screen, so it doesn't flip back and forth across the ship's line.
const SIDE_HYSTERESIS: f32 = 10.0;

pub(super) fn plugin(app: &mut App) {
    // After the camera has followed its ship, so the callouts stay put on the world as it
    // moves.
    app.add_systems(
        PostUpdate,
        update_callouts
            .after(crate::camera::follow_target)
            .before(bevy::ui::UiSystems::Layout)
            .run_if(in_state(GameState::Match)),
    );
}

/// Which side of its thing a label sits on, on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// Whether a label sits above or below its thing, on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rise {
    Up,
    Down,
}

/// Whether the view's hold has room for the thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    Fits,
    NoRoom,
}

/// What a callout says about its thing.
struct Description {
    icon: Option<Icon>,
    /// The icon's.
    accent: Color,
    /// The name and the lines are in its colour; common ones stay quiet.
    rarity: Rarity,
    name: Cow<'static, str>,
    detail: PromptText,
    room: Room,
    /// Behind the label, if it lies on something bright.
    backing: Color,
}

/// A view's callout on `target`, for the view its `ViewUi` targets. The root sits
/// on the thing; its parts are placed relative to it.
#[derive(Component)]
struct Callout {
    target: Entity,
    side: Side,
    rise: Rise,
    /// How strongly it shows (0..1), eased.
    shown: f32,
    dot: Entity,
    leader: Entity,
    label: Entity,
    /// The name's row, whose bottom border is the shelf, and the weight's row below.
    shelf: Entity,
    detail_row: Entity,
    name: Entity,
    detail: Entity,
    icon: Option<Entity>,
}

/// The parts of a [`Callout`], placed and coloured by [`update_callouts`].
#[derive(Component)]
struct CalloutPart;

/// The press that gets a player nearer to having a pickup in the hold, with its button.
enum NextPress {
    Beam(ButtonCap),
    Take(ButtonCap),
}

/// What the callout on a pickup says.
fn describe_pickup(
    pickup: &Pickup,
    hold: &Hold,
    config: &HoldConfig,
    next_press: Option<NextPress>,
) -> Description {
    let thing = pickup.thing();
    let name = ui::thing_name(thing);
    let weight = units::mass(kilograms(config.grams(thing) * pickup.units()));
    let weight = match pickup {
        Pickup::Substances { units: 1, .. } => format!("1 UNIT  {weight}"),
        Pickup::Substances { units, .. } => format!("{units} UNITS  {weight}"),
        Pickup::Item(_)
        | Pickup::Weapon(_)
        | Pickup::Module(_)
        | Pickup::DamagedPart(_)
        | Pickup::Valuable(_)
        | Pickup::Material(_) => weight,
    };
    let (detail, room) = if pickup.fits(hold, config) {
        let detail = match next_press {
            Some(NextPress::Take(button)) => prompt![weight, "  ", button, " TAKE"],
            Some(NextPress::Beam(button)) => prompt![weight, "  ", button, " BEAM"],
            None => prompt![weight],
        };
        (detail, Room::Fits)
    } else {
        (prompt![weight, "  NO ROOM"], Room::NoRoom)
    };
    Description {
        icon: Some(Icon::Thing(thing)),
        accent: accent_color(thing, LOOSE_MODULE_COLOR),
        rarity: thing.rarity(),
        name,
        detail,
        room,
        backing: Color::NONE,
    }
}

/// How full it is and of what, the most valuable first.
fn canister_contents(canister: &Canister, config: &CanisterConfig) -> String {
    let (units, capacity) = (canister.substances.units(), config.capacity);
    let kinds: Vec<&str> = canister
        .substances
        .kinds()
        .map(|(kind, _)| ui::substance_name(kind))
        .collect();
    match kinds.as_slice() {
        [] => format!("{units} / {capacity} UNITS"),
        [only] => format!("{units} / {capacity} UNITS  {only}"),
        [best, ..] => format!("{units} / {capacity} UNITS  {best} +{}", kinds.len() - 1),
    }
}

fn describe_canister(canister: &Canister, config: &CanisterConfig) -> Description {
    let best_kind = canister.substances.best_kind().unwrap_or_default();
    Description {
        icon: None,
        accent: substance_color(best_kind),
        rarity: Thing::Substance(best_kind).rarity(),
        name: "CANISTER".into(),
        detail: prompt![canister_contents(canister, config)],
        room: Room::Fits,
        backing: Color::NONE,
    }
}

/// What the callout on a rock says that the ship knows to hold gas.
fn describe_gas(pocket: &GasPocket) -> Description {
    Description {
        icon: None,
        accent: ETHRINE_COLOR,
        rarity: ui::ETHRINE_RARITY,
        name: ui::ETHRINE_NAME.into(),
        detail: prompt![format!("{} UNITS OF GAS  VENTS IF SHOT", pocket.units)],
        room: Room::Fits,
        backing: FIND_BACKING,
    }
}

/// What the callout on a rock says that the ship's prospectors found substances in: as long as
/// those don't show, that nobody else knows of them.
fn describe_deposit(
    deposit: &SubstanceDeposit,
    shows: bool,
    drill_config: &DrillConfig,
) -> Description {
    let thing = Thing::Substance(deposit.kind.substance());
    let feeds = format!("FEEDS {:.1} DRILLS", deposit.drills_fed(drill_config));
    Description {
        icon: Some(Icon::Thing(thing)),
        accent: substance_color(deposit.kind.substance()),
        rarity: thing.rarity(),
        name: ui::thing_name(thing),
        detail: if shows {
            prompt![feeds]
        } else {
            prompt!["HIDDEN VEIN  ", feeds]
        },
        room: Room::Fits,
        backing: FIND_BACKING,
    }
}

/// The rocks that prospectors found, and where they are.
#[derive(SystemParam)]
struct Finds<'w, 's> {
    drill_config: Res<'w, DrillConfig>,
    surveys: Query<'w, 's, &'static Survey>,
    rocks: Query<'w, 's, (&'static Transform, Has<SubstanceDeposit>), With<Asteroid>>,
}

impl Finds<'_, '_> {
    /// The rocks the prospectors of `ship` found.
    fn of(&self, ship: Entity) -> impl Iterator<Item = Entity> {
        let survey = self.surveys.get(ship).ok();
        survey
            .into_iter()
            .flat_map(|survey| survey.finds.iter().map(|find| find.rock))
    }

    fn position(&self, rock: Entity) -> Option<Vec3> {
        let (transform, _) = self.rocks.get(rock).ok()?;
        Some(transform.translation)
    }

    fn describe(&self, ship: Entity, rock: Entity) -> Option<Description> {
        let finding = self.surveys.get(ship).ok()?.finding_in(rock)?;
        let (_, shows) = self.rocks.get(rock).ok()?;
        Some(match finding {
            Finding::Substances(deposit) => describe_deposit(deposit, shows, &self.drill_config),
            Finding::Gas(pocket) => describe_gas(pocket),
        })
    }
}

/// How strongly a thing `distance` (m) from the ship is called out, by distance alone.
fn distance_fade(distance: f32) -> f32 {
    ((RANGE - distance) / (RANGE - FULL_RANGE)).clamp(0.0, 1.0)
}

/// The side of the thing at `offset` (px, from the ship on screen) its label takes, given
/// the side it took so far.
fn side_for(offset: f32, current: Option<Side>) -> Side {
    match current {
        Some(Side::Right) if offset > -SIDE_HYSTERESIS => Side::Right,
        Some(Side::Left) if offset < SIDE_HYSTERESIS => Side::Left,
        _ if offset >= 0.0 => Side::Right,
        _ => Side::Left,
    }
}

/// Likewise above or below; screen Y runs down.
fn rise_for(offset: f32, current: Option<Rise>) -> Rise {
    match current {
        Some(Rise::Up) if offset < SIDE_HYSTERESIS => Rise::Up,
        Some(Rise::Down) if offset > -SIDE_HYSTERESIS => Rise::Down,
        _ if offset <= 0.0 => Rise::Up,
        _ => Rise::Down,
    }
}

/// The screen heights (px) of the shelves of the labels on one side and rise whose things
/// sit at `points` (px), in that order. Each lies at least [`LEADER_RISE`] beyond its
/// thing, and [`ROW_PITCH`] beyond the one before it, so labels don't overlap.
///
/// The leaders are parallel, so the one that runs farthest out takes the shelf nearest its
/// thing, the next one the next shelf, and so on: a leader then never crosses another's
/// label, which lies outwards of its elbow.
fn stack_shelves(points: &[Vec2], side: Side, rise: Rise) -> Vec<f32> {
    let (outwards, upwards) = match (side, rise) {
        (Side::Left, Rise::Up) => (-1.0, -1.0),
        (Side::Left, Rise::Down) => (-1.0, 1.0),
        (Side::Right, Rise::Up) => (1.0, -1.0),
        (Side::Right, Rise::Down) => (1.0, 1.0),
    };
    // Where each leader, extended, crosses the screen's top edge, outwards positive.
    let reach =
        |point: Vec2| outwards * (point.x - point.y * outwards * upwards / LEADER_ANGLE.tan());
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by(|&a, &b| reach(points[b]).total_cmp(&reach(points[a])));
    let mut shelves = vec![0.0; points.len()];
    let mut previous: Option<f32> = None;
    for index in order {
        let own = points[index].y + upwards * LEADER_RISE;
        let shelf = match (rise, previous) {
            (_, None) => own,
            (Rise::Up, Some(previous)) => own.min(previous - ROW_PITCH),
            (Rise::Down, Some(previous)) => own.max(previous + ROW_PITCH),
        };
        shelves[index] = shelf;
        previous = Some(shelf);
    }
    shelves
}

/// Whether any of a callout on the thing at `point` with its label at `label` lies under the
/// overlay's `frame`. Goes by the box around both, so the leader between them counts too.
fn is_covered(point: Vec2, label: Rect, frame: Rect) -> bool {
    !label.union_point(point).intersect(frame).is_empty()
}

/// A callout placed this frame: where its thing is on screen, and its parts to lay out.
struct Placed {
    screen: Vec2,
    side: Side,
    rise: Rise,
    leader: Entity,
    label: Entity,
    rows: [Entity; 2],
}

/// What it takes to say which button of a view's player gets a pickup.
#[derive(SystemParam)]
struct TakePrompt<'w, 's> {
    hold_config: Res<'w, HoldConfig>,
    inventory: InventoryWorld<'w, 's>,
    controllers: Query<
        'w,
        's,
        (
            &'static InputDevice,
            &'static ShipBindings,
            &'static ControlledShip,
            &'static InventoryOverlay,
        ),
    >,
    caps: ButtonCaps<'w, 's>,
}

impl TakePrompt<'_, '_> {
    /// What the player of `ship` presses next to get `pickup`: the interact button if the beam holds
    /// it, or the beam's if it is free to catch it. `None` for a ship no local player flies, or
    /// while the open overlay has the button.
    fn next_press(
        &self,
        ship: Entity,
        beam: &TractorBeam,
        hold: &Hold,
        pickup: Entity,
    ) -> Option<NextPress> {
        let (&device, bindings, _, overlay) = self
            .controllers
            .iter()
            .find(|(_, _, controlled, _)| controlled.0 == ship)?;
        let button = |action| {
            let works = !(overlay.is_open() && bindings.overlay_takes(action));
            works.then(|| self.caps.action(device, action))
        };
        match beam.target() {
            None => button(ShipAction::Beam).map(NextPress::Beam),
            Some(_) if self.inventory.take_offer(beam, hold) == Some(pickup) => {
                button(ShipAction::Interact).map(NextPress::Take)
            }
            Some(_) => None,
        }
    }
}

/// Keeps a callout per view on the nearest loose things its ship draws and the one on its
/// beam, and lays them out.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_callouts(
    mut commands: Commands,
    time: Res<Time>,
    font: Res<UiFont>,
    take_prompt: TakePrompt,
    finds: Finds,
    sight: LocalSight,
    views: Query<(Entity, &PlayerView, &Camera, &Transform)>,
    ships: Query<(&Transform, &Hold, &TractorBeam, &Clamp), Without<ShipInactive>>,
    pickups: Query<(Entity, &Pickup, &PickupState, &Transform)>,
    (canister_config, canisters): (Res<CanisterConfig>, Query<(Entity, &Canister, &Transform)>),
    overlays: OverlayNodes,
    mut callouts: Query<(Entity, &mut Callout, &ViewUi, &mut Node, &UiGlobalTransform)>,
    laid_out: Query<(&ComputedNode, &UiGlobalTransform), With<CalloutPart>>,
    mut parts: Query<
        (
            &mut Node,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut UiTransform,
        ),
        (With<CalloutPart>, Without<Callout>),
    >,
    mut texts: Query<(Option<&mut PromptText>, &mut TextColor)>,
    mut icons: Query<&mut ImageNode>,
) {
    let fade_step = time.delta_secs() / FADE_SECS;
    let thing_at = |entity: Entity| {
        pickups
            .get(entity)
            .map(|(.., transform)| transform.translation)
            .or_else(|_| {
                canisters
                    .get(entity)
                    .map(|(.., transform)| transform.translation)
            })
            .ok()
            .or_else(|| finds.position(entity))
    };
    for (camera_entity, view, camera, camera_transform) in &views {
        let Ok((ship_transform, hold, beam, clamp)) = ships.get(view.ship) else {
            // Out of play, the ship picks nothing up.
            for (callout_entity, _, target, ..) in &callouts {
                if target.0 == camera_entity {
                    commands.entity(callout_entity).despawn();
                }
            }
            continue;
        };
        let ship = ship_transform.translation.truncate();
        let Some(viewport) = camera.logical_viewport_rect() else {
            continue;
        };
        let camera_transform = GlobalTransform::from(*camera_transform);
        let project = |point: Vec3| {
            camera
                .world_to_viewport(&camera_transform, point)
                .ok()
                .map(|screen| screen - viewport.min)
        };
        let Some(ship_screen) = project(ship_transform.translation) else {
            continue;
        };

        let describe = |entity: Entity| {
            pickups
                .get(entity)
                .ok()
                .map(|(_, pickup, ..)| {
                    let next_press = take_prompt.next_press(view.ship, beam, hold, entity);
                    describe_pickup(pickup, hold, &take_prompt.hold_config, next_press)
                })
                .or_else(|| {
                    let (_, canister, _) = canisters.get(entity).ok()?;
                    Some(describe_canister(canister, &canister_config))
                })
                .or_else(|| finds.describe(view.ship, entity))
        };

        // What the ship's beam holds counts as at the ship: called out in full however far
        // it is, and first among the nearest.
        let held = beam.target();
        let callout_distance = |entity: Entity, point: Vec2| {
            if held == Some(entity) {
                0.0
            } else {
                point.distance(ship)
            }
        };
        // What the view draws near its ship or on its beam, and how strongly to call it out.
        let mut wanted: Vec<(Entity, f32, f32)> = pickups
            .iter()
            .filter_map(|(entity, _, state, transform)| {
                let point = transform.translation.truncate();
                let distance = callout_distance(entity, point);
                if distance >= RANGE {
                    return None;
                }
                if *state == PickupState::Stowed {
                    return None;
                }
                let in_sight = take_prompt.inventory.sees_pickup(ship, point);
                in_sight.then(|| (entity, distance, distance_fade(distance)))
            })
            .chain(canisters.iter().filter_map(|(entity, _, transform)| {
                let distance = callout_distance(entity, transform.translation.truncate());
                let clarity = sight.clarity(view, entity);
                (distance < RANGE && clarity > 0.0)
                    .then(|| (entity, distance, distance_fade(distance) * clarity))
            }))
            .collect();
        wanted.sort_by(|a, b| a.1.total_cmp(&b.1));
        wanted.truncate(MAX_CALLOUTS);
        let in_view =
            |screen: &Vec2| Rect::from_corners(Vec2::ZERO, viewport.size()).contains(*screen);
        let mut found_rocks: Vec<(Entity, f32, f32)> = finds
            .of(view.ship)
            .filter(|&rock| clamp.rock() != Some(rock))
            .filter_map(|rock| {
                let point = finds.position(rock)?;
                project(point).filter(in_view)?;
                Some((rock, point.truncate().distance(ship), 1.0))
            })
            .collect();
        found_rocks.sort_by(|a, b| a.1.total_cmp(&b.1));
        wanted.extend(found_rocks.into_iter().take(MAX_FIND_CALLOUTS));

        // Ease the callouts there are, and drop those that faded out or lost their thing.
        let mut placed: Vec<Placed> = Vec::new();
        let overlay_frame = overlays.frame_rect(camera_entity);
        for (callout_entity, mut callout, target, mut node, transform) in &mut callouts {
            if target.0 != camera_entity {
                continue;
            }
            let Some(thing) = thing_at(callout.target) else {
                commands.entity(callout_entity).despawn();
                continue;
            };
            let strength = wanted
                .iter()
                .position(|(entity, ..)| *entity == callout.target)
                .map(|index| wanted.swap_remove(index).2);
            // By where it was last laid out. It keeps its place in the stack while covered, so
            // the others stay put.
            let covered = overlay_frame.is_some_and(|frame| {
                laid_out
                    .get(callout.label)
                    .is_ok_and(|(label, label_transform)| {
                        let label =
                            Rect::from_center_size(label_transform.translation, label.size());
                        is_covered(transform.translation, label, frame)
                    })
            });
            let goal = if covered {
                0.0
            } else {
                strength.unwrap_or(0.0)
            };
            callout.shown += (goal - callout.shown).clamp(-fade_step, fade_step);
            if callout.shown <= 0.0 && strength.is_none() {
                commands.entity(callout_entity).despawn();
                continue;
            }
            // Hidden outside its own view, so it can't show in the other half of a split
            // screen.
            let screen = project(thing).filter(in_view);
            place_node(&mut node, screen);
            let Some(screen) = screen else {
                continue;
            };
            let offset = screen - ship_screen;
            callout.side = side_for(offset.x, Some(callout.side));
            callout.rise = rise_for(offset.y, Some(callout.rise));
            placed.push(Placed {
                screen,
                side: callout.side,
                rise: callout.rise,
                leader: callout.leader,
                label: callout.label,
                rows: [callout.shelf, callout.detail_row],
            });
            if let Some(description) = describe(callout.target) {
                colour(&callout, &description, &mut parts, &mut texts, &mut icons);
            }
        }

        // New ones, faded out, shown from the next frame on.
        for (target, ..) in wanted {
            let (Some(screen), Some(description)) =
                (thing_at(target).and_then(project), describe(target))
            else {
                continue;
            };
            let offset = screen - ship_screen;
            spawn_callout(
                &mut commands,
                &font,
                camera_entity,
                target,
                (side_for(offset.x, None), rise_for(offset.y, None)),
                &description,
            );
        }

        lay_out(&placed, &mut parts);
    }
}

/// Colours a callout's parts for its thing, as strongly as it shows.
fn colour(
    callout: &Callout,
    description: &Description,
    parts: &mut Query<
        (
            &mut Node,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut UiTransform,
        ),
        (With<CalloutPart>, Without<Callout>),
    >,
    texts: &mut Query<(Option<&mut PromptText>, &mut TextColor)>,
    icons: &mut Query<&mut ImageNode>,
) {
    let ink = callout.shown
        * match description.room {
            Room::Fits => 1.0,
            Room::NoRoom => NO_ROOM_DIM,
        };
    let line_color = match description.rarity {
        Rarity::Common => colors::SECONDARY_TEXT,
        Rarity::Rare | Rarity::Exotic | Rarity::Legendary => colors::rarity(description.rarity),
    };
    let line = |alpha: f32| line_color.with_alpha(alpha * ink);
    let accent = description.accent.with_alpha(ink);
    if let Ok((_, mut fill, ..)) = parts.get_mut(callout.dot) {
        fill.set_if_neq(BackgroundColor(line(1.0)));
    }
    if let Ok((_, mut fill, ..)) = parts.get_mut(callout.leader) {
        fill.set_if_neq(BackgroundColor(line(LINE_ALPHA)));
    }
    if let Ok((_, mut fill, ..)) = parts.get_mut(callout.label) {
        let alpha = description.backing.alpha() * callout.shown;
        fill.set_if_neq(BackgroundColor(description.backing.with_alpha(alpha)));
    }
    if let Ok((_, _, mut border, _)) = parts.get_mut(callout.shelf) {
        border.set_if_neq(BorderColor::all(line(LINE_ALPHA)));
    }
    if let Ok((_, mut color)) = texts.get_mut(callout.name) {
        color.set_if_neq(TextColor(
            colors::thing_name(description.rarity).with_alpha(ink),
        ));
    }
    if let Ok((prompt, mut color)) = texts.get_mut(callout.detail) {
        if let Some(mut prompt) = prompt {
            prompt.set_if_neq(description.detail.clone());
        }
        color.set_if_neq(TextColor(
            colors::HUD_TEXT.with_alpha(colors::HUD_TEXT.alpha() * ink),
        ));
    }
    if let Some(icon) = callout.icon
        && let Ok(mut image) = icons.get_mut(icon)
        && image.color != accent
    {
        image.color = accent;
    }
}

/// Places the leaders and labels of a view's callouts: per side and rise, stacked
/// outwards from the ship.
fn lay_out(
    placed: &[Placed],
    parts: &mut Query<
        (
            &mut Node,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut UiTransform,
        ),
        (With<CalloutPart>, Without<Callout>),
    >,
) {
    for side in [Side::Left, Side::Right] {
        for rise in [Rise::Up, Rise::Down] {
            let group: Vec<&Placed> = placed
                .iter()
                .filter(|callout| callout.side == side && callout.rise == rise)
                .collect();
            let points: Vec<Vec2> = group.iter().map(|callout| callout.screen).collect();
            let shelves = stack_shelves(&points, side, rise);
            for (callout, shelf) in group.into_iter().zip(shelves) {
                // Relative to the thing.
                let rise_px = shelf - callout.screen.y;
                let run = rise_px.abs() / LEADER_ANGLE.tan();
                let elbow = Vec2::new(
                    match side {
                        Side::Left => -run,
                        Side::Right => run,
                    },
                    rise_px,
                );
                if let Ok((mut node, _, _, mut transform)) = parts.get_mut(callout.leader) {
                    let length = elbow.length();
                    let middle = elbow * 0.5;
                    node.left = px(middle.x - length * 0.5);
                    node.top = px(middle.y - 0.5);
                    node.width = px(length);
                    transform.set_if_neq(UiTransform {
                        rotation: Rot2::radians(elbow.to_angle()),
                        ..UiTransform::IDENTITY
                    });
                }
                if let Ok((mut node, ..)) = parts.get_mut(callout.label) {
                    node.top = px(elbow.y - NAME_HEIGHT);
                    (node.left, node.right) = match side {
                        Side::Right => (px(elbow.x), Val::Auto),
                        Side::Left => (Val::Auto, px(-elbow.x)),
                    };
                }
                // The text keeps to the elbow's end of the shelf.
                for row in callout.rows {
                    if let Ok((mut node, ..)) = parts.get_mut(row) {
                        node.justify_content = match side {
                            Side::Right => JustifyContent::FlexStart,
                            Side::Left => JustifyContent::FlexEnd,
                        };
                    }
                }
            }
        }
    }
}

fn spawn_callout(
    commands: &mut Commands,
    font: &UiFont,
    camera: Entity,
    target: Entity,
    (side, rise): (Side, Rise),
    description: &Description,
) {
    let part = || {
        (
            CalloutPart,
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            UiTransform::IDENTITY,
        )
    };
    let text = |content: &str| {
        (
            font.text(content.to_string(), ui::TEXT_SIZE, Color::NONE),
            TextLayout::no_wrap(),
        )
    };
    let dot = commands
        .spawn((
            part(),
            Node {
                position_type: PositionType::Absolute,
                left: px(-DOT_SIZE * 0.5),
                top: px(-DOT_SIZE * 0.5),
                width: px(DOT_SIZE),
                height: px(DOT_SIZE),
                ..default()
            },
        ))
        .id();
    let leader = commands
        .spawn((
            part(),
            Node {
                position_type: PositionType::Absolute,
                height: px(1),
                ..default()
            },
        ))
        .id();
    let icon = description.icon.map(|icon| {
        commands
            .spawn((
                IconNode::bundle(icon),
                ImageNode::default().with_color(Color::NONE),
            ))
            .id()
    });
    let name = commands.spawn(text(&description.name)).id();
    let shelf = commands
        .spawn((
            part(),
            Node {
                height: px(NAME_HEIGHT),
                align_items: AlignItems::Center,
                column_gap: px(4),
                padding: UiRect::horizontal(px(2)),
                border: UiRect::bottom(px(1)),
                ..default()
            },
        ))
        .add_children(&icon.into_iter().chain([name]).collect::<Vec<_>>())
        .id();
    let detail = commands.spawn((description.detail.clone(), text(""))).id();
    let detail_row = commands
        .spawn((
            part(),
            Node {
                height: px(DETAIL_HEIGHT),
                padding: UiRect::horizontal(px(2)),
                ..default()
            },
        ))
        .add_child(detail)
        .id();
    let label = commands
        .spawn((
            part(),
            Node {
                position_type: PositionType::Absolute,
                flex_direction: FlexDirection::Column,
                ..default()
            },
        ))
        .add_children(&[shelf, detail_row])
        .id();
    commands
        .spawn((
            Name::new("Callout"),
            Callout {
                target,
                side,
                rise,
                shown: 0.0,
                dot,
                leader,
                label,
                shelf,
                detail_row,
                name,
                detail,
                icon,
            },
            DespawnOnExit(GameState::Match),
            ViewUi::root(camera),
            Node {
                position_type: PositionType::Absolute,
                width: px(0),
                height: px(0),
                display: Display::None,
                ..default()
            },
        ))
        .add_children(&[dot, leader, label]);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::camera::{CameraProjection, RenderTargetInfo};
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::bindings::{BindingSet, SavedControls};
    use crate::button_labels::ButtonLayout;
    use crate::glimpse::DrawnClarity;
    use crate::inventory_overlay::Listing;
    use crate::render::RevealAll;

    /// An app with one view, 100 m wide, on a ship at the origin; returns the ship.
    fn app_with_view() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Font>()
            .init_resource::<UiFont>()
            .init_resource::<SavedControls>()
            .init_resource::<InventoryConfig>()
            .init_resource::<HoldConfig>()
            .init_resource::<CanisterConfig>()
            .init_resource::<SynthesizerConfig>()
            .init_resource::<DrillConfig>()
            .init_resource::<RevealAll>()
            .init_resource::<avian2d::collider_tree::ColliderTrees>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .add_systems(Update, update_callouts);
        let ship = spawn_ship(&mut app);
        let mut camera = Camera::default();
        camera.computed.clip_from_view = OrthographicProjection {
            area: Rect::from_center_size(Vec2::ZERO, Vec2::splat(100.0)),
            ..OrthographicProjection::default_3d()
        }
        .get_clip_from_view();
        camera.computed.target_info = Some(RenderTargetInfo {
            physical_size: UVec2::splat(1000),
            scale_factor: 1.0,
        });
        app.world_mut().spawn((
            PlayerView { index: 0, ship },
            camera,
            Transform::from_xyz(0.0, 0.0, 50.0),
        ));
        (app, ship)
    }

    fn spawn_ship(app: &mut App) -> Entity {
        app.world_mut()
            .spawn((
                Transform::default(),
                Hold::with_capacity(480_000),
                TractorBeam::Idle,
                Clamp::Open,
            ))
            .id()
    }

    fn spawn_pickup(app: &mut App, pickup: Pickup, distance: f32) -> Entity {
        app.world_mut()
            .spawn((
                pickup,
                PickupState::Loose,
                Transform::from_xyz(distance, 0.0, 0.0),
            ))
            .id()
    }

    fn hold_on_beam(app: &mut App, ship: Entity, target: Entity, pull: BeamPull) {
        app.world_mut()
            .entity_mut(ship)
            .insert(TractorBeam::Attached {
                target,
                local_anchor: Vec2::ZERO,
                pull,
                tension: 0.0,
            });
    }

    /// Runs well past the time a callout takes to fade.
    fn settle(app: &mut App) {
        for _ in 0..10 {
            app.update();
        }
    }

    /// The line below the name on the callout on `target`.
    fn detail(app: &mut App, target: Entity) -> String {
        let detail = app
            .world_mut()
            .query::<&Callout>()
            .iter(app.world())
            .find(|callout| callout.target == target)
            .unwrap()
            .detail;
        app.world().get::<PromptText>(detail).unwrap().to_string()
    }

    /// A rock its prospector found is called out for the ship, however far off in view, until it
    /// is clamped to it; that its vein is hidden, until the substances show.
    #[test]
    fn finds_of_the_ships_prospectors_are_called_out() {
        let (mut app, ship) = app_with_view();
        let deposit = SubstanceDeposit::feeding(DepositKind::Halcene, 1.3, &DrillConfig::default());
        let place = |distance: f32| (Asteroid, Transform::from_xyz(distance, 0.0, 0.0));
        let rock = app.world_mut().spawn(place(40.0)).id();
        let out_of_view = app.world_mut().spawn(place(80.0)).id();
        let mut survey = Survey::default();
        survey.finds = [rock, out_of_view]
            .map(|rock| Find {
                rock,
                finding: Finding::Substances(deposit),
            })
            .to_vec();
        app.world_mut().entity_mut(ship).insert(survey);
        settle(&mut app);
        assert_eq!(detail(&mut app, rock), "HIDDEN VEIN  FEEDS 1.3 DRILLS");
        let callouts = |app: &mut App| {
            let world = app.world_mut();
            world.query::<&Callout>().iter(world).count()
        };
        assert_eq!(callouts(&mut app), 1);

        app.world_mut().entity_mut(rock).insert(deposit);
        settle(&mut app);
        assert_eq!(detail(&mut app, rock), "FEEDS 1.3 DRILLS");

        app.world_mut().entity_mut(ship).insert(Clamp::Approaching {
            rock,
            spot: Vec2::ZERO,
            normal: Vec2::X,
            until_tick: 1000,
        });
        settle(&mut app);
        assert_eq!(callouts(&mut app), 0);
    }

    /// A pickup near the ship names the beam's button while the beam is free, the one on the beam
    /// confirm, which is the overlay's while that is open.
    #[test]
    fn a_callout_names_the_button_that_gets_its_pickup() {
        let (mut app, ship) = app_with_view();
        let gamepad = app.world_mut().spawn_empty().id();
        let controller = app
            .world_mut()
            .spawn((
                InputDevice::Gamepad(gamepad),
                ShipBindings::defaults(BindingSet::Gamepad(ButtonLayout::Xbox)),
                ControlledShip(ship),
                InventoryOverlay::Closed,
            ))
            .id();
        let towed = spawn_pickup(&mut app, Pickup::Item(ItemKind::Smoke), 3.0);
        let near = spawn_pickup(&mut app, Pickup::Item(ItemKind::Flare), 2.0);
        settle(&mut app);
        for pickup in [towed, near] {
            assert!(detail(&mut app, pickup).ends_with("[LT] BEAM"));
        }

        hold_on_beam(&mut app, ship, towed, BeamPull::Rope { length: 5.0 });
        settle(&mut app);
        assert!(detail(&mut app, towed).ends_with("[A] TAKE"));
        assert!(detail(&mut app, near).ends_with("KG"));

        app.world_mut()
            .entity_mut(controller)
            .insert(InventoryOverlay::open_on_derelict(&Listing::default()));
        settle(&mut app);
        assert!(detail(&mut app, towed).ends_with("KG"));

        app.world_mut()
            .entity_mut(controller)
            .insert(InventoryOverlay::Closed);
        app.world_mut()
            .entity_mut(ship)
            .insert(Hold::with_capacity(0));
        settle(&mut app);
        for pickup in [towed, near] {
            assert!(detail(&mut app, pickup).ends_with("NO ROOM"));
        }
    }

    /// How strongly the callout on `target` shows, if it has one.
    fn shown(app: &mut App, target: Entity) -> Option<f32> {
        app.world_mut()
            .query::<&Callout>()
            .iter(app.world())
            .find(|callout| callout.target == target)
            .map(|callout| callout.shown)
    }

    const ROPE: BeamPull = BeamPull::Rope { length: 25.0 };

    #[test]
    fn the_thing_on_the_own_beam_is_called_out_at_any_distance() {
        let (mut app, ship) = app_with_view();
        let rocket = || Pickup::Item(ItemKind::Rocket);
        let near: Vec<Entity> = (0..MAX_CALLOUTS)
            .map(|index| spawn_pickup(&mut app, rocket(), 2.0 + index as f32))
            .collect();
        let far = spawn_pickup(&mut app, rocket(), 25.0);
        settle(&mut app);
        assert_eq!(shown(&mut app, far), None);
        assert_eq!(shown(&mut app, near[MAX_CALLOUTS - 1]), Some(1.0));

        // Another ship's beam doesn't count.
        let other_ship = spawn_ship(&mut app);
        hold_on_beam(&mut app, other_ship, far, ROPE);
        settle(&mut app);
        assert_eq!(shown(&mut app, far), None);

        // Caught, it fades in and takes the place of the farthest of the near ones.
        hold_on_beam(&mut app, ship, far, ROPE);
        app.update();
        app.update();
        let fading_in = shown(&mut app, far).unwrap();
        assert!(fading_in > 0.0 && fading_in < 1.0, "{fading_in}");
        settle(&mut app);
        assert_eq!(shown(&mut app, far), Some(1.0));
        assert_eq!(shown(&mut app, near[0]), Some(1.0));
        assert_eq!(shown(&mut app, near[MAX_CALLOUTS - 1]), None);

        hold_on_beam(&mut app, ship, far, BeamPull::TakeIn { until_tick: 100 });
        settle(&mut app);
        assert_eq!(shown(&mut app, far), Some(1.0));

        // Let go, it fades out.
        app.world_mut().entity_mut(ship).insert(TractorBeam::Idle);
        app.update();
        let fading_out = shown(&mut app, far).unwrap();
        assert!(fading_out > 0.0 && fading_out < 1.0, "{fading_out}");
        settle(&mut app);
        assert_eq!(shown(&mut app, far), None);
        assert_eq!(shown(&mut app, near[MAX_CALLOUTS - 1]), Some(1.0));
    }

    #[test]
    fn on_the_beam_only_what_the_view_draws_is_called_out() {
        let (mut app, ship) = app_with_view();
        let canister = app
            .world_mut()
            .spawn((
                Canister::unowned(Substances::of(SubstanceKind::Halcene, 10)),
                DrawnClarity([0.0; crate::camera::MAX_VIEWS]),
                Transform::from_xyz(25.0, 0.0, 0.0),
            ))
            .id();
        hold_on_beam(&mut app, ship, canister, ROPE);
        settle(&mut app);
        assert_eq!(shown(&mut app, canister), None);
        app.world_mut()
            .entity_mut(canister)
            .insert(DrawnClarity([1.0; crate::camera::MAX_VIEWS]));
        settle(&mut app);
        assert_eq!(shown(&mut app, canister), Some(1.0));
    }

    #[test]
    fn a_chunk_of_substances_says_how_many_units_it_is() {
        let (config, chunk) = (
            HoldConfig::default(),
            Pickup::Substances {
                kind: SubstanceKind::Halcene,
                units: 5,
            },
        );
        let detail = |capacity_units: u32| {
            let hold = Hold::with_capacity(capacity_units * config.substance_grams);
            describe_pickup(&chunk, &hold, &config, None)
        };
        for (capacity_units, expected) in [
            (10, prompt!["5 UNITS  16 KG"]),
            // Some of it fits.
            (2, prompt!["5 UNITS  16 KG"]),
            (0, prompt!["5 UNITS  16 KG", "  NO ROOM"]),
        ] {
            assert_eq!(detail(capacity_units).detail, expected);
        }
    }

    #[test]
    fn labels_keep_their_side_until_well_past_the_ship() {
        assert_eq!(side_for(3.0, None), Side::Right);
        assert_eq!(side_for(-3.0, Some(Side::Right)), Side::Right);
        assert_eq!(
            side_for(-SIDE_HYSTERESIS - 1.0, Some(Side::Right)),
            Side::Left
        );
        assert_eq!(rise_for(-3.0, None), Rise::Up);
        assert_eq!(rise_for(3.0, Some(Rise::Up)), Rise::Up);
        assert_eq!(rise_for(SIDE_HYSTERESIS + 1.0, Some(Rise::Up)), Rise::Down);
    }

    #[test]
    fn callouts_reaching_under_the_overlay_are_covered() {
        let frame = Rect::new(0.0, 100.0, 240.0, 600.0);
        let label = |left: f32| Rect::new(left, 300.0, left + 100.0, 328.0);
        // The label reaches under it, the thing is clear of it.
        assert!(is_covered(Vec2::new(320.0, 350.0), label(180.0), frame));
        // The thing lies under it, the label is clear of it.
        assert!(is_covered(Vec2::new(230.0, 350.0), label(250.0), frame));
        assert!(!is_covered(Vec2::new(360.0, 350.0), label(250.0), frame));
    }

    #[test]
    fn stacked_labels_dont_overlap_or_cross_leaders() {
        // Things side by side above the ship, labels up and to the left: the leftmost
        // takes the lowest shelf, so the others' leaders pass inwards of its label.
        let points = [
            Vec2::new(100.0, 100.0),
            Vec2::new(80.0, 100.0),
            Vec2::new(90.0, 100.0),
        ];
        let shelves = stack_shelves(&points, Side::Left, Rise::Up);
        assert_eq!(shelves[1], 100.0 - LEADER_RISE);
        assert_eq!(shelves[2], shelves[1] - ROW_PITCH);
        assert_eq!(shelves[0], shelves[2] - ROW_PITCH);
        // A thing far above the others keeps its own shelf.
        let points = [Vec2::new(100.0, 300.0), Vec2::new(100.0, 100.0)];
        let shelves = stack_shelves(&points, Side::Right, Rise::Up);
        assert_eq!(shelves[1], 100.0 - LEADER_RISE);
        // Below, labels go down.
        let points = [Vec2::new(100.0, 300.0), Vec2::new(110.0, 300.0)];
        let shelves = stack_shelves(&points, Side::Right, Rise::Down);
        assert_eq!(shelves[1], 300.0 + LEADER_RISE);
        assert_eq!(shelves[0], shelves[1] + ROW_PITCH);
    }
}
