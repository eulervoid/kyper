//! HUD (Bevy UI) in the style of an 80s technical drawing: one thin strip at the bottom
//! centre, set in small Departure Mono, with hairline frames, registration marks and column
//! rules like a departures board. Everything is dim; only what needs attention (being seen,
//! a broken shield, low hull, a full hold, the ship's state, the evac) lights up. Lives as
//! long as the match.

use bevy::prelude::*;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::render::{REPAIR_KIT_COLOR, SHIELD_CHARGE_COLOR, evac_color};
use crate::shield::ShieldImpact;
use crate::ui::{self, UiFont};
use crate::{GameState, ViewedShip};

/// Highlighted text.
const HIGHLIGHT: Color = ui::PAPER;
/// Ordinary values.
const QUIET: Color = Color::srgba(0.933, 0.933, 0.933, 0.5);
/// Labels and hairlines: the specimen's olive-grey line colour.
const LINE: Color = Color::srgba(0.56, 0.56, 0.5, 0.6);
const PANEL_BACKGROUND: Color = Color::srgba(0.02, 0.02, 0.02, 0.55);
const MARK_LENGTH: f32 = 6.0;
/// Gauges: the shield bar, the hull cells and the item-use bar.
const GAUGE_WIDTH: f32 = 88.0;
const GAUGE_HEIGHT: f32 = 7.0;
const HULL_CELL_GAP: f32 = 3.0;
const SHIELD_COLOR: Color = Color::srgb(0.45, 0.8, 1.0);
const SHIELD_FLASH_SECS: f32 = 0.6;
/// Hull fraction below which the hull lights up.
const LOW_HULL: f32 = 0.35;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(GameState::Match), spawn_hud).add_systems(
        Update,
        (update_hud, update_gauges, update_items, flash_shield_bar).run_if(in_state(GameState::Match)),
    );
}

/// The text fields the HUD rewrites every frame.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum HudField {
    Clock,
    State,
    Cargo,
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

/// How many items of a kind the ship carries.
#[derive(Component)]
struct ItemCount(ItemKind);

/// Fills while an item is being used.
#[derive(Component)]
struct ItemUseFill;

fn item_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::ShieldCharge => "CHG",
        ItemKind::RepairKit => "KIT",
    }
}

fn item_color(kind: ItemKind) -> Color {
    match kind {
        ItemKind::ShieldCharge => SHIELD_CHARGE_COLOR,
        ItemKind::RepairKit => REPAIR_KIT_COLOR,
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

fn spawn_hud(mut commands: Commands, font: Res<UiFont>) {
    let strip = commands
        .spawn((
            Node {
                align_items: AlignItems::Stretch,
                padding: UiRect::axes(px(10), px(6)),
                column_gap: px(10),
                border: UiRect::all(px(1)),
                ..default()
            },
            BackgroundColor(PANEL_BACKGROUND),
            BorderColor::all(LINE),
        ))
        .id();
    commands
        .spawn((
            DespawnOnExit(GameState::Match),
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                bottom: px(18),
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .add_child(strip);
    for mark in registration_marks() {
        let mark = commands.spawn((mark, BorderColor::all(QUIET))).id();
        commands.entity(strip).add_child(mark);
    }

    let shield = commands
        .spawn((
            ShieldTrack::default(),
            gauge_track(),
            children![(ShieldFill, Node { height: percent(100), ..default() }, BackgroundColor(SHIELD_COLOR))],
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
    // Counts above a bar that fills while one is in use, so the column never changes size.
    let items = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                ..default()
            },
            children![
                (
                    Node { column_gap: px(8), ..default() },
                    children![
                        (ItemCount(ItemKind::ShieldCharge), font.text("", ui::TEXT, item_color(ItemKind::ShieldCharge))),
                        (ItemCount(ItemKind::RepairKit), font.text("", ui::TEXT, item_color(ItemKind::RepairKit))),
                    ],
                ),
                (
                    Node { width: percent(100), height: px(2), ..default() },
                    BackgroundColor(LINE.with_alpha(0.25)),
                    children![(ItemUseFill, Node { height: percent(100), width: percent(0), ..default() }, BackgroundColor(QUIET))],
                ),
            ],
        ))
        .id();
    let signature = commands
        .spawn((
            font.text("", ui::TEXT, QUIET),
            Node {
                padding: UiRect::horizontal(px(3)),
                align_self: AlignSelf::Start,
                ..default()
            },
            BackgroundColor(Color::NONE),
            HudField::Signature,
        ))
        .id();

    let clock = text_value(&mut commands, &font, HudField::Clock);
    let state = text_value(&mut commands, &font, HudField::State);
    let cargo = text_value(&mut commands, &font, HudField::Cargo);
    let banked = text_value(&mut commands, &font, HudField::Banked);
    let evac = text_value(&mut commands, &font, HudField::Evac);
    let columns = [
        column(&mut commands, &font, "TIME", clock, 40.0),
        column(&mut commands, &font, "STATE", state, 132.0),
        column(&mut commands, &font, "SHIELD", shield, GAUGE_WIDTH),
        column(&mut commands, &font, "HULL", hull, GAUGE_WIDTH),
        column(&mut commands, &font, "ITEMS", items, 76.0),
        column(&mut commands, &font, "CARGO", cargo, 40.0),
        column(&mut commands, &font, "BANKED", banked, 44.0),
        column(&mut commands, &font, "SIGNAL", signature, 50.0),
        column(&mut commands, &font, "EVAC", evac, 150.0),
    ];
    for (index, column) in columns.into_iter().enumerate() {
        if index > 0 {
            let rule = commands.spawn((Node { width: px(1), ..default() }, BackgroundColor(LINE))).id();
            commands.entity(strip).add_child(rule);
        }
        commands.entity(strip).add_child(column);
    }
}

fn text_value(commands: &mut Commands, font: &UiFont, field: HudField) -> Entity {
    commands.spawn((font.text("", ui::TEXT, QUIET), field)).id()
}

/// A labelled column. Fixed widths keep the strip from jittering as values change length.
fn column(commands: &mut Commands, font: &UiFont, label: &str, value: Entity, width: f32) -> Entity {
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
    let offset = px(-MARK_LENGTH * 0.5 - 1.0);
    let mark = |left, right, top, bottom, border| Node {
        position_type: PositionType::Absolute,
        width: px(MARK_LENGTH),
        height: px(MARK_LENGTH),
        left,
        right,
        top,
        bottom,
        border,
        ..default()
    };
    let (thin, none) = (px(1), px(0));
    [
        mark(offset, Val::Auto, offset, Val::Auto, UiRect::new(thin, none, thin, none)),
        mark(Val::Auto, offset, offset, Val::Auto, UiRect::new(none, thin, thin, none)),
        mark(offset, Val::Auto, Val::Auto, offset, UiRect::new(thin, none, none, thin)),
        mark(Val::Auto, offset, Val::Auto, offset, UiRect::new(none, thin, none, thin)),
    ]
}

/// Shield bar, and one hull cell per gun hit the full hull takes: a cell stays lit while
/// any of its hit is left, so the lit cells count the hits to death.
fn update_gauges(
    mut commands: Commands,
    weapon: Res<WeaponConfig>,
    ship: Option<Single<(&Health, &Shield, Option<&ShipInactive>), With<ViewedShip>>>,
    mut shield_fill: Single<&mut Node, With<ShieldFill>>,
    hull_cells: Single<(Entity, Option<&Children>), With<HullCells>>,
    mut cell_colors: Query<&mut BackgroundColor, (Without<ShieldTrack>, Without<ShieldFill>)>,
) {
    let Some(ship) = ship else { return };
    let (health, shield, inactive) = *ship;
    let fill = percent(shield.fraction() * 100.0);
    if shield_fill.width != fill {
        shield_fill.width = fill;
    }

    let (cells_node, cells) = *hull_cells;
    let count = (health.max / weapon.damage).ceil().max(1.0) as usize;
    if cells.map_or(0, |cells| cells.len()) != count {
        commands.entity(cells_node).despawn_children();
        commands.entity(cells_node).with_children(|parent| {
            for _ in 0..count {
                parent.spawn((Node { flex_grow: 1.0, ..default() }, BackgroundColor(LINE.with_alpha(0.25))));
            }
        });
        return;
    }
    let lit = (health.current.max(0.0) / weapon.damage).ceil() as usize;
    let low_hull = inactive.is_none() && health.fraction() < LOW_HULL;
    let lit_color = if low_hull { HIGHLIGHT } else { QUIET };
    for (index, &cell) in cells.into_iter().flatten().enumerate() {
        if let Ok(mut color) = cell_colors.get_mut(cell) {
            let color_now = if index < lit { lit_color } else { LINE.with_alpha(0.25) };
            color.set_if_neq(BackgroundColor(color_now));
        }
    }
}

fn update_items(
    tick: Res<SimTick>,
    config: Res<ItemConfig>,
    ship: Option<Single<(&Inventory, &ItemUse), With<ViewedShip>>>,
    mut counts: Query<(&ItemCount, &mut Text)>,
    mut fill: Single<(&mut Node, &mut BackgroundColor), With<ItemUseFill>>,
) {
    let Some(ship) = ship else { return };
    let (inventory, item_use) = *ship;
    for (ItemCount(kind), mut text) in &mut counts {
        let content = format!("{} {}/{}", item_name(*kind), inventory.count(*kind), config.capacity(*kind));
        if text.0 != content {
            text.0 = content;
        }
    }
    let (ref mut fill_node, ref mut color) = *fill;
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

fn flash_shield_bar(
    time: Res<Time>,
    mut impacts: MessageReader<ShieldImpact>,
    viewed: Option<Single<Entity, With<ViewedShip>>>,
    mut track: Single<(&mut ShieldTrack, &mut BackgroundColor)>,
) {
    let (ref mut track, ref mut color) = *track;
    for impact in impacts.read() {
        match *impact {
            ShieldImpact::Break { ship } if viewed.as_deref() == Some(&ship) => track.flash_secs = SHIELD_FLASH_SECS,
            ShieldImpact::Break { .. } | ShieldImpact::Hit { .. } => {}
        }
    }
    track.flash_secs = (track.flash_secs - time.delta_secs()).max(0.0);
    // Blinks while it fades, so the empty bar catches the eye.
    let blink = (track.flash_secs * 10.0).fract() < 0.5;
    let strength = if blink { track.flash_secs / SHIELD_FLASH_SECS } else { 0.0 };
    color.set_if_neq(BackgroundColor(LINE.with_alpha(0.25).mix(&HIGHLIGHT, strength)));
}

/// How long the HUD says the lane was blocked before it counts down the cooldown.
const LANE_BLOCKED_SECS: f64 = 2.0;

fn update_hud(
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<TransportConfig>,
    ship: Option<Single<(Entity, &Cargo, &Banked, &BeaconCharge, Option<&ShipInactive>), With<ViewedShip>>>,
    observers: Query<&Sight, Without<ShipInactive>>,
    transports: Query<&Transport>,
    mut fields: Query<(&HudField, &mut Text, &mut TextColor, Option<&mut BackgroundColor>)>,
) {
    let Some(ship) = ship else { return };
    let (local, cargo, banked, charge, inactive) = *ship;
    let secs = |until: u64| until.saturating_sub(tick.0) as f64 / TICK_HZ;
    // Ours, unless it is leaving empty or its cooldown is over: then we can call another one.
    let own_transport = transports.iter().find(|transport| {
        transport.caller == local
            && match transport.state {
                TransportState::Aborted { .. } => transport.holds_off_caller(*tick),
                TransportState::WarpingIn { .. } | TransportState::Waiting { .. } | TransportState::Departing { .. } => {
                    true
                }
                TransportState::LeavingEmpty { .. } => false,
            }
    });
    let enemy_transports = transports.iter().filter(|transport| transport.caller != local).count();

    let state = match inactive {
        Some(ShipInactive::Destroyed { respawn_tick: Some(respawn_tick), .. }) => {
            format!("DESTROYED T-{:.1}S", secs(*respawn_tick))
        }
        Some(ShipInactive::Destroyed { respawn_tick: None, .. }) => "DESTROYED / OUT".to_string(),
        Some(ShipInactive::Aboard) => {
            let load = match own_transport.map(|transport| transport.state) {
                Some(TransportState::Departing { load, .. }) => load,
                Some(
                    TransportState::WarpingIn { .. }
                    | TransportState::Aborted { .. }
                    | TransportState::Waiting { .. }
                    | TransportState::LeavingEmpty { .. },
                )
                | None => 0,
            };
            format!("ABOARD / {load:03}")
        }
        Some(ShipInactive::Extracted { banked, respawn_tick: Some(respawn_tick) }) => {
            format!("EXTRACTED +{banked} T-{:.1}S", secs(*respawn_tick))
        }
        Some(ShipInactive::Extracted { banked, respawn_tick: None }) => format!("EXTRACTED +{banked} / OUT"),
        None => "ACTIVE".to_string(),
    };
    // From the sim's visibility, not the lighting: hidden means no other ship sees us.
    let seen = inactive.is_none() && observers.iter().any(|sight| sight.visible.contains(&local));
    let signature = match (inactive, seen) {
        (Some(_), _) => "----",
        (None, true) => "SEEN",
        (None, false) => "HIDDEN",
    };

    let (evac, evac_highlight) = match own_transport {
        Some(transport) => {
            let text = match transport.state {
                TransportState::WarpingIn { warp_tick, .. } => format!("WARP T-{:.0}S / CLEAR LANE", secs(warp_tick)),
                // Says why first, then how long until the next call.
                TransportState::Aborted { retry_tick }
                    if secs(retry_tick) > config.abort_cooldown_ticks as f64 / TICK_HZ - LANE_BLOCKED_SECS =>
                {
                    "LANE BLOCKED".to_string()
                }
                TransportState::Aborted { retry_tick } => format!("COOLDOWN T-{:.0}S", secs(retry_tick)),
                TransportState::Waiting { departs_tick } => format!("WAITING T-{:.0}S", secs(departs_tick)),
                TransportState::Departing { course: Course::Heading(_), .. } => "DEPARTING".to_string(),
                TransportState::Departing { course: Course::Holding, .. } => "HOLDING FOR A GAP".to_string(),
                TransportState::LeavingEmpty { .. } => "MISSED".to_string(),
            };
            (text, evac_color(transport, Some(local)))
        }
        None if charge.held_ticks > 0 => (
            format!("CALLING {:03.0}%", charge.held_ticks as f32 / config.beacon_hold_ticks as f32 * 100.0),
            HIGHLIGHT,
        ),
        // Enemy transports are worth intercepting; the edge arrows point to them.
        None if enemy_transports > 0 => (format!("READY [X] / {enemy_transports} ENEMY"), QUIET),
        None => ("READY / HOLD [X]".to_string(), QUIET),
    };
    let clock = running.map_or_else(|| "--:--".to_string(), |running| ui::clock(secs(running.end_tick)));

    let highlight_if = |important: bool| if important { HIGHLIGHT } else { QUIET };
    for (field, mut text, mut color, background) in &mut fields {
        let content = match field {
            HudField::Clock => clock.clone(),
            HudField::State => state.clone(),
            HudField::Cargo => format!("{:02}/{:02}", cargo.units, cargo.capacity),
            HudField::Banked => format!("{:03}", banked.units),
            HudField::Signature => signature.to_string(),
            HudField::Evac => evac.clone(),
        };
        if text.0 != content {
            text.0 = content;
        }
        // Being seen is the one thing worth shouting about: an inverted block.
        let (ink, fill) = match field {
            HudField::Signature if seen => (PANEL_BACKGROUND.with_alpha(1.0), HIGHLIGHT),
            HudField::Signature => (QUIET, Color::NONE),
            HudField::Clock => (QUIET, Color::NONE),
            HudField::State => (highlight_if(inactive.is_some()), Color::NONE),
            HudField::Cargo => (highlight_if(cargo.units >= cargo.capacity), Color::NONE),
            HudField::Banked => (QUIET, Color::NONE),
            HudField::Evac => (evac_highlight, Color::NONE),
        };
        color.set_if_neq(TextColor(ink));
        if let Some(mut background) = background {
            background.set_if_neq(BackgroundColor(fill));
        }
    }
}
