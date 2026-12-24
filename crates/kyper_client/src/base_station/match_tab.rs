//! The match tab: who plays, adding a second player on this machine, hosting and joining a `kyper_server` by its invite code, and the
//! rules of the next match. A game that joined shows the server's roster and rules, and can't
//! change them.

use std::time::Duration;

use bevy::{
    clipboard::Clipboard,
    input_focus::{
        InputFocus, directional_navigation::DirectionalNavigationMap, tab_navigation::TabIndex,
    },
    math::CompassOctant,
    prelude::*,
    text::{EditableText, TextEdit},
    ui::auto_directional_navigation::AutoDirectionalNavigation,
    ui_widgets::{Activate, TextInput},
};
use kyper_net::protocol::{Readiness, ServerRoster, ServerRosterSlot};
use kyper_net::shared::TurnedAway;
use kyper_sim::prelude::*;
use lightyear::prelude::LocalId;

use super::{Description, PageSet, Tab, list};
use crate::button_labels::ButtonCaps;
use crate::child_server::{self, ChildServer};
use crate::device_takeover::{CANCEL_BUTTON, CANCEL_KEY};
use crate::prompt::{PromptText, prompt};
use crate::roster::{InputDevice, LocalPlayers, Roster, RosterSlot};
use crate::ui::{self, GAP, Step, TEXT_SIZE, UiFont, colors};
use crate::{GameState, net};

const MAX_DURATION_MINUTES: u64 = 20;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            show_roster,
            show_second_player,
            show_rules,
            show_session,
            highlight_code_field,
            link_buttons_and_rules,
        )
            .in_set(PageSet::Show),
    )
    .add_systems(
        Update,
        keep_one_player_elsewhere
            .before(PageSet::Open)
            .run_if(in_state(GameState::BaseStation)),
    )
    .add_systems(OnExit(GameState::BaseStation), stop_adding_second_player);
}

/// How this game plays with others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Connection {
    /// Only local players.
    Local,
    /// The server this game started has no invite code yet.
    StartingServer,
    /// Joined the server this game started.
    Hosting,
    /// Joined someone else's server.
    Joined,
}

impl Connection {
    pub(super) fn of(session: net::Session, child: Option<&ChildServer>) -> Self {
        match (session, child) {
            (net::Session::Local, None) => Connection::Local,
            (net::Session::Local, Some(_)) => Connection::StartingServer,
            (net::Session::Join { .. }, Some(_)) => Connection::Hosting,
            (net::Session::Join { .. }, None) => Connection::Joined,
        }
    }
}

/// How many ships the next match has.
pub(super) fn ship_count(
    session: net::Session,
    roster: &Roster,
    server_rosters: &Query<&ServerRoster>,
) -> usize {
    match session {
        net::Session::Local => roster.ship_count(),
        net::Session::Join { .. } => server_rosters.iter().map(|server| server.0.len()).sum(),
    }
}

/// A rule of the next match, on a row of its own.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MatchRule {
    Ships,
    Duration,
    DeathRule,
    Seed,
}

impl MatchRule {
    const ALL: [MatchRule; 4] = [
        MatchRule::Ships,
        MatchRule::Duration,
        MatchRule::DeathRule,
        MatchRule::Seed,
    ];

    fn caption(self) -> &'static str {
        match self {
            MatchRule::Ships => "SHIPS",
            MatchRule::Duration => "TIME",
            MatchRule::DeathRule => "DEATH",
            MatchRule::Seed => "SEED",
        }
    }

    pub(super) fn explanation(self) -> &'static str {
        match self {
            MatchRule::Ships => "HOW MANY SHIPS FLY IN. THE AI FLIES THOSE WITHOUT A PLAYER.",
            MatchRule::Duration => {
                "HOW LONG THE MATCH LASTS. THE LONGER IT RUNS, THE HARDER THE GUARDS LOOK FOR YOU."
            }
            MatchRule::DeathRule => {
                "WHETHER A DESTROYED SHIP COMES BACK. WHAT IT CARRIED IS LOST EITHER WAY."
            }
            MatchRule::Seed => {
                "THE SAME SEED GIVES THE SAME ARENA. RANDOM GIVES A NEW ONE EACH TIME."
            }
        }
    }

    fn value(self, ship_count: usize, settings: &MatchSettings) -> String {
        match self {
            MatchRule::Ships => ship_count.to_string(),
            MatchRule::Duration => ui::clock(settings.duration.as_secs_f64()),
            MatchRule::DeathRule => match settings.death_rule {
                DeathRule::Respawn => "RESPAWN".into(),
                DeathRule::Permadeath => "PERMADEATH".into(),
            },
            MatchRule::Seed => match settings.seed {
                None => "RANDOM".into(),
                Some(seed) => seed.to_string(),
            },
        }
    }

    fn step(self, by: i32, roster: &mut Roster, settings: &mut MatchSettings) {
        match self {
            MatchRule::Ships => {
                roster.set_ship_count(roster.ship_count().saturating_add_signed(by as isize))
            }
            MatchRule::Duration => {
                let minutes = (settings.duration.as_secs() / 60).saturating_add_signed(by as i64);
                settings.duration =
                    Duration::from_secs(minutes.clamp(1, MAX_DURATION_MINUTES) * 60);
            }
            MatchRule::DeathRule => {
                settings.death_rule = match settings.death_rule {
                    DeathRule::Respawn => DeathRule::Permadeath,
                    DeathRule::Permadeath => DeathRule::Respawn,
                }
            }
            // RANDOM, 1, 2, 3, ...
            MatchRule::Seed => {
                let next = settings.seed.unwrap_or(0).saturating_add_signed(by as i64);
                settings.seed = (next > 0).then_some(next);
            }
        }
    }
}

/// Shows a rule's value.
#[derive(Component)]
struct RuleValue(MatchRule);

/// The ships of the next match, respawned when they change.
#[derive(Component, Default)]
struct RosterList(Vec<RosterRow>);

/// Adds a second player on this machine, stops waiting for their device, or removes them.
#[derive(Component)]
struct SecondPlayerButton;

/// What the [`SecondPlayerButton`] does, or waits for.
#[derive(Component)]
struct SecondPlayerHint;

#[derive(Component)]
struct HostButton;

/// Where the invite code of the game to join goes.
#[derive(Component)]
pub(super) struct CodeField;

/// Shows the start and end of the invite code of the server this game started.
#[derive(Component)]
struct InviteText;

/// Why the last try to play with others ended.
#[derive(Component)]
struct NoticeText;

pub(super) fn spawn_match_tab(
    page: &mut ChildSpawnerCommands,
    font: &UiFont,
    connection: Connection,
) {
    page.spawn(half()).with_children(|left| {
        left.spawn(font.label("Ships"));
        left.spawn((RosterList::default(), list()));
        spawn_second_player(left, font, connection);
        left.spawn((
            font.label("Play with others"),
            Node {
                margin: UiRect::top(px(GAP * 2.0)),
                ..default()
            },
        ));
        spawn_connection(left, font, connection);
    });
    page.spawn(half()).with_children(|right| {
        right.spawn(font.label("Rules"));
        right.spawn(list()).with_children(|rows| {
            for rule in MatchRule::ALL {
                spawn_rule(rows, font, rule, connection);
            }
        });
        let note = match connection {
            Connection::Local => "KEPT FOR THE NEXT MATCH.",
            Connection::StartingServer | Connection::Hosting => {
                "SET WHEN YOU STARTED HOSTING. STOP HOSTING TO CHANGE THEM."
            }
            Connection::Joined => "THE HOST SETS THEM.",
        };
        right.spawn(font.text(note, TEXT_SIZE, colors::SECONDARY_TEXT));
    });
}

fn half() -> Node {
    Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        row_gap: px(GAP),
        ..list()
    }
}

fn button_row() -> Node {
    Node {
        column_gap: px(GAP),
        align_items: AlignItems::Center,
        ..default()
    }
}

/// A server takes one player from each machine, so only a local game offers a second one.
fn spawn_second_player(parent: &mut ChildSpawnerCommands, font: &UiFont, connection: Connection) {
    match connection {
        Connection::Local => {
            parent.spawn(button_row()).with_children(|row| {
                row.spawn((
                    SecondPlayerButton,
                    Description {
                        name: "SPLIT-SCREEN",
                        text: "TWO PLAYERS ON THIS SCREEN, EACH WITH A DEVICE, A STASH AND A SHIP OF THEIR OWN.",
                    },
                    ui::menu_button(font, ""),
                ))
                .observe(change_second_player);
                row.spawn((
                    SecondPlayerHint,
                    PromptText::default(),
                    font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
                ));
            });
        }
        Connection::StartingServer => {}
        Connection::Hosting | Connection::Joined => {
            parent.spawn(font.text(
                "THE AI FLIES EMPTY SEATS.",
                TEXT_SIZE,
                colors::SECONDARY_TEXT,
            ));
        }
    }
}

fn change_second_player(_: On<Activate>, mut roster: ResMut<Roster>) {
    match roster.local_players() {
        LocalPlayers::One(_) => roster.start_adding_second(),
        LocalPlayers::AddingSecond { .. } | LocalPlayers::Two { .. } => roster.remove_second(),
    }
}

/// The wait for the second player's device ends when the match tab closes, and with a server
/// only the first player plays.
fn keep_one_player_elsewhere(
    tab: Res<Tab>,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    mut roster: ResMut<Roster>,
) {
    let local = Connection::of(*session, child.as_deref()) == Connection::Local;
    let keep = match roster.local_players() {
        LocalPlayers::One(_) => true,
        LocalPlayers::AddingSecond { .. } => local && *tab == Tab::Match,
        LocalPlayers::Two { .. } => local,
    };
    if !keep {
        roster.remove_second();
    }
}

fn stop_adding_second_player(mut roster: ResMut<Roster>) {
    match roster.local_players() {
        LocalPlayers::AddingSecond { .. } => roster.remove_second(),
        LocalPlayers::One(_) | LocalPlayers::Two { .. } => {}
    }
}

/// What can be done about playing with others.
fn spawn_connection(parent: &mut ChildSpawnerCommands, font: &UiFont, connection: Connection) {
    match connection {
        Connection::Local => {
            parent.spawn(button_row()).with_children(|row| {
                row.spawn((HostButton, ui::menu_button(font, "Host")))
                    .observe(host);
                row.spawn(font.text(
                    "START A SERVER WITH THESE RULES AND GET A CODE",
                    TEXT_SIZE,
                    colors::SECONDARY_TEXT,
                ));
            });
            parent.spawn(button_row()).with_children(|row| {
                row.spawn((
                    CodeField,
                    TextInput,
                    // Clicking focuses it, and the gamepad's focus reaches it: confirm pastes.
                    TabIndex(0),
                    AutoDirectionalNavigation::default(),
                    EditableText::default(),
                    font.at(TEXT_SIZE),
                    TextColor(colors::TEXT),
                    Node {
                        flex_grow: 1.0,
                        padding: UiRect::axes(px(GAP / 2.0), px(4)),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BorderColor::all(colors::LINE),
                ))
                .observe(paste_code);
                row.spawn(ui::menu_button(font, "Join")).observe(join);
            });
            parent.spawn(font.text(
                "OR PASTE A CODE YOU WERE GIVEN AND JOIN.",
                TEXT_SIZE,
                colors::SECONDARY_TEXT,
            ));
            parent.spawn((NoticeText, font.text("", TEXT_SIZE, colors::EMPHASIS)));
        }
        Connection::StartingServer => {
            parent.spawn(font.text("STARTING THE SERVER...", TEXT_SIZE, colors::TEXT));
            parent.spawn(button_row()).with_children(|row| {
                row.spawn(ui::menu_button(font, "Cancel")).observe(leave);
            });
        }
        Connection::Hosting => {
            parent.spawn((InviteText, font.text("", TEXT_SIZE, colors::TEXT)));
            parent.spawn(button_row()).with_children(|row| {
                row.spawn(ui::menu_button(font, "Copy code"))
                    .observe(copy_invite);
                row.spawn(ui::menu_button(font, "Stop hosting"))
                    .observe(leave);
            });
            parent.spawn(font.text(
                "SEND THE CODE TO YOUR FRIENDS. THE MATCH STARTS ONCE ALL ARE READY.",
                TEXT_SIZE,
                colors::SECONDARY_TEXT,
            ));
        }
        Connection::Joined => {
            parent.spawn(button_row()).with_children(|row| {
                row.spawn(ui::menu_button(font, "Leave the server"))
                    .observe(leave);
            });
            parent.spawn(font.text(
                "THE MATCH STARTS ONCE ALL ARE READY.",
                TEXT_SIZE,
                colors::SECONDARY_TEXT,
            ));
        }
    }
}

/// A rule as a stepper, or only its value while a server has it.
fn spawn_rule(
    rows: &mut ChildSpawnerCommands,
    font: &UiFont,
    rule: MatchRule,
    connection: Connection,
) {
    match connection {
        Connection::Local => {
            ui::spawn_stepper_row(rows, font, rule.caption(), RuleValue(rule), 88.0)
                .insert(rule)
                .observe(step_rule);
        }
        Connection::StartingServer | Connection::Hosting | Connection::Joined => {
            rows.spawn((
                Node {
                    padding: UiRect::axes(px(GAP / 2.0), px(3)),
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                },
                children![
                    font.text(rule.caption(), TEXT_SIZE, colors::SECONDARY_TEXT),
                    (RuleValue(rule), font.text("", TEXT_SIZE, colors::TEXT)),
                ],
            ));
        }
    }
}

/// Right from Host and the second player's button are the rules, not the code field below,
/// though it reaches further right.
fn link_buttons_and_rules(
    buttons: Query<Entity, Or<(Added<HostButton>, Added<SecondPlayerButton>)>>,
    rules: Query<(Entity, &MatchRule)>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    for button in &buttons {
        for (row, _) in rules.iter().filter(|(_, rule)| **rule == MatchRule::Ships) {
            navigation.add_edge(button, row, CompassOctant::East);
        }
    }
}

fn step_rule(
    step: On<Step>,
    rows: Query<&MatchRule>,
    mut roster: ResMut<Roster>,
    mut settings: ResMut<MatchSettings>,
) {
    if let Ok(rule) = rows.get(step.entity) {
        rule.step(step.by, &mut roster, &mut settings);
    }
}

fn show_rules(
    roster: Res<Roster>,
    settings: Res<MatchSettings>,
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    mut values: Query<(&RuleValue, &mut Text)>,
) {
    let ships = ship_count(*session, &roster, &server_rosters);
    for (RuleValue(rule), mut text) in &mut values {
        ui::set_text(&mut text, rule.value(ships, &settings));
    }
}

fn host(
    _: On<Activate>,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    roster: Res<Roster>,
    settings: Res<MatchSettings>,
    mut notice: ResMut<net::SessionNotice>,
    mut commands: Commands,
) {
    if *session != net::Session::Local || child.is_some() {
        return;
    }
    *notice = match child_server::host(&mut commands, &roster, &settings) {
        Ok(()) => net::SessionNotice::None,
        Err(notice) => notice,
    };
}

fn join(
    _: On<Activate>,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    field: Single<&EditableText, With<CodeField>>,
    mut notice: ResMut<net::SessionNotice>,
    mut commands: Commands,
) {
    if *session != net::Session::Local || child.is_some() {
        return;
    }
    let code = field.value().to_string();
    *notice = match net::join(&mut commands, &code) {
        Ok(()) => net::SessionNotice::None,
        Err(_) => net::SessionNotice::NotAnInviteCode,
    };
}

/// The gamepad's confirm button on the code field pastes the clipboard into it (the keyboard pastes
/// with its own shortcut).
fn paste_code(activate: On<Activate>, mut fields: Query<&mut EditableText, With<CodeField>>) {
    if let Ok(mut field) = fields.get_mut(activate.entity) {
        field.queue_edit(TextEdit::SelectAll);
        field.queue_edit(TextEdit::Paste);
    }
}

/// The code field's frame shows the focus like a menu item's.
fn highlight_code_field(
    focus: Res<InputFocus>,
    mut fields: Query<(Entity, &mut BorderColor), With<CodeField>>,
) {
    for (field, mut border) in &mut fields {
        let line = if focus.get() == Some(field) {
            colors::FOCUS
        } else {
            colors::LINE
        };
        border.set_if_neq(BorderColor::all(line));
    }
}

fn leave(_: On<Activate>, mut session: ResMut<net::Session>, mut commands: Commands) {
    net::leave(&mut commands, &mut session);
}

fn copy_invite(_: On<Activate>, child: Option<Res<ChildServer>>, mut clipboard: ResMut<Clipboard>) {
    if let Some(invite) = child.as_ref().and_then(|child| child.invite())
        && let Err(error) = clipboard.set_text(invite)
    {
        warn!("couldn't copy the invite code: {error:?}");
    }
}

/// An invite code is far too long to show whole (COPY copies it whole): its start and end,
/// enough to tell two apart.
fn abbreviated(code: &str) -> String {
    const START: usize = 8;
    const END: usize = 4;
    let characters: Vec<char> = code.chars().collect();
    if characters.len() <= START + END + 1 {
        return code.to_string();
    }
    let start: String = characters[..START].iter().collect();
    let end: String = characters[characters.len() - END..].iter().collect();
    format!("{start}…{end}")
}

/// The invite code while hosting, or why the last try to play with others ended.
fn show_session(
    notice: Res<net::SessionNotice>,
    child: Option<Res<ChildServer>>,
    mut invites: Query<&mut Text, With<InviteText>>,
    mut notices: Query<&mut Text, (With<NoticeText>, Without<InviteText>)>,
) {
    if let Some(invite) = child.as_ref().and_then(|child| child.invite()) {
        for mut text in &mut invites {
            ui::set_text(&mut text, format!("INVITE CODE {}", abbreviated(invite)));
        }
    }
    let shown = match *notice {
        net::SessionNotice::None => "",
        net::SessionNotice::NotAnInviteCode => "NOT AN INVITE CODE",
        net::SessionNotice::ServerUnreachable => "COULDN'T REACH THE SERVER",
        net::SessionNotice::TurnedAway(TurnedAway::AlreadyPlaying) => {
            "YOU ARE ALREADY PLAYING ON THIS SERVER"
        }
        net::SessionNotice::TurnedAway(TurnedAway::ServerFull) => "THE SERVER IS FULL",
        net::SessionNotice::ServerStopped => "THE SERVER STOPPED",
        net::SessionNotice::ServerLost => "LOST THE CONNECTION TO THE SERVER",
        net::SessionNotice::ServerMissing => "NO KYPER_SERVER NEXT TO THE GAME TO HOST WITH",
        net::SessionNotice::ServerFailed => "THE SERVER DIDN'T START",
    };
    for mut text in &mut notices {
        ui::set_text(&mut text, shown);
    }
}

/// One line of the roster list.
#[derive(Debug, Clone, PartialEq)]
struct RosterRow {
    name: String,
    detail: &'static str,
    color: Color,
}

impl RosterRow {
    fn player(index: usize, detail: &'static str, color: Color) -> Self {
        Self {
            name: player_name(index),
            detail,
            color,
        }
    }

    fn ai() -> Self {
        Self {
            name: "AI".into(),
            detail: "AUTOPILOT",
            color: colors::SECONDARY_TEXT,
        }
    }
}

/// The local roster, or the server's once joined (with this game's own player highlighted).
fn show_roster(
    mut commands: Commands,
    font: Res<UiFont>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    mut lists: Query<(Entity, &mut RosterList)>,
) {
    let rows: Vec<RosterRow> = match *session {
        net::Session::Local => roster
            .slots()
            .enumerate()
            .map(|(index, slot)| match slot {
                RosterSlot::Local { device } => {
                    RosterRow::player(index, ui::device_name(device), colors::LOCAL_PLAYER)
                }
                RosterSlot::Ai => RosterRow::ai(),
            })
            .collect(),
        net::Session::Join { client } => {
            let own_peer = local_ids.get(client).ok().map(|id| id.0);
            server_rosters
                .iter()
                .flat_map(|server_roster| server_roster.0.iter().enumerate())
                .map(|(index, slot)| match *slot {
                    ServerRosterSlot::Remote { peer, readiness } => {
                        let color = if Some(peer) == own_peer {
                            colors::LOCAL_PLAYER
                        } else {
                            colors::TEXT
                        };
                        RosterRow::player(index, readiness_name(readiness), color)
                    }
                    ServerRosterSlot::Ai => RosterRow::ai(),
                })
                .collect()
        }
    };
    for (entity, mut shown) in &mut lists {
        if shown.0 == rows {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|list| {
            for (index, row) in rows.iter().enumerate() {
                list.spawn(Node {
                    column_gap: px(GAP * 2.0),
                    padding: UiRect::vertical(px(3)),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|line| {
                    line.spawn(font.text(
                        format!("{:02}", index + 1),
                        TEXT_SIZE,
                        colors::SECONDARY_TEXT,
                    ));
                    line.spawn((
                        font.text(row.name.clone(), TEXT_SIZE, row.color),
                        Node {
                            width: px(22),
                            ..default()
                        },
                    ));
                    line.spawn(font.text(row.detail, TEXT_SIZE, row.color));
                });
            }
        });
        shown.0 = rows.clone();
    }
}

fn readiness_name(readiness: Readiness) -> &'static str {
    match readiness {
        Readiness::Ready => "READY",
        Readiness::NotReady => "NOT READY",
    }
}

fn show_second_player(
    roster: Res<Roster>,
    caps: ButtonCaps,
    buttons: Query<&Children, With<SecondPlayerButton>>,
    mut hints: Query<(&mut PromptText, &mut TextColor), With<SecondPlayerHint>>,
    mut captions: Query<&mut Text, Without<SecondPlayerHint>>,
) {
    let (caption, hint, color) = match roster.local_players() {
        LocalPlayers::One(_) => (
            "ADD SECOND PLAYER",
            prompt!["PLAY IN SPLIT-SCREEN"],
            colors::SECONDARY_TEXT,
        ),
        LocalPlayers::AddingSecond { first } => {
            let device = match first {
                InputDevice::KeyboardMouse => "A BUTTON ON P2'S GAMEPAD",
                InputDevice::Gamepad(_) => "A KEY, OR A BUTTON ON P2'S GAMEPAD",
            };
            let cancel = caps.fixed(first, CANCEL_KEY, CANCEL_BUTTON);
            (
                "CANCEL",
                prompt!["PRESS ", device, "   ", cancel, " CANCEL"],
                colors::EMPHASIS,
            )
        }
        LocalPlayers::Two { .. } => (
            "REMOVE SECOND PLAYER",
            prompt!["ON A SERVER ONLY P1 PLAYS"],
            colors::SECONDARY_TEXT,
        ),
    };
    for children in &buttons {
        for &child in children {
            if let Ok(mut text) = captions.get_mut(child) {
                ui::set_text(&mut text, caption);
            }
        }
    }
    for (mut text, mut text_color) in &mut hints {
        text.set_if_neq(hint.clone());
        text_color.set_if_neq(TextColor(color));
    }
}
