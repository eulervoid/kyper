//! The results screen after a match: each ship's haul (crystals banked, gear brought out
//! and lost) and how its run ended.
//! Back to the lobby keeps the roster and settings. A game that joined goes back when the
//! server does.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};
use kyper_sim::prelude::*;

use crate::ui::{self, DIM, DefaultFocus, GAP, PAPER, TAN, TEXT, TITLE, UiFont};
use crate::{GameState, LocalPilots, net};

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

    commands
        .spawn((
            Name::new("Results"),
            DespawnOnExit(GameState::Results),
            ui::screen(),
        ))
        .with_children(|screen| {
            screen.spawn(ui::panel(font, 572.0)).with_children(|panel| {
                panel
                    .spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::End,
                        ..default()
                    })
                    .with_children(|header| {
                        header.spawn(font.text("MATCH REPORT", TITLE, PAPER));
                        header.spawn(font.label(&format!("Seed {seed}")));
                    });
                panel.spawn(ui::rule());
                panel.spawn(table_row(
                    font,
                    ["RANK", "PILOT", "BANKED", "FATE"].map(String::from),
                    DIM,
                ));
                for (rank, ship) in ships.iter().enumerate() {
                    let color = if locals.0.contains(&ship.name) {
                        TAN
                    } else {
                        PAPER
                    };
                    let fate = match ship.fate {
                        ShipFate::Extracted => "EXTRACTED",
                        ShipFate::Destroyed => "DESTROYED",
                        ShipFate::Stranded => "STRANDED",
                    };
                    panel.spawn(table_row(
                        font,
                        [
                            format!("{:02}", rank + 1),
                            ship.name.to_uppercase(),
                            format!("{} CR", ship.haul.crystals.credits()),
                            fate.into(),
                        ],
                        color,
                    ));
                    for (caption, gear) in
                        [("OUT", &ship.haul.extracted), ("LOST", &ship.haul.lost)]
                    {
                        if !gear.is_empty() {
                            panel.spawn(gear_row(font, caption, gear));
                        }
                    }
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

/// Fixed-width columns, like a departure board.
fn table_row(font: &UiFont, cells: [String; 4], color: Color) -> impl Bundle {
    let [rank, pilot, banked, fate] = cells;
    let cell = |text: String, width: f32| {
        (
            font.text(text, TEXT, color),
            Node {
                width: px(width),
                ..default()
            },
        )
    };
    (
        Node {
            align_items: AlignItems::Baseline,
            padding: UiRect::vertical(px(2)),
            ..default()
        },
        children![
            cell(rank, 55.0),
            cell(pilot, 176.0),
            cell(banked, 110.0),
            cell(fate, 176.0)
        ],
    )
}

/// What a ship brought out or lost, under its row:
/// `OUT  GRENADE LAUNCHER, 2 SHIELD CHARGE, 1 CARGO POD`.
fn gear_row(font: &UiFont, caption: &str, gear: &Gear) -> impl Bundle {
    let weapons = gear
        .weapons
        .iter()
        .map(|&kind| ui::weapon_name(kind).to_string());
    let items = ItemKind::ALL.into_iter().filter_map(|kind| {
        let count = gear.items.iter().filter(|&&item| item == kind).count();
        (count > 0).then(|| format!("{count} {}", ui::item_name(kind)))
    });
    let modules = Module::ALL.into_iter().filter_map(|module| {
        let count = gear.module_count(module);
        (count > 0).then(|| format!("{count} {}", ui::module_name(module)))
    });
    let listing = weapons
        .chain(items)
        .chain(modules)
        .collect::<Vec<_>>()
        .join(", ");
    (
        Node {
            padding: UiRect::left(px(55)),
            column_gap: px(GAP),
            ..default()
        },
        children![
            (
                font.text(caption, TEXT, DIM),
                Node {
                    width: px(44),
                    ..default()
                }
            ),
            font.text(listing, TEXT, DIM),
        ],
    )
}
