//! The lobby, the first screen: local players join by pressing a button on their device,
//! AI fills the other slots, and the match settings are set before starting. Below, the
//! game can join a `kyper_server` by its code, or host: start one with these settings and
//! join it (`child_server`), showing its invite code.
//!
//! A game that joined shows the server's roster and settings, and can't change them; its
//! Start opens the base station, where its player picks a loadout and readies up
//! (`base_station`). The server starts once everyone is ready.

use std::time::Duration;

use bevy::{
    clipboard::Clipboard,
    input::InputSystems,
    input_focus::tab_navigation::TabIndex,
    input_focus::{InputFocus, InputFocusSystems},
    prelude::*,
    text::{EditableText, TextEdit},
    ui::InteractionDisabled,
    ui::auto_directional_navigation::AutoDirectionalNavigation,
    ui_widgets::{Activate, TextInput},
};
use kyper_net::protocol::{Readiness, ServerMatch, ServerRoster, ServerRosterSlot};
use kyper_net::shared::TurnedAway;
use kyper_sim::prelude::*;
use lightyear::prelude::{Connected, LocalId};

use crate::button_labels::ButtonLabels;
use crate::child_server::{self, ChildServer};
use crate::graphics::GraphicsMode;
use crate::input::SteeringScheme;
use crate::roster::{InputDevice, MAX_LOCAL_PLAYERS, Roster, RosterSlot};
use crate::ui::{self, DIM, DefaultFocus, GAP, PAPER, Step, StepArrow, TAN, TEXT, TITLE, UiFont};
use crate::{GameState, net};

const MAX_DURATION_MINUTES: u64 = 20;

pub fn plugin(app: &mut App) {
    app.init_resource::<Roster>()
        .add_systems(OnEnter(GameState::Lobby), spawn_lobby)
        .add_systems(
            PreUpdate,
            join_and_leave
                .run_if(in_state(GameState::Lobby))
                .after(InputSystems)
                // So the key that joins doesn't also press the focused button.
                .before(InputFocusSystems::Dispatch),
        )
        .add_systems(
            Update,
            (
                show_roster,
                show_join_hint,
                show_settings,
                enable_start,
                show_session,
                highlight_code_field,
            )
                .run_if(in_state(GameState::Lobby)),
        );
}

/// A match setting, shown as a [`ui::Stepper`] row.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Ships,
    Duration,
    DeathRule,
    Seed,
    /// How the local players steer.
    Steering,
    /// This game's graphics: full, or eco for weaker devices.
    Graphics,
}

/// What the settings set: the match's and the local players' choices.
struct SettingTargets<'a> {
    roster: &'a mut Roster,
    settings: &'a mut MatchSettings,
    steering: &'a mut SteeringScheme,
    graphics: &'a mut GraphicsMode,
}

impl Setting {
    fn caption(self) -> &'static str {
        match self {
            Setting::Ships => "SHIPS",
            Setting::Duration => "TIME",
            Setting::DeathRule => "DEATH",
            Setting::Seed => "SEED",
            Setting::Steering => "STEERING",
            Setting::Graphics => "GRAPHICS",
        }
    }

    fn value(
        self,
        ship_count: usize,
        settings: &MatchSettings,
        steering: SteeringScheme,
        graphics: GraphicsMode,
    ) -> String {
        match self {
            Setting::Ships => ship_count.to_string(),
            Setting::Duration => ui::clock(settings.duration.as_secs_f64()),
            Setting::DeathRule => match settings.death_rule {
                DeathRule::Respawn => "RESPAWN".into(),
                DeathRule::Permadeath => "PERMADEATH".into(),
            },
            Setting::Seed => match settings.seed {
                None => "RANDOM".into(),
                Some(seed) => seed.to_string(),
            },
            Setting::Steering => match steering {
                SteeringScheme::Absolute => "TWIN-STICK".into(),
                SteeringScheme::Relative => "ROTATE".into(),
                SteeringScheme::Point => "POINT".into(),
            },
            Setting::Graphics => graphics.label().into(),
        }
    }

    fn step(self, by: i32, targets: SettingTargets) {
        let SettingTargets {
            roster,
            settings,
            steering,
            graphics,
        } = targets;
        match self {
            Setting::Ships => {
                roster.set_ship_count(roster.ship_count().saturating_add_signed(by as isize))
            }
            Setting::Duration => {
                let minutes = (settings.duration.as_secs() / 60).saturating_add_signed(by as i64);
                settings.duration =
                    Duration::from_secs(minutes.clamp(1, MAX_DURATION_MINUTES) * 60);
            }
            Setting::DeathRule => {
                settings.death_rule = match settings.death_rule {
                    DeathRule::Respawn => DeathRule::Permadeath,
                    DeathRule::Permadeath => DeathRule::Respawn,
                }
            }
            // RANDOM, 1, 2, 3, ...
            Setting::Seed => {
                let next = settings.seed.unwrap_or(0).saturating_add_signed(by as i64);
                settings.seed = (next > 0).then_some(next);
            }
            Setting::Steering => {
                let schemes = [
                    SteeringScheme::Relative,
                    SteeringScheme::Point,
                    SteeringScheme::Absolute,
                ];
                let index = schemes.iter().position(|scheme| scheme == steering);
                let next = index.unwrap_or(0) as i32 + by;
                *steering = schemes[next.rem_euclid(schemes.len() as i32) as usize];
            }
            Setting::Graphics => *graphics = graphics.toggled(),
        }
    }
}

/// Shows a setting's value.
#[derive(Component)]
struct SettingValue(Setting);

#[derive(Component)]
struct RosterList;

#[derive(Component)]
struct JoinHint;

#[derive(Component)]
struct StartButton;

#[derive(Component)]
struct HostButton;

#[derive(Component)]
struct JoinButton;

/// Where the invite code of the game to join goes.
#[derive(Component)]
struct CodeField;

#[derive(Component)]
struct CopyButton;

/// Leaves the server, and stops it if this game started it.
#[derive(Component)]
struct LeaveButton;

/// What hosting or joining is up to, and the invite code of a server this game started.
#[derive(Component)]
struct SessionStatus;

fn spawn_lobby(mut commands: Commands, font: Res<UiFont>) {
    let font = &*font;
    commands
        .spawn((
            Name::new("Lobby"),
            DespawnOnExit(GameState::Lobby),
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
                        header.spawn(font.text("KYPER", TITLE, PAPER));
                        header.spawn(font.label("Lobby / match setup"));
                    });
                panel.spawn(ui::rule());
                spawn_lobby_body(panel, font);
                panel.spawn(ui::rule());
                spawn_session_rows(panel, font);
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|footer| {
                        footer.spawn((JoinHint, font.text("", TEXT, DIM)));
                        footer
                            .spawn((StartButton, DefaultFocus, ui::menu_button(font, "Start")))
                            .observe(start_match);
                    });
            });
        });
}

fn spawn_lobby_body(panel: &mut ChildSpawnerCommands, font: &UiFont) {
    panel
        .spawn(Node {
            column_gap: px(GAP * 2.0),
            ..default()
        })
        .with_children(|body| {
            body.spawn(Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                row_gap: px(GAP),
                ..default()
            })
            .with_children(|column| {
                column.spawn(font.label("Roster"));
                column.spawn((
                    RosterList,
                    Node {
                        flex_direction: FlexDirection::Column,
                        ..default()
                    },
                ));
            });
            body.spawn((
                Node {
                    width: px(1),
                    ..default()
                },
                BackgroundColor(ui::RULE),
            ));
            body.spawn(Node {
                flex_direction: FlexDirection::Column,
                width: px(242),
                row_gap: px(GAP),
                ..default()
            })
            .with_children(|column| {
                column.spawn(font.label("Match"));
                for setting in [
                    Setting::Ships,
                    Setting::Duration,
                    Setting::DeathRule,
                    Setting::Seed,
                    Setting::Steering,
                    Setting::Graphics,
                ] {
                    spawn_setting_row(column, font, setting);
                }
            });
        });
}

fn spawn_session_rows(panel: &mut ChildSpawnerCommands, font: &UiFont) {
    panel
        .spawn(Node {
            column_gap: px(GAP),
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                font.label("Network"),
                Node {
                    width: px(66),
                    ..default()
                },
            ));
            row.spawn((HostButton, ui::menu_button(font, "Host")))
                .observe(host);
            row.spawn((
                CodeField,
                TextInput,
                // Clicking focuses it, and the gamepad's focus reaches it: South pastes.
                TabIndex(0),
                AutoDirectionalNavigation::default(),
                EditableText::default(),
                font.at(TEXT),
                TextColor(PAPER),
                Node {
                    flex_grow: 1.0,
                    padding: UiRect::axes(px(GAP / 2.0), px(4)),
                    border: UiRect::all(px(1)),
                    ..default()
                },
                BorderColor::all(ui::RULE),
            ))
            .observe(paste_code);
            row.spawn((JoinButton, ui::menu_button(font, "Join")))
                .observe(join);
        });
    panel
        .spawn(Node {
            column_gap: px(GAP),
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                SessionStatus,
                font.text("", TEXT, DIM),
                // Wraps anywhere rather than pushing the buttons out of the panel.
                TextLayout::linebreak(LineBreak::AnyCharacter),
                Node {
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    min_width: px(0),
                    ..default()
                },
            ));
            row.spawn((CopyButton, ui::menu_button(font, "Copy")))
                .observe(copy_invite);
            row.spawn((LeaveButton, ui::menu_button(font, "Leave")))
                .observe(leave);
        });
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

/// The gamepad's South on the code field pastes the clipboard into it (the keyboard pastes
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
            ui::SAGE
        } else {
            ui::RULE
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

/// Shows what hosting or joining is up to; only a local game can still host or join, and
/// only a joined one, or one starting its server, leave.
fn show_session(
    mut commands: Commands,
    session: Res<net::Session>,
    notice: Res<net::SessionNotice>,
    child: Option<Res<ChildServer>>,
    clients: Query<(), With<Connected>>,
    server_matches: Query<&ServerMatch>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    mut status: Single<&mut Text, With<SessionStatus>>,
    buttons: Query<
        (
            Entity,
            Has<HostButton>,
            Has<JoinButton>,
            Has<LeaveButton>,
            Has<InteractionDisabled>,
        ),
        Or<(
            With<HostButton>,
            With<JoinButton>,
            With<LeaveButton>,
            With<CopyButton>,
        )>,
    >,
) {
    let invite = child.as_ref().and_then(|child| child.invite());
    let shown = match (*session, &child) {
        (net::Session::Local, Some(_)) => "STARTING THE SERVER...".to_string(),
        (net::Session::Local, None) => match *notice {
            net::SessionNotice::None => "HOST A SERVER, OR PASTE ITS CODE AND JOIN",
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
        }
        .to_string(),
        (net::Session::Join { client }, _) => {
            let joined = match (clients.contains(client), server_matches.single()) {
                (false, _) | (true, Err(_)) => "JOINING...".to_string(),
                (true, Ok(server_match)) => {
                    let own_seat = own_seat(*session, &server_rosters, &local_ids);
                    server_match_status(server_match, &server_rosters, own_seat)
                }
            };
            match invite {
                Some(invite) => {
                    format!("{joined}\nINVITE CODE {}", abbreviated(invite))
                }
                None => joined,
            }
        }
    };
    if status.0 != shown {
        status.0 = shown;
    }
    let local = *session == net::Session::Local && child.is_none();
    for (button, host_button, join_button, leave_button, disabled) in &buttons {
        let enabled = match (host_button || join_button, leave_button) {
            (true, _) => local,
            (false, true) => !local,
            (false, false) => invite.is_some(),
        };
        match (enabled, disabled) {
            (true, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
            (false, false) => _ = commands.entity(button).insert(InteractionDisabled),
            (true, false) | (false, true) => {}
        }
    }
}

/// Where the server's match is, for a player who joined it and has `own_seat`.
pub(crate) fn server_match_status(
    server_match: &ServerMatch,
    server_rosters: &Query<&ServerRoster>,
    own_seat: Option<(usize, Readiness)>,
) -> String {
    match server_match {
        ServerMatch::Idle => {
            let own_index = own_seat.map(|(index, _)| index);
            let waiting_for = server_rosters
                .iter()
                .flat_map(|server_roster| server_roster.0.iter().enumerate())
                .filter_map(|(index, slot)| match slot {
                    ServerRosterSlot::Remote {
                        readiness: Readiness::NotReady,
                        ..
                    } if Some(index) == own_index => Some("YOU".to_string()),
                    ServerRosterSlot::Remote {
                        readiness: Readiness::NotReady,
                        ..
                    } => Some(player_name(index)),
                    ServerRosterSlot::Remote {
                        readiness: Readiness::Ready,
                        ..
                    }
                    | ServerRosterSlot::Ai => None,
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("JOINED: WAITING FOR {waiting_for} TO BE READY")
        }
        ServerMatch::Countdown { seconds_left } => {
            format!("EVERYONE IS READY: THE MATCH STARTS IN {seconds_left}")
        }
        ServerMatch::Running(_) => "A MATCH IS ON: YOU PLAY IN THE NEXT ONE".to_string(),
        ServerMatch::Over(_) => "THE MATCH IS OVER".to_string(),
    }
}

fn spawn_setting_row(parent: &mut ChildSpawnerCommands, font: &UiFont, setting: Setting) {
    ui::spawn_stepper_row(parent, font, setting.caption(), SettingValue(setting), 88.0)
        .insert(setting)
        .observe(step_setting);
}

/// Only a local game sets up the match; a joined one shows the server's.
fn step_setting(
    step: On<Step>,
    rows: Query<&Setting>,
    session: Res<net::Session>,
    mut roster: ResMut<Roster>,
    mut settings: ResMut<MatchSettings>,
    mut steering: ResMut<SteeringScheme>,
    mut graphics: ResMut<GraphicsMode>,
) {
    if let net::Session::Join { .. } = *session {
        return;
    }
    if let Ok(setting) = rows.get(step.entity) {
        setting.step(
            step.by,
            SettingTargets {
                roster: &mut roster,
                settings: &mut settings,
                steering: &mut steering,
                graphics: &mut graphics,
            },
        );
    }
}

/// To the base station: for a local game once there is a local player, for a game that
/// joined once it has a seat.
fn start_match(
    _: On<Activate>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if can_start(
        &roster,
        *session,
        child.as_deref(),
        &server_rosters,
        &local_ids,
    ) {
        next_state.set(GameState::BaseStation);
    }
}

fn can_start(
    roster: &Roster,
    session: net::Session,
    child: Option<&ChildServer>,
    server_rosters: &Query<&ServerRoster>,
    local_ids: &Query<&LocalId>,
) -> bool {
    match session {
        // Not while a server to join is starting: that would be a match without the others.
        net::Session::Local => child.is_none() && roster.local_count() > 0,
        net::Session::Join { .. } => own_seat(session, server_rosters, local_ids).is_some(),
    }
}

/// Enter, Space or a click joins with the keyboard and mouse, South or Start with a
/// gamepad. Escape or East leaves. Disconnected gamepads leave by themselves.
fn join_and_leave(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    gamepads: Query<(Entity, &Gamepad)>,
    mut roster: ResMut<Roster>,
    mut focus: ResMut<InputFocus>,
) {
    let mut joins = Vec::new();
    let mut leaves = Vec::new();
    if keys.any_just_pressed([KeyCode::Enter, KeyCode::Space])
        || mouse.just_pressed(MouseButton::Left)
    {
        joins.push(InputDevice::KeyboardMouse);
    }
    if keys.just_pressed(KeyCode::Escape) {
        leaves.push(InputDevice::KeyboardMouse);
    }
    for (entity, gamepad) in &gamepads {
        if gamepad.any_just_pressed([GamepadButton::South, GamepadButton::Start]) {
            joins.push(InputDevice::Gamepad(entity));
        }
        if gamepad.just_pressed(GamepadButton::East) {
            leaves.push(InputDevice::Gamepad(entity));
        }
    }
    let disconnected = roster
        .local_devices()
        .filter(|device| match device {
            InputDevice::KeyboardMouse => false,
            InputDevice::Gamepad(entity) => !gamepads.contains(*entity),
        })
        .collect::<Vec<_>>();
    leaves.extend(disconnected);

    for device in joins {
        // Read-only first, so the roster only reports a change when there is one.
        if roster.contains(device) || roster.local_count() >= MAX_LOCAL_PLAYERS {
            continue;
        }
        roster.join(device);
        // The key that joined must not also press the focused button.
        if device == InputDevice::KeyboardMouse && !mouse.just_pressed(MouseButton::Left) {
            focus.clear();
        }
    }
    for device in leaves {
        if roster.contains(device) {
            roster.leave(device);
        }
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
            color: DIM,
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
    list: Single<Entity, With<RosterList>>,
    mut shown: Local<Vec<RosterRow>>,
) {
    let rows: Vec<RosterRow> = match *session {
        net::Session::Local => roster
            .slots()
            .iter()
            .enumerate()
            .map(|(index, slot)| match *slot {
                RosterSlot::Local { device } => {
                    RosterRow::player(index, ui::device_name(device), TAN)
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
                        let color = if Some(peer) == own_peer { TAN } else { PAPER };
                        RosterRow::player(index, readiness_name(readiness), color)
                    }
                    ServerRosterSlot::Ai => RosterRow::ai(),
                })
                .collect()
        }
    };
    if *shown == rows {
        return;
    }
    commands
        .entity(*list)
        .despawn_children()
        .with_children(|list| {
            for (index, row) in rows.iter().enumerate() {
                list.spawn(Node {
                    column_gap: px(GAP * 2.0),
                    padding: UiRect::vertical(px(3)),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|line| {
                    line.spawn(font.text(format!("{:02}", index + 1), TEXT, DIM));
                    line.spawn((
                        font.text(row.name.clone(), TEXT, row.color),
                        Node {
                            width: px(22),
                            ..default()
                        },
                    ));
                    line.spawn(font.text(row.detail, TEXT, row.color));
                });
            }
        });
    *shown = rows;
}

fn readiness_name(readiness: Readiness) -> &'static str {
    match readiness {
        Readiness::Ready => "READY",
        Readiness::NotReady => "NOT READY",
    }
}

/// This game's player's seat in the server's roster, once joined and seated: its index
/// (which names their ship) and their readiness.
pub(crate) fn own_seat(
    session: net::Session,
    server_rosters: &Query<&ServerRoster>,
    local_ids: &Query<&LocalId>,
) -> Option<(usize, Readiness)> {
    let net::Session::Join { client } = session else {
        return None;
    };
    let own_peer = local_ids.get(client).ok()?.0;
    server_rosters
        .iter()
        .flat_map(|server_roster| server_roster.0.iter().enumerate())
        .find_map(|(index, slot)| match *slot {
            ServerRosterSlot::Remote { peer, readiness } if peer == own_peer => {
                Some((index, readiness))
            }
            ServerRosterSlot::Remote { .. } | ServerRosterSlot::Ai => None,
        })
}

/// Names the gamepad buttons by the letters of every connected gamepad, since any of
/// them can join.
fn show_join_hint(
    roster: Res<Roster>,
    labels: ButtonLabels,
    mut hint: Single<&mut Text, With<JoinHint>>,
) {
    let layouts = labels.connected_layouts();
    let buttons = |button: GamepadButton| {
        layouts
            .iter()
            .map(|layout| format!("({})", layout.label(button)))
            .collect::<Vec<_>>()
            .join(" / ")
    };
    let join = if roster.local_count() < MAX_LOCAL_PLAYERS {
        format!(
            "JOIN: ENTER / CLICK / {}   {}/{MAX_LOCAL_PLAYERS}",
            buttons(GamepadButton::South),
            roster.local_count()
        )
    } else {
        format!("ROSTER FULL   {MAX_LOCAL_PLAYERS}/{MAX_LOCAL_PLAYERS}")
    };
    let content = format!(
        "{join}\nLEAVE: ESC / {}   MOVE: ARROWS / D-PAD",
        buttons(GamepadButton::East)
    );
    if hint.0 != content {
        hint.0 = content;
    }
}

/// The settings of the next match; a game that joined shows the server's, without the arrows.
fn show_settings(
    roster: Res<Roster>,
    settings: Res<MatchSettings>,
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    steering: Res<SteeringScheme>,
    graphics: Res<GraphicsMode>,
    mut values: Query<(&SettingValue, &mut Text)>,
    mut arrows: Query<&mut Visibility, With<StepArrow>>,
) {
    let (ship_count, arrow_visibility) = match *session {
        net::Session::Local => (roster.ship_count(), Visibility::Inherited),
        net::Session::Join { .. } => (
            server_rosters
                .iter()
                .map(|server_roster| server_roster.0.len())
                .sum(),
            Visibility::Hidden,
        ),
    };
    for (value, mut text) in &mut values {
        let shown = value.0.value(ship_count, &settings, *steering, *graphics);
        if text.0 != shown {
            text.0 = shown;
        }
    }
    for mut visibility in &mut arrows {
        visibility.set_if_neq(arrow_visibility);
    }
}

/// Start needs a local player, or a seat on the server once joined. It says which of the two
/// it leads to: a match of this game's own, or the server's.
fn enable_start(
    mut commands: Commands,
    roster: Res<Roster>,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    start: Single<(Entity, &Children, Has<InteractionDisabled>), With<StartButton>>,
    mut texts: Query<&mut Text>,
) {
    let (button, children, disabled) = *start;
    let caption = match (*session, &child) {
        (net::Session::Local, None) => "START LOCAL GAME",
        (net::Session::Local, Some(_)) | (net::Session::Join { .. }, _) => "GET READY",
    };
    for child in children {
        if let Ok(mut text) = texts.get_mut(*child)
            && text.0 != caption
        {
            text.0 = caption.into();
        }
    }
    let can_start = can_start(
        &roster,
        *session,
        child.as_deref(),
        &server_rosters,
        &local_ids,
    );
    match (can_start, disabled) {
        (true, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
        (false, false) => _ = commands.entity(button).insert(InteractionDisabled),
        (true, false) | (false, true) => {}
    }
}
