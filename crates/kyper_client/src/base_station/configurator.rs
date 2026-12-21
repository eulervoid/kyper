//! The ship configurator of the base station (`docs/PLAN.md` §11.4): a list along the
//! spine, bow to stern, where each row steps through the modules that fit its connector,
//! with what the ship comes out to and a preview of it.
//!
//! A ship flies the free fitting or one of the player's own modules (`LoadoutFitting`). Each
//! column fits a [`FittingDraft`]: the free fitting, or a [`Spine`] that may not be a
//! valid [`Fitting`] while it is being changed (no engine yet, over the power budget), and
//! whose modules the stash may not hold yet (they can be bought). Whenever it can fly, it
//! goes into the profile's loadout (by request, once joined), so the profile keeps the
//! fitting picked last; Launch and Ready wait for every draft to fly.

use bevy::{
    app::Propagate,
    camera::{ImageRenderTarget, RenderTarget, ScalingMode, visibility::RenderLayers},
    input_focus::{FocusCause, InputFocus},
    prelude::*,
    render::render_resource::TextureFormat,
};
use bevy::{ui::InteractionDisabled, ui_widgets::Activate};
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Profile, Stash, module_price};
use kyper_sim::fitting::{Bow, Core, Engine, FittingError, Jets, Segment, Spine};
use kyper_sim::prelude::*;
use kyper_sim::ship_stats::ModuleConfig;
use lightyear::prelude::MessageSender;

use super::{LocalProfiles, ServerProfile, request, shown_profiles};
use crate::camera::PlayerView;
use crate::render::LOCAL_SHIP_COLOR;
use crate::ship_model::{ShipModelAssets, insert_ship_model};
use crate::ui::{self, GAP, PAPER, Step, TAN, TEXT, UiFont};
use crate::{GameState, net};

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<SpineDrafts>()
        .init_resource::<SpineFocus>()
        .init_resource::<PreviewMaterials>()
        .add_systems(OnEnter(GameState::BaseStation), clear_drafts)
        .add_systems(
            Update,
            (
                start_drafts,
                rebuild_spine_rows.before(ui::focus_default_item),
                show_spine_values,
                show_fitting_stats,
                show_buy_missing_button,
                rebuild_previews,
            )
                .chain()
                .after(super::receive_own_profile)
                .run_if(in_state(GameState::BaseStation)),
        );
}

/// What each column is fitting, by column. Starts from the loadout's fitting once the
/// column's profile is there.
#[derive(Resource, Default)]
pub(super) struct SpineDrafts(Vec<FittingDraft>);

impl SpineDrafts {
    /// Column `player`'s draft as a loadout's fitting, if it can fly from `stash`.
    pub(super) fn loadout_fitting(&self, player: usize, stash: &Stash) -> Option<LoadoutFitting> {
        self.0.get(player)?.loadout_fitting(stash).ok()
    }

    /// Whether every column of `profiles` has a draft, and all can fly: what launching
    /// needs.
    pub(super) fn all_fly(&self, profiles: &[&Profile]) -> bool {
        self.0.len() >= profiles.len()
            && self
                .0
                .iter()
                .zip(profiles)
                .all(|(draft, profile)| draft.loadout_fitting(&profile.stash).is_ok())
    }
}

/// Whether a column flies the free fitting or its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FittingChoice {
    Free,
    Own,
}

/// What a column is fitting: its choice, and its own spine, kept while the free fitting is
/// picked.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FittingDraft {
    choice: FittingChoice,
    own: Spine,
}

/// Why a draft can't fly.
#[derive(Debug, Clone, PartialEq)]
enum DraftProblem {
    Invalid(FittingError),
    /// Modules the stash lacks, one entry each.
    Missing(Vec<Module>),
}

impl FittingDraft {
    fn of(fitting: &LoadoutFitting) -> Self {
        match fitting {
            LoadoutFitting::Free => Self {
                choice: FittingChoice::Free,
                own: Fitting::default().spine().clone(),
            },
            LoadoutFitting::Owned(fitting) => Self {
                choice: FittingChoice::Own,
                own: fitting.spine().clone(),
            },
        }
    }

    /// What the ship would be built from.
    fn spine(&self) -> Spine {
        match self.choice {
            FittingChoice::Free => Fitting::default().spine().clone(),
            FittingChoice::Own => self.own.clone(),
        }
    }

    fn loadout_fitting(&self, stash: &Stash) -> Result<LoadoutFitting, DraftProblem> {
        match self.choice {
            FittingChoice::Free => Ok(LoadoutFitting::Free),
            FittingChoice::Own => {
                let fitting = Fitting::new(self.own.clone()).map_err(DraftProblem::Invalid)?;
                let missing = stash.missing_modules(&self.own.modules());
                if missing.is_empty() {
                    Ok(LoadoutFitting::Owned(fitting))
                } else {
                    Err(DraftProblem::Missing(missing))
                }
            }
        }
    }

    /// Own modules to buy before it flies: none while it is free.
    fn missing(&self, stash: &Stash) -> Vec<Module> {
        match self.choice {
            FittingChoice::Free => Vec::new(),
            FittingChoice::Own => stash.missing_modules(&self.own.modules()),
        }
    }
}

/// A row of the configurator: the choice between the free fitting and the column's own,
/// then (for its own) the places along the spine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConfiguratorRow {
    Choice,
    Spine(SpineSlot),
}

fn configurator_rows(draft: &FittingDraft) -> Vec<ConfiguratorRow> {
    let spine_rows = match draft.choice {
        FittingChoice::Free => Vec::new(),
        FittingChoice::Own => spine_slots(&draft.own),
    };
    [ConfiguratorRow::Choice]
        .into_iter()
        .chain(spine_rows.into_iter().map(ConfiguratorRow::Spine))
        .collect()
}

/// The row to focus once the rows are rebuilt after a step: column and row.
#[derive(Resource, Default)]
struct SpineFocus(Option<(usize, ConfiguratorRow)>);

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

/// A row of the configurator: a place along the spine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpineSlot {
    Bow,
    /// The jets on the bow's flanks.
    BowJets,
    /// A frame segment or cargo pod; stepping to none takes it out.
    Segment(SegmentSlot),
    /// The engine connectors on a frame's flanks, fitted alike.
    FlankEngines(SegmentSlot),
    /// Where a new segment goes, next to the core, while the core allows another.
    NewSegment(Section),
    Core,
    SternEngine,
    /// The jets on the stern's flanks.
    SternJets,
}

/// What a segment row steps through; `None` is no segment.
const SEGMENT_CHOICES: [Option<SegmentKind>; 3] =
    [None, Some(SegmentKind::Frame), Some(SegmentKind::CargoPod)];

/// What an engine connector steps through.
const ENGINE_CHOICES: [Option<Engine>; 4] = [
    None,
    Some(Engine::Small),
    Some(Engine::Large),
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

/// The rows for `spine`, bow to stern.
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
    slots.extend([SpineSlot::SternEngine, SpineSlot::SternJets]);
    slots
}

/// The choice `by` steps from `current` in `choices`, wrapping round.
fn cycle<T: Copy + PartialEq>(choices: &[T], current: T, by: i32) -> T {
    let index = choices
        .iter()
        .position(|&choice| choice == current)
        .unwrap_or(0) as i32;
    choices[(index + by).rem_euclid(choices.len() as i32) as usize]
}

/// `spine` with `slot` stepped `by`, and the slot to focus after (a segment row moves when
/// a segment goes in or out).
fn stepped_spine(spine: &Spine, slot: SpineSlot, by: i32) -> (Spine, SpineSlot) {
    let mut spine = spine.clone();
    let focus = match slot {
        SpineSlot::Bow => {
            spine.bow = cycle(&Bow::ALL, spine.bow, by);
            slot
        }
        SpineSlot::BowJets => {
            spine.bow_jets = cycle(&Jets::ALL, spine.bow_jets, by);
            slot
        }
        SpineSlot::SternJets => {
            spine.stern.jets = cycle(&Jets::ALL, spine.stern.jets, by);
            slot
        }
        SpineSlot::Segment(segment_slot @ SegmentSlot { section, index }) => {
            let segments = section.segments_mut(&mut spine);
            let Some(segment) = segments.get_mut(index) else {
                return (spine, slot);
            };
            let current = Some(SegmentKind::of(segment));
            match cycle(&SEGMENT_CHOICES, current, by) {
                Some(kind) => {
                    if Some(kind) != current {
                        *segment = kind.segment();
                    }
                    slot
                }
                None => {
                    segments.remove(index);
                    if index < segments.len() {
                        SpineSlot::Segment(segment_slot)
                    } else {
                        SpineSlot::NewSegment(section)
                    }
                }
            }
        }
        SpineSlot::FlankEngines(SegmentSlot { section, index }) => {
            if let Some(Segment::Frame { left, right }) =
                section.segments_mut(&mut spine).get_mut(index)
            {
                let engine = cycle(&ENGINE_CHOICES, *left, by);
                (*left, *right) = (engine, engine);
            }
            slot
        }
        SpineSlot::NewSegment(section) => match cycle(&SEGMENT_CHOICES, None, by) {
            Some(kind) => {
                let index = section.new_index(&spine);
                section
                    .segments_mut(&mut spine)
                    .insert(index, kind.segment());
                SpineSlot::Segment(SegmentSlot { section, index })
            }
            None => slot,
        },
        SpineSlot::Core => {
            spine.core = cycle(&Core::ALL, spine.core, by);
            slot
        }
        SpineSlot::SternEngine => {
            spine.stern.engine = cycle(&ENGINE_CHOICES, spine.stern.engine, by);
            slot
        }
    };
    (spine, focus)
}

fn row_caption(row: ConfiguratorRow) -> &'static str {
    let slot = match row {
        ConfiguratorRow::Choice => return "FITTING",
        ConfiguratorRow::Spine(slot) => slot,
    };
    match slot {
        SpineSlot::Bow => "BOW",
        SpineSlot::BowJets => "  JETS",
        SpineSlot::Segment(_) => "SEGMENT",
        SpineSlot::FlankEngines(_) => "  FLANKS",
        SpineSlot::NewSegment(_) => "+ SEGMENT",
        SpineSlot::Core => "CORE",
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
        SpineSlot::SternEngine => engine_name(spine.stern.engine).into(),
        SpineSlot::BowJets => jets_name(spine.bow_jets).into(),
        SpineSlot::SternJets => jets_name(spine.stern.jets).into(),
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
        Some(Engine::Vectored) => "VECTORED",
    }
}

/// The rows of column `player`'s configurator, rebuilt when they change.
#[derive(Component)]
struct ConfiguratorRows {
    player: usize,
    rows: Vec<ConfiguratorRow>,
}

/// A configurator row of column `player`.
#[derive(Component, Debug, Clone, Copy)]
struct ConfiguratorStepper {
    player: usize,
    row: ConfiguratorRow,
}

/// Shows a configurator row's value.
#[derive(Component, Debug, Clone, Copy)]
struct ConfiguratorValue {
    player: usize,
    row: ConfiguratorRow,
}

/// Buys the modules column `player`'s own fitting lacks.
#[derive(Component)]
struct BuyMissingButton(usize);

/// What column `player`'s draft comes out to.
#[derive(Component)]
struct FittingStats(usize);

/// Why column `player`'s draft can't be launched, if it can't.
#[derive(Component)]
struct FittingProblem(usize);

/// The model of column `player`'s draft, as last built.
#[derive(Component)]
struct FittingPreview {
    player: usize,
    shown: Option<Spine>,
}

const STEPPER_VALUE_WIDTH: f32 = 88.0;

/// The ship part of column `player`: the rows along the spine, the preview beside them
/// (rendered into `preview`), the stats below.
pub(super) fn spawn_configurator(
    column: &mut ChildSpawnerCommands,
    font: &UiFont,
    player: usize,
    preview: Handle<Image>,
) {
    column.spawn(font.label("Ship"));
    column
        .spawn(Node {
            column_gap: px(GAP),
            ..default()
        })
        .with_children(|ship| {
            ship.spawn(Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                ..default()
            })
            .with_children(|spine| {
                spine.spawn((
                    ConfiguratorRows {
                        player,
                        rows: Vec::new(),
                    },
                    Node {
                        flex_direction: FlexDirection::Column,
                        ..default()
                    },
                ));
            });
            ship.spawn((
                ImageNode::new(preview),
                Node {
                    width: px(PREVIEW_SIZE.x),
                    height: px(PREVIEW_SIZE.y),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
        });
    column.spawn((FittingStats(player), font.text("", TEXT, PAPER)));
    column.spawn((FittingProblem(player), font.text("", TEXT, TAN)));
    column
        .spawn((
            BuyMissingButton(player),
            ui::menu_button(font, "Buy missing modules"),
        ))
        .observe(buy_missing);
}

fn clear_drafts(mut drafts: ResMut<SpineDrafts>, mut focus: ResMut<SpineFocus>) {
    drafts.0.clear();
    focus.0 = None;
}

/// Each column's draft starts from its loadout's fitting, once its profile is there.
fn start_drafts(
    session: Res<net::Session>,
    profiles: Res<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    mut drafts: ResMut<SpineDrafts>,
) {
    let shown = shown_profiles(*session, &profiles, &server_profiles);
    for profile in shown.iter().skip(drafts.0.len()) {
        drafts.0.push(FittingDraft::of(&profile.loadout.fitting));
    }
}

/// Respawns a column's rows when they change, and keeps the focus on the row stepped (or
/// the one in its place).
fn rebuild_spine_rows(
    mut commands: Commands,
    font: Res<UiFont>,
    drafts: Res<SpineDrafts>,
    mut pending_focus: ResMut<SpineFocus>,
    mut focus: ResMut<InputFocus>,
    mut containers: Query<(Entity, &mut ConfiguratorRows)>,
    steppers: Query<&ConfiguratorStepper>,
) {
    let font = &*font;
    let pending = pending_focus.0.take();
    for (container, mut shown) in &mut containers {
        let player = shown.player;
        let Some(draft) = drafts.0.get(player) else {
            continue;
        };
        let rows = configurator_rows(draft);
        if rows == shown.rows {
            continue;
        }
        let focused = focus
            .get()
            .and_then(|entity| steppers.get(entity).ok())
            .filter(|stepper| stepper.player == player);
        let wanted = match pending {
            Some((focus_player, row)) if focus_player == player => Some(row),
            _ => focused.map(|stepper| stepper.row),
        };
        // The row to focus: the one wanted, or the one at its old place.
        let focus_index = wanted.map(|wanted| {
            rows.iter()
                .position(|&row| row == wanted)
                .unwrap_or_else(|| {
                    let old_index = shown.rows.iter().position(|&row| row == wanted);
                    old_index.unwrap_or(0).min(rows.len() - 1)
                })
        });
        commands.entity(container).despawn_related::<Children>();
        commands.entity(container).with_children(|parent| {
            for (index, &row) in rows.iter().enumerate() {
                let stepper = ui::spawn_stepper_row(
                    parent,
                    font,
                    row_caption(row),
                    ConfiguratorValue { player, row },
                    STEPPER_VALUE_WIDTH,
                )
                .insert(ConfiguratorStepper { player, row })
                .observe(step_configurator)
                .id();
                if focus_index == Some(index) {
                    focus.set(stepper, FocusCause::Navigated);
                }
            }
        });
        shown.rows = rows;
    }
}

fn step_configurator(
    step: On<Step>,
    steppers: Query<&ConfiguratorStepper>,
    session: Res<net::Session>,
    mut drafts: ResMut<SpineDrafts>,
    mut pending_focus: ResMut<SpineFocus>,
    mut profiles: ResMut<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    mut senders: Query<&mut MessageSender<ProfileRequest>>,
) {
    let Ok(stepper) = steppers.get(step.entity) else {
        return;
    };
    let player = stepper.player;
    let Some(draft) = drafts.0.get_mut(player) else {
        return;
    };
    match stepper.row {
        ConfiguratorRow::Choice => {
            let choices = [FittingChoice::Free, FittingChoice::Own];
            draft.choice = cycle(&choices, draft.choice, step.by);
        }
        ConfiguratorRow::Spine(slot) => {
            let (spine, focus) = stepped_spine(&draft.own, slot, step.by);
            draft.own = spine;
            pending_focus.0 = Some((player, ConfiguratorRow::Spine(focus)));
        }
    }
    let draft = draft.clone();
    match *session {
        net::Session::Local => {
            let profile = &mut profiles.0[player].profile;
            if let Ok(fitting) = draft.loadout_fitting(&profile.stash) {
                profile.loadout.fitting = fitting;
            }
        }
        net::Session::Join { client } => {
            if let Ok(ServerProfile(profile)) = server_profiles.get(client)
                && let Ok(fitting) = draft.loadout_fitting(&profile.stash)
            {
                let loadout = Loadout {
                    fitting,
                    ..profile.loadout.clone()
                };
                request(&mut senders, client, ProfileRequest::SetLoadout(loadout));
            }
        }
    }
}

/// Buys what the column's own fitting lacks, and picks it once it flies.
fn buy_missing(
    activate: On<Activate>,
    buttons: Query<&BuyMissingButton>,
    session: Res<net::Session>,
    drafts: Res<SpineDrafts>,
    mut profiles: ResMut<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    mut senders: Query<&mut MessageSender<ProfileRequest>>,
) {
    let Ok(BuyMissingButton(player)) = buttons.get(activate.entity) else {
        return;
    };
    let Some(draft) = drafts.0.get(*player) else {
        return;
    };
    let owned = Fitting::new(draft.own.clone()).map(LoadoutFitting::Owned);
    match *session {
        net::Session::Local => {
            let profile = &mut profiles.0[*player].profile;
            let missing = draft.missing(&profile.stash);
            if profile.stash.buy_modules(&missing)
                && let Ok(fitting) = owned
            {
                profile.loadout.fitting = fitting;
            }
        }
        net::Session::Join { client } => {
            let Ok(ServerProfile(profile)) = server_profiles.get(client) else {
                return;
            };
            let missing = draft.missing(&profile.stash);
            request(&mut senders, client, ProfileRequest::BuyModules(missing));
            // The server takes requests in order: this one sees the modules bought.
            if let Ok(fitting) = owned {
                let loadout = Loadout {
                    fitting,
                    ..profile.loadout.clone()
                };
                request(&mut senders, client, ProfileRequest::SetLoadout(loadout));
            }
        }
    }
}

fn show_spine_values(drafts: Res<SpineDrafts>, mut values: Query<(&ConfiguratorValue, &mut Text)>) {
    for (value, mut text) in &mut values {
        let Some(draft) = drafts.0.get(value.player) else {
            continue;
        };
        let shown = match value.row {
            ConfiguratorRow::Choice => match draft.choice {
                FittingChoice::Free => "FREE".into(),
                FittingChoice::Own => "OWN".into(),
            },
            ConfiguratorRow::Spine(slot) => slot_value(&draft.own, slot),
        };
        if text.0 != shown {
            text.0 = shown;
        }
    }
}

fn show_fitting_stats(
    session: Res<net::Session>,
    profiles: Res<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    drafts: Res<SpineDrafts>,
    modules: Res<ModuleConfig>,
    ship_config: Res<ShipConfig>,
    impact: Res<ImpactConfig>,
    mut stats_texts: Query<(&FittingStats, &mut Text), Without<FittingProblem>>,
    mut problems: Query<(&FittingProblem, &mut Text), Without<FittingStats>>,
) {
    let shown_profiles = shown_profiles(*session, &profiles, &server_profiles);
    for (stats_text, mut text) in &mut stats_texts {
        let Some(draft) = drafts.0.get(stats_text.0) else {
            continue;
        };
        let shown = stats_listing(&draft.spine(), &modules, &ship_config, &impact);
        if text.0 != shown {
            text.0 = shown;
        }
    }
    for (problem, mut text) in &mut problems {
        let (Some(draft), Some(profile)) = (drafts.0.get(problem.0), shown_profiles.get(problem.0))
        else {
            continue;
        };
        let shown = match draft.loadout_fitting(&profile.stash) {
            Ok(_) => String::new(),
            Err(problem) => problem_text(problem),
        };
        if text.0 != shown {
            text.0 = shown;
        }
    }
}

/// What a ship built from `spine` comes out to, a line per number.
fn stats_listing(
    spine: &Spine,
    modules: &ModuleConfig,
    ship_config: &ShipConfig,
    impact: &ImpactConfig,
) -> String {
    let stats = ShipStats::of_spine(spine, modules);
    let bow = impact.bow_impact(spine.bow);
    let lines = [
        ("MASS", format!("{:.1} KG", stats.mass)),
        ("ACCELERATION", format!("{:.0} M/S²", stats.acceleration())),
        (
            "TURN RATE",
            format!("{:.0} °/S", stats.top_turn_rate(ship_config).to_degrees()),
        ),
        (
            "THRUST",
            format!(
                "{:.0}/{:.0}/{:.0} N",
                stats.forward.force, stats.reverse.force, stats.strafe.force
            ),
        ),
        (
            "HOLD",
            format!("{:.2} KG", stats.hold_capacity_grams as f32 / 1000.0),
        ),
        // Canister mounts: on the cargo pods' flanks and the frames' without an engine.
        ("CANISTERS", stats.canister_mounts.len().to_string()),
        (
            "POWER",
            format!("{} / {}", spine.power_draw(), spine.core.power_budget()),
        ),
        // Of the impact damage, when the bow hits head on.
        ("BOW TAKES", format!("×{}", bow.taken)),
        ("BOW DEALS", format!("×{}", bow.dealt)),
    ];
    lines
        .map(|(caption, value)| format!("{caption:<14}{value:>14}"))
        .join("\n")
}

fn problem_text(problem: DraftProblem) -> String {
    match problem {
        DraftProblem::Invalid(FittingError::NoEngine) => "NO ENGINE: FIT ONE TO LAUNCH".into(),
        DraftProblem::Invalid(FittingError::OverPowerBudget { draw, budget }) => {
            format!("THE ENGINES DRAW {draw} POWER, THE CORE SUPPLIES {budget}")
        }
        DraftProblem::Invalid(FittingError::TooLong { segments, max }) => {
            format!("{segments} SEGMENTS, THE CORE ALLOWS {max}")
        }
        DraftProblem::Missing(missing) => format!("NOT IN THE STASH: {}", module_list(&missing)),
    }
}

/// `modules` by name, with their counts: `2 × FRAME, LARGE ENGINE`.
fn module_list(modules: &[Module]) -> String {
    Module::ALL
        .into_iter()
        .filter_map(|module| {
            let count = modules.iter().filter(|&&listed| listed == module).count();
            match count {
                0 => None,
                1 => Some(ui::module_name(module).to_string()),
                _ => Some(format!("{count} × {}", ui::module_name(module))),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Reads what buying the missing modules costs, and works while there are some and the
/// credits are enough.
fn show_buy_missing_button(
    mut commands: Commands,
    session: Res<net::Session>,
    profiles: Res<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    drafts: Res<SpineDrafts>,
    buttons: Query<(
        Entity,
        &BuyMissingButton,
        &Children,
        Has<InteractionDisabled>,
    )>,
    mut texts: Query<&mut Text>,
) {
    let shown = shown_profiles(*session, &profiles, &server_profiles);
    for (button, &BuyMissingButton(player), children, disabled) in &buttons {
        let (Some(draft), Some(profile)) = (drafts.0.get(player), shown.get(player)) else {
            continue;
        };
        let missing = draft.missing(&profile.stash);
        let cost: u64 = missing.iter().map(|&module| module_price(module)).sum();
        let caption = match missing.len() {
            0 => "BUY MISSING MODULES".to_string(),
            _ => format!("BUY MISSING MODULES {cost}"),
        };
        for child in children {
            if let Ok(mut text) = texts.get_mut(*child)
                && text.0 != caption
            {
                text.0 = caption.clone();
            }
        }
        let enabled = !missing.is_empty() && cost <= profile.stash.credits();
        super::enable(&mut commands, button, disabled, enabled);
    }
}

/// The preview's image size in pixels, and how many metres it shows top to bottom: the
/// longest ship the basic core allows fits.
const PREVIEW_SIZE: UVec2 = UVec2::new(99, 231);
const PREVIEW_VIEW_HEIGHT: f32 = 7.0;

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

/// A camera, a light and a model root for column `player`'s preview, on the column's own
/// render layer, until the base station closes. Returns the image it renders into.
pub(super) fn spawn_preview(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    player: usize,
) -> Handle<Image> {
    let image = images.add(Image::new_target_texture(
        PREVIEW_SIZE.x,
        PREVIEW_SIZE.y,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    let layer = RenderLayers::layer(PlayerView::preview_layer(player));
    commands.spawn((
        Name::new("Fitting preview camera"),
        Camera3d::default(),
        Camera {
            // Before the screen's camera, which shows the image in the UI.
            order: -1 - player as isize,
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
        FittingPreview {
            player,
            shown: None,
        },
        Transform::from_translation(PREVIEW_ORIGIN),
        Visibility::default(),
        Propagate(layer),
        DespawnOnExit(GameState::BaseStation),
    ));
    image
}

/// Rebuilds a preview's model when its draft (or the module numbers) change, centred.
fn rebuild_previews(
    mut commands: Commands,
    drafts: Res<SpineDrafts>,
    modules: Res<ModuleConfig>,
    materials: Res<PreviewMaterials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut previews: Query<(Entity, &mut FittingPreview)>,
) {
    for (root, mut preview) in &mut previews {
        let Some(draft) = drafts.0.get(preview.player) else {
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

    #[test]
    fn rows_follow_the_spine() {
        let heavy = StockFitting::Heavy.fitting().spine().clone();
        let fore = |index| SegmentSlot {
            section: Section::Fore,
            index,
        };
        let aft = |index| SegmentSlot {
            section: Section::Aft,
            index,
        };
        // Four segments: the core allows no more, so there is no row to add one.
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
                SpineSlot::SternEngine,
                SpineSlot::SternJets,
            ]
        );
    }

    #[test]
    fn segments_go_in_next_to_the_core_and_come_out() {
        let (spine, focus) = stepped_spine(&light(), SpineSlot::NewSegment(Section::Aft), 1);
        let first_aft = SegmentSlot {
            section: Section::Aft,
            index: 0,
        };
        assert_eq!(spine.aft, vec![Segment::frame(None)]);
        assert_eq!(focus, SpineSlot::Segment(first_aft));

        let (spine, _) = stepped_spine(&spine, SpineSlot::NewSegment(Section::Aft), -1);
        assert_eq!(spine.aft, vec![Segment::CargoPod, Segment::frame(None)]);

        // Stepping a segment past cargo pod takes it out.
        let (spine, focus) = stepped_spine(&spine, SpineSlot::Segment(first_aft), 1);
        assert_eq!(spine.aft, vec![Segment::frame(None)]);
        assert_eq!(
            focus,
            SpineSlot::Segment(first_aft),
            "the next one moved up"
        );
        let (spine, focus) = stepped_spine(&spine, SpineSlot::Segment(first_aft), -1);
        assert_eq!(spine.aft, vec![]);
        assert_eq!(focus, SpineSlot::NewSegment(Section::Aft));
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
        let flanks = SpineSlot::FlankEngines(SegmentSlot {
            section: Section::Fore,
            index: 0,
        });
        assert_eq!(slot_value(&spine, flanks), "SMALL/NONE");
        let (spine, _) = stepped_spine(&spine, flanks, 1);
        assert_eq!(spine.fore, vec![Segment::frame(Some(Engine::Large))]);
        assert_eq!(slot_value(&spine, flanks), "LARGE ×2");
    }

    #[test]
    fn an_own_fitting_flies_once_the_stash_holds_its_modules() {
        let mut draft = FittingDraft::of(&LoadoutFitting::Free);
        let mut stash = Stash::default();
        assert_eq!(draft.loadout_fitting(&stash), Ok(LoadoutFitting::Free));
        assert!(configurator_rows(&draft) == [ConfiguratorRow::Choice]);

        draft.choice = FittingChoice::Own;
        let medium = Fitting::default();
        let modules = medium.spine().modules();
        assert_eq!(
            draft.loadout_fitting(&stash),
            Err(DraftProblem::Missing(modules.clone()))
        );
        assert_eq!(draft.missing(&stash), modules);
        stash.put(&Gear {
            modules,
            ..Gear::default()
        });
        assert_eq!(
            draft.loadout_fitting(&stash),
            Ok(LoadoutFitting::Owned(medium))
        );
    }

    /// Every step gives a spine, valid or not; the stats show for both.
    #[test]
    fn an_invalid_draft_still_has_stats() {
        // Large, vectored, none.
        let (spine, _) = stepped_spine(&light(), SpineSlot::SternEngine, 2);
        assert_eq!(spine.stern.engine, None);
        assert_eq!(Fitting::new(spine.clone()), Err(FittingError::NoEngine));
        let listing = stats_listing(
            &spine,
            &ModuleConfig::default(),
            &ShipConfig::default(),
            &ImpactConfig::default(),
        );
        assert!(listing.contains("POWER"), "{listing}");
    }

    /// Each jet mount has a row of its own, next to its module, and steps to strong jets.
    #[test]
    fn the_jet_mounts_step_on_their_own() {
        let slots = spine_slots(&light());
        assert_eq!(slots[..2], [SpineSlot::Bow, SpineSlot::BowJets]);
        assert_eq!(
            slots[slots.len() - 2..],
            [SpineSlot::SternEngine, SpineSlot::SternJets]
        );
        let (spine, _) = stepped_spine(&light(), SpineSlot::SternJets, 1);
        assert_eq!(
            (spine.bow_jets, spine.stern.jets),
            (Jets::Basic, Jets::Strong)
        );
        assert_eq!(slot_value(&spine, SpineSlot::SternJets), "STRONG");
        assert!(spine.modules().contains(&Module::Jets(Jets::Strong)));
    }

    /// The bow row steps between the kinds, and a ram bow is a module to own like the rest.
    #[test]
    fn the_bow_steps_to_a_ram_bow_to_buy() {
        let (spine, focus) = stepped_spine(&light(), SpineSlot::Bow, 1);
        assert_eq!(spine.bow, Bow::Ram);
        assert_eq!(focus, SpineSlot::Bow);
        assert_eq!(slot_value(&spine, SpineSlot::Bow), "RAM");
        assert_eq!(spine.modules()[0], Module::Bow(Bow::Ram));
        let draft = FittingDraft {
            choice: FittingChoice::Own,
            own: spine.clone(),
        };
        let mut stash = Stash::default();
        stash.put(&Gear {
            modules: light().modules(),
            ..Gear::default()
        });
        assert_eq!(draft.missing(&stash), vec![Module::Bow(Bow::Ram)]);
        let listing = stats_listing(
            &spine,
            &ModuleConfig::default(),
            &ShipConfig::default(),
            &ImpactConfig::default(),
        );
        assert!(listing.contains("×0.25"), "{listing}");
    }

    /// The core row steps to the large core, which supplies more power, to buy like the rest.
    #[test]
    fn the_core_steps_to_a_large_core_to_buy() {
        let (spine, focus) = stepped_spine(&light(), SpineSlot::Core, 1);
        assert_eq!(spine.core, Core::Large);
        assert_eq!(focus, SpineSlot::Core);
        assert_eq!(slot_value(&spine, SpineSlot::Core), "LARGE");
        let draft = FittingDraft {
            choice: FittingChoice::Own,
            own: spine.clone(),
        };
        let mut stash = Stash::default();
        stash.put(&Gear {
            modules: light().modules(),
            ..Gear::default()
        });
        assert_eq!(draft.missing(&stash), vec![Module::Core(Core::Large)]);
        let listing = stats_listing(
            &spine,
            &ModuleConfig::default(),
            &ShipConfig::default(),
            &ImpactConfig::default(),
        );
        assert!(listing.contains("4 / 16"), "{listing}");
    }
}
