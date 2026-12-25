//! The inventory overlay (`docs/PLAN.md` §6.9): what to take and what to leave, during the
//! raid. A button opens it on the outer side of its view (each view its own in
//! split-screen), and it never pauses or exposes the ship. While it is open the sticks and
//! triggers still fly, aim, fire and beam; the d-pad and face buttons belong to it. It also
//! opens by itself when the beam catches a derelict with something left in it.
//!
//! - **Two columns:** HOLD, what the ship carries by kind (substances, items, weapons,
//!   modules), under the hold's weight bar; and NEARBY, what the beam holds: a pickup, what a
//!   derelict has inside (placeholders until the beam has searched them, one after the
//!   other), or the substances of a canister or synthesizer.
//! - **Swapping is one step:** focusing a nearby thing that doesn't fit marks the hold rows
//!   whose throwing out would make room; a press on one throws it out of the back and takes
//!   the new one (two actions on consecutive ticks, `crate::input`).
//! - **Substances** go out 10 a press, all of the kind while held; confirm held moves them into
//!   or out of a towed canister, one on a mount, or a synthesizer on the beam.
//! - **Canisters on the hull** are HOLD rows: confirm held empties one, the throw button
//!   releases it out of the back.
//!
//! It only sends [`InventoryAction`]s (and item uses): the sim decides. The overlay's state
//! is the controller's ([`InventoryOverlay`]), stepped by `crate::input::write_ship_input`;
//! [`Listing`] is what both columns list, built from the world every frame.

use std::borrow::Cow;

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    ui::{CalculatedClip, UiSystems},
    ui_widgets::ScrollIntoView,
};
use kyper_sim::prelude::*;
use kyper_sim::salvage::{HatchContents, HatchPart, Loot, Stowage};

use crate::GameState;
use crate::bindings::{BoundInput, ShipAction};
use crate::button_labels::{ButtonCap, ButtonCaps, MouseCap, PadButton};
use crate::camera::{PlayerView, ViewArea, ViewUi};
use crate::discovery::{Glint, HatchDiscovered};
use crate::hud;
use crate::icons::{Icon, IconNode, accent_color};
use crate::input::{BeamLock, ControlledShip, InventoryWorld};
use crate::livery;
use crate::prompt::{PromptText, prompt};
use crate::render::substance_color;
use crate::roster::InputDevice;
use crate::scroll_list::{SCROLLBAR_SPACE, spawn_scroll_list};
use crate::ui::{self, UiFont, colors};
use crate::units;

/// How long (s) the throw button must be held on a substance row to throw out all of the
/// kind; a press throws out a batch.
pub const THROW_ALL_SECS: f32 = 0.5;

/// Width (logical px) of a column's rows, enough for `LEGENDARY DATA CORE`, beside which its
/// scrollbar has room, and the height of a row or a heading.
const LIST_WIDTH: f32 = 224.0;
const COLUMN_WIDTH: f32 = LIST_WIDTH + SCROLLBAR_SPACE;
const ROW_HEIGHT: f32 = 18.0;
const COLUMNS_GAP: f32 = hud::COLUMN_GAP * 2.0;
const PANEL_PADDING: f32 = 8.0;
/// Height of the hold's weight bar, and the gap under it.
const GAUGE_HEIGHT: f32 = 4.0;
const GAUGE_GAP: f32 = 4.0;
/// At most this share (%) of its view's width: short of the view's middle, where its ship is, so
/// the view stays visible.
const MAX_WIDTH_PERCENT: f32 = 45.0;
/// Length (logical px) of the bar on the row being searched.
const SEARCH_BAR_WIDTH: f32 = 76.0;
/// Distance (logical px) of the overlay from the view's side edge.
const SIDE_INSET: f32 = 14.0;
/// How bright a nearby row is while the hold has no room for it.
const NO_ROOM_DIM: f32 = 0.45;

/// A row of the HOLD column: what the ship carries of one kind, or a canister on a mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldRow {
    Thing(Thing),
    /// The canister on this mount (`ShipStats::canister_mounts`).
    Canister(usize),
}

/// A row of the NEARBY column, by where its contents are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NearbyRow {
    /// The loose item, weapon or module the beam holds.
    Pickup(Entity),
    /// Part of what a hatch of the derelict the beam holds has in it; all of it while it is
    /// sealed ([`HatchPart::Loot`]).
    Hatch {
        derelict: Entity,
        spot: usize,
        part: HatchPart,
    },
    /// The substances of one kind in the canister the beam holds.
    Canister {
        canister: Entity,
        kind: SubstanceKind,
    },
}

/// Which column a row is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Hold,
    Nearby,
}

/// A row of either column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKey {
    Hold(HoldRow),
    Nearby(NearbyRow),
}

impl RowKey {
    pub fn column(self) -> Column {
        match self {
            RowKey::Hold(_) => Column::Hold,
            RowKey::Nearby(_) => Column::Nearby,
        }
    }
}

/// What a row holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contents {
    Things {
        thing: Thing,
        count: u32,
    },
    /// Something in a sealed hatch: what it is shows once the beam has searched it.
    Unsearched(Search),
    /// A canister on a mount, with what it holds.
    Canister {
        substances: Substances,
        capacity: u32,
    },
}

/// How far the search for what a sealed hatch holds is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    /// Its turn comes after the ones before it.
    Waiting,
    /// The ship's beam is on it; the row's bar shows how far ([`SearchFill`]).
    Running,
}

/// A listed row: where it is, what it holds and what one of it weighs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub key: RowKey,
    pub contents: Contents,
    pub unit_grams: u32,
}

impl Row {
    fn grams(&self) -> u32 {
        match self.contents {
            Contents::Things { count, .. } => count * self.unit_grams,
            Contents::Unsearched(_) => 0,
            Contents::Canister { substances, .. } => substances.units() * self.unit_grams,
        }
    }
}

/// The canister the beam holds, or a synthesizer it does, whose store is filled and emptied like
/// one: for the NEARBY column's heading, and what confirm on a hold substance row fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeamedStore {
    pub entity: Entity,
    pub kind: BeamedStoreKind,
    pub substances: Substances,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeamedStoreKind {
    /// Takes any kind of substance, up to `capacity` units in all.
    Canister { capacity: u32 },
    /// Takes what it has room for of each kind.
    Synthesizer { room: Substances },
}

impl BeamedStore {
    pub fn takes(&self, kind: SubstanceKind) -> bool {
        match self.kind {
            BeamedStoreKind::Canister { capacity } => self.substances.units() < capacity,
            BeamedStoreKind::Synthesizer { room } => room.units_of(kind) > 0,
        }
    }

    /// Whether it takes any of `substances`.
    pub fn takes_any_of(&self, substances: &Substances) -> bool {
        substances.kinds().any(|(kind, _)| self.takes(kind))
    }
}

/// Looks up the [`BeamedStore`] a beam holds.
#[derive(SystemParam)]
pub struct BeamedStores<'w, 's> {
    canister_config: Res<'w, CanisterConfig>,
    synthesizer_config: Res<'w, SynthesizerConfig>,
    canisters: Query<'w, 's, &'static Canister>,
    synthesizers: Query<'w, 's, &'static Synthesizer>,
}

impl BeamedStores<'_, '_> {
    pub fn get(&self, entity: Entity) -> Option<BeamedStore> {
        if let Ok(canister) = self.canisters.get(entity) {
            return Some(BeamedStore {
                entity,
                kind: BeamedStoreKind::Canister {
                    capacity: self.canister_config.capacity,
                },
                substances: canister.substances,
            });
        }
        let synthesizer = self.synthesizers.get(entity).ok()?;
        let mut room = Substances::NONE;
        for kind in SubstanceKind::BY_WORTH {
            let units = synthesizer.room_for(kind, &self.synthesizer_config);
            room.add(Substances::of(kind, units));
        }
        Some(BeamedStore {
            entity,
            kind: BeamedStoreKind::Synthesizer { room },
            substances: synthesizer.store,
        })
    }
}

/// What both columns list for a ship, and what the hold has room for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listing {
    pub hold: Vec<Row>,
    pub nearby: Vec<Row>,
    pub free_grams: u32,
    pub capacity_grams: u32,
    /// Substance units a press of the throw button throws out.
    pub batch_units: u32,
    /// What the derelict the beam holds is, if there is or may be something left in it.
    pub derelict: Option<&'static str>,
    pub store: Option<BeamedStore>,
    /// The first canister on a mount with room: what confirm on a hold substance row fills if the
    /// beam holds nothing that takes them ([`Listing::fill_target`]).
    pub mount_with_room: Option<usize>,
}

/// What [`Listing::new`] lists in the NEARBY column: what the ship's beam holds.
pub struct Beamed<'a> {
    pub pickup: Option<(Entity, &'a Pickup)>,
    pub derelict: Option<(Entity, &'a Derelict, &'a HatchContents)>,
    /// What the ship's beam is searching.
    pub salvage: Salvage,
    pub store: Option<BeamedStore>,
}

impl Listing {
    /// The rows for a ship with `hold`, canisters of `canister_capacity` on `mounts`
    /// and what its beam holds.
    pub fn new(
        hold: &Hold,
        hold_config: &HoldConfig,
        batch_units: u32,
        canister_capacity: u32,
        mounts: &CanisterMounts,
        beamed: Beamed,
    ) -> Self {
        let thing_row = |key: RowKey, thing: Thing, count: u32| Row {
            key,
            contents: Contents::Things { thing, count },
            unit_grams: hold_config.grams(thing),
        };

        let mut rows = Vec::new();
        for (thing, entry_count) in hold.gear().entries() {
            match rows.iter_mut().find(|row: &&mut Row| {
                matches!(row.contents, Contents::Things { thing: listed, .. } if listed == thing)
            }) {
                Some(Row {
                    contents: Contents::Things { count, .. },
                    ..
                }) => *count += entry_count,
                _ => rows.push(thing_row(
                    RowKey::Hold(HoldRow::Thing(thing)),
                    thing,
                    entry_count,
                )),
            }
        }
        for (mount, canister) in mounts.mounted() {
            rows.push(Row {
                key: RowKey::Hold(HoldRow::Canister(mount)),
                contents: Contents::Canister {
                    substances: canister.substances,
                    capacity: canister_capacity,
                },
                unit_grams: hold_config.substance_grams,
            });
        }
        let hold_rows = rows;

        let mut nearby: Vec<Row> = beamed
            .pickup
            .into_iter()
            .map(|(entity, pickup)| {
                let key = RowKey::Nearby(NearbyRow::Pickup(entity));
                thing_row(key, pickup.thing(), pickup.units())
            })
            .collect();
        let mut derelict_name = None;
        if let Some((derelict, body, contents)) = beamed.derelict {
            for spot in 0..body.spots.len() {
                let key = |part| {
                    RowKey::Nearby(NearbyRow::Hatch {
                        derelict,
                        spot,
                        part,
                    })
                };
                let rows = match contents.revealed(spot) {
                    None => vec![Row {
                        key: key(HatchPart::Loot),
                        contents: Contents::Unsearched(
                            if beamed.salvage.hatch() == Some((derelict, spot)) {
                                Search::Running
                            } else {
                                Search::Waiting
                            },
                        ),
                        unit_grams: 0,
                    }],
                    Some(Stowage { loot, materials }) => {
                        let loot = match loot {
                            Loot::Nothing => None,
                            Loot::Substances { kind, units } => {
                                Some((Thing::Substance(kind), units))
                            }
                            Loot::Item(_)
                            | Loot::Weapon(_)
                            | Loot::Module(_)
                            | Loot::DamagedPart(_)
                            | Loot::Valuable(_) => loot.thing().map(|thing| (thing, 1)),
                        };
                        let loot = loot
                            .map(|(thing, count)| thing_row(key(HatchPart::Loot), thing, count));
                        let materials = materials.kinds().map(|(kind, units)| {
                            let key = key(HatchPart::Material(kind));
                            thing_row(key, Thing::Material(kind), units)
                        });
                        loot.into_iter().chain(materials).collect()
                    }
                };
                if !rows.is_empty() {
                    derelict_name = Some(derelict_name_of(&body.kind));
                }
                nearby.extend(rows);
            }
        }
        if let Some(store) = &beamed.store {
            for (kind, units) in store.substances.kinds() {
                nearby.push(thing_row(
                    RowKey::Nearby(NearbyRow::Canister {
                        canister: store.entity,
                        kind,
                    }),
                    Thing::Substance(kind),
                    units,
                ));
            }
        }
        let mount_with_room = mounts
            .mounted()
            .find(|(_, mounted)| mounted.substances.units() < canister_capacity)
            .map(|(mount, _)| mount);

        Self {
            hold: hold_rows,
            nearby,
            free_grams: hold.free_grams(hold_config),
            capacity_grams: hold.capacity_grams(),
            batch_units,
            derelict: derelict_name,
            store: beamed.store,
            mount_with_room,
        }
    }

    /// What confirm on the hold's substances of `kind` fills: the canister or synthesizer on the
    /// beam, or else a canister on a mount, while it takes them.
    pub fn fill_target(&self, kind: SubstanceKind) -> Option<CarriedCanister> {
        self.store
            .filter(|store| store.takes(kind))
            .map(|store| CarriedCanister::Towed(store.entity))
            .or(self.mount_with_room.map(CarriedCanister::Mounted))
    }

    pub fn rows(&self, column: Column) -> &[Row] {
        match column {
            Column::Hold => &self.hold,
            Column::Nearby => &self.nearby,
        }
    }

    pub fn row(&self, key: RowKey) -> Option<&Row> {
        self.rows(key.column()).iter().find(|row| row.key == key)
    }

    /// Whether the hold has room for (some of) a nearby row's contents.
    pub fn fits(&self, row: &Row) -> bool {
        self.free_grams >= row.unit_grams
    }

    /// A nearby row whose thing the hold has no room for, not even for one: the row to make room
    /// for. Not substances, which go in as far as they fit.
    pub fn wanted(&self, key: RowKey) -> Option<Row> {
        let row = self.row(key).filter(|_| key.column() == Column::Nearby)?;
        match row.contents {
            Contents::Things {
                thing:
                    Thing::Item(_)
                    | Thing::Weapon(_)
                    | Thing::Module(_)
                    | Thing::DamagedPart(_)
                    | Thing::Valuable(_)
                    | Thing::Material(_),
                ..
            } if !self.fits(row) => Some(*row),
            Contents::Things { .. } | Contents::Unsearched(_) | Contents::Canister { .. } => None,
        }
    }

    /// How many of `thing` a press of the throw button throws out.
    fn throw_count(&self, thing: Thing) -> u32 {
        match thing {
            Thing::Substance(_) => self.batch_units,
            Thing::Item(_)
            | Thing::Weapon(_)
            | Thing::Module(_)
            | Thing::DamagedPart(_)
            | Thing::Valuable(_)
            | Thing::Material(_) => 1,
        }
    }

    /// What throwing out of hold row `row` makes room for the thing of nearby row
    /// `wanted`, or `None` if it doesn't: the thing, a batch of the substances or one of a
    /// material, or all of them if that isn't enough.
    pub fn room_making_throw(&self, row: &Row, wanted: &Row) -> Option<InventoryAction> {
        let needed = wanted.unit_grams;
        let Contents::Things { thing: wanted, .. } = wanted.contents else {
            return None;
        };
        let frees = |grams: u32| self.free_grams + grams >= needed;
        match row.contents {
            Contents::Things { thing, .. } if thing == wanted => None,
            Contents::Things { thing, count: held } => {
                let press = self.throw_count(thing);
                let most = match thing {
                    Thing::Substance(_) | Thing::Material(_) => held,
                    Thing::Item(_)
                    | Thing::Weapon(_)
                    | Thing::Module(_)
                    | Thing::DamagedPart(_)
                    | Thing::Valuable(_) => press,
                };
                [press, most]
                    .into_iter()
                    .find(|&count| frees(count.min(held) * row.unit_grams))
                    .map(|count| InventoryAction::Drop { thing, count })
            }
            // Not in the hold.
            Contents::Canister { .. } | Contents::Unsearched(_) => None,
        }
    }
}

fn derelict_name_of(kind: &DerelictKind) -> &'static str {
    match kind {
        DerelictKind::Wreck => "WRECK",
        DerelictKind::Satellite => "SATELLITE",
        DerelictKind::Ship(_) => "DERELICT SHIP",
        DerelictKind::GuardShip(_) => "DERELICT GUARD SHIP",
    }
}

/// A controller's inventory overlay.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub enum InventoryOverlay {
    #[default]
    Closed,
    Open(OpenOverlay),
}

/// Where an open overlay's focus is, and what its buttons were doing last frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpenOverlay {
    pub column: Column,
    /// The focused row, kept by key so it stays on its contents as rows come and go;
    /// `index` is where it was, for the neighbour to take over when it goes.
    pub focus: Option<RowKey>,
    index: usize,
    /// A nearby thing the hold has no room for, while the player picks what to throw out
    /// for it in the HOLD column.
    pub making_room_for: Option<NearbyRow>,
    /// The row the mouse cursor was on last frame: the cursor takes the focus when it
    /// moves onto another one, not while it rests.
    pointed: Option<RowKey>,
    confirm_held: bool,
    throw: ThrowButton,
}

/// The throw button, for a substance row's press (a batch) and hold (all of the kind).
#[derive(Debug, Clone, Copy, PartialEq)]
enum ThrowButton {
    Up,
    Down { since_secs: f32, all_thrown: bool },
}

/// What the player does with the overlay this frame: presses (this frame only) and held
/// buttons.
#[derive(Debug, Clone, Copy, Default)]
pub struct OverlayControls {
    pub toggle: bool,
    /// The back button: back out of making room, or close.
    pub back: bool,
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    /// Held: the confirm button (or Enter, or a left click on a row).
    pub confirm: bool,
    /// Held: West (or Backspace, or a right click on a row).
    pub throw: bool,
    /// The row under the mouse cursor, which takes the focus.
    pub pointed: Option<RowKey>,
}

/// What the overlay has the ship do this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayCommand {
    None,
    /// Press an action once.
    Press(InventoryAction),
    /// Press an action, then the next: throwing something out to take something else.
    PressInTurn(InventoryAction, InventoryAction),
    /// Hold an action while the button is held: moving substances to or from a canister.
    Hold(InventoryAction),
    UseItem(ItemKind),
}

/// What the confirm button does on a row, for the prompt and for [`InventoryOverlay::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAction {
    Take,
    /// Pick what to throw out to make room for it.
    MakeRoom,
    /// Throw the focused hold row out for the thing the player makes room for.
    Swap,
    Use,
    Equip,
    /// Move substances from a canister, towed or on a mount, into the hold (held).
    ToHold,
    /// Move the kind from the hold into the towed canister, or else one on a mount (held).
    IntoCanister,
}

impl InventoryOverlay {
    pub fn is_open(&self) -> bool {
        match self {
            InventoryOverlay::Open(_) => true,
            InventoryOverlay::Closed => false,
        }
    }

    /// Opens on the NEARBY column if the beam holds anything to list there, else on the HOLD column.
    fn open(listing: &Listing) -> Self {
        let column = if listing.nearby.is_empty() {
            Column::Hold
        } else {
            Column::Nearby
        };
        InventoryOverlay::open_at(listing, column, 0)
    }

    /// Opens on the first hatch of the derelict the beam caught.
    pub fn open_on_derelict(listing: &Listing) -> Self {
        let first_hatch = listing
            .nearby
            .iter()
            .position(|row| matches!(row.key, RowKey::Nearby(NearbyRow::Hatch { .. })))
            .unwrap_or(0);
        InventoryOverlay::open_at(listing, Column::Nearby, first_hatch)
    }

    /// Opens on row `index` of `column`. The confirm and throw buttons may be held right now for
    /// what they do outside the overlay (West calls the evac), so both start as held and do
    /// nothing until they are released and pressed again.
    fn open_at(listing: &Listing, column: Column, index: usize) -> Self {
        InventoryOverlay::Open(OpenOverlay {
            column,
            focus: listing.rows(column).get(index).map(|row| row.key),
            index,
            making_room_for: None,
            pointed: None,
            confirm_held: true,
            throw: ThrowButton::Down {
                since_secs: 0.0,
                all_thrown: true,
            },
        })
    }

    /// Steps the overlay at `now_secs` (elapsed) and returns what the ship does.
    pub fn step(
        &mut self,
        controls: &OverlayControls,
        now_secs: f32,
        listing: &Listing,
    ) -> OverlayCommand {
        let open = match self {
            InventoryOverlay::Closed => {
                if controls.toggle {
                    *self = InventoryOverlay::open(listing);
                }
                return OverlayCommand::None;
            }
            InventoryOverlay::Open(open) => open,
        };
        if controls.toggle || (controls.back && open.making_room_for.is_none()) {
            *self = InventoryOverlay::Closed;
            return OverlayCommand::None;
        }
        open.keep_focus(listing);
        if controls.back {
            open.stop_making_room(listing);
        }
        // A click acts on the row under the cursor, wherever the focus went meanwhile.
        let clicked = (controls.confirm && !open.confirm_held)
            || (controls.throw && open.throw == ThrowButton::Up);
        let newly_pointed = controls
            .pointed
            .filter(|&row| clicked || open.pointed != Some(row));
        open.pointed = controls.pointed;
        if let Some(pointed) = newly_pointed
            && listing.row(pointed).is_some()
        {
            if pointed.column() == Column::Nearby {
                open.making_room_for = None;
            }
            open.column = pointed.column();
            open.focus = Some(pointed);
            open.keep_focus(listing);
        }
        if controls.up {
            open.move_to(listing, open.index.saturating_sub(1));
        }
        if controls.down {
            open.move_to(listing, open.index + 1);
        }
        if controls.left && open.column == Column::Nearby {
            open.go_to_hold(listing);
        }
        if controls.right && open.column == Column::Hold {
            open.stop_making_room(listing);
            if open.column == Column::Hold {
                open.column = Column::Nearby;
                open.index = 0;
                open.focus = listing.nearby.first().map(|row| row.key);
            }
        }

        let confirm_pressed = controls.confirm && !open.confirm_held;
        open.confirm_held = controls.confirm;
        let throw_pressed = match (open.throw, controls.throw) {
            (ThrowButton::Up, true) => {
                open.throw = ThrowButton::Down {
                    since_secs: now_secs,
                    all_thrown: false,
                };
                true
            }
            (ThrowButton::Down { .. }, false) => {
                open.throw = ThrowButton::Up;
                false
            }
            (ThrowButton::Up, false) | (ThrowButton::Down { .. }, true) => false,
        };

        let Some(row) = open.focus.and_then(|key| listing.row(key)).copied() else {
            return OverlayCommand::None;
        };
        if controls.throw {
            return open.throw_command(listing, row, throw_pressed, now_secs);
        }
        let Some(action) = open.confirm_action(listing, &row) else {
            return OverlayCommand::None;
        };
        if !controls.confirm {
            return OverlayCommand::None;
        }
        match (action, row.key, row.contents) {
            (ConfirmAction::ToHold, RowKey::Nearby(NearbyRow::Canister { canister, kind }), _) => {
                OverlayCommand::Hold(InventoryAction::EmptyCanister {
                    canister: CarriedCanister::Towed(canister),
                    kind,
                })
            }
            (
                ConfirmAction::ToHold,
                RowKey::Hold(HoldRow::Canister(mount)),
                Contents::Canister { substances, .. },
            ) => match substances.best_kind() {
                Some(kind) => OverlayCommand::Hold(InventoryAction::EmptyCanister {
                    canister: CarriedCanister::Mounted(mount),
                    kind,
                }),
                None => OverlayCommand::None,
            },
            (
                ConfirmAction::IntoCanister,
                _,
                Contents::Things {
                    thing: Thing::Substance(kind),
                    ..
                },
            ) => match listing.fill_target(kind) {
                Some(canister) => {
                    OverlayCommand::Hold(InventoryAction::FillCanister { canister, kind })
                }
                None => OverlayCommand::None,
            },
            _ if !confirm_pressed => OverlayCommand::None,
            (ConfirmAction::Take, RowKey::Nearby(nearby), _) => {
                take_action(nearby).map_or(OverlayCommand::None, OverlayCommand::Press)
            }
            (ConfirmAction::MakeRoom, _, _) => {
                open.go_to_hold(listing);
                OverlayCommand::None
            }
            (ConfirmAction::Swap, _, _) => {
                let (Some(throw), Some(take)) = (
                    open.wanted(listing)
                        .and_then(|wanted| listing.room_making_throw(&row, &wanted)),
                    open.making_room_for.and_then(take_action),
                ) else {
                    return OverlayCommand::None;
                };
                open.making_room_for = None;
                OverlayCommand::PressInTurn(throw, take)
            }
            (
                ConfirmAction::Use,
                _,
                Contents::Things {
                    thing: Thing::Item(kind),
                    ..
                },
            ) => OverlayCommand::UseItem(kind),
            (
                ConfirmAction::Equip,
                _,
                Contents::Things {
                    thing: Thing::Weapon(kind),
                    ..
                },
            ) => OverlayCommand::Press(InventoryAction::Equip(kind)),
            _ => OverlayCommand::None,
        }
    }
}

/// The action that takes what a nearby row holds; `None` for a canister's substances, which
/// move while held.
fn take_action(row: NearbyRow) -> Option<InventoryAction> {
    match row {
        NearbyRow::Pickup(pickup) => Some(InventoryAction::Take(pickup)),
        NearbyRow::Hatch {
            derelict,
            spot,
            part,
        } => Some(InventoryAction::TakeFromHatch {
            derelict,
            spot,
            part,
        }),
        NearbyRow::Canister { .. } => None,
    }
}

impl OpenOverlay {
    /// Puts the focus back on its row, or on the row now where it was.
    fn keep_focus(&mut self, listing: &Listing) {
        let rows = listing.rows(self.column);
        match self
            .focus
            .and_then(|key| rows.iter().position(|row| row.key == key))
        {
            Some(index) => self.index = index,
            None => self.move_to(listing, self.index),
        }
        if self
            .making_room_for
            .is_some_and(|wanted| listing.wanted(RowKey::Nearby(wanted)).is_none())
        {
            self.making_room_for = None;
        }
    }

    fn move_to(&mut self, listing: &Listing, index: usize) {
        let rows = listing.rows(self.column);
        self.index = index.min(rows.len().saturating_sub(1));
        self.focus = rows.get(self.index).map(|row| row.key);
    }

    /// To the HOLD column; from a nearby thing the hold has no room for, to make room for
    /// it, on the first row that would.
    fn go_to_hold(&mut self, listing: &Listing) {
        let wanted = self.focus.and_then(|key| match key {
            RowKey::Nearby(nearby) => listing.wanted(key).map(|row| (nearby, row)),
            RowKey::Hold(_) => None,
        });
        self.column = Column::Hold;
        self.making_room_for = wanted.map(|(nearby, _)| nearby);
        let first_marked = wanted.and_then(|(_, wanted)| {
            listing
                .hold
                .iter()
                .position(|row| listing.room_making_throw(row, &wanted).is_some())
        });
        self.move_to(listing, first_marked.unwrap_or(0));
    }

    /// Back to the nearby thing the player was making room for.
    fn stop_making_room(&mut self, listing: &Listing) {
        let Some(wanted) = self.making_room_for.take() else {
            return;
        };
        self.column = Column::Nearby;
        self.focus = Some(RowKey::Nearby(wanted));
        self.keep_focus(listing);
    }

    /// The thing the HOLD column marks rows for: the one the player makes room for, or the
    /// focused nearby thing if the hold has no room for it.
    pub fn wanted(&self, listing: &Listing) -> Option<Row> {
        match self.column {
            Column::Hold => self
                .making_room_for
                .and_then(|nearby| listing.wanted(RowKey::Nearby(nearby))),
            Column::Nearby => self.focus.and_then(|key| listing.wanted(key)),
        }
    }

    /// What the confirm button does on `row`, if anything.
    pub fn confirm_action(&self, listing: &Listing, row: &Row) -> Option<ConfirmAction> {
        match (row.key, row.contents) {
            (RowKey::Nearby(NearbyRow::Canister { .. }), _) => {
                (listing.free_grams >= row.unit_grams).then_some(ConfirmAction::ToHold)
            }
            (_, Contents::Unsearched(_)) => None,
            (RowKey::Nearby(_), Contents::Canister { .. }) => None,
            (RowKey::Nearby(_), _) if listing.fits(row) => Some(ConfirmAction::Take),
            (RowKey::Nearby(_), Contents::Things { .. }) => {
                listing.wanted(row.key).map(|_| ConfirmAction::MakeRoom)
            }
            (RowKey::Hold(_), _) if self.making_room_for.is_some() => {
                let wanted = self.wanted(listing)?;
                listing
                    .room_making_throw(row, &wanted)
                    .map(|_| ConfirmAction::Swap)
            }
            (RowKey::Hold(_), Contents::Canister { substances, .. }) => (!substances.is_empty()
                && listing.free_grams >= row.unit_grams)
                .then_some(ConfirmAction::ToHold),
            (RowKey::Hold(_), Contents::Things { thing, .. }) => match thing {
                Thing::Item(_) => Some(ConfirmAction::Use),
                Thing::Weapon(_) => Some(ConfirmAction::Equip),
                Thing::Module(_)
                | Thing::DamagedPart(_)
                | Thing::Valuable(_)
                | Thing::Material(_) => None,
                Thing::Substance(kind) => listing
                    .fill_target(kind)
                    .map(|_| ConfirmAction::IntoCanister),
            },
        }
    }

    /// What the throw button does on `row`: throws a hold row's thing out on a press, its
    /// substances 10 a press and all of the kind once held long enough.
    fn throw_command(
        &mut self,
        listing: &Listing,
        row: Row,
        pressed: bool,
        now_secs: f32,
    ) -> OverlayCommand {
        let (
            RowKey::Hold(_),
            ThrowButton::Down {
                since_secs,
                all_thrown,
            },
        ) = (row.key, self.throw)
        else {
            return OverlayCommand::None;
        };
        match row.contents {
            Contents::Things {
                thing: thing @ Thing::Substance(_),
                count,
            } if !all_thrown && now_secs - since_secs >= THROW_ALL_SECS => {
                self.throw = ThrowButton::Down {
                    since_secs,
                    all_thrown: true,
                };
                OverlayCommand::Press(InventoryAction::Drop { thing, count })
            }
            Contents::Things { thing, .. } if pressed => {
                OverlayCommand::Press(InventoryAction::Drop {
                    thing,
                    count: listing.throw_count(thing),
                })
            }
            Contents::Things { .. } | Contents::Unsearched(_) => OverlayCommand::None,
            Contents::Canister { .. } => match row.key {
                RowKey::Hold(HoldRow::Canister(mount)) if pressed => {
                    OverlayCommand::Press(InventoryAction::DropCanister { mount })
                }
                RowKey::Hold(_) | RowKey::Nearby(_) => OverlayCommand::None,
            },
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        OnEnter(GameState::Match),
        spawn_panels.after(hud::spawn_huds),
    )
    .add_systems(
        Update,
        (update_panels, fill_search_bars, glint_rows)
            .chain()
            .run_if(in_state(GameState::Match)),
    )
    .add_systems(
        PostUpdate,
        scroll_to_focused_row
            .after(UiSystems::Layout)
            .run_if(in_state(GameState::Match)),
    );
}

/// A view's overlay panel, at the outer side of the view. Its frame and lists stay, so a list
/// keeps its place; what they hold is rebuilt when it changes.
#[derive(Component)]
struct OverlayPanel {
    parts: PanelParts,
    shown: Option<PanelLook>,
    /// The focused row and its place in its column, which the list last followed.
    followed: Option<(RowKey, usize)>,
    /// The row to scroll to once it is laid out.
    scroll_to: Option<RowKey>,
}

/// The nodes of a panel that change.
#[derive(Debug, Clone, Copy)]
struct PanelParts {
    columns: Entity,
    /// Around the lists, to give them their height.
    list_areas: [Entity; 2],
    weight: Entity,
    gauge: Entity,
    hold: Entity,
    nearby: Entity,
    hints: Entity,
    /// Over the panel, to keep the mouse off it.
    mouse_guard: Entity,
}

/// How a panel's columns lie. The panel's size only depends on this, not on what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColumnLayout {
    SideBySide,
    /// In a view too narrow for that.
    Stacked,
}

impl ColumnLayout {
    fn in_view(view_width: f32) -> Self {
        let borders = 2.0;
        let needed = COLUMN_WIDTH * 2.0 + COLUMNS_GAP + PANEL_PADDING * 2.0 + borders;
        match view_width * MAX_WIDTH_PERCENT / 100.0 >= needed {
            true => ColumnLayout::SideBySide,
            false => ColumnLayout::Stacked,
        }
    }

    fn direction(self) -> FlexDirection {
        match self {
            ColumnLayout::SideBySide => FlexDirection::Row,
            ColumnLayout::Stacked => FlexDirection::Column,
        }
    }

    /// The last row that shows of a longer list is cut in half: there is more.
    fn list_height(self) -> f32 {
        let rows = match self {
            ColumnLayout::SideBySide => 14.5,
            ColumnLayout::Stacked => 10.5,
        };
        rows * ROW_HEIGHT
    }

    fn width(self) -> f32 {
        match self {
            ColumnLayout::SideBySide => COLUMN_WIDTH * 2.0 + COLUMNS_GAP,
            ColumnLayout::Stacked => COLUMN_WIDTH,
        }
    }

    /// Room for the longest hints.
    fn hint_lines(self) -> f32 {
        match self {
            ColumnLayout::SideBySide => 2.0,
            ColumnLayout::Stacked => 5.0,
        }
    }
}

/// On each child of a panel's list with a row in it: that row, maybe under its heading, which
/// scrolls into view with it.
#[derive(Component)]
struct ListEntry(RowKey);

/// On a row's node: the row, so the mouse can point at it (`crate::input`).
#[derive(Component, Debug, Clone, Copy)]
pub struct OverlayRowNode(pub RowKey);

/// On a panel's frame: the mouse over it neither aims nor fires.
#[derive(Component)]
struct OverlayFrame;

/// Where the mouse cursor is, for a view's overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorOver {
    /// On the view, off the overlay (or no overlay is shown).
    View,
    /// On the overlay, and on this row, if any.
    Overlay(Option<RowKey>),
}

/// The overlays' frames and rows on screen, to find what the cursor is on.
#[derive(SystemParam)]
pub struct OverlayNodes<'w, 's> {
    frames: Query<
        'w,
        's,
        (
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static ViewUi,
        ),
        With<OverlayFrame>,
    >,
    rows: Query<
        'w,
        's,
        (
            &'static OverlayRowNode,
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static CalculatedClip,
            &'static ViewUi,
        ),
    >,
}

impl OverlayNodes<'_, '_> {
    /// Where the open overlay of the view of `camera` lies (physical px in the window), as last
    /// laid out.
    pub fn frame_rect(&self, camera: Entity) -> Option<Rect> {
        self.frames
            .iter()
            .find(|(.., target)| target.0 == camera)
            .map(|(node, transform, _)| Rect::from_center_size(transform.translation, node.size()))
            // A closed one has no size.
            .filter(|rect| !rect.is_empty())
    }

    /// What the cursor at `point` (logical px in the window) is on in the view of `camera`.
    pub fn cursor_over(&self, camera: Entity, point: Vec2) -> CursorOver {
        let on = |node: &ComputedNode, transform: &UiGlobalTransform| {
            node.contains_point(*transform, point / node.inverse_scale_factor())
        };
        let in_view = |target: &ViewUi| target.0 == camera;
        if !self
            .frames
            .iter()
            .any(|(node, transform, target)| in_view(target) && on(node, transform))
        {
            return CursorOver::View;
        }
        // Rows scrolled out of view lie behind the rest of the panel.
        let shows = |node: &ComputedNode, clip: &CalculatedClip| {
            clip.contains_point(point / node.inverse_scale_factor())
        };
        CursorOver::Overlay(
            self.rows
                .iter()
                .find(|(_, node, transform, clip, target)| {
                    in_view(target) && on(node, transform) && shows(node, clip)
                })
                .map(|(row, ..)| row.0),
        )
    }
}

/// Which edge of its view a panel sits at.
fn outer_side(view: &PlayerView, views: usize) -> JustifyContent {
    if view.index == 0 && views > 1 {
        JustifyContent::FlexStart
    } else {
        JustifyContent::FlexEnd
    }
}

fn spawn_panels(mut commands: Commands, font: Res<UiFont>, views: Query<(Entity, &PlayerView)>) {
    let count = views.iter().len();
    for (camera, view) in &views {
        let (frame, parts) = spawn_frame(&mut commands, &font);
        // Full height, so the panel can centre itself vertically at its edge.
        let mut panel = commands.spawn((
            Name::new("Inventory overlay"),
            DespawnOnExit(GameState::Match),
            ViewUi::root(camera),
            Node {
                position_type: PositionType::Absolute,
                left: px(SIDE_INSET),
                right: px(SIDE_INSET),
                top: px(0),
                bottom: px(0),
                justify_content: outer_side(view, count),
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            OverlayPanel {
                parts,
                shown: None,
                followed: None,
                scroll_to: None,
            },
        ));
        panel.add_child(frame);
    }
}

/// Everything a panel shows, to rebuild it only when it changes.
#[derive(Debug, Clone, PartialEq)]
struct PanelLook {
    layout: ColumnLayout,
    /// Whether its player has the mouse, which scrolls the lists.
    takes_mouse: bool,
    weight: String,
    /// The hold gauge's runs: colour, colour of the edges and fraction of the capacity.
    runs: Vec<(Color, Color, f32)>,
    hold: Vec<Line>,
    nearby: Vec<Line>,
    hints: PromptText,
}

#[derive(Debug, Clone, PartialEq)]
enum Line {
    Heading(String),
    Note(&'static str),
    Row(RowLook),
}

#[derive(Debug, Clone, PartialEq)]
struct RowLook {
    key: RowKey,
    icon: Icon,
    accent: Color,
    /// `None` for a sealed hatch: nothing gives away what it holds.
    rarity: Option<Rarity>,
    name: Cow<'static, str>,
    tail: RowTail,
    focused: bool,
    mark: RowMark,
}

/// What a row ends in.
#[derive(Debug, Clone, PartialEq)]
enum RowTail {
    Amount { count: String, weight: String },
    Search(Search),
}

/// The bar on the row of the hatch being searched, filled by [`fill_search_bars`]: the
/// panel isn't rebuilt for it.
#[derive(Component)]
struct SearchFill;

/// Over the row of a hatch: a light in the class's colour that runs across it when the hatch
/// reveals something rare ([`glint_rows`]).
#[derive(Component)]
struct RowGlint(NearbyRow);

/// Width (logical px) of the light on a row, and how strongly it covers the row at most.
const ROW_GLINT_WIDTH: f32 = 46.0;
const ROW_GLINT_OPACITY: f32 = 0.7;

/// How a row stands out besides the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowMark {
    Plain,
    /// Throwing it out makes room for the wanted thing.
    MakesRoom,
    /// The nearby thing the player makes room for.
    Wanted,
    /// The hold has no room for it.
    NoRoom,
    /// Its turn to be searched hasn't come.
    Unsearched,
}

fn row_look(row: &Row, listing: &Listing, open: &OpenOverlay, livery: Color) -> RowLook {
    let (icon, accent, rarity, name, count) = match row.contents {
        Contents::Things { thing, count } => (
            Icon::Thing(thing),
            accent_color(thing, livery),
            Some(thing.rarity()),
            ui::thing_name(thing),
            count.to_string(),
        ),
        Contents::Unsearched(search) => (
            Icon::NoItem,
            colors::HUD_TEXT,
            None,
            match search {
                Search::Waiting => "???",
                Search::Running => "SEARCHING",
            }
            .into(),
            String::new(),
        ),
        // Tinted in its most valuable kind's colour, and of its class.
        Contents::Canister {
            substances,
            capacity,
        } => (
            Icon::Thing(Thing::Substance(substances.best_kind().unwrap_or_default())),
            substances
                .best_kind()
                .map_or(colors::HUD_TEXT, substance_color),
            substances
                .best_kind()
                .map(|kind| Thing::Substance(kind).rarity()),
            "CANISTER".into(),
            format!("{:02}/{:02}", substances.units(), capacity),
        ),
    };
    let mark = match row.key {
        _ if row.contents == Contents::Unsearched(Search::Waiting) => RowMark::Unsearched,
        RowKey::Hold(_) => match open.wanted(listing) {
            Some(wanted) if listing.room_making_throw(row, &wanted).is_some() => RowMark::MakesRoom,
            Some(_) | None => RowMark::Plain,
        },
        RowKey::Nearby(nearby) if open.making_room_for == Some(nearby) => RowMark::Wanted,
        RowKey::Nearby(NearbyRow::Canister { .. }) => RowMark::Plain,
        RowKey::Nearby(_) if listing.fits(row) => RowMark::Plain,
        RowKey::Nearby(_) => RowMark::NoRoom,
    };
    RowLook {
        key: row.key,
        icon,
        accent,
        rarity,
        name,
        tail: match row.contents {
            Contents::Unsearched(search) => RowTail::Search(search),
            Contents::Things { .. } | Contents::Canister { .. } => RowTail::Amount {
                count,
                weight: units::mass_number(kilograms(row.grams())),
            },
        },
        focused: open.focus == Some(row.key),
        mark,
    }
}

/// The buttons the hints show, for the player's device.
pub struct HintButtons {
    pub confirm: ButtonCap,
    pub throw: ButtonCap,
    /// Stops making room, or closes.
    pub back: ButtonCap,
    /// Lets go of what the locked beam holds, and closes; `None` if the overlay takes the beam's
    /// button.
    pub let_go: Option<LetGo>,
}

/// Where the button that lets go works.
pub enum LetGo {
    Anywhere(ButtonCap),
    /// Only off the panel, on which it is the panel's.
    OutsidePanel(ButtonCap),
}

impl HintButtons {
    pub fn new(device: InputDevice, caps: &ButtonCaps) -> Self {
        let bindings = caps.bindings.of_device(device);
        let beam = caps.action(device, ShipAction::Beam);
        let let_go = match bindings.input(ShipAction::Beam) {
            _ if bindings.overlay_takes(ShipAction::Beam) => None,
            // On the panel they are the panel's.
            Some(BoundInput::Mouse(MouseButton::Left | MouseButton::Right)) => {
                Some(LetGo::OutsidePanel(beam))
            }
            Some(BoundInput::Mouse(_) | BoundInput::Key(_) | BoundInput::Pad(_)) | None => {
                Some(LetGo::Anywhere(beam))
            }
        };
        match device {
            InputDevice::KeyboardMouse => Self {
                confirm: caps.action(device, ShipAction::Interact),
                throw: ButtonCap::Mouse(MouseCap::Button(MouseButton::Right)),
                back: caps.action(device, ShipAction::Back),

                let_go,
            },
            InputDevice::Gamepad(gamepad) => Self {
                confirm: caps.pad(gamepad, PadButton::Confirm),
                throw: caps.action(device, ShipAction::InventoryThrow),
                back: caps.pad(gamepad, PadButton::Cancel),
                let_go,
            },
        }
    }
}

/// The button hints for the focused row, and for getting out.
fn hints(
    listing: &Listing,
    open: &OpenOverlay,
    beam_lock: BeamLock,
    buttons: &HintButtons,
) -> PromptText {
    let (confirm, throw) = (buttons.confirm, buttons.throw);
    let mut hints = Vec::new();
    if let Some(row) = open.focus.and_then(|key| listing.row(key)) {
        if let Some(action) = open.confirm_action(listing, row) {
            let what = match action {
                ConfirmAction::Take => "TAKE",
                ConfirmAction::MakeRoom => "MAKE ROOM",
                ConfirmAction::Swap => "SWAP",
                ConfirmAction::Use => "USE",
                ConfirmAction::Equip => "EQUIP",
                ConfirmAction::ToHold => "TAKE IN (HOLD)",
                ConfirmAction::IntoCanister => "FILL CANISTER (HOLD)",
            };
            hints.push(prompt![confirm, " ", what]);
        }
        match (row.key, row.contents) {
            (
                RowKey::Hold(_),
                Contents::Things {
                    thing: Thing::Substance(_),
                    ..
                },
            ) => hints.push(prompt![
                throw,
                format!(" THROW OUT {} (HOLD: ALL)", listing.batch_units)
            ]),
            (RowKey::Hold(_), Contents::Things { .. }) => hints.push(prompt![throw, " THROW OUT"]),
            (_, Contents::Unsearched(_)) => {}
            (RowKey::Hold(_), Contents::Canister { .. }) => hints.push(prompt![throw, " RELEASE"]),
            (RowKey::Nearby(_), _) => {}
        }
    }
    hints.push(match open.making_room_for {
        Some(_) => prompt![buttons.back, " BACK"],
        None => prompt![buttons.back, " CLOSE"],
    });
    if beam_lock.is_locked()
        && let Some(let_go) = &buttons.let_go
    {
        hints.push(match *let_go {
            LetGo::Anywhere(button) => prompt![button, " LET GO"],
            LetGo::OutsidePanel(button) => prompt![button, " LET GO (OFF THE PANEL)"],
        });
    }
    PromptText::joined(hints, "   ")
}

#[allow(clippy::too_many_arguments)]
fn panel_look(
    layout: ColumnLayout,
    takes_mouse: bool,
    listing: &Listing,
    open: &OpenOverlay,
    hold: &Hold,
    hold_config: &HoldConfig,
    beam_lock: BeamLock,
    buttons: &HintButtons,
    livery: Color,
) -> PanelLook {
    let capacity = listing.capacity_grams.max(1) as f32;
    let mut runs: Vec<(Color, Color, f32)> = SubstanceKind::BY_WORTH
        .into_iter()
        .map(|kind| {
            let grams = hold.substances().units_of(kind) * hold_config.substance_grams;
            let look = hud::substance_run(kind);
            (look.fill, look.edge, grams as f32 / capacity)
        })
        .collect();
    runs.push((
        colors::HUD_TEXT,
        Color::NONE,
        (hold.load_grams(hold_config) - hold.substance_grams(hold_config)) as f32 / capacity,
    ));

    let mut hold_lines = Vec::new();
    let mut group = None;
    for row in &listing.hold {
        let heading = match row.contents {
            Contents::Things {
                thing: Thing::Substance(_),
                ..
            } => "SUBSTANCES",
            Contents::Things {
                thing: Thing::Item(_),
                ..
            } => "ITEMS",
            Contents::Things {
                thing: Thing::Weapon(_),
                ..
            } => "SPARE WEAPONS",
            Contents::Things {
                thing: Thing::Module(_) | Thing::DamagedPart(_),
                ..
            } => "MODULES",
            Contents::Things {
                thing: Thing::Valuable(_),
                ..
            } => "VALUABLES",
            Contents::Things {
                thing: Thing::Material(_),
                ..
            } => "MATERIALS",
            // Never in a hold.
            Contents::Unsearched(_) => continue,
            // Not in the hold, so not in its weight.
            Contents::Canister { .. } => "ON THE HULL",
        };
        if group != Some(heading) {
            group = Some(heading);
            hold_lines.push(Line::Heading(heading.to_string()));
        }
        hold_lines.push(Line::Row(row_look(row, listing, open, livery)));
    }
    if listing.hold.is_empty() {
        hold_lines.push(Line::Note("EMPTY"));
    }

    let mut nearby_lines = Vec::new();
    let mut group = None;
    for row in &listing.nearby {
        let heading = match row.key {
            RowKey::Nearby(NearbyRow::Pickup(_)) | RowKey::Hold(_) => "ON THE BEAM".to_string(),
            RowKey::Nearby(NearbyRow::Hatch { .. }) => {
                listing.derelict.unwrap_or("DERELICT").to_string()
            }
            RowKey::Nearby(NearbyRow::Canister { .. }) => store_heading(listing),
        };
        if group.as_ref() != Some(&heading) {
            nearby_lines.push(Line::Heading(heading.clone()));
            group = Some(heading);
        }
        nearby_lines.push(Line::Row(row_look(row, listing, open, livery)));
    }
    // A towed empty canister still shows, to fill.
    if listing.store.is_some()
        && !listing
            .nearby
            .iter()
            .any(|row| matches!(row.key, RowKey::Nearby(NearbyRow::Canister { .. })))
    {
        nearby_lines.push(Line::Heading(store_heading(listing)));
        nearby_lines.push(Line::Note("EMPTY"));
    }
    if nearby_lines.is_empty() {
        nearby_lines.push(Line::Note("NOTHING ON THE BEAM"));
    }

    PanelLook {
        layout,
        takes_mouse,
        weight: format!(
            "{} / {}",
            units::mass_number(kilograms(
                listing.capacity_grams.saturating_sub(listing.free_grams)
            )),
            units::mass(kilograms(listing.capacity_grams))
        ),
        runs,
        hold: hold_lines,
        nearby: nearby_lines,
        hints: hints(listing, open, beam_lock, buttons),
    }
}

fn store_heading(listing: &Listing) -> String {
    match listing.store {
        Some(BeamedStore {
            kind, substances, ..
        }) => match kind {
            BeamedStoreKind::Canister { capacity } => {
                format!("CANISTER {:02}/{capacity:02}", substances.units())
            }
            BeamedStoreKind::Synthesizer { .. } => "SYNTHESIZER".to_string(),
        },
        None => "CANISTER".to_string(),
    }
}

/// Shows each view's overlay while its player has it open, rebuilt when what it shows
/// changes.
#[allow(clippy::too_many_arguments)]
fn update_panels(
    mut commands: Commands,
    font: Res<UiFont>,
    hold_config: Res<HoldConfig>,
    caps: ButtonCaps,
    world: InventoryWorld,
    views: Query<(&PlayerView, &ViewArea)>,
    controllers: Query<(&InputDevice, &ControlledShip, &InventoryOverlay, &BeamLock)>,
    ships: Query<
        (&TractorBeam, &Hold, &CanisterMounts, &Salvage, &ShipColor),
        Without<ShipInactive>,
    >,
    mut panels: Query<(&mut OverlayPanel, &mut Node, &ViewUi)>,
) {
    for (mut panel, mut node, camera) in &mut panels {
        let mut focus = None;
        let shown = views.get(camera.0).ok().and_then(|(view, area)| {
            let (device, _, overlay, beam_lock) = controllers
                .iter()
                .find(|(_, controlled, ..)| controlled.0 == view.ship)?;
            let InventoryOverlay::Open(open) = overlay else {
                return None;
            };
            let (beam, hold, mounts, salvage, &color) = ships.get(view.ship).ok()?;
            let listing = world.listing(beam, hold, mounts, *salvage);
            focus = open.focus.map(|row| FocusedRow {
                row,
                index: open.index,
                // The cursor put it there, so it shows, and scrolling would move it away.
                under_cursor: open.pointed == Some(row),
            });
            let buttons = HintButtons::new(*device, &caps);
            Some(panel_look(
                ColumnLayout::in_view(area.0.width()),
                *device == InputDevice::KeyboardMouse,
                &listing,
                open,
                hold,
                &hold_config,
                *beam_lock,
                &buttons,
                livery::paint(color),
            ))
        });
        let display = if shown.is_some() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        if shown != panel.shown {
            if let Some(look) = &shown {
                show_look(
                    &mut commands,
                    &font,
                    &panel.parts,
                    panel.shown.as_ref(),
                    look,
                );
            }
            panel.shown = shown;
        }
        let place = focus.as_ref().map(|focus| (focus.row, focus.index));
        if place != panel.followed {
            panel.followed = place;
            panel.scroll_to = focus
                .filter(|focus| !focus.under_cursor)
                .map(|focus| focus.row);
        }
    }
}

struct FocusedRow {
    row: RowKey,
    /// Its place in its column.
    index: usize,
    under_cursor: bool,
}

/// Keeps the focused row in view as the focus moves, or the row moves in its list; the wheel may
/// scroll it out again.
fn scroll_to_focused_row(
    mut panels: Query<&mut OverlayPanel>,
    lists: Query<&Children>,
    entries: Query<&ListEntry>,
    mut commands: Commands,
) {
    for mut panel in &mut panels {
        if panel.scroll_to.is_none() {
            continue;
        }
        let row = panel.scroll_to.take();
        let lists = [panel.parts.hold, panel.parts.nearby].map(|list| lists.get(list));
        let entry = lists
            .into_iter()
            .flatten()
            .flatten()
            .copied()
            .find(|&entry| entries.get(entry).is_ok_and(|entry| Some(entry.0) == row));
        if let Some(entity) = entry {
            commands.trigger(ScrollIntoView { entity });
        }
    }
}

/// Fills the bar of the hatch each view's ship is searching.
fn fill_search_bars(
    tick: Res<SimTick>,
    config: Res<SalvageConfig>,
    views: Query<&PlayerView>,
    ships: Query<(&Salvage, &Fitting)>,
    derelicts: Query<&Derelict>,
    mut fills: Query<(&mut Node, &ViewUi), With<SearchFill>>,
) {
    for (mut node, camera) in &mut fills {
        let progress = views
            .get(camera.0)
            .ok()
            .and_then(|view| ships.get(view.ship).ok())
            .and_then(|(salvage, fitting)| {
                crate::salvage::search_progress(salvage, fitting, *tick, &config, &derelicts)
            })
            .unwrap_or(0.0);
        let width = percent(progress * 100.0);
        if node.width != width {
            node.width = width;
        }
    }
}

/// Runs the glint of a discovery over its row, along with the one on the hatch
/// (`crate::discovery`), in the view of the player who made it.
fn glint_rows(
    views: Query<&PlayerView>,
    glints: Query<&Glint>,
    mut rows: Query<(&RowGlint, &ViewUi, &mut Node, &mut BackgroundColor)>,
) {
    for (row, camera, mut node, mut background) in &mut rows {
        let ship = views.get(camera.0).ok().map(|view| view.ship);
        let glint = glints.iter().find(|glint| {
            let HatchDiscovered {
                ship: finder,
                derelict,
                spot,
                ..
            } = glint.discovered;
            let is_in_hatch = matches!(
                row.0,
                NearbyRow::Hatch { derelict: listed, spot: listed_spot, .. }
                    if (listed, listed_spot) == (derelict, spot)
            );
            Some(finder) == ship && is_in_hatch
        });
        let color = match glint {
            Some(glint) => {
                let left = px(glint.progress() * (LIST_WIDTH - ROW_GLINT_WIDTH));
                if node.left != left {
                    node.left = left;
                }
                colors::rarity(glint.discovered.class)
                    .with_alpha(ROW_GLINT_OPACITY * glint.strength())
            }
            None => Color::NONE,
        };
        background.set_if_neq(BackgroundColor(color));
    }
}

/// The framed panel, with nothing in it yet: both columns, the hints under them.
fn spawn_frame(commands: &mut Commands, font: &UiFont) -> (Entity, PanelParts) {
    let text = |content: &'static str, color: Color| {
        (
            font.text(content, ui::TEXT_SIZE, color),
            TextLayout::no_wrap(),
        )
    };
    let column = || Node {
        width: px(COLUMN_WIDTH),
        flex_direction: FlexDirection::Column,
        ..default()
    };
    let title = || Node {
        justify_content: JustifyContent::SpaceBetween,
        margin: UiRect::new(px(0), px(SCROLLBAR_SPACE), px(0), px(2)),
        ..default()
    };

    let weight = commands.spawn(text("", colors::HUD_TEXT)).id();
    let gauge = commands
        .spawn((
            Node {
                width: px(LIST_WIDTH),
                height: px(GAUGE_HEIGHT),
                margin: UiRect::bottom(px(GAUGE_GAP)),
                ..default()
            },
            BackgroundColor(colors::HUD_TRACK),
        ))
        .id();
    let hold_title = commands
        .spawn((title(), children![text("HOLD", colors::TEXT)]))
        .add_child(weight)
        .id();
    let nearby_title = commands
        .spawn((title(), children![text("NEARBY", colors::TEXT)]))
        .id();
    // So that both lists start at the same height.
    let gauge_space = commands
        .spawn(Node {
            height: px(GAUGE_HEIGHT + GAUGE_GAP),
            ..default()
        })
        .id();
    let hold_column = commands
        .spawn(column())
        .add_children(&[hold_title, gauge])
        .id();
    let nearby_column = commands
        .spawn(column())
        .add_children(&[nearby_title, gauge_space])
        .id();
    let mut spawn_list = |parent: Entity| {
        let area = commands.spawn((column(), ChildOf(parent))).id();
        let mut list = Entity::PLACEHOLDER;
        commands
            .entity(area)
            .with_children(|area| list = spawn_scroll_list(area, ()));
        (area, list)
    };
    let (hold_area, hold) = spawn_list(hold_column);
    let (nearby_area, nearby) = spawn_list(nearby_column);
    let columns = commands
        .spawn(Node {
            column_gap: px(COLUMNS_GAP),
            row_gap: px(8),
            ..default()
        })
        .add_children(&[hold_column, nearby_column])
        .id();
    let rule = commands
        .spawn((
            Node {
                height: px(1),
                ..default()
            },
            BackgroundColor(colors::HUD_LINE),
        ))
        .id();
    let hints = commands
        .spawn((
            PromptText::default(),
            font.text("", ui::TEXT_SIZE, colors::HUD_TEXT),
            Node::default(),
        ))
        .id();
    let frame = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(6),
                padding: UiRect::all(px(PANEL_PADDING)),
                border: UiRect::all(px(1)),
                ..default()
            },
            BackgroundColor(colors::HUD_BACKGROUND),
            BorderColor::all(colors::HUD_LINE),
            OverlayFrame,
        ))
        .add_children(&[columns, rule, hints])
        .id();
    for mark in hud::registration_marks() {
        let mark = commands
            .spawn((mark, BorderColor::all(colors::CORNER_MARK)))
            .id();
        commands.entity(frame).add_child(mark);
    }
    let mouse_guard = commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            ..default()
        })
        .id();
    commands.entity(frame).add_child(mouse_guard);
    let parts = PanelParts {
        columns,
        list_areas: [hold_area, nearby_area],
        weight,
        gauge,
        hold,
        nearby,
        hints,
        mouse_guard,
    };
    (frame, parts)
}

/// Brings the panel from `shown` (`None` when it opens) to `look`.
fn show_look(
    commands: &mut Commands,
    font: &UiFont,
    parts: &PanelParts,
    shown: Option<&PanelLook>,
    look: &PanelLook,
) {
    if shown.is_none() {
        for list in [parts.hold, parts.nearby] {
            commands.entity(list).insert(ScrollPosition::default());
        }
    }
    if shown.is_none_or(|shown| shown.layout != look.layout) {
        let layout = look.layout;
        let mut change = |part: Entity, change: fn(&mut Node, ColumnLayout)| {
            commands
                .entity(part)
                .entry::<Node>()
                .and_modify(move |mut node| change(&mut node, layout));
        };
        change(parts.columns, |node, layout| {
            node.flex_direction = layout.direction();
        });
        for area in parts.list_areas {
            change(area, |node, layout| {
                node.height = px(layout.list_height());
            });
        }
        change(parts.hints, |node, layout| {
            node.width = px(layout.width());
            // Bevy's default line height is 1.2 times the font size.
            node.height = px(layout.hint_lines() * ui::TEXT_SIZE * 1.2);
        });
    }
    if shown.is_none_or(|shown| shown.takes_mouse != look.takes_mouse) {
        commands
            .entity(parts.mouse_guard)
            .insert(match look.takes_mouse {
                true => Pickable::IGNORE,
                false => Pickable::default(),
            });
    }
    if shown.is_none_or(|shown| shown.weight != look.weight) {
        commands
            .entity(parts.weight)
            .insert(Text::new(look.weight.clone()));
    }
    if shown.is_none_or(|shown| shown.hints != look.hints) {
        commands.entity(parts.hints).insert(look.hints.clone());
    }
    if shown.is_none_or(|shown| shown.runs != look.runs) {
        let mut gauge = commands.entity(parts.gauge);
        gauge.despawn_related::<Children>();
        gauge.with_children(|gauge| {
            for &(color, edge, fraction) in &look.runs {
                gauge.spawn((
                    Node {
                        height: percent(100),
                        width: percent(fraction.clamp(0.0, 1.0) * 100.0),
                        border: hud::RUN_EDGE,
                        ..default()
                    },
                    BackgroundColor(color),
                    BorderColor::all(edge),
                ));
            }
        });
    }
    if shown.is_none_or(|shown| shown.hold != look.hold) {
        fill_list(commands, font, parts.hold, &look.hold);
    }
    if shown.is_none_or(|shown| shown.nearby != look.nearby) {
        fill_list(commands, font, parts.nearby, &look.nearby);
    }
}

fn fill_list(commands: &mut Commands, font: &UiFont, list: Entity, lines: &[Line]) {
    commands.entity(list).despawn_related::<Children>();
    let mut heading = None;
    for line in lines {
        let entity = match line {
            Line::Heading(text) => {
                let text = (
                    font.text(text.clone(), ui::TEXT_SIZE, colors::HUD_LINE),
                    TextLayout::no_wrap(),
                );
                let node = Node {
                    height: px(ROW_HEIGHT),
                    align_items: AlignItems::FlexEnd,
                    ..default()
                };
                heading = Some(commands.spawn((node, children![text])).id());
                continue;
            }
            Line::Note(note) => commands
                .spawn((
                    font.text(*note, ui::TEXT_SIZE, colors::HUD_NOTE),
                    Node {
                        margin: UiRect::top(px(4)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                ))
                .id(),
            Line::Row(row) => spawn_row(commands, font, row),
        };
        let entry = match heading.take() {
            Some(heading) => commands
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_shrink: 0.0,
                    ..default()
                })
                .add_children(&[heading, entity])
                .id(),
            None => entity,
        };
        if let Line::Row(row) = line {
            commands.entity(entry).insert(ListEntry(row.key));
        }
        commands.entity(list).add_child(entry);
    }
}

fn spawn_row(commands: &mut Commands, font: &UiFont, row: &RowLook) -> Entity {
    let dim = match row.mark {
        RowMark::NoRoom | RowMark::Unsearched => NO_ROOM_DIM,
        RowMark::Plain | RowMark::MakesRoom | RowMark::Wanted => 1.0,
    };
    let class = row.rarity.unwrap_or(Rarity::Common);
    let (ink, background) = match (row.focused, row.mark) {
        (true, _) => (colors::TEXT_ON_HIGHLIGHT, colors::HUD_HIGHLIGHT),
        (false, RowMark::MakesRoom | RowMark::Wanted) => (colors::EMPHASIS, Color::NONE),
        (false, RowMark::Plain | RowMark::NoRoom | RowMark::Unsearched) => {
            (colors::thing_name(class).with_alpha(dim), Color::NONE)
        }
    };
    // The focused row's fill would wash the colours out: there a common thing's icon is in the
    // text's ink, and any other on a dark tile.
    let (accent, tile) = match (row.focused, class) {
        (true, Rarity::Common) => (colors::TEXT_ON_HIGHLIGHT, Color::NONE),
        (true, Rarity::Rare | Rarity::Exotic | Rarity::Legendary) => {
            (row.accent, colors::TEXT_ON_HIGHLIGHT)
        }
        (false, _) => (row.accent.with_alpha(dim), Color::NONE),
    };
    let mut frame = ui::thing_frame(class);
    frame
        .color
        .set_alpha(frame.color.alpha() * if row.focused { 1.0 } else { dim });
    let quiet = if row.focused {
        colors::SECONDARY_TEXT_ON_HIGHLIGHT
    } else {
        colors::HUD_TEXT.with_alpha(colors::HUD_TEXT.alpha() * dim)
    };
    // Marked rows carry a bar on their left edge.
    let marker = match row.mark {
        RowMark::MakesRoom | RowMark::Wanted => colors::EMPHASIS,
        RowMark::Plain | RowMark::NoRoom | RowMark::Unsearched => Color::NONE,
    };
    let cell = |width: f32| Node {
        min_width: px(width),
        justify_content: JustifyContent::FlexEnd,
        flex_shrink: 0.0,
        ..default()
    };
    let icon = commands
        .spawn((
            IconNode::bundle(row.icon),
            ImageNode::default().with_color(accent),
            BackgroundColor(tile),
            frame,
        ))
        .id();
    let name = commands
        .spawn((
            font.text(row.name.clone(), ui::TEXT_SIZE, ink),
            TextLayout::no_wrap(),
            Node {
                flex_grow: 1.0,
                min_width: px(0),
                overflow: Overflow::clip_x(),
                ..default()
            },
        ))
        .id();
    let tail = match &row.tail {
        RowTail::Amount { count, weight } => [(22.0, count), (34.0, weight)]
            .map(|(width, content)| {
                commands
                    .spawn((
                        cell(width),
                        children![font.text(content.clone(), ui::TEXT_SIZE, quiet)],
                    ))
                    .id()
            })
            .to_vec(),
        RowTail::Search(Search::Waiting) => Vec::new(),
        RowTail::Search(Search::Running) => vec![
            commands
                .spawn((
                    Node {
                        width: px(SEARCH_BAR_WIDTH),
                        height: px(4),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(colors::HUD_TRACK),
                    children![(
                        SearchFill,
                        Node {
                            width: percent(0),
                            height: percent(100),
                            ..default()
                        },
                        BackgroundColor(ink),
                    )],
                ))
                .id(),
        ],
    };
    let glint = match row.key {
        RowKey::Nearby(hatch @ NearbyRow::Hatch { .. }) => Some(
            commands
                .spawn((
                    RowGlint(hatch),
                    Node {
                        position_type: PositionType::Absolute,
                        width: px(ROW_GLINT_WIDTH),
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    Pickable::IGNORE,
                ))
                .id(),
        ),
        RowKey::Nearby(NearbyRow::Pickup(_) | NearbyRow::Canister { .. }) | RowKey::Hold(_) => None,
    };
    commands
        .spawn((
            OverlayRowNode(row.key),
            Node {
                height: px(ROW_HEIGHT),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                column_gap: px(hud::ICON_GAP),
                padding: UiRect::new(px(4), px(3), px(0), px(0)),
                border: UiRect::left(px(2)),
                ..default()
            },
            BackgroundColor(background),
            BorderColor::all(marker),
        ))
        .add_children(glint.as_slice())
        .add_children(&[icon, name])
        .add_children(&tail)
        .id()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::button_labels::FaceCap;

    const BATCH: u32 = 10;
    const CAPACITY: u32 = 80;

    fn hold_with(capacity: u32, substances: Substances, things: &[Thing]) -> Hold {
        let mut hold = Hold::with_capacity(capacity);
        hold.set_substances(substances);
        let mut gear = Gear::default();
        for &thing in things {
            gear.push(thing);
        }
        hold.put_gear(&gear);
        hold
    }

    fn listing(hold: &Hold, pickup: Option<(Entity, Thing)>) -> Listing {
        let pickup = pickup.map(|(entity, thing)| (entity, Pickup::from(thing)));
        Listing::new(
            hold,
            &HoldConfig::default(),
            BATCH,
            CAPACITY,
            &CanisterMounts::default(),
            Beamed {
                pickup: pickup.as_ref().map(|(entity, pickup)| (*entity, pickup)),
                derelict: None,
                salvage: Salvage::Idle,
                store: None,
            },
        )
    }

    fn entity(index: u32) -> Entity {
        Entity::from_raw_u32(index).unwrap()
    }

    fn controls() -> OverlayControls {
        OverlayControls::default()
    }

    /// The HOLD column lists substances by kind, the most valuable first, then items,
    /// weapons and modules, one row per kind with its count.
    #[test]
    fn the_hold_is_listed_by_kind() {
        let rocket = Thing::Item(ItemKind::Rocket);
        let laser = Thing::Weapon(WeaponKind::MiningLaser);
        let mut substances = Substances::of(SubstanceKind::Brack, 5);
        substances.add(Substances::of(SubstanceKind::Morvane, 2));
        let hold = hold_with(480_000, substances, &[laser, rocket, rocket]);
        let listing = listing(&hold, None);
        let contents: Vec<Contents> = listing.hold.iter().map(|row| row.contents).collect();
        assert_eq!(
            contents,
            [
                Contents::Things {
                    thing: Thing::Substance(SubstanceKind::Morvane),
                    count: 2
                },
                Contents::Things {
                    thing: Thing::Substance(SubstanceKind::Brack),
                    count: 5
                },
                Contents::Things {
                    thing: rocket,
                    count: 2
                },
                Contents::Things {
                    thing: laser,
                    count: 1
                },
            ]
        );
    }

    /// A thing that doesn't fit marks the rows whose throwing out makes room for it, and a
    /// press on one throws it out and takes the thing.
    #[test]
    fn swapping_throws_out_and_takes_in_one_press() {
        let config = HoldConfig::default();
        let laser = Thing::Weapon(WeaponKind::MiningLaser);
        let flare = Thing::Item(ItemKind::Flare);
        let rig = Thing::Item(ItemKind::MiningRig);
        // Room for nothing more than a flare: a weapon needs a batch of substances or the rig
        // out, a flare isn't enough.
        let load = config.grams(rig) + config.grams(flare) + 20 * config.substance_grams;
        let hold = hold_with(
            load + config.grams(flare),
            Substances::of(SubstanceKind::Brack, 20),
            &[rig, flare],
        );
        let pickup = entity(7);
        let listing = listing(&hold, Some((pickup, laser)));
        let wanted = listing
            .wanted(RowKey::Nearby(NearbyRow::Pickup(pickup)))
            .expect("no room for the laser");
        let throw_rig = InventoryAction::Drop {
            thing: rig,
            count: 1,
        };
        let throws: Vec<Option<InventoryAction>> = listing
            .hold
            .iter()
            .map(|row| listing.room_making_throw(row, &wanted))
            .collect();
        assert_eq!(
            throws,
            [
                Some(InventoryAction::Drop {
                    thing: Thing::Substance(SubstanceKind::Brack),
                    count: BATCH
                }),
                None,
                Some(throw_rig),
            ]
        );

        let mut overlay = InventoryOverlay::open(&listing);
        let now = 0.0;
        // Opens on the pickup; South jumps to the first row that makes room.
        overlay.step(&controls(), now, &listing);
        let confirm = OverlayControls {
            confirm: true,
            ..controls()
        };
        assert_eq!(overlay.step(&confirm, now, &listing), OverlayCommand::None);
        let InventoryOverlay::Open(open) = overlay else {
            panic!("open");
        };
        assert_eq!(open.making_room_for, Some(NearbyRow::Pickup(pickup)));
        let letter = |letter| ButtonCap::Face(FaceCap::Letter(letter));
        let buttons = HintButtons {
            confirm: letter('A'),
            throw: letter('X'),
            back: letter('B'),
            let_go: Some(LetGo::Anywhere(ButtonCap::Trigger("LT"))),
        };
        let hints = hints(&listing, &open, BeamLock::Free, &buttons);
        assert_eq!(
            hints.to_string(),
            "[A] SWAP   [X] THROW OUT 10 (HOLD: ALL)   [B] BACK"
        );
        assert_eq!(
            open.focus,
            Some(RowKey::Hold(HoldRow::Thing(Thing::Substance(
                SubstanceKind::Brack
            ))))
        );
        overlay.step(&controls(), now, &listing);
        let down = OverlayControls {
            down: true,
            ..controls()
        };
        overlay.step(&down, now, &listing);
        assert_eq!(
            overlay.step(&confirm, now, &listing),
            OverlayCommand::None,
            "throwing out the flare doesn't make room"
        );
        overlay.step(&controls(), now, &listing);
        overlay.step(&down, now, &listing);
        assert_eq!(
            overlay.step(&confirm, now, &listing),
            OverlayCommand::PressInTurn(throw_rig, InventoryAction::Take(pickup))
        );
    }

    /// The throw button throws a batch of substances on a press, and all of the kind once held.
    #[test]
    fn substances_go_out_a_batch_a_press_and_all_while_held() {
        let hold = hold_with(480_000, Substances::of(SubstanceKind::Halcene, 40), &[]);
        let listing = listing(&hold, None);
        let mut overlay = InventoryOverlay::open(&listing);
        let throw = OverlayControls {
            throw: true,
            ..controls()
        };
        let drop = |count| {
            OverlayCommand::Press(InventoryAction::Drop {
                thing: Thing::Substance(SubstanceKind::Halcene),
                count,
            })
        };
        overlay.step(&controls(), 0.0, &listing);
        assert_eq!(overlay.step(&throw, 0.0, &listing), drop(BATCH));
        assert_eq!(overlay.step(&throw, 0.2, &listing), OverlayCommand::None);
        assert_eq!(overlay.step(&throw, THROW_ALL_SECS, &listing), drop(40));
        assert_eq!(overlay.step(&throw, 1.0, &listing), OverlayCommand::None);
    }

    /// A throw button held as the overlay opens (West calls the evac) throws nothing out, however
    /// long it is held, until it is released and pressed again.
    #[test]
    fn a_throw_button_held_on_opening_throws_nothing_until_pressed_again() {
        let hold = hold_with(480_000, Substances::of(SubstanceKind::Halcene, 40), &[]);
        let listing = listing(&hold, None);
        let mut overlay = InventoryOverlay::Closed;
        let throw = OverlayControls {
            throw: true,
            ..controls()
        };
        let toggle = OverlayControls {
            toggle: true,
            ..throw
        };
        overlay.step(&toggle, 5.0, &listing);
        assert!(overlay.is_open());
        for now_secs in [5.1, 5.1 + THROW_ALL_SECS, 10.0] {
            assert_eq!(
                overlay.step(&throw, now_secs, &listing),
                OverlayCommand::None
            );
        }
        overlay.step(&controls(), 10.1, &listing);
        assert_eq!(
            overlay.step(&throw, 10.2, &listing),
            OverlayCommand::Press(InventoryAction::Drop {
                thing: Thing::Substance(SubstanceKind::Halcene),
                count: BATCH,
            })
        );
    }

    /// South on a hold row uses an item and equips a weapon; the focus stays on its row
    /// when the rows above it go.
    #[test]
    fn south_uses_and_equips_and_the_focus_follows_its_row() {
        let rocket = Thing::Item(ItemKind::Rocket);
        let laser = Thing::Weapon(WeaponKind::MiningLaser);
        let hold = hold_with(
            480_000,
            Substances::of(SubstanceKind::Brack, 3),
            &[rocket, laser],
        );
        let full = listing(&hold, None);
        let mut overlay = InventoryOverlay::open(&full);
        let down = OverlayControls {
            down: true,
            ..controls()
        };
        let confirm = OverlayControls {
            confirm: true,
            ..controls()
        };
        overlay.step(&controls(), 0.0, &full);
        overlay.step(&down, 0.0, &full);
        assert_eq!(
            overlay.step(&confirm, 0.0, &full),
            OverlayCommand::UseItem(ItemKind::Rocket)
        );
        overlay.step(&controls(), 0.0, &full);
        overlay.step(&down, 0.0, &full);
        let no_substances = listing(
            &hold_with(480_000, Substances::NONE, &[rocket, laser]),
            None,
        );
        assert_eq!(
            overlay.step(&confirm, 0.0, &no_substances),
            OverlayCommand::Press(InventoryAction::Equip(WeaponKind::MiningLaser))
        );
    }

    /// A canister on a mount is a HOLD row: South on a hold substance row fills it (no
    /// canister in tow), confirm held on it empties it, the most valuable kind first, and the
    /// throw button releases it.
    #[test]
    fn mounted_canisters_fill_empty_and_go_out_from_the_hold_column() {
        let hold = hold_with(480_000, Substances::of(SubstanceKind::Brack, 10), &[]);
        let mut mounts = CanisterMounts::default();
        mounts.set_count(2);
        let mut substances = Substances::of(SubstanceKind::Brack, 4);
        substances.add(Substances::of(SubstanceKind::Halcene, 2));
        mounts.mount(
            1,
            MountedCanister {
                substances,
                health: Health::new(40.0),
            },
        );
        let listing = Listing::new(
            &hold,
            &HoldConfig::default(),
            BATCH,
            CAPACITY,
            &mounts,
            Beamed {
                pickup: None,
                derelict: None,
                salvage: Salvage::Idle,
                store: None,
            },
        );
        assert_eq!(
            listing.hold.last().map(|row| (row.key, row.contents)),
            Some((
                RowKey::Hold(HoldRow::Canister(1)),
                Contents::Canister {
                    substances,
                    capacity: CAPACITY
                }
            ))
        );
        assert_eq!(listing.mount_with_room, Some(1));

        let mut overlay = InventoryOverlay::open(&listing);
        let confirm = OverlayControls {
            confirm: true,
            ..controls()
        };
        let down = OverlayControls {
            down: true,
            ..controls()
        };
        overlay.step(&controls(), 0.0, &listing);
        assert_eq!(
            overlay.step(&confirm, 0.0, &listing),
            OverlayCommand::Hold(InventoryAction::FillCanister {
                canister: CarriedCanister::Mounted(1),
                kind: SubstanceKind::Brack,
            })
        );
        overlay.step(&controls(), 0.0, &listing);
        overlay.step(&down, 0.0, &listing);
        assert_eq!(
            overlay.step(&confirm, 0.0, &listing),
            OverlayCommand::Hold(InventoryAction::EmptyCanister {
                canister: CarriedCanister::Mounted(1),
                kind: SubstanceKind::Halcene,
            })
        );
        overlay.step(&controls(), 0.0, &listing);
        let throw = OverlayControls {
            throw: true,
            ..controls()
        };
        assert_eq!(
            overlay.step(&throw, 0.0, &listing),
            OverlayCommand::Press(InventoryAction::DropCanister { mount: 1 })
        );
    }

    /// What is in a derelict is listed as placeholders, which keep their rows (and the focus)
    /// when the search reveals them, and can't be taken before.
    #[test]
    fn a_derelicts_things_are_placeholders_until_searched() {
        let derelict = entity(5);
        let body = Derelict {
            kind: DerelictKind::Wreck,
            spots: vec![
                kyper_sim::salvage::SalvageSpot {
                    offset: Vec2::ZERO,
                    state: SpotState::Sealed,
                };
                3
            ],
        };
        let hold = hold_with(480_000, Substances::default(), &[]);
        let listing = |contents: &HatchContents, spot: usize| {
            Listing::new(
                &hold,
                &HoldConfig::default(),
                BATCH,
                CAPACITY,
                &CanisterMounts::default(),
                Beamed {
                    pickup: None,
                    derelict: Some((derelict, &body, contents)),
                    salvage: Salvage::Working {
                        body: derelict,
                        spot,
                        done_tick: 10,
                    },
                    store: None,
                },
            )
        };
        let rows = |listing: &Listing| -> Vec<Contents> {
            listing.nearby.iter().map(|row| row.contents).collect()
        };
        let sealed = listing(&HatchContents(vec![None; 3]), 0);
        assert_eq!(
            rows(&sealed),
            [Search::Running, Search::Waiting, Search::Waiting].map(Contents::Unsearched)
        );
        let mut overlay = InventoryOverlay::open(&sealed);
        let confirm = OverlayControls {
            confirm: true,
            ..controls()
        };
        overlay.step(&controls(), 0.0, &sealed);
        assert_eq!(
            overlay.step(&confirm, 0.0, &sealed),
            OverlayCommand::None,
            "nothing to take yet"
        );

        let kit = Thing::Item(ItemKind::RepairKit);
        let first_known = listing(
            &HatchContents(vec![
                Some(Loot::Item(ItemKind::RepairKit).into()),
                None,
                None,
            ]),
            1,
        );
        assert_eq!(
            rows(&first_known),
            [
                Contents::Things {
                    thing: kit,
                    count: 1
                },
                Contents::Unsearched(Search::Running),
                Contents::Unsearched(Search::Waiting),
            ]
        );
        overlay.step(&controls(), 0.0, &first_known);
        assert_eq!(
            overlay.step(&confirm, 0.0, &first_known),
            OverlayCommand::Press(InventoryAction::TakeFromHatch {
                derelict,
                spot: 0,
                part: HatchPart::Loot,
            })
        );
    }

    /// A searched hatch lists its materials after its loot, each taken on its own; once the loot
    /// is gone they stay.
    #[test]
    fn a_hatch_lists_its_materials_beside_its_loot() {
        let derelict = entity(5);
        let body = Derelict {
            kind: DerelictKind::Satellite,
            spots: vec![kyper_sim::salvage::SalvageSpot {
                offset: Vec2::ZERO,
                state: SpotState::Open,
            }],
        };
        let mut materials = Materials::of(MaterialKind::Scrap, 2);
        materials.add(Materials::of(MaterialKind::Electronics, 3));
        // Room for one electronics, but neither for the kit nor for scrap.
        let hold = hold_with(3_200, Substances::default(), &[]);
        for (loot, first_rows) in [(Loot::Item(ItemKind::RepairKit), 1), (Loot::Nothing, 0)] {
            let contents = HatchContents(vec![Some(Stowage { loot, materials })]);
            let listing = Listing::new(
                &hold,
                &HoldConfig::default(),
                BATCH,
                CAPACITY,
                &CanisterMounts::default(),
                Beamed {
                    pickup: None,
                    derelict: Some((derelict, &body, &contents)),
                    salvage: Salvage::Idle,
                    store: None,
                },
            );
            assert_eq!(listing.derelict, Some("SATELLITE"));
            assert_eq!(listing.nearby.len(), first_rows + 2);
            let [electronics, scrap] = listing.nearby[first_rows..] else {
                panic!("{:?}", listing.nearby);
            };
            for (row, kind, count) in [
                (electronics, MaterialKind::Electronics, 3),
                (scrap, MaterialKind::Scrap, 2),
            ] {
                let thing = Thing::Material(kind);
                assert_eq!(row.contents, Contents::Things { thing, count });
                let RowKey::Nearby(nearby) = row.key else {
                    panic!("{row:?}");
                };
                assert_eq!(
                    take_action(nearby),
                    Some(InventoryAction::TakeFromHatch {
                        derelict,
                        spot: 0,
                        part: HatchPart::Material(kind),
                    })
                );
            }
            assert_eq!(listing.wanted(electronics.key), None, "one fits");
            assert_eq!(listing.wanted(scrap.key), Some(scrap), "to make room for");
        }
    }

    /// A row scrolled out of its list lies behind the title or the hints, where a click isn't
    /// meant for it.
    #[test]
    fn the_cursor_finds_no_row_that_is_scrolled_out_of_view() {
        use bevy::ecs::system::RunSystemOnce;

        let mut world = World::new();
        let camera = world.spawn_empty().id();
        let node = |size: Vec2, center: Vec2| {
            let node = ComputedNode {
                size,
                ..ComputedNode::DEFAULT
            };
            let transform = UiGlobalTransform::from_translation(center);
            (node, transform, ViewUi(camera))
        };
        world.spawn((
            OverlayFrame,
            node(Vec2::new(200.0, 300.0), Vec2::new(100.0, 150.0)),
        ));
        // The list shows from 100 to 200 px.
        let clip = CalculatedClip::default().with_rect(
            Rect::from_center_size(Vec2::ZERO, Vec2::new(200.0, 100.0)),
            &UiGlobalTransform::from_xy(100.0, 150.0),
        );
        let key = |index| RowKey::Nearby(NearbyRow::Pickup(entity(index)));
        for (index, center) in [(1, 90.0), (2, 110.0)] {
            world.spawn((
                OverlayRowNode(key(index)),
                node(Vec2::new(200.0, 18.0), Vec2::new(100.0, center)),
                clip.clone(),
            ));
        }
        let mut cursor_over = |y: f32| {
            let system = move |nodes: OverlayNodes| nodes.cursor_over(camera, Vec2::new(50.0, y));
            world.run_system_once(system).unwrap()
        };
        assert_eq!(cursor_over(110.0), CursorOver::Overlay(Some(key(2))));
        assert_eq!(cursor_over(90.0), CursorOver::Overlay(None), "scrolled out");
        assert_eq!(cursor_over(400.0), CursorOver::View);
    }

    #[test]
    fn the_columns_stack_in_half_a_window() {
        assert_eq!(ColumnLayout::in_view(1280.0), ColumnLayout::SideBySide);
        assert_eq!(ColumnLayout::in_view(640.0), ColumnLayout::Stacked);
        for (view, layout) in [
            (1280.0, ColumnLayout::SideBySide),
            (640.0, ColumnLayout::Stacked),
        ] {
            let width = layout.width() + 2.0 * PANEL_PADDING + 2.0;
            assert!(width <= view * MAX_WIDTH_PERCENT / 100.0);
        }
    }
}
