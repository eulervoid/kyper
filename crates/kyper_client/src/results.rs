//! The results screen after a match: crystals banked per ship and how each run ended.
//! Back to the lobby keeps the roster and settings. The host takes the players who joined
//! back with it.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};
use kyper_sim::prelude::*;

use crate::ui::{self, DIM, DefaultFocus, PAPER, TAN, TEXT, TITLE, UiFont};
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
                            ship.haul.crystals.to_string(),
                            fate.into(),
                        ],
                        color,
                    ));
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
                            net::Session::Join { .. } => "THE HOST TAKES EVERYONE BACK",
                            net::Session::Local | net::Session::Host { .. } => {
                                "BANKED: CRYSTALS EXTRACTED THIS MATCH"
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
