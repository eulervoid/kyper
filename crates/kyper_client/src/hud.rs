//! HUD (Bevy UI) in the style of an 80s technical drawing: one thin strip at the bottom
//! centre, set in small Departure Mono, with hairline frames, registration marks and column
//! rules like a departures board. Everything is dim; only what needs attention (being seen,
//! low hull, full hold, the ship's state, the evac) lights up.

use avian2d::prelude::Position;
use bevy::prelude::*;
use bevy::text::{FontSmoothing, FontSource};
use kyper_sim::{TICK_HZ, prelude::*};

use crate::LocalShip;
use crate::render::evac_color;

/// Highlighted text: the paper colour of the Departure Mono site.
const INK: Color = Color::srgb(0.925, 0.925, 0.92);
/// Ordinary values.
const QUIET: Color = Color::srgba(0.925, 0.925, 0.92, 0.5);
/// Labels and hairlines: the site's olive-grey line colour.
const LINE: Color = Color::srgba(0.5, 0.5, 0.44, 0.6);
const PANEL_BACKGROUND: Color = Color::srgba(0.02, 0.02, 0.02, 0.55);
/// Departure Mono is drawn on an 11 px grid, so this size stays pixel-sharp.
const FONT_SIZE: f32 = 11.0;
const HULL_BAR_CELLS: usize = 20;
/// Hull fraction below which the hull lights up.
const LOW_HULL: f32 = 0.35;
const MARK_LENGTH: f32 = 6.0;

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, spawn_hud)
        .add_systems(Update, update_hud);
}

/// The text fields the HUD rewrites every frame.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum HudField {
    State,
    Hull,
    Cargo,
    Banked,
    Signature,
    Evac,
}

/// One cell of the segmented hull bar; lit up to the hull fraction.
#[derive(Component)]
struct HullCell(usize);

#[derive(Clone)]
struct HudFont(Handle<Font>);

impl HudFont {
    fn text(&self, text: &str, color: Color) -> impl Bundle {
        (
            Text::new(text),
            TextFont {
                font: FontSource::Handle(self.0.clone()),
                font_size: FONT_SIZE.into(),
                font_smoothing: FontSmoothing::None,
                ..default()
            },
            TextColor(color),
        )
    }
}

fn spawn_hud(mut commands: Commands, assets: Res<AssetServer>) {
    let font = HudFont(assets.load("fonts/DepartureMono-Regular.otf"));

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
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: px(0),
            right: px(0),
            bottom: px(18),
            justify_content: JustifyContent::Center,
            ..default()
        })
        .add_child(strip);

    let caption = commands
        .spawn((Node {
            position_type: PositionType::Absolute,
            left: px(-1),
            top: px(-16),
            ..default()
        },))
        .id();
    commands.entity(strip).add_child(caption);
    for mark in registration_marks() {
        let mark = commands.spawn((mark, BorderColor::all(QUIET))).id();
        commands.entity(strip).add_child(mark);
    }

    let hull_bar = commands
        .spawn(Node {
            column_gap: px(1),
            height: px(7),
            margin: UiRect::right(px(6)),
            ..default()
        })
        .with_children(|bar| {
            for index in 0..HULL_BAR_CELLS {
                bar.spawn((
                    Node {
                        width: px(3),
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(LINE),
                    HullCell(index),
                ));
            }
        })
        .id();
    let hull_value = commands
        .spawn(Node {
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|value| {
            value.spawn((font.text("", QUIET), HudField::Hull));
        })
        .id();
    commands.entity(hull_value).insert_children(0, &[hull_bar]);

    let signature = commands
        .spawn((
            font.text("", QUIET),
            Node {
                padding: UiRect::horizontal(px(3)),
                align_self: AlignSelf::Start,
                ..default()
            },
            BackgroundColor(Color::NONE),
            HudField::Signature,
        ))
        .id();

    let state = text_value(&mut commands, &font, HudField::State);
    let cargo = text_value(&mut commands, &font, HudField::Cargo);
    let banked = text_value(&mut commands, &font, HudField::Banked);
    let evac = text_value(&mut commands, &font, HudField::Evac);
    let columns = [
        column(&mut commands, &font, "STATE", state, 132.0),
        column(&mut commands, &font, "HULL", hull_value, 124.0),
        column(&mut commands, &font, "CARGO", cargo, 40.0),
        column(&mut commands, &font, "BANKED", banked, 44.0),
        column(&mut commands, &font, "SIGNAL", signature, 50.0),
        column(&mut commands, &font, "EVAC", evac, 150.0),
    ];
    for (index, column) in columns.into_iter().enumerate() {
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
            commands.entity(strip).add_child(rule);
        }
        commands.entity(strip).add_child(column);
    }
}

fn text_value(commands: &mut Commands, font: &HudFont, field: HudField) -> Entity {
    commands.spawn((font.text("", QUIET), field)).id()
}

/// A labelled column. Fixed widths keep the strip from jittering as values change length.
fn column(
    commands: &mut Commands,
    font: &HudFont,
    label: &str,
    value: Entity,
    width: f32,
) -> Entity {
    let label = commands.spawn(font.text(label, LINE)).id();
    commands
        .spawn(Node {
            flex_direction: FlexDirection::Column,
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

fn update_hud(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    ship: Option<
        Single<
            (
                Entity,
                &Health,
                &Cargo,
                &Banked,
                &BeaconCharge,
                Option<&ShipInactive>,
            ),
            With<LocalShip>,
        >,
    >,
    observers: Query<&Sight, Without<ShipInactive>>,
    transports: Query<(&Transport, &Position)>,
    mut fields: Query<(
        &HudField,
        &mut Text,
        &mut TextColor,
        Option<&mut BackgroundColor>,
    )>,
    mut cells: Query<(&HullCell, &mut BackgroundColor), Without<HudField>>,
) {
    let Some(ship) = ship else { return };
    let (local, health, cargo, banked, charge, inactive) = *ship;
    let secs = |until: u64| until.saturating_sub(tick.0) as f64 / TICK_HZ;
    // Ours, unless it is leaving empty: then we can call another one.
    let own_transport = transports.iter().find(|(transport, _)| {
        transport.caller == local
            && match transport.state {
                TransportState::Inbound
                | TransportState::Waiting { .. }
                | TransportState::Departing { .. } => true,
                TransportState::LeavingEmpty => false,
            }
    });
    let enemy_transports = transports
        .iter()
        .filter(|(transport, _)| transport.caller != local)
        .count();

    let state = match inactive {
        Some(ShipInactive::Destroyed { respawn_tick, .. }) => {
            format!("DESTROYED T-{:.1}S", secs(*respawn_tick))
        }
        Some(ShipInactive::Aboard) => {
            let load = match own_transport.map(|(transport, _)| transport.state) {
                Some(TransportState::Departing { load }) => load,
                Some(
                    TransportState::Inbound
                    | TransportState::Waiting { .. }
                    | TransportState::LeavingEmpty,
                )
                | None => 0,
            };
            format!("ABOARD / {load:03}")
        }
        Some(ShipInactive::Extracted {
            banked,
            respawn_tick,
        }) => {
            format!("EXTRACTED +{banked} T-{:.1}S", secs(*respawn_tick))
        }
        None => "ACTIVE".to_string(),
    };
    // From the sim's visibility, not the lighting: hidden means no other ship sees us.
    let seen = inactive.is_none() && observers.iter().any(|sight| sight.visible.contains(&local));
    let signature = match (inactive, seen) {
        (Some(_), _) => "----",
        (None, true) => "SEEN",
        (None, false) => "HIDDEN",
    };

    let (evac, evac_color) = match own_transport {
        Some((transport, position)) => {
            let text = match transport.state {
                TransportState::Inbound => {
                    format!("INBOUND {:.0} M", position.distance(transport.beacon))
                }
                TransportState::Waiting { departs_tick } => {
                    format!("WAITING T-{:.0}S", secs(departs_tick))
                }
                TransportState::Departing { .. } => "DEPARTING".to_string(),
                TransportState::LeavingEmpty => "MISSED".to_string(),
            };
            (text, evac_color(transport, Some(local)))
        }
        None if charge.held_ticks > 0 => (
            format!(
                "CALLING {:03.0}%",
                charge.held_ticks as f32 / config.beacon_hold_ticks as f32 * 100.0
            ),
            INK,
        ),
        // Enemy transports are worth intercepting; the edge arrows point to them.
        None if enemy_transports > 0 => (format!("READY [X] / {enemy_transports} ENEMY"), QUIET),
        None => ("READY / HOLD [X]".to_string(), QUIET),
    };

    let low_hull = inactive.is_none() && health.fraction() < LOW_HULL;
    let hull_color = if low_hull { INK } else { QUIET };
    let highlight_if = |important: bool| if important { INK } else { QUIET };
    for (field, mut text, mut color, background) in &mut fields {
        let content = match field {
            HudField::State => state.clone(),
            HudField::Hull => format!("{:03.0}%", health.fraction() * 100.0),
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
            HudField::Signature if seen => (PANEL_BACKGROUND.with_alpha(1.0), INK),
            HudField::Signature => (QUIET, Color::NONE),
            HudField::State => (highlight_if(inactive.is_some()), Color::NONE),
            HudField::Hull => (hull_color, Color::NONE),
            HudField::Cargo => (highlight_if(cargo.units >= cargo.capacity), Color::NONE),
            HudField::Banked => (QUIET, Color::NONE),
            HudField::Evac => (evac_color, Color::NONE),
        };
        color.set_if_neq(TextColor(ink));
        if let Some(mut background) = background {
            background.set_if_neq(BackgroundColor(fill));
        }
    }

    let lit_cells = (health.fraction() * HULL_BAR_CELLS as f32).ceil() as usize;
    for (cell, mut background) in &mut cells {
        let color = if cell.0 < lit_cells {
            hull_color
        } else {
            LINE.with_alpha(0.25)
        };
        background.set_if_neq(BackgroundColor(color));
    }
}
