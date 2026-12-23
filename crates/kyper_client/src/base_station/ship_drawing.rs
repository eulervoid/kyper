//! The ship on the LOADOUT tab (`docs/PLAN.md` §11.4): drawn from its modules' models on a
//! drafting sheet, with its slots where the modules are ([`ShipDrawing`]).
//!
//! An own ship is pulled apart a little at its core while it has room for another segment, and
//! the gaps are the places for one. Basic parts stand in for the empty slots' in the layout, so
//! the slots don't jump about as they are filled, but only what is fitted is drawn.

use bevy::{
    app::Propagate,
    camera::{ImageRenderTarget, RenderTarget, ScalingMode, visibility::RenderLayers},
    math::CompassOctant,
    picking::hover::Hovered,
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::TextureFormat,
};
use kyper_sim::fitting::Engine;
use kyper_sim::prelude::*;

use super::RowThing;
use super::loadout_draft::{DraftProblem, Flank, LoadoutDraft, Section, ShipChoice, ShipSlot};
use super::loadout_tab::{LoadoutView, Picked};
use super::{Description, icon};
use crate::GameState;
use crate::camera::PlayerView;
use crate::icons::accent_color;
use crate::lighting::{ModelTexture, PreviewMaterial, preview_material};
use crate::livery;
use crate::ship_model::{ShipModelAssets, ShipModelLayout, insert_ship_model};
use crate::ui::{self, TEXT_SIZE, UiFont, colors};

/// The sheet's size on the screen (logical px).
pub(super) const SHEET_SIZE: Vec2 = Vec2::new(322.0, 346.0);
/// How large a ship is drawn (px per metre): the largest at which it fits on the sheet. Whole
/// pixels, for the sheet's grid.
const SCALES: [f32; 6] = [72.0, 66.0, 60.0, 56.0, 52.0, 48.0];
/// Kept free round the ship (px).
const SHEET_MARGIN: f32 = 6.0;
/// The preview is rendered at this many pixels per logical px, so it is sharp on every display.
const PREVIEW_RESOLUTION: f32 = 4.0;

/// How long (m) the place for a new segment is drawn.
const NEW_SEGMENT_LENGTH: f32 = 0.35;
/// The size (m) of the turret's slot, and of a jet's, on each flank of its mount.
const WEAPON_SIZE: Vec2 = Vec2::splat(0.5);
const JET_SIZE: Vec2 = Vec2::new(0.3, 0.4);
/// How far (m) an empty slot for an engine keeps from its frame.
const EMPTY_ENGINE_GAP: f32 = 0.1;
/// The least size (px) a slot is drawn at.
const SLOT_MIN_SIZE: f32 = 16.0;

/// A slot on the drawing. A pair of jets is one slot in two places.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DrawnSlot {
    pub(super) slot: ShipSlot,
    /// Ship-local (m), forward is `+Y`.
    pub(super) area: Rect,
    pub(super) thing: Option<Thing>,
}

/// Where everything of a ship is drawn, ship-local (m).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ShipDrawing {
    /// In [`LoadoutDraft::slots`]' order, so the turret's lies over the core's.
    pub(super) slots: Vec<DrawnSlot>,
    model: ShipModelLayout,
    /// Round the hull and all slots.
    bounds: Rect,
}

impl ShipDrawing {
    pub(super) fn new(draft: &LoadoutDraft, modules: &ModuleConfig) -> Self {
        let spine = draft.spine();
        let mut layout = ShipModelLayout::from(&ShipStats::of_spine(&spine, modules));
        // Broken parts don't come home, and damaged ones are labelled.
        layout.breakable_parts.clear();
        let draft_slots = draft.slots();
        let gap = |section| match draft_slots.contains(&ShipSlot::NewSegment(section)) {
            true => NEW_SEGMENT_LENGTH,
            false => 0.0,
        };
        let shift = |y: &mut f32| {
            if *y > 0.0 {
                *y += gap(Section::Fore);
            } else if *y < 0.0 {
                *y -= gap(Section::Aft);
            }
        };
        for placed in &mut layout.modules {
            shift(&mut placed.centre.y);
        }
        for wing in &mut layout.engine_wings {
            shift(&mut wing.root.y);
            shift(&mut wing.tip.y);
        }
        for mount in &mut layout.jet_mounts {
            shift(&mut mount.centre.y);
        }
        let mut bounds = layout
            .modules
            .iter()
            .map(|placed| Rect::from_center_size(placed.centre, placed.size))
            .reduce(|bounds, area| bounds.union(area))
            .unwrap_or_default();

        let mut slots = Vec::new();
        let mut model = layout.clone();
        if draft.ship == ShipChoice::Own {
            model.modules.clear();
        }
        let core_size = modules.spec(Module::Core(spine.core)).size;
        let engine_size = |engine| modules.spec(Module::Engine(engine)).size;
        // The slots' modules, in the order the sim lays them out, and the last section's area.
        let mut laid_out = layout.modules.iter();
        let mut section_area = Rect::default();
        for slot in draft_slots {
            let thing = draft.thing_in(slot);
            let mut next_module = || {
                let placed = laid_out.next().expect("each module has its slot");
                if thing.is_some() {
                    model.modules.push(placed.clone());
                }
                Rect::from_center_size(placed.centre, placed.size)
            };
            let areas = match slot {
                ShipSlot::Bow | ShipSlot::Segment(_) | ShipSlot::Core | ShipSlot::Stern => {
                    section_area = next_module();
                    vec![section_area]
                }
                ShipSlot::FlankEngine(..) | ShipSlot::SternEngine if thing.is_some() => {
                    vec![next_module()]
                }
                ShipSlot::FlankEngine(_, flank) => {
                    let size = engine_size(Engine::Small);
                    let out = (section_area.width() + size.x) / 2.0 + EMPTY_ENGINE_GAP;
                    let side = match flank {
                        Flank::Left => -out,
                        Flank::Right => out,
                    };
                    let centre = section_area.center() + Vec2::X * side;
                    vec![Rect::from_center_size(centre, size)]
                }
                ShipSlot::SternEngine => {
                    let size = engine_size(Engine::Large);
                    let back = (section_area.height() + size.y) / 2.0;
                    let centre = section_area.center() - Vec2::Y * back;
                    vec![Rect::from_center_size(centre, size)]
                }
                ShipSlot::BowJets | ShipSlot::SternJets => {
                    let mount = section_area;
                    let out = Vec2::X * (mount.width() + JET_SIZE.x / 2.0) / 2.0;
                    [-out, out]
                        .map(|out| Rect::from_center_size(mount.center() + out, JET_SIZE))
                        .into()
                }
                ShipSlot::Weapon => vec![Rect::from_center_size(Vec2::ZERO, WEAPON_SIZE)],
                ShipSlot::NewSegment(section) => {
                    let out = Vec2::Y * (core_size.y + NEW_SEGMENT_LENGTH) / 2.0;
                    let centre = match section {
                        Section::Fore => out,
                        Section::Aft => -out,
                    };
                    let size = Vec2::new(core_size.x, NEW_SEGMENT_LENGTH);
                    vec![Rect::from_center_size(centre, size)]
                }
            };
            for area in areas {
                bounds = bounds.union(area);
                slots.push(DrawnSlot { slot, area, thing });
            }
        }
        if draft.ship == ShipChoice::Own {
            let mounted =
                [ShipSlot::BowJets, ShipSlot::SternJets].map(|slot| draft.thing_in(slot).is_some());
            let mounts = model.jet_mounts.into_iter().zip(mounted);
            model.jet_mounts = mounts
                .filter_map(|(mount, mounted)| mounted.then_some(mount))
                .collect();
        }
        Self {
            slots,
            model,
            bounds,
        }
    }

    /// Pixels per metre.
    pub(super) fn scale(&self) -> f32 {
        let room = SHEET_SIZE - 2.0 * SHEET_MARGIN;
        // The ship's axis stays in the middle.
        let width = 2.0 * self.bounds.max.x.max(-self.bounds.min.x);
        let fits = |scale: f32| width * scale <= room.x && self.bounds.height() * scale <= room.y;
        let least = SCALES[SCALES.len() - 1];
        SCALES
            .into_iter()
            .find(|&scale| fits(scale))
            .unwrap_or(least)
    }

    /// `area` on the sheet: from its top left corner, in px.
    fn on_sheet(&self, area: Rect) -> Rect {
        let scale = self.scale();
        let centre = Vec2::new(area.center().x, self.bounds.center().y - area.center().y);
        let size = (area.size() * scale).max(Vec2::splat(SLOT_MIN_SIZE));
        Rect::from_center_size(SHEET_SIZE / 2.0 + centre * scale, size)
    }
}

pub(super) const CROSS: [CompassOctant; 4] = [
    CompassOctant::North,
    CompassOctant::East,
    CompassOctant::South,
    CompassOctant::West,
];
/// The `cone` of [`neighbour`] between slots.
pub(super) const SLOT_CONE: f32 = 2.0;

/// The place in `others` that lies next to `from` towards `direction` on the ship: the closest
/// that way, places straight ahead before ones off to the side. `cone` is how much further to
/// the side than ahead a place may lie.
pub(super) fn neighbour<T: Copy>(
    from: Vec2,
    others: &[(T, Vec2)],
    direction: CompassOctant,
    cone: f32,
) -> Option<T> {
    let direction = Dir2::from(direction);
    let distance = |at: Vec2| {
        let offset = at - from;
        let ahead = offset.dot(*direction);
        let aside = offset.perp_dot(*direction).abs();
        (ahead > 1e-3 && aside <= cone * ahead).then_some(ahead + 2.0 * aside)
    };
    others
        .iter()
        .filter_map(|&(other, at)| Some((other, distance(at)?)))
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(other, _)| other)
}

/// Where the focus is on a slot when it moves on: the turret's is a little behind its middle, so
/// that it comes between the core and what is behind that.
fn focus_point(slot: &DrawnSlot) -> Vec2 {
    match slot.slot {
        ShipSlot::Weapon => slot.area.center() - Vec2::Y * 0.05,
        ShipSlot::Bow
        | ShipSlot::BowJets
        | ShipSlot::Segment(_)
        | ShipSlot::FlankEngine(..)
        | ShipSlot::NewSegment(_)
        | ShipSlot::Core
        | ShipSlot::Stern
        | ShipSlot::SternEngine
        | ShipSlot::SternJets => slot.area.center(),
    }
}

/// A slot on the sheet, for the focus and the mouse.
#[derive(Component, Debug, Clone, Copy)]
pub(super) struct SlotNode {
    pub(super) slot: ShipSlot,
    /// Whether nothing is in it.
    is_empty: bool,
    has_problem: bool,
    /// Where it is on the ship ([`neighbour`]).
    pub(super) at: Vec2,
}

#[cfg(test)]
impl SlotNode {
    pub(super) fn of_empty(slot: ShipSlot) -> Self {
        Self {
            slot,
            is_empty: true,
            has_problem: false,
            at: Vec2::ZERO,
        }
    }
}

/// What the sheet shows, respawned when it changes.
#[derive(Component, Default)]
pub(super) struct DraftingSheet(Option<SheetContent>);

#[derive(Debug, Clone, PartialEq)]
struct SheetContent {
    drawing: ShipDrawing,
    ship: ShipChoice,
    color: ShipColor,
    problems: Vec<DraftProblem>,
}

pub(super) fn spawn_drafting_sheet(parent: &mut ChildSpawnerCommands) {
    parent.spawn((
        DraftingSheet::default(),
        Node {
            width: px(SHEET_SIZE.x),
            height: px(SHEET_SIZE.y),
            flex_shrink: 0.0,
            ..default()
        },
    ));
}

/// Draws the shown player's ship anew when it changes.
pub(super) fn draw_ship(
    mut commands: Commands,
    view: LoadoutView,
    font: Res<UiFont>,
    preview: Res<PreviewImage>,
    materials: Res<PreviewMaterials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut sheets: Query<(Entity, &mut DraftingSheet)>,
    model: Single<Entity, With<PreviewModel>>,
    mut projection: Single<&mut Projection, With<PreviewCamera>>,
) {
    let Ok((sheet, mut shown)) = sheets.single_mut() else {
        return;
    };
    let (Some(draft), Some(color)) = (view.draft(), view.ship_color()) else {
        return;
    };
    let (hold_config, modules) = (&view.profiles.hold_config, &view.profiles.modules);
    let content = SheetContent {
        drawing: ShipDrawing::new(&draft, modules),
        ship: draft.ship,
        color,
        problems: draft
            .loadout(hold_config, modules)
            .err()
            .unwrap_or_default(),
    };
    if shown.0.as_ref() == Some(&content) {
        return;
    }
    commands.entity(sheet).despawn_related::<Children>();
    commands
        .entity(sheet)
        .with_children(|sheet| spawn_sheet(sheet, &font, &content, preview.0.clone()));

    let drawing = &content.drawing;
    if let Projection::Orthographic(projection) = &mut **projection {
        projection.scaling_mode = ScalingMode::FixedVertical {
            viewport_height: SHEET_SIZE.y / drawing.scale(),
        };
    }
    commands.entity(*model).despawn_related::<Children>();
    let mut ship = commands.spawn((
        ChildOf(*model),
        Transform::from_xyz(0.0, -drawing.bounds.center().y, 0.0),
    ));
    insert_ship_model(
        &mut ship,
        &drawing.model,
        modules,
        &materials.model,
        Some(&materials.liveries[&color]),
        &mut meshes,
    );
    shown.0 = Some(content);
}

/// Drafting paper with a line every metre, the ship's centre line and corner marks; on it the
/// ship and its slots.
fn spawn_sheet(
    sheet: &mut ChildSpawnerCommands,
    font: &UiFont,
    content: &SheetContent,
    preview: Handle<Image>,
) {
    let SheetContent {
        drawing,
        ship,
        color,
        problems,
    } = content;
    let metre = drawing.scale();
    let mut line = |left: f32, top: f32, width: f32, height: f32, color: Color| {
        sheet.spawn((
            at(Rect::new(left, top, left + width, top + height)),
            BackgroundColor(color),
        ));
    };
    let middle = (SHEET_SIZE / 2.0).floor();
    // Counted from the middle.
    let columns = (middle.x / metre) as i32;
    for column in -columns..=columns {
        let left = middle.x + column as f32 * metre;
        line(left, 0.0, 1.0, SHEET_SIZE.y, colors::DRAWING_GRID);
    }
    let rows = (middle.y / metre) as i32;
    for row in -rows..=rows {
        let top = middle.y + row as f32 * metre;
        line(0.0, top, SHEET_SIZE.x, 1.0, colors::DRAWING_GRID);
    }
    // Dash-dotted, as an axis of symmetry is drawn.
    let mut top = 0.0;
    while top < SHEET_SIZE.y {
        line(middle.x, top, 1.0, 9.0, colors::DRAWING_CENTRE_LINE);
        line(middle.x, top + 12.0, 1.0, 2.0, colors::DRAWING_CENTRE_LINE);
        top += 17.0;
    }
    for left in [0.0, SHEET_SIZE.x - 6.0] {
        for top in [0.0, SHEET_SIZE.y - 1.0] {
            line(left, top, 6.0, 1.0, colors::DRAWING_CENTRE_LINE);
        }
    }
    sheet.spawn((
        ImageNode::new(preview),
        at(Rect::from_corners(Vec2::ZERO, SHEET_SIZE)),
    ));
    if *ship == ShipChoice::Free {
        sheet.spawn((
            Node {
                position_type: PositionType::Absolute,
                right: px(0),
                top: px(0),
                padding: UiRect::axes(px(6), px(2)),
                ..default()
            },
            BackgroundColor(colors::EMPHASIS),
            children![font.text("FREE", TEXT_SIZE, colors::TEXT_ON_HIGHLIGHT)],
        ));
    }
    for drawn in &drawing.slots {
        let problem = problems
            .iter()
            .find(|problem| problem.slot() == Some(drawn.slot));
        spawn_slot(
            sheet,
            font,
            drawing.on_sheet(drawn.area),
            drawn,
            problem.is_some(),
            livery::paint(*color),
        );
    }
    // Over all slots; a pair of jets gets one, at the right one.
    for &problem in problems {
        let mut drawn = drawing.slots.iter().rev();
        if let Some(slot) = drawn.find(|drawn| problem.slot() == Some(drawn.slot)) {
            let core = drawing
                .slots
                .iter()
                .find(|drawn| drawn.slot == ShipSlot::Core)
                .map(|core| drawing.on_sheet(core.area));
            spawn_problem(sheet, font, problem, drawing.on_sheet(slot.area), core);
        }
    }
}

fn at(area: Rect) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(area.min.x),
        top: px(area.min.y),
        width: px(area.width()),
        height: px(area.height()),
        ..default()
    }
}

fn spawn_slot(
    sheet: &mut ChildSpawnerCommands,
    font: &UiFont,
    area: Rect,
    drawn: &DrawnSlot,
    has_problem: bool,
    livery: Color,
) {
    let mut node = sheet.spawn((
        SlotNode {
            slot: drawn.slot,
            is_empty: drawn.thing.is_none(),
            has_problem,
            at: focus_point(drawn),
        },
        ui::MenuItem,
        ui::OwnHighlight,
        Hovered::default(),
        Node {
            border: UiRect::all(px(1)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..at(area)
        },
        BorderColor::all(Color::NONE),
        BackgroundColor(Color::NONE),
        Outline::new(px(1), px(0), Color::NONE),
    ));
    match drawn.thing {
        Some(thing) => _ = node.insert(RowThing(thing)),
        None => {
            _ = node.insert(Description {
                name: drawn.slot.name(),
                text: match drawn.slot {
                    ShipSlot::NewSegment(_) => {
                        "ROOM FOR ANOTHER SEGMENT: A FRAME WITH ENGINES ON ITS FLANKS, OR A CARGO POD."
                    }
                    ShipSlot::FlankEngine(..) => {
                        "EMPTY. TAKES AN ENGINE; WITHOUT ONE, A CANISTER FITS ON THIS FLANK."
                    }
                    ShipSlot::Weapon
                    | ShipSlot::Bow
                    | ShipSlot::BowJets
                    | ShipSlot::Segment(_)
                    | ShipSlot::Core
                    | ShipSlot::Stern
                    | ShipSlot::SternEngine
                    | ShipSlot::SternJets => "EMPTY.",
                },
            });
        }
    }
    node.with_children(|node| match (drawn.slot, drawn.thing) {
        // The turret has no model of its own here.
        (ShipSlot::Weapon, Some(weapon)) => {
            node.spawn(icon(weapon))
                .entry::<ImageNode>()
                .and_modify(move |mut image| image.color = accent_color(weapon, livery));
        }
        (ShipSlot::NewSegment(_), None) => {
            node.spawn((font.text("+", TEXT_SIZE, colors::TEXT), Pickable::IGNORE));
        }
        (_, Some(Thing::DamagedPart(part))) => {
            node.spawn((
                font.text(
                    format!("{}%", part.condition.percent()),
                    TEXT_SIZE,
                    colors::DAMAGED_PART,
                ),
                TextLayout::no_wrap(),
                // Legible on the part's model.
                BackgroundColor(colors::MENU_BACKGROUND),
                Pickable::IGNORE,
            ));
        }
        _ => {}
    });
}

/// How wide a character of the menus' font is, at [`TEXT_SIZE`] (px).
const CHARACTER_WIDTH: f32 = 7.0;

/// Says what is wrong with a slot: in it if there is room, else beside it. The turret's goes
/// beside the core it sits on.
fn spawn_problem(
    sheet: &mut ChildSpawnerCommands,
    font: &UiFont,
    problem: DraftProblem,
    slot: Rect,
    core: Option<Rect>,
) {
    let text = match problem {
        DraftProblem::Empty(ShipSlot::SternEngine) => "NO ENGINE".into(),
        DraftProblem::Empty(ShipSlot::BowJets | ShipSlot::SternJets) => "NO JETS".into(),
        DraftProblem::Empty(slot) => format!("NO {}", slot.name()),
        DraftProblem::OverPowerBudget { draw, budget } => format!("POWER {draw} / {budget}"),
        DraftProblem::TooLong { segments, max } => format!("SEGMENTS {segments} / {max}"),
        DraftProblem::HoldTooSmall => return,
    };
    let width = text.chars().count() as f32 * CHARACTER_WIDTH;
    let height = 14.0;
    const GAP: f32 = 5.0;
    let left = match problem {
        DraftProblem::Empty(ShipSlot::Weapon) => core.unwrap_or(slot).min.x - GAP - width,
        DraftProblem::Empty(_) if width <= slot.width() => slot.center().x - width / 2.0,
        DraftProblem::Empty(_)
        | DraftProblem::OverPowerBudget { .. }
        | DraftProblem::TooLong { .. }
        | DraftProblem::HoldTooSmall => slot.max.x + GAP,
    };
    // Clear of the turret in the core's middle.
    let top = match problem {
        DraftProblem::Empty(ShipSlot::Core) => slot.min.y + 2.0,
        _ => slot.center().y - height / 2.0,
    };
    sheet.spawn((
        font.text(text, TEXT_SIZE, colors::REFUSAL),
        TextLayout::no_wrap(),
        Node {
            position_type: PositionType::Absolute,
            left: px(left.round()),
            top: px(top.round()),
            ..default()
        },
        Pickable::IGNORE,
    ));
}

/// An empty slot shows as an outline, a filled one only faintly round its module. The focused
/// one is framed twice, the picked one and those that take the thing in view stand out.
pub(super) fn show_slots(
    view: LoadoutView,
    mut slots: Query<(
        Entity,
        &SlotNode,
        &Hovered,
        &mut BorderColor,
        &mut BackgroundColor,
        &mut Outline,
    )>,
) {
    if slots.is_empty() {
        return;
    }
    let Some(draft) = view.draft() else {
        return;
    };
    let thing = view.thing_in_view();
    for (entity, node, hovered, mut border, mut background, mut outline) in &mut slots {
        let focused = view.focus.get() == Some(entity);
        let picked = *view.picked == Picked::Slot(node.slot);
        let takes_thing = thing.is_some_and(|thing| draft.takes(node.slot, thing));
        let color = if picked || takes_thing {
            colors::EMPHASIS
        } else if focused {
            colors::FOCUS
        } else if hovered.get() {
            colors::TEXT
        } else if node.has_problem {
            colors::REFUSAL
        } else if node.is_empty {
            colors::CORNER_MARK
        } else {
            colors::DRAWING_GRID
        };
        let fill = match focused || picked || takes_thing {
            true => color.with_alpha(if focused { 0.3 } else { 0.15 }),
            false => Color::NONE,
        };
        border.set_if_neq(BorderColor::all(color));
        background.set_if_neq(BackgroundColor(fill));
        let frame = if focused { color } else { Color::NONE };
        if outline.color != frame {
            outline.color = frame;
        }
    }
}

/// The image the ship is rendered into.
#[derive(Resource)]
pub(super) struct PreviewImage(Handle<Image>);

/// The parent of the ship's model.
#[derive(Component)]
pub(super) struct PreviewModel;

#[derive(Component)]
pub(super) struct PreviewCamera;

/// Where the ship is built: far from the arena, though its render layer keeps it out of
/// every other view anyway.
pub(crate) const PREVIEW_ORIGIN: Vec3 = Vec3::new(-10_000.0, 0.0, 0.0);

/// The preview's materials, lit by Bevy's lights instead of the match's lighting, with the
/// same finishes on the models.
#[derive(Resource)]
pub(super) struct PreviewMaterials {
    model: ShipModelAssets<PreviewMaterial>,
    liveries: HashMap<ShipColor, Handle<PreviewMaterial>>,
}

impl FromWorld for PreviewMaterials {
    fn from_world(world: &mut World) -> Self {
        let model = ShipModelAssets::<PreviewMaterial>::from_world(world);
        let model_texture = world.resource::<ModelTexture>().clone();
        let mut materials = world.resource_mut::<Assets<PreviewMaterial>>();
        let liveries = ShipColor::ALL.into_iter().map(|color| {
            let paint = StandardMaterial::from_color(livery::paint(color));
            let paint = preview_material(paint, &model_texture);
            (color, materials.add(paint))
        });
        Self {
            model,
            liveries: liveries.collect(),
        }
    }
}

/// The camera that draws what is on the preview's layer at [`PREVIEW_ORIGIN`] into `image`.
pub(crate) fn preview_camera(image: Handle<Image>) -> impl Bundle {
    (
        Name::new("Ship drawing camera"),
        PreviewCamera,
        Camera3d::default(),
        Camera {
            // Before the screen's camera, which shows the image in the UI.
            order: -1,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
        RenderTarget::Image(ImageRenderTarget {
            handle: image,
            scale_factor: 1.0,
        }),
        // Its scale follows the ship ([`draw_ship`]).
        Projection::Orthographic(OrthographicProjection::default_3d()),
        // Straight down, bow up.
        Transform::from_translation(PREVIEW_ORIGIN + Vec3::Z * 10.0),
        RenderLayers::layer(PlayerView::PREVIEW_LAYER),
    )
}

/// A camera, a light and a model root for the shown player's ship, on a render layer of its
/// own, until the base station closes.
pub(super) fn spawn_preview(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let resolution = (SHEET_SIZE * PREVIEW_RESOLUTION).as_uvec2();
    let image = images.add(Image::new_target_texture(
        resolution.x,
        resolution.y,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    let layer = RenderLayers::layer(PlayerView::PREVIEW_LAYER);
    commands.spawn((
        preview_camera(image.clone()),
        DespawnOnExit(GameState::BaseStation),
    ));
    commands.spawn((
        Name::new("Ship drawing light"),
        DirectionalLight::default(),
        Transform::from_xyz(-1.0, 2.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
        layer.clone(),
        DespawnOnExit(GameState::BaseStation),
    ));
    commands.spawn((
        Name::new("Ship drawing"),
        PreviewModel,
        Transform::from_translation(PREVIEW_ORIGIN),
        Visibility::default(),
        Propagate(layer),
        DespawnOnExit(GameState::BaseStation),
    ));
    commands.insert_resource(PreviewImage(image));
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use kyper_sim::fitting::{Core, Segment, Spine};

    use super::super::loadout_draft::{SegmentSlot, tests::bare_draft};
    use super::*;

    fn own(spine: Spine) -> LoadoutDraft {
        LoadoutDraft::of(&Loadout {
            fitting: LoadoutFitting::whole(Fitting::new(spine).unwrap()),
            ..default()
        })
    }

    /// Four segments, vectored engines on the front frame's flanks and the biggest core.
    fn longest() -> LoadoutDraft {
        let mut spine = StockFitting::Heavy.fitting().spine().clone();
        spine.core = Core::Fusion;
        spine.fore = vec![Segment::frame(Some(Engine::Vectored))];
        spine.stern.engine = Some(Engine::Vectored);
        own(spine)
    }

    fn drafts() -> Vec<LoadoutDraft> {
        let mut drafts = vec![
            LoadoutDraft::of(&Loadout::default()),
            bare_draft(),
            longest(),
        ];
        for stock in StockFitting::ALL {
            drafts.push(own(stock.fitting().spine().clone()));
        }
        // Three segments, and a place at either end for a fourth.
        let (three, _) = longest().emptied(ShipSlot::Segment(SegmentSlot {
            section: Section::Aft,
            index: 0,
        }));
        drafts.push(three);
        drafts
    }

    fn drawing(draft: &LoadoutDraft) -> ShipDrawing {
        ShipDrawing::new(draft, &ModuleConfig::default())
    }

    #[test]
    fn every_ship_fits_on_the_sheet() {
        for draft in drafts() {
            let drawing = drawing(&draft);
            for drawn in &drawing.slots {
                let area = drawing.on_sheet(drawn.area);
                assert!(
                    area.min.min_element() >= 0.0 && area.max.cmple(SHEET_SIZE).all(),
                    "{:?} at {area:?}",
                    drawn.slot
                );
            }
        }
    }

    /// Each fitted module is drawn once, where its slot is.
    #[test]
    fn slots_lie_on_their_modules() {
        for draft in drafts() {
            let drawing = drawing(&draft);
            for drawn in &drawing.slots {
                let module = match drawn.thing {
                    Some(Thing::Module(Module::Jets(_))) => continue,
                    Some(Thing::Module(module)) => module,
                    Some(Thing::DamagedPart(part)) => part.module,
                    Some(Thing::Crystal(_) | Thing::Item(_) | Thing::Weapon(_)) | None => continue,
                };
                let on_it = |placed: &&PlacedModule| {
                    placed.module == module && placed.centre.distance(drawn.area.center()) < 1e-3
                };
                assert_eq!(drawing.model.modules.iter().filter(on_it).count(), 1);
            }
        }
        assert!(drawing(&bare_draft()).model.modules.is_empty());
        assert!(drawing(&bare_draft()).model.jet_mounts.is_empty());
    }

    /// The focus gets from any slot to every other one.
    #[test]
    fn every_slot_is_reached() {
        for draft in drafts() {
            let slots = drawing(&draft).slots;
            let places: Vec<(usize, Vec2)> = slots.iter().map(focus_point).enumerate().collect();
            for &(start, _) in &places {
                let mut reached = HashSet::from([start]);
                let mut ahead = vec![start];
                while let Some(index) = ahead.pop() {
                    for direction in CROSS {
                        let next = neighbour(places[index].1, &places, direction, SLOT_CONE);
                        ahead.extend(next.filter(|&next| reached.insert(next)));
                    }
                }
                assert_eq!(reached.len(), places.len(), "from {:?}", slots[start].slot);
            }
        }
    }

    #[test]
    fn the_focus_follows_the_ship() {
        let drawing = drawing(&longest());
        let places: Vec<(ShipSlot, Vec2)> = drawing
            .slots
            .iter()
            .map(|drawn| (drawn.slot, focus_point(drawn)))
            .collect();
        let mut at = ShipSlot::Bow;
        let mut path = vec![at];
        loop {
            let (_, from) = places.iter().find(|(slot, _)| *slot == at).unwrap();
            match neighbour(*from, &places, CompassOctant::South, SLOT_CONE) {
                Some(next) => at = next,
                None => break,
            }
            path.push(at);
        }
        let segment = |section, index| ShipSlot::Segment(SegmentSlot { section, index });
        assert_eq!(
            path,
            [
                ShipSlot::Bow,
                segment(Section::Fore, 0),
                ShipSlot::Core,
                ShipSlot::Weapon,
                segment(Section::Aft, 0),
                segment(Section::Aft, 1),
                segment(Section::Aft, 2),
                ShipSlot::Stern,
                ShipSlot::SternEngine,
            ]
        );
    }
}
