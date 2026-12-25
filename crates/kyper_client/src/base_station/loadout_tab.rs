//! The LOADOUT tab (`docs/PLAN.md` §11.8): the stash on the left, what the hold takes in in the
//! middle, and on the right the ship, drawn with its slots ([`super::ship_drawing`]) beside its
//! stats. Everything here moves things between the three; buying and selling are on TRADE.
//!
//! A thing goes onto the ship from either end: pick a slot, and the stash lists what fits it, or
//! pick a thing in the stash, and the slots that take it light up ([`Picked`]). The focus goes
//! along to the other side, and back once the thing is fitted; moving it anywhere else lets go
//! of what was picked. A double click on a thing in the stash fits it at once, where it most
//! likely goes ([`LoadoutDraft::best_slot`]). Items go straight into the hold, and weapons either
//! way.
//!
//! Damaged parts are repaired here, for credits: with the slot picked if they are on the ship, from
//! their row if they are in the stash, or all at once ([`RepairAllButton`]).

use bevy::{
    ecs::system::SystemParam,
    input_focus::{FocusCause, InputFocus, directional_navigation::DirectionalNavigationMap},
    math::CompassOctant,
    picking::{PickingSettings, pointer::PointerButton},
    prelude::*,
    ui::{InteractionDisabled, Pressed},
    ui_widgets::Activate,
};
use kyper_profile::repair_cost;
use kyper_sim::prelude::*;

use super::color_swatches::{ColorSwatch, show_color_swatches, spawn_color_swatches};
use super::fitting_stats::spawn_fitting_stats;
use super::loadout_draft::{
    LoadoutDraft, LoadoutDrafts, ShipSlot, all_damaged_parts, repair_costs,
};
use super::profiles::Profiles;
use super::ship_drawing::{
    self, CROSS, SHEET_SIZE, SLOT_CONE, SlotNode, draw_ship, neighbour, show_slots,
    spawn_drafting_sheet,
};
use super::station_tab::StationRow;
use super::{
    ARROW_WIDTH, COUNT_WIDTH, Description, FreePart, ICON_SIZE, LaunchButton, PageSet, RowThing,
    ShownPlayer, Tab, catalog, cell, icon, list, row_name, spawn_thing,
};
use crate::GameState;
use crate::controls_screen::{self, ControlsScreen};
use crate::icons::accent_color;
use crate::key_hints::KeyHint;
use crate::scroll_list::{DOWN_TO_RULE, ListedRows, lead, spawn_scroll_list};
use crate::ui::{self, GAP, QuickMove, RowButton, TEXT_SIZE, UiFont, colors};
use crate::units;

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<LoadoutDrafts>()
        .init_resource::<Picked>()
        .init_resource::<FocusPlan>()
        .init_resource::<StashPress>()
        .init_resource::<ship_drawing::PreviewMaterials>()
        .add_systems(OnEnter(GameState::BaseStation), ship_drawing::spawn_preview)
        .add_systems(
            Update,
            (
                (
                    let_go, keep_focus, fill_stash, fill_hold, draw_ship, move_focus,
                )
                    .chain()
                    .in_set(PageSet::Fill),
                (
                    show_captions,
                    show_slots,
                    show_color_swatches,
                    enable_all_free_button,
                    enable_take_buttons,
                    show_repair_buttons,
                )
                    .in_set(PageSet::Show),
                link_columns.in_set(PageSet::Link),
            ),
        )
        .add_observer(fit_on_double_click)
        .add_observer(act_on_confirm)
        .add_observer(act_on_quick_move)
        .add_observer(unpick);
}

/// One half of fitting a thing to the ship, waiting for the other.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub(super) enum Picked {
    #[default]
    Nothing,
    /// The stash lists what fits it.
    Slot(ShipSlot),
    /// The slots that take it light up.
    Thing(Thing),
}

/// The last mouse press on the stash, to tell a double click. The picking's own count is of
/// clicks on one entity, but the first click may respawn or move the rows: with a slot picked it
/// fits the thing, which leaves the stash.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
enum StashPress {
    #[default]
    None,
    /// It may become a double click on `row`.
    First {
        row: StashRow,
        at_secs: f64,
        position: Vec2,
    },
    /// It made a double click, so it does nothing to the row it is on.
    Second,
}

/// How far (px) apart the presses of a double click may be.
const DOUBLE_CLICK_DISTANCE: f32 = 6.0;

/// A row of the stash.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
enum StashRow {
    /// One of these is taken.
    Thing(Thing),
    /// Repairs the part in the picked slot.
    Repair(DamagedPart),
    /// Puts the free ship's part back into the picked slot.
    FreePart(Thing),
    /// Leaves the picked slot empty.
    Nothing,
    /// Leads to the TRADE tab, while the stash has nothing.
    Trade,
}

/// A row of the hold: how many of a thing it has room for, or has none for.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
struct HoldRow {
    thing: Thing,
    fits: bool,
}

/// Puts the free ship's parts back into every slot.
#[derive(Component)]
struct AllFreeButton;

/// Repairs all damaged parts, on the ship and in the stash. Gone while there are none.
#[derive(Component)]
struct RepairAllButton;

/// Repairs its row's part, of the stash.
#[derive(Component)]
struct RepairButton(DamagedPart);

/// Puts one of its row's things into the hold (in the stash), or back (in the hold).
#[derive(Component)]
struct MoveButton;

#[derive(Component)]
struct StashCaption;

#[derive(Component)]
struct ShipDimensions;

/// What there is to know about the ship besides its slots.
#[derive(Component)]
struct ShipNote;

/// The stash's rows, respawned when they change.
#[derive(Component, Default)]
struct StashList(Option<StashContent>);

#[derive(Debug, Clone, PartialEq)]
struct StashContent {
    rows: Vec<(StashRow, u32)>,
    /// Shown above the rows.
    message: Option<&'static str>,
}

/// The hold's rows, respawned when they change.
#[derive(Component, Default)]
struct HoldList(Option<Vec<HoldLine>>);

/// The hold's weights, respawned when they or the livery change.
#[derive(Component, Default)]
struct HoldSummary(Option<(HoldContent, Color)>);

#[derive(Debug, Clone, PartialEq)]
struct HoldLine {
    row: HoldRow,
    count: u32,
    grams: u32,
}

#[derive(Debug, Clone, PartialEq)]
struct HoldContent {
    lines: Vec<HoldLine>,
    capacity_grams: u32,
    room_for_substances: u32,
    canisters: usize,
}

/// Where the focus goes once the lists and the drawing are up to date.
#[derive(Resource, Debug, Default)]
struct FocusPlan(Option<FocusTarget>);

#[derive(Debug, Clone, Copy, PartialEq)]
enum FocusTarget {
    /// A row of the stash, or if it is gone the one at its place.
    Stash {
        row: StashRow,
        index: usize,
    },
    /// The first row the stash lists for the picked slot, if there is one.
    FirstInStash,
    /// A row of the hold, or if it is gone the one at its place.
    Hold {
        row: HoldRow,
        index: usize,
    },
    Slot(ShipSlot),
}

/// What the tab's systems show: the shown player's draft, and what the player is about to
/// change.
#[derive(SystemParam)]
pub(super) struct LoadoutView<'w, 's> {
    pub(super) profiles: Profiles<'w, 's>,
    drafts: Res<'w, LoadoutDrafts>,
    player: Res<'w, ShownPlayer>,
    pub(super) focus: Res<'w, InputFocus>,
    pub(super) picked: Res<'w, Picked>,
    stash_rows: Query<'w, 's, &'static StashRow>,
    hold_rows: Query<'w, 's, &'static HoldRow>,
    slot_nodes: Query<'w, 's, &'static SlotNode>,
    swatches: Query<'w, 's, &'static ColorSwatch>,
    station_rows: Query<'w, 's, &'static StationRow>,
}

impl LoadoutView<'_, '_> {
    /// Whether a thing or a slot is picked, which going back undoes.
    pub(super) fn has_pick(&self) -> bool {
        *self.picked != Picked::Nothing
    }

    pub(super) fn draft(&self) -> Option<LoadoutDraft> {
        self.drafts.get(self.player.0, &self.profiles)
    }

    /// What the shown player's ship is painted in.
    pub(super) fn ship_color(&self) -> Option<ShipColor> {
        let profile = self.profiles.get(self.player.0)?;
        Some(profile.ship_color)
    }

    fn focused_row(&self) -> Option<StashRow> {
        let row = self.focus.get()?;
        self.stash_rows.get(row).ok().copied()
    }

    fn focused_slot(&self) -> Option<ShipSlot> {
        let node = self.slot_nodes.get(self.focus.get()?).ok()?;
        Some(node.slot)
    }

    /// The thing of the stash that was picked, or has the focus.
    pub(super) fn thing_in_view(&self) -> Option<Thing> {
        match (*self.picked, self.focused_row()) {
            (Picked::Thing(thing), _) => Some(thing),
            (Picked::Nothing, Some(StashRow::Thing(thing))) => Some(thing),
            (
                Picked::Nothing,
                Some(
                    StashRow::Repair(_)
                    | StashRow::FreePart(_)
                    | StashRow::Nothing
                    | StashRow::Trade,
                )
                | None,
            )
            | (Picked::Slot(_), _) => None,
        }
    }

    /// `draft` with the change that confirming would make now, or for a thing in the stash, or one
    /// the station could make, the one it would most likely lead to.
    pub(super) fn changed_draft(&self, draft: &LoadoutDraft) -> Option<LoadoutDraft> {
        let station_row = self
            .focus
            .get()
            .and_then(|focused| self.station_rows.get(focused).ok());
        if let Some(row) = station_row {
            let thing = row.known_recipe(self.profiles.get(self.player.0)?)?;
            return Some(draft.fitted(draft.best_slot(thing)?, thing)?.0);
        }
        let (slot, thing) = match (*self.picked, self.focused_row()) {
            (Picked::Slot(slot), Some(StashRow::Thing(thing))) => (slot, thing),
            (Picked::Slot(slot), Some(StashRow::Repair(_))) => return Some(draft.repaired(slot)),
            (Picked::Slot(slot), Some(StashRow::FreePart(_))) => {
                return Some(draft.with_free_thing(slot)?.0);
            }
            (Picked::Slot(slot), Some(StashRow::Nothing)) => {
                return Some(draft.taken_off(slot)?.0);
            }
            (Picked::Thing(thing), None) => (self.focused_slot()?, thing),
            (Picked::Nothing | Picked::Thing(_), Some(StashRow::Thing(thing))) => {
                (draft.best_slot(thing)?, thing)
            }
            (
                _,
                Some(
                    StashRow::Repair(_)
                    | StashRow::FreePart(_)
                    | StashRow::Nothing
                    | StashRow::Trade,
                )
                | None,
            ) => {
                return None;
            }
        };
        Some(draft.fitted(slot, thing)?.0)
    }

    /// What the buttons do with what has the focus; nothing if that is not of this tab.
    pub(super) fn hints(&self) -> Vec<KeyHint> {
        let Some(draft) = self.draft() else {
            return Vec::new();
        };
        if let Some(row) = self.focused_row() {
            self.stash_hints(row, &draft)
        } else if let Some(slot) = self.focused_slot() {
            slot_hints(slot, *self.picked, &draft)
        } else if let Some(&ColorSwatch(color)) = self
            .focus
            .get()
            .and_then(|focused| self.swatches.get(focused).ok())
        {
            let repaints = self.ship_color() != Some(color);
            repaints
                .then_some(KeyHint::Confirm("PAINT"))
                .into_iter()
                .collect()
        } else if self
            .focus
            .get()
            .is_some_and(|row| self.hold_rows.contains(row))
        {
            vec![KeyHint::Confirm("PUT BACK")]
        } else {
            Vec::new()
        }
    }

    fn stash_hints(&self, row: StashRow, draft: &LoadoutDraft) -> Vec<KeyHint> {
        let Some(profile) = self.profiles.get(self.player.0) else {
            return Vec::new();
        };
        let affordable = |part| repair_cost(part) <= profile.stash.credits();
        let (confirm, quick_move) = match (row, *self.picked) {
            (StashRow::Trade, _) => (Some("OPEN"), None),
            (StashRow::Thing(thing), Picked::Slot(slot)) => {
                (draft.takes(slot, thing).then_some("FIT"), None)
            }
            (StashRow::Repair(part), Picked::Slot(_)) => {
                (affordable(part).then_some("REPAIR"), None)
            }
            (StashRow::FreePart(_), Picked::Slot(_)) => (Some("FIT"), None),
            (StashRow::Nothing, Picked::Slot(_)) => (Some("TAKE OFF"), None),
            (
                StashRow::Repair(_) | StashRow::FreePart(_) | StashRow::Nothing,
                Picked::Nothing | Picked::Thing(_),
            ) => (None, None),
            (StashRow::Thing(thing), Picked::Nothing | Picked::Thing(_)) => {
                let (hold_config, modules) = (&self.profiles.hold_config, &self.profiles.modules);
                let taken = draft.with_carried(thing, &profile.stash, hold_config, modules);
                let take_in = taken.map(|_| "TAKE IN");
                let pick_slot = draft.best_slot(thing);
                let pick_slot = pick_slot.map(|_| "PICK SLOT");
                match thing {
                    Thing::Substance(_) | Thing::Item(_) => (take_in, None),
                    Thing::Weapon(_) => (pick_slot, take_in),
                    Thing::Module(_) => (pick_slot, None),
                    Thing::DamagedPart(part) => (pick_slot, affordable(part).then_some("REPAIR")),
                    Thing::Valuable(_) | Thing::Material(_) => (None, None),
                }
            }
        };
        let confirm = confirm.map(KeyHint::Confirm);
        let quick_move = quick_move.map(KeyHint::QuickMove);
        confirm.into_iter().chain(quick_move).collect()
    }
}

fn slot_hints(slot: ShipSlot, picked: Picked, draft: &LoadoutDraft) -> Vec<KeyHint> {
    let confirm = match picked {
        Picked::Thing(thing) => {
            let fits = draft.takes(slot, thing);
            return fits
                .then_some(KeyHint::Confirm("FIT"))
                .into_iter()
                .collect();
        }
        Picked::Slot(picked) if picked == slot => "CANCEL",
        Picked::Nothing | Picked::Slot(_) => match draft.thing_in(slot) {
            Some(Thing::DamagedPart(_)) => "REPAIR/CHANGE",
            Some(
                Thing::Substance(_)
                | Thing::Item(_)
                | Thing::Weapon(_)
                | Thing::Module(_)
                | Thing::Valuable(_)
                | Thing::Material(_),
            ) => "CHANGE",
            None => "FILL",
        },
    };
    let take_off = draft.taken_off(slot).is_some();
    let take_off = take_off.then_some(KeyHint::QuickMove("TAKE OFF"));
    [KeyHint::Confirm(confirm)]
        .into_iter()
        .chain(take_off)
        .collect()
}

const STASH_WIDTH: f32 = 238.0;
/// A price in a button.
const REPAIR_WIDTH: f32 = 47.0;
const HOLD_WIDTH: f32 = 246.0;
const WEIGHT_WIDTH: f32 = 35.0;

pub(super) fn spawn_loadout_tab(page: &mut ChildSpawnerCommands, font: &UiFont) {
    let list_column = |width| Node {
        margin: DOWN_TO_RULE,
        ..column(width)
    };
    page.spawn(list_column(STASH_WIDTH)).with_children(|stash| {
        stash.spawn((StashCaption, font.label("Stash")));
        spawn_scroll_list(stash, StashList::default());
    });
    page.spawn(list_column(HOLD_WIDTH)).with_children(|hold| {
        hold.spawn((
            HoldSummary::default(),
            Node {
                row_gap: px(GAP / 2.0),
                flex_shrink: 0.0,
                ..list()
            },
        ));
        spawn_scroll_list(hold, HoldList::default());
    });
    page.spawn(column(SHEET_SIZE.x)).with_children(|ship| {
        ship.spawn(spread()).with_children(|heading| {
            heading.spawn(font.label("Ship"));
            heading.spawn((
                ShipDimensions,
                font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
            ));
        });
        spawn_drafting_sheet(ship);
        spawn_color_swatches(ship);
    });
    page.spawn(Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        row_gap: px(GAP / 2.0),
        ..list()
    })
    .with_children(|stats| {
        stats.spawn(font.label("How it flies"));
        spawn_fitting_stats(stats, font);
        stats.spawn((
            ShipNote,
            font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
            Node {
                margin: UiRect::top(auto()),
                ..default()
            },
        ));
        stats
            .spawn((
                RepairAllButton,
                ui::menu_button(font, "Repair all"),
                InteractionDisabled,
            ))
            .observe(repair_all);
        stats
            .spawn((
                AllFreeButton,
                ui::menu_button(font, "All free parts"),
                InteractionDisabled,
            ))
            .observe(put_all_free_parts);
    });
}

fn column(width: f32) -> Node {
    Node {
        width: px(width),
        flex_shrink: 0.0,
        row_gap: px(GAP / 2.0),
        ..list()
    }
}

/// Its children pushed to either end.
fn spread() -> Node {
    Node {
        justify_content: JustifyContent::SpaceBetween,
        ..default()
    }
}

/// What was picked stays so while the focus is where it can go, or on itself.
fn let_go(view: LoadoutView, mut commands: Commands) {
    let Some(focused) = view.focus.get() else {
        return;
    };
    let keeps = match *view.picked {
        Picked::Nothing => return,
        Picked::Slot(slot) => {
            view.stash_rows.contains(focused) || view.focused_slot() == Some(slot)
        }
        Picked::Thing(thing) => {
            view.slot_nodes.contains(focused) || view.focused_row() == Some(StashRow::Thing(thing))
        }
    };
    if !keeps {
        commands.insert_resource(Picked::Nothing);
    }
}

/// Rows and slots are respawned when they change: the focus returns to where it was.
fn keep_focus(
    view: LoadoutView,
    rows: ListedRows,
    lists: Query<Entity, Or<(With<StashList>, With<HoldList>)>>,
    mut plan: ResMut<FocusPlan>,
) {
    if plan.0.is_some() {
        return;
    }
    let Some(focused) = view.focus.get() else {
        return;
    };
    let index = || {
        let mut indices = lists
            .iter()
            .filter_map(|list| rows.of(list).iter().position(|&row| row == focused));
        indices.next().unwrap_or(0)
    };
    if let Some(row) = view.focused_row() {
        plan.0 = Some(FocusTarget::Stash {
            row,
            index: index(),
        });
    } else if let Ok(&row) = view.hold_rows.get(focused) {
        plan.0 = Some(FocusTarget::Hold {
            row,
            index: index(),
        });
    } else if let Some(slot) = view.focused_slot() {
        plan.0 = Some(FocusTarget::Slot(slot));
    }
}

fn move_focus(
    mut plan: ResMut<FocusPlan>,
    mut focus: ResMut<InputFocus>,
    stash_rows: Query<&StashRow>,
    hold_rows: Query<&HoldRow>,
    slots: Query<(Entity, &SlotNode)>,
    stash_lists: Query<Entity, With<StashList>>,
    hold_lists: Query<Entity, With<HoldList>>,
    rows: ListedRows,
) {
    let Some(target) = plan.0.take() else {
        return;
    };
    let stash: Vec<Entity> = stash_lists.iter().flat_map(|list| rows.of(list)).collect();
    let hold: Vec<Entity> = hold_lists.iter().flat_map(|list| rows.of(list)).collect();
    let at_place = |rows: &[Entity], index: usize| rows.get(index).or(rows.last()).copied();
    let slot_node = |wanted: ShipSlot| {
        // Of a pair of jets, the one that has the focus already.
        let mut nodes: Vec<Entity> = slots
            .iter()
            .filter(|(_, node)| node.slot == wanted)
            .map(|(entity, _)| entity)
            .collect();
        nodes.sort_by_key(|&node| focus.get() != Some(node));
        nodes.first().copied()
    };
    let to = match target {
        FocusTarget::Stash { row, index } => stash
            .iter()
            .copied()
            .find(|&entity| stash_rows.get(entity) == Ok(&row))
            .or_else(|| at_place(&stash, index))
            .or_else(|| hold.first().copied()),
        FocusTarget::FirstInStash => stash.iter().copied().find(|&entity| {
            matches!(
                stash_rows.get(entity),
                Ok(StashRow::Thing(_)
                    | StashRow::Repair(_)
                    | StashRow::FreePart(_)
                    | StashRow::Nothing)
            )
        }),
        FocusTarget::Hold { row, index } => hold
            .iter()
            .copied()
            .find(|&entity| hold_rows.get(entity) == Ok(&row))
            .or_else(|| at_place(&hold, index))
            .or_else(|| stash.first().copied()),
        FocusTarget::Slot(slot) => slot_node(slot).or_else(|| slot_node(ShipSlot::Core)),
    };
    if let Some(to) = to
        && focus.get() != Some(to)
    {
        focus.set(to, FocusCause::Navigated);
    }
}

/// What the stash lists: all it has to spare but valuables and materials, which are only there to
/// be sold, or what fits the picked slot.
fn stash_content(
    draft: &LoadoutDraft,
    picked: Picked,
    damaged: impl IntoIterator<Item = DamagedPart>,
    spare: impl Fn(Thing) -> u32,
) -> StashContent {
    let things = catalog::things_with_damaged(damaged)
        .into_iter()
        .filter(|thing| !matches!(thing, Thing::Valuable(_) | Thing::Material(_)))
        .map(|thing| (StashRow::Thing(thing), spare(thing)))
        .filter(|&(_, count)| count > 0);
    match picked {
        Picked::Slot(slot) => {
            let fitting = things.filter(|&(row, _)| match row {
                StashRow::Thing(thing) => draft.takes(slot, thing),
                StashRow::Repair(_)
                | StashRow::FreePart(_)
                | StashRow::Nothing
                | StashRow::Trade => false,
            });
            let free_part = draft.missing_free_thing(slot);
            let free_part = free_part.map(|thing| (StashRow::FreePart(thing), 0));
            let nothing = draft.can_be_empty(slot);
            let nothing = nothing.then_some((StashRow::Nothing, 0));
            let fitting: Vec<_> = fitting.collect();
            let message = fitting
                .is_empty()
                .then_some("NOTHING ELSE HERE FITS. THE TRADE TAB SELLS MORE.");
            let repair = draft.damaged_part_in(slot);
            let repair = repair.map(|part| (StashRow::Repair(part), 0));
            let rows = repair
                .into_iter()
                .chain(fitting)
                .chain(free_part)
                .chain(nothing)
                .collect();
            StashContent { rows, message }
        }
        Picked::Nothing | Picked::Thing(_) => {
            let rows: Vec<_> = things.collect();
            match rows.is_empty() {
                true => StashContent {
                    rows: vec![(StashRow::Trade, 0)],
                    message: Some(
                        "NOTHING LEFT IN YOUR STASH TO TAKE. BUY THINGS ON THE TRADE TAB.",
                    ),
                },
                false => StashContent {
                    rows,
                    message: None,
                },
            }
        }
    }
}

fn fill_stash(
    mut commands: Commands,
    font: Res<UiFont>,
    view: LoadoutView,
    mut lists: Query<(Entity, &mut StashList)>,
) {
    let Ok((list, mut shown)) = lists.single_mut() else {
        return;
    };
    let (Some(profile), Some(draft)) = (view.profiles.get(view.player.0), view.draft()) else {
        return;
    };
    let gear = draft.gear();
    let spare = |thing| {
        let taken = gear.count_of(thing);
        profile.stash.count(thing).saturating_sub(taken)
    };
    let content = stash_content(&draft, *view.picked, profile.stash.damaged_parts(), spare);
    if shown.0.as_ref() == Some(&content) {
        return;
    }
    commands.entity(list).despawn_related::<Children>();
    commands.entity(list).with_children(|parent| {
        if let Some(message) = content.message {
            spawn_message(parent, &font, message);
        }
        for &(row, count) in &content.rows {
            spawn_stash_row(parent, &font, row, count);
        }
    });
    shown.0 = Some(content);
}

fn spawn_message(parent: &mut ChildSpawnerCommands, font: &UiFont, message: &str) {
    parent.spawn((
        font.text(message, TEXT_SIZE, colors::SECONDARY_TEXT),
        Node {
            margin: UiRect::new(px(GAP / 2.0), px(0), px(0), px(GAP / 2.0)),
            flex_shrink: 0.0,
            ..default()
        },
    ));
}

fn list_row() -> impl Bundle {
    (
        ui::MenuItem,
        Node {
            padding: UiRect::axes(px(GAP / 2.0), px(1)),
            column_gap: px(GAP / 2.0),
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        },
    )
}

fn spawn_stash_row(parent: &mut ChildSpawnerCommands, font: &UiFont, row: StashRow, count: u32) {
    let mut entity = parent.spawn((row, list_row()));
    match row {
        StashRow::Thing(thing) => {
            entity.insert(RowThing(thing)).with_children(|cells| {
                spawn_thing(cells, font, thing);
                match thing {
                    // Its button needs the room, and few are damaged alike.
                    Thing::DamagedPart(_) if count == 1 => {}
                    Thing::DamagedPart(_) => {
                        _ = cells.spawn(font.text(format!("×{count}"), TEXT_SIZE, colors::TEXT));
                    }
                    Thing::Substance(_)
                    | Thing::Item(_)
                    | Thing::Weapon(_)
                    | Thing::Module(_)
                    | Thing::Valuable(_)
                    | Thing::Material(_) => _ = cells.spawn(count_cell(font, count)),
                }
                match thing {
                    Thing::Substance(_) | Thing::Item(_) | Thing::Weapon(_) => {
                        spawn_move_button(cells, font, ">");
                    }
                    Thing::DamagedPart(part) => {
                        cells
                            .spawn((
                                RepairButton(part),
                                row_button(font, &repair_price(part), REPAIR_WIDTH),
                            ))
                            .observe(repair_on_click);
                    }
                    // They only go on the ship, or only to the trader.
                    Thing::Module(_) | Thing::Valuable(_) | Thing::Material(_) => {
                        cells.spawn(Node {
                            width: px(ARROW_WIDTH),
                            height: px(ICON_SIZE),
                            ..default()
                        });
                    }
                }
            });
        }
        StashRow::Repair(part) => {
            let name = format!("REPAIR IT FOR {}", repair_price(part));
            entity
                .insert(RowThing(Thing::DamagedPart(part)))
                .with_child(row_name(font, &name));
        }
        StashRow::FreePart(thing) => {
            entity
                .insert((RowThing(thing), FreePart))
                .with_children(|cells| {
                    cells.spawn(icon(thing));
                    cells.spawn(row_name(font, &format!("FREE {}", ui::thing_name(thing))));
                });
        }
        StashRow::Nothing => {
            entity
                .insert(Description {
                    name: "NOTHING",
                    text: "TAKES OFF WHAT IS IN THE SLOT. YOUR OWN PARTS GO BACK INTO THE STASH.",
                })
                .with_child(row_name(font, "LEAVE IT EMPTY"));
        }
        StashRow::Trade => {
            entity
                .insert(Description {
                    name: "TRADE",
                    text: "BUY SHIP PARTS, WEAPONS AND ITEMS INTO YOUR STASH.",
                })
                .with_child(row_name(font, "GO TO TRADE"));
        }
    }
}

/// Wider for the hundreds that substances come by.
fn count_cell(font: &UiFont, count: u32) -> impl Bundle {
    (
        font.text(format!("×{count}"), TEXT_SIZE, colors::TEXT),
        TextLayout::new(Justify::Right, LineBreak::NoWrap),
        Node {
            min_width: px(COUNT_WIDTH),
            flex_shrink: 0.0,
            ..default()
        },
    )
}

fn repair_price(part: DamagedPart) -> String {
    format!("{} CR", repair_cost(part))
}

fn spawn_move_button(row: &mut ChildSpawnerCommands, font: &UiFont, caption: &str) {
    row.spawn((MoveButton, row_button(font, caption, ARROW_WIDTH)))
        .observe(move_on_click);
}

fn row_button(font: &UiFont, caption: &str, width: f32) -> impl Bundle {
    (
        RowButton,
        Node {
            width: px(width),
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

fn hold_content(
    draft: &LoadoutDraft,
    hold_config: &HoldConfig,
    modules: &ModuleConfig,
) -> HoldContent {
    let stats = ShipStats::of_spine(&draft.spine(), modules);
    let overflow = draft.overflow(hold_config, modules);
    let line = |thing: Thing, fits: bool| {
        let over = overflow.count_of(thing);
        let count = match fits {
            true => draft.carried.count_of(thing) - over,
            false => over,
        };
        HoldLine {
            row: HoldRow { thing, fits },
            count,
            grams: hold_config.grams(thing) * count,
        }
    };
    let things = catalog::things_with_damaged(draft.carried.damaged_parts.iter().copied());
    let lines = [true, false]
        .into_iter()
        .flat_map(|fits| things.iter().map(move |&thing| (thing, fits)))
        .map(|(thing, fits)| line(thing, fits))
        .filter(|line| line.count > 0);
    let taken = hold_config.gear_grams(&draft.carried);
    let capacity_grams = draft.hold_capacity_grams(modules);
    HoldContent {
        lines: lines.collect(),
        capacity_grams,
        room_for_substances: capacity_grams.saturating_sub(taken)
            / hold_config.substance_grams.max(1),
        canisters: stats.canister_mounts.len(),
    }
}

fn fill_hold(
    mut commands: Commands,
    font: Res<UiFont>,
    view: LoadoutView,
    mut lists: Query<(Entity, &mut HoldList)>,
    mut summaries: Query<(Entity, &mut HoldSummary)>,
) {
    let (Ok((list, mut shown_lines)), Ok((summary, mut shown))) =
        (lists.single_mut(), summaries.single_mut())
    else {
        return;
    };
    let Some(draft) = view.draft() else {
        return;
    };
    let content = hold_content(&draft, &view.profiles.hold_config, &view.profiles.modules);
    if shown_lines.0.as_ref() != Some(&content.lines) {
        commands.entity(list).despawn_related::<Children>();
        commands
            .entity(list)
            .with_children(|parent| spawn_hold_rows(parent, &font, &content.lines));
        shown_lines.0 = Some(content.lines.clone());
    }
    let content = (content, view.profiles.livery(view.player.0));
    if shown.0.as_ref() != Some(&content) {
        let (content, livery) = &content;
        commands.entity(summary).despawn_related::<Children>();
        commands
            .entity(summary)
            .with_children(|parent| spawn_hold_summary(parent, &font, content, *livery));
        shown.0 = Some((content.clone(), *livery));
    }
}

fn spawn_hold_rows(parent: &mut ChildSpawnerCommands, font: &UiFont, lines: &[HoldLine]) {
    if lines.is_empty() {
        spawn_message(
            parent,
            font,
            "NOTHING TAKEN IN YET. THE HOLD ALSO CARRIES HOME WHAT YOU FIND.",
        );
    }
    let mut overflows = false;
    for line in lines {
        if !line.row.fits && !std::mem::replace(&mut overflows, true) {
            parent.spawn((
                font.text(
                    "NO ROOM FOR THESE. PUT THEM BACK OR FIT A BIGGER HOLD:",
                    TEXT_SIZE,
                    colors::REFUSAL,
                ),
                Node {
                    margin: UiRect::new(px(GAP / 2.0), px(0), px(GAP / 2.0), px(2)),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
        }
        let thing = line.row.thing;
        parent
            .spawn((line.row, RowThing(thing), list_row()))
            .with_children(|cells| {
                spawn_move_button(cells, font, "<");
                spawn_thing(cells, font, thing);
                cells.spawn(count_cell(font, line.count));
                cells.spawn(cell(
                    font,
                    &units::mass_number(kilograms(line.grams)),
                    WEIGHT_WIDTH,
                ));
            });
    }
}

/// The hold's weight against what it carries, each thing's run as long as its share.
fn spawn_hold_summary(
    parent: &mut ChildSpawnerCommands,
    font: &UiFont,
    content: &HoldContent,
    livery: Color,
) {
    let grams: u32 = content.lines.iter().map(|line| line.grams).sum();
    let too_much = grams > content.capacity_grams;
    parent.spawn((
        spread(),
        children![
            font.label("Hold"),
            font.text(
                format!(
                    "{} / {}",
                    units::mass_number(kilograms(grams)),
                    units::mass(kilograms(content.capacity_grams))
                ),
                TEXT_SIZE,
                if too_much {
                    colors::REFUSAL
                } else {
                    colors::TEXT
                }
            ),
        ],
    ));
    parent
        .spawn((
            Node {
                height: px(9),
                border: UiRect::bottom(px(1)),
                overflow: Overflow::clip(),
                ..default()
            },
            BorderColor::all(colors::LINE),
        ))
        .with_children(|gauge| {
            let full = content.capacity_grams.max(grams).max(1) as f32;
            for line in &content.lines {
                gauge.spawn((
                    Node {
                        width: percent(line.grams as f32 / full * 100.0),
                        border: UiRect::right(px(1)),
                        ..default()
                    },
                    BackgroundColor(match line.row.fits {
                        true => accent_color(line.row.thing, livery),
                        false => colors::REFUSAL,
                    }),
                    BorderColor::all(colors::MENU_BACKGROUND),
                ));
            }
        });
    parent.spawn(font.text(
        format!(
            "ROOM FOR {} UNITS\n{}",
            content.room_for_substances,
            match content.canisters {
                0 => "NO CANISTER MOUNTS".to_string(),
                1 => "1 CANISTER MOUNT BESIDES".to_string(),
                mounts => format!("{mounts} CANISTER MOUNTS BESIDES"),
            }
        ),
        TEXT_SIZE,
        colors::SECONDARY_TEXT,
    ));
}

/// Changes the shown player's draft, and moves the focus.
#[derive(SystemParam)]
struct LoadoutEditor<'w, 's> {
    profiles: Profiles<'w, 's>,
    drafts: ResMut<'w, LoadoutDrafts>,
    player: Res<'w, ShownPlayer>,
    picked: ResMut<'w, Picked>,
    plan: ResMut<'w, FocusPlan>,
    tab: ResMut<'w, Tab>,
}

impl LoadoutEditor<'_, '_> {
    fn draft(&self) -> Option<LoadoutDraft> {
        self.drafts.get(self.player.0, &self.profiles)
    }

    fn set(&mut self, draft: LoadoutDraft) {
        self.drafts.set(self.player.0, draft, &mut self.profiles);
    }

    fn fit(&mut self, slot: ShipSlot, thing: Thing) -> Option<ShipSlot> {
        let (draft, slot) = self.draft()?.fitted(slot, thing)?;
        self.set(draft);
        Some(slot)
    }

    fn put_free_part(&mut self, slot: ShipSlot) -> Option<ShipSlot> {
        let (draft, slot) = self.draft()?.with_free_thing(slot)?;
        self.set(draft);
        Some(slot)
    }

    fn take_off(&mut self, slot: ShipSlot) -> Option<ShipSlot> {
        let (draft, slot) = self.draft()?.taken_off(slot)?;
        self.set(draft);
        Some(slot)
    }

    /// Repairs the part in `slot`.
    fn repair_slot(&mut self, slot: ShipSlot) {
        if let Some(draft) = self.draft()
            && let Some(part) = draft.damaged_part_in(slot)
        {
            self.repair(vec![part], draft.repaired(slot));
        }
    }

    /// Repairs a `part` the stash has to spare.
    fn repair_spare(&mut self, part: DamagedPart) {
        if let Some(draft) = self.draft() {
            self.repair(vec![part], draft);
        }
    }

    fn repair_all(&mut self) {
        let stash = self.profiles.get(self.player.0);
        let parts = stash.map(|profile| all_damaged_parts(&profile.stash));
        if let Some((draft, parts)) = self.draft().zip(parts) {
            let slots = draft.slots().into_iter();
            let repaired = slots.fold(draft, |draft, slot| draft.repaired(slot));
            self.repair(parts, repaired);
        }
    }

    fn repair(&mut self, parts: Vec<DamagedPart>, repaired: LoadoutDraft) {
        let player = self.player.0;
        self.drafts
            .repair(player, parts, repaired, &mut self.profiles);
    }

    /// Which row of the whole stash `row` is.
    fn stash_index(&self, row: StashRow) -> usize {
        let content = self
            .draft()
            .zip(self.profiles.get(self.player.0))
            .map(|(draft, profile)| {
                let spare = |thing| draft.spare_count(&profile.stash, thing);
                stash_content(
                    &draft,
                    Picked::Nothing,
                    profile.stash.damaged_parts(),
                    spare,
                )
            });
        let index = content.and_then(|content| {
            let mut rows = content.rows.iter();
            rows.position(|&(listed, _)| listed == row)
        });
        index.unwrap_or(0)
    }

    fn take_in(&mut self, thing: Thing) {
        let taken = self.draft().zip(self.profiles.get(self.player.0));
        let taken = taken.and_then(|(draft, profile)| {
            let (hold_config, modules) = (&self.profiles.hold_config, &self.profiles.modules);
            draft.with_carried(thing, &profile.stash, hold_config, modules)
        });
        if let Some(draft) = taken {
            self.set(draft);
        }
    }

    fn put_back(&mut self, thing: Thing) {
        if let Some(draft) = self.draft() {
            self.set(draft.without_carried(thing));
        }
    }

    /// Confirming on a row of the stash, by a click or not.
    fn confirm_row(&mut self, row: StashRow, clicked: bool) {
        match (*self.picked, row) {
            (_, StashRow::Trade) => *self.tab = Tab::Trade,
            (Picked::Slot(slot), StashRow::Repair(_)) => {
                self.repair_slot(slot);
                *self.picked = Picked::Nothing;
                self.plan.0 = Some(FocusTarget::Slot(slot));
            }
            (Picked::Slot(slot), row) => {
                let slot = match row {
                    StashRow::Thing(thing) => self.fit(slot, thing),
                    StashRow::FreePart(_) => self.put_free_part(slot),
                    StashRow::Repair(_) | StashRow::Nothing | StashRow::Trade => {
                        self.take_off(slot)
                    }
                };
                if let Some(slot) = slot {
                    *self.picked = Picked::Nothing;
                    self.plan.0 = Some(FocusTarget::Slot(slot));
                }
            }
            (Picked::Nothing | Picked::Thing(_), StashRow::Thing(thing)) => match thing {
                // A click only focuses it: its button takes it in.
                Thing::Substance(_) | Thing::Item(_) if clicked => {}
                Thing::Substance(_) | Thing::Item(_) => self.take_in(thing),
                Thing::Weapon(_) | Thing::Module(_) | Thing::DamagedPart(_) => {
                    self.pick_thing(thing, clicked)
                }
                Thing::Valuable(_) | Thing::Material(_) => {}
            },
            (
                Picked::Nothing | Picked::Thing(_),
                StashRow::Repair(_) | StashRow::FreePart(_) | StashRow::Nothing,
            ) => {}
        }
    }

    /// The slots that take `thing` light up, and the focus goes to the likeliest, but stays
    /// where a click put it.
    fn pick_thing(&mut self, thing: Thing, clicked: bool) {
        let Some(draft) = self.draft() else {
            return;
        };
        let Some(slot) = draft.best_slot(thing) else {
            return;
        };
        *self.picked = Picked::Thing(thing);
        if !clicked {
            self.plan.0 = Some(FocusTarget::Slot(slot));
        }
    }

    /// A double click on `thing`, whose first click picked it. If that did something else (fitted
    /// it to a picked slot, or nothing), there is nothing left to do.
    fn fit_picked(&mut self, thing: Thing) {
        if *self.picked == Picked::Thing(thing)
            && let Some(slot) = self.draft().and_then(|draft| draft.best_slot(thing))
        {
            self.confirm_slot(slot, true);
        }
    }

    /// Confirming on a slot, by a click or not.
    fn confirm_slot(&mut self, slot: ShipSlot, clicked: bool) {
        match *self.picked {
            Picked::Thing(thing) => {
                let row = StashRow::Thing(thing);
                let index = self.stash_index(row);
                if self.fit(slot, thing).is_some() {
                    self.plan.0 = Some(FocusTarget::Stash { row, index });
                }
                *self.picked = Picked::Nothing;
            }
            Picked::Slot(picked) if picked == slot => *self.picked = Picked::Nothing,
            Picked::Nothing | Picked::Slot(_) => {
                *self.picked = Picked::Slot(slot);
                if !clicked {
                    self.plan.0 = Some(FocusTarget::FirstInStash);
                }
            }
        }
    }
}

/// The second press of a double click on a row of the stash fits its thing. The buttons in the rows
/// keep their presses to themselves.
fn fit_on_double_click(
    press: On<PointerPress>,
    stash_rows: Query<&StashRow>,
    stash_lists: Query<(), With<StashList>>,
    time: Res<Time<Real>>,
    settings: Res<PickingSettings>,
    mut last_press: ResMut<StashPress>,
    mut editor: LoadoutEditor,
) {
    let row = stash_rows.get(press.entity).ok().copied();
    // The rows may have moved away from under the cursor.
    let on_stash = row.is_some() || stash_lists.contains(press.entity);
    if !on_stash || press.button != PointerButton::Primary {
        return;
    }
    let (now_secs, now_at) = (time.elapsed_secs_f64(), press.pointer.position);
    let first_row = match *last_press {
        StashPress::First {
            row,
            at_secs,
            position,
        } if now_secs - at_secs <= settings.multi_click_interval.as_secs_f64()
            && now_at.distance(position) <= DOUBLE_CLICK_DISTANCE =>
        {
            Some(row)
        }
        StashPress::First { .. } | StashPress::Second | StashPress::None => None,
    };
    *last_press = match (first_row, row) {
        (Some(first_row), _) => {
            if let StashRow::Thing(thing) = first_row {
                editor.fit_picked(thing);
            }
            StashPress::Second
        }
        (None, Some(row)) => StashPress::First {
            row,
            at_secs: now_secs,
            position: now_at,
        },
        (None, None) => StashPress::None,
    };
}

/// Enter, confirm or a click on a row or a slot. A click activates it while it is [`Pressed`].
fn act_on_confirm(
    activate: On<Activate>,
    stash_press: Res<StashPress>,
    stash_rows: Query<&StashRow>,
    hold_rows: Query<&HoldRow>,
    slots: Query<&SlotNode>,
    pressed: Query<(), With<Pressed>>,
    mut editor: LoadoutEditor,
) {
    let clicked = pressed.contains(activate.entity);
    if let Ok(&row) = stash_rows.get(activate.entity) {
        if !clicked || *stash_press != StashPress::Second {
            editor.confirm_row(row, clicked);
        }
    } else if let Ok(node) = slots.get(activate.entity) {
        editor.confirm_slot(node.slot, clicked);
    } else if let Ok(row) = hold_rows.get(activate.entity)
        && !clicked
    {
        editor.put_back(row.thing);
    }
}

/// X or West: between the stash and the hold, or off the ship. A damaged part doesn't go into
/// the hold; it is repaired.
fn act_on_quick_move(
    quick_move: On<QuickMove>,
    stash_rows: Query<&StashRow>,
    hold_rows: Query<&HoldRow>,
    slots: Query<&SlotNode>,
    mut editor: LoadoutEditor,
) {
    if let Ok(&StashRow::Thing(thing)) = stash_rows.get(quick_move.entity) {
        match thing {
            Thing::DamagedPart(part) => editor.repair_spare(part),
            Thing::Item(_)
            | Thing::Weapon(_)
            | Thing::Module(_)
            | Thing::Valuable(_)
            | Thing::Material(_)
            | Thing::Substance(_) => {
                editor.take_in(thing);
            }
        }
    } else if let Ok(row) = hold_rows.get(quick_move.entity) {
        editor.put_back(row.thing);
    } else if let Ok(node) = slots.get(quick_move.entity)
        && let Some(slot) = editor.take_off(node.slot)
    {
        editor.plan.0 = Some(FocusTarget::Slot(slot));
    }
}

/// The back button puts down what is picked.
fn unpick(
    _: On<ui::GoBack>,
    controls: Option<Res<ControlsScreen>>,
    picked: Option<ResMut<Picked>>,
) {
    if !controls_screen::is_open(controls)
        && let Some(mut picked) = picked
    {
        picked.set_if_neq(Picked::Nothing);
    }
}

fn move_on_click(
    activate: On<Activate>,
    buttons: Query<&ChildOf, With<MoveButton>>,
    stash_rows: Query<&StashRow>,
    hold_rows: Query<&HoldRow>,
    mut editor: LoadoutEditor,
) {
    let Ok(row) = buttons.get(activate.entity) else {
        return;
    };
    if let Ok(&StashRow::Thing(thing)) = stash_rows.get(row.parent()) {
        editor.take_in(thing);
    } else if let Ok(row) = hold_rows.get(row.parent()) {
        editor.put_back(row.thing);
    }
}

fn repair_on_click(
    activate: On<Activate>,
    buttons: Query<&RepairButton>,
    mut editor: LoadoutEditor,
) {
    if let Ok(&RepairButton(part)) = buttons.get(activate.entity) {
        editor.repair_spare(part);
    }
}

fn repair_all(_: On<Activate>, mut editor: LoadoutEditor) {
    editor.repair_all();
}

/// The buttons that repair say what it costs, and work while the credits last.
fn show_repair_buttons(
    mut commands: Commands,
    view: LoadoutView,
    row_buttons: Query<(Entity, &RepairButton, Has<InteractionDisabled>)>,
    mut all_buttons: Query<
        (Entity, &Children, &mut Node, Has<InteractionDisabled>),
        With<RepairAllButton>,
    >,
    mut texts: Query<&mut Text>,
) {
    let Some(profile) = view.profiles.get(view.player.0) else {
        return;
    };
    let credits = profile.stash.credits();
    for (button, &RepairButton(part), disabled) in &row_buttons {
        ui::enable(
            &mut commands,
            button,
            disabled,
            repair_cost(part) <= credits,
        );
    }
    let damaged = all_damaged_parts(&profile.stash);
    let cost = repair_costs(&damaged);
    for (button, children, mut node, disabled) in &mut all_buttons {
        let display = match damaged.is_empty() {
            true => Display::None,
            false => Display::Flex,
        };
        if node.display != display {
            node.display = display;
        }
        let enabled = !damaged.is_empty() && cost <= credits;
        ui::enable(&mut commands, button, disabled, enabled);
        for child in children {
            if let Ok(mut text) = texts.get_mut(*child) {
                let parts = match damaged.len() {
                    1 => "1 PART".into(),
                    count => format!("ALL {count}"),
                };
                ui::set_text(&mut text, format!("REPAIR {parts}: {cost} CR"));
            }
        }
    }
}

fn put_all_free_parts(_: On<Activate>, mut editor: LoadoutEditor) {
    if let Some(draft) = editor.draft() {
        editor.set(draft.all_free());
    }
}

/// It works while there is an own part to take off.
fn enable_all_free_button(
    mut commands: Commands,
    view: LoadoutView,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<AllFreeButton>>,
) {
    for (button, disabled) in &buttons {
        let draft = view.draft();
        let has_own = draft.is_some_and(|draft| draft != draft.all_free());
        ui::enable(&mut commands, button, disabled, has_own);
    }
}

/// The buttons that take a thing in work while the hold has room for it.
fn enable_take_buttons(
    mut commands: Commands,
    view: LoadoutView,
    buttons: Query<(Entity, &ChildOf, Has<InteractionDisabled>), With<MoveButton>>,
) {
    if buttons.is_empty() {
        return;
    }
    let (Some(profile), Some(draft)) = (view.profiles.get(view.player.0), view.draft()) else {
        return;
    };
    let (hold_config, modules) = (&view.profiles.hold_config, &view.profiles.modules);
    for (button, row, disabled) in &buttons {
        if let Ok(&StashRow::Thing(thing)) = view.stash_rows.get(row.parent()) {
            let taken = draft.with_carried(thing, &profile.stash, hold_config, modules);
            ui::enable(&mut commands, button, disabled, taken.is_some());
        }
    }
}

fn show_captions(
    view: LoadoutView,
    mut texts: ParamSet<(
        Query<&mut Text, With<StashCaption>>,
        Query<&mut Text, With<ShipDimensions>>,
        Query<(&mut Text, &mut TextColor), With<ShipNote>>,
    )>,
) {
    if texts.p0().is_empty() {
        return;
    }
    let Some(draft) = view.draft() else {
        return;
    };
    for mut text in &mut texts.p0() {
        let caption = match *view.picked {
            Picked::Slot(slot) => format!("░ STASH: FOR THE {}", slot.name()),
            Picked::Nothing | Picked::Thing(_) => "░ STASH".into(),
        };
        ui::set_text(&mut text, caption);
    }
    for mut text in &mut texts.p1() {
        let stats = ShipStats::of_spine(&draft.spine(), &view.profiles.modules);
        let size = stats.bounds().size();
        ui::set_text(
            &mut text,
            format!(
                "{} × {}",
                units::length_number(size.y),
                units::length(size.x)
            ),
        );
    }
    let (note, color) = match draft.is_lopsided() {
        true => (
            "THE ENGINES LEFT AND RIGHT DIFFER: IT PULLS TO ONE SIDE.",
            colors::REFUSAL,
        ),
        false => ("FREE PARTS ARE NEVER LOST.", colors::SECONDARY_TEXT),
    };
    for (mut text, mut text_color) in &mut texts.p2() {
        ui::set_text(&mut text, note);
        text_color.set_if_neq(TextColor(color));
    }
}

/// Leads the focus through the tab, left to right: the stash, the hold, the ship's slots by
/// their place on the ship with the colours below, the button for all free parts; and down to
/// Launch. With a thing picked only the slots that take it are in reach, with a slot picked only
/// what fits it.
fn link_columns(
    view: LoadoutView,
    rows: ListedRows,
    stash: Query<Entity, With<StashList>>,
    hold: Query<Entity, With<HoldList>>,
    slots: Query<(Entity, &SlotNode)>,
    swatches: Query<(Entity, &ColorSwatch)>,
    all_free_button: Query<Entity, (With<AllFreeButton>, Without<InteractionDisabled>)>,
    repair_button: Query<Entity, (With<RepairAllButton>, Without<InteractionDisabled>)>,
    launch: Single<Entity, With<LaunchButton>>,
    items: Query<(), With<ui::MenuItem>>,
    mut last_focused: Local<Option<Entity>>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    let (Ok(stash), Ok(hold)) = (stash.single(), hold.single()) else {
        return;
    };
    let Some(draft) = view.draft() else {
        return;
    };
    let launch = *launch;
    let of_page = |item: Entity| item != launch && items.contains(item);
    if let Some(focused) = view.focus.get().filter(|&focused| of_page(focused)) {
        *last_focused = Some(focused);
    }
    navigation.clear();

    let picked = *view.picked;
    let mut places: Vec<(Entity, Vec2)> = slots
        .iter()
        .filter(|(_, node)| match picked {
            Picked::Thing(thing) => draft.takes(node.slot, thing),
            Picked::Nothing | Picked::Slot(_) => true,
        })
        .map(|(entity, node)| (entity, node.at))
        .collect();
    // Of equally near ones, always the same.
    places.sort_by_key(|&(entity, _)| entity);
    let cone = match picked {
        Picked::Thing(_) => f32::INFINITY,
        Picked::Nothing | Picked::Slot(_) => SLOT_CONE,
    };
    let picked_node = slots
        .iter()
        .find(|(_, node)| picked == Picked::Slot(node.slot))
        .map(|(entity, _)| entity);
    let picked_row = rows.of(stash).into_iter().find(|&row| {
        matches!((view.stash_rows.get(row), picked),
            (Ok(&StashRow::Thing(thing)), Picked::Thing(picked)) if thing == picked)
    });
    // The slot that comes first from the left or the right, at the height of `item`.
    let slot_beside = |item: Entity, from_left: bool| {
        let height = rows.height_of(item)?;
        let from_edge = |&(entity, at): &(Entity, Vec2)| {
            let across = if from_left { at.x } else { -at.x };
            let off = (rows.height_of(entity).unwrap_or(height) - height).abs();
            // Metres across against pixels up or down.
            off + 20.0 * across
        };
        let mut places: Vec<_> = places.iter().collect();
        places.sort_by(|a, b| from_edge(a).total_cmp(&from_edge(b)));
        places.first().map(|&&(entity, _)| entity)
    };

    rows.link(stash, launch, &mut navigation);
    rows.link(hold, launch, &mut navigation);
    let (west, east) = (CompassOctant::West, CompassOctant::East);
    for row in rows.of(stash) {
        navigation.block_edge(row, west);
        let to = picked_node
            .or_else(|| rows.beside(hold, row))
            .or_else(|| slot_beside(row, true));
        lead(&mut navigation, row, east, to);
    }
    for row in rows.of(hold) {
        lead(&mut navigation, row, west, rows.beside(stash, row));
        lead(&mut navigation, row, east, slot_beside(row, true));
    }
    // The one for repairs is above the one for all free parts; each is there while it does something.
    let repair_button = repair_button.single().ok();
    let all_free_button = all_free_button.single().ok();
    let first_button = all_free_button.or(repair_button);
    // In the order they are shown.
    let swatches: Vec<(Entity, ShipColor)> = ShipColor::ALL
        .into_iter()
        .filter_map(|color| {
            let mut swatches = swatches.iter();
            swatches.find_map(|(entity, swatch)| (swatch.0 == color).then_some((entity, color)))
        })
        .collect();
    let own_swatch = swatches
        .iter()
        .find(|&&(_, color)| view.ship_color() == Some(color))
        .map(|&(entity, _)| entity);
    let lowest_slot = places
        .iter()
        .min_by(|(_, a), (_, b)| a.y.total_cmp(&b.y))
        .map(|&(entity, _)| entity);
    for (index, &(swatch, _)) in swatches.iter().enumerate() {
        let before = index.checked_sub(1).map(|index| swatches[index].0);
        let after = swatches.get(index + 1).map(|&(entity, _)| entity);
        let to_lists = || {
            let hold_row = rows.beside(hold, swatch);
            hold_row.or_else(|| rows.beside(stash, swatch))
        };
        for (direction, to) in [
            (CompassOctant::North, lowest_slot),
            (east, after.or(first_button)),
            (CompassOctant::South, Some(launch)),
            (west, before.or_else(to_lists)),
        ] {
            lead(&mut navigation, swatch, direction, to);
        }
    }
    for &(slot, at) in &places {
        for direction in CROSS {
            let to = neighbour(at, &places, direction, cone).or_else(|| match direction {
                CompassOctant::West => picked_row
                    .or_else(|| rows.beside(hold, slot))
                    .or_else(|| rows.beside(stash, slot)),
                CompassOctant::East => first_button,
                CompassOctant::South => own_swatch.or(Some(launch)),
                _ => None,
            });
            lead(&mut navigation, slot, direction, to);
        }
    }
    for (button, above, below) in [
        (all_free_button, repair_button, launch),
        (repair_button, None, all_free_button.unwrap_or(launch)),
    ] {
        let Some(button) = button else {
            continue;
        };
        for (direction, to) in [
            (CompassOctant::North, above),
            (east, None),
            (CompassOctant::South, Some(below)),
            (west, slot_beside(button, false)),
        ] {
            lead(&mut navigation, button, direction, to);
        }
    }
    let back = last_focused
        .filter(|&item| items.contains(item))
        .or_else(|| rows.visible(stash).first().map(|&(row, _)| row));
    // South too: rows scrolled out of view lie below it.
    for (direction, to) in [
        (CompassOctant::North, back),
        (east, None),
        (CompassOctant::South, None),
        (west, None),
    ] {
        lead(&mut navigation, launch, direction, to);
    }
}

#[cfg(test)]
mod tests {
    use bevy::{ecs::system::RunSystemOnce, ui_widgets::ButtonPlugin};
    use kyper_profile::Profile;
    use kyper_sim::fitting::{Bow, Core, Engine};

    use super::super::click::click;
    use super::super::color_swatches::paint_ship;
    use super::super::loadout_draft::{
        Fitted, Section, SegmentSlot,
        tests::{KIT, free_draft},
    };
    use super::super::profiles::LocalProfiles;
    use super::*;

    const LAUNCHER: Thing = Thing::Weapon(WeaponKind::GrenadeLauncher);
    const ENGINE: Thing = Thing::Module(Module::Engine(Engine::Double));
    const FREE_ENGINE: Thing = Thing::Module(Module::Engine(Engine::Large));

    fn listed(draft: &LoadoutDraft, picked: Picked, spare: &[Thing]) -> StashContent {
        let count = |thing: Thing| spare.iter().filter(|&&own| own == thing).count() as u32;
        stash_content(draft, picked, [], count)
    }

    #[test]
    fn the_stash_lists_every_kind_together() {
        let content = listed(
            &free_draft(),
            Picked::Nothing,
            &[ENGINE, KIT, LAUNCHER, KIT],
        );
        let rows = [(KIT, 2), (LAUNCHER, 1), (ENGINE, 1)];
        assert_eq!(
            content.rows,
            rows.map(|(thing, count)| (StashRow::Thing(thing), count))
        );
        assert_eq!(content.message, None);
    }

    #[test]
    fn a_picked_slot_lists_what_fits_it() {
        let spare = [ENGINE, KIT, LAUNCHER];
        let slot = ShipSlot::SternEngine;
        let content = listed(&free_draft(), Picked::Slot(slot), &spare);
        assert_eq!(content.rows, [(StashRow::Thing(ENGINE), 1)]);

        let (fitted, _) = free_draft().fitted(slot, ENGINE).unwrap();
        let content = listed(&fitted, Picked::Slot(slot), &[KIT]);
        assert_eq!(content.rows, [(StashRow::FreePart(FREE_ENGINE), 0)]);
        assert!(content.message.is_some());

        let pod = ShipSlot::Segment(SegmentSlot {
            section: Section::Aft,
            index: 0,
        });
        let content = listed(&free_draft(), Picked::Slot(pod), &[]);
        assert_eq!(content.rows, [(StashRow::Nothing, 0)], "to take it off");
    }

    #[test]
    fn an_empty_stash_points_to_trade() {
        let content = listed(&free_draft(), Picked::Nothing, &[]);
        assert_eq!(content.rows, [(StashRow::Trade, 0)]);
        assert!(content.message.is_some());
        let content = listed(&free_draft(), Picked::Slot(ShipSlot::Bow), &[]);
        assert_eq!(content.rows, []);
        assert!(content.message.is_some());
    }

    #[test]
    fn what_has_no_room_is_listed_apart() {
        let (hold_config, modules) = (HoldConfig::default(), ModuleConfig::default());
        let mut draft = LoadoutDraft::of(&Loadout::default());
        let capacity = draft.hold_capacity_grams(&modules);
        let fitting = capacity / hold_config.grams(KIT);
        for _ in 0..fitting + 2 {
            draft.carried.push(KIT);
        }
        let lines = hold_content(&draft, &hold_config, &modules).lines;
        let counts: Vec<_> = lines
            .iter()
            .map(|line| (line.row.fits, line.count))
            .collect();
        assert_eq!(counts, [(true, fitting), (false, 2)]);
    }

    /// The tab without its layout: what is confirmed, clicked and moved, and what comes of it.
    struct Bench {
        app: App,
    }

    impl Bench {
        /// With `things` in the stash, all parts free.
        fn new(things: &[Thing]) -> Self {
            let mut gear = Gear::default();
            for &thing in things {
                gear.push(thing);
            }
            let mut profile = Profile::default();
            profile.stash.put(&gear);
            let mut app = App::new();
            app.add_plugins(ButtonPlugin)
                .insert_resource(LocalProfiles::unsaved(profile))
                .init_resource::<crate::net::Session>()
                .init_resource::<HoldConfig>()
                .init_resource::<ModuleConfig>()
                .init_resource::<LoadoutDrafts>()
                .init_resource::<ShownPlayer>()
                .init_resource::<Picked>()
                .init_resource::<InputFocus>()
                .init_resource::<FocusPlan>()
                .init_resource::<StashPress>()
                .init_resource::<Time<Real>>()
                .init_resource::<PickingSettings>()
                .init_resource::<Tab>()
                .add_observer(fit_on_double_click)
                .add_observer(act_on_confirm)
                .add_observer(act_on_quick_move);
            Self { app }
        }

        fn row(&mut self, thing: Thing) -> Entity {
            let row = (StashRow::Thing(thing), ui::MenuItem);
            self.app.world_mut().spawn(row).id()
        }

        fn hold_row(&mut self, thing: Thing) -> Entity {
            let row = HoldRow { thing, fits: true };
            self.app.world_mut().spawn((row, ui::MenuItem)).id()
        }

        fn slot(&mut self, slot: ShipSlot) -> Entity {
            let node = SlotNode::of_empty(slot);
            self.app.world_mut().spawn((node, ui::MenuItem)).id()
        }

        fn confirm(&mut self, entity: Entity) {
            self.app.world_mut().trigger(Activate { entity });
            self.app.world_mut().flush();
        }

        fn quick_move(&mut self, entity: Entity) {
            self.app.world_mut().trigger(QuickMove { entity });
            self.app.world_mut().flush();
        }

        fn click(&mut self, entity: Entity) {
            click(&mut self.app, entity);
        }

        fn double_click(&mut self, entity: Entity) {
            self.click(entity);
            self.click(entity);
        }

        fn wait(&mut self, secs: f32) {
            let mut time = self.app.world_mut().resource_mut::<Time<Real>>();
            time.advance_by(std::time::Duration::from_secs_f32(secs));
        }

        fn picked(&self) -> Picked {
            *self.app.world().resource::<Picked>()
        }

        fn next_focus(&mut self) -> Option<FocusTarget> {
            self.app.world_mut().resource_mut::<FocusPlan>().0.take()
        }

        fn hints(&mut self, focused: Entity) -> Vec<KeyHint> {
            let world = self.app.world_mut();
            let mut focus = world.resource_mut::<InputFocus>();
            focus.set(focused, FocusCause::Navigated);
            world
                .run_system_once(|view: LoadoutView| view.hints())
                .unwrap()
        }

        fn draft(&mut self) -> LoadoutDraft {
            let mut editor =
                bevy::ecs::system::SystemState::<LoadoutEditor>::new(self.app.world_mut());
            let editor = editor.get_mut(self.app.world_mut()).unwrap();
            editor.draft().unwrap()
        }

        fn loadout(&self) -> &Loadout {
            &self.app.world().resource::<LocalProfiles>().0[0]
                .profile()
                .loadout
        }
    }

    #[test]
    fn a_thing_goes_on_the_ship_from_either_end() {
        let bow = Thing::Module(Module::Bow(Bow::Ram));
        let mut bench = Bench::new(&[ENGINE, bow]);
        let (engine_row, bow_row) = (bench.row(ENGINE), bench.row(bow));
        let engine_slot = bench.slot(ShipSlot::SternEngine);
        let bow_slot = bench.slot(ShipSlot::Bow);

        // The thing first.
        bench.confirm(engine_row);
        assert_eq!(bench.picked(), Picked::Thing(ENGINE));
        let target = FocusTarget::Slot(ShipSlot::SternEngine);
        assert_eq!(bench.next_focus(), Some(target));
        bench.confirm(engine_slot);
        assert_eq!(bench.picked(), Picked::Nothing);
        let own = Some(Fitted::Own(ENGINE));
        assert_eq!(bench.draft().fitted_in(ShipSlot::SternEngine), own);
        assert_eq!(bench.loadout().gear().count_of(ENGINE), 1, "it flies");

        // Off with it, and the slot first.
        bench.quick_move(engine_slot);
        let free = Some(Fitted::Free(FREE_ENGINE));
        assert_eq!(bench.draft().fitted_in(ShipSlot::SternEngine), free);
        assert_eq!(bench.loadout(), &Loadout::default());
        bench.confirm(engine_slot);
        assert_eq!(bench.picked(), Picked::Slot(ShipSlot::SternEngine));
        assert_eq!(bench.next_focus(), Some(FocusTarget::FirstInStash));
        bench.confirm(engine_row);
        assert_eq!(bench.picked(), Picked::Nothing);
        assert_eq!(bench.next_focus(), Some(target));
        assert_eq!(bench.draft().fitted_in(ShipSlot::SternEngine), own);

        // With the mouse; the focus stays where it clicked until the thing is fitted.
        bench.click(bow_row);
        assert_eq!(bench.picked(), Picked::Thing(bow));
        assert_eq!(bench.next_focus(), None);
        bench.click(bow_slot);
        assert_eq!(bench.draft().thing_in(ShipSlot::Bow), Some(bow));
        assert_eq!(bench.loadout().gear().modules.len(), 2);
    }

    /// One by one with the slot picked, or all at once.
    #[test]
    fn free_parts_come_back() {
        let mut bench = Bench::new(&[ENGINE, KIT]);
        let (engine, kit) = (bench.row(ENGINE), bench.row(KIT));
        let slot = bench.slot(ShipSlot::SternEngine);
        let free = (StashRow::FreePart(FREE_ENGINE), ui::MenuItem);
        let free = bench.app.world_mut().spawn(free).id();
        bench.confirm(engine);
        bench.confirm(slot);
        bench.confirm(slot);
        assert_eq!(bench.hints(free), [KeyHint::Confirm("FIT")]);
        bench.confirm(free);
        assert_eq!(bench.loadout(), &Loadout::default());

        bench.confirm(kit);
        bench.confirm(engine);
        bench.confirm(slot);
        let mut button = bench.app.world_mut().spawn(AllFreeButton);
        let button = button.observe(put_all_free_parts).id();
        bench.confirm(button);
        assert!(bench.loadout().fitting.gear().is_empty());
        assert_eq!(bench.loadout().carried.count_of(KIT), 1, "the hold stays");
    }

    #[test]
    fn things_go_into_the_hold_and_back() {
        let mut bench = Bench::new(&[KIT, LAUNCHER]);
        let (kit, launcher) = (bench.row(KIT), bench.row(LAUNCHER));
        bench.click(kit);
        assert!(bench.draft().carried.is_empty(), "only focused");
        bench.confirm(kit);
        bench.quick_move(launcher);
        let carried = &bench.loadout().carried;
        assert_eq!(carried.count_of(KIT), 1);
        assert_eq!(carried.count_of(LAUNCHER), 1);

        for thing in [KIT, LAUNCHER] {
            let row = bench.hold_row(thing);
            bench.confirm(row);
        }
        assert_eq!(bench.loadout(), &Loadout::default());

        // The launcher on the turret, and off it again.
        let turret = bench.slot(ShipSlot::Weapon);
        bench.confirm(launcher);
        bench.confirm(turret);
        assert_eq!(bench.loadout().weapon(), WeaponKind::GrenadeLauncher);
        bench.quick_move(turret);
        assert_eq!(bench.loadout(), &Loadout::default());
    }

    #[test]
    fn hints_name_what_the_buttons_do_with_the_focused_thing() {
        use KeyHint::{Confirm, QuickMove};

        let mut bench = Bench::new(&[KIT, LAUNCHER, ENGINE]);
        let (kit, launcher) = (bench.row(KIT), bench.row(LAUNCHER));
        let (engine, trade) = (bench.row(ENGINE), StashRow::Trade);
        let trade = bench.app.world_mut().spawn((trade, ui::MenuItem)).id();
        let (held, turret) = (bench.hold_row(KIT), bench.slot(ShipSlot::Weapon));
        let elsewhere = bench.app.world_mut().spawn(ui::MenuItem).id();

        assert_eq!(bench.hints(kit), [Confirm("TAKE IN")]);
        assert_eq!(
            bench.hints(launcher),
            [Confirm("PICK SLOT"), QuickMove("TAKE IN")]
        );
        assert_eq!(bench.hints(engine), [Confirm("PICK SLOT")]);
        assert_eq!(bench.hints(trade), [Confirm("OPEN")]);
        assert_eq!(bench.hints(held), [Confirm("PUT BACK")]);
        assert_eq!(bench.hints(turret), [Confirm("CHANGE")], "a free cannon");
        assert_eq!(bench.hints(elsewhere), []);

        bench.confirm(kit);
        assert_eq!(bench.hints(kit), [], "none left to take in");

        bench.confirm(turret);
        assert_eq!(bench.hints(launcher), [Confirm("FIT")]);
        assert_eq!(bench.hints(turret), [Confirm("CANCEL")]);
        bench.confirm(launcher);
        assert_eq!(
            bench.hints(turret),
            [Confirm("CHANGE"), QuickMove("TAKE OFF")]
        );
        bench.confirm(engine);
        let engine_slot = bench.slot(ShipSlot::SternEngine);
        assert_eq!(bench.hints(engine_slot), [Confirm("FIT")]);
    }

    /// Without touching the loadout.
    #[test]
    fn a_swatch_paints_the_ship() {
        let mut bench = Bench::new(&[KIT]);
        let kit = bench.row(KIT);
        bench.confirm(kit);
        let loadout = bench.loadout().clone();
        let mut swatch = |color| {
            let swatch = (ColorSwatch(color), ui::MenuItem);
            let mut swatch = bench.app.world_mut().spawn(swatch);
            swatch.observe(paint_ship).id()
        };
        let (cyan, pink, lime) = (
            swatch(ShipColor::Cyan),
            swatch(ShipColor::Pink),
            swatch(ShipColor::Lime),
        );
        let color = |bench: &Bench| {
            let profiles = bench.app.world().resource::<LocalProfiles>();
            profiles.0[0].profile().ship_color
        };
        assert_eq!(bench.hints(cyan), [], "it is cyan already");
        assert_eq!(bench.hints(pink), [KeyHint::Confirm("PAINT")]);
        bench.confirm(pink);
        assert_eq!(color(&bench), ShipColor::Pink);
        assert_eq!(bench.hints(pink), []);
        bench.click(lime);
        assert_eq!(color(&bench), ShipColor::Lime);
        assert_eq!(bench.loadout(), &loadout);
    }

    /// Only while the credits pay for it.
    #[test]
    fn hints_offer_a_repair() {
        use KeyHint::{Confirm, QuickMove};

        for (credits, affordable) in [(0, false), (repair_cost(worn_engine()) as u32, true)] {
            let mut bench = Bench::with_worn_engine(&[worn()], credits);
            let (row, slot) = (bench.row(worn()), bench.slot(ShipSlot::SternEngine));
            let repair = affordable.then_some(QuickMove("REPAIR"));
            let expected: Vec<_> = [Confirm("PICK SLOT")].into_iter().chain(repair).collect();
            assert_eq!(bench.hints(row), expected);
            assert_eq!(
                bench.hints(slot),
                [Confirm("REPAIR/CHANGE"), QuickMove("TAKE OFF")]
            );
            bench.confirm(slot);
            let repair = (StashRow::Repair(worn_engine()), ui::MenuItem);
            let repair = bench.app.world_mut().spawn(repair).id();
            let expected: Vec<_> = affordable
                .then_some(Confirm("REPAIR"))
                .into_iter()
                .collect();
            assert_eq!(bench.hints(repair), expected);
        }
    }

    fn worn_engine() -> DamagedPart {
        DamagedPart {
            module: Module::Engine(Engine::Double),
            condition: ConditionPercent::new(60),
        }
    }
    fn worn() -> Thing {
        Thing::DamagedPart(worn_engine())
    }

    impl Bench {
        /// With `things` in the stash, with a worn engine of its own on the ship.
        fn with_worn_engine(things: &[Thing], credits: u32) -> Self {
            let mut stashed = vec![worn()];
            stashed.extend(things);
            let mut bench = Self::new(&stashed);
            let mut profiles = bench.app.world_mut().resource_mut::<LocalProfiles>();
            let mut substances = Gear::default();
            substances.add(Thing::Substance(SubstanceKind::Brack), credits);
            profiles.0[0].change(|profile| {
                profile.stash.put(&substances);
                profile.sell(Thing::Substance(SubstanceKind::Brack), u32::MAX);
            });
            let (row, slot) = (bench.row(worn()), bench.slot(ShipSlot::SternEngine));
            bench.confirm(row);
            bench.confirm(slot);
            assert_eq!(bench.draft().thing_in(ShipSlot::SternEngine), Some(worn()));
            bench
        }

        fn stash(&self) -> &kyper_profile::Stash {
            &self.app.world().resource::<LocalProfiles>().0[0]
                .profile()
                .stash
        }
    }

    #[test]
    fn a_picked_damaged_part_offers_its_repair_first() {
        let slot = ShipSlot::SternEngine;
        let (fitted, _) = free_draft().fitted(slot, worn()).unwrap();
        let content = listed(&fitted, Picked::Slot(slot), &[ENGINE]);
        let rows: Vec<StashRow> = content.rows.iter().map(|&(row, _)| row).collect();
        assert_eq!(
            rows,
            [
                StashRow::Repair(worn_engine()),
                StashRow::Thing(ENGINE),
                StashRow::FreePart(FREE_ENGINE)
            ]
        );
    }

    /// On the ship by its slot, in the stash by its row, or all of them.
    #[test]
    fn damaged_parts_are_repaired_one_by_one_or_all_at_once() {
        let cost = repair_cost(worn_engine());
        let enough = 10 * cost as u32;
        let left = |repairs: u64| u64::from(enough) - repairs * cost;

        let mut bench = Bench::with_worn_engine(&[], enough);
        let slot = bench.slot(ShipSlot::SternEngine);
        let repair = (StashRow::Repair(worn_engine()), ui::MenuItem);
        let repair = bench.app.world_mut().spawn(repair).id();
        bench.confirm(slot);
        bench.confirm(repair);
        assert_eq!(bench.draft().thing_in(ShipSlot::SternEngine), Some(ENGINE));
        assert_eq!(bench.stash().count(worn()), 0);
        assert_eq!(bench.stash().credits(), left(1));

        // The spare one, not the one on the ship.
        let mut bench = Bench::with_worn_engine(&[worn()], enough);
        let row = bench.row(worn());
        bench.quick_move(row);
        assert_eq!(bench.draft().thing_in(ShipSlot::SternEngine), Some(worn()));
        assert_eq!(
            (bench.stash().count(worn()), bench.stash().count(ENGINE)),
            (1, 1)
        );
        assert_eq!(bench.stash().credits(), left(1));

        let mut bench = Bench::with_worn_engine(&[worn()], enough);
        let mut button = bench.app.world_mut().spawn(RepairAllButton);
        let button = button.observe(repair_all).id();
        bench.confirm(button);
        assert_eq!(bench.draft().thing_in(ShipSlot::SternEngine), Some(ENGINE));
        assert_eq!(
            (bench.stash().count(worn()), bench.stash().count(ENGINE)),
            (0, 2)
        );
        assert_eq!(bench.stash().credits(), left(2));

        // Not some of them for what the credits pay.
        let mut bench = Bench::with_worn_engine(&[worn()], cost as u32);
        let mut button = bench.app.world_mut().spawn(RepairAllButton);
        let button = button.observe(repair_all).id();
        bench.confirm(button);
        assert_eq!(bench.stash().count(worn()), 2);
        assert_eq!(bench.stash().credits(), cost);
    }

    #[test]
    fn a_double_click_fits_a_part_into_the_only_slot_that_takes_it() {
        let large = Thing::Module(Module::Core(Core::Large));
        let fusion = Thing::Module(Module::Core(Core::Fusion));
        let mut bench = Bench::with_worn_engine(&[large, fusion], 0);
        let (large_row, fusion_row) = (bench.row(large), bench.row(fusion));
        for (row, fitted) in [(large_row, large), (fusion_row, fusion)] {
            bench.double_click(row);
            assert_eq!(bench.draft().thing_in(ShipSlot::Core), Some(fitted));
            assert_eq!(bench.picked(), Picked::Nothing);
            // The focus stays in the stash, as after a click on the slot.
            let next = bench.next_focus();
            assert!(matches!(next, Some(FocusTarget::Stash { .. })), "{next:?}");
            bench.wait(1.0);
        }
        let draft = bench.draft();
        assert_eq!(draft.spare_count(bench.stash(), large), 1, "back again");
        assert_eq!(draft.spare_count(bench.stash(), fusion), 0);

        // Two clicks with a pause only pick it.
        bench.click(large_row);
        bench.wait(1.0);
        bench.click(large_row);
        assert_eq!(bench.picked(), Picked::Thing(large));
        assert_eq!(bench.draft(), draft);
    }

    #[test]
    fn a_double_click_prefers_an_empty_slot() {
        let frame = Thing::Module(Module::Frame);
        let mut bench = Bench::with_worn_engine(&[ENGINE, ENGINE, frame], 0);
        let (engine, frame) = (bench.row(ENGINE), bench.row(frame));
        bench.double_click(frame);
        bench.wait(1.0);
        bench.double_click(engine);
        let draft = bench.draft();
        assert_eq!(draft.thing_in(ShipSlot::SternEngine), Some(worn()));
        let flank_engines = |draft: &LoadoutDraft| {
            let slots = draft.slots().into_iter();
            slots
                .filter(|&slot| matches!(slot, ShipSlot::FlankEngine(..)))
                .filter(|&slot| draft.thing_in(slot) == Some(ENGINE))
                .count()
        };
        assert_eq!(flank_engines(&draft), 1, "one of the two");
    }

    #[test]
    fn a_double_click_fits_a_damaged_part() {
        let mut bench = Bench::with_worn_engine(&[], 0);
        let (row, slot) = (bench.row(worn()), bench.slot(ShipSlot::SternEngine));
        bench.quick_move(slot);
        let free = Some(Fitted::Free(FREE_ENGINE));
        assert_eq!(bench.draft().fitted_in(ShipSlot::SternEngine), free);
        bench.double_click(row);
        assert_eq!(bench.draft().thing_in(ShipSlot::SternEngine), Some(worn()));
    }

    /// The rows may move between the clicks: the second one may land on another row, or below the
    /// last.
    #[test]
    fn a_double_click_counts_wherever_its_second_click_lands() {
        let ram = Thing::Module(Module::Bow(Bow::Ram));
        for lands_on_a_row in [true, false] {
            let mut bench = Bench::new(&[ram, ENGINE]);
            let first = bench.row(ram);
            let second = match lands_on_a_row {
                true => bench.row(ENGINE),
                false => bench.app.world_mut().spawn(StashList::default()).id(),
            };
            bench.click(first);
            bench.click(second);
            let own = Some(Fitted::Own(ram));
            assert_eq!(bench.draft().fitted_in(ShipSlot::Bow), own);
            assert_eq!(bench.picked(), Picked::Nothing);
        }

        let mut bench = Bench::new(&[LAUNCHER]);
        let launcher = bench.row(LAUNCHER);
        bench.double_click(launcher);
        assert_eq!(bench.loadout().weapon(), WeaponKind::GrenadeLauncher);
    }

    /// The first click fits the thing into the picked slot; the second one, on whatever row is
    /// there by now, does nothing more.
    #[test]
    fn a_double_click_with_a_slot_picked_fits_once() {
        let mut bench = Bench::with_worn_engine(&[ENGINE, LAUNCHER], 0);
        let (engine, launcher) = (bench.row(ENGINE), bench.row(LAUNCHER));
        let slot = bench.slot(ShipSlot::SternEngine);
        bench.confirm(slot);
        bench.click(engine);
        let fitted = bench.draft();
        assert_eq!(fitted.thing_in(ShipSlot::SternEngine), Some(ENGINE));
        bench.click(launcher);
        assert_eq!(bench.draft(), fitted);
        assert_eq!(bench.picked(), Picked::Nothing);
    }

    /// Two presses of the button, and nothing of the row's.
    #[test]
    fn a_double_click_on_a_button_presses_it_twice() {
        let mut bench = Bench::new(&[LAUNCHER, LAUNCHER, LAUNCHER]);
        let row = bench.row(LAUNCHER);
        let button = (MoveButton, RowButton, ChildOf(row));
        let mut button = bench.app.world_mut().spawn(button);
        let button = button.observe(move_on_click).id();
        bench.double_click(button);
        let draft = bench.draft();
        assert_eq!(draft.carried.count_of(LAUNCHER), 2);
        assert_eq!(draft.gear().weapons.len(), 2, "none on the turret");
        assert_eq!(bench.picked(), Picked::Nothing);
    }
}
