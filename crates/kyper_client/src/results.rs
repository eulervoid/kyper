//! The report after a match, one for each local player: how their run ended and what it did
//! to their credits and stash, then how every ship did.
//!
//! The profiles are settled by now (`base_station`), so what shows as back in the stash is
//! there. A game that joined goes back to the base station when the server does.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};
use kyper_profile::price;
use kyper_sim::prelude::*;

use crate::base_station::Profiles;
use crate::headline::{HeadlineSize, headline};
use crate::icons::{Icon, IconNode, accent_color};
use crate::render::crystal_color;
use crate::ui::{self, DIM, DefaultFocus, GAP, PAPER, RULE, SAGE, TAN, TEXT, UiFont};
use crate::{GameState, LocalPilots, net};

/// A run that ended without extracting.
const LOSS: Color = Color::srgb(0.87, 0.52, 0.46);

/// The panel with one report, and with two side by side.
const PANEL_WIDTH: f32 = 800.0;
const SPLIT_PANEL_WIDTH: f32 = 1140.0;
/// The bars comparing the ships' hauls.
const HAUL_BAR_WIDTH: f32 = 180.0;
const ICON_SIZE: f32 = 16.0;

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(GameState::Results), spawn_results)
        .add_systems(Update, show_credits.run_if(in_state(GameState::Results)));
}

/// Shows the credits of the `player`th local player, who earned `earned`.
#[derive(Component)]
struct CreditsText {
    player: usize,
    earned: u64,
}

fn spawn_results(
    mut commands: Commands,
    font: Res<UiFont>,
    results: Option<Res<MatchResults>>,
    settings: Res<MatchSettings>,
    locals: Res<LocalPilots>,
    session: Res<net::Session>,
) {
    let font = &*font;
    let ships = results
        .as_ref()
        .map_or(&[][..], |results| &results.ships[..]);
    let own_ships: Vec<&ShipResult> = locals
        .0
        .iter()
        .filter_map(|name| ships.iter().find(|ship| &ship.name == name))
        .collect();
    let width = match own_ships.len() {
        0 | 1 => PANEL_WIDTH,
        _ => SPLIT_PANEL_WIDTH,
    };
    commands
        .spawn((
            Name::new("Results"),
            DespawnOnExit(GameState::Results),
            ui::screen(),
        ))
        .with_children(|screen| {
            screen.spawn(ui::panel(width)).with_children(|panel| {
                if results.is_none() {
                    panel.spawn(font.text("THE MATCH ENDED WITHOUT RESULTS", TEXT, DIM));
                }
                panel
                    .spawn(Node {
                        column_gap: px(GAP * 2.0),
                        ..default()
                    })
                    .with_children(|reports| {
                        for (player, ship) in own_ships.iter().enumerate() {
                            if player > 0 {
                                reports.spawn(vertical_rule());
                            }
                            // What a server's players took in isn't known here.
                            let taken_in = settings.loadouts.get(&ship.name);
                            spawn_report(reports, font, player, ship, taken_in);
                        }
                    });
                panel.spawn(ui::rule());
                spawn_all_ships(panel, font, ships, &locals.0);
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|footer| {
                        let seed = results
                            .as_ref()
                            .map_or(String::new(), |results| format!("SEED {}", results.seed));
                        let note = match *session {
                            net::Session::Local => seed,
                            net::Session::Join { .. } => {
                                format!("{seed}   THE SERVER TAKES EVERYONE BACK")
                            }
                        };
                        footer.spawn(font.text(note, TEXT, DIM));
                        let mut button =
                            footer.spawn((DefaultFocus, ui::menu_button(font, "Base station")));
                        if let net::Session::Join { .. } = *session {
                            button.insert(InteractionDisabled);
                        }
                        button.observe(back_to_base_station);
                    });
            });
        });
}

fn back_to_base_station(
    _: On<Activate>,
    session: Res<net::Session>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if *session == net::Session::Local {
        next_state.set(GameState::BaseStation);
    }
}

/// One local player's run: how it ended, what it earned or cost, and what they have back.
fn spawn_report(
    reports: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    ship: &ShipResult,
    taken_in: Option<&Loadout>,
) {
    let (outcome, consequence, color) = fate_lines(&ship.fate);
    let earned = u64::from(ship.haul.crystals.credits());
    reports
        .spawn(column(px(0), 1.0, GAP))
        .with_children(|report| {
            report
                .spawn(Node {
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                })
                .with_children(|heading| {
                    heading.spawn((
                        column(auto(), 0.0, 0.0),
                        children![
                            headline(outcome, HeadlineSize::Outcome, color),
                            font.text(consequence, TEXT, DIM),
                        ],
                    ));
                    heading
                        .spawn(Node {
                            align_items: AlignItems::End,
                            flex_shrink: 0.0,
                            ..column(auto(), 0.0, 3.0)
                        })
                        .with_children(|credits| {
                            credits.spawn(font.text(ship.name.to_uppercase(), TEXT, TAN));
                            credits.spawn((
                                CreditsText { player, earned },
                                font.text("", TEXT, PAPER),
                            ));
                            credits.spawn(font.text(
                                format!(
                                    "{}, DRILLED {} CR",
                                    match ship.kills {
                                        1 => "1 KILL".to_string(),
                                        kills => format!("{kills} KILLS"),
                                    },
                                    ship.drilled.credits()
                                ),
                                TEXT,
                                DIM,
                            ));
                        });
                });
            report.spawn(ui::rule());
            report
                .spawn(Node {
                    column_gap: px(GAP * 3.0),
                    ..default()
                })
                .with_children(|sides| {
                    sides
                        .spawn(column(px(0), 1.0, GAP / 2.0))
                        .with_children(|side| spawn_changes(side, font, ship));
                    sides
                        .spawn(column(px(0), 1.0, GAP / 2.0))
                        .with_children(|side| {
                            spawn_kept(side, font, &ship.haul.extracted, taken_in);
                        });
                });
        });
}

/// What the run did to the player's wealth: the crystals it sold, and what it lost.
fn spawn_changes(side: &mut ChildSpawnerCommands, font: &UiFont, ship: &ShipResult) {
    let Haul { crystals, lost, .. } = &ship.haul;
    if !crystals.is_empty() || lost.is_empty() {
        side.spawn(font.label("Crystals sold"));
        side.spawn(list()).with_children(|rows| {
            if crystals.is_empty() {
                rows.spawn(font.text("NONE", TEXT, DIM));
            }
            for kind in CrystalKind::BY_WORTH {
                let units = crystals.units_of(kind);
                if units > 0 {
                    let credits = Crystals::of(kind, units).credits();
                    let mark = (Icon::Crystal, crystal_color(kind));
                    let value = format!("{credits} CR");
                    spawn_row(
                        rows,
                        font,
                        mark,
                        ui::crystal_name(kind),
                        Some(units),
                        &value,
                    );
                }
            }
        });
        spawn_sum(side, font, "EARNED", u64::from(crystals.credits()), PAPER);
    }
    if !lost.is_empty() {
        side.spawn(font.label("Lost"));
        side.spawn(list()).with_children(|rows| {
            for line in gear_lines(lost, None) {
                let value = format!("{} CR", line.credits);
                spawn_row(rows, font, line.mark(), line.name, Some(line.count), &value);
            }
        });
        let worth = lost.things().filter_map(price).sum();
        spawn_sum(side, font, "LOST", worth, LOSS);
    }
}

/// What the run brought back to the stash, or, if nothing, what the player always has.
fn spawn_kept(
    side: &mut ChildSpawnerCommands,
    font: &UiFont,
    extracted: &Gear,
    taken_in: Option<&Loadout>,
) {
    let extracted = &stashed(extracted);
    if extracted.is_empty() {
        side.spawn(font.label("Still yours"));
        side.spawn(list()).with_children(|rows| {
            let hull = (Icon::Hull, PAPER);
            spawn_row(rows, font, hull, "FREE SHIP", None, "ALWAYS");
            let weapon = Thing::Weapon(Loadout::FREE_WEAPON);
            let mark = (Icon::Thing(weapon), accent_color(weapon));
            spawn_row(rows, font, mark, ui::thing_name(weapon), None, "ALWAYS");
            rows.spawn(font.text("AND ALL YOU LEFT IN THE STASH", TEXT, DIM));
        });
        return;
    }
    side.spawn(font.label("Back in your stash"));
    side.spawn(list()).with_children(|rows| {
        for line in gear_lines(extracted, taken_in) {
            let note = match line.origin {
                Origin::Found => "FOUND",
                Origin::TakenIn => "",
            };
            spawn_row(rows, font, line.mark(), line.name, Some(line.count), note);
        }
    });
}

/// `extracted` without the free cannons, which the stash never takes.
fn stashed(extracted: &Gear) -> Gear {
    let mut stashed = extracted.clone();
    while stashed.remove(Thing::Weapon(Loadout::FREE_WEAPON)) {}
    stashed
}

/// Whether the player had it before the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Found,
    TakenIn,
}

/// Like things of a report, on one line.
#[derive(Debug, Clone, PartialEq)]
struct GearLine {
    /// `None` for the ship's own modules, which show as one.
    thing: Option<Thing>,
    name: &'static str,
    count: u32,
    credits: u64,
    origin: Origin,
}

impl GearLine {
    fn mark(&self) -> (Icon, Color) {
        match self.thing {
            Some(thing) => (Icon::Thing(thing), accent_color(thing)),
            None => (Icon::Hull, PAPER),
        }
    }
}

/// `gear` by kind, what was found first. With `taken_in`, what goes beyond it was found; the
/// modules of the ship are one line.
fn gear_lines(gear: &Gear, taken_in: Option<&Loadout>) -> Vec<GearLine> {
    let mut left_of_taken_in = taken_in.map(Loadout::gear);
    let mut lines: Vec<GearLine> = Vec::new();
    for thing in gear.things() {
        let was_taken_in = left_of_taken_in
            .as_mut()
            .is_none_or(|left| left.remove(thing));
        let origin = match was_taken_in {
            true => Origin::TakenIn,
            false => Origin::Found,
        };
        let (listed, name) = match (thing, origin) {
            (Thing::Module(_), Origin::TakenIn) => (None, "SHIP MODULES"),
            _ => (Some(thing), ui::thing_name(thing)),
        };
        let credits = price(thing).unwrap_or(0);
        match lines
            .iter_mut()
            .find(|line| line.thing == listed && line.origin == origin)
        {
            Some(line) => {
                line.count += 1;
                line.credits += credits;
            }
            None => lines.push(GearLine {
                thing: listed,
                name,
                count: 1,
                credits,
                origin,
            }),
        }
    }
    lines.sort_by_key(|line| match line.origin {
        Origin::Found => 0,
        Origin::TakenIn => 1,
    });
    lines
}

fn spawn_row(
    rows: &mut ChildSpawnerCommands,
    font: &UiFont,
    (icon, color): (Icon, Color),
    name: &str,
    count: Option<u32>,
    value: &str,
) {
    let cell = |text: String, width: f32| {
        (
            font.text(text, TEXT, PAPER),
            TextLayout::justify(Justify::Right),
            Node {
                width: px(width),
                ..default()
            },
        )
    };
    rows.spawn((
        Node {
            column_gap: px(GAP / 2.0),
            align_items: AlignItems::Center,
            padding: UiRect::vertical(px(1)),
            ..default()
        },
        children![
            (
                IconNode(icon),
                ImageNode::default().with_color(color),
                Node {
                    width: px(ICON_SIZE),
                    height: px(ICON_SIZE),
                    flex_shrink: 0.0,
                    ..default()
                },
            ),
            (
                font.text(name, TEXT, PAPER),
                Node {
                    flex_grow: 1.0,
                    ..default()
                },
            ),
            cell(count.map_or(String::new(), |count| count.to_string()), 33.0),
            cell(value.to_string(), 66.0),
        ],
    ));
}

fn spawn_sum(
    side: &mut ChildSpawnerCommands,
    font: &UiFont,
    caption: &str,
    credits: u64,
    color: Color,
) {
    side.spawn((
        Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            border: UiRect::top(px(1)),
            padding: UiRect::top(px(GAP / 2.0)),
            ..default()
        },
        BorderColor::all(RULE),
        children![
            font.text(caption, TEXT, PAPER),
            headline(format!("{credits} CR"), HeadlineSize::Title, color),
        ],
    ));
}

/// The credits now; the server may send the settled profile a moment after the results.
fn show_credits(
    session: Res<net::Session>,
    profiles: Profiles,
    mut texts: Query<(&CreditsText, &mut Text)>,
) {
    for (&CreditsText { player, earned }, mut text) in &mut texts {
        let Some(profile) = profiles.get(player) else {
            continue;
        };
        let now = profile.stash.credits();
        let shown = match *session {
            net::Session::Local if earned > 0 => {
                format!("CREDITS {} + {earned} = {now}", now.saturating_sub(earned))
            }
            net::Session::Local | net::Session::Join { .. } => format!("CREDITS {now}"),
        };
        ui::set_text(&mut text, shown);
    }
}

/// Every ship by place, the local players' marked, with a bar of its haul against the best.
fn spawn_all_ships(
    panel: &mut ChildSpawnerCommands,
    font: &UiFont,
    ships: &[ShipResult],
    locals: &[String],
) {
    let credits = |ship: &ShipResult| ship.haul.crystals.credits();
    let best_haul = ships.iter().map(credits).max().unwrap_or(0);
    panel.spawn(font.label("All ships"));
    panel.spawn(column(auto(), 0.0, 2.0)).with_children(|rows| {
        for (index, ship) in ships.iter().enumerate() {
            let (color, bar) = match locals.contains(&ship.name) {
                true => (TAN, SAGE),
                false => (PAPER, DIM),
            };
            let cell = |text: String, width: f32| {
                (
                    font.text(text, TEXT, color),
                    Node {
                        width: px(width),
                        ..default()
                    },
                )
            };
            rows.spawn((
                Node {
                    align_items: AlignItems::Baseline,
                    ..default()
                },
                children![
                    cell(format!("{:02}", index + 1), 33.0),
                    cell(ship.name.to_uppercase(), 110.0),
                    (
                        font.text(fate_name(&ship.fate), TEXT, color),
                        Node {
                            flex_grow: 1.0,
                            ..default()
                        }
                    ),
                    ui::scale_bar(
                        Node {
                            width: px(HAUL_BAR_WIDTH),
                            height: px(8),
                            ..default()
                        },
                        credits(ship) as f32 / best_haul.max(1) as f32,
                        bar,
                        (),
                    ),
                    (
                        cell(format!("{} CR", credits(ship)), 72.0),
                        TextLayout::justify(Justify::Right),
                    ),
                ],
            ));
        }
    });
}

/// The fate's headline, what it meant, and its colour.
fn fate_lines(fate: &ShipFate) -> (&'static str, String, Color) {
    match fate {
        ShipFate::Extracted => (
            "EXTRACTED",
            "LEFT ON A TRANSPORT WITH THE HAUL".into(),
            SAGE,
        ),
        ShipFate::Destroyed { by } => (
            "DESTROYED",
            match by {
                Some(Killer::Ship(name)) => format!("SHOT DOWN BY {}", name.to_uppercase()),
                Some(Killer::Guards) => "SHOT DOWN BY THE GUARDS".into(),
                None => "NOBODY SHOT IT DOWN".into(),
            },
            LOSS,
        ),
        ShipFate::Stranded => (
            "STRANDED",
            "STILL IN THE ARENA WHEN THE TIME RAN OUT".into(),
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

fn list() -> Node {
    column(auto(), 0.0, 0.0)
}

/// Its children stacked, `gap` apart.
fn column(basis: Val, grow: f32, gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        flex_basis: basis,
        flex_grow: grow,
        row_gap: px(gap),
        ..default()
    }
}

/// A 1 px vertical rule between two reports.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The free cannon comes back out with the ship, but there is nothing to stash.
    #[test]
    fn the_free_cannon_is_not_stashed() {
        let mut extracted = Gear::default();
        extracted.push(Thing::Weapon(Loadout::FREE_WEAPON));
        assert!(stashed(&extracted).is_empty());
    }

    /// What goes beyond the loadout was found; the ship's own modules are one line.
    #[test]
    fn found_gear_is_told_from_what_was_taken_in() {
        let fitting = StockFitting::Light.fitting();
        let modules = fitting.spine().modules();
        let taken_in = Loadout {
            fitting: LoadoutFitting::Owned(fitting),
            carried: Gear {
                items: vec![ItemKind::RepairKit],
                ..default()
            },
            ..default()
        };
        let mut extracted = taken_in.gear();
        extracted.push(Thing::Item(ItemKind::RepairKit));
        extracted.push(Thing::Module(Module::Frame));

        let lines: Vec<_> = gear_lines(&extracted, Some(&taken_in))
            .into_iter()
            .map(|line| (line.name, line.count, line.origin))
            .collect();
        assert_eq!(
            lines,
            [
                ("REPAIR KIT", 1, Origin::Found),
                ("FRAME", 1, Origin::Found),
                ("REPAIR KIT", 1, Origin::TakenIn),
                ("SHIP MODULES", modules.len() as u32, Origin::TakenIn),
            ]
        );
    }
}
