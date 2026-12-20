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
//! Each column also fits the player's ship along its spine ([`configurator`]); the fitting
//! goes into the loadout.
//!
//! Quickstart runs (`debug`) skip the base station, fly the free loadout and leave the
//! profiles alone.

mod configurator;

use std::path::PathBuf;

use bevy::{input_focus::InputFocus, prelude::*, ui::InteractionDisabled, ui_widgets::Activate};
use kyper_net::protocol::{
    LobbyChannel, OwnProfile, ProfileRequest, Readiness, ServerMatch, ServerRoster, SetReadiness,
};
use kyper_profile::{Profile, Stash, price, profile_path};
use kyper_sim::prelude::*;
use lightyear::prelude::client::Client;
use lightyear::prelude::{LocalId, MessageReceiver, MessageSender};

use crate::button_labels::ButtonLabels;
use crate::lobby::{own_seat, server_match_status};
use crate::roster::{InputDevice, MAX_LOCAL_PLAYERS, Roster, RosterSlot};
use crate::ui::{self, DIM, DefaultFocus, GAP, INK, PAPER, Step, TAN, TEXT, TITLE, UiFont};
use crate::{GameState, net};
use configurator::{SpineDrafts, spawn_configurator, spawn_preview};

pub fn plugin(app: &mut App) {
    app.add_plugins(configurator::plugin)
        .init_resource::<LocalProfiles>()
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
                show_profiles,
                show_buy_icons,
                show_buy_hints,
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
    /// What one more of this part is, to buy: none for the fitted weapon, which steps
    /// through what the stash holds.
    fn thing(self) -> Option<Thing> {
        match self {
            LoadoutPart::Weapon => None,
            LoadoutPart::Item(kind) => Some(Thing::Item(kind)),
            LoadoutPart::SpareWeapon(kind) => Some(Thing::Weapon(kind)),
        }
    }
}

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

/// Shows how much of local player `player`'s hold their loadout takes.
#[derive(Component, Debug, Clone, Copy)]
struct HoldText(usize);

/// Shows what local player `player`'s stash holds and their credits.
/// Once joined, `player` is 0, this game's player.
#[derive(Component)]
struct StashText(usize);

/// Asks the server to mark this game's player ready or not, once joined: Launch's place.
#[derive(Component)]
struct ReadyButton;

/// Starts a local game's match.
#[derive(Component)]
struct LaunchButton;

/// Where the server's match is, once joined.
#[derive(Component)]
struct ServerStatus;

/// A loadout row's buy icon, dimmed while the credits aren't enough.
#[derive(Component)]
struct BuyIcon;

/// Names the button that buys on the focused row, for the column's device.
#[derive(Component)]
struct BuyHint(Option<InputDevice>);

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
    let previews: Vec<Handle<Image>> = (0..players.len())
        .map(|player| spawn_preview(&mut commands, &mut images, player))
        .collect();
    let width = 32.0 + players.len() as f32 * (COLUMN_WIDTH + GAP * 2.0);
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
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::End,
                        ..default()
                    })
                    .with_children(|header| {
                        header.spawn(font.text("BASE STATION", TITLE, PAPER));
                        header.spawn(font.label("Stash / loadout / ship"));
                    });
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        column_gap: px(GAP * 2.0),
                        ..default()
                    })
                    .with_children(|body| {
                        for (player, (slot, device)) in players.iter().enumerate() {
                            if player > 0 {
                                body.spawn((
                                    Node {
                                        width: px(1),
                                        ..default()
                                    },
                                    BackgroundColor(ui::RULE),
                                ));
                            }
                            let preview = previews[player].clone();
                            spawn_player_column(body, font, player, *slot, *device, preview);
                        }
                    });
                panel.spawn(ui::rule());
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
                            font.text(
                                "WHAT YOU TAKE IN IS LOST IF YOUR SHIP IS.\nTHE CANNON AND THE FREE FITTING COST NOTHING.",
                                TEXT,
                                DIM,
                            ),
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

/// A player's column: stash and loadout (where it buys) on the left, the ship on the right.
const COLUMN_WIDTH: f32 = 600.0;
const GEAR_COLUMN_WIDTH: f32 = 253.0;

fn spawn_player_column(
    body: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    roster_slot: usize,
    device: Option<InputDevice>,
    preview: Handle<Image>,
) {
    // The gear at its width, the ship in the rest.
    let sub_column = |width: f32| Node {
        flex_direction: FlexDirection::Column,
        flex_basis: px(width),
        flex_grow: if width == 0.0 { 1.0 } else { 0.0 },
        row_gap: px(GAP),
        ..default()
    };
    body.spawn(Node {
        width: px(COLUMN_WIDTH),
        column_gap: px(GAP * 2.0),
        ..default()
    })
    .with_children(|columns| {
        columns
            .spawn(sub_column(GEAR_COLUMN_WIDTH))
            .with_children(|column| spawn_gear_column(column, font, player, roster_slot, device));
        columns
            .spawn(sub_column(0.0))
            .with_children(|column| spawn_configurator(column, font, player, preview));
    });
}

fn spawn_gear_column(
    column: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    roster_slot: usize,
    device: Option<InputDevice>,
) {
    {
        column
            .spawn(Node {
                column_gap: px(GAP),
                ..default()
            })
            .with_children(|line| {
                line.spawn(font.text(player_name(roster_slot), TEXT, TAN));
                let device = device.map_or("JOINED", ui::device_name);
                line.spawn(font.text(device, TEXT, TAN));
            });
        column.spawn(font.label("Stash"));
        column.spawn((StashText(player), font.text("", TEXT, PAPER)));
        column.spawn(font.label("Loadout"));
        let parts = [LoadoutPart::Weapon]
            .into_iter()
            .chain(ItemKind::ALL.map(LoadoutPart::Item))
            .chain(WeaponKind::ALL.map(LoadoutPart::SpareWeapon));
        for part in parts {
            let caption = match part {
                LoadoutPart::Weapon => "WEAPON",
                LoadoutPart::Item(ItemKind::ShieldCharge) => "SHIELD",
                LoadoutPart::Item(ItemKind::RepairKit) => "REPAIR",
                LoadoutPart::Item(ItemKind::BasicProbe) => "PROBE",
                LoadoutPart::Item(ItemKind::DroneProbe) => "DRONE",
                LoadoutPart::Item(ItemKind::Rocket) => "ROCKET",
                LoadoutPart::Item(ItemKind::Mine) => "MINE",
                LoadoutPart::Item(ItemKind::Flare) => "FLARE",
                LoadoutPart::Item(ItemKind::Smoke) => "SMOKE",
                LoadoutPart::Item(ItemKind::Decoy) => "DECOY",
                LoadoutPart::SpareWeapon(WeaponKind::MiningLaser) => "+LASER",
                LoadoutPart::SpareWeapon(WeaponKind::Cannon) => "+CANNON",
                LoadoutPart::SpareWeapon(WeaponKind::ChargeCannon) => "+CHARGE",
                LoadoutPart::SpareWeapon(WeaponKind::GrenadeLauncher) => "+LAUNCHER",
            };
            let value = LoadoutValue { player, part };
            let mut row = ui::spawn_stepper_row(column, font, caption, value, 114.0);
            row.insert(LoadoutRow { player, part })
                .observe(step_loadout)
                .observe(buy);
            let price = part.thing().and_then(price);
            row.with_children(|row| match price {
                Some(price) => {
                    row.spawn((BuyIcon, ui::buy_icon(font, price)))
                        .observe(ui::buy_from_icon);
                }
                None => {
                    row.spawn(Node {
                        width: px(ui::BUY_ICON_WIDTH),
                        ..default()
                    });
                }
            });
        }
        column.spawn((HoldText(player), font.text("", TEXT, DIM)));
        column.spawn((BuyHint(device), font.text("", TEXT, DIM)));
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

/// Buys one of what a loadout row carries into the stash.
fn buy(
    buy: On<ui::Buy>,
    rows: Query<&LoadoutRow>,
    session: Res<net::Session>,
    mut profiles: ResMut<LocalProfiles>,
    mut senders: Query<&mut MessageSender<ProfileRequest>>,
) {
    let Some((row, thing)) = rows
        .get(buy.entity)
        .ok()
        .and_then(|row| Some((row, row.part.thing()?)))
    else {
        return;
    };
    match *session {
        net::Session::Local => {
            profiles.0[row.player].profile.stash.buy(thing);
        }
        net::Session::Join { client } => {
            request(&mut senders, client, ProfileRequest::Buy(thing));
        }
    }
}

/// Buy icons read like their row's text while the credits are enough, dimmed otherwise.
fn show_buy_icons(
    session: Res<net::Session>,
    profiles: Res<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    focus: Res<InputFocus>,
    icons: Query<(&ChildOf, &Children), With<BuyIcon>>,
    rows: Query<&LoadoutRow>,
    mut texts: Query<&mut TextColor>,
) {
    let shown = shown_profiles(*session, &profiles, &server_profiles);
    for (row_entity, children) in &icons {
        let row_entity = row_entity.parent();
        let Ok(row) = rows.get(row_entity) else {
            continue;
        };
        let affordable = shown.get(row.player).is_some_and(|profile| {
            let cost = row.part.thing().and_then(price);
            cost.is_some_and(|cost| cost <= profile.stash.credits())
        });
        let color = match (affordable, focus.get() == Some(row_entity)) {
            (false, _) => DIM,
            (true, true) => INK,
            (true, false) => PAPER,
        };
        for child in children {
            if let Ok(mut text) = texts.get_mut(*child) {
                text.set_if_neq(TextColor(color));
            }
        }
    }
}

/// Names the buy button on the player's device: the key for the keyboard, the face button
/// on their gamepad's layout.
fn show_buy_hints(labels: ButtonLabels, mut hints: Query<(&BuyHint, &mut Text)>) {
    for (BuyHint(device), mut text) in &mut hints {
        let button = device.map_or(ui::BUY_KEY, |device| {
            labels.label(device, ui::BUY_KEY, ui::BUY_BUTTON)
        });
        let hint = format!("{button}: BUY ONE OF THE FOCUSED ROW");
        if text.0 != hint {
            text.0 = hint;
        }
    }
}

fn show_profiles(
    session: Res<net::Session>,
    profiles: Res<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut stash_texts: Query<(&StashText, &mut Text), (Without<LoadoutValue>, Without<HoldText>)>,
    mut values: Query<(&LoadoutValue, &mut Text), (Without<StashText>, Without<HoldText>)>,
    mut hold_texts: Query<(&HoldText, &mut Text), (Without<StashText>, Without<LoadoutValue>)>,
) {
    let shown = shown_profiles(*session, &profiles, &server_profiles);
    for (stash_text, mut text) in &mut stash_texts {
        let listing = match shown.get(stash_text.0) {
            Some(profile) => stash_listing(&profile.stash),
            None => "LOADING...".to_string(),
        };
        if text.0 != listing {
            text.0 = listing;
        }
    }
    for (value, mut text) in &mut values {
        let Some(profile) = shown.get(value.player) else {
            continue;
        };
        let loadout = &profile.loadout;
        let value = match value.part {
            LoadoutPart::Weapon => ui::weapon_name(loadout.weapon).to_string(),
            LoadoutPart::Item(kind) => loadout.carried.count(kind).to_string(),
            LoadoutPart::SpareWeapon(kind) => loadout.carried.weapon_count(kind).to_string(),
        };
        if text.0 != value {
            text.0 = value;
        }
    }
    for (HoldText(player), mut text) in &mut hold_texts {
        let Some(profile) = shown.get(*player) else {
            continue;
        };
        let loadout = &profile.loadout;
        let capacity = ShipStats::new(&loadout.fitting.fitting(), &modules).hold_capacity_grams;
        let taken = hold_config.gear_grams(&loadout.carried);
        let room = capacity.saturating_sub(taken) / hold_config.crystal_grams.max(1);
        let listing = format!(
            "HOLD {:.2} / {:.2} KG, ROOM FOR {room} CRYSTALS",
            taken as f32 / 1000.0,
            capacity as f32 / 1000.0
        );
        if text.0 != listing {
            text.0 = listing;
        }
    }
}

/// Credits, then each item and weapon the stash holds, with its count.
fn stash_listing(stash: &Stash) -> String {
    let items = ItemKind::ALL
        .into_iter()
        .map(|kind| (ui::item_name(kind), stash.item_count(kind)));
    let weapons = WeaponKind::ALL
        .into_iter()
        .filter(|&kind| kind != Loadout::FREE_WEAPON)
        .map(|kind| (ui::weapon_name(kind), stash.weapon_count(kind)));
    let modules = Module::ALL
        .into_iter()
        .map(|module| (ui::module_name(module), stash.module_count(module)));
    let mut lines = vec![format!("{:<18}{:>5}", "CREDITS", stash.credits())];
    lines.extend(
        items
            .chain(weapons)
            .chain(modules)
            .filter(|(_, count)| *count > 0)
            .map(|(name, count)| format!("{name:<18}{count:>5}")),
    );
    lines.join("\n")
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
    server_matches: Query<&ServerMatch>,
    mut status: Query<&mut Text, With<ServerStatus>>,
) {
    let (Ok(server_match), Ok(mut status)) = (server_matches.single(), status.single_mut()) else {
        return;
    };
    let shown = server_match_status(server_match);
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
