//! The hold tab: the crystals, items and spare weapons to take in from the stash, buy into it and sell
//! out of it, beside what is packed so far.

use bevy::{
    prelude::*,
    ui::{InteractionDisabled, Pressed},
    ui_widgets::Activate,
};
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Profile, price, sell_price};
use kyper_sim::prelude::*;

use super::configurator::SpineDrafts;
use super::profiles::Profiles;
use super::{
    ARROW_WIDTH, CELL_WIDTH, ICON_SIZE, KeyHint, KeyHints, PRICE_WIDTH, PageSet, RowThing,
    ShownPlayer, cell, icon, list, price_cell, row_name, spawn_list_header,
};
use crate::icons::accent_color;
use crate::ui::{self, GAP, RowButton, Step, TEXT_SIZE, UiFont, colors};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (show_hold, enable_row_buttons).in_set(PageSet::Show),
    )
    .add_observer(trade);
}

/// The row of a thing. Clicking it only focuses it; its buttons and the keys [`Trade`].
#[derive(Component, Debug, Clone, Copy)]
struct HoldRow(Thing);

/// Shows how many of a thing the hold takes.
#[derive(Component, Debug, Clone, Copy)]
struct TakenCount(Thing);

/// Shows how many of a thing the stash holds, those taken included.
#[derive(Component, Debug, Clone, Copy)]
struct StashCount(Thing);

/// What is packed, respawned when it changes.
#[derive(Component, Default)]
struct PackedList(Option<Packed>);

/// What the hold takes, and how much more it could.
#[derive(Debug, Clone, PartialEq)]
struct Packed {
    /// Each thing with its count, in the order of the table.
    things: Vec<PackedThing>,
    capacity_grams: u32,
    room_for_crystals: u32,
    canisters: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct PackedThing {
    thing: Thing,
    count: u32,
    grams: u32,
    credits: u64,
}

impl Packed {
    fn new(loadout: &Loadout, hold_config: &HoldConfig, modules: &ModuleConfig) -> Self {
        let stats = ShipStats::new(&loadout.fitting.fitting(), modules);
        let taken = hold_config.gear_grams(&loadout.carried);
        let things = things()
            .map(|thing| {
                let count = loadout.carried.count_of(thing);
                PackedThing {
                    thing,
                    count,
                    grams: hold_config.grams(thing) * count,
                    credits: price(thing) * u64::from(count),
                }
            })
            .filter(|packed| packed.count > 0)
            .collect();
        Self {
            things,
            capacity_grams: stats.whole.hold_capacity_grams,
            room_for_crystals: stats.whole.hold_capacity_grams.saturating_sub(taken)
                / hold_config.crystal_grams.max(1),
            canisters: stats.canister_mounts.len(),
        }
    }

    fn grams(&self) -> u32 {
        self.things.iter().map(|packed| packed.grams).sum()
    }
}

/// What can go into the hold: crystals, every item, and every weapon as a spare.
fn things() -> impl Iterator<Item = Thing> {
    let crystals = CrystalKind::BY_WORTH.into_iter().map(Thing::Crystal);
    crystals
        .chain(ItemKind::ALL.map(Thing::Item))
        .chain(WeaponKind::ALL.map(Thing::Weapon))
}

/// Crystals a step moves between the stash and the hold: they come by the hundred.
pub(super) const CRYSTALS_PER_STEP: u32 = 10;

/// How many of `thing` a step moves between the stash and the hold, at most.
fn step_count(thing: Thing) -> u32 {
    match thing {
        Thing::Crystal(_) => CRYSTALS_PER_STEP,
        Thing::Item(_) | Thing::Weapon(_) | Thing::Module(_) => 1,
    }
}

/// Moves `thing` between the hold and the stash, a step at a time ([`step_count`]), or one
/// between the stash and the trader, for the shown player.
/// Does nothing if [`TradeKind::request`] has nothing to ask for.
#[derive(Event, Debug, Clone, Copy)]
struct Trade {
    kind: TradeKind,
    thing: Thing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TradeKind {
    /// Out of the hold; it stays in the stash.
    PutBack,
    /// Into the hold, from what the stash has left.
    Take,
    /// Into the stash.
    Buy,
    /// Out of the stash, but not what the hold or the ship takes.
    Sell,
}

impl TradeKind {
    /// The change to `profile` this makes with `thing`; `None` if it can't.
    fn request(
        self,
        thing: Thing,
        profile: &Profile,
        hold_config: &HoldConfig,
        modules: &ModuleConfig,
    ) -> Option<ProfileRequest> {
        match self {
            TradeKind::PutBack => {
                let mut loadout = profile.loadout.clone();
                let put_back = loadout.carried.take(thing, step_count(thing));
                (put_back > 0).then_some(ProfileRequest::SetLoadout(loadout))
            }
            TradeKind::Take => {
                // What doesn't fit, or isn't there, would be trimmed.
                let fit = |loadout| profile.stash.fit(&loadout, hold_config, modules);
                let with = |count| {
                    let mut loadout = profile.loadout.clone();
                    loadout.carried.add(thing, count);
                    loadout
                };
                let taken = fit(with(step_count(thing)))
                    .carried
                    .count_of(thing)
                    .saturating_sub(profile.loadout.carried.count_of(thing));
                let loadout = with(taken);
                let fits = taken > 0 && fit(loadout.clone()) == loadout;
                fits.then_some(ProfileRequest::SetLoadout(loadout))
            }
            TradeKind::Buy => {
                let affordable = price(thing) <= profile.stash.credits();
                affordable.then_some(ProfileRequest::Buy(thing))
            }
            TradeKind::Sell => {
                let sells = profile.spare_count(thing) > 0;
                sells.then_some(ProfileRequest::Sell { thing, count: 1 })
            }
        }
    }
}

const TABLE_WIDTH: f32 = 610.0;

pub(super) fn spawn_hold_tab(page: &mut ChildSpawnerCommands, font: &UiFont) {
    page.spawn(Node {
        width: px(TABLE_WIDTH),
        flex_shrink: 0.0,
        row_gap: px(GAP / 2.0),
        ..list()
    })
    .with_children(|table| {
        let cells = [
            ("", ARROW_WIDTH),
            ("TAKE", CELL_WIDTH),
            ("", ARROW_WIDTH),
            ("STASH", CELL_WIDTH),
            ("BUY", PRICE_WIDTH),
            ("SELL", PRICE_WIDTH),
            ("KG", CELL_WIDTH),
        ];
        spawn_list_header(table, font, "Crystals", (), &cells);
        table.spawn(list()).with_children(|rows| {
            for kind in CrystalKind::BY_WORTH {
                spawn_row(rows, font, Thing::Crystal(kind));
            }
        });
        spawn_list_header(table, font, "Items", (), &[]);
        table.spawn(list()).with_children(|rows| {
            for kind in ItemKind::ALL {
                spawn_row(rows, font, Thing::Item(kind));
            }
        });
        spawn_list_header(table, font, "Spare weapons", (), &[]);
        table.spawn(list()).with_children(|rows| {
            for kind in WeaponKind::ALL {
                spawn_row(rows, font, Thing::Weapon(kind));
            }
        });
    });
    page.spawn(Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        justify_content: JustifyContent::SpaceBetween,
        ..list()
    })
    .with_children(|side| {
        side.spawn((
            PackedList::default(),
            Node {
                row_gap: px(GAP),
                ..list()
            },
        ));
        side.spawn((
            KeyHints(vec![KeyHint::Take, KeyHint::BuyOne, KeyHint::SellOne]),
            font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
        ));
    });
}

/// A thing: `< taken >`, how many the stash holds, its prices (buttons that buy and sell one)
/// and its weight.
fn spawn_row(rows: &mut ChildSpawnerCommands, font: &UiFont, thing: Thing) {
    rows.spawn((
        HoldRow(thing),
        RowThing(thing),
        ui::MenuItem,
        // Nothing beside it to move the focus to.
        ui::Stepper::Direct,
        Node {
            padding: UiRect::axes(px(GAP / 2.0), px(1)),
            column_gap: px(GAP / 2.0),
            align_items: AlignItems::Center,
            ..default()
        },
    ))
    .observe(trade_on_step)
    .observe(buy_on_confirm)
    .observe(sell_on_key)
    .with_children(|row| {
        row.spawn(icon(thing));
        row.spawn(row_name(font, ui::thing_name(thing)));
        spawn_trade_button(row, font, thing, TradeKind::PutBack, "<");
        row.spawn(cell(font, "", TakenCount(thing)));
        spawn_trade_button(row, font, thing, TradeKind::Take, ">");
        row.spawn(cell(font, "", StashCount(thing)));
        for (kind, credits) in [
            (TradeKind::Buy, price(thing)),
            (TradeKind::Sell, sell_price(thing)),
        ] {
            spawn_trade_button(row, font, thing, kind, &format!("{credits} CR"));
        }
        row.spawn(cell(font, "", Weight(thing)));
    });
}

/// Shows what one of a thing weighs.
#[derive(Component, Debug, Clone, Copy)]
struct Weight(Thing);

/// Makes its trade when clicked.
#[derive(Component, Debug, Clone, Copy)]
struct TradeButton(Trade);

fn spawn_trade_button(
    row: &mut ChildSpawnerCommands,
    font: &UiFont,
    thing: Thing,
    kind: TradeKind,
    caption: &str,
) {
    let (width, justify_content) = match kind {
        TradeKind::PutBack | TradeKind::Take => (ARROW_WIDTH, JustifyContent::Center),
        TradeKind::Buy | TradeKind::Sell => (PRICE_WIDTH, JustifyContent::End),
    };
    row.spawn((
        RowButton,
        TradeButton(Trade { kind, thing }),
        Node {
            width: px(width),
            height: px(ICON_SIZE),
            flex_shrink: 0.0,
            border: UiRect::all(px(1)),
            padding: UiRect::horizontal(px(3)),
            justify_content,
            align_items: AlignItems::Center,
            ..default()
        },
        children![font.text(caption, TEXT_SIZE, colors::TEXT)],
    ))
    .observe(trade_on_click);
}

fn trade_on_click(activate: On<Activate>, buttons: Query<&TradeButton>, mut commands: Commands) {
    if let Ok(&TradeButton(trade)) = buttons.get(activate.entity) {
        commands.trigger(trade);
    }
}

fn trade_on_step(step: On<Step>, rows: Query<&HoldRow>, mut commands: Commands) {
    if let Ok(&HoldRow(thing)) = rows.get(step.entity) {
        let kind = match step.by > 0 {
            true => TradeKind::Take,
            false => TradeKind::PutBack,
        };
        commands.trigger(Trade { kind, thing });
    }
}

/// Enter or South on the focused row buys one. A click activates the row too, while it is
/// [`Pressed`], but only focuses it.
fn buy_on_confirm(
    activate: On<Activate>,
    rows: Query<&HoldRow, Without<Pressed>>,
    mut commands: Commands,
) {
    if let Ok(&HoldRow(thing)) = rows.get(activate.entity) {
        let kind = TradeKind::Buy;
        commands.trigger(Trade { kind, thing });
    }
}

fn sell_on_key(sell: On<ui::SellFocused>, rows: Query<&HoldRow>, mut commands: Commands) {
    if let Ok(&HoldRow(thing)) = rows.get(sell.entity) {
        let kind = TradeKind::Sell;
        commands.trigger(Trade { kind, thing });
    }
}

/// The shown player's profile, with the ship of their draft in case the server hasn't sent
/// it back yet.
fn drafted_profile(player: usize, profiles: &Profiles, drafts: &SpineDrafts) -> Option<Profile> {
    let mut profile = profiles.get(player)?.clone();
    if let Some(loadout) = drafts.loadout(player, &profile) {
        profile.loadout = loadout;
    }
    Some(profile)
}

fn trade(
    trade: On<Trade>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
    drafts: Res<SpineDrafts>,
) {
    let Trade { kind, thing } = *trade;
    let request = drafted_profile(player.0, &profiles, &drafts).and_then(|profile| {
        kind.request(thing, &profile, &profiles.hold_config, &profiles.modules)
    });
    if let Some(request) = request {
        profiles.change(player.0, [request]);
    }
}

/// A button is usable while its trade would change something.
fn enable_row_buttons(
    mut commands: Commands,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<SpineDrafts>,
    buttons: Query<(Entity, &TradeButton, Has<InteractionDisabled>)>,
) {
    if buttons.is_empty() {
        return;
    }
    let profile = drafted_profile(player.0, &profiles, &drafts);
    for (button, &TradeButton(Trade { kind, thing }), disabled) in &buttons {
        let enabled = profile.as_ref().is_some_and(|profile| {
            let request = kind.request(thing, profile, &profiles.hold_config, &profiles.modules);
            request.is_some()
        });
        ui::enable(&mut commands, button, disabled, enabled);
    }
}

fn show_hold(
    mut commands: Commands,
    font: Res<UiFont>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    mut cells: Query<(&mut Text, AnyOf<(&TakenCount, &StashCount, &Weight)>)>,
    mut lists: Query<(Entity, &mut PackedList)>,
) {
    let Some(profile) = profiles.get(player.0) else {
        return;
    };
    for (mut text, (taken, stash, weight)) in &mut cells {
        if let Some(TakenCount(thing)) = taken {
            let count = profile.loadout.carried.count_of(*thing);
            ui::set_text(&mut text, count.to_string());
        } else if let Some(StashCount(thing)) = stash {
            ui::set_text(&mut text, profile.stash.count(*thing).to_string());
        } else if let Some(Weight(thing)) = weight {
            ui::set_text(&mut text, kilograms(profiles.hold_config.grams(*thing)));
        }
    }
    for (entity, mut shown) in &mut lists {
        let packed = Packed::new(&profile.loadout, &profiles.hold_config, &profiles.modules);
        if shown.0.as_ref() == Some(&packed) {
            continue;
        }
        commands.entity(entity).despawn_related::<Children>();
        commands
            .entity(entity)
            .with_children(|column| spawn_packed(column, &font, &packed));
        shown.0 = Some(packed);
    }
}

fn kilograms(grams: u32) -> String {
    format!("{:.2}", grams as f32 / 1000.0)
}

fn spawn_packed(column: &mut ChildSpawnerCommands, font: &UiFont, packed: &Packed) {
    column.spawn((
        spread(),
        children![
            font.label("Packed"),
            font.text(
                format!(
                    "{} / {} KG",
                    kilograms(packed.grams()),
                    kilograms(packed.capacity_grams)
                ),
                TEXT_SIZE,
                colors::TEXT
            ),
        ],
    ));
    // Each thing's run as long as its share of the hold.
    column
        .spawn((
            Node {
                height: px(9),
                border: UiRect::bottom(px(1)),
                ..default()
            },
            BorderColor::all(colors::LINE),
        ))
        .with_children(|gauge| {
            for PackedThing { thing, grams, .. } in &packed.things {
                let share = *grams as f32 / packed.capacity_grams.max(1) as f32;
                gauge.spawn((
                    Node {
                        width: percent(share * 100.0),
                        border: UiRect::right(px(1)),
                        ..default()
                    },
                    BackgroundColor(accent_color(*thing)),
                    BorderColor::all(colors::MENU_BACKGROUND),
                ));
            }
        });
    column.spawn(list()).with_children(|rows| {
        if packed.things.is_empty() {
            rows.spawn(font.text("NOTHING YET", TEXT_SIZE, colors::SECONDARY_TEXT));
        }
        for PackedThing {
            thing,
            count,
            grams,
            credits,
        } in &packed.things
        {
            rows.spawn(Node {
                column_gap: px(GAP),
                align_items: AlignItems::Center,
                padding: UiRect::vertical(px(1)),
                ..default()
            })
            .with_children(|row| {
                row.spawn(icon(*thing)).entry::<ImageNode>().and_modify({
                    let color = accent_color(*thing);
                    move |mut image| image.color = color
                });
                row.spawn(row_name(font, ui::thing_name(*thing)));
                row.spawn(cell(font, &count.to_string(), ()));
                row.spawn(price_cell(font, &format!("{credits} CR")));
                row.spawn(cell(font, &kilograms(*grams), ()));
            });
        }
    });
    column.spawn(ui::rule());
    let worth: u64 = packed.things.iter().map(|packed| packed.credits).sum();
    column.spawn(list()).with_children(|sums| {
        for (caption, value) in [
            (
                "ROOM LEFT",
                format!("{} CRYSTALS", packed.room_for_crystals),
            ),
            (
                "CANISTERS",
                match packed.canisters {
                    0 => "NO MOUNTS".into(),
                    mounts => format!("{mounts} MOUNTS, ON TOP OF THE HOLD"),
                },
            ),
            ("WORTH", format!("{worth} CR")),
        ] {
            sums.spawn((
                spread(),
                children![
                    font.text(caption, TEXT_SIZE, colors::SECONDARY_TEXT),
                    font.text(value, TEXT_SIZE, colors::TEXT),
                ],
            ));
        }
    });
}

/// Its children pushed to either end.
fn spread() -> Node {
    Node {
        justify_content: JustifyContent::SpaceBetween,
        ..default()
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui_widgets::ButtonPlugin;

    use super::super::click::click;
    use super::*;

    fn configs() -> (HoldConfig, ModuleConfig) {
        (HoldConfig::default(), ModuleConfig::default())
    }

    /// Makes a trade with `thing`; returns whether there was one to make.
    fn make(kind: TradeKind, thing: Thing, profile: &mut Profile) -> bool {
        let (hold_config, modules) = configs();
        let request = kind.request(thing, profile, &hold_config, &modules);
        let possible = request.is_some();
        if let Some(request) = request {
            request.apply(profile, &hold_config, &modules);
        }
        possible
    }

    fn profile_with(credits: u32, items: Vec<ItemKind>) -> Profile {
        let mut profile = Profile::default();
        let mut crystals = Gear::default();
        crystals.add(COMMON, credits);
        profile.stash.put(&crystals);
        assert_eq!(profile.sell(COMMON, credits), credits);
        profile.stash.put(&Gear { items, ..default() });
        profile
    }

    const KIT: Thing = Thing::Item(ItemKind::RepairKit);
    const COMMON: Thing = Thing::Crystal(CrystalKind::Common);

    /// Ten at a time, and what is left of the stack or fits at the end.
    #[test]
    fn crystals_move_by_the_ten() {
        let mut profile = profile_with(0, Vec::new());
        let mut crystals = Gear::default();
        crystals.add(COMMON, 25);
        profile.stash.put(&crystals);
        for taken in [10, 20, 25] {
            assert!(make(TradeKind::Take, COMMON, &mut profile));
            assert_eq!(profile.loadout.carried.count_of(COMMON), taken);
        }
        assert!(!make(TradeKind::Take, COMMON, &mut profile), "none left");
        assert!(make(TradeKind::PutBack, COMMON, &mut profile));
        assert_eq!(profile.loadout.carried.count_of(COMMON), 15);

        crystals.add(COMMON, 1000);
        profile.stash.put(&crystals);
        while make(TradeKind::Take, COMMON, &mut profile) {}
        let (hold_config, modules) = configs();
        let packed = Packed::new(&profile.loadout, &hold_config, &modules);
        assert_eq!(packed.room_for_crystals, 0);
    }

    #[test]
    fn taking_stops_at_what_the_stash_holds_and_never_buys() {
        let mut profile = profile_with(1_000, vec![ItemKind::RepairKit; 2]);
        let stash = profile.stash.clone();

        assert!(make(TradeKind::Take, KIT, &mut profile));
        assert!(make(TradeKind::Take, KIT, &mut profile));
        assert!(!make(TradeKind::Take, KIT, &mut profile), "none left");
        assert_eq!(profile.loadout.carried.count(ItemKind::RepairKit), 2);
        assert!(make(TradeKind::PutBack, KIT, &mut profile));
        assert_eq!(profile.loadout.carried.count(ItemKind::RepairKit), 1);
        assert_eq!(profile.stash, stash);
    }

    #[test]
    fn a_full_hold_takes_no_more() {
        let mut profile = profile_with(0, vec![ItemKind::RepairKit; 1_000]);
        while make(TradeKind::Take, KIT, &mut profile) {}

        let (hold_config, modules) = configs();
        let packed = Packed::new(&profile.loadout, &hold_config, &modules);
        assert!(profile.stash.item_count(ItemKind::RepairKit) > packed.things[0].count);
        assert!(packed.grams() <= packed.capacity_grams);
        assert!(packed.capacity_grams - packed.grams() < hold_config.grams(KIT));
    }

    #[test]
    fn buying_leaves_the_loadout_alone_and_stops_at_the_credits() {
        let cost = price(KIT);
        let mut profile = profile_with(cost as u32 * 2, Vec::new());
        let loadout = profile.loadout.clone();

        assert!(make(TradeKind::Buy, KIT, &mut profile));
        assert!(make(TradeKind::Buy, KIT, &mut profile));
        assert!(!make(TradeKind::Buy, KIT, &mut profile), "out of credits");
        assert_eq!(profile.stash.credits(), 0);
        assert_eq!(profile.stash.item_count(ItemKind::RepairKit), 2);
        assert_eq!(profile.loadout, loadout);
    }

    #[test]
    fn what_is_taken_is_put_back_before_it_sells() {
        let mut profile = profile_with(0, vec![ItemKind::RepairKit; 2]);
        make(TradeKind::Take, KIT, &mut profile);

        assert!(make(TradeKind::Sell, KIT, &mut profile));
        assert!(!make(TradeKind::Sell, KIT, &mut profile), "taken");
        assert!(make(TradeKind::PutBack, KIT, &mut profile));
        assert!(make(TradeKind::Sell, KIT, &mut profile));
        assert!(!make(TradeKind::Sell, KIT, &mut profile), "none left");
    }

    /// The row's mouse click and its keys both arrive as [`Activate`].
    #[test]
    fn a_click_on_the_row_trades_nothing_and_its_button_and_keys_do() {
        #[derive(Resource, Default)]
        struct Traded(Vec<TradeKind>);

        let mut app = App::new();
        app.add_plugins(ButtonPlugin)
            .init_resource::<Traded>()
            .add_observer(|trade: On<Trade>, mut traded: ResMut<Traded>| {
                traded.0.push(trade.kind);
            });
        let row = app
            .world_mut()
            .spawn((HoldRow(KIT), ui::MenuItem))
            .observe(buy_on_confirm)
            .id();
        let kind = TradeKind::Sell;
        let sell_button = app
            .world_mut()
            .spawn((
                RowButton,
                TradeButton(Trade { kind, thing: KIT }),
                ChildOf(row),
            ))
            .observe(trade_on_click)
            .id();
        let traded =
            |app: &mut App| std::mem::take(&mut app.world_mut().resource_mut::<Traded>().0);

        click(&mut app, row);
        assert_eq!(traded(&mut app), []);
        app.world_mut().trigger(Activate { entity: row });
        app.world_mut().flush();
        assert_eq!(traded(&mut app), [TradeKind::Buy]);
        click(&mut app, sell_button);
        assert_eq!(traded(&mut app), [TradeKind::Sell]);
        app.world_mut()
            .entity_mut(sell_button)
            .insert(InteractionDisabled);
        click(&mut app, sell_button);
        assert_eq!(traded(&mut app), []);
    }
}
