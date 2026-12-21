//! HUD (Bevy UI) in the style of an 80s technical drawing: one thin strip at the bottom
//! centre of each view, set in small Departure Mono, with hairline frames, registration marks and column
//! rules like a departures board. Everything is dim; only what needs attention (being seen,
//! a broken shield, low hull, a full hold, the ship's state, the evac) lights up. Lives as
//! long as the match.
//!
//! `SIGNAL` shows how hidden the ship is (PLAN §7.3): `HIDDEN` or `SEEN` from the sim's
//! sights, over a meter of its concealment against the observer closest to seeing it, with
//! a mark where that observer's optics stop beating it.
//!
//! Above the strip (and the salvage and canister prompts) is each view's notice area: short news for its
//! player ([`HudNotice`]), newest at the bottom, each for a few seconds.
//!
//! Over the world, each view also marks the ships its ship knows of but doesn't see (where
//! it lost sight of them, or where its probes track them): a contact blip, fading like the
//! phosphor of a radar screen.

use avian2d::prelude::{Position, SpatialQueryFilter};
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use bevy::ui::UiSystems;
use kyper_net::contacts::{KnownContacts, ServerContact};
use kyper_sim::{TICK_HZ, prelude::*};

use crate::GameState;
use crate::button_labels::ButtonLabels;
use crate::camera::PlayerView;
use crate::input::ControlledShip;
use crate::item_menu::{ReadyItem, ready_item};
use crate::render::{
    CHARGE_CANNON_COLOR, DECOY_COLOR, FLARE_COLOR, GRENADE_LAUNCHER_COLOR, MINE_COLOR,
    MINING_LASER_COLOR, MINING_RIG_COLOR, PROBE_COLOR, REPAIR_KIT_COLOR, ROCKET_COLOR,
    SHIELD_CHARGE_COLOR, SMOKE_COLOR, evac_color,
};
use crate::roster::InputDevice;
use crate::shield::ShieldImpact;
use crate::ui::{self, UiFont};

/// Highlighted text.
const HIGHLIGHT: Color = ui::PAPER;
/// Ordinary values.
const QUIET: Color = Color::srgba(0.933, 0.933, 0.933, 0.5);
/// Labels and hairlines: the specimen's olive-grey line colour.
const LINE: Color = Color::srgba(0.56, 0.56, 0.5, 0.6);
pub(crate) const PANEL_BACKGROUND: Color = Color::srgba(0.02, 0.02, 0.02, 0.55);
const MARK_LENGTH: f32 = 6.0;
/// Gauges: the shield bar, the hull cells, the weapon bar and the item-use bar.
const GAUGE_WIDTH: f32 = 88.0;
const GAUGE_HEIGHT: f32 = 7.0;
const HULL_CELL_GAP: f32 = 3.0;
const SHIELD_COLOR: Color = Color::srgb(0.45, 0.8, 1.0);
const SHIELD_FLASH_SECS: f32 = 0.6;
/// Hull fraction below which the hull lights up.
const LOW_HULL: f32 = 0.35;

/// How long (s) a notice shows, how long it blinks first, and how many a view shows at
/// once (the oldest goes).
const NOTICE_SECS: f32 = 4.0;
const NOTICE_BLINK_SECS: f32 = 0.6;
const MAX_NOTICES: usize = 3;

/// News for the player of the view whose ship is `ship`, in its notice area.
#[derive(Message, Debug, Clone)]
pub struct HudNotice {
    pub ship: Entity,
    pub text: String,
    pub color: Color,
}

/// A view's notice area.
#[derive(Component)]
struct HudNotices;

/// Where a view's prompts go (`crate::salvage`, `crate::canister`), one line each: between
/// the notice area and the strip.
#[derive(Component)]
pub struct HudPrompts;

/// A notice in a notice area, shown from `since_secs` (elapsed time).
#[derive(Component)]
struct NoticeShown {
    since_secs: f32,
}

/// Height (logical px) the second row adds to a two-row strip.
const SECOND_ROW_HEIGHT: f32 = 44.0;

pub fn plugin(app: &mut App) {
    app.add_message::<HudNotice>()
        .add_systems(
            OnEnter(GameState::Match),
            spawn_huds.after(crate::start_match),
        )
        .add_systems(
            Update,
            (post_notices, expire_notices)
                .chain()
                .run_if(in_state(GameState::Match)),
        )
        .add_systems(
            Update,
            (
                update_hud,
                update_gauges,
                update_weapon,
                update_items,
                update_concealment_meter,
                flash_shield_bar,
            )
                .run_if(in_state(GameState::Match)),
        )
        // After the camera has followed its ship, so the blips stay put on the world as it moves.
        .add_systems(
            PostUpdate,
            update_contact_blips
                .after(crate::camera::follow_target)
                .before(UiSystems::Layout)
                .run_if(in_state(GameState::Match)),
        );
}

/// How a view's HUD strip is laid out: one row across the full screen, two in the narrow
/// views of a split screen.
#[derive(Clone, Copy, Debug)]
pub enum HudLayout {
    OneRow,
    TwoRows,
}

impl HudLayout {
    pub fn for_split(split: bool) -> Self {
        if split {
            HudLayout::TwoRows
        } else {
            HudLayout::OneRow
        }
    }

    /// Distance (logical px) of the evac pointers from the view's bottom edge.
    pub fn pointer_bottom_inset(self) -> f32 {
        80.0 + self.extra_height()
    }

    fn extra_height(self) -> f32 {
        match self {
            HudLayout::OneRow => 0.0,
            HudLayout::TwoRows => SECOND_ROW_HEIGHT,
        }
    }

    /// How many of the strip's columns go in its first row: in two rows, the ship's
    /// (`TIME` to `ITEMS`) above the haul's (`HOLD` to `EVAC`), about equally wide.
    fn first_row_columns(self, columns: usize) -> usize {
        match self {
            HudLayout::OneRow => columns,
            HudLayout::TwoRows => 6,
        }
    }

    /// Space (logical px) on each side of a column rule. Tighter in two rows, so each row,
    /// with its longest `STATE` or `EVAC`, fits in half a 1280 px wide screen.
    fn column_gap(self) -> f32 {
        match self {
            HudLayout::OneRow => 10.0,
            HudLayout::TwoRows => 6.0,
        }
    }
}

/// The text fields the HUD rewrites every frame.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum HudField {
    Clock,
    State,
    Hold,
    /// What the drill does, or its button.
    Drill,
    Banked,
    Signature,
    Evac,
}

/// The track behind the shield bar; flashes when the shield breaks.
#[derive(Component, Default)]
struct ShieldTrack {
    flash_secs: f32,
}

#[derive(Component)]
struct ShieldFill;

#[derive(Component)]
struct HullCells;

/// The name of the ship's weapon, or that it is overheated.
#[derive(Component)]
struct WeaponName;

/// The cannon's heat, or how far the charge cannon has charged.
#[derive(Component)]
struct WeaponFill;

/// The ready item (`crate::item_menu`), how many the ship carries, and its button.
#[derive(Component)]
struct ReadyItemText;

/// Fills while an item is being used.
#[derive(Component)]
struct ItemUseFill;

/// Fills with how hidden the ship is.
#[derive(Component)]
struct ConcealmentFill;

/// On the concealment meter: the concealment the observer closest to seeing the ship
/// beats; the ship is seen while the fill stays short of it.
#[derive(Component)]
struct ThreatMark;

pub(crate) fn item_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::ShieldCharge => "CHG",
        ItemKind::RepairKit => "KIT",
        ItemKind::BasicProbe => "PRB",
        ItemKind::DroneProbe => "DRN",
        ItemKind::Rocket => "RKT",
        ItemKind::Mine => "MNE",
        ItemKind::Flare => "FLR",
        ItemKind::Smoke => "SMK",
        ItemKind::Decoy => "DCY",
        ItemKind::MiningRig => "RIG",
    }
}

pub(crate) fn item_color(kind: ItemKind) -> Color {
    match kind {
        ItemKind::ShieldCharge => SHIELD_CHARGE_COLOR,
        ItemKind::RepairKit => REPAIR_KIT_COLOR,
        ItemKind::BasicProbe | ItemKind::DroneProbe => PROBE_COLOR,
        ItemKind::Rocket => ROCKET_COLOR,
        ItemKind::Mine => MINE_COLOR,
        ItemKind::Flare => FLARE_COLOR,
        ItemKind::Smoke => SMOKE_COLOR,
        ItemKind::Decoy => DECOY_COLOR,
        ItemKind::MiningRig => MINING_RIG_COLOR,
    }
}

fn gauge_track() -> impl Bundle {
    (
        Node {
            width: px(GAUGE_WIDTH),
            height: px(GAUGE_HEIGHT),
            ..default()
        },
        BackgroundColor(LINE.with_alpha(0.25)),
    )
}

/// One HUD per view, showing its ship. Its elements find the ship through the camera
/// they target.
pub(crate) fn spawn_huds(
    mut commands: Commands,
    font: Res<UiFont>,
    views: Query<Entity, With<PlayerView>>,
) {
    let layout = HudLayout::for_split(views.iter().count() > 1);
    for camera in &views {
        spawn_hud(&mut commands, &font, camera, layout);
    }
}

fn spawn_hud(commands: &mut Commands, font: &UiFont, camera: Entity, layout: HudLayout) {
    let notices = commands
        .spawn((
            HudNotices,
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(4),
                ..default()
            },
        ))
        .id();
    let prompts = commands
        .spawn((
            HudPrompts,
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .id();
    let strip = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(px(10), px(6)),
                row_gap: px(6),
                border: UiRect::all(px(1)),
                ..default()
            },
            BackgroundColor(PANEL_BACKGROUND),
            BorderColor::all(LINE),
        ))
        .id();
    // Stacked, so however many lines the notices and prompts wrap to, they push what is
    // above them up instead of drawing over it.
    commands
        .spawn((
            DespawnOnExit(GameState::Match),
            UiTargetCamera(camera),
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                bottom: px(18),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(6),
                ..default()
            },
        ))
        .add_children(&[notices, prompts, strip]);
    for mark in registration_marks() {
        let mark = commands.spawn((mark, BorderColor::all(QUIET))).id();
        commands.entity(strip).add_child(mark);
    }

    let shield = commands
        .spawn((
            ShieldTrack::default(),
            gauge_track(),
            children![(
                ShieldFill,
                Node {
                    height: percent(100),
                    ..default()
                },
                BackgroundColor(SHIELD_COLOR)
            )],
        ))
        .id();
    let hull = commands
        .spawn((
            HullCells,
            Node {
                width: px(GAUGE_WIDTH),
                height: px(GAUGE_HEIGHT),
                column_gap: px(HULL_CELL_GAP),
                ..default()
            },
        ))
        .id();
    // The ready item above a bar that fills while one is in use, so the column never
    // changes size.
    let items = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                ..default()
            },
            children![
                (ReadyItemText, font.text("", ui::TEXT, QUIET)),
                (
                    Node {
                        width: percent(100),
                        height: px(2),
                        ..default()
                    },
                    BackgroundColor(LINE.with_alpha(0.25)),
                    children![(
                        ItemUseFill,
                        Node {
                            height: percent(100),
                            width: percent(0),
                            ..default()
                        },
                        BackgroundColor(QUIET)
                    )],
                ),
            ],
        ))
        .id();
    // The weapon's name above a bar: its heat or its charge.
    let weapon = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                ..default()
            },
            children![
                (WeaponName, font.text("", ui::TEXT, QUIET)),
                (
                    Node {
                        width: percent(100),
                        height: px(2),
                        ..default()
                    },
                    BackgroundColor(LINE.with_alpha(0.25)),
                    children![(
                        WeaponFill,
                        Node {
                            height: percent(100),
                            width: percent(0),
                            ..default()
                        },
                        BackgroundColor(QUIET)
                    )],
                ),
            ],
        ))
        .id();
    // `HIDDEN` / `SEEN` above the concealment meter.
    let signature = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                ..default()
            },
            children![
                (
                    font.text("", ui::TEXT, QUIET),
                    Node {
                        padding: UiRect::horizontal(px(3)),
                        align_self: AlignSelf::Start,
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    HudField::Signature,
                ),
                (
                    Node {
                        width: percent(100),
                        height: px(3),
                        ..default()
                    },
                    BackgroundColor(LINE.with_alpha(0.25)),
                    children![
                        (
                            ConcealmentFill,
                            Node {
                                height: percent(100),
                                width: percent(0),
                                ..default()
                            },
                            BackgroundColor(QUIET)
                        ),
                        (
                            ThreatMark,
                            Node {
                                position_type: PositionType::Absolute,
                                width: px(1),
                                top: px(-2),
                                bottom: px(-2),
                                ..default()
                            },
                            BackgroundColor(HIGHLIGHT),
                            Visibility::Hidden,
                        ),
                    ],
                ),
            ],
        ))
        .id();

    let clock = text_value(commands, font, HudField::Clock);
    let state = text_value(commands, font, HudField::State);
    let hold = text_value(commands, font, HudField::Hold);
    let drill = text_value(commands, font, HudField::Drill);
    let banked = text_value(commands, font, HudField::Banked);
    let evac = text_value(commands, font, HudField::Evac);
    let columns = [
        column(commands, font, "TIME", clock, 40.0),
        column(commands, font, "STATE", state, 132.0),
        column(commands, font, "SHIELD", shield, GAUGE_WIDTH),
        column(commands, font, "HULL", hull, GAUGE_WIDTH),
        column(commands, font, "GUN", weapon, 84.0),
        column(commands, font, "ITEM", items, 76.0),
        column(commands, font, "HOLD", hold, 64.0),
        column(commands, font, "DRILL", drill, 60.0),
        column(commands, font, "BANKED", banked, 44.0),
        column(commands, font, "SIGNAL", signature, 56.0),
        column(commands, font, "EVAC", evac, 150.0),
    ];
    let first_row = layout.first_row_columns(columns.len());
    let (first, second) = columns.split_at(first_row);
    for (index, row_columns) in [first, second]
        .into_iter()
        .filter(|row| !row.is_empty())
        .enumerate()
    {
        if index > 0 {
            let rule = commands
                .spawn((
                    Node {
                        height: px(1),
                        ..default()
                    },
                    BackgroundColor(LINE),
                ))
                .id();
            commands.entity(strip).add_child(rule);
        }
        let row = commands
            .spawn(Node {
                align_items: AlignItems::Stretch,
                column_gap: px(layout.column_gap()),
                ..default()
            })
            .id();
        commands.entity(strip).add_child(row);
        for (index, &column) in row_columns.iter().enumerate() {
            if index > 0 {
                let rule = commands
                    .spawn((
                        Node {
                            width: px(1),
                            ..default()
                        },
                        BackgroundColor(LINE),
                    ))
                    .id();
                commands.entity(row).add_child(rule);
            }
            commands.entity(row).add_child(column);
        }
    }
}

fn text_value(commands: &mut Commands, font: &UiFont, field: HudField) -> Entity {
    commands.spawn((font.text("", ui::TEXT, QUIET), field)).id()
}

/// A labelled column. Fixed widths keep the strip from jittering as values change length.
fn column(
    commands: &mut Commands,
    font: &UiFont,
    label: &str,
    value: Entity,
    width: f32,
) -> Entity {
    let label = commands.spawn(font.text(label, ui::TEXT, LINE)).id();
    commands
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            row_gap: px(2),
            min_width: px(width),
            flex_shrink: 0.0,
            ..default()
        })
        .add_children(&[label, value])
        .id()
}

/// L-shaped marks just outside each corner, like the crop marks on a drawing sheet.
fn registration_marks() -> [Node; 4] {
    corner_marks(MARK_LENGTH, px(-MARK_LENGTH * 0.5 - 1.0))
}

/// L-shaped marks `length` long at each corner, `offset` from it (negative: outside).
fn corner_marks(length: f32, offset: Val) -> [Node; 4] {
    let mark = |left, right, top, bottom, border| Node {
        position_type: PositionType::Absolute,
        width: px(length),
        height: px(length),
        left,
        right,
        top,
        bottom,
        border,
        ..default()
    };
    let (thin, none) = (px(1), px(0));
    [
        mark(
            offset,
            Val::Auto,
            offset,
            Val::Auto,
            UiRect::new(thin, none, thin, none),
        ),
        mark(
            Val::Auto,
            offset,
            offset,
            Val::Auto,
            UiRect::new(none, thin, thin, none),
        ),
        mark(
            offset,
            Val::Auto,
            Val::Auto,
            offset,
            UiRect::new(thin, none, none, thin),
        ),
        mark(
            Val::Auto,
            offset,
            Val::Auto,
            offset,
            UiRect::new(none, thin, none, thin),
        ),
    ]
}

/// The ship of the view a HUD element shows on.
fn viewed_ship(views: &Query<&PlayerView>, camera: &ComputedUiTargetCamera) -> Option<Entity> {
    camera
        .get()
        .and_then(|camera| views.get(camera).ok())
        .map(|view| view.ship)
}

/// Shield bar, and one hull cell per gun hit the full hull takes: a cell stays lit while
/// any of its hit is left, so the lit cells count the hits to death.
fn update_gauges(
    mut commands: Commands,
    weapon: Res<CannonConfig>,
    views: Query<&PlayerView>,
    ships: Query<(&Health, &Shield, Option<&ShipInactive>)>,
    mut shield_fills: Query<(&mut Node, &ComputedUiTargetCamera), With<ShieldFill>>,
    hull_cells: Query<(Entity, Option<&Children>, &ComputedUiTargetCamera), With<HullCells>>,
    mut cell_colors: Query<&mut BackgroundColor, (Without<ShieldTrack>, Without<ShieldFill>)>,
) {
    for (mut shield_fill, camera) in &mut shield_fills {
        let Some(Ok((_, shield, _))) = viewed_ship(&views, camera).map(|ship| ships.get(ship))
        else {
            continue;
        };
        let fill = percent(shield.fraction() * 100.0);
        if shield_fill.width != fill {
            shield_fill.width = fill;
        }
    }

    for (cells_node, cells, camera) in &hull_cells {
        let Some(Ok((health, _, inactive))) =
            viewed_ship(&views, camera).map(|ship| ships.get(ship))
        else {
            continue;
        };
        let count = (health.max / weapon.damage).ceil().max(1.0) as usize;
        if cells.map_or(0, |cells| cells.len()) != count {
            commands.entity(cells_node).despawn_children();
            commands.entity(cells_node).with_children(|parent| {
                for _ in 0..count {
                    parent.spawn((
                        Node {
                            flex_grow: 1.0,
                            ..default()
                        },
                        BackgroundColor(LINE.with_alpha(0.25)),
                    ));
                }
            });
            continue;
        }
        let lit = (health.current.max(0.0) / weapon.damage).ceil() as usize;
        let low_hull = inactive.is_none() && health.fraction() < LOW_HULL;
        let lit_color = if low_hull { HIGHLIGHT } else { QUIET };
        for (index, &cell) in cells.into_iter().flatten().enumerate() {
            if let Ok(mut color) = cell_colors.get_mut(cell) {
                let color_now = if index < lit {
                    lit_color
                } else {
                    LINE.with_alpha(0.25)
                };
                color.set_if_neq(BackgroundColor(color_now));
            }
        }
    }
}

fn update_weapon(
    tick: Res<SimTick>,
    config: Res<CannonConfig>,
    charge_config: Res<ChargeCannonConfig>,
    launcher_config: Res<GrenadeLauncherConfig>,
    views: Query<&PlayerView>,
    ships: Query<(&Weapons, &ShipInput, &Hold)>,
    mut names: Query<(&mut Text, &mut TextColor, &ComputedUiTargetCamera), With<WeaponName>>,
    mut fills: Query<(&mut Node, &mut BackgroundColor, &ComputedUiTargetCamera), With<WeaponFill>>,
) {
    // What the strip shows for a weapon: its name, the name's colour, and the bar.
    let shown = |(weapons, input, _): (&Weapons, &ShipInput, &Hold)| match *weapons.active() {
        // The bar is full while the beam is on.
        Weapon::MiningLaser(_) => {
            let on = if weapons.fires_mining_laser(input) {
                1.0
            } else {
                0.0
            };
            ("LASER", MINING_LASER_COLOR, on, MINING_LASER_COLOR)
        }
        Weapon::Cannon(Cannon {
            heat: Heat::Firing(level),
            ..
        }) => ("CANNON", QUIET, level, QUIET),
        Weapon::Cannon(Cannon {
            heat: Heat::Overheated { until_tick },
            ..
        }) => {
            let left =
                until_tick.saturating_sub(tick.0) as f32 / config.overheat_ticks.max(1) as f32;
            ("HOT", HIGHLIGHT, left.clamp(0.0, 1.0), HIGHLIGHT)
        }
        Weapon::ChargeCannon(ChargeCannon { charge, .. }) => {
            let level = match charge {
                Charge::Idle => 0.0,
                Charge::Charging { since_tick } => charge_config.charge(since_tick, tick.0),
            };
            ("CHARGE", CHARGE_CANNON_COLOR, level, CHARGE_CANNON_COLOR)
        }
        // The bar drains while the next shell loads, like an overheated cannon's lock.
        Weapon::GrenadeLauncher(GrenadeLauncher { next_fire_tick }) => {
            let left = next_fire_tick.saturating_sub(tick.0) as f32
                / launcher_config.cooldown_ticks.max(1) as f32;
            (
                "LAUNCHER",
                GRENADE_LAUNCHER_COLOR,
                left.clamp(0.0, 1.0),
                GRENADE_LAUNCHER_COLOR,
            )
        }
    };
    for (mut text, mut color, camera) in &mut names {
        let Some(Ok(ship)) = viewed_ship(&views, camera).map(|ship| ships.get(ship)) else {
            continue;
        };
        let (name, name_color, ..) = shown(ship);
        // How many spares the swap button brings up.
        let name = match ship.2.weapons().len() {
            0 => name.to_owned(),
            spares => format!("{name} +{spares}"),
        };
        if text.0 != name {
            text.0 = name;
        }
        color.set_if_neq(TextColor(name_color));
    }
    for (mut node, mut color, camera) in &mut fills {
        let Some(Ok(ship)) = viewed_ship(&views, camera).map(|ship| ships.get(ship)) else {
            continue;
        };
        let (.., level, bar_color) = shown(ship);
        color.set_if_neq(BackgroundColor(bar_color));
        let width = percent(level * 100.0);
        if node.width != width {
            node.width = width;
        }
    }
}

/// The concealment meter: how hidden the view's ship is from the observer closest to
/// seeing it, among those the client knows of (ships and hazards with optics, in line of
/// sight and within their optics' range), and the concealment that observer beats at its
/// distance. Without one, the bar is the concealment without fog in between, and no mark.
fn update_concealment_meter(
    tick: Res<SimTick>,
    light_config: Res<LightConfig>,
    surroundings: Surroundings,
    views: Query<&PlayerView>,
    ships: Query<(&Position, Option<&Exposure>), Without<ShipInactive>>,
    observers: Query<(Entity, &Position, &Optics), Without<ShipInactive>>,
    mut fills: Query<(&mut Node, &ComputedUiTargetCamera), With<ConcealmentFill>>,
    mut marks: Query<
        (&mut Node, &mut Visibility, &ComputedUiTargetCamera),
        (With<ThreatMark>, Without<ConcealmentFill>),
    >,
) {
    // (concealment, threshold of the observer closest to seeing the ship) per ship.
    let meter = |ship: Entity| -> Option<(f32, Option<f32>)> {
        let (position, exposure) = ships.get(ship).ok()?;
        let here = position.0;
        let exposed = exposure.is_some_and(|exposure| tick.0 < exposure.until_tick);
        let filter = SpatialQueryFilter::from_excluded_entities([ship]);
        let cover = surroundings.cover(here, exposed, &filter);
        let closest = observers
            .iter()
            .filter(|(observer, ..)| *observer != ship)
            .filter_map(|(_, observer, optics)| {
                let distance = observer.0.distance(here);
                if distance <= light_config.sensor_radius {
                    return Some((surroundings.concealment(&cover, observer.0, here), 1.0));
                }
                if distance > optics.range || surroundings.blocked(observer.0, here, &filter) {
                    return None;
                }
                let concealment = surroundings.concealment(&cover, observer.0, here);
                Some((concealment, optics.threshold(distance)))
            })
            .min_by(|(a, a_threshold), (b, b_threshold)| {
                (a - a_threshold).total_cmp(&(b - b_threshold))
            });
        Some(match closest {
            Some((concealment, threshold)) => (concealment, Some(threshold)),
            None => (surroundings.config.concealment(&cover, 0.0), None),
        })
    };
    for (mut node, camera) in &mut fills {
        let shown = viewed_ship(&views, camera).and_then(meter);
        let width = percent(shown.map_or(0.0, |(concealment, _)| concealment) * 100.0);
        if node.width != width {
            node.width = width;
        }
    }
    for (mut node, mut visibility, camera) in &mut marks {
        let threshold = viewed_ship(&views, camera)
            .and_then(meter)
            .and_then(|(_, threshold)| threshold);
        match threshold {
            Some(threshold) => {
                let left = percent(threshold * 100.0);
                if node.left != left {
                    node.left = left;
                }
                visibility.set_if_neq(Visibility::Inherited);
            }
            None => {
                visibility.set_if_neq(Visibility::Hidden);
            }
        }
    }
}

fn update_items(
    tick: Res<SimTick>,
    config: Res<ItemConfig>,
    views: Query<&PlayerView>,
    ships: Query<(&Hold, &ItemUse)>,
    controllers: Query<(&InputDevice, &ControlledShip, &ReadyItem)>,
    labels: ButtonLabels,
    mut ready_texts: Query<
        (&mut Text, &mut TextColor, &ComputedUiTargetCamera),
        With<ReadyItemText>,
    >,
    mut fills: Query<(&mut Node, &mut BackgroundColor, &ComputedUiTargetCamera), With<ItemUseFill>>,
) {
    for (mut text, mut color, camera) in &mut ready_texts {
        let Some(ship) = viewed_ship(&views, camera) else {
            continue;
        };
        let Ok((hold, _)) = ships.get(ship) else {
            continue;
        };
        let Some((device, _, chosen)) = controllers
            .iter()
            .find(|(_, controlled, _)| controlled.0 == ship)
        else {
            continue;
        };
        let button = labels.label(*device, "R", GamepadButton::RightTrigger);
        let (content, ink) = match ready_item(*chosen, hold) {
            Some(kind) => (
                format!("{} {} [{button}]", item_name(kind), hold.count(kind)),
                item_color(kind),
            ),
            None => (format!("--- [{button}]"), QUIET),
        };
        if text.0 != content {
            text.0 = content;
        }
        color.set_if_neq(TextColor(ink));
    }
    for (mut fill_node, mut color, camera) in &mut fills {
        let Some(Ok((_, item_use))) = viewed_ship(&views, camera).map(|ship| ships.get(ship))
        else {
            continue;
        };
        let progress = match *item_use {
            ItemUse::Idle => 0.0,
            ItemUse::Using { kind, done_tick } => {
                color.set_if_neq(BackgroundColor(item_color(kind)));
                let left = done_tick.saturating_sub(tick.0) as f32 / config.use_ticks.max(1) as f32;
                (1.0 - left).clamp(0.0, 1.0)
            }
        };
        let width = percent(progress * 100.0);
        if fill_node.width != width {
            fill_node.width = width;
        }
    }
}

fn flash_shield_bar(
    time: Res<Time>,
    mut impacts: MessageReader<ShieldImpact>,
    views: Query<&PlayerView>,
    mut tracks: Query<(
        &mut ShieldTrack,
        &mut BackgroundColor,
        &ComputedUiTargetCamera,
    )>,
) {
    let broken: Vec<Entity> = impacts
        .read()
        .filter_map(|impact| match *impact {
            ShieldImpact::Break { entity } => Some(entity),
            ShieldImpact::Hit { .. } => None,
        })
        .collect();
    for (mut track, mut color, camera) in &mut tracks {
        if viewed_ship(&views, camera).is_some_and(|ship| broken.contains(&ship)) {
            track.flash_secs = SHIELD_FLASH_SECS;
        }
        track.flash_secs = (track.flash_secs - time.delta_secs()).max(0.0);
        // Blinks while it fades, so the empty bar catches the eye.
        let blink = (track.flash_secs * 10.0).fract() < 0.5;
        let strength = if blink {
            track.flash_secs / SHIELD_FLASH_SECS
        } else {
            0.0
        };
        color.set_if_neq(BackgroundColor(
            LINE.with_alpha(0.25).mix(&HIGHLIGHT, strength),
        ));
    }
}

/// What a view's HUD text fields show about its ship.
struct HudText {
    clock: String,
    state: String,
    hold: String,
    drill: String,
    banked: String,
    signature: &'static str,
    evac: String,
    seen: bool,
    inactive: bool,
    hold_full: bool,
    /// The drill flies the ship in or holds it on its rock: its pilot can't fly it.
    drill_busy: bool,
    evac_color: Color,
}

/// How long the HUD says the lane was blocked before it counts down the cooldown.
const LANE_BLOCKED_SECS: f64 = 2.0;

fn update_hud(
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<TransportConfig>,
    hold_config: Res<HoldConfig>,
    drill_config: Res<DrillConfig>,
    views: Query<(Entity, &PlayerView)>,
    ships: Query<(
        &Hold,
        &Drill,
        &Haul,
        &BeaconCharge,
        &TractorBeam,
        Option<&ShipInactive>,
    )>,
    observers: Query<&Sight, Without<ShipInactive>>,
    transports: Query<(Entity, &Transport)>,
    labels: ButtonLabels,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    mut fields: Query<(
        &HudField,
        &mut Text,
        &mut TextColor,
        Option<&mut BackgroundColor>,
        &ComputedUiTargetCamera,
    )>,
) {
    let secs = |until: u64| until.saturating_sub(tick.0) as f64 / TICK_HZ;
    let clock = running.map_or_else(
        || "--:--".to_string(),
        |running| ui::clock(secs(running.end_tick)),
    );
    let hud_text = |local: Entity| -> Option<HudText> {
        let (hold, drill, haul, charge, beam, inactive) = ships.get(local).ok()?;
        // Ours, unless it is leaving empty or its cooldown is over: then we can call another
        // one. One that is coming for us goes before one hauling our last load away.
        let (own_transport_entity, own_transport) = transports
            .iter()
            .filter(|(_, transport)| {
                transport.caller == local
                    && match transport.state {
                        TransportState::Aborted { .. } => transport.holds_off_caller(*tick),
                        TransportState::WarpingIn { .. }
                        | TransportState::Waiting { .. }
                        | TransportState::Loading { .. }
                        | TransportState::Departing { .. }
                        | TransportState::Hauling { .. } => true,
                        TransportState::LeavingEmpty { .. } => false,
                    }
            })
            .min_by_key(|(_, transport)| !transport.is_coming_for_caller())
            .unzip();
        let tethered = matches!(*beam, TractorBeam::Attached { target, .. } if Some(target) == own_transport_entity);
        let enemy_transports = transports
            .iter()
            .filter(|(_, transport)| transport.caller != local)
            .count();
        let device = controllers
            .iter()
            .find(|(_, ship)| ship.0 == local)
            .map(|(device, _)| *device);
        let beacon = device.map_or("X", |device| labels.label(device, "X", GamepadButton::West));
        let drill_button = device.map_or("F", |device| {
            labels.label(device, "F", GamepadButton::South)
        });

        let state = match inactive {
            Some(ShipInactive::Destroyed {
                respawn_tick: Some(respawn_tick),
                ..
            }) => {
                format!("DESTROYED T-{:.1}S", secs(*respawn_tick))
            }
            Some(ShipInactive::Destroyed {
                respawn_tick: None, ..
            }) => "DESTROYED / OUT".to_string(),
            Some(ShipInactive::Aboard) => {
                let load = own_transport.map_or(0, |transport| transport.load().units());
                format!("ABOARD / {load:03}")
            }
            Some(ShipInactive::Extracted {
                banked,
                respawn_tick: Some(respawn_tick),
            }) => {
                format!(
                    "EXTRACTED +{} CR T-{:.1}S",
                    banked.credits(),
                    secs(*respawn_tick)
                )
            }
            Some(ShipInactive::Extracted {
                banked,
                respawn_tick: None,
            }) => format!("EXTRACTED +{} CR / OUT", banked.credits()),
            None => "ACTIVE".to_string(),
        };
        // From the sim's visibility, not the lighting: hidden means no other ship sees us.
        let seen =
            inactive.is_none() && observers.iter().any(|sight| sight.visible.contains(&local));
        let signature = match (inactive, seen) {
            (Some(_), _) => "----",
            (None, true) => "SEEN",
            (None, false) => "HIDDEN",
        };

        let (evac, evac_highlight) = match own_transport {
            Some(transport) => {
                let (load, capacity) = (transport.load().units(), config.capacity());
                let text = match transport.state {
                    TransportState::WarpingIn { warp_tick, .. } => {
                        format!("WARP T-{:.0}S / CLEAR LANE", secs(warp_tick))
                    }
                    // Says why first, then how long until the next call.
                    TransportState::Aborted { retry_tick }
                        if secs(retry_tick)
                            > config.abort_cooldown_ticks as f64 / TICK_HZ - LANE_BLOCKED_SECS =>
                    {
                        "LANE BLOCKED".to_string()
                    }
                    TransportState::Aborted { retry_tick } => {
                        format!("COOLDOWN T-{:.0}S", secs(retry_tick))
                    }
                    TransportState::Waiting { departs_tick } if load == 0 => {
                        format!("WAITING T-{:.0}S", secs(departs_tick))
                    }
                    // Canisters it collected.
                    TransportState::Waiting { departs_tick } => {
                        format!("WAITING +{load} T-{:.0}S", secs(departs_tick))
                    }
                    TransportState::Loading { departs_tick } if tethered => {
                        format!(
                            "LOADING {load:02}/{:02} T-{:.0}S",
                            capacity,
                            secs(departs_tick)
                        )
                    }
                    TransportState::Loading { departs_tick } => {
                        format!(
                            "TETHER IT {load:02}/{:02} T-{:.0}S",
                            capacity,
                            secs(departs_tick)
                        )
                    }
                    TransportState::Departing {
                        course: Course::Heading(_),
                        ..
                    } => "DEPARTING".to_string(),
                    TransportState::Departing {
                        course: Course::Holding,
                        ..
                    } => "HOLDING FOR A GAP".to_string(),
                    // Still taking crystals as it leaves.
                    TransportState::Hauling {
                        loads_until_tick, ..
                    } if tick.0 < loads_until_tick && tethered => {
                        format!(
                            "LOADING {load:02}/{:02} / LEAVING T-{:.0}S",
                            capacity,
                            secs(loads_until_tick)
                        )
                    }
                    TransportState::Hauling {
                        loads_until_tick, ..
                    } if tick.0 < loads_until_tick => {
                        format!(
                            "TETHER IT {load:02}/{:02} / LEAVING T-{:.0}S",
                            capacity,
                            secs(loads_until_tick)
                        )
                    }
                    TransportState::Hauling {
                        course: Course::Heading(_),
                        ..
                    } => format!("HAULING +{load}"),
                    TransportState::Hauling {
                        course: Course::Holding,
                        ..
                    } => format!("HAULING +{load} / HOLDING"),
                    TransportState::LeavingEmpty { .. } => "MISSED".to_string(),
                };
                (text, evac_color(true))
            }
            None if charge.held_ticks > 0 => (
                format!(
                    "CALLING {:03.0}%",
                    charge.held_ticks as f32 / config.beacon_hold_ticks as f32 * 100.0
                ),
                HIGHLIGHT,
            ),
            // Enemy transports are worth intercepting; the edge arrows point to them.
            None if enemy_transports > 0 => (
                format!("READY [{beacon}] / {enemy_transports} ENEMY"),
                QUIET,
            ),
            None => (format!("READY / HOLD [{beacon}]"), QUIET),
        };
        Some(HudText {
            clock: clock.clone(),
            state,
            // Crystals, what they are worth, and how full the hold is with everything in it.
            hold: format!(
                "{:02} {} CR / {:.0}%",
                hold.crystals().units(),
                hold.crystals().credits(),
                hold.fill(&hold_config) * 100.0
            ),
            drill: match drill.stage(tick.0, &drill_config) {
                DrillStage::Idle => format!("[{drill_button}]"),
                DrillStage::Approaching => "APPROACH".to_string(),
                DrillStage::Clamping => "CLAMPING".to_string(),
                DrillStage::Biting => "BITING".to_string(),
                DrillStage::Drilling => "DRILLING".to_string(),
                DrillStage::Releasing => "RELEASE".to_string(),
            },
            banked: format!("{:03} CR", haul.crystals.credits()),
            signature,
            evac,
            seen,
            inactive: inactive.is_some(),
            hold_full: hold.room_for_crystals(&hold_config) == 0,
            drill_busy: *drill != Drill::Idle,
            evac_color: evac_highlight,
        })
    };
    let texts: Vec<(Entity, HudText)> = views
        .iter()
        .filter_map(|(camera, view)| Some((camera, hud_text(view.ship)?)))
        .collect();

    let highlight_if = |important: bool| if important { HIGHLIGHT } else { QUIET };
    for (field, mut text, mut color, background, camera) in &mut fields {
        let Some((_, hud)) = texts
            .iter()
            .find(|(view_camera, _)| camera.get() == Some(*view_camera))
        else {
            continue;
        };
        let content = match field {
            HudField::Clock => &hud.clock,
            HudField::State => &hud.state,
            HudField::Hold => &hud.hold,
            HudField::Drill => &hud.drill,
            HudField::Banked => &hud.banked,
            HudField::Signature => hud.signature,
            HudField::Evac => &hud.evac,
        };
        if text.0 != *content {
            text.0 = content.to_string();
        }
        // Being seen is the one thing worth shouting about: an inverted block.
        let (ink, fill) = match field {
            HudField::Signature if hud.seen => (PANEL_BACKGROUND.with_alpha(1.0), HIGHLIGHT),
            HudField::Signature => (QUIET, Color::NONE),
            HudField::Clock => (QUIET, Color::NONE),
            HudField::State => (highlight_if(hud.inactive), Color::NONE),
            HudField::Hold => (highlight_if(hud.hold_full), Color::NONE),
            HudField::Drill => (highlight_if(hud.drill_busy), Color::NONE),
            HudField::Banked => (QUIET, Color::NONE),
            HudField::Evac => (hud.evac_color, Color::NONE),
        };
        color.set_if_neq(TextColor(ink));
        if let Some(mut background) = background {
            background.set_if_neq(BackgroundColor(fill));
        }
    }
}

/// Contact blip: corner marks around where the ship was last known, and a tick off
/// one side for the way it was moving (logical px).
const BLIP_SIZE: f32 = 14.0;
const BLIP_MARK_LENGTH: f32 = 4.0;
const BLIP_VELOCITY_TICK_LENGTH: f32 = 7.0;
/// Below this speed (m/s) the blip has no velocity tick.
const BLIP_MIN_SPEED: f32 = 0.5;
/// The phosphor flash at the moment of the contact falls to 1/e in this time (s), so it
/// has all but faded after about 2 s.
const PHOSPHOR_DECAY_SECS: f32 = 0.6;
/// The faint afterglow left once the flash has faded, which runs out when the memory
/// drops the contact.
const PHOSPHOR_AFTERGLOW: f32 = 0.18;
/// How much the blip's brightness flickers, and how fast (Hz).
const PHOSPHOR_FLICKER: f32 = 0.2;
const PHOSPHOR_FLICKER_HZ: f32 = 11.0;

/// Marks where the view's ship last knew of a ship: one blip per contact it knows
/// ([`KnownContacts`]), for the view its `UiTargetCamera` targets.
#[derive(Component)]
struct ContactBlip {
    /// As the server knows it, so a contact the server takes over keeps its blip.
    ship: Entity,
    tick: u64,
}

#[derive(Component)]
struct BlipVelocityTick;

/// How bright (0..1) a blip is `age_secs` after the contact, for a memory that lasts
/// `memory_secs`.
fn phosphor_brightness(age_secs: f32, memory_secs: f32) -> f32 {
    let flash = (-age_secs / PHOSPHOR_DECAY_SECS).exp();
    let remembered = (1.0 - age_secs / memory_secs.max(f32::EPSILON)).clamp(0.0, 1.0);
    flash.max(PHOSPHOR_AFTERGLOW) * remembered
}

/// Keeps one blip per contact in each view's ship's memory: spawns new ones, drops
/// those the memory no longer holds, and moves and fades the rest.
fn update_contact_blips(
    mut commands: Commands,
    tick: Res<SimTick>,
    time: Res<Time>,
    config: Res<LightConfig>,
    views: Query<(Entity, &PlayerView, &Camera, &Transform)>,
    known_contacts: KnownContacts,
    mut blips: Query<
        (Entity, &ContactBlip, &UiTargetCamera, &mut Node, &Children),
        Without<BlipVelocityTick>,
    >,
    mut marks: Query<&mut BorderColor>,
    mut velocity_ticks: Query<
        (&mut Node, &mut UiTransform, &mut BackgroundColor),
        With<BlipVelocityTick>,
    >,
) {
    let memories: EntityHashMap<Vec<ServerContact>> = views
        .iter()
        .map(|(camera, view, ..)| (camera, known_contacts.of(view.ship)))
        .collect();
    let memory = |camera: Entity| memories.get(&camera);
    let remembered = |blip: &ContactBlip, camera: Entity| -> Option<ServerContact> {
        memory(camera)?
            .iter()
            .find(|contact| contact.ship == blip.ship && contact.tick == blip.tick)
            .copied()
    };

    let mut shown: Vec<(Entity, Entity, u64)> = Vec::new();
    let memory_secs = config.contact_memory_ticks as f32 / TICK_HZ as f32;
    for (blip_entity, blip, target, mut node, children) in &mut blips {
        let Some(contact) = remembered(blip, target.entity()) else {
            commands.entity(blip_entity).despawn();
            continue;
        };
        shown.push((target.entity(), blip.ship, blip.tick));
        let Ok((_, _, camera, camera_transform)) = views.get(target.entity()) else {
            continue;
        };
        let camera_transform = GlobalTransform::from(*camera_transform);
        let Some(viewport) = camera.logical_viewport_rect() else {
            continue;
        };
        let project = |point: Vec2| {
            camera
                .world_to_viewport(&camera_transform, point.extend(0.0))
                .ok()
                .map(|screen| screen - viewport.min)
        };
        // Hidden outside its own view, so it can't show in the other half of a split screen.
        let in_view =
            |screen: &Vec2| Rect::from_corners(Vec2::ZERO, viewport.size()).contains(*screen);
        let Some(screen) = project(contact.position).filter(in_view) else {
            node.display = Display::None;
            continue;
        };
        node.display = Display::Flex;
        node.left = px(screen.x - BLIP_SIZE * 0.5);
        node.top = px(screen.y - BLIP_SIZE * 0.5);

        let age_secs = tick.0.saturating_sub(contact.tick) as f32 / TICK_HZ as f32;
        let flicker = 1.0
            - PHOSPHOR_FLICKER
                * (0.5
                    + 0.5
                        * (time.elapsed_secs() * PHOSPHOR_FLICKER_HZ * std::f32::consts::TAU)
                            .sin());
        let color = HIGHLIGHT.with_alpha(phosphor_brightness(age_secs, memory_secs) * flicker);
        // Projected, so the tick points the way the ship moved on screen.
        let heading = (contact.velocity.length() >= BLIP_MIN_SPEED)
            .then(|| project(contact.position + contact.velocity.normalize()))
            .flatten()
            .map(|ahead| (ahead - screen).normalize_or_zero())
            .filter(|heading| *heading != Vec2::ZERO);
        for &child in children {
            if let Ok(mut border) = marks.get_mut(child) {
                border.set_if_neq(BorderColor::all(color));
            }
            if let Ok((mut tick_node, mut transform, mut fill)) = velocity_ticks.get_mut(child) {
                let Some(heading) = heading else {
                    tick_node.display = Display::None;
                    continue;
                };
                tick_node.display = Display::Flex;
                let reach = BLIP_SIZE * 0.5 + BLIP_VELOCITY_TICK_LENGTH * 0.5;
                transform.set_if_neq(UiTransform {
                    translation: Val2::px(heading.x * reach, heading.y * reach),
                    rotation: Rot2::radians(heading.to_angle()),
                    ..UiTransform::IDENTITY
                });
                fill.set_if_neq(BackgroundColor(color));
            }
        }
    }

    for (camera, ..) in &views {
        for contact in memory(camera).into_iter().flatten() {
            if shown.contains(&(camera, contact.ship, contact.tick)) {
                continue;
            }
            spawn_contact_blip(&mut commands, camera, contact);
        }
    }
}

/// Hidden until [`update_contact_blips`] places it in the view.
fn spawn_contact_blip(commands: &mut Commands, camera: Entity, contact: &ServerContact) {
    let blip = commands
        .spawn((
            ContactBlip {
                ship: contact.ship,
                tick: contact.tick,
            },
            DespawnOnExit(GameState::Match),
            UiTargetCamera(camera),
            Node {
                position_type: PositionType::Absolute,
                width: px(BLIP_SIZE),
                height: px(BLIP_SIZE),
                display: Display::None,
                ..default()
            },
            children![(
                BlipVelocityTick,
                Node {
                    position_type: PositionType::Absolute,
                    left: px((BLIP_SIZE - BLIP_VELOCITY_TICK_LENGTH) * 0.5),
                    top: px(BLIP_SIZE * 0.5 - 0.5),
                    width: px(BLIP_VELOCITY_TICK_LENGTH),
                    height: px(1),
                    ..default()
                },
                UiTransform::IDENTITY,
                BackgroundColor(Color::NONE),
            )],
        ))
        .id();
    for mark in corner_marks(BLIP_MARK_LENGTH, px(0)) {
        let mark = commands.spawn((mark, BorderColor::all(Color::NONE))).id();
        commands.entity(blip).add_child(mark);
    }
}

/// Puts each notice in the notice area of the view of its ship.
fn post_notices(
    mut commands: Commands,
    time: Res<Time>,
    font: Res<UiFont>,
    mut notices: MessageReader<HudNotice>,
    views: Query<&PlayerView>,
    areas: Query<(Entity, &ComputedUiTargetCamera, Option<&Children>), With<HudNotices>>,
) {
    for notice in notices.read() {
        for (area, camera, shown) in &areas {
            let view = camera.get().and_then(|camera| views.get(camera).ok());
            if view.is_none_or(|view| view.ship != notice.ship) {
                continue;
            }
            // Room for the new one.
            let shown = shown.map_or(&[][..], |children| &children[..]);
            for old in shown
                .iter()
                .take((shown.len() + 1).saturating_sub(MAX_NOTICES))
            {
                commands.entity(*old).despawn();
            }
            let notice = commands
                .spawn((
                    NoticeShown {
                        since_secs: time.elapsed_secs(),
                    },
                    Node {
                        padding: UiRect::axes(px(8), px(3)),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BackgroundColor(PANEL_BACKGROUND),
                    BorderColor::all(notice.color),
                    children![font.text(notice.text.clone(), ui::TEXT, notice.color)],
                ))
                .id();
            commands.entity(area).add_child(notice);
        }
    }
}

/// Notices blink as they come in and go after a few seconds.
fn expire_notices(
    mut commands: Commands,
    time: Res<Time>,
    mut notices: Query<(Entity, &NoticeShown, &mut Visibility)>,
) {
    let now = time.elapsed_secs();
    for (notice, shown, mut visibility) in &mut notices {
        let age = now - shown.since_secs;
        if age > NOTICE_SECS {
            commands.entity(notice).despawn();
            continue;
        }
        let blink_off = age < NOTICE_BLINK_SECS && (age * 10.0) as i32 % 2 == 1;
        visibility.set_if_neq(if blink_off {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phosphor_fades_out_by_the_end_of_the_memory() {
        let memory_secs = 4.0;
        assert_eq!(phosphor_brightness(0.0, memory_secs), 1.0);
        assert!(
            phosphor_brightness(2.0, memory_secs) < 0.1,
            "the flash has all but faded after 2 s"
        );
        let samples: Vec<f32> = (0..=40)
            .map(|step| phosphor_brightness(step as f32 * 0.1, memory_secs))
            .collect();
        assert!(
            samples.windows(2).all(|pair| pair[1] <= pair[0]),
            "never brightens again"
        );
        assert_eq!(phosphor_brightness(memory_secs, memory_secs), 0.0);
    }
}
