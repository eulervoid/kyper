//! The station tab: what the player's station can make (`docs/PLAN.md` §12.4). On the left the
//! fabricators, to build and raise, and the data cores of the stash, to decode. In the middle every
//! thing the fabricator last focused makes, known or not. On the right a drawing of what has the
//! focus, over what it would do for the ship or what a fabricator's next level brings. What the
//! focused row costs stands in the panel's footer ([`cost_sheet`]), beside its details.
//!
//! All of it is done at once. The tab sees from the profile that something was done ([`StationNews`]),
//! so it is the same for a game that joined a server, whose profile changes a moment later. The
//! drawing is then printed line by line, with a sound (`crate::audio`).
//!
//! A blueprint the player doesn't have shows as its class and a silhouette, never by name.

use bevy::{
    ecs::system::SystemParam,
    input_focus::{FocusCause, InputFocus, directional_navigation::DirectionalNavigationMap},
    math::CompassOctant,
    prelude::*,
    ui::{InteractionDisabled, Pressed},
    ui_widgets::Activate,
};
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{
    Cost, FabricatorKind, FabricatorLevel, Profile, Recipe, Source, fabricator_cost, source,
    things_with_recipe,
};
use kyper_sim::prelude::*;

use super::fitting_stats::spawn_fitting_stats;
use super::loadout_draft::{LoadoutDraft, LoadoutDrafts};
use super::profiles::Profiles;
use super::{
    CELL_WIDTH, Description, ICON_SIZE, LaunchButton, PageSet, RowThing, ShownPlayer, catalog,
    cell, list, row_name, spawn_list_header, spawn_thing,
};
use crate::icons::{Icon, IconNode, accent_color};
use crate::key_hints::KeyHint;
use crate::scroll_list::{
    DOWN_TO_RULE, ListedRows, SCROLLBAR_SPACE, ScrollList, lead, spawn_scroll_list,
};
use crate::ui::{self, GAP, RowButton, TEXT_SIZE, UiFont, colors};

pub(super) fn plugin(app: &mut App) {
    app.add_message::<StationNews>()
        .add_systems(
            Update,
            (
                (notice_news, show_focused_fabricator, fill_recipes)
                    .chain()
                    .in_set(PageSet::Fill),
                link_lists.in_set(PageSet::Link),
                (
                    show_rows,
                    enable_buttons,
                    fill_outlook,
                    show_cost,
                    show_stats,
                    (show_drawing, print_drawing).chain(),
                )
                    .in_set(PageSet::Show),
            ),
        )
        .add_observer(act);
}

/// Something the shown player's station just did.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StationNews {
    Made(Thing),
    /// A data core taught this blueprint.
    Decoded(Thing),
    FabricatorRaised(FabricatorKind, FabricatorLevel),
}

impl StationNews {
    /// What changed between two states of a profile that nothing but this tab changes meanwhile.
    fn between(before: &Profile, after: &Profile) -> Option<Self> {
        let raised = FabricatorKind::ALL.into_iter().find_map(|kind| {
            let level = after.station.fabricator(kind)?;
            (before.station.fabricator(kind) != Some(level))
                .then_some(Self::FabricatorRaised(kind, level))
        });
        let decoded = || {
            things_with_recipe()
                .find(|&thing| after.station.knows(thing) && !before.station.knows(thing))
                .map(Self::Decoded)
        };
        let made = || {
            things_with_recipe()
                .find(|&thing| after.stash.count(thing) > before.stash.count(thing))
                .map(Self::Made)
        };
        raised.or_else(decoded).or_else(made)
    }

    fn drawing(self) -> Drawing {
        match self {
            StationNews::Made(thing) | StationNews::Decoded(thing) => Drawing::Thing(thing),
            StationNews::FabricatorRaised(kind, _) => Drawing::Fabricator(kind),
        }
    }
}

/// A row of the tab, and what its button and Enter or confirm on it do for the shown player, if
/// they can ([`StationRow::requests`]): build or raise the fabricator, make the thing, decode a
/// data core of the class.
#[derive(Component, Event, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StationRow {
    Fabricator(FabricatorKind),
    Recipe(Thing),
    DataCore(Rarity),
}

impl StationRow {
    /// The changes to `profile` this makes; none if it can't. What the player's `draft` takes is
    /// not used up.
    fn requests(self, profile: &Profile, draft: &LoadoutDraft) -> Vec<ProfileRequest> {
        let station = &profile.station;
        let paid = |cost: Cost, request| {
            if !lacking(&cost, profile, draft).is_empty() {
                Vec::new()
            } else if profile.can_pay(&cost) {
                vec![request]
            } else {
                // The draft can't fly yet, and what it no longer takes still belongs to the ship
                // that last could: that one is given up.
                let free_ship = Box::new(draft.with_free_ship());
                vec![ProfileRequest::SetLoadout(free_ship), request]
            }
        };
        match self {
            StationRow::Fabricator(kind) => {
                match FabricatorLevel::after(station.fabricator(kind)) {
                    Some(level) => paid(
                        fabricator_cost(kind, level),
                        ProfileRequest::RaiseFabricator { kind, level },
                    ),
                    None => Vec::new(),
                }
            }
            StationRow::Recipe(thing) => match station.usable_recipe(thing) {
                Some(recipe) => paid(recipe.cost, ProfileRequest::Make(thing)),
                None => Vec::new(),
            },
            StationRow::DataCore(class) => {
                let has_core = profile.spare_count(data_core(class)) > 0;
                let can_teach = station.unknown_things(class).next().is_some();
                match has_core && can_teach {
                    true => vec![ProfileRequest::DecodeDataCore(class)],
                    false => Vec::new(),
                }
            }
        }
    }

    fn action(self, profile: &Profile) -> &'static str {
        match self {
            StationRow::Fabricator(kind) => match profile.station.fabricator(kind) {
                None => "BUILD",
                Some(_) => "RAISE",
            },
            StationRow::Recipe(_) => "MAKE",
            StationRow::DataCore(_) => "DECODE",
        }
    }

    /// What the buttons do on it; nothing if it can't be done.
    pub(super) fn hints(self, profile: &Profile, draft: &LoadoutDraft) -> Vec<KeyHint> {
        match self.requests(profile, draft).is_empty() {
            true => Vec::new(),
            false => vec![KeyHint::Confirm(self.action(profile))],
        }
    }

    /// The thing the row is about, if the player may know it.
    pub(super) fn known_recipe(self, profile: &Profile) -> Option<Thing> {
        match self {
            StationRow::Recipe(thing) => profile.station.knows(thing).then_some(thing),
            StationRow::Fabricator(_) | StationRow::DataCore(_) => None,
        }
    }
}

fn data_core(class: Rarity) -> Thing {
    Thing::Valuable(Valuable::DataCore(class))
}

/// The classes there are data cores of.
const DATA_CORE_CLASSES: [Rarity; 3] = [Rarity::Rare, Rarity::Exotic, Rarity::Legendary];

fn recipe(thing: Thing) -> Option<Recipe> {
    match source(thing) {
        Source::Made(recipe) => Some(recipe),
        Source::Bought | Source::FoundOnly => None,
    }
}

/// One thing a cost takes, against what the player can spend of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CostPart {
    /// `None` for the credits.
    thing: Option<Thing>,
    owned: u64,
    needed: u64,
}

impl CostPart {
    fn missing(self) -> u64 {
        self.needed.saturating_sub(self.owned)
    }
}

fn cost_parts(cost: &Cost, profile: &Profile, draft: &LoadoutDraft) -> Vec<CostPart> {
    let credits = CostPart {
        thing: None,
        owned: profile.stash.credits(),
        needed: cost.credits,
    };
    let gear = cost.gear();
    let things = gear.entries().map(|(thing, count)| CostPart {
        thing: Some(thing),
        owned: draft.spare_count(&profile.stash, thing).into(),
        needed: count.into(),
    });
    [credits].into_iter().chain(things).collect()
}

fn lacking(cost: &Cost, profile: &Profile, draft: &LoadoutDraft) -> Vec<CostPart> {
    let mut parts = cost_parts(cost, profile, draft);
    parts.retain(|part| part.missing() > 0);
    parts
}

/// Everything `kind` makes: by kind of thing and price, as on the other tabs.
fn things_made_by(kind: FabricatorKind) -> Vec<Thing> {
    catalog::things_by_kind_and_price()
        .into_iter()
        .filter(|&thing| recipe(thing).is_some_and(|recipe| recipe.fabricator == kind))
        .collect()
}

fn fabricator_name(kind: FabricatorKind) -> &'static str {
    match kind {
        FabricatorKind::ShipParts => "SHIP PARTS",
        FabricatorKind::Weapons => "WEAPONS",
        FabricatorKind::Equipment => "EQUIPMENT",
    }
}

fn level_name(level: FabricatorLevel) -> &'static str {
    match level {
        FabricatorLevel::One => "LEVEL 1",
        FabricatorLevel::Two => "LEVEL 2",
        FabricatorLevel::Three => "LEVEL 3",
    }
}

fn unknown_blueprint_name(class: Rarity) -> &'static str {
    match class {
        Rarity::Common => "COMMON BLUEPRINT",
        Rarity::Rare => "RARE BLUEPRINT",
        Rarity::Exotic => "EXOTIC BLUEPRINT",
        Rarity::Legendary => "LEGENDARY BLUEPRINT",
    }
}

/// The rows of the fabricators and the data cores.
#[derive(Component)]
struct LeftRows;

/// The scrolling rows of what a fabricator makes.
#[derive(Component)]
struct RecipeList {
    /// The one last focused.
    fabricator: FabricatorKind,
    /// The things the rows are for and whether each is known; respawned when it changes. `None`
    /// before the profile is there.
    rows: Option<Vec<(Thing, bool)>>,
}

#[derive(Component)]
struct RecipeCaption;

/// The number or level a row shows.
#[derive(Component)]
struct RowValue(StationRow);

/// What a fabricator's next level makes, what a data core can teach. Nothing for a thing: the
/// details say what it does.
#[derive(Component, Default)]
struct OutlookSheet {
    /// Respawned when they change.
    lines: Vec<OutlookLine>,
}

#[derive(Debug, Clone, PartialEq)]
enum OutlookLine {
    Caption(String),
    /// A thing whose blueprint is known, or not.
    Blueprint {
        thing: Thing,
        known: bool,
    },
    Note(String),
}

/// What the focused row costs, in the footer; hidden if it costs nothing.
#[derive(Component, Default)]
pub(super) struct CostSheet {
    /// Respawned when it changes.
    shown: Option<RowCost>,
}

/// What the action of a row costs.
#[derive(Debug, Clone, PartialEq)]
struct RowCost {
    caption: String,
    parts: Vec<CostPart>,
    /// The fabricator it takes, if the player hasn't got it.
    refusal: Option<String>,
}

/// What the ship would be with the focused module; shown for modules only.
#[derive(Component)]
struct StatsColumn;

/// What the drawing shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawing {
    Fabricator(FabricatorKind),
    Thing(Thing),
    /// A silhouette.
    Unknown(Thing),
}

/// The drawing of what has the focus, or of what was just made, decoded or raised until the focus
/// moves on.
#[derive(Component, Default)]
struct DrawingBoard {
    /// The profile as last seen, to notice what changed.
    profile: Option<Profile>,
    news: Option<PrintedNews>,
}

struct PrintedNews {
    news: StationNews,
    /// What had the focus.
    focus: Option<Entity>,
    age_secs: f32,
}

/// The finished drawing, uncovered from below as it is printed, or its silhouette behind it.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum DrawingLayer {
    Finished,
    Silhouette,
}

/// Uncovers the drawing.
#[derive(Component)]
struct PrintedArea;

/// The bright line the drawing is printed at.
#[derive(Component)]
struct PrintHead;

#[derive(Component, Clone, Copy)]
enum DrawingText {
    Name,
    /// What it is, or what just happened.
    Note,
}

const SIDE_WIDTH: f32 = 290.0;
const ACTION_WIDTH: f32 = 52.0;
const LEVEL_WIDTH: f32 = 64.0;
/// Wide enough for `ELECTRONICS`, `10000 / 450` and `450 SHORT`, with a gap between them.
const COST_WIDTH: f32 = 283.0;
const SHORT_WIDTH: f32 = 72.0;
const DRAWING_SIZE: f32 = 84.0;
/// How long (s) a drawing takes to print.
const PRINT_SECS: f32 = 0.7;

pub(super) fn spawn_station_tab(page: &mut ChildSpawnerCommands, font: &UiFont) {
    let side_column = || Node {
        width: px(SIDE_WIDTH),
        flex_shrink: 0.0,
        row_gap: px(GAP),
        ..list()
    };
    // They always fit; the marker leads the focus through them.
    page.spawn((
        LeftRows,
        ScrollList,
        Node {
            row_gap: px(0),
            ..side_column()
        },
    ))
    .with_children(|rows| {
        let gap = |height| Node {
            height: px(height),
            flex_shrink: 0.0,
            ..default()
        };
        spawn_list_header(rows, font, "Fabricators", (), &[("", ACTION_WIDTH)]);
        rows.spawn(gap(GAP / 2.0));
        for kind in FabricatorKind::ALL {
            spawn_fabricator(rows, font, kind);
        }
        rows.spawn(gap(GAP));
        let cells = [("COUNT", CELL_WIDTH), ("", ACTION_WIDTH)];
        spawn_list_header(rows, font, "Data cores", (), &cells);
        rows.spawn(gap(GAP / 2.0));
        for class in DATA_CORE_CLASSES {
            spawn_data_core(rows, font, class);
        }
    });
    page.spawn(Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        row_gap: px(GAP / 2.0),
        margin: DOWN_TO_RULE,
        ..list()
    })
    .with_children(|column| {
        column
            .spawn(Node {
                padding: UiRect::right(px(SCROLLBAR_SPACE)),
                ..list()
            })
            .with_children(|header| {
                let cells = [("STASH", CELL_WIDTH), ("", ACTION_WIDTH)];
                spawn_list_header(header, font, "", RecipeCaption, &cells);
            });
        spawn_scroll_list(
            column,
            RecipeList {
                fabricator: FabricatorKind::ShipParts,
                rows: None,
            },
        );
    });
    page.spawn(side_column()).with_children(|right| {
        spawn_drawing_board(right, font);
        right
            .spawn((
                StatsColumn,
                Node {
                    row_gap: px(3),
                    display: Display::None,
                    ..list()
                },
            ))
            .with_children(|stats| {
                stats.spawn((
                    font.label("Your ship with it"),
                    Node {
                        margin: UiRect::bottom(px(2)),
                        ..default()
                    },
                ));
                spawn_fitting_stats(stats, font);
            });
        right.spawn((OutlookSheet::default(), list()));
    });
}

/// Between the details and what launching does: a table behind a rule, without the icons of the
/// rows there are to choose from.
pub(super) fn cost_sheet() -> impl Bundle {
    (
        CostSheet::default(),
        Node {
            width: px(COST_WIDTH),
            flex_shrink: 0.0,
            // The panel's columns stand further apart than the cost needs.
            margin: UiRect::horizontal(px(-GAP)),
            padding: UiRect::left(px(GAP)),
            border: UiRect::left(px(1)),
            display: Display::None,
            ..list()
        },
        BorderColor::all(colors::LINE),
    )
}

fn row_node() -> Node {
    Node {
        padding: UiRect::axes(px(GAP / 2.0), px(1)),
        column_gap: px(GAP / 2.0),
        align_items: AlignItems::Center,
        flex_shrink: 0.0,
        ..default()
    }
}

fn icon_node() -> Node {
    Node {
        width: px(ICON_SIZE),
        height: px(ICON_SIZE),
        flex_shrink: 0.0,
        ..default()
    }
}

fn spawn_fabricator(rows: &mut ChildSpawnerCommands, font: &UiFont, kind: FabricatorKind) {
    let row = StationRow::Fabricator(kind);
    let description = Description {
        name: match kind {
            FabricatorKind::ShipParts => "SHIP PARTS FABRICATOR",
            FabricatorKind::Weapons => "WEAPONS FABRICATOR",
            FabricatorKind::Equipment => "EQUIPMENT FABRICATOR",
        },
        text: "MAKES WHAT YOU HAVE THE BLUEPRINT OF. LEVEL 1 MAKES COMMON AND RARE THINGS, LEVEL 2 EXOTIC ONES, LEVEL 3 LEGENDARY ONES. YOUR STATION IS NEVER LOST.",
    };
    rows.spawn((row, description, ui::MenuItem, row_node()))
        .observe(act_on_confirm)
        .with_children(|cells| {
            cells.spawn((IconNode(Icon::Fabricator(kind)), icon_node()));
            cells.spawn(row_name(font, fabricator_name(kind)));
            cells.spawn((RowValue(row), cell(font, "", LEVEL_WIDTH)));
            spawn_button(cells, font);
        });
}

fn spawn_data_core(rows: &mut ChildSpawnerCommands, font: &UiFont, class: Rarity) {
    let row = StationRow::DataCore(class);
    let thing = data_core(class);
    rows.spawn((row, RowThing(thing), ui::MenuItem, row_node()))
        .observe(act_on_confirm)
        .with_children(|cells| {
            spawn_thing(cells, font, thing);
            cells.spawn((RowValue(row), cell(font, "", CELL_WIDTH)));
            spawn_button(cells, font);
        });
}

fn spawn_recipe(
    rows: &mut ChildSpawnerCommands,
    font: &UiFont,
    thing: Thing,
    known: bool,
) -> Entity {
    let row = StationRow::Recipe(thing);
    let mut entity = rows.spawn((row, ui::MenuItem, row_node()));
    entity.observe(act_on_confirm);
    if known {
        entity.insert(RowThing(thing)).with_children(|cells| {
            spawn_thing(cells, font, thing);
            cells.spawn((RowValue(row), cell(font, "", CELL_WIDTH)));
            spawn_button(cells, font);
        });
    } else {
        let class = thing.rarity();
        let description = Description {
            name: unknown_blueprint_name(class),
            text: "YOU DON'T KNOW HOW TO MAKE THIS YET. BRING ONE OUT OF A MATCH, OR DECODE A DATA CORE OF ITS CLASS, WHICH TEACHES A RANDOM BLUEPRINT.",
        };
        entity
            .insert(description)
            .with_children(|cells| spawn_unknown(cells, font, thing));
    }
    entity.id()
}

/// The silhouette and the class of a thing the player has no blueprint of.
fn spawn_unknown(cells: &mut ChildSpawnerCommands, font: &UiFont, thing: Thing) {
    let class = thing.rarity();
    cells.spawn((
        IconNode(Icon::Silhouette(thing)),
        ImageNode::default().with_color(silhouette_color(class)),
        icon_node(),
        ui::thing_frame(class),
    ));
    let color = silhouette_color(class);
    cells
        .spawn((
            row_name(font, unknown_blueprint_name(class)),
            ui::RestingColor(color),
        ))
        .insert(TextColor(color));
    cells.spawn((
        font.text("UNKNOWN", TEXT_SIZE, colors::SECONDARY_TEXT),
        ui::RestingColor(colors::SECONDARY_TEXT),
    ));
}

/// Fainter than a known thing of the class.
pub(super) fn silhouette_color(class: Rarity) -> Color {
    colors::thing_name(class).with_alpha(0.6)
}

fn spawn_button(cells: &mut ChildSpawnerCommands, font: &UiFont) {
    cells
        .spawn((
            RowButton,
            Node {
                width: px(ACTION_WIDTH),
                height: px(ICON_SIZE),
                flex_shrink: 0.0,
                border: UiRect::all(px(1)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            children![font.text("", TEXT_SIZE, colors::TEXT)],
        ))
        .observe(act_on_click);
}

fn spawn_drawing_board(column: &mut ChildSpawnerCommands, font: &UiFont) {
    let drawing = |layer| {
        (
            layer,
            IconNode(Icon::NoItem),
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                bottom: px(0),
                width: px(DRAWING_SIZE),
                height: px(DRAWING_SIZE),
                ..default()
            },
        )
    };
    column
        .spawn((
            DrawingBoard::default(),
            Node {
                column_gap: px(GAP),
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .with_children(|board| {
            board
                .spawn((
                    Node {
                        width: px(DRAWING_SIZE + 2.0),
                        height: px(DRAWING_SIZE + 2.0),
                        flex_shrink: 0.0,
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BorderColor::all(colors::LINE),
                ))
                .with_children(|sheet| {
                    sheet.spawn(drawing(DrawingLayer::Silhouette));
                    sheet.spawn((
                        PrintedArea,
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(0),
                            bottom: px(0),
                            width: percent(100),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        children![drawing(DrawingLayer::Finished)],
                    ));
                    sheet.spawn((
                        PrintHead,
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(-4),
                            right: px(-4),
                            height: px(2),
                            display: Display::None,
                            ..default()
                        },
                        BackgroundColor(colors::EMPHASIS),
                    ));
                });
            board
                .spawn(Node {
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    row_gap: px(GAP / 2.0),
                    ..list()
                })
                .with_children(|texts| {
                    texts.spawn((DrawingText::Name, font.text("", TEXT_SIZE, colors::TEXT)));
                    let note = font.text("", TEXT_SIZE, colors::SECONDARY_TEXT);
                    texts.spawn((DrawingText::Note, note));
                });
        });
}

/// Enter or confirm on the focused row. A click activates the row too, while it is [`Pressed`],
/// but only focuses it.
fn act_on_confirm(
    activate: On<Activate>,
    rows: Query<&StationRow, Without<Pressed>>,
    mut commands: Commands,
) {
    if let Ok(&row) = rows.get(activate.entity) {
        commands.trigger(row);
    }
}

fn act_on_click(
    activate: On<Activate>,
    buttons: Query<&ChildOf, With<RowButton>>,
    rows: Query<&StationRow>,
    mut commands: Commands,
) {
    if let Ok(row) = buttons.get(activate.entity)
        && let Ok(&row) = rows.get(row.parent())
    {
        commands.trigger(row);
    }
}

fn act(
    row: On<StationRow>,
    player: Res<ShownPlayer>,
    drafts: Res<LoadoutDrafts>,
    mut profiles: Profiles,
) {
    let (Some(profile), Some(draft)) = (profiles.get(player.0), drafts.get(player.0, &profiles))
    else {
        return;
    };
    let requests = row.requests(profile, &draft);
    if !requests.is_empty() {
        profiles.change(player.0, requests);
    }
}

/// Compares the profile with how it was: a new page starts over, so another player's isn't news.
fn notice_news(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    focus: Res<InputFocus>,
    mut boards: Query<&mut DrawingBoard>,
    mut lists: Query<&mut RecipeList>,
    mut news: MessageWriter<StationNews>,
) {
    let (Ok(mut board), Some(profile)) = (boards.single_mut(), profiles.get(player.0)) else {
        return;
    };
    if board.profile.as_ref() == Some(profile) {
        return;
    }
    let before = board.profile.replace(profile.clone());
    let Some(happened) = before.and_then(|before| StationNews::between(&before, profile)) else {
        return;
    };
    news.write(happened);
    board.news = Some(PrintedNews {
        news: happened,
        focus: focus.get(),
        age_secs: 0.0,
    });
    // Where the new blueprint is listed.
    if let StationNews::Decoded(thing) = happened
        && let Some(recipe) = recipe(thing)
    {
        for mut list in &mut lists {
            list.fabricator = recipe.fabricator;
        }
    }
}

fn show_focused_fabricator(
    focus: Res<InputFocus>,
    rows: Query<&StationRow>,
    mut lists: Query<&mut RecipeList>,
) {
    if let Some(focused) = focus.get()
        && let Ok(&StationRow::Fabricator(kind)) = rows.get(focused)
    {
        for mut list in &mut lists {
            if list.fabricator != kind {
                list.fabricator = kind;
            }
        }
    }
}

/// Respawns the rows when they are for other things or a blueprint was learnt, keeping the focus
/// on its thing.
fn fill_recipes(
    mut commands: Commands,
    font: Res<UiFont>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    rows: Query<&StationRow>,
    mut lists: Query<(Entity, &mut RecipeList)>,
    mut focus: ResMut<InputFocus>,
) {
    let (Ok((entity, mut list)), Some(profile)) = (lists.single_mut(), profiles.get(player.0))
    else {
        return;
    };
    let things: Vec<(Thing, bool)> = things_made_by(list.fabricator)
        .into_iter()
        .map(|thing| (thing, profile.station.knows(thing)))
        .collect();
    if list.rows.as_ref() == Some(&things) {
        return;
    }
    let focused = focus.get().and_then(|focused| rows.get(focused).ok());
    let focused = focused.copied();
    commands.entity(entity).despawn_related::<Children>();
    commands
        .entity(entity)
        .insert(ScrollPosition::default())
        .with_children(|parent| {
            for &(thing, known) in &things {
                let row = spawn_recipe(parent, &font, thing, known);
                if focused == Some(StationRow::Recipe(thing)) {
                    focus.set(row, FocusCause::Navigated);
                }
            }
        });
    list.rows = Some(things);
}

/// Leads the focus: right from a fabricator or a data core into the list of things, left from
/// there back to the fabricator that makes them, and up from Launch to where it was last.
fn link_lists(
    focus: Res<InputFocus>,
    left: Query<Entity, With<LeftRows>>,
    recipes: Query<(Entity, &RecipeList)>,
    listed: ListedRows,
    rows: Query<&StationRow>,
    launch: Single<Entity, With<LaunchButton>>,
    mut last_focused: Local<Option<Entity>>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    let (Ok(left), Ok((recipes, list))) = (left.single(), recipes.single()) else {
        return;
    };
    let launch = *launch;
    navigation.clear();
    if let Some(focused) = focus.get().filter(|&focused| rows.contains(focused)) {
        *last_focused = Some(focused);
    }
    listed.link(left, launch, &mut navigation);
    listed.link(recipes, launch, &mut navigation);
    for row in listed.of(left) {
        navigation.block_edge(row, CompassOctant::West);
        let beside = listed.beside(recipes, row);
        lead(&mut navigation, row, CompassOctant::East, beside);
    }
    let fabricator = listed
        .of(left)
        .into_iter()
        .find(|&row| rows.get(row) == Ok(&StationRow::Fabricator(list.fabricator)));
    for row in listed.of(recipes) {
        navigation.block_edge(row, CompassOctant::East);
        lead(&mut navigation, row, CompassOctant::West, fabricator);
    }
    // South too: rows scrolled out of view lie below it.
    for direction in [
        CompassOctant::East,
        CompassOctant::South,
        CompassOctant::West,
    ] {
        navigation.block_edge(launch, direction);
    }
    let back = last_focused.filter(|&row| rows.contains(row));
    lead(
        &mut navigation,
        launch,
        CompassOctant::North,
        back.or(fabricator),
    );
}

fn show_rows(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    lists: Query<&RecipeList>,
    mut values: Query<(&RowValue, &mut Text), Without<RecipeCaption>>,
    mut captions: Query<&mut Text, With<RecipeCaption>>,
) {
    let (Ok(list), Some(profile)) = (lists.single(), profiles.get(player.0)) else {
        return;
    };
    for (&RowValue(row), mut text) in &mut values {
        let shown = match row {
            StationRow::Fabricator(kind) => profile
                .station
                .fabricator(kind)
                .map_or("NOT BUILT", level_name)
                .into(),
            StationRow::Recipe(thing) => profile.stash.count(thing).to_string(),
            StationRow::DataCore(class) => profile.stash.count(data_core(class)).to_string(),
        };
        ui::set_text(&mut text, shown);
    }
    let things = things_made_by(list.fabricator);
    let known = things.iter().filter(|&&thing| profile.station.knows(thing));
    let caption = format!(
        "░ {}, {} OF {} BLUEPRINTS",
        fabricator_name(list.fabricator),
        known.count(),
        things.len()
    );
    for mut text in &mut captions {
        ui::set_text(&mut text, caption.clone());
    }
}

/// A button is usable while it would do something, and says what.
fn enable_buttons(
    mut commands: Commands,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<LoadoutDrafts>,
    rows: Query<&StationRow>,
    buttons: Query<(Entity, &ChildOf, &Children, Has<InteractionDisabled>), With<RowButton>>,
    mut texts: Query<&mut Text>,
) {
    if rows.is_empty() {
        return;
    }
    let (Some(profile), Some(draft)) = (profiles.get(player.0), drafts.get(player.0, &profiles))
    else {
        return;
    };
    for (button, row, children, disabled) in &buttons {
        let Ok(row) = rows.get(row.parent()) else {
            continue;
        };
        let enabled = !row.requests(profile, &draft).is_empty();
        ui::enable(&mut commands, button, disabled, enabled);
        for child in children {
            if let Ok(mut text) = texts.get_mut(*child) {
                ui::set_text(&mut text, row.action(profile));
            }
        }
    }
}

/// The row the outlook, the stats and the drawing are about: the focused one, or the fabricator
/// whose things are listed while the focus is on Launch.
#[derive(SystemParam)]
struct RowInView<'w, 's> {
    focus: Res<'w, InputFocus>,
    rows: Query<'w, 's, &'static StationRow>,
    lists: Query<'w, 's, &'static RecipeList>,
}

impl RowInView<'_, '_> {
    /// `None` while the tab isn't open.
    fn get(&self) -> Option<StationRow> {
        let list = self.lists.single().ok()?;
        let fabricator = StationRow::Fabricator(list.fabricator);
        Some(self.focused().unwrap_or(fabricator))
    }

    fn focused(&self) -> Option<StationRow> {
        self.rows.get(self.focus.get()?).ok().copied()
    }
}

/// `None` for what costs nothing, can't be raised further or is unknown.
fn row_cost(row: StationRow, profile: &Profile, draft: &LoadoutDraft) -> Option<RowCost> {
    let station = &profile.station;
    match row {
        StationRow::Fabricator(kind) => {
            let level = FabricatorLevel::after(station.fabricator(kind))?;
            Some(RowCost {
                caption: format!("{} COSTS", level_name(level)),
                parts: cost_parts(&fabricator_cost(kind, level), profile, draft),
                refusal: None,
            })
        }
        StationRow::Recipe(thing) => {
            let recipe = recipe(thing).filter(|_| station.knows(thing))?;
            let lacks_level = station.fabricator(recipe.fabricator) < Some(recipe.level);
            Some(RowCost {
                caption: "ONE COSTS".into(),
                parts: cost_parts(&recipe.cost, profile, draft),
                refusal: lacks_level.then(|| {
                    format!(
                        "NEEDS THE {} FABRICATOR AT {}",
                        fabricator_name(recipe.fabricator),
                        level_name(recipe.level)
                    )
                }),
            })
        }
        StationRow::DataCore(_) => None,
    }
}

fn outlook_lines(row: StationRow, profile: &Profile) -> Vec<OutlookLine> {
    let station = &profile.station;
    let blueprint = |thing| OutlookLine::Blueprint {
        thing,
        known: station.knows(thing),
    };
    match row {
        StationRow::Fabricator(kind) => {
            let Some(next) = FabricatorLevel::after(station.fabricator(kind)) else {
                return vec![OutlookLine::Note("THIS IS THE HIGHEST LEVEL.".into())];
            };
            let mut lines = vec![OutlookLine::Caption(format!("{} MAKES", level_name(next)))];
            let made = things_made_by(kind);
            let made = made
                .into_iter()
                .filter(|&thing| recipe(thing).is_some_and(|recipe| recipe.level == next));
            lines.extend(made.map(blueprint));
            if lines.len() == 1 {
                lines.push(OutlookLine::Note("NOTHING NEW YET.".into()));
            }
            lines
        }
        StationRow::DataCore(class) => {
            let unknown = station.unknown_things(class).count();
            if unknown == 0 {
                let note = "YOU KNOW ALL BLUEPRINTS OF THIS CLASS. THE CORE STILL SELLS ON TRADE.";
                return vec![OutlookLine::Note(note.into())];
            }
            let mut lines = vec![OutlookLine::Caption("TEACHES ONE OF THESE".into())];
            lines.extend(station.unknown_things(class).map(blueprint));
            lines
        }
        StationRow::Recipe(_) => Vec::new(),
    }
}

fn fill_outlook(
    mut commands: Commands,
    font: Res<UiFont>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    row_in_view: RowInView,
    mut sheets: Query<(Entity, &mut OutlookSheet)>,
) {
    let (Some(row), Some(profile)) = (row_in_view.get(), profiles.get(player.0)) else {
        return;
    };
    let livery = profiles.livery(player.0);
    let lines = outlook_lines(row, profile);
    for (entity, mut sheet) in &mut sheets {
        if sheet.lines == lines {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|parent| {
            for line in &lines {
                spawn_outlook_line(parent, &font, line, livery);
            }
        });
        sheet.lines = lines.clone();
    }
}

/// The footer outlasts the tab, so this also hides the cost once another one is open.
fn show_cost(
    mut commands: Commands,
    font: Res<UiFont>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<LoadoutDrafts>,
    row_in_view: RowInView,
    mut sheets: Query<(Entity, &mut CostSheet, &mut Node)>,
) {
    let cost = row_in_view.focused().and_then(|row| {
        let draft = drafts.get(player.0, &profiles)?;
        row_cost(row, profiles.get(player.0)?, &draft)
    });
    for (entity, mut sheet, mut node) in &mut sheets {
        if sheet.shown == cost {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        if let Some(cost) = &cost {
            commands
                .entity(entity)
                .with_children(|sheet| spawn_cost(sheet, &font, cost));
        }
        node.display = match cost {
            Some(_) => Display::Flex,
            None => Display::None,
        };
        sheet.shown = cost.clone();
    }
}

fn spawn_cost(sheet: &mut ChildSpawnerCommands, font: &UiFont, cost: &RowCost) {
    let line = || Node {
        column_gap: px(GAP / 2.0),
        ..default()
    };
    sheet.spawn(line()).with_children(|cells| {
        cells.spawn((
            font.text(cost.caption.clone(), TEXT_SIZE, colors::EMPHASIS),
            Node {
                flex_grow: 1.0,
                margin: UiRect::bottom(px(3)),
                ..default()
            },
        ));
        cells.spawn(font.text("HAVE / NEEDED", TEXT_SIZE, colors::SECONDARY_TEXT));
        cells.spawn(cell(font, "", SHORT_WIDTH));
    });
    for part in &cost.parts {
        let name = part.thing.map_or("CREDITS".into(), ui::thing_name);
        let missing = part.missing();
        let (amounts_color, short) = match missing {
            0 => (colors::TEXT, String::new()),
            _ => (colors::REFUSAL, format!("{missing} SHORT")),
        };
        sheet.spawn(line()).with_children(|cells| {
            cells.spawn((
                font.text(name, TEXT_SIZE, colors::SECONDARY_TEXT),
                TextLayout::no_wrap(),
                Node {
                    flex_grow: 1.0,
                    ..default()
                },
            ));
            let amounts = format!("{} / {}", part.owned, part.needed);
            cells.spawn(font.text(amounts, TEXT_SIZE, amounts_color));
            cells
                .spawn(cell(font, &short, SHORT_WIDTH))
                .insert(TextColor(amounts_color));
        });
    }
    if let Some(refusal) = &cost.refusal {
        sheet.spawn(font.text(refusal.clone(), TEXT_SIZE, colors::REFUSAL));
    }
}

fn spawn_outlook_line(
    sheet: &mut ChildSpawnerCommands,
    font: &UiFont,
    line: &OutlookLine,
    livery: Color,
) {
    let text = |text: &String, color| {
        (
            font.text(text.clone(), TEXT_SIZE, color),
            Node {
                padding: UiRect::horizontal(px(GAP / 2.0)),
                ..default()
            },
        )
    };
    match line {
        OutlookLine::Caption(caption) => {
            sheet.spawn((
                font.label(caption),
                Node {
                    padding: UiRect::horizontal(px(GAP / 2.0)),
                    margin: UiRect::bottom(px(GAP / 2.0)),
                    ..default()
                },
            ));
        }
        OutlookLine::Note(note) => {
            sheet.spawn(text(note, colors::SECONDARY_TEXT));
        }
        &OutlookLine::Blueprint { thing, known } => {
            sheet.spawn(row_node()).with_children(|cells| {
                if known {
                    spawn_outlook_thing(cells, font, thing, livery);
                } else {
                    spawn_unknown(cells, font, thing);
                }
            });
        }
    }
}

/// A thing's icon and name outside of a menu's row, which would tint them.
fn spawn_outlook_thing(
    cells: &mut ChildSpawnerCommands,
    font: &UiFont,
    thing: Thing,
    livery: Color,
) {
    cells.spawn((
        IconNode(Icon::Thing(thing)),
        ImageNode::default().with_color(accent_color(thing, livery)),
        icon_node(),
        ui::thing_frame(thing.rarity()),
    ));
    cells.spawn((
        font.text(
            ui::thing_name(thing),
            TEXT_SIZE,
            colors::thing_name(thing.rarity()),
        ),
        TextLayout::no_wrap(),
        Node {
            flex_grow: 1.0,
            ..default()
        },
    ));
}

/// The stats show for a module the player could make: what else there is changes none of them.
fn show_stats(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    row_in_view: RowInView,
    mut columns: Query<&mut Node, With<StatsColumn>>,
) {
    let known = row_in_view
        .get()
        .zip(profiles.get(player.0))
        .and_then(|(row, profile)| row.known_recipe(profile));
    let display = match known {
        Some(Thing::Module(_)) => Display::Flex,
        Some(
            Thing::Item(_)
            | Thing::Weapon(_)
            | Thing::DamagedPart(_)
            | Thing::Valuable(_)
            | Thing::Material(_)
            | Thing::Substance(_),
        )
        | None => Display::None,
    };
    for mut node in &mut columns {
        if node.display != display {
            node.display = display;
        }
    }
}

/// What the board says beside the drawing: its name in its colour, and a note.
struct DrawingCaption {
    name: String,
    name_color: Color,
    note: String,
    note_color: Color,
}

fn drawing_caption(
    drawing: Drawing,
    news: Option<StationNews>,
    profile: &Profile,
) -> DrawingCaption {
    let (name, name_color) = match drawing {
        Drawing::Fabricator(kind) => (fabricator_name(kind).to_string(), colors::TEXT),
        Drawing::Thing(thing) => (
            ui::thing_name(thing).into_owned(),
            colors::thing_name(thing.rarity()),
        ),
        Drawing::Unknown(thing) => (
            unknown_blueprint_name(thing.rarity()).to_string(),
            colors::thing_name(thing.rarity()),
        ),
    };
    let in_stash = |thing| format!("{} IN YOUR STASH", profile.stash.count(thing));
    let (note, note_color) = match (news, drawing) {
        (Some(StationNews::Made(thing)), _) => {
            (format!("MADE. {}", in_stash(thing)), colors::SUCCESS)
        }
        (Some(StationNews::Decoded(_)), _) => (
            "DECODED. YOU KNOW HOW TO MAKE IT NOW, FOR GOOD".into(),
            colors::SUCCESS,
        ),
        (Some(StationNews::FabricatorRaised(_, FabricatorLevel::One)), _) => {
            ("BUILT".into(), colors::SUCCESS)
        }
        (Some(StationNews::FabricatorRaised(_, level)), _) => {
            (format!("RAISED TO {}", level_name(level)), colors::SUCCESS)
        }
        (None, Drawing::Fabricator(kind)) => {
            let level = profile.station.fabricator(kind);
            let level = level.map_or("NOT BUILT", level_name);
            (level.into(), colors::SECONDARY_TEXT)
        }
        (None, Drawing::Thing(thing)) => (in_stash(thing), colors::SECONDARY_TEXT),
        (None, Drawing::Unknown(_)) => ("STILL TO BE FOUND".into(), colors::SECONDARY_TEXT),
    };
    DrawingCaption {
        name,
        name_color,
        note,
        note_color,
    }
}

/// Draws what has the focus. News stay on the board until the focus moves on.
fn show_drawing(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    row_in_view: RowInView,
    mut boards: Query<&mut DrawingBoard>,
    mut layers: Query<(&DrawingLayer, &mut IconNode, &mut ImageNode)>,
    mut texts: Query<(&DrawingText, &mut Text, &mut TextColor)>,
) {
    let (Ok(mut board), Some(profile), Some(row)) = (
        boards.single_mut(),
        profiles.get(player.0),
        row_in_view.get(),
    ) else {
        return;
    };
    let is_past = |news: &PrintedNews| news.focus != row_in_view.focus.get();
    if board.news.as_ref().is_some_and(is_past) {
        board.news = None;
    }
    let news = board.news.as_ref().map(|printed| printed.news);
    let in_view = match row {
        StationRow::Fabricator(kind) => Drawing::Fabricator(kind),
        StationRow::Recipe(thing) if profile.station.knows(thing) => Drawing::Thing(thing),
        StationRow::Recipe(thing) => Drawing::Unknown(thing),
        StationRow::DataCore(class) => Drawing::Thing(data_core(class)),
    };
    let drawing = news.map_or(in_view, StationNews::drawing);
    let livery = profiles.livery(player.0);
    for (layer, mut icon, mut image) in &mut layers {
        let (shown, color) = match (drawing, layer) {
            (Drawing::Fabricator(kind), DrawingLayer::Finished) => {
                (Icon::Fabricator(kind), colors::TEXT)
            }
            (Drawing::Fabricator(kind), DrawingLayer::Silhouette) => {
                (Icon::Fabricator(kind), colors::DISABLED_TEXT)
            }
            (Drawing::Thing(thing), DrawingLayer::Finished) => {
                (Icon::Thing(thing), accent_color(thing, livery))
            }
            // Only seen while the thing is printed over it.
            (Drawing::Thing(thing), DrawingLayer::Silhouette) => (
                Icon::Silhouette(thing),
                accent_color(thing, livery).with_alpha(0.15),
            ),
            (Drawing::Unknown(thing), DrawingLayer::Silhouette) => {
                (Icon::Silhouette(thing), silhouette_color(thing.rarity()))
            }
            (Drawing::Unknown(thing), DrawingLayer::Finished) => {
                (Icon::Silhouette(thing), Color::NONE)
            }
        };
        icon.set_if_neq(IconNode(shown));
        if image.color != color {
            image.color = color;
        }
    }
    let caption = drawing_caption(drawing, news, profile);
    for (line, mut text, mut color) in &mut texts {
        let (shown, shown_color) = match line {
            DrawingText::Name => (&caption.name, caption.name_color),
            DrawingText::Note => (&caption.note, caption.note_color),
        };
        ui::set_text(&mut text, shown);
        color.set_if_neq(TextColor(shown_color));
    }
}

/// How much of a drawing is printed after `age_secs`, from 0 to 1.
fn printed_share(age_secs: f32) -> f32 {
    (age_secs / PRINT_SECS).clamp(0.0, 1.0)
}

fn print_drawing(
    time: Res<Time<Real>>,
    mut boards: Query<&mut DrawingBoard>,
    mut areas: Query<&mut Node, (With<PrintedArea>, Without<PrintHead>)>,
    mut heads: Query<&mut Node, (With<PrintHead>, Without<PrintedArea>)>,
) {
    for mut board in &mut boards {
        let share = match &mut board.news {
            Some(printed) => {
                let share = printed_share(printed.age_secs);
                printed.age_secs += time.delta_secs();
                share
            }
            None => 1.0,
        };
        for mut area in &mut areas {
            let height = percent(share * 100.0);
            if area.height != height {
                area.height = height;
            }
        }
        for mut head in &mut heads {
            let (bottom, display) = match share < 1.0 {
                true => (percent(share * 100.0), Display::Flex),
                false => (px(0), Display::None),
            };
            if (head.bottom, head.display) != (bottom, display) {
                (head.bottom, head.display) = (bottom, display);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::ui_widgets::ButtonPlugin;
    use kyper_sim::fitting::{Bow, Core, Engine, Jets};

    use super::super::click::click;
    use kyper_net::protocol::OwnProfile;

    use super::super::profiles::{LocalProfiles, ServerProfile};
    use super::*;

    const KIT: Thing = Thing::Item(ItemKind::RepairKit);
    const VECTORED_ENGINE: Thing = Thing::Module(Module::Engine(Engine::Vectored));
    const RAM_BOW: Thing = Thing::Module(Module::Bow(Bow::Ram));

    /// Rich in everything, with nothing built and nothing learnt.
    fn rich_profile() -> Profile {
        let mut profile = Profile::default();
        let mut gear = Gear::default();
        for kind in MaterialKind::BY_WORTH {
            gear.add(Thing::Material(kind), 500);
        }
        for kind in SubstanceKind::BY_WORTH {
            gear.add(Thing::Substance(kind), 10_000);
        }
        profile.stash.put(&gear);
        profile.sell(Thing::Substance(SubstanceKind::Brack), 9_000);
        profile
    }

    /// Does what `row` does; returns whether there was something to do.
    fn act_on(row: StationRow, profile: &mut Profile) -> bool {
        act_with(&LoadoutDraft::of(&profile.loadout), row, profile)
    }

    fn act_with(draft: &LoadoutDraft, row: StationRow, profile: &mut Profile) -> bool {
        let requests = row.requests(profile, draft);
        let possible = !requests.is_empty();
        for request in requests {
            request.apply(profile, &HoldConfig::default(), &ModuleConfig::default());
        }
        possible
    }

    /// Each row does its one thing, only while it can, and what it did is the news.
    #[test]
    fn rows_do_what_they_say_and_the_profile_tells() {
        let mut profile = rich_profile();
        let equipment = StationRow::Fabricator(FabricatorKind::Equipment);
        let make_kit = StationRow::Recipe(KIT);
        let decode = StationRow::DataCore(Rarity::Legendary);
        assert!(!act_on(make_kit, &mut profile), "no fabricator");
        assert!(!act_on(decode, &mut profile), "no data core");
        profile.stash.put(&{
            let mut gear = Gear::default();
            gear.add(data_core(Rarity::Legendary), 2);
            gear
        });

        let fusion_core = Thing::Module(Module::Core(Core::Fusion));
        for (row, news) in [
            (
                equipment,
                StationNews::FabricatorRaised(FabricatorKind::Equipment, FabricatorLevel::One),
            ),
            (make_kit, StationNews::Made(KIT)),
            (
                equipment,
                StationNews::FabricatorRaised(FabricatorKind::Equipment, FabricatorLevel::Two),
            ),
            (decode, StationNews::Decoded(fusion_core)),
        ] {
            let before = profile.clone();
            assert_eq!(StationNews::between(&before, &profile), None);
            assert!(act_on(row, &mut profile), "{row:?}");
            assert_eq!(StationNews::between(&before, &profile), Some(news));
        }
        assert!(!act_on(decode, &mut profile), "nothing left to learn");
        assert!(act_on(equipment, &mut profile));
        assert!(!act_on(equipment, &mut profile), "the highest level");
    }

    #[test]
    fn hints_name_what_the_focused_row_does() {
        let mut profile = rich_profile();
        let weapons = StationRow::Fabricator(FabricatorKind::Weapons);
        let hints = |row: StationRow, profile: &Profile| {
            row.hints(profile, &LoadoutDraft::of(&profile.loadout))
        };
        let cannon = StationRow::Recipe(Thing::Weapon(WeaponKind::Cannon));
        assert_eq!(hints(weapons, &profile), [KeyHint::Confirm("BUILD")]);
        assert_eq!(hints(cannon, &profile), []);
        assert!(act_on(weapons, &mut profile));
        assert_eq!(hints(weapons, &profile), [KeyHint::Confirm("RAISE")]);
        assert_eq!(hints(cannon, &profile), [KeyHint::Confirm("MAKE")]);
        assert_eq!(hints(StationRow::DataCore(Rarity::Rare), &profile), []);
    }

    /// The sheet says what is short, and which fabricator is missing.
    #[test]
    fn the_cost_says_what_is_missing() {
        let mut profile = Profile::default();
        let cost_of = |profile: &Profile, thing| {
            let draft = LoadoutDraft::of(&profile.loadout);
            row_cost(StationRow::Recipe(thing), profile, &draft)
        };
        let short = |cost: &RowCost| -> u64 { cost.parts.iter().map(|part| part.missing()).sum() };
        let kit = cost_of(&profile, KIT).unwrap();
        let cost = recipe(KIT).unwrap().cost;
        let units: u32 = cost.gear().entries().map(|(_, count)| count).sum();
        assert_eq!(short(&kit), cost.credits + u64::from(units));
        assert!(kit.refusal.is_some());

        profile = rich_profile();
        assert!(act_on(
            StationRow::Fabricator(FabricatorKind::Equipment),
            &mut profile
        ));
        let kit = cost_of(&profile, KIT).unwrap();
        assert_eq!(short(&kit), 0);
        assert!(kit.refusal.is_none());
        assert_eq!(
            cost_of(&profile, VECTORED_ENGINE),
            None,
            "gives nothing away"
        );
    }

    /// Every blueprint has a place in one of the lists, and in the outlook of one level.
    #[test]
    fn everything_with_a_recipe_is_listed_once() {
        let listed = FabricatorKind::ALL.map(things_made_by).concat();
        assert_eq!(listed.len(), things_with_recipe().count());
        for thing in things_with_recipe() {
            assert_eq!(listed.iter().filter(|&&made| made == thing).count(), 1);
        }
    }

    /// Substances the player just put into the hold of a ship that can't fly yet stay there, and
    /// those only the last ship that could fly has are free to use.
    #[test]
    fn what_the_draft_takes_is_not_used_up() {
        let brack = Thing::Substance(SubstanceKind::Brack);
        let mut profile = rich_profile();
        assert!(act_on(
            StationRow::Fabricator(FabricatorKind::Equipment),
            &mut profile
        ));
        let owned = profile.stash.count(brack);
        let mut takes_all = LoadoutDraft::of(&profile.loadout);
        takes_all.carried.add(brack, owned);
        let make_kit = StationRow::Recipe(KIT);
        assert!(!act_with(&takes_all, make_kit, &mut profile));

        let empty = LoadoutDraft::of(&profile.loadout);
        profile.loadout.carried.add(brack, owned);
        assert!(act_with(&empty, make_kit, &mut profile));
        assert_eq!(profile.stash.count(KIT), 1);
        assert!(profile.loadout.carried.is_empty());
    }

    /// An unknown thing's row tells its class only, and the details have nothing to show it by.
    #[test]
    fn unknown_blueprints_are_not_named() {
        let mut world = World::new();
        let font = UiFont::unloaded();
        world
            .run_system_once(move |mut commands: Commands| {
                commands.spawn_empty().with_children(|rows| {
                    spawn_recipe(rows, &font, RAM_BOW, false);
                });
            })
            .unwrap();
        let mut texts = world.query::<&Text>();
        let texts: Vec<&str> = texts.iter(&world).map(|text| text.0.as_str()).collect();
        assert_eq!(texts, ["RARE BLUEPRINT", "UNKNOWN"]);
        assert_eq!(world.query::<&RowThing>().iter(&world).count(), 0);
    }

    /// Once joined, the profile is the server's and changes a moment after the press. A new page
    /// starts over: the profile it opens with is no news.
    #[test]
    fn a_joined_game_hears_of_what_the_server_did() {
        let mut app = App::new();
        app.add_message::<StationNews>()
            .insert_resource(LocalProfiles::unsaved(Profile::default()))
            .init_resource::<HoldConfig>()
            .init_resource::<ModuleConfig>()
            .init_resource::<ShownPlayer>()
            .init_resource::<InputFocus>()
            .add_systems(Update, notice_news);
        let mut profile = rich_profile();
        let world = app.world_mut();
        let client = world.spawn_empty().id();
        world.insert_resource(crate::net::Session::Join { client });
        world.spawn(DrawingBoard::default());
        let news = |app: &mut App, profile: &Profile| {
            app.world_mut()
                .entity_mut(client)
                .insert(ServerProfile(OwnProfile {
                    profile: profile.clone(),
                    unreadable_file: None,
                }));
            app.update();
            let mut messages = app.world_mut().resource_mut::<Messages<StationNews>>();
            messages.drain().collect::<Vec<_>>()
        };
        app.update();
        assert_eq!(news(&mut app, &profile), []);
        let kind = FabricatorKind::Weapons;
        assert!(act_on(StationRow::Fabricator(kind), &mut profile));
        let built = StationNews::FabricatorRaised(kind, FabricatorLevel::One);
        assert_eq!(news(&mut app, &profile), [built]);
        assert_eq!(news(&mut app, &profile), []);
    }

    #[test]
    fn a_click_on_a_row_does_nothing_and_its_button_and_keys_do() {
        let mut profile = rich_profile();
        assert!(act_on(
            StationRow::Fabricator(FabricatorKind::ShipParts),
            &mut profile
        ));
        let jets = Thing::Module(Module::Jets(Jets::Basic));
        let mut app = App::new();
        app.add_plugins(ButtonPlugin)
            .insert_resource(LocalProfiles::unsaved(profile))
            .init_resource::<crate::net::Session>()
            .init_resource::<HoldConfig>()
            .init_resource::<ModuleConfig>()
            .init_resource::<LoadoutDrafts>()
            .init_resource::<ShownPlayer>()
            .add_observer(act);
        let world = app.world_mut();
        let row = world
            .spawn((StationRow::Recipe(jets), ui::MenuItem))
            .observe(act_on_confirm)
            .id();
        let button = world
            .spawn((RowButton, ChildOf(row)))
            .observe(act_on_click)
            .id();
        let made = |app: &App| {
            let profiles = app.world().resource::<LocalProfiles>();
            profiles.0[0].profile().stash.count(jets)
        };
        click(&mut app, row);
        assert_eq!(made(&app), 0);
        app.world_mut().trigger(Activate { entity: row });
        app.world_mut().flush();
        assert_eq!(made(&app), 1);
        click(&mut app, button);
        assert_eq!(made(&app), 2);
    }
}
