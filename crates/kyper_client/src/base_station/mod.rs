//! The base station, the first screen and the one around every match (`docs/PLAN.md` §11.8):
//! the local players fit their ships, pack their holds, trade, set the match up and launch.
//!
//! One panel that never moves: tabs on top, the open tab's page, and below it the details of
//! what is focused beside what launching does. The tabs:
//! - **Ship** ([`configurator`]): what is fitted, the options for each slot, how it flies.
//! - **Hold** ([`hold_tab`]): the items and spare weapons the ship takes in.
//! - **Trade** ([`trade_tab`]): the stash to sell from, and everything there is to buy.
//! - **Match** ([`match_tab`]): who plays, hosting and joining, the match's rules.
//! - **Settings** (`preferences`): steering, graphics and the controls.
//!
//! Fitting something the stash lacks buys it too, and the hold tab's rows have buttons to buy
//! and sell.
//!
//! A local player joins by pressing a button on their device ([`join_and_leave`]). With two,
//! the panel shows one player's ship and hold at a time ([`ShownPlayer`]). Each has their own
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
mod click;
mod configurator;
mod hold_tab;
mod match_tab;
mod profiles;
mod trade_tab;

use bevy::{
    input::InputSystems,
    input_focus::{
        FocusCause, InputFocus, InputFocusSystems, directional_navigation::DirectionalNavigationMap,
    },
    prelude::*,
    text::LineHeight,
    ui::InteractionDisabled,
    ui_widgets::{Activate, Button, TextInput},
};
use kyper_net::protocol::{
    LobbyChannel, ProfileRequest, Readiness, ServerMatch, ServerRoster, SetReadiness,
};
use kyper_profile::{gear_price, price, sell_price};
use kyper_sim::prelude::*;
use lightyear::prelude::{LocalId, MessageSender};

use crate::button_labels::ButtonLabels;
use crate::child_server::ChildServer;
use crate::graphics::GraphicsMode;
use crate::headline::{HeadlineSize, headline};
use crate::icons::{Icon, IconNode, accent_color};
use crate::input::{SteeringByDevice, spawn_listed_controls};
use crate::net::{own_seat, server_match_status};
use crate::preferences::{ControlList, Preference, spawn_preference_rows};
use crate::roster::{InputDevice, MAX_LOCAL_PLAYERS, Roster, RosterSlot};
use crate::ui::{self, DefaultFocus, GAP, TEXT_SIZE, UiFont, colors};
use crate::{GameState, net};
use configurator::{SpineDrafts, spawn_preview, spawn_ship_tab};
use match_tab::{Connection, MatchRule};
use profiles::LocalProfiles;
pub(crate) use profiles::{Profiles, ServerProfile};

pub fn plugin(app: &mut App) {
    app.add_plugins((
        configurator::plugin,
        hold_tab::plugin,
        trade_tab::plugin,
        match_tab::plugin,
    ))
    .init_resource::<Roster>()
    .init_resource::<LocalProfiles>()
    .init_resource::<Tab>()
    .init_resource::<ShownPlayer>()
    .add_observer(switch_tab)
    .add_observer(switch_player)
    .add_systems(
        OnEnter(GameState::BaseStation),
        (fit_loadouts, spawn_base_station).chain(),
    )
    .add_systems(
        PreUpdate,
        join_and_leave
            .run_if(in_state(GameState::BaseStation))
            .after(InputSystems)
            // So the key that joins doesn't also press the focused button.
            .before(InputFocusSystems::Dispatch),
    )
    .add_systems(Update, profiles::receive_own_profile)
    .configure_sets(
        Update,
        (PageSet::Open, PageSet::Fill, PageSet::Focus, PageSet::Show)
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
                show_tab_buttons,
                show_players,
                show_key_hints,
                show_credits,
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
    /// Everything shows its values, and the details of what is focused.
    Show,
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
/// it) and its hold takes. (Once joined, the server does.)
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

/// The base station's tabs.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    /// The ship and its weapon.
    #[default]
    Ship,
    /// What the ship takes in besides.
    Hold,
    /// Selling out of the stash and buying into it.
    Trade,
    /// Who plays, and by which rules.
    Match,
    /// Steering, graphics and the controls.
    Settings,
}

impl Tab {
    pub(crate) const ALL: [Tab; 5] = [Tab::Ship, Tab::Hold, Tab::Trade, Tab::Match, Tab::Settings];

    pub(crate) fn caption(self) -> &'static str {
        match self {
            Tab::Ship => "SHIP",
            Tab::Hold => "HOLD",
            Tab::Trade => "TRADE",
            Tab::Match => "MATCH",
            Tab::Settings => "SETTINGS",
        }
    }
}

/// The local player whose ship and hold show, by their place among the local players.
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
    devices: Vec<InputDevice>,
    session: net::Session,
    connection: Connection,
}

/// The page is new and takes the focus, once its rows are there.
#[derive(Component)]
struct AwaitsFocus;

/// The image the ship's preview renders into.
#[derive(Resource)]
struct PreviewImage(Handle<Image>);

/// The ship's actions the settings list, while they show.
#[derive(Component)]
struct ListedControls;

/// Switches to its tab when clicked.
#[derive(Component, Debug, Clone, Copy)]
struct TabButton(Tab);

/// Who plays on this machine, the shown player marked; respawned when it changes.
#[derive(Component, Default)]
struct PlayerList(Vec<PlayerLine>);

#[derive(Debug, Clone, PartialEq)]
struct PlayerLine {
    text: String,
    shown: bool,
}

/// Shows the local player at this place when clicked.
#[derive(Component)]
struct PlayerButton(usize);

/// Shows the shown player's credits.
#[derive(Component)]
struct CreditsText;

/// Shows what the shown player's stash is worth (`Stash::worth`), beside the credits.
#[derive(Component)]
struct StashWorthText;

/// Names buttons on the shown player's device, a line each.
#[derive(Component)]
struct KeyHints(Vec<KeyHint>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyHint {
    SwitchTab,
    /// Fit the focused option.
    Pick,
    SellSpare,
    /// Take more of the focused thing into the hold, or less.
    Take,
    BuyOne,
    SellOne,
    /// Sell all the stash can spare of the focused thing.
    SellAll,
    /// Sell one of the focused thing, with the button that buys on other rows.
    SellOnConfirm,
    /// From the trade tab's stash to what is for sale.
    ToGoods,
    /// And back.
    ToStash,
}

/// The thing a row lists, for its details.
#[derive(Component, Debug, Clone, Copy)]
struct RowThing(Thing);

#[derive(Component)]
struct DetailsIcon;

/// A line of the details of what is focused.
#[derive(Component, Debug, Clone, Copy)]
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
    /// What the shown player's ship and hold are worth.
    AtRisk,
    /// What the launch waits for.
    Status,
}

/// Starts a local game's match, or asks the server to mark this game's player ready or not.
#[derive(Component)]
struct LaunchButton;

const PANEL_WIDTH: f32 = 1100.0;
const PANEL_HEIGHT: f32 = 600.0;
const FOOTER_HEIGHT: f32 = 93.0;
const LAUNCH_WIDTH: f32 = 352.0;
/// Icons a little larger than the HUD's in the lists, to sit with the rows' text, and four
/// times the HUD's in the details.
const ICON_SIZE: f32 = 16.0;
const DETAILS_ICON_SIZE: f32 = 56.0;
/// A number cell of a list row: a count or a weight.
const CELL_WIDTH: f32 = 44.0;
/// A price cell of a list row, wide enough for `1125 CR` in a button.
const PRICE_WIDTH: f32 = 58.0;
const ARROW_WIDTH: f32 = 17.0;

fn spawn_base_station(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut drafts: ResMut<SpineDrafts>,
    font: Res<UiFont>,
) {
    drafts.clear();
    let preview = spawn_preview(&mut commands, &mut images);
    commands.insert_resource(PreviewImage(preview));
    let font = &*font;
    commands
        .spawn((
            Name::new("Base station"),
            DespawnOnExit(GameState::BaseStation),
            ui::screen(),
        ))
        .with_children(|screen| {
            let mut panel = screen.spawn(ui::panel(PANEL_WIDTH));
            panel
                .entry::<Node>()
                .and_modify(|mut node| node.height = px(PANEL_HEIGHT));
            panel.with_children(|panel| {
                spawn_header(panel, font);
                panel.spawn(ui::rule());
                panel.spawn((
                    Page::default(),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        min_height: px(0),
                        column_gap: px(GAP * 2.0),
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
                        spawn_details(footer, font);
                        spawn_launch(footer, font);
                    });
            });
        });
}

/// How tall the header's buttons are, and the line of its title ([`HeadlineSize::Header`]).
const HEADER_BUTTON_HEIGHT: f32 = 24.0;

fn spawn_header(panel: &mut ChildSpawnerCommands, font: &UiFont) {
    panel
        .spawn(Node {
            column_gap: px(GAP),
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|header| {
            header.spawn((
                headline("BASE STATION", HeadlineSize::Header, colors::TEXT),
                // So the row is no taller than the buttons.
                LineHeight::Px(HEADER_BUTTON_HEIGHT),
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
                            .observe(switch_to_clicked_tab);
                    }
                });
            header.spawn((
                KeyHints(vec![KeyHint::SwitchTab]),
                font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
            ));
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

/// A button of the header, for the mouse: other devices have buttons of their own for it.
fn header_button(font: &UiFont, caption: &str) -> impl Bundle {
    (
        Button,
        Node {
            height: px(HEADER_BUTTON_HEIGHT),
            padding: UiRect::horizontal(px(GAP)),
            border: UiRect::all(px(1)),
            align_items: AlignItems::Center,
            ..default()
        },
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
            margin: UiRect::right(px(-GAP * 1.5)),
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
                lines.spawn((line, font.text("", TEXT_SIZE, color)));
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
                .entry::<Node>()
                .and_modify(|mut node| node.margin = UiRect::top(auto()));
        });
}

/// Respawns the page when what it is for changes. Switching the tab or the player moves the
/// focus to its first row; when something else took the focused row away, Launch gets it.
fn open_page(
    mut commands: Commands,
    tab: Res<Tab>,
    mut player: ResMut<ShownPlayer>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    font: Res<UiFont>,
    preview: Res<PreviewImage>,
    page: Single<(Entity, &mut Page)>,
    listed_controls: Query<Entity, With<ListedControls>>,
    parents: Query<&ChildOf>,
    mut drafts: ResMut<SpineDrafts>,
    mut focus: ResMut<InputFocus>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    let devices: Vec<InputDevice> = roster.local_devices().collect();
    let last_player = match *session {
        net::Session::Local => devices.len().saturating_sub(1),
        net::Session::Join { .. } => 0,
    };
    let shown_player = player.0.min(last_player);
    player.set_if_neq(ShownPlayer(shown_player));
    let content = PageContent {
        tab: *tab,
        player: shown_player,
        devices,
        session: *session,
        connection: Connection::of(*session, child.as_deref()),
    };
    let (entity, mut page) = page.into_inner();
    if page.shown.as_ref() == Some(&content) {
        return;
    }
    if let Some(old) = &page.shown {
        // Others' profiles: their drafts start over.
        if (&old.devices, old.session) != (&content.devices, content.session) {
            drafts.clear();
        }
        let switched = (old.tab, old.player) != (content.tab, content.player);
        let had_focus = focus
            .get()
            .is_some_and(|focused| parents.iter_ancestors(focused).any(|up| up == entity));
        if switched {
            commands.entity(entity).insert(AwaitsFocus);
        } else if had_focus {
            focus.clear();
        }
    }
    commands.entity(entity).despawn_related::<Children>();
    // The page's own ways through it, by hand where the layout doesn't tell.
    navigation.clear();
    for controls in &listed_controls {
        commands.entity(controls).despawn();
    }
    let device = content.devices.get(content.player);
    let device = device.copied().unwrap_or(InputDevice::KeyboardMouse);
    if content.tab == Tab::Settings {
        spawn_listed_controls(&mut commands, device)
            .insert((ListedControls, DespawnOnExit(GameState::BaseStation)));
    }
    commands
        .entity(entity)
        .with_children(|page| match content.tab {
            Tab::Ship => spawn_ship_tab(page, &font, preview.0.clone()),
            Tab::Hold => hold_tab::spawn_hold_tab(page, &font),
            Tab::Trade => trade_tab::spawn_trade_tab(page, &font),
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
                });
                page.spawn(ControlList::bundle(device));
            }
        });
    page.shown = Some(content);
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
            let color = if focused {
                colors::TEXT_ON_HIGHLIGHT
            } else {
                accent_color(thing)
            };
            if image.color != color {
                image.color = color;
            }
        }
    }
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

/// A number cell of a row; `marker` marks it for whoever updates it.
fn cell(font: &UiFont, text: &str, marker: impl Bundle) -> impl Bundle {
    (
        marker,
        font.text(text, TEXT_SIZE, colors::TEXT),
        TextLayout::justify(Justify::Right),
        Node {
            width: px(CELL_WIDTH),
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

/// North switches between two local players. Once joined, only the first plays.
fn switch_player(
    _: On<ui::SwitchPlayer>,
    state: Res<State<GameState>>,
    session: Res<net::Session>,
    roster: Res<Roster>,
    mut player: ResMut<ShownPlayer>,
) {
    if *state.get() == GameState::BaseStation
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

/// The open tab is filled, with dark text; the others step back.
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
            (
                colors::OPEN_TAB,
                colors::OPEN_TAB,
                colors::TEXT_ON_HIGHLIGHT,
            )
        } else {
            (Color::NONE, colors::LINE, colors::SECONDARY_TEXT)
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

/// Who plays here: one player by name, two as buttons that show their ship and hold.
fn show_players(
    mut commands: Commands,
    font: Res<UiFont>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    shown_player: Res<ShownPlayer>,
    server_rosters: Query<&ServerRoster>,
    local_ids: Query<&LocalId>,
    labels: ButtonLabels,
    mut lists: Query<(Entity, &mut PlayerList)>,
) {
    let line = |(index, slot): (usize, InputDevice)| PlayerLine {
        text: format!("{} {}", player_name(index), ui::device_name(slot)),
        shown: index == shown_player.0,
    };
    let lines: Vec<PlayerLine> = match *session {
        net::Session::Local => roster.local_devices().enumerate().map(line).collect(),
        net::Session::Join { .. } => {
            let seat = own_seat(*session, &server_rosters, &local_ids);
            let name = seat.map_or("JOINING".into(), |(seat, _)| player_name(seat));
            vec![PlayerLine {
                text: match roster.local_devices().next() {
                    Some(device) => format!("{name} {}", ui::device_name(device)),
                    None => name,
                },
                shown: true,
            }]
        }
    };
    let lines = match lines.is_empty() {
        true => vec![PlayerLine {
            text: format!(
                "PRESS ENTER, CLICK OR {} TO PLAY",
                labels.connected(GamepadButton::South)
            ),
            shown: true,
        }],
        false => lines,
    };
    for (entity, mut list) in &mut lists {
        if list.0 == lines {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|list| {
            if let [only] = &lines[..] {
                list.spawn(font.text(only.text.clone(), TEXT_SIZE, colors::EMPHASIS));
                return;
            }
            // Either player's button for it does.
            list.spawn(font.text(
                format!(
                    "{} / {}",
                    ui::SWITCH_PLAYER_KEY,
                    labels.connected(ui::SWITCH_PLAYER_BUTTON)
                ),
                TEXT_SIZE,
                colors::SECONDARY_TEXT,
            ));
            for (index, line) in lines.iter().enumerate() {
                let (fill, text) = match line.shown {
                    true => (colors::EMPHASIS, colors::TEXT_ON_HIGHLIGHT),
                    false => (Color::NONE, colors::SECONDARY_TEXT),
                };
                list.spawn((
                    PlayerButton(index),
                    Button,
                    Node {
                        padding: UiRect::axes(px(GAP / 2.0), px(3)),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BorderColor::all(if line.shown {
                        colors::EMPHASIS
                    } else {
                        colors::LINE
                    }),
                    BackgroundColor(fill),
                    children![font.text(line.text.clone(), TEXT_SIZE, text)],
                ))
                .observe(show_clicked_player);
            }
        });
        list.0 = lines.clone();
    }
}

fn show_key_hints(
    labels: ButtonLabels,
    roster: Res<Roster>,
    player: Res<ShownPlayer>,
    mut hints: Query<(&KeyHints, &mut Text)>,
) {
    let device = roster.local_devices().nth(player.0);
    let label = |key, button| match device {
        Some(device) => labels.label(device, key, button),
        None => key,
    };
    let sell = label(ui::SELL_KEY, ui::SELL_BUTTON);
    for (KeyHints(hints), mut text) in &mut hints {
        let lines: Vec<String> = hints
            .iter()
            .map(|hint| match hint {
                KeyHint::SwitchTab => format!(
                    "{}/{}",
                    label(ui::PREVIOUS_TAB_KEY, ui::PREVIOUS_TAB_BUTTON),
                    label(ui::NEXT_TAB_KEY, ui::NEXT_TAB_BUTTON)
                ),
                KeyHint::Pick => format!(
                    "{}: FIT IT, BUYING WHAT YOU LACK",
                    label("ENTER", GamepadButton::South)
                ),
                KeyHint::SellSpare => format!("{sell}: SELL A SPARE"),
                KeyHint::Take => format!(
                    "LEFT: PUT ONE BACK   RIGHT: TAKE ONE FROM THE STASH\nCRYSTALS MOVE {} AT A TIME",
                    hold_tab::CRYSTALS_PER_STEP
                ),
                KeyHint::BuyOne => format!(
                    "{}: BUY ONE INTO THE STASH",
                    label("ENTER", GamepadButton::South)
                ),
                KeyHint::SellOne => format!("{sell}: SELL ONE"),
                KeyHint::SellAll => format!("{sell}: SELL ALL OF THEM"),
                KeyHint::SellOnConfirm => {
                    format!("{}: SELL ONE", label("ENTER", GamepadButton::South))
                }
                KeyHint::ToGoods => "RIGHT: TO WHAT IS FOR SALE".into(),
                KeyHint::ToStash => "LEFT: TO YOUR STASH".into(),
            })
            .collect();
        ui::set_text(&mut text, lines.join("\n"));
    }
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

/// Describes what is focused: a thing, or what a setting means.
fn show_details(
    focus: Res<InputFocus>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    roster: Res<Roster>,
    labels: ButtonLabels,
    steering: Res<SteeringByDevice>,
    graphics: Res<GraphicsMode>,
    impact: Res<ImpactConfig>,
    things: Query<&RowThing>,
    preferences: Query<&Preference>,
    rules: Query<&MatchRule>,
    mut details_icons: Query<(&mut IconNode, &mut ImageNode, &mut Node), With<DetailsIcon>>,
    mut lines: Query<(&DetailsText, &mut Text)>,
) {
    let focused = focus.get();
    let thing = focused
        .and_then(|focused| things.get(focused).ok())
        .map(|RowThing(thing)| *thing);
    for (mut icon, mut image, mut node) in &mut details_icons {
        let display = match thing {
            Some(thing) => {
                icon.set_if_neq(IconNode(Icon::Thing(thing)));
                let color = accent_color(thing);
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
    let explanation = focused.and_then(|focused| {
        let preference = preferences.get(focused).ok();
        let rule = rules.get(focused).ok();
        preference
            .map(|preference| preference.explanation(*steering, *graphics, &labels))
            .or_else(|| rule.map(|rule| rule.explanation().into()))
    });
    let device = roster.local_devices().nth(player.0);
    let label = |key, button| match device {
        Some(device) => labels.label(device, key, button),
        None => key,
    };
    let buttons = catalog::UseButtons {
        item: label("R", GamepadButton::RightTrigger),
        fire: label("LEFT CLICK", GamepadButton::RightTrigger2),
        swap_weapon: label("TAB", GamepadButton::North),
    };
    let credits = profiles
        .get(player.0)
        .map_or(0, |profile| profile.stash.credits());
    for (line, mut text) in &mut lines {
        let shown = match (thing, line) {
            (None, DetailsText::Description) => explanation
                .as_deref()
                .unwrap_or("WHAT YOU TAKE IN IS LOST IF YOUR SHIP IS. LEAVE ON A TRANSPORT TO KEEP IT AND WHAT YOU FOUND.")
                .to_string(),
            (None, DetailsText::Name | DetailsText::Usage | DetailsText::Facts) => String::new(),
            (Some(thing), DetailsText::Name) => ui::thing_name(thing).to_string(),
            (Some(thing), DetailsText::Description) => catalog::description(thing).to_string(),
            (Some(thing), DetailsText::Usage) => catalog::usage(thing, &buttons, &profiles.modules, &impact),
            (Some(thing), DetailsText::Facts) => {
                let (buy, sell) = (price(thing), sell_price(thing));
                let trade = match buy > credits {
                    true => format!(
                        "BUYS FOR {buy} CR, {} CR MORE THAN YOU HAVE, SELLS FOR {sell} CR",
                        buy - credits
                    ),
                    false => format!("BUYS FOR {buy} CR, SELLS FOR {sell} CR"),
                };
                let kilograms = profiles.hold_config.grams(thing) as f32 / 1000.0;
                format!("{trade}   WEIGHS {kilograms:.2} KG")
            }
        };
        ui::set_text(&mut text, shown);
    }
}

/// Which local players' ships can't fly yet, by their place among the local players.
fn grounded_players(profiles: &Profiles, drafts: &SpineDrafts, players: usize) -> Vec<usize> {
    (0..players)
        .filter(|&player| {
            profiles
                .get(player)
                .is_none_or(|profile| drafts.loadout(player, profile).is_none())
        })
        .collect()
}

/// What launching does and waits for. A local game launches once someone plays and every
/// ship flies; once joined, the button readies up while the server is in its lobby
/// (un-readying is always fine).
fn show_launch(
    mut commands: Commands,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    roster: Res<Roster>,
    settings: Res<MatchSettings>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<SpineDrafts>,
    server_rosters: Query<&ServerRoster>,
    server_matches: Query<&ServerMatch>,
    local_ids: Query<&LocalId>,
    buttons: Query<(Entity, &Children, Has<InteractionDisabled>), With<LaunchButton>>,
    mut texts: ParamSet<(Query<&mut Text>, Query<(&LaunchText, &mut Text)>)>,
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
            connection == Connection::Local && players > 0 && grounded.is_empty(),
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
        _ if players > 0 && !grounded.is_empty() => {
            let names: Vec<String> = grounded.into_iter().map(player_name).collect();
            match *session {
                net::Session::Local => format!("{}: SHIP NOT READY TO FLY", names.join(", ")),
                net::Session::Join { .. } => "YOUR SHIP IS NOT READY TO FLY".into(),
            }
        }
        (net::Session::Local, _) => String::new(),
        (net::Session::Join { .. }, Some(server_match)) => {
            server_match_status(server_match, &server_rosters, seat)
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
    let at_risk = profiles.get(player.0).map_or(0, |profile| {
        let loadout = drafts.loadout(player.0, profile);
        gear_price(&loadout.as_ref().unwrap_or(&profile.loadout).gear())
    });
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

/// Asks the server to mark this game's player the other way. The server takes the loadout
/// it keeps for them once the match starts: the ship they drafted, which what they bought
/// since may have completed.
fn toggle_ready(
    _: On<Activate>,
    session: Res<net::Session>,
    mut profiles: Profiles,
    drafts: Res<SpineDrafts>,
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
    let completed = profiles.get(0).and_then(|profile| {
        let loadout = drafts.loadout(0, profile)?;
        (loadout != profile.loadout).then_some(ProfileRequest::SetLoadout(loadout))
    });
    if readiness == Readiness::NotReady
        && let Some(request) = completed
    {
        profiles.change(0, [request]);
    }
    if let Ok(mut sender) = senders.get_mut(client) {
        sender.send::<LobbyChannel>(SetReadiness(readiness.toggled()));
    }
}

/// Starts a local game's match: takes the loadout each local player picked, with the ship they
/// drafted (which what they bought since may have completed), out of their stash and into the
/// match settings, under their ship's name. A game that joined readies up instead
/// ([`toggle_ready`]).
fn start_match(
    _: On<Activate>,
    mut commands: Commands,
    session: Res<net::Session>,
    child: Option<Res<ChildServer>>,
    roster: Res<Roster>,
    hold_config: Res<HoldConfig>,
    modules: Res<ModuleConfig>,
    drafts: Res<SpineDrafts>,
    mut profiles: ResMut<LocalProfiles>,
    mut settings: ResMut<MatchSettings>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // Not while a server to join is starting: that would be a match without the others.
    if Connection::of(*session, child.as_deref()) != Connection::Local || roster.local_count() == 0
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
        if let Some(loadout) = drafts.loadout(index, &local.profile) {
            local.profile.loadout = loadout;
        }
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

/// The keys and buttons that make a device the first player's, besides a click: all that
/// menus answer to, so whatever is pressed first works.
const FIRST_JOIN_KEYS: [KeyCode; 12] = [
    KeyCode::Enter,
    KeyCode::Space,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::KeyW,
    KeyCode::KeyA,
    KeyCode::KeyS,
    KeyCode::KeyD,
    KeyCode::KeyQ,
    KeyCode::KeyE,
];
const FIRST_JOIN_BUTTONS: [GamepadButton; 9] = [
    GamepadButton::South,
    GamepadButton::Start,
    GamepadButton::DPadUp,
    GamepadButton::DPadDown,
    GamepadButton::DPadLeft,
    GamepadButton::DPadRight,
    GamepadButton::LeftTrigger,
    GamepadButton::RightTrigger,
    GamepadButton::East,
];

/// The first device used is the first player's. A second player joins a local game with Enter,
/// Space, South or Start on another device, and with two, either leaves with Escape or East.
/// Disconnected gamepads leave by themselves.
fn join_and_leave(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    gamepads: Query<(Entity, &Gamepad)>,
    session: Res<net::Session>,
    text_inputs: Query<(), With<TextInput>>,
    mut roster: ResMut<Roster>,
    mut focus: ResMut<InputFocus>,
) {
    // Read-only first, so the roster only reports a change when there is one.
    let gone: Vec<InputDevice> = roster
        .local_devices()
        .filter(|device| match device {
            InputDevice::KeyboardMouse => false,
            InputDevice::Gamepad(entity) => !gamepads.contains(*entity),
        })
        .collect();
    for device in gone {
        roster.leave(device);
    }

    if roster.local_count() == 0 {
        let key = keys.any_just_pressed(FIRST_JOIN_KEYS);
        let pad = gamepads
            .iter()
            .find(|(_, gamepad)| gamepad.any_just_pressed(FIRST_JOIN_BUTTONS));
        if key || mouse.just_pressed(MouseButton::Left) {
            roster.join(InputDevice::KeyboardMouse);
            // The key that joined must not also press the focused button; a click may.
            if key {
                focus.clear();
            }
        } else if let Some((pad, _)) = pad {
            roster.join(InputDevice::Gamepad(pad));
        }
        return;
    }

    let typing = focus
        .get()
        .is_some_and(|focused| text_inputs.contains(focused));
    if roster.local_count() < MAX_LOCAL_PLAYERS && *session == net::Session::Local {
        let key = !typing && keys.any_just_pressed([KeyCode::Enter, KeyCode::Space]);
        let pads = gamepads.iter().filter(|(_, gamepad)| {
            gamepad.any_just_pressed([GamepadButton::South, GamepadButton::Start])
        });
        let second = key
            .then_some(InputDevice::KeyboardMouse)
            .into_iter()
            .chain(pads.map(|(pad, _)| InputDevice::Gamepad(pad)))
            .find(|&device| !roster.contains(device));
        if let Some(device) = second {
            roster.join(device);
            if device == InputDevice::KeyboardMouse {
                focus.clear();
            }
        }
    } else if roster.local_count() > 1 {
        let key = !typing && keys.just_pressed(KeyCode::Escape);
        let pads = gamepads
            .iter()
            .filter(|(_, gamepad)| gamepad.just_pressed(GamepadButton::East));
        let leaving = key
            .then_some(InputDevice::KeyboardMouse)
            .into_iter()
            .chain(pads.map(|(pad, _)| InputDevice::Gamepad(pad)))
            .find(|&device| roster.contains(device));
        if let Some(device) = leaving {
            roster.leave(device);
        }
    }
}
