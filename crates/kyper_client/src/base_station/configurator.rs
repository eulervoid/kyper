//! The ship tab of the base station (`docs/PLAN.md` §11.4): what is fitted, bow to stern, the
//! options for the slot picked, and what the ship comes out to, with a preview of it.
//!
//! A ship flies the free fitting or one of the player's own modules (`LoadoutFitting`). Each
//! player fits a [`FittingDraft`]: the free fitting, or a [`Spine`] that may not be a
//! valid [`Fitting`] while it is being changed (no engine yet, over the power budget), and
//! whose modules and weapon the stash may not hold yet (they can be bought). Only the free
//! ship comes with a weapon, its cannon. Whenever the draft can fly, it
//! goes into the profile's loadout (by request, once joined), so the profile keeps the
//! fitting picked last; Launch and Ready wait for every draft to fly.
//!
//! Each option for a slot carries the ship it leads to ([`SpineOption`]), so what is shown
//! before picking it is what picking it gives. An option the stash lacks is bought with it.

use bevy::{
    app::Propagate,
    camera::{ImageRenderTarget, RenderTarget, ScalingMode, visibility::RenderLayers},
    input_focus::{FocusCause, InputFocus, directional_navigation::DirectionalNavigationMap},
    math::CompassOctant,
    prelude::*,
    render::render_resource::TextureFormat,
    ui::InteractionDisabled,
    ui_widgets::Activate,
};
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Profile, Stash, gear_price, price};
use kyper_sim::fitting::{Bow, Core, Engine, FittingError, Jets, Segment, Spine};
use kyper_sim::prelude::*;
use kyper_sim::ship_stats::ModuleConfig;

use super::profiles::Profiles;
use super::{
    CELL_WIDTH, KeyHint, KeyHints, PRICE_WIDTH, PageSet, RowThing, ShownPlayer, cell, icon, list,
    price_cell, row_name, spawn_list_header,
};
use crate::GameState;
use crate::camera::PlayerView;
use crate::render::LOCAL_SHIP_COLOR;
use crate::ship_model::{ShipModelAssets, insert_ship_model};
use crate::ui::{self, GAP, TEXT_SIZE, UiFont, colors};

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<SpineDrafts>()
        .init_resource::<OpenSlot>()
        .init_resource::<PreviewMaterials>()
        .add_systems(
            Update,
            (
                (start_drafts, open_focused_slot, show_ship_lists)
                    .chain()
                    .in_set(PageSet::Fill),
                (
                    link_slot_and_options,
                    show_fitting,
                    show_fitting_buttons,
                    rebuild_previews,
                )
                    .in_set(PageSet::Show),
            ),
        );
}

/// What each player is fitting, by their place among the players. Starts from the loadout
/// once the player's profile is there.
#[derive(Resource, Default)]
pub(super) struct SpineDrafts(Vec<FittingDraft>);

impl SpineDrafts {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// The loadout in `profile` with the ship `player` drafted, if that can fly from the stash.
    pub(super) fn loadout(&self, player: usize, profile: &Profile) -> Option<Loadout> {
        self.0.get(player)?.loadout(profile).ok()
    }
}

/// Whether a player flies the free fitting or their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FittingChoice {
    Free,
    Own,
}

/// What a player is fitting: their choice, their own spine, kept while the free fitting is
/// picked, and the weapon.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FittingDraft {
    choice: FittingChoice,
    own: Spine,
    /// The weapon picked, which the stash may lack ([`Self::weapon`]).
    picked_weapon: WeaponKind,
}

/// Why a draft can't fly.
#[derive(Debug, Clone, PartialEq)]
enum DraftProblem {
    Invalid(FittingError),
    /// Modules and the weapon the stash lacks.
    Missing(Gear),
}

impl FittingDraft {
    fn of(loadout: &Loadout) -> Self {
        Self {
            choice: match loadout.fitting {
                LoadoutFitting::Free => FittingChoice::Free,
                LoadoutFitting::Owned(_) => FittingChoice::Own,
            },
            own: loadout.fitting.fitting().spine().clone(),
            picked_weapon: loadout.weapon,
        }
    }

    /// What the ship would be built from.
    fn spine(&self) -> Spine {
        match self.choice {
            FittingChoice::Free => Fitting::default().spine().clone(),
            FittingChoice::Own => self.own.clone(),
        }
    }

    /// The weapon it flies with: the one picked, but the free ship falls back on its cannon if
    /// the stash lacks that, so it always flies.
    fn weapon(&self, stash: &Stash) -> WeaponKind {
        match self.choice {
            FittingChoice::Free if stash.weapon_count(self.picked_weapon) == 0 => {
                Loadout::FREE_WEAPON
            }
            FittingChoice::Free | FittingChoice::Own => self.picked_weapon,
        }
    }

    /// Whether `kind` would be the cannon the free ship comes with.
    fn is_free_cannon(&self, kind: WeaponKind) -> bool {
        self.choice == FittingChoice::Free && kind == Loadout::FREE_WEAPON
    }

    /// What it takes out of the stash.
    fn gear(&self, stash: &Stash) -> Gear {
        let weapon = self.weapon(stash);
        match self.choice {
            FittingChoice::Free => Loadout {
                weapon,
                ..default()
            }
            .gear(),
            FittingChoice::Own => Gear {
                weapons: vec![weapon],
                modules: self.own.modules(),
                ..default()
            },
        }
    }

    /// The ship, whether or not the stash holds what it takes.
    fn fitting(&self) -> Result<LoadoutFitting, FittingError> {
        match self.choice {
            FittingChoice::Free => Ok(LoadoutFitting::Free),
            FittingChoice::Own => Fitting::new(self.own.clone()).map(LoadoutFitting::Owned),
        }
    }

    /// The loadout in `profile` with this ship.
    fn loadout(&self, profile: &Profile) -> Result<Loadout, DraftProblem> {
        let fitting = self.fitting().map_err(DraftProblem::Invalid)?;
        let missing = self.missing(&profile.stash);
        if !missing.is_empty() {
            return Err(DraftProblem::Missing(missing));
        }
        Ok(Loadout {
            fitting,
            weapon: self.weapon(&profile.stash),
            carried: profile.loadout.carried.clone(),
        })
    }

    /// Own modules and the weapon to buy before it flies: none while it is free.
    fn missing(&self, stash: &Stash) -> Gear {
        stash.missing(&self.gear(stash))
    }
}

/// A place on the ship to fit something to.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum FittedSlot {
    #[default]
    Weapon,
    Spine(SpineSlot),
}

/// The slot whose options show: the one focused last.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
struct OpenSlot(FittedSlot);

/// Between the bow and the core, or between the core and the stern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Fore,
    Aft,
}

/// A segment, by its section and its index there, front to back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SegmentSlot {
    section: Section,
    index: usize,
}

/// A place along the spine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpineSlot {
    Bow,
    /// The jets on the bow's flanks.
    BowJets,
    /// A frame segment or cargo pod; none takes it out.
    Segment(SegmentSlot),
    /// The engine connectors on a frame's flanks, fitted alike.
    FlankEngines(SegmentSlot),
    /// Where a new segment goes, next to the core, while the core allows another.
    NewSegment(Section),
    Core,
    Stern,
    SternEngine,
    /// The jets on the stern's flanks.
    SternJets,
}

/// What a segment slot takes; `None` is no segment.
const SEGMENT_CHOICES: [Option<SegmentKind>; 3] =
    [None, Some(SegmentKind::Frame), Some(SegmentKind::CargoPod)];

/// What an engine connector takes.
const ENGINE_CHOICES: [Option<Engine>; 5] = [
    None,
    Some(Engine::Small),
    Some(Engine::Large),
    Some(Engine::Double),
    Some(Engine::Vectored),
];

/// A [`Segment`] without what is fitted to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SegmentKind {
    Frame,
    CargoPod,
}

impl SegmentKind {
    fn of(segment: &Segment) -> Self {
        match segment {
            Segment::Frame { .. } => SegmentKind::Frame,
            Segment::CargoPod => SegmentKind::CargoPod,
        }
    }

    fn module(self) -> Module {
        match self {
            SegmentKind::Frame => Module::Frame,
            SegmentKind::CargoPod => Module::CargoPod,
        }
    }

    /// A new segment of this kind, with nothing fitted.
    fn segment(self) -> Segment {
        match self {
            SegmentKind::Frame => Segment::frame(None),
            SegmentKind::CargoPod => Segment::CargoPod,
        }
    }
}

impl Section {
    fn segments(self, spine: &Spine) -> &Vec<Segment> {
        match self {
            Section::Fore => &spine.fore,
            Section::Aft => &spine.aft,
        }
    }

    fn segments_mut(self, spine: &mut Spine) -> &mut Vec<Segment> {
        match self {
            Section::Fore => &mut spine.fore,
            Section::Aft => &mut spine.aft,
        }
    }

    /// Where a new segment goes: next to the core.
    fn new_index(self, spine: &Spine) -> usize {
        match self {
            Section::Fore => spine.fore.len(),
            Section::Aft => 0,
        }
    }
}

/// The slots of `spine`, bow to stern.
fn spine_slots(spine: &Spine) -> Vec<SpineSlot> {
    let room = spine.segment_count() < spine.core.max_segments();
    let segment_slots = |section: Section| {
        section
            .segments(spine)
            .iter()
            .enumerate()
            .flat_map(move |(index, segment)| {
                let slot = SegmentSlot { section, index };
                let flanks = match segment {
                    Segment::Frame { .. } => Some(SpineSlot::FlankEngines(slot)),
                    Segment::CargoPod => None,
                };
                [Some(SpineSlot::Segment(slot)), flanks]
            })
            .flatten()
    };
    let mut slots = vec![SpineSlot::Bow, SpineSlot::BowJets];
    slots.extend(segment_slots(Section::Fore));
    slots.extend(room.then_some(SpineSlot::NewSegment(Section::Fore)));
    slots.push(SpineSlot::Core);
    slots.extend(room.then_some(SpineSlot::NewSegment(Section::Aft)));
    slots.extend(segment_slots(Section::Aft));
    slots.extend([
        SpineSlot::Stern,
        SpineSlot::SternEngine,
        SpineSlot::SternJets,
    ]);
    slots
}

/// Something a slot can take, with the ship it leads to.
#[derive(Debug, Clone, PartialEq)]
struct SpineOption {
    /// What is fitted; `None` leaves the slot empty.
    module: Option<Module>,
    /// How many of it the slot takes.
    count: usize,
    spine: Spine,
    /// The slot to show after (a segment's place changes when one goes in or out).
    next_slot: SpineSlot,
}

impl SpineOption {
    fn new(module: Module, spine: Spine, slot: SpineSlot) -> Self {
        Self {
            module: Some(module),
            count: 1,
            spine,
            next_slot: slot,
        }
    }
}

/// What `slot` of `spine` can take.
fn spine_options(spine: &Spine, slot: SpineSlot) -> Vec<SpineOption> {
    let changed = |change: &dyn Fn(&mut Spine)| {
        let mut spine = spine.clone();
        change(&mut spine);
        spine
    };
    match slot {
        SpineSlot::Bow => Bow::ALL
            .into_iter()
            .map(|bow| SpineOption::new(Module::Bow(bow), changed(&|spine| spine.bow = bow), slot))
            .collect(),
        SpineSlot::BowJets => Jets::ALL
            .into_iter()
            .map(|jets| {
                let spine = changed(&|spine| spine.bow_jets = jets);
                SpineOption::new(Module::Jets(jets), spine, slot)
            })
            .collect(),
        SpineSlot::SternJets => Jets::ALL
            .into_iter()
            .map(|jets| {
                let spine = changed(&|spine| spine.stern.jets = jets);
                SpineOption::new(Module::Jets(jets), spine, slot)
            })
            .collect(),
        SpineSlot::Core => Core::ALL
            .into_iter()
            .map(|core| {
                let spine = changed(&|spine| spine.core = core);
                SpineOption::new(Module::Core(core), spine, slot)
            })
            .collect(),
        SpineSlot::Stern => vec![SpineOption::new(Module::Stern, spine.clone(), slot)],
        SpineSlot::SternEngine => ENGINE_CHOICES
            .into_iter()
            .map(|engine| SpineOption {
                module: engine.map(Module::Engine),
                count: 1,
                spine: changed(&|spine| spine.stern.engine = engine),
                next_slot: slot,
            })
            .collect(),
        SpineSlot::FlankEngines(SegmentSlot { section, index }) => ENGINE_CHOICES
            .into_iter()
            .map(|engine| SpineOption {
                module: engine.map(Module::Engine),
                count: 2,
                spine: changed(&|spine| {
                    if let Some(Segment::Frame { left, right }) =
                        section.segments_mut(spine).get_mut(index)
                    {
                        (*left, *right) = (engine, engine);
                    }
                }),
                next_slot: slot,
            })
            .collect(),
        SpineSlot::Segment(SegmentSlot { section, index }) => SEGMENT_CHOICES
            .into_iter()
            .map(|choice| {
                let spine = changed(&|spine| {
                    let segments = section.segments_mut(spine);
                    let Some(segment) = segments.get_mut(index) else {
                        return;
                    };
                    match choice {
                        // The same kind keeps what is fitted to it.
                        Some(kind) if kind == SegmentKind::of(segment) => {}
                        Some(kind) => *segment = kind.segment(),
                        None => _ = segments.remove(index),
                    }
                });
                let next_slot = match choice {
                    None if index >= section.segments(&spine).len() => {
                        SpineSlot::NewSegment(section)
                    }
                    None | Some(_) => slot,
                };
                SpineOption {
                    module: choice.map(SegmentKind::module),
                    count: 1,
                    spine,
                    next_slot,
                }
            })
            .collect(),
        SpineSlot::NewSegment(section) => SEGMENT_CHOICES
            .into_iter()
            .map(|choice| {
                let index = section.new_index(spine);
                SpineOption {
                    module: choice.map(SegmentKind::module),
                    count: 1,
                    spine: changed(&|spine| {
                        if let Some(kind) = choice {
                            section.segments_mut(spine).insert(index, kind.segment());
                        }
                    }),
                    next_slot: match choice {
                        Some(_) => SpineSlot::Segment(SegmentSlot { section, index }),
                        None => slot,
                    },
                }
            })
            .collect(),
    }
}

/// An option for the open slot.
#[derive(Component, Debug, Clone, PartialEq)]
enum LoadoutOption {
    Weapon(WeaponKind),
    Spine(SpineOption),
}

impl LoadoutOption {
    fn thing(&self) -> Option<Thing> {
        match self {
            LoadoutOption::Weapon(kind) => Some(Thing::Weapon(*kind)),
            LoadoutOption::Spine(option) => option.module.map(Thing::Module),
        }
    }

    fn count(&self) -> usize {
        match self {
            LoadoutOption::Weapon(_) => 1,
            LoadoutOption::Spine(option) => option.count,
        }
    }

    fn is_fitted(&self, draft: &FittingDraft, stash: &Stash) -> bool {
        match self {
            LoadoutOption::Weapon(kind) => *kind == draft.weapon(stash),
            LoadoutOption::Spine(option) => option.spine == draft.spine(),
        }
    }
}

fn slot_options(draft: &FittingDraft, slot: FittedSlot) -> Vec<LoadoutOption> {
    match slot {
        FittedSlot::Weapon => WeaponKind::ALL.map(LoadoutOption::Weapon).into(),
        FittedSlot::Spine(slot) => spine_options(&draft.spine(), slot)
            .into_iter()
            .map(LoadoutOption::Spine)
            .collect(),
    }
}

/// Picking `option`, buying what the stash lacks of it: the draft it leads to, and what to
/// change in the profile. `None` if the credits aren't enough.
fn picked(
    option: &LoadoutOption,
    draft: &FittingDraft,
    profile: &Profile,
) -> Option<(FittingDraft, Vec<ProfileRequest>)> {
    let draft = match option {
        LoadoutOption::Weapon(kind) => FittingDraft {
            picked_weapon: *kind,
            ..draft.clone()
        },
        // What shows is what changes: a change to the free ship starts an own one from it.
        LoadoutOption::Spine(option) => FittingDraft {
            choice: FittingChoice::Own,
            own: option.spine.clone(),
            picked_weapon: draft.weapon(&profile.stash),
        },
    };
    // Not `FittingDraft::missing`: the free ship would fall back on its cannon.
    let wanted = match option {
        LoadoutOption::Weapon(kind) if draft.is_free_cannon(*kind) => Gear::default(),
        LoadoutOption::Weapon(kind) => Gear {
            weapons: vec![*kind],
            ..default()
        },
        LoadoutOption::Spine(_) => Gear {
            modules: draft.own.modules(),
            ..default()
        },
    };
    let mut bought = profile.stash.missing(&wanted);
    bought
        .modules
        .retain(|&module| option.thing() == Some(Thing::Module(module)));
    let requests = buy_and_fly(&bought, &draft, profile)?;
    Some((draft, requests))
}

/// Buys `bought`, and picks the `draft` for the loadout if it flies then. `None` if the credits
/// aren't enough.
fn buy_and_fly(
    bought: &Gear,
    draft: &FittingDraft,
    profile: &Profile,
) -> Option<Vec<ProfileRequest>> {
    let mut requests: Vec<ProfileRequest> = bought
        .weapons
        .iter()
        .map(|&kind| ProfileRequest::Buy(Thing::Weapon(kind)))
        .collect();
    if !bought.modules.is_empty() {
        requests.push(ProfileRequest::BuyModules(bought.modules.clone()));
    }
    if gear_price(bought) > profile.stash.credits() {
        return None;
    }
    // The requests are taken in order: the loadout sees what was bought.
    let mut stocked = profile.clone();
    stocked.stash.put(bought);
    if let Ok(loadout) = draft.loadout(&stocked) {
        requests.push(ProfileRequest::SetLoadout(loadout));
    }
    Some(requests)
}

/// How many of `thing` the stash holds beyond what the ship and its hold use.
fn spares(thing: Thing, draft: &FittingDraft, profile: &Profile) -> u32 {
    let Profile { stash, loadout } = profile;
    let mut drafted = draft.gear(stash);
    drafted.append(loadout.carried.clone());
    let picked = loadout.gear();
    let (owned, used) = match thing {
        Thing::Item(kind) => (stash.item_count(kind), picked.count(kind)),
        Thing::Weapon(kind) => (
            stash.weapon_count(kind),
            drafted.weapon_count(kind).max(picked.weapon_count(kind)),
        ),
        Thing::Module(module) => (
            stash.module_count(module),
            drafted
                .module_count(module)
                .max(picked.module_count(module)),
        ),
    };
    owned.saturating_sub(used)
}

fn slot_caption(slot: FittedSlot) -> &'static str {
    let slot = match slot {
        FittedSlot::Weapon => return "WEAPON",
        FittedSlot::Spine(slot) => slot,
    };
    match slot {
        SpineSlot::Bow => "BOW",
        SpineSlot::BowJets => "BOW JETS",
        SpineSlot::Segment(_) => "SEGMENT",
        SpineSlot::FlankEngines(_) => "SIDE ENGINES",
        SpineSlot::NewSegment(_) => "ADD SEGMENT",
        SpineSlot::Core => "CORE",
        SpineSlot::Stern => "STERN",
        SpineSlot::SternEngine => "STERN ENGINE",
        SpineSlot::SternJets => "STERN JETS",
    }
}

fn slot_value(spine: &Spine, slot: SpineSlot) -> String {
    let segment = |SegmentSlot { section, index }| section.segments(spine).get(index);
    match slot {
        SpineSlot::Bow => match spine.bow {
            Bow::Basic => "BASIC".into(),
            Bow::Ram => "RAM".into(),
        },
        SpineSlot::Segment(segment_slot) => match segment(segment_slot) {
            Some(Segment::Frame { .. }) => "FRAME".into(),
            Some(Segment::CargoPod) => "CARGO POD".into(),
            None => String::new(),
        },
        SpineSlot::FlankEngines(segment_slot) => match segment(segment_slot) {
            Some(&Segment::Frame { left, right }) if left == right => match left {
                Some(engine) => format!("{} ×2", engine_name(Some(engine))),
                None => engine_name(None).into(),
            },
            Some(&Segment::Frame { left, right }) => {
                format!("{}/{}", engine_name(left), engine_name(right))
            }
            Some(Segment::CargoPod) | None => String::new(),
        },
        SpineSlot::NewSegment(_) => "NONE".into(),
        SpineSlot::Core => match spine.core {
            Core::Basic => "BASIC".into(),
            Core::Large => "LARGE".into(),
            Core::Fusion => "FUSION".into(),
        },
        SpineSlot::Stern => "BASIC".into(),
        SpineSlot::SternEngine => engine_name(spine.stern.engine).into(),
        SpineSlot::BowJets => jets_name(spine.bow_jets).into(),
        SpineSlot::SternJets => jets_name(spine.stern.jets).into(),
    }
}

/// The module fitted to `slot`, for its icon and details.
fn slot_module(spine: &Spine, slot: SpineSlot) -> Option<Module> {
    let segment = |SegmentSlot { section, index }| section.segments(spine).get(index);
    match slot {
        SpineSlot::Bow => Some(Module::Bow(spine.bow)),
        SpineSlot::BowJets => Some(Module::Jets(spine.bow_jets)),
        SpineSlot::Segment(slot) => segment(slot).map(Segment::module),
        SpineSlot::FlankEngines(slot) => match segment(slot) {
            Some(Segment::Frame { left, right }) => left.or(*right).map(Module::Engine),
            Some(Segment::CargoPod) | None => None,
        },
        SpineSlot::NewSegment(_) => None,
        SpineSlot::Core => Some(Module::Core(spine.core)),
        SpineSlot::Stern => Some(Module::Stern),
        SpineSlot::SternEngine => spine.stern.engine.map(Module::Engine),
        SpineSlot::SternJets => Some(Module::Jets(spine.stern.jets)),
    }
}

fn jets_name(jets: Jets) -> &'static str {
    match jets {
        Jets::Basic => "BASIC",
        Jets::Strong => "STRONG",
        Jets::Vectored => "VECTORED",
    }
}

fn engine_name(engine: Option<Engine>) -> &'static str {
    match engine {
        None => "NONE",
        Some(Engine::Small) => "SMALL",
        Some(Engine::Large) => "LARGE",
        Some(Engine::Double) => "DOUBLE",
        Some(Engine::Vectored) => "VECTORED",
    }
}

/// A line of the slot list, as shown.
#[derive(Debug, Clone, PartialEq)]
struct SlotLine {
    slot: FittedSlot,
    thing: Option<Thing>,
    value: String,
}

fn slot_lines(draft: &FittingDraft, stash: &Stash) -> Vec<SlotLine> {
    let spine = draft.spine();
    let weapon = draft.weapon(stash);
    let weapon = SlotLine {
        slot: FittedSlot::Weapon,
        thing: Some(Thing::Weapon(weapon)),
        value: ui::weapon_name(weapon).into(),
    };
    let spine_lines = spine_slots(&spine).into_iter().map(|slot| SlotLine {
        slot: FittedSlot::Spine(slot),
        thing: slot_module(&spine, slot).map(Thing::Module),
        value: slot_value(&spine, slot),
    });
    [weapon].into_iter().chain(spine_lines).collect()
}

/// A line of the option list, as shown.
#[derive(Debug, Clone, PartialEq)]
struct OptionLine {
    option: LoadoutOption,
    name: String,
    stash: String,
    buy: String,
}

fn option_lines(slot: FittedSlot, draft: &FittingDraft, profile: &Profile) -> Vec<OptionLine> {
    slot_options(draft, slot)
        .into_iter()
        .map(|option| {
            let count = option.count();
            let Some(thing) = option.thing() else {
                return OptionLine {
                    stash: match option.is_fitted(draft, &profile.stash) {
                        true => "FITTED".into(),
                        false => String::new(),
                    },
                    option,
                    name: "NONE".into(),
                    buy: String::new(),
                };
            };
            let name = ui::thing_name(thing);
            OptionLine {
                name: match count {
                    1 => name.into(),
                    _ => format!("{name} ×{count}"),
                },
                stash: match option.is_fitted(draft, &profile.stash) {
                    true => "FITTED".into(),
                    false => super::stash_count_text(&profile.stash, thing),
                },
                buy: match option {
                    LoadoutOption::Weapon(kind) if draft.is_free_cannon(kind) => "FREE".into(),
                    LoadoutOption::Weapon(_) | LoadoutOption::Spine(_) => {
                        format!("{} CR", price(thing) * count as u64)
                    }
                },
                option,
            }
        })
        .collect()
}

/// The slots of the shown player's ship, respawned when they change.
#[derive(Component, Default)]
struct SlotList(Vec<SlotLine>);

/// The options for the open slot, respawned when they change.
#[derive(Component, Default)]
struct OptionList(Vec<OptionLine>);

/// The heading over the options: the open slot's name.
#[derive(Component)]
struct OpenSlotCaption;

#[derive(Component)]
struct SlotRow(FittedSlot);

/// Marks the open slot's row.
#[derive(Component)]
struct OpenSlotMark(FittedSlot);

/// Buys the modules and the weapon the player's own ship lacks.
#[derive(Component)]
struct BuyMissingButton;

/// Switches between the free ship and the player's own.
#[derive(Component)]
struct FittingChoiceButton;

/// The value of the `line`th of the [`fitting_stats`], now or with the focused option.
#[derive(Component, Debug, Clone, Copy)]
struct FittingStatValue {
    line: usize,
    ship: StatShip,
}

/// The bar of the `line`th of the [`fitting_stats`]: what the ship has now, or the
/// difference the focused option makes.
#[derive(Component, Debug, Clone, Copy)]
struct FittingStatBar {
    line: usize,
    ship: StatShip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatShip {
    Now,
    WithOption,
}

/// The `line`th of the [`fitting_stats`], caption, value and bar.
#[derive(Component, Debug, Clone, Copy)]
struct FittingStatLine(usize);

/// The size of the ship, on the preview's sheet.
#[derive(Component)]
struct FittingDimensions;

/// Why the draft can't be launched, if it can't.
#[derive(Component)]
struct FittingProblem;

/// The model of the shown player's draft, as last built.
#[derive(Component, Default)]
struct FittingPreview {
    shown: Option<Spine>,
}

const SLOT_COLUMN_WIDTH: f32 = 300.0;
const OPTION_COLUMN_WIDTH: f32 = 306.0;
const SLOT_CAPTION_WIDTH: f32 = 92.0;

/// The ship tab: the slots, the options for the open one, the preview (rendered into
/// `preview`) and the stats.
pub(super) fn spawn_ship_tab(
    page: &mut ChildSpawnerCommands,
    font: &UiFont,
    preview: Handle<Image>,
) {
    page.spawn(column(px(SLOT_COLUMN_WIDTH)))
        .with_children(|slots| {
            slots.spawn(font.label("Fitted"));
            slots.spawn((SlotList::default(), list()));
        });
    page.spawn(column(px(OPTION_COLUMN_WIDTH)))
        .with_children(|options| {
            let cells = [("STASH", CELL_WIDTH), ("BUY", PRICE_WIDTH)];
            spawn_list_header(options, font, "Weapon", OpenSlotCaption, &cells);
            options.spawn((OptionList::default(), list()));
            options.spawn((
                KeyHints(vec![KeyHint::Pick, KeyHint::SellSpare]),
                font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
            ));
            options.spawn((
                FittingProblem,
                font.text("", TEXT_SIZE, colors::EMPHASIS),
                Node {
                    margin: UiRect::top(auto()),
                    ..default()
                },
            ));
            options
                .spawn((
                    BuyMissingButton,
                    ui::menu_button(font, "Buy what is missing"),
                ))
                .observe(buy_missing);
            options.spawn(font.text(
                "THE FREE SHIP IS ALWAYS THERE.",
                TEXT_SIZE,
                colors::SECONDARY_TEXT,
            ));
            options
                .spawn((FittingChoiceButton, ui::menu_button(font, "Use free ship")))
                .observe(switch_fitting_choice);
        });
    page.spawn(column(px(PREVIEW_SIZE.x)))
        .with_children(|ship| {
            ship.spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|heading| {
                heading.spawn(font.label("Ship"));
                heading.spawn((
                    FittingDimensions,
                    font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
                ));
            });
            spawn_drafting_sheet(ship, preview);
        });
    page.spawn(Node {
        flex_grow: 1.0,
        ..column(auto())
    })
    .with_children(|stats| {
        stats.spawn(font.label("How it flies"));
        for line in 0..STAT_LINES {
            spawn_stat(stats, font, line);
        }
    });
}

fn column(width: Val) -> Node {
    Node {
        width,
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        row_gap: px(GAP),
        ..default()
    }
}

/// A stat: its caption and value (`old > new` with an option focused), over its bar.
fn spawn_stat(stats: &mut ChildSpawnerCommands, font: &UiFont, line: usize) {
    stats
        .spawn((
            FittingStatLine(line),
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2),
                ..default()
            },
        ))
        .with_children(|stat| {
            stat.spawn(Node::default()).with_children(|text| {
                text.spawn((
                    font.text(STAT_CAPTIONS[line], TEXT_SIZE, colors::SECONDARY_TEXT),
                    Node {
                        margin: UiRect::right(auto()),
                        ..default()
                    },
                ));
                for (ship, color) in [
                    (StatShip::Now, colors::TEXT),
                    (StatShip::WithOption, colors::EMPHASIS),
                ] {
                    text.spawn((
                        FittingStatValue { line, ship },
                        font.text("", TEXT_SIZE, color),
                    ));
                }
            });
            stat.spawn(ui::scale_bar(
                Node {
                    height: px(8),
                    ..default()
                },
                0.0,
                colors::BAR,
                FittingStatBar {
                    line,
                    ship: StatShip::Now,
                },
            ))
            .with_child((
                FittingStatBar {
                    line,
                    ship: StatShip::WithOption,
                },
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(1),
                    height: px(4),
                    ..default()
                },
                BackgroundColor(colors::EMPHASIS),
            ));
        });
}

/// The preview on drafting paper: a line every metre, the ship's centre line, and corner
/// marks.
fn spawn_drafting_sheet(parent: &mut ChildSpawnerCommands, preview: Handle<Image>) {
    let metre = PREVIEW_SIZE.y / PREVIEW_VIEW_HEIGHT;
    let line = |left: f32, top: f32, width: f32, height: f32, color: Color| {
        (
            Node {
                position_type: PositionType::Absolute,
                left: px(left),
                top: px(top),
                width: px(width),
                height: px(height),
                ..default()
            },
            BackgroundColor(color),
        )
    };
    parent
        .spawn(Node {
            width: px(PREVIEW_SIZE.x),
            height: px(PREVIEW_SIZE.y),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|sheet| {
            // Counted from the centre line.
            let columns = (PREVIEW_SIZE.x / 2.0 / metre).floor() as i32;
            for column in -columns..=columns {
                let left = PREVIEW_SIZE.x / 2.0 + column as f32 * metre;
                sheet.spawn(line(left, 0.0, 1.0, PREVIEW_SIZE.y, colors::DRAWING_GRID));
            }
            for row in 0..=PREVIEW_VIEW_HEIGHT.round() as usize {
                sheet.spawn(line(
                    0.0,
                    row as f32 * metre,
                    PREVIEW_SIZE.x,
                    1.0,
                    colors::DRAWING_GRID,
                ));
            }
            // Dash-dotted, as an axis of symmetry is drawn.
            let axis = (PREVIEW_SIZE.x / 2.0).floor();
            let mut top = 0.0;
            while top < PREVIEW_SIZE.y {
                sheet.spawn(line(axis, top, 1.0, 9.0, colors::DRAWING_CENTRE_LINE));
                sheet.spawn(line(
                    axis,
                    top + 12.0,
                    1.0,
                    2.0,
                    colors::DRAWING_CENTRE_LINE,
                ));
                top += 17.0;
            }
            for left in [0.0, PREVIEW_SIZE.x - 5.0] {
                for top in [0.0, PREVIEW_SIZE.y] {
                    sheet.spawn(line(left, top, 6.0, 1.0, colors::DRAWING_CENTRE_LINE));
                }
            }
            sheet.spawn((
                ImageNode::new(preview),
                Node {
                    width: percent(100),
                    height: percent(100),
                    ..default()
                },
            ));
        });
}

/// Each player's draft starts from their loadout, once their profile is there.
fn start_drafts(profiles: Profiles, mut drafts: ResMut<SpineDrafts>) {
    while let Some(profile) = profiles.get(drafts.0.len()) {
        drafts.0.push(FittingDraft::of(&profile.loadout));
    }
}

/// The options follow the focus along the slots.
fn open_focused_slot(
    focus: Res<InputFocus>,
    rows: Query<&SlotRow>,
    player: Res<ShownPlayer>,
    drafts: Res<SpineDrafts>,
    mut open: ResMut<OpenSlot>,
) {
    if let Some(SlotRow(slot)) = focus.get().and_then(|focused| rows.get(focused).ok()) {
        open.set_if_neq(OpenSlot(*slot));
    }
    // Another ship may not have the slot.
    if let (FittedSlot::Spine(slot), Some(draft)) = (open.0, drafts.0.get(player.0))
        && !spine_slots(&draft.spine()).contains(&slot)
    {
        open.0 = FittedSlot::default();
    }
}

/// Respawns the slots and the open one's options when they change, keeping the focus on the
/// row it was on (the open slot's, or the option at its place).
fn show_ship_lists(
    mut commands: Commands,
    font: Res<UiFont>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<SpineDrafts>,
    open: Res<OpenSlot>,
    mut focus: ResMut<InputFocus>,
    mut slot_lists: Query<(Entity, &mut SlotList)>,
    mut option_lists: Query<(Entity, &mut OptionList)>,
    slot_rows: Query<&SlotRow>,
    children: Query<&Children>,
    mut captions: Query<&mut Text, With<OpenSlotCaption>>,
) {
    let (Some(draft), Some(profile)) = (drafts.0.get(player.0), profiles.get(player.0)) else {
        return;
    };
    for (entity, mut shown) in &mut slot_lists {
        let lines = slot_lines(draft, &profile.stash);
        if lines == shown.0 {
            continue;
        }
        let focused = focus
            .get()
            .is_some_and(|focused| slot_rows.contains(focused));
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|parent| {
            for line in &lines {
                let row = spawn_slot_row(parent, &font, line);
                if focused && line.slot == open.0 {
                    focus.set(row, FocusCause::Navigated);
                }
            }
        });
        shown.0 = lines;
    }
    for (entity, mut shown) in &mut option_lists {
        let lines = option_lines(open.0, draft, profile);
        if lines == shown.0 {
            continue;
        }
        let focused_index = children.get(entity).ok().and_then(|rows| {
            let focused = focus.get()?;
            rows.iter().position(|row| row == focused)
        });
        commands.entity(entity).despawn_related::<Children>();
        commands.entity(entity).with_children(|parent| {
            for (index, line) in lines.iter().enumerate() {
                let row = spawn_option_row(parent, &font, line);
                if focused_index.map(|focused| focused.min(lines.len() - 1)) == Some(index) {
                    focus.set(row, FocusCause::Navigated);
                }
            }
        });
        shown.0 = lines;
    }
    for mut caption in &mut captions {
        ui::set_text(&mut caption, format!("░ {}", slot_caption(open.0)));
    }
}

fn list_row() -> impl Bundle {
    (
        ui::MenuItem,
        Node {
            padding: UiRect::axes(px(GAP / 2.0), px(1)),
            column_gap: px(GAP / 2.0),
            align_items: AlignItems::Center,
            ..default()
        },
    )
}

fn spawn_slot_row(parent: &mut ChildSpawnerCommands, font: &UiFont, line: &SlotLine) -> Entity {
    let mut row = parent.spawn((SlotRow(line.slot), list_row()));
    row.observe(focus_fitted_option);
    if let Some(thing) = line.thing {
        row.insert(RowThing(thing));
    }
    row.with_children(|row| {
        spawn_row_icon(row, line.thing);
        row.spawn((
            font.text(slot_caption(line.slot), TEXT_SIZE, colors::TEXT),
            Node {
                width: px(SLOT_CAPTION_WIDTH),
                flex_shrink: 0.0,
                ..default()
            },
        ));
        row.spawn(row_name(font, &line.value));
        row.spawn((
            OpenSlotMark(line.slot),
            Visibility::Hidden,
            font.text(">", TEXT_SIZE, colors::TEXT),
        ));
    });
    row.id()
}

fn spawn_option_row(parent: &mut ChildSpawnerCommands, font: &UiFont, line: &OptionLine) -> Entity {
    let mut row = parent.spawn((line.option.clone(), list_row()));
    row.observe(pick_option).observe(sell_spare);
    let thing = line.option.thing();
    if let Some(thing) = thing {
        row.insert(RowThing(thing));
    }
    row.with_children(|row| {
        spawn_row_icon(row, thing);
        row.spawn(row_name(font, &line.name));
        row.spawn(cell(font, &line.stash, ()));
        row.spawn(price_cell(font, &line.buy));
    });
    row.id()
}

/// The icon at the start of a row, or as much room.
fn spawn_row_icon(row: &mut ChildSpawnerCommands, thing: Option<Thing>) {
    match thing {
        Some(thing) => _ = row.spawn(icon(thing)),
        None => {
            _ = row.spawn(Node {
                width: px(super::ICON_SIZE),
                height: px(super::ICON_SIZE),
                ..default()
            })
        }
    }
}

/// Marks the open slot, and leads the focus right from it to the fitted option, and back
/// left from the options to it.
fn link_slot_and_options(
    open: Res<OpenSlot>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<SpineDrafts>,
    slots: Query<(Entity, &SlotRow)>,
    options: Query<(Entity, &LoadoutOption)>,
    mut marks: Query<(&OpenSlotMark, &mut Visibility)>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    for (OpenSlotMark(slot), mut visibility) in &mut marks {
        visibility.set_if_neq(match *slot == open.0 {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
    let slot_row = slots.iter().find(|(_, SlotRow(slot))| *slot == open.0);
    let (Some((slot_row, _)), Some(draft), Some(profile)) =
        (slot_row, drafts.0.get(player.0), profiles.get(player.0))
    else {
        return;
    };
    navigation.clear();
    for (option_row, option) in &options {
        navigation.add_edge(option_row, slot_row, CompassOctant::West);
        if option.is_fitted(draft, &profile.stash) {
            navigation.add_edge(slot_row, option_row, CompassOctant::East);
        }
    }
}

/// Activating a slot moves on to its options.
fn focus_fitted_option(
    activate: On<Activate>,
    slots: Query<&SlotRow>,
    open: Res<OpenSlot>,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<SpineDrafts>,
    options: Query<(Entity, &LoadoutOption)>,
    mut focus: ResMut<InputFocus>,
) {
    // A click opens a slot whose options aren't there yet: the focus stays on it.
    let is_open = slots
        .get(activate.entity)
        .is_ok_and(|SlotRow(slot)| *slot == open.0);
    let (true, Some(draft), Some(profile)) =
        (is_open, drafts.0.get(player.0), profiles.get(player.0))
    else {
        return;
    };
    if let Some((option, _)) = options
        .iter()
        .find(|(_, option)| option.is_fitted(draft, &profile.stash))
    {
        focus.set(option, FocusCause::Navigated);
    }
}

fn pick_option(
    activate: On<Activate>,
    options: Query<&LoadoutOption>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
    mut drafts: ResMut<SpineDrafts>,
    mut open: ResMut<OpenSlot>,
) {
    let (Ok(option), Some(draft), Some(profile)) = (
        options.get(activate.entity),
        drafts.0.get_mut(player.0),
        profiles.get(player.0),
    ) else {
        return;
    };
    if option.is_fitted(draft, &profile.stash) {
        return;
    }
    let Some((new_draft, requests)) = picked(option, draft, profile) else {
        return;
    };
    *draft = new_draft;
    if let LoadoutOption::Spine(option) = option {
        open.0 = FittedSlot::Spine(option.next_slot);
    }
    profiles.change(player.0, requests);
}

fn sell_spare(
    sell: On<ui::SellOne>,
    options: Query<&LoadoutOption>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
    drafts: Res<SpineDrafts>,
) {
    let thing = options.get(sell.entity).ok().and_then(LoadoutOption::thing);
    let (Some(thing), Some(draft), Some(profile)) =
        (thing, drafts.0.get(player.0), profiles.get(player.0))
    else {
        return;
    };
    if spares(thing, draft, profile) > 0 {
        profiles.change(player.0, [ProfileRequest::Sell(thing)]);
    }
}

/// Between the free ship and the player's own, as they left it.
fn switch_fitting_choice(
    _: On<Activate>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
    mut drafts: ResMut<SpineDrafts>,
) {
    let (Some(draft), Some(profile)) = (drafts.0.get_mut(player.0), profiles.get(player.0)) else {
        return;
    };
    draft.choice = match draft.choice {
        FittingChoice::Free => FittingChoice::Own,
        FittingChoice::Own => FittingChoice::Free,
    };
    if let Ok(loadout) = draft.loadout(profile) {
        profiles.change(player.0, [ProfileRequest::SetLoadout(loadout)]);
    }
}

/// Buys what the player's own ship lacks, and picks it once it flies.
fn buy_missing(
    _: On<Activate>,
    player: Res<ShownPlayer>,
    mut profiles: Profiles,
    drafts: Res<SpineDrafts>,
) {
    let (Some(draft), Some(profile)) = (drafts.0.get(player.0), profiles.get(player.0)) else {
        return;
    };
    let missing = draft.missing(&profile.stash);
    if missing.is_empty() {
        return;
    }
    if let Some(requests) = buy_and_fly(&missing, draft, profile) {
        profiles.change(player.0, requests);
    }
}

/// The stats, dimensions and problem of the shown player's draft; with an option focused,
/// also what the stats would be with it.
fn show_fitting(
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<SpineDrafts>,
    focus: Res<InputFocus>,
    options: Query<&LoadoutOption>,
    ship_config: Res<ShipConfig>,
    impact: Res<ImpactConfig>,
    mut texts: ParamSet<(
        Query<(&FittingStatValue, &mut Text)>,
        Query<&mut Text, With<FittingDimensions>>,
        Query<&mut Text, With<FittingProblem>>,
    )>,
    mut bars: Query<(&FittingStatBar, &mut Node)>,
    mut lines: Query<(&FittingStatLine, &mut Node), Without<FittingStatBar>>,
) {
    let (Some(draft), Some(profile)) = (drafts.0.get(player.0), profiles.get(player.0)) else {
        return;
    };
    let spine = draft.spine();
    let stats_of = |spine: &Spine| fitting_stats(spine, &profiles.modules, &ship_config, &impact);
    let now = stats_of(&spine);
    let focused = focus.get().and_then(|focused| options.get(focused).ok());
    let with_option = match focused {
        Some(LoadoutOption::Spine(option)) => stats_of(&option.spine),
        Some(LoadoutOption::Weapon(_)) | None => stats_of(&spine),
    };
    for (&FittingStatLine(line), mut node) in &mut lines {
        let display = match now[line].applies || with_option[line].applies {
            true => Display::Flex,
            false => Display::None,
        };
        if node.display != display {
            node.display = display;
        }
    }
    for (&FittingStatValue { line, ship }, mut text) in &mut texts.p0() {
        let changes = now[line].value != with_option[line].value;
        let shown = match (ship, changes) {
            (StatShip::Now, false) => now[line].value.clone(),
            (StatShip::Now, true) => format!("{} > ", now[line].value),
            (StatShip::WithOption, false) => String::new(),
            (StatShip::WithOption, true) => with_option[line].value.clone(),
        };
        ui::set_text(&mut text, shown);
    }
    for (&FittingStatBar { line, ship }, mut node) in &mut bars {
        let [now, with_option] =
            [&now, &with_option].map(|stats| stats[line].share.clamp(0.0, 1.0) * 100.0);
        let (left, width) = match ship {
            StatShip::Now => (0.0, now.min(with_option)),
            StatShip::WithOption => (now.min(with_option), (now - with_option).abs()),
        };
        let (left, width) = (percent(left), percent(width));
        if (node.left, node.width) != (left, width) {
            (node.left, node.width) = (left, width);
        }
    }
    for mut text in &mut texts.p1() {
        let size = ShipStats::of_spine(&spine, &profiles.modules)
            .bounds()
            .size();
        ui::set_text(&mut text, format!("{:.2} × {:.2} M", size.y, size.x));
    }
    for mut text in &mut texts.p2() {
        let shown = match draft.loadout(profile) {
            Ok(_) => String::new(),
            Err(problem) => problem_text(problem),
        };
        ui::set_text(&mut text, shown);
    }
}

/// One number a ship comes out to.
struct FittingStat {
    value: String,
    /// How far its bar reaches, 1 being the full scale: about the most a sensible fitting
    /// gets to, so bars compare between fittings.
    share: f32,
    /// Whether it says anything about this ship: the power doesn't while nothing draws any.
    applies: bool,
}

const STAT_LINES: usize = 9;

/// What each of the [`fitting_stats`] is.
const STAT_CAPTIONS: [&str; STAT_LINES] = [
    "MASS",
    "ACCELERATION",
    "TURN RATE",
    // Ahead, back and sideways; the bar shows ahead.
    "THRUST",
    "HOLD",
    // Canister mounts: on the cargo pods' flanks and the frames' without an engine.
    "CANISTERS",
    // What the modules draw of what the core supplies.
    "POWER",
    // Of the impact damage, when the bow hits head on.
    "BOW TAKES",
    "BOW DEALS",
];

/// What a ship built from `spine` comes out to, by the [`STAT_CAPTIONS`].
fn fitting_stats(
    spine: &Spine,
    modules: &ModuleConfig,
    ship_config: &ShipConfig,
    impact: &ImpactConfig,
) -> [FittingStat; STAT_LINES] {
    let stats = ShipStats::of_spine(spine, modules);
    let bow = impact.bow_impact(spine.bow);
    let turn_rate = stats.top_turn_rate(ship_config).to_degrees();
    let hold = stats.hold_capacity_grams as f32 / 1000.0;
    let canisters = stats.canister_mounts.len();
    let (draw, budget) = (spine.power_draw(), spine.core.power_budget());
    let stat = |value, share| FittingStat {
        value,
        share,
        applies: true,
    };
    [
        stat(format!("{:.1} KG", stats.mass), stats.mass / 10.0),
        stat(
            format!("{:.0} M/S²", stats.acceleration()),
            stats.acceleration() / 80.0,
        ),
        stat(format!("{turn_rate:.0} °/S"), turn_rate / 480.0),
        stat(
            format!(
                "{:.0}/{:.0}/{:.0} N",
                stats.forward.force, stats.reverse.force, stats.strafe.force
            ),
            stats.forward.force / 300.0,
        ),
        stat(format!("{hold:.2} KG"), hold / 20.0),
        stat(canisters.to_string(), canisters as f32 / 10.0),
        FittingStat {
            applies: draw > 0,
            ..stat(format!("{draw} / {budget}"), draw as f32 / budget as f32)
        },
        stat(format!("×{}", bow.taken), bow.taken / 2.0),
        stat(format!("×{}", bow.dealt), bow.dealt / 2.0),
    ]
}

fn problem_text(problem: DraftProblem) -> String {
    match problem {
        DraftProblem::Invalid(FittingError::NoEngine) => "NO ENGINE: FIT ONE TO LAUNCH".into(),
        DraftProblem::Invalid(FittingError::OverPowerBudget { draw, budget }) => {
            format!("THE MODULES DRAW {draw} POWER, THE CORE SUPPLIES {budget}")
        }
        DraftProblem::Invalid(FittingError::TooLong { segments, max }) => {
            format!("{segments} SEGMENTS, THE CORE ALLOWS {max}")
        }
        DraftProblem::Missing(missing) => format!("NOT IN THE STASH: {}", gear_list(&missing)),
    }
}

/// The weapons and modules of `gear` by name, with their counts:
/// `CANNON, 2 × FRAME, LARGE ENGINE`.
fn gear_list(gear: &Gear) -> String {
    let weapons = WeaponKind::ALL.map(|kind| (Thing::Weapon(kind), gear.weapon_count(kind)));
    let modules = Module::ALL.map(|module| (Thing::Module(module), gear.module_count(module)));
    weapons
        .into_iter()
        .chain(modules)
        .filter_map(|(thing, count)| match count {
            0 => None,
            1 => Some(ui::thing_name(thing).to_string()),
            _ => Some(format!("{count} × {}", ui::thing_name(thing))),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The buttons below the options: buying what is missing reads what it costs, and works while
/// the credits are enough; the other reads which ship it picks.
fn show_fitting_buttons(
    mut commands: Commands,
    player: Res<ShownPlayer>,
    profiles: Profiles,
    drafts: Res<SpineDrafts>,
    mut buy: Query<
        (Entity, &Children, Has<InteractionDisabled>, &mut Node),
        With<BuyMissingButton>,
    >,
    choice: Query<&Children, With<FittingChoiceButton>>,
    mut texts: Query<&mut Text>,
) {
    let (Some(draft), Some(profile)) = (drafts.0.get(player.0), profiles.get(player.0)) else {
        return;
    };
    let mut set_caption = |children: &Children, caption: &str| {
        for child in children {
            if let Ok(mut text) = texts.get_mut(*child) {
                ui::set_text(&mut text, caption);
            }
        }
    };
    let missing = draft.missing(&profile.stash);
    let cost = gear_price(&missing);
    for (button, children, disabled, mut node) in &mut buy {
        set_caption(children, &format!("BUY WHAT IS MISSING: {cost} CR"));
        // Out of the way, and of the focus's reach, while there is nothing to buy.
        let display = match missing.is_empty() {
            true => Display::None,
            false => Display::Flex,
        };
        if node.display != display {
            node.display = display;
        }
        let enabled = !missing.is_empty() && cost <= profile.stash.credits();
        ui::enable(&mut commands, button, disabled, enabled);
    }
    for children in &choice {
        match draft.choice {
            FittingChoice::Free => set_caption(children, "USE OWN SHIP"),
            FittingChoice::Own => set_caption(children, "USE FREE SHIP"),
        }
    }
}

/// The preview's size on screen (logical px), and how many metres it shows top to bottom:
/// a ship with vectored side engines out on their wings fits across it, and a metre is a
/// whole number of pixels.
const PREVIEW_SIZE: Vec2 = Vec2::new(176.0, 352.0);
/// Rendered at this many pixels per logical px, so it is sharp on every display.
const PREVIEW_RESOLUTION: f32 = 4.0;
const PREVIEW_VIEW_HEIGHT: f32 = 11.0;

/// Where the previews are built: far from the arena, though their render layers keep
/// them out of every other view anyway.
const PREVIEW_ORIGIN: Vec3 = Vec3::new(-10_000.0, 0.0, 0.0);

/// The preview's materials, lit by Bevy's lights instead of the match's lighting.
#[derive(Resource)]
struct PreviewMaterials {
    model: ShipModelAssets<StandardMaterial>,
    livery: Handle<StandardMaterial>,
}

impl FromWorld for PreviewMaterials {
    fn from_world(world: &mut World) -> Self {
        let model = ShipModelAssets::<StandardMaterial>::from_world(world);
        let livery = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(LOCAL_SHIP_COLOR);
        Self { model, livery }
    }
}

/// A camera, a light and a model root for the preview of the shown player's ship, on a render
/// layer of its own, until the base station closes. Returns the image it renders into.
pub(super) fn spawn_preview(commands: &mut Commands, images: &mut Assets<Image>) -> Handle<Image> {
    let resolution = (PREVIEW_SIZE * PREVIEW_RESOLUTION).as_uvec2();
    let image = images.add(Image::new_target_texture(
        resolution.x,
        resolution.y,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    let layer = RenderLayers::layer(PlayerView::PREVIEW_LAYER);
    commands.spawn((
        Name::new("Fitting preview camera"),
        Camera3d::default(),
        Camera {
            // Before the screen's camera, which shows the image in the UI.
            order: -1,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(ImageRenderTarget {
            handle: image.clone(),
            scale_factor: 1.0,
        }),
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical {
                viewport_height: PREVIEW_VIEW_HEIGHT,
            },
            ..OrthographicProjection::default_3d()
        }),
        // Straight down, bow up, like the rows.
        Transform::from_translation(PREVIEW_ORIGIN + Vec3::Z * 10.0),
        layer.clone(),
        DespawnOnExit(GameState::BaseStation),
    ));
    commands.spawn((
        Name::new("Fitting preview light"),
        DirectionalLight::default(),
        Transform::from_xyz(-1.0, 2.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
        layer.clone(),
        DespawnOnExit(GameState::BaseStation),
    ));
    commands.spawn((
        Name::new("Fitting preview"),
        FittingPreview::default(),
        Transform::from_translation(PREVIEW_ORIGIN),
        Visibility::default(),
        Propagate(layer),
        DespawnOnExit(GameState::BaseStation),
    ));
    image
}

/// Rebuilds the preview's model when the draft (or the module numbers) change, centred.
fn rebuild_previews(
    mut commands: Commands,
    player: Res<ShownPlayer>,
    drafts: Res<SpineDrafts>,
    modules: Res<ModuleConfig>,
    materials: Res<PreviewMaterials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut previews: Query<(Entity, &mut FittingPreview)>,
) {
    for (root, mut preview) in &mut previews {
        let Some(draft) = drafts.0.get(player.0) else {
            continue;
        };
        let spine = draft.spine();
        if preview.shown.as_ref() == Some(&spine) && !modules.is_changed() {
            continue;
        }
        let stats = ShipStats::of_spine(&spine, &modules);
        commands.entity(root).despawn_related::<Children>();
        let centre = stats.bounds().center();
        let mut model = commands.spawn((
            ChildOf(root),
            Transform::from_translation(-centre.extend(0.0)),
        ));
        insert_ship_model(
            &mut model,
            &stats,
            &modules,
            &materials.model,
            Some(&materials.livery),
            &mut meshes,
        );
        preview.shown = Some(spine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> Spine {
        StockFitting::Light.fitting().spine().clone()
    }

    fn fore(index: usize) -> SegmentSlot {
        SegmentSlot {
            section: Section::Fore,
            index,
        }
    }

    fn aft(index: usize) -> SegmentSlot {
        SegmentSlot {
            section: Section::Aft,
            index,
        }
    }

    /// The option of `slot` that fits `module`.
    fn option(spine: &Spine, slot: SpineSlot, module: Option<Module>) -> SpineOption {
        spine_options(spine, slot)
            .into_iter()
            .find(|option| option.module == module)
            .expect("the slot takes it")
    }

    fn stash_with(modules: Vec<Module>) -> Stash {
        let mut stash = Stash::default();
        stash.put(&Gear {
            modules,
            ..Gear::default()
        });
        stash
    }

    fn earn(profile: &mut Profile, credits: u32) {
        profile.stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, credits),
            ..default()
        });
    }

    /// `profile` after `requests`.
    fn changed(mut profile: Profile, requests: Vec<ProfileRequest>) -> Profile {
        for request in requests {
            request.apply(
                &mut profile,
                &HoldConfig::default(),
                &ModuleConfig::default(),
            );
        }
        profile
    }

    #[test]
    fn slots_follow_the_spine() {
        let heavy = StockFitting::Heavy.fitting().spine().clone();
        // Four segments: the core allows no more, so there is no slot to add one.
        assert_eq!(
            spine_slots(&heavy),
            vec![
                SpineSlot::Bow,
                SpineSlot::BowJets,
                SpineSlot::Segment(fore(0)),
                SpineSlot::FlankEngines(fore(0)),
                SpineSlot::Core,
                SpineSlot::Segment(aft(0)),
                SpineSlot::Segment(aft(1)),
                SpineSlot::Segment(aft(2)),
                SpineSlot::FlankEngines(aft(2)),
                SpineSlot::Stern,
                SpineSlot::SternEngine,
                SpineSlot::SternJets,
            ]
        );
        assert_eq!(
            spine_slots(&light()),
            vec![
                SpineSlot::Bow,
                SpineSlot::BowJets,
                SpineSlot::NewSegment(Section::Fore),
                SpineSlot::Core,
                SpineSlot::NewSegment(Section::Aft),
                SpineSlot::Stern,
                SpineSlot::SternEngine,
                SpineSlot::SternJets,
            ]
        );
    }

    /// Every slot offers what is fitted to it, as the ship that is already there.
    #[test]
    fn each_slot_offers_what_is_fitted() {
        for stock in [
            StockFitting::Light,
            StockFitting::Medium,
            StockFitting::Heavy,
        ] {
            let spine = stock.fitting().spine().clone();
            for slot in spine_slots(&spine) {
                let fitted: Vec<_> = spine_options(&spine, slot)
                    .into_iter()
                    .filter(|option| option.spine == spine)
                    .collect();
                assert_eq!(fitted.len(), 1, "{stock:?} {slot:?}");
                assert_eq!(fitted[0].module, slot_module(&spine, slot));
                assert_eq!(fitted[0].next_slot, slot);
            }
        }
    }

    #[test]
    fn segments_go_in_next_to_the_core_and_come_out() {
        let new_aft = SpineSlot::NewSegment(Section::Aft);
        let framed = option(&light(), new_aft, Some(Module::Frame));
        assert_eq!(framed.spine.aft, vec![Segment::frame(None)]);
        assert_eq!(framed.next_slot, SpineSlot::Segment(aft(0)));

        let podded = option(&framed.spine, new_aft, Some(Module::CargoPod));
        assert_eq!(
            podded.spine.aft,
            vec![Segment::CargoPod, Segment::frame(None)]
        );

        let first = SpineSlot::Segment(aft(0));
        let without_pod = option(&podded.spine, first, None);
        assert_eq!(without_pod.spine.aft, vec![Segment::frame(None)]);
        assert_eq!(without_pod.next_slot, first, "the next one moved up");
        let empty = option(&without_pod.spine, first, None);
        assert_eq!(empty.spine.aft, vec![]);
        assert_eq!(empty.next_slot, new_aft);
    }

    #[test]
    fn flank_engines_are_fitted_alike() {
        let spine = Spine {
            fore: vec![Segment::Frame {
                left: Some(Engine::Small),
                right: None,
            }],
            ..light()
        };
        let flanks = SpineSlot::FlankEngines(fore(0));
        assert_eq!(slot_value(&spine, flanks), "SMALL/NONE");
        let large = option(&spine, flanks, Some(Module::Engine(Engine::Large)));
        assert_eq!(large.count, 2);
        assert_eq!(large.spine.fore, vec![Segment::frame(Some(Engine::Large))]);
        assert_eq!(slot_value(&large.spine, flanks), "LARGE ×2");
    }

    #[test]
    fn an_own_ship_flies_once_the_stash_holds_its_modules_and_weapon() {
        let mut draft = FittingDraft::of(&Loadout::default());
        let mut profile = Profile::default();
        assert_eq!(draft.loadout(&profile), Ok(Loadout::default()));

        draft.choice = FittingChoice::Own;
        let own_medium = Loadout {
            fitting: LoadoutFitting::Owned(Fitting::default()),
            ..default()
        };
        let missing = own_medium.gear();
        assert_eq!(
            draft.loadout(&profile),
            Err(DraftProblem::Missing(missing.clone()))
        );
        assert_eq!(draft.missing(&profile.stash), missing);

        profile.stash = stash_with(missing.modules);
        let cannon = Gear {
            weapons: vec![WeaponKind::Cannon],
            ..default()
        };
        assert_eq!(
            draft.loadout(&profile),
            Err(DraftProblem::Missing(cannon.clone())),
            "the free ship keeps its cannon"
        );
        assert_eq!(buy_and_fly(&cannon, &draft, &profile), None, "no credits");
        earn(&mut profile, 100);
        let requests = buy_and_fly(&cannon, &draft, &profile).unwrap();
        let profile = changed(profile, requests);
        assert_eq!(profile.loadout, own_medium);
        assert_eq!(profile.stash.credits(), 0);
        let cannon = Thing::Weapon(WeaponKind::Cannon);
        assert_eq!(spares(cannon, &draft, &profile), 0, "it is fitted");
    }

    /// The free ship always flies: with its cannon if the stash lacks the weapon picked.
    #[test]
    fn the_free_ship_falls_back_on_its_cannon() {
        let mut profile = Profile::default();
        let mut draft = FittingDraft::of(&Loadout::default());
        draft.picked_weapon = WeaponKind::ChargeCannon;
        assert_eq!(draft.loadout(&profile), Ok(Loadout::default()));

        profile.stash.put(&Gear {
            weapons: vec![WeaponKind::ChargeCannon],
            ..default()
        });
        let loadout = draft.loadout(&profile).unwrap();
        assert_eq!(loadout.weapon, WeaponKind::ChargeCannon);

        let free_cannon = LoadoutOption::Weapon(WeaponKind::Cannon);
        let (_, requests) = picked(&free_cannon, &draft, &profile).unwrap();
        assert_eq!(
            requests,
            [ProfileRequest::SetLoadout(Loadout::default())],
            "nothing to buy"
        );
    }

    /// Picking an option buys what the stash lacks of it, and the ship flies it; without the
    /// credits nothing changes.
    #[test]
    fn picking_an_option_buys_it() {
        let own = StockFitting::Light.fitting();
        let loadout = Loadout {
            fitting: LoadoutFitting::Owned(own.clone()),
            ..default()
        };
        let mut stash = Stash::default();
        stash.put(&loadout.gear());
        let mut profile = Profile { stash, loadout };
        let draft = FittingDraft::of(&profile.loadout);
        let ram = Module::Bow(Bow::Ram);
        let ram_bow = LoadoutOption::Spine(option(own.spine(), SpineSlot::Bow, Some(ram)));
        assert_eq!(picked(&ram_bow, &draft, &profile), None, "no credits");

        earn(&mut profile, 10_000);
        let credits = profile.stash.credits();
        let (draft, requests) = picked(&ram_bow, &draft, &profile).unwrap();
        let profile = changed(profile, requests);
        assert_eq!(draft.own.bow, Bow::Ram);
        assert_eq!(profile.loadout.fitting.fitting().spine().bow, Bow::Ram);
        assert_eq!(profile.stash.credits(), credits - price(Thing::Module(ram)));
        assert_eq!(
            spares(Thing::Module(ram), &draft, &profile),
            0,
            "it is fitted"
        );
        let basic = Module::Bow(Bow::Basic);
        assert_eq!(
            spares(Thing::Module(basic), &draft, &profile),
            1,
            "it came off"
        );

        let launcher = LoadoutOption::Weapon(WeaponKind::GrenadeLauncher);
        let (_, requests) = picked(&launcher, &draft, &profile).unwrap();
        let profile = changed(profile, requests);
        assert_eq!(profile.loadout.weapon, WeaponKind::GrenadeLauncher);
        assert_eq!(profile.stash.weapon_count(WeaponKind::GrenadeLauncher), 1);
    }

    /// Changing the free ship starts an own one from it: only the option is bought, and the
    /// loadout stays free until the rest is there.
    #[test]
    fn changing_the_free_ship_starts_an_own_one() {
        let mut profile = Profile::default();
        earn(&mut profile, 10_000);
        let draft = FittingDraft::of(&Loadout::default());
        let ram = Module::Bow(Bow::Ram);
        let ram_bow = LoadoutOption::Spine(option(&draft.spine(), SpineSlot::Bow, Some(ram)));
        let (draft, requests) = picked(&ram_bow, &draft, &profile).unwrap();
        assert_eq!(requests, vec![ProfileRequest::BuyModules(vec![ram])]);
        let profile = changed(profile, requests);
        assert_eq!(profile.loadout.fitting, LoadoutFitting::Free);
        assert!(matches!(
            draft.loadout(&profile),
            Err(DraftProblem::Missing(missing))
                if missing.module_count(ram) == 0
                    && missing.weapon_count(WeaponKind::Cannon) == 1
        ));
    }

    /// An invalid ship still has stats.
    #[test]
    fn an_invalid_draft_still_has_stats() {
        let spine = option(&light(), SpineSlot::SternEngine, None).spine;
        assert_eq!(Fitting::new(spine.clone()), Err(FittingError::NoEngine));
        assert!(stat(&spine, "POWER").value.contains(" / "));
    }

    fn stat(spine: &Spine, caption: &str) -> FittingStat {
        let line = STAT_CAPTIONS
            .iter()
            .position(|&listed| listed == caption)
            .unwrap();
        fitting_stats(
            spine,
            &ModuleConfig::default(),
            &ShipConfig::default(),
            &ImpactConfig::default(),
        )
        .into_iter()
        .nth(line)
        .unwrap()
    }

    #[test]
    fn stats_follow_the_modules() {
        let ram = option(&light(), SpineSlot::Bow, Some(Module::Bow(Bow::Ram)));
        assert_eq!(stat(&ram.spine, "BOW TAKES").value, "×0.25");
        let large = option(&light(), SpineSlot::Core, Some(Module::Core(Core::Large)));
        let power = stat(&large.spine, "POWER");
        assert!(!power.applies, "nothing fitted draws power");
        let vectored = Some(Module::Engine(Engine::Vectored));
        let vectored = option(&large.spine, SpineSlot::SternEngine, vectored);
        let power = stat(&vectored.spine, "POWER");
        assert!(power.applies);
        assert_eq!(power.value, "6 / 18");
    }

    /// The stock fittings' bars end within their scales.
    #[test]
    fn stat_bars_stay_on_their_scales() {
        for stock in [
            StockFitting::Light,
            StockFitting::Medium,
            StockFitting::Heavy,
        ] {
            for caption in STAT_CAPTIONS {
                let stat = stat(stock.fitting().spine(), caption);
                assert!(
                    (0.0..=1.0).contains(&stat.share),
                    "{stock:?}: {caption} {} at {}",
                    stat.value,
                    stat.share
                );
            }
        }
    }
}
