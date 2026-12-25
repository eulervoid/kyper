//! HUD (Bevy UI) in the style of an 80s technical drawing: hairline frames, registration
//! marks and column rules, small Departure Mono for the numbers and vector line drawings
//! for everything else ([`icons`]). Everything is dim; only what needs attention (being
//! seen, a broken shield, low hull, a full hold, the drill at work, the evac) lights up.
//! Lives as long as the match.
//!
//! Each view has two panels:
//! - **The match bar**, top centre: the clock and the signal, and the ship's state while it
//!   is out of play. The signal is an eye (closed: hidden, half open: glimpsed, open and
//!   inverted: seen, from the sim's sights) beside a meter of the ship's concealment
//!   against the observer closest to seeing it, with a mark where that observer's optics
//!   stop beating it (PLAN §7.3).
//! - **The strip**, bottom centre, left to right: shield over hull (what is left of
//!   the main parts) and the plan of the ship's parts ([`ship_plan`]), the gun and its heat,
//!   the ready item, the drill, the hold, what the banked substances are worth and
//!   the evac.
//!
//! Under the match bar is each view's notice area: short news for its player
//! ([`HudNotice`]), newest at the bottom, each for a few seconds. Above the strip is the
//! prompt slot ([`HudPrompts`]).
//!
//! Over the world, each view also marks the ships its ship knows of but doesn't see (where
//! it lost sight of them, or where its probes track them): a contact blip, fading like the
//! phosphor of a radar screen.

mod callouts;
mod plane_labels;
mod scan_readout;
mod ship_plan;
mod synthesizer_readout;

use avian2d::prelude::{Position, SpatialQueryFilter};
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use bevy::ui::UiSystems;
use kyper_net::contacts::{KnownContacts, ServerContact};
use kyper_sim::{TICK_HZ, arena::ArenaConfig, extraction_zone::zone_at, prelude::*};

use crate::GameState;
use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::camera::{PlayerView, ViewUi};
use crate::icons::{EvacIcon, Icon, IconNode, SignalIcon};
use crate::input::{ControlledShip, Interaction, InventoryWorld, can_let_go};
use crate::item_menu::{LaunchedCollectors, ReadyItem, ready_item};
use crate::prompt::{PromptText, prompt};
use crate::render::{
    CANISTER_DEPOT_COLOR, CHARGE_CANNON_COLOR, COLLECTOR_DRONE_COLOR, COMPRESSING_RIG_COLOR,
    DECOY_COLOR, DROPPED_MINE_COLOR, EMP_COLOR, FLARE_COLOR, GRENADE_LAUNCHER_COLOR,
    ION_CANNON_COLOR, MINING_LASER_COLOR, MINING_RIG_COLOR, PROBE_COLOR, REPAIR_KIT_COLOR,
    ROCKET_COLOR, SENTRY_KIT_COLOR, SHIELD_CHARGE_COLOR, SMOKE_COLOR, SYNTHESIZER_COLOR,
    WARP_BEACON_COLOR, evac_color, substance_color,
};
use crate::roster::InputDevice;
use crate::shield::ShieldImpact;
use crate::ui::{self, UiFont, colors};

const MARK_LENGTH: f32 = 6.0;
/// The shield's segments and the hull's cells.
const SHIP_GAUGE_WIDTH: f32 = 56.0;
const SHIP_GAUGE_HEIGHT: f32 = 5.0;
const SHIELD_SEGMENTS: usize = 10;
const GAUGE_GAP: f32 = 2.0;
/// The bars under the gun and the item, the hold gauge and the concealment meter.
const BAR_WIDTH: f32 = 40.0;
const HOLD_GAUGE_WIDTH: f32 = 58.0;
const METER_WIDTH: f32 = 56.0;
const EVAC_TEXT_WIDTH: f32 = 110.0;
const SHIELD_FLASH_SECS: f32 = 0.6;
/// Hull fraction below which the hull lights up.
const LOW_HULL: f32 = 0.35;
/// Space (logical px) on each side of a column rule, and between an icon and its value.
pub(crate) const COLUMN_GAP: f32 = 8.0;
pub(crate) const ICON_GAP: f32 = 4.0;
/// Distance (logical px) of the panels from the view's top and bottom edges.
const EDGE_INSET: f32 = 14.0;
/// Distance (logical px) of the evac pointers from the view's top and bottom edges: clear
/// of the match bar, and of the strip and a prompt.
pub const POINTER_TOP_INSET: f32 = 52.0;
pub const POINTER_BOTTOM_INSET: f32 = 90.0;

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

/// Where a view's prompts go (`crate::salvage`, `crate::canister`), one line each: right
/// above the strip.
#[derive(Component)]
pub struct HudPrompts;

/// A notice in a notice area, shown from `since_secs` (elapsed time).
#[derive(Component)]
struct NoticeShown {
    since_secs: f32,
}

pub fn plugin(app: &mut App) {
    app.add_plugins((
        callouts::plugin,
        plane_labels::plugin,
        scan_readout::plugin,
        synthesizer_readout::plugin,
        ship_plan::plugin,
    ))
    .add_message::<HudNotice>()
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
            update_hold,
            update_keycaps,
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

/// The text fields the HUD rewrites every frame.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum HudField {
    Clock,
    /// The coordinate grid's cell the ship is in (`GridCell`).
    GridCell,
    /// Why the ship is out of play, and until when.
    ShipState,
    /// Substance units in the hold, of how many it takes.
    Hold,
    Banked,
    Evac,
}

/// The icons that change with the ship's state.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum StateIcon {
    Drill,
    Signal,
    Evac,
}

/// The match bar's panel, which others add their cells to (`crate::guards`).
#[derive(Component)]
pub struct MatchBar;

/// The match bar's cell for the ship's state, shown while it is out of play.
#[derive(Component)]
struct ShipStateCell;

/// What a keycap is for; it shows the button the player of its view presses for it.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum Keycap {
    UseItem,
    Interact,
    /// Beside the same icon as [`Self::Interact`], never both.
    LetGo,
    Beacon,
}

impl Keycap {
    fn action(self) -> ShipAction {
        match self {
            Keycap::UseItem => ShipAction::ItemButton,
            Keycap::Interact => ShipAction::Interact,
            Keycap::LetGo => ShipAction::Back,
            Keycap::Beacon => ShipAction::Beacon,
        }
    }
}

/// The shield gauge, whose segments flash when the shield breaks.
#[derive(Component, Default)]
struct ShieldGauge {
    flash_secs: f32,
}

/// The track of one of the shield's segments.
#[derive(Component)]
struct ShieldSegment;

/// Lights the `0`th segment of the shield gauge as far as the shield reaches into it.
#[derive(Component)]
struct ShieldFill(usize);

#[derive(Component)]
struct HullCells;

/// The fitted weapon's icon.
#[derive(Component)]
struct WeaponIcon;

/// How many spare weapons the swap button brings up.
#[derive(Component)]
struct WeaponSpares;

/// The cannon's heat, or how far the charge cannon has charged.
#[derive(Component)]
struct WeaponFill;

/// The ready item (`crate::item_menu`).
#[derive(Component)]
struct ItemIcon;

/// How many of the ready item the ship carries.
#[derive(Component)]
struct ItemCount;

/// Fills while an item is being used.
#[derive(Component)]
struct ItemUseFill;

/// A run of the hold gauge: what part of the hold's capacity a kind of substance, or the
/// gear, takes.
#[derive(Component, Clone, Copy)]
enum HoldRun {
    Substances(SubstanceKind),
    Gear,
}

/// Fills with how hidden the ship is.
#[derive(Component)]
struct ConcealmentFill;

/// On the concealment meter: the concealment the observer closest to seeing the ship
/// beats; the ship is seen while the fill stays short of it.
#[derive(Component)]
struct ThreatMark;

/// The edges along the top and bottom of a hold gauge's run.
pub(crate) const RUN_EDGE: UiRect = UiRect::vertical(Val::Px(1.0));

/// How a hold gauge's run of a substance looks. More than the colour sets the kinds apart:
/// Morvane is dark in a lighter rim, and the compact kinds are framed in white.
pub(crate) struct RunLook {
    pub fill: Color,
    pub edge: Color,
}

pub(crate) fn substance_run(kind: SubstanceKind) -> RunLook {
    let color = substance_color(kind);
    let (fill, edge) = match kind {
        SubstanceKind::Brack | SubstanceKind::Halcene => (color, Color::NONE),
        // Dark in a lighter rim, like the liquid itself: filled, it would pass for the gear's grey.
        SubstanceKind::Morvane => (color.darker(0.3), color),
        SubstanceKind::Pressed | SubstanceKind::Fused => (color, colors::HUD_HIGHLIGHT),
    };
    RunLook { fill, edge }
}

pub(crate) fn item_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::ShieldCharge => "CHG",
        ItemKind::RepairKit => "KIT",
        ItemKind::BasicProbe => "PRB",
        ItemKind::DroneProbe => "DRN",
        ItemKind::Prospector => "PSP",
        ItemKind::CollectorDrone => "COL",
        ItemKind::Rocket => "RKT",
        ItemKind::Mine => "MNE",
        ItemKind::EmpRocket => "ERK",
        ItemKind::EmpMine => "EMN",
        ItemKind::Flare => "FLR",
        ItemKind::Smoke => "SMK",
        ItemKind::Decoy => "DCY",
        ItemKind::MiningRig => "RIG",
        ItemKind::CompressingRig => "CMP",
        ItemKind::CanisterDepot => "DPT",
        ItemKind::Synthesizer => "SYN",
        ItemKind::SentryKit => "SNT",
        ItemKind::WarpBeacon => "WRP",
    }
}

pub(crate) fn item_color(kind: ItemKind) -> Color {
    match kind {
        ItemKind::ShieldCharge => SHIELD_CHARGE_COLOR,
        ItemKind::RepairKit => REPAIR_KIT_COLOR,
        ItemKind::BasicProbe | ItemKind::DroneProbe | ItemKind::Prospector => PROBE_COLOR,
        ItemKind::CollectorDrone => COLLECTOR_DRONE_COLOR,
        ItemKind::Rocket => ROCKET_COLOR,
        ItemKind::Mine => DROPPED_MINE_COLOR,
        ItemKind::EmpRocket | ItemKind::EmpMine => EMP_COLOR,
        ItemKind::Flare => FLARE_COLOR,
        ItemKind::Smoke => SMOKE_COLOR,
        ItemKind::Decoy => DECOY_COLOR,
        ItemKind::MiningRig => MINING_RIG_COLOR,
        ItemKind::CompressingRig => COMPRESSING_RIG_COLOR,
        ItemKind::CanisterDepot => CANISTER_DEPOT_COLOR,
        ItemKind::Synthesizer => SYNTHESIZER_COLOR,
        ItemKind::SentryKit => SENTRY_KIT_COLOR,
        ItemKind::WarpBeacon => WARP_BEACON_COLOR,
    }
}

/// One HUD per view, showing its ship. Its elements find the ship through the camera
/// they target.
pub(crate) fn spawn_huds(
    mut commands: Commands,
    font: Res<UiFont>,
    views: Query<Entity, With<PlayerView>>,
) {
    for camera in &views {
        spawn_match_bar(&mut commands, &font, camera);
        spawn_strip(&mut commands, &font, camera);
        ship_plan::spawn_target_panel(&mut commands, &font, camera);
    }
}

/// A framed panel with registration marks, its cells in a row between column rules.
fn panel(commands: &mut Commands, cells: &[Entity]) -> Entity {
    let panel = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                column_gap: px(COLUMN_GAP),
                padding: UiRect::axes(px(10), px(5)),
                border: UiRect::all(px(1)),
                ..default()
            },
            BackgroundColor(colors::HUD_BACKGROUND),
            BorderColor::all(colors::HUD_LINE),
        ))
        .id();
    for mark in registration_marks() {
        let mark = commands
            .spawn((mark, BorderColor::all(colors::CORNER_MARK)))
            .id();
        commands.entity(panel).add_child(mark);
    }
    for (index, &cell) in cells.iter().enumerate() {
        if index > 0 {
            let rule = commands.spawn(column_rule()).id();
            commands.entity(panel).add_child(rule);
        }
        commands.entity(panel).add_child(cell);
    }
    panel
}

pub(crate) fn column_rule() -> impl Bundle {
    (
        Node {
            width: px(1),
            align_self: AlignSelf::Stretch,
            ..default()
        },
        BackgroundColor(colors::HUD_LINE),
    )
}

/// A row of an icon and what goes with it.
fn row(commands: &mut Commands, children: &[Entity]) -> Entity {
    commands
        .spawn(Node {
            align_items: AlignItems::Center,
            column_gap: px(ICON_GAP),
            flex_shrink: 0.0,
            ..default()
        })
        .add_children(children)
        .id()
}

/// A tick at each quarter under a gauge, like a graph's axis: children of the gauge. The
/// middle one is longer.
fn scale_ticks(commands: &mut Commands) -> [Entity; 5] {
    [
        (0.0, 2.0),
        (25.0, 2.0),
        (50.0, 3.0),
        (75.0, 2.0),
        (100.0, 2.0),
    ]
    .map(|(at, length)| {
        commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(at),
                    width: px(1),
                    top: percent(100),
                    height: px(length),
                    ..default()
                },
                BackgroundColor(colors::HUD_LINE),
            ))
            .id()
    })
}

/// `gauge` over its scale. The ticks are its siblings, as a gauge's own children are its
/// segments.
fn scaled(commands: &mut Commands, gauge: Entity) -> Entity {
    let ticks = scale_ticks(commands);
    commands
        .spawn(Node::default())
        .add_child(gauge)
        .add_children(&ticks)
        .id()
}

/// A value over a thin bar with a scale, `width` wide, whose fill is `fill`.
fn over_bar(commands: &mut Commands, value: Entity, fill: impl Bundle, width: f32) -> Entity {
    let bar = commands
        .spawn((
            Node {
                width: px(width),
                height: px(2),
                ..default()
            },
            BackgroundColor(colors::HUD_TRACK),
            children![(
                fill,
                Node {
                    height: percent(100),
                    width: percent(0),
                    ..default()
                },
                BackgroundColor(colors::HUD_TEXT)
            )],
        ))
        .id();
    let bar = scaled(commands, bar);
    commands
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            ..default()
        })
        .add_children(&[value, bar])
        .id()
}

fn text_value(commands: &mut Commands, font: &UiFont, field: HudField) -> Entity {
    commands
        .spawn((font.text("", ui::TEXT_SIZE, colors::HUD_TEXT), field))
        .id()
}

/// The button for `keycap`, drawn.
fn keycap(commands: &mut Commands, font: &UiFont, keycap: Keycap) -> Entity {
    commands
        .spawn((
            keycap,
            PromptText::default(),
            font.text("", ui::TEXT_SIZE, colors::HUD_TEXT),
            TextLayout::no_wrap(),
            Node {
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .id()
}

fn icon(commands: &mut Commands, icon: Icon, color: Color) -> Entity {
    commands
        .spawn((
            IconNode::bundle(icon),
            ImageNode::default().with_color(color),
        ))
        .id()
}

/// Top centre: the clock, the ship's grid cell, the signal and, while the ship is out of play, its state; the
/// notices hang under it.
fn spawn_match_bar(commands: &mut Commands, font: &UiFont, camera: Entity) {
    let clock = text_value(commands, font, HudField::Clock);
    let grid_cell = text_value(commands, font, HudField::GridCell);
    let eye = commands
        .spawn((
            StateIcon::Signal,
            IconNode::bundle(Icon::Signal(SignalIcon::Hidden)),
            ImageNode::default().with_color(colors::HUD_TEXT),
            BackgroundColor(Color::NONE),
        ))
        .id();
    let meter = commands
        .spawn((
            Node {
                width: px(METER_WIDTH),
                height: px(3),
                ..default()
            },
            BackgroundColor(colors::HUD_TRACK),
            children![
                (
                    ConcealmentFill,
                    Node {
                        height: percent(100),
                        width: percent(0),
                        ..default()
                    },
                    BackgroundColor(colors::HUD_TEXT)
                ),
                (
                    ThreatMark,
                    Node {
                        position_type: PositionType::Absolute,
                        width: px(1),
                        top: px(-3),
                        bottom: px(-3),
                        ..default()
                    },
                    BackgroundColor(colors::HUD_HIGHLIGHT),
                    Visibility::Hidden,
                ),
            ],
        ))
        .id();
    let signal = row(commands, &[eye, meter]);
    let state_text = text_value(commands, font, HudField::ShipState);
    let state_rule = commands.spawn(column_rule()).id();
    // Its own rule, so the rule goes with it.
    let state = commands
        .spawn((
            ShipStateCell,
            Node {
                display: Display::None,
                align_self: AlignSelf::Stretch,
                align_items: AlignItems::Center,
                column_gap: px(COLUMN_GAP),
                ..default()
            },
        ))
        .add_children(&[state_rule, state_text])
        .id();
    let bar = panel(commands, &[clock, grid_cell, signal]);
    commands.entity(bar).insert(MatchBar).add_child(state);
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
    // Stacked, so however many lines the notices wrap to, they hang under the bar.
    commands
        .spawn((
            DespawnOnExit(GameState::Match),
            ViewUi::root(camera),
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                top: px(EDGE_INSET),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(10),
                ..default()
            },
        ))
        .add_children(&[bar, notices]);
}

/// Bottom centre: the ship and its haul; the prompts sit right above it.
fn spawn_strip(commands: &mut Commands, font: &UiFont, camera: Entity) {
    let ship = {
        let shield_segments: Vec<Entity> = (0..SHIELD_SEGMENTS)
            .map(|index| {
                commands
                    .spawn((
                        ShieldSegment,
                        Node {
                            flex_grow: 1.0,
                            ..default()
                        },
                        BackgroundColor(colors::HUD_TRACK),
                        children![(
                            ShieldFill(index),
                            Node {
                                height: percent(100),
                                width: percent(0),
                                ..default()
                            },
                            BackgroundColor(colors::SHIELD),
                        )],
                    ))
                    .id()
            })
            .collect();
        let shield_gauge = commands
            .spawn((
                ShieldGauge::default(),
                Node {
                    width: px(SHIP_GAUGE_WIDTH),
                    height: px(SHIP_GAUGE_HEIGHT),
                    column_gap: px(GAUGE_GAP),
                    ..default()
                },
            ))
            .add_children(&shield_segments)
            .id();
        let shield_icon = icon(commands, Icon::Shield, colors::SHIELD_ICON);
        let shield_gauge = scaled(commands, shield_gauge);
        let shield = row(commands, &[shield_icon, shield_gauge]);
        let hull_cells = commands
            .spawn((
                HullCells,
                Node {
                    width: px(SHIP_GAUGE_WIDTH),
                    height: px(SHIP_GAUGE_HEIGHT),
                    column_gap: px(GAUGE_GAP),
                    ..default()
                },
            ))
            .id();
        let hull_icon = icon(commands, Icon::Hull, colors::HUD_TEXT);
        let hull_gauge = scaled(commands, hull_cells);
        let hull = row(commands, &[hull_icon, hull_gauge]);
        let gauges = commands
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(1),
                ..default()
            })
            .add_children(&[shield, hull])
            .id();
        let plan = ship_plan::spawn_own_plan(commands);
        row(commands, &[gauges, plan])
    };

    let gun = {
        let weapon_icon = commands
            .spawn((
                WeaponIcon,
                IconNode::bundle(Icon::Thing(Thing::Weapon(WeaponKind::Cannon))),
                ImageNode::default().with_color(colors::HUD_TEXT),
            ))
            .id();
        let spares = commands
            .spawn((WeaponSpares, font.text("", ui::TEXT_SIZE, colors::HUD_TEXT)))
            .id();
        let top = row(commands, &[weapon_icon, spares]);
        over_bar(commands, top, WeaponFill, BAR_WIDTH)
    };

    let item = {
        let item_icon = commands
            .spawn((
                ItemIcon,
                IconNode::bundle(Icon::NoItem),
                ImageNode::default().with_color(colors::HUD_TEXT),
            ))
            .id();
        let count = commands
            .spawn((ItemCount, font.text("", ui::TEXT_SIZE, colors::HUD_TEXT)))
            .id();
        let key = keycap(commands, font, Keycap::UseItem);
        let top = row(commands, &[item_icon, count, key]);
        over_bar(commands, top, ItemUseFill, BAR_WIDTH)
    };

    let drill = {
        let drill_icon = commands
            .spawn((
                StateIcon::Drill,
                IconNode::bundle(Icon::Clamp(ClampStage::Open)),
                ImageNode::default().with_color(colors::HUD_TEXT),
            ))
            .id();
        let interact = keycap(commands, font, Keycap::Interact);
        let let_go = keycap(commands, font, Keycap::LetGo);
        row(commands, &[drill_icon, interact, let_go])
    };

    let hold = {
        let runs: Vec<Entity> = SubstanceKind::BY_WORTH
            .into_iter()
            .map(HoldRun::Substances)
            .chain([HoldRun::Gear])
            .map(|run| {
                let RunLook { fill, edge } = match run {
                    HoldRun::Substances(kind) => substance_run(kind),
                    HoldRun::Gear => RunLook {
                        fill: colors::HUD_TEXT,
                        edge: Color::NONE,
                    },
                };
                commands
                    .spawn((
                        run,
                        Node {
                            height: percent(100),
                            width: percent(0),
                            border: RUN_EDGE,
                            ..default()
                        },
                        BackgroundColor(fill),
                        BorderColor::all(edge),
                    ))
                    .id()
            })
            .collect();
        let ticks = scale_ticks(commands);
        let gauge = commands
            .spawn((
                Node {
                    width: px(HOLD_GAUGE_WIDTH),
                    height: px(SHIP_GAUGE_HEIGHT),
                    ..default()
                },
                BackgroundColor(colors::HUD_TRACK),
            ))
            .add_children(&runs)
            .add_children(&ticks)
            .id();
        let units = text_value(commands, font, HudField::Hold);
        commands
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(3),
                ..default()
            })
            .add_children(&[gauge, units])
            .id()
    };

    let banked = {
        let banked_icon = icon(commands, Icon::Banked, colors::HUD_TEXT);
        let credits = text_value(commands, font, HudField::Banked);
        row(commands, &[banked_icon, credits])
    };

    let evac = {
        let ring = commands
            .spawn((
                StateIcon::Evac,
                IconNode::bundle(Icon::Evac(EvacIcon::ring(0.0))),
                ImageNode::default().with_color(colors::HUD_TEXT),
            ))
            .id();
        let key = keycap(commands, font, Keycap::Beacon);
        let text = commands
            .spawn((
                HudField::Evac,
                font.text("", ui::TEXT_SIZE, colors::HUD_TEXT),
                // Most fit; the longest widen the strip a little.
                TextLayout::linebreak(LineBreak::NoWrap),
                Node {
                    min_width: px(EVAC_TEXT_WIDTH),
                    ..default()
                },
            ))
            .id();
        row(commands, &[ring, key, text])
    };

    let strip = panel(commands, &[ship, gun, item, drill, hold, banked, evac]);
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
    // Stacked, so however many lines the prompts wrap to, they push up instead of drawing
    // over the strip.
    commands
        .spawn((
            DespawnOnExit(GameState::Match),
            ViewUi::root(camera),
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                bottom: px(EDGE_INSET + 4.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(8),
                ..default()
            },
        ))
        .add_children(&[prompts, strip]);
}

/// L-shaped marks just outside each corner, like the crop marks on a drawing sheet.
pub(crate) fn registration_marks() -> [Node; 4] {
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

/// Puts an absolutely placed node's corner at `corner` on its view, or hides it without one.
/// Like [`set_display`], it writes only what differs, as every `Node` marked as changed is laid
/// out again.
pub(crate) fn place_node(node: &mut Mut<Node>, corner: Option<Vec2>) {
    let display = match corner {
        Some(_) => Display::Flex,
        None => Display::None,
    };
    set_display(node, display);
    if let Some(corner) = corner {
        let (left, top) = (px(corner.x), px(corner.y));
        if (node.left, node.top) != (left, top) {
            node.left = left;
            node.top = top;
        }
    }
}

/// The ship of the view a HUD element shows on.
fn viewed_ship(views: &Query<&PlayerView>, camera: &ViewUi) -> Option<Entity> {
    views.get(camera.0).ok().map(|view| view.ship)
}

/// Shield segments, each lit as far as the shield reaches into it, and one hull cell per
/// gun hit the full hull takes: a cell stays lit while any of its hit is left, so the lit
/// cells count the hits to death.
fn update_gauges(
    mut commands: Commands,
    weapon: Res<CannonConfig>,
    views: Query<&PlayerView>,
    ships: Query<(&Health, &Shield, Option<&ShipInactive>)>,
    mut shield_fills: Query<(&ShieldFill, &mut Node, &ViewUi)>,
    hull_cells: Query<(Entity, Option<&Children>, &ViewUi), With<HullCells>>,
    mut cell_colors: Query<&mut BackgroundColor, Without<ShieldSegment>>,
) {
    for (&ShieldFill(index), mut shield_fill, camera) in &mut shield_fills {
        let Some(Ok((_, shield, _))) = viewed_ship(&views, camera).map(|ship| ships.get(ship))
        else {
            continue;
        };
        let lit = (shield.fraction() * SHIELD_SEGMENTS as f32 - index as f32).clamp(0.0, 1.0);
        let fill = percent(lit * 100.0);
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
                        BackgroundColor(colors::HUD_TRACK),
                    ));
                }
            });
            continue;
        }
        let lit = (health.current.max(0.0) / weapon.damage).ceil() as usize;
        let low_hull = inactive.is_none() && health.fraction() < LOW_HULL;
        let lit_color = if low_hull {
            colors::HUD_HIGHLIGHT
        } else {
            colors::HUD_TEXT
        };
        for (index, &cell) in cells.into_iter().flatten().enumerate() {
            if let Ok(mut color) = cell_colors.get_mut(cell) {
                let color_now = if index < lit {
                    lit_color
                } else {
                    colors::HUD_TRACK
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
    ion_config: Res<IonCannonConfig>,
    inventory_config: Res<InventoryConfig>,
    views: Query<&PlayerView>,
    ships: Query<(&Weapons, &ShipInput, &Hold)>,
    mut icons: Query<(&mut IconNode, &mut ImageNode, &ViewUi), With<WeaponIcon>>,
    mut spares: Query<(&mut Text, &ViewUi), With<WeaponSpares>>,
    mut fills: Query<(&mut Node, &mut BackgroundColor, &ViewUi), With<WeaponFill>>,
) {
    // What the strip shows for a weapon: the icon's colour, and the bar and its colour.
    let shown = |(weapons, input, _): (&Weapons, &ShipInput, &Hold)| match (
        weapons.readiness(),
        weapons.active(),
    ) {
        // Just equipped: dim, the bar filling until it can fire (PLAN §4).
        (WeaponReadiness::Equipping { ready_tick }, _) => {
            let left = ready_tick.saturating_sub(tick.0) as f32
                / inventory_config.equip_ticks.max(1) as f32;
            (
                colors::HUD_LINE,
                (1.0 - left).clamp(0.0, 1.0),
                colors::HUD_LINE,
            )
        }
        (WeaponReadiness::Ready, active) => match *active {
            // The bar is full while the beam is on.
            Weapon::MiningLaser(_) => {
                let on = if weapons.fires_mining_laser(input) {
                    1.0
                } else {
                    0.0
                };
                (MINING_LASER_COLOR, on, MINING_LASER_COLOR)
            }
            Weapon::Cannon(Cannon {
                heat: Heat::Firing(level),
                ..
            }) => (colors::HUD_TEXT, level, colors::HUD_TEXT),
            // The bar drains over the lock.
            Weapon::Cannon(Cannon {
                heat: Heat::Overheated { until_tick },
                ..
            }) => {
                let left =
                    until_tick.saturating_sub(tick.0) as f32 / config.overheat_ticks.max(1) as f32;
                (
                    colors::HUD_HIGHLIGHT,
                    left.clamp(0.0, 1.0),
                    colors::HUD_HIGHLIGHT,
                )
            }
            Weapon::ChargeCannon(ChargeCannon { charge, .. }) => {
                let level = match charge {
                    Charge::Idle => 0.0,
                    Charge::Charging { since_tick } => charge_config.charge(since_tick, tick.0),
                };
                (CHARGE_CANNON_COLOR, level, CHARGE_CANNON_COLOR)
            }
            // The bar drains while the next shell loads, like an overheated cannon's lock.
            Weapon::GrenadeLauncher(GrenadeLauncher { next_fire_tick }) => {
                let left = next_fire_tick.saturating_sub(tick.0) as f32
                    / launcher_config.cooldown_ticks.max(1) as f32;
                (
                    GRENADE_LAUNCHER_COLOR,
                    left.clamp(0.0, 1.0),
                    GRENADE_LAUNCHER_COLOR,
                )
            }
            // The bar fills up for the next shot, as the spindle glows.
            Weapon::IonCannon(IonCannon { next_fire_tick }) => {
                let left = next_fire_tick.saturating_sub(tick.0) as f32
                    / ion_config.cooldown_ticks.max(1) as f32;
                (
                    ION_CANNON_COLOR,
                    1.0 - left.clamp(0.0, 1.0),
                    ION_CANNON_COLOR,
                )
            }
        },
    };
    for (mut icon, mut image, camera) in &mut icons {
        let Some(Ok(ship)) = viewed_ship(&views, camera).map(|ship| ships.get(ship)) else {
            continue;
        };
        icon.set_if_neq(IconNode(Icon::Thing(Thing::Weapon(ship.0.active().kind()))));
        let (color, ..) = shown(ship);
        if image.color != color {
            image.color = color;
        }
    }
    for (mut text, camera) in &mut spares {
        let Some(Ok((_, _, hold))) = viewed_ship(&views, camera).map(|ship| ships.get(ship)) else {
            continue;
        };
        let content = match hold.weapons().len() {
            0 => String::new(),
            spares => format!("+{spares}"),
        };
        if text.0 != content {
            text.0 = content;
        }
    }
    for (mut node, mut color, camera) in &mut fills {
        let Some(Ok(ship)) = viewed_ship(&views, camera).map(|ship| ships.get(ship)) else {
            continue;
        };
        let (_, level, bar_color) = shown(ship);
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
    views: Query<(Entity, &PlayerView)>,
    ships: Query<(&Position, Option<&Exposure>), Without<ShipInactive>>,
    observers: Query<(Entity, &Position, &Optics), Without<ShipInactive>>,
    mut fills: Query<(&mut Node, &ViewUi), With<ConcealmentFill>>,
    mut marks: Query<
        (&mut Node, &mut Visibility, &ViewUi),
        (With<ThreatMark>, Without<ConcealmentFill>),
    >,
) {
    // (concealment, threshold of the observer closest to seeing the ship) of a ship.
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
    // Once per view: it casts rays.
    let meters: EntityHashMap<(f32, Option<f32>)> = views
        .iter()
        .filter_map(|(camera, view)| Some((camera, meter(view.ship)?)))
        .collect();
    for (mut node, camera) in &mut fills {
        let shown = meters.get(&camera.0);
        let width = percent(shown.map_or(0.0, |&(concealment, _)| concealment) * 100.0);
        if node.width != width {
            node.width = width;
        }
    }
    for (mut node, mut visibility, camera) in &mut marks {
        let threshold = meters.get(&camera.0).and_then(|&(_, threshold)| threshold);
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
    controllers: Query<(&ControlledShip, &ReadyItem)>,
    collectors: LaunchedCollectors,
    mut icons: Query<(&mut IconNode, &mut ImageNode, &ViewUi), With<ItemIcon>>,
    mut counts: Query<(&mut Text, &mut TextColor, &ViewUi), With<ItemCount>>,
    mut fills: Query<(&mut Node, &mut BackgroundColor, &ViewUi), With<ItemUseFill>>,
) {
    let ready = |camera: &ViewUi| -> Option<(ItemKind, String)> {
        let ship = viewed_ship(&views, camera)?;
        let (hold, _) = ships.get(ship).ok()?;
        let (_, chosen) = controllers
            .iter()
            .find(|(controlled, _)| controlled.0 == ship)?;
        let items = collectors.usable(ship, hold);
        let kind = ready_item(*chosen, items)?;
        Some((kind, items.count_label(kind)))
    };
    for (mut icon, mut image, camera) in &mut icons {
        let (shown, color) = match ready(camera) {
            Some((kind, _)) => (Icon::Thing(Thing::Item(kind)), item_color(kind)),
            None => (Icon::NoItem, colors::HUD_TEXT),
        };
        icon.set_if_neq(IconNode(shown));
        if image.color != color {
            image.color = color;
        }
    }
    for (mut text, mut color, camera) in &mut counts {
        let (content, ink) = match ready(camera) {
            Some((kind, count)) => (count, item_color(kind)),
            None => (String::new(), colors::HUD_TEXT),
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
                let left = done_tick.saturating_sub(tick.0) as f32
                    / config.ticks_to_use(kind).max(1) as f32;
                (1.0 - left).clamp(0.0, 1.0)
            }
        };
        let width = percent(progress * 100.0);
        if fill_node.width != width {
            fill_node.width = width;
        }
    }
}

/// The hold gauge: what part of the hold each kind of substance and the gear take, by
/// weight, the most valuable substances first.
fn update_hold(
    config: Res<HoldConfig>,
    views: Query<&PlayerView>,
    holds: Query<&Hold>,
    mut runs: Query<(&HoldRun, &mut Node, &ViewUi)>,
) {
    for (run, mut node, camera) in &mut runs {
        let Some(Ok(hold)) = viewed_ship(&views, camera).map(|ship| holds.get(ship)) else {
            continue;
        };
        let grams = match *run {
            HoldRun::Substances(kind) => hold.substances().units_of(kind) * config.substance_grams,
            HoldRun::Gear => hold.load_grams(&config) - hold.substance_grams(&config),
        };
        let fraction = (grams as f32 / hold.capacity_grams().max(1) as f32).min(1.0);
        let width = percent(fraction * 100.0);
        if node.width != width {
            node.width = width;
        }
    }
}

/// Each keycap shows the button its view's player presses.
fn update_keycaps(
    views: Query<&PlayerView>,
    caps: ButtonCaps,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    mut keycaps: Query<(&Keycap, &mut PromptText, &ViewUi)>,
) {
    for (keycap, mut shown, camera) in &mut keycaps {
        let Some(ship) = viewed_ship(&views, camera) else {
            continue;
        };
        // A ship without a controller (the quickstart's AI-flown one) shows the keys.
        let device = controllers
            .iter()
            .find(|(_, controlled)| controlled.0 == ship)
            .map_or(InputDevice::KeyboardMouse, |(device, _)| *device);
        shown.set_if_neq(prompt![caps.action(device, keycap.action())]);
    }
}

fn set_display(node: &mut Mut<Node>, display: Display) {
    if node.display != display {
        node.display = display;
    }
}

fn flash_shield_bar(
    time: Res<Time>,
    mut impacts: MessageReader<ShieldImpact>,
    views: Query<&PlayerView>,
    mut gauges: Query<(&mut ShieldGauge, &Children, &ViewUi)>,
    mut segments: Query<&mut BackgroundColor, With<ShieldSegment>>,
) {
    let broken: Vec<Entity> = impacts
        .read()
        .filter_map(|impact| match *impact {
            ShieldImpact::Break { entity } => Some(entity),
            ShieldImpact::Knock { .. } => None,
        })
        .collect();
    for (mut gauge, children, camera) in &mut gauges {
        if viewed_ship(&views, camera).is_some_and(|ship| broken.contains(&ship)) {
            gauge.flash_secs = SHIELD_FLASH_SECS;
        }
        gauge.flash_secs = (gauge.flash_secs - time.delta_secs()).max(0.0);
        // Blinks while it fades, so the empty gauge catches the eye.
        let blink = (gauge.flash_secs * 10.0).fract() < 0.5;
        let strength = if blink {
            gauge.flash_secs / SHIELD_FLASH_SECS
        } else {
            0.0
        };
        let color = BackgroundColor(colors::HUD_TRACK.mix(&colors::HUD_HIGHLIGHT, strength));
        for &segment in children {
            if let Ok(mut segment_color) = segments.get_mut(segment) {
                segment_color.set_if_neq(color);
            }
        }
    }
}

/// What a view's HUD shows about its ship, beyond the gauges.
struct HudState {
    clock: String,
    grid_cell: String,
    /// While the ship is out of play: why and until when, and the colour that says it.
    ship_state: Option<(String, Color)>,
    hold: String,
    hold_full: bool,
    banked: String,
    signal: SignalIcon,
    clamp: ClampStage,
    clamp_keycap: Option<Keycap>,
    evac_icon: EvacIcon,
    /// Empty while the beacon is ready: its keycap shows instead.
    evac: String,
    evac_color: Color,
    beacon_ready: bool,
}

/// How long the HUD says the lane was blocked before it counts down the cooldown.
const LANE_BLOCKED_SECS: f64 = 2.0;

fn update_hud(
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<TransportConfig>,
    hold_config: Res<HoldConfig>,
    drill_config: Res<DrillConfig>,
    arena: Res<ArenaConfig>,
    views: Query<(Entity, &PlayerView)>,
    ships: Query<(
        &Position,
        &Hold,
        &Clamp,
        &Haul,
        &BeaconCharge,
        &TractorBeam,
        Option<&ShipInactive>,
    )>,
    observers: Query<&Sight, Without<ShipInactive>>,
    transports: Query<&Transport>,
    inventory: InventoryWorld,
    zones: Query<&ExtractionZone>,
    mut fields: Query<(&HudField, &mut Text, &mut TextColor, &ViewUi)>,
    mut state_icons: Query<(
        &StateIcon,
        &mut IconNode,
        &mut ImageNode,
        Option<&mut BackgroundColor>,
        &ViewUi,
    )>,
    mut state_cells: Query<(&mut Node, &ViewUi), With<ShipStateCell>>,
    mut keycaps: Query<(&Keycap, &mut Node, &ViewUi), Without<ShipStateCell>>,
) {
    let secs = |until: u64| until.saturating_sub(tick.0) as f64 / TICK_HZ;
    let left = |until: u64, total: u32| (secs(until) * TICK_HZ / total.max(1) as f64) as f32;
    let clock = running.map_or_else(
        || "--:--".to_string(),
        |running| ui::clock(secs(running.end_tick())),
    );
    let hud_state = |local: Entity| -> Option<HudState> {
        let (position, hold, clamp, haul, charge, beam, inactive) = ships.get(local).ok()?;
        // Ours, unless it is leaving empty or its cooldown is over: then we can call another
        // one. One that is coming for us goes before one hauling our last load away.
        let own_transport = transports
            .iter()
            .filter(|transport| {
                transport.caller == local
                    && match transport.state {
                        TransportState::Aborted { .. } => transport.holds_off_caller(*tick),
                        TransportState::WarpingIn { .. }
                        | TransportState::Waiting { .. }
                        | TransportState::Docking { .. }
                        | TransportState::Berthing { .. }
                        | TransportState::Departing { .. }
                        | TransportState::Hauling { .. } => true,
                        TransportState::LeavingEmpty { .. } => false,
                    }
            })
            .min_by_key(|transport| !transport.is_coming_for_caller());
        let enemy_transports = transports
            .iter()
            .filter(|transport| transport.caller != local)
            .count();

        let ship_state = match inactive {
            Some(ShipInactive::Destroyed { .. }) => {
                Some(("DESTROYED / OUT".to_string(), colors::LOSS))
            }
            Some(ShipInactive::Aboard) => {
                let load = own_transport.map_or(0, |transport| transport.load().units());
                Some((format!("ABOARD / {load:03}"), colors::HUD_HIGHLIGHT))
            }
            Some(ShipInactive::Extracted { banked }) => Some((
                format!("EXTRACTED / WORTH {} CR / OUT", banked.credits()),
                colors::SUCCESS,
            )),
            None => None,
        };
        // From the sim's sights, not the lighting: hidden means no other ship sees us.
        let signal = if inactive.is_some() {
            SignalIcon::Out
        } else if observers.iter().any(|sight| sight.visible.contains(&local)) {
            SignalIcon::Seen
        } else if observers
            .iter()
            .any(|sight| sight.glimpsed.iter().any(|glimpse| glimpse.entity == local))
        {
            SignalIcon::Glimpsed
        } else {
            SignalIcon::Hidden
        };

        let in_zone = zone_at(zones.iter(), position.0).is_some();
        let nearest_zone = zones.iter().min_by(|a, b| {
            let distance = |zone: &ExtractionZone| zone.centre().distance(position.0);
            distance(a).total_cmp(&distance(b))
        });
        let (load, capacity) = own_transport.map_or((0, 0), |transport| {
            let load = transport.load().units();
            // Containers shot open don't count.
            (load, load + transport.room(config.container_capacity))
        });
        let (evac_icon, evac, evac_highlight) = match own_transport.map(|transport| transport.state)
        {
            Some(state) => {
                let (icon, text) = match state {
                    TransportState::WarpingIn { warp_tick, .. } => (
                        EvacIcon::ring(left(warp_tick, config.telegraph_ticks)),
                        format!("T-{:.0}S CLEAR LANE", secs(warp_tick)),
                    ),
                    // Says why first, then how long until the next call.
                    TransportState::Aborted { retry_tick }
                        if secs(retry_tick)
                            > config.abort_cooldown_ticks as f64 / TICK_HZ - LANE_BLOCKED_SECS =>
                    {
                        (EvacIcon::Blocked, "LANE BLOCKED".to_string())
                    }
                    TransportState::Aborted { retry_tick } => (
                        EvacIcon::Blocked,
                        format!("COOLDOWN T-{:.0}S", secs(retry_tick)),
                    ),
                    TransportState::Waiting { departs_tick } => (
                        EvacIcon::ring(left(departs_tick, config.wait_ticks)),
                        // With the canisters it collected. Full, it takes no more of them,
                        // only its caller.
                        if load < capacity {
                            format!(
                                "WAITING {load:03}/{capacity:03} T-{:.0}S",
                                secs(departs_tick)
                            )
                        } else {
                            format!("WAITING FULL T-{:.0}S", secs(departs_tick))
                        },
                    ),
                    TransportState::Docking { .. } | TransportState::Berthing { .. } => {
                        (EvacIcon::ring(1.0), "DOCKING".to_string())
                    }
                    TransportState::Departing {
                        course: Course::Heading(_),
                        ..
                    } => (EvacIcon::ring(1.0), "DEPARTING".to_string()),
                    TransportState::Departing {
                        course: Course::Holding,
                        ..
                    } => (EvacIcon::ring(1.0), "HOLDING FOR A GAP".to_string()),
                    TransportState::Hauling {
                        course: Course::Heading(_),
                        ..
                    } => (EvacIcon::ring(1.0), format!("HAULING +{load}")),
                    TransportState::Hauling {
                        course: Course::Holding,
                        ..
                    } => (EvacIcon::ring(1.0), format!("HAULING +{load} HOLDING")),
                    TransportState::LeavingEmpty { .. } => {
                        (EvacIcon::ring(0.0), "MISSED".to_string())
                    }
                };
                (icon, text, evac_color(true))
            }
            None if charge.held_ticks > 0 => {
                let held = charge.held_ticks as f32 / config.beacon_hold_ticks.max(1) as f32;
                (
                    EvacIcon::ring(held),
                    format!("{:.0}%", held * 100.0),
                    colors::HUD_HIGHLIGHT,
                )
            }
            // The beacon does nothing here: say where the nearest zone is.
            None if !in_zone => (
                EvacIcon::Blocked,
                nearest_zone.map_or_else(
                    || "NO ZONE".to_string(),
                    |zone| format!("NO ZONE / {}", arena.cell_name(zone.cell())),
                ),
                colors::HUD_TEXT,
            ),
            // Enemy transports are worth intercepting; the edge arrows point to them.
            None if enemy_transports > 0 => (
                EvacIcon::ring(0.0),
                format!("{enemy_transports} ENEMY"),
                colors::HUD_TEXT,
            ),
            None => (EvacIcon::ring(0.0), String::new(), colors::HUD_TEXT),
        };
        let beacon_ready = own_transport.is_none() && charge.held_ticks == 0 && in_zone;
        // The button that lets go, or the one that clamps on, unless its press would do something
        // else with what the beam holds.
        let clamp_keycap = if can_let_go(clamp, beam) {
            Some(Keycap::LetGo)
        } else if *clamp == Clamp::Open {
            match inventory.interaction(beam, clamp, hold) {
                Interaction::Attach | Interaction::Nothing => Some(Keycap::Interact),
                Interaction::Take(_) | Interaction::PackUp | Interaction::ReelIn => None,
            }
        } else {
            None
        };
        let substances = hold.substances().units();
        let room = hold.room_for_substances(&hold_config);
        Some(HudState {
            clock: clock.clone(),
            grid_cell: arena.cell_name(arena.nearest_cell(position.0)),
            ship_state,
            hold: format!("{substances:03}/{:03}", substances + room),
            hold_full: room == 0,
            banked: format!("WORTH {} CR", haul.extracted.substances.credits()),
            signal,
            clamp: clamp.stage(tick.0, &drill_config),
            clamp_keycap,
            evac_icon,
            evac,
            evac_color: evac_highlight,
            beacon_ready,
        })
    };
    let states: Vec<(Entity, HudState)> = views
        .iter()
        .filter_map(|(camera, view)| Some((camera, hud_state(view.ship)?)))
        .collect();
    let state_of = |camera: &ViewUi| {
        states
            .iter()
            .find(|(view_camera, _)| camera.0 == *view_camera)
            .map(|(_, hud)| hud)
    };

    let highlight_if = |important: bool| {
        if important {
            colors::HUD_HIGHLIGHT
        } else {
            colors::HUD_TEXT
        }
    };
    for (field, mut text, mut color, camera) in &mut fields {
        let Some(hud) = state_of(camera) else {
            continue;
        };
        let (content, ink) = match field {
            HudField::Clock => (hud.clock.as_str(), colors::HUD_TEXT),
            HudField::GridCell => (hud.grid_cell.as_str(), colors::HUD_TEXT),
            HudField::ShipState => match &hud.ship_state {
                Some((text, color)) => (text.as_str(), *color),
                None => ("", colors::HUD_TEXT),
            },
            HudField::Hold => (hud.hold.as_str(), highlight_if(hud.hold_full)),
            HudField::Banked => (hud.banked.as_str(), colors::HUD_TEXT),
            HudField::Evac => (hud.evac.as_str(), hud.evac_color),
        };
        if text.0 != content {
            text.0 = content.to_string();
        }
        color.set_if_neq(TextColor(ink));
    }
    for (state_icon, mut icon, mut image, background, camera) in &mut state_icons {
        let Some(hud) = state_of(camera) else {
            continue;
        };
        let (shown, color) = match state_icon {
            // Highlighted whenever the ship isn't free.
            StateIcon::Drill => (
                Icon::Clamp(hud.clamp),
                highlight_if(hud.clamp != ClampStage::Open),
            ),
            // Being seen is the one thing worth shouting about: inverted.
            StateIcon::Signal => (
                Icon::Signal(hud.signal),
                match hud.signal {
                    SignalIcon::Seen => colors::HUD_TEXT_ON_HIGHLIGHT,
                    SignalIcon::Glimpsed => colors::HUD_HIGHLIGHT,
                    SignalIcon::Hidden | SignalIcon::Out => colors::HUD_TEXT,
                },
            ),
            StateIcon::Evac => (Icon::Evac(hud.evac_icon), hud.evac_color),
        };
        icon.set_if_neq(IconNode(shown));
        if image.color != color {
            image.color = color;
        }
        if let (StateIcon::Signal, Some(mut background)) = (state_icon, background) {
            let fill = match hud.signal {
                SignalIcon::Seen => colors::HUD_HIGHLIGHT,
                SignalIcon::Hidden | SignalIcon::Glimpsed | SignalIcon::Out => Color::NONE,
            };
            background.set_if_neq(BackgroundColor(fill));
        }
    }
    for (mut node, camera) in &mut state_cells {
        let Some(hud) = state_of(camera) else {
            continue;
        };
        let display = match hud.ship_state {
            Some(_) => Display::Flex,
            None => Display::None,
        };
        set_display(&mut node, display);
    }
    // The beacon's keycap shows while a press would start it.
    for (keycap, mut node, camera) in &mut keycaps {
        let Some(hud) = state_of(camera) else {
            continue;
        };
        let shown = match keycap {
            Keycap::UseItem => true,
            Keycap::Interact | Keycap::LetGo => hud.clamp_keycap == Some(*keycap),
            Keycap::Beacon => hud.beacon_ready,
        };
        set_display(&mut node, if shown { Display::Flex } else { Display::None });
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
/// ([`KnownContacts`]), for the view its `ViewUi` targets.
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
        (Entity, &ContactBlip, &ViewUi, &mut Node, &Children),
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
        let Some(contact) = remembered(blip, target.0) else {
            commands.entity(blip_entity).despawn();
            continue;
        };
        shown.push((target.0, blip.ship, blip.tick));
        let Ok((_, _, camera, camera_transform)) = views.get(target.0) else {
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
        let screen = project(contact.position).filter(in_view);
        place_node(&mut node, screen.map(|screen| screen - BLIP_SIZE * 0.5));
        let Some(screen) = screen else {
            continue;
        };

        let age_secs = tick.0.saturating_sub(contact.tick) as f32 / TICK_HZ as f32;
        let flicker = 1.0
            - PHOSPHOR_FLICKER
                * (0.5
                    + 0.5
                        * (time.elapsed_secs() * PHOSPHOR_FLICKER_HZ * std::f32::consts::TAU)
                            .sin());
        let color =
            colors::HUD_HIGHLIGHT.with_alpha(phosphor_brightness(age_secs, memory_secs) * flicker);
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
                    set_display(&mut tick_node, Display::None);
                    continue;
                };
                set_display(&mut tick_node, Display::Flex);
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
            ViewUi::root(camera),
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
    areas: Query<(Entity, &ViewUi, Option<&Children>), With<HudNotices>>,
) {
    let notices: Vec<&HudNotice> = notices.read().collect();
    for (area, camera, shown) in &areas {
        let Ok(view) = views.get(camera.0) else {
            continue;
        };
        let own = notices.iter().filter(|notice| notice.ship == view.ship);
        let own: Vec<_> = own.collect();
        let new = &own[own.len().saturating_sub(MAX_NOTICES)..];
        // Room for the new ones.
        let shown = shown.map_or(&[][..], |children| &children[..]);
        let too_many = (shown.len() + new.len()).saturating_sub(MAX_NOTICES);
        for old in shown.iter().take(too_many) {
            commands.entity(*old).despawn();
        }
        for notice in new {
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
                    BackgroundColor(colors::HUD_BACKGROUND),
                    BorderColor::all(notice.color),
                    children![font.text(notice.text.clone(), ui::TEXT_SIZE, notice.color)],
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
    fn placing_a_node_where_it_is_does_not_mark_it_changed() {
        let mut world = World::new();
        let entity = world.spawn(Node::default()).id();
        let mut place = |corner: Option<Vec2>| {
            world.clear_trackers();
            let mut node = world.get_mut::<Node>(entity).unwrap();
            place_node(&mut node, corner);
            (node.is_changed(), node.display, node.left)
        };
        let corner = Some(Vec2::new(3.0, 4.0));
        assert_eq!(place(corner), (true, Display::Flex, px(3)));
        assert_eq!(place(corner), (false, Display::Flex, px(3)));
        assert_eq!(place(None), (true, Display::None, px(3)));
        assert_eq!(place(None), (false, Display::None, px(3)));
    }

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

    #[test]
    fn notices_that_come_together_leave_no_more_than_fit() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Font>()
            .init_resource::<UiFont>()
            .add_message::<HudNotice>()
            .add_systems(Update, post_notices);
        let ship = app.world_mut().spawn_empty().id();
        let camera = app.world_mut().spawn(PlayerView { index: 0, ship }).id();
        let area = app.world_mut().spawn((HudNotices, ViewUi(camera))).id();
        let mut post = |count: usize| {
            for _ in 0..count {
                app.world_mut().write_message(HudNotice {
                    ship,
                    text: "NEWS".into(),
                    color: Color::WHITE,
                });
            }
            app.update();
            let shown = app.world().get::<Children>(area);
            shown.map_or(0, |shown| shown.len())
        };
        assert_eq!(post(MAX_NOTICES), MAX_NOTICES);
        assert_eq!(post(2), MAX_NOTICES);
        assert_eq!(post(MAX_NOTICES + 1), MAX_NOTICES);
    }
}
