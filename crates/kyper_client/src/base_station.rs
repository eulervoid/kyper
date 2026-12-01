//! The base station, between the lobby and the match (`docs/PLAN.md` §11.8): each local
//! player sees their stash, puts a loadout together from it and spends credits.
//!
//! Each local player has their own profile (`kyper_profile`), by their place among the
//! local players. Launching takes each loadout out of its stash into the match
//! (`MatchSettings::loadouts`); the match's end banks each ship's haul, or gives the
//! loadouts back if it was left without results ([`settle_profiles`]).
//!
//! Players who joined from another machine fly the stock loadout for now; their own
//! profiles stay untouched. So do quickstart runs (`debug`), which skip the base station.

use std::path::PathBuf;

use bevy::{prelude::*, ui_widgets::Activate};
use kyper_profile::{Profile, Stash, price, profile_path};
use kyper_sim::prelude::*;

use crate::roster::{self, InputDevice, MAX_LOCAL_PLAYERS, Roster, RosterSlot};
use crate::ui::{self, DIM, DefaultFocus, GAP, PAPER, Step, TAN, TEXT, TITLE, UiFont};
use crate::{GameState, net};

pub fn plugin(app: &mut App) {
    app.init_resource::<LocalProfiles>()
        .add_systems(
            OnEnter(GameState::BaseStation),
            (fit_loadouts, spawn_base_station).chain(),
        )
        .add_systems(OnExit(GameState::BaseStation), save_profiles)
        .add_systems(
            Update,
            show_profiles.run_if(in_state(GameState::BaseStation)),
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

impl LocalProfile {
    fn save(&self) {
        if let Some(path) = &self.path
            && let Err(error) = self.profile.save(path)
        {
            warn!("{}: {error}", path.display());
        }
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
/// it).
fn fit_loadouts(mut profiles: ResMut<LocalProfiles>, item_config: Res<ItemConfig>) {
    for local in &mut profiles.0 {
        local.profile.loadout = local
            .profile
            .stash
            .fit(&local.profile.loadout, &item_config);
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
    Weapon,
    Item(ItemKind),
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

/// Shows what local player `player`'s stash holds and their credits.
#[derive(Component)]
struct StashText(usize);

/// Buys one `kind` for local player `player`.
#[derive(Component)]
struct BuyButton {
    player: usize,
    kind: ItemKind,
}

fn spawn_base_station(mut commands: Commands, font: Res<UiFont>, roster: Res<Roster>) {
    let font = &*font;
    let players: Vec<(usize, InputDevice)> = roster
        .slots()
        .iter()
        .enumerate()
        .filter_map(|(index, slot)| match *slot {
            RosterSlot::Local { device } => Some((index, device)),
            RosterSlot::Remote { .. } | RosterSlot::Ai => None,
        })
        .collect();
    commands
        .spawn((
            Name::new("Base station"),
            DespawnOnExit(GameState::BaseStation),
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
                        header.spawn(font.text("BASE STATION", TITLE, PAPER));
                        header.spawn(font.label("Stash / loadout"));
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
                            spawn_player_column(body, font, player, *slot, *device);
                        }
                    });
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        column_gap: px(GAP),
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|footer| {
                        footer.spawn((
                            font.text(
                                "WHAT YOU TAKE IN IS LOST IF YOUR SHIP IS.\nTHE CANNON IS ALWAYS FREE.",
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
                        footer
                            .spawn((DefaultFocus, ui::menu_button(font, "Launch")))
                            .observe(launch);
                    });
            });
        });
}

fn spawn_player_column(
    body: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    roster_slot: usize,
    device: InputDevice,
) {
    body.spawn(Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        flex_basis: px(0),
        row_gap: px(GAP),
        ..default()
    })
    .with_children(|column| {
        column
            .spawn(Node {
                column_gap: px(GAP),
                ..default()
            })
            .with_children(|line| {
                line.spawn(font.text(roster::player_name(roster_slot), TEXT, TAN));
                line.spawn(font.text(ui::device_name(device), TEXT, TAN));
            });
        column.spawn(font.label("Stash"));
        column.spawn((StashText(player), font.text("", TEXT, PAPER)));
        column.spawn(font.label("Loadout"));
        let parts = [LoadoutPart::Weapon]
            .into_iter()
            .chain(ItemKind::ALL.map(LoadoutPart::Item));
        for part in parts {
            let caption = match part {
                LoadoutPart::Weapon => "WEAPON",
                LoadoutPart::Item(ItemKind::ShieldCharge) => "SHIELD",
                LoadoutPart::Item(ItemKind::RepairKit) => "REPAIR",
            };
            ui::spawn_stepper_row(column, font, caption, LoadoutValue { player, part }, 154.0)
                .insert(LoadoutRow { player, part })
                .observe(step_loadout);
        }
        column.spawn(font.label("Buy"));
        for kind in ItemKind::ALL {
            column
                .spawn((
                    BuyButton { player, kind },
                    ui::menu_button(font, &format!("{} {}", ui::item_name(kind), price(kind))),
                ))
                .observe(buy);
        }
    });
}

fn step_loadout(
    step: On<Step>,
    rows: Query<&LoadoutRow>,
    item_config: Res<ItemConfig>,
    mut profiles: ResMut<LocalProfiles>,
) {
    let Ok(row) = rows.get(step.entity) else {
        return;
    };
    let Profile { stash, loadout } = &mut profiles.0[row.player].profile;
    match row.part {
        LoadoutPart::Weapon => {
            let choices: Vec<WeaponKind> = WeaponKind::ALL
                .into_iter()
                .filter(|&kind| stash.has_weapon(kind))
                .collect();
            let index = choices
                .iter()
                .position(|&kind| kind == loadout.weapon)
                .unwrap_or(0) as i32;
            loadout.weapon = choices[(index + step.by).rem_euclid(choices.len() as i32) as usize];
        }
        LoadoutPart::Item(kind) => {
            if step.by > 0 {
                if loadout.inventory.count(kind) < stash.item_count(kind) {
                    loadout.inventory.add(kind, &item_config);
                }
            } else {
                loadout.inventory.remove(kind);
            }
        }
    }
}

fn buy(activate: On<Activate>, buttons: Query<&BuyButton>, mut profiles: ResMut<LocalProfiles>) {
    if let Ok(button) = buttons.get(activate.entity) {
        profiles.0[button.player].profile.stash.buy(button.kind);
    }
}

fn show_profiles(
    profiles: Res<LocalProfiles>,
    item_config: Res<ItemConfig>,
    mut stash_texts: Query<(&StashText, &mut Text), Without<LoadoutValue>>,
    mut values: Query<(&LoadoutValue, &mut Text), Without<StashText>>,
) {
    if !profiles.is_changed() {
        return;
    }
    for (stash_text, mut text) in &mut stash_texts {
        text.0 = stash_listing(&profiles.0[stash_text.0].profile.stash);
    }
    for (value, mut text) in &mut values {
        let loadout = &profiles.0[value.player].profile.loadout;
        text.0 = match value.part {
            LoadoutPart::Weapon => ui::weapon_name(loadout.weapon).to_string(),
            LoadoutPart::Item(kind) => format!(
                "{} / {}",
                loadout.inventory.count(kind),
                item_config.capacity(kind)
            ),
        };
    }
}

/// Credits, then each item and weapon the stash holds, with its count.
fn stash_listing(stash: &Stash) -> String {
    let items = ItemKind::ALL
        .into_iter()
        .map(|kind| (ui::item_name(kind), stash.item_count(kind)));
    let weapons = WeaponKind::ALL
        .into_iter()
        .filter(|&kind| kind != WeaponKind::Cannon)
        .map(|kind| (ui::weapon_name(kind), stash.weapon_count(kind)));
    let mut lines = vec![format!("{:<18}{:>5}", "CREDITS", stash.credits())];
    lines.extend(
        items
            .chain(weapons)
            .filter(|(_, count)| *count > 0)
            .map(|(name, count)| format!("{name:<18}{count:>5}")),
    );
    lines.join("\n")
}

fn back_to_lobby(_: On<Activate>, mut next_state: ResMut<NextState<GameState>>) {
    next_state.set(GameState::Lobby);
}

/// Takes the loadout each local player picked out of their stash and into the match
/// settings, under their ship's name. Only a host or a local game gets here (`lobby`).
fn launch(
    _: On<Activate>,
    mut commands: Commands,
    session: Res<net::Session>,
    roster: Res<Roster>,
    item_config: Res<ItemConfig>,
    mut profiles: ResMut<LocalProfiles>,
    mut settings: ResMut<MatchSettings>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if matches!(*session, net::Session::Join { .. }) {
        return;
    }
    let local_ships = roster
        .slots()
        .iter()
        .enumerate()
        .filter(|(_, slot)| matches!(slot, RosterSlot::Local { .. }))
        .map(|(index, _)| roster::player_name(index));
    settings.loadouts.clear();
    let mut taken = Vec::new();
    for ((index, local), ship) in profiles.0.iter_mut().enumerate().zip(local_ships) {
        let stash = &mut local.profile.stash;
        let loadout = stash.fit(&local.profile.loadout, &item_config);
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
