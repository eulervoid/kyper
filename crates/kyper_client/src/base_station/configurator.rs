//! The ship configurator of the base station (`docs/PLAN.md` §11.4): a list along the
//! spine, bow to stern, where each row steps through the modules that fit its connector,
//! with what the ship comes out to and a preview of it.
//!
//! Each column fits a draft [`Spine`] ([`SpineDrafts`]), which may not be a valid
//! [`Fitting`] while it is being changed (no engine yet, over the power budget). Whenever
//! it is valid, it goes into the profile's loadout (by request, once joined), so the profile
//! keeps the fitting picked last; Launch and Ready wait for every draft to be valid.

use bevy::{
    app::Propagate,
    camera::{ImageRenderTarget, RenderTarget, ScalingMode, visibility::RenderLayers},
    input_focus::{FocusCause, InputFocus},
    prelude::*,
    render::render_resource::TextureFormat,
};
use kyper_net::protocol::ProfileRequest;
use kyper_sim::fitting::{Core, Engine, FittingError, Segment, Spine};
use kyper_sim::prelude::*;
use kyper_sim::ship_stats::ModuleConfig;
use lightyear::prelude::MessageSender;

use super::{LocalProfiles, ServerProfile, request, shown_profiles};
use crate::camera::PlayerView;
use crate::render::LOCAL_SHIP_COLOR;
use crate::ship_model::{ShipModelAssets, insert_ship_model};
use crate::ui::{self, DIM, GAP, PAPER, Step, TAN, TEXT, UiFont};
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
                rebuild_previews,
            )
                .chain()
                .after(super::receive_own_profile)
                .run_if(in_state(GameState::BaseStation)),
        );
}

/// The spine each column is fitting, by column; may not be a valid fitting yet. Starts from
/// the loadout's fitting once the column's profile is there.
#[derive(Resource, Default)]
pub(super) struct SpineDrafts(Vec<Spine>);

impl SpineDrafts {
    /// Column `player`'s draft, if it is a valid fitting.
    pub(super) fn fitting(&self, player: usize) -> Option<Fitting> {
        Fitting::new(self.0.get(player)?.clone()).ok()
    }

    /// Whether every column has a draft, all valid: what launching needs.
    pub(super) fn all_valid(&self, columns: usize) -> bool {
        self.0.len() >= columns
            && self.0[..columns]
                .iter()
                .all(|spine| Fitting::new(spine.clone()).is_ok())
    }
}

/// The row to focus once the rows are rebuilt after a step: column and slot.
#[derive(Resource, Default)]
struct SpineFocus(Option<(usize, SpineSlot)>);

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

/// A row of the configurator: a place along the spine. The bow comes in one kind, so it
/// has no row to step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpineSlot {
    /// A frame segment or cargo pod; stepping to none takes it out.
    Segment(SegmentSlot),
    /// The engine connectors on a frame's flanks, fitted alike.
    FlankEngines(SegmentSlot),
    /// Where a new segment goes, next to the core, while the core allows another.
    NewSegment(Section),
    Core,
    SternEngine,
}

/// What a segment row steps through; `None` is no segment.
const SEGMENT_CHOICES: [Option<SegmentKind>; 3] =
    [None, Some(SegmentKind::Frame), Some(SegmentKind::CargoPod)];

/// What an engine connector steps through.
const ENGINE_CHOICES: [Option<Engine>; 3] = [None, Some(Engine::Small), Some(Engine::Large)];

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
    let mut slots: Vec<SpineSlot> = segment_slots(Section::Fore).collect();
    slots.extend(room.then_some(SpineSlot::NewSegment(Section::Fore)));
    slots.push(SpineSlot::Core);
    slots.extend(room.then_some(SpineSlot::NewSegment(Section::Aft)));
    slots.extend(segment_slots(Section::Aft));
    slots.push(SpineSlot::SternEngine);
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

fn slot_caption(slot: SpineSlot) -> &'static str {
    match slot {
        SpineSlot::Segment(_) => "SEGMENT",
        SpineSlot::FlankEngines(_) => "  FLANKS",
        SpineSlot::NewSegment(_) => "+ SEGMENT",
        SpineSlot::Core => "CORE",
        SpineSlot::SternEngine => "STERN ENGINE",
    }
}

fn slot_value(spine: &Spine, slot: SpineSlot) -> String {
    let segment = |SegmentSlot { section, index }| section.segments(spine).get(index);
    match slot {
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
        },
        SpineSlot::SternEngine => engine_name(spine.stern.engine).into(),
    }
}

fn engine_name(engine: Option<Engine>) -> &'static str {
    match engine {
        None => "NONE",
        Some(Engine::Small) => "SMALL",
        Some(Engine::Large) => "LARGE",
    }
}

/// The rows of column `player`'s spine, rebuilt when its slots change.
#[derive(Component)]
pub(super) struct SpineRows {
    player: usize,
    slots: Vec<SpineSlot>,
}

/// A configurator row of column `player`.
#[derive(Component, Debug, Clone, Copy)]
struct SpineRow {
    player: usize,
    slot: SpineSlot,
}

/// Shows a configurator row's value.
#[derive(Component, Debug, Clone, Copy)]
struct SpineValue {
    player: usize,
    slot: SpineSlot,
}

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
                // The bow has one kind: a row to read, not to step.
                spine
                    .spawn(Node {
                        padding: UiRect::axes(px(GAP / 2.0), px(3)),
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    })
                    .with_children(|bow| {
                        bow.spawn(font.text("BOW", TEXT, DIM));
                        bow.spawn((
                            font.text("STANDARD", TEXT, DIM),
                            TextLayout::justify(Justify::Center),
                            Node {
                                width: px(STEPPER_VALUE_WIDTH + GAP * 2.0),
                                ..default()
                            },
                        ));
                    });
                spine.spawn((
                    SpineRows {
                        player,
                        slots: Vec::new(),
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
        drafts.0.push(profile.loadout.fitting.spine().clone());
    }
}

/// Respawns a column's rows when its slots change, and keeps the focus on the row stepped
/// (or the one in its place).
fn rebuild_spine_rows(
    mut commands: Commands,
    font: Res<UiFont>,
    drafts: Res<SpineDrafts>,
    mut pending_focus: ResMut<SpineFocus>,
    mut focus: ResMut<InputFocus>,
    mut containers: Query<(Entity, &mut SpineRows)>,
    rows: Query<&SpineRow>,
) {
    let font = &*font;
    let pending = pending_focus.0.take();
    for (container, mut spine_rows) in &mut containers {
        let Some(spine) = drafts.0.get(spine_rows.player) else {
            continue;
        };
        let slots = spine_slots(spine);
        if slots == spine_rows.slots {
            continue;
        }
        let player = spine_rows.player;
        let focused_row = focus
            .get()
            .and_then(|entity| rows.get(entity).ok())
            .filter(|row| row.player == player);
        let wanted = match pending {
            Some((focus_player, slot)) if focus_player == player => Some(slot),
            _ => focused_row.map(|row| row.slot),
        };
        // The row to focus: the one wanted, or the one at its old place.
        let focus_index = wanted.map(|wanted| {
            slots
                .iter()
                .position(|&slot| slot == wanted)
                .unwrap_or_else(|| {
                    let old_index = spine_rows.slots.iter().position(|&slot| slot == wanted);
                    old_index.unwrap_or(0).min(slots.len() - 1)
                })
        });
        commands.entity(container).despawn_related::<Children>();
        commands.entity(container).with_children(|parent| {
            for (index, &slot) in slots.iter().enumerate() {
                let row = ui::spawn_stepper_row(
                    parent,
                    font,
                    slot_caption(slot),
                    SpineValue { player, slot },
                    STEPPER_VALUE_WIDTH,
                )
                .insert(SpineRow { player, slot })
                .observe(step_spine)
                .id();
                if focus_index == Some(index) {
                    focus.set(row, FocusCause::Navigated);
                }
            }
        });
        spine_rows.slots = slots;
    }
}

fn step_spine(
    step: On<Step>,
    rows: Query<&SpineRow>,
    session: Res<net::Session>,
    mut drafts: ResMut<SpineDrafts>,
    mut pending_focus: ResMut<SpineFocus>,
    mut profiles: ResMut<LocalProfiles>,
    server_profiles: Query<&ServerProfile>,
    mut senders: Query<&mut MessageSender<ProfileRequest>>,
) {
    let Ok(row) = rows.get(step.entity) else {
        return;
    };
    let Some(draft) = drafts.0.get_mut(row.player) else {
        return;
    };
    let (spine, focus) = stepped_spine(draft, row.slot, step.by);
    *draft = spine;
    pending_focus.0 = Some((row.player, focus));
    let Some(fitting) = drafts.fitting(row.player) else {
        return;
    };
    match *session {
        net::Session::Local => profiles.0[row.player].profile.loadout.fitting = fitting,
        net::Session::Join { client } => {
            if let Ok(ServerProfile(profile)) = server_profiles.get(client) {
                let loadout = Loadout {
                    fitting,
                    ..profile.loadout.clone()
                };
                request(&mut senders, client, ProfileRequest::SetLoadout(loadout));
            }
        }
    }
}

fn show_spine_values(drafts: Res<SpineDrafts>, mut values: Query<(&SpineValue, &mut Text)>) {
    for (value, mut text) in &mut values {
        let Some(spine) = drafts.0.get(value.player) else {
            continue;
        };
        let shown = slot_value(spine, value.slot);
        if text.0 != shown {
            text.0 = shown;
        }
    }
}

fn show_fitting_stats(
    drafts: Res<SpineDrafts>,
    modules: Res<ModuleConfig>,
    ship_config: Res<ShipConfig>,
    mut stats_texts: Query<(&FittingStats, &mut Text), Without<FittingProblem>>,
    mut problems: Query<(&FittingProblem, &mut Text), Without<FittingStats>>,
) {
    for (stats_text, mut text) in &mut stats_texts {
        let Some(spine) = drafts.0.get(stats_text.0) else {
            continue;
        };
        let shown = stats_listing(spine, &modules, &ship_config);
        if text.0 != shown {
            text.0 = shown;
        }
    }
    for (problem, mut text) in &mut problems {
        let Some(spine) = drafts.0.get(problem.0) else {
            continue;
        };
        let shown = match Fitting::new(spine.clone()) {
            Ok(_) => String::new(),
            Err(error) => problem_text(error),
        };
        if text.0 != shown {
            text.0 = shown;
        }
    }
}

/// What a ship built from `spine` comes out to, a line per number.
fn stats_listing(spine: &Spine, modules: &ModuleConfig, ship_config: &ShipConfig) -> String {
    let stats = ShipStats::of_spine(spine, modules);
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
        ("HOLD", stats.hold_capacity.to_string()),
        (
            "POWER",
            format!("{} / {}", spine.power_draw(), spine.core.power_budget()),
        ),
    ];
    lines
        .map(|(caption, value)| format!("{caption:<14}{value:>14}"))
        .join("\n")
}

fn problem_text(error: FittingError) -> String {
    match error {
        FittingError::NoEngine => "NO ENGINE: FIT ONE TO LAUNCH".into(),
        FittingError::OverPowerBudget { draw, budget } => {
            format!("THE ENGINES DRAW {draw} POWER, THE CORE SUPPLIES {budget}")
        }
        FittingError::TooLong { segments, max } => {
            format!("{segments} SEGMENTS, THE CORE ALLOWS {max}")
        }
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
        let Some(spine) = drafts.0.get(preview.player) else {
            continue;
        };
        if preview.shown.as_ref() == Some(spine) && !modules.is_changed() {
            continue;
        }
        let stats = ShipStats::of_spine(spine, &modules);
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
        preview.shown = Some(spine.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyper_sim::fitting::Stern;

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
                SpineSlot::Segment(fore(0)),
                SpineSlot::FlankEngines(fore(0)),
                SpineSlot::Core,
                SpineSlot::Segment(aft(0)),
                SpineSlot::Segment(aft(1)),
                SpineSlot::Segment(aft(2)),
                SpineSlot::FlankEngines(aft(2)),
                SpineSlot::SternEngine,
            ]
        );
        assert_eq!(
            spine_slots(&light()),
            vec![
                SpineSlot::NewSegment(Section::Fore),
                SpineSlot::Core,
                SpineSlot::NewSegment(Section::Aft),
                SpineSlot::SternEngine,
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

    /// Every step gives a spine, valid or not; the stats show for both.
    #[test]
    fn an_invalid_draft_still_has_stats() {
        let (spine, _) = stepped_spine(&light(), SpineSlot::SternEngine, 1);
        assert_eq!(spine.stern, Stern { engine: None });
        assert_eq!(Fitting::new(spine.clone()), Err(FittingError::NoEngine));
        let listing = stats_listing(&spine, &ModuleConfig::default(), &ShipConfig::default());
        assert!(listing.contains("POWER"), "{listing}");
    }
}
