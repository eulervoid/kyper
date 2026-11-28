//! Minimal HUD (Bevy UI): match clock, shield bar and hull cells, carried items and the
//! progress of using one, cargo, whether the ship is hidden, and respawn countdown. Lives as long as the match.

use avian2d::prelude::Position;
use bevy::prelude::*;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::{GameState, ViewedShip};
use crate::render::{REPAIR_KIT_COLOR, SHIELD_CHARGE_COLOR};
use crate::shield::ShieldImpact;
use crate::ui::{self, UiFont};

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(GameState::Match), spawn_hud)
        .add_systems(Update, (update_hud, update_items, flash_shield_bar).run_if(in_state(GameState::Match)));
}

const BAR_WIDTH: f32 = 110.0;
const BAR_HEIGHT: f32 = 6.0;
const SHIELD_COLOR: Color = Color::srgb(0.45, 0.8, 1.0);
const SHIELD_FLASH_COLOR: Color = Color::WHITE;
const SHIELD_FLASH_SECS: f32 = 0.6;
/// Hull cells: as many as gun hits the full hull takes.
const HULL_CELL_GAP: f32 = 4.0;

#[derive(Component)]
struct StatusText;

/// The shield and hull gauges; hidden while the ship is out of play.
#[derive(Component)]
struct Gauges;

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

/// The progress bar of an item in use; hidden otherwise.
#[derive(Component)]
struct ItemUseGauge;

#[derive(Component)]
struct ItemUseFill;

fn item_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::ShieldCharge => "CHARGE",
        ItemKind::RepairKit => "KIT",
    }
}

fn item_color(kind: ItemKind) -> Color {
    match kind {
        ItemKind::ShieldCharge => SHIELD_CHARGE_COLOR,
        ItemKind::RepairKit => REPAIR_KIT_COLOR,
    }
}

/// A label beside a gauge.
fn gauge_row(font: &UiFont, label: &str, gauge: impl Bundle) -> impl Bundle {
    (
        Node { column_gap: px(ui::GAP), align_items: AlignItems::Center, ..default() },
        children![(Node { width: px(ui::GAP * 7.0), ..default() }, font.label(label)), gauge],
    )
}

fn spawn_hud(mut commands: Commands, font: Res<UiFont>) {
    let shield_bar = (
        ShieldTrack::default(),
        Node { width: px(BAR_WIDTH), height: px(BAR_HEIGHT), ..default() },
        BackgroundColor(ui::RULE),
        children![(ShieldFill, Node { height: percent(100), ..default() }, BackgroundColor(SHIELD_COLOR))],
    );
    let hull_cells = (
        HullCells,
        Node { width: px(BAR_WIDTH), height: px(BAR_HEIGHT), column_gap: px(HULL_CELL_GAP), ..default() },
    );
    let item_counts = (
        Node { column_gap: px(ui::GAP), ..default() },
        children![
            (ItemCount(ItemKind::ShieldCharge), font.text("", ui::TEXT, item_color(ItemKind::ShieldCharge))),
            (ItemCount(ItemKind::RepairKit), font.text("", ui::TEXT, item_color(ItemKind::RepairKit))),
        ],
    );
    let use_bar = (
        Node { width: px(BAR_WIDTH), height: px(BAR_HEIGHT), ..default() },
        BackgroundColor(ui::RULE),
        children![(ItemUseFill, Node { height: percent(100), ..default() }, BackgroundColor(ui::PAPER))],
    );
    commands.spawn((
        DespawnOnExit(GameState::Match),
        Node {
            position_type: PositionType::Absolute,
            left: px(16),
            bottom: px(12),
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            ..default()
        },
        children![
            (
                Gauges,
                Node { flex_direction: FlexDirection::Column, row_gap: px(4), ..default() },
                children![
                    gauge_row(&font, "shield", shield_bar),
                    gauge_row(&font, "hull", hull_cells),
                    gauge_row(&font, "items", item_counts),
                    (ItemUseGauge, gauge_row(&font, "using", use_bar)),
                ],
            ),
            (font.text("", ui::TEXT, ui::PAPER), StatusText),
        ],
    ));
}

/// One cell per gun hit the full hull takes; a cell stays lit while any of its hit is
/// left, so the lit cells count the hits to death.
fn update_hull_cells(
    commands: &mut Commands,
    health: &Health,
    gun_damage: f32,
    cells_node: Entity,
    cells: Option<&Children>,
    colors: &mut Query<&mut BackgroundColor, Without<ShieldTrack>>,
) {
    let count = (health.max / gun_damage).ceil().max(1.0) as usize;
    let lit = (health.current.max(0.0) / gun_damage).ceil() as usize;
    let existing = cells.map_or(0, |cells| cells.len());
    if existing != count {
        commands.entity(cells_node).despawn_children();
        commands.entity(cells_node).with_children(|parent| {
            for _ in 0..count {
                parent.spawn((Node { flex_grow: 1.0, ..default() }, BackgroundColor(ui::RULE)));
            }
        });
        return;
    }
    for (index, &cell) in cells.into_iter().flatten().enumerate() {
        if let Ok(mut color) = colors.get_mut(cell) {
            color.set_if_neq(BackgroundColor(if index < lit { ui::TAN } else { ui::RULE }));
        }
    }
}

fn update_items(
    tick: Res<SimTick>,
    config: Res<ItemConfig>,
    ship: Option<Single<(&Inventory, &ItemUse), With<ViewedShip>>>,
    mut counts: Query<(&ItemCount, &mut Text)>,
    mut gauge: Single<&mut Node, (With<ItemUseGauge>, Without<ItemUseFill>)>,
    mut fill: Single<(&mut Node, &mut BackgroundColor), (With<ItemUseFill>, Without<ItemUseGauge>)>,
) {
    let Some(ship) = ship else { return };
    let (inventory, item_use) = *ship;
    for (ItemCount(kind), mut text) in &mut counts {
        let content = format!("{} {}/{}", item_name(*kind), inventory.count(*kind), config.capacity(*kind));
        if text.0 != content {
            text.0 = content;
        }
    }
    let display = match *item_use {
        ItemUse::Idle => Display::None,
        ItemUse::Using { kind, done_tick } => {
            let left = done_tick.saturating_sub(tick.0) as f32 / config.use_ticks.max(1) as f32;
            let (ref mut fill_node, ref mut color) = *fill;
            fill_node.width = percent((1.0 - left).clamp(0.0, 1.0) * 100.0);
            color.set_if_neq(BackgroundColor(item_color(kind)));
            Display::Flex
        }
    };
    if gauge.display != display {
        gauge.display = display;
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
    color.set_if_neq(BackgroundColor(ui::RULE.mix(&SHIELD_FLASH_COLOR, strength)));
}

fn update_hud(
    mut commands: Commands,
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<TransportConfig>,
    weapon: Res<WeaponConfig>,
    ship: Option<Single<(Entity, &Health, &Shield, &Cargo, &Banked, &BeaconCharge, Option<&ShipInactive>), With<ViewedShip>>>,
    observers: Query<&Sight, Without<ShipInactive>>,
    transports: Query<(&Transport, &Position)>,
    mut text: Single<&mut Text, With<StatusText>>,
    mut gauges: Single<&mut Node, (With<Gauges>, Without<ShieldFill>)>,
    mut shield_fill: Single<&mut Node, (With<ShieldFill>, Without<Gauges>)>,
    hull_cells: Single<(Entity, Option<&Children>), With<HullCells>>,
    mut cell_colors: Query<&mut BackgroundColor, Without<ShieldTrack>>,
) {
    let Some(ship) = ship else { return };
    let (local, health, shield, cargo, banked, charge, inactive) = *ship;
    let display = if inactive.is_some() { Display::None } else { Display::Flex };
    if gauges.display != display {
        gauges.display = display;
    }
    let fill = percent(shield.fraction() * 100.0);
    if shield_fill.width != fill {
        shield_fill.width = fill;
    }
    let (cells_node, cells) = *hull_cells;
    update_hull_cells(&mut commands, health, weapon.damage, cells_node, cells, &mut cell_colors);
    let secs = |until: u64| until.saturating_sub(tick.0) as f64 / TICK_HZ;
    let transport = transports.iter().next();
    let status = match inactive {
        Some(ShipInactive::Destroyed { respawn_tick: Some(respawn_tick), .. }) => {
            format!("DESTROYED - respawn in {:.1}s", secs(*respawn_tick))
        }
        Some(ShipInactive::Destroyed { respawn_tick: None, .. }) => "DESTROYED - out until the next match".to_string(),
        Some(ShipInactive::Aboard) => {
            let load = match transport.map(|(transport, _)| transport.state) {
                Some(TransportState::Departing { load }) => load,
                Some(TransportState::Inbound | TransportState::Waiting { .. } | TransportState::LeavingEmpty)
                | None => 0,
            };
            format!("ABOARD with {load} - leaving the arena")
        }
        Some(ShipInactive::Extracted { banked, respawn_tick: Some(respawn_tick) }) => {
            format!("EXTRACTED +{banked} - next run in {:.1}s", secs(*respawn_tick))
        }
        Some(ShipInactive::Extracted { banked, respawn_tick: None }) => {
            format!("EXTRACTED +{banked} - out until the next match")
        }
        None => {
            // From the sim's visibility, not the lighting: hidden means no other ship sees us.
            let seen = observers.iter().any(|sight| sight.visible.contains(&local));
            format!(
                "CARGO {}/{}   {}",
                cargo.units,
                cargo.capacity,
                if seen { "SEEN" } else { "HIDDEN" }
            )
        }
    };
    let evac = match transport {
        None if charge.held_ticks > 0 => format!(
            "CALLING EVAC {:.0}%",
            charge.held_ticks as f32 / config.beacon_hold_ticks as f32 * 100.0
        ),
        None => "EVAC READY - hold X to call".to_string(),
        Some((transport, position)) if transport.caller == local => match transport.state {
            TransportState::Inbound => {
                format!("EVAC INBOUND - {:.0} m out", position.distance(transport.beacon))
            }
            TransportState::Waiting { departs_tick } => {
                format!("EVAC WAITING - departs in {:.0}s", secs(departs_tick))
            }
            TransportState::Departing { .. } => "EVAC DEPARTING".to_string(),
            TransportState::LeavingEmpty => "EVAC MISSED".to_string(),
        },
        Some((transport, _)) => match transport.state {
            TransportState::Inbound => "ENEMY EVAC INBOUND".to_string(),
            TransportState::Waiting { .. } => "ENEMY EVAC LANDED - it's vulnerable".to_string(),
            TransportState::Departing { load } => format!("ENEMY EVAC DEPARTING with {load}"),
            TransportState::LeavingEmpty => "ENEMY EVAC LEAVING".to_string(),
        },
    };
    let clock = running.map_or_else(String::new, |running| ui::clock(secs(running.end_tick)));
    let content = format!("T-{clock}   {evac}\n{status}   BANKED {}", banked.units);
    if text.0 != content {
        text.0 = content;
    }
}
