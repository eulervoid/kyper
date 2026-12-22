//! The base station, between the lobby and the match (`docs/PLAN.md` §11.8): each local
//! player sees their stash, puts a loadout together from it and spends credits.
//!
//! Each local player has their own profile (`kyper_profile`), by their place among the
//! local players. Launching takes each loadout out of its stash into the match
//! (`MatchSettings::loadouts`); the match's end banks each ship's haul, or gives the
//! loadouts back if it was left without results ([`settle_profiles`]).
//!
//! A game that joined a server shows its player's profile on the server instead
//! ([`ServerProfile`]): the server owns it, so every change is a request the server checks
//! (`ProfileRequest`), and the screen shows the profile the server sends back. Launch becomes
//! Ready: the server takes the loadout into the match once everyone is ready, and settles it.
//!
//! The screen has two tabs, the same for every column:
//! - **Loadout:** the gear the ship takes in, from the stash, and the ship's fitting along
//!   its spine ([`configurator`]), which goes into the loadout.
//! - **Trader:** buying for credits and selling for half that (`kyper_profile::sell_price`),
//!   every item, weapon and module.
//!
//! Every row shows its thing's icon; the details panel below describes the focused one
//! ([`catalog`]).
//!
//! Quickstart runs (`debug`) skip the base station, fly the free loadout and leave the
//! profiles alone.

mod catalog;
mod configurator;

use std::path::PathBuf;

use bevy::{
    input_focus::{FocusCause, InputFocus},
    prelude::*,
    ui::InteractionDisabled,
    ui_widgets::{Activate, Button},
};
use kyper_net::protocol::{
    LobbyChannel, OwnProfile, ProfileRequest, Readiness, ServerMatch, ServerRoster, SetReadiness,
};
use kyper_profile::{Profile, Stash, price, profile_path, sell_price};
use kyper_sim::prelude::*;
use lightyear::prelude::client::Client;
use lightyear::prelude::{LocalId, MessageReceiver, MessageSender};

use crate::button_labels::ButtonLabels;
use crate::icons::{Icon, IconNode, accent_color};
use crate::lobby::{own_seat, server_match_status};
use crate::roster::{InputDevice, MAX_LOCAL_PLAYERS, Roster, RosterSlot};
use crate::ui::{self, DIM, DefaultFocus, GAP, INK, PAPER, RULE, Step, TAN, TEXT, TITLE, UiFont};
use crate::{GameState, net};
use configurator::{SpineDrafts, spawn_configurator, spawn_preview};

pub fn plugin(app: &mut App) {
    app.add_plugins(configurator::plugin)
        .init_resource::<LocalProfiles>()
        .init_resource::<Tab>()
        .init_resource::<DetailsView>()
        .add_observer(switch_tab)
        .add_observer(toggle_details)
        .add_systems(
            OnEnter(GameState::BaseStation),
            (fit_loadouts.run_if(not(net::joined)), spawn_base_station).chain(),
        )
        .add_systems(
            OnExit(GameState::BaseStation),
            save_profiles.run_if(not(net::joined)),
        )
        .add_systems(Update, receive_own_profile)
        .add_systems(
            Update,
            (
                show_tab.before(ui::focus_default_item),
                show_tab_buttons,
                show_controls_hint,
                (show_profiles, show_details).after(show_tab),
                tint_row_icons,
                show_ready_button,
                show_launch_button,
                show_server_status,
            )
                .after(receive_own_profile)
                .run_if(in_state(GameState::BaseStation)),
        )
        .add_systems(
            OnExit(MatchState::Running),
            settle_profiles.run_if(resource_exists::<TakenLoadouts>),
        );
}

/// The profiles of the local players, by their place among the local players.
#[derive(Resource)]
struct LocalProfiles(Vec<LocalProfile>);

struct LocalProfile {
    /// Where it is saved; `None` if there is nowhere, or its file didn't load (so it isn't
    /// overwritten).
    path: Option<PathBuf>,
    profile: Profile,
}

impl Default for LocalProfiles {
    fn default() -> Self {
        Self(
            (0..MAX_LOCAL_PLAYERS)
                .map(|index| {
                    let Some(path) = profile_path(index) else {
                        warn!("no place for profile {}: it won't be kept", index + 1);
                        return LocalProfile {
                            path: None,
                            profile: Profile::default(),
                        };
                    };
                    match Profile::load(&path) {
                        Ok(profile) => LocalProfile {
                            path: Some(path),
                            profile,
                        },
                        Err(error) => {
                            warn!("{}: {error}; playing without it", path.display());
                            LocalProfile {
                                path: None,
                                profile: Profile::default(),
                            }
                        }
                    }
                })
                .collect(),
        )
    }
}

impl LocalProfiles {
    /// The profiles of the local players in `roster`.
    fn in_play(&self, roster: &Roster) -> Vec<&Profile> {
        let players = roster.local_devices().count();
        self.0
            .iter()
            .take(players)
            .map(|local| &local.profile)
            .collect()
    }
}

impl LocalProfile {
    fn save(&self) {
        if let Some(path) = &self.path
            && let Err(error) = self.profile.save(path)
        {
            warn!("{}: {error}", path.display());
        }
    }
}

/// The profile of the player of a game that joined a server, on its client entity, as the
/// server last sent it.
#[derive(Component, Debug, Clone)]
pub(crate) struct ServerProfile(pub(crate) Profile);

fn receive_own_profile(
    mut clients: Query<(Entity, &mut MessageReceiver<OwnProfile>), With<Client>>,
    mut commands: Commands,
) {
    for (client, mut receiver) in &mut clients {
        if let Some(OwnProfile(profile)) = receiver.receive().last() {
            commands.entity(client).insert(ServerProfile(profile));
        }
    }
}

/// The profiles the base station shows, by column: the local players', or the profile on the
/// server of a game that joined one (none until it arrives).
fn shown_profiles<'a>(
    session: net::Session,
    local: &'a LocalProfiles,
    server_profiles: &'a Query<&ServerProfile>,
) -> Vec<&'a Profile> {
    match session {
        net::Session::Local => local.0.iter().map(|local| &local.profile).collect(),
        net::Session::Join { client } => server_profiles
            .get(client)
            .map(|server_profile| &server_profile.0)
            .into_iter()
            .collect(),
    }
}

/// Sends a request to change the profile on the server, once joined.
fn request(
    senders: &mut Query<&mut MessageSender<ProfileRequest>>,
    client: Entity,
    request: ProfileRequest,
) {
    if let Ok(mut sender) = senders.get_mut(client) {
        sender.send::<LobbyChannel>(request);
    }
}

/// The loadouts local players took out of their stashes into the running match.
#[derive(Resource)]
struct TakenLoadouts(Vec<TakenLoadout>);

struct TakenLoadout {
    /// Index into [`LocalProfiles`].
    profile: usize,
    /// The ship's name.
    ship: String,
    loadout: Loadout,
}

/// The match is over: each local player banks their ship's haul. Left without results,
/// they get their loadouts back.
fn settle_profiles(
    mut commands: Commands,
    taken: Res<TakenLoadouts>,
    results: Option<Res<MatchResults>>,
    mut profiles: ResMut<LocalProfiles>,
) {
    for taken in &taken.0 {
        let local = &mut profiles.0[taken.profile];
        match &results {
            Some(results) => {
                if let Some(ship) = results.ships.iter().find(|ship| ship.name == taken.ship) {
                    local.profile.stash.bank(&ship.haul);
                }
            }
            None => local.profile.stash.put(&taken.loadout.gear()),
        }
        local.save();
    }
    commands.remove_resource::<TakenLoadouts>();
}

/// Trims each picked loadout to what the stash still holds (the last match may have lost
/// it) and its hold takes.
fn fit_loadouts(
    mut profiles: ResMut<LocalProfiles>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
) {
    for local in &mut profiles.0 {
        let profile = &mut local.profile;
        profile.loadout = profile.stash.fit(&profile.loadout, &hold_config, &modules);
    }
}

fn save_profiles(profiles: Res<LocalProfiles>) {
    for local in &profiles.0 {
        local.save();
    }
}

/// The base station's tabs.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    /// The ship, and what it takes in.
    #[default]
    Loadout,
    /// Buying and selling for the stash.
    Trader,
}

impl Tab {
    const ALL: [Tab; 2] = [Tab::Loadout, Tab::Trader];

    fn caption(self) -> &'static str {
        match self {
            Tab::Loadout => "LOADOUT",
            Tab::Trader => "TRADER",
        }
    }
}

/// Whether the details of the focused row show below the tabs.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
enum DetailsView {
    #[default]
    Shown,
    Hidden,
}

/// A part of a loadout, shown as a stepper row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadoutPart {
    /// The fitted weapon.
    Weapon,
    /// Items in the hold.
    Item(ItemKind),
    /// Spare weapons in the hold.
    SpareWeapon(WeaponKind),
}

impl LoadoutPart {
    /// The thing the part's row shows, in `loadout`.
    fn thing(self, loadout: &Loadout) -> Thing {
        match self {
            LoadoutPart::Weapon => Thing::Weapon(loadout.weapon),
            LoadoutPart::Item(kind) => Thing::Item(kind),
            LoadoutPart::SpareWeapon(kind) => Thing::Weapon(kind),
        }
    }
}

/// A column's tab content, for local player `player`: respawned when the tab changes.
#[derive(Component, Debug, Clone)]
struct TabBody {
    player: usize,
    /// The roster slot, which names the ship.
    roster_slot: usize,
    device: Option<InputDevice>,
    /// The ship preview's image, for the loadout tab.
    preview: Handle<Image>,
}

/// Switches to its tab when clicked.
#[derive(Component, Debug, Clone, Copy)]
struct TabButton(Tab);

/// Names the buttons that switch tabs and show details, for the first local player's
/// device.
#[derive(Component)]
struct ControlsHint(Option<InputDevice>);

/// A stepper row for local player `player`'s loadout part.
#[derive(Component, Debug, Clone, Copy)]
struct LoadoutRow {
    player: usize,
    part: LoadoutPart,
}

/// Shows a loadout part's value.
#[derive(Component, Debug, Clone, Copy)]
struct LoadoutValue {
    player: usize,
    part: LoadoutPart,
}

/// The icon of local player `player`'s fitted weapon.
#[derive(Component, Debug, Clone, Copy)]
struct FittedWeaponIcon(usize);

/// A trader row: right buys one `thing` for local player `player`'s stash, left sells one.
#[derive(Component, Debug, Clone, Copy)]
struct TraderRow {
    player: usize,
    thing: Thing,
}

/// Shows how many of `thing` local player `player`'s stash holds.
#[derive(Component, Debug, Clone, Copy)]
struct StashCount {
    player: usize,
    thing: Thing,
}

/// Shows local player `player`'s credits.
#[derive(Component, Debug, Clone, Copy)]
struct CreditsText(usize);

/// Shows how much of local player `player`'s hold their loadout takes.
#[derive(Component, Debug, Clone, Copy)]
struct HoldText(usize);

/// The details of the focused row, below the tabs.
#[derive(Component)]
struct DetailsPanel;

#[derive(Component)]
struct DetailsIcon;

/// A line of the details panel.
#[derive(Component, Debug, Clone, Copy)]
enum DetailsText {
    Name,
    Description,
    Usage,
    /// Price and weight.
    Facts,
}

/// Asks the server to mark this game's player ready or not, once joined: Launch's place.
#[derive(Component)]
struct ReadyButton;

/// Starts a local game's match.
#[derive(Component)]
struct LaunchButton;

/// Where the server's match is, once joined.
#[derive(Component)]
struct ServerStatus;

/// A player's column: the gear and the ship on the loadout tab, two lists on the trader's.
const COLUMN_WIDTH: f32 = 600.0;
const GEAR_COLUMN_WIDTH: f32 = 285.0;
/// Icons a little larger than the HUD's in the lists, to sit with the rows' text, and four
/// times the HUD's in the details.
const ICON_SIZE: f32 = 16.0;
const DETAILS_ICON_SIZE: f32 = 56.0;
/// A number cell of a list row: a count or a price.
const CELL_WIDTH: f32 = 36.0;
const ARROW_WIDTH: f32 = 11.0;

fn spawn_base_station(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    font: Res<UiFont>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
) {
    let font = &*font;
    let local_players = roster
        .slots()
        .iter()
        .enumerate()
        .filter_map(|(index, slot)| match *slot {
            RosterSlot::Local { device } => Some((index, Some(device))),
            RosterSlot::Ai => None,
        });
    // Each column's roster slot (which names the ship) and device.
    let players: Vec<(usize, Option<InputDevice>)> = match *session {
        net::Session::Local => local_players.collect(),
        net::Session::Join { .. } => own_seat(*session, &server_rosters, &local_ids)
            .map(|(seat, _)| (seat, roster.local_devices().next()))
            .into_iter()
            .collect(),
    };
    let joined = net::joined(session);
    let width = 32.0 + players.len() as f32 * (COLUMN_WIDTH + GAP * 2.0);
    let first_device = roster.local_devices().next();
    let bodies: Vec<TabBody> = players
        .iter()
        .enumerate()
        .map(|(player, &(roster_slot, device))| TabBody {
            player,
            roster_slot,
            device,
            preview: spawn_preview(&mut commands, &mut images, player),
        })
        .collect();
    commands
        .spawn((
            Name::new("Base station"),
            DespawnOnExit(GameState::BaseStation),
            ui::screen(),
        ))
        .with_children(|screen| {
            screen.spawn(ui::panel(font, width)).with_children(|panel| {
                panel
                    .spawn(Node {
                        column_gap: px(GAP),
                        align_items: AlignItems::End,
                        ..default()
                    })
                    .with_children(|header| {
                        header.spawn((
                            font.text("BASE STATION", TITLE, PAPER),
                            Node {
                                margin: UiRect::right(px(GAP)),
                                ..default()
                            },
                        ));
                        for tab in Tab::ALL {
                            header
                                .spawn(tab_button(font, tab))
                                .observe(switch_to_clicked_tab);
                        }
                        header.spawn((
                            ControlsHint(first_device),
                            font.text("", TEXT, DIM),
                            Node {
                                margin: UiRect::left(auto()),
                                ..default()
                            },
                        ));
                    });
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        column_gap: px(GAP * 2.0),
                        ..default()
                    })
                    .with_children(|columns| {
                        for body in bodies {
                            if body.player > 0 {
                                columns.spawn((
                                    Node {
                                        width: px(1),
                                        ..default()
                                    },
                                    BackgroundColor(ui::RULE),
                                ));
                            }
                            columns.spawn((
                                body,
                                Node {
                                    width: px(COLUMN_WIDTH),
                                    flex_direction: FlexDirection::Column,
                                    row_gap: px(GAP),
                                    ..default()
                                },
                            ));
                        }
                    });
                panel.spawn(ui::rule());
                spawn_details_panel(panel, font);
                if joined {
                    panel.spawn((ServerStatus, font.text("", TEXT, DIM)));
                }
                panel
                    .spawn(Node {
                        column_gap: px(GAP),
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|footer| {
                        footer.spawn((
                            font.text("WHAT YOU TAKE IN IS LOST IF YOUR SHIP IS.", TEXT, DIM),
                            Node {
                                flex_grow: 1.0,
                                ..default()
                            },
                        ));
                        footer
                            .spawn(ui::menu_button(font, "Back"))
                            .observe(back_to_lobby);
                        if joined {
                            footer
                                .spawn((ReadyButton, DefaultFocus, ui::menu_button(font, "Ready")))
                                .observe(toggle_ready);
                        } else {
                            footer
                                .spawn((
                                    LaunchButton,
                                    DefaultFocus,
                                    ui::menu_button(font, "Launch"),
                                ))
                                .observe(launch);
                        }
                    });
            });
        });
}

fn tab_button(font: &UiFont, tab: Tab) -> impl Bundle {
    (
        TabButton(tab),
        Button,
        Node {
            padding: UiRect::axes(px(GAP), px(3)),
            border: UiRect::all(px(1)),
            ..default()
        },
        BorderColor::all(RULE),
        BackgroundColor(Color::NONE),
        children![font.text(tab.caption(), TEXT, DIM)],
    )
}

fn spawn_details_panel(panel: &mut ChildSpawnerCommands, font: &UiFont) {
    panel
        .spawn((
            DetailsPanel,
            Node {
                column_gap: px(GAP * 1.5),
                min_height: px(DETAILS_ICON_SIZE),
                ..default()
            },
        ))
        .with_children(|details| {
            details.spawn((
                DetailsIcon,
                IconNode(Icon::NoItem),
                Node {
                    width: px(DETAILS_ICON_SIZE),
                    height: px(DETAILS_ICON_SIZE),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
            details
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    row_gap: px(3),
                    ..default()
                })
                .with_children(|lines| {
                    for (line, color) in [
                        (DetailsText::Name, TAN),
                        (DetailsText::Description, PAPER),
                        (DetailsText::Usage, DIM),
                        (DetailsText::Facts, DIM),
                    ] {
                        lines.spawn((line, font.text("", TEXT, color)));
                    }
                });
        });
}

/// Respawns each column's content when the tab changes (and when the columns are new). The
/// focus, if it was in a column or nowhere (the screen opening), moves to the first row.
fn show_tab(
    mut commands: Commands,
    tab: Res<Tab>,
    font: Res<UiFont>,
    bodies: Query<(Entity, Ref<TabBody>)>,
    parents: Query<&ChildOf>,
    items: Query<(), With<ui::MenuItem>>,
    mut focus: ResMut<InputFocus>,
) {
    if !tab.is_changed() && !bodies.iter().any(|(_, body)| body.is_added()) {
        return;
    }
    let focus_in_columns = focus.get().is_none_or(|focused| {
        !items.contains(focused)
            || parents
                .iter_ancestors(focused)
                .any(|ancestor| bodies.contains(ancestor))
    });
    let mut first_rows = Vec::new();
    for (entity, body) in &bodies {
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|column| {
            spawn_player_line(column, &font, &body);
            let first_row = match *tab {
                Tab::Loadout => spawn_loadout_tab(column, &font, &body),
                Tab::Trader => spawn_trader_tab(column, &font, body.player),
            };
            first_rows.push((body.player, first_row));
        });
    }
    if focus_in_columns && let Some((_, row)) = first_rows.iter().min_by_key(|(player, _)| *player)
    {
        focus.set(*row, FocusCause::Navigated);
    }
}

/// Who the column is, and their credits.
fn spawn_player_line(column: &mut ChildSpawnerCommands, font: &UiFont, body: &TabBody) {
    column
        .spawn(Node {
            column_gap: px(GAP),
            ..default()
        })
        .with_children(|line| {
            line.spawn(font.text(player_name(body.roster_slot), TEXT, TAN));
            line.spawn(font.text(body.device.map_or("JOINED", ui::device_name), TEXT, TAN));
            line.spawn((
                font.text("CREDITS", TEXT, DIM),
                Node {
                    margin: UiRect::left(auto()),
                    ..default()
                },
            ));
            line.spawn((CreditsText(body.player), font.text("", TEXT, PAPER)));
        });
}

/// The gear the ship takes in beside the ship's fitting. Returns the first row.
fn spawn_loadout_tab(column: &mut ChildSpawnerCommands, font: &UiFont, body: &TabBody) -> Entity {
    let player = body.player;
    let mut first_row = Entity::PLACEHOLDER;
    column
        .spawn(Node {
            column_gap: px(GAP * 2.0),
            ..default()
        })
        .with_children(|sides| {
            sides
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_basis: px(GEAR_COLUMN_WIDTH),
                    flex_shrink: 0.0,
                    row_gap: px(GAP),
                    ..default()
                })
                .with_children(|gear| {
                    gear.spawn(font.label("Weapon"));
                    first_row = spawn_weapon_row(gear, font, player);
                    spawn_list_header(gear, font, "Hold", &["", "TAKE", "", "STASH"]);
                    gear.spawn(list()).with_children(|list| {
                        let parts = ItemKind::ALL
                            .map(LoadoutPart::Item)
                            .into_iter()
                            .chain(WeaponKind::ALL.map(LoadoutPart::SpareWeapon));
                        for part in parts {
                            spawn_hold_row(list, font, player, part);
                        }
                    });
                    gear.spawn((HoldText(player), font.text("", TEXT, DIM)));
                });
            sides
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    row_gap: px(GAP),
                    ..default()
                })
                .with_children(|ship| spawn_configurator(ship, font, player, body.preview.clone()));
        });
    first_row
}

/// Gear and modules, each with what selling one pays, how many the stash holds and what
/// buying one costs. Returns the first row.
fn spawn_trader_tab(column: &mut ChildSpawnerCommands, font: &UiFont, player: usize) -> Entity {
    let gear: Vec<Thing> = catalog::all_things()
        .filter(|thing| matches!(thing, Thing::Item(_) | Thing::Weapon(_)))
        .filter(|&thing| price(thing).is_some())
        .collect();
    let modules: Vec<Thing> = Module::ALL.map(Thing::Module).into();
    let mut rows = Vec::new();
    column
        .spawn(Node {
            column_gap: px(GAP * 2.0),
            ..default()
        })
        .with_children(|sides| {
            for (caption, things) in [("Gear", gear), ("Modules", modules)] {
                sides
                    .spawn(Node {
                        flex_direction: FlexDirection::Column,
                        flex_basis: px(0),
                        flex_grow: 1.0,
                        row_gap: px(GAP),
                        ..default()
                    })
                    .with_children(|side| {
                        let cells = ["SELL", "", "STASH", "", "BUY"];
                        spawn_list_header(side, font, caption, &cells);
                        side.spawn(list()).with_children(|list| {
                            for thing in things {
                                rows.push(spawn_trader_row(list, font, player, thing));
                            }
                        });
                    });
            }
        });
    rows[0]
}

/// A column of list rows, without gaps.
fn list() -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        ..default()
    }
}

/// A list's caption, then the captions of its rows' cells (an empty one over an arrow).
fn spawn_list_header(
    parent: &mut ChildSpawnerCommands,
    font: &UiFont,
    caption: &str,
    cells: &[&str],
) {
    parent
        .spawn(Node {
            padding: UiRect::horizontal(px(GAP / 2.0)),
            column_gap: px(GAP / 2.0),
            ..default()
        })
        .with_children(|header| {
            header.spawn((
                font.label(caption),
                Node {
                    flex_grow: 1.0,
                    ..default()
                },
            ));
            for cell in cells {
                let width = if cell.is_empty() {
                    ARROW_WIDTH
                } else {
                    CELL_WIDTH
                };
                header.spawn((
                    font.text(*cell, TEXT, DIM),
                    TextLayout::justify(Justify::Right),
                    Node {
                        width: px(width),
                        ..default()
                    },
                ));
            }
        });
}

/// A list row that left/right step: a [`ui::Stepper`] activated forward.
fn stepper_row() -> impl Bundle {
    (
        ui::MenuItem,
        ui::Stepper::Direct,
        Node {
            padding: UiRect::axes(px(GAP / 2.0), px(1)),
            column_gap: px(GAP / 2.0),
            align_items: AlignItems::Center,
            ..default()
        },
    )
}

/// `thing`'s icon in a row, tinted by [`tint_row_icons`].
fn icon(thing: Thing) -> impl Bundle {
    (
        IconNode(Icon::Thing(thing)),
        Node {
            width: px(ICON_SIZE),
            height: px(ICON_SIZE),
            flex_shrink: 0.0,
            ..default()
        },
    )
}

/// Tints each row's icon in its thing's accent colour, or in the text's ink on the
/// focused row, whose fill would wash the accent out.
fn tint_row_icons(
    focus: Res<InputFocus>,
    rows: Query<(Entity, &Children), With<ui::MenuItem>>,
    mut icons: Query<(&IconNode, &mut ImageNode), Without<DetailsIcon>>,
) {
    for (row, children) in &rows {
        let focused = focus.get() == Some(row);
        for child in children {
            let Ok((&IconNode(Icon::Thing(thing)), mut image)) = icons.get_mut(*child) else {
                continue;
            };
            let color = if focused { INK } else { accent_color(thing) };
            if image.color != color {
                image.color = color;
            }
        }
    }
}

fn row_name(font: &UiFont, name: &str) -> impl Bundle {
    (
        font.text(name, TEXT, PAPER),
        TextLayout::no_wrap(),
        Node {
            flex_grow: 1.0,
            ..default()
        },
    )
}

/// A number cell; its text is filled in by `marker`'s system.
fn cell(font: &UiFont, marker: impl Bundle) -> impl Bundle {
    (
        marker,
        font.text("", TEXT, PAPER),
        TextLayout::justify(Justify::Right),
        Node {
            width: px(CELL_WIDTH),
            ..default()
        },
    )
}

fn spawn_arrow(row: &mut ChildSpawnerCommands, font: &UiFont, by: i32) {
    let caption = if by < 0 { "<" } else { ">" };
    row.spawn((
        ui::StepArrow(by),
        Button,
        font.text(caption, TEXT, PAPER),
        TextLayout::justify(Justify::Center),
        Node {
            width: px(ARROW_WIDTH),
            ..default()
        },
    ))
    .observe(ui::step_from_arrow);
}

/// The fitted weapon: its icon, and its name between arrows that step through the weapons
/// the stash holds.
fn spawn_weapon_row(gear: &mut ChildSpawnerCommands, font: &UiFont, player: usize) -> Entity {
    let part = LoadoutPart::Weapon;
    let mut row = gear.spawn((stepper_row(), LoadoutRow { player, part }));
    row.observe(ui::step_on_activate)
        .observe(step_loadout)
        .with_children(|row| {
            row.spawn((
                FittedWeaponIcon(player),
                icon(Thing::Weapon(Loadout::FREE_WEAPON)),
            ));
            spawn_arrow(row, font, -1);
            row.spawn((
                LoadoutValue { player, part },
                font.text("", TEXT, PAPER),
                TextLayout::justify(Justify::Center),
                Node {
                    flex_grow: 1.0,
                    ..default()
                },
            ));
            spawn_arrow(row, font, 1);
        });
    row.id()
}

/// An item or spare weapon the hold takes: how many, and how many the stash holds.
fn spawn_hold_row(
    list: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    part: LoadoutPart,
) {
    let thing = part.thing(&Loadout::default());
    let name = match part {
        LoadoutPart::SpareWeapon(kind) => format!("+{}", ui::weapon_name(kind)),
        LoadoutPart::Weapon | LoadoutPart::Item(_) => ui::thing_name(thing).to_string(),
    };
    list.spawn((stepper_row(), LoadoutRow { player, part }))
        .observe(ui::step_on_activate)
        .observe(step_loadout)
        .with_children(|row| {
            row.spawn(icon(thing));
            row.spawn(row_name(font, &name));
            spawn_arrow(row, font, -1);
            row.spawn(cell(font, LoadoutValue { player, part }));
            spawn_arrow(row, font, 1);
            row.spawn(cell(font, StashCount { player, thing }));
        });
}

/// A thing the trader buys and sells: what selling pays, how many the stash holds, what
/// buying costs.
fn spawn_trader_row(
    list: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    thing: Thing,
) -> Entity {
    let price_cell = |price: Option<u64>| {
        (
            font.text(
                price.map_or(String::new(), |price| price.to_string()),
                TEXT,
                PAPER,
            ),
            TextLayout::justify(Justify::Right),
            Node {
                width: px(CELL_WIDTH),
                ..default()
            },
        )
    };
    let mut row = list.spawn((stepper_row(), TraderRow { player, thing }));
    row.observe(ui::step_on_activate)
        .observe(trade)
        .with_children(|row| {
            row.spawn(icon(thing));
            row.spawn(row_name(font, ui::thing_name(thing)));
            row.spawn(price_cell(sell_price(thing)));
            spawn_arrow(row, font, -1);
            row.spawn(cell(font, StashCount { player, thing }));
            spawn_arrow(row, font, 1);
            row.spawn(price_cell(price(thing)));
        });
    row.id()
}

/// Tabs switch round with the shoulder buttons, on the base station.
fn switch_tab(switch: On<ui::SwitchTab>, state: Res<State<GameState>>, mut tab: ResMut<Tab>) {
    if *state.get() != GameState::BaseStation {
        return;
    }
    let index = Tab::ALL
        .iter()
        .position(|&shown| shown == *tab)
        .unwrap_or(0) as i32;
    *tab = Tab::ALL[(index + switch.by).rem_euclid(Tab::ALL.len() as i32) as usize];
}

fn switch_to_clicked_tab(activate: On<Activate>, buttons: Query<&TabButton>, mut tab: ResMut<Tab>) {
    if let Ok(TabButton(clicked)) = buttons.get(activate.entity) {
        tab.set_if_neq(*clicked);
    }
}

fn toggle_details(
    _: On<ui::ToggleDetails>,
    state: Res<State<GameState>>,
    mut view: ResMut<DetailsView>,
) {
    if *state.get() != GameState::BaseStation {
        return;
    }
    *view = match *view {
        DetailsView::Shown => DetailsView::Hidden,
        DetailsView::Hidden => DetailsView::Shown,
    };
}

/// The open tab reads dark on paper, the others dim.
fn show_tab_buttons(
    tab: Res<Tab>,
    mut buttons: Query<(
        &TabButton,
        &Children,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    mut texts: Query<&mut TextColor>,
) {
    for (TabButton(button_tab), children, mut background, mut border) in &mut buttons {
        let (fill, line, text) = if *button_tab == *tab {
            (PAPER, PAPER, INK)
        } else {
            (Color::NONE, RULE, DIM)
        };
        background.set_if_neq(BackgroundColor(fill));
        border.set_if_neq(BorderColor::all(line));
        for child in children {
            if let Ok(mut color) = texts.get_mut(*child) {
                color.set_if_neq(TextColor(text));
            }
        }
    }
}

/// Names the tab and details buttons on the first local player's device.
fn show_controls_hint(labels: ButtonLabels, mut hints: Query<(&ControlsHint, &mut Text)>) {
    for (ControlsHint(device), mut text) in &mut hints {
        let label = |key, button| match device {
            Some(device) => labels.label(*device, key, button),
            None => key,
        };
        let hint = format!(
            "{}/{}: TABS   {}: DETAILS",
            label(ui::PREVIOUS_TAB_KEY, ui::PREVIOUS_TAB_BUTTON),
            label(ui::NEXT_TAB_KEY, ui::NEXT_TAB_BUTTON),
            label(ui::DETAILS_KEY, ui::DETAILS_BUTTON),
        );
        if text.0 != hint {
            text.0 = hint;
        }
    }
}

fn step_loadout(
    step: On<Step>,
    rows: Query<&LoadoutRow>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    session: Res<net::Session>,
    drafts: Res<SpineDrafts>,
    mut profiles: ResMut<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    mut senders: Query<&mut MessageSender<ProfileRequest>>,
) {
    let Ok(row) = rows.get(step.entity) else {
        return;
    };
    match *session {
        net::Session::Local => {
            let profile = &mut profiles.0[row.player].profile;
            profile.loadout = stepped_loadout(profile, row.part, step.by, &hold_config, &modules);
        }
        net::Session::Join { client } => {
            if let Ok(ServerProfile(profile)) = server_profiles.get(client) {
                let mut loadout =
                    stepped_loadout(profile, row.part, step.by, &hold_config, &modules);
                // The draft's fitting, in case the server hasn't sent it back yet.
                if let Some(fitting) = drafts.loadout_fitting(row.player, &profile.stash) {
                    loadout.fitting = fitting;
                }
                request(&mut senders, client, ProfileRequest::SetLoadout(loadout));
            }
        }
    }
}

/// `profile`'s loadout with `part` stepped `by`, within what its stash holds and its hold
/// takes. Adding what doesn't fit leaves it as it is.
fn stepped_loadout(
    profile: &Profile,
    part: LoadoutPart,
    by: i32,
    hold_config: &HoldConfig,
    modules: &ModuleConfig,
) -> Loadout {
    let Profile { stash, loadout } = profile;
    let mut stepped = loadout.clone();
    let mut step_carried = |thing| {
        if by > 0 {
            stepped.carried.push(thing);
        } else {
            stepped.carried.remove(thing);
        }
    };
    match part {
        LoadoutPart::Weapon => {
            let choices: Vec<WeaponKind> = WeaponKind::ALL
                .into_iter()
                .filter(|&kind| stash.has_weapon(kind))
                .collect();
            let index = choices
                .iter()
                .position(|&kind| kind == loadout.weapon)
                .unwrap_or(0) as i32;
            stepped.weapon = choices[(index + by).rem_euclid(choices.len() as i32) as usize];
        }
        LoadoutPart::Item(kind) => step_carried(Thing::Item(kind)),
        LoadoutPart::SpareWeapon(kind) => step_carried(Thing::Weapon(kind)),
    }
    let fitted = stash.fit(&stepped, hold_config, modules);
    let added = match part {
        LoadoutPart::Weapon => false,
        LoadoutPart::Item(_) | LoadoutPart::SpareWeapon(_) => by > 0,
    };
    // Adding what doesn't fit would trim something else instead.
    if added && fitted != stepped {
        loadout.clone()
    } else {
        fitted
    }
}

/// Right on a trader row buys one, left sells one.
fn trade(
    step: On<Step>,
    rows: Query<&TraderRow>,
    session: Res<net::Session>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<LocalProfiles>,
    mut senders: Query<&mut MessageSender<ProfileRequest>>,
) {
    let Ok(&TraderRow { player, thing }) = rows.get(step.entity) else {
        return;
    };
    let buying = step.by > 0;
    match *session {
        net::Session::Local => {
            let profile = &mut profiles.0[player].profile;
            if buying {
                profile.stash.buy(thing);
            } else {
                profile.sell(thing, &hold_config, &modules);
            }
        }
        net::Session::Join { client } => {
            let request_made = if buying {
                ProfileRequest::Buy(thing)
            } else {
                ProfileRequest::Sell(thing)
            };
            request(&mut senders, client, request_made);
        }
    }
}

fn show_profiles(
    session: Res<net::Session>,
    profiles: Res<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut texts: Query<(
        &mut Text,
        Option<&CreditsText>,
        Option<&LoadoutValue>,
        Option<&StashCount>,
        Option<&HoldText>,
    )>,
    mut weapon_icons: Query<(&FittedWeaponIcon, &mut IconNode)>,
) {
    let shown = shown_profiles(*session, &profiles, &server_profiles);
    for (mut text, credits, value, stash_count, hold) in &mut texts {
        let player = match (credits, value, stash_count, hold) {
            (Some(CreditsText(player)), ..) | (_, _, _, Some(HoldText(player))) => *player,
            (_, Some(value), ..) => value.player,
            (_, _, Some(count), _) => count.player,
            (None, None, None, None) => continue,
        };
        let Some(profile) = shown.get(player) else {
            continue;
        };
        let (stash, loadout) = (&profile.stash, &profile.loadout);
        let shown_text = if credits.is_some() {
            stash.credits().to_string()
        } else if let Some(value) = value {
            match value.part {
                LoadoutPart::Weapon => ui::weapon_name(loadout.weapon).to_string(),
                LoadoutPart::Item(kind) => loadout.carried.count(kind).to_string(),
                LoadoutPart::SpareWeapon(kind) => loadout.carried.weapon_count(kind).to_string(),
            }
        } else if let Some(count) = stash_count {
            stash_count_text(stash, count.thing)
        } else {
            hold_listing(loadout, &hold_config, &modules)
        };
        if text.0 != shown_text {
            text.0 = shown_text;
        }
    }
    for (FittedWeaponIcon(player), mut icon) in &mut weapon_icons {
        if let Some(profile) = shown.get(*player) {
            icon.set_if_neq(IconNode(Icon::Thing(Thing::Weapon(profile.loadout.weapon))));
        }
    }
}

/// How many of `thing` the stash holds; the free weapon is always there.
fn stash_count_text(stash: &Stash, thing: Thing) -> String {
    match thing {
        Thing::Item(kind) => stash.item_count(kind).to_string(),
        Thing::Weapon(Loadout::FREE_WEAPON) => "FREE".to_string(),
        Thing::Weapon(kind) => stash.weapon_count(kind).to_string(),
        Thing::Module(module) => stash.module_count(module).to_string(),
    }
}

/// How much of its hold `loadout` takes.
fn hold_listing(loadout: &Loadout, hold_config: &HoldConfig, modules: &ModuleConfig) -> String {
    let capacity = ShipStats::new(&loadout.fitting.fitting(), modules).hold_capacity_grams;
    let taken = hold_config.gear_grams(&loadout.carried);
    let room = capacity.saturating_sub(taken) / hold_config.crystal_grams.max(1);
    format!(
        "HOLD {:.2} / {:.2} KG, ROOM FOR {room} CRYSTALS",
        taken as f32 / 1000.0,
        capacity as f32 / 1000.0
    )
}

/// The details panel describes the thing on the focused row, while shown.
fn show_details(
    view: Res<DetailsView>,
    focus: Res<InputFocus>,
    session: Res<net::Session>,
    profiles: Res<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    roster: Res<Roster>,
    labels: ButtonLabels,
    hold_config: Res<HoldConfig>,
    loadout_rows: Query<&LoadoutRow>,
    trader_rows: Query<&TraderRow>,
    mut panels: Query<&mut Node, With<DetailsPanel>>,
    mut details_icons: Query<(&mut IconNode, &mut ImageNode), With<DetailsIcon>>,
    mut lines: Query<(&DetailsText, &mut Text)>,
) {
    let display = match *view {
        DetailsView::Shown => Display::Flex,
        DetailsView::Hidden => Display::None,
    };
    for mut panel in &mut panels {
        if panel.display != display {
            panel.display = display;
        }
    }
    if *view == DetailsView::Hidden {
        return;
    }
    let shown = shown_profiles(*session, &profiles, &server_profiles);
    let focused = focus.get();
    let thing = focused.and_then(|focused| {
        if let Ok(row) = loadout_rows.get(focused) {
            let profile = shown.get(row.player)?;
            Some(row.part.thing(&profile.loadout))
        } else {
            trader_rows.get(focused).ok().map(|row| row.thing)
        }
    });
    for (mut icon, mut image) in &mut details_icons {
        let color = match thing {
            Some(thing) => {
                icon.set_if_neq(IconNode(Icon::Thing(thing)));
                accent_color(thing)
            }
            None => Color::NONE,
        };
        if image.color != color {
            image.color = color;
        }
    }
    let device = roster.local_devices().next();
    let label = |key, button| match device {
        Some(device) => labels.label(device, key, button),
        None => key,
    };
    let buttons = catalog::UseButtons {
        item: label("R", GamepadButton::RightTrigger),
        fire: label("LEFT CLICK", GamepadButton::RightTrigger2),
        swap_weapon: label("TAB", GamepadButton::North),
    };
    for (line, mut text) in &mut lines {
        let shown_text = match (thing, line) {
            (None, DetailsText::Name) => String::new(),
            (None, DetailsText::Description) => "MOVE TO A ROW TO SEE WHAT IT IS.".to_string(),
            (None, DetailsText::Usage | DetailsText::Facts) => String::new(),
            (Some(thing), DetailsText::Name) => ui::thing_name(thing).to_string(),
            (Some(thing), DetailsText::Description) => catalog::description(thing).to_string(),
            (Some(thing), DetailsText::Usage) => catalog::usage(thing, &buttons),
            (Some(thing), DetailsText::Facts) => {
                let trade = match (price(thing), sell_price(thing)) {
                    (Some(buy), Some(sell)) => format!("BUYS FOR {buy}, SELLS FOR {sell}"),
                    (None, _) | (_, None) => "FREE".to_string(),
                };
                let kilograms = hold_config.grams(thing) as f32 / 1000.0;
                format!("{trade}   WEIGHS {kilograms:.2} KG")
            }
        };
        if text.0 != shown_text {
            text.0 = shown_text;
        }
    }
}

fn back_to_lobby(_: On<Activate>, mut next_state: ResMut<NextState<GameState>>) {
    next_state.set(GameState::Lobby);
}

/// Asks the server to mark this game's player the other way. The server takes the loadout
/// it keeps for them once the match starts.
fn toggle_ready(
    _: On<Activate>,
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    mut senders: Query<&mut MessageSender<SetReadiness>>,
) {
    let net::Session::Join { client } = *session else {
        return;
    };
    let Some((_, readiness)) = own_seat(*session, &server_rosters, &local_ids) else {
        return;
    };
    if let Ok(mut sender) = senders.get_mut(client) {
        sender.send::<LobbyChannel>(SetReadiness(readiness.toggled()));
    }
}

/// The Ready button reads what pressing it does, and works while the server is in its
/// lobby.
fn show_ready_button(
    mut commands: Commands,
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    server_matches: Query<&ServerMatch>,
    drafts: Res<SpineDrafts>,
    server_profiles: Query<&ServerProfile>,
    ready: Option<Single<(Entity, &Children, Has<InteractionDisabled>), With<ReadyButton>>>,
    mut texts: Query<&mut Text>,
) {
    let Some(ready) = ready else {
        return;
    };
    let (button, children, disabled) = ready.into_inner();
    let readiness = own_seat(*session, &server_rosters, &local_ids).map(|(_, readiness)| readiness);
    let in_lobby = server_matches.iter().any(|server_match| {
        matches!(
            server_match,
            ServerMatch::Idle | ServerMatch::Countdown { .. }
        )
    });
    let caption = match readiness {
        Some(Readiness::Ready) => "NOT READY",
        Some(Readiness::NotReady) | None => "READY",
    };
    for child in children {
        if let Ok(mut text) = texts.get_mut(*child)
            && text.0 != caption
        {
            text.0 = caption.into();
        }
    }
    // Un-readying is always fine; readying needs a ship that flies.
    let profile = match *session {
        net::Session::Join { client } => server_profiles.get(client).ok(),
        net::Session::Local => None,
    };
    let flies = profile.is_some_and(|ServerProfile(profile)| drafts.all_fly(&[profile]));
    let can_ready = flies || readiness == Some(Readiness::Ready);
    enable(
        &mut commands,
        button,
        disabled,
        readiness.is_some() && in_lobby && can_ready,
    );
}

/// Launch needs every local player's ship to fly.
fn show_launch_button(
    mut commands: Commands,
    roster: Res<Roster>,
    profiles: Res<LocalProfiles>,
    drafts: Res<SpineDrafts>,
    launch: Option<Single<(Entity, Has<InteractionDisabled>), With<LaunchButton>>>,
) {
    let Some(launch) = launch else {
        return;
    };
    let (button, disabled) = *launch;
    let enabled = drafts.all_fly(&profiles.in_play(&roster));
    enable(&mut commands, button, disabled, enabled);
}

fn enable(commands: &mut Commands, button: Entity, disabled: bool, enabled: bool) {
    match (enabled, disabled) {
        (true, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
        (false, false) => _ = commands.entity(button).insert(InteractionDisabled),
        (true, false) | (false, true) => {}
    }
}

fn show_server_status(
    session: Res<net::Session>,
    server_matches: Query<&ServerMatch>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    mut status: Query<&mut Text, With<ServerStatus>>,
) {
    let (Ok(server_match), Ok(mut status)) = (server_matches.single(), status.single_mut()) else {
        return;
    };
    let own_seat = own_seat(*session, &server_rosters, &local_ids);
    let shown = server_match_status(server_match, &server_rosters, own_seat);
    if status.0 != shown {
        status.0 = shown;
    }
}

/// Takes the loadout each local player picked out of their stash and into the match
/// settings, under their ship's name. Only a local game launches; a game that joined
/// readies up instead ([`toggle_ready`]).
fn launch(
    _: On<Activate>,
    mut commands: Commands,
    session: Res<net::Session>,
    roster: Res<Roster>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    drafts: Res<SpineDrafts>,
    mut profiles: ResMut<LocalProfiles>,
    mut settings: ResMut<MatchSettings>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if matches!(*session, net::Session::Join { .. }) || !drafts.all_fly(&profiles.in_play(&roster))
    {
        return;
    }
    let local_ships = roster
        .slots()
        .iter()
        .enumerate()
        .filter(|(_, slot)| matches!(slot, RosterSlot::Local { .. }))
        .map(|(index, _)| player_name(index));
    settings.loadouts.clear();
    let mut taken = Vec::new();
    for ((index, local), ship) in profiles.0.iter_mut().enumerate().zip(local_ships) {
        let stash = &mut local.profile.stash;
        let loadout = stash.fit(&local.profile.loadout, &hold_config, &modules);
        stash
            .take(&loadout.gear())
            .expect("a fitted loadout is in the stash");
        local.save();
        settings.loadouts.insert(ship.clone(), loadout.clone());
        taken.push(TakenLoadout {
            profile: index,
            ship,
            loadout,
        });
    }
    commands.insert_resource(TakenLoadouts(taken));
    next_state.set(GameState::Match);
}
