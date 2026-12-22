//! The hold tab: the items and spare weapons to take in, bought as they are taken if the
//! stash has none left, beside what is packed so far.

use bevy::{prelude::*, ui_widgets::Button};
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Profile, price, sell_price};
use kyper_sim::prelude::*;

use super::configurator::SpineDrafts;
use super::profiles::Profiles;
use super::{
    ARROW_WIDTH, KeyHint, KeyHints, PageSet, RowThing, ShownPlayer, cell, icon, list, row_name,
    spawn_list_header, stash_count_text,
};
use crate::icons::accent_color;
use crate::ui::{self, DIM, GAP, PAPER, Step, TEXT, UiFont};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, show_hold.in_set(PageSet::Show));
}

/// Right takes one of this thing in, left puts one back.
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
                let count = carried_count(&loadout.carried, thing);
                PackedThing {
                    thing,
                    count,
                    grams: hold_config.grams(thing) * count,
                    credits: price(thing).unwrap_or(0) * u64::from(count),
                }
            })
            .filter(|packed| packed.count > 0)
            .collect();
        Self {
            things,
            capacity_grams: stats.hold_capacity_grams,
            room_for_crystals: stats.hold_capacity_grams.saturating_sub(taken)
                / hold_config.crystal_grams.max(1),
            canisters: stats.canister_mounts.len(),
        }
    }

    fn grams(&self) -> u32 {
        self.things.iter().map(|packed| packed.grams).sum()
    }
}

/// What can go into the hold: every item, and every weapon as a spare.
fn things() -> impl Iterator<Item = Thing> {
    let items = ItemKind::ALL.into_iter().map(Thing::Item);
    items.chain(WeaponKind::ALL.map(Thing::Weapon))
}

fn carried_count(carried: &Gear, thing: Thing) -> u32 {
    match thing {
        Thing::Item(kind) => carried.count(kind),
        Thing::Weapon(kind) => carried.weapon_count(kind),
        Thing::Module(module) => carried.module_count(module),
    }
}

/// What taking one more `thing` in changes, buying it if the stash has none left; nothing if
/// the hold is full or the credits aren't enough.
fn taking(
    profile: &Profile,
    thing: Thing,
    hold_config: &HoldConfig,
    modules: &ModuleConfig,
) -> Vec<ProfileRequest> {
    let mut loadout = profile.loadout.clone();
    loadout.carried.push(thing);
    // What doesn't fit, or isn't there, would be trimmed.
    if profile.stash.fit(&loadout, hold_config, modules) == loadout {
        return vec![ProfileRequest::SetLoadout(loadout)];
    }
    let mut stash = profile.stash.clone();
    if stash.buy(thing) && stash.fit(&loadout, hold_config, modules) == loadout {
        return vec![
            ProfileRequest::Buy(thing),
            ProfileRequest::SetLoadout(loadout),
        ];
    }
    Vec::new()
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
        let cells = ["", "TAKE", "", "STASH", "BUY", "SELL", "KG"];
        spawn_list_header(table, font, "Items", (), &cells);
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
        table.spawn((
            KeyHints(vec![KeyHint::Take, KeyHint::SellOne]),
            font.text("", TEXT, DIM),
            Node {
                margin: UiRect::top(px(GAP / 2.0)),
                ..default()
            },
        ));
    });
    page.spawn((
        PackedList::default(),
        Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            row_gap: px(GAP),
            ..list()
        },
    ));
}

/// A thing: `< taken >`, how many the stash holds, its prices and its weight.
fn spawn_row(rows: &mut ChildSpawnerCommands, font: &UiFont, thing: Thing) {
    let credits =
        |price: Option<u64>, free: &str| price.map_or(free.into(), |price| price.to_string());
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
    .observe(ui::step_on_activate)
    .observe(step_taken)
    .observe(sell_one)
    .with_children(|row| {
        row.spawn(icon(thing));
        row.spawn(row_name(font, ui::thing_name(thing)));
        spawn_arrow(row, font, -1);
        row.spawn(cell(font, "", TakenCount(thing)));
        spawn_arrow(row, font, 1);
        row.spawn(cell(font, "", StashCount(thing)));
        row.spawn(cell(font, &credits(price(thing), "FREE"), ()));
        row.spawn(cell(font, &credits(sell_price(thing), ""), ()));
        row.spawn(cell(font, "", Weight(thing)));
    });
}

/// Shows what one of a thing weighs.
#[derive(Component, Debug, Clone, Copy)]
struct Weight(Thing);

fn spawn_arrow(row: &mut ChildSpawnerCommands, font: &UiFont, by: i32) {
    let caption = if by < 0 { "<" } else { ">" };
    row.spawn((
        ui::StepArrow(by),
        Button,
        font.text(caption, TEXT, PAPER),
        TextLayout::justify(Justify::Center),
        Node {
            width: px(ARROW_WIDTH),
            ..default()
        },
    ))
    .observe(ui::step_from_arrow);
}

fn step_taken(
    step: On<Step>,
    rows: Query<&HoldRow>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
    drafts: Res<SpineDrafts>,
) {
    let (Ok(&HoldRow(thing)), Some(profile)) = (rows.get(step.entity), profiles.get(player.0))
    else {
        return;
    };
    let mut profile = profile.clone();
    // The draft's fitting, in case the server hasn't sent it back yet.
    if let Some(fitting) = drafts.loadout_fitting(player.0, &profile.stash) {
        profile.loadout.fitting = fitting;
    }
    let requests = if step.by > 0 {
        taking(&profile, thing, &profiles.hold_config, &profiles.modules)
    } else if profile.loadout.carried.remove(thing) {
        vec![ProfileRequest::SetLoadout(profile.loadout)]
    } else {
        Vec::new()
    };
    if !requests.is_empty() {
        profiles.change(player.0, requests);
    }
}

fn sell_one(
    sell: On<ui::SellOne>,
    rows: Query<&HoldRow>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
) {
    if let Ok(&HoldRow(thing)) = rows.get(sell.entity) {
        profiles.change(player.0, [ProfileRequest::Sell(thing)]);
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
            let count = carried_count(&profile.loadout.carried, *thing);
            ui::set_text(&mut text, count.to_string());
        } else if let Some(StashCount(thing)) = stash {
            ui::set_text(&mut text, stash_count_text(&profile.stash, *thing));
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
                TEXT,
                PAPER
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
            BorderColor::all(ui::RULE),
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
                    BorderColor::all(ui::INK),
                ));
            }
        });
    column.spawn(list()).with_children(|rows| {
        if packed.things.is_empty() {
            rows.spawn(font.text("NOTHING YET", TEXT, DIM));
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
                row.spawn(cell(font, &format!("{credits} CR"), ()));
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
                children![font.text(caption, TEXT, DIM), font.text(value, TEXT, PAPER),],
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
    use super::*;

    fn configs() -> (HoldConfig, ModuleConfig) {
        (HoldConfig::default(), ModuleConfig::default())
    }

    fn take(profile: &mut Profile, thing: Thing) -> usize {
        let (hold_config, modules) = configs();
        let requests = taking(profile, thing, &hold_config, &modules);
        let count = requests.len();
        for request in requests {
            request.apply(profile, &hold_config, &modules);
        }
        count
    }

    fn profile_with(credits: u32, items: Vec<ItemKind>) -> Profile {
        let mut profile = Profile::default();
        profile.stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, credits),
            extracted: Gear { items, ..default() },
            ..default()
        });
        profile
    }

    #[test]
    fn taking_buys_only_what_the_stash_lacks() {
        let kit = Thing::Item(ItemKind::RepairKit);
        let cost = price(kit).unwrap();
        let mut profile = profile_with(cost as u32, vec![ItemKind::RepairKit]);
        let credits = profile.stash.credits();

        assert_eq!(take(&mut profile, kit), 1, "from the stash");
        assert_eq!(profile.stash.credits(), credits);
        while profile.stash.credits() >= cost {
            assert_eq!(take(&mut profile, kit), 2, "bought");
        }
        let taken = profile.loadout.carried.count(ItemKind::RepairKit);
        assert_eq!(taken, profile.stash.item_count(ItemKind::RepairKit));
        assert_eq!(take(&mut profile, kit), 0, "out of credits");
    }

    /// A full hold takes no more, and nothing is bought for it.
    #[test]
    fn a_full_hold_buys_nothing() {
        let kit = Thing::Item(ItemKind::RepairKit);
        let mut profile = profile_with(1_000_000, Vec::new());
        while take(&mut profile, kit) > 0 {}
        let credits = profile.stash.credits();
        assert!(credits > price(kit).unwrap());
        assert_eq!(take(&mut profile, kit), 0);
        assert_eq!(profile.stash.credits(), credits);

        let (hold_config, modules) = configs();
        let packed = Packed::new(&profile.loadout, &hold_config, &modules);
        assert!(packed.grams() <= packed.capacity_grams);
        assert!(packed.capacity_grams - packed.grams() < hold_config.grams(kit));
    }
}
