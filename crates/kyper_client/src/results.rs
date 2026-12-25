//! The report after a match, one for each local player: how their run ended, the value it
//! gained (or lost), its expenses and what it brought out, then every ship by value gained.
//!
//! All of it comes from the match's results ([`MatchBalance`]), so it is the same for a game
//! that joined a server. The profiles are settled by now (`base_station`), so what was brought
//! out is in the stash. Which blueprints it taught follows from the stations before the match
//! ([`StationsBeforeMatch`]). A game that joined goes back to the base station when the server does.

use std::borrow::Cow;
use std::collections::BTreeSet;

use bevy::{math::CompassOctant, prelude::*, ui::InteractionDisabled, ui_widgets::Activate};
use kyper_profile::{ChangedPart, MatchBalance, sell_price};
use kyper_sim::prelude::*;

use crate::base_station::{Profiles, StationsBeforeMatch};
use crate::headline::{HeadlineKind, HeadlineSize, headline};
use crate::icons::{Icon, IconNode, accent_color};
use crate::roster::Roster;
use crate::scroll_list::{SCROLLBAR_SPACE, scroll_by, spawn_scroll_list};
use crate::ui::{self, DefaultFocus, GAP, Navigated, TEXT_SIZE, UiFont, colors};
use crate::{GameState, LocalPilots, net};

/// The panel with one report, and with two side by side.
const PANEL_WIDTH: f32 = 800.0;
/// Wide enough for five digits beside `DESTROYED` in the wider headline font (M42).
const SPLIT_PANEL_WIDTH: f32 = 1240.0;
/// The bars comparing the values the ships gained.
const VALUE_BAR_WIDTH: f32 = 180.0;
const ICON_SIZE: f32 = 16.0;
const ROW_PADDING: f32 = 1.0;
const ROW_HEIGHT: f32 = ICON_SIZE + 2.0 * ROW_PADDING;
/// However much a list holds, so that two reports and eight ships fit 720 px. The last row that
/// shows of a longer list is cut in half: there is more.
const LIST_HEIGHT: f32 = 14.5 * ROW_HEIGHT;
/// How far a press up or down scrolls: an even number of rows keeps the last one cut in half.
const SCROLL_STEP: f32 = 2.0 * ROW_HEIGHT;

pub fn plugin(app: &mut App) {
    app.add_observer(go_back)
        .add_systems(OnEnter(GameState::Results), spawn_results)
        .add_systems(Update, show_stashes.run_if(in_state(GameState::Results)))
        .add_observer(scroll_report);
}

/// A list of the report of a local player, by their place among the local players.
#[derive(Component)]
struct ReportList {
    player: usize,
}

/// The button is all there is to focus, so up and down are free to scroll: both lists of the
/// player who pressed them. The wheel scrolls the one under the cursor.
fn scroll_report(
    navigated: On<Navigated>,
    roster: Res<Roster>,
    mut lists: Query<(&ReportList, &ComputedNode, &mut ScrollPosition)>,
) {
    let distance = match navigated.direction {
        CompassOctant::North => -SCROLL_STEP,
        CompassOctant::South => SCROLL_STEP,
        CompassOctant::NorthEast
        | CompassOctant::East
        | CompassOctant::SouthEast
        | CompassOctant::SouthWest
        | CompassOctant::West
        | CompassOctant::NorthWest => return,
    };
    let player = roster
        .local_devices()
        .position(|device| device == navigated.device);
    for (list, node, mut position) in &mut lists {
        if Some(list.player) == player {
            scroll_by(&mut position, node, distance);
        }
    }
}

/// Shows the credits and the worth of the stash of a local player.
#[derive(Component)]
struct StashText {
    /// Their place among the local players.
    player: usize,
    /// How much the match changed the stash's worth ([`MatchBalance::value_gained`]).
    value_gained: i64,
}

fn spawn_results(
    mut commands: Commands,
    font: Res<UiFont>,
    results: Option<Res<MatchResults>>,
    locals: Res<LocalPilots>,
    session: Res<net::Session>,
    profiles: Profiles,
    stations: Res<StationsBeforeMatch>,
) {
    let font = &*font;
    let ships = results
        .as_ref()
        .map_or(&[][..], |results| &results.ships[..]);
    let own_ships: Vec<(usize, &ShipResult)> = locals
        .0
        .iter()
        .enumerate()
        .filter_map(|(player, name)| {
            let ship = ships.iter().find(|ship| &ship.name == name)?;
            Some((player, ship))
        })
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
                    panel.spawn(font.text(
                        "THE MATCH ENDED WITHOUT RESULTS",
                        TEXT_SIZE,
                        colors::SECONDARY_TEXT,
                    ));
                }
                panel
                    .spawn(Node {
                        column_gap: px(GAP * 2.0),
                        ..default()
                    })
                    .with_children(|reports| {
                        for (index, &(player, ship)) in own_ships.iter().enumerate() {
                            if index > 0 {
                                reports.spawn(vertical_rule());
                            }
                            let station = stations.0.get(player);
                            let blueprints = station.map_or(BTreeSet::new(), |station| {
                                station.new_blueprints(&ship.haul.extracted)
                            });
                            let livery = profiles.livery(player);
                            spawn_report(reports, font, player, ship, &blueprints, livery);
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
                        footer.spawn(font.text(note, TEXT_SIZE, colors::SECONDARY_TEXT));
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
    next_state: ResMut<NextState<GameState>>,
) {
    leave_results(&session, next_state);
}

/// The back button does what the only button here does.
fn go_back(
    _: On<ui::GoBack>,
    state: Res<State<GameState>>,
    session: Res<net::Session>,
    next_state: ResMut<NextState<GameState>>,
) {
    if *state.get() == GameState::Results {
        leave_results(&session, next_state);
    }
}

fn leave_results(session: &net::Session, mut next_state: ResMut<NextState<GameState>>) {
    if *session == net::Session::Local {
        next_state.set(GameState::BaseStation);
    }
}

/// One local player's run: how it ended and what it gained, its expenses, what it brought out.
fn spawn_report(
    reports: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    ship: &ShipResult,
    blueprints: &BTreeSet<Thing>,
    livery: Color,
) {
    let (outcome, consequence, outcome_color) = fate_lines(&ship.fate);
    let balance = MatchBalance::of(ship);
    let value_gained = balance.value_gained();
    let (value_caption, value_color) = match value_gained {
        ..0 => ("VALUE LOST", colors::LOSS),
        0 => ("VALUE GAINED", colors::TEXT),
        1.. => ("VALUE GAINED", colors::SUCCESS),
    };
    let kills = match ship.kills {
        1 => "1 KILL".to_string(),
        kills => format!("{kills} KILLS"),
    };
    let deeds = format!("{kills}, DRILLED {} CR", ship.drilled.credits());
    reports
        .spawn(column(px(0), 1.0, GAP))
        .with_children(|report| {
            report
                .spawn(column(auto(), 0.0, 3.0))
                .with_children(|heading| {
                    heading.spawn((
                        apart(),
                        children![
                            headline(
                                outcome,
                                HeadlineKind::Words,
                                HeadlineSize::Outcome,
                                outcome_color
                            ),
                            headline(
                                format!("{} CR", value_gained.unsigned_abs()),
                                HeadlineKind::Number,
                                HeadlineSize::Outcome,
                                value_color,
                            ),
                        ],
                    ));
                    heading.spawn((
                        apart(),
                        children![
                            font.text(consequence, TEXT_SIZE, colors::SECONDARY_TEXT),
                            font.text(value_caption, TEXT_SIZE, value_color),
                        ],
                    ));
                    heading.spawn((
                        apart(),
                        children![
                            (
                                Node {
                                    column_gap: px(GAP),
                                    ..default()
                                },
                                children![
                                    font.text(
                                        ship.name.to_uppercase(),
                                        TEXT_SIZE,
                                        colors::LOCAL_PLAYER,
                                    ),
                                    font.text(deeds, TEXT_SIZE, colors::SECONDARY_TEXT),
                                ],
                            ),
                            (
                                StashText {
                                    player,
                                    value_gained,
                                },
                                font.text("", TEXT_SIZE, colors::TEXT),
                            ),
                        ],
                    ));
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
                        .with_children(|side| {
                            side.spawn(font.label("Expenses"));
                            let rows = expense_rows(&balance, ship, livery);
                            spawn_list(side, player, |list| spawn_rows(list, font, &rows));
                            let sum = -(balance.spent() as i64);
                            spawn_sum(side, font, "SPENT", sum);
                        });
                    sides
                        .spawn(column(px(0), 1.0, GAP / 2.0))
                        .with_children(|side| {
                            side.spawn(font.label("Inventory"));
                            let rows = inventory_rows(&balance, livery);
                            spawn_list(side, player, |list| {
                                for &thing in blueprints {
                                    spawn_blueprint_row(list, font, thing, livery);
                                }
                                spawn_rows(list, font, &rows);
                            });
                            let sum = balance.earned() as i64;
                            spawn_sum(side, font, "FOUND", sum);
                        });
                });
        });
}

/// What a row of a list shows. An expense needn't be a thing.
#[derive(Debug, Clone, PartialEq)]
struct ListRow {
    icon: Icon,
    color: Color,
    /// `None` for what is more than one thing.
    rarity: Option<Rarity>,
    name: Cow<'static, str>,
    count: u32,
    /// What it adds to the value gained, or takes off it; `None` for what was only brought
    /// back.
    value: Option<i64>,
}

/// What was used up or lost, and what the damage to the parts that came back costs. Of a ship that
/// came back, the parts that broke have a row each; a lost ship is one row.
fn expense_rows(balance: &MatchBalance, ship: &ShipResult, livery: Color) -> Vec<ListRow> {
    let ship_came_back = !ship.haul.extracted_parts.is_empty();
    let name = |thing: Thing| match thing.as_module() {
        Some((module, _)) if ship_came_back => format!("{} BROKEN", ui::module_name(module)).into(),
        Some(_) | None => taken_in_name(thing),
    };
    let lost = by_name(&balance.expenses, name);
    let lost = lost.into_iter().map(|named| {
        let worth = named.worth as i64;
        named.row(Some(-worth), livery)
    });
    let damaged = balance.changed_parts.iter();
    let damaged = damaged.filter(|part| part.value_gained() < 0).map(|part| {
        let name = ui::thing_name(Thing::of_module(part.module, part.after));
        changed_part_row(part, name, livery)
    });
    let mut rows: Vec<ListRow> = lost.chain(damaged).collect();
    rows.sort_by_key(|row| row.value);
    rows
}

/// What was found or mended, then what was brought back.
fn inventory_rows(balance: &MatchBalance, livery: Color) -> Vec<ListRow> {
    let found = by_name(&balance.found, ui::thing_name)
        .into_iter()
        .map(|named| {
            let worth = named.worth as i64;
            named.row(Some(worth), livery)
        });
    let mended = balance.changed_parts.iter();
    let mended = mended.filter(|part| part.value_gained() > 0).map(|part| {
        let name = format!("{} MENDED", ui::module_name(part.module));
        changed_part_row(part, name.into(), livery)
    });
    let mut kept = balance.kept.clone();
    for part in &balance.changed_parts {
        kept.push(Thing::of_module(part.module, part.after));
    }
    let kept = by_name(&kept, taken_in_name)
        .into_iter()
        .map(|named| named.row(None, livery));
    found.chain(mended).chain(kept).collect()
}

fn changed_part_row(part: &ChangedPart, name: Cow<'static, str>, livery: Color) -> ListRow {
    let thing = Thing::Module(part.module);
    ListRow {
        icon: Icon::Thing(thing),
        color: accent_color(thing, livery),
        rarity: Some(thing.rarity()),
        name,
        count: 1,
        value: Some(part.value_gained()),
    }
}

/// The things of some gear that share a name.
struct NamedThings {
    /// One of them.
    thing: Thing,
    name: Cow<'static, str>,
    count: u32,
    worth: u64,
}

impl NamedThings {
    fn row(self, value: Option<i64>, livery: Color) -> ListRow {
        let (icon, color, rarity) = match &*self.name {
            SHIP_MODULES => (Icon::Hull, colors::TEXT, None),
            _ => (
                Icon::Thing(self.thing),
                accent_color(self.thing, livery),
                Some(self.thing.rarity()),
            ),
        };
        ListRow {
            icon,
            color,
            rarity,
            name: self.name,
            count: self.count,
            value,
        }
    }
}

const SHIP_MODULES: &str = "SHIP MODULES";

/// The modules a player takes in are those of their ship, which show as one.
fn taken_in_name(thing: Thing) -> Cow<'static, str> {
    match thing {
        Thing::Module(_) | Thing::DamagedPart(_) => SHIP_MODULES.into(),
        Thing::Item(_)
        | Thing::Weapon(_)
        | Thing::Valuable(_)
        | Thing::Material(_)
        | Thing::Substance(_) => ui::thing_name(thing),
    }
}

/// `gear` by name, what is worth most first.
fn by_name(gear: &Gear, name_of: impl Fn(Thing) -> Cow<'static, str>) -> Vec<NamedThings> {
    let mut all: Vec<NamedThings> = Vec::new();
    for (thing, count) in gear.entries() {
        let name = name_of(thing);
        let worth = sell_price(thing) * u64::from(count);
        match all.iter_mut().find(|named| named.name == name) {
            Some(named) => {
                named.count += count;
                named.worth += worth;
            }
            None => all.push(NamedThings {
                thing,
                name,
                count,
                worth,
            }),
        }
    }
    all.sort_by_key(|named| std::cmp::Reverse(named.worth));
    all
}

fn spawn_list(
    side: &mut ChildSpawnerCommands,
    player: usize,
    rows: impl FnOnce(&mut ChildSpawnerCommands),
) {
    side.spawn(Node {
        height: px(LIST_HEIGHT),
        flex_direction: FlexDirection::Column,
        ..default()
    })
    .with_children(|area| {
        let list = spawn_scroll_list(area, ReportList { player });
        area.commands_mut().entity(list).with_children(rows);
    });
}

fn spawn_rows(list: &mut ChildSpawnerCommands, font: &UiFont, rows: &[ListRow]) {
    if rows.is_empty() {
        list.spawn(font.text("NONE", TEXT_SIZE, colors::SECONDARY_TEXT));
    }
    for row in rows {
        spawn_row(list, font, row);
    }
}

/// A thing the station can make from now on, above what was found.
fn spawn_blueprint_row(
    rows: &mut ChildSpawnerCommands,
    font: &UiFont,
    thing: Thing,
    livery: Color,
) {
    rows.spawn(row_node()).with_children(|cells| {
        spawn_icon_and_name(
            cells,
            font,
            Icon::Thing(thing),
            accent_color(thing, livery),
            Some(thing.rarity()),
            &ui::thing_name(thing),
        );
        cells.spawn((
            font.text("NEW BLUEPRINT", TEXT_SIZE, colors::EMPHASIS),
            TextLayout::no_wrap(),
        ));
    });
}

fn row_node() -> Node {
    Node {
        column_gap: px(GAP / 2.0),
        align_items: AlignItems::Center,
        padding: UiRect::vertical(px(ROW_PADDING)),
        flex_shrink: 0.0,
        ..default()
    }
}

fn spawn_row(rows: &mut ChildSpawnerCommands, font: &UiFont, row: &ListRow) {
    let cell = |text: String, width: f32| {
        (
            font.text(text, TEXT_SIZE, colors::TEXT),
            TextLayout::justify(Justify::Right),
            Node {
                width: px(width),
                ..default()
            },
        )
    };
    rows.spawn(row_node()).with_children(|cells| {
        spawn_icon_and_name(cells, font, row.icon, row.color, row.rarity, &row.name);
        cells.spawn(cell(row.count.to_string(), 33.0));
        let value = row.value.map_or(String::new(), signed_credits);
        // Leaves a GRENADE LAUNCHER its line in a split-screen report.
        cells.spawn(cell(value, 66.0));
    });
}

fn spawn_icon_and_name(
    cells: &mut ChildSpawnerCommands,
    font: &UiFont,
    icon: Icon,
    color: Color,
    rarity: Option<Rarity>,
    name: &str,
) {
    let mut icon = cells.spawn((
        IconNode(icon),
        ImageNode::default().with_color(color),
        Node {
            width: px(ICON_SIZE),
            height: px(ICON_SIZE),
            flex_shrink: 0.0,
            ..default()
        },
    ));
    if let Some(rarity) = rarity {
        icon.insert(ui::thing_frame(rarity));
    }
    let name_color = rarity.map_or(colors::TEXT, colors::thing_name);
    cells.spawn((
        font.text(name, TEXT_SIZE, name_color),
        Node {
            flex_grow: 1.0,
            ..default()
        },
    ));
}

/// The sum of a list's values, in line with them.
fn spawn_sum(side: &mut ChildSpawnerCommands, font: &UiFont, caption: &str, value: i64) {
    side.spawn((
        Node {
            border: UiRect::top(px(1)),
            padding: UiRect::new(px(0), px(SCROLLBAR_SPACE), px(GAP / 2.0), px(0)),
            ..apart()
        },
        BorderColor::all(colors::LINE),
        children![
            font.text(caption, TEXT_SIZE, colors::TEXT),
            font.text(signed_credits(value), TEXT_SIZE, colors::TEXT),
        ],
    ));
}

/// `+40 CR`, `-75 CR`, `0 CR`.
fn signed_credits(value: i64) -> String {
    match value {
        0 => "0 CR".into(),
        _ => format!("{value:+} CR"),
    }
}

/// The credits, which no match changes, and the stash's worth now; the server may send the
/// settled profile a moment after the results.
fn show_stashes(profiles: Profiles, mut texts: Query<(&StashText, &mut Text)>) {
    for (stash_text, mut text) in &mut texts {
        if let Some(profile) = profiles.get(stash_text.player) {
            let stash = &profile.stash;
            let change = match stash_text.value_gained {
                0 => "0".to_string(),
                value => format!("{value:+}"),
            };
            let shown = format!(
                "CREDITS {}   STASH {} ({change})",
                stash.credits(),
                stash.worth(),
            );
            ui::set_text(&mut text, shown);
        }
    }
}

/// The ships with the values they gained, the highest first, then those still on their first run
/// when the match was cut short: the gear they took in is neither lost nor brought out, so they
/// have no value to rank by. On a later run, that gear is settled and the free loadout costs
/// nothing, so the value is what the ship has gained so far.
fn ranked(ships: &[ShipResult]) -> Vec<(&ShipResult, Option<i64>)> {
    let mut ranked: Vec<(&ShipResult, Option<i64>)> = ships
        .iter()
        .map(|ship| {
            let value = match ship.fate {
                ShipFate::Unknown { earlier_runs: 0 } => None,
                ShipFate::Extracted
                | ShipFate::Destroyed { .. }
                | ShipFate::Stranded
                | ShipFate::Unknown { earlier_runs: 1.. } => {
                    Some(MatchBalance::of(ship).value_gained())
                }
            };
            (ship, value)
        })
        .collect();
    // `None` is less than any value.
    ranked.sort_by_key(|&(_, value)| std::cmp::Reverse(value));
    ranked
}

/// Shown for the place and the value of a ship that has no value to rank by.
const NO_VALUE: &str = "--";

/// Every ship by the value it gained, the local players' marked, with a bar of that value.
fn spawn_all_ships(
    panel: &mut ChildSpawnerCommands,
    font: &UiFont,
    ships: &[ShipResult],
    locals: &[String],
) {
    let ranked = ranked(ships);
    let scale = ValueScale::over(ranked.iter().filter_map(|&(_, value)| value));
    panel.spawn(font.label("All ships by value gained"));
    panel.spawn(column(auto(), 0.0, 2.0)).with_children(|rows| {
        for (index, &(ship, value)) in ranked.iter().enumerate() {
            let (color, bar) = match locals.contains(&ship.name) {
                true => (colors::LOCAL_PLAYER, colors::BAR),
                false => (colors::TEXT, colors::SECONDARY_TEXT),
            };
            let (place, credits) = match value {
                Some(value) => (format!("{:02}", index + 1), signed_credits(value)),
                None => (NO_VALUE.into(), NO_VALUE.into()),
            };
            let cell = |text: String, width: f32| {
                (
                    font.text(text, TEXT_SIZE, color),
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
                    cell(place, 33.0),
                    cell(ship.name.to_uppercase(), 110.0),
                    (
                        font.text(fate_name(&ship.fate), TEXT_SIZE, color),
                        Node {
                            flex_grow: 1.0,
                            ..default()
                        }
                    ),
                    value_bar(&scale, value.unwrap_or(0), bar),
                    (cell(credits, 72.0), TextLayout::justify(Justify::Right),),
                ],
            ));
        }
    });
}

/// The scale the ships' bars share, from the biggest loss (or 0) to the biggest gain (or 0).
#[derive(Debug, Clone, Copy, PartialEq)]
struct ValueScale {
    lowest: i64,
    highest: i64,
}

impl ValueScale {
    fn over(values: impl Iterator<Item = i64> + Clone) -> Self {
        Self {
            lowest: values.clone().fold(0, i64::min),
            highest: values.fold(0, i64::max),
        }
    }

    /// Where `value` is on it, from 0 to 1.
    fn share(&self, value: i64) -> f32 {
        let length = (self.highest - self.lowest).max(1);
        (value - self.lowest) as f32 / length as f32
    }
}

/// A bar from the scale's zero line to `value`: to the right for a gain, to the left for a
/// loss.
fn value_bar(scale: &ValueScale, value: i64, color: Color) -> impl Bundle {
    let zero = scale.share(0);
    let end = scale.share(value);
    (
        Node {
            width: px(VALUE_BAR_WIDTH),
            height: px(8),
            border: UiRect::bottom(px(1)),
            ..default()
        },
        BorderColor::all(colors::BAR_SCALE),
        children![
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(zero.min(end) * 100.0),
                    bottom: px(1),
                    width: percent((end - zero).abs() * 100.0),
                    height: px(4),
                    ..default()
                },
                BackgroundColor(color),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(zero * 100.0),
                    bottom: px(0),
                    width: px(1),
                    height: percent(100),
                    ..default()
                },
                BackgroundColor(colors::CORNER_MARK),
            ),
        ],
    )
}

/// The fate's headline, what it meant, and its colour.
fn fate_lines(fate: &ShipFate) -> (&'static str, String, Color) {
    match fate {
        ShipFate::Extracted => (
            "EXTRACTED",
            "LEFT THE ARENA WITH THE HAUL".into(),
            colors::SUCCESS,
        ),
        ShipFate::Destroyed { by } => (
            "DESTROYED",
            match by {
                Some(Killer::Ship(name)) => format!("SHOT DOWN BY {}", name.to_uppercase()),
                Some(Killer::Guards) => "SHOT DOWN BY THE GUARDS".into(),
                None => "NOBODY SHOT IT DOWN".into(),
            },
            colors::LOSS,
        ),
        ShipFate::Stranded => (
            "STRANDED",
            "STILL IN THE ARENA WHEN THE TIME RAN OUT".into(),
            colors::LOSS,
        ),
        ShipFate::Unknown { .. } => (
            "UNKNOWN",
            "STILL IN THE ARENA WHEN THE MATCH WAS CUT SHORT".into(),
            colors::TEXT,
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
        ShipFate::Unknown { .. } => "UNKNOWN".into(),
    }
}

/// Its two children at either end of the line.
fn apart() -> Node {
    Node {
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::Center,
        ..default()
    }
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
        BackgroundColor(colors::LINE),
    )
}

#[cfg(test)]
mod tests {
    use kyper_sim::fitting::{Engine, Jets};
    use kyper_sim::loadout::ExtractedPart;

    use super::*;
    use crate::roster::InputDevice;

    fn result(name: &str, taken_in: Gear, extracted: Gear) -> ShipResult {
        ShipResult {
            name: name.into(),
            taken_in,
            haul: Haul {
                extracted,
                ..default()
            },
            fate: ShipFate::Extracted,
            kills: 0,
            drilled: Substances::NONE,
        }
    }

    fn substances(units: u32) -> Gear {
        Gear {
            substances: Substances::of(SubstanceKind::Brack, units),
            ..default()
        }
    }

    fn shown(rows: Vec<ListRow>) -> Vec<(String, u32, Option<i64>)> {
        rows.into_iter()
            .map(|row| (row.name.into_owned(), row.count, row.value))
            .collect()
    }

    /// Found things come first and with their value; the ship's own modules are one row.
    #[test]
    fn the_lists_tell_found_things_from_brought_back_ones_and_expenses() {
        let fitting = StockFitting::Light.fitting();
        let modules = fitting.spine().modules().len() as u32;
        let loadout = Loadout {
            fitting: LoadoutFitting::whole(&fitting),
            own_weapon: Some(WeaponKind::Cannon),
            carried: Gear {
                items: vec![ItemKind::RepairKit, ItemKind::Rocket, ItemKind::Rocket],
                ..substances(10)
            },
        };
        let mut extracted = loadout.gear();
        extracted.take(Thing::Item(ItemKind::Rocket), 2);
        extracted.push(Thing::Item(ItemKind::RepairKit));
        extracted.push(Thing::Module(Module::Frame));
        extracted.append(substances(15));

        let ship = result("P1", loadout.gear(), extracted);
        let balance = MatchBalance::of(&ship);
        let worth = |thing| sell_price(thing) as i64;
        assert_eq!(
            shown(inventory_rows(&balance, Color::WHITE)),
            [
                (
                    "REPAIR KIT",
                    1,
                    Some(worth(Thing::Item(ItemKind::RepairKit)))
                ),
                ("FRAME", 1, Some(worth(Thing::Module(Module::Frame)))),
                (ui::substance_name(SubstanceKind::Brack), 15, Some(15)),
                ("SHIP MODULES", modules, None),
                ("CANNON", 1, None),
                ("REPAIR KIT", 1, None),
                (ui::substance_name(SubstanceKind::Brack), 10, None),
            ]
            .map(|(name, count, value)| (name.to_owned(), count, value))
        );
        let rockets = 2 * worth(Thing::Item(ItemKind::Rocket));
        assert_eq!(
            shown(expense_rows(&balance, &ship, Color::WHITE)),
            [(
                ui::item_name(ItemKind::Rocket).to_owned(),
                2,
                Some(-rockets)
            )]
        );
    }

    /// Each damaged and broken part of a ship that came back is an expense of its own; a lost ship
    /// is one.
    #[test]
    fn damage_is_listed_part_by_part() {
        let percent = ConditionPercent::new;
        let jets = Module::Jets(Jets::Basic);
        let engine = Module::Engine(Engine::Large);
        let loadout = Loadout {
            fitting: LoadoutFitting::all_own(
                &StockFitting::Light.fitting(),
                &FittedConditions::new([percent(100), percent(100), percent(40)]),
            ),
            own_weapon: Some(WeaponKind::Cannon),
            ..default()
        };
        let taken_in = loadout.gear();
        let mut extracted = taken_in.clone();
        extracted.take(Thing::Module(engine), 1);
        extracted.take(Thing::of_module(jets, percent(40)), 1);
        extracted.push(Thing::of_module(engine, percent(60)));
        let mut ship = result("P1", taken_in.clone(), extracted);
        ship.haul.extracted_parts = [(engine, Some(60)), (jets, Some(100)), (jets, None)]
            .map(|(module, left)| ExtractedPart {
                module,
                condition: left.map(percent),
            })
            .into();

        let balance = MatchBalance::of(&ship);
        let rows = expense_rows(&balance, &ship, Color::WHITE);
        let sum: i64 = rows.iter().filter_map(|row| row.value).sum();
        assert_eq!(sum, balance.value_gained());
        let mut names: Vec<String> = rows.iter().map(|row| row.name.to_string()).collect();
        names.sort();
        let engine_name = ui::module_name(engine);
        let jets_name = ui::module_name(jets);
        let mut expected = [format!("{engine_name} 60%"), format!("{jets_name} BROKEN")];
        expected.sort();
        assert_eq!(names, expected);

        let lost = result("P1", taken_in, Gear::default());
        let rows = expense_rows(&MatchBalance::of(&lost), &lost, Color::WHITE);
        let names: Vec<&str> = rows.iter().map(|row| &*row.name).collect();
        assert!(
            names.contains(&SHIP_MODULES) && names.len() == 2,
            "{names:?}"
        );
    }

    /// Up and down scroll the lists of whoever pressed them, as far as those go.
    #[test]
    fn each_player_scrolls_their_own_lists() {
        let (first, second) = (
            InputDevice::KeyboardMouse,
            InputDevice::Gamepad(Entity::PLACEHOLDER),
        );
        let mut app = App::new();
        let mut roster = Roster::default();
        roster.add_second(second);
        app.insert_resource(roster).add_observer(scroll_report);
        let mut list = |player, rows: f32| {
            let node = ComputedNode {
                size: Vec2::new(200.0, LIST_HEIGHT),
                content_size: Vec2::new(200.0, rows * ROW_HEIGHT),
                ..default()
            };
            let list = (ReportList { player }, node, ScrollPosition::default());
            app.world_mut().spawn(list).id()
        };
        let (long, short, other) = (list(0, 40.0), list(0, 3.0), list(1, 40.0));
        let mut press = |device, direction| {
            app.world_mut().trigger(Navigated { device, direction });
            [long, short, other].map(|list| app.world().get::<ScrollPosition>(list).unwrap().y)
        };
        assert_eq!(press(first, CompassOctant::South), [SCROLL_STEP, 0.0, 0.0]);
        assert_eq!(press(first, CompassOctant::East), [SCROLL_STEP, 0.0, 0.0]);
        assert_eq!(
            press(second, CompassOctant::South),
            [SCROLL_STEP, 0.0, SCROLL_STEP]
        );
        for _ in 0..40 {
            press(first, CompassOctant::South);
        }
        let bottom = 40.0 * ROW_HEIGHT - LIST_HEIGHT;
        assert_eq!(press(first, CompassOctant::South)[0], bottom);
        assert_eq!(press(first, CompassOctant::North)[0], bottom - SCROLL_STEP);
    }

    #[test]
    fn ships_rank_by_value_gained_and_those_cut_short_on_their_first_run_come_last() {
        // It sent some of what it drilled off in canisters.
        let mut on_first_run = result("AI 3", substances(70), substances(20));
        on_first_run.fate = ShipFate::Unknown { earlier_runs: 0 };
        let mut on_next_run = result("AI 4", substances(70), substances(90));
        on_next_run.fate = ShipFate::Unknown { earlier_runs: 1 };
        let ships = [
            on_first_run,
            on_next_run,
            result("AI 1", substances(50), Gear::default()),
            result("AI 2", substances(90), substances(100)),
            result("P1", Gear::default(), substances(30)),
            result("P2", Gear::default(), Gear::default()),
        ];
        let ranked: Vec<(&str, Option<i64>)> = ranked(&ships)
            .into_iter()
            .map(|(ship, value)| (ship.name.as_str(), value))
            .collect();
        assert_eq!(
            ranked,
            [
                ("P1", Some(30)),
                ("AI 4", Some(20)),
                ("AI 2", Some(10)),
                ("P2", Some(0)),
                ("AI 1", Some(-50)),
                ("AI 3", None),
            ]
        );
    }

    #[test]
    fn the_bars_share_a_scale_that_has_zero_on_it() {
        let scale = ValueScale::over([-50, 0, 150].into_iter());
        assert_eq!(
            [-50, 0, 150].map(|value| scale.share(value)),
            [0.0, 0.25, 1.0]
        );
        let gains = ValueScale::over([10, 20].into_iter());
        assert_eq!(gains.share(0), 0.0);
        let losses = ValueScale::over([-10, -20].into_iter());
        assert_eq!(losses.share(0), 1.0);
        assert_eq!(ValueScale::over([0].into_iter()).share(0), 0.0);
    }
}
