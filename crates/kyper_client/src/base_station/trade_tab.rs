//! The trade tab: what the stash can spare on the left, everything there is to buy on the
//! right. Crystals, items, weapons and modules are all alike here: the same rows, in the same
//! order ([`catalog::things_by_kind_and_price`]), traded one at a time, or sold all at once.
//!
//! Damaged parts sell for less, by what is left of them; whole ones only are for sale, and no
//! valuables.
//!
//! Buying only fills the stash, and what the loadout takes, the player's draft of it included,
//! is not for sale, so trading never changes the ship or the hold.

use bevy::{
    input_focus::{FocusCause, InputFocus, directional_navigation::DirectionalNavigationMap},
    math::CompassOctant,
    prelude::*,
    ui::{InteractionDisabled, Pressed},
    ui_widgets::Activate,
};
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Profile, Stash, is_for_sale, price, sell_price};
use kyper_sim::prelude::*;

use super::loadout_draft::{LoadoutDraft, LoadoutDrafts};
use super::profiles::Profiles;
use super::{
    CELL_WIDTH, Header, ICON_SIZE, LaunchButton, PRICE_WIDTH, PageSet, RowThing, ShownPlayer,
    catalog, cell, list, price_cell, spawn_list_header, spawn_thing,
};
use crate::key_hints::KeyHint;
use crate::scroll_list::{DOWN_TO_RULE, ListedRows, SCROLLBAR_SPACE, lead, spawn_scroll_list};
use crate::ui::{self, GAP, RowButton, TEXT_SIZE, UiFont, colors};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            fill_stash_list.in_set(PageSet::Fill),
            link_lists.in_set(PageSet::Link),
            (show_stash, enable_trade_buttons).in_set(PageSet::Show),
        ),
    )
    .add_observer(trade)
    .add_observer(sell_all);
}

/// Which way a thing goes: each list of the tab does one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TradeKind {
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

/// Trades one `thing` for the shown player, if they can ([`Trade::requests`]). On a row, what its
/// button and Enter or confirm on it do.
#[derive(Component, Event, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Trade {
    kind: TradeKind,
    thing: Thing,
}

impl Trade {
    /// The changes to `profile` this makes; none if it can't. What the player's `draft` takes
    /// is not for sale.
    fn requests(self, profile: &Profile, draft: &LoadoutDraft) -> Vec<ProfileRequest> {
        let Trade { kind, thing } = self;
        match kind {
            TradeKind::Sell => sell_requests(thing, 1, profile, draft),
            TradeKind::Buy if price(thing) > profile.stash.credits() => Vec::new(),
            TradeKind::Buy => vec![ProfileRequest::Buy(thing)],
        }
    }

    /// What the buttons do on its row; nothing if it can't be made.
    pub(super) fn hints(self, profile: &Profile, draft: &LoadoutDraft) -> Vec<KeyHint> {
        if self.requests(profile, draft).is_empty() {
            return Vec::new();
        }
        match self.kind {
            TradeKind::Sell => vec![KeyHint::Confirm("SELL"), KeyHint::QuickMove("SELL ALL")],
            TradeKind::Buy => vec![KeyHint::Confirm("BUY")],
        }
    }
}

/// The requests that sell up to `count` of `thing`, as far as the player's `draft` spares them;
/// none if it spares none.
fn sell_requests(
    thing: Thing,
    count: u32,
    profile: &Profile,
    draft: &LoadoutDraft,
) -> Vec<ProfileRequest> {
    let count = draft.spare_count(&profile.stash, thing).min(count);
    if count == 0 {
        return Vec::new();
    }
    let sell = ProfileRequest::Sell { thing, count };
    if profile.spare_count(thing) >= count {
        return vec![sell];
    }
    // The draft can't fly yet, and what it no longer takes still belongs to the ship that last
    // could: that one is given up.
    let free_ship = Loadout {
        carried: draft.carried.clone(),
        ..default()
    };
    vec![ProfileRequest::SetLoadout(Box::new(free_ship)), sell]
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

/// The caption of the list of the stash, which also says how much the loadout takes: the list
/// leaves that out.
#[derive(Component)]
struct StashCaption;

const BUTTON_WIDTH: f32 = 44.0;

pub(super) fn spawn_trade_tab(page: &mut ChildSpawnerCommands, font: &UiFont) {
    spawn_list_column(
        page,
        font,
        TradeKind::Sell,
        &[
            ("COUNT", CELL_WIDTH),
            ("PRICE", PRICE_WIDTH),
            ("", BUTTON_WIDTH),
            ("", BUTTON_WIDTH),
        ],
    );
    spawn_list_column(
        page,
        font,
        TradeKind::Buy,
        &[("PRICE", PRICE_WIDTH), ("", BUTTON_WIDTH)],
    );
}

/// A list under its caption, with its scrollbar.
fn spawn_list_column(
    page: &mut ChildSpawnerCommands,
    font: &UiFont,
    kind: TradeKind,
    cells: &[(&str, f32)],
) {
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
            .with_children(|header| match kind {
                TradeKind::Sell => {
                    spawn_list_header(header, font, "Your stash", StashCaption, cells);
                }
                TradeKind::Buy => spawn_list_header(header, font, "For sale", (), cells),
            });
        let rows = spawn_scroll_list(column, TradeList(kind));
        let mut rows = column.commands_mut().entity(rows);
        match kind {
            // Its rows come with the profile.
            TradeKind::Sell => _ = rows.insert(StashThings::default()),
            TradeKind::Buy => {
                rows.with_children(|rows| {
                    let things = catalog::things_by_kind_and_price();
                    for thing in things.into_iter().filter(|&thing| is_for_sale(thing)) {
                        spawn_row(rows, font, Trade { kind, thing });
                    }
                });
            }
        }
    });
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
        spawn_thing(row, font, thing);
        match kind {
            TradeKind::Sell => _ = row.spawn((SpareCount(thing), cell(font, "", CELL_WIDTH))),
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

/// Enter or confirm on the focused row. A click activates the row too, while it is [`Pressed`],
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

fn sell_all_on_key(sell: On<ui::QuickMove>, rows: Query<&Trade>, mut commands: Commands) {
    if let Ok(&Trade { kind, thing }) = rows.get(sell.entity)
        && kind == TradeKind::Sell
    {
        commands.trigger(SellAll(thing));
    }
}

fn sell_all(
    sell: On<SellAll>,
    player: Res<ShownPlayer>,
    drafts: Res<LoadoutDrafts>,
    mut profiles: Profiles,
) {
    let SellAll(thing) = *sell;
    let (Some(profile), Some(draft)) = (profiles.get(player.0), drafts.get(player.0, &profiles))
    else {
        return;
    };
    let requests = sell_requests(thing, u32::MAX, profile, &draft);
    if !requests.is_empty() {
        profiles.change(player.0, requests);
    }
}

fn trade(
    trade: On<Trade>,
    player: Res<ShownPlayer>,
    drafts: Res<LoadoutDrafts>,
    mut profiles: Profiles,
) {
    let (Some(profile), Some(draft)) = (profiles.get(player.0), drafts.get(player.0, &profiles))
    else {
        return;
    };
    let requests = trade.requests(profile, &draft);
    if !requests.is_empty() {
        profiles.change(player.0, requests);
    }
}

/// Respawns the rows of the stash when they list other things, keeping the focus on its thing.
fn fill_stash_list(
    mut commands: Commands,
    font: Res<UiFont>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<LoadoutDrafts>,
    rows: Query<&Trade>,
    mut lists: Query<(Entity, &mut StashThings)>,
    mut focus: ResMut<InputFocus>,
) {
    let Ok((list, mut shown)) = lists.single_mut() else {
        return;
    };
    let (Some(profile), Some(draft)) = (profiles.get(player.0), drafts.get(player.0, &profiles))
    else {
        return;
    };
    let focused = focus
        .get()
        .and_then(|focused| rows.get(focused).ok())
        .filter(|trade| trade.kind == TradeKind::Sell)
        .map(|trade| trade.thing);
    let things = stash_things(&profile.stash, &draft, focused);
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
fn stash_things(stash: &Stash, draft: &LoadoutDraft, focused: Option<Thing>) -> Vec<Thing> {
    let last_one = focused.and_then(|thing| match thing {
        Thing::DamagedPart(part) if stash.count(thing) == 0 => Some(part),
        Thing::DamagedPart(_)
        | Thing::Item(_)
        | Thing::Weapon(_)
        | Thing::Module(_)
        | Thing::Valuable(_)
        | Thing::Crystal(_) => None,
    });
    catalog::things_with_damaged(stash.damaged_parts().chain(last_one))
        .into_iter()
        .filter(|&thing| draft.spare_count(stash, thing) > 0 || focused == Some(thing))
        .collect()
}

fn show_stash(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<LoadoutDrafts>,
    mut counts: Query<(&SpareCount, &mut Text), Without<StashCaption>>,
    mut captions: Query<&mut Text, With<StashCaption>>,
) {
    let (Some(profile), Some(draft)) = (profiles.get(player.0), drafts.get(player.0, &profiles))
    else {
        return;
    };
    for (SpareCount(thing), mut text) in &mut counts {
        ui::set_text(
            &mut text,
            draft.spare_count(&profile.stash, *thing).to_string(),
        );
    }
    for mut text in &mut captions {
        let shown = match draft.gear().entries().map(|(_, count)| count).sum::<u32>() {
            0 => "░ YOUR STASH".into(),
            count => format!("░ YOUR STASH, {count} MORE IN YOUR LOADOUT"),
        };
        ui::set_text(&mut text, shown);
    }
}

/// A button is usable while its trade would change something.
fn enable_trade_buttons(
    mut commands: Commands,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<LoadoutDrafts>,
    rows: Query<&Trade>,
    buttons: Query<(Entity, &ChildOf, Has<InteractionDisabled>), With<RowButton>>,
) {
    if buttons.is_empty() {
        return;
    }
    let profile = profiles.get(player.0);
    let draft = drafts.get(player.0, &profiles);
    for (button, row, disabled) in &buttons {
        let Ok(trade) = rows.get(row.parent()) else {
            continue;
        };
        let enabled = profile
            .zip(draft.as_ref())
            .is_some_and(|(profile, draft)| !trade.requests(profile, draft).is_empty());
        ui::enable(&mut commands, button, disabled, enabled);
    }
}

/// Leads the focus through the lists: left and right go to the visible row of the other list at
/// the same height, up from the first row to the open tab, up from Launch and down from the
/// tabs to the row the focus was on last.
fn link_lists(
    focus: Res<InputFocus>,
    lists: Query<(Entity, &TradeList)>,
    rows: ListedRows,
    trades: Query<(), With<Trade>>,
    header: Header,
    launch: Single<Entity, With<LaunchButton>>,
    mut last_focused: Local<Option<Entity>>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    let list_of = |wanted: TradeKind| {
        let mut lists = lists.iter();
        lists.find_map(|(list, &TradeList(kind))| (kind == wanted).then_some(list))
    };
    let (Some(stash), Some(goods)) = (list_of(TradeKind::Sell), list_of(TradeKind::Buy)) else {
        return;
    };
    let launch = *launch;
    navigation.clear();
    if let Some(focused) = focus.get().filter(|&focused| trades.contains(focused)) {
        *last_focused = Some(focused);
    }
    for (list, other, inwards) in [
        (stash, goods, CompassOctant::East),
        (goods, stash, CompassOctant::West),
    ] {
        rows.link(list, header.open_tab(), launch, &mut navigation);
        for row in rows.of(list) {
            navigation.block_edge(row, inwards.opposite());
            lead(&mut navigation, row, inwards, rows.beside(other, row));
        }
    }
    // South too: rows scrolled out of view lie below it.
    for direction in [
        CompassOctant::East,
        CompassOctant::South,
        CompassOctant::West,
    ] {
        navigation.block_edge(launch, direction);
    }
    let first_visible = || {
        let mut visible = rows.visible(goods).into_iter().chain(rows.visible(stash));
        visible.next().map(|(row, _)| row)
    };
    let back = last_focused.filter(|&row| trades.contains(row));
    let back = back.or_else(first_visible);
    lead(&mut navigation, launch, CompassOctant::North, back);
    for item in header.items() {
        lead(&mut navigation, item, CompassOctant::South, back);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui_widgets::ButtonPlugin;
    use kyper_sim::fitting::{Core, Engine, Jets, StockFitting};

    use super::super::click::click;
    use super::super::loadout_draft::ShipSlot;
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
        let draft = LoadoutDraft::of(&profile.loadout);
        make_with(&draft, kind, thing, profile)
    }

    fn make_with(
        draft: &LoadoutDraft,
        kind: TradeKind,
        thing: Thing,
        profile: &mut Profile,
    ) -> bool {
        let requests = (Trade { kind, thing }).requests(profile, draft);
        let possible = !requests.is_empty();
        for request in requests {
            request.apply(profile, &HoldConfig::default(), &ModuleConfig::default());
        }
        possible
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
            fitting: LoadoutFitting::whole(&StockFitting::Light.fitting()),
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

    /// The large core is off the ship, which can't fly without it, and the profile keeps the ship
    /// that could.
    #[test]
    fn what_came_off_the_ship_sells() {
        let core = Thing::Module(Module::Core(Core::Large));
        let condition = ConditionPercent::WHOLE;
        let vectored_jets = Some(OwnPart {
            kind: Jets::Vectored,
            condition,
        });
        let vectored_engine = Some(OwnPart {
            kind: Engine::Vectored,
            condition,
        });
        let loadout = Loadout {
            fitting: LoadoutFitting::new(OwnParts {
                bow_jets: vectored_jets,
                core: Some(Core::Large),
                stern_jets: vectored_jets,
                stern_engine: vectored_engine,
                ..default()
            })
            .unwrap(),
            ..default()
        };
        let things: Vec<Thing> = loadout.gear().entries().map(|(thing, _)| thing).collect();
        let mut profile = profile_with(0, &things);
        profile.loadout = loadout;
        let draft = LoadoutDraft::of(&profile.loadout);
        let (draft, _) = draft.taken_off(ShipSlot::Core).unwrap();
        let engine = Thing::Module(Module::Engine(Engine::Vectored));
        assert!(!make_with(&draft, TradeKind::Sell, engine, &mut profile));
        assert!(make_with(&draft, TradeKind::Sell, core, &mut profile));
        assert_eq!(profile.stash.credits(), sell_price(core));
        assert_eq!(profile.loadout, Loadout::default());
        assert_eq!(profile.stash.count(engine), 1);
    }

    /// All that is on the free ship is worth nothing.
    #[test]
    fn free_parts_are_not_for_sale() {
        let mut profile = profile_with(0, &[]);
        for module in Module::ALL {
            assert!(!make(TradeKind::Sell, Thing::Module(module), &mut profile));
        }
        assert!(!make(
            TradeKind::Sell,
            Thing::Weapon(Loadout::FREE_WEAPON),
            &mut profile
        ));
        assert_eq!(profile.stash.credits(), 0);
    }

    /// Each list names its own buttons, and only while they do something.
    #[test]
    fn hints_name_what_the_focused_row_trades() {
        let profile = profile_with(price(KIT), &[LAUNCHER]);
        let draft = LoadoutDraft::of(&profile.loadout);
        let hints = |kind, thing| (Trade { kind, thing }).hints(&profile, &draft);
        assert_eq!(
            hints(TradeKind::Sell, LAUNCHER),
            [KeyHint::Confirm("SELL"), KeyHint::QuickMove("SELL ALL")]
        );
        assert_eq!(hints(TradeKind::Sell, KIT), [], "sold out");
        assert_eq!(hints(TradeKind::Buy, KIT), [KeyHint::Confirm("BUY")]);
        assert_eq!(hints(TradeKind::Buy, LAUNCHER), [], "too expensive");
    }

    #[test]
    fn a_sold_out_row_stays_while_it_has_the_focus() {
        let mut profile = profile_with(0, &[ENGINE, KIT]);
        let draft = LoadoutDraft::of(&profile.loadout);
        let stash_things =
            |profile: &Profile, focused| super::stash_things(&profile.stash, &draft, focused);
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
            app.world_mut().trigger(ui::QuickMove { entity });
            app.world_mut().flush();
            assert_eq!(sold(&mut app), expected);
        }
    }

    /// Traders take damaged parts for less, but have none.
    #[test]
    fn damaged_parts_are_only_sold() {
        let worn = Thing::DamagedPart(DamagedPart {
            module: Module::Engine(Engine::Large),
            condition: ConditionPercent::new(60),
        });
        let mut profile = profile_with(10_000, &[worn, ENGINE]);
        let before = profile.clone();
        make(TradeKind::Buy, worn, &mut profile);
        assert_eq!(profile, before);
        assert!(make(TradeKind::Sell, worn, &mut profile));
        assert_eq!(profile.stash.count(worn), 0);
        assert_eq!(profile.stash.count(ENGINE), 1);
        assert_eq!(profile.stash.credits(), 10_000 + sell_price(worn));
        assert!(sell_price(worn) < sell_price(ENGINE));
    }
}
