//! The lobby, the first screen: local players join by pressing a button on their device,
//! AI fills the other slots, and the match settings are set before starting. Below, the
//! game can host (and shows the invite code) or join another game by its code.
//!
//! A host's roster lists the players who joined too, each with a button to kick them. A game
//! that joined shows the host's roster and settings, and can't change them; instead of
//! starting the match, its player readies up, and the server starts once everyone is.

use std::time::Duration;

use bevy::{
    clipboard::Clipboard,
    input::InputSystems,
    input_focus::{InputFocus, InputFocusSystems},
    prelude::*,
    text::EditableText,
    ui::InteractionDisabled,
    ui_widgets::{Activate, TextInput},
};
use kyper_net::iroh::Invite;
use kyper_net::protocol::{
    HostMatch, HostRoster, HostRosterSlot, LobbyChannel, Readiness, SetReadiness,
};
use kyper_sim::prelude::*;
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::{Connected, LocalId, MessageSender};

use crate::LocalShipClass;
use crate::button_labels::ButtonLabels;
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
                show_ready_button,
                show_session,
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
    /// The class of the local players' ships.
    ShipClass,
    /// How the local players steer.
    Steering,
}

/// What the settings set: the match's and the local players' choices.
struct SettingTargets<'a> {
    roster: &'a mut Roster,
    settings: &'a mut MatchSettings,
    ship_class: &'a mut LocalShipClass,
    steering: &'a mut SteeringScheme,
}

impl Setting {
    fn caption(self) -> &'static str {
        match self {
            Setting::Ships => "SHIPS",
            Setting::Duration => "TIME",
            Setting::DeathRule => "DEATH",
            Setting::Seed => "SEED",
            Setting::ShipClass => "SHIP",
            Setting::Steering => "STEERING",
        }
    }

    fn value(
        self,
        ship_count: usize,
        settings: &MatchSettings,
        ship_class: LocalShipClass,
        steering: SteeringScheme,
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
            Setting::ShipClass => match ship_class.0 {
                ShipClass::Light => "LIGHT".into(),
                ShipClass::Medium => "MEDIUM".into(),
                ShipClass::Heavy => "HEAVY".into(),
            },
            Setting::Steering => match steering {
                SteeringScheme::Absolute => "TWIN-STICK".into(),
                SteeringScheme::Relative => "ROTATE".into(),
            },
        }
    }

    fn step(self, by: i32, targets: SettingTargets) {
        let SettingTargets {
            roster,
            settings,
            ship_class,
            steering,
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
            Setting::ShipClass => {
                let classes = ShipClass::ALL;
                let index = classes
                    .iter()
                    .position(|&class| class == ship_class.0)
                    .expect("every class is in ALL") as i32;
                let next = (index + by).rem_euclid(classes.len() as i32);
                ship_class.0 = classes[next as usize];
            }
            Setting::Steering => {
                *steering = match *steering {
                    SteeringScheme::Absolute => SteeringScheme::Relative,
                    SteeringScheme::Relative => SteeringScheme::Absolute,
                }
            }
        }
    }
}

/// Shows a setting's value.
#[derive(Component)]
struct SettingValue(Setting);

#[derive(Component)]
struct RosterList;

/// Disconnects the player who joined through this link entity (on a host).
#[derive(Component)]
struct KickButton(Entity);

#[derive(Component)]
struct JoinHint;

#[derive(Component)]
struct StartButton;

/// Marks this game's player ready or not ready, once joined.
#[derive(Component)]
struct ReadyButton;

#[derive(Component)]
struct HostButton;

#[derive(Component)]
struct JoinButton;

/// Where the invite code of the game to join goes.
#[derive(Component)]
struct CodeField;

#[derive(Component)]
struct CopyButton;

/// Ends hosting or leaves the host.
#[derive(Component)]
struct LeaveButton;

/// What hosting or joining is up to, and the invite code.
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
                        footer
                            .spawn((ReadyButton, DefaultFocus, ui::menu_button(font, "Ready")))
                            .observe(toggle_ready);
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
                    Setting::ShipClass,
                    Setting::Steering,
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
            ));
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
                Node {
                    flex_grow: 1.0,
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
    mut notice: ResMut<net::SessionNotice>,
    mut commands: Commands,
) {
    if *session == net::Session::Local {
        net::host(&mut commands);
        *notice = net::SessionNotice::None;
    }
}

fn join(
    _: On<Activate>,
    session: Res<net::Session>,
    field: Single<&EditableText, With<CodeField>>,
    mut notice: ResMut<net::SessionNotice>,
    mut commands: Commands,
) {
    if *session != net::Session::Local {
        return;
    }
    let code = field.value().to_string();
    *notice = match net::join(&mut commands, &code) {
        Ok(()) => net::SessionNotice::None,
        Err(_) => net::SessionNotice::NotAnInviteCode,
    };
}

fn leave(_: On<Activate>, mut session: ResMut<net::Session>, mut commands: Commands) {
    net::leave(&mut commands, &mut session);
}

fn copy_invite(_: On<Activate>, invite: Option<Single<&Invite>>, mut clipboard: ResMut<Clipboard>) {
    if let Some(invite) = invite
        && let Err(error) = clipboard.set_text(invite.0.to_string())
    {
        warn!("couldn't copy the invite code: {error:?}");
    }
}

/// Shows what hosting or joining is up to; only a local game can still host or join, and
/// only a hosting or joined one leave.
fn show_session(
    mut commands: Commands,
    session: Res<net::Session>,
    notice: Res<net::SessionNotice>,
    invites: Query<&Invite>,
    joined_players: Query<(), (With<ClientOf>, With<Connected>)>,
    clients: Query<(), With<Connected>>,
    host_matches: Query<&HostMatch>,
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
    let shown = match *session {
        net::Session::Local => match *notice {
            net::SessionNotice::None => "HOST TO LET OTHERS JOIN, OR PASTE THEIR CODE AND JOIN",
            net::SessionNotice::NotAnInviteCode => "NOT AN INVITE CODE",
            net::SessionNotice::HostUnreachable => "COULDN'T REACH THE HOST",
            net::SessionNotice::Kicked => "THE HOST REMOVED YOU FROM THE GAME",
            net::SessionNotice::HostLeft => "THE HOST LEFT THE GAME",
            net::SessionNotice::HostLost => "LOST THE CONNECTION TO THE HOST",
        }
        .to_string(),
        net::Session::Host { server } => match invites.get(server) {
            Ok(invite) => format!(
                "INVITE CODE ({} JOINED)\n{}",
                joined_players.iter().count(),
                invite.0
            ),
            Err(_) => "OPENING THE GAME TO THE NETWORK...".to_string(),
        },
        net::Session::Join { client } => match (clients.contains(client), host_matches.single()) {
            (false, _) | (true, Err(_)) => "JOINING...".to_string(),
            (true, Ok(HostMatch::Idle)) => {
                "JOINED: THE MATCH STARTS ONCE EVERYONE IS READY".to_string()
            }
            (true, Ok(HostMatch::Countdown { seconds_left })) => {
                format!("EVERYONE IS READY: THE MATCH STARTS IN {seconds_left}")
            }
            (true, Ok(HostMatch::Running(_))) => {
                "A MATCH IS ON: YOU PLAY IN THE NEXT ONE".to_string()
            }
            (true, Ok(HostMatch::Over(_))) => "THE MATCH IS OVER".to_string(),
        },
    };
    if status.0 != shown {
        status.0 = shown;
    }
    let local = *session == net::Session::Local;
    let has_invite = !invites.is_empty();
    for (button, host_button, join_button, leave_button, disabled) in &buttons {
        let enabled = match (host_button || join_button, leave_button) {
            (true, _) => local,
            (false, true) => !local,
            (false, false) => has_invite,
        };
        match (enabled, disabled) {
            (true, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
            (false, false) => _ = commands.entity(button).insert(InteractionDisabled),
            (true, false) | (false, true) => {}
        }
    }
}

fn spawn_setting_row(parent: &mut ChildSpawnerCommands, font: &UiFont, setting: Setting) {
    ui::spawn_stepper_row(parent, font, setting.caption(), SettingValue(setting), 88.0)
        .insert(setting)
        .observe(step_setting);
}

/// Only the host (or a local game) sets up the match.
fn step_setting(
    step: On<Step>,
    rows: Query<&Setting>,
    session: Res<net::Session>,
    mut roster: ResMut<Roster>,
    mut settings: ResMut<MatchSettings>,
    mut ship_class: ResMut<LocalShipClass>,
    mut steering: ResMut<SteeringScheme>,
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
                ship_class: &mut ship_class,
                steering: &mut steering,
            },
        );
    }
}

fn start_match(
    _: On<Activate>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if roster.local_count() == 0 || matches!(*session, net::Session::Join { .. }) {
        return;
    }
    next_state.set(GameState::BaseStation);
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
    /// The link of a player who joined, on the host: the row gets a button to kick them.
    kick: Option<Entity>,
}

impl RosterRow {
    fn player(index: usize, detail: &'static str, color: Color) -> Self {
        Self {
            name: player_name(index),
            detail,
            color,
            kick: None,
        }
    }

    fn ai() -> Self {
        Self {
            name: "AI".into(),
            detail: "AUTOPILOT",
            color: DIM,
            kick: None,
        }
    }
}

/// The local roster, or the host's once joined (with this game's own player highlighted).
fn show_roster(
    mut commands: Commands,
    font: Res<UiFont>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    host_rosters: Query<&HostRoster>,
    local_ids: Query<&LocalId>,
    list: Single<Entity, With<RosterList>>,
    mut shown: Local<Vec<RosterRow>>,
) {
    let rows: Vec<RosterRow> = match *session {
        net::Session::Local | net::Session::Host { .. } => roster
            .slots()
            .iter()
            .enumerate()
            .map(|(index, slot)| match *slot {
                RosterSlot::Local { device } => {
                    RosterRow::player(index, ui::device_name(device), TAN)
                }
                RosterSlot::Remote { client, .. } => RosterRow {
                    kick: Some(client),
                    ..RosterRow::player(index, "JOINED", PAPER)
                },
                RosterSlot::Ai => RosterRow::ai(),
            })
            .collect(),
        net::Session::Join { client } => {
            let own_peer = local_ids.get(client).ok().map(|id| id.0);
            host_rosters
                .iter()
                .flat_map(|host_roster| host_roster.0.iter().enumerate())
                .map(|(index, slot)| match *slot {
                    HostRosterSlot::Local => RosterRow::player(index, "HOST", PAPER),
                    HostRosterSlot::Remote { peer, readiness } => {
                        let color = if Some(peer) == own_peer { TAN } else { PAPER };
                        RosterRow::player(index, readiness_name(readiness), color)
                    }
                    HostRosterSlot::Ai => RosterRow::ai(),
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
                    if let Some(client) = row.kick {
                        line.spawn((KickButton(client), ui::menu_button(&font, "Kick")))
                            // Smaller than the menu button's own node, at the end of the line.
                            .insert(Node {
                                margin: UiRect::left(auto()),
                                padding: UiRect::horizontal(px(GAP / 2.0)),
                                border: UiRect::all(px(1)),
                                ..default()
                            })
                            .observe(kick);
                    }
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

/// This game's player's readiness in the server's roster, once joined and seated.
pub(crate) fn own_readiness(
    session: net::Session,
    host_rosters: &Query<&HostRoster>,
    local_ids: &Query<&LocalId>,
) -> Option<Readiness> {
    let net::Session::Join { client } = session else {
        return None;
    };
    let own_peer = local_ids.get(client).ok()?.0;
    host_rosters
        .iter()
        .flat_map(|host_roster| &host_roster.0)
        .find_map(|slot| match *slot {
            HostRosterSlot::Remote { peer, readiness } if peer == own_peer => Some(readiness),
            HostRosterSlot::Local | HostRosterSlot::Remote { .. } | HostRosterSlot::Ai => None,
        })
}

/// Asks the server to mark this game's player the other way.
fn toggle_ready(
    _: On<Activate>,
    session: Res<net::Session>,
    host_rosters: Query<&HostRoster>,
    local_ids: Query<&LocalId>,
    mut senders: Query<&mut MessageSender<SetReadiness>>,
) {
    let net::Session::Join { client } = *session else {
        return;
    };
    let Some(readiness) = own_readiness(*session, &host_rosters, &local_ids) else {
        return;
    };
    if let Ok(mut sender) = senders.get_mut(client) {
        sender.send::<LobbyChannel>(SetReadiness(readiness.toggled()));
    }
}

/// The Ready button takes the Start button's place once joined. It reads what pressing it
/// does, and works while the server is in its lobby.
fn show_ready_button(
    mut commands: Commands,
    session: Res<net::Session>,
    host_rosters: Query<&HostRoster>,
    local_ids: Query<&LocalId>,
    host_matches: Query<&HostMatch>,
    start: Single<&mut Node, (With<StartButton>, Without<ReadyButton>)>,
    ready: Single<(Entity, &mut Node, &Children, Has<InteractionDisabled>), With<ReadyButton>>,
    mut texts: Query<&mut Text>,
) {
    let joined = matches!(*session, net::Session::Join { .. });
    let (start_display, ready_display) = match joined {
        true => (Display::None, Display::Flex),
        false => (Display::Flex, Display::None),
    };
    let mut start_node = start.into_inner();
    if start_node.display != start_display {
        start_node.display = start_display;
    }
    let (button, mut node, children, disabled) = ready.into_inner();
    if node.display != ready_display {
        node.display = ready_display;
    }
    let readiness = own_readiness(*session, &host_rosters, &local_ids);
    let in_lobby = host_matches
        .iter()
        .any(|host_match| matches!(host_match, HostMatch::Idle | HostMatch::Countdown { .. }));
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
    let enabled = readiness.is_some() && in_lobby;
    match (enabled, disabled) {
        (true, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
        (false, false) => _ = commands.entity(button).insert(InteractionDisabled),
        (true, false) | (false, true) => {}
    }
}

fn kick(activate: On<Activate>, buttons: Query<&KickButton>, mut commands: Commands) {
    if let Ok(button) = buttons.get(activate.entity) {
        kyper_net::server::kick(&mut commands, button.0);
    }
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

/// The settings of the next match; a game that joined shows the host's, without the arrows.
fn show_settings(
    roster: Res<Roster>,
    settings: Res<MatchSettings>,
    session: Res<net::Session>,
    host_rosters: Query<&HostRoster>,
    ship_class: Res<LocalShipClass>,
    steering: Res<SteeringScheme>,
    mut values: Query<(&SettingValue, &mut Text)>,
    mut arrows: Query<&mut Visibility, With<StepArrow>>,
) {
    let (ship_count, arrow_visibility) = match *session {
        net::Session::Local | net::Session::Host { .. } => {
            (roster.ship_count(), Visibility::Inherited)
        }
        net::Session::Join { .. } => (
            host_rosters
                .iter()
                .map(|host_roster| host_roster.0.len())
                .sum(),
            Visibility::Hidden,
        ),
    };
    for (value, mut text) in &mut values {
        let shown = value.0.value(ship_count, &settings, *ship_class, *steering);
        if text.0 != shown {
            text.0 = shown;
        }
    }
    for mut visibility in &mut arrows {
        visibility.set_if_neq(arrow_visibility);
    }
}

/// Start needs a local player; a joining game waits for its host to start.
fn enable_start(
    mut commands: Commands,
    roster: Res<Roster>,
    session: Res<net::Session>,
    start: Single<(Entity, Has<InteractionDisabled>), With<StartButton>>,
) {
    let (button, disabled) = *start;
    let can_start = roster.local_count() > 0 && !matches!(*session, net::Session::Join { .. });
    match (can_start, disabled) {
        (true, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
        (false, false) => _ = commands.entity(button).insert(InteractionDisabled),
        (true, false) | (false, true) => {}
    }
}
