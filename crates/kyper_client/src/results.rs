//! The results screen after a match, a debrief for each local player: how their run
//! ended, what they banked, brought out and lost, and what they did (place, kills,
//! drilled). The other ships follow as a footnote.
//! Back to the lobby keeps the roster and settings. A game that joined goes back when the
//! server does.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};
use kyper_sim::prelude::*;

use crate::render::crystal_color;
use crate::ui::{self, DIM, DefaultFocus, GAP, PAPER, RULE, SAGE, TAN, TEXT, TITLE, UiFont};
use crate::{GameState, LocalPilots, net};

/// A run that ended without extracting.
const LOSS: Color = Color::srgb(0.87, 0.52, 0.46);

/// Panel width with one debrief; each further one widens it by as much.
const PANEL_WIDTH: f32 = 572.0;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(GameState::Results), spawn_results);
}

fn spawn_results(
    mut commands: Commands,
    font: Res<UiFont>,
    results: Option<Res<MatchResults>>,
    locals: Res<LocalPilots>,
    session: Res<net::Session>,
) {
    let font = &*font;
    let ships = results
        .as_ref()
        .map_or(&[][..], |results| &results.ships[..]);
    let seed = results
        .as_ref()
        .map_or_else(|| "-".to_string(), |results| results.seed.to_string());
    // The local players' ships, in the order they joined, with their place (1-based).
    let debriefs: Vec<(usize, &ShipResult)> = locals
        .0
        .iter()
        .filter_map(|name| {
            ships
                .iter()
                .enumerate()
                .find(|(_, ship)| &ship.name == name)
                .map(|(index, ship)| (index + 1, ship))
        })
        .collect();
    let others: Vec<(usize, &ShipResult)> = ships
        .iter()
        .enumerate()
        .filter(|(_, ship)| !locals.0.contains(&ship.name))
        .map(|(index, ship)| (index + 1, ship))
        .collect();
    let columns = debriefs.len().max(1) as f32;
    let width = PANEL_WIDTH * columns;

    commands
        .spawn((
            Name::new("Results"),
            DespawnOnExit(GameState::Results),
            ui::screen(),
        ))
        .with_children(|screen| {
            screen.spawn(ui::panel(font, width)).with_children(|panel| {
                panel.spawn(spread(children![
                    font.label("Match report"),
                    font.label(&format!("Seed {seed}")),
                ]));
                if results.is_none() {
                    panel.spawn(font.text("THE MATCH ENDED WITHOUT RESULTS", TEXT, DIM));
                }
                if !debriefs.is_empty() {
                    panel
                        .spawn(Node {
                            column_gap: px(GAP * 2.0),
                            ..default()
                        })
                        .with_children(|row| {
                            for (column, &(place, ship)) in debriefs.iter().enumerate() {
                                if column > 0 {
                                    row.spawn(vertical_rule());
                                }
                                spawn_debrief(row, font, ship, place, ships.len());
                            }
                        });
                }
                if !others.is_empty() {
                    panel.spawn(ui::rule());
                    panel.spawn(font.label(match debriefs.is_empty() {
                        true => "Ships",
                        false => "The others",
                    }));
                    panel.spawn(column(2.0, ())).with_children(|rows| {
                        for (place, ship) in others {
                            rows.spawn(other_row(font, place, ship));
                        }
                    });
                }
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|footer| {
                        let hint = match *session {
                            net::Session::Join { .. } => "THE SERVER TAKES EVERYONE BACK",
                            net::Session::Local => {
                                "YOUR HAUL GOES TO YOUR STASH, CRYSTALS AS CREDITS"
                            }
                        };
                        footer.spawn(font.text(hint, TEXT, DIM));
                        let mut button =
                            footer.spawn((DefaultFocus, ui::menu_button(font, "Back to lobby")));
                        if let net::Session::Join { .. } = *session {
                            button.insert(InteractionDisabled);
                        }
                        button.observe(
                            |_: On<Activate>, mut next_state: ResMut<NextState<GameState>>| {
                                next_state.set(GameState::Lobby);
                            },
                        );
                    });
            });
        });
}

/// One local player's run: their fate, their haul and their stats.
fn spawn_debrief(
    row: &mut ChildSpawnerCommands,
    font: &UiFont,
    ship: &ShipResult,
    place: usize,
    ship_count: usize,
) {
    let (headline, consequence, color) = fate_lines(&ship.fate);
    let banked = ship.haul.crystals;
    row.spawn(Node {
        flex_basis: px(0),
        flex_grow: 1.0,
        flex_direction: FlexDirection::Column,
        row_gap: px(GAP),
        ..default()
    })
    .with_children(|debrief| {
        // The fate.
        debrief.spawn(column(
            0.0,
            children![
                font.text(ship.name.to_uppercase(), TEXT, TAN),
                (
                    font.text(headline, TITLE, color),
                    Node {
                        margin: UiRect::vertical(px(GAP / 2.0)),
                        ..default()
                    }
                ),
                font.text(consequence, TEXT, DIM),
            ],
        ));
        debrief.spawn(ui::rule());
        // The haul.
        debrief.spawn(column(GAP / 2.0, ())).with_children(|haul| {
            haul.spawn(font.label("Banked"));
            haul.spawn(font.text(
                format!("{} CR", banked.credits()),
                TITLE,
                match banked.is_empty() {
                    true => DIM,
                    false => PAPER,
                },
            ));
            spawn_crystal_breakdown(haul, font, banked);
        });
        debrief
            .spawn(Node {
                column_gap: px(GAP * 2.0),
                ..default()
            })
            .with_children(|gear| {
                spawn_gear_column(gear, font, "Brought out", &ship.haul.extracted);
                spawn_gear_column(gear, font, "Lost", &ship.haul.lost);
                // The stats' third column, so the gear lines up with them.
                gear.spawn(third());
            });
        debrief.spawn(ui::rule());
        // What the ship did.
        debrief
            .spawn(Node {
                column_gap: px(GAP * 2.0),
                ..default()
            })
            .with_children(|stats| {
                stats.spawn(stat(font, "Place", format!("{place} OF {ship_count}")));
                stats.spawn(stat(font, "Kills", ship.kills.to_string()));
                stats.spawn(stat(
                    font,
                    "Drilled",
                    format!("{} CR", ship.drilled.credits()),
                ));
            });
    });
}

/// The fate's headline, what it meant, and its colour.
fn fate_lines(fate: &ShipFate) -> (String, &'static str, Color) {
    match fate {
        ShipFate::Extracted => (
            "EXTRACTED".into(),
            "LEFT ON A TRANSPORT WITH THE HAUL",
            SAGE,
        ),
        ShipFate::Destroyed { by } => (
            fate_name(fate),
            match by {
                Some(_) => "SHOT DOWN, WHAT IT CARRIED IS LOST",
                None => "WHAT IT CARRIED IS LOST",
            },
            LOSS,
        ),
        ShipFate::Stranded => (
            "STRANDED".into(),
            "STILL IN THE ARENA WHEN THE TIME RAN OUT",
            LOSS,
        ),
    }
}

/// How a run ended, in a few words: `DESTROYED BY P2`.
fn fate_name(fate: &ShipFate) -> String {
    match fate {
        ShipFate::Extracted => "EXTRACTED".into(),
        ShipFate::Destroyed { by: None } => "DESTROYED".into(),
        ShipFate::Destroyed {
            by: Some(Killer::Ship(name)),
        } => format!("DESTROYED BY {}", name.to_uppercase()),
        ShipFate::Destroyed {
            by: Some(Killer::Guards),
        } => "DESTROYED BY THE GUARDS".into(),
        ShipFate::Stranded => "STRANDED".into(),
    }
}

/// The banked units by kind, the most valuable first, each after a swatch in its
/// crystal's colour: `■ 1 EXOTIC  ■ 4 RARE  ■ 12 COMMON`.
fn spawn_crystal_breakdown(parent: &mut ChildSpawnerCommands, font: &UiFont, banked: Crystals) {
    parent
        .spawn(Node {
            column_gap: px(GAP),
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|breakdown| {
            if banked.is_empty() {
                breakdown.spawn(font.text("NOTHING BANKED", TEXT, DIM));
            }
            for kind in CrystalKind::BY_WORTH {
                let units = banked.units_of(kind);
                if units == 0 {
                    continue;
                }
                breakdown.spawn((
                    Node {
                        width: px(7),
                        height: px(7),
                        margin: UiRect::right(px(-GAP / 2.0)),
                        ..default()
                    },
                    BackgroundColor(crystal_color(kind)),
                ));
                breakdown.spawn(font.text(
                    format!("{units} {}", crystal_kind_name(kind)),
                    TEXT,
                    PAPER,
                ));
            }
        });
}

fn crystal_kind_name(kind: CrystalKind) -> &'static str {
    match kind {
        CrystalKind::Common => "COMMON",
        CrystalKind::Rare => "RARE",
        CrystalKind::Exotic => "EXOTIC",
    }
}

/// Gear under a caption, a line per kind with its count: `2 SHIELD CHARGE`.
fn spawn_gear_column(parent: &mut ChildSpawnerCommands, font: &UiFont, caption: &str, gear: &Gear) {
    let mut counted: Vec<(Thing, u32)> = Vec::new();
    for thing in gear.things() {
        match counted.iter_mut().find(|(other, _)| *other == thing) {
            Some((_, count)) => *count += 1,
            None => counted.push((thing, 1)),
        }
    }
    parent.spawn(third()).with_children(|column| {
        column.spawn(font.label(caption));
        if counted.is_empty() {
            column.spawn(font.text("NOTHING", TEXT, DIM));
        }
        for (thing, count) in counted {
            let name = ui::thing_name(thing);
            column.spawn(font.text(
                match count {
                    1 => name.to_string(),
                    _ => format!("{count} {name}"),
                },
                TEXT,
                PAPER,
            ));
        }
    });
}

/// A stat under its caption.
fn stat(font: &UiFont, caption: &str, value: String) -> impl Bundle {
    (
        third(),
        children![font.label(caption), font.text(value, TEXT, PAPER)],
    )
}

/// Another ship, in a quiet line: `01  AI 1  EXTRACTED  300 CR`.
fn other_row(font: &UiFont, place: usize, ship: &ShipResult) -> impl Bundle {
    let cell = |text: String, width: f32| {
        (
            font.text(text, TEXT, DIM),
            Node {
                width: px(width),
                ..default()
            },
        )
    };
    (
        Node {
            align_items: AlignItems::Baseline,
            ..default()
        },
        children![
            cell(format!("{place:02}"), 33.0),
            cell(ship.name.to_uppercase(), 110.0),
            (
                font.text(fate_name(&ship.fate), TEXT, DIM),
                Node {
                    flex_grow: 1.0,
                    ..default()
                }
            ),
            font.text(format!("{} CR", ship.haul.crystals.credits()), TEXT, DIM),
        ],
    )
}

/// One of three equal columns, its children stacked.
fn third() -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        flex_basis: px(0),
        flex_grow: 1.0,
        row_gap: px(2),
        ..default()
    }
}

/// Its children side by side, pushed to either end.
fn spread(children: impl Bundle) -> impl Bundle {
    (
        Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::End,
            ..default()
        },
        children,
    )
}

/// Its children stacked, `gap` apart.
fn column(gap: f32, children: impl Bundle) -> impl Bundle {
    (
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(gap),
            ..default()
        },
        children,
    )
}

/// A 1 px vertical rule between two debriefs.
fn vertical_rule() -> impl Bundle {
    (
        Node {
            width: px(1),
            align_self: AlignSelf::Stretch,
            ..default()
        },
        BackgroundColor(RULE),
    )
}
