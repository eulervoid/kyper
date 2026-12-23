//! The trade tab: what the stash can spare on the left, everything there is to buy on the
//! right. Crystals, items, weapons and modules are all alike here: the same rows, in the same
//! order ([`catalog::things_by_kind_and_price`]), traded one at a time, or sold all at once.
//!
//! Buying only fills the stash, and what the picked loadout takes is not for sale
//! (`Profile::sell`), so trading never changes the loadout.

use bevy::{
    input_focus::{FocusCause, InputFocus, directional_navigation::DirectionalNavigationMap},
    math::CompassOctant,
    prelude::*,
    ui::{InteractionDisabled, Pressed, UiGlobalTransform, UiSystems},
    ui_widgets::{
        Activate, ControlOrientation, ScrollArea, ScrollIntoView, Scrollbar, ScrollbarThumb,
    },
};
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Profile, price, sell_price};
use kyper_sim::prelude::*;

use super::profiles::Profiles;
use super::{
    CELL_WIDTH, ICON_SIZE, KeyHint, KeyHints, LaunchButton, PRICE_WIDTH, PageSet, RowThing,
    ShownPlayer, catalog, cell, icon, list, price_cell, row_name, spawn_list_header,
};
use crate::GameState;
use crate::ui::{self, GAP, RowButton, TEXT_SIZE, UiFont, colors};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            fill_stash_list.in_set(PageSet::Fill),
            (
                show_stash,
                enable_trade_buttons,
                link_lists,
                show_scrollbars,
            )
                .in_set(PageSet::Show),
        ),
    )
    .add_systems(
        PostUpdate,
        scroll_to_focused_row
            .after(UiSystems::Layout)
            .run_if(in_state(GameState::BaseStation)),
    )
    .add_observer(trade)
    .add_observer(sell_all);
}

/// Which way a thing goes: each list of the tab does one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TradeKind {
    /// Out of the stash, for its `sell_price`.
    Sell,
    /// Into the stash, for its `price`.
    Buy,
}

impl TradeKind {
    fn caption(self) -> &'static str {
        match self {
            TradeKind::Sell => "SELL",
            TradeKind::Buy => "BUY",
        }
    }

    /// What one `thing` costs or brings in.
    fn credits(self, thing: Thing) -> u64 {
        match self {
            TradeKind::Sell => sell_price(thing),
            TradeKind::Buy => price(thing),
        }
    }
}

/// Trades one `thing` for the shown player, if they can ([`Trade::request`]). On a row, what its
/// button and Enter or South on it do.
#[derive(Component, Event, Debug, Clone, Copy, PartialEq, Eq)]
struct Trade {
    kind: TradeKind,
    thing: Thing,
}

impl Trade {
    /// The change to `profile` this makes; `None` if it can't.
    fn request(self, profile: &Profile) -> Option<ProfileRequest> {
        let Trade { kind, thing } = self;
        match kind {
            TradeKind::Sell => {
                (profile.spare_count(thing) > 0).then_some(ProfileRequest::Sell { thing, count: 1 })
            }
            TradeKind::Buy => {
                (price(thing) <= profile.stash.credits()).then_some(ProfileRequest::Buy(thing))
            }
        }
    }
}

/// Sells all the shown player's stash can spare of a thing: what the ALL button and X or West
/// on its row do.
#[derive(Event, Debug, Clone, Copy, PartialEq, Eq)]
struct SellAll(Thing);

/// The scrolling rows that trade one way.
#[derive(Component, Debug, Clone, Copy)]
struct TradeList(TradeKind);

/// What the list of the stash shows, respawned when it changes; `None` before the profile is
/// there.
#[derive(Component, Default)]
struct StashThings(Option<Vec<Thing>>);

/// Shows how many of a thing the stash can spare.
#[derive(Component, Debug, Clone, Copy)]
struct SpareCount(Thing);

/// Says how much of the stash the loadout takes, which the list leaves out.
#[derive(Component)]
struct LoadoutNote;

const BUTTON_WIDTH: f32 = 44.0;
const SCROLLBAR_WIDTH: f32 = 5.0;

pub(super) fn spawn_trade_tab(page: &mut ChildSpawnerCommands, font: &UiFont) {
    spawn_list_column(
        page,
        font,
        TradeKind::Sell,
        "Your stash",
        &[
            ("COUNT", CELL_WIDTH),
            ("PRICE", PRICE_WIDTH),
            ("", BUTTON_WIDTH),
            ("", BUTTON_WIDTH),
        ],
        vec![KeyHint::SellOnConfirm, KeyHint::SellAll, KeyHint::ToGoods],
    );
    spawn_list_column(
        page,
        font,
        TradeKind::Buy,
        "For sale",
        &[("PRICE", PRICE_WIDTH), ("", BUTTON_WIDTH)],
        vec![KeyHint::BuyOne, KeyHint::ToStash],
    );
}

/// A list under its caption, with its scrollbar and key hints.
fn spawn_list_column(
    page: &mut ChildSpawnerCommands,
    font: &UiFont,
    kind: TradeKind,
    caption: &str,
    cells: &[(&str, f32)],
    hints: Vec<KeyHint>,
) {
    page.spawn(Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        row_gap: px(GAP / 2.0),
        ..list()
    })
    .with_children(|column| {
        column
            .spawn(Node {
                padding: UiRect::right(px(SCROLLBAR_WIDTH + GAP / 2.0)),
                ..list()
            })
            .with_children(|header| spawn_list_header(header, font, caption, (), cells));
        column
            .spawn(Node {
                flex_grow: 1.0,
                flex_basis: px(0),
                min_height: px(0),
                column_gap: px(GAP / 2.0),
                ..default()
            })
            .with_children(|area| spawn_scrolling_rows(area, font, kind));
        if kind == TradeKind::Sell {
            column.spawn((
                LoadoutNote,
                font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
            ));
        }
        column.spawn((
            KeyHints(hints),
            font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
        ));
    });
}

fn spawn_scrolling_rows(area: &mut ChildSpawnerCommands, font: &UiFont, kind: TradeKind) {
    let mut rows = area.spawn((
        TradeList(kind),
        ScrollArea,
        Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            min_height: px(0),
            overflow: Overflow::scroll_y(),
            ..list()
        },
    ));
    match kind {
        // Its rows come with the profile.
        TradeKind::Sell => _ = rows.insert(StashThings::default()),
        TradeKind::Buy => {
            rows.with_children(|rows| {
                for thing in catalog::things_by_kind_and_price() {
                    spawn_row(rows, font, Trade { kind, thing });
                }
            });
        }
    }
    let rows = rows.id();
    area.spawn((
        Scrollbar::new(rows, ControlOrientation::Vertical, GAP),
        Node {
            width: px(SCROLLBAR_WIDTH),
            flex_shrink: 0.0,
            ..default()
        },
        children![(ScrollbarThumb::default(), BackgroundColor(colors::LINE))],
    ));
}

/// A thing with its price and the button that trades one; what the stash holds with its count
/// and a button that sells them all.
/// Clicking the row only focuses it.
fn spawn_row(rows: &mut ChildSpawnerCommands, font: &UiFont, trade: Trade) -> Entity {
    let Trade { kind, thing } = trade;
    rows.spawn((
        trade,
        RowThing(thing),
        ui::MenuItem,
        Node {
            padding: UiRect::axes(px(GAP / 2.0), px(1)),
            column_gap: px(GAP / 2.0),
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        },
    ))
    .observe(trade_on_confirm)
    .with_children(|row| {
        row.spawn(icon(thing));
        row.spawn(row_name(font, ui::thing_name(thing)));
        match kind {
            TradeKind::Sell => _ = row.spawn(cell(font, "", SpareCount(thing))),
            TradeKind::Buy => {}
        }
        row.spawn(price_cell(font, &format!("{} CR", kind.credits(thing))));
        row.spawn(button(font, kind.caption()))
            .observe(trade_on_click);
        match kind {
            TradeKind::Sell => _ = row.spawn(button(font, "ALL")).observe(sell_all_on_click),
            TradeKind::Buy => {}
        }
    })
    .observe(sell_all_on_key)
    .id()
}

fn button(font: &UiFont, caption: &str) -> impl Bundle {
    (
        RowButton,
        Node {
            width: px(BUTTON_WIDTH),
            height: px(ICON_SIZE),
            flex_shrink: 0.0,
            border: UiRect::all(px(1)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        children![font.text(caption, TEXT_SIZE, colors::TEXT)],
    )
}

/// Enter or South on the focused row. A click activates the row too, while it is [`Pressed`],
/// but only focuses it.
fn trade_on_confirm(
    activate: On<Activate>,
    rows: Query<&Trade, Without<Pressed>>,
    mut commands: Commands,
) {
    if let Ok(&trade) = rows.get(activate.entity) {
        commands.trigger(trade);
    }
}

fn trade_on_click(
    activate: On<Activate>,
    buttons: Query<&ChildOf, With<RowButton>>,
    rows: Query<&Trade>,
    mut commands: Commands,
) {
    if let Ok(row) = buttons.get(activate.entity)
        && let Ok(&trade) = rows.get(row.parent())
    {
        commands.trigger(trade);
    }
}

fn sell_all_on_click(
    activate: On<Activate>,
    buttons: Query<&ChildOf, With<RowButton>>,
    rows: Query<&Trade>,
    mut commands: Commands,
) {
    if let Ok(row) = buttons.get(activate.entity)
        && let Ok(trade) = rows.get(row.parent())
    {
        commands.trigger(SellAll(trade.thing));
    }
}

fn sell_all_on_key(sell: On<ui::SellFocused>, rows: Query<&Trade>, mut commands: Commands) {
    if let Ok(&Trade { kind, thing }) = rows.get(sell.entity)
        && kind == TradeKind::Sell
    {
        commands.trigger(SellAll(thing));
    }
}

fn sell_all(sell: On<SellAll>, player: Res<ShownPlayer>, mut profiles: Profiles) {
    let SellAll(thing) = *sell;
    let count = profiles
        .get(player.0)
        .map_or(0, |profile| profile.spare_count(thing));
    if count > 0 {
        profiles.change(player.0, [ProfileRequest::Sell { thing, count }]);
    }
}

fn trade(trade: On<Trade>, player: Res<ShownPlayer>, mut profiles: Profiles) {
    let request = profiles
        .get(player.0)
        .and_then(|profile| trade.request(profile));
    if let Some(request) = request {
        profiles.change(player.0, [request]);
    }
}

/// Respawns the rows of the stash when they list other things, keeping the focus on its thing.
fn fill_stash_list(
    mut commands: Commands,
    font: Res<UiFont>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    rows: Query<&Trade>,
    mut lists: Query<(Entity, &mut StashThings)>,
    mut focus: ResMut<InputFocus>,
) {
    let Ok((list, mut shown)) = lists.single_mut() else {
        return;
    };
    let Some(profile) = profiles.get(player.0) else {
        return;
    };
    let focused = focus
        .get()
        .and_then(|focused| rows.get(focused).ok())
        .filter(|trade| trade.kind == TradeKind::Sell)
        .map(|trade| trade.thing);
    let things = stash_things(profile, focused);
    if shown.0.as_ref() == Some(&things) {
        return;
    }
    commands.entity(list).despawn_related::<Children>();
    commands.entity(list).with_children(|parent| {
        for &thing in &things {
            let kind = TradeKind::Sell;
            let row = spawn_row(parent, &font, Trade { kind, thing });
            if focused == Some(thing) {
                focus.set(row, FocusCause::Navigated);
            }
        }
        if things.is_empty() {
            parent.spawn((
                font.text("NOTHING TO SELL", TEXT_SIZE, colors::SECONDARY_TEXT),
                Node {
                    margin: UiRect::left(px(GAP / 2.0)),
                    ..default()
                },
            ));
        }
    });
    shown.0 = Some(things);
}

/// What the stash can spare. The `focused` thing stays when the last one is sold, until the
/// focus moves on: one press too many would otherwise sell the thing that takes its place.
fn stash_things(profile: &Profile, focused: Option<Thing>) -> Vec<Thing> {
    catalog::things_by_kind_and_price()
        .into_iter()
        .filter(|&thing| profile.spare_count(thing) > 0 || focused == Some(thing))
        .collect()
}

fn show_stash(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    mut counts: Query<(&SpareCount, &mut Text), Without<LoadoutNote>>,
    mut notes: Query<&mut Text, With<LoadoutNote>>,
) {
    let Some(profile) = profiles.get(player.0) else {
        return;
    };
    for (SpareCount(thing), mut text) in &mut counts {
        ui::set_text(&mut text, profile.spare_count(*thing).to_string());
    }
    for mut text in &mut notes {
        let taken = profile.loadout.gear();
        let shown = match taken.entries().map(|(_, count)| count).sum::<u32>() {
            0 => String::new(),
            1 => "1 MORE THING IS IN YOUR LOADOUT, NOT FOR SALE.".into(),
            count => format!("{count} MORE THINGS ARE IN YOUR LOADOUT, NOT FOR SALE."),
        };
        ui::set_text(&mut text, shown);
    }
}

/// A button is usable while its trade would change something.
fn enable_trade_buttons(
    mut commands: Commands,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    rows: Query<&Trade>,
    buttons: Query<(Entity, &ChildOf, Has<InteractionDisabled>), With<RowButton>>,
) {
    let profile = profiles.get(player.0);
    for (button, row, disabled) in &buttons {
        let Ok(trade) = rows.get(row.parent()) else {
            continue;
        };
        let enabled = profile.is_some_and(|profile| trade.request(profile).is_some());
        ui::enable(&mut commands, button, disabled, enabled);
    }
}

/// Leads the focus through the lists by hand: rows scrolled out of view lie behind the rest of
/// the panel, where the automatic navigation would find them. Left and right go to the visible
/// row of the other list at the same height, up from Launch to the row the focus was on last.
fn link_lists(
    focus: Res<InputFocus>,
    lists: Query<(&TradeList, &Children, &ComputedNode, &UiGlobalTransform)>,
    rows: Query<(&ComputedNode, &UiGlobalTransform), With<Trade>>,
    launch: Single<Entity, With<LaunchButton>>,
    mut last_focused: Local<Option<Entity>>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    if lists.is_empty() {
        return;
    }
    let launch = *launch;
    navigation.clear();
    if let Some(focused) = focus.get().filter(|&focused| rows.contains(focused)) {
        *last_focused = Some(focused);
    }
    let mut first_visible = None;
    for (&TradeList(kind), children, area, area_transform) in &lists {
        let list_rows: Vec<Entity> = children.iter().filter(|&row| rows.contains(row)).collect();
        for pair in list_rows.windows(2) {
            navigation.add_symmetrical_edge(pair[0], pair[1], CompassOctant::South);
        }
        if let (Some(&first), Some(&last)) = (list_rows.first(), list_rows.last()) {
            navigation.block_edge(first, CompassOctant::North);
            navigation.add_edge(last, launch, CompassOctant::South);
        }
        // Towards this list from the other one, and out of the panel from its own rows.
        let outwards = match kind {
            TradeKind::Sell => CompassOctant::West,
            TradeKind::Buy => CompassOctant::East,
        };
        for &row in &list_rows {
            navigation.block_edge(row, outwards);
        }
        // Where the rows are on the screen: `None` for one that is scrolled out of view.
        let visible_at = |row: Entity| {
            let (node, transform) = rows.get(row).ok()?;
            let from_middle = (transform.translation.y - area_transform.translation.y).abs();
            let visible = from_middle < area.size().y / 2.0 && !node.is_empty();
            visible.then_some(transform.translation.y)
        };
        let visible: Vec<(Entity, f32)> = list_rows
            .iter()
            .filter_map(|&row| Some((row, visible_at(row)?)))
            .collect();
        if kind == TradeKind::Buy || first_visible.is_none() {
            first_visible = visible.first().map(|&(row, _)| row).or(first_visible);
        }
        // From the focused row in the other list to the closest one here.
        let Some(focused) = focus.get().filter(|focused| !list_rows.contains(focused)) else {
            continue;
        };
        let Ok((_, from)) = rows.get(focused) else {
            continue;
        };
        let distance = |at: f32| (at - from.translation.y).abs();
        let closest = visible
            .iter()
            .min_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b)));
        match closest {
            Some(&(row, _)) => navigation.add_edge(focused, row, outwards),
            None => navigation.block_edge(focused, outwards),
        }
    }
    for direction in [CompassOctant::East, CompassOctant::West] {
        navigation.block_edge(launch, direction);
    }
    let back = last_focused.filter(|&row| rows.contains(row));
    if let Some(row) = back.or(first_visible) {
        navigation.add_edge(launch, row, CompassOctant::North);
    }
}

/// A scrollbar shows only while there is something to scroll.
fn show_scrollbars(
    mut scrollbars: Query<(&Scrollbar, &mut Visibility)>,
    lists: Query<&ComputedNode, With<TradeList>>,
) {
    for (scrollbar, mut visibility) in &mut scrollbars {
        let Ok(list) = lists.get(scrollbar.target) else {
            continue;
        };
        // Sizes are rounded to whole pixels.
        let scrolls = list.content_size().y > list.size().y + 1.0;
        visibility.set_if_neq(match scrolls {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
}

/// Keeps the focused row in view as the focus moves; the wheel may scroll it out again.
fn scroll_to_focused_row(
    focus: Res<InputFocus>,
    rows: Query<(), With<Trade>>,
    mut commands: Commands,
) {
    if focus.is_changed()
        && let Some(entity) = focus.get().filter(|&focused| rows.contains(focused))
    {
        commands.trigger(ScrollIntoView { entity });
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui_widgets::ButtonPlugin;
    use kyper_sim::fitting::{Engine, StockFitting};

    use super::super::click::click;
    use super::*;

    const KIT: Thing = Thing::Item(ItemKind::RepairKit);
    const LAUNCHER: Thing = Thing::Weapon(WeaponKind::GrenadeLauncher);
    const ENGINE: Thing = Thing::Module(Module::Engine(Engine::Large));
    const COMMON: Thing = Thing::Crystal(CrystalKind::Common);

    fn profile_with(credits: u64, things: &[Thing]) -> Profile {
        let mut extracted = Gear::default();
        for &thing in things {
            extracted.push(thing);
        }
        let mut profile = Profile::default();
        let mut crystals = Gear::default();
        crystals.add(COMMON, credits as u32);
        profile.stash.put(&crystals);
        assert_eq!(u64::from(profile.sell(COMMON, u32::MAX)), credits);
        profile.stash.put(&extracted);
        profile
    }

    /// Makes the trade; returns whether there was one to make.
    fn make(kind: TradeKind, thing: Thing, profile: &mut Profile) -> bool {
        let Some(request) = (Trade { kind, thing }).request(profile) else {
            return false;
        };
        request.apply(profile, &HoldConfig::default(), &ModuleConfig::default());
        true
    }

    #[test]
    fn every_kind_of_thing_trades_the_same_way() {
        for thing in [KIT, LAUNCHER, ENGINE, COMMON] {
            let mut profile = profile_with(price(thing), &[]);
            assert!(!make(TradeKind::Sell, thing, &mut profile), "none there");
            assert!(make(TradeKind::Buy, thing, &mut profile));
            assert!(!make(TradeKind::Buy, thing, &mut profile), "no credits");
            assert_eq!(profile.spare_count(thing), 1);
            assert_eq!(profile.loadout, Loadout::default());
            assert!(make(TradeKind::Sell, thing, &mut profile));
            assert_eq!(profile.stash.credits(), sell_price(thing));
        }
    }

    #[test]
    fn the_ship_being_flown_is_not_for_sale() {
        let loadout = Loadout {
            fitting: LoadoutFitting::Owned(StockFitting::Light.fitting()),
            ..default()
        };
        let gear = loadout.gear();
        let things: Vec<Thing> = gear.entries().map(|(thing, _)| thing).collect();
        let mut profile = profile_with(0, &things);
        profile.loadout = loadout.clone();
        for thing in things {
            assert!(!make(TradeKind::Sell, thing, &mut profile), "{thing:?}");
        }
        assert_eq!(profile.loadout, loadout);
    }

    #[test]
    fn a_sold_out_row_stays_while_it_has_the_focus() {
        let mut profile = profile_with(0, &[ENGINE, KIT]);
        assert_eq!(stash_things(&profile, None), [KIT, ENGINE]);
        assert!(make(TradeKind::Sell, KIT, &mut profile));
        assert_eq!(stash_things(&profile, Some(KIT)), [KIT, ENGINE]);
        assert!(!make(TradeKind::Sell, KIT, &mut profile));
        assert_eq!(stash_things(&profile, Some(ENGINE)), [ENGINE]);
    }

    #[test]
    fn a_click_on_a_row_trades_nothing_and_its_button_and_keys_do() {
        #[derive(Resource, Default)]
        struct Made(Vec<Trade>);

        let mut app = App::new();
        app.add_plugins(ButtonPlugin)
            .init_resource::<Made>()
            .add_observer(|trade: On<Trade>, mut made: ResMut<Made>| made.0.push(*trade));
        let trade = Trade {
            kind: TradeKind::Sell,
            thing: ENGINE,
        };
        let world = app.world_mut();
        let row = world
            .spawn((trade, ui::MenuItem))
            .observe(trade_on_confirm)
            .id();
        let button = world
            .spawn((RowButton, ChildOf(row)))
            .observe(trade_on_click)
            .id();
        let made = |app: &mut App| std::mem::take(&mut app.world_mut().resource_mut::<Made>().0);

        click(&mut app, row);
        assert_eq!(made(&mut app), []);
        app.world_mut().trigger(Activate { entity: row });
        app.world_mut().flush();
        assert_eq!(made(&mut app), [trade]);
        click(&mut app, button);
        assert_eq!(made(&mut app), [trade]);
        app.world_mut()
            .entity_mut(button)
            .insert(InteractionDisabled);
        click(&mut app, button);
        assert_eq!(made(&mut app), []);
    }

    /// Its button and its key, on what the stash holds; the key does nothing on goods.
    #[test]
    fn a_stack_sells_at_once_by_button_and_key() {
        #[derive(Resource, Default)]
        struct Sold(Vec<Thing>);

        let mut app = App::new();
        app.add_plugins(ButtonPlugin)
            .init_resource::<Sold>()
            .add_observer(|sell: On<SellAll>, mut sold: ResMut<Sold>| sold.0.push(sell.0));
        let world = app.world_mut();
        let mut row_of = |kind| {
            let thing = COMMON;
            let row = world.spawn((Trade { kind, thing }, ui::MenuItem));
            row.id()
        };
        let [stashed, goods] = [TradeKind::Sell, TradeKind::Buy].map(&mut row_of);
        for row in [stashed, goods] {
            world.entity_mut(row).observe(sell_all_on_key);
        }
        let button = world
            .spawn((RowButton, ChildOf(stashed)))
            .observe(sell_all_on_click)
            .id();
        let sold = |app: &mut App| std::mem::take(&mut app.world_mut().resource_mut::<Sold>().0);

        click(&mut app, button);
        assert_eq!(sold(&mut app), [COMMON]);
        for (entity, expected) in [(stashed, vec![COMMON]), (goods, vec![])] {
            app.world_mut().trigger(ui::SellFocused { entity });
            app.world_mut().flush();
            assert_eq!(sold(&mut app), expected);
        }
    }
}
