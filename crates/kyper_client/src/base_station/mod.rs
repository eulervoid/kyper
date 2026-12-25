//! The base station, the first screen and the one around every match (`docs/PLAN.md` §11.8):
//! the local players put their loadouts together, trade, set the match up and launch.
//!
//! One panel that never moves, with the station itself beside it ([`exterior`]): tabs on top, the
//! open tab's page, and below it the details of what is focused beside what launching does. The
//! tabs:
//! - **Loadout** ([`loadout_tab`]): the stash, what the hold takes in, and the ship with its
//!   slots.
//! - **Trade** ([`trade_tab`]): the stash to sell from, and everything there is to buy.
//! - **Station** ([`station_tab`]): fabricators to build, things to make, data cores to decode.
//! - **Match** ([`match_tab`]): who plays, hosting and joining, the match's rules.
//! - **Settings** (`preferences`): steering and graphics, and the way to the controls
//!   (`controls_screen`).
//!
//! One local player plays with the device they used last (`device_takeover`); a second one is
//! added on the match tab. With two, the panel shows one player's things at a time ([`ShownPlayer`]). Each has their own
//! profile ([`profiles`]), by their place among the local players. Launching takes each
//! loadout out of its stash into the match (`MatchSettings::loadouts`); the match's end banks
//! each ship's haul, or gives the loadouts back if it was left without results
//! ([`settle_profiles`]).
//!
//! A game that joined a server shows its player's profile there, and Launch becomes Ready: the
//! server takes the loadout into the match once everyone is ready, and settles it.
//!
//! Quickstart runs (`debug`) skip the base station, fly the free loadout and leave the
//! profiles alone.

mod catalog;
#[cfg(test)]
pub(crate) mod click;
mod color_swatches;
mod exterior;
mod fitting_stats;
mod launch_hold;
mod loadout_draft;
mod loadout_tab;
mod match_tab;
mod profiles;
mod ship_drawing;
mod station_tab;
mod trade_tab;

use bevy::{
    input_focus::{
        AcquireFocus, FocusCause, InputFocus, directional_navigation::DirectionalNavigationMap,
    },
    math::CompassOctant,
    prelude::*,
    ui::{InteractionDisabled, UiGlobalTransform},
    ui_widgets::{Activate, Button, TextInput},
};
use kyper_net::protocol::{LobbyChannel, Readiness, ServerMatch, ServerRoster, SetReadiness};
use kyper_profile::{Station, gear_price, is_for_sale, price, repair_cost, sell_price};
use kyper_sim::prelude::*;
use lightyear::prelude::{LocalId, MessageSender};

use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::child_server::ChildServer;
use crate::controls_screen::{self, ControlsButton, ControlsHost, ControlsScreen};
use crate::graphics::{GraphicsMode, RenderScale};
use crate::headline::{HeadlineKind, HeadlineSize, headline};
use crate::icons::{Icon, IconNode, accent_color};
use crate::input::SteeringByDevice;
use crate::key_hints::{KeyHint, hint_line};
use crate::net::{own_seat, server_match_status};
use crate::preferences::{Preference, spawn_preference_rows};
use crate::prompt::{PromptText, prompt};
use crate::roster::{InputDevice, MAX_LOCAL_PLAYERS, Roster};
use crate::ui::{self, DefaultFocus, GAP, TEXT_SIZE, UiFont, colors};
use crate::units;
use crate::{GameState, net};
pub(crate) use exterior::station_room;
use loadout_draft::{DraftProblem, LoadoutDrafts};
use loadout_tab::Picked;
use match_tab::{Connection, MatchRule};
use profiles::LocalProfiles;
pub(crate) use profiles::{Profiles, ServerProfile};
pub(crate) use ship_drawing::{PREVIEW_ORIGIN, preview_camera};
pub(crate) use station_tab::StationNews;

pub fn plugin(app: &mut App) {
    app.add_plugins((
        exterior::plugin,
        fitting_stats::plugin,
        launch_hold::plugin,
        loadout_tab::plugin,
        trade_tab::plugin,
        station_tab::plugin,
        match_tab::plugin,
    ))
    .init_resource::<LocalProfiles>()
    .init_resource::<Tab>()
    .init_resource::<ShownPlayer>()
    .init_resource::<StationsBeforeMatch>()
    .add_systems(OnEnter(GameState::Match), remember_stations)
    .add_observer(switch_tab)
    .add_observer(switch_player)
    .add_systems(
        OnEnter(GameState::BaseStation),
        (refit_loadouts, spawn_base_station).chain(),
    )
    .add_systems(Update, profiles::receive_own_profile)
    .configure_sets(
        Update,
        (
            PageSet::Open,
            PageSet::Fill,
            PageSet::Focus,
            PageSet::Link,
            PageSet::Show,
        )
            .chain()
            .after(profiles::receive_own_profile)
            .before(ui::focus_default_item)
            .run_if(in_state(GameState::BaseStation)),
    )
    .add_systems(
        Update,
        (
            open_page.in_set(PageSet::Open),
            focus_first_item.in_set(PageSet::Focus),
            (
                show_header_buttons,
                block_way_up,
                show_players,
                show_key_hints,
                (show_credits, show_unreadable_profile),
                show_details,
                show_launch,
                tint_row_icons,
            )
                .in_set(PageSet::Show),
        ),
    )
    .add_systems(
        OnExit(MatchState::Running),
        settle_profiles.run_if(resource_exists::<TakenLoadouts>),
    );
}

/// How the panel is brought up to date each frame.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PageSet {
    /// A new page for another tab, player or session.
    Open,
    /// The page's lists get their rows.
    Fill,
    /// A new page's first row gets the focus.
    Focus,
    /// The page leads the focus through its lists; [`block_way_up`] ends it at the top.
    Link,
    /// Everything shows its values, and the details of what is focused.
    Show,
}

/// The stations of the players on this machine as the match began: what they learnt in it is what
/// these don't know. Once joined, the server may send what the match taught before or after its
/// results. Empty if the match leaves the profiles alone (quickstart runs).
#[derive(Resource, Default)]
pub(crate) struct StationsBeforeMatch(pub(crate) Vec<Station>);

fn remember_stations(
    session: Res<net::Session>,
    taken: Option<Res<TakenLoadouts>>,
    profiles: Profiles,
    mut before: ResMut<StationsBeforeMatch>,
) {
    let settles = match *session {
        net::Session::Local => taken.is_some(),
        net::Session::Join { .. } => true,
    };
    let stations = (0..MAX_LOCAL_PLAYERS)
        .filter(|_| settles)
        .map_while(|player| Some(profiles.get(player)?.station.clone()));
    before.0 = stations.collect();
}

/// The loadouts local players took out of their stashes into the running match.
#[derive(Resource)]
struct TakenLoadouts(Vec<TakenLoadout>);

struct TakenLoadout {
    /// Index into [`LocalProfiles`].
    profile: usize,
    /// The ship's name.
    ship: String,
}

/// The match is over: each local player banks their ship's haul. Left without results,
/// they get their loadouts back.
fn settle_profiles(
    mut commands: Commands,
    taken: Res<TakenLoadouts>,
    results: Option<Res<MatchResults>>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<LocalProfiles>,
) {
    for taken in &taken.0 {
        let local = &mut profiles.0[taken.profile];
        local.change(|profile| match &results {
            Some(results) => {
                if let Some(ship) = results.ships.iter().find(|ship| ship.name == taken.ship) {
                    profile.settle(&ship.haul, &hold_config, &modules);
                }
            }
            None => profile.return_loadout(),
        });
    }
    commands.remove_resource::<TakenLoadouts>();
}

/// Trims each picked loadout to what the stash still holds (`Profile::refit`), whatever became of
/// the last match. (Once joined, the server does.)
fn refit_loadouts(
    mut profiles: ResMut<LocalProfiles>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
) {
    for local in &mut profiles.0 {
        local.adjust(|profile| profile.refit(&hold_config, &modules));
    }
}

/// The base station's tabs.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    /// The ship, and what its hold takes in.
    #[default]
    Loadout,
    /// Selling out of the stash and buying into it.
    Trade,
    /// Building fabricators, making things and decoding data cores.
    Station,
    /// Who plays, and by which rules.
    Match,
    /// Steering and graphics, and the way to the controls.
    Settings,
}

impl Tab {
    pub(crate) const ALL: [Tab; 5] = [
        Tab::Loadout,
        Tab::Trade,
        Tab::Station,
        Tab::Match,
        Tab::Settings,
    ];

    pub(crate) fn caption(self) -> &'static str {
        match self {
            Tab::Loadout => "LOADOUT",
            Tab::Trade => "TRADE",
            Tab::Station => "STATION",
            Tab::Match => "MATCH",
            Tab::Settings => "SETTINGS",
        }
    }
}

/// The local player whose loadout and stash show, by their place among the local players.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ShownPlayer(usize);

/// The part of the panel that belongs to the open tab: respawned when what it is for changes.
#[derive(Component, Default)]
struct Page {
    shown: Option<PageContent>,
}

/// What a page is for.
#[derive(Debug, Clone, PartialEq)]
struct PageContent {
    tab: Tab,
    player: usize,
    player_count: usize,
    session: net::Session,
    connection: Connection,
}

/// The page is new and takes the focus, once its rows are there.
#[derive(Component)]
struct AwaitsFocus;

/// Switches to its tab when clicked.
#[derive(Component, Debug, Clone, Copy)]
struct TabButton(Tab);

/// Who plays on this machine, a name each; respawned when it changes.
#[derive(Component, Default)]
struct PlayerList(Vec<String>);

/// Shows the local player at this place when clicked.
#[derive(Component)]
struct PlayerButton(usize);

/// Says that the shown player's earlier profile couldn't be read. Hidden otherwise.
#[derive(Component)]
struct UnreadableProfileText;

/// Shows the shown player's credits.
#[derive(Component)]
struct CreditsText;

/// Shows what the shown player's stash is worth (`Stash::worth`), beside the credits.
#[derive(Component)]
struct StashWorthText;

/// The line that names the buttons for what has the focus.
#[derive(Component)]
struct KeyHintLine;

/// The thing a row lists, for its details.
#[derive(Component, Debug, Clone, Copy)]
struct RowThing(Thing);

/// Marks a [`RowThing`] that is the free ship's: not in the stash, never lost or sold.
#[derive(Component)]
struct FreePart;

/// The details of something focused that is not a thing.
#[derive(Component, Debug, Clone, Copy)]
struct Description {
    name: &'static str,
    text: &'static str,
}

#[derive(Component)]
struct DetailsIcon;

/// A line of the details of what is focused.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
enum DetailsText {
    Name,
    Description,
    Usage,
    /// Price and weight.
    Facts,
}

/// A line beside the details, on what launching does.
#[derive(Component, Debug, Clone, Copy)]
enum LaunchText {
    /// Which match it is.
    Match,
    /// What the shown player's loadout is worth.
    AtRisk,
    /// What the launch waits for.
    Status,
}

/// Starts a local game's match, or asks the server to mark this game's player ready or not.
#[derive(Component)]
struct LaunchButton;

/// As narrow as the LOADOUT tab gets, so that in the smallest window (`crate::MIN_WINDOW_SIZE`)
/// the station still has room beside it.
const PANEL_WIDTH: f32 = 1047.0;
/// So that the last row that shows of a longer list is cut in half, which says that there is more.
const PANEL_HEIGHT: f32 = 613.0;
pub(crate) const PANEL_SIZE: Vec2 = Vec2::new(PANEL_WIDTH, PANEL_HEIGHT);
/// Room for the details' longest texts, six lines.
const DETAILS_HEIGHT: f32 = 93.0;
/// Kept free while there are no hints, and never pushed by the details above.
const KEY_HINTS_HEIGHT: f32 = 14.0;
const FOOTER_HEIGHT: f32 = DETAILS_HEIGHT + GAP / 2.0 + KEY_HINTS_HEIGHT;
const LAUNCH_WIDTH: f32 = 300.0;
/// Icons a little larger than the HUD's in the lists, to sit with the rows' text, and four
/// times the HUD's in the details.
const ICON_SIZE: f32 = 16.0;
const DETAILS_ICON_SIZE: f32 = 56.0;
/// A number cell of a list row: a count or a weight.
const CELL_WIDTH: f32 = 44.0;
/// A count cell of a narrow list.
const COUNT_WIDTH: f32 = 24.0;
/// A price cell of a list row, wide enough for `1125 CR` in a button.
const PRICE_WIDTH: f32 = 58.0;
const ARROW_WIDTH: f32 = 17.0;

/// The panel and the station beside it ([`station_room`]), together in the middle of a wide
/// screen.
pub(crate) fn screen_layout() -> Node {
    Node {
        width: percent(100),
        height: percent(100),
        padding: UiRect::horizontal(px(GAP * 1.5)),
        column_gap: px(GAP * 1.5),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    }
}

fn spawn_base_station(
    mut commands: Commands,
    mut drafts: ResMut<LoadoutDrafts>,
    font: Res<UiFont>,
) {
    drafts.clear();
    let font = &*font;
    commands
        .spawn((
            Name::new("Base station"),
            ControlsHost,
            ui::Tabbed,
            DespawnOnExit(GameState::BaseStation),
            screen_layout(),
        ))
        .with_children(|screen| {
            let mut panel = screen.spawn(ui::panel(PANEL_WIDTH));
            panel.entry::<Node>().and_modify(|mut node| {
                node.height = px(PANEL_HEIGHT);
                node.flex_shrink = 0.0;
            });
            panel.with_children(|panel| {
                spawn_header(panel, font);
                panel.spawn((
                    UnreadableProfileText,
                    font.text("", TEXT_SIZE, colors::REFUSAL),
                    // A path has few places to break at.
                    TextLayout::linebreak(LineBreak::WordOrCharacter),
                    Node {
                        // Above the panel, whose tabs need all its height.
                        position_type: PositionType::Absolute,
                        bottom: percent(100),
                        margin: UiRect::bottom(px(GAP / 2.0)),
                        display: Display::None,
                        ..default()
                    },
                ));
                panel.spawn(ui::rule());
                panel.spawn((
                    Page::default(),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        min_height: px(0),
                        column_gap: px(GAP * 1.5),
                        ..default()
                    },
                ));
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        height: px(FOOTER_HEIGHT),
                        flex_shrink: 0.0,
                        column_gap: px(GAP * 3.0),
                        ..default()
                    })
                    .with_children(|footer| {
                        footer
                            .spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: px(0),
                                min_width: px(0),
                                row_gap: px(GAP / 2.0),
                                ..list()
                            })
                            .with_children(|left| {
                                left.spawn(Node {
                                    height: px(DETAILS_HEIGHT),
                                    flex_shrink: 0.0,
                                    column_gap: px(GAP * 1.5),
                                    ..default()
                                })
                                .with_children(|details| spawn_details(details, font));
                                left.spawn((
                                    KeyHintLine,
                                    PromptText::default(),
                                    font.text("", TEXT_SIZE, colors::EMPHASIS),
                                    TextLayout::no_wrap(),
                                    Node {
                                        height: px(KEY_HINTS_HEIGHT),
                                        flex_shrink: 0.0,
                                        ..default()
                                    },
                                ));
                            });
                        footer.spawn(station_tab::cost_sheet());
                        spawn_launch(footer, font);
                    });
            });
            screen.spawn(exterior::station_area());
        });
}

fn spawn_header(panel: &mut ChildSpawnerCommands, font: &UiFont) {
    panel
        .spawn(Node {
            column_gap: px(GAP),
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|header| {
            header.spawn((
                headline(
                    "BASE STATION",
                    HeadlineKind::Words,
                    HeadlineSize::Header,
                    colors::TEXT,
                ),
                ui::header_line_height(),
                Node {
                    margin: UiRect::right(px(GAP)),
                    ..default()
                },
            ));
            header
                .spawn(Node {
                    column_gap: px(GAP / 2.0),
                    ..default()
                })
                .with_children(|tabs| {
                    for tab in Tab::ALL {
                        tabs.spawn((TabButton(tab), header_button(font, tab.caption())))
                            .observe(switch_to_clicked_tab)
                            .observe(keep_focus);
                    }
                });
            header.spawn((
                PlayerList::default(),
                Node {
                    column_gap: px(GAP / 2.0),
                    align_items: AlignItems::Center,
                    margin: UiRect::left(auto()),
                    ..default()
                },
            ));
        });
}

/// A button of the header, for the mouse. The other devices have shortcuts, so the focus never
/// goes there ([`keep_focus`]).
fn header_button(font: &UiFont, caption: &str) -> impl Bundle {
    (
        Button,
        ui::header_button_node(),
        BorderColor::all(colors::LINE),
        BackgroundColor(Color::NONE),
        children![font.text(caption, TEXT_SIZE, colors::SECONDARY_TEXT)],
    )
}

fn spawn_details(footer: &mut ChildSpawnerCommands, font: &UiFont) {
    footer.spawn((
        DetailsIcon,
        IconNode(Icon::NoItem),
        Node {
            width: px(DETAILS_ICON_SIZE),
            height: px(DETAILS_ICON_SIZE),
            flex_shrink: 0.0,
            ..default()
        },
    ));
    footer
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            flex_basis: px(0),
            row_gap: px(3),
            ..default()
        })
        .with_children(|lines| {
            for (line, color) in [
                (DetailsText::Name, colors::EMPHASIS),
                (DetailsText::Description, colors::TEXT),
                (DetailsText::Usage, colors::SECONDARY_TEXT),
                (DetailsText::Facts, colors::SECONDARY_TEXT),
            ] {
                lines.spawn((line, PromptText::default(), font.text("", TEXT_SIZE, color)));
            }
        });
}

fn spawn_launch(footer: &mut ChildSpawnerCommands, font: &UiFont) {
    footer
        .spawn(Node {
            width: px(LAUNCH_WIDTH),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            row_gap: px(3),
            ..default()
        })
        .with_children(|launch| {
            launch.spawn((
                Node {
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                },
                children![
                    (CreditsText, font.text("", TEXT_SIZE, colors::TEXT)),
                    (
                        StashWorthText,
                        font.text("", TEXT_SIZE, colors::SECONDARY_TEXT)
                    ),
                ],
            ));
            for (caption, line) in [
                ("MATCH", LaunchText::Match),
                ("LOST IF YOUR SHIP IS", LaunchText::AtRisk),
            ] {
                launch.spawn((
                    Node {
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    },
                    children![
                        font.text(caption, TEXT_SIZE, colors::SECONDARY_TEXT),
                        (line, font.text("", TEXT_SIZE, colors::TEXT)),
                    ],
                ));
            }
            launch.spawn((
                LaunchText::Status,
                font.text("", TEXT_SIZE, colors::EMPHASIS),
            ));
            launch
                .spawn((LaunchButton, DefaultFocus, ui::menu_button(font, "Launch")))
                .observe(start_match)
                .observe(toggle_ready)
                .with_children(|button| launch_hold::spawn_launch_hold(button, font))
                .entry::<Node>()
                .and_modify(|mut node| node.margin = UiRect::top(auto()));
        });
}

/// Respawns the page when what it is for changes. Switching the tab or the player moves the
/// focus to its first row, and so does adding or removing a player on the page; when something
/// else took the focused row away, Launch gets it.
fn open_page(
    mut commands: Commands,
    tab: Res<Tab>,
    mut player: ResMut<ShownPlayer>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    font: Res<UiFont>,
    page: Single<(Entity, &mut Page)>,
    parents: Query<&ChildOf>,
    mut drafts: ResMut<LoadoutDrafts>,
    mut focus: ResMut<InputFocus>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    let player_count = match *session {
        net::Session::Local => roster.local_count(),
        net::Session::Join { .. } => 1,
    };
    let shown_player = player.0.min(player_count - 1);
    player.set_if_neq(ShownPlayer(shown_player));
    let content = PageContent {
        tab: *tab,
        player: shown_player,
        player_count,
        session: *session,
        connection: Connection::of(*session, child.as_deref()),
    };
    let (entity, mut page) = page.into_inner();
    if page.shown.as_ref() == Some(&content) {
        return;
    }
    if let Some(old) = &page.shown {
        // Others' profiles: their drafts start over.
        let players_changed =
            (old.player_count, old.session) != (content.player_count, content.session);
        if players_changed {
            drafts.clear();
        }
        let switched = (old.tab, old.player) != (content.tab, content.player);
        let had_focus = focus
            .get()
            .is_some_and(|focused| parents.iter_ancestors(focused).any(|up| up == entity));
        if switched || (players_changed && had_focus) {
            commands.entity(entity).insert(AwaitsFocus);
        } else if had_focus {
            focus.clear();
        }
    }
    commands.entity(entity).despawn_related::<Children>();
    commands.insert_resource(Picked::Nothing);
    // The page's own ways through it, by hand where the layout doesn't tell.
    navigation.clear();
    commands
        .entity(entity)
        .with_children(|page| match content.tab {
            Tab::Loadout => loadout_tab::spawn_loadout_tab(page, &font),
            Tab::Trade => trade_tab::spawn_trade_tab(page, &font),
            Tab::Station => station_tab::spawn_station_tab(page, &font),
            Tab::Match => match_tab::spawn_match_tab(page, &font, content.connection),
            Tab::Settings => {
                page.spawn(Node {
                    width: px(300),
                    row_gap: px(GAP),
                    ..list()
                })
                .with_children(|settings| {
                    settings.spawn(font.label("Settings"));
                    settings
                        .spawn(list())
                        .with_children(|rows| spawn_preference_rows(rows, &font));
                    settings
                        .spawn((
                            ControlsButton,
                            ui::menu_button(&font, "Controls"),
                            CONTROLS_DESCRIPTION,
                        ))
                        .observe(open_controls);
                });
            }
        });
    page.shown = Some(content);
}

/// The device of the local player whose things show.
fn shown_device(roster: &Roster, player: usize) -> InputDevice {
    let device = roster.local_devices().nth(player);
    device.unwrap_or(roster.first_device())
}

const CONTROLS_DESCRIPTION: Description = Description {
    name: "CONTROLS",
    text: "WHAT EVERY BUTTON AND KEY DOES, AND CHANGING IT. ALSO THE TYPE OF YOUR CONTROLLER.",
};

fn open_controls(
    _: On<Activate>,
    roster: Res<Roster>,
    player: Res<ShownPlayer>,
    mut controls: ResMut<ControlsScreen>,
) {
    controls.open(shown_device(&roster, player.0));
}

fn focus_first_item(
    mut commands: Commands,
    pages: Query<Entity, With<AwaitsFocus>>,
    children: Query<&Children>,
    items: Query<
        (),
        (
            Or<(With<ui::MenuItem>, With<TextInput>)>,
            Without<InteractionDisabled>,
        ),
    >,
    mut focus: ResMut<InputFocus>,
) {
    for page in &pages {
        let first = children
            .iter_descendants_depth_first(page)
            .find(|&descendant| items.contains(descendant));
        if let Some(first) = first {
            focus.set(first, FocusCause::Navigated);
            commands.entity(page).remove::<AwaitsFocus>();
        }
    }
}

/// A column of list rows, without gaps.
fn list() -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        ..default()
    }
}

/// A list's caption (marked by `marker`), then the captions of its rows' cells (an empty one
/// over an arrow).
fn spawn_list_header(
    parent: &mut ChildSpawnerCommands,
    font: &UiFont,
    caption: &str,
    marker: impl Bundle,
    cells: &[(&str, f32)],
) {
    parent
        .spawn(Node {
            padding: UiRect::horizontal(px(GAP / 2.0)),
            column_gap: px(GAP / 2.0),
            ..default()
        })
        .with_children(|header| {
            header.spawn((
                marker,
                font.label(caption),
                Node {
                    flex_grow: 1.0,
                    ..default()
                },
            ));
            for &(text, width) in cells {
                header.spawn((
                    font.text(text, TEXT_SIZE, colors::SECONDARY_TEXT),
                    TextLayout::justify(Justify::Right),
                    Node {
                        width: px(width),
                        ..default()
                    },
                ));
            }
        });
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

/// Tints each row's icon in its thing's accent colour and frames it in its class's. The fill of
/// the focused row would wash both out: there a common thing's icon is in the text's ink, and
/// any other on a dark tile.
fn tint_row_icons(
    focus: Res<InputFocus>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    rows: Query<(Entity, &Children), (With<ui::MenuItem>, Without<ui::OwnHighlight>)>,
    mut icons: Query<(&IconNode, &mut ImageNode, &mut BackgroundColor), Without<DetailsIcon>>,
) {
    let livery = profiles.livery(player.0);
    for (row, children) in &rows {
        let focused = focus.get() == Some(row);
        for child in children {
            let Ok((&IconNode(icon), mut image, mut tile)) = icons.get_mut(*child) else {
                continue;
            };
            let (accent, class) = match icon {
                Icon::Thing(thing) => (accent_color(thing, livery), thing.rarity()),
                Icon::Silhouette(thing) => {
                    let class = thing.rarity();
                    (station_tab::silhouette_color(class), class)
                }
                Icon::Fabricator(_) => (colors::TEXT, Rarity::Common),
                Icon::Shield
                | Icon::Hull
                | Icon::NoItem
                | Icon::Clamp(_)
                | Icon::Signal(_)
                | Icon::Banked
                | Icon::Evac(_)
                | Icon::Cap(_) => continue,
            };
            let (color, tile_color) = match (focused, class) {
                (true, Rarity::Common) => (colors::TEXT_ON_HIGHLIGHT, Color::NONE),
                (true, Rarity::Rare | Rarity::Exotic | Rarity::Legendary) => {
                    (accent, colors::TEXT_ON_HIGHLIGHT)
                }
                (false, _) => (accent, Color::NONE),
            };
            tile.set_if_neq(BackgroundColor(tile_color));
            if image.color != color {
                image.color = color;
            }
        }
    }
}

/// A thing's icon and name in a row, in the colours of its class.
fn spawn_thing(row: &mut ChildSpawnerCommands, font: &UiFont, thing: Thing) {
    row.spawn((icon(thing), ui::thing_frame(thing.rarity())));
    row.spawn((
        row_name(font, &ui::thing_name(thing)),
        ui::RestingColor(colors::thing_name(thing.rarity())),
    ));
}

fn row_name(font: &UiFont, name: &str) -> impl Bundle {
    (
        font.text(name, TEXT_SIZE, colors::TEXT),
        TextLayout::no_wrap(),
        Node {
            flex_grow: 1.0,
            ..default()
        },
    )
}

/// A number cell of a row.
fn cell(font: &UiFont, text: &str, width: f32) -> impl Bundle {
    (
        font.text(text, TEXT_SIZE, colors::TEXT),
        TextLayout::justify(Justify::Right),
        Node {
            width: px(width),
            flex_shrink: 0.0,
            ..default()
        },
    )
}

/// A price in a row, with its unit.
fn price_cell(font: &UiFont, text: &str) -> impl Bundle {
    (
        font.text(text, TEXT_SIZE, colors::TEXT),
        TextLayout::justify(Justify::Right),
        Node {
            width: px(PRICE_WIDTH),
            flex_shrink: 0.0,
            ..default()
        },
    )
}

/// Tabs switch round with the shoulder buttons, on the base station.
fn switch_tab(
    switch: On<ui::SwitchTab>,
    state: Res<State<GameState>>,
    controls: Res<ControlsScreen>,
    mut tab: ResMut<Tab>,
) {
    // The controls screen has tabs of its own.
    if *state.get() != GameState::BaseStation || controls_screen::is_open(Some(controls)) {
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

/// A click on a button of the header leaves the focus where it is, instead of taking it away.
fn keep_focus(mut acquire: On<AcquireFocus>) {
    acquire.propagate(false);
}

/// Switches between two local players. Once joined, only the first plays.
fn switch_player(
    _: On<ui::SwitchPlayer>,
    state: Res<State<GameState>>,
    session: Res<net::Session>,
    roster: Res<Roster>,
    controls: Res<ControlsScreen>,
    mut player: ResMut<ShownPlayer>,
) {
    if *state.get() == GameState::BaseStation
        && !controls_screen::is_open(Some(controls))
        && *session == net::Session::Local
        && roster.local_count() > 1
    {
        player.0 = (player.0 + 1) % roster.local_count();
    }
}

fn show_clicked_player(
    activate: On<Activate>,
    buttons: Query<&PlayerButton>,
    mut player: ResMut<ShownPlayer>,
) {
    if let Ok(PlayerButton(clicked)) = buttons.get(activate.entity) {
        player.set_if_neq(ShownPlayer(*clicked));
    }
}

/// The open tab and the shown player are filled, with dark text; the others step back.
fn show_header_buttons(
    tab: Res<Tab>,
    player: Res<ShownPlayer>,
    mut buttons: Query<(
        AnyOf<(&TabButton, &PlayerButton)>,
        &Children,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    mut texts: Query<&mut TextColor>,
) {
    for ((tab_button, player_button), children, mut background, mut border) in &mut buttons {
        let open_tab = tab_button.filter(|button| button.0 == *tab);
        let shown_player = player_button.filter(|button| button.0 == player.0);
        let open_tab = open_tab.map(|_| colors::OPEN_TAB);
        let fill = open_tab.or(shown_player.map(|_| colors::EMPHASIS));
        let (fill, line, text) = match fill {
            Some(fill) => (fill, fill, colors::TEXT_ON_HIGHLIGHT),
            None => (Color::NONE, colors::LINE, colors::SECONDARY_TEXT),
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

/// Up from the top of a page there is nothing: from the top of a column, the automatic navigation
/// would find something higher up in another one. The tabs with lists see to that themselves.
fn block_way_up(
    tab: Res<Tab>,
    page: Single<&Children, With<Page>>,
    children: Query<&Children>,
    items: Query<(&ComputedNode, &UiGlobalTransform), Or<(With<ui::MenuItem>, With<TextInput>)>>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    match *tab {
        Tab::Loadout | Tab::Trade | Tab::Station => return,
        Tab::Match | Tab::Settings => {}
    }
    for column in page.iter() {
        // Those of a new page have no place yet.
        let in_column: Vec<(Entity, f32)> = children
            .iter_descendants_depth_first(column)
            .filter_map(|item| Some((item, items.get(item).ok()?)))
            .filter(|(_, (node, _))| !node.is_empty())
            .map(|(item, (_, transform))| (item, transform.translation.y))
            .collect();
        let top = in_column
            .iter()
            .map(|&(_, y)| y)
            .fold(f32::INFINITY, f32::min);
        for (item, _) in in_column.into_iter().filter(|&(_, y)| y < top + 1.0) {
            navigation.block_edge(item, CompassOctant::North);
        }
    }
}

/// Who plays here: one player by name, two as buttons that show their things.
fn show_players(
    mut commands: Commands,
    font: Res<UiFont>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    mut lists: Query<(Entity, &mut PlayerList)>,
) {
    let line = |(index, device): (usize, InputDevice)| {
        format!("{} {}", player_name(index), ui::device_name(device))
    };
    let lines: Vec<String> = match *session {
        net::Session::Local => roster.local_devices().enumerate().map(line).collect(),
        net::Session::Join { .. } => {
            let seat = own_seat(*session, &server_rosters, &local_ids);
            let name = seat.map_or("JOINING".into(), |(seat, _)| player_name(seat));
            vec![format!("{name} {}", ui::device_name(roster.first_device()))]
        }
    };
    for (entity, mut list) in &mut lists {
        if list.0 == lines {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|list| {
            if let [only] = &lines[..] {
                list.spawn(font.text(only.clone(), TEXT_SIZE, colors::EMPHASIS));
                return;
            }
            for (index, line) in lines.iter().enumerate() {
                list.spawn((PlayerButton(index), header_button(&font, line)))
                    .observe(show_clicked_player)
                    .observe(keep_focus);
            }
        });
        list.0 = lines.clone();
    }
}

/// Names what the buttons do, for the shown player's device: first the shortcuts of every tab,
/// which stay in place, then those for what has the focus. Buttons with a caption say it
/// themselves.
fn show_key_hints(
    focus: Res<InputFocus>,
    typing: ui::Typing,
    caps: ButtonCaps,
    roster: Res<Roster>,
    session: Res<net::Session>,
    player: Res<ShownPlayer>,
    loadout: loadout_tab::LoadoutView,
    (trades, station_rows): (Query<&trade_tab::Trade>, Query<&station_tab::StationRow>),
    (steppers, code_fields): (Query<&ui::Stepper>, Query<(), With<match_tab::CodeField>>),
    mut line: Single<&mut PromptText, With<KeyHintLine>>,
) {
    let device = shown_device(&roster, player.0);
    let hints_for = |focused: Entity| {
        if let Ok(trade) = trades.get(focused) {
            let profile = loadout.profiles.get(player.0).zip(loadout.draft());
            profile.map_or(Vec::new(), |(profile, draft)| trade.hints(profile, &draft))
        } else if let Ok(row) = station_rows.get(focused) {
            let profile = loadout.profiles.get(player.0).zip(loadout.draft());
            profile.map_or(Vec::new(), |(profile, draft)| row.hints(profile, &draft))
        } else if let Ok(stepper) = steppers.get(focused) {
            vec![stepper.hint()]
        } else if code_fields.contains(focused) {
            // The keyboard pastes with its own shortcut.
            match device {
                InputDevice::KeyboardMouse => Vec::new(),
                InputDevice::Gamepad(_) => vec![KeyHint::Confirm("PASTE")],
            }
        } else {
            loadout.hints()
        }
    };
    let has_other_player = *session == net::Session::Local && roster.local_count() > 1;
    let shortcuts = [
        Some(KeyHint::Tabs),
        has_other_player.then_some(KeyHint::SwitchPlayer),
    ];
    let shortcuts = shortcuts
        .into_iter()
        .flatten()
        .filter(|_| !typing.on(device));
    let unpick = loadout.has_pick().then_some(KeyHint::Back("UNPICK"));
    let hints = shortcuts
        .chain(focus.get().map_or(Vec::new(), hints_for))
        .chain(unpick);
    line.set_if_neq(hint_line(hints, device, &caps));
}

fn show_credits(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    mut credits: Query<&mut Text, (With<CreditsText>, Without<StashWorthText>)>,
    mut worths: Query<&mut Text, With<StashWorthText>>,
) {
    let stash = profiles.get(player.0).map(|profile| &profile.stash);
    for mut text in &mut credits {
        let shown = stash.map(|stash| format!("CREDITS {} CR", stash.credits()));
        ui::set_text(&mut text, shown.unwrap_or_default());
    }
    for mut text in &mut worths {
        let shown = stash.map(|stash| format!("STASH WORTH {} CR", stash.worth()));
        ui::set_text(&mut text, shown.unwrap_or_default());
    }
}

fn show_unreadable_profile(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    mut notices: Query<(&mut Text, &mut Node), With<UnreadableProfileText>>,
) {
    let notice = profiles.unreadable_notice(player.0);
    let display = match notice {
        Some(_) => Display::Flex,
        None => Display::None,
    };
    for (mut text, mut node) in &mut notices {
        ui::set_text(&mut text, notice.clone().unwrap_or_default());
        if node.display != display {
            node.display = display;
        }
    }
}

/// Describes what is focused: a thing, or what a setting means.
fn show_details(
    focus: Res<InputFocus>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    roster: Res<Roster>,
    caps: ButtonCaps,
    steering: Res<SteeringByDevice>,
    (graphics, render_scale): (Res<GraphicsMode>, Res<RenderScale>),
    (impact, rockets, mines, rigs, machines, sentries): (
        Res<ImpactConfig>,
        Res<RocketConfig>,
        Res<MineConfig>,
        Res<RigConfig>,
        Res<MachineConfig>,
        Res<SentryConfig>,
    ),
    tab: Res<Tab>,
    (things, descriptions): (Query<(&RowThing, Has<FreePart>)>, Query<&Description>),
    (preferences, rules): (Query<&Preference>, Query<&MatchRule>),
    mut details_icons: Query<(&mut IconNode, &mut ImageNode, &mut Node), With<DetailsIcon>>,
    mut lines: Query<(&DetailsText, &mut PromptText, &mut TextColor)>,
) {
    let focused = focus.get();
    let (thing, is_free) = focused
        .and_then(|focused| things.get(focused).ok())
        .map_or((None, false), |(RowThing(thing), is_free)| {
            (Some(*thing), is_free)
        });
    for (mut icon, mut image, mut node) in &mut details_icons {
        let display = match thing {
            // The tab has a larger drawing of it, and the cost needs the room.
            Some(_) if *tab == Tab::Station => Display::None,
            Some(thing) => {
                icon.set_if_neq(IconNode(Icon::Thing(thing)));
                let color = accent_color(thing, profiles.livery(player.0));
                if image.color != color {
                    image.color = color;
                }
                Display::Flex
            }
            None => Display::None,
        };
        if node.display != display {
            node.display = display;
        }
    }
    let description = focused.and_then(|focused| descriptions.get(focused).ok());
    let explanation = focused.and_then(|focused| {
        let preference = preferences.get(focused).ok();
        let rule = rules.get(focused).ok();
        preference
            .map(|preference| preference.explanation(*steering, *graphics, *render_scale, &caps))
            .or_else(|| rule.map(|rule| prompt![rule.explanation()]))
            .or_else(|| description.map(|description| prompt![description.text]))
    });
    let device = shown_device(&roster, player.0);
    let cap = |action| caps.action(device, action);
    let buttons = catalog::UseButtons {
        item: cap(ShipAction::ItemButton),
        fire: cap(ShipAction::Fire),
        swap_weapon: cap(ShipAction::SwapWeapon),
    };
    let credits = profiles
        .get(player.0)
        .map_or(0, |profile| profile.stash.credits());
    for (line, mut text, mut color) in &mut lines {
        if *line == DetailsText::Name {
            let name_color = match thing.map(Thing::rarity) {
                None | Some(Rarity::Common) => colors::EMPHASIS,
                Some(class) => colors::thing_name(class),
            };
            color.set_if_neq(TextColor(name_color));
        }
        let shown = match (thing, line) {
            (None, DetailsText::Description) => explanation.clone().unwrap_or_else(|| prompt!["WHAT YOU TAKE IN IS LOST IF YOUR SHIP IS. LEAVE ON A TRANSPORT TO KEEP IT AND WHAT YOU FOUND."]),
            (None, DetailsText::Name) => {
                prompt![description.map_or("", |description| description.name)]
            }
            (None, DetailsText::Usage | DetailsText::Facts) => PromptText::default(),
            (Some(thing), DetailsText::Name) if is_free => {
                prompt![format!("FREE {}", ui::thing_name(thing))]
            }
            (Some(thing), DetailsText::Name) => prompt![ui::thing_name(thing)],
            (Some(thing), DetailsText::Description) => prompt![catalog::description(thing, &rockets, &mines, &rigs)],
            // What it costs stands beside the details, which leaves no room for it.
            (Some(_), DetailsText::Usage) if *tab == Tab::Station => PromptText::default(),
            (Some(thing), DetailsText::Usage) => catalog::usage(thing, &buttons, &profiles.modules, &impact, &machines, &sentries),
            (Some(_), DetailsText::Facts) if is_free => {
                prompt!["COMES WITH EVERY SHIP: NEVER LOST, AND NOT FOR SALE"]
            }
            (Some(Thing::DamagedPart(part)), DetailsText::Facts) => {
                let (cost, sell) = (repair_cost(part), sell_price(Thing::DamagedPart(part)));
                let short = match cost > credits {
                    true => format!(", {} CR MORE THAN YOU HAVE", cost - credits),
                    false => String::new(),
                };
                let whole = sell_price(Thing::Module(part.module));
                prompt![format!("REPAIRED FOR {cost} CR{short}   SELLS FOR {sell} CR, WHOLE FOR {whole} CR")]
            }
            (Some(thing), DetailsText::Facts) if !is_for_sale(thing) => {
                prompt![format!("SELLS FOR {} CR ON TRADE, WHICH HAS NONE", sell_price(thing))]
            }
            (Some(thing), DetailsText::Facts) => {
                let (buy, sell) = (price(thing), sell_price(thing));
                let trade = match buy > credits {
                    _ if *tab != Tab::Trade => format!("SELLS FOR {sell} CR ON TRADE"),
                    true => format!(
                        "BUYS FOR {buy} CR, {} CR MORE THAN YOU HAVE, SELLS FOR {sell} CR",
                        buy - credits
                    ),
                    false => format!("BUYS FOR {buy} CR, SELLS FOR {sell} CR"),
                };
                // A module weighs more fitted than in a hold, and next to the ship's stats
                // that would look like a mistake.
                if *tab == Tab::Loadout && thing.as_module().is_some() {
                    prompt![trade]
                } else {
                    let weight = units::mass(kilograms(profiles.hold_config.grams(thing)));
                    prompt![trade, "   WEIGHS ", weight]
                }
            }
        };
        text.set_if_neq(shown);
    }
}

/// Says which of the local players would fly a ship with damaged parts, if any.
fn damage_warning(profiles: &Profiles, drafts: &LoadoutDrafts, players: usize) -> Option<String> {
    let damaged: Vec<(usize, usize)> = (0..players)
        .filter_map(|player| {
            let parts = drafts.get(player, profiles)?.damaged_parts().len();
            (parts > 0).then_some((player, parts))
        })
        .collect();
    match damaged[..] {
        [] => None,
        [(_, 1)] if players == 1 => Some("YOUR SHIP HAS A DAMAGED PART".into()),
        [(_, parts)] if players == 1 => Some(format!("YOUR SHIP HAS {parts} DAMAGED PARTS")),
        _ => {
            let names: Vec<String> = damaged
                .iter()
                .map(|&(player, _)| player_name(player))
                .collect();
            Some(format!("{}: SHIP HAS DAMAGED PARTS", names.join(", ")))
        }
    }
}

/// The local players whose ships can't fly yet.
fn grounded_players(
    profiles: &Profiles,
    drafts: &LoadoutDrafts,
    players: usize,
) -> Vec<GroundedPlayer> {
    let problems = |player| {
        let draft = drafts.get(player, profiles)?;
        let loadout = draft.loadout(&profiles.hold_config, &profiles.modules);
        Some(loadout.err().unwrap_or_default())
    };
    (0..players)
        .filter_map(|player| match problems(player) {
            Some(problems) if problems.is_empty() => None,
            problems => Some(GroundedPlayer {
                player,
                only_hold: problems == Some(vec![DraftProblem::HoldTooSmall]),
            }),
        })
        .collect()
}

struct GroundedPlayer {
    /// Their place among the local players.
    player: usize,
    /// The ship itself could fly, but its hold has no room for all it takes in.
    only_hold: bool,
}

/// What launching does and waits for. A local game launches once every ship flies; once joined, the button readies up while the server is in its lobby
/// (un-readying is always fine).
fn show_launch(
    mut commands: Commands,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    roster: Res<Roster>,
    settings: Res<MatchSettings>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<LoadoutDrafts>,
    server_rosters: Query<&ServerRoster>,
    server_matches: Query<&ServerMatch>,
    local_ids: Query<&LocalId>,
    buttons: Query<(Entity, &Children, Has<InteractionDisabled>), With<LaunchButton>>,
    mut texts: ParamSet<(
        Query<&mut Text, Without<PromptText>>,
        Query<(&LaunchText, &mut Text)>,
    )>,
) {
    let connection = Connection::of(*session, child.as_deref());
    let seat = own_seat(*session, &server_rosters, &local_ids);
    let readiness = seat.map(|(_, readiness)| readiness);
    let players = match *session {
        net::Session::Local => roster.local_count(),
        net::Session::Join { .. } => 1,
    };
    let grounded = grounded_players(&profiles, &drafts, players);
    let server_match = server_matches.single().ok();
    let (caption, enabled) = match (*session, readiness) {
        (net::Session::Local, _) => (
            "LAUNCH",
            connection == Connection::Local && grounded.is_empty(),
        ),
        (net::Session::Join { .. }, readiness) => {
            let in_lobby = matches!(
                server_match,
                Some(ServerMatch::Idle | ServerMatch::Countdown { .. })
            );
            match readiness {
                Some(Readiness::Ready) => ("NOT READY", in_lobby),
                Some(Readiness::NotReady) => ("READY", in_lobby && grounded.is_empty()),
                None => ("READY", false),
            }
        }
    };
    for (button, children, disabled) in &buttons {
        ui::enable(&mut commands, button, disabled, enabled);
        for child in children {
            if let Ok(mut text) = texts.p0().get_mut(*child) {
                ui::set_text(&mut text, caption);
            }
        }
    }

    let status = match (*session, server_match) {
        (net::Session::Local, _) if connection == Connection::StartingServer => {
            "STARTING THE SERVER...".into()
        }
        (net::Session::Join { .. }, None) => "JOINING...".into(),
        _ if !grounded.is_empty() => {
            let reason = match grounded.iter().all(|grounded| grounded.only_hold) {
                true => "HOLD TOO FULL TO FLY",
                false => "SHIP NOT READY TO FLY",
            };
            let names: Vec<String> = grounded
                .into_iter()
                .map(|grounded| player_name(grounded.player))
                .collect();
            match *session {
                net::Session::Local => format!("{}: {reason}", names.join(", ")),
                net::Session::Join { .. } => format!("YOUR {reason}"),
            }
        }
        (net::Session::Local, _) => damage_warning(&profiles, &drafts, players).unwrap_or_default(),
        (net::Session::Join { .. }, Some(server_match)) => {
            // Once ready, the player waits for the others.
            let undecided = readiness == Some(Readiness::NotReady);
            let warning = damage_warning(&profiles, &drafts, players).filter(|_| undecided);
            warning.unwrap_or_else(|| server_match_status(server_match, &server_rosters, seat))
        }
    };
    let ships = match_tab::ship_count(*session, &roster, &server_rosters);
    let summary = format!(
        "{}, {ships} SHIPS, {}",
        match connection {
            Connection::Local => "LOCAL",
            Connection::StartingServer | Connection::Hosting => "HOSTING",
            Connection::Joined => "JOINED",
        },
        ui::clock(settings.duration.as_secs_f64())
    );
    let draft = drafts.get(player.0, &profiles);
    let at_risk = draft.map_or(0, |draft| gear_price(&draft.gear()));
    for (line, mut text) in &mut texts.p1() {
        let shown = match line {
            LaunchText::Match => summary.clone(),
            LaunchText::AtRisk => match at_risk {
                0 => "NOTHING".into(),
                _ => format!("{at_risk} CR"),
            },
            LaunchText::Status => status.clone(),
        };
        ui::set_text(&mut text, shown);
    }
}

/// Asks the server to mark this game's player the other way. The server takes the loadout it
/// keeps for them once the match starts: their draft, which became it as soon as it could fly.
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

/// Starts a local game's match: takes the loadout each local player picked (their draft, which
/// became it as soon as it could fly) out of their stash and into the match settings, under
/// their ship's name. A game that joined readies up instead
/// ([`toggle_ready`]).
fn start_match(
    _: On<Activate>,
    mut commands: Commands,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    roster: Res<Roster>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    mut profiles: ResMut<LocalProfiles>,
    mut settings: ResMut<MatchSettings>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // Not while a server to join is starting: that would be a match without the others.
    if Connection::of(*session, child.as_deref()) != Connection::Local {
        return;
    }
    // Players come first in the roster.
    let local_ships = (0..roster.local_count()).map(player_name);
    settings.loadouts.clear();
    settings.ship_colors.clear();
    let mut taken = Vec::new();
    for ((index, local), ship) in profiles.0.iter_mut().enumerate().zip(local_ships) {
        let loadout = local.change(|profile| profile.take_loadout(&hold_config, &modules));
        settings.loadouts.insert(ship.clone(), loadout);
        settings
            .ship_colors
            .insert(ship.clone(), local.profile().ship_color);
        taken.push(TakenLoadout {
            profile: index,
            ship,
        });
    }
    commands.insert_resource(TakenLoadouts(taken));
    next_state.set(GameState::Match);
}

#[cfg(test)]
mod tests {
    use bevy::input_focus::{InputFocusPlugin, tab_navigation::acquire_focus_tab_index};
    use bevy::window::PrimaryWindow;

    use super::*;

    /// A click on a page's item takes the focus, one on the header leaves it there.
    #[test]
    fn a_click_on_the_header_leaves_the_focus() {
        let mut app = App::new();
        app.add_plugins(InputFocusPlugin)
            .add_observer(acquire_focus_tab_index);
        let world = app.world_mut();
        let window = world.spawn((Window::default(), PrimaryWindow)).id();
        let item = world.spawn(ui::MenuItem).id();
        let tab = world
            .spawn((TabButton(Tab::Trade), Button))
            .observe(keep_focus)
            .id();
        let caption = world.spawn((Text::new("TRADE"), ChildOf(tab))).id();
        for focused_entity in [item, caption, tab] {
            world.trigger(AcquireFocus {
                focused_entity,
                window,
            });
            world.flush();
            assert_eq!(world.resource::<InputFocus>().get(), Some(item));
        }
    }
}
